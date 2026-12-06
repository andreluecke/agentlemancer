//! `FoldedEvents`: the pure, order-tolerant, duplicate-absorbing fold of hook events
//! (`ADR-0003`).
//!
//! `reconcile` must be a deterministic function of *total* inputs, but the event log is read
//! incrementally and delivers at-least-once (ADR-0002): a backfill on startup, then whatever
//! each watcher wake brings, with replays and duplicates whenever a cursor is stale or a file
//! is re-read from its start. This module is the bridge — an accumulator the shell owns and
//! the core folds, whose value depends only on the *set* of events absorbed, never on the
//! order or the number of times they arrived.
//!
//! # What it claims, and what it refuses to claim
//!
//! The fold records **transitions**; it never concludes a [`CardState`](crate::domain::CardState).
//! A `Stop` event is not `Idle` — it is a claim by one signal family that must be fresh and
//! corroborated by live-process evidence before a Card may say anything (states.feature,
//! Defense in Depth). Deciding is `reconcile`'s monopoly, exactly as `core::ports` keeps
//! `Evidence` and `ActivityHint` short of a conclusion.
//!
//! Two honest-degradation valves keep unknown input representable instead of dropped
//! (No Silent Failures):
//!
//! - an unrecognized `harness` cannot become a [`CardId`], so its Sessions are recorded
//!   separately ([`FoldedEvents::unrecognized_programs`]) rather than attributed to a
//!   supported harness;
//! - an unrecognized `kind` is *liveness-only*: it updates the Session's last-seen position,
//!   stamp, and location, and can never become a [`Transition`] — enforced by the type
//!   system, since [`Transition`] carries a [`TransitionKind`], which has no unrecognized
//!   variant.
//!
//! # Two vocabularies for kinds
//!
//! Each Harness names its own hooks, and the wire keeps those names verbatim (a
//! lossless record is what makes a derivation bug retroactively fixable — Observability
//! Before Optimization). So [`HookEventKind`] is the *spellings* — Claude Code's
//! `Notification`, opencode's `permission.asked` — and [`TransitionKind`] is what they
//! *mean*, with several spellings allowed to land on one meaning. `reconcile` matches only
//! the meanings, so it never has to know which harness a spelling came from.
//!
//! The two vocabularies are not the same size, and the gap is recorded rather than papered
//! over: opencode has a start spelling ([`HookEventKind::SessionCreated`]) but **no per-Session
//! exit spelling at all**, so [`TransitionKind::Ended`] is reachable from Claude Code alone.
//! That variant's own documentation carries the research; the consequence here is that
//! `reconcile` must keep deriving `Dead` from absent liveness evidence rather than from an
//! event, because for one of the two programs no such event can ever arrive.
//!
//! One spelling covers two meanings — Claude Code's `Notification` is both a permission prompt
//! and an idle nag — and the event's [`note`](HookEvent::note) is what separates them.
//! [`NotificationNote`] is the only place that text is read, and it changes the old meaning
//! only on a positive recognition; see its documentation for the honesty rule.
//!
//! # Ordering
//!
//! Within one Session, the authoritative ordering is the line order of its event file — the
//! order the reporter appended in — **corrected within a spawn run (omp's or opencode's) by the reporter's pid**
//! (ADR-0039), carried here as [`DeliveryIndex`]. `at` is an informational wall-clock stamp: a
//! skewed or adjusted clock can make it repeat or invert, and nothing here resorts by it (the
//! wire contract pins this; it cannot be revisited once hooks are installed).
//!
//! # The algebra (why order-tolerance is structural, not tested-in)
//!
//! Per Session the fold keeps three *maxima* over a total order on events: the greatest event
//! overall (its last-seen position, stamp, and location), the greatest *state-bearing*
//! event ([`FoldedSession::last_transition`]), and the greatest one whose transition claims a
//! level ([`FoldedSession::last_claim_bearing`]). Maximum is commutative, associative, and
//! idempotent, so permutation-invariance and duplicate-absorption fall out of the shape
//! rather than out of care at each call site — and `absorb_all(batch)`,
//! backfill-then-live, and one big batch are all the same value by construction.
//!
//! # Layering note
//!
//! The fold cannot take `HookEventV1`: it lives in `agentlemancer-event-log`, which depends on
//! this crate, so core cannot name it. The input type is therefore core-owned ([`HookEvent`])
//! and the binary maps the wire event into it, parsing `harness` and `kind` through
//! [`HookHarness::from_wire`] and [`HookEventKind::from_wire`] and attaching the
//! [`DeliveryIndex`].

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::domain::{CardId, Cause, HarnessKind, PaneId, SessionId, Timestamp};

/// Where one event sits in its Session's delivery order: the generation of the event file it was
/// read from, its place in a spawn run (omp's or opencode's), and the 1-based number of the line it was read from
/// within that file.
///
/// File order is the authoritative ordering of a Session's events (the event log's wire
/// contract), **corrected within a spawn run (omp's or opencode's) by the reporter's pid** (ADR-0039), so this —
/// never `at` — is what the fold compares. A clock that jumped backwards must not be able to
/// invert two events.
///
/// **Ordering is `(generation, head_line, offset, line)`**, lexicographically:
/// - generation first, because line numbers restart at 1 in every generation: a Session whose
///   event file was rotated (ADR-0006) has its older lines in an archive of a lower generation,
///   and a fresh line 1 in the new live file must outrank line 7 000 in the archive. A Session
///   that has never rotated is entirely generation `0`, which is what [`Self::new`] means and
///   why every pre-rotation fixture reads unchanged;
/// - then the physical line of the line's spawn-run head, and the line's pid minus the head's
///   (signed), so a run's lines sort by the order their reporters were forked. A line in no run
///   is its own head with offset `0` — what [`Self::new`] and [`Self::at`] build — so it sorts by
///   line order exactly as before;
/// - then the line, which breaks the one tie left (the same pid twice in one run).
///
/// The event log computes the run from the lines before a line only (`agentlemancer-event-log`'s
/// `SpawnRunPlace`); this type only compares.
///
/// Lines are counted over *every* line of the file, so a line the log had to skip (corruption, a
/// newer format version) consumes a number too. Gaps are therefore normal and mean nothing: the
/// fold only ever asks which of two positions is greater.
///
/// Comparable only *within* one Session. The log writes one file per harness and Session, so
/// per-file numbering is per-Session numbering; the file-name capping that can put two
/// absurdly long ids in one file leaves each of them strictly increasing, which is all this
/// type needs. Across Sessions the numbers are unrelated.
///
/// **Stability is the caller's obligation.** Delivery is at-least-once: a line re-delivered
/// after a re-read must carry the *same* position both times, or the fold sees two events where
/// the disk has one and cannot absorb the duplicate. The four components have that property — a
/// rotation renames the file its lines are in without changing any of them, and a run is
/// computed from the lines before a line — while a running counter over deliveries does not.
///
/// Ordering is numeric; the value carries no time and no duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DeliveryIndex {
    /// Which generation of the Session's event file, ordered first.
    generation: u64,
    /// The 1-based line of this line's omp spawn-run head — the line itself outside a run.
    head_line: u64,
    /// This line's pid minus its run head's — `0` for a head and outside a run.
    offset: i64,
    /// The 1-based line within that generation.
    line: u64,
}

impl DeliveryIndex {
    /// A position in the generation-`0` file, in no spawn run — the whole of a Session that has
    /// never rotated and carries no spawn run (omp's or opencode's).
    ///
    /// Unvalidated: the fold only ever compares two of them, so a caller that counts from zero
    /// is consistent as long as it counts that way every time.
    #[must_use]
    pub const fn new(line: u64) -> Self {
        Self::at(0, line)
    }

    /// A position in a named generation, in no spawn run: the line is its own head, offset `0`.
    #[must_use]
    pub const fn at(generation: u64, line: u64) -> Self {
        Self::in_spawn_run(generation, line, 0, line)
    }

    /// A position inside a spawn run, omp's or opencode's (ADR-0039) — what the shell builds from a
    /// `DeliveredEvent`'s order key: the run's head line, this line's pid minus the head's, and
    /// this line. A head, or a line in no run, passes `head_line == line` and `offset` `0`,
    /// which is exactly [`Self::at`].
    #[must_use]
    pub const fn in_spawn_run(generation: u64, head_line: u64, offset: i64, line: u64) -> Self {
        Self {
            generation,
            head_line,
            offset,
            line,
        }
    }

    /// The generation half — for display and for a report that must name a file.
    #[must_use]
    pub const fn generation(self) -> u64 {
        self.generation
    }

    /// The physical line — for display and for a report that must name a line. **Not** an
    /// ordering on its own: two lines compare by generation and spawn run first.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.line
    }
}

/// The `harness` field of a hook event, parsed as far as this agentlemancer can.
///
/// The wire field is an open string by design (a line naming a harness this build does not
/// know is a *valid* line), so the parse must be total. Keeping the raw name is what makes
/// the degradation reportable instead of invisible: "events are arriving for `claude-next`,
/// which this agentlemancer does not support" is actionable, a dropped event is not.
///
/// Ordering is derived so this can key ordered maps; `Known` sorts before `Unrecognized` and
/// that carries no meaning.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HookHarness {
    /// A harness this agentlemancer supports. Its events fold into that harness's Cards.
    Known(HarnessKind),
    /// A harness name this agentlemancer does not recognize — written by a newer agentlemancer, or by
    /// a hook that outlived a rename. Never coerced into a supported harness: its events
    /// belong to no Card and are recorded as a degradation instead.
    Unrecognized {
        /// The name exactly as the event carried it, for the report.
        raw: String,
    },
}

impl HookHarness {
    /// Parses a wire harness name.
    ///
    /// Exact match only, delegating to `HarnessKind::from_wire`, so a drifted spelling
    /// (`claude_code`, ` opencode`) is visibly unrecognized rather than silently coerced.
    /// Total: never fails, never drops.
    #[must_use]
    pub fn from_wire(name: &str) -> Self {
        HarnessKind::from_wire(name).map_or_else(
            || Self::Unrecognized {
                raw: name.to_owned(),
            },
            Self::Known,
        )
    }

    /// The supported harness this names, or `None` when it is unrecognized.
    ///
    /// `None` is the honest absence that keeps an unattributable event out of every Card.
    #[must_use]
    pub const fn known(&self) -> Option<HarnessKind> {
        match self {
            Self::Known(harness) => Some(*harness),
            Self::Unrecognized { .. } => None,
        }
    }
}

/// The hook that fired, spelled as the Harness that fired it spells it.
///
/// The recognized set spans both programs — Claude Code's hooks (ADR-0002, ADR-0006) and
/// opencode's plugin events — plus one spelling in **agentlemancer's own namespace**
/// ([`Self::SessionAttached`], ADR-0011), which is not a lie about provenance but the opposite of
/// one: it says a plugin agentlemancer wrote reported this, about a harness that publishes no such
/// event. Two spellings may mean one thing — see [`Self::transition`].
///
/// **Add-only**, at the same review bar as the wire format: a spelling may be added here,
/// never renamed, retyped, or removed, because hooks and plugins installed by any agentlemancer
/// version keep emitting their spellings forever, into every future agentlemancer's data dir.
///
/// Recognizing a spelling is deliberately *not* the same as concluding a state.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HookEventKind {
    /// Claude Code `SessionStart`: a Session started.
    SessionStart,
    /// Claude Code `UserPromptSubmit`: the user submitted a prompt.
    UserPromptSubmit,
    /// Claude Code `Notification`: the agent asked for a human.
    Notification,
    /// Claude Code `Stop`: the agent finished its turn.
    Stop,
    /// Claude Code `SessionEnd`: a Session ended.
    SessionEnd,
    /// Claude Code `PostToolUse`: the agent completed a tool call (ADR-0006).
    ///
    /// The one **heartbeat** in this vocabulary — every other spelling here is an edge that
    /// fires once per turn, while this one fires per tool call, which is what keeps a working
    /// Session's newest signal young enough to be worth anything.
    PostToolUse,
    /// Claude Code `PreToolUse`: the agent is about to call a tool (ADR-0006).
    ///
    /// Installed **matched on `AskUserQuestion`**, because that is the one tool whose use *is* a
    /// state: a questionnaire on screen is the agent waiting for a human, and Claude Code fires
    /// no `Notification` for it (verified 2026-08-09). What this kind means therefore depends on
    /// the event's [`tool`](HookEvent::tool) and is decided in [`Self::transition_with_detail`],
    /// positively: any other tool, or none, bears no transition at all.
    PreToolUse,
    /// Claude Code `PermissionRequest`: a permission or plan-approval decision is pending — the
    /// same meaning as [`Self::Notification`]'s attention claim (ADR-0006).
    ///
    /// Its own spelling rather than a `Notification`: verified 2026-08-09, plan approval
    /// (`ExitPlanMode`) fires *this* hook and no `Notification` at all, so before it was
    /// installed a Session waiting on a plan read as `Busy`.
    PermissionRequest,
    /// opencode `permission.asked`: the agent asked for a permission decision — the same
    /// meaning as [`Self::Notification`] (ADR-0002).
    PermissionAsked,
    /// opencode `session.idle`: the Session went idle — the same meaning as [`Self::Stop`]
    /// (ADR-0002).
    SessionIdle,
    /// opencode `session.created`: a Session was created — the same meaning as
    /// [`Self::SessionStart`].
    ///
    /// Verified against opencode's own event schema (2026-08): the plugin event bus publishes
    /// `session.created` with `properties.sessionID` and `properties.info`, so it names the
    /// Session it concerns. It is what makes a *freshly started* opencode Session visible at
    /// all — before it existed, nothing fired until the agent's first reply, and a brand-new
    /// Session had no pane, no cwd, and no Card until then.
    SessionCreated,
    /// `agentlemancer.session.attached`: a Session was found **already running** in a pane — the same
    /// meaning as [`Self::SessionStart`], and deliberately not the same spelling (`ADR-0011`).
    ///
    /// **agentlemancer's own namespace, on purpose.** opencode publishes no event by this name and
    /// never will, so it cannot collide with a spelling opencode adds later, and it does not read
    /// as a lie about where it came from: it says a plugin agentlemancer wrote loaded in a process
    /// attached to this Session. Naming it `session.resumed` would have claimed to be opencode's
    /// word for something opencode does not say.
    ///
    /// Written by the generated **TUI plugin** (`tui-v1`), which reads
    /// `api.route.current` — the one channel that names the Session an opencode TUI is showing,
    /// at load and after every in-TUI switch. Every other channel was probed and refused
    /// (`ADR-0002`'s three 2026-08-10 addenda: the server plugin's init input, the store, the
    /// event bus).
    ///
    /// It means **identity, a pane, and liveness at that instant, and nothing else**. "Was already
    /// running" is not a state and must never become one: [`Self::transition`] maps it to
    /// [`TransitionKind::Started`], which `reconcile` maps to no `Claim` at all, so the Card reads
    /// `Unknown` until a real transition speaks. The kind stays distinct from
    /// [`Self::SessionCreated`] so "was just created" and "was already running" remain tellable
    /// apart in the event log and in `doctor`; the meaning is shared so `reconcile` keeps weighing
    /// meanings rather than spellings.
    SessionAttached,
    /// omp `session_start`: the Session started.
    OmpSessionStart,
    /// omp `session_switch` or `session_branch`: the Session id changed in-process.
    OmpSessionSwitch,
    /// omp `agent_start`: the agent loop started — the agent was handed work.
    OmpAgentStart,
    /// omp `tool_execution_end`: the agent completed a tool call.
    OmpToolExecutionEnd,
    /// omp `tool_execution_start`: the agent is about to execute a tool.
    ///
    /// Its meaning depends on the event's `toolName` (read via
    /// [`EventDetail::tool`]): when the tool is `"ask"` it is an attention claim
    /// ([`TransitionKind::AttentionRequested`]); for every other tool it bears no
    /// transition at all (liveness-only). Decided in
    /// [`Self::transition_with_detail`].
    OmpToolExecutionStart,
    /// omp `tool_approval_requested`: a tool-approval decision is pending — the same
    /// meaning as [`Self::OmpToolExecutionStart`] when the tool is `"ask"`.
    OmpToolApprovalRequested,
    /// omp `agent_end`: the agent loop settled.
    ///
    /// The extension suppresses this event when `willContinue` is `true` (the agent is
    /// continuing, not finishing), so an `agent_end` that *does* arrive is the real
    /// finish edge.
    OmpAgentEnd,
    /// omp `session_shutdown`: the Session is shutting down.
    OmpSessionShutdown,
    /// opencode `session.status`, written by the v2 TUI plugin only for a busy (or retry)
    /// status: the agent is working ([`TransitionKind::TurnWorking`], Q12).
    SessionStatus,
    /// opencode `permission.replied`, written only when the selected root family's pending
    /// permission and question count reached zero: work resumed ([`TransitionKind::TurnWorking`]).
    PermissionReplied,
    /// opencode `question.asked`: the agent asked the human a question — an attention claim.
    QuestionAsked,
    /// opencode `question.replied`, written at zero pending: work resumed.
    QuestionReplied,
    /// opencode `question.rejected`, written at zero pending: work resumed.
    QuestionRejected,
    /// opencode `session.error`: the turn errored or was aborted ([`TransitionKind::TurnErrored`]);
    /// the abort is the event's [`aborted`](HookEvent::aborted) detail, never a second kind.
    SessionError,
    /// A spelling this agentlemancer does not recognize — a newer agent's hook, a kind a newer
    /// agentlemancer installs, or an event the plugin gained.
    ///
    /// A *valid* event, never a skipped line: adding a kind must not break older readers.
    /// It is liveness-only — it says an event happened for this Session and nothing about
    /// what the agent is doing, and it can never become a [`Transition`].
    Unrecognized {
        /// The spelling exactly as the event carried it, so a report can name the value to
        /// teach (Errors Are Written for Agents).
        raw: String,
    },
}

impl HookEventKind {
    /// Parses a wire kind.
    ///
    /// Exact match only — no trimming, no case folding — so a drifted spelling degrades to
    /// [`Self::Unrecognized`] (and therefore to `Unknown` downstream) instead of quietly
    /// claiming a transition that did not happen. Total: never fails, never drops.
    #[must_use]
    pub fn from_wire(kind: &str) -> Self {
        match kind {
            "SessionStart" => Self::SessionStart,
            "UserPromptSubmit" => Self::UserPromptSubmit,
            "Notification" => Self::Notification,
            "Stop" => Self::Stop,
            "SessionEnd" => Self::SessionEnd,
            "PostToolUse" => Self::PostToolUse,
            "PreToolUse" => Self::PreToolUse,
            "PermissionRequest" => Self::PermissionRequest,
            "permission.asked" => Self::PermissionAsked,
            "session.idle" => Self::SessionIdle,
            "session.created" => Self::SessionCreated,
            "agentlemancer.session.attached" => Self::SessionAttached,
            "session_start" => Self::OmpSessionStart,
            "session_switch" | "session_branch" => Self::OmpSessionSwitch,
            "agent_start" => Self::OmpAgentStart,
            "tool_execution_end" => Self::OmpToolExecutionEnd,
            "tool_execution_start" => Self::OmpToolExecutionStart,
            "tool_approval_requested" => Self::OmpToolApprovalRequested,
            "agent_end" => Self::OmpAgentEnd,
            "session.status" => Self::SessionStatus,
            "permission.replied" => Self::PermissionReplied,
            "question.asked" => Self::QuestionAsked,
            "question.replied" => Self::QuestionReplied,
            "question.rejected" => Self::QuestionRejected,
            "session.error" => Self::SessionError,
            "session_shutdown" => Self::OmpSessionShutdown,
            other => Self::Unrecognized {
                raw: other.to_owned(),
            },
        }
    }
    /// This kind's wire spelling: the harness's own name for the hook, or the raw text of an
    /// unrecognized one, so a round-trip through [`Self::from_wire`] is exact for every
    /// input.
    ///
    /// **ONE-WAY DOOR** (Reversibility, ADR-0002): these strings are what installed hooks
    /// emit forever; add-only, never renamed or recased.
    #[must_use]
    pub fn wire_name(&self) -> &str {
        match self {
            Self::SessionStart => "SessionStart",
            Self::UserPromptSubmit => "UserPromptSubmit",
            Self::Notification => "Notification",
            Self::Stop => "Stop",
            Self::SessionEnd => "SessionEnd",
            Self::PostToolUse => "PostToolUse",
            Self::PreToolUse => "PreToolUse",
            Self::PermissionRequest => "PermissionRequest",
            Self::PermissionAsked => "permission.asked",
            Self::SessionIdle => "session.idle",
            Self::SessionCreated => "session.created",
            Self::SessionAttached => "agentlemancer.session.attached",
            Self::OmpSessionStart => "session_start",
            Self::OmpSessionSwitch => "session_switch",
            Self::OmpAgentStart => "agent_start",
            Self::OmpToolExecutionEnd => "tool_execution_end",
            Self::OmpToolExecutionStart => "tool_execution_start",
            Self::OmpToolApprovalRequested => "tool_approval_requested",
            Self::OmpAgentEnd => "agent_end",
            Self::OmpSessionShutdown => "session_shutdown",
            Self::SessionStatus => "session.status",
            Self::PermissionReplied => "permission.replied",
            Self::QuestionAsked => "question.asked",
            Self::QuestionReplied => "question.replied",
            Self::QuestionRejected => "question.rejected",
            Self::SessionError => "session.error",
            Self::Unrecognized { raw } => raw,
        }
    }

    /// What this kind *means*, or `None` when it means nothing this agentlemancer can act on.
    ///
    /// The single place two vocabularies meet: every harness's spelling for "the agent wants
    /// a human" lands on one [`TransitionKind`], so `reconcile` weighs meanings and never
    /// spellings.
    ///
    /// `None` for [`Self::Unrecognized`] only — and because [`Transition`] can hold nothing
    /// but a [`TransitionKind`], an unrecognized spelling is *structurally* incapable of
    /// reaching a state-derivation site (prime directive: never guess a state).
    ///
    /// This is the meaning of the *spelling alone*. Two spellings mean less than they appear to
    /// on their own — Claude Code's `Notification` covers two meanings that only the event's note
    /// separates, and its `PreToolUse` means something only for one tool — so the fold calls
    /// [`Self::transition_with_detail`] instead. This method answers for a `Notification` exactly
    /// as it did before notes existed (an attention claim), which is also what an event with no
    /// note must still mean, and `None` for a `PreToolUse`, because a tool call with no tool
    /// named is not a state.
    #[must_use]
    pub const fn transition(&self) -> Option<TransitionKind> {
        match self {
            Self::SessionStart
            | Self::SessionCreated
            | Self::SessionAttached
            | Self::OmpSessionStart
            | Self::OmpSessionSwitch => Some(TransitionKind::Started),
            Self::UserPromptSubmit | Self::OmpAgentStart => Some(TransitionKind::PromptSubmitted),
            // A plan approval (`PermissionRequest`, ADR-0006), omp's approval prompt
            // (ARC 13) and opencode's question edge (ARC 14, Q12) all mean: the agent wants
            // a human.
            Self::Notification
            | Self::PermissionAsked
            | Self::PermissionRequest
            | Self::OmpToolApprovalRequested
            | Self::QuestionAsked => Some(TransitionKind::AttentionRequested),
            Self::PostToolUse | Self::OmpToolExecutionEnd => Some(TransitionKind::ToolUsed),
            Self::Stop | Self::SessionIdle | Self::OmpAgentEnd => Some(TransitionKind::Finished),
            Self::SessionEnd | Self::OmpSessionShutdown => Some(TransitionKind::Ended),
            Self::PreToolUse | Self::OmpToolExecutionStart | Self::Unrecognized { .. } => None,
            Self::SessionStatus
            | Self::PermissionReplied
            | Self::QuestionReplied
            | Self::QuestionRejected => Some(TransitionKind::TurnWorking),
            Self::SessionError => Some(TransitionKind::TurnErrored),
        }
    }

    /// What this kind means for one *particular* event, taking that event's
    /// [`note`](HookEvent::note) and [`tool`](HookEvent::tool) into account — what
    /// [`FoldedEvents::absorb`] uses.
    ///
    /// Identical to [`Self::transition`] for every kind but four, and every departure is
    /// **positive recognition only** (the honesty rule this module is built on):
    ///
    /// - [`Self::Notification`] means what its note says — see [`NotificationNote`].
    /// - [`Self::PreToolUse`] is an attention claim **only** when the tool is
    ///   [`ASK_USER_QUESTION_TOOL`]. Any other tool, and an absent tool, bear no transition:
    ///   an unmatched `PreToolUse` (a hand-edited config, a future install shape) is then
    ///   liveness-only noise rather than a `Waiting` fabricated for every tool call.
    /// - [`Self::OmpAgentEnd`] carries the abort detail (Q9, Q12): a stamped `agent_end` whose
    ///   `aborted` is `true` **errored** rather than **finished** — an interrupted turn is
    ///   never a turn-end edge, and so never Done. Any other value, absent included, means
    ///   exactly what the spelling alone means.
    /// - [`Self::SessionAttached`] carries the attach-time level (Q12): one of the three exact
    ///   spellings `busy`/`waiting`/`idle` hydrates the Session into that state; an absent
    ///   level (every event written before the field existed) and any other value claim
    ///   nothing beyond what attach has always meant — [`TransitionKind::Started`].
    ///
    /// Exhaustive, no `_` arm: a kind that later gains a detail-dependent meaning has to be
    /// given one here.
    #[must_use]
    pub fn transition_with_detail(&self, detail: EventDetail<'_>) -> Option<TransitionKind> {
        match self {
            Self::Notification => Some(NotificationNote::classify(detail.note).transition()),
            Self::PreToolUse => (detail.tool == Some(ASK_USER_QUESTION_TOOL))
                .then_some(TransitionKind::AttentionRequested),
            Self::OmpToolExecutionStart => {
                (detail.tool == Some(OMP_ASK_TOOL)).then_some(TransitionKind::AttentionRequested)
            }
            Self::OmpAgentEnd => Some(if detail.aborted {
                TransitionKind::TurnErrored
            } else {
                TransitionKind::Finished
            }),
            Self::SessionAttached => Some(match detail.level {
                Some("busy") => TransitionKind::LevelHydrated(HydratedLevel::Busy),
                Some("waiting") => TransitionKind::LevelHydrated(HydratedLevel::Waiting),
                Some("idle") => TransitionKind::LevelHydrated(HydratedLevel::Idle),
                // Exact match like every other wire spelling: an absent level or any other
                // value is not a positive level read, so it claims only what attach has
                // always claimed — Started, never a guessed state.
                _ => TransitionKind::Started,
            }),
            Self::SessionStart
            | Self::UserPromptSubmit
            | Self::Stop
            | Self::SessionEnd
            | Self::PostToolUse
            | Self::PermissionRequest
            | Self::PermissionAsked
            | Self::SessionIdle
            | Self::SessionCreated
            | Self::OmpSessionStart
            | Self::OmpSessionSwitch
            | Self::OmpAgentStart
            | Self::OmpToolExecutionEnd
            | Self::OmpToolApprovalRequested
            | Self::OmpSessionShutdown
            | Self::SessionStatus
            | Self::PermissionReplied
            | Self::QuestionAsked
            | Self::QuestionReplied
            | Self::QuestionRejected
            | Self::SessionError
            | Self::Unrecognized { .. } => self.transition(),
        }
    }

    /// What raised an attention claim this event makes (`ADR-0035`, Q1 (a)), from the event's
    /// kind, note and tool alone; `None` for every event that is no attention claim and for an
    /// attention claim no recorded fact explains.
    ///
    /// Claude's `Notification` reads its structured `notification_type` exactly
    /// ([`NotificationNote::PERMISSION_PROMPT_TYPE`], [`NotificationNote::ELICITATION_TYPE`]); a
    /// prose note or any other type names no cause. A tool name is read only to recognize the
    /// question tools and is never carried.
    ///
    /// Exhaustive, no `_` arm: a new attention kind has to be given a cause (or none) here.
    #[must_use]
    pub fn cause_with_detail(&self, detail: EventDetail<'_>) -> Option<Cause> {
        if self.transition_with_detail(detail) != Some(TransitionKind::AttentionRequested) {
            return None;
        }
        match self {
            Self::Notification => match detail.note.map(str::trim) {
                Some(NotificationNote::PERMISSION_PROMPT_TYPE) => Some(Cause::Permission),
                Some(NotificationNote::ELICITATION_TYPE) => Some(Cause::Form),
                Some(_) | None => None,
            },
            Self::PermissionRequest | Self::OmpToolApprovalRequested => Some(Cause::Approval),
            Self::PermissionAsked => Some(Cause::Permission),
            Self::PreToolUse | Self::OmpToolExecutionStart | Self::QuestionAsked => {
                Some(Cause::Question)
            }
            Self::SessionStart
            | Self::UserPromptSubmit
            | Self::Stop
            | Self::SessionEnd
            | Self::PostToolUse
            | Self::SessionIdle
            | Self::SessionCreated
            | Self::SessionAttached
            | Self::OmpSessionStart
            | Self::OmpSessionSwitch
            | Self::OmpAgentStart
            | Self::OmpToolExecutionEnd
            | Self::OmpAgentEnd
            | Self::OmpSessionShutdown
            | Self::SessionStatus
            | Self::PermissionReplied
            | Self::QuestionReplied
            | Self::QuestionRejected
            | Self::SessionError
            | Self::Unrecognized { .. } => None,
        }
    }
}

/// Claude Code's own name for the tool that puts a questionnaire on screen — the one tool whose
/// use is a state (ADR-0006).
///
/// Matched **exactly**, like every other wire spelling in this module: it is the same string the
/// Integration writes as `PreToolUse`'s matcher into the user's `settings.json`, so a near-miss
/// here would silently disagree with what was installed there. A drifted spelling degrades to no
/// transition — liveness only — which is `Busy` from the surrounding heartbeat rather than a
/// fabricated `Waiting`.
pub const ASK_USER_QUESTION_TOOL: &str = "AskUserQuestion";
/// omp's own name for the tool that asks the user a question — the one tool whose
/// [`HookEventKind::OmpToolExecutionStart`] is an attention claim.
///
/// Matched **exactly**, like every other wire spelling in this module.
pub const OMP_ASK_TOOL: &str = "ask";

/// The parts of one event that can change what its [`HookEventKind`] means.
///
/// One borrowed record rather than two parameters, so a call site cannot transpose the note and
/// the tool — both are `Option<&str>` and the compiler would not notice. Borrowed rather than
/// owned because it is built and consumed inside one expression, which is the one place
/// PRINCIPLES.md's "owned data at interfaces" rule explicitly leaves to function bodies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EventDetail<'a> {
    /// The event's `note` — what *sort* of event of its kind this was, when the hook said so.
    pub note: Option<&'a str>,
    /// The event's `tool` — the tool name a `PreToolUse`/`PostToolUse` hook fired for.
    pub tool: Option<&'a str>,
    /// The event's `aborted` detail: `true` only for a proved abort — opencode's
    /// `MessageAbortedError`, or omp's stamped `agent_end` (Q9, Q12). Read for
    /// [`HookEventKind::OmpAgentEnd`], which it turns into [`TransitionKind::TurnErrored`].
    pub aborted: bool,
    /// The event's `level` detail: the opencode TUI plugin's attach-time reading
    /// (`busy`/`waiting`/`idle`, exact). Read for [`HookEventKind::SessionAttached`] only; any
    /// other value claims nothing.
    pub level: Option<&'a str>,
}

/// What a [`Notification`](HookEventKind::Notification) event's note says the notification was
/// about — **the single place a note's text is interpreted**.
///
/// Claude Code fires one `Notification` hook for two semantically different things: a permission
/// prompt ("Claude needs your permission to use …"), where the agent genuinely needs a human, and
/// the idle nag it sends after roughly a minute of user inactivity ("Claude is waiting for your
/// input"), where it needs nothing at all. The hook's `kind` is the same string for both, so the
/// note ([`HookEvent::note`]) — the payload's structured `notification_type`, or its human
/// `message` when there is no type — is the only thing that can tell them apart.
///
/// **Honesty first, and this is the whole rule**: the note flips the meaning *only* when it is
/// positively recognized as the idle nag. An absent note (an old event file, an event another
/// agentlemancer wrote, another Harness's spelling) and an unrecognized note both keep the
/// behaviour that existed before notes: an attention claim. The failure this can produce is a
/// Card that says `Waiting` when the agent was merely idle — visible and self-correcting when
/// the window expires — and never the opposite, a Card that stays quiet while the agent waits
/// for a human.
///
/// That guarantee is absolute for the structured `notification_type` value
/// ([`Self::IDLE_PROMPT_TYPE`]): it is one value of a closed wire set, matched exactly. The
/// prose fallback ([`Self::IDLE_PROMPT_MESSAGE`]) cannot be that certain — it is free text a
/// future release could reuse inside a different sentence — so it is anchored to the *start*
/// of the note rather than matched anywhere within it. A permission message that merely
/// mentions "waiting for your input" mid-sentence does not start with the known idle wording,
/// so it stays an attention claim; only drift in that wording's own opening — a future release
/// rephrasing the idle nag itself — fails toward `Waiting`, never toward a quiet Card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NotificationNote {
    /// Positively recognized as the idle nag: the agent is sitting at its prompt with nothing
    /// to do, and nobody should be summoned. Means exactly what a `Stop` means.
    IdlePrompt,
    /// Everything else, **including an absent note**: the agent may need a human, so the event
    /// is the attention claim it has always been.
    AttentionRequest,
}

impl NotificationNote {
    /// The value Claude Code's `notification_type` payload field carries for the idle nag.
    ///
    /// Matched exactly, like every other wire spelling in this module: it is one value of the
    /// harness's own closed set (`permission_prompt`, `idle_prompt`, `auth_success`,
    /// `elicitation_dialog`, …), so a near-miss is something else, not a typo to be forgiven.
    pub const IDLE_PROMPT_TYPE: &'static str = "idle_prompt";

    /// The `notification_type` Claude Code sends for a permission prompt: an attention claim
    /// whose cause is [`Cause::Permission`]. Matched exactly, like [`Self::IDLE_PROMPT_TYPE`].
    pub const PERMISSION_PROMPT_TYPE: &'static str = "permission_prompt";

    /// The `notification_type` Claude Code sends for an MCP elicitation dialog: an attention
    /// claim whose cause is [`Cause::Form`]. Matched exactly.
    pub const ELICITATION_TYPE: &'static str = "elicitation_dialog";

    /// The phrase Claude Code's idle-nag `message` opens with — the fallback for a payload
    /// that carried no structured type.
    ///
    /// Matched case-insensitively, anchored to the *start* of the (trimmed) note — never as a
    /// substring anywhere within it. Unlike a wire enum value this is prose the harness
    /// re-words between releases, and this exact phrase could plausibly appear mid-sentence in
    /// a message that means something else entirely (a permission prompt that happens to
    /// mention "waiting for your input"); requiring it to open the note is what keeps such a
    /// message an attention claim. A wording change to how the idle nag *itself* opens makes
    /// the note *unrecognized*, which degrades to the pre-existing attention claim rather than
    /// to a wrong quiet Card — see the type's own doc comment for the direction this asymmetry
    /// protects.
    pub const IDLE_PROMPT_MESSAGE: &'static str = "claude is waiting for your input";

    /// Classifies one note. Total: never fails, and answers [`Self::AttentionRequest`] for
    /// every input it cannot positively recognize — including `None`.
    #[must_use]
    pub fn classify(note: Option<&str>) -> Self {
        let Some(note) = note else {
            return Self::AttentionRequest;
        };
        let note = note.trim();
        if note == Self::IDLE_PROMPT_TYPE
            || note.to_lowercase().starts_with(Self::IDLE_PROMPT_MESSAGE)
        {
            return Self::IdlePrompt;
        }
        Self::AttentionRequest
    }

    /// What this classification means for the fold.
    ///
    /// The idle nag lands on [`TransitionKind::Finished`] — the same meaning a `Stop` carries,
    /// because it says the same thing about the Session — and everything else on
    /// [`TransitionKind::AttentionRequested`].
    #[must_use]
    pub const fn transition(self) -> TransitionKind {
        match self {
            Self::IdlePrompt => TransitionKind::Finished,
            Self::AttentionRequest => TransitionKind::AttentionRequested,
        }
    }
}

/// What a hook event says about what its Session is doing — the meaning, not the spelling.
///
/// Program-neutral on purpose: Claude Code's `Notification` and opencode's
/// `permission.asked` are one [`Self::AttentionRequested`], so `reconcile` derives states
/// from meanings and stays out of the business of which harness spells what.
///
/// Closed with no unrecognized variant, which is the point: `reconcile` matches this
/// exhaustively and can never be handed "some kind we did not understand" as if it were a
/// claim. Adding a meaning here breaks every weighing site — the intended todo list.
///
/// These are still *claims*, not states: freshness and corroboration are `reconcile`'s to
/// require (states.feature; Waiting is never derived from a single stale signal). Ordering is
/// derived only so two events at one delivery position have a deterministic tie-break; the
/// variant order means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TransitionKind {
    /// The Session started (`SessionStart`, `session.created`). Liveness at that instant; not
    /// a claim that it is sitting at its prompt.
    Started,
    /// The user submitted a prompt (`UserPromptSubmit`) — the agent was handed work.
    PromptSubmitted,
    /// The agent completed a tool call (`PostToolUse`) — it was working *just then* (ADR-0006).
    ///
    /// The one **heartbeat** in this enum. Every other variant is an edge that fires once per
    /// turn, so a genuinely working Session's newest event used to be exactly as old as its task;
    /// this one repeats, which is what makes "the newest thing we heard" a young number for a
    /// working agent. It bears the same claim `PromptSubmitted` does (`Busy`) and, deliberately,
    /// in the same window — the interval between tool calls is unbounded by design (one `Bash`
    /// call can be a thirty-minute build), so a shorter window of its own would flip exactly the
    /// most-certainly-working Cards to `Unknown` first.
    ToolUsed,
    /// The agent asked for a human (`Notification`, `permission.asked`). The only meaning
    /// that can distinguish Waiting from Busy.
    AttentionRequested,
    /// The agent finished its turn (`Stop`, `session.idle`).
    Finished,
    /// The agent is working again (opencode's busy `session.status`, or a reply that brought
    /// the pending asks to zero) — the same `Busy` claim [`Self::PromptSubmitted`] makes. Never
    /// a turn-end edge.
    TurnWorking,
    /// The turn errored or was aborted: the level fell to `Idle`, but nothing **finished** —
    /// never a turn-end edge, so never Done (Q9, Q12).
    TurnErrored,
    /// A level read on attach (opencode's `agentlemancer.session.attached` carrying `level`):
    /// hydration places the Session in that state and is never a turn-end edge (Q12).
    LevelHydrated(HydratedLevel),
    /// The Session ended (`SessionEnd`). Not `Dead` by itself: Dead follows from the absence
    /// of liveness evidence in the tick, not from an event that may be arbitrarily old.
    ///
    /// **Claude Code only, and that asymmetry is a researched fact rather than an omission.**
    /// opencode's plugin event bus has no per-Session exit event to spell this: verified
    /// against opencode's own schema (2026-08), `session.deleted` means a Session was deleted
    /// from storage rather than that opencode quit, and the two teardown events that *do* fire
    /// on exit — `global.disposed` (empty payload) and `server.instance.disposed`
    /// (`{ directory }`) — name no Session, so nothing could attribute them to a Card. An
    /// opencode Session whose harness quit therefore reaches `Dead` through the absence of
    /// liveness evidence alone (Rule L), which is the route this variant's own first paragraph
    /// calls the authoritative one.
    Ended,
}

impl TransitionKind {
    /// The level this transition claims, or `None` for a kind that bears no state at all
    /// (`Started`, `Ended`).
    ///
    /// The one answer to "is this transition state-bearing?": `reconcile`'s claim and its window
    /// are read from it, and so is [`FoldedSession::last_claim_bearing`], so the fold and the
    /// state rules cannot disagree about which transitions claim. Exhaustive, no `_` arm: a new
    /// variant must be weighed here before it compiles.
    #[must_use]
    pub const fn claimed_level(self) -> Option<HydratedLevel> {
        match self {
            Self::Started | Self::Ended => None,
            // Four spellings of one fact, deliberately not distinguished: `ToolUsed` is the
            // heartbeat (ADR-0006) and `PromptSubmitted` the edge, while `TurnWorking` and a
            // `Busy` level read on attach (Q12) are opencode's ways of saying the same thing.
            Self::PromptSubmitted
            | Self::ToolUsed
            | Self::TurnWorking
            | Self::LevelHydrated(HydratedLevel::Busy) => Some(HydratedLevel::Busy),
            // A `Waiting` level read on attach is the same attention claim a permission request
            // is.
            Self::AttentionRequested | Self::LevelHydrated(HydratedLevel::Waiting) => {
                Some(HydratedLevel::Waiting)
            }
            // An errored or aborted turn, and an `Idle` level read on attach: `Idle` — and
            // **never** a turn-end edge, because the fold records neither as a `Finished`.
            Self::Finished | Self::TurnErrored | Self::LevelHydrated(HydratedLevel::Idle) => {
                Some(HydratedLevel::Idle)
            }
        }
    }
}

/// A Session's level: the one an opencode TUI plugin read on attach (Q12) — the one non-edge way a
/// resumed Session leaves `Unknown` before its first real transition — and the one a transition
/// claims ([`TransitionKind::claimed_level`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HydratedLevel {
    /// The Session was busy.
    Busy,
    /// The Session was waiting on the human.
    Waiting,
    /// The Session sat at its prompt — Idle, and never Done.
    Idle,
}

/// One Session's newest **turn-end edge** (`ADR-0029`, Q9): the first `Finished` of the maximal
/// run of `Finished` transitions that ends its fold, with no other transition after it.
///
/// The run is what folds Claude's 60-second `idle_prompt` nag and opencode's doubled idle into
/// one edge; its first `Finished` stamps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnEnd {
    /// The delivery position of the run's first `Finished` — compared only with another
    /// [`DeliveryIndex`] of the same Session (the restart watermark), never as a duration.
    pub position: DeliveryIndex,
    /// The reporter's stamp on that first `Finished` — what a seen mark is compared against.
    pub at: Timestamp,
}

/// One hook event as the core consumes it: the wire event, parsed, plus its position in its
/// Session's delivery order.
///
/// Owned data with public fields — a plain input record the shell builds, like a
/// `PaneObservation`. It is *not* the wire type: `agentlemancer-event-log` owns that one-way door
/// and the binary maps into this, so a refactor here cannot reach the file format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEvent {
    /// Which Harness's hook fired, parsed or recorded as unrecognized.
    pub harness: HookHarness,
    /// The Session the event belongs to, as its harness minted it — opaque, verbatim.
    pub session: SessionId,
    /// Which hook fired, parsed or recorded as unrecognized.
    pub kind: HookEventKind,
    /// The Session's working directory as the hook reported it — where its Crypt comes from.
    pub cwd: PathBuf,
    /// The `WezTerm` pane the hook fired in, when `$WEZTERM_PANE` was set. `None` is honest
    /// absence, never a placeholder pane; an *observed* id, so acting on it still requires a
    /// `VerifiedPane` minted from the current tick.
    pub pane: Option<PaneId>,
    /// When the hook fired, in wall-clock milliseconds, as stamped by the reporter.
    /// Informational only: unvalidated, possibly skewed, and never used to order events.
    pub at: Timestamp,
    /// This event's position in its Session's authoritative (line) order. Must be stable
    /// across re-delivery — see [`DeliveryIndex`].
    pub position: DeliveryIndex,
    /// What sort of event of this [`kind`](Self::kind) it was, when the hook said so — the
    /// wire's `note`, verbatim. `None` is honest absence: an event file written before the
    /// field existed, another harness's hook, or a kind that carries no such detail.
    ///
    /// Read for exactly one kind today ([`HookEventKind::Notification`]) and interpreted in
    /// exactly one place ([`NotificationNote`]). Kept as the raw string rather than parsed at
    /// the seam, so a spelling this agentlemancer does not recognize stays reportable instead of
    /// becoming an absence.
    pub note: Option<String>,
    /// The tool name a `PreToolUse`/`PostToolUse` hook fired for — the wire's `tool`, verbatim.
    /// `None` is honest absence: an event file written before the field existed, another
    /// harness's hook, or a kind that names no tool.
    ///
    /// Read for exactly one kind today ([`HookEventKind::PreToolUse`]) and compared against
    /// exactly one value ([`ASK_USER_QUESTION_TOOL`]). Kept as the raw string rather than parsed
    /// at the seam, so a tool this agentlemancer has never heard of stays reportable instead of
    /// becoming an absence.
    pub tool: Option<String>,
    /// The wire's `aborted` detail, `true` only when the event record carried a literal `true`
    /// — a proved abort (Q9, Q12). `false` is honest absence.
    pub aborted: bool,
    /// The wire's `level` detail, verbatim — the opencode TUI plugin's attach-time reading.
    /// `None` is honest absence: every event but a levelled `agentlemancer.session.attached`.
    pub level: Option<String>,
}

/// The last state-bearing thing the hooks said about one Session.
///
/// A record of a claim, with everything `reconcile` needs to weigh it and nothing that would
/// pre-empt the weighing: what the hook meant, where it sits in the Session's order, and when
/// its reporter thought it was. No `CardState` — that conclusion is `reconcile`'s alone.
///
/// Public fields because this holds no invariant of its own; the invariant ("this is the
/// greatest state-bearing event absorbed for this Session") belongs to [`FoldedSession`],
/// which is why *that* type's fields are private.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    /// What the hook meant.
    pub kind: TransitionKind,
    /// Where it sits in its Session's delivery order — the ordering fact. Compare against
    /// [`FoldedSession::last_position`] to see whether anything (including an unrecognized
    /// kind) has been delivered since.
    pub position: DeliveryIndex,
    /// The stamp the event carried. The input to freshness arithmetic against the tick's
    /// `now` — and the reason freshness is a *separate* question from ordering: this value
    /// may be skewed, so it can be arbitrarily wrong about age while the ordering is exact.
    pub at: Timestamp,
    /// What raised it, when it is an [`TransitionKind::AttentionRequested`] whose event names a
    /// cause ([`HookEventKind::cause_with_detail`]); `None` for every other transition. Facts of
    /// the one event this transition is, so the Session's newest transition carries its own.
    pub cause: Option<Cause>,
}

impl Transition {
    /// The total order two transitions of one Session are compared by: delivery position
    /// first, then content, so that two claiming one position still resolve deterministically
    /// (see [`FoldedEvents::absorb`]).
    fn order_key(&self) -> (DeliveryIndex, Timestamp, TransitionKind, Option<Cause>) {
        (self.position, self.at, self.kind, self.cause)
    }
}

/// Everything the fold knows about one Session.
///
/// Facts only — what the hooks reported, at which position, from where. Turning them into a
/// `CardState` requires the tick's liveness evidence and freshness arithmetic, and is
/// `reconcile`'s monopoly.
///
/// Fields are private and there is no constructor: a value of this type asserts "these are
/// the maxima over every event absorbed for this Session", and only [`FoldedEvents::absorb`]
/// is in a position to make that claim (the same reason `TrackingState` and `VerifiedPane`
/// hide theirs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedSession {
    /// The greatest state-bearing event absorbed, by delivery position.
    last_transition: Option<Transition>,
    /// The greatest transition absorbed whose kind claims a level
    /// ([`TransitionKind::claimed_level`]), by the same order — the second maximum, which a
    /// `Started` or `Ended` after it never displaces.
    last_claim_bearing: Option<Transition>,
    /// The position of the greatest event absorbed, of any kind.
    last_position: DeliveryIndex,
    /// That event's stamp.
    last_seen_at: Timestamp,
    /// That event's reported working directory.
    cwd: PathBuf,
    /// That event's reported pane, verbatim — including `None`.
    pane: Option<PaneId>,
    /// The greatest **non-`Finished`** transition absorbed, by order key — the boundary the
    /// trailing run of `Finished` transitions starts after (see [`Self::turn_end`]).
    last_unfinished: Option<Transition>,
    /// The `Finished` transitions after that boundary, ascending and deduped by order key —
    /// the trailing run itself, whose first element [`Self::turn_end`] reports. Kept pruned
    /// (nothing at or below the boundary survives), which is what makes this set a function
    /// of the *set* of events absorbed, and keeps it finite: any turn that resumes or
    /// errors clears it.
    finished_run: Vec<Transition>,
    /// The position of the greatest event absorbed whose kind this build does not know
    /// ([`HookEventKind::Unrecognized`]), or `None` when every event's kind was recognized —
    /// the one fact that can say a claim was superseded by something unreadable (ADR-0039).
    last_unrecognized: Option<DeliveryIndex>,
}

impl FoldedSession {
    /// The last state-bearing transition, or `None` when every event absorbed for this
    /// Session carried an unrecognized kind.
    ///
    /// `None` is a *liveness-only* Session: hooks are firing for it, and nothing they said
    /// supports Busy, Waiting, or Idle. Deriving anything but `Unknown` from that would be
    /// the guess the prime directive forbids.
    #[must_use]
    pub const fn last_transition(&self) -> Option<&Transition> {
        self.last_transition.as_ref()
    }

    /// The last transition that claimed a level ([`TransitionKind::claimed_level`]), however
    /// many level-less ones (`Started`, `Ended`) came after it; `None` when none ever did.
    ///
    /// Equal to [`Self::last_transition`] whenever that one claims. Its only reader is the
    /// reason machinery: a Session whose newest start follows older claims has signalled, and
    /// says how long ago, rather than reading as never heard from (G2). It never carries a
    /// claim across the start.
    #[must_use]
    pub const fn last_claim_bearing(&self) -> Option<&Transition> {
        self.last_claim_bearing.as_ref()
    }

    /// The position of the last event absorbed for this Session, whatever its kind.
    ///
    /// Greater than `last_transition().position` whenever *any* event arrived afterwards —
    /// an unreadable one, or a recognized liveness-only one such as omp's non-`ask`
    /// `tool_execution_start`. Whether the transition was superseded is
    /// [`Self::unrecognized_after`]'s question, not this one's.
    #[must_use]
    pub const fn last_position(&self) -> DeliveryIndex {
        self.last_position
    }

    /// Whether an event of a kind this build does not know arrived after `position` — i.e. a
    /// claim at `position` may have been superseded by something this agentlemancer cannot read.
    ///
    /// A recognized kind never answers yes, whether or not it bears a transition: a
    /// liveness-only event says the agent is alive and where, never that the state moved
    /// (ADR-0039 decision 1). Weighing a yes is `reconcile`'s.
    #[must_use]
    pub fn unrecognized_after(&self, position: DeliveryIndex) -> bool {
        self.last_unrecognized
            .is_some_and(|unrecognized| unrecognized > position)
    }

    /// The stamp on that last event. Informational wall-clock, like every `at` here: it may
    /// sit in the future or before an earlier event's stamp, and is recorded as read.
    #[must_use]
    pub const fn last_seen_at(&self) -> Timestamp {
        self.last_seen_at
    }

    /// The working directory the last event reported.
    ///
    /// Taken from the newest event verbatim: a Session that moved (a resumed Session in a
    /// different folder) reports its newest folder, and no older value is merged in.
    #[must_use]
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// The pane the last event reported, verbatim — **including its absence**.
    ///
    /// `None` means the newest event carried no pane, not "no pane was ever seen": falling
    /// back to an older pane id would be a plausible guess about where a Session lives, and
    /// acting on a wrong pane is one of the failure modes that matter most (Blast Radius).
    #[must_use]
    pub const fn pane(&self) -> Option<PaneId> {
        self.pane
    }

    /// The total order the Session's *location* facts are maximized by.
    ///
    /// Every component comes from the same event, so the winner's position, stamp, cwd, and
    /// pane are always one event's — never a blend of two. Two events with an equal key
    /// carry identical location facts, so which one "wins" is unobservable.
    fn location_key(&self) -> (DeliveryIndex, Timestamp, &Path, Option<PaneId>) {
        (self.last_position, self.last_seen_at, &self.cwd, self.pane)
    }

    /// The Session's newest turn-end edge, or `None` when its newest transition is not a
    /// `Finished` (or it has none). Order-tolerant like every other fact here: it depends only
    /// on the set of events absorbed.
    ///
    /// Claude Code's `idle_prompt` nag repeats every ~60 s while a Session sits idle, and
    /// opencode spells some finishes twice — all those `Finished` transitions are one run,
    /// and the run's **first** stamp is the edge. A later non-`Finished` transition (a new
    /// prompt, a reply, an error) ends the run and clears the edge.
    #[must_use]
    pub fn turn_end(&self) -> Option<TurnEnd> {
        self.finished_run.first().map(|first| TurnEnd {
            position: first.position,
            at: first.at,
        })
    }

    /// Merges what one event alone would say into what is already known.
    ///
    /// Three independent maxima — location facts, the state-bearing transition, and the
    /// claim-bearing one — each keeping the incumbent on a tie. All are commutative,
    /// associative, and idempotent, which is where [`FoldedEvents`]'s order-tolerance comes
    /// from. The trailing-run bookkeeping ([`Self::track_turn_run`]) rides along so a merge of
    /// two folds stays a function of the union of their events.
    fn merge(&mut self, candidate: Self) {
        // Transitions first: `Transition` is `Copy`, so this is unaffected by the moves
        // below, and a candidate that bears no transition never clears one that was seen.
        self.last_transition = greater(self.last_transition, candidate.last_transition);
        self.last_claim_bearing = greater(self.last_claim_bearing, candidate.last_claim_bearing);

        // The run bookkeeping sees every transition either field holds — absorb's
        // candidate states its own trailing run — so the result stays a function of the
        // events, not of the order they arrived in. Tracking is idempotent, so the
        // transition one event carries in two fields folds to one run member.
        if let Some(boundary) = candidate.last_unfinished {
            self.track_turn_run(boundary);
        }
        for offered in &candidate.finished_run {
            self.track_turn_run(*offered);
        }
        if let Some(offered) = candidate.last_transition {
            self.track_turn_run(offered);
        }

        if candidate.location_key() > self.location_key() {
            self.last_position = candidate.last_position;
            self.last_seen_at = candidate.last_seen_at;
            self.cwd = candidate.cwd;
            self.pane = candidate.pane;
        }

        // A plain maximum — `None` below every position — so it is order-tolerant like the
        // rest: the newest unreadable event, whichever fold saw it first.
        self.last_unrecognized = self.last_unrecognized.max(candidate.last_unrecognized);
    }

    /// Keeps the trailing-run fields a function of the *set* of transitions absorbed.
    ///
    /// A `Finished` joins the run only when it is after every non-`Finished` seen; a
    /// non-`Finished` raises that boundary and prunes every run member at or below it. Both
    /// moves are monotone — the boundary only rises, and a member only leaves when it is
    /// below the final boundary — so every permutation and duplication of one event set
    /// lands on the same run, and the run's first member is exactly the first `Finished`
    /// with no other transition after it.
    fn track_turn_run(&mut self, offered: Transition) {
        let key = offered.order_key();
        let after_boundary = self
            .last_unfinished
            .is_none_or(|boundary| key > boundary.order_key());
        if offered.kind == TransitionKind::Finished {
            if after_boundary {
                match self
                    .finished_run
                    .binary_search_by(|seen| seen.order_key().cmp(&key))
                {
                    // Duplicate delivery of one line: the same key is one event.
                    Ok(_) => {}
                    Err(at) => self.finished_run.insert(at, offered),
                }
            }
        } else if after_boundary {
            self.last_unfinished = Some(offered);
            self.finished_run.retain(|seen| seen.order_key() > key);
        }
    }
}

/// The greater of two optional transitions by [`Transition::order_key`], keeping `known` on a
/// tie; `None` is below every transition, so an offer that bears none never clears one seen.
fn greater(known: Option<Transition>, offered: Option<Transition>) -> Option<Transition> {
    match (known, offered) {
        (Some(known), Some(offered)) => Some(if offered.order_key() > known.order_key() {
            offered
        } else {
            known
        }),
        (Some(known), None) => Some(known),
        (None, offered) => offered,
    }
}

/// The pure, order-tolerant, duplicate-absorbing fold of hook events.
///
/// Owned by the shell across ticks and handed to `reconcile` by reference. Startup backfill
/// is just a big batch; a watcher wake is a small one; a stale cursor re-delivering a whole
/// file changes nothing (Idempotency & Replay).
///
/// Invariant, and the proptest surface of this module: the value depends only on the *set*
/// of events absorbed. Any permutation, any duplication, any split into batches — including
/// backfill-then-live — folds to the same value.
///
/// `Default` is "no event has been absorbed", which is an honest empty claim: it says
/// nothing about any Session, which is why `reconcile` treats a Session absent from here as
/// having no hook signal rather than as having no activity.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoldedEvents {
    /// Folded state per supported-harness Session.
    by_card: BTreeMap<CardId, FoldedSession>,
    /// Sessions seen under a harness name this agentlemancer does not recognize, keyed by that
    /// raw name. A set, so duplicate delivery cannot inflate it.
    unrecognized_programs: BTreeMap<String, BTreeSet<SessionId>>,
}

impl FoldedEvents {
    /// An empty fold: nothing absorbed, nothing claimed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Absorbs one event.
    ///
    /// Total and infallible. Every event is either folded into its Session or — when its
    /// harness is unrecognized, so it belongs to no Card — recorded under
    /// [`Self::unrecognized_programs`]. Nothing is dropped, nothing is refused, and no
    /// input, however hostile, panics.
    ///
    /// # Ordering and duplicates
    ///
    /// Absorption is a maximum, per Session, over a total order on events, taken twice: over
    /// all events (giving [`FoldedSession::last_position`], `last_seen_at`, `cwd`, `pane`)
    /// and over the state-bearing ones (giving [`FoldedSession::last_transition`]). Maximum
    /// is commutative, associative, and idempotent, which is where this type's invariance
    /// comes from.
    ///
    /// The order is [`HookEvent::position`] first — line order, corrected within an omp spawn
    /// run by the reporter's pid, is authoritative, and [`HookEvent::at`] must never resort it,
    /// because a clock that jumped backwards would
    /// otherwise invert two events. Two events claiming the *same* position for one Session
    /// cannot both come from one event file (a position is a line, and a line has one
    /// content); should they nonetheless arrive, the winner is decided by their own content
    /// — never by arrival order, because the same disk must always fold to the same sidebar.
    pub fn absorb(&mut self, event: HookEvent) {
        // Taken by value: the event's owned `cwd`, `session`, and raw names move into the
        // fold rather than being cloned back out of a borrow.
        let HookEvent {
            harness,
            session,
            kind,
            cwd,
            pane,
            at,
            position,
            note,
            tool,
            aborted,
            level,
        } = event;

        match harness {
            HookHarness::Unrecognized { raw } => {
                // Attributable to no Card, so it folds into no Session — but it is recorded,
                // because "events are arriving for a harness I do not know" is a degradation
                // the user must be able to see (No Silent Failures). A set insertion: two
                // deliveries of one line leave the same value.
                self.unrecognized_programs
                    .entry(raw)
                    .or_default()
                    .insert(session);
            }
            HookHarness::Known(harness) => {
                let card = CardId { harness, session };
                // What this one event, alone, would make the Session's folded state. The
                // fold is the maximum of these over every event absorbed for the Card.
                let detail = EventDetail {
                    note: note.as_deref(),
                    tool: tool.as_deref(),
                    aborted,
                    level: level.as_deref(),
                };
                let cause = kind.cause_with_detail(detail);
                let transition = kind.transition_with_detail(detail).map(|kind| Transition {
                    kind,
                    position,
                    at,
                    cause,
                });
                // What this one event, alone, would make the Session's folded state. The
                // fold is the maximum of these over every event absorbed for the Card — and
                // this candidate already states its own trailing run, so a Card inserted
                // from it directly (no merge) still reports [`FoldedSession::turn_end`].
                let candidate = FoldedSession {
                    last_transition: transition,
                    last_claim_bearing: transition.filter(|one| one.kind.claimed_level().is_some()),
                    last_unfinished: transition.filter(|one| one.kind != TransitionKind::Finished),
                    finished_run: transition
                        .filter(|one| one.kind == TransitionKind::Finished)
                        .into_iter()
                        .collect(),
                    last_position: position,
                    last_seen_at: at,
                    cwd,
                    pane,
                    last_unrecognized: matches!(kind, HookEventKind::Unrecognized { .. })
                        .then_some(position),
                };
                match self.by_card.get_mut(&card) {
                    Some(known) => known.merge(candidate),
                    None => {
                        self.by_card.insert(card, candidate);
                    }
                }
            }
        }
    }

    /// Absorbs a batch.
    ///
    /// Exactly equivalent to [`Self::absorb`] per element, in any order — the batch is a
    /// convenience for the shell's read-then-fold step, never a different fold.
    pub fn absorb_all(&mut self, events: impl IntoIterator<Item = HookEvent>) {
        for event in events {
            self.absorb(event);
        }
    }

    /// The folded state for one Card's Session, or `None` when no event has been absorbed
    /// for it.
    ///
    /// `None` means "the hooks have said nothing about this Session" — which covers a
    /// Session started before the Integration was installed and a Session whose hook writes
    /// failed. It is never evidence that the Session is inactive (ADR-0002: an honest
    /// absence derives `Unknown`, never `Idle`).
    #[must_use]
    pub fn session(&self, card: &CardId) -> Option<&FoldedSession> {
        self.by_card.get(card)
    }

    /// Every Session the fold has seen under a supported harness, in `CardId` order.
    ///
    /// Deterministic order, with no domain meaning: card and Crypt order come from
    /// `TrackingState`, never from here. Sessions seen under an *unrecognized* harness are
    /// deliberately absent — they belong to no Card; see [`Self::unrecognized_programs`].
    pub fn sessions(&self) -> impl Iterator<Item = (&CardId, &FoldedSession)> {
        self.by_card.iter()
    }

    /// The **delivery watermark** (Q8 seq 3): every Session's greatest [`DeliveryIndex`] in this
    /// fold, by Card — what the shell captures once, after its initial backfill, and feeds back
    /// unchanged as [`TickSnapshot::delivery_watermark`](crate::reconcile::TickSnapshot::delivery_watermark).
    #[must_use]
    pub fn delivery_watermark(&self) -> BTreeMap<CardId, DeliveryIndex> {
        self.by_card
            .iter()
            .map(|(card, session)| (card.clone(), session.last_position))
            .collect()
    }

    /// This fold with every Session in `ids` taken out — borrowed untouched when the fold holds
    /// none of them, so the common tick pays nothing.
    ///
    /// `reconcile`'s, for the ids a harness's own store positively classified as not Sessions
    /// ([`HarnessObservation::non_sessions`](crate::ports::HarnessObservation::non_sessions)).
    /// Removing them from the fold, rather than skipping them at one call site, is what keeps a
    /// subagent's events from reaching *any* rule: they share their parent's pane, so a newer
    /// subagent `session.idle` would otherwise outclaim the parent on its own pane.
    pub(crate) fn without(&self, ids: &BTreeSet<CardId>) -> Cow<'_, Self> {
        if !ids.iter().any(|id| self.by_card.contains_key(id)) {
            return Cow::Borrowed(self);
        }
        Cow::Owned(Self {
            by_card: self
                .by_card
                .iter()
                .filter(|(card, _)| !ids.contains(*card))
                .map(|(card, folded)| (card.clone(), folded.clone()))
                .collect(),
            unrecognized_programs: self.unrecognized_programs.clone(),
        })
    }

    /// Sessions seen under a harness name this agentlemancer does not recognize, keyed by that
    /// raw name.
    ///
    /// The honest record of events that could not be attributed to any Card (No Silent
    /// Failures): empty is a positive claim that every absorbed event named a supported
    /// harness. Deliberately *not* folded state — attributing a transition to a harness we
    /// cannot identify is exactly the guess this fold refuses to make.
    #[must_use]
    pub const fn unrecognized_programs(&self) -> &BTreeMap<String, BTreeSet<SessionId>> {
        &self.unrecognized_programs
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ASK_USER_QUESTION_TOOL, DeliveryIndex, EventDetail, FoldedEvents, FoldedSession, HookEvent,
        HookEventKind, HookHarness, NotificationNote, TransitionKind,
    };
    use crate::domain::{CardId, HarnessKind, PaneId, SessionId, Timestamp};
    use proptest::prelude::*;
    use std::path::PathBuf;

    const CWD: &str = "/home/u/proj";

    fn card(harness: HarnessKind, session: &str) -> CardId {
        CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        }
    }

    /// One event with the boring fields filled in; the tests vary only what they are about.
    /// No note and no tool — the shape of every event written before those fields existed.
    fn event(harness: &str, session: &str, kind: &str, position: u64, at: i64) -> HookEvent {
        HookEvent {
            note: None,
            tool: None,
            harness: HookHarness::from_wire(harness),
            session: SessionId::new(session.to_owned()),
            kind: HookEventKind::from_wire(kind),
            cwd: PathBuf::from(CWD),
            pane: Some(PaneId::new(7)),
            at: Timestamp::new(at),
            position: DeliveryIndex::new(position),
            aborted: false,
            level: None,
        }
    }

    fn transition_of(folded: &FoldedEvents, card: &CardId) -> Option<TransitionKind> {
        folded
            .session(card)
            .and_then(FoldedSession::last_transition)
            .map(|transition| transition.kind)
    }

    #[test]
    fn an_empty_fold_claims_nothing_about_anyone() {
        let folded = FoldedEvents::new();

        assert_eq!(folded.sessions().count(), 0);
        assert!(folded.unrecognized_programs().is_empty());
        assert!(
            folded
                .session(&card(HarnessKind::ClaudeCode, "s1"))
                .is_none(),
            "absence of a Session is 'the hooks said nothing', not 'nothing happened'"
        );
    }

    #[test]
    fn every_transition_is_reachable_from_each_program_spelling_of_it() {
        for kind in [
            TransitionKind::Started,
            TransitionKind::PromptSubmitted,
            TransitionKind::ToolUsed,
            TransitionKind::AttentionRequested,
            TransitionKind::Finished,
            // ARC 14 (Q12): the new meanings, exercised in this same per-spelling loop.
            TransitionKind::TurnWorking,
            TransitionKind::TurnErrored,
            TransitionKind::Ended,
        ] {
            // Exhaustive, no `_` arm: a new meaning must be given its spellings here, and a
            // spelling added to `from_wire` without a test lands as a mismatch below.
            let spellings: &[&str] = match kind {
                TransitionKind::Started => &[
                    "SessionStart",
                    "session.created",
                    // ADR-0011: agentlemancer's own namespace, written by the generated TUI plugin
                    // for a Session that was *already running* when the plugin loaded.
                    "agentlemancer.session.attached",
                    // ARC 13: omp's own spellings.
                    "session_start",
                    "session_switch",
                ],
                TransitionKind::PromptSubmitted => &["UserPromptSubmit", "agent_start"],
                TransitionKind::AttentionRequested => &[
                    "Notification",
                    "permission.asked",
                    // ADR-0006: plan approval fires *this* and no Notification at all.
                    "PermissionRequest",
                    // ARC 13: omp's approval prompt.
                    "tool_approval_requested",
                    // ARC 14 (Q12): opencode's question edge.
                    "question.asked",
                ],
                TransitionKind::ToolUsed => &["PostToolUse", "tool_execution_end"],
                TransitionKind::Finished => &["Stop", "session.idle", "agent_end"],
                TransitionKind::Ended => &["SessionEnd", "session_shutdown"],
                TransitionKind::TurnWorking => &[
                    "session.status",
                    "permission.replied",
                    "question.replied",
                    "question.rejected",
                ],
                TransitionKind::TurnErrored => &["session.error"],
                // No spelling of its own: derived from `agentlemancer.session.attached` carrying
                // a level, so it has no name to round-trip (Q12).
                TransitionKind::LevelHydrated(_) => &[],
            };

            for spelling in spellings {
                let parsed = HookEventKind::from_wire(spelling);
                assert_eq!(parsed.transition(), Some(kind), "{spelling}");
                assert_eq!(
                    parsed.wire_name(),
                    *spelling,
                    "the program's own spelling round-trips verbatim"
                );
            }
        }
    }

    /// bugfix-2 (G2): the second maximum is the newest claim-bearing transition by
    /// position — a later level-less start or end never displaces it, an unrecognized kind
    /// never touches it, a newer claim replaces it whatever its stamp says, and a claim
    /// delivered late at an older position does not.
    #[test]
    fn the_second_maximum_is_the_newest_claim_bearing_transition_by_position() {
        use TransitionKind::{AttentionRequested, Ended, Finished, PromptSubmitted, Started};
        let id = card(HarnessKind::ClaudeCode, "s1");
        // (kind, position, stamp, newest transition, newest claim-bearing (kind, position))
        let steps = [
            ("SessionStart", 10, 1_000, Some(Started), None),
            (
                "UserPromptSubmit",
                20,
                2_000,
                Some(PromptSubmitted),
                Some((PromptSubmitted, 20)),
            ),
            ("Stop", 30, 3_000, Some(Finished), Some((Finished, 30))),
            (
                "SessionStart",
                40,
                4_000,
                Some(Started),
                Some((Finished, 30)),
            ),
            ("PreCompact", 50, 5_000, Some(Started), Some((Finished, 30))),
            ("SessionEnd", 60, 6_000, Some(Ended), Some((Finished, 30))),
            // Older stamp, newer position: position decides, as for `last_transition`.
            (
                "PermissionRequest",
                70,
                500,
                Some(AttentionRequested),
                Some((AttentionRequested, 70)),
            ),
            (
                "SessionStart",
                80,
                8_000,
                Some(Started),
                Some((AttentionRequested, 70)),
            ),
            // Delivered last, but at an older position: neither maximum moves.
            (
                "UserPromptSubmit",
                35,
                9_000,
                Some(Started),
                Some((AttentionRequested, 70)),
            ),
        ];
        let mut folded = FoldedEvents::new();
        for (kind, position, at, newest, claim_bearing) in steps {
            folded.absorb(event("claude-code", "s1", kind, position, at));
            let session = folded.session(&id);
            assert_eq!(
                transition_of(&folded, &id),
                newest,
                "newest transition after {kind}@{position}"
            );
            assert_eq!(
                session
                    .and_then(FoldedSession::last_claim_bearing)
                    .map(|transition| (transition.kind, transition.position)),
                claim_bearing.map(|(kind, position)| (kind, DeliveryIndex::new(position))),
                "newest claim-bearing transition after {kind}@{position}"
            );
        }
    }

    #[test]
    fn both_programs_spellings_fold_to_the_same_transition() {
        // opencode says `permission.asked` where Claude Code says `Notification`, and
        // `session.idle` where it says `Stop` (ADR-0002). reconcile must never have to know.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "attention", "Notification", 1, 1_000),
            event("opencode", "attention", "permission.asked", 1, 1_000),
            event("omp", "attention", "tool_approval_requested", 1, 1_000),
            event("claude-code", "finished", "Stop", 1, 1_000),
            event("opencode", "finished", "session.idle", 1, 1_000),
            event("omp", "finished", "agent_end", 1, 1_000),
        ]);

        for harness in HarnessKind::ALL {
            assert_eq!(
                transition_of(&folded, &card(harness, "attention")),
                Some(TransitionKind::AttentionRequested),
                "{harness:?}"
            );
            assert_eq!(
                transition_of(&folded, &card(harness, "finished")),
                Some(TransitionKind::Finished),
                "{harness:?}"
            );
        }
    }

    #[test]
    fn a_fresh_opencode_session_is_seen_from_its_start_event_alone() {
        // The bug this exists for: opencode's plugin reported only `permission.asked` and
        // `session.idle`, so a session the user had just started was invisible to agentlemancer
        // until the agent's *first reply*. `session.created` is the first thing that carries
        // the Session's id, cwd, and pane, so the Card exists from the start — running, and
        // quiet about what it is doing, which is all a start event may claim.
        let mut folded = FoldedEvents::new();
        folded.absorb(event("opencode", "ses_new", "session.created", 1, 1_000));

        let id = card(HarnessKind::Opencode, "ses_new");
        let session = folded.session(&id);

        assert!(
            session.is_some(),
            "the Session is known from its first event"
        );
        assert_eq!(
            transition_of(&folded, &id),
            Some(TransitionKind::Started),
            "opencode's `session.created` means what Claude Code's `SessionStart` means"
        );
        assert_eq!(
            session.map(FoldedSession::pane),
            Some(Some(PaneId::new(7))),
            "and it carries the pane the Session lives in, which is what links it to a Card"
        );
        assert_eq!(
            session.map(FoldedSession::cwd),
            Some(PathBuf::from(CWD).as_path()),
            "and the folder its Group comes from"
        );
    }

    #[test]
    fn an_opencode_start_after_an_idle_supersedes_it_exactly_as_claude_codes_does() {
        // A resumed Session: the previous run left a `session.idle`, and the new run's
        // `session.created` is newer, so the quiet claim must not survive it. Both programs'
        // spellings have to behave identically here, since `reconcile` only sees the meaning.
        for (harness, start, finish) in [
            (HarnessKind::Opencode, "session.created", "session.idle"),
            (HarnessKind::ClaudeCode, "SessionStart", "Stop"),
        ] {
            let mut folded = FoldedEvents::new();
            folded.absorb_all([
                event(harness.wire_name(), "s1", finish, 1, 1_000),
                event(harness.wire_name(), "s1", start, 2, 2_000),
            ]);

            assert_eq!(
                transition_of(&folded, &card(harness, "s1")),
                Some(TransitionKind::Started),
                "{harness:?}: the newest thing said is that it started again"
            );
        }
    }

    #[test]
    fn a_session_end_after_an_idle_is_the_unsuperseded_ended_that_lets_a_card_die() {
        // The shape `reconcile`'s Rule L2 defeat requires: the last transition is `Ended` and
        // nothing at all was delivered after it. Claude Code can spell this (`SessionEnd`);
        // opencode has no per-Session exit event to spell it with (see `TransitionKind::Ended`),
        // which is why an opencode Session that quit reaches Dead through absent liveness
        // evidence instead.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "Stop", 1, 1_000),
            event("claude-code", "s1", "SessionEnd", 2, 2_000),
        ]);

        let id = card(HarnessKind::ClaudeCode, "s1");
        let transition = folded.session(&id).and_then(FoldedSession::last_transition);

        assert_eq!(
            transition.map(|transition| transition.kind),
            Some(TransitionKind::Ended),
            "the exit outranks the idle that preceded it"
        );
        assert_eq!(
            transition.map(|transition| transition.position),
            folded.session(&id).map(FoldedSession::last_position),
            "and nothing was delivered after it, so the claim is unsuperseded"
        );
    }

    #[test]
    fn opencodes_teardown_event_names_no_session_and_so_bears_no_state() {
        // Researched 2026-08 against opencode's own schema: `global.disposed` and
        // `server.instance.disposed` are the events that fire when opencode goes away, and
        // neither carries a session id — `global.disposed`'s payload is empty and
        // `server.instance.disposed` carries only a directory. The generated plugin therefore
        // does not report them at all. Should one ever arrive (a newer agentlemancer, a hand-written
        // plugin), it must degrade to liveness-only rather than end somebody's Card.
        for raw in [
            "global.disposed",
            "server.instance.disposed",
            "session.deleted",
        ] {
            let kind = HookEventKind::from_wire(raw);

            assert_eq!(
                kind,
                HookEventKind::Unrecognized {
                    raw: raw.to_owned()
                }
            );
            assert_eq!(
                kind.transition(),
                None,
                "{raw:?} names no Session, so it may never end one"
            );
        }
    }

    #[test]
    fn a_notification_that_is_the_idle_nag_ends_idle_rather_than_waiting() {
        // The bug this exists for: Claude Code fires `Notification` both for a permission
        // prompt and for the "waiting for your input" nag it sends at an inattentive user, and
        // reading the second as an attention claim left the Card `Waiting` for the whole
        // attention window while the agent sat at its prompt.
        for note in [
            "idle_prompt",
            "  idle_prompt  ",
            "Claude is waiting for your input",
            "CLAUDE IS WAITING FOR YOUR INPUT",
        ] {
            let mut folded = FoldedEvents::new();
            folded.absorb(HookEvent {
                note: Some(note.to_owned()),
                ..event("claude-code", "s1", "Notification", 1, 1_000)
            });

            assert_eq!(
                transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
                Some(TransitionKind::Finished),
                "{note:?} says the agent needs nobody — exactly what a Stop says"
            );
        }
    }

    #[test]
    fn a_notification_that_is_not_positively_the_idle_nag_still_claims_attention() {
        // Honesty first: only a *recognized* idle nag may quiet a card. A permission prompt, a
        // notification type this agentlemancer has never heard of, prose that says nothing we know,
        // and an empty note all keep the behaviour that existed before notes.
        for note in [
            "permission_prompt",
            "Claude needs your permission to use Bash",
            "auth_success",
            "agent_needs_input",
            "something a newer Claude Code invented",
            "",
        ] {
            let mut folded = FoldedEvents::new();
            folded.absorb(HookEvent {
                note: Some(note.to_owned()),
                ..event("claude-code", "s1", "Notification", 1, 1_000)
            });

            assert_eq!(
                transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
                Some(TransitionKind::AttentionRequested),
                "{note:?} was not positively recognized, so nobody may be un-summoned"
            );
        }
    }

    #[test]
    fn a_notification_with_no_note_at_all_claims_attention_exactly_as_it_always_did() {
        // Backward compatibility, and the reason `v` stays 1: every event file written before
        // the note existed — and every hook of a harness that has none — folds unchanged.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "Notification", 1, 1_000),
            event("opencode", "s1", "permission.asked", 1, 1_000),
            event("omp", "s1", "tool_approval_requested", 1, 1_000),
        ]);

        for harness in HarnessKind::ALL {
            assert_eq!(
                transition_of(&folded, &card(harness, "s1")),
                Some(TransitionKind::AttentionRequested),
                "{harness:?}"
            );
        }
    }

    #[test]
    fn a_note_changes_nothing_for_any_kind_but_notification() {
        // The note is read for exactly one kind. A `Stop` that somehow carried an idle note,
        // or a `UserPromptSubmit` carrying a permission one, must mean what its kind means.
        for (kind, expected) in [
            ("SessionStart", TransitionKind::Started),
            ("UserPromptSubmit", TransitionKind::PromptSubmitted),
            ("Stop", TransitionKind::Finished),
            ("SessionEnd", TransitionKind::Ended),
            ("permission.asked", TransitionKind::AttentionRequested),
            ("session.idle", TransitionKind::Finished),
            ("session.created", TransitionKind::Started),
        ] {
            for note in ["idle_prompt", "permission_prompt"] {
                let parsed = HookEventKind::from_wire(kind);

                assert_eq!(
                    parsed.transition_with_detail(EventDetail {
                        note: Some(note),
                        tool: None,
                        aborted: false,
                        level: None,
                    }),
                    Some(expected),
                    "{kind} carrying {note:?}"
                );
            }
        }

        assert_eq!(
            HookEventKind::from_wire("PreCompact").transition_with_detail(EventDetail {
                note: Some("idle_prompt"),
                tool: None,
                aborted: false,
                level: None,
            }),
            None,
            "and a kind we cannot read bears no state, note or not"
        );
    }

    #[test]
    fn a_note_is_classified_in_exactly_one_place_and_the_classification_is_total() {
        // `NotificationNote` is the only place a note's text is interpreted; both of its
        // variants are reachable, and every input lands on one of them.
        assert_eq!(
            NotificationNote::classify(Some(NotificationNote::IDLE_PROMPT_TYPE)),
            NotificationNote::IdlePrompt
        );
        assert_eq!(
            NotificationNote::classify(Some(NotificationNote::IDLE_PROMPT_MESSAGE)),
            NotificationNote::IdlePrompt
        );
        assert_eq!(
            NotificationNote::classify(None),
            NotificationNote::AttentionRequest,
            "an absent note is never a positive recognition"
        );
        assert_eq!(
            NotificationNote::classify(Some("idle")),
            NotificationNote::AttentionRequest,
            "a near-miss on the wire value is something else, not a typo to forgive"
        );

        for note in [
            NotificationNote::IdlePrompt,
            NotificationNote::AttentionRequest,
        ] {
            // Exhaustive, no `_` arm: a new classification must be given its meaning here.
            let expected = match note {
                NotificationNote::IdlePrompt => TransitionKind::Finished,
                NotificationNote::AttentionRequest => TransitionKind::AttentionRequested,
            };
            assert_eq!(note.transition(), expected, "{note:?}");
        }
    }

    #[test]
    fn the_known_idle_wording_is_recognized_however_it_is_cased() {
        // The exact sentence Claude Code sends, module docs' own example — anchored, not
        // merely contained, but still case-insensitive.
        assert_eq!(
            NotificationNote::classify(Some("Claude is waiting for your input")),
            NotificationNote::IdlePrompt
        );
        assert_eq!(
            NotificationNote::classify(Some("  Claude is waiting for your input  ")),
            NotificationNote::IdlePrompt,
            "surrounding whitespace must not defeat the anchor"
        );
    }

    #[test]
    fn a_message_that_only_mentions_the_idle_phrase_mid_sentence_stays_an_attention_claim() {
        // FIX regression: the idle wording is anchored to the *start* of the note, never
        // matched as a substring anywhere within it. A hypothetical permission-style message
        // that happens to contain the same words later in the sentence must never be demoted
        // to Idle — that would hide a prompt that genuinely needs a human, the one direction
        // `NotificationNote`'s own doc comment says this classifier must never take.
        assert_eq!(
            NotificationNote::classify(Some(
                "Claude needs your permission to run a command; it is not waiting for your \
                 input on anything else"
            )),
            NotificationNote::AttentionRequest,
            "contains the idle phrase mid-sentence, but does not start with it"
        );
    }

    #[test]
    fn the_heartbeat_and_the_two_new_waiting_spellings_mean_what_adr_0006_says() {
        // The three hooks ADR-0006 installs, at the seam where their meaning is decided.
        let mut folded = FoldedEvents::new();
        folded.absorb(event("claude-code", "beat", "PostToolUse", 1, 1_000));
        folded.absorb(event(
            "claude-code",
            "permission",
            "PermissionRequest",
            1,
            1_000,
        ));

        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "beat")),
            Some(TransitionKind::ToolUsed),
            "a completed tool call is the heartbeat that says the agent was working just then"
        );
        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "permission")),
            Some(TransitionKind::AttentionRequested),
            "plan approval fires PermissionRequest and no Notification at all"
        );
    }

    #[test]
    fn a_pre_tool_use_claims_attention_only_for_the_questionnaire() {
        // Positive recognition only, on the tool name — the honesty rule this module is built
        // on. An unmatched `PreToolUse` (a hand-edited config, a future install shape) must
        // degrade to liveness-only noise, never to a `Waiting` fabricated for every tool call.
        for (tool, expected) in [
            (
                Some(ASK_USER_QUESTION_TOOL),
                Some(TransitionKind::AttentionRequested),
            ),
            (Some("Bash"), None),
            (Some("askuserquestion"), None),
            (Some(""), None),
            (None, None),
        ] {
            let mut folded = FoldedEvents::new();
            folded.absorb(HookEvent {
                tool: tool.map(str::to_owned),
                ..event("claude-code", "s1", "PreToolUse", 1, 1_000)
            });

            assert_eq!(
                transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
                expected,
                "PreToolUse naming {tool:?}"
            );
        }
    }

    #[test]
    fn a_tool_is_read_for_no_kind_but_pre_tool_use() {
        // The tool field is scoped exactly like the note: one kind reads it, and no other kind's
        // meaning can be moved by it.
        for kind in ["Stop", "UserPromptSubmit", "PostToolUse", "Notification"] {
            let parsed = HookEventKind::from_wire(kind);

            assert_eq!(
                parsed.transition_with_detail(EventDetail {
                    note: None,
                    tool: Some(ASK_USER_QUESTION_TOOL),
                    aborted: false,
                    level: None,
                }),
                parsed.transition(),
                "{kind} carrying a tool name must mean what its kind means"
            );
        }
    }

    #[test]
    fn a_line_one_of_a_new_generation_outranks_a_high_line_of_the_old_one() {
        // Rotation (ADR-0006): line numbers restart in each generation, so a fresh line 1 must
        // beat line 7 000 in the archive. Ordering by the line alone would freeze a rotated
        // Session's Card on its last pre-rotation transition forever.
        let mut folded = FoldedEvents::new();
        folded.absorb(HookEvent {
            position: DeliveryIndex::at(0, 7_000),
            ..event("claude-code", "s1", "UserPromptSubmit", 1, 1_000)
        });
        folded.absorb(HookEvent {
            position: DeliveryIndex::at(1, 1),
            ..event("claude-code", "s1", "Stop", 1, 2_000)
        });

        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
            Some(TransitionKind::Finished),
            "the newest generation is the newest news"
        );
        assert!(
            DeliveryIndex::at(1, 1) > DeliveryIndex::at(0, 7_000),
            "generation orders first, and the halves are readable separately"
        );
        assert_eq!(DeliveryIndex::new(4), DeliveryIndex::at(0, 4));
        assert_eq!(DeliveryIndex::at(2, 4).generation(), 2);
        assert_eq!(DeliveryIndex::at(2, 4).as_u64(), 4);
    }

    #[test]
    fn a_spawn_run_orders_its_lines_by_pid_and_a_line_in_none_keeps_line_order() {
        // ADR-0039: `(generation, head_line, offset, line)`. A line in no run is its own head
        // with offset 0, so `at` means exactly what it meant before the run existed.
        assert_eq!(
            DeliveryIndex::at(3, 9),
            DeliveryIndex::in_spawn_run(3, 9, 0, 9)
        );
        // Line 3 (pid head − 1) sorts before the head, line 2 (head + 1) after line 3.
        let head = DeliveryIndex::in_spawn_run(0, 1, 0, 1);
        let later_pid = DeliveryIndex::in_spawn_run(0, 1, 1, 2);
        let earlier_pid = DeliveryIndex::in_spawn_run(0, 1, -1, 3);
        assert!(earlier_pid < head && head < later_pid);
        // A repeated pid inside one run: the line breaks the tie.
        assert!(DeliveryIndex::in_spawn_run(0, 1, 1, 2) < DeliveryIndex::in_spawn_run(0, 1, 1, 4));
        // Every line of a later run, and of a later generation, sorts after the whole run.
        assert!(later_pid < DeliveryIndex::at(0, 4));
        assert!(DeliveryIndex::in_spawn_run(0, 4, -500, 5) > later_pid);
        assert!(DeliveryIndex::at(1, 1) > DeliveryIndex::in_spawn_run(0, 1, 1_000, 900));
        assert_eq!(
            earlier_pid.as_u64(),
            3,
            "the line stays readable on its own"
        );

        // The fold's newest event is the run's highest pid, whatever line it sits on.
        let mut folded = FoldedEvents::new();
        for position in [head, later_pid, earlier_pid] {
            folded.absorb(HookEvent {
                position,
                ..event("claude-code", "s1", "UserPromptSubmit", 1, 1_000)
            });
        }
        assert_eq!(
            folded
                .session(&card(HarnessKind::ClaudeCode, "s1"))
                .map(FoldedSession::last_position),
            Some(later_pid)
        );
    }

    #[test]
    fn a_drifted_kind_spelling_is_unrecognized_not_coerced() {
        // Exact match only: no trimming, no case folding. A near-miss must degrade visibly,
        // because coercing it would claim a transition that never happened.
        for raw in [
            "",
            "stop",
            "STOP",
            " Stop",
            "Stop ",
            "session.Idle",
            "permission.denied",
            "Compact",
        ] {
            let kind = HookEventKind::from_wire(raw);

            assert_eq!(
                kind,
                HookEventKind::Unrecognized {
                    raw: raw.to_owned()
                }
            );
            assert_eq!(kind.transition(), None, "{raw:?} must bear no state");
            assert_eq!(
                kind.wire_name(),
                raw,
                "the raw spelling survives for the report"
            );
        }
    }

    /// ADR-0011's fold contract, pinned where it can be broken: the door's own spelling means
    /// "was already running", which is `Started`, which is *not a state*.
    #[test]
    fn the_tui_plugins_attached_spelling_is_started_and_is_told_apart_from_created() {
        let attached = HookEventKind::from_wire("agentlemancer.session.attached");
        let created = HookEventKind::from_wire("session.created");

        assert_eq!(attached, HookEventKind::SessionAttached);
        assert_eq!(
            attached.transition(),
            Some(TransitionKind::Started),
            "identity, a pane and liveness at that instant — and reconcile maps Started to no \
             Claim at all, so the Card stays Unknown until a real transition speaks"
        );
        assert_eq!(
            attached.transition(),
            created.transition(),
            "one meaning: reconcile weighs meanings, never spellings"
        );
        assert_ne!(
            attached, created,
            "two spellings: \"was just created\" and \"was already running\" must stay tellable \
             apart in the event log and in doctor"
        );
        // ONE-WAY DOOR: this literal is what installed TUI plugins emit.
        assert_eq!(attached.wire_name(), "agentlemancer.session.attached");
    }

    /// The namespace claim itself. The spelling is ours, not opencode's, so an event opencode adds
    /// later cannot collide with it and the name cannot be read as a lie about where it came
    /// from.
    #[test]
    fn the_attached_spelling_is_in_our_own_namespace_and_nothing_near_it_is_coerced() {
        assert!(
            HookEventKind::SessionAttached
                .wire_name()
                .starts_with("agentlemancer."),
            "a name opencode's event bus does not publish and never will"
        );
        for near_miss in [
            "session.attached",
            "agentlemancer.session.resumed",
            "agentlemancer.session.attach",
            "Agentlemancer.Session.Attached",
            // The spelling before the rename: an event file still carrying it reads as
            // `Unrecognized`, never as an attach.
            "agent.session.attached",
        ] {
            assert_eq!(
                HookEventKind::from_wire(near_miss),
                HookEventKind::Unrecognized {
                    raw: near_miss.to_owned()
                },
                "{near_miss:?} must degrade visibly rather than claim the door's meaning"
            );
        }
    }

    #[test]
    fn an_unrecognized_kind_is_liveness_only_and_never_a_transition() {
        let mut folded = FoldedEvents::new();
        folded.absorb(event("claude-code", "s1", "PreCompact", 1, 1_000));

        let id = card(HarnessKind::ClaudeCode, "s1");
        let session = folded.session(&id);

        assert!(
            session.is_some(),
            "the Session was seen: hooks are firing for it"
        );
        assert_eq!(
            transition_of(&folded, &id),
            None,
            "a kind we cannot read supports no state claim"
        );
        assert_eq!(
            session.map(FoldedSession::last_position),
            Some(DeliveryIndex::new(1)),
            "it still moves the Session's delivery position"
        );
        assert_eq!(
            session.map(FoldedSession::last_seen_at),
            Some(Timestamp::new(1_000))
        );
    }

    #[test]
    fn an_unrecognized_kind_does_not_erase_an_earlier_transition() {
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "Stop", 1, 1_000),
            event("claude-code", "s1", "PreCompact", 2, 2_000),
        ]);

        let id = card(HarnessKind::ClaudeCode, "s1");

        assert_eq!(
            transition_of(&folded, &id),
            Some(TransitionKind::Finished),
            "the last thing we could read is still the last thing we know"
        );
        assert_eq!(
            folded.session(&id).map(FoldedSession::last_position),
            Some(DeliveryIndex::new(2)),
            "the location facts move to the newer line"
        );
        assert_eq!(
            folded
                .session(&id)
                .map(|session| session.unrecognized_after(DeliveryIndex::new(1))),
            Some(true),
            "and reconcile can see that something unreadable came after it"
        );
    }

    /// ADR-0039 decision 1: a recognized kind that bears no state moves the location facts but
    /// never sits "after" a claim — only an unrecognized kind does, and it stays after the claim
    /// whatever recognized lines follow, in any absorption order.
    #[test]
    fn only_an_unrecognized_kind_sits_after_a_claim() {
        let mut start = event("omp", "s1", "tool_execution_start", 2, 2_000);
        start.tool = Some("bash".to_owned());
        let id = card(HarnessKind::Omp, "s1");

        let mut recognized = FoldedEvents::new();
        recognized.absorb_all([event("omp", "s1", "agent_start", 1, 1_000), start.clone()]);
        let session = recognized.session(&id);
        assert_eq!(
            session.map(FoldedSession::last_position),
            Some(DeliveryIndex::new(2))
        );
        assert_eq!(
            session.map(|session| session.unrecognized_after(DeliveryIndex::new(1))),
            Some(false),
            "a non-ask tool start is recognized and stateless; it supersedes nothing"
        );

        let lines = [
            event("omp", "s1", "agent_start", 1, 1_000),
            event("omp", "s1", "pre_compaction", 2, 2_000),
            {
                let mut later = start;
                later.position = DeliveryIndex::new(3);
                later
            },
        ];
        for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
            let mut folded = FoldedEvents::new();
            folded.absorb_all(order.map(|index| lines[index].clone()));
            let session = folded.session(&id);
            assert_eq!(
                session.map(|session| session.unrecognized_after(DeliveryIndex::new(1))),
                Some(true),
                "{order:?}: an unrecognized kind after the claim, a recognized one after that"
            );
            assert_eq!(
                session.map(|session| session.unrecognized_after(DeliveryIndex::new(2))),
                Some(false),
                "{order:?}: nothing unreadable after the unreadable line itself"
            );
        }
    }

    /// The newest unrecognized position is kept, not the first: an unreadable line on each side
    /// of a claim still sits after it, in every absorption order and on a replay.
    #[test]
    fn the_newest_unrecognized_kind_is_the_one_kept() {
        let id = card(HarnessKind::Omp, "s1");
        let lines = [
            event("omp", "s1", "pre_compaction", 1, 1_000),
            event("omp", "s1", "agent_start", 2, 2_000),
            event("omp", "s1", "pre_compaction", 3, 3_000),
        ];
        for order in [[0, 1, 2], [2, 1, 0], [1, 0, 2], [2, 0, 1]] {
            let mut folded = FoldedEvents::new();
            folded.absorb_all(order.map(|index| lines[index].clone()));
            // A replay of the whole file re-delivers every line at its own position.
            folded.absorb_all(lines.clone());
            assert_eq!(
                folded
                    .session(&id)
                    .map(|session| session.unrecognized_after(DeliveryIndex::new(2))),
                Some(true),
                "{order:?}: line 3 is unreadable and after the claim at line 2"
            );
        }
    }

    #[test]
    fn delivery_position_orders_events_and_a_skewed_clock_cannot_invert_them() {
        // The reporter's clock jumped backwards between the two lines: `at` says the Stop is
        // newer, line order says the Notification is. Line order is authoritative — deriving
        // Idle here would be the cardinal sin.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "Stop", 1, 9_000),
            event("claude-code", "s1", "Notification", 2, 1_000),
        ]);

        let id = card(HarnessKind::ClaudeCode, "s1");

        assert_eq!(
            transition_of(&folded, &id),
            Some(TransitionKind::AttentionRequested)
        );
        assert_eq!(
            folded
                .session(&id)
                .and_then(FoldedSession::last_transition)
                .map(|transition| transition.at),
            Some(Timestamp::new(1_000)),
            "the stamp is carried as read, skew and all — freshness is reconcile's arithmetic"
        );
    }

    #[test]
    fn a_gap_in_delivery_positions_is_normal_and_orders_the_same() {
        // Lines the log had to skip consume line numbers, so gaps are expected: only the
        // relative order matters.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "UserPromptSubmit", 3, 1_000),
            event("claude-code", "s1", "Stop", 17, 1_000),
        ]);

        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
            Some(TransitionKind::Finished)
        );
    }

    #[test]
    fn duplicate_delivery_absorbs_into_the_same_value() {
        let events = [
            event("claude-code", "s1", "UserPromptSubmit", 1, 1_000),
            event("claude-code", "s1", "Stop", 2, 2_000),
        ];

        let mut once = FoldedEvents::new();
        once.absorb_all(events.clone());

        let mut replayed = FoldedEvents::new();
        replayed.absorb_all(events.clone());
        replayed.absorb_all(events);

        assert_eq!(once, replayed, "at-least-once delivery must be invisible");
    }

    #[test]
    fn sessions_are_isolated_from_each_other_and_across_programs() {
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s1", "Stop", 1, 1_000),
            event("claude-code", "s2", "UserPromptSubmit", 1, 1_000),
            event("opencode", "s1", "Notification", 1, 1_000),
        ]);

        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
            Some(TransitionKind::Finished)
        );
        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "s2")),
            Some(TransitionKind::PromptSubmitted)
        );
        assert_eq!(
            transition_of(&folded, &card(HarnessKind::Opencode, "s1")),
            Some(TransitionKind::AttentionRequested),
            "session ids collide across programs; the Card is program-qualified"
        );
        assert_eq!(folded.sessions().count(), 3);
    }

    #[test]
    fn positions_of_one_session_never_order_another() {
        // Two Sessions are two files. `s2`'s much higher positions must not make `s1`'s
        // second event look superseded.
        let mut folded = FoldedEvents::new();
        folded.absorb_all([
            event("claude-code", "s2", "Stop", 99, 1_000),
            event("claude-code", "s1", "Stop", 1, 1_000),
            event("claude-code", "s1", "Notification", 2, 1_000),
        ]);

        assert_eq!(
            transition_of(&folded, &card(HarnessKind::ClaudeCode, "s1")),
            Some(TransitionKind::AttentionRequested)
        );
    }

    #[test]
    fn an_unrecognized_program_is_recorded_rather_than_attributed_or_dropped() {
        let mut folded = FoldedEvents::new();
        folded.absorb(event("claude-next", "s1", "Stop", 1, 1_000));

        assert_eq!(
            folded.sessions().count(),
            0,
            "it belongs to no Card: attributing it would be a guess about which program"
        );
        assert_eq!(
            folded
                .unrecognized_programs()
                .get("claude-next")
                .map(|sessions| sessions.contains(&SessionId::new("s1".to_owned()))),
            Some(true),
            "but the degradation is visible, with the raw name to teach"
        );
    }

    #[test]
    fn the_newest_event_supplies_the_location_verbatim_including_an_absent_pane() {
        let mut folded = FoldedEvents::new();
        folded.absorb(HookEvent {
            pane: Some(PaneId::new(3)),
            ..event("claude-code", "s1", "SessionStart", 1, 1_000)
        });
        folded.absorb(HookEvent {
            cwd: PathBuf::from("/home/u/moved"),
            pane: None,
            ..event("claude-code", "s1", "Stop", 2, 2_000)
        });

        let id = card(HarnessKind::ClaudeCode, "s1");
        let session = folded.session(&id);

        assert_eq!(
            session.map(FoldedSession::cwd),
            Some(PathBuf::from("/home/u/moved").as_path())
        );
        assert_eq!(
            session.map(FoldedSession::pane),
            Some(None),
            "no fallback to the older pane: a wrong pane is worse than an honest absence"
        );
    }

    /// A small universe of events: enough distinct programs, Sessions, kinds, and positions
    /// to collide on all of them, including unrecognized programs and kinds, hostile clock
    /// stamps, and two events claiming one position.
    fn hook_event() -> impl Strategy<Value = HookEvent> {
        (
            prop_oneof![
                Just("claude-code"),
                Just("opencode"),
                Just("claude-next"),
                Just(""),
            ],
            prop_oneof![Just("s1"), Just("s2")],
            prop_oneof![
                Just("SessionStart"),
                Just("UserPromptSubmit"),
                Just("Notification"),
                Just("Stop"),
                Just("SessionEnd"),
                Just("permission.asked"),
                Just("session.idle"),
                Just("session.created"),
                Just("PostToolUse"),
                Just("PreToolUse"),
                Just("PermissionRequest"),
                Just("PreCompact"),
                Just(""),
            ],
            0_u64..4,
            any::<i64>(),
            proptest::option::of(0_u64..3),
            prop_oneof![Just("/home/u/proj"), Just("/home/u/other")],
            // Every shape of note: absent (an old event file), the idle nag, a permission
            // prompt, prose, and a spelling nobody recognizes.
            prop_oneof![
                Just(None),
                Just(Some("idle_prompt")),
                Just(Some("permission_prompt")),
                Just(Some("Claude is waiting for your input")),
                Just(Some("something new")),
            ],
            // Every shape of tool: absent (an old event file, or a kind that names none), the
            // questionnaire, and an ordinary tool.
            prop_oneof![
                Just(None),
                Just(Some("AskUserQuestion")),
                Just(Some("Bash")),
            ],
            // Two generations, so a rotation's ordering is inside the invariant rather than
            // beside it (ADR-0006).
            0_u64..2,
        )
            .prop_map(
                |(harness, session, kind, position, at, pane, cwd, note, tool, generation)| {
                    HookEvent {
                        harness: HookHarness::from_wire(harness),
                        session: SessionId::new(session.to_owned()),
                        kind: HookEventKind::from_wire(kind),
                        cwd: PathBuf::from(cwd),
                        pane: pane.map(PaneId::new),
                        at: Timestamp::new(at),
                        position: DeliveryIndex::at(generation, position),
                        note: note.map(str::to_owned),
                        tool: tool.map(str::to_owned),
                        aborted: false,
                        level: None,
                    }
                },
            )
    }

    fn events() -> impl Strategy<Value = Vec<HookEvent>> {
        proptest::collection::vec(hook_event(), 0..8)
    }

    /// The same events twice: once in generation order, once permuted with some of them
    /// duplicated — the shape at-least-once delivery actually produces.
    fn events_and_a_permuted_duplicated_variant()
    -> impl Strategy<Value = (Vec<HookEvent>, Vec<HookEvent>)> {
        (
            proptest::collection::vec(hook_event(), 1..8),
            proptest::collection::vec(any::<proptest::sample::Index>(), 0..6),
        )
            .prop_flat_map(|(original, picks)| {
                let mut variant = original.clone();
                for pick in &picks {
                    variant.push(pick.get(&original).clone());
                }
                (Just(original), Just(variant).prop_shuffle())
            })
    }

    proptest! {
        /// The headline invariant: the fold is a function of the *set* of events.
        #[test]
        fn any_permutation_and_duplication_folds_to_the_same_value(
            (original, variant) in events_and_a_permuted_duplicated_variant(),
        ) {
            let mut reference = FoldedEvents::new();
            reference.absorb_all(original);

            let mut replayed = FoldedEvents::new();
            replayed.absorb_all(variant);

            prop_assert_eq!(reference, replayed);
        }

        /// A batch is a convenience, never a different fold.
        #[test]
        fn absorb_all_equals_absorbing_one_at_a_time(batch in events()) {
            let mut batched = FoldedEvents::new();
            batched.absorb_all(batch.clone());

            let mut sequential = FoldedEvents::new();
            for event in batch {
                sequential.absorb(event);
            }

            prop_assert_eq!(batched, sequential);
        }

        /// Startup backfill followed by live deliveries equals having had it all at once —
        /// what makes `reconcile` a function of total inputs while the log is read
        /// incrementally.
        #[test]
        fn backfill_then_live_equals_all_at_once(
            all in events(),
            split in any::<proptest::sample::Index>(),
        ) {
            let cut = split.index(all.len() + 1);
            let (backfill, live) = all.split_at(cut);

            let mut at_once = FoldedEvents::new();
            at_once.absorb_all(all.clone());

            let mut incremental = FoldedEvents::new();
            incremental.absorb_all(backfill.to_vec());
            incremental.absorb_all(live.to_vec());

            prop_assert_eq!(at_once, incremental);
        }
    }
}
