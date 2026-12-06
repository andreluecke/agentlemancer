//! The e2e journeys' window into a running sidebar (J16, `ADR-0024`): an observer that appends
//! typed facts about private production compositions to a JSON-lines log, a file-backed monotonic
//! clock, and a trace sink whose first write fails.
//!
//! Present in every debug build — what `cargo build`, `cargo test` and the e2e journeys use — and
//! absent from release builds unless they ask for it with `--features agentlemancer/e2e-probe`.
//! Without it [`Probe`] is uninhabited, so the runtime's `Option<Probe>` is zero-sized and every
//! observation site is dead code; no `AGENTLEMANCER_E2E_*` variable is read, the clock is always
//! the run-local `Instant`, and the tick trace always opens its regular-file path.
//!
//! The probe observes; it never controls. Fixture commands are consumed by fixture-owned
//! subprocess shims, while this module only appends facts after the real shell did something.

#[cfg(not(any(test, debug_assertions, feature = "e2e-probe")))]
pub(super) use inert::{Probe, SnapshotMarkers};
#[cfg(test)]
pub(super) use observing::InstalledState;
#[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
pub(super) use observing::{Probe, SnapshotMarkers, controlled_elapsed};

/// Selects the run-local `Instant` source, or the e2e sandbox's file-backed monotonic source.
pub(super) fn elapsed_source() -> super::ElapsedSource {
    #[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
    if let Some(path) = std::env::var_os(observing::ELAPSED_PATH_VAR) {
        return super::ElapsedSource::Controlled(std::path::PathBuf::from(path));
    }
    super::ElapsedSource::System(std::time::Instant::now())
}

/// The trace sink the e2e sandbox asked to replace the regular file with, if it did: one whose
/// first write fails deterministically.
///
/// Both the failure selector and the control root must be set; without the control root the
/// selector is ignored, so this cannot become a second production trace mode (`ADR-0024`).
pub(super) fn failing_trace_sink() -> Option<Box<dyn std::io::Write + Send>> {
    #[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
    {
        let control_root = std::env::var_os(observing::CONTROL_ROOT_VAR).is_some();
        let wants_first_write =
            std::env::var(observing::TRACE_FAILURE_VAR).ok().as_deref() == Some("first_write");
        if control_root && wants_first_write {
            return Some(Box::new(observing::FailingTraceSink));
        }
    }
    None
}

#[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
mod observing {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    use agentlemancer_core::domain::Timestamp;
    use agentlemancer_core::reconcile::RepoResolution;
    use agentlemancer_core::tick_schedule::{ElapsedMillis, GatherRequestId};
    use agentlemancer_event_log::DeliveredEvent;

    use crate::gather;
    use crate::run::Shell;

    /// The file holding the injected monotonic elapsed value, in plain integer milliseconds.
    /// Mirrors `agentlemancer_e2e::snappy_tick::ELAPSED_PATH_VAR`.
    pub(in crate::run) const ELAPSED_PATH_VAR: &str = "AGENTLEMANCER_E2E_ELAPSED_MILLIS_FILE";

    /// The directory the probe appends its observation log to. Mirrors
    /// `agentlemancer_e2e::snappy_tick::CONTROL_ROOT_VAR`.
    pub(in crate::run) const CONTROL_ROOT_VAR: &str = "AGENTLEMANCER_E2E_TICK_CONTROL_ROOT";

    /// The request for a trace sink whose first write fails, honoured only beside
    /// [`CONTROL_ROOT_VAR`]. Mirrors `agentlemancer_e2e::snappy_tick::TRACE_FAILURE_VAR`.
    pub(in crate::run) const TRACE_FAILURE_VAR: &str = "AGENTLEMANCER_E2E_TICK_TRACE_FAILURE";

    /// The deterministic first-write failure: the one trace failure that cannot be produced
    /// hermetically with a file path.
    pub(in crate::run) struct FailingTraceSink;

    impl std::io::Write for FailingTraceSink {
        fn write(&mut self, _bytes: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("J16 injected first-write failure"))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Reads the sandbox's file clock. A file that is missing or unparseable is ordinary sandbox
    /// input: it reads as zero, which can only make a cadence read as due — never falsely fresh
    /// (`ADR-0024`).
    pub(in crate::run) fn controlled_elapsed(path: &Path) -> ElapsedMillis {
        let millis = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| text.trim().parse::<u64>().ok())
            .unwrap_or(0);
        ElapsedMillis::new(millis)
    }

    /// Four independently sourced markers extracted from one accepted snapshot before it is
    /// installed, plus the repository answers the installation's enriched-folder count is
    /// recomputed from.
    #[derive(Debug, Clone)]
    pub(in crate::run) struct SnapshotMarkers {
        panes: u64,
        processes: u64,
        repositories: u64,
        screens: u64,
        repos: Vec<RepoResolution>,
    }

    impl SnapshotMarkers {
        /// The markers of the one value production is about to install.
        pub(in crate::run) fn of(gathered: &gather::Gathered) -> Self {
            Self {
                panes: count(gathered.snapshot.panes.len()),
                processes: count(gathered.snapshot.processes.len()),
                repositories: count(gathered.snapshot.repos.len()),
                screens: count(gathered.snapshot.screens.len()),
                repos: gathered.snapshot.repos.clone(),
            }
        }
    }

    /// What one installation actually put into the shell, read back out of `Shell`'s own fields
    /// after the installation returned.
    ///
    /// One post-install observable per gathered field: `panes` and `processes` are the installed
    /// vectors themselves; `enriched_folders` is the number of Raised folders the snapshot's
    /// repository answers enriched, which only `snapshot.repos` can answer for, and `crypts` is
    /// the rendered half of the same field; `screen_corroborated` counts the Cards whose state
    /// Rule Sc produced, the only trace a screen read leaves behind. `cards` is the joint
    /// consequence of all four.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::run) struct InstalledState {
        pub(in crate::run) panes: u64,
        pub(in crate::run) processes: u64,
        pub(in crate::run) cards: u64,
        pub(in crate::run) crypts: u64,
        pub(in crate::run) enriched_folders: u64,
        pub(in crate::run) screen_corroborated: u64,
        pub(in crate::run) touch_baseline_inactive: u64,
    }

    impl InstalledState {
        /// Reads the installed state from `shell`, after the snapshot `markers` came from was
        /// installed.
        pub(in crate::run) fn read(shell: &Shell, markers: &SnapshotMarkers) -> Self {
            Self {
                panes: count(shell.panes.len()),
                processes: count(shell.processes.len()),
                cards: count(shell.derived.cards.len()),
                crypts: count(shell.derived.crypts.len()),
                enriched_folders: count(
                    agentlemancer_core::finder::raised_folder_facts(
                        &shell.derived.cards,
                        &markers.repos,
                    )
                    .len(),
                ),
                screen_corroborated: count(
                    shell
                        .derived
                        .cards
                        .iter()
                        .filter(|card| {
                            matches!(
                                card.reason,
                                agentlemancer_core::domain::StateReason::ScreenCorroborated
                            )
                        })
                        .count(),
                ),
                touch_baseline_inactive: count(shell.ui.armed().map_or(0, |armed| {
                    shell
                        .panes
                        .iter()
                        .filter(|pane| armed.was_inactive(pane.pane))
                        .count()
                })),
            }
        }
    }

    fn count(len: usize) -> u64 {
        u64::try_from(len).unwrap_or(u64::MAX)
    }

    /// The observation log's writer, present only when the sandbox's control root is set.
    pub(in crate::run) struct Probe {
        observations: PathBuf,
        next_removal_attempt: u64,
        /// The attempt identity of every removal in flight, keyed by the worktree folder being
        /// removed: minted when the attempt begins, spent when its outcome is reported.
        removals: BTreeMap<PathBuf, u64>,
    }

    impl Probe {
        /// The observation log's name inside the control root, shared with the fixture's readers.
        const OBSERVATIONS_FILE: &str = "observations.jsonl";

        /// Opens the probe when the sandbox's control root is set; absent, no probe and no path
        /// exists.
        pub(in crate::run) fn from_environment() -> Option<Self> {
            let root = std::env::var_os(CONTROL_ROOT_VAR)?;
            Some(Self::writing_to(
                PathBuf::from(root).join(Self::OBSERVATIONS_FILE),
            ))
        }

        /// A probe appending to `observations`.
        pub(in crate::run) const fn writing_to(observations: PathBuf) -> Self {
            Self {
                observations,
                next_removal_attempt: 0,
                removals: BTreeMap::new(),
            }
        }

        /// Appends one typed production fact as one standalone JSON line.
        fn append(&self, value: &serde_json::Value) {
            // Observation-only and best-effort: a fixture-controlled file that cannot be opened
            // is an instruction to drop that fact, never a reason to disturb the sidebar.
            let Ok(mut file) = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&self.observations)
            else {
                return;
            };
            let _ = Self::write_line(&mut file, value);
        }

        /// Writes `value` and its newline as **one** write.
        ///
        /// The log is shared with J16's own appenders — the fixture and its PATH shims, which run
        /// while the worker crosses them — and an `O_APPEND` write lands whole, but only one
        /// write is: `writeln!` hands a `Value` over token by token, and another process's line
        /// landing between two tokens corrupts both lines, losing the fact J16 was waiting for.
        pub(in crate::run) fn write_line(
            out: &mut impl std::io::Write,
            value: &serde_json::Value,
        ) -> std::io::Result<()> {
            let mut line = value.to_string();
            line.push('\n');
            out.write_all(line.as_bytes())
        }

        /// Records a request only after it has been posted to the production worker, together
        /// with the monotonic elapsed reading that request was actually built from.
        ///
        /// The elapsed value is what makes the record *correlatable*: J16 injects a monotonic
        /// value through a file, and a request posted before that write is indistinguishable from
        /// one posted after it unless the request says which reading it used.
        pub(in crate::run) fn gather_requested(
            &self,
            request: GatherRequestId,
            elapsed: ElapsedMillis,
        ) {
            self.append(&serde_json::json!({
                "observation": "gather_requested",
                "request": request.as_u64(),
                "elapsed": elapsed.as_u64(),
            }));
        }

        /// Records publication from the markers the accepted envelope carried **and** from the
        /// state `shell` holds once that envelope has been installed.
        ///
        /// The installed state is read back out of `shell` *after* the installation returns, so
        /// each of the envelope's four fields has an observable consequence to be held to rather
        /// than being compared with itself. `started_at` is the accepted snapshot's own
        /// wall-clock stamp, the same value the tick trace writes as `gather_started_at` — the
        /// join key that lets J16 name which envelope did and did not earn a trace line.
        pub(in crate::run) fn snapshot_published(
            &self,
            shell: &Shell,
            request: GatherRequestId,
            started_at: Timestamp,
            markers: &SnapshotMarkers,
        ) {
            let installed = InstalledState::read(shell, markers);
            self.append(&serde_json::json!({
                "observation": "snapshot_published",
                "request": request.as_u64(),
                "started_at": started_at.as_millis(),
                "markers": {
                    "panes": markers.panes,
                    "processes": markers.processes,
                    "repositories": markers.repositories,
                    "screens": markers.screens,
                },
                "installed": {
                    "panes": installed.panes,
                    "processes": installed.processes,
                    "cards": installed.cards,
                    "crypts": installed.crypts,
                    "enriched_folders": installed.enriched_folders,
                    "screen_corroborated": installed.screen_corroborated,
                    "touch_baseline_inactive": installed.touch_baseline_inactive,
                },
            }));
        }

        /// Records a stale envelope only after production rejected it whole, with the stamp that
        /// envelope would have written into the tick trace had it been accepted.
        pub(in crate::run) fn snapshot_dropped(
            &self,
            request: GatherRequestId,
            started_at: Timestamp,
        ) {
            self.append(&serde_json::json!({
                "observation": "snapshot_dropped",
                "request": request.as_u64(),
                "started_at": started_at.as_millis(),
            }));
        }

        /// Mints the identity shared by one removal attempt's invalidation and report
        /// observations, for the worktree at `row`.
        pub(in crate::run) fn removal_began(&mut self, row: &Path) {
            let attempt = self.next_removal_attempt;
            self.next_removal_attempt = self.next_removal_attempt.saturating_add(1);
            self.removals.insert(row.to_path_buf(), attempt);
        }

        /// Records that the whole worker-owned cache was invalidated for `row`'s attempt.
        pub(in crate::run) fn repo_cache_invalidated(&self, row: &Path) {
            let Some(attempt) = self.removals.get(row) else {
                return;
            };
            self.append(&serde_json::json!({
                "observation": "repo_cache_invalidated",
                "attempt": attempt,
            }));
        }

        /// Records `row`'s outcome immediately before the ordinary report surface receives it,
        /// ending the attempt.
        pub(in crate::run) fn removal_reported(&mut self, row: &Path, succeeded: bool) {
            let Some(attempt) = self.removals.remove(row) else {
                return;
            };
            self.append(&serde_json::json!({
                "observation": "removal_reported",
                "attempt": attempt,
                "outcome": if succeeded { "succeeded" } else { "failed" },
            }));
        }

        /// Records one delivered event only after the authoritative fold absorbed it.
        pub(in crate::run) fn event_folded(&self, delivered: &DeliveredEvent) {
            self.append(&serde_json::json!({
                "observation": "event_folded",
                "event": delivered.line,
            }));
        }

        /// Records that production's bounded writer shutdown confirmed its queued records were
        /// drained.
        pub(in crate::run) fn trace_drained(&self) {
            self.append(&serde_json::json!({
                "observation": "trace_drained",
            }));
        }
    }

    /// The probe's environment names are the e2e fixture's, byte for byte: the two crates cannot
    /// share one constant across the shipping boundary, so the mirror is pinned here.
    #[cfg(test)]
    mod mirror_tests {
        #[test]
        fn the_environment_names_are_the_fixtures() {
            assert_eq!(
                (
                    super::ELAPSED_PATH_VAR,
                    super::CONTROL_ROOT_VAR,
                    super::TRACE_FAILURE_VAR
                ),
                (
                    agentlemancer_e2e::snappy_tick::ELAPSED_PATH_VAR,
                    agentlemancer_e2e::snappy_tick::CONTROL_ROOT_VAR,
                    agentlemancer_e2e::snappy_tick::TRACE_FAILURE_VAR
                )
            );
        }
    }
}

#[cfg(not(any(test, debug_assertions, feature = "e2e-probe")))]
mod inert {
    use std::path::Path;

    use agentlemancer_core::domain::Timestamp;
    use agentlemancer_core::tick_schedule::{ElapsedMillis, GatherRequestId};
    use agentlemancer_event_log::DeliveredEvent;

    use crate::gather;
    use crate::run::Shell;

    /// No probe can exist in a shipping build: `Option<Probe>` is zero-sized and always `None`.
    pub(in crate::run) enum Probe {}

    /// Nothing is extracted from a snapshot no probe will read.
    pub(in crate::run) struct SnapshotMarkers;

    impl SnapshotMarkers {
        /// Nothing, for the no-probe build.
        pub(in crate::run) const fn of(_gathered: &gather::Gathered) -> Self {
            Self
        }
    }

    impl Probe {
        /// Always `None`: no environment variable is read.
        pub(in crate::run) const fn from_environment() -> Option<Self> {
            None
        }

        pub(in crate::run) const fn gather_requested(
            &self,
            _request: GatherRequestId,
            _elapsed: ElapsedMillis,
        ) {
            match *self {}
        }

        pub(in crate::run) const fn snapshot_published(
            &self,
            _shell: &Shell,
            _request: GatherRequestId,
            _started_at: Timestamp,
            _markers: &SnapshotMarkers,
        ) {
            match *self {}
        }

        pub(in crate::run) const fn snapshot_dropped(
            &self,
            _request: GatherRequestId,
            _started_at: Timestamp,
        ) {
            match *self {}
        }

        pub(in crate::run) const fn removal_began(&mut self, _row: &Path) {
            match *self {}
        }

        pub(in crate::run) const fn repo_cache_invalidated(&self, _row: &Path) {
            match *self {}
        }

        pub(in crate::run) const fn removal_reported(&mut self, _row: &Path, _succeeded: bool) {
            match *self {}
        }

        pub(in crate::run) const fn event_folded(&self, _delivered: &DeliveredEvent) {
            match *self {}
        }

        pub(in crate::run) const fn trace_drained(&self) {
            match *self {}
        }
    }
}
