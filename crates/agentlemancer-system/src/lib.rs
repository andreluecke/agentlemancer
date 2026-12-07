//! Production adapters for the true externals, all shell-outs, never linked
//! (Boring Tech First): `WeztermCli` behind the `Mux` port, `PsShellOut` behind
//! `ProcessInspector`, and the concrete `RepoProbe` (`git`) resolving cwds to
//! repository/worktree identity. Output parsing is pure, at the edge, tested on
//! captured fixtures (Parse, Don't Validate).
//!
//! One module here is **not** an adapter behind a port: `portal` writes an animation into a
//! pane's own terminal device, opt-in and display-only, with a pure renderer and an effectful
//! shell of its own. It lives in this crate because it is the same kind of thing — an effect on
//! the machine, isolated behind one small seam — and it is called out here rather than filed
//! silently under "adapters", because it is the one thing in this workspace that *writes* into
//! somebody else's pane (`docs/blast-radius.md`).
//!
//! A second module is not an adapter either: `login_shell` composes the one command string this
//! workspace builds (`ADR-0010`) — the `/bin/zsh -l -i -c 'exec <agent>…'` every **agent-harness
//! spawn** runs through, so which binaries a Resurrect can find stops depending on how `WezTerm`
//! itself was launched. It is called out here for the same reason `portal` is: the rule directly
//! below used to say "no shell is ever involved", and that sentence now has exactly one exception,
//! written down rather than quietly outgrown.
//!
//! One adapter has no port: `github` runs the user's own `gh` for one read-only GraphQL query
//! (`ADR-0034`), a concrete type because it has one implementation and its test seam is a
//! stand-in executable (Arc 16, R11). It follows the shape below all the same, and so does
//! `niri`, `gentle doctor`'s one read-only `niri msg --json windows` (`ADR-0038`).
//!
//! Shape every *adapter* in here follows, so one is enough to learn them all:
//!
//! 1. **Argv is built by a pure function**, as a vector — never by interpolating a folder name
//!    into a command string, so a space or a quote cannot become an injection. Argv is built as
//!    `OsString` where a `PathBuf` goes into it, because `Path::display()` is lossy and spawning
//!    in a *nearly* right directory is exactly the harm the prime directive forbids. The one
//!    place a shell *is* involved is `login_shell`, and it is the exception that proves the rule:
//!    the words it interpolates are single-quoted with each `'` escaped (and a NUL refused), and the
//!    pane's `cwd` is not one of them — it stays an `OsString` argument to `wezterm` itself.
//! 2. **The subprocess is run by one private helper per adapter.** That helper is the only
//!    impure thing in the module, and it is the only thing that can hang, so it owns the
//!    timeout and the exit-code mapping.
//! 3. **Its output is turned into typed values by a pure `pub(crate)` function**, tested
//!    against committed fixtures captured from the real programs. Downstream code cannot
//!    re-encounter the raw form: a pane cwd is a `PathBuf` by the time it leaves here, never
//!    a `file://` URL.
//!
//! Best-effort by documented policy: these programs' output changes under us by design
//! (Hyrum's Law). Every parser therefore reports what it expected and what it found, and no
//! parser ever fabricates a value to keep going — a missing tty is `None`, an unrecognized
//! shape is a typed error the caller surfaces (No Silent Failures).
//!
//! Platform: macOS and Linux. The `ps` column selection and the `file://` cwd decoding both
//! assume a unix process table and unix paths; nothing here is written for Windows.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt as _, OpenOptionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

// Every probe spells a truncated finding the one way core does (`crate::briefly`).
use agentlemancer_core::text::briefly;

pub mod branch_delete;
pub mod bridge;
pub mod github;
pub mod login_shell;
pub mod niri;
pub mod open_files;
pub mod portal;
pub mod ps;
pub mod repo_cache;
pub mod repo_probe;
pub mod spell;
pub mod tick_trace;
pub mod wezterm;
pub mod worktree_create;
pub mod worktree_lanes;
pub mod worktree_probe;
pub mod worktree_prune;
pub mod worktree_remove;

#[cfg(test)]
mod isolated_test;

/// How often `run_with_timeout` re-reads a child's exit once its pipes have closed, until the
/// exit is readable or the deadline passes.
///
/// Completion is noticed by the pipes, not by this poll: both drains reach end of file when the
/// child (and everything it spawned holding them) exits, and the exit is then read at once. The
/// poll only covers the moment between the pipes closing and the exit becoming readable (measured
/// 2026-10-20: 2–21 of 300 fast git calls retried once) and a child that closes its pipes and
/// lingers. Until bugfix-2 the wait polled every 5 ms from the start, and every call paid it: a
/// 0.5 ms git call took 5.1 ms.
const POLL_INTERVAL_MILLIS: u64 = 1;

/// How long, once everything has been killed, `run_with_timeout` still waits for the
/// stdout/stderr reader threads to notice their pipes closed before giving up on them.
///
/// Generous relative to `POLL_INTERVAL_MILLIS` because this is not the common path — it only
/// runs after a kill — but still bounded, per the trade-off documented on `run_with_timeout`
/// itself: a reader is abandoned, never waited on forever.
const DRAIN_GRACE_MILLIS: u64 = 500;

/// The most bytes one child stream, stdout or stderr, may hand any runner here. One byte more and
/// the call is [`RunFailure::Unread`]: the exit is kept, the output refused whole, never cut into
/// a plausible shorter answer.
///
/// Every runner reads another program's bytes, and some of those bytes are anyone's: a commit
/// subject on a checked-out branch, a pane's screen, a hook's chatter. Unbounded, one
/// multi-gigabyte subject would be held in memory on every tick. 16 MiB is far above what any
/// call here prints in normal use and still a harmless allocation. A drain past the bound keeps
/// reading and discarding, so the child is never stalled on a full pipe.
const OUTPUT_CAP_BYTES: usize = 16 * 1024 * 1024;

/// The binary shelled out to in order to signal a whole process group: Slay's own absolute
/// [`ps::KILL_BIN`], run in a cleared environment.
///
/// `std::process::Child::kill` can only ever signal the one pid it holds a handle to;
/// reaching a negative pid — POSIX's "this pid's whole process group" — is a raw `kill(2)`
/// call that `std::process` does not expose without `unsafe`, which this crate forbids.
/// Shelling out to the `kill` binary gets the same effect with no new dependency.
///
/// Absolute for `ps::KILL_BIN`'s reason: a `kill` planted earlier on `PATH` would receive the
/// pid of a group agentlemancer decided to kill. The cleared environment is every adapter child's
/// treatment (`worktree_probe::ChildEnv`, `niri::child_env`): `kill` needs nothing of
/// agentlemancer's, so nothing of agentlemancer's (tokens, `HOME`, `PATH`) reaches it.
const KILL_BIN: &str = ps::KILL_BIN;

/// `git`, as found on `PATH`: the binary name, and the argv-0 of every `git` invocation an
/// adapter in this crate makes (`repo_probe`, `worktree_probe`, `worktree_create`,
/// `worktree_remove`, `worktree_prune`, `branch_delete`).
pub(crate) const GIT_BIN: &str = "git";

/// Environment variables removed from every `git` invocation of `repo_probe`, `worktree_remove`
/// and `worktree_prune`.
///
/// All five relocate or shadow part of what a repository *is* — which working tree, which
/// git dir, which index — and every one of them is meant to be set only inside a git
/// invocation's own subshell (`git rev-parse` prints one, `git -C` computes it), never
/// inherited from whatever launched agentlemancer. An inherited `GIT_DIR` in particular would make
/// every call answer questions about — or, for a write, act on — a *different* repository than
/// the folder being asked about, which is exactly the kind of wrong Crypt the prime directive
/// forbids: silent, plausible, and undetectable from the call's own output. Removed rather than
/// merely ignored, because `git` itself has no "ignore my environment" flag; this is the only
/// lever available. Nothing else is touched: the user's configuration and filters apply.
pub(crate) const HOSTILE_GIT_ENV_VARS: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_CEILING_DIRECTORIES",
];

/// Runs `command` to completion, killing its whole process group if it outlives `timeout`.
///
/// The one place the timeout *mechanism* is implemented, shared by every adapter's `run` so
/// it cannot drift between them: no new dependency is pulled in for it, only the drains'
/// channels awaited against a deadline, then `std::process::Child::try_wait` (spawn + wait +
/// kill on expiry; [`await_completion`] is the wait, apart from the process).
/// Exit-code mapping stays with the caller — this function only ever reports whether the
/// child finished, never what its finishing *means* — so each adapter's own `run` remains the
/// one function that turns a raw completion into its boundary error type. `command` is built
/// by the caller (binary, argv, any `env_remove`s an adapter needs) — this function only ever
/// adds the plumbing every call needs: no stdin, piped stdout/stderr, and its own process
/// group.
///
/// **Why a process group, not just the one child.** `Child::kill` reaches only the pid it
/// holds; a shell asked to run `sleep 5 &` forks a grandchild this crate never sees a pid
/// for, and that grandchild inherits the same stdout/stderr pipes. Killing only the direct
/// child leaves the grandchild running *and* leaves both pipes open, which would hang the
/// drain below forever regardless of `timeout`. `command.process_group(0)` (unix only — see
/// the module's platform note) puts the child at the head of a fresh group, so a kill of
/// `-pid` reaches everything that child spawned, no matter how many generations deep.
///
/// **Bounded draining, not read-after-exit.** stdout and stderr are drained on background
/// threads for the child's entire lifetime, each reporting its bytes back over a channel
/// rather than being read after the child exits — reading only afterward is exactly the
/// pattern that blocks *inside the kernel* on a pipe a grandchild still holds open. Both
/// reads race the same `timeout` deadline the child itself is held to, so a child that exits
/// promptly but leaves something behind holding a pipe open cannot stall this call any
/// longer than a child that hangs outright.
///
/// **The leak this function accepts, documented rather than hidden.** Once the deadline (and,
/// after a kill, one more short grace window) has passed, an unfinished reader thread is
/// abandoned, not joined: this function returns without waiting on it further. In the
/// overwhelmingly common case the process-group kill closes the pipe within microseconds and
/// the thread exits on its own; in the pathological case where something still holds the pipe
/// open despite the kill (a process outside the group entirely, e.g.), the thread keeps
/// blocking in the background for the life of the harness. That thread is a leak. It is
/// accepted because the alternative — joining unconditionally — is a function that can be
/// made to hang forever by anything it shells out to, which is precisely the hazard this
/// function exists to remove. No stdin is offered, so nothing downstream can block waiting
/// for input from this side.
///
/// **Kill before reap, and what it buys (bugfix-2 D3).** The exit is read (and so the child
/// reaped) only once both pipes have closed. When a pipe is still open at the deadline, the group
/// is killed *before* anything reaps the child: [`reap_after_kill`]. While the unreaped child is a
/// member of its own group — running or a zombie — Linux keeps that process-group id referenced,
/// so it cannot be handed to a new group, and the kill reaches this call's group or nobody. When
/// the pipes closed but the exit is still unreadable at the deadline, the child was never reaped
/// either. The one path that reaps first is a child whose pipes closed and whose exit was read:
/// it needs no kill. The residual, stated rather than hidden: a pipe holder that left the group
/// (`setsid`) keeps the pipes open after the group itself has dissolved; but the direct child is
/// unreaped then, so its pid — the group id — is still held, and the kill reaches at most that
/// zombie's group. A kill sent after a reap, which this order no longer does, could have hit a
/// recycled group id.
///
/// **The `try_wait` error path.** If reading the exit itself fails, the child's state is
/// unknown — exactly the situation this function must never leave behind. It kills and reaps
/// best-effort before propagating the original error, rather than returning early and
/// detaching a process nothing will ever account for again.
///
/// Returns `Ok(None)` when the child did not exit before the deadline — it was killed and
/// reaped, and its output is discarded because the caller's remedy is "ask again next tick",
/// not "read what it managed to say". Returns `Ok(Some(output))` with the child's real exit
/// status, stdout, and stderr once both are available — on ordinary completion within the
/// bound, or, after the leak trade-off above, whatever had been captured by the time a
/// lingering pipe-holder was killed. A child whose exit is only read after the kill and reads
/// as `SIGKILL` is taken as killed by it (`Ok(None)`); one that died of a `SIGKILL` of its own
/// within the bound while a pipe stayed open is indistinguishable without `waitid(WNOWAIT)`,
/// which `std` does not offer. Returns `Err` only when the child could not even be spawned, or
/// when `try_wait` itself failed (both `io::Error`s the caller maps to its own `Unavailable`).
pub(crate) fn run_with_timeout(
    command: &mut Command,
    timeout: Duration,
) -> io::Result<Option<Output>> {
    run_with_timeout_killing_with(command, timeout, std::path::Path::new(KILL_BIN))
}

/// Which side of the spawn a runner failure fell on (`ADR-0042`): a write must never report "nothing
/// was written" for a child that did start.
#[derive(Debug)]
pub(crate) enum RunFailure {
    /// `command.spawn()` failed: no child existed.
    NotStarted(io::Error),
    /// The child was spawned and its exit could not be read: it was killed and reaped
    /// best-effort; what it wrote before is unknown.
    Lost(io::Error),
    /// The child exited — its status is known — and what it wrote could not be read afterwards
    /// (a capture file of [`run_outliving_with_timeout`] failed), or a stream passed
    /// [`OUTPUT_CAP_BYTES`]: nothing was stopped.
    Unread {
        /// How the child ended.
        status: ExitStatus,
        /// The read error.
        source: io::Error,
    },
}

impl RunFailure {
    /// Either arm's error, for the observation calls that need not tell them apart.
    pub(crate) fn into_io_error(self) -> io::Error {
        match self {
            Self::NotStarted(error) | Self::Lost(error) => error,
            Self::Unread { source, .. } => source,
        }
    }
}

/// [`run_with_timeout`] with its two failures told apart: [`RunFailure::NotStarted`] proves no
/// child ever ran, [`RunFailure::Lost`] that one did. The runner of every **write**.
pub(crate) fn run_with_timeout_classified(
    command: &mut Command,
    timeout: Duration,
) -> Result<Option<Output>, RunFailure> {
    run_classified_with(
        command,
        timeout,
        std::path::Path::new(KILL_BIN),
        &mut Child::try_wait,
    )
}

/// The runner of a write that must outlive agentlemancer (`ADR-0044`): git's stdout and stderr are two
/// capture files the child holds itself — never pipes read by threads of ours — so agentlemancer
/// exiting, by `q`, an error or a kill, leaves the child and everything it starts writing on
/// and finishing. Each file is created private (`0600`, `create_new`) in `std::env::temp_dir()`
/// and unlinked before the child starts: nothing is left on disk whatever happens after.
/// The child runs with null stdin in a process group of its own, as every runner here.
///
/// Waits for the child's **own** exit, polling `try_wait` every `POLL_INTERVAL_MILLIS`, then reads
/// both files from offset 0 with `FileExt::read_at` (never the offset the child shares, which a
/// process the child left behind may still advance). A process the child leaves running holding
/// the files is neither waited for nor killed: it is the user's hook's.
///
/// # Errors
/// [`RunFailure::NotStarted`] when a capture file could not be created, unlinked or duplicated,
/// or the spawn failed — no child existed. [`RunFailure::Lost`] when `try_wait` failed (the group
/// is killed and the child reaped, as `run_classified_with` does). [`RunFailure::Unread`] when git
/// exited but a capture file could not be read afterwards: it carries the exit status and the read
/// error, nothing was stopped, and the caller reads the world back (operator ruling D7).
/// `Ok(None)` when the deadline passed: the group is killed (`kill_group`) and the child reaped,
/// exactly `run_classified_with`'s timeout.
pub(crate) fn run_outliving_with_timeout(
    command: &mut Command,
    timeout: Duration,
) -> Result<Option<Output>, RunFailure> {
    run_outliving_with(
        command,
        timeout,
        std::path::Path::new(KILL_BIN),
        &std::env::temp_dir(),
        &mut Child::try_wait,
        &mut read_capture,
    )
}

/// The one body of [`run_outliving_with_timeout`], with `try_wait` and the post-exit read
/// injectable (tests: an `ECHILD`, an unreadable capture), the group kill run as `kill_bin` and
/// the capture files created in `dir`.
fn run_outliving_with(
    command: &mut Command,
    timeout: Duration,
    kill_bin: &std::path::Path,
    dir: &std::path::Path,
    try_wait: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    read: &mut dyn FnMut(&File) -> io::Result<Vec<u8>>,
) -> Result<Option<Output>, RunFailure> {
    match run_outliving_cancellable(command, timeout, kill_bin, dir, try_wait, read, None)? {
        Ended::Exited(output) => Ok(Some(output)),
        Ended::TimedOut | Ended::Stopped => Ok(None),
    }
}

/// How a cancellable run ended without a runner failure.
enum Ended {
    /// The child exited, its output read.
    Exited(Output),
    /// The deadline passed; the group was killed and reaped.
    TimedOut,
    /// The cancel request was set; the group was killed and reaped.
    Stopped,
}

/// The write `ADR-0057`'s Spell `worktree.add` Step runs: [`run_outliving_with_timeout`] that polls
/// `cancel` with every `try_wait` and, once it is set, kills the child's group and reaps it —
/// a timeout is [`Stoppable::TimedOut`], a stop [`Stoppable::Stopped`].
///
/// # Errors
///
/// As [`run_outliving_with_timeout`].
pub(crate) fn run_owned_stoppable_with_timeout(
    command: &mut Command,
    timeout: Duration,
    cancel: &agentlemancer_core::ports::CancelRequest,
) -> Result<Stoppable, RunFailure> {
    Ok(
        match run_outliving_cancellable(
            command,
            timeout,
            std::path::Path::new(KILL_BIN),
            &std::env::temp_dir(),
            &mut Child::try_wait,
            &mut read_capture,
            Some(cancel),
        )? {
            Ended::Exited(output) => Stoppable::Exited(output),
            Ended::TimedOut => Stoppable::TimedOut,
            Ended::Stopped => Stoppable::Stopped,
        },
    )
}

/// What [`run_owned_stoppable_with_timeout`] came to.
pub(crate) enum Stoppable {
    /// The child exited.
    Exited(Output),
    /// The deadline passed.
    TimedOut,
    /// The cancel request stopped it.
    Stopped,
}

/// The one body of the outliving runners, with an optional cancel request.
fn run_outliving_cancellable(
    command: &mut Command,
    timeout: Duration,
    kill_bin: &std::path::Path,
    dir: &std::path::Path,
    try_wait: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
    read: &mut dyn FnMut(&File) -> io::Result<Vec<u8>>,
    cancel: Option<&agentlemancer_core::ports::CancelRequest>,
) -> Result<Ended, RunFailure> {
    let stdout_file = capture_file(dir).map_err(RunFailure::NotStarted)?;
    let stderr_file = capture_file(dir).map_err(RunFailure::NotStarted)?;
    command.stdin(Stdio::null());
    command.stdout(Stdio::from(
        stdout_file.try_clone().map_err(RunFailure::NotStarted)?,
    ));
    command.stderr(Stdio::from(
        stderr_file.try_clone().map_err(RunFailure::NotStarted)?,
    ));
    command.process_group(0);

    let mut child = command.spawn().map_err(RunFailure::NotStarted)?;
    // The command's own copies of the capture files are closed here; the child holds its own.
    command.stdout(Stdio::null());
    command.stderr(Stdio::null());
    let deadline = Instant::now() + timeout;

    let status = loop {
        match try_wait(&mut child) {
            Err(error) => {
                kill_group(&mut child, kill_bin);
                let _ = child.wait();
                return Err(RunFailure::Lost(error));
            }
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.is_some_and(agentlemancer_core::ports::CancelRequest::is_requested) {
                    kill_group(&mut child, kill_bin);
                    let _ = child.wait();
                    return Ok(Ended::Stopped);
                }
                let now = Instant::now();
                if now >= deadline {
                    kill_group(&mut child, kill_bin);
                    let _ = child.wait();
                    return Ok(Ended::TimedOut);
                }
                thread::sleep(Duration::from_millis(POLL_INTERVAL_MILLIS).min(deadline - now));
            }
        }
    };

    let stdout = read(&stdout_file).map_err(|source| RunFailure::Unread { status, source })?;
    let stderr = read(&stderr_file).map_err(|source| RunFailure::Unread { status, source })?;
    within_cap(Output {
        status,
        stdout,
        stderr,
    })
    .map(Ended::Exited)
}

/// One private capture file in `dir`: `0600`, created new (an existing name, a planted symlink
/// included, is refused) and unlinked at once, so the child's descriptors are the only way to it.
fn capture_file(dir: &std::path::Path) -> io::Result<File> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let path = dir.join(format!(
        "agentlemancer-capture-{}-{nanos}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    Ok(file)
}

/// What `file` holds, from offset 0, by positional reads (the offset the child shares is never
/// used), up to one byte past [`OUTPUT_CAP_BYTES`]: enough for [`within_cap`] to refuse it.
fn read_capture(file: &File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0_u8; 64 * 1024];
    let mut offset = 0_u64;
    while bytes.len() <= OUTPUT_CAP_BYTES {
        match file.read_at(&mut chunk, offset) {
            Ok(0) => return Ok(bytes),
            Ok(read) => {
                bytes.extend_from_slice(&chunk[..read]);
                offset += read as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    bytes.truncate(OUTPUT_CAP_BYTES + 1);
    Ok(bytes)
}

/// `output`, unless a stream passed [`OUTPUT_CAP_BYTES`] (a reader keeps one byte past the bound
/// to say so): then [`RunFailure::Unread`] with the exit it had.
fn within_cap(output: Output) -> Result<Output, RunFailure> {
    if output.stdout.len() > OUTPUT_CAP_BYTES || output.stderr.len() > OUTPUT_CAP_BYTES {
        return Err(RunFailure::Unread {
            status: output.status,
            source: io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("output passed the {OUTPUT_CAP_BYTES}-byte bound"),
            ),
        });
    }
    Ok(output)
}

/// [`run_with_timeout`] with the group kill run as `kill_bin` (tests: a recording stand-in).
fn run_with_timeout_killing_with(
    command: &mut Command,
    timeout: Duration,
    kill_bin: &std::path::Path,
) -> io::Result<Option<Output>> {
    run_classified_with(command, timeout, kill_bin, &mut Child::try_wait)
        .map_err(RunFailure::into_io_error)
}

/// The one body of every runner here, with `try_wait` injectable (tests: an `ECHILD`).
fn run_classified_with(
    command: &mut Command,
    timeout: Duration,
    kill_bin: &std::path::Path,
    try_wait: &mut dyn FnMut(&mut Child) -> io::Result<Option<ExitStatus>>,
) -> Result<Option<Output>, RunFailure> {
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    command.process_group(0);

    let mut child = command.spawn().map_err(RunFailure::NotStarted)?;
    let stdout_rx = drain(child.stdout.take());
    let stderr_rx = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;

    let waited = match await_completion(
        |until| recv_until(&stdout_rx, until),
        |until| recv_until(&stderr_rx, until),
        || try_wait(&mut child),
        thread::sleep,
        Instant::now,
        deadline,
    ) {
        Ok(waited) => waited,
        Err(error) => {
            kill_group(&mut child, kill_bin);
            let _ = child.wait();
            let grace = Instant::now() + Duration::from_millis(DRAIN_GRACE_MILLIS);
            let _ = recv_until(&stdout_rx, grace);
            let _ = recv_until(&stderr_rx, grace);
            return Err(RunFailure::Lost(error));
        }
    };

    match waited {
        Waited::Exited {
            status,
            stdout,
            stderr,
        } => within_cap(Output {
            status,
            stdout,
            stderr,
        })
        .map(Some),
        Waited::Unfinished {
            pipes_closed,
            stdout,
            stderr,
        } => {
            // Either the child itself did not exit in time, or something it spawned is
            // still holding a pipe open past the deadline. Either way, kill the whole
            // group so nothing is left running detached — before anything reaps the child —
            // then give the readers one short grace window (see the leak trade-off documented
            // above) before giving up on whichever of them is still not done.
            let status = reap_after_kill(
                pipes_closed,
                &mut child,
                |child| kill_group(child, kill_bin),
                Child::wait,
            );
            let grace = Instant::now() + Duration::from_millis(DRAIN_GRACE_MILLIS);
            let stdout = stdout
                .or_else(|| recv_until(&stdout_rx, grace))
                .unwrap_or_default();
            let stderr = stderr
                .or_else(|| recv_until(&stderr_rx, grace))
                .unwrap_or_default();

            status
                .map(|status| {
                    within_cap(Output {
                        status,
                        stdout,
                        stderr,
                    })
                })
                .transpose()
        }
    }
}

/// What one wait saw by its deadline ([`await_completion`]).
#[derive(Debug, PartialEq, Eq)]
enum Waited {
    /// Both pipes reached end of file and the exit was read (the child is reaped).
    Exited {
        status: ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// The deadline passed first. The exit was never read as `Some`, so the child is unreaped.
    Unfinished {
        /// Both pipes closed, so only the child's own exit was missing; else a pipe was still
        /// open and the exit was never read at all.
        pipes_closed: bool,
        stdout: Option<Vec<u8>>,
        stderr: Option<Vec<u8>>,
    },
}

/// One wait, apart from the process: each pipe until `deadline`, then — only when both closed —
/// the exit, re-read every `POLL_INTERVAL_MILLIS` until it is readable or the deadline passes.
///
/// A pipe still open at the deadline means something holds it; the exit is then not read, so the
/// child stays unreaped for the group kill ([`run_with_timeout`]'s "kill before reap").
fn await_completion(
    mut stdout: impl FnMut(Instant) -> Option<Vec<u8>>,
    mut stderr: impl FnMut(Instant) -> Option<Vec<u8>>,
    mut try_wait: impl FnMut() -> io::Result<Option<ExitStatus>>,
    mut pause: impl FnMut(Duration),
    now: impl Fn() -> Instant,
    deadline: Instant,
) -> io::Result<Waited> {
    let (stdout, stderr) = match (stdout(deadline), stderr(deadline)) {
        (Some(stdout), Some(stderr)) => (stdout, stderr),
        (stdout, stderr) => {
            return Ok(Waited::Unfinished {
                pipes_closed: false,
                stdout,
                stderr,
            });
        }
    };
    loop {
        if let Some(status) = try_wait()? {
            return Ok(Waited::Exited {
                status,
                stdout,
                stderr,
            });
        }
        let at = now();
        if at >= deadline {
            return Ok(Waited::Unfinished {
                pipes_closed: true,
                stdout: Some(stdout),
                stderr: Some(stderr),
            });
        }
        pause(Duration::from_millis(POLL_INTERVAL_MILLIS).min(deadline - at));
    }
}

/// Kills the group, then reaps: the order [`run_with_timeout`] relies on for the group id.
///
/// The status kept: `None` when the pipes had closed (the child itself outlived the deadline);
/// otherwise the reaped exit unless it reads as the `SIGKILL` just sent — a child that had already
/// exited while a grandchild held a pipe is reported with its real exit, as before bugfix-2.
fn reap_after_kill<C>(
    pipes_closed: bool,
    child: &mut C,
    kill: impl FnOnce(&mut C),
    reap: impl FnOnce(&mut C) -> io::Result<ExitStatus>,
) -> Option<ExitStatus> {
    use std::os::unix::process::ExitStatusExt as _;
    const SIGKILL: i32 = 9;

    kill(child);
    let reaped = reap(child).ok()?;
    if pipes_closed || reaped.signal() == Some(SIGKILL) {
        None
    } else {
        Some(reaped)
    }
}

/// Kills every process in `child`'s group — not just `child` itself — falling back to killing
/// only `child` if the group kill could not even be attempted.
///
/// Best-effort in every sense documented on `run_with_timeout`: `kill_bin` may be missing, the
/// group may already be gone, or this process may lack permission to signal it. None of that
/// can be acted on any further than the fallback already gives it.
fn kill_group(child: &mut Child, kill_bin: &std::path::Path) {
    signal_group(child.id(), kill_bin);
    // Belt-and-suspenders: covers `kill` being missing and the (unexpected) case where the
    // process group signal did not reach the direct child for some other reason.
    let _ = child.kill();
}

/// Sends `SIGKILL` to process group `pid` by running `kill_bin` (production: [`KILL_BIN`]) in a
/// cleared environment with null stdio; the one group kill both [`run_with_timeout`] and
/// `spell`'s supervisor use. Best-effort: the exit status is ignored, because a missing binary,
/// an already-gone group or a refused signal leaves nothing further to act on.
///
/// **The `--` is load-bearing (2026-09-08).** A negative pid names a process group, and Linux's
/// procps `kill` parses `kill -KILL -2090` as the *option* `-2` — measured under `strace` in the
/// project's own e2e image: `kill(-2, SIGKILL)`, process group 2, which in a fresh container is
/// the test runner itself and on a desktop is nobody. The Spell's own group was never signalled.
/// macOS's BSD `kill` read the bare form correctly all along; both parsers honour `--`.
pub(crate) fn signal_group(pid: u32, kill_bin: &std::path::Path) {
    let _ = Command::new(kill_bin)
        .env_clear()
        .arg("-KILL")
        .arg("--")
        .arg(format!("-{pid}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Spawns a thread that reads a pipe to its end and reports the bytes over the returned channel —
/// or reports an empty buffer when there is no pipe to read (which `Command::stdout(Stdio::piped())`
/// guarantees never happens in practice, but the type is `Option` and this stays total rather
/// than assuming that).
///
/// At most one byte past [`OUTPUT_CAP_BYTES`] is kept, for [`within_cap`] to refuse; the rest is
/// read and discarded, so a child writing more is never blocked on a full pipe.
///
/// A channel rather than a `JoinHandle`, so a caller past its deadline can `recv_timeout`
/// instead of blocking on `join` — see the leak trade-off documented on `run_with_timeout`.
fn drain<P: io::Read + Send + 'static>(pipe: Option<P>) -> Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        use io::Read as _;

        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            // Best-effort: a read error here (the pipe torn down by a kill) leaves `buf`
            // with whatever was captured before the tear-down.
            let kept = (&mut pipe)
                .take(OUTPUT_CAP_BYTES as u64 + 1)
                .read_to_end(&mut buf);
            if kept.is_ok() && buf.len() > OUTPUT_CAP_BYTES {
                let _ = io::copy(&mut pipe, &mut io::sink());
            }
        }
        // If nobody is still listening — the receiver's grace window already ran out —
        // this send fails and is discarded: that is the abandoned half of the leak
        // trade-off. The thread exits either way; only its *blocking read above* can
        // linger, never this.
        let _ = tx.send(buf);
    });
    rx
}

/// Waits for a `drain` thread's bytes until `deadline`, without blocking past it.
///
/// `None` on a timeout — the thread is still reading — or on a disconnect, which would mean
/// the thread panicked before sending; its only fallible step is a best-effort read that
/// never panics, so this is unreachable in practice and still total.
fn recv_until(rx: &Receiver<Vec<u8>>, deadline: Instant) -> Option<Vec<u8>> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    rx.recv_timeout(remaining).ok()
}

/// The lossy, human-readable spelling of an argv, for embedding in an error.
///
/// The executed argv is `OsString` and exact; this is only ever the *reported* one, so a
/// path that is not valid UTF-8 degrades to U+FFFD in the error message and nowhere else.
/// Keeping the two apart is the point: the boundary error types carry `Vec<String>`, and
/// converting at the error site rather than at the call site means the lossy form can never
/// be handed to a subprocess by accident.
pub(crate) fn reported_argv(argv: &[OsString]) -> Vec<String> {
    argv.iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

/// The most bytes [`read_dot_git_file`] reads: a worktree's `.git` file is `gitdir: <path>` and a
/// newline, so anything longer is not one.
const DOT_GIT_FILE_MAX_BYTES: usize = 64 * 1024;

/// A linked worktree's own `.git` file, the one file of a worktree this crate reads itself
/// (`repo_probe`, `worktree_probe::created`).
///
/// The folder is anyone's, so the file is foreign input: opened non-blocking and kept only when
/// what opened is a regular file (`spell::open_regular` — a FIFO or a device never parks the
/// tick), and read to at most [`DOT_GIT_FILE_MAX_BYTES`].
///
/// # Errors
///
/// The open's or the read's error; `InvalidInput` for anything but a regular file;
/// `FileTooLarge` for a file past the bound.
pub(crate) fn read_dot_git_file(dot_git: &std::path::Path) -> io::Result<Vec<u8>> {
    use io::Read as _;

    let mut bytes = Vec::new();
    spell::open_regular(dot_git)?
        .take(DOT_GIT_FILE_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > DOT_GIT_FILE_MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("longer than {DOT_GIT_FILE_MAX_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

/// Whether `path` names a file this process can execute.
///
/// The check behind [`find_on_path`] and `login_shell::is_available` — one function, so "is
/// this runnable?" cannot come to mean two things in one crate.
///
/// Unix-only (module scope: "Platform: macOS and Linux"): a directory or a device could pass
/// `Path::exists`, so this also rejects anything that is not a regular file, and checks the
/// execute bit rather than assuming a file with the right name is runnable.
pub(crate) fn is_executable_file(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// The first executable file named `program` in the directories of `path` (a `PATH` value), in
/// order — or, when none holds one, every candidate that was tried, in that order.
///
/// The one `PATH` walk in this crate (`wezterm::WeztermCli::on_path`, `github::GhCli`), so the
/// two cannot drift apart. An empty entry (a leading, trailing or doubled `:`) is skipped, never
/// searched: POSIX gives it the meaning "the current directory", and resolving a bare name
/// against whatever folder agentlemancer happened to be launched from would let that folder
/// plant an executable this then runs.
pub(crate) fn find_on_path(
    path: &std::ffi::OsStr,
    program: &std::path::Path,
) -> Result<std::path::PathBuf, Vec<std::path::PathBuf>> {
    let mut searched = Vec::new();
    for dir in std::env::split_paths(path) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(program);
        if is_executable_file(&candidate) {
            return Ok(candidate);
        }
        searched.push(candidate);
    }
    Err(searched)
}

/// Test-only stand-ins shared by this crate's group-kill tests (`lib.rs` and `spell.rs`).
#[cfg(test)]
pub(crate) mod test_kill {
    use std::path::{Path, PathBuf};

    /// A stand-in `kill` in `dir`: it records its argv (NUL-separated) and its environment as
    /// `/usr/bin/env` prints it, then hands the call to the real `/bin/kill` unchanged.
    ///
    /// Written by `agentlemancer_testkit`'s one writer, never through a descriptor of this test
    /// binary ("text file busy").
    pub(crate) fn recording_kill(dir: &Path) -> PathBuf {
        let program = dir.join("kill");
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\0' \"$@\" > '{root}/argv'\n\
             /usr/bin/env > '{root}/env.txt'\n\
             exec /bin/kill \"$@\"\n",
            root = dir.display()
        );
        agentlemancer_testkit::write_executable(&program, &script)
            .unwrap_or_else(|error| panic!("{error}"));
        program
    }

    /// The stand-in's recorded argv, one entry per argument.
    pub(crate) fn recorded_argv(dir: &Path) -> Vec<String> {
        let argv = std::fs::read_to_string(dir.join("argv"));
        assert!(argv.is_ok(), "the stand-in's argv record: {argv:?}");
        argv.unwrap_or_default()
            .split('\0')
            .filter(|arg| !arg.is_empty())
            .map(str::to_owned)
            .collect()
    }

    /// Asserts the stand-in saw nothing of this test process's environment: only what `sh`
    /// itself adds (`PWD`, `SHLVL`, `OLDPWD`) and `/usr/bin/env`'s own `_`.
    pub(crate) fn assert_nothing_of_ours(dir: &Path) {
        let env = std::fs::read_to_string(dir.join("env.txt"));
        assert!(env.is_ok(), "the stand-in's environment dump: {env:?}");
        let env = env.unwrap_or_default();
        for line in env.lines() {
            let name = line.split_once('=').map_or(line, |(name, _)| name);
            assert!(
                ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
                "{name} reached the kill child's environment:\n{env}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_kill::recording_kill;
    use super::{
        POLL_INTERVAL_MILLIS, RunFailure, Waited, await_completion, reap_after_kill, reported_argv,
        run_classified_with, run_with_timeout, run_with_timeout_killing_with,
    };
    use std::cell::{Cell, RefCell};
    use std::ffi::OsString;
    use std::fmt::Debug;
    use std::os::unix::process::ExitStatusExt as _;
    use std::path::Path;
    use std::process::Command;
    use std::process::ExitStatus;
    use std::time::{Duration, Instant};

    fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what} must succeed, got Err({error:?})"),
        }
    }

    /// `sh -c <script>` — used instead of naming individual coreutils, so these tests do not
    /// depend on which of them happen to be on `PATH` beyond a POSIX shell itself.
    /// Its environment is cleared but for `PATH`: nothing the test process inherited reaches it.
    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default());
        command
    }

    #[test]
    fn run_with_timeout_returns_the_real_completion_of_a_fast_child() {
        let outcome = ok(
            run_with_timeout(&mut shell("printf hi"), Duration::from_secs(2)),
            "running a command that exits immediately",
        );

        match outcome {
            Some(output) => {
                assert!(output.status.success(), "{output:?}");
                assert_eq!(output.stdout, b"hi");
            }
            None => panic!("a fast command must not be reported as timed out"),
        }
    }

    #[test]
    fn run_with_timeout_kills_a_child_that_outlives_the_bound() {
        let started = Instant::now();

        let outcome = ok(
            run_with_timeout(&mut shell("sleep 5"), Duration::from_millis(100)),
            "running a command that outlives its bound",
        );

        assert!(
            outcome.is_none(),
            "a child still running past the deadline must be reported as timed out"
        );
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the call must return near the 100ms bound, not wait out the 5s sleep: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn run_with_timeout_is_not_blocked_by_a_grandchild_holding_its_pipe_open() {
        // `sh` itself prints and exits almost immediately; the `sleep 5 &` it backgrounds
        // inherits the same stdout pipe and — without this function's process-group kill —
        // would keep that pipe open, and this call blocked reading it, for the rest of the
        // 5 seconds regardless of how short `timeout` is.
        let started = Instant::now();

        let outcome = ok(
            run_with_timeout(
                &mut shell("sleep 5 & echo parent-done"),
                Duration::from_millis(300),
            ),
            "running a command whose grandchild holds the pipe open",
        );

        assert!(
            started.elapsed() < Duration::from_secs(3),
            "a lingering grandchild must not stall the call anywhere near its 5s sleep: {:?}",
            started.elapsed()
        );
        // The direct child (`sh`) really did complete: whether that success survives is
        // itself part of the contract (a completed child is still reported, even though the
        // group had to be killed to unblock its own grandchild's pipe), but the only failure
        // mode this test exists to guard is "never returns" — already ruled out above.
        if let Some(output) = outcome {
            assert!(output.status.success(), "{output:?}");
        }
    }

    #[test]
    fn the_group_kill_runs_in_an_environment_of_nothing_of_ours() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let kill_bin = recording_kill(dir.path());

        let outcome = ok(
            run_with_timeout_killing_with(
                &mut shell("sleep 5"),
                Duration::from_millis(100),
                &kill_bin,
            ),
            "running a command that outlives its bound",
        );
        assert!(outcome.is_none(), "the child must be reported as timed out");

        let argv = ok(
            std::fs::read_to_string(dir.path().join("argv")),
            "the stand-in's argv record",
        );
        let argv: Vec<&str> = argv.split('\0').filter(|arg| !arg.is_empty()).collect();
        assert_eq!(argv.get(..2), Some(&["-KILL", "--"][..]), "{argv:?}");
        assert!(
            argv.get(2)
                .and_then(|group| group.strip_prefix('-'))
                .is_some_and(|pid| pid.parse::<u32>().is_ok()),
            "the third argument names a process group: {argv:?}"
        );
        assert_eq!(argv.len(), 3, "{argv:?}");

        // The test process runs with `HOME`, `PATH` and cargo's own variables; none of them, nor
        // anything else of ours, may reach `kill`. `sh` itself adds `PWD` and `SHLVL`, and
        // `/usr/bin/env` is started with `_` naming it; those are the stand-in's own.
        let env = ok(
            std::fs::read_to_string(dir.path().join("env.txt")),
            "the stand-in's environment dump",
        );
        for line in env.lines() {
            let name = line.split_once('=').map_or(line, |(name, _)| name);
            assert!(
                ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
                "{name} reached the kill child's environment:\n{env}"
            );
        }
    }

    #[test]
    fn a_classified_run_of_a_missing_binary_is_not_started_and_the_plain_runner_keeps_its_error() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let kill_bin = recording_kill(dir.path());
        let missing = dir.path().join("no-such-binary");

        let outcome = run_classified_with(
            &mut Command::new(&missing),
            Duration::from_secs(2),
            &kill_bin,
            &mut std::process::Child::try_wait,
        );
        assert!(
            matches!(&outcome, Err(RunFailure::NotStarted(error)) if error.kind() == std::io::ErrorKind::NotFound),
            "{outcome:?}"
        );
        assert!(!dir.path().join("argv").exists(), "no child, so no kill");

        let plain = run_with_timeout(&mut Command::new(&missing), Duration::from_secs(2));
        assert!(
            matches!(&plain, Err(error) if error.kind() == std::io::ErrorKind::NotFound),
            "{plain:?}"
        );
    }

    #[test]
    fn a_classified_run_whose_exit_cannot_be_read_is_lost_after_the_child_wrote() {
        // `ADR-0042`'s outcome rule: a child that started may have written; `ECHILD` from
        // `try_wait` (an inherited `SIGCHLD = SIG_IGN`) must not read as "never started".
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let kill_bin = recording_kill(dir.path());
        let marker = dir.path().join("marker");
        let script = format!("echo wrote > '{}'", marker.display());
        let mut echild = |_: &mut std::process::Child| -> std::io::Result<Option<ExitStatus>> {
            Err(std::io::Error::from_raw_os_error(10))
        };

        let outcome = run_classified_with(
            &mut shell(&script),
            Duration::from_secs(5),
            &kill_bin,
            &mut echild,
        );
        assert!(
            matches!(&outcome, Err(RunFailure::Lost(error)) if error.raw_os_error() == Some(10)),
            "{outcome:?}"
        );
        assert!(
            marker.exists(),
            "the child ran and wrote before its exit was lost"
        );
        let argv = super::test_kill::recorded_argv(dir.path());
        assert_eq!(
            argv.get(..2),
            Some(&["-KILL".to_owned(), "--".to_owned()][..]),
            "{argv:?}"
        );
        assert!(
            argv.get(2).is_some_and(|group| group.starts_with('-')),
            "the group was killed: {argv:?}"
        );

        let plain = run_classified_with(
            &mut shell("true"),
            Duration::from_secs(5),
            &kill_bin,
            &mut echild,
        )
        .map_err(RunFailure::into_io_error);
        assert!(
            matches!(&plain, Err(error) if error.raw_os_error() == Some(10)),
            "the plain runner's io::Error is the lost exit's: {plain:?}"
        );
    }

    /// A stream exactly at the bound is read whole; one byte more refuses the output whole (never
    /// a truncated answer), keeps the exit, and still lets the child finish rather than stalling
    /// it on a full pipe.
    #[test]
    fn output_past_the_bound_is_refused_whole_with_the_exit_kept() {
        let at = format!("head -c {} /dev/zero", super::OUTPUT_CAP_BYTES);
        let outcome = ok(
            run_with_timeout(&mut shell(&at), Duration::from_secs(30)),
            "a stream exactly at the bound",
        );
        assert_eq!(
            outcome.map(|output| output.stdout.len()),
            Some(super::OUTPUT_CAP_BYTES)
        );

        let past = format!(
            "head -c {} /dev/zero >&2; exit 5",
            super::OUTPUT_CAP_BYTES * 2
        );
        match run_classified_with(
            &mut shell(&past),
            Duration::from_secs(30),
            Path::new("/bin/kill"),
            &mut std::process::Child::try_wait,
        ) {
            Err(RunFailure::Unread { status, source }) => {
                assert_eq!(status.code(), Some(5));
                assert_eq!(source.kind(), std::io::ErrorKind::FileTooLarge);
            }
            other => panic!("expected Unread, got {other:?}"),
        }
    }

    #[test]
    fn the_group_kill_is_an_absolute_path() {
        assert!(
            Path::new(super::KILL_BIN).is_absolute(),
            "nothing planted on a PATH may receive the pid of a group agentlemancer kills: {}",
            super::KILL_BIN
        );
    }

    /// One recorded step of a wait driven through `await_completion` by fakes.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        Stdout,
        Stderr,
        TryWait,
        Pause(Duration),
        Kill,
        Reap,
    }

    /// Drives `await_completion` with a fake clock that only `pause` advances: pipes answer
    /// `pipes`, and each exit read pops the next of `exits` (`None` once they run out).
    fn drive(
        pipes: Option<&[u8]>,
        exits: &[Option<i32>],
        clock_past_deadline: bool,
    ) -> (Waited, Vec<Step>) {
        let steps = RefCell::new(Vec::new());
        let start = Instant::now();
        let deadline = start + Duration::from_secs(2);
        let now = Cell::new(if clock_past_deadline {
            deadline + Duration::from_millis(1)
        } else {
            start
        });
        let exits = RefCell::new(
            exits
                .iter()
                .copied()
                .collect::<std::collections::VecDeque<_>>(),
        );
        let waited = ok(
            await_completion(
                |_| {
                    steps.borrow_mut().push(Step::Stdout);
                    pipes.map(<[u8]>::to_vec)
                },
                |_| {
                    steps.borrow_mut().push(Step::Stderr);
                    pipes.map(<[u8]>::to_vec)
                },
                || {
                    steps.borrow_mut().push(Step::TryWait);
                    Ok(exits
                        .borrow_mut()
                        .pop_front()
                        .flatten()
                        .map(|code| ExitStatus::from_raw(code << 8)))
                },
                |pause| {
                    steps.borrow_mut().push(Step::Pause(pause));
                    now.set(now.get() + pause);
                },
                || now.get(),
                deadline,
            ),
            "a wait driven by fakes",
        );
        (waited, steps.into_inner())
    }

    #[test]
    fn the_wait_reads_both_pipes_before_the_exit() {
        let (waited, steps) = drive(Some(b"out"), &[Some(0)], false);

        assert_eq!(steps, [Step::Stdout, Step::Stderr, Step::TryWait]);
        assert_eq!(
            waited,
            Waited::Exited {
                status: ExitStatus::from_raw(0),
                stdout: b"out".to_vec(),
                stderr: b"out".to_vec(),
            }
        );
    }

    #[test]
    fn no_pause_is_taken_when_the_exit_is_readable_as_the_pipes_close() {
        let (_, steps) = drive(Some(b""), &[Some(0)], false);

        assert!(
            !steps.iter().any(|step| matches!(step, Step::Pause(_))),
            "{steps:?}"
        );
    }

    #[test]
    fn the_exit_is_re_read_one_poll_interval_apart_until_readable() {
        let (waited, steps) = drive(Some(b""), &[None, None, Some(3)], false);

        let poll = Step::Pause(Duration::from_millis(POLL_INTERVAL_MILLIS));
        assert_eq!(
            steps,
            [
                Step::Stdout,
                Step::Stderr,
                Step::TryWait,
                poll,
                Step::TryWait,
                poll,
                Step::TryWait
            ]
        );
        assert!(
            matches!(waited, Waited::Exited { status, .. } if status.code() == Some(3)),
            "{waited:?}"
        );
    }

    #[test]
    fn a_spent_deadline_reads_the_exit_once_and_pauses_never() {
        let (waited, steps) = drive(Some(b""), &[None], true);

        assert_eq!(steps, [Step::Stdout, Step::Stderr, Step::TryWait]);
        assert_eq!(
            waited,
            Waited::Unfinished {
                pipes_closed: true,
                stdout: Some(Vec::new()),
                stderr: Some(Vec::new()),
            }
        );
    }

    #[test]
    fn a_fractional_remainder_is_paused_exactly_and_the_deadline_is_never_overshot() {
        // Pipes closed, exit never readable, 250 µs left: the one pause takes the remainder, not
        // a whole poll interval, and the wait ends at the absolute deadline.
        let remaining = Duration::from_micros(250);
        let start = Instant::now();
        let deadline = start + remaining;
        let now = Cell::new(start);
        let pauses = RefCell::new(Vec::new());
        let waited = ok(
            await_completion(
                |_| Some(Vec::new()),
                |_| Some(Vec::new()),
                || Ok(None),
                |pause| {
                    pauses.borrow_mut().push(pause);
                    now.set(now.get() + pause);
                },
                || now.get(),
                deadline,
            ),
            "a wait driven by fakes",
        );

        assert_eq!(
            waited,
            Waited::Unfinished {
                pipes_closed: true,
                stdout: Some(Vec::new()),
                stderr: Some(Vec::new()),
            }
        );
        assert_eq!(pauses.into_inner(), [remaining]);
        assert_eq!(
            now.get(),
            deadline,
            "the wait overshot its deadline by {:?}",
            now.get().saturating_duration_since(deadline)
        );
    }

    #[test]
    fn a_pipe_open_at_the_deadline_leaves_the_exit_unread_so_the_group_is_killed_before_the_reap() {
        // Reading the exit would reap a child that already exited, freeing its group id before
        // the kill: with a pipe still open the wait must not read it at all.
        let (waited, steps) = drive(None, &[Some(0)], true);
        assert_eq!(steps, [Step::Stdout, Step::Stderr]);
        assert_eq!(
            waited,
            Waited::Unfinished {
                pipes_closed: false,
                stdout: None,
                stderr: None,
            }
        );

        // A child that exited while a grandchild held the pipe keeps its real exit; one the kill
        // ended reads as timed out; either way the kill comes first.
        for (reaped, kept) in [
            (ExitStatus::from_raw(0), Some(ExitStatus::from_raw(0))),
            (ExitStatus::from_raw(9), None),
        ] {
            let mut steps = Vec::new();
            let status = reap_after_kill(
                false,
                &mut steps,
                |steps| steps.push(Step::Kill),
                |steps| {
                    steps.push(Step::Reap);
                    Ok(reaped)
                },
            );
            assert_eq!(steps, [Step::Kill, Step::Reap]);
            assert_eq!(status, kept);
        }

        // Pipes closed but the child itself outlived the deadline: timed out whatever it reads.
        let mut steps = Vec::new();
        let status = reap_after_kill(
            true,
            &mut steps,
            |steps| steps.push(Step::Kill),
            |steps| {
                steps.push(Step::Reap);
                Ok(ExitStatus::from_raw(0))
            },
        );
        assert_eq!(steps, [Step::Kill, Step::Reap]);
        assert_eq!(status, None);
    }

    #[test]
    fn a_child_that_closes_its_pipes_and_lingers_is_still_waited_for() {
        let outcome = ok(
            run_with_timeout(
                &mut shell("exec >&- 2>&-; sleep 0.2; exit 3"),
                Duration::from_secs(2),
            ),
            "running a child that closes its pipes and lingers",
        );

        match outcome {
            Some(output) => assert_eq!(output.status.code(), Some(3), "{output:?}"),
            None => panic!("a child that exits inside its bound must not read as timed out"),
        }
    }

    // The `try_wait` `Err` path (kill+reap before propagating) has no portable, safe way to
    // provoke: `std::process::Child` caches a child's exit status after the first successful
    // wait, so a process this crate spawned and has not yet reaped cannot be made to fail a
    // `try_wait` without `unsafe` (a raw double-reap race) or an exotic OS resource failure.
    // The branch is exercised by code review, not by a test — see `run_with_timeout`.

    #[test]
    fn reported_argv_is_lossy_only_in_the_report() {
        let argv = vec![
            OsString::from("cli"),
            OsString::from("--cwd"),
            OsString::from("/tmp/ø"),
        ];

        assert_eq!(reported_argv(&argv), vec!["cli", "--cwd", "/tmp/ø"]);
    }

    /// A worktree's `.git` is foreign input: a FIFO in its place is refused without waiting for a
    /// writer, and a file past the bound is refused whole.
    #[test]
    fn a_dot_git_that_is_a_fifo_or_oversized_is_refused_and_a_pointer_is_read() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let pointer = dir.path().join("pointer");
        ok(
            std::fs::write(&pointer, b"gitdir: /r/.git/worktrees/w\n"),
            "a pointer",
        );
        assert_eq!(
            ok(super::read_dot_git_file(&pointer), "reading a pointer"),
            b"gitdir: /r/.git/worktrees/w\n"
        );

        let fifo = dir.path().join("fifo");
        let made = Command::new("/usr/bin/mkfifo")
            .env_clear()
            .arg(&fifo)
            .status();
        assert!(made.is_ok_and(|status| status.success()), "mkfifo");
        let refused = super::read_dot_git_file(&fifo).map_err(|error| error.kind());
        assert_eq!(refused, Err(std::io::ErrorKind::InvalidInput));

        let big = dir.path().join("big");
        ok(
            std::fs::write(&big, vec![b'x'; super::DOT_GIT_FILE_MAX_BYTES + 1]),
            "an oversized file",
        );
        let refused = super::read_dot_git_file(&big).map_err(|error| error.kind());
        assert_eq!(refused, Err(std::io::ErrorKind::FileTooLarge));
    }
}

/// The capture-file runner of a write that must outlive agentlemancer (`ADR-0044`).
#[cfg(test)]
mod outliving_tests {
    use super::test_kill::{recorded_argv, recording_kill};
    use super::{RunFailure, read_capture, run_outliving_with};
    use std::io;
    use std::os::unix::process::ExitStatusExt as _;
    use std::path::Path;
    use std::process::Command;
    use std::time::Duration;

    /// `sh -c <script>` with nothing of this process's environment but `PATH`.
    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default());
        command
    }

    fn run(
        command: &mut Command,
        timeout: Duration,
        dir: &Path,
        kill_bin: &Path,
    ) -> Result<Option<std::process::Output>, RunFailure> {
        run_outliving_with(
            command,
            timeout,
            kill_bin,
            dir,
            &mut std::process::Child::try_wait,
            &mut read_capture,
        )
    }

    fn temp() -> tempfile::TempDir {
        match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        }
    }

    #[test]
    fn a_childs_whole_output_and_exit_are_read_back_and_no_capture_file_is_left() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        // More than one pipe buffer (128 KiB) on each stream, then a non-zero exit.
        let script = "head -c 131072 /dev/zero | tr '\\0' o; head -c 131072 /dev/zero | tr '\\0' e >&2; exit 3";
        let outcome = run(
            &mut shell(script),
            Duration::from_secs(30),
            captures.path(),
            &kill,
        );
        let Ok(Some(output)) = outcome else {
            panic!("a finished child is Ok(Some): {outcome:?}");
        };
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stdout.len(), 131_072);
        assert!(output.stdout.iter().all(|byte| *byte == b'o'));
        assert_eq!(output.stderr.len(), 131_072);
        assert!(output.stderr.iter().all(|byte| *byte == b'e'));
        let left: Vec<_> = std::fs::read_dir(captures.path())
            .map(|entries| entries.flatten().map(|entry| entry.file_name()).collect())
            .unwrap_or_default();
        assert!(left.is_empty(), "capture files left behind: {left:?}");
        assert!(
            !work.path().join("argv").exists(),
            "a child that exited was never killed"
        );
    }

    #[test]
    fn a_signalled_child_reads_back_with_no_exit_code() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let outcome = run(
            &mut shell("printf before; kill -TERM $$"),
            Duration::from_secs(30),
            captures.path(),
            &kill,
        );
        let Ok(Some(output)) = outcome else {
            panic!("a finished child is Ok(Some): {outcome:?}");
        };
        assert_eq!(output.status.code(), None);
        assert_eq!(output.status.signal(), Some(15));
        assert_eq!(output.stdout, b"before");
    }

    #[test]
    fn the_deadline_kills_the_group_and_answers_none() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let outcome = run(
            &mut shell("sleep 30"),
            Duration::from_millis(100),
            captures.path(),
            &kill,
        );
        assert!(matches!(outcome, Ok(None)), "{outcome:?}");
        let argv = recorded_argv(work.path());
        assert_eq!(
            argv.get(..2),
            Some(&["-KILL".to_owned(), "--".to_owned()][..])
        );
        assert!(
            argv.get(2).is_some_and(|group| group.starts_with('-')),
            "{argv:?}"
        );
    }

    #[test]
    fn a_spawn_failure_and_an_unusable_capture_folder_are_not_started() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let missing = work.path().join("no-such-binary");
        let spawn = run(
            &mut Command::new(&missing),
            Duration::from_secs(2),
            captures.path(),
            &kill,
        );
        assert!(
            matches!(&spawn, Err(RunFailure::NotStarted(error)) if error.kind() == io::ErrorKind::NotFound),
            "{spawn:?}"
        );
        let nowhere = work.path().join("not-a-folder");
        let capture = run(&mut shell("true"), Duration::from_secs(2), &nowhere, &kill);
        assert!(
            matches!(capture, Err(RunFailure::NotStarted(_))),
            "{capture:?}"
        );
        assert!(!work.path().join("argv").exists(), "no child, so no kill");
    }

    #[test]
    fn a_lost_exit_is_lost_and_kills_the_group() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let outcome = run_outliving_with(
            &mut shell("true"),
            Duration::from_secs(30),
            &kill,
            captures.path(),
            &mut |_: &mut std::process::Child| Err(io::Error::from_raw_os_error(10)),
            &mut read_capture,
        );
        assert!(
            matches!(&outcome, Err(RunFailure::Lost(error)) if error.raw_os_error() == Some(10)),
            "{outcome:?}"
        );
        assert!(
            recorded_argv(work.path())
                .get(2)
                .is_some_and(|group| group.starts_with('-'))
        );
    }

    #[test]
    fn an_unreadable_capture_after_a_known_exit_is_unread_with_its_status_and_kills_nothing() {
        // Operator ruling D7: the exit is known, what git wrote is not — never "lost", never a
        // group kill. The caller reads the world back.
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let outcome = run_outliving_with(
            &mut shell("echo hook output; exit 7"),
            Duration::from_secs(30),
            &kill,
            captures.path(),
            &mut std::process::Child::try_wait,
            &mut |_: &std::fs::File| Err(io::Error::other("the capture file cannot be read")),
        );
        match outcome {
            Err(RunFailure::Unread { status, source }) => {
                assert_eq!(status.code(), Some(7));
                assert_eq!(source.to_string(), "the capture file cannot be read");
            }
            other => panic!("expected Unread, got {other:?}"),
        }
        assert!(
            !work.path().join("argv").exists(),
            "nothing was stopped after a known exit"
        );
    }

    #[test]
    fn a_capture_past_the_output_bound_is_unread_with_its_status() {
        let (work, captures) = (temp(), temp());
        let kill = recording_kill(work.path());
        let script = format!("head -c {} /dev/zero; exit 4", super::OUTPUT_CAP_BYTES + 1);
        match run(
            &mut shell(&script),
            Duration::from_secs(30),
            captures.path(),
            &kill,
        ) {
            Err(RunFailure::Unread { status, source }) => {
                assert_eq!(status.code(), Some(4));
                assert_eq!(source.kind(), io::ErrorKind::FileTooLarge);
            }
            other => panic!("expected Unread, got {other:?}"),
        }
    }
}
