//! The one place agentlemancer reads a clock.
//!
//! **Time is data** (ARCHITECTURE.md, "Cross-cutting invariants"): the pure core never reads a
//! clock, it computes freshness from `Timestamp` values the shell hands it. So the shell needs
//! exactly one reading per pass, and exactly one function that takes it — otherwise two parts of
//! one tick could disagree about what "now" is, and a Card's freshness would depend on which
//! one happened to run first.
//!
//! Both callers are here for the same reason: the run loop stamps a `TickSnapshot`, and the hook
//! reporter stamps the event it appends.

use std::time::SystemTime;

use agentlemancer_core::domain::Timestamp;

/// Wall-clock milliseconds since the Unix epoch.
///
/// Converted by `Timestamp::from_system_time`, so saturating, never wrapping: a system clock set
/// absurdly far ahead yields `i64::MAX` rather than a wrapped negative, and one set before the
/// epoch yields a negative value as found. Nothing is clamped into a plausible range — a skewed
/// clock is a real observation, and the core's freshness arithmetic is written to survive one
/// (`Timestamp::saturating_millis_since`).
///
/// Ordering of hook events never depends on this: within a Session, the event log's line order,
/// corrected within a spawn run (omp's or opencode's) by the reporter's pid, is authoritative
/// (`agentlemancer_event_log::HookEventV1`, "Ordering"); the reporter's `at` only bounds a run.
#[must_use]
pub fn now() -> Timestamp {
    Timestamp::from_system_time(SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::now;

    #[test]
    fn the_clock_reads_a_plausible_wall_clock_in_milliseconds() {
        // Not a test of *when* — that would be a test of the machine's clock. It pins the
        // unit: milliseconds since the epoch, not seconds and not nanoseconds, which is the
        // one thing a caller can get wrong invisibly.
        let millis = now().as_millis();

        assert!(
            millis > 1_600_000_000_000,
            "expected milliseconds since the epoch, got {millis}"
        );
        assert!(
            millis < 100_000_000_000_000,
            "expected milliseconds since the epoch, got something far larger: {millis}"
        );
    }
}
