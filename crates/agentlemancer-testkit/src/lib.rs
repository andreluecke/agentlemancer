//! Test-only helpers shared by every crate's tests, so each hazard has one fix instead of a copy
//! per test file.
//!
//! - [`write_executable`]: the one way a test writes a program it (or a child) will exec.
//! - [`can_still_run`]: whether a pid names a process that can still run, counting a zombie as
//!   gone.
//!
//! Unix only, like agentlemancer itself. Never a dependency of a shipped binary.

use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Writes `body` to `path` as an executable (mode 755) through a `/bin/sh` child running
/// `cat > "$1" && chmod 755 "$1"`, and returns once that child has exited.
///
/// Why a child: a test binary runs its tests on many threads, and every `fork` copies the
/// forking process's open file descriptors. If this process held `path` open for writing, a fork
/// on another thread could carry that write descriptor into its child for a moment, and an exec
/// of `path` during that moment fails with `ETXTBSY` ("Text file busy"). Here the only write
/// descriptor lives in the `sh` child, which has closed it by the time this returns, so no fork in
/// this process can ever hold one. No lock, no retry, no sleep.
///
/// The writer runs with a cleared environment and `PATH=/usr/bin:/bin`, so nothing of the test
/// process's environment decides which `cat` and `chmod` run.
///
/// # Errors
///
/// The writer cannot start or be fed, or exits unsuccessfully. Each error names `path`.
pub fn write_executable(path: &Path, body: &str) -> io::Result<()> {
    let named = |what: &str, error: io::Error| {
        io::Error::new(
            error.kind(),
            format!("{what} the writer of {}: {error}", path.display()),
        )
    };
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|error| named("starting", error))?;
    // Fed, then the pipe closed (`take` drops it), so `cat` sees end of input; waited for even
    // when feeding failed, so no writer outlives the call.
    let fed = match child.stdin.take() {
        Some(mut stdin) => stdin
            .write_all(body.as_bytes())
            .map_err(|error| named("feeding", error)),
        None => Err(io::Error::other(format!(
            "the writer of {} has no stdin",
            path.display()
        ))),
    };
    let status = child.wait().map_err(|error| named("waiting for", error))?;
    fed?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "writing the executable {} failed: {status}",
            path.display()
        )))
    }
}

/// Whether `pid` names a process that can still run: on Linux its `/proc/<pid>/stat` state,
/// elsewhere (macOS has no procfs) [`can_still_run_by_ps`]'s answer.
///
/// No such process: gone. State `Z` (a corpse awaiting its reaper) or `X` (dead): gone too. A
/// killed orphan is reaped by PID 1 or the nearest subreaper, and where that reaps nothing (a
/// container whose PID 1 is `cargo test`) its process entry stays forever, so `kill -0` succeeds
/// on it forever: an entry is not a process that can run. Anything else, including an unreadable
/// answer, counts as running, so a bounded wait names it rather than passing.
#[must_use]
pub fn can_still_run(pid: u32) -> bool {
    runnable(&process_state(pid))
}

/// [`can_still_run`] as the non-Linux probe answers it, on every platform: a bounded
/// `/bin/ps -o state= -p <pid>` in a cleared environment, which prints `Z` for a corpse on Linux
/// and macOS and nothing for a pid that is gone. Public so a test can exercise the non-Linux path
/// on Linux too.
#[must_use]
pub fn can_still_run_by_ps(pid: u32) -> bool {
    runnable(&ps_state(pid))
}

/// The system `ps` the non-Linux probe asks: an absolute path, so nothing planted on a `PATH`
/// answers for it.
const SYSTEM_PS: &str = "/bin/ps";

/// How long the `ps` probe may take before its answer counts as unreadable.
const PS_BOUND: Duration = Duration::from_secs(5);

/// How long the `ps` probe sleeps between checks on its child.
const PS_POLL: Duration = Duration::from_millis(5);

enum State {
    Absent,
    Read(String),
    Unreadable,
}

fn runnable(state: &State) -> bool {
    match state {
        State::Absent => false,
        State::Read(state) => !matches!(state.chars().next(), Some('Z' | 'X')),
        State::Unreadable => true,
    }
}

#[cfg(target_os = "linux")]
fn process_state(pid: u32) -> State {
    let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return State::Absent;
    };
    // `pid (comm) S …`: `comm` may hold spaces and parentheses, so the state is the first field
    // after the last `)`.
    stat.rfind(')')
        .and_then(|close| stat.get(close + 1..))
        .and_then(|rest| rest.split_whitespace().next())
        .map_or(State::Unreadable, |state| State::Read(state.to_owned()))
}

#[cfg(not(target_os = "linux"))]
fn process_state(pid: u32) -> State {
    ps_state(pid)
}

/// The answer `ps` gave, bounded by [`PS_BOUND`]; a probe that cannot run or overruns is
/// [`State::Unreadable`].
fn ps_state(pid: u32) -> State {
    let Ok(mut child) = Command::new(SYSTEM_PS)
        .args(["-o", "state=", "-p", &pid.to_string()])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return State::Unreadable;
    };
    let deadline = Instant::now() + PS_BOUND;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(PS_POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return State::Unreadable;
            }
        }
    }
    let Ok(output) = child.wait_with_output() else {
        return State::Unreadable;
    };
    match String::from_utf8_lossy(&output.stdout).trim() {
        "" => State::Absent,
        state => State::Read(state.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn the_written_program_runs_and_prints_its_body() {
        let dir =
            std::env::temp_dir().join(format!("agentlemancer-testkit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(fs::create_dir_all(&dir).is_ok());
        let program = dir.join("hello");
        let written = write_executable(&program, "#!/bin/sh\necho hello\n");
        assert!(written.is_ok(), "{written:?}");
        let ran = Command::new(&program).output();
        let _ = fs::remove_dir_all(&dir);
        let Ok(ran) = ran else {
            panic!("the written program did not start: {ran:?}");
        };
        assert_eq!(ran.stdout, b"hello\n");
    }

    #[test]
    fn a_writer_that_cannot_write_names_the_path() {
        let missing = Path::new("/nonexistent-agentlemancer-testkit-dir/program");
        let Err(error) = write_executable(missing, "#!/bin/sh\n") else {
            panic!("a write into a missing directory succeeded");
        };
        assert!(
            error.to_string().contains(&missing.display().to_string()),
            "{error}"
        );
    }

    #[test]
    fn a_zombie_cannot_still_run_and_a_live_child_can() {
        let Ok(mut alive) = Command::new("/bin/sleep").arg("30").spawn() else {
            panic!("could not start sleep");
        };
        assert!(can_still_run(alive.id()));
        assert!(can_still_run_by_ps(alive.id()));
        let Ok(mut zombie) = Command::new("/bin/sh").args(["-c", "exit 0"]).spawn() else {
            panic!("could not start sh");
        };
        let pid = zombie.id();
        // Unreaped until `wait` below: a `Z` entry the whole time this loop runs.
        let deadline = Instant::now() + Duration::from_secs(10);
        while can_still_run(pid) {
            assert!(
                Instant::now() < deadline,
                "an exited child still counts as running"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!can_still_run_by_ps(pid));
        let _ = zombie.wait();
        let _ = alive.kill();
        let _ = alive.wait();
    }
}
