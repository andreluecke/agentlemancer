//! The live arms of J18 and J19 (bugfix-1): a REAL `omp` against the LOCAL model, in
//! a journey's private `WezTerm`.
//!
//! The arm is gated like J21 on [`LOCAL_MODEL_VAR`]: unset, it says it is skipped and why. The
//! pane is spawned through [`Harness::spawn_pane`], whose `wezterm cli spawn` runs with a cleared
//! environment — `wezterm cli spawn` forwards its own environment to the new pane, so
//! clearing only the mux's would not be enough.
//! `HOME` and `PI_CODING_AGENT_DIR` are the harness's temp dirs, and the private agent dir's
//! `models.yml` names only the given endpoint's `LOCAL` model.
//!
//! The real omp runs in the live checks' filesystem sandbox ([`crate::live_sandbox`], bugfix-2
//! D8): only omp goes inside, the test and agentlemancer stay on the host. Each live arm proves its
//! sandbox first ([`crate::live_sandbox::prove_sandbox`]).

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::CardState;
use agentlemancer_event_log::EventLog;
use anyhow::{Context as _, Result, bail};
use serde_json::Value;

use crate::live_sandbox::{on_path, sandbox_argv, usable_bwrap};
use crate::{Harness, Placement, agent_rows, row_state};

/// Names the LOCAL model's OpenAI-compatible endpoint as `host:port` (J21's gate).
pub const LOCAL_MODEL_VAR: &str = "AGENTLEMANCER_E2E_LOCAL_MODEL";

/// The FIFO's name inside the journey's work dir: the `bash` call reads it and blocks.
pub const FIFO_NAME: &str = "gate";

/// The prompt that makes the model run one `bash` call that blocks on the FIFO, and end the
/// turn right after it (a model that goes on exploring keeps the turn Busy past the wait).
pub const FIFO_PROMPT: &str = "Use the bash tool exactly once to run the command `cat gate` \
    (gate is a named pipe in the current directory; the command waits until something is \
    written to it, which is expected). Run nothing else before or after it, and do not \
    investigate its output. As soon as it finishes, reply with the single word done and stop.";

/// How long the live arm waits on the model's time: a turn's start, its tool call, its end.
pub const MODEL_WAIT: Duration = Duration::from_secs(180);

/// An opted-in live arm's inputs: the LOCAL endpoint, the real `omp`, and the `bwrap` it runs
/// under.
#[derive(Debug, Clone)]
pub struct LiveArm {
    /// The LOCAL model's `host:port`.
    pub host: String,
    /// The real `omp`, by absolute path.
    pub omp: PathBuf,
    /// `bwrap`, by absolute path, its preflight passed.
    pub bwrap: PathBuf,
}

/// The live arm's inputs, or `None` (with the reason printed) when the arm is skipped because
/// [`LOCAL_MODEL_VAR`] is unset.
///
/// # Errors
///
/// The variable is set but the endpoint does not answer `GET /v1/models` with the `LOCAL`
/// model, there is no real `omp` on `PATH`, or `bwrap` is missing or cannot create its sandbox:
/// the operator asked for the arm, so it fails.
pub fn live_arm(journey: &str) -> Result<Option<LiveArm>> {
    let Some(host) = std::env::var(LOCAL_MODEL_VAR)
        .ok()
        .filter(|value| !value.is_empty())
    else {
        eprintln!(
            "agentlemancer-e2e {journey}: live arm SKIPPED — ${LOCAL_MODEL_VAR} is unset (set it to the \
             LOCAL model's host:port to run the real omp)"
        );
        return Ok(None);
    };
    if !local_model_answers(&host) {
        bail!("${LOCAL_MODEL_VAR}={host}, but that endpoint did not answer with the LOCAL model");
    }
    let Some(omp) = real_omp() else {
        bail!("${LOCAL_MODEL_VAR} is set, but there is no real `omp` on PATH");
    };
    let bwrap = usable_bwrap()
        .with_context(|| format!("${LOCAL_MODEL_VAR} is set, but the live omp's sandbox"))?;
    eprintln!(
        "agentlemancer-e2e {journey}: live arm with {} under {} against LOCAL at {host}",
        omp.display(),
        bwrap.display()
    );
    Ok(Some(LiveArm { host, omp, bwrap }))
}

/// Whether the endpoint at `host` answers `GET /v1/models` with a body naming `LOCAL`.
fn local_model_answers(host: &str) -> bool {
    let Some(address) = host.to_socket_addrs().ok().and_then(|mut all| all.next()) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(3)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!("GET /v1/models HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = stream.read_to_string(&mut body);
    body.contains("\"LOCAL\"")
}

/// `omp` on the test process's own `PATH` — the children's `PATH` is sealed, so the real binary
/// is named by absolute path.
#[must_use]
pub fn real_omp() -> Option<PathBuf> {
    on_path("omp")
}

/// Writes the private agent dir's `models.yml` (only the `local` provider, its one `LOCAL`
/// model, at `host`; the shape of the operator's own) and `config.yml`, with `tui.titleState`
/// off when `title_state` is false.
///
/// # Errors
///
/// A file that could not be written.
pub fn configure(harness: &Harness, host: &str, title_state: bool) -> Result<()> {
    let agent_dir = harness.omp_agent_dir();
    std::fs::create_dir_all(&agent_dir)?;
    std::fs::write(
        agent_dir.join("models.yml"),
        format!(
            "providers:\n  local:\n    baseUrl: http://{host}/v1\n    apiKey: none\n    api: \
             openai-completions\n    models:\n      - id: LOCAL\n        name: LOCAL\n        \
             reasoning: true\n        contextWindow: 262144\n        maxTokens: 32768\n"
        ),
    )?;
    let tui = if title_state {
        ""
    } else {
        "tui:\n  titleState: false\n"
    };
    std::fs::write(
        agent_dir.join("config.yml"),
        format!("setupVersion: 2\nmemory:\n  backend: off\n{tui}"),
    )?;
    Ok(())
}

/// Spawns the real omp under `bwrap` ([`sandbox_argv`]), fresh (no session argument, no
/// prompt), in `cwd`, and waits for its first title (`π > ` with `tui.titleState` on, `π: `
/// with it off).
///
/// # Errors
///
/// A failed spawn, or no omp title inside [`MODEL_WAIT`].
pub fn spawn_omp(harness: &Harness, arm: &LiveArm, cwd: &Path) -> Result<u64> {
    let omp = arm.omp.to_string_lossy().into_owned();
    let argv = sandbox_argv(
        harness,
        &arm.bwrap,
        &[
            "/usr/bin/env",
            "OMP_SKIP_SETUP=1",
            &omp,
            "--model",
            "local/LOCAL",
        ],
    );
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, cwd, &argv)?;
    harness.wait_for_within("the real omp's first title", MODEL_WAIT, |h| {
        let title = h.pane(pane)?.title;
        Ok((title.starts_with("π >") || title.starts_with("π:")).then_some(()))
    })?;
    Ok(pane)
}

/// The main omp process of this harness: comm `omp`, `PI_CODING_AGENT_DIR` this harness's
/// agent dir, not one of omp's `__omp_worker_*` helpers.
#[must_use]
pub fn omp_pid(harness: &Harness) -> Option<u32> {
    let wanted = format!("PI_CODING_AGENT_DIR={}", harness.omp_agent_dir().display());
    std::fs::read_dir("/proc")
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .find(|pid| {
            let proc = PathBuf::from(format!("/proc/{pid}"));
            let comm = std::fs::read_to_string(proc.join("comm")).unwrap_or_default();
            let cmdline = std::fs::read(proc.join("cmdline")).unwrap_or_default();
            let environ = std::fs::read(proc.join("environ")).unwrap_or_default();
            comm.trim_end() == "omp"
                && !String::from_utf8_lossy(&cmdline).contains("__omp_worker")
                && environ
                    .split(|byte| *byte == 0)
                    .any(|var| var == wanted.as_bytes())
        })
}

/// The `sessions/` files `pid` holds open: one complete observation of `/proc/<pid>/fd`, taken
/// while `pid` is an `omp` (its comm read after the listing). An empty answer is an observed set
/// with no session fd, never a failed read.
///
/// # Errors
///
/// The fd directory or one of its links could not be read (no such pid; an fd that closed
/// mid-listing), or `pid` is not an `omp` by the end of the observation: the set is unobserved.
pub fn session_fds(pid: u32) -> Result<Vec<PathBuf>> {
    let proc = PathBuf::from(format!("/proc/{pid}"));
    let fd_dir = proc.join("fd");
    let mut held = Vec::new();
    for entry in
        std::fs::read_dir(&fd_dir).with_context(|| format!("listing {}", fd_dir.display()))?
    {
        let link = entry
            .with_context(|| format!("listing {}", fd_dir.display()))?
            .path();
        let target =
            std::fs::read_link(&link).with_context(|| format!("reading {}", link.display()))?;
        if target.to_string_lossy().contains("/sessions/") {
            held.push(target);
        }
    }
    let comm = std::fs::read_to_string(proc.join("comm"))
        .with_context(|| format!("reading {}/comm", proc.display()))?;
    if comm.trim_end() != "omp" {
        bail!("pid {pid} is not omp (comm {comm:?}), so its fds say nothing about omp");
    }
    Ok(held)
}

/// The one breadcrumb in the agent dir's `terminal-sessions/` and the Session id its line 2
/// names (the uuid of `<ts>_<uuid>.jsonl`). `None` until exactly one crumb names a file.
#[must_use]
pub fn breadcrumb(harness: &Harness) -> Option<(PathBuf, String)> {
    let dir = harness.omp_agent_dir().join("terminal-sessions");
    let crumbs: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    let [crumb] = crumbs.as_slice() else {
        return None;
    };
    let text = std::fs::read_to_string(crumb).ok()?;
    let file = PathBuf::from(text.lines().nth(1)?);
    let stem = file.file_name()?.to_str()?.strip_suffix(".jsonl")?;
    let (_, uuid) = stem.split_once('_')?;
    Some((crumb.clone(), uuid.to_owned()))
}

/// The Session's depth-2 file under the agent dir's `sessions/`, once it exists.
#[must_use]
pub fn session_file(harness: &Harness, session: &str) -> Option<PathBuf> {
    let suffix = format!("_{session}.jsonl");
    std::fs::read_dir(harness.omp_agent_dir().join("sessions"))
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|slug| std::fs::read_dir(slug.path()).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(&suffix))
}

/// Whether omp's own session file records the start of the `bash` call that reads `fifo`
/// (`{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash","args":
/// {"command":"cat gate"}}}`) — that call, not any `bash` start. `cwd` is omp's
/// working directory, against which a relative operand resolves.
#[must_use]
pub fn fifo_read_started(harness: &Harness, session: &str, cwd: &Path, fifo: &Path) -> bool {
    let Some(file) = session_file(harness, session) else {
        return false;
    };
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .any(|entry| {
            entry["customType"] == "tool_execution_start"
                && entry["data"]["toolName"] == "bash"
                && entry["data"]["args"]["command"]
                    .as_str()
                    .is_some_and(|command| reads_the_fifo(command, cwd, fifo))
        })
}

/// Whether a shell command is exactly `cat <operand>` whose operand — unquoted, resolved against
/// `cwd` — is the file `fifo` itself (both canonicalized; no suffix match).
fn reads_the_fifo(command: &str, cwd: &Path, fifo: &Path) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    let ["cat", operand] = words.as_slice() else {
        return false;
    };
    let unquoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| {
            operand
                .strip_prefix(quote)
                .and_then(|rest| rest.strip_suffix(quote))
        })
        .unwrap_or(operand);
    let named = cwd.join(unquoted);
    match (std::fs::canonicalize(named), std::fs::canonicalize(fifo)) {
        (Ok(named), Ok(fifo)) => named == fifo,
        (Err(_), _) | (_, Err(_)) => false,
    }
}

/// Makes the FIFO in `dir` and answers its path.
///
/// # Errors
///
/// `mkfifo` could not run or failed.
pub fn make_fifo(dir: &Path) -> Result<PathBuf> {
    let fifo = dir.join(FIFO_NAME);
    let status = Command::new("/usr/bin/mkfifo")
        .arg(&fifo)
        .env_clear()
        .status()
        .context("running mkfifo")?;
    if !status.success() {
        bail!("mkfifo {} failed: {status}", fifo.display());
    }
    Ok(fifo)
}

/// `O_NONBLOCK`: a write-only open of a FIFO with no reader fails with `ENXIO` instead of
/// blocking (POSIX `open(2)`). Spelled here, not through a new `libc` dependency.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
/// See the macOS spelling.
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0o4000;
/// `ENXIO`, the same number on Linux and macOS.
const ENXIO: i32 = 6;

/// Releases the blocked `cat`: one line written to the FIFO once a reader holds it open. The
/// write end is opened nonblocking, so a FIFO with no reader is a polled state (`ENXIO`), and
/// the release fails at `within` with that diagnosis instead of hanging in `open`.
///
/// # Errors
///
/// No reader opened the FIFO inside `within`, it could not be opened for another reason, or the
/// write failed.
pub fn release_fifo(fifo: &Path, within: Duration) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut writer = crate::wait_until(
        &format!(
            "a reader to open the FIFO {} (a nonblocking write open answers ENXIO while none has)",
            fifo.display()
        ),
        within,
        || match std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(fifo)
        {
            Ok(writer) => Ok(Some(writer)),
            Err(error) if error.raw_os_error() == Some(ENXIO) => Ok(None),
            Err(error) => Err(error).with_context(|| format!("opening {}", fifo.display())),
        },
    )?;
    writer
        .write_all(b"released\n")
        .with_context(|| format!("writing {}", fifo.display()))
}

/// The event file the reporter writes for an omp Session (`omp-<session>.jsonl` under the
/// events root), when it exists. A missing events root is no event file.
///
/// # Errors
///
/// The events root exists but could not be listed: absence is unobserved.
pub fn event_file(harness: &Harness, session: &str) -> Result<Option<PathBuf>> {
    let root = harness.events_root();
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("listing {}", root.display()));
        }
    };
    for entry in entries {
        let path = entry
            .with_context(|| format!("listing {}", root.display()))?
            .path();
        if path.to_string_lossy().contains(session) {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// One probe's channel-removal control: the removed channel was observed absent, or this probe
/// could not observe it (the probe is then retried, never taken as absence).
#[derive(Debug)]
pub enum Control {
    /// The channel was observed and is absent.
    Held,
    /// The channel could not be observed at this probe, and why.
    Unobserved(anyhow::Error),
}

/// The control of the hookless phases: the data dir holds no event file for the Session.
///
/// # Errors
///
/// An event file for `session` exists.
pub fn no_event_file(harness: &Harness, session: &str) -> Result<Control> {
    match event_file(harness, session) {
        Ok(None) => Ok(Control::Held),
        Ok(Some(file)) => bail!(
            "the hookless phase found an event file for {session}: {}",
            file.display()
        ),
        Err(error) => Ok(Control::Unobserved(error)),
    }
}

/// The state of the sidebar's one omp Card — its agent row whose harness column reads `om` —
/// or `None` while no omp Card, or more than one, is drawn. Only plain's M row draws the harness
/// column (the immersive one draws the health bar and gold there, `ADR-0052`), so a journey that
/// reads this pins `PLAIN_LOOK` before it starts agentlemancer.
#[must_use]
pub fn omp_card_state(sidebar: &str) -> Option<CardState> {
    let rows: Vec<&str> = agent_rows(sidebar)
        .into_iter()
        .filter(|row| row.split_whitespace().any(|word| word == "om"))
        .collect();
    match rows.as_slice() {
        [row] => row_state(row),
        _ => None,
    }
}

/// Waits until the one omp Card reads `state` at a controlled probe ([`wait_controlled`]).
///
/// # Errors
///
/// See [`wait_controlled`].
pub fn wait_card(
    harness: &Harness,
    sidebar: u64,
    state: CardState,
    within: Duration,
    control: impl FnMut(&Harness) -> Result<Control>,
) -> Result<()> {
    wait_controlled(
        harness,
        &format!("the omp Card to read {state:?}"),
        within,
        control,
        |h| Ok(omp_card_state(&h.text(sidebar)?) == Some(state)),
    )
}

/// Waits until `probe` holds, checking `control` at every probe: a violation (`Err`) ends the
/// wait at once; an unobserved control fails that probe (retried, and reported as the last
/// error), so `probe` counts only at a probe whose control was observed to hold.
///
/// # Errors
///
/// `control` was violated, or `probe` did not hold at a controlled probe inside `within`.
pub fn wait_controlled(
    harness: &Harness,
    what: &str,
    within: Duration,
    mut control: impl FnMut(&Harness) -> Result<Control>,
    mut probe: impl FnMut(&Harness) -> Result<bool>,
) -> Result<()> {
    let mut violated = Ok(());
    let result = harness.wait_for_within(what, within, |h| {
        match control(h) {
            Ok(Control::Held) => {}
            Ok(Control::Unobserved(error)) => {
                return Err(error.context("the channel-removal control is unobserved"));
            }
            Err(error) => {
                violated = Err(error);
                return Ok(Some(()));
            }
        }
        Ok(probe(h)?.then_some(()))
    });
    violated?;
    result
}

/// Whether the Session's newest delivery — by [`agentlemancer_event_log::DeliveredEvent::order_key`],
/// the order the
/// sidebar folds by (line order, corrected within a spawn run — omp's or opencode's — by the reporter's pid,
/// ADR-0039), not the physical last line — is the `bash` tool's `tool_execution_start`. omp
/// spawns one reporter per event and their appends race, so an earlier event's line can land
/// after the tool start; this reads the start as newest only through the pid order.
///
/// # Errors
///
/// The event log could not be opened or read.
pub fn newest_event_is_bash_start(harness: &Harness, session: &str) -> Result<bool> {
    let root = harness.events_root();
    let log = EventLog::open(root.clone())
        .with_context(|| format!("opening the event log at {}", root.display()))?;
    let read = log
        .read_all()
        .with_context(|| format!("reading the event log at {}", root.display()))?;
    Ok(read
        .events
        .iter()
        .filter(|delivered| {
            delivered.event.program == "omp" && delivered.event.session.as_str() == session
        })
        .max_by_key(|delivered| delivered.order_key())
        .is_some_and(|newest| {
            newest.event.kind == "tool_execution_start"
                && newest.event.tool.as_deref() == Some("bash")
        }))
}

/// Whether a pane title is omp's busy title: `π ` then a braille spinner frame.
#[must_use]
pub fn busy_title(title: &str) -> bool {
    title
        .strip_prefix("π ")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|frame| ('\u{2800}'..='\u{28ff}').contains(&frame))
}

/// The sidebar's tick trace variable (`AGENTLEMANCER_TICK_TRACE`, `crates/agentlemancer/src/run.rs`): one
/// line per accepted snapshot, `gather_started_at` its gather's wall-clock start in Unix ms.
const TICK_TRACE_VAR: &str = "AGENTLEMANCER_TICK_TRACE";

/// Starts agentlemancer in a new tab with its tick trace written to `trace`, and waits for its first
/// frame — so a journey can tell which of its readings are later than a given moment.
///
/// # Errors
///
/// A failed spawn, or no first frame inside the harness deadline.
pub fn start_traced_agentlemancer(harness: &Harness, trace: &Path) -> Result<u64> {
    let setting = format!("{TICK_TRACE_VAR}={}", trace.display());
    let bin = harness.agentlemancer_bin().to_string_lossy().into_owned();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/usr/bin/env", &setting, &bin],
    )?;
    harness.wait_for_text(
        pane,
        "agentlemancer's first frame (its footer hint)",
        |text| text.contains("q quit"),
    )?;
    Ok(pane)
}

/// Now, in the tick trace's unit: Unix milliseconds.
///
/// # Errors
///
/// The system clock reads before the epoch, or past `i64` milliseconds.
pub fn unix_millis_now() -> Result<i64> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the system clock reads before the Unix epoch")?;
    i64::try_from(since.as_millis()).context("the system clock overflows i64 milliseconds")
}

/// Where a sidebar's tick trace stands relative to a moment `since` (Unix ms) at which a
/// delivery was already on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceReading {
    /// No accepted snapshot began after `since`.
    NoSnapshotAfter,
    /// A snapshot began after `since`, but no frame is traced after it yet.
    SnapshotAfter,
    /// A frame was drawn after a snapshot begun after `since`.
    FrameAfter,
}

/// Reads `trace` for [`TraceReading`]. A snapshot's `gather_started_at` is the shell's `now` for
/// that request, stamped before the shell reads the event log for it (`prepare_async_gather`),
/// so a snapshot begun strictly after `since` folded every line on disk at `since`. Its trace
/// line is enqueued in the same handler that installs it, and the writer keeps order, so a
/// key's `"frame":"drawn"` line after it is a frame drawn from that snapshot or a later one. A
/// missing trace is no snapshot yet; a torn last line is not read.
///
/// # Errors
///
/// The trace exists but could not be read.
pub fn trace_reading(trace: &Path, since: i64) -> Result<TraceReading> {
    let text = match std::fs::read_to_string(trace) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(TraceReading::NoSnapshotAfter);
        }
        Err(error) => return Err(error).with_context(|| format!("reading {}", trace.display())),
    };
    let mut reading = TraceReading::NoSnapshotAfter;
    for record in text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let began_after = record["gather_started_at"]
            .as_i64()
            .is_some_and(|started| started > since);
        reading = match reading {
            TraceReading::NoSnapshotAfter if began_after => TraceReading::SnapshotAfter,
            TraceReading::SnapshotAfter if record["frame"] == "drawn" => {
                return Ok(TraceReading::FrameAfter);
            }
            TraceReading::NoSnapshotAfter | TraceReading::SnapshotAfter => reading,
            TraceReading::FrameAfter => return Ok(reading),
        };
    }
    Ok(reading)
}

/// The key a journey presses to make the sidebar trace a frame: a selection move up, which
/// changes no Card's state.
const FRAME_KEY: &str = "k";

/// Waits until the sidebar's screen is known to draw a reconcile that folded every event on
/// disk at `since`: a snapshot begun after `since` is traced, then one key is pressed and its
/// drawn frame is traced after that snapshot ([`trace_reading`]). `control` is checked at every
/// probe ([`wait_controlled`]).
///
/// # Errors
///
/// `control` was violated, or the trace did not reach a frame after `since` inside `within`.
pub fn wait_fresh_frame(
    harness: &Harness,
    sidebar: u64,
    trace: &Path,
    since: i64,
    within: Duration,
    mut control: impl FnMut(&Harness) -> Result<Control>,
) -> Result<()> {
    wait_controlled(
        harness,
        "the sidebar to trace a snapshot begun after the delivery was on disk",
        within,
        &mut control,
        |_| Ok(trace_reading(trace, since)? != TraceReading::NoSnapshotAfter),
    )?;
    harness.send(sidebar, FRAME_KEY)?;
    wait_controlled(
        harness,
        "the sidebar to trace a frame drawn after that snapshot",
        within,
        &mut control,
        |_| Ok(trace_reading(trace, since)? == TraceReading::FrameAfter),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> tempfile::TempDir {
        match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        }
    }

    fn fifo_in(dir: &Path) -> PathBuf {
        match make_fifo(dir) {
            Ok(fifo) => fifo,
            Err(error) => panic!("a FIFO: {error:#}"),
        }
    }

    #[test]
    fn only_cat_of_the_journeys_own_fifo_is_the_fifo_read() {
        let dir = temp();
        let cwd = dir.path();
        let fifo = fifo_in(cwd);
        assert!(std::fs::write(cwd.join("notgate"), "").is_ok());
        let other = cwd.join("other");
        assert!(std::fs::create_dir(&other).is_ok());
        let other_fifo = fifo_in(&other);
        let absolute = format!("cat {}", fifo.display());
        for read in [
            "cat gate",
            "cat ./gate",
            "cat \"gate\"",
            "cat 'gate'",
            &absolute,
        ] {
            assert!(reads_the_fifo(read, cwd, &fifo), "{read:?} reads the FIFO");
        }
        let other_absolute = format!("cat {}", other_fifo.display());
        for not_read in [
            "cat notgate",
            "cat /other/gate",
            "cat other/gate",
            &other_absolute,
            "cat gate extra",
            "test -p gate && cat gate",
            "cat",
            "head gate",
        ] {
            assert!(
                !reads_the_fifo(not_read, cwd, &fifo),
                "{not_read:?} is not the FIFO read"
            );
        }
    }

    #[test]
    fn only_a_frame_drawn_after_a_snapshot_begun_after_the_moment_is_fresh() {
        let dir = temp();
        let trace = dir.path().join("trace.jsonl");
        let read = |lines: &str| {
            assert!(std::fs::write(&trace, lines).is_ok());
            match trace_reading(&trace, 1_000) {
                Ok(reading) => reading,
                Err(error) => panic!("reading the trace: {error:#}"),
            }
        };
        let old = r#"{"gather_started_at":1000,"gather_ms":3}"#;
        let new = r#"{"gather_started_at":1001,"gather_ms":3}"#;
        let drawn = r#"{"event_at":5,"frame":"drawn","event_to_frame_ms":1}"#;
        let quit = r#"{"event_at":5,"frame":"quit"}"#;
        assert!(std::fs::remove_file(&trace).is_err());
        assert_eq!(
            trace_reading(&trace, 1_000).ok(),
            Some(TraceReading::NoSnapshotAfter)
        );
        assert_eq!(
            read(&format!("{old}\n{drawn}\n")),
            TraceReading::NoSnapshotAfter
        );
        assert_eq!(
            read(&format!("{drawn}\n{new}\n")),
            TraceReading::SnapshotAfter
        );
        assert_eq!(
            read(&format!("{new}\n{quit}\n")),
            TraceReading::SnapshotAfter
        );
        assert_eq!(
            read(&format!("{old}\n{new}\n{drawn}\n")),
            TraceReading::FrameAfter
        );
        assert_eq!(
            read(&format!("{new}\n{{\"event_at\":5,\"fra")),
            TraceReading::SnapshotAfter
        );
    }

    #[test]
    fn releasing_a_fifo_nobody_reads_fails_at_its_deadline_with_the_reason() {
        let dir = temp();
        let fifo = fifo_in(dir.path());
        let started = std::time::Instant::now();
        let released = release_fifo(&fifo, Duration::from_millis(300));
        let took = started.elapsed();
        let Err(error) = released else {
            panic!("a FIFO with no reader cannot be released");
        };
        let message = format!("{error:#}");
        assert!(
            message.contains("timed out") && message.contains("a reader to open the FIFO"),
            "the failure names the missing reader: {message}"
        );
        assert!(took < Duration::from_secs(5), "no hang in open: {took:?}");
    }

    #[test]
    fn releasing_a_fifo_with_a_blocked_reader_hands_it_one_line() {
        let dir = temp();
        let fifo = fifo_in(dir.path());
        let reading = fifo.clone();
        let reader = std::thread::spawn(move || std::fs::read_to_string(reading));
        assert!(release_fifo(&fifo, Duration::from_secs(10)).is_ok());
        match reader.join() {
            Ok(Ok(text)) => assert_eq!(text, "released\n"),
            Ok(Err(error)) => panic!("the reader failed: {error}"),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_pid_that_does_not_exist_is_an_unobserved_fd_set_not_an_empty_one() {
        assert!(session_fds(u32::MAX).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_that_is_not_omp_is_an_unobserved_fd_set() {
        assert!(session_fds(std::process::id()).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_live_omp_holding_no_session_file_is_an_observed_empty_set() {
        let dir = temp();
        let omp = dir.path().join("omp");
        // Copied by a short-lived cleared-environment `cp`, waited for before the exec: this
        // multithreaded process never holds the program open for writing, so no concurrent
        // fork can carry a write descriptor into a child and fail the exec with `ETXTBSY`
        // (`agentlemancer_testkit::write_executable`'s hazard).
        let copied = Command::new("/bin/cp")
            .arg("/bin/sh")
            .arg(&omp)
            .env_clear()
            .status();
        assert!(
            copied.as_ref().is_ok_and(std::process::ExitStatus::success),
            "copying /bin/sh as omp: {copied:?}"
        );
        // The child says it is running its own program before the observation: read right after
        // `spawn`, `/proc/<pid>/fd` once refused with EACCES (an integrated battery, 2026-10-20) —
        // a process still in its exec, not the process this test means.
        let mut child = match Command::new(&omp)
            .args(["-c", "echo ready; read line"])
            .env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(error) => panic!("spawning a process named omp: {error}"),
        };
        let mut ready = String::new();
        if let Some(stdout) = child.stdout.take() {
            let _ = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut ready);
        }
        assert_eq!(ready, "ready\n", "the stand-in omp started");
        let observed = session_fds(child.id());
        drop(child.stdin.take());
        let _ = child.wait();
        match observed {
            Ok(held) => assert!(held.is_empty(), "no session fd: {held:?}"),
            Err(error) => panic!("a live omp's fds are observable: {error:#}"),
        }
    }
}
