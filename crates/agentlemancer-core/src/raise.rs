//! What the cockpit may say after it asked `WezTerm` to raise another window (ruling OP-12, ADR-0038).
//!
//! A raise request is one escape written to the cockpit's own terminal (`ADR-0036`); nothing observable answers it
//! directly. The only evidence left is what `wezterm cli list-clients` reports of the focused pane, and a client's
//! `focused_pane_id` **persists when `WezTerm` loses OS focus** (`ports::FocusReading`): two fresh readings that name the
//! target prove what the *client reports*, never that a window is in front. So [`RaiseReport`] answers only "the
//! client reports the pane focused" or "it does not", and nothing in the cockpit says a window was *raised*.
//!
//! Pure and time-as-data: the shell hands it each accepted tick's reading with the [`GatherRequestId`] that
//! requested the gather and the moment it was accepted.

use crate::domain::{PaneId, Timestamp};
use crate::ports::FocusReading;
use crate::tick_schedule::GatherRequestId;

/// How long after the request was written a report may still be made: the deadline of "its client reports that pane
/// focused" (A24).
pub const RAISE_REPORT_MILLIS: i64 = 4_000;

/// How many consecutive fresh readings must name the target before the client is said to report it focused (A24).
pub const RAISE_REPORT_RUN: u8 = 2;

/// Where a [`RaiseReport`] stands after a reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaiseWait {
    /// Still waiting: neither the run nor the deadline is reached.
    Waiting,
    /// [`RAISE_REPORT_RUN`] consecutive fresh readings named the target inside the deadline.
    Reported,
    /// The deadline passed without such a run.
    Unreported,
}

/// One raise request's wait for the client's report: the pane asked for, the gather request after which a reading is
/// fresh, the deadline and the run of consecutive fresh readings naming the pane so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RaiseReport {
    pane: PaneId,
    barrier: GatherRequestId,
    deadline: Timestamp,
    run: u8,
}

impl RaiseReport {
    /// Starts waiting at `now` for a client to report `pane` focused. `barrier` is the highest [`GatherRequestId`]
    /// posted when the request was written: a reading whose gather was requested at or before it may predate the
    /// request and is history.
    #[must_use]
    pub const fn new(pane: PaneId, barrier: GatherRequestId, now: Timestamp) -> Self {
        Self {
            pane,
            barrier,
            deadline: Timestamp::new(now.as_millis().saturating_add(RAISE_REPORT_MILLIS)),
            run: 0,
        }
    }

    /// The pane the request named.
    #[must_use]
    pub const fn pane(&self) -> PaneId {
        self.pane
    }

    /// Takes one accepted tick's `reading`, whose gather was requested as `request`, at `now`.
    ///
    /// Past the deadline: [`RaiseWait::Unreported`]. A reading whose `request` is at or before the barrier changes
    /// nothing. A fresh `Known(target)` raises the run by one, and [`RAISE_REPORT_RUN`] of them in a row are
    /// [`RaiseWait::Reported`]; any other fresh reading — another pane, no clients, no field, ambiguous, an
    /// unreachable listing — resets the run to nothing.
    pub fn deliver(
        &mut self,
        reading: FocusReading,
        request: GatherRequestId,
        now: Timestamp,
    ) -> RaiseWait {
        if now.saturating_millis_since(self.deadline) > 0 {
            return RaiseWait::Unreported;
        }
        if request <= self.barrier {
            return RaiseWait::Waiting;
        }
        match reading {
            FocusReading::Known(pane) if pane == self.pane => {
                self.run = self.run.saturating_add(1);
                if self.run >= RAISE_REPORT_RUN {
                    return RaiseWait::Reported;
                }
            }
            FocusReading::Known(_)
            | FocusReading::NoClients
            | FocusReading::NoFocusField
            | FocusReading::Ambiguous
            | FocusReading::Unreachable => self.run = 0,
        }
        RaiseWait::Waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: PaneId = PaneId::new(9);

    fn id(value: u64) -> GatherRequestId {
        GatherRequestId::new(value)
    }

    fn at(offset: i64) -> Timestamp {
        Timestamp::new(1_000_000 + offset)
    }

    fn report() -> RaiseReport {
        RaiseReport::new(TARGET, id(5), at(0))
    }

    #[test]
    fn two_consecutive_fresh_readings_naming_the_pane_are_a_report() {
        let mut report = report();
        assert_eq!(
            report.deliver(FocusReading::Known(TARGET), id(6), at(100)),
            RaiseWait::Waiting
        );
        assert_eq!(
            report.deliver(FocusReading::Known(TARGET), id(7), at(200)),
            RaiseWait::Reported
        );
    }

    #[test]
    fn a_reading_requested_at_or_before_the_barrier_is_history() {
        let mut report = report();
        for request in [id(4), id(5)] {
            assert_eq!(
                report.deliver(FocusReading::Known(TARGET), request, at(100)),
                RaiseWait::Waiting
            );
        }
        assert_eq!(
            report.deliver(FocusReading::Known(TARGET), id(6), at(200)),
            RaiseWait::Waiting,
            "the history readings did not count toward the run"
        );
    }

    #[test]
    fn any_other_fresh_reading_resets_the_run() {
        for other in [
            FocusReading::Known(PaneId::new(2)),
            FocusReading::NoClients,
            FocusReading::NoFocusField,
            FocusReading::Ambiguous,
            FocusReading::Unreachable,
        ] {
            let mut report = report();
            assert_eq!(
                report.deliver(FocusReading::Known(TARGET), id(6), at(100)),
                RaiseWait::Waiting
            );
            assert_eq!(report.deliver(other, id(7), at(200)), RaiseWait::Waiting);
            assert_eq!(
                report.deliver(FocusReading::Known(TARGET), id(8), at(300)),
                RaiseWait::Waiting,
                "{other:?} broke the run"
            );
            assert_eq!(
                report.deliver(FocusReading::Known(TARGET), id(9), at(400)),
                RaiseWait::Reported
            );
        }
    }

    #[test]
    fn the_deadline_is_a_start_to_end_bound_of_exactly_four_seconds() {
        let mut report = report();
        assert_eq!(
            report.deliver(FocusReading::NoClients, id(6), at(RAISE_REPORT_MILLIS)),
            RaiseWait::Waiting,
            "a reading at the deadline itself is inside it"
        );
        assert_eq!(
            report.deliver(
                FocusReading::Known(TARGET),
                id(7),
                at(RAISE_REPORT_MILLIS + 1)
            ),
            RaiseWait::Unreported
        );
    }

    #[test]
    fn a_second_reading_past_the_deadline_is_never_a_report() {
        let mut report = report();
        assert_eq!(
            report.deliver(FocusReading::Known(TARGET), id(6), at(3_900)),
            RaiseWait::Waiting
        );
        assert_eq!(
            report.deliver(FocusReading::Known(TARGET), id(7), at(4_100)),
            RaiseWait::Unreported
        );
    }
}
