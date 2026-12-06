//! The one process-group-bounded runner of the live protocols (`live_protocol` in the opencode and
//! omp ledger journeys, desk instruments): a child is run in its own group with its output drained
//! **while it runs**, and the deadline bounds the child, its group and the wait for its output —
//! never the other way round.
//!
//! Class (round-1 F-6, the same lifecycle defect as `run_within`'s): *a deadline that kills the
//! direct child but then waits on an output handle a descendant still holds* is not a deadline. Two
//! journeys had a runner of their own; this is the single one both use.

use std::io::Read as _;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};

/// How long a finished or killed child's output is waited for once its process group is gone.
pub const OUTPUT_GRACE: Duration = Duration::from_secs(5);
/// The bound on the group-signalling `kill` itself: cleanup never outlasts its caller's deadline by
/// more than this, and a `kill` that does not answer is a reported failure.
pub const KILL_DEADLINE: Duration = Duration::from_secs(5);

/// Runs `command` in a private process group with its output captured (drained concurrently, so a
/// child that prints more than a pipe holds is never blocked on it), and answers within `deadline`:
/// a child still running then — and any process it left in its group, on every path — is killed
/// (`SIGKILL` to the whole group, through [`kill_group`]: an absolute-path `kill` bounded by
/// [`KILL_DEADLINE`], its failure reported and never taken for a kill) and reaped, and the error
/// names `what`, the deadline and what the child had printed. The caller's sealed environment is
/// kept: only stdio and the group are set here. A descendant that left the group and keeps a pipe
/// open costs at most [`OUTPUT_GRACE`], never a hang.
///
/// # Errors
///
/// The child could not be started or waited for, it was still running at `deadline`, or its group
/// could not be signalled.
pub fn run_bounded(mut command: Command, what: &str, deadline: Duration) -> Result<Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command
        .spawn()
        .with_context(|| format!("starting {what}"))?;
    let group = child.id();
    let pipe = |stream: Option<Box<dyn std::io::Read + Send>>| {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        if let Some(mut stream) = stream {
            std::thread::spawn(move || {
                let mut buffer = [0u8; 8192];
                while let Ok(n) = stream.read(&mut buffer) {
                    if n == 0 || tx.send(buffer[..n].to_vec()).is_err() {
                        break;
                    }
                }
            });
        }
        rx
    };
    let stdout = pipe(
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let stderr = pipe(
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
    );
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .with_context(|| format!("waiting for {what}"))?
        {
            break Some(status);
        }
        if started.elapsed() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    // The group, always: a finished leader may have left members (a server it started), and an
    // expired one is killed whole. The cleanup's own failure is kept and reported below: a group
    // not proved signalled is never claimed killed.
    let cleanup = kill_group(group);
    let expired = status.is_none();
    if expired {
        // A direct signal to the leader, so the reap below cannot wait on a failed group kill.
        let _ = child.kill();
    }
    let status = match status {
        Some(status) => status,
        None => child.wait().with_context(|| format!("reaping {what}"))?,
    };
    let collect = |rx: mpsc::Receiver<Vec<u8>>| {
        let mut all = Vec::new();
        let end = Instant::now() + OUTPUT_GRACE;
        while let Ok(chunk) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            all.extend(chunk);
        }
        all
    };
    let (stdout, stderr) = (collect(stdout), collect(stderr));
    let cleanup_note = match &cleanup {
        Ok(()) => String::new(),
        Err(error) => {
            format!(" CLEANUP FAILED, its process group may still hold members: {error:#}.")
        }
    };
    ensure!(
        !expired,
        "{what} did not finish within {deadline:?}; its leader was killed and reaped.{cleanup_note} \
         stdout: {:?} stderr: {:?}",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );
    ensure!(
        cleanup.is_ok(),
        "{what} finished, but its process group could not be cleaned up:{cleanup_note}"
    );
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// `SIGKILL`s the process group `group` through the system `kill` at an absolute path (never one
/// found on `PATH`), in an empty environment, within [`KILL_DEADLINE`]. A group that no longer exists
/// (`No such process`) is the ordinary clean case and succeeds; a `kill` that cannot be found or
/// started, that does not answer in time (it is killed and reaped), or that fails for any other
/// reason is an error — the group's death is then unobserved.
///
/// # Errors
///
/// As described above.
pub fn kill_group(group: u32) -> Result<()> {
    let kill = ["/bin/kill", "/usr/bin/kill"]
        .into_iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .context("no `kill` at /bin/kill or /usr/bin/kill")?;
    let mut child = Command::new(kill)
        .env_clear()
        .env("LC_ALL", "C")
        .args(["-KILL", "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {} for group {group}", kill.display()))?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .with_context(|| format!("waiting for {}", kill.display()))?
        {
            break status;
        }
        if started.elapsed() >= KILL_DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "{} -KILL -{group} did not answer within {KILL_DEADLINE:?} and was killed",
                kill.display()
            );
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if status.success() {
        return Ok(());
    }
    let mut said = String::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_string(&mut said);
    }
    if said.contains("No such process") {
        return Ok(());
    }
    bail!(
        "{} -KILL -{group} exited {status}: {}",
        kill.display(),
        said.trim()
    )
}
