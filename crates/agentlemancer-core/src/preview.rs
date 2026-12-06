//! The cockpit preview (`ADR-0034`): the monochrome tail of the selected agent's own pane, read
//! on its own port method ([`Mux::read_preview`](crate::ports::Mux::read_preview)) by its own lane,
//! and only while the detail pane draws it.
//!
//! Pure: the values the lane and the shell exchange, the read's row split and inert mint, and
//! [`PreviewSchedule`] — the lane's whole decision as a state machine with time as data (R24,
//! step0 F-5). The thread that drives it lives in the binary; it owns no rule here.
//!
//! **Never the rule engine's read.** The engine's [`ScreenObservation`](crate::screen::ScreenObservation)
//! is matched and dropped and never reaches this module; the preview's text never reaches a Card,
//! a reason, a notice, the tick trace or `state.json` (`ADR-0034`, "the whole amendment of never
//! rendered").
//!
//! **Bounded twice** (`ADR-0016` rule 3): at most one read in flight, and at least
//! [`PREVIEW_CADENCE_MILLIS`] between two read starts whatever commands arrive — no command resets
//! the deadline. **Only a tick makes a pane fresh** (R30): a target carries the instant the shell
//! accepted the tick that verified its pane, and a pane verified [`PREVIEW_PERMIT_MILLIS`] or more
//! ago is not read, whatever the operator does in the UI.

use crate::domain::{CardId, InertText, PaneId, VerifiedPane};
use crate::ports::MuxError;
use crate::tick_schedule::ElapsedMillis;

/// The least time between two read starts, in monotonic milliseconds (about 2 Hz, `ADR-0034`).
pub const PREVIEW_CADENCE_MILLIS: u64 = 500;

/// A pane verified by a tick accepted this long ago, or longer, is not read (R30): the same
/// freshness bound zoom uses ([`FRESH_TICK_MILLIS`](crate::plan::FRESH_TICK_MILLIS)).
pub const PREVIEW_PERMIT_MILLIS: u64 = crate::plan::FRESH_TICK_MILLIS;

/// One read of one pane: every row its own minted value (`ADR-0026` R5), so no value can author
/// line structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanePreview {
    /// The Card whose pane was read.
    pub card: CardId,
    /// The pane that was read.
    pub pane: PaneId,
    /// When the read started, on the shell's monotonic clock (`ADR-0024`).
    pub read_at: ElapsedMillis,
    /// The rows in screen order; the UI draws the last ones that fit.
    pub rows: Vec<InertText>,
}

/// What one read produced: the rows, or a fixed reason that carries none of the mux's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewReading {
    /// The read answered.
    Read(PanePreview),
    /// The read failed, or the lane is gone; the previous rows are dropped, never shown as current.
    Failed {
        /// The Card the read was for.
        card: CardId,
        /// The pane the read was for.
        pane: PaneId,
        /// When the read started (or, for [`PreviewFailure::LaneStopped`], when the shell saw the
        /// lane gone).
        at: ElapsedMillis,
        /// Why, as a closed set of fixed labels.
        why: PreviewFailure,
    },
}

impl PreviewReading {
    /// Which target this reading belongs to: a reading is drawn only for its own identity.
    #[must_use]
    pub fn identity(&self) -> PreviewIdentity {
        match self {
            Self::Read(preview) => PreviewIdentity {
                card: preview.card.clone(),
                pane: preview.pane,
            },
            Self::Failed { card, pane, .. } => PreviewIdentity {
                card: card.clone(),
                pane: *pane,
            },
        }
    }
}

/// Why a preview shows a fixed label instead of rows. Carries no payload: the mux's own text
/// (`MuxError::CommandFailed`'s verbatim stderr) never leaves the lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewFailure {
    /// The mux ran and refused: the pane is gone, or the mux said no.
    NotReadable,
    /// The read did not finish inside the adapter's bound.
    TimedOut,
    /// `wezterm` could not be run at all.
    MuxUnavailable,
    /// What came back was not text.
    NotText,
    /// The preview lane itself has ended (R34); nothing restarts it.
    LaneStopped,
}

impl PreviewFailure {
    /// The fixed reason for one failed read, matched exhaustively and without the error's payload:
    /// `CommandFailed` → [`Self::NotReadable`], `Timeout` → [`Self::TimedOut`],
    /// `Unavailable` → [`Self::MuxUnavailable`], `Unparseable` → [`Self::NotText`]; every
    /// action-only variant, which a read cannot produce, reads as [`Self::NotReadable`].
    #[must_use]
    pub const fn of(error: &MuxError) -> Self {
        match error {
            MuxError::CommandFailed { .. }
            | MuxError::MoveTargetUnresolved { .. }
            | MuxError::MoveWithinOneTab { .. }
            | MuxError::BanishFailedAfterArrival { .. }
            | MuxError::ArrivedButNotActivated { .. }
            | MuxError::ArgvUnquotable { .. } => Self::NotReadable,
            MuxError::Timeout { .. } => Self::TimedOut,
            MuxError::Unavailable { .. } => Self::MuxUnavailable,
            MuxError::Unparseable { .. } => Self::NotText,
        }
    }
}

/// A target's identity: what decides whether a reading still belongs on screen, and whether a
/// `Watch` names a new target or renews the held one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewIdentity {
    /// The selected Card.
    pub card: CardId,
    /// Its pane.
    pub pane: PaneId,
}

/// What the UI asks to read for this frame (the gate); `None` from the planner means
/// read nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTarget {
    /// The selected Card.
    pub card: CardId,
    /// Its pane, verified by the latest accepted tick.
    pub pane: VerifiedPane,
    /// When the shell accepted the tick that minted `pane` (R30): never the instant of the
    /// keystroke, resize or reopen that produced this target.
    pub verified_at: ElapsedMillis,
}

impl PreviewTarget {
    /// The target's identity, without its permit.
    #[must_use]
    pub fn identity(&self) -> PreviewIdentity {
        PreviewIdentity {
            card: self.card.clone(),
            pane: self.pane.pane(),
        }
    }
}

/// Splits one read into rows on `\n` and mints each row on its own (`ADR-0026` R5). The newline
/// that ends the last row is a terminator, not an extra empty row.
#[must_use]
pub fn rows_of(text: &str) -> Vec<InertText> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.split('\n').map(InertText::from_untrusted).collect()
}

/// What the shell tells the lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewCommand {
    /// Read this target (a new identity), or renew the held one's permit (the same identity).
    Watch(PreviewTarget),
    /// Read nothing until the next `Watch`.
    Stop,
    /// End the lane; wins over everything queued before or after it.
    Shutdown,
}

/// The lane's next move, as [`PreviewSchedule::next`] decides it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewStep {
    /// Start one read of this target now (the schedule has marked it started).
    Read(PreviewTarget),
    /// Nothing may start before this instant; wait for it or for a command.
    WaitUntil(ElapsedMillis),
    /// Nothing to read until a command arrives.
    Idle,
    /// Return: the lane is shut down.
    Exit,
}

/// The preview lane's whole decision, pure, with time as data (R24).
///
/// The driver drains its command channel into [`Self::on_command`] before every decision, so a
/// queued `Stop` or a newer `Watch` is always applied before the next read starts.
#[derive(Debug, Clone, Default)]
pub struct PreviewSchedule {
    target: Option<PreviewTarget>,
    last_start: Option<ElapsedMillis>,
    in_flight: bool,
    shut_down: bool,
}

impl PreviewSchedule {
    /// A schedule holding no target, with no read ever started.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one command; the caller applies them in arrival order.
    ///
    /// A `Watch` of the held identity keeps whichever of the two permits is **later**, so a
    /// `Watch` re-sent from the same (or an older) tick never extends freshness; it never
    /// schedules an extra read. A `Watch` of another identity replaces the target with its own
    /// permit, which a selection change does not move. `Stop` drops the target; `Shutdown` is
    /// final.
    pub fn on_command(&mut self, command: PreviewCommand) {
        if self.shut_down {
            return;
        }
        match command {
            PreviewCommand::Watch(target) => match &self.target {
                Some(held)
                    if held.identity() == target.identity()
                        && held.verified_at > target.verified_at => {}
                Some(_) | None => self.target = Some(target),
            },
            PreviewCommand::Stop => self.target = None,
            PreviewCommand::Shutdown => {
                self.shut_down = true;
                self.target = None;
            }
        }
    }

    /// Decides the next step at `now`, and marks a returned `Read` as started.
    ///
    /// `Read` only when no read is in flight, a target is held, its pane is fresh
    /// (`now − verified_at < PREVIEW_PERMIT_MILLIS`) and `now ≥ last start + PREVIEW_CADENCE_MILLIS`;
    /// otherwise `WaitUntil` the cadence deadline, or `Idle` when only a command can change the
    /// answer.
    pub fn next(&mut self, now: ElapsedMillis) -> PreviewStep {
        if self.shut_down {
            return PreviewStep::Exit;
        }
        if self.in_flight {
            return PreviewStep::Idle;
        }
        let Some(target) = &self.target else {
            return PreviewStep::Idle;
        };
        if now.as_u64().saturating_sub(target.verified_at.as_u64()) >= PREVIEW_PERMIT_MILLIS {
            return PreviewStep::Idle;
        }
        if let Some(last) = self.last_start {
            let due = last.as_u64().saturating_add(PREVIEW_CADENCE_MILLIS);
            if now.as_u64() < due {
                return PreviewStep::WaitUntil(ElapsedMillis::new(due));
            }
        }
        let read = target.clone();
        self.last_start = Some(now);
        self.in_flight = true;
        PreviewStep::Read(read)
    }

    /// The read [`Self::next`] started has returned, whatever it answered.
    pub fn finished(&mut self) {
        self.in_flight = false;
    }
}
