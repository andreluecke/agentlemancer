//! Production `ProcessInspector`: one `ps` shell-out per tty, plus one for the processes that are
//! on no tty at all — parsed at the edge.
//!
//! The port exists because the *operating system* varies here, and this module is where that
//! variation is absorbed: invocations that mean the same thing on macOS and on Linux, and
//! parsers whose output is identical for both. Nothing downstream may branch on the OS.
//!
//! # Two invocations, and why the second one exists
//!
//! `ps -t <tty> -o pid=,ucomm=,args=` answers "who is in this pane?", which is the question the
//! panes themselves suggest. It cannot answer "is this pid still running?" for an agent that has
//! no controlling terminal — a detached Claude Code run (`bg-pty-host`, a background or scripted
//! session), which is on nobody's tty and therefore in nobody's per-tty listing. Such a Session's
//! own store names its pid, and `core::reconcile`'s Rule L1 would confirm it instantly if the pid
//! were in the tick's process table at all; before the second invocation it never was, so a
//! detached-but-alive Session had **no liveness path whatsoever** and derived `Dead` while
//! running.
//!
//! `ps -A -o tty=,pid=,ucomm=,args=` closes exactly that gap and nothing else: it is filtered
//! down to the rows whose tty column is the no-tty marker (`NO_TTY_MARKERS`), which arrive as
//! observations with `tty: None`. A process with no tty joins no pane, so it can never become a
//! pane's occupant (Rule L2), a pane candidate (Rule V's C-tty), or a Slay target (Rule P) — every
//! one of those is a per-tty join, and an absent tty matches none of them. The one thing it can
//! do is be *found by pid*, which is the whole of what Rule L1 asks.
//!
//! # Why `ucomm`, and what agentlemancer compares it against
//!
//! The column is `ucomm`, not `comm`. On Linux the two are synonyms for the bare command
//! name; on macOS `comm` is the executable's **full path** (`/bin/zsh`) while `ucomm` is the
//! bare accounting name (`zsh`). Selecting `comm` would therefore make one OS report
//! `/Users/u/.local/bin/claude` and the other `claude`, and the difference would leak into
//! whatever compares them. `ucomm` is the one spelling that is the same claim on both.
//!
//! It is truncated by both kernels — macOS to 16 bytes, Linux to 15 — which is visible in the
//! committed fixtures (`gitstatusd-darwi`). That truncation is the reason the exact recognition
//! rule in `agentlemancer_agents::recognition` is a set of short, exact names rather than a
//! substring or path match.
//!
//! **What this module does not do.** `processes_on_tty` reports *every* process on the tty,
//! verbatim, agent or not — the port reports, it never decides (`core::ports`). Which Harness a
//! command line names is `agentlemancer_agents::recognition`'s, beside the adapters that write
//! those command lines; *weighing* it into a Card state is `reconcile`'s alone. The one
//! classification kept here is [`forwards_sessions`], which is about terminal forwarders, not
//! about any Harness.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::AttributedProcess;
use agentlemancer_core::ports::{
    Pid, ProcessInspectError, ProcessInspector, ProcessObservation, TerminateError, TtyName,
};

use crate::{briefly, reported_argv, run_with_timeout};

/// The binary name invoked, and the argv-0 of every invocation.
pub const PS_BIN: &str = "ps";

/// The binary Slay's `SIGTERM` is sent through — an **absolute path**, deliberately.
///
/// Most shell-outs in this crate resolve their binary on `PATH`; this one must not, nor
/// `run_with_timeout`'s group kill, which runs this same path. A `kill` planted earlier on `PATH`
/// than the real one would receive a pid agentlemancer has decided is safe to signal, and get to do
/// anything at all with it. `/bin/kill` exists on both
/// supported platforms (macOS ships it; on Linux it is procps' `kill`, and the coreutils-only
/// systems that lack it surface as `TerminateError::Unavailable` naming this exact path, which
/// is an honest report rather than a silent fallback to something else).
///
/// Shelling out rather than calling `kill(2)`: this crate forbids `unsafe`, `std` exposes no
/// signal API, and adding a `libc`/`nix` dependency for one call is not a trade Boring Tech
/// First makes — a `kill` binary is as boring as technology gets, and the crate already shells
/// out to one for its own process groups.
pub const KILL_BIN: &str = "/bin/kill";

/// The signal Slay sends. `SIGTERM` and only ever `SIGTERM` — spelled by name so no numeric
/// mix-up is possible, and never followed by a second, harder signal (ADR-0004).
pub const TERM_SIGNAL: &str = "-TERM";

/// The bound on the `kill` call, in milliseconds.
///
/// Shorter than the `ps` bound: `kill` either delivers a signal or reports why it did not, and
/// neither takes measurable time. Exceeding this means something is wrong with the machine, not
/// with the request.
pub const TERMINATE_TIMEOUT_MILLIS: u64 = 1_000;

/// The output format asked of `ps`: the pid, the bare command name, then the full command
/// line, no headers.
///
/// `args` is requested **last** and deliberately: it is the one column whose content can
/// itself contain whitespace (an argument with a space in it), so putting it after `pid` and
/// `ucomm` means the parser can find those two unambiguously — split off the first two
/// whitespace-delimited tokens, and everything left over is `args`, spaces included — rather
/// than a later column ever being mistaken for a shift in an earlier one.
///
/// One place, so the parser and the invocation cannot drift into disagreeing about how many
/// columns there are.
pub const PS_FORMAT: &str = "pid=,ucomm=,args=";

/// The output format asked of the whole-table `ps`: the tty, then exactly [`PS_FORMAT`]'s three
/// columns.
///
/// The tty is asked for **first** and `args` still last, for the same reason `PS_FORMAT` orders
/// its columns that way: every column whose content could contain whitespace must come after the
/// ones the parser locates by position. A tty name never contains a space, and neither does the
/// no-tty marker.
pub const PS_ALL_FORMAT: &str = "tty=,pid=,ucomm=,args=";

/// The side listing asked of `ps` right after [`PS_FORMAT`]/[`PS_ALL_FORMAT`] on every OS but
/// Linux (which reads `/proc/<pid>/comm` instead, see `proc_comm_names`): the pid and `ucomm`
/// **alone**, `ucomm` last, so every space in it is its own.
///
/// Exists because the main listing cannot say where a spaced `ucomm` (`omp daemon brok`,
/// `Claude Helper (R`) ends when no row has a single-word name (one row, or all spaced) —
/// the intent's Q5 door: a `comm` containing spaces can no longer mis-split a row. Asked
/// *after* the main listing, so every process the main listing reports and that is still
/// alive is in it; a process gone in between costs only its own exact split.
pub const PS_UCOMM_FORMAT: &str = "pid=,ucomm=";

/// What the process table prints in the `tty` column for a process with **no controlling
/// terminal**.
///
/// Three spellings, because two process tables spell it differently and neither documents it as a
/// contract: `??` is macOS's (verified live on this machine — `ps -A -o tty=` prints it for every
/// daemon, including a running `claude bg-pty-host`), `?` is procps', and `-` is the spelling
/// some other `ps` implementations use. A row whose tty column is any of them is a *tty-less
/// process*, reported with `tty: None`; a row whose tty column is anything else names a real tty
/// and is not this listing's business — the per-tty lookups own those, and this parser drops
/// them.
///
/// Add-only, and only ever from an observed listing: a spelling nobody has seen is not guessed
/// at, it simply leaves that row looking like a tty row, which costs a detached Session its
/// liveness path exactly as before this listing existed — never a false claim.
const NO_TTY_MARKERS: [&str; 3] = ["??", "?", "-"];

/// The bound on every `ps` call, in milliseconds — the value reported in
/// `ProcessInspectError::Timeout`.
pub const CALL_TIMEOUT_MILLIS: u64 = 1_000;

/// Production `ProcessInspector`: shells out to `ps`, once per tty — and, for Slay alone, to
/// `/bin/kill`.
///
/// **Amended 2026-08 (ADR-0004).** This adapter used to be read-only in fact as well as in
/// contract. It now has exactly one write, [`ProcessInspector::terminate`], reachable only from
/// a user's confirmed Slay and only with an `AttributedProcess` `reconcile` minted; the poll
/// path still never signals anything. Stateless, so sharing one instance across the poll and
/// action paths needs no synchronization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PsShellOut;

impl PsShellOut {
    /// The inspector, resolving `ps` on `PATH` at call time.
    ///
    /// No configuration to take: unlike `wezterm`, `ps` is at a standard location on every
    /// supported OS, and a machine without it has no process table agentlemancer can read anyway —
    /// which surfaces as `ProcessInspectError::Unavailable`, not as a silently empty tty.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Runs `ps <argv>` under `CALL_TIMEOUT_MILLIS` and returns its stdout.
    ///
    /// The one impure function in this module.
    ///
    /// # Errors
    ///
    /// `ProcessInspectError::Unavailable` when `ps` could not be executed, `Timeout` when the
    /// bound was exceeded, and `CommandFailed` with stderr verbatim on a non-zero exit —
    /// *except* the one non-zero exit that is not a failure: `ps` exits non-zero having
    /// printed nothing when the tty does not exist. That case must return `Ok(String::new())`,
    /// because a tty that is gone has no processes and absence is data (see the port's
    /// contract). The two are told apart structurally, by asking the filesystem whether the
    /// device is there, never by matching on `ps`'s wording.
    fn run(argv: Vec<String>, tty: &TtyName) -> Result<String, ProcessInspectError> {
        // `argv` spells its own harness name as element 0 (see `ps_argv`'s doc and the test
        // fixture `vec!["ps", "-t", …]`), for the error types to print the whole invocation
        // as one Vec; the arguments actually handed to the already-named `ps` binary are
        // everything after it.
        let mut command = Command::new(PS_BIN);
        command.args(&argv[1..]);
        let outcome = run_with_timeout(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS))
            .map_err(|source| ProcessInspectError::Unavailable {
                bin: PathBuf::from(PS_BIN),
                source,
            })?;
        let Some(output) = outcome else {
            return Err(ProcessInspectError::Timeout {
                argv,
                after_millis: CALL_TIMEOUT_MILLIS,
            });
        };

        if !output.status.success() {
            // The one non-zero exit that is not a failure: a tty that has gone away. Told
            // apart from a genuine failure structurally, by asking the filesystem, never by
            // matching on `ps`'s wording.
            if output.stdout.is_empty() && !device_path(tty).exists() {
                return Ok(String::new());
            }
            return Err(ProcessInspectError::CommandFailed {
                argv,
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }

        String::from_utf8(output.stdout).map_err(|error| ProcessInspectError::Unparseable {
            tty: tty.clone(),
            expected: "UTF-8 output".to_owned(),
            found: format!("{error}"),
        })
    }

    /// Runs `ps -A -o tty=,pid=,ucomm=,args=` under [`CALL_TIMEOUT_MILLIS`] and returns its
    /// stdout.
    ///
    /// The second and last impure function in this module, and the only invocation that is not
    /// scoped to one tty. It has to be: the question it answers — *which processes have no
    /// controlling terminal?* — has no tty to ask about.
    ///
    /// **Decoded lossily, deliberately, unlike [`Self::run`].** A per-tty listing covers the
    /// handful of processes in one of the user's own panes, so insisting on UTF-8 there costs
    /// nothing. This listing covers every process on the machine, most of which have nothing to
    /// do with agentlemancer, and one alien byte in one unrelated process's argv would otherwise
    /// blind the *whole tick* — every Card to `Unknown` — for as long as that process lives. The
    /// replacement characters land in the `command`/`args` of the row they came from, where the
    /// worst they can do is stop that row being recognized as a Harness (an honest
    /// `None`); the pid and tty columns are digits and a device name and cannot be affected.
    ///
    /// # Errors
    ///
    /// `ProcessInspectError::Unavailable` when `ps` could not be executed, `Timeout` when the
    /// bound was exceeded, and `CommandFailed` with stderr verbatim on a non-zero exit. There is
    /// no "the tty went away" case here — no tty was named.
    fn run_all(argv: Vec<String>) -> Result<String, ProcessInspectError> {
        let mut command = Command::new(PS_BIN);
        command.args(&argv[1..]);
        let outcome = run_with_timeout(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS))
            .map_err(|source| ProcessInspectError::Unavailable {
                bin: PathBuf::from(PS_BIN),
                source,
            })?;
        let Some(output) = outcome else {
            return Err(ProcessInspectError::Timeout {
                argv,
                after_millis: CALL_TIMEOUT_MILLIS,
            });
        };
        if !output.status.success() {
            return Err(ProcessInspectError::CommandFailed {
                argv,
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl ProcessInspector for PsShellOut {
    fn processes_on_tty(
        &self,
        tty: &TtyName,
    ) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
        let stdout = Self::run(ps_argv(tty), tty)?;
        let exact = if cfg!(target_os = "linux") {
            proc_comm_names(Path::new(PROC_ROOT), &listed_pids(&stdout, false))
        } else {
            parse_ucomm_list(&Self::run(ps_ucomm_argv(tty), tty)?)?
        };
        parse_process_list_exact(&stdout, &exact, tty)
    }

    fn processes_without_tty(&self) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
        let stdout = Self::run_all(ps_all_argv())?;
        let exact = if cfg!(target_os = "linux") {
            proc_comm_names(Path::new(PROC_ROOT), &listed_pids(&stdout, true))
        } else {
            parse_ucomm_list(&Self::run_all(ps_all_ucomm_argv())?)?
        };
        parse_tty_less_process_list_exact(&stdout, &exact)
    }

    fn terminate(&self, process: &AttributedProcess) -> Result<(), TerminateError> {
        let argv = terminate_argv(process.pid())?;
        let mut command = Command::new(KILL_BIN);
        command.args(&argv[1..]);
        let outcome = run_with_timeout(
            &mut command,
            Duration::from_millis(TERMINATE_TIMEOUT_MILLIS),
        )
        .map_err(|source| TerminateError::Unavailable {
            bin: PathBuf::from(KILL_BIN),
            source,
        })?;
        let reported = reported_argv(&argv);
        let Some(output) = outcome else {
            return Err(TerminateError::Timeout {
                argv: reported,
                after_millis: TERMINATE_TIMEOUT_MILLIS,
            });
        };
        if output.status.success() {
            return Ok(());
        }
        Err(TerminateError::Refused {
            argv: reported,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// `/bin/kill -TERM <pid>` — the whole of Slay's mechanism, as a pure argv builder.
///
/// Element 0 is the harness's own name, matching [`ps_argv`]'s convention so the error types can
/// print the whole invocation as one vector; the arguments handed to the already-named binary
/// are everything after it.
///
/// Exactly one positive pid, spelled in decimal. Never `-<pid>` (POSIX's "this pid's whole
/// process group" — the blast radius of Slay is one process), never a second signal, never
/// `-9`. `Pid` is unsigned, so a negative argument is not expressible here at all.
///
/// # Errors
///
/// `TerminateError::ZeroPid` when `pid` is 0: `kill(2)` gives pid 0 the special meaning "every
/// process in *this* process's own process group" — signalling agentlemancer's own process group
/// instead of the one process Slay was asked to end — so no argv is built at all rather than
/// one that would do that. `reconcile`'s Rule P never mints an `AttributedProcess` with this pid
/// (documented there); this is the second, independent refusal, at the OS shell-out boundary, in
/// case a pid ever reaches here some other way (a test double, a future caller).
pub(crate) fn terminate_argv(pid: Pid) -> Result<Vec<OsString>, TerminateError> {
    if pid.as_u32() == 0 {
        return Err(TerminateError::ZeroPid);
    }
    Ok(vec![
        OsString::from(KILL_BIN),
        OsString::from(TERM_SIGNAL),
        OsString::from(pid.as_u32().to_string()),
    ])
}

/// The final path component of one whitespace-delimited `args` token, for
/// [`forwards_sessions`]'s `argv[0]` comparison. Falls back to the token itself when it has no
/// final component to extract (empty, or `/`-only), which only ever makes the subsequent
/// exact-name comparison fail rather than panic.
fn final_component(token: &str) -> &str {
    Path::new(token)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(token)
}

/// The basenames of known terminal-session forwarders: processes whose presence on a tty means
/// the tty's real workload may live on a *different* pty than the one this pass inspects — the
/// pane holds only the forwarding client, while the agent runs inside a nested multiplexer or on
/// the far end of a remote connection (`tmux attach`, `ssh host`, and the like). Add-only, the
/// same discipline as `agentlemancer_agents::recognition::agent_comm`: this list is what
/// `core::reconcile`'s Rule L2 carve-out waives its attribution test for, so removing or renaming
/// an entry silently narrows or widens which nested sessions agentlemancer stops declaring `Dead`.
///
/// `sshd` is included deliberately: an *inbound* `ssh` connection's server-side process forwards
/// a session exactly as the client-side `ssh` does — the shell (or agent) it spawns runs beyond
/// it, on a pty this pass never inspects the same way a nested `tmux` session's panes are beyond
/// it. `ssh-agent` is deliberately excluded even though its name contains `ssh`: it forwards *key
/// material*, never a terminal session, and is commonly present on a tty that holds nothing but
/// an ordinary login shell — including it would waive the attribution test on processes with no
/// bearing on where the real agent lives.
const KNOWN_FORWARDERS: [&str; 7] = [
    "tmux",
    "screen",
    "ssh",
    "sshd",
    "mosh-client",
    "et",
    "zellij",
];

/// Whether one observed process is a known terminal-session forwarder —
/// `ProcessObservation::forwards_sessions`'s only source of truth.
///
/// Exact component match only, the same discipline as
/// `agentlemancer_agents::recognition::recognize_agent_process`: `ucomm`
/// (`comm`) is compared verbatim against `KNOWN_FORWARDERS`, and `args`'s `argv[0]` is compared
/// by its final path component, never a substring search over either field — a script named
/// `my-ssh-wrapper` or a directory that happens to contain `tmux` in its path matches nothing.
///
/// Read by `agentlemancer::gather`'s single attribution funnel and stamped onto
/// `ProcessObservation::forwards_sessions` for every observation that reaches a
/// [`TickSnapshot`](agentlemancer_core::reconcile::TickSnapshot); `core::reconcile`'s Rule L2 is the
/// only consumer of the result.
#[must_use]
pub fn forwards_sessions(args: &str, ucomm: &str) -> bool {
    if KNOWN_FORWARDERS.contains(&ucomm) {
        return true;
    }
    let Some(argv0) = args.split_whitespace().next() else {
        return false;
    };
    KNOWN_FORWARDERS.contains(&final_component(argv0))
}

/// `ps -t <tty> -o pid=,ucomm=,args=` — the processes attached to one tty.
///
/// The tty is passed exactly as the mux spelled it. Both `ttys004` and `/dev/ttys004` are
/// accepted by `ps` on macOS and by procps on Linux, so nothing is normalized here — the
/// `TtyName` that goes in is the one that comes back on every `ProcessObservation`, which is
/// what keeps the join against `PaneObservation::tty` from drifting.
pub(crate) fn ps_argv(tty: &TtyName) -> Vec<String> {
    vec![
        PS_BIN.to_owned(),
        "-t".to_owned(),
        tty.as_str().to_owned(),
        "-o".to_owned(),
        PS_FORMAT.to_owned(),
    ]
}

/// `ps -A -o tty=,pid=,ucomm=,args=` — every process on the machine, with its tty column.
///
/// `-A` and not a BSD-style `ax`: `-A` is the one spelling POSIX gives for "all processes", and
/// both supported process tables accept it as written (macOS's `ps` documents it as "including
/// those without controlling terminals" — which is the whole point — and procps documents it as
/// identical to `-e`). Mixing BSD and UNIX option styles is exactly where the two implementations
/// stop agreeing, so this invocation does not.
///
/// Only the rows whose tty column is a [`NO_TTY_MARKERS`] spelling are kept
/// ([`parse_tty_less_process_list`]); the processes that *are* on a tty are listed here too, and
/// deliberately dropped, because the per-tty invocation is what owns them and re-deriving them
/// from a second listing would be a second spelling of the same fact.
pub(crate) fn ps_all_argv() -> Vec<String> {
    vec![
        PS_BIN.to_owned(),
        "-A".to_owned(),
        "-o".to_owned(),
        PS_ALL_FORMAT.to_owned(),
    ]
}

/// `ps -t <tty> -o pid=,ucomm=` — the exact-`ucomm` side listing for one tty
/// ([`PS_UCOMM_FORMAT`]).
pub(crate) fn ps_ucomm_argv(tty: &TtyName) -> Vec<String> {
    vec![
        PS_BIN.to_owned(),
        "-t".to_owned(),
        tty.as_str().to_owned(),
        "-o".to_owned(),
        PS_UCOMM_FORMAT.to_owned(),
    ]
}

/// `ps -A -o pid=,ucomm=` — the exact-`ucomm` side listing for the whole machine
/// ([`PS_UCOMM_FORMAT`]).
pub(crate) fn ps_all_ucomm_argv() -> Vec<String> {
    vec![
        PS_BIN.to_owned(),
        "-A".to_owned(),
        "-o".to_owned(),
        PS_UCOMM_FORMAT.to_owned(),
    ]
}

/// Turns `ps -A -o tty=,pid=,ucomm=,args=` output into observations of the **tty-less** processes
/// only, in the order `ps` listed them, each with `tty: None`.
///
/// Pure, and identical for macOS and Linux. Each row is the tty column, then exactly the three
/// columns [`parse_process_list`] already reads, so the two parsers agree about `pid`, `command`,
/// and `args` by construction — this one splits off the leading tty column and hands the rest to
/// the same rule.
///
/// A row whose tty column is a real tty name is **skipped, not rejected**: it is a process the
/// per-tty lookups already report, and this listing exists only for the ones they structurally
/// cannot see. Skipping is what "include tty-less processes" means here — nothing is dropped that
/// this listing is responsible for.
///
/// # Errors
///
/// [`ProcessInspectError::UnparseableListing`], naming the offending row, when a *kept* row is
/// not that shape — a header row (which the `=` suffixes suppress, so its presence means the
/// invocation drifted), a non-numeric pid, or a pid with no command after it. All-or-nothing for
/// the same reason as [`parse_process_list`]: "these are the tty-less processes" must not be a
/// half-true claim, because a pid missing from it is what `reconcile` reads as a Session with no
/// process.
///
/// Test-only: production always supplies the side listing
/// ([`parse_tty_less_process_list_exact`]); this is that parser with an empty one.
#[cfg(test)]
pub(crate) fn parse_tty_less_process_list(
    stdout: &str,
) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
    parse_tty_less_process_list_exact(stdout, &BTreeMap::new())
}

/// [`parse_tty_less_process_list`] with each pid's exact `ucomm` from the side listing
/// `ps -A -o pid=,ucomm=` ([`parse_ucomm_list`]) — the production path, for the same reason
/// as [`parse_process_list_exact`].
///
/// # Errors
///
/// Exactly [`parse_tty_less_process_list`]'s.
pub(crate) fn parse_tty_less_process_list_exact(
    stdout: &str,
    exact: &BTreeMap<Pid, String>,
) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
    let mut processes = Vec::new();
    let mut rows: Vec<&str> = Vec::new();
    for line in stdout.lines() {
        let row = line.trim();
        if row.is_empty() {
            continue;
        }
        let Some((tty, _remainder)) = row.split_once(char::is_whitespace) else {
            return Err(unparseable_listing(row));
        };
        if !NO_TTY_MARKERS.contains(&tty) {
            continue;
        }
        rows.push(row);
    }
    let stripped: Vec<&str> = rows
        .iter()
        .map(|row| {
            let (_, remainder) = row.split_once(char::is_whitespace).unwrap_or_default();
            remainder.trim_start()
        })
        .collect();
    let width = ucomm_field_width(&stripped);
    for row in &rows {
        // Invariant: only NO_TTY rows reach here; the loop above already split on whitespace.
        let Some((_, remainder)) = row.split_once(char::is_whitespace) else {
            return Err(unparseable_listing(row));
        };
        let (pid, command, args) = parse_row(remainder.trim_start(), width, exact)
            .ok_or_else(|| unparseable_listing(row))?;
        processes.push(ProcessObservation {
            pid,
            // The one fact this listing exists to carry: no controlling terminal, recorded as the
            // absence it is rather than as a placeholder name no join could match honestly.
            tty: None,
            command,
            args,
            // Classified by `agentlemancer::gather`'s single attribution funnel, exactly like every
            // observation from the per-tty path — the port reports, it never decides.
            harness: None,
            forwards_sessions: false,
            names_session: None,
        });
    }
    Ok(processes)
}

/// The `pid=,ucomm=,args=` triple both parsers read, or `None` when the row is not that shape.
///
/// One rule, one place: the per-tty listing and the whole-machine listing differ only in the
/// column that comes *before* this, so the columns they share are read by the same code and
/// cannot drift into disagreeing.
///
/// `ucomm` can contain its own embedded space when the kernel's 15/16-byte truncation lands
/// mid-word (`omp daemon brok`, `Claude Helper (R`). Two sources decide where it ends, in this
/// order:
///
/// 1. `exact` — the row's pid looked up in the side listing `ps -o pid=,ucomm=` printed
///    ([`PS_UCOMM_FORMAT`]), where `ucomm` is the **last** column and so owns every space in
///    it. Used only when this row's remainder really starts with that name followed by a
///    column boundary; a mismatch (the pid was reused between the two calls) falls through.
/// 2. `ucomm_width` — the args-column start inferred across the whole listing
///    ([`ucomm_field_width`]), exact whenever any row's `ucomm` is a single word.
///
/// Never slices inside a character: a width that lands mid-character (padding counted in
/// characters by one `ps`, bytes by another) snaps back to the previous boundary.
fn parse_row(
    row: &str,
    ucomm_width: usize,
    exact: &BTreeMap<Pid, String>,
) -> Option<(Pid, String, String)> {
    let (pid_text, remainder) = row.trim_start().split_once(char::is_whitespace)?;
    let pid = Pid::new(pid_text.parse::<u32>().ok()?);
    let remainder = remainder.trim_start();
    if let Some(ucomm) = exact.get(&pid)
        && let Some(rest) = remainder.strip_prefix(ucomm.as_str())
        && !ucomm.is_empty()
        && (rest.is_empty() || rest.starts_with(char::is_whitespace))
    {
        return Some((pid, ucomm.clone(), rest.trim().to_owned()));
    }
    let (command, args) = if remainder.len() <= ucomm_width {
        (remainder, "")
    } else {
        let mut split = ucomm_width;
        while !remainder.is_char_boundary(split) {
            split -= 1;
        }
        (remainder[..split].trim_end(), remainder[split..].trim())
    };
    if command.is_empty() {
        return None;
    }
    Some((pid, command.to_owned(), args.to_owned()))
}

/// Turns `ps -o pid=,ucomm=` output — [`PS_UCOMM_FORMAT`], `ucomm` last — into each pid's
/// exact `ucomm`, spaces and all.
///
/// Pure. The side listing exists only to say where a `ucomm` ends; it is never a source of
/// processes (a pid only it lists was born between the two calls and is not reported).
///
/// # Errors
///
/// [`ProcessInspectError::UnparseableListing`] naming the row when a non-blank row does not
/// start with a decimal pid — the invocation drifted, so the whole side listing is refused
/// rather than half-believed.
pub fn parse_ucomm_list(stdout: &str) -> Result<BTreeMap<Pid, String>, ProcessInspectError> {
    let mut names = BTreeMap::new();
    for line in stdout.lines() {
        let row = line.trim();
        if row.is_empty() {
            continue;
        }
        let (pid_text, ucomm) = row.split_once(char::is_whitespace).unwrap_or((row, ""));
        let pid = pid_text
            .parse::<u32>()
            .map_err(|_| unparseable_listing(row))?;
        let ucomm = ucomm.trim_start();
        if !ucomm.is_empty() {
            names.insert(Pid::new(pid), ucomm.to_owned());
        }
    }
    Ok(names)
}

/// The procfs root Linux's exact-`ucomm` source reads, `<root>/<pid>/comm`.
const PROC_ROOT: &str = "/proc";

/// The pids a listing names in its pid column: every row of a per-tty listing
/// ([`PS_FORMAT`]), or — `with_tty`, the whole-table shape ([`PS_ALL_FORMAT`]) — only the
/// tty-less rows, the only ones its parser keeps. A row whose pid column is not a decimal is
/// skipped here; the parser itself refuses it.
fn listed_pids(stdout: &str, with_tty: bool) -> Vec<Pid> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            if with_tty && !NO_TTY_MARKERS.contains(&columns.next()?) {
                return None;
            }
            columns.next()?.parse::<u32>().ok().map(Pid::new)
        })
        .collect()
}

/// Each pid's exact `ucomm` on Linux: `<proc_root>/<pid>/comm`, the kernel task name `ps`
/// prints as `ucomm`, one trailing newline removed and every space kept.
///
/// Linux's replacement for the [`PS_UCOMM_FORMAT`] side listing: a file read per listed pid
/// instead of a second `ps` per listing, so each probe stays exactly one process-table call
/// (J16 pins that cadence). A pid whose file cannot be read — it exited since the listing —
/// or reads empty is simply absent, and its row falls back to the inferred width, exactly as a
/// pid missing from the side listing does.
fn proc_comm_names(proc_root: &Path, pids: &[Pid]) -> BTreeMap<Pid, String> {
    let mut names = BTreeMap::new();
    for pid in pids {
        let Ok(bytes) = std::fs::read(proc_root.join(pid.as_u32().to_string()).join("comm")) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let name = text.strip_suffix('\n').unwrap_or(&text);
        if !name.is_empty() {
            names.insert(*pid, name.to_owned());
        }
    }
    names
}

/// Turns `ps -o pid=,ucomm=,args=` output into observations, in the order `ps` listed them.
///
/// Pure, and identical for macOS and Linux: both are "an optionally-indented decimal pid,
/// whitespace, the command name, whitespace, the rest of the line as `args`", differing only
/// in padding, which is trimmed at each column boundary. Empty output is `Ok(vec![])` — a tty
/// with nothing attached, which is data, not a failure.
///
/// `command` is found the same way this parser always found it — the first whitespace-
/// delimited token after the pid — so a row from before `args` existed still parses; `args` is
/// simply everything left over after that token, trimmed at its edges only (an argument's own
/// *internal* spaces, however many, are kept verbatim — see `PS_FORMAT`'s doc). A row with
/// nothing after the command (`command` was the last thing `ps` printed, or every process's
/// argv was unreadable) yields `args: String::new()`, not an error: an empty command line is
/// data too, not a parse failure.
///
/// A `ucomm` with its own embedded space (`omp daemon brok`, macOS's `Claude Helper (R`) is
/// located by the widest args-column start any row shows, which is
/// exact whenever one row's `ucomm` is a single word. A listing with no such row — one row,
/// or every name spaced — cannot say where its names end on its own; that is what
/// [`parse_process_list_exact`]'s side listing is for, and the production inspector always
/// supplies it. This function is that parser with an empty side listing.
///
/// **`pub` for the chain test, deliberately** (`ADR-0017`, D9): a rule about what is in a pane is
/// only as good as the `ps` output it is fed, and every test of `agentlemancer_core::target` before
/// this point invented its own command list. The one test that runs a *captured* listing all the
/// way through — parse here, de-duplicate in `agentlemancer::run::pane_occupants`, decide in
/// `eligibility` — needs this parser from the binary crate. Widening it costs nothing: it is a
/// pure function over a `&str`, it is this crate's own parse-at-the-edge seam, and the workspace
/// is the only consumer.
///
/// # Errors
///
/// `ProcessInspectError::Unparseable`, naming the tty and the offending line, when a line is
/// not that shape: a header row (which the `=` suffixes suppress, so its presence means the
/// invocation drifted), a non-numeric pid, or a pid with no command after it. All-or-nothing:
/// a listing that is half-understood is not returned half-parsed, because "these are the
/// processes on this tty" would then be a false claim.
pub fn parse_process_list(
    stdout: &str,
    tty: &TtyName,
) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
    parse_process_list_exact(stdout, &BTreeMap::new(), tty)
}

/// [`parse_process_list`] with each pid's exact `ucomm` from the side listing
/// ([`parse_ucomm_list`] over `ps -t <tty> -o pid=,ucomm=`), so a spaced `ucomm` splits at
/// its true end even in a one-row or all-spaced listing — the production path.
///
/// A pid the side listing lacks (or whose name no longer prefixes the row: the pid was
/// reused between the two calls) falls back to the inferred width for that row alone.
///
/// # Errors
///
/// Exactly [`parse_process_list`]'s.
pub fn parse_process_list_exact(
    stdout: &str,
    exact: &BTreeMap<Pid, String>,
    tty: &TtyName,
) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
    let rows: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let width = ucomm_field_width(&rows);
    let mut processes = Vec::new();
    for row in &rows {
        let (pid, command, args) =
            parse_row(row, width, exact).ok_or_else(|| unparseable(tty, row))?;
        processes.push(ProcessObservation {
            pid,
            tty: Some(tty.clone()),
            command,
            args,
            // The parser reports what `ps` printed and classifies nothing: `harness` and
            // `forwards_sessions` are filled by the shell that builds the tick's snapshot
            // (`agentlemancer::gather`), which is the single funnel every `ProcessInspector`'s output
            // passes through, so classification cannot differ between this adapter and a fake.
            harness: None,
            forwards_sessions: false,
            names_session: None,
        });
    }
    Ok(processes)
}

/// Measures the `ucomm` column width in a `ps` listing.
///
/// `ps` pads the `ucomm` column to a fixed width for the entire output: every row's `ucomm`
/// field is left-justified and space-padded to that width, with a single space separator before
/// the `args` column. The width equals the position where the `args` column begins, measured
/// from the start of the `ucomm` field.
///
/// Because the `ucomm` field can contain its own spaces (a kernel-truncated name that lands
/// mid-word, e.g. `omp daemon brok`), the width cannot be found by splitting on the first
/// space. Instead, this function finds the position of the first non-space character that
/// follows the first whitespace-delimited word in each row's `ucomm`-and-args portion, and
/// takes the maximum across all rows: for a row whose `ucomm` is a single word, that position
/// is exactly the `args` start; for a row whose `ucomm` contains spaces, the position points
/// into the middle of the `ucomm` itself and is therefore smaller. The maximum across all
/// rows is the true `args` start position.
///
/// An empty or single-row listing falls back to the legacy split-on-first-space behaviour
/// (width = first-word length), which is the only choice that cannot be wrong when there is
/// no second row to disambiguate.
fn ucomm_field_width(rows: &[&str]) -> usize {
    if rows.is_empty() {
        return 0;
    }
    // For each row, strip the pid column and find the ucomm field's start.
    // `ps` pads the ucomm column to a fixed width W for the entire listing: every row's
    // ucomm field is left-justified and space-padded to W characters, with a single space
    // separator before the args column. W equals the position where the args column begins,
    // measured from the start of the ucomm field.
    //
    // Because the ucomm field can contain its own spaces (a kernel-truncated name that lands
    // mid-word, e.g. `omp daemon brok`), the width cannot be found by splitting on the first
    // space. Instead: for each row, find the position of the first non-space character that
    // follows the first whitespace-delimited word in the ucomm-and-args portion, measured from
    // the start of the ucomm field. For a row whose ucomm is a single word, that position is
    // exactly W (the start of args). For a row whose ucomm contains spaces, that position
    // points into the middle of the ucomm and is therefore smaller than W. Taking the maximum
    // across all rows recovers W: single-word rows report the true args position, and
    // multi-word rows report a smaller position that does not affect the maximum.
    //
    //
    // An empty or single-row listing falls back to the legacy split-on-first-space behaviour
    // (width = first-word length), which is the only choice that cannot be wrong when there is
    // no second row to disambiguate.
    let mut max_width = 0usize;
    let mut row_count = 0usize;
    let mut first_word_len = 0usize;
    for row in rows {
        // Every index below comes from `find`/`split_once`, so each is a character boundary:
        // no byte walk can land inside a multi-byte name.
        let Some((pid_text, rest)) = row.trim_start().split_once(char::is_whitespace) else {
            continue;
        };
        if pid_text.parse::<u32>().is_err() {
            continue;
        }
        let remainder = rest.trim_start();
        if remainder.is_empty() {
            continue;
        }
        row_count += 1;
        let first_word_end = remainder
            .find(char::is_whitespace)
            .unwrap_or(remainder.len());
        if row_count == 1 {
            first_word_len = first_word_end;
        }
        let args_offset = remainder[first_word_end..]
            .find(|c: char| !c.is_whitespace())
            .unwrap_or(0);
        max_width = max_width.max(first_word_end + args_offset);
    }
    // Single-row listing: the first-word length is the only width we can measure. A ucomm that
    // was truncated by the kernel (macOS truncates to 15–16 bytes mid-word) is indistinguishable
    // from a short command whose args follow after one space. The legacy behaviour splits on
    // the first space, which is the only honest choice with no second row to compare against.
    if row_count <= 1 {
        return first_word_len;
    }
    max_width
}

/// The device file a tty name refers to, for the "did the tty go away?" check `run` makes.
///
/// Accepts both spellings the mux may report, because that check must not depend on which one
/// arrived: an absolute path is used as-is, a bare name is resolved under `/dev`.
pub(crate) fn device_path(tty: &TtyName) -> PathBuf {
    let name = Path::new(tty.as_str());
    if name.is_absolute() {
        name.to_path_buf()
    } else {
        Path::new("/dev").join(name)
    }
}

fn unparseable(tty: &TtyName, row: &str) -> ProcessInspectError {
    ProcessInspectError::Unparseable {
        tty: tty.clone(),
        expected: format!("`{PS_FORMAT}` rows: a decimal pid, whitespace, a command name"),
        found: briefly(row),
    }
}

fn unparseable_listing(row: &str) -> ProcessInspectError {
    ProcessInspectError::UnparseableListing {
        expected: format!(
            "`{PS_ALL_FORMAT}` rows: a tty, a decimal pid, whitespace, a command name"
        ),
        found: briefly(row),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KILL_BIN, device_path, forwards_sessions, parse_process_list, parse_tty_less_process_list,
        ps_all_argv, ps_argv, terminate_argv,
    };
    use agentlemancer_core::ports::{
        Pid, ProcessInspectError, ProcessObservation, TerminateError, TtyName,
    };
    use std::fmt::Debug;
    use std::path::PathBuf;

    /// `ps -t ttys004 -o pid=,ucomm=,args=` on macOS: right-aligned pids, the command column
    /// padded to 16 and truncated there, `args` last so its own spaces cannot be mistaken for
    /// a column boundary.
    const MACOS: &str = include_str!("../fixtures/ps/macos_ttys004.txt");
    /// The same invocation under procps on Linux: no padding on the command column.
    const LINUX: &str = include_str!("../fixtures/ps/linux_pts3.txt");
    /// A tty with nothing attached to it.
    const EMPTY: &str = include_str!("../fixtures/ps/empty.txt");
    /// `ps -A -o tty=,pid=,ucomm=,args=` on macOS, trimmed to six rows of a real listing taken on
    /// the machine this was written against: daemons and a *detached* Claude Code run with `??`
    /// in the tty column, and two rows on a real tty that this listing is not responsible for.
    const MACOS_ALL: &str = include_str!("../fixtures/ps/macos_all.txt");
    /// The same invocation under procps, which spells the absent tty `?` and a real one `pts/3`.
    const LINUX_ALL: &str = include_str!("../fixtures/ps/linux_all.txt");

    fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what} must succeed, got Err({error:?})"),
        }
    }

    fn failure<T: Debug, E>(result: Result<T, E>, what: &str) -> E {
        match result {
            Ok(value) => panic!("{what} must fail, got Ok({value:?})"),
            Err(error) => error,
        }
    }

    fn tty() -> TtyName {
        TtyName::new("/dev/ttys004".to_owned())
    }

    fn commands(processes: &[ProcessObservation]) -> Vec<&str> {
        processes
            .iter()
            .map(|process| process.command.as_str())
            .collect()
    }

    #[test]
    fn the_macos_listing_parses_into_every_process_in_order() {
        let processes = ok(parse_process_list(MACOS, &tty()), "parsing macOS ps output");

        assert_eq!(
            processes,
            vec![
                ProcessObservation {
                    pid: Pid::new(11_680),
                    tty: Some(tty()),
                    command: "zsh".to_owned(),
                    args: "-zsh".to_owned(),
                    harness: None,
                    forwards_sessions: false,
                    names_session: None,
                },
                ProcessObservation {
                    pid: Pid::new(11_934),
                    tty: Some(tty()),
                    command: "claude".to_owned(),
                    args: "claude".to_owned(),
                    harness: None,
                    forwards_sessions: false,
                    names_session: None,
                },
                ProcessObservation {
                    pid: Pid::new(12_001),
                    tty: Some(tty()),
                    command: "gitstatusd-darwi".to_owned(),
                    args: "-G v1.5.4 -s -1 -u -1 -d -1 -c -1 -m -1 -v FATAL -t 16".to_owned(),
                    harness: None,
                    forwards_sessions: false,
                    names_session: None,
                },
                ProcessObservation {
                    pid: Pid::new(12_044),
                    tty: Some(tty()),
                    command: "node".to_owned(),
                    args: "/usr/local/lib/node_modules/opencode-ai/bin/opencode --port 4096"
                        .to_owned(),
                    harness: None,
                    forwards_sessions: false,
                    names_session: None,
                },
            ],
            "column padding is trimmed; the kernel's own truncation is reported as found; \
             args keeps its own internal spaces verbatim"
        );
    }

    #[test]
    fn the_linux_listing_parses_the_same_way() {
        let processes = ok(parse_process_list(LINUX, &tty()), "parsing Linux ps output");

        assert_eq!(commands(&processes), vec!["bash", "opencode", "node"]);
        assert_eq!(processes[1].pid, Pid::new(2_903));
        assert_eq!(
            processes[2].args, "/usr/lib/node_modules/opencode-ai/bin/opencode --port 4096",
            "args survives procps's lack of ucomm padding too"
        );
    }

    #[test]
    fn every_observation_echoes_the_tty_that_was_asked_for() {
        // The join key against PaneObservation::tty. Echoing the request rather than
        // re-reading it out of ps output is what makes the two spellings impossible to mix.
        let asked = TtyName::new("ttys004".to_owned());

        let processes = ok(parse_process_list(MACOS, &asked), "parsing macOS ps output");

        assert!(
            processes
                .iter()
                .all(|process| process.tty.as_ref() == Some(&asked))
        );
    }

    // ---- the tty-less listing -----------------------------------------------------------------

    #[test]
    fn the_whole_machine_invocation_asks_for_all_processes_with_their_tty_column() {
        // `-A` and not BSD `ax`: the one spelling both process tables document, and `args` still
        // last so its own spaces cannot be mistaken for a column boundary.
        assert_eq!(
            ps_all_argv(),
            vec![
                "ps".to_owned(),
                "-A".to_owned(),
                "-o".to_owned(),
                "tty=,pid=,ucomm=,args=".to_owned(),
            ]
        );
    }

    #[test]
    fn only_the_rows_with_no_tty_are_kept_and_they_carry_no_tty() {
        // The whole point: a detached agent is on nobody's tty, so it is in nobody's per-tty
        // listing — and `reconcile`'s Rule L1 cannot confirm the pid its store names unless this
        // listing carries it. The rows that *are* on a tty belong to the per-tty invocation and
        // are skipped here rather than reported twice.
        let processes = ok(
            parse_tty_less_process_list(MACOS_ALL),
            "parsing a whole-machine macOS listing",
        );

        assert_eq!(
            processes
                .iter()
                .map(|process| process.pid.as_u32())
                .collect::<Vec<_>>(),
            vec![1, 27_954, 56_480, 84_923],
            "the two `ttys011` rows are not this listing's business"
        );
        assert!(
            processes.iter().all(|process| process.tty.is_none()),
            "no tty is invented for a process that has none: {processes:?}"
        );
    }

    #[test]
    fn the_detached_rows_keep_the_command_and_args_the_per_tty_parser_would_have_read() {
        // One rule for the shared columns (`parse_row`), so the recognizer
        // (`agentlemancer_agents::recognition`) sees exactly what it would have seen had the same
        // process been sitting on a pane's tty.
        let processes = ok(
            parse_tty_less_process_list(MACOS_ALL),
            "parsing a whole-machine macOS listing",
        );
        let Some(detached) = processes.iter().find(|p| p.pid == Pid::new(56_480)) else {
            panic!("the detached agent row must be kept: {processes:?}")
        };

        assert_eq!(
            detached.command, "2.1.224",
            "the kernel's accounting name is the versioned binary, verbatim"
        );
        assert!(
            detached
                .args
                .starts_with("/Users/u/.local/share/claude/versions/2.1.224 "),
            "args travel whole: {:?}",
            detached.args
        );
    }

    #[test]
    fn procps_spelling_of_an_absent_tty_is_read_the_same_way() {
        let processes = ok(
            parse_tty_less_process_list(LINUX_ALL),
            "parsing a whole-machine procps listing",
        );

        assert_eq!(
            processes
                .iter()
                .map(|process| process.pid.as_u32())
                .collect::<Vec<_>>(),
            vec![1, 3140],
            "`?` is procps' no-tty marker; `pts/3` is a real tty"
        );
        assert!(processes.iter().all(|process| process.tty.is_none()));
    }

    #[test]
    fn a_machine_with_nothing_detached_is_an_empty_list_not_a_failure() {
        assert!(
            ok(parse_tty_less_process_list(""), "parsing empty output").is_empty(),
            "absence is data"
        );
        assert!(
            ok(
                parse_tty_less_process_list("ttys004 11680 zsh -zsh\n"),
                "parsing a listing with no tty-less rows"
            )
            .is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn a_kept_row_that_is_not_that_shape_fails_the_whole_listing_naming_it() {
        // All-or-nothing, exactly as the per-tty parser: a pid missing from a half-parsed listing
        // is what `reconcile` would read as a Session with no process.
        for broken in ["?? not-a-pid claude claude", "?? 42", "??"] {
            let error = failure(
                parse_tty_less_process_list(broken),
                "parsing a malformed tty-less row",
            );
            match error {
                ProcessInspectError::UnparseableListing { expected, found } => {
                    assert!(expected.contains("decimal pid"), "{expected}");
                    assert!(!found.is_empty(), "the offending row must be named");
                }
                other => panic!("a malformed row must be UnparseableListing, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_malformed_row_on_a_real_tty_does_not_fail_the_tty_less_listing() {
        // A row this listing is not responsible for is skipped before it is parsed at all: the
        // per-tty invocation owns those rows, and their shape is its business, not this one's.
        assert!(
            ok(
                parse_tty_less_process_list("ttys004 not-a-pid whatever"),
                "parsing a listing whose only oddity is on a tty"
            )
            .is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn a_tty_with_nothing_attached_is_an_empty_list_not_a_failure() {
        assert!(
            ok(parse_process_list(EMPTY, &tty()), "parsing empty output").is_empty(),
            "expected an empty result"
        );
        assert!(
            ok(parse_process_list("\n\n", &tty()), "parsing blank lines").is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn non_agent_processes_are_reported_too_because_the_port_never_decides() {
        let processes = ok(parse_process_list(MACOS, &tty()), "parsing macOS ps output");

        assert_eq!(
            processes.len(),
            4,
            "filtering here would hide the shell that proves the tty is alive"
        );
    }

    #[test]
    fn a_header_row_is_reported_rather_than_read_as_a_process() {
        // The `=` suffixes suppress headers; a header appearing means the invocation drifted,
        // and inventing a pid from it would be a fabricated observation.
        let error = failure(
            parse_process_list("  PID COMMAND\n11680 zsh\n", &tty()),
            "parsing a listing with a header",
        );

        match error {
            ProcessInspectError::Unparseable {
                tty: reported,
                expected,
                found,
            } => {
                assert_eq!(reported, tty(), "the tty is the position");
                assert!(expected.contains("decimal pid"), "{expected}");
                assert!(found.contains("PID COMMAND"), "{found}");
            }
            other => panic!("expected Unparseable, got {other:?}"),
        }
    }

    #[test]
    fn a_row_that_is_not_pid_then_command_fails_the_whole_listing() {
        for row in ["notapid claude", "11680", "-1 claude", "11680 "] {
            let error = failure(
                parse_process_list(row, &tty()),
                &format!("parsing row {row:?}"),
            );
            assert!(
                !error.retriable(),
                "ps answered; a retry answers the same: {error}"
            );
        }
    }

    #[test]
    fn args_with_embedded_spaces_keeps_them_because_it_is_requested_last() {
        // `ucomm` itself is one token (see PS_FORMAT's doc); it is `args` — requested last —
        // whose embedded spaces must survive verbatim, however many there are.
        let processes = ok(
            parse_process_list(
                "11680 claude           --resume \"my session\" --foo   bar\n",
                &tty(),
            ),
            "parsing a row with a multi-word args column",
        );

        assert_eq!(commands(&processes), vec!["claude"]);
        assert_eq!(
            processes[0].args, "--resume \"my session\" --foo   bar",
            "internal spaces (single, doubled, inside quotes) are kept verbatim"
        );
    }

    #[test]
    fn a_row_with_no_args_at_all_parses_with_an_empty_args_field() {
        // `command` was the last thing `ps` printed — nothing to fail on, an empty command
        // line is data, not a parse failure.
        let processes = ok(
            parse_process_list("11680 zsh\n", &tty()),
            "parsing a row with no args column",
        );

        assert_eq!(commands(&processes), vec!["zsh"]);
        assert_eq!(processes[0].args, "");
    }

    #[test]
    fn garbage_in_args_still_parses_because_a_command_line_is_free_text() {
        // `args` is someone else's process's argv — it may contain anything, including bytes
        // that look like they broke something. None of it is ever a parse failure.
        let processes = ok(
            parse_process_list(
                "11680 zsh              \0\t--weird=💥 || rm -rf /\n",
                &tty(),
            ),
            "parsing a row with garbage args",
        );

        assert_eq!(commands(&processes), vec!["zsh"]);
        assert!(
            processes[0].args.contains("--weird=💥"),
            "{:?}",
            processes[0].args
        );
    }

    #[test]
    fn known_forwarders_are_recognized_by_ucomm_or_argv0() {
        for (args, ucomm) in [
            ("tmux attach", "tmux"),
            ("screen -r", "screen"),
            ("ssh myhost", "ssh"),
            ("/usr/sbin/sshd -D", "sshd"),
            ("mosh-client 1.2.3.4 60001", "mosh-client"),
            ("et myhost", "et"),
            ("zellij attach main", "zellij"),
            // Recognized by argv[0]'s final path component even when ucomm was truncated or
            // renamed to something else entirely.
            ("/usr/bin/tmux attach", "13-byte-trunc"),
        ] {
            assert!(
                forwards_sessions(args, ucomm),
                "({args:?}, {ucomm:?}) must be recognized as a session forwarder"
            );
        }
    }

    #[test]
    fn sshd_forwards_sessions_but_ssh_agent_does_not() {
        // The ruling's exact pair: sshd's own spawned shell runs beyond it just as ssh's client
        // side does, so sshd is included. ssh-agent forwards key material, never a session, and
        // sits on ordinary login-shell ttys — including it by a `ssh`-prefix substring match
        // would waive the attribution test for processes with no bearing on where an agent
        // lives, which is exactly what exact-component matching forbids.
        assert!(forwards_sessions("/usr/sbin/sshd -D", "sshd"));
        assert!(!forwards_sessions("ssh-agent -s", "ssh-agent"));
    }

    #[test]
    fn nothing_else_is_recognized_as_a_forwarder() {
        for (args, ucomm) in [
            ("zsh", "zsh"),
            ("-zsh", "zsh"),
            ("claude", "claude"),
            ("vim notes.md", "vim"),
            // A near-miss name — no exact match anywhere.
            ("tmux-wrapper start", "tmux-wrapper"),
            // A path merely containing a forwarder's name as a substring of another component.
            ("/usr/bin/my-ssh-tool", "my-ssh-tool"),
        ] {
            assert!(
                !forwards_sessions(args, ucomm),
                "({args:?}, {ucomm:?}) must not be recognized as a session forwarder"
            );
        }
    }

    #[test]
    fn the_invocation_passes_the_tty_spelling_through_untouched() {
        assert_eq!(
            ps_argv(&TtyName::new("ttys004".to_owned())),
            vec!["ps", "-t", "ttys004", "-o", "pid=,ucomm=,args="]
        );
        assert_eq!(
            ps_argv(&tty()),
            vec!["ps", "-t", "/dev/ttys004", "-o", "pid=,ucomm=,args="]
        );
    }

    #[test]
    fn the_device_check_accepts_both_spellings_of_a_tty() {
        assert_eq!(
            device_path(&TtyName::new("ttys004".to_owned())),
            PathBuf::from("/dev/ttys004")
        );
        assert_eq!(device_path(&tty()), PathBuf::from("/dev/ttys004"));
        assert_eq!(
            device_path(&TtyName::new("pts/3".to_owned())),
            PathBuf::from("/dev/pts/3"),
            "Linux's relative spelling resolves under /dev too"
        );
    }

    #[test]
    fn the_terminate_invocation_is_one_sigterm_to_one_positive_pid() {
        // ADR-0004, and the narrowest blast radius this crate has: one signal, named rather
        // than numbered, to one pid — never a process group, never a second, harder signal.
        let argv: Vec<String> = ok(terminate_argv(Pid::new(4321)), "building a terminate argv")
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();

        assert_eq!(argv, ["/bin/kill", "-TERM", "4321"]);
        assert_eq!(
            argv[0], KILL_BIN,
            "an absolute path, so nothing planted on PATH ever receives a pid agentlemancer chose"
        );
        assert!(
            !argv.iter().any(|arg| arg.starts_with("-4321")),
            "a negative pid would signal the whole process group: {argv:?}"
        );
        for forbidden in ["-9", "-KILL", "-s"] {
            assert!(
                !argv.iter().any(|arg| arg == forbidden),
                "{forbidden} must be unreachable from this builder: {argv:?}"
            );
        }
    }

    #[test]
    fn pid_zero_is_refused_rather_than_signalling_the_whole_process_group() {
        // FIX3: kill(2) gives pid 0 the special meaning "every process in the caller's own
        // process group" — the opposite of Slay's one-process blast radius. No argv is ever
        // built for it, and this is the second, independent refusal (the first is Rule P in
        // agentlemancer-core's `reconcile`, which never mints an `AttributedProcess` with this pid).
        let error = match terminate_argv(Pid::new(0)) {
            Ok(argv) => panic!("pid 0 must be refused, built {argv:?}"),
            Err(error) => error,
        };

        assert!(
            matches!(error, TerminateError::ZeroPid),
            "expected ZeroPid, got {error:?}"
        );
        assert!(!error.retriable(), "pid 0 does not become nonzero on retry");
    }

    // ---- R-G23: spaced-ucomm differential regression (criterion 3) -------------------------

    /// A broker row with a multi-word ucomm no longer mis-splits.
    ///
    /// Two rows so the ucomm width is measurable: the broker row (ucomm `omp daemon brok`,
    /// 15 chars) and a plain `zsh` row (3 chars) pin the field width to 16 (15 + 1 space
    /// separator), so `parse_row` splits at position 16, not at the first space inside
    /// the ucomm.
    #[test]
    fn the_spaced_ucomm_broker_row_parses_correctly() {
        let stdout = concat!(
            "1234  omp daemon brok /home/u/.local/bin/omp __omp_worker_daemon_broker\n",
            "5678  zsh             -zsh\n",
        );
        let tty = TtyName::new("ttys004".to_owned());
        let processes = ok(parse_process_list(stdout, &tty), "parsing broker row");
        let broker = &processes[0];
        assert_eq!(
            broker.command, "omp daemon brok",
            "the ucomm includes its embedded space"
        );
        assert_eq!(
            broker.args, "/home/u/.local/bin/omp __omp_worker_daemon_broker",
            "the args start after the ucomm field, not inside it"
        );
        let shell = &processes[1];
        assert_eq!(shell.command, "zsh");
        assert_eq!(shell.args, "-zsh");
    }

    /// A macOS row with a truncated `Claude Helper (R` ucomm no longer mis-splits.
    #[test]
    fn the_spaced_ucomm_claude_helper_row_parses_correctly() {
        // Two rows so the width is measurable: the helper row and a plain shell row.
        let stdout = "1234  Claude Helper (R  /path/to/ClaudeHelper\n5678 zsh              -zsh\n";
        let tty = TtyName::new("ttys004".to_owned());
        let processes = ok(parse_process_list(stdout, &tty), "parsing helper row");
        let helper = &processes[0];
        assert_eq!(
            helper.command, "Claude Helper (R",
            "the ucomm keeps its embedded space"
        );
        assert_eq!(
            helper.args, "/path/to/ClaudeHelper",
            "the args start at the column boundary, not inside the name"
        );
    }

    /// Rows that parsed the same way before the fix still parse the same way after.
    #[test]
    fn the_differential_is_identical_for_single_word_ucumms() {
        // Claude Code, opencode, and plain-shell rows from the existing fixtures
        // must parse identically to the pre-arc behaviour.
        let tty = TtyName::new("ttys004".to_owned());
        let macos = ok(parse_process_list(MACOS, &tty), "parsing macOS");
        assert_eq!(macos[0].command, "zsh");
        assert_eq!(macos[0].args, "-zsh");
        assert_eq!(macos[1].command, "claude");
        assert_eq!(macos[1].args, "claude");
        assert_eq!(macos[2].command, "gitstatusd-darwi");
        assert_eq!(
            macos[2].args,
            "-G v1.5.4 -s -1 -u -1 -d -1 -c -1 -m -1 -v FATAL -t 16"
        );

        let linux = ok(parse_process_list(LINUX, &tty), "parsing Linux");
        assert_eq!(linux[0].command, "bash");
        assert_eq!(linux[0].args, "-bash");
        assert_eq!(linux[1].command, "opencode");
        assert_eq!(linux[1].args, "opencode");
    }

    // ---- R-G23 (DR7): the exact-`ucomm` side listing ------------------------------------------
    //
    // A listing whose every `ucomm` is spaced — one row, or all rows — cannot say where its
    // names end; the side listing `ps -o pid=,ucomm=` (ucomm last) can. These pin the split for
    // exactly those shapes, through the production parser.

    const BROKER_ROW: &str =
        "184 omp daemon brok /home/u/.local/bin/omp __omp_worker_daemon_broker\n";
    const BROKER_UCOMM: &str = "184 omp daemon brok\n";
    const HELPER_ROW: &str = "4242 Claude Helper (R /Applications/Claude.app/Contents/Frameworks/Claude Helper (Renderer).app/Contents/MacOS/Claude Helper (Renderer) --type=renderer\n";
    const HELPER_UCOMM: &str = "4242 Claude Helper (R\n";

    fn exact(side: &str) -> std::collections::BTreeMap<Pid, String> {
        ok(super::parse_ucomm_list(side), "parsing the side listing")
    }

    fn split(listing: &str, side: &str) -> Vec<(u32, String, String)> {
        ok(
            super::parse_process_list_exact(listing, &exact(side), &tty()),
            "parsing with the side listing",
        )
        .into_iter()
        .map(|p| (p.pid.as_u32(), p.command, p.args))
        .collect()
    }

    #[test]
    fn a_lone_broker_row_splits_at_its_true_ucomm_end() {
        assert_eq!(
            split(BROKER_ROW, BROKER_UCOMM),
            vec![(
                184,
                "omp daemon brok".to_owned(),
                "/home/u/.local/bin/omp __omp_worker_daemon_broker".to_owned()
            )]
        );
    }

    #[test]
    fn a_lone_claude_helper_row_splits_at_its_true_ucomm_end() {
        let rows = split(HELPER_ROW, HELPER_UCOMM);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "Claude Helper (R");
        assert!(
            rows[0].2.starts_with("/Applications/Claude.app/"),
            "{:?}",
            rows[0].2
        );
    }

    #[test]
    fn an_all_spaced_listing_splits_every_row_at_its_true_ucomm_end() {
        let listing = format!("{BROKER_ROW}{HELPER_ROW}");
        let side = format!("{BROKER_UCOMM}{HELPER_UCOMM}");
        let rows = split(&listing, &side);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, "omp daemon brok");
        assert_eq!(
            rows[0].2,
            "/home/u/.local/bin/omp __omp_worker_daemon_broker"
        );
        assert_eq!(rows[1].1, "Claude Helper (R");
    }

    #[test]
    fn a_lone_tty_less_broker_row_splits_at_its_true_ucomm_end() {
        let processes = ok(
            super::parse_tty_less_process_list_exact(
                "?? 184 omp daemon brok /home/u/.local/bin/omp __omp_worker_daemon_broker\n",
                &exact(BROKER_UCOMM),
            ),
            "parsing the tty-less listing",
        );
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].command, "omp daemon brok");
        assert_eq!(
            processes[0].args,
            "/home/u/.local/bin/omp __omp_worker_daemon_broker"
        );
    }

    /// Differential: the side listing moves nothing for rows that already parsed the same
    /// way — the two committed fixtures (Claude Code, opencode and shells, macOS and Linux)
    /// parse identically with and without their own exact names.
    #[test]
    fn the_side_listing_moves_no_row_that_already_split_right() {
        for listing in [MACOS, LINUX] {
            let without = ok(parse_process_list(listing, &tty()), "inferred");
            let side = without
                .iter()
                .map(|p| format!("{} {}", p.pid.as_u32(), p.command))
                .collect::<Vec<_>>()
                .join("\n");
            let with = ok(
                super::parse_process_list_exact(listing, &exact(&side), &tty()),
                "exact",
            );
            assert_eq!(with, without);
        }
    }

    /// A pid reused between the two calls names a process whose ucomm no longer prefixes
    /// the row: that row falls back to the inferred split, never a forced wrong one.
    #[test]
    fn a_side_name_that_does_not_prefix_the_row_is_ignored() {
        assert_eq!(
            split("11680 zsh -zsh\n", "11680 claude\n"),
            vec![(11680, "zsh".to_owned(), "-zsh".to_owned())]
        );
    }

    #[test]
    fn a_drifted_side_listing_is_refused_not_half_believed() {
        assert!(matches!(
            super::parse_ucomm_list("  PID UCOMM\n184 omp daemon brok\n"),
            Err(ProcessInspectError::UnparseableListing { .. })
        ));
    }

    /// No panic on input: an inferred width that lands inside a multi-byte character snaps
    /// back to the previous character boundary.
    #[test]
    fn a_width_landing_inside_a_character_does_not_panic() {
        let rows = split("1 a \u{e9}b\n2 ab d\n", "");
        assert_eq!(rows[0], (1, "a".to_owned(), "\u{e9}b".to_owned()));
    }

    // ---- R-G23 on Linux: the exact `ucomm` from `<proc_root>/<pid>/comm`, no second `ps` ----
    //
    // Every proc root below is the test's own temp tree.

    fn proc_root(entries: &[(u32, &str)]) -> tempfile::TempDir {
        let root = match tempfile::TempDir::new() {
            Ok(root) => root,
            Err(error) => panic!("temp dir: {error}"),
        };
        for (pid, comm) in entries {
            let dir = root.path().join(pid.to_string());
            if let Err(error) =
                std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("comm"), comm))
            {
                panic!("comm fixture: {error}");
            }
        }
        root
    }

    #[test]
    fn procfs_names_are_exact_and_a_vanished_pid_is_absent() {
        let root = proc_root(&[
            (184, "omp daemon brok\n"),
            (4242, "Claude Helper (R\n"),
            (7, "\n"),
        ]);
        let names = super::proc_comm_names(
            root.path(),
            &[
                agentlemancer_core::ports::Pid::new(184),
                agentlemancer_core::ports::Pid::new(4242),
                agentlemancer_core::ports::Pid::new(7),
                agentlemancer_core::ports::Pid::new(99),
            ],
        );
        assert_eq!(
            names,
            std::collections::BTreeMap::from([
                (
                    agentlemancer_core::ports::Pid::new(184),
                    "omp daemon brok".to_owned()
                ),
                (
                    agentlemancer_core::ports::Pid::new(4242),
                    "Claude Helper (R".to_owned()
                ),
            ])
        );
    }

    /// A lone spaced row — the shape the inferred width cannot split — splits at its true end
    /// with the procfs names, through the production parser.
    #[test]
    fn a_lone_broker_row_splits_exactly_with_procfs_names() {
        let listing = "  184 omp daemon brok /home/u/.local/bin/omp __omp_worker_daemon_broker\n";
        let root = proc_root(&[(184, "omp daemon brok\n")]);
        let names = super::proc_comm_names(root.path(), &super::listed_pids(listing, false));
        let processes = match super::parse_process_list_exact(
            listing,
            &names,
            &agentlemancer_core::ports::TtyName::new("pts/3".to_owned()),
        ) {
            Ok(processes) => processes,
            Err(error) => panic!("parse: {error:?}"),
        };
        assert_eq!(processes[0].command, "omp daemon brok");
        assert_eq!(
            processes[0].args,
            "/home/u/.local/bin/omp __omp_worker_daemon_broker"
        );
    }

    /// The whole-table shape asks only for its tty-less rows' pids — the only rows its parser
    /// keeps — and never for a drifted row's.
    #[test]
    fn listed_pids_are_the_pid_column_of_the_rows_the_parser_keeps() {
        let all =
            "? 1 init /sbin/init\npts/3 22 zsh -zsh\n?? 184 omp daemon brok omp x\nPID oops\n";
        assert_eq!(
            super::listed_pids(all, true),
            vec![
                agentlemancer_core::ports::Pid::new(1),
                agentlemancer_core::ports::Pid::new(184)
            ]
        );
        let per_tty = "  22 zsh -zsh\n 4242 Claude Helper (R x\n";
        assert_eq!(
            super::listed_pids(per_tty, false),
            vec![
                agentlemancer_core::ports::Pid::new(22),
                agentlemancer_core::ports::Pid::new(4242)
            ]
        );
    }
}
