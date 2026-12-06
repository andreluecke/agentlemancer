//! Which **Session** is living in one `WezTerm` pane, right now — the question `gentle raise
//! <pane-id>` points at (wave 28).
//!
//! # Why this is its own decision, and why it is here
//!
//! `reconcile` answers the opposite question: given a Session, where is it? It answers it for
//! every **Raised** Session at once, and it is allowed to weigh remembered claims, freshness, and
//! spawn receipts to do so. This module answers "given a *pane*, whose is it?" for a Session that
//! may well not be Raised — the Session the user is pointing at precisely *because* it has no Card
//! — so none of `reconcile`'s per-Card machinery applies. It is a decision, not wiring, so it is
//! in the pure core and not in the binary (ARCHITECTURE.md "Shape", `ADR-0003`).
//!
//! # Observation only, this instant, or an honest refusal
//!
//! [`session_in_pane`] reads exactly three things out of the tick it is handed: the pane's own
//! `tty`, the processes on that tty, and the two channels by which a running process can name its
//! Session. It consults **nothing remembered** — no hook event, no `TrackingState`, no spawn
//! receipt. A pane is a place; who is in it is a fact about this second, and a memory of who was
//! there is exactly the kind of evidence that put a Card's pane six hours in the past
//! (`ADR-0002`'s 2026-08-10 "a dead C-hook claim does not vote").
//!
//! The two channels, both already produced by the ordinary tick:
//!
//! 1. **The process's own command line** — [`ProcessObservation::names_session`], filled by
//!    `agentlemancer::gather` from the adapter that would have written it there. This is opencode's
//!    channel (`opencode --session <id>`, `ADR-0002`'s 2026-08-09 addendum), omp's
//!    (`omp --resume <id>`, or omp's per-terminal breadcrumb when its argv names nothing —
//!    ADR-0028, overridden by the open-file proof), and, deliberately, never Claude Code's: a
//!    resumed Claude Code Session forks a new id, so the id on its command line names the
//!    *predecessor*.
//! 2. **The harness's own pid→Session record** — a [`SessionSignal`](crate::ports::SessionSignal) whose source is
//!    [`SignalSource::StatusFile`] and whose evidence is [`Evidence::Process`], matched on the pid
//!    of a process this tick actually saw on this pane's tty. Today exactly one harness fills it:
//!    Claude Code's `~/.claude/sessions/<pid>.json`, whose `sessionId` field
//!    `agentlemancer_agents::claude_code` already reads and republishes as this signal. Nothing here
//!    re-reads that file, or knows its name — the channel is the signal shape, so a second harness
//!    that starts naming pids gets the same treatment for free, and a harness that stops naming
//!    them degrades to [`PaneIdentity::Unnamed`] rather than to a guess.
//!
//! A pid-named Session is only ever accepted for a pid **this tick observed running on this pane's
//! tty**, which is what keeps a status file that outlived its process (`ports::Pid`: they always
//! do) from identifying anybody. The residual is named rather than hidden: a recycled pid, now
//! belonging to a *different* Session of the same harness, whose stale status file has not been
//! rewritten. That is the ordinary weakness of every pid-keyed record; it is bounded here by the
//! Catalog check below and by the gesture being one the user makes at one pane they are looking at.
//!
//! # The Catalog check, and why an identity nobody holds is refused rather than Raised
//!
//! A resolved id is accepted only when some Harness **listed that Session this tick**. This
//! is `ADR-0002`'s guard 2 ("a session id matching no Catalog Session contributes nothing") applied
//! to a gesture that would otherwise write: `plan::plan_raise` takes the id on the caller's word
//! and would happily record a Card for a Session no harness holds — a ghost, in the store, forever.
//! When the harness's own store could not be read this tick the refusal says *that* instead
//! ([`PaneIdentity::StoreUnreadable`]), because "opencode's database was locked for a moment" and
//! "there is no such Session" are different claims and only one of them is worth retrying.

use std::fmt;

use crate::domain::{CardId, HarnessKind, PaneId};
use crate::lexicon::Words;
use crate::ports::{Evidence, HarnessReach, Pid, ProcessObservation, SignalSource, TtyName};
use crate::reconcile::{PortReach, TickSnapshot};

/// One agent process seen in a pane: what harness it is, and which process it was.
///
/// Owned and harness-qualified, so a refusal can name the thing the user is looking at
/// ("the opencode in pane 12, pid 4711") without the caller re-deriving it from the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInPane {
    /// Which Harness this process is, as the shell attributed it.
    pub harness: HarnessKind,
    /// The process id, exactly as the process table reported it this tick.
    pub pid: Pid,
}

/// What one pane could be said to hold, this instant — one Session, or exactly why not.
///
/// Closed and matched exhaustively at every call site: each refusal names something different that
/// the user can *do*, and collapsing two of them into "could not identify" would be the shrug this
/// project's error rules forbid (PRINCIPLES.md, "Errors Are Written for Agents").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneIdentity {
    /// Exactly one Session is named by exactly one harness running in that pane, and some
    /// harness's Catalog holds it.
    Identified {
        /// The Session, harness-qualified — the id [`Intent::Raise`] is emitted with.
        ///
        /// [`Intent::Raise`]: crate::plan::Intent::Raise
        session: CardId,
        /// The process that named it. When more than one process on the tty named the *same*
        /// Session (one Session, two bodies on one tty — a shape `reconcile` badges Contested),
        /// this is the lowest such pid, chosen for determinism and for nothing else.
        pid: Pid,
    },
    /// The mux could not be read this tick, so the pane list is not a list of the panes that
    /// exist. Retriable, and emphatically not [`Self::NoSuchPane`].
    PanesUnreadable,
    /// The mux answered, and no pane with that id is in its listing.
    NoSuchPane {
        /// The id that was asked about.
        pane: PaneId,
    },
    /// The listing carried that pane id more than once, disagreeing about its tty. A
    /// contradictory identity supports no claim (`reconcile`'s own determinism rule), and this is
    /// the one place it could otherwise aim a write.
    ContradictoryPane {
        /// The id that was asked about.
        pane: PaneId,
    },
    /// The pane exists and the mux reported no tty for it, so its processes are unknowable.
    NoTty {
        /// The id that was asked about.
        pane: PaneId,
    },
    /// The process table could not be read this tick. Retriable; says nothing about the pane.
    ProcessesUnreadable,
    /// The pane's tty carries no process this pass attributed to a supported Harness.
    NoAgentProcess {
        /// Whether one of the processes there forwards terminal sessions (`tmux`, `screen`,
        /// `ssh`). It changes nothing about the answer and everything about the remedy: the agent
        /// may be perfectly alive on a pty inside that multiplexer, which this pane's tty cannot
        /// see (`reconcile`'s Rule L2 carve-out).
        forwards_sessions: bool,
    },
    /// There are agent processes there, and not one of them names a Session.
    ///
    /// The ordinary opencode case, and the reason this refusal has to teach rather than merely
    /// decline: an `opencode` started bare has no Session at all until the user's first message
    /// (`ADR-0002`'s 2026-08-10 store probe), and nothing it writes before then would name one.
    Unnamed {
        /// Every agent process on that tty, in ascending pid order. Never empty.
        agents: Vec<AgentInPane>,
    },
    /// More than one Session is named in that one pane. Nothing is chosen between them — the same
    /// ruling Rule C makes for a Contested Card, for the same reason.
    Ambiguous {
        /// The Sessions named there, deduplicated and in a stable order. Always at least two.
        sessions: Vec<CardId>,
    },
    /// A Session was named, and the harness that owns it could not be read this tick, so the
    /// Catalog cannot confirm it exists. Retriable — a locked `SQLite` file is a moment, not a
    /// verdict.
    StoreUnreadable {
        /// The Session that was named.
        session: CardId,
    },
    /// A Session was named, its harness's store *was* read, and that store does not hold it.
    /// Raising it would mint a Card for a Session no harness has (`ADR-0002`'s guard 2).
    NotInCatalog {
        /// The Session that was named.
        session: CardId,
    },
}

impl PaneIdentity {
    /// The Session this pane holds, or `None` for every refusal.
    ///
    /// The one accessor a caller needs to act; the refusal is rendered by [`Self::refusal`], so no
    /// call site can act on an identity and describe a different one.
    #[must_use]
    pub const fn session(&self) -> Option<&CardId> {
        match self {
            Self::Identified { session, .. } => Some(session),
            Self::PanesUnreadable
            | Self::NoSuchPane { .. }
            | Self::ContradictoryPane { .. }
            | Self::NoTty { .. }
            | Self::ProcessesUnreadable
            | Self::NoAgentProcess { .. }
            | Self::Unnamed { .. }
            | Self::Ambiguous { .. }
            | Self::StoreUnreadable { .. }
            | Self::NotInCatalog { .. } => None,
        }
    }

    /// What to tell the user, naming what is missing and what would supply it — or `None` when
    /// there is nothing to refuse, in the canonical necromancer vocabulary.
    ///
    /// **This renders the necromancer column always** — the same footgun `RefusalReason::compact`
    /// documents (`ADR-0015`'s honest negative). A *user-facing* site must call
    /// [`Self::refusal_in`] instead; this method stays fixed so the existing tests keep reading
    /// the canonical wording.
    #[must_use]
    pub fn refusal(&self, pane: PaneId) -> Option<String> {
        self.refusal_in(pane, Words::Necromancer)
    }

    /// [`Self::refusal`], in `words` — the vocabulary-taking rendering a user-facing site should
    /// call (`gentle raise` and `gentle doctor`'s `identity:` row, which must never disagree about why a
    /// pane was refused).
    ///
    /// Every message names the pane, because the user pointed at one and may well have pointed at
    /// the wrong one; every message that has a remedy states it; and no message ever guesses at the
    /// Session. `pane` is passed in rather than stored on every variant: the two "unreadable"
    /// answers are about the *tick*, not about the pane, and giving them a pane field would invite
    /// a caller to read them as being about it.
    ///
    /// Each sentence is written out whole per vocabulary, never assembled by substituting a `Term`
    /// into a shared template (`agentlemancer_core::lexicon`'s "grammar rule") — a variant with no
    /// domain word in it renders the same sentence for both vocabularies, which is not a fallback,
    /// it is what "nothing to translate" looks like. One free function per variant, dispatched
    /// from here rather than spelled inline, for `RefusalReason::render`'s own reason: a match
    /// arm holding two vocabularies' worth of prose for ten variants would be the longest thing in
    /// the module, and an arm nobody re-reads before changing it is an arm whose forms drift.
    #[must_use]
    pub fn refusal_in(&self, pane: PaneId, words: Words) -> Option<String> {
        let pane = pane.as_u64();
        // Exhaustive: a new refusal must decide what it teaches before it can compile.
        match self {
            Self::Identified { .. } => None,
            Self::PanesUnreadable => Some(panes_unreadable_message(pane, words)),
            Self::NoSuchPane { .. } => Some(no_such_pane_message(pane, words)),
            Self::ContradictoryPane { .. } => Some(contradictory_pane_message(pane, words)),
            Self::NoTty { .. } => Some(no_tty_message(pane, words)),
            Self::ProcessesUnreadable => Some(processes_unreadable_message(pane, words)),
            Self::NoAgentProcess { forwards_sessions } => {
                Some(no_agent_process_message(pane, *forwards_sessions, words))
            }
            Self::Unnamed { agents } => Some(unnamed_message(pane, agents, words)),
            Self::Ambiguous { sessions } => Some(ambiguous_message(pane, sessions, words)),
            Self::StoreUnreadable { session } => {
                Some(store_unreadable_message(pane, session, words))
            }
            Self::NotInCatalog { session } => Some(not_in_catalog_message(pane, session, words)),
        }
    }
}

/// [`PaneIdentity::PanesUnreadable`]'s message.
fn panes_unreadable_message(pane: u64, words: Words) -> String {
    match words {
        Words::Necromancer => format!(
            "`wezterm cli list` could not be read this tick, so pane {pane} could not be looked \
             at at all — nothing was raised; try again"
        ),
        Words::Plain => format!(
            "`wezterm cli list` could not be read this tick, so pane {pane} could not be looked \
             at at all — nothing was shown; try again"
        ),
    }
}

/// [`PaneIdentity::NoSuchPane`]'s message. No domain word in it, so both vocabularies read the
/// same sentence — matched on `words` anyway (a combined `Necromancer | Plain` arm, not an
/// omitted parameter), so a third vocabulary must still answer for this variant before it
/// compiles (`crate::plan`'s own convention for a variant with nothing to translate).
fn no_such_pane_message(pane: u64, words: Words) -> String {
    match words {
        Words::Necromancer | Words::Plain => format!(
            "no pane {pane} in `wezterm cli list` right now — check the pane id (WezTerm reuses \
             pane ids after a restart)"
        ),
    }
}

/// [`PaneIdentity::ContradictoryPane`]'s message.
fn contradictory_pane_message(pane: u64, words: Words) -> String {
    match words {
        Words::Necromancer => format!(
            "pane {pane} was listed twice this tick with two different ttys, so which terminal \
             it is cannot be told — nothing was raised"
        ),
        Words::Plain => format!(
            "pane {pane} was listed twice this tick with two different ttys, so which terminal \
             it is cannot be told — nothing was shown"
        ),
    }
}

/// [`PaneIdentity::NoTty`]'s message — [`no_such_pane_message`]'s reason: no domain word to
/// translate.
fn no_tty_message(pane: u64, words: Words) -> String {
    match words {
        Words::Necromancer | Words::Plain => format!(
            "pane {pane} exists and the mux reports no tty for it, so nothing can be said about \
             what is running in it"
        ),
    }
}

/// [`PaneIdentity::ProcessesUnreadable`]'s message.
fn processes_unreadable_message(pane: u64, words: Words) -> String {
    match words {
        Words::Necromancer => format!(
            "the process table could not be read this tick, so what is in pane {pane} is \
             unknown — nothing was raised; try again"
        ),
        Words::Plain => format!(
            "the process table could not be read this tick, so what is in pane {pane} is \
             unknown — nothing was shown; try again"
        ),
    }
}

/// [`PaneIdentity::NoAgentProcess`]'s message — [`no_such_pane_message`]'s reason: no domain word
/// to translate.
fn no_agent_process_message(pane: u64, forwards_sessions: bool, words: Words) -> String {
    match words {
        Words::Necromancer | Words::Plain => {
            if forwards_sessions {
                format!(
                    "no agent process in pane {pane} — it holds a terminal multiplexer or an \
                     ssh client, and an agent running *inside* that runs on a terminal this \
                     pane does not own, which nothing outside it can see"
                )
            } else {
                format!("no agent process in pane {pane}")
            }
        }
    }
}

/// [`PaneIdentity::Unnamed`]'s message — one agent, or several, joined.
fn unnamed_message(pane: u64, agents: &[AgentInPane], words: Words) -> String {
    if let Some((first, [])) = agents.split_first() {
        let resume = resume_clause(first.harness);
        match words {
            Words::Necromancer => format!(
                "the {} in pane {pane} (pid {}) has not named its Session: send it one \
                 message, or resume it with {resume}, and it will",
                harness_word(first.harness),
                first.pid.as_u32(),
            ),
            Words::Plain => format!(
                "the {} in pane {pane} (pid {}) has not named its session: send it one \
                 message, or resume it with {resume}, and it will",
                harness_word(first.harness),
                first.pid.as_u32(),
            ),
        }
    } else {
        let joined = agents
            .iter()
            .map(|agent| format!("{} pid {}", harness_word(agent.harness), agent.pid.as_u32()))
            .collect::<Vec<_>>()
            .join(", ");
        // One clause when every agent shares it; never one harness's flag offered for another.
        let resume = match agents.split_first() {
            Some((first, rest))
                if rest
                    .iter()
                    .all(|agent| resume_clause(agent.harness) == resume_clause(first.harness)) =>
            {
                resume_clause(first.harness)
            }
            Some(_) | None => "its own harness's resume flag",
        };
        match words {
            Words::Necromancer => format!(
                "no process in pane {pane} names a Session ({joined}); send one of them a \
                 message, or resume it with {resume}",
            ),
            Words::Plain => format!(
                "no process in pane {pane} names a session ({joined}); send one of them a \
                 message, or resume it with {resume}",
            ),
        }
    }
}

/// [`PaneIdentity::Ambiguous`]'s message.
fn ambiguous_message(pane: u64, sessions: &[CardId], words: Words) -> String {
    let joined = sessions
        .iter()
        .map(|session| {
            format!(
                "{} {}",
                harness_word(session.harness),
                session.session.as_str()
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match words {
        Words::Necromancer => format!(
            "pane {pane} holds more than one Session ({joined}) — agentlemancer will not choose \
             between them; raise the one you want from the Finder",
        ),
        Words::Plain => format!(
            "pane {pane} holds more than one session ({joined}) — agentlemancer will not choose \
             between them; find the one you want and show it",
        ),
    }
}

/// [`PaneIdentity::StoreUnreadable`]'s message.
fn store_unreadable_message(pane: u64, session: &CardId, words: Words) -> String {
    let harness = harness_word(session.harness);
    let id = session.session.as_str();
    match words {
        Words::Necromancer => format!(
            "pane {pane} holds {harness} Session {id}, and {harness}'s own store could not be \
             read this tick, so nothing confirms it exists — nothing was raised; try again",
        ),
        Words::Plain => format!(
            "pane {pane} holds {harness} session {id}, and {harness}'s own store could not be \
             read this tick, so nothing confirms it exists — nothing was shown; try again",
        ),
    }
}

/// [`PaneIdentity::NotInCatalog`]'s message.
fn not_in_catalog_message(pane: u64, session: &CardId, words: Words) -> String {
    let harness = harness_word(session.harness);
    let id = session.session.as_str();
    match words {
        Words::Necromancer => format!(
            "pane {pane} holds a process naming {harness} Session {id}, which {harness}'s own \
             store does not hold — nothing was raised, because a Card for a Session no harness \
             has is a Card nothing can ever resurrect",
        ),
        Words::Plain => format!(
            "pane {pane} holds a process naming {harness} session {id}, which {harness}'s own \
             store does not hold — nothing was shown, because a row for a session no harness \
             has is a row nothing can ever resume",
        ),
    }
}

impl fmt::Display for AgentInPane {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} pid {}",
            harness_word(self.harness),
            self.pid.as_u32()
        )
    }
}

/// The word a message calls a Harness, matching its own configured token.
const fn harness_word(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::ClaudeCode => "claude",
        HarnessKind::Opencode => "opencode",
        HarnessKind::Omp => "omp",
    }
}

/// The resume command line a message offers for `harness` — that harness's own resume flag, so
/// following the advice makes the Session nameable: opencode's and omp's adapters read it back
/// out of the running process (`session_in_argv`; omp's reads `--resume`/`-r` only, Arc 13
/// QA-OMP-RECOVERY-GUIDANCE), and a resumed Claude Code writes the pid record that names it.
const fn resume_clause(harness: HarnessKind) -> &'static str {
    match harness {
        HarnessKind::Opencode => "`--session <id>`",
        HarnessKind::ClaudeCode | HarnessKind::Omp => "`--resume <id>`",
    }
}

/// Which Session is living in `pane`, according to this tick and nothing else.
///
/// Pure and total. The whole resolution, in the order it is decided — each step is a refusal the
/// next step cannot reach:
///
/// 1. `panes_reach` must be [`PortReach::Read`], or [`PaneIdentity::PanesUnreadable`]: an empty
///    listing from a mux that would not answer is not evidence that a pane is gone.
/// 2. The pane must be in the listing exactly once as far as its tty is concerned
///    ([`PaneIdentity::NoSuchPane`], [`PaneIdentity::ContradictoryPane`]) and must have one
///    ([`PaneIdentity::NoTty`]).
/// 3. `processes_reach` must be [`PortReach::Read`], or [`PaneIdentity::ProcessesUnreadable`].
/// 4. At least one process on that tty must be attributed to a Harness, or
///    [`PaneIdentity::NoAgentProcess`].
/// 5. Those processes are asked, by the two channels this module documents, which Session they
///    are. None answering is [`PaneIdentity::Unnamed`]; two different answers is
///    [`PaneIdentity::Ambiguous`] and chooses nothing.
/// 6. The one answer must be a Session some harness listed this tick, or
///    [`PaneIdentity::StoreUnreadable`] / [`PaneIdentity::NotInCatalog`].
///
/// Deterministic under permutation, like everything else in the core: panes, processes and
/// harness observations are consumed as sets, and both the `Ambiguous` list and the `Unnamed`
/// list are sorted before they are returned.
#[must_use]
pub fn session_in_pane(snapshot: &TickSnapshot, pane: PaneId) -> PaneIdentity {
    if snapshot.panes_reach != PortReach::Read {
        return PaneIdentity::PanesUnreadable;
    }

    // Every reading of that pane id this tick, tty and all — including the absence of one, which
    // is a reading and not a missing entry.
    let mut ttys: Vec<Option<&TtyName>> = snapshot
        .panes
        .iter()
        .filter(|observed| observed.pane == pane)
        .map(|observed| observed.tty.as_ref())
        .collect();
    ttys.sort();
    ttys.dedup();
    let tty = match ttys.as_slice() {
        [] => return PaneIdentity::NoSuchPane { pane },
        [None] => return PaneIdentity::NoTty { pane },
        [Some(tty)] => *tty,
        _ => return PaneIdentity::ContradictoryPane { pane },
    };

    if snapshot.processes_reach != PortReach::Read {
        return PaneIdentity::ProcessesUnreadable;
    }

    let on_tty: Vec<&ProcessObservation> = snapshot
        .processes
        .iter()
        .filter(|process| process.tty.as_ref() == Some(tty))
        .collect();
    let mut agents: Vec<AgentInPane> = on_tty
        .iter()
        .filter_map(|process| {
            process.harness.map(|harness| AgentInPane {
                harness,
                pid: process.pid,
            })
        })
        .collect();
    agents.sort_by_key(|agent| agent.pid.as_u32());
    agents.dedup();
    if agents.is_empty() {
        return PaneIdentity::NoAgentProcess {
            forwards_sessions: on_tty.iter().any(|process| process.forwards_sessions),
        };
    }

    let mut named: Vec<(CardId, Pid)> = on_tty
        .iter()
        .filter(|process| process.harness.is_some())
        .filter_map(|process| {
            named_session(process, snapshot).map(|session| (session, process.pid))
        })
        .collect();
    // Lowest pid first, so the pid reported for a Session named twice is chosen by a rule rather
    // than by the order the process table happened to print.
    named.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| left.1.as_u32().cmp(&right.1.as_u32()))
    });

    // `named` is already sorted by `(session, pid)` ascending, so consecutive entries naming the
    // same Session are adjacent — `dedup_by` collapses each run to its first (lowest-pid) entry,
    // keeping the pid that named it. This used to be a second pass (`sessions`, built by mapping
    // and deduping `named`'s Sessions alone) that then searched `named` back for a pid — a search
    // that could never fail (every surviving Session came *from* `named`) but was still written as
    // one, with `Pid::new(0)` standing in for the unreachable "not found" branch and printed to the
    // user at `gentle raise`'s success line. Matching `named` directly makes that branch not exist.
    named.dedup_by(|left, right| left.0 == right.0);
    match named.as_slice() {
        [] => PaneIdentity::Unnamed { agents },
        [(session, pid)] => confirm_against_catalog(snapshot, session.clone(), *pid),
        _ => PaneIdentity::Ambiguous {
            sessions: named.into_iter().map(|(session, _)| session).collect(),
        },
    }
}

/// The Session one running process names, by any of its channels — the session file its process
/// holds open (omp's `OmpFd`), the command line it was invoked with, or its harness's own
/// pid→Session record for this exact pid.
///
/// All are read as *observations of this tick*: `names_session` was parsed out of the process
/// table in the pass that established the process is running, and a signal is only consulted for
/// the pid of a process that same pass saw on this pane's tty. A signal naming this pid twice with
/// two different Sessions names none — the `single(...)` discipline the rest of the core applies
/// wherever ambiguity could aim something.
///
/// The open-file channel is reconcile's own rule, from the same map (`omp_fd_owners`): a pid whose
/// files prove exactly ONE Session is that Session's, overriding a stale `--resume` argv; two or
/// more proven Sessions decide nothing and the argv hint stands, as it does for liveness (Arc 13
/// QA-OMP-RAISE-FD-IDENTITY). No harness but omp publishes `OmpFd`, so nothing else moves.
fn named_session(process: &ProcessObservation, snapshot: &TickSnapshot) -> Option<CardId> {
    let harness = process.harness?;
    if let Some(owners) =
        crate::reconcile::omp_fd_owners(harness, &snapshot.programs).get(&process.pid)
        && let [owner] = owners.iter().collect::<Vec<_>>().as_slice()
    {
        return Some(CardId {
            harness,
            session: (*owner).clone(),
        });
    }
    if let Some(named) = &process.names_session {
        return Some(named.clone());
    }
    let mut named: Vec<CardId> = snapshot
        .programs
        .iter()
        .filter(|observation| observation.harness == harness)
        .flat_map(|observation| observation.signals.iter())
        .filter(|signal| signal.source == SignalSource::StatusFile)
        .filter(|signal| signal.evidence == Evidence::Process { pid: process.pid })
        .map(|signal| CardId {
            harness,
            session: signal.session.clone(),
        })
        .collect();
    named.sort();
    named.dedup();
    match named.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// Turns one named Session into the answer, by asking whether any harness listed it this tick.
///
/// Three outcomes and no fourth: it is in some harness's listing (identified), its own harness
/// could not be read (retriable), or its own harness was read and does not hold it (terminal).
fn confirm_against_catalog(snapshot: &TickSnapshot, session: CardId, pid: Pid) -> PaneIdentity {
    let listed = snapshot.programs.iter().any(|observation| {
        observation
            .sessions
            .iter()
            .any(|listing| listing.id == session)
    });
    if listed {
        return PaneIdentity::Identified { session, pid };
    }
    let readable = snapshot
        .programs
        .iter()
        .filter(|observation| observation.harness == session.harness)
        .all(|observation| observation.reach == HarnessReach::Read);
    let asked_at_all = snapshot
        .programs
        .iter()
        .any(|observation| observation.harness == session.harness);
    if readable && asked_at_all {
        PaneIdentity::NotInCatalog { session }
    } else {
        PaneIdentity::StoreUnreadable { session }
    }
}

#[cfg(test)]
mod tests {
    //! One tick, one pane, one question. Every test builds the world it needs from the same
    //! [`World`] fixture, so what a case *adds* is the whole of what it is about.

    use super::{AgentInPane, PaneIdentity, session_in_pane};
    use crate::domain::{
        CardId, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId, Timestamp, WindowId,
    };
    use crate::lexicon::Words;
    use crate::ports::{
        DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, PaneObservation, Pid,
        ProcessObservation, SessionSignal, SignalSource, TtyName,
    };
    use crate::reconcile::{PortReach, TickSnapshot, TtyProcessReach};
    use std::path::PathBuf;

    const NOW: i64 = 1_800_000_000_000;
    const TTY: &str = "/dev/ttys004";
    const OTHER_TTY: &str = "/dev/ttys009";
    const PANE: u64 = 12;
    const FOLDER: &str = "/home/u/proj";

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

    fn pane(id: u64, tty: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(id),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(FOLDER)),
            tty: tty.map(|name| TtyName::new(name.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    fn process(pid: u32, tty: &str, harness: Option<HarnessKind>) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(TtyName::new(tty.to_owned())),
            command: "sh".to_owned(),
            args: "sh".to_owned(),
            harness,
            forwards_sessions: false,
            names_session: None,
        }
    }

    fn listing(id: CardId) -> SessionListing {
        SessionListing {
            id,
            title: "a session".to_owned(),
            title_is_derived: false,
            folder: PathBuf::from(FOLDER),
            last_active: Some(Timestamp::new(NOW)),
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
            at: Timestamp::new(NOW),
            reach,
            sessions,
            signals,
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }
    }

    /// A pid→Session record of the shape `~/.claude/sessions/<pid>.json` produces.
    fn status_signal(session: &CardId, pid: u32) -> SessionSignal {
        SessionSignal {
            session: session.session.clone(),
            source: SignalSource::StatusFile,
            observed_at: Some(Timestamp::new(NOW)),
            evidence: Evidence::Process { pid: Pid::new(pid) },
        }
    }

    /// The world every case starts from: one pane on one tty, nothing running in it, both ports
    /// read, and both programs asked and readable with an empty Catalog.
    struct World {
        panes: Vec<PaneObservation>,
        panes_reach: PortReach,
        processes: Vec<ProcessObservation>,
        processes_reach: PortReach,
        programs: Vec<HarnessObservation>,
    }

    impl World {
        fn new() -> Self {
            Self {
                panes: vec![pane(PANE, Some(TTY))],
                panes_reach: PortReach::Read,
                processes: Vec::new(),
                processes_reach: PortReach::Read,
                programs: vec![
                    program_observation(
                        HarnessKind::ClaudeCode,
                        HarnessReach::Read,
                        Vec::new(),
                        Vec::new(),
                    ),
                    program_observation(
                        HarnessKind::Opencode,
                        HarnessReach::Read,
                        Vec::new(),
                        Vec::new(),
                    ),
                    program_observation(
                        HarnessKind::Omp,
                        HarnessReach::Read,
                        Vec::new(),
                        Vec::new(),
                    ),
                ],
            }
        }

        fn snapshot(&self) -> TickSnapshot {
            TickSnapshot {
                tick: TickId::new(1),
                now: Timestamp::new(NOW),
                panes: self.panes.clone(),
                panes_reach: self.panes_reach.clone(),
                processes: self.processes.clone(),
                processes_reach: self.processes_reach.clone(),
                // The per-tty record this fixture's whole-table reach stands for: `Read` means
                // every tty answered; these worlds never make it `Unreadable`.
                tty_processes_reach: match &self.processes_reach {
                    PortReach::Read => TtyProcessReach::EveryTtyAnswered,
                    PortReach::Unreadable { found, .. } => TtyProcessReach::from_failures(
                        self.panes
                            .iter()
                            .filter_map(|pane| pane.tty.clone())
                            .map(|tty| (tty, found.clone()))
                            .collect(),
                    ),
                },
                ttyless_processes_reach: crate::tick_schedule::SampleReach::Fresh,
                programs: self.programs.clone(),
                repos: Vec::new(),
                spawns: Vec::new(),
                home: None,
                lineage: crate::lineage::LineageResolution::default(),
                // Pane identity is a question about processes and claims, never about what is
                // drawn in a pane: `gentle raise` reads no screen (`ADR-0013`).
                screens: Vec::new(),
                attended: Vec::new(),
                delivery_watermark: None,
                focus: crate::ports::FocusReading::NoClients,
                plain_folders: std::collections::BTreeMap::new(),
                crypts: Vec::new(),
            }
        }

        fn ask(&self) -> PaneIdentity {
            session_in_pane(&self.snapshot(), PaneId::new(PANE))
        }
    }

    /// The opencode shape: a resumed Session, named by the process's own command line.
    fn world_with_opencode_resume() -> World {
        let session = opencode("ses_a");
        let mut world = World::new();
        world.processes = vec![ProcessObservation {
            args: "opencode --session ses_a".to_owned(),
            names_session: Some(session.clone()),
            ..process(4711, TTY, Some(HarnessKind::Opencode))
        }];
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(session)],
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];
        world
    }

    /// The Claude Code shape: no id in the argv (never), the identity coming from the harness's
    /// own pid→Session record for a pid this tick saw on the pane's tty.
    fn world_with_claude_status_file() -> World {
        let session = claude("s-1");
        let mut world = World::new();
        world.processes = vec![process(900, TTY, Some(HarnessKind::ClaudeCode))];
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![listing(session.clone())],
                vec![status_signal(&session, 900)],
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];
        world
    }

    #[test]
    fn an_opencode_that_named_its_session_on_its_command_line_is_identified() {
        assert_eq!(
            world_with_opencode_resume().ask(),
            PaneIdentity::Identified {
                session: opencode("ses_a"),
                pid: Pid::new(4711),
            }
        );
    }

    #[test]
    fn a_claude_is_identified_through_its_programs_own_pid_record_and_nothing_else() {
        // `claude --resume <id>` names the *predecessor* Session, so the argv channel answers
        // `None` for Claude Code by design (ADR-0002's 2026-08-09 addendum, guard 4). What
        // identifies it is `~/.claude/sessions/<pid>.json`, republished by the adapter as a
        // StatusFile signal carrying `Evidence::Process` — matched against a pid this tick saw
        // running on this pane's own tty.
        assert_eq!(
            world_with_claude_status_file().ask(),
            PaneIdentity::Identified {
                session: claude("s-1"),
                pid: Pid::new(900),
            }
        );
    }

    #[test]
    fn a_pid_record_for_a_process_on_another_pane_identifies_nobody() {
        // The status file outlives its process, and pids are recycled. The record only ever
        // speaks about a pid this tick observed on *this* pane's tty.
        let mut world = world_with_claude_status_file();
        world.processes = vec![process(900, OTHER_TTY, Some(HarnessKind::ClaudeCode))];

        assert_eq!(
            world.ask(),
            PaneIdentity::NoAgentProcess {
                forwards_sessions: false
            }
        );
    }

    #[test]
    fn an_agent_that_has_not_named_its_session_is_refused_with_the_two_ways_to_make_it_name_one() {
        // The ordinary opencode case: started bare, no message sent yet. There is no Session on
        // disk to raise, and the store probe (ADR-0002, 2026-08-10) says nothing will appear
        // until the first message.
        let mut world = World::new();
        world.processes = vec![process(4711, TTY, Some(HarnessKind::Opencode))];

        let identity = world.ask();

        assert_eq!(
            identity,
            PaneIdentity::Unnamed {
                agents: vec![AgentInPane {
                    harness: HarnessKind::Opencode,
                    pid: Pid::new(4711),
                }],
            }
        );
        let Some(refusal) = identity.refusal(PaneId::new(PANE)) else {
            panic!("a refusal must say something");
        };
        assert!(refusal.contains("has not named its Session"), "{refusal}");
        assert!(refusal.contains("--session"), "{refusal}");
        assert!(refusal.contains("pane 12"), "{refusal}");
    }

    /// Every unnamed agent is told its own Harness's resume flag — never another's (Arc 13
    /// QA-OMP-RECOVERY-GUIDANCE for omp; Arc 13 QA for Claude Code, which was told opencode's).
    #[test]
    fn an_unnamed_agent_is_told_its_own_harnesss_resume_flag() {
        for (harness, told, never) in [
            (HarnessKind::ClaudeCode, "--resume <id>", "--session"),
            (HarnessKind::Omp, "--resume <id>", "--session"),
            (HarnessKind::Opencode, "--session <id>", "--resume"),
        ] {
            let mut world = World::new();
            world.processes = vec![process(4712, TTY, Some(harness))];

            let identity = world.ask();

            let Some(refusal) = identity.refusal(PaneId::new(PANE)) else {
                panic!("{harness:?}: a refusal must say something");
            };
            assert!(refusal.contains("has not named its Session"), "{refusal}");
            assert!(refusal.contains(told), "{harness:?}: {refusal}");
            assert!(!refusal.contains(never), "{harness:?}: {refusal}");
        }
    }

    #[test]
    fn a_pane_with_no_agent_in_it_says_so_and_says_more_when_a_multiplexer_is_there() {
        let mut bare = World::new();
        bare.processes = vec![process(10, TTY, None)];
        assert_eq!(
            bare.ask(),
            PaneIdentity::NoAgentProcess {
                forwards_sessions: false
            }
        );

        let mut nested = World::new();
        nested.processes = vec![ProcessObservation {
            command: "tmux".to_owned(),
            forwards_sessions: true,
            ..process(10, TTY, None)
        }];
        let identity = nested.ask();
        assert_eq!(
            identity,
            PaneIdentity::NoAgentProcess {
                forwards_sessions: true
            }
        );
        let Some(refusal) = identity.refusal(PaneId::new(PANE)) else {
            panic!("a refusal must say something");
        };
        assert!(refusal.contains("multiplexer"), "{refusal}");
    }

    #[test]
    fn two_sessions_in_one_pane_choose_neither_and_name_both() {
        // The same ruling Rule C makes for a Contested Card: agentlemancer will not pick one of two
        // bodies, and a gesture that writes may least of all.
        let mut world = world_with_opencode_resume();
        world
            .processes
            .push(process(900, TTY, Some(HarnessKind::ClaudeCode)));
        let claude_session = claude("s-1");
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![listing(claude_session.clone())],
                vec![status_signal(&claude_session, 900)],
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("ses_a"))],
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        let identity = world.ask();

        assert_eq!(
            identity,
            PaneIdentity::Ambiguous {
                sessions: vec![claude("s-1"), opencode("ses_a")],
            },
            "sorted, so two ticks over the same pane say the same thing"
        );
        let Some(refusal) = identity.refusal(PaneId::new(PANE)) else {
            panic!("a refusal must say something");
        };
        assert!(
            refusal.contains("s-1") && refusal.contains("ses_a"),
            "{refusal}"
        );
    }

    #[test]
    fn one_session_named_by_two_processes_is_identified_at_the_lowest_pid() {
        // One Session, two bodies on one tty — a shape `reconcile` badges Contested. It is not
        // ambiguous *here*: both processes agree about which Session this is, which is the only
        // question this module asks.
        let mut world = world_with_opencode_resume();
        world.processes.push(ProcessObservation {
            args: "opencode --session ses_a".to_owned(),
            names_session: Some(opencode("ses_a")),
            ..process(21, TTY, Some(HarnessKind::Opencode))
        });

        assert_eq!(
            world.ask(),
            PaneIdentity::Identified {
                session: opencode("ses_a"),
                pid: Pid::new(21),
            }
        );
    }

    #[test]
    fn a_named_session_no_program_holds_is_refused_rather_than_raised_into_a_ghost() {
        // ADR-0002's guard 2, applied to a gesture that writes: `plan_raise` takes the id on the
        // caller's word, so a Card for a Session no harness has would be a permanent ghost.
        let mut world = world_with_opencode_resume();
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        assert_eq!(
            world.ask(),
            PaneIdentity::NotInCatalog {
                session: opencode("ses_a"),
            }
        );
    }

    #[test]
    fn a_store_that_could_not_be_read_is_a_different_answer_from_a_session_it_does_not_hold() {
        // "Locked for a moment" and "no such Session" have different remedies, and only one of
        // them is worth retrying.
        let mut world = world_with_opencode_resume();
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Unreadable {
                    path: PathBuf::from("/home/u/.local/share/opencode/opencode.db"),
                    expected: "a queryable session listing".to_owned(),
                    found: "database is locked".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        let identity = world.ask();

        assert_eq!(
            identity,
            PaneIdentity::StoreUnreadable {
                session: opencode("ses_a"),
            }
        );
        let Some(refusal) = identity.refusal(PaneId::new(PANE)) else {
            panic!("a refusal must say something");
        };
        assert!(refusal.contains("try again"), "{refusal}");
    }

    #[test]
    fn an_unreadable_mux_is_never_reported_as_a_pane_that_does_not_exist() {
        let mut world = World::new();
        world.panes = Vec::new();
        world.panes_reach = PortReach::Unreadable {
            expected: "a pane listing".to_owned(),
            found: "wezterm cli timed out".to_owned(),
        };

        assert_eq!(world.ask(), PaneIdentity::PanesUnreadable);
    }

    #[test]
    fn an_unreadable_process_table_is_never_reported_as_an_empty_pane() {
        let mut world = world_with_opencode_resume();
        world.processes = Vec::new();
        world.processes_reach = PortReach::Unreadable {
            expected: "a process listing".to_owned(),
            found: "ps could not be run".to_owned(),
        };

        assert_eq!(world.ask(), PaneIdentity::ProcessesUnreadable);
    }

    #[test]
    fn a_pane_the_mux_does_not_list_and_a_pane_with_no_tty_are_told_apart() {
        let mut missing = World::new();
        missing.panes = vec![pane(99, Some(TTY))];
        assert_eq!(
            missing.ask(),
            PaneIdentity::NoSuchPane {
                pane: PaneId::new(PANE)
            }
        );

        let mut ttyless = World::new();
        ttyless.panes = vec![pane(PANE, None)];
        assert_eq!(
            ttyless.ask(),
            PaneIdentity::NoTty {
                pane: PaneId::new(PANE)
            }
        );
    }

    #[test]
    fn one_pane_id_listed_twice_with_two_ttys_supports_no_claim() {
        let mut world = world_with_opencode_resume();
        world.panes = vec![pane(PANE, Some(TTY)), pane(PANE, Some(OTHER_TTY))];

        assert_eq!(
            world.ask(),
            PaneIdentity::ContradictoryPane {
                pane: PaneId::new(PANE)
            }
        );
    }

    #[test]
    fn the_answer_does_not_depend_on_the_order_anything_was_observed_in() {
        let world = world_with_opencode_resume();
        let forwards = world.ask();

        let mut reversed = world;
        reversed.processes.reverse();
        reversed.programs.reverse();
        reversed.panes.reverse();

        assert_eq!(reversed.ask(), forwards);
    }

    #[test]
    fn only_an_identified_pane_has_a_session_and_only_a_refusal_has_a_message() {
        let identified = world_with_opencode_resume().ask();
        assert_eq!(identified.session(), Some(&opencode("ses_a")));
        assert_eq!(identified.refusal(PaneId::new(PANE)), None);

        let refused = World::new().ask();
        assert_eq!(refused.session(), None);
        assert!(refused.refusal(PaneId::new(PANE)).is_some());
    }

    #[test]
    fn refusal_stays_fixed_on_the_necromancer_column_and_refusal_in_agrees_with_it() {
        // `refusal` is the same footgun-shaped convenience `RefusalReason::compact` documents: it
        // must keep reading exactly as it always has, and it must be nothing more than
        // `refusal_in(pane, Words::Necromancer)` under a different name.
        let refused = World::new().ask();
        let pane = PaneId::new(PANE);
        assert_eq!(
            refused.refusal(pane),
            refused.refusal_in(pane, Words::Necromancer)
        );
    }

    #[test]
    fn an_unnamed_single_agent_refusal_speaks_plain_words() {
        let mut world = World::new();
        world.processes = vec![process(4711, TTY, Some(HarnessKind::Opencode))];
        let identity = world.ask();

        let Some(plain) = identity.refusal_in(PaneId::new(PANE), Words::Plain) else {
            panic!("a refusal must say something")
        };
        assert!(plain.contains("has not named its session"), "{plain}");
        assert!(!plain.contains("Session"), "{plain}");
        assert!(plain.contains("--session"), "{plain}");
    }

    #[test]
    fn an_unnamed_multi_agent_refusal_speaks_plain_words() {
        let mut world = World::new();
        world.processes = vec![
            process(4711, TTY, Some(HarnessKind::Opencode)),
            process(900, TTY, Some(HarnessKind::ClaudeCode)),
        ];
        let identity = world.ask();

        let Some(plain) = identity.refusal_in(PaneId::new(PANE), Words::Plain) else {
            panic!("a refusal must say something")
        };
        assert!(plain.contains("names a session ("), "{plain}");
        assert!(!plain.contains("Session"), "{plain}");
    }

    #[test]
    fn two_sessions_in_one_pane_refuse_in_plain_words() {
        let mut world = world_with_opencode_resume();
        world
            .processes
            .push(process(900, TTY, Some(HarnessKind::ClaudeCode)));
        let claude_session = claude("s-1");
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![listing(claude_session.clone())],
                vec![status_signal(&claude_session, 900)],
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("ses_a"))],
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        let identity = world.ask();
        let Some(plain) = identity.refusal_in(PaneId::new(PANE), Words::Plain) else {
            panic!("a refusal must say something")
        };
        assert!(plain.contains("holds more than one session ("), "{plain}");
        assert!(
            plain.contains("find the one you want and show it"),
            "{plain}"
        );
        assert!(!plain.contains("Finder"), "{plain}");
    }

    #[test]
    fn a_store_that_could_not_be_read_refuses_in_plain_words() {
        let mut world = world_with_opencode_resume();
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Unreadable {
                    path: PathBuf::from("/home/u/.local/share/opencode/opencode.db"),
                    expected: "a queryable session listing".to_owned(),
                    found: "database is locked".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        let identity = world.ask();
        let Some(plain) = identity.refusal_in(PaneId::new(PANE), Words::Plain) else {
            panic!("a refusal must say something")
        };
        assert!(plain.contains("nothing was shown; try again"), "{plain}");
        assert!(!plain.contains("Session"), "{plain}");
    }

    #[test]
    fn a_named_session_no_program_holds_refuses_in_plain_words() {
        let mut world = world_with_opencode_resume();
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(HarnessKind::Omp, HarnessReach::Read, Vec::new(), Vec::new()),
        ];

        let identity = world.ask();
        let Some(plain) = identity.refusal_in(PaneId::new(PANE), Words::Plain) else {
            panic!("a refusal must say something")
        };
        assert!(
            plain.contains("nothing was shown, because a row"),
            "{plain}"
        );
        assert!(plain.contains("nothing can ever resume"), "{plain}");
        assert!(!plain.contains("Card"), "{plain}");
        assert!(!plain.contains("resurrect"), "{plain}");
    }

    #[test]
    fn an_identified_pane_has_no_refusal_in_either_vocabulary() {
        let identified = world_with_opencode_resume().ask();
        assert_eq!(identified.refusal_in(PaneId::new(PANE), Words::Plain), None);
    }

    fn omp_card(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new(session.to_owned()),
        }
    }

    #[test]
    fn a_subagent_worker_on_the_same_tty_does_not_claim_the_pane() {
        // An omp subagent worker process (`omp __omp_worker_mnemopi_embed`) shares the
        // parent's tty but is not an agent process: `recognize_agent_process` excludes
        // it. The pane's parent omp process is the only one that can claim it.
        let mut world = World::new();
        let parent_pid = 4000u32;
        let sub_pid = 4001u32;

        // Parent omp process, recognized, naming its session.
        let mut parent = process(parent_pid, TTY, Some(HarnessKind::Omp));
        parent.names_session = Some(omp_card("s-parent"));
        // Subagent worker: not recognized (the argv guard in `recognize_agent_process`
        // excludes `__omp_worker_mnemopi_embed`), so it carries no harness.
        let sub = process(sub_pid, TTY, None);

        world.processes = vec![parent, sub];
        world.programs = vec![
            program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                Vec::new(),
                Vec::new(),
            ),
            program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![listing(omp_card("s-parent"))],
                Vec::new(),
            ),
        ];

        let identity = world.ask();
        // The pane is claimed by the parent's session; the subagent worker is invisible.
        match identity {
            PaneIdentity::Identified { session, .. } => {
                assert_eq!(session, omp_card("s-parent"));
            }
            other => panic!("expected Identified, got {other:?}"),
        }
    }

    /// An omp world on this pane's tty: one omp process (argv naming `argv`, if any) whose open
    /// session files prove `owners`, with Sessions A and B both catalogued.
    fn omp_fd_world(argv: Option<&str>, owners: &[&str]) -> World {
        let mut world = World::new();
        let mut omp = process(4100, TTY, Some(HarnessKind::Omp));
        omp.names_session = argv.map(omp_card);
        world.processes = vec![omp];
        let signals = owners
            .iter()
            .map(|owner| SessionSignal {
                session: SessionId::new((*owner).to_owned()),
                source: SignalSource::OmpFd,
                observed_at: Some(Timestamp::new(NOW)),
                evidence: Evidence::Process {
                    pid: Pid::new(4100),
                },
            })
            .collect();
        world.programs = vec![program_observation(
            HarnessKind::Omp,
            HarnessReach::Read,
            vec![listing(omp_card("s-a")), listing(omp_card("s-b"))],
            signals,
        )];
        world
    }

    /// Arc 13 QA-OMP-RAISE-FD-IDENTITY: pane identity (`gentle raise`, the doctor) applies the same
    /// open-file rule as reconcile — a process's unique proven Session names the pane, even with
    /// no resume argv, and overrides a stale one.
    #[test]
    fn an_omp_pane_is_named_by_the_session_file_its_process_holds() {
        for argv in [None, Some("s-a")] {
            match omp_fd_world(argv, &["s-b"]).ask() {
                PaneIdentity::Identified { session, .. } => assert_eq!(
                    session,
                    omp_card("s-b"),
                    "argv {argv:?}: the file proves B, so the pane holds B"
                ),
                other => panic!("argv {argv:?}: expected B identified, got {other:?}"),
            }
        }
    }

    /// Two different proven files decide nothing (reconcile's ambiguity rule); the argv hint, if
    /// any, stands — exactly as it does for liveness.
    #[test]
    fn ambiguous_session_files_leave_the_argv_hint_standing() {
        match omp_fd_world(Some("s-a"), &["s-a", "s-b"]).ask() {
            PaneIdentity::Identified { session, .. } => assert_eq!(session, omp_card("s-a")),
            other => panic!("expected the argv hint A, got {other:?}"),
        }
    }
}
