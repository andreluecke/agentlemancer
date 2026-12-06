//! Round-1 F-6 (class: *a deadline bounds the child, its group and the wait for its output*): the
//! shared live-protocol runner `agentlemancer_e2e::bounded::run_bounded`, against fixture-owned
//! children only (`/bin/sh` in an empty environment — no agent, no network, no real HOME).
//!
//! Hermetic and fast; not `#[ignore]`d.

use std::process::Command;
use std::time::{Duration, Instant};

use agentlemancer_e2e::bounded::run_bounded;

/// Unwraps a step of a fixture or a read, failing the test with what the step answered.
trait Must<T> {
    fn must(self) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("a step of the test failed: {error:?}"),
        }
    }
}

fn sh(script: &str) -> Command {
    let mut command = Command::new("/bin/sh");
    command.env_clear().args(["-c", script]);
    command
}

#[test]
fn output_larger_than_a_pipe_is_drained_while_the_child_runs() {
    // 1 MiB on stdout and 256 KiB on stderr: far past a pipe's 64 KiB, so a runner that reads only
    // after the child exits would block the child until its deadline.
    let started = Instant::now();
    let output = run_bounded(
        sh("head -c 1048576 /dev/zero; head -c 262144 /dev/zero >&2"),
        "a child with more output than a pipe holds",
        Duration::from_secs(60),
    )
    .must();
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 1_048_576, "every stdout byte kept");
    assert_eq!(output.stderr.len(), 262_144, "every stderr byte kept");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "a pipe-capacity output cost {:?}: the child waited on its own pipe",
        started.elapsed()
    );
}

#[test]
fn a_descendant_holding_the_output_handle_does_not_outlive_the_deadline() {
    // The leader exits at once; a member of its group keeps stdout open for 30 s. The group is
    // killed on the normal path, so the runner answers promptly (round-1 probe: the old runner took
    // as long as the descendant lived).
    let started = Instant::now();
    let output = run_bounded(
        sh("sleep 30 & echo started"),
        "a leader that leaves an output-holding member",
        Duration::from_secs(60),
    )
    .must();
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "started");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the runner waited {:?} for a descendant's inherited handle",
        started.elapsed()
    );
}

#[test]
fn a_leader_past_its_deadline_is_an_error_within_a_bounded_time() {
    let started = Instant::now();
    let Err(error) = run_bounded(
        sh("sleep 30 & echo held; wait"),
        "a held leader",
        Duration::from_millis(300),
    ) else {
        panic!("a leader past its deadline must be an error");
    };
    let said = format!("{error:#}");
    assert!(
        said.contains("did not finish within") && said.contains("held"),
        "the error names the deadline and what the child had printed: {said}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the deadline answered after {:?}",
        started.elapsed()
    );
}
