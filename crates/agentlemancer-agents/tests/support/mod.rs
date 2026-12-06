//! Shared by the integration tests that start a never-exiting fake reporter: the one cleanup
//! that signals every reporter which recorded its pid, and the bounded wait that confirms none
//! can still run. A module, not a test target.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_testkit::can_still_run;

/// The system `kill` the cleanup signals through: an absolute path, as `agentlemancer_system`'s own
/// group kill (`ps::KILL_BIN`), so nothing planted on a `PATH` receives a reporter's pid.
pub const SYSTEM_KILL: &str = "/bin/kill";

/// Every pid recorded as `<records>/<pid>.pid` by a reporter (`echo $$ > '<records>/'$$.pid`).
/// A record still being written (empty or partial) is not counted yet.
pub fn recorded_reporter_pids(records: &Path) -> Vec<u32> {
    let entries = fs::read_dir(records);
    assert!(
        entries.is_ok(),
        "records {}: {entries:?}",
        records.display()
    );
    entries
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "pid"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .filter(|text| text.ends_with('\n'))
        .filter_map(|text| text.trim().parse::<u32>().ok())
        .collect()
}

/// Signals every reporter that recorded its pid in `records` through `kill_bin` (production:
/// [`SYSTEM_KILL`]; a boundary test: a recording stand-in), in a cleared environment with no
/// stdin, so nothing of the test process — its `HOME`, `PATH`, XDG roots, any
/// `PI_CODING_AGENT_DIR` — reaches the signalling child. Returns the pids signalled.
pub fn kill_recorded_reporters(records: &Path, kill_bin: &Path) -> Vec<u32> {
    let pids = recorded_reporter_pids(records);
    for pid in &pids {
        let _ = Command::new(kill_bin)
            .arg("--")
            .arg(pid.to_string())
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    pids
}

/// Waits, bounded by `bound`, until none of `pids` can still run. A killed reporter is orphaned
/// (node spawned it detached and exited), and where nothing reaps orphans its zombie entry stays
/// forever, so "can still run" is `agentlemancer_testkit::can_still_run`, which counts a zombie as
/// gone. A survivor at the bound fails the test, naming it.
pub fn wait_until_gone(pids: &[u32], bound: Duration) {
    let deadline = Instant::now() + bound;
    loop {
        let survivors: Vec<u32> = pids
            .iter()
            .copied()
            .filter(|&pid| can_still_run(pid))
            .collect();
        if survivors.is_empty() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "reporters survived their kill: {survivors:?}"
        );
        std::thread::yield_now();
    }
}
