//! The hook reporter: `agentlemancer hook <harness> --events-root <dir>`.
//!
//! **The fire-and-forget one-way door** (ADR-0002, prime directive's first clause). This code
//! runs *inside the user's agent session*, invoked by a hook agentlemancer installed into their own
//! config — a config that keeps firing across every agentlemancer upgrade, and fires when agentlemancer
//! is not running at all. Its entire contract:
//!
//! > Read one payload from stdin, append one line to the event log, and **exit 0 — fast,
//! > always, whatever happens**.
//!
//! "Whatever happens" is meant literally, and [`run`] is written so that it is provably true:
//! malformed JSON, a payload that is not JSON, an empty stdin, a missing or unwritable events
//! root, a path that cannot be created, a `$WEZTERM_PANE` holding nonsense, and even a panic
//! anywhere inside the work all end the same way — a diagnostic on stderr, and exit 0. The
//! caller (`crate::main`) never inspects a return value it could turn into a non-zero code:
//! [`run`] returns nothing at all, so there is nothing to get wrong.
//!
//! The cost of that silence is stated rather than hidden: a failed append leaves an honest
//! *absence* in the event log, which derives `Unknown` on the Card — never a blocked agent, and
//! never a fabricated state (ADR-0002).
//!
//! # What arrives on stdin
//!
//! Two shapes, one per harness, both *documented assumptions* re-verified rather than
//! remembered (Working Practices):
//!
//! | Program | Shape | Source |
//! |---|---|---|
//! | Claude Code | `{"session_id": …, "cwd": …, "hook_event_name": …}` | Claude Code writes its hook payload as JSON on the command's stdin (`agentlemancer_agents::hook`, "What the reporter is handed") |
//! | opencode | `{"type": …, "session": …, "directory": …, "pane": …}` | agentlemancer's *own* plugin writes it — the four-field contract in `agentlemancer_agents::opencode` |
//!
//! Claude Code's field names are also accepted in their camel-case spelling
//! (`sessionId`, `hookEventName`). That is not a guess at a second format: it is the same field
//! under a spelling that has appeared in Claude Code's own files, and accepting both cannot
//! misattribute anything — either key means the same thing, and neither can turn one harness's
//! event into another's.
//!
//! # What is deliberately *not* read
//!
//! Nothing beyond the fields above, and a few narrowly scoped additions. A hook payload can
//! prompt text and tool arguments, and the event files are append-only, long-lived, and a
//! one-way door: whatever is written there is written forever, into a file the user did not
//! choose the shape of. The reporter forwards identity, folder, kind, and pane — and drops the
//! rest without looking at it.
//!
//! Arc 14 adds two more narrowly scoped details, each read only on one named kind (Q12): the
//! `aborted` flag on opencode's **`session.error`** and on omp's **`agent_end`** — taken only
//! as the literal JSON `true`, because an abort is a claim that must be proved, not guessed
//! from some other value — and the attach-time `level` on opencode's
//! **`agentlemancer.session.attached`**, forwarded verbatim for the fold's exact three-way reading
//! (`agentlemancer_core::events_fold::HookEventKind::transition_with_detail`). No other kind may
//! carry either detail, whatever else a payload offers.
//!
//! Arc 21 slice 2 adds three more, for Claude Code's tool events only (ADR-0049's exact-wire
//! addendum): `tool_use_id` (on `PreToolUse`, `PostToolUse` and `PostToolUseFailure`), `duration_ms`
//! (on the two `Post*` kinds; a JSON non-negative integer) and `agent_id` (on those and on
//! `SubagentStart`/`SubagentStop`). Identities are carried whole, never truncated; an absent key or a
//! JSON `null` is absence; any other type refuses the whole payload (nothing appended, exit 0).
//! They are read for timing only: a hook's own duration refines a tool's stamped interval.
//!
//! The second addition is the `tool` on a Claude Code **`PreToolUse`/`PostToolUse`** payload, and
//! only on those two kinds: the tool's **name** ([`tool_for`]), which is a short identifier the
//! fold compares exactly, and never `tool_input` or `tool_response`, which are the agent's actual
//! work — file contents, commands, prompt text (ADR-0006).
//!
//! The first addition is the `note` on a Claude Code **`Notification`** payload, and only on that
//! kind. Claude Code fires `Notification` both when it needs a permission decision and when it
//! nags an inattentive user after about a minute of idleness, and the payload's
//! `notification_type` (`permission_prompt`, `idle_prompt`, …) is the only thing that tells
//! them apart — without it the fold reads every idle nag as an attention claim and the Card
//! says `Waiting` for half an hour while nothing is waiting. The structured type is preferred
//! precisely because it is *not* prose: it is a short closed-set value, while the `message`
//! beside it is a sentence that can name a tool the agent asked about. The message is written
//! only when the payload carried no type at all, and the event log caps what lands on disk
//! ([`HookEventV1::MAX_NOTE_CHARS`]).
//!
//! # `kind` travels verbatim
//!
//! The event kind is passed through as the harness spelled it, never mapped to a state here.
//! Recognizing a spelling is `core::events_fold`'s job and concluding a state is `reconcile`'s;
//! a reporter that decided would be a second, older opinion about state living in users' config
//! files forever.
//!
//! # The `pane` field is a claim, and this is where it is made honest
//!
//! **Provenance (ADR-0002 addendum, 2026-08-09): `pane` is `$WEZTERM_PANE` read out of the
//! reporting process's own environment — it is never an observation of where the agent runs.**
//! `WezTerm` exports the variable into the pane's process, and every descendant inherits it
//! unchanged, forever, whether or not it has anything to do with that pane. A Claude Code Session
//! that runs *detached* — `bg-pty-host`, a background or scripted run started from another
//! agent's pane, anything with no controlling terminal — therefore reports a pane it never
//! occupied, on a machine where the variable happened to be in scope when it was launched. This
//! is not hypothetical: five Claude Code Sessions were observed claiming one pane on this
//! machine, the freshest claimant being a detached run with no tty at all. `reconcile`'s Rule L2
//! believes the freshest claimant of a pane, so a claim like that costs the pane's *real*
//! occupant its liveness — a Card reading `Dead` with its agent visibly on screen.
//!
//! The guard, therefore: **the pane travels only when this process has a controlling terminal**
//! ([`controlling_terminal`]). A detached daemon has none, so its inherited `$WEZTERM_PANE` never
//! becomes a claim; an agent running in a pane has one, so nothing about the ordinary case
//! changes. The check is one non-blocking `open` of `/dev/tty` that reads nothing and is dropped
//! immediately — see [`controlling_terminal`] for why it cannot block, cannot panic, and cannot
//! move the exit code, and why an *inconclusive* check falls back to reporting the pane (that
//! being the known status quo, where a crashed or hung hook never is).
//!
//! **Corrected 2026-08-10 (ADR-0002 addendum, "the controlling-terminal guard inspected the
//! wrong process"): the guard applies to [`pane_from_env`] alone, never to the payload's own
//! `pane` field.** `pane_from_env` is `$WEZTERM_PANE` read out of *this* reporting process's own
//! environment — the only reading a Claude Code hook ever has, and the one the five-Sessions-
//! one-pane incident above is about. The opencode payload's `pane` field is a different thing
//! entirely: it is `process.env.WEZTERM_PANE` read **inside opencode itself**, by agentlemancer's own
//! generated plugin, at the moment its event fires — the claimant's own observation, forwarded by
//! hand. The reporter that carries it here is a courier that never had that reading; guarding the
//! courier's environment and then applying the answer to a field the courier never touched is the
//! shape of lie the prime directive's second clause names, and shipped for three waves (every
//! opencode event this suite ever wrote after wave 17 carried `"pane":null`, because agentlemancer's
//! own plugin spawns the reporter detached — Node's `{ detached: true }`, which is `setsid(2)` —
//! so `controlling_terminal` answered `Absent` on every single one). [`claimed_pane`] guards only
//! [`pane_from_env`]'s answer; the payload's own [`Payload::pane`] is trusted unconditionally, and
//! used as the fallback when the guarded environment reading yields nothing.
//!
//! The wire format does not move: `pane` has been optional since v1, and an omitted pane is a
//! valid v1 event that every agentlemancer already reads as an honest absence.
//!
//! **The limitation this cannot catch, stated rather than hidden.** A Session hosted *inside* an
//! attached process — a sub-session, an agent spawned by the agent occupying the pane — inherits
//! both the environment variable and the controlling terminal, so its claim on that pane passes
//! this guard and is still not an observation. Nothing available to a hook can tell that case
//! apart from the pane's own agent reporting: both are processes in the same session, on the same
//! tty, holding the same variable. `core::reconcile`'s Rule L2 documents what that residual
//! costs. The payload's own field carries a parallel, narrower trust assumption: it is only as
//! honest as the harness that fills it, and today exactly one harness does
//! (`agentlemancer_agents::opencode`'s generated plugin) — a hand-written hook or a future harness's
//! payload could put anything there, the same standing assumption every other field on the wire
//! already carries.
//!
//! # The `pid`, and why `at` is sampled first (ADR-0039)
//!
//! omp's extension spawns one detached reporter per event, and the reporters race on their
//! appends, so line order is not always omp's order. The reporter's own pid is the one value the
//! race cannot touch: the parent allocates it at fork, before this process runs, and Linux
//! allocates pids system-wide in fork order. Every record therefore carries `pid` — for every
//! Harness, though only omp's and opencode's are ever ordered by it — **when the reporter proves it started
//! promptly**, before it reads its payload ([`acquire_stamp`]):
//!
//! 1. it samples `at`, the wall clock;
//! 2. it reads the boot clock, `/proc/uptime`'s first field;
//! 3. it reads its own start stamp, `/proc/self/stat` field 22 (`starttime`, in `USER_HZ` = 100
//!    ticks since boot), parsed after the last `)` so a hostile `comm` cannot shift the fields.
//!
//! Both kernel values are on the boot clock, and step 2 comes after step 1, so their difference
//! bounds the real time from the start to `at`. Both are truncated to 10 ms, so the bound is the
//! conservative `uptime centiseconds + 1 − starttime`; only when both reads parse and it is 0 to
//! 100 ticks does the record get `pid`, and its `at` then lies within 1 s after the start stamp.
//! Another OS, an unreadable `/proc`, a slower start: no `pid`, exactly today's record. None of
//! it can fail the reporter.

use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{HarnessKind, InertText, PaneId, SessionId, Timestamp};
use agentlemancer_event_log::{EventLog, HookEventV1};
use agentlemancer_system::wezterm::WEZTERM_PANE_VAR;
use serde_json::Value;

/// The longest Session id this reporter will append to the event log, for *any* harness's
/// payload — defense in depth, one level below `agentlemancer_agents::opencode::MAX_SESSION_CHARS`,
/// the same number the generated opencode TUI plugin already enforces before this process is
/// even spawned (`ADR-0011`). An identity is never truncated: a shortened id is a *different*
/// id, so an over-long one is dropped by [`parse_payload`] refusing the whole payload, exactly
/// as a missing session id already is.
const MAX_SESSION_CHARS: usize = agentlemancer_agents::opencode::MAX_SESSION_CHARS;

/// The device every Unix process reaches its **own** controlling terminal through, if it has one.
///
/// Not a tty name and never compared to one: opening it asks the kernel a question about *this*
/// process, and the answer is the whole of what the guard needs.
const CONTROLLING_TERMINAL_DEVICE: &str = "/dev/tty";

/// `ENXIO`, the one errno from that open that is an **answer** rather than a failure to look:
/// "this process has no controlling terminal".
///
/// 6 on every Unix agentlemancer supports — it is one of the original errno numbers, identical in
/// macOS's `sys/errno.h` and Linux's `asm-generic/errno-base.h`, and verified live on this
/// machine (`open("/dev/tty")` from a process with no controlling terminal: `errno=6, Device not
/// configured`). Compared numerically rather than by message, for the same reason
/// `agentlemancer_system::ps` asks the filesystem instead of matching on `ps`'s wording: the number is
/// the contract, the prose is not. Every *other* errno is treated as inconclusive, not as an
/// absence — see [`controlling_terminal`].
const NO_CONTROLLING_TERMINAL_ERRNO: i32 = 6;

/// Claude Code's own spelling of the one hook whose payload carries a detail worth keeping.
///
/// Compared against the payload's `hook_event_name` verbatim: the reporter recognizes the
/// *spelling* only to decide what to forward, and still passes the kind through untouched.
const CLAUDE_NOTIFICATION_KIND: &str = "Notification";

/// Claude Code's own spellings of the two hooks whose payload names a tool (ADR-0006).
///
/// The **name** of the tool is forwarded and nothing else — never `tool_input`, never
/// `tool_response`, which carry file contents, commands, and prompt text into a file that is
/// append-only and long-lived. Recognizing the spelling here decides *what to forward*; deciding
/// what a tool name means is `core::events_fold`'s, in the process that can be fixed without
/// touching anybody's settings file.
const CLAUDE_TOOL_KINDS: [&str; 2] = ["PreToolUse", "PostToolUse"];

/// The most stdin the reporter will read before giving up on the payload.
///
/// Defense in depth, not a real limit: the payloads this reads are a handful of short fields and
/// never approach a kilobyte. It exists because the reporter's stdin is a pipe held by *another
/// harness*, and a producer that malfunctions — or a hook wired by hand to something that streams
/// — must not be able to make a process inside the user's agent session grow without bound. The
/// cap is generous enough that no honest payload can reach it.
const MAX_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// Where Linux publishes the boot clock: seconds since boot, two decimals, first field.
#[cfg(target_os = "linux")]
const PROC_UPTIME: &str = "/proc/uptime";

/// Where Linux publishes this process's own status line, whose field 22 is its start stamp.
#[cfg(target_os = "linux")]
const PROC_SELF_STAT: &str = "/proc/self/stat";

/// The longest delay from the start stamp to `at` that still earns a record its `pid`, in
/// `USER_HZ` ticks (10 ms each; `USER_HZ` is 100 for every `/proc` interface): one second
/// (ADR-0039 decision 2).
#[cfg(any(target_os = "linux", test))]
const MAX_START_DELAY_TICKS: i128 = 100;

/// What one record is stamped with when the reporter starts: the wall clock, and the pid when
/// the start was proved prompt (module docs, "The `pid`").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    /// The wall clock, sampled first — before the boot clock, and before the payload is read.
    at: Timestamp,
    /// This process's id, or `None` when the start could not be proved prompt.
    pid: Option<u32>,
}

/// Samples `at` from `now`, **then** reads the boot clock and this process's start stamp
/// through `read_proc`, and stamps the pid only when the start was prompt.
///
/// One function over two injected callbacks so its order is testable behaviourally: production
/// passes [`crate::clock::now`] and `std::fs::read_to_string`. The order is the proof — sampling
/// the boot clock after `at` is what makes the delay bound the real time from the start to `at`.
/// Cannot fail: every unreadable or unparseable value is an absent `pid`. On every OS but Linux
/// nothing is read and no record carries a `pid`.
fn acquire_stamp(
    now: impl FnOnce() -> Timestamp,
    read_proc: impl FnMut(&Path) -> io::Result<String>,
) -> Stamp {
    let at = now();
    Stamp {
        at,
        pid: prompt_start_pid(read_proc),
    }
}

/// This process's id when its start stamp lies at most [`MAX_START_DELAY_TICKS`] before the
/// boot clock read now; read in that order, uptime first.
#[cfg(target_os = "linux")]
fn prompt_start_pid(mut read_proc: impl FnMut(&Path) -> io::Result<String>) -> Option<u32> {
    let uptime = read_proc(Path::new(PROC_UPTIME)).ok()?;
    let stat = read_proc(Path::new(PROC_SELF_STAT)).ok()?;
    started_promptly(&uptime, &stat).then(std::process::id)
}

/// No `/proc` to prove a prompt start from: never a `pid` (ADR-0039, "macOS").
#[cfg(not(target_os = "linux"))]
fn prompt_start_pid(read_proc: impl FnMut(&Path) -> io::Result<String>) -> Option<u32> {
    drop(read_proc);
    None
}

/// Whether `stat`'s start stamp lies 0 to [`MAX_START_DELAY_TICKS`] ticks before the boot
/// clock `uptime` names, by the conservative bound: both are truncated to 10 ms, so the
/// uptime's centiseconds **plus one**, minus the start ticks. `false` for anything unparseable.
#[cfg(any(target_os = "linux", test))]
fn started_promptly(uptime: &str, stat: &str) -> bool {
    let (Some(boot_centis), Some(start_ticks)) =
        (uptime_centiseconds(uptime), start_time_ticks(stat))
    else {
        return false;
    };
    let delay = i128::from(boot_centis) + 1 - i128::from(start_ticks);
    (0..=MAX_START_DELAY_TICKS).contains(&delay)
}

/// `/proc/uptime`'s first field in centiseconds: digits, a dot, exactly two digits — the
/// kernel's `%lu.%02lu` — and nothing else.
#[cfg(any(target_os = "linux", test))]
fn uptime_centiseconds(uptime: &str) -> Option<u64> {
    let field = uptime.split_ascii_whitespace().next()?;
    let (seconds, centis) = field.split_once('.')?;
    if seconds.is_empty() || centis.len() != 2 || !all_digits(seconds) || !all_digits(centis) {
        return None;
    }
    seconds
        .parse::<u64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(centis.parse().ok()?)
}

/// `/proc/self/stat` field 22, `starttime`, in ticks since boot.
///
/// Parsed after the **last** `)`: field 2 is the command name in parentheses, and a name may
/// itself hold `)`, spaces, or digits, so counting fields from the line's start would let a
/// hostile `comm` choose the value. After it, field 3 (the state) is the first, so field 22 is
/// the twentieth.
#[cfg(any(target_os = "linux", test))]
fn start_time_ticks(stat: &str) -> Option<u64> {
    let (_comm, fields) = stat.rsplit_once(')')?;
    let field = fields.split_ascii_whitespace().nth(19)?;
    if !all_digits(field) {
        return None;
    }
    field.parse().ok()
}

/// A non-empty run of ASCII digits — what `u64::from_str` alone would loosen with a `+`.
#[cfg(any(target_os = "linux", test))]
fn all_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Runs the reporter to completion. **Cannot fail** — there is no error to return.
///
/// Every failure inside becomes a line on stderr and nothing more: no non-zero exit, no
/// blocking, no retry, no write anywhere but the event log. A panic in any of the work is
/// caught here too, because the exit code is the contract and a panic would move it.
///
/// `events_root` is `None` for an older installation's command line that carries no
/// `--events-root`; the fallback is *this* agentlemancer's own default data dir, never a guess at
/// where the installing agentlemancer's was (`agentlemancer_agents::hook`, "Why the events root travels
/// in the command line").
pub fn run(harness: HarnessKind, events_root: Option<PathBuf>) {
    // The outermost guarantee: whatever happens below — including a panic — the process still
    // leaves with the exit code the hosting agent expects.
    let outcome = std::panic::catch_unwind(|| {
        report_with(
            harness,
            Sources {
                now: crate::clock::now,
                read_proc: |path: &Path| std::fs::read_to_string(path),
                events_root: || match events_root {
                    Some(root) => Ok(root),
                    None => match crate::paths::data_dir() {
                        Ok(dir) => Ok(crate::paths::events_root_in(&dir)),
                        Err(error) => {
                            let error = InertText::from_untrusted(&error.to_string());
                            Err(format!("no event-log root: {}", error.as_str()))
                        }
                    },
                },
                read_payload: read_stdin,
                surroundings: || (pane_from_env(), controlling_terminal()),
            },
        )
    });

    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => complain(&reason),
        Err(panic) => {
            let message = InertText::from_untrusted(&panic_message(panic.as_ref()));
            complain(&format!(
                "panicked while reporting a {} hook: {}",
                harness.wire_name(),
                message.as_str()
            ));
        }
    }
}

/// Everything [`report_with`] reads from outside the process, in one place so the order it
/// reads them in is the function's own and testable: production passes the clock, `/proc`,
/// the data dir, stdin and the environment; a test passes fakes.
struct Sources<Now, ReadProc, Root, ReadPayload, Surroundings> {
    /// The wall clock — sampled first.
    now: Now,
    /// Reads one `/proc` file — the boot clock, then this process's start stamp.
    read_proc: ReadProc,
    /// Where the event log lives.
    events_root: Root,
    /// The payload — read only after the stamp.
    read_payload: ReadPayload,
    /// The pane `$WEZTERM_PANE` names and what this process knows of its terminal.
    surroundings: Surroundings,
}

/// The whole reporter, in its order: stamp first ([`acquire_stamp`]: `at`, then the boot clock,
/// then the start stamp), then the events root, then the payload, then the environment, then the
/// one append ([`report`]). The stamp comes before the payload because the pid's proof bounds
/// the time from the process's start to `at` — a payload read first would delay `at` by however
/// long the producer took to close its pipe (ADR-0039, module docs "The `pid`").
///
/// # Errors
///
/// As [`report`], plus an unresolvable events root or an unreadable payload.
fn report_with<Now, ReadProc, Root, ReadPayload, Surroundings>(
    harness: HarnessKind,
    sources: Sources<Now, ReadProc, Root, ReadPayload, Surroundings>,
) -> Result<(), String>
where
    Now: FnOnce() -> Timestamp,
    ReadProc: FnMut(&Path) -> io::Result<String>,
    Root: FnOnce() -> Result<PathBuf, String>,
    ReadPayload: FnOnce() -> Result<Vec<u8>, String>,
    Surroundings: FnOnce() -> (Option<PaneId>, ControllingTerminal),
{
    let stamp = acquire_stamp(sources.now, sources.read_proc);
    let root = (sources.events_root)()?;
    let payload = (sources.read_payload)()?;
    let (pane, terminal) = (sources.surroundings)();
    report(harness, &root, &payload, pane, terminal, stamp)
}

/// Parses one payload and appends one event line.
///
/// Split out of [`run`] so the whole path is testable against a temp root: the caller supplies
/// the payload bytes, the pane the environment held, what this process could learn about its own
/// controlling terminal, and the stamp; this does the parse and the single append. `terminal` is
/// a parameter rather than a call so a test can state the answer instead of depending on how the
/// test harness was launched.
///
/// # Errors
///
/// A human-readable reason, for stderr only. Every one of them means the same thing to the
/// hosting agent: nothing. The event is simply absent, which derives `Unknown`.
fn report(
    harness: HarnessKind,
    events_root: &Path,
    payload: &[u8],
    pane: Option<PaneId>,
    terminal: ControllingTerminal,
    stamp: Stamp,
) -> Result<(), String> {
    let parsed = parse_payload(harness, payload)?;
    let log = EventLog::open(events_root.to_path_buf()).map_err(|error| {
        let error = InertText::from_untrusted(&error.to_string());
        format!("event log unavailable: {}", error.as_str())
    })?;
    let event = HookEventV1 {
        v: HookEventV1::VERSION,
        program: harness.wire_name().to_owned(),
        session: parsed.session,
        kind: parsed.kind,
        cwd: parsed.cwd,
        // The environment wins over the payload when both are honest — but the guard measures
        // only the environment's own claim: the payload's field is the claimant's own reading,
        // forwarded by a courier (this reporter) that never had it, so it is trusted whenever the
        // guarded environment reading yields nothing (module docs, "Corrected 2026-08-10").
        pane: claimed_pane(terminal, pane).or(parsed.pane),
        at: stamp.at,
        note: parsed.note,
        tool: parsed.tool,
        aborted: parsed.aborted,
        level: parsed.level,
        pid: stamp.pid,
        tool_use_id: parsed.tool_use_id,
        duration_ms: parsed.duration_ms,
        agent_id: parsed.agent_id,
    };
    log.append(&event).map_err(|error| {
        let error = InertText::from_untrusted(&error.to_string());
        format!("event not appended: {}", error.as_str())
    })
}

/// What this process could learn about its own controlling terminal — an answer, an answer the
/// other way, or an honest "could not tell".
///
/// Three values rather than a `bool` because the third case is not the second: a check that
/// *failed* says nothing about whether a terminal is there, and the two must not be collapsed
/// into one silent verdict (no silent failures).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControllingTerminal {
    /// This process has one — it is running inside a terminal session, so an inherited
    /// `$WEZTERM_PANE` is at least *plausibly* about a pane it occupies.
    Present,
    /// This process has none — it is detached, and any `$WEZTERM_PANE` it holds was inherited
    /// from whoever launched it and describes somebody else's pane.
    Absent,
    /// The check itself could not be made. Neither claim is available.
    Unknown,
}

/// The pane this event may honestly carry: the one the environment named, unless this process is
/// detached.
///
/// The whole of the guard, as a pure function so its three cases are stated once and tested
/// directly:
///
/// - [`ControllingTerminal::Present`] — report the pane, exactly as the reporter always has.
/// - [`ControllingTerminal::Absent`] — report **no** pane. The process is detached; its
///   `$WEZTERM_PANE` is an inheritance, not an observation, and an omitted pane is a valid v1
///   event that reads as the honest absence it is.
/// - [`ControllingTerminal::Unknown`] — report the pane. Falling back to today's behavior is the
///   deliberate direction: a possibly-wrong pane is the known status quo (and one `reconcile`
///   already weighs), while a hook that made a fuss about not being able to look would be the
///   harm this module exists to avoid.
const fn claimed_pane(
    terminal: ControllingTerminal,
    from_environment: Option<PaneId>,
) -> Option<PaneId> {
    match terminal {
        ControllingTerminal::Present | ControllingTerminal::Unknown => from_environment,
        ControllingTerminal::Absent => None,
    }
}

/// Asks the kernel whether this process has a controlling terminal, by opening `/dev/tty`.
///
/// **Why this cannot move the exit code.** It performs exactly one `open(2)` on a device node and
/// drops the handle without reading a byte:
///
/// - *It cannot panic.* The only fallible step returns [`io::Result`], and every arm of the match
///   below is a value — no `unwrap`, no indexing, no allocation that could abort.
/// - *It cannot block.* The open carries `O_NONBLOCK`, so even a terminal device that would
///   otherwise wait for carrier returns immediately; and the two cases that actually occur do not
///   wait at all — a process with a controlling terminal opens the pty it is already attached to,
///   and a process without one is refused with `ENXIO` by the kernel before any device is
///   touched.
/// - *It cannot disturb the observed.* `/dev/tty` is opened read-only, nothing is read from it,
///   and the handle is closed at the end of this expression. Opening a terminal does not steal
///   input, does not change the foreground process group, and does not acquire a controlling
///   terminal (that only ever happens to a session leader opening a terminal *by device name*
///   without `O_NOCTTY` — never through `/dev/tty`, which by definition names one this process
///   already has).
/// - *It cannot lie.* Only `ENXIO` — the kernel's own "no controlling terminal"
///   ([`NO_CONTROLLING_TERMINAL_ERRNO`]) — is read as an absence. Every other failure (a
///   `/dev/tty` that does not exist in a stripped container, a descriptor limit, a refusal) is
///   [`ControllingTerminal::Unknown`], which changes nothing about what is reported.
///
/// Non-Unix targets have no such device and no such concept, so the check is not made there and
/// the answer is `Unknown` — the same status-quo fallback as a failed check.
#[cfg(unix)]
fn controlling_terminal() -> ControllingTerminal {
    use std::os::unix::fs::OpenOptionsExt as _;

    // `O_NONBLOCK` as each platform's own `fcntl.h` spells it. A numeric flag rather than a
    // dependency (Boring Tech First — the reporter takes none), and per-platform rather than
    // guessed: the values differ, and a *wrong* one would not be a harmless no-op but some other
    // flag entirely. A platform whose spelling is not known here therefore asks for **no extra
    // flag at all** rather than a value borrowed from a different kernel — see the blocking
    // analysis above for why a plain open is still safe in the shapes that occur.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const NONBLOCKING_OPEN: i32 = 0o4000;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))]
    const NONBLOCKING_OPEN: i32 = 0x0004;
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    )))]
    const NONBLOCKING_OPEN: i32 = 0;

    match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCKING_OPEN)
        .open(CONTROLLING_TERMINAL_DEVICE)
    {
        Ok(_) => ControllingTerminal::Present,
        Err(error) if error.raw_os_error() == Some(NO_CONTROLLING_TERMINAL_ERRNO) => {
            ControllingTerminal::Absent
        }
        Err(_) => ControllingTerminal::Unknown,
    }
}

/// The same question on a platform that has no `/dev/tty`: unanswerable, and answered as such.
#[cfg(not(unix))]
const fn controlling_terminal() -> ControllingTerminal {
    ControllingTerminal::Unknown
}

/// The fields the reporter forwards, and nothing else.
struct Payload {
    /// The Session the event belongs to, as its harness minted it.
    session: SessionId,
    /// The hook's own spelling of what fired, passed through untouched.
    kind: String,
    /// The Session's folder. Empty when the payload carried none — an honest absence that
    /// still lets the event count as liveness, never a folder guessed from somewhere else.
    cwd: PathBuf,
    /// The pane the payload itself named — read inside the *claimant's own* process (today, only
    /// agentlemancer's own opencode plugin, running in-process with the Session it reports for) and
    /// forwarded by hand. Trusted unconditionally: [`claimed_pane`]'s guard measures only this
    /// reporter's own environment ([`pane_from_env`]), never this field, because the reporter is
    /// a courier that never had the claimant's own reading. Used as the fallback when the guarded
    /// environment reading yields nothing (module docs, "Corrected 2026-08-10").
    pane: Option<PaneId>,
    /// What sort of event of this kind it was, for the one kind that has two meanings — see
    /// the module's "What is deliberately *not* read". `None` for every other kind and every
    /// other harness, and for a `Notification` whose payload carried neither field.
    note: Option<String>,
    /// The *name* of the tool a `PreToolUse`/`PostToolUse` payload named, and nothing else about
    /// it — see [`CLAUDE_TOOL_KINDS`]. `None` for every other kind and every other harness.
    tool: Option<String>,
    /// The proved abort of the two kinds that carry one — opencode's `session.error` and
    /// omp's `agent_end` — `Some(true)` only when the payload carried the literal JSON
    /// `true`, and `None` for every other value, every other kind, and every other harness.
    aborted: Option<bool>,
    /// The attach-time level an opencode `agentlemancer.session.attached` payload named, verbatim
    /// — `None` for every other kind and harness, and for a payload that carried none. The
    /// exact three-way reading is the fold's, not this reporter's.
    level: Option<String>,
    /// Claude Code's `tool_use_id` of a `PreToolUse`/`PostToolUse`/`PostToolUseFailure` payload,
    /// whole (an identity is never truncated); `None` for every other kind and harness.
    tool_use_id: Option<String>,
    /// Claude Code's `duration_ms` of a `PostToolUse`/`PostToolUseFailure` payload: a JSON
    /// non-negative integer, as received. `None` for every other kind and harness.
    duration_ms: Option<u64>,
    /// Claude Code's `agent_id` of the three tool kinds and `SubagentStart`/`SubagentStop`.
    agent_id: Option<String>,
}

/// The three Claude Code kinds whose payload carries a `tool_use_id`.
const CLAUDE_TOOL_ID_KINDS: [&str; 3] = ["PreToolUse", "PostToolUse", "PostToolUseFailure"];

/// The two Claude Code kinds whose payload carries a `duration_ms`.
const CLAUDE_DURATION_KINDS: [&str; 2] = ["PostToolUse", "PostToolUseFailure"];

/// `tool_use_id`, `duration_ms` and `agent_id`, as the payload carried them.
type T4Fields = (Option<String>, Option<u64>, Option<String>);

/// The three tool-event fields of the exact-wire addendum (ADR-0049, Arc 21 slice 2): read for
/// Claude Code only, key by key. Absent or JSON `null` is `None`; a string is an identity; a JSON
/// non-negative integer is a duration.
///
/// # Errors
///
/// `<key>: expected …, found …` for any other type (a string duration, a fraction, a negative, an
/// exponent, a number past `u64`, a non-string identity): the whole payload is refused — nothing is
/// appended, nothing truncated or zeroed.
fn t4_fields_for(
    harness: HarnessKind,
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Result<T4Fields, String> {
    fn identity(
        object: &serde_json::Map<String, Value>,
        key: &str,
    ) -> Result<Option<String>, String> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(other) => Err(format!(
                "{key}: expected a string, found {}",
                kind_of(other)
            )),
        }
    }
    match harness {
        HarnessKind::ClaudeCode => {}
        HarnessKind::Opencode | HarnessKind::Omp => return Ok((None, None, None)),
    }
    let tool_use_id = if CLAUDE_TOOL_ID_KINDS.contains(&kind) {
        identity(object, "tool_use_id")?
    } else {
        None
    };
    let agent_id = if CLAUDE_TOOL_ID_KINDS.contains(&kind)
        || matches!(kind, "SubagentStart" | "SubagentStop")
    {
        identity(object, "agent_id")?
    } else {
        None
    };
    let duration_ms = if CLAUDE_DURATION_KINDS.contains(&kind) {
        match object.get("duration_ms") {
            None | Some(Value::Null) => None,
            Some(Value::Number(number)) => Some(number.as_u64().ok_or_else(|| {
                format!("duration_ms: expected a non-negative integer, found {number}")
            })?),
            Some(other) => {
                return Err(format!(
                    "duration_ms: expected a non-negative integer, found {}",
                    kind_of(other)
                ));
            }
        }
    } else {
        None
    };
    Ok((tool_use_id, duration_ms, agent_id))
}

/// Reads one harness's payload into the four fields worth keeping.
///
/// # Errors
///
/// A reason naming what was expected and what was found, when the bytes are not JSON, not an
/// object, or carry no usable Session id or event kind. Those two are the only fields without
/// which an event cannot be filed at all: a line with no Session belongs to no Card, and a line
/// with no kind says nothing that could be passed through verbatim.
fn parse_payload(harness: HarnessKind, payload: &[u8]) -> Result<Payload, String> {
    let text = std::str::from_utf8(payload)
        .map_err(|error| format!("payload is not UTF-8: expected a JSON object, {error}"))?;
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("payload is not JSON: expected an object, {error}"))?;
    let Some(object) = value.as_object() else {
        return Err(format!(
            "payload is not a JSON object: expected an object, found {}",
            kind_of(&value)
        ));
    };

    // Exhaustive: a new Harness must have its payload shape decided here, not defaulted.
    let (session_keys, kind_keys, cwd_keys): (&[&str], &[&str], &[&str]) = match harness {
        HarnessKind::ClaudeCode => (
            &["session_id", "sessionId"],
            &["hook_event_name", "hookEventName"],
            &["cwd"],
        ),
        HarnessKind::Opencode | HarnessKind::Omp => (&["session"], &["type"], &["directory"]),
    };

    let session = first_string(object, session_keys).ok_or_else(|| {
        format!(
            "no Session id in the {} payload: expected a non-empty string at {}, found none",
            harness.wire_name(),
            session_keys.join(" or "),
        )
    })?;
    if session.chars().count() > MAX_SESSION_CHARS {
        // Defense in depth, mirroring the generated opencode TUI plugin's own rule
        // (`agentlemancer_agents::opencode::MAX_SESSION_CHARS`, `ADR-0011`): an identity is never
        // truncated, because a shortened id is a *different* id — a lie about which Card an
        // event belongs to. The plugin already drops an over-long id before it ever spawns this
        // reporter; this is the second, independent layer, for every payload from every source
        // this reporter reads, not only opencode's own generated plugin.
        return Err(format!(
            "session id in the {} payload is too long: expected at most {MAX_SESSION_CHARS} \
             characters, found {} — dropped rather than truncated, because a shortened id is a \
             different id",
            harness.wire_name(),
            session.chars().count(),
        ));
    }
    let kind = first_string(object, kind_keys).ok_or_else(|| {
        format!(
            "no event kind in the {} payload: expected a non-empty string at {}, found none",
            harness.wire_name(),
            kind_keys.join(" or "),
        )
    })?;

    let (tool_use_id, duration_ms, agent_id) = t4_fields_for(harness, &kind, object)?;
    Ok(Payload {
        tool_use_id,
        duration_ms,
        agent_id,
        note: note_for(harness, &kind, object),
        tool: tool_for(harness, &kind, object),
        aborted: aborted_for(harness, &kind, object),
        level: level_for(harness, &kind, object),
        session: SessionId::new(session),
        kind,
        cwd: first_string(object, cwd_keys)
            .map(PathBuf::from)
            .unwrap_or_default(),
        pane: object.get("pane").and_then(pane_from_json),
    })
}

/// The detail worth keeping for this harness and kind, or `None`.
///
/// Exhaustive on the harness, no `_` arm: a new Harness must have this decided rather
/// than defaulted. Today only Claude Code's `Notification` has a detail worth a forever-file —
/// the structured `notification_type` when the payload has one, its human `message` otherwise
/// (both spellings accepted in camel case, exactly like the payload's other keys). Nothing is
/// read for any other kind, so the reporter still looks at no prompt text and no tool argument.
///
/// The kind is compared against the *hook's own* spelling, untranslated: this function decides
/// what to carry, never what it means. Recognizing an idle nag inside the value is
/// `agentlemancer_core::events_fold::NotificationNote`'s job, in the process that can be fixed
/// without touching anybody's settings file.
fn note_for(
    harness: HarnessKind,
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<String> {
    match harness {
        HarnessKind::ClaudeCode => {
            if kind == CLAUDE_NOTIFICATION_KIND {
                first_string(object, &["notification_type", "notificationType"])
                    .or_else(|| first_string(object, &["message"]))
            } else {
                None
            }
        }
        HarnessKind::Opencode | HarnessKind::Omp => None,
    }
}

/// The tool **name** a `PreToolUse`/`PostToolUse` payload carries, or `None` (ADR-0006).
///
/// Exhaustive on the harness, no `_` arm, exactly like [`note_for`]: today only Claude Code fires
/// tool hooks. The kind is compared against the hook's own spelling ([`CLAUDE_TOOL_KINDS`]), so
/// no other kind can carry a tool even if a payload offers one — which is what keeps the
/// reporter's promise that it reads nothing beyond identity, folder, kind, pane, and the four
/// narrowly scoped classifiers.
///
/// `tool_name` in both spellings the payload's other keys are accepted in. Nothing else from the
/// payload: `tool_input` and `tool_response` are the agent's actual work — file contents,
/// commands, prompt text — and this file is forever.
fn tool_for(
    harness: HarnessKind,
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<String> {
    match harness {
        HarnessKind::ClaudeCode => {
            if CLAUDE_TOOL_KINDS.contains(&kind) {
                first_string(object, &["tool_name", "toolName"])
            } else {
                None
            }
        }
        HarnessKind::Opencode => None,
        HarnessKind::Omp => {
            if kind == "tool_execution_start" {
                first_string(object, &["toolName"])
            } else {
                None
            }
        }
    }
}

/// The proved abort an abort-carrying payload names, or `None` (Q9, Q12).
///
/// Exhaustive on the harness, no `_` arm, exactly like [`note_for`] and [`tool_for`]: the
/// flag is read for exactly two kinds — opencode's `session.error` and omp's `agent_end` —
/// compared against the hook's own spelling, and even there only the **literal JSON `true`**
/// is taken as an abort. `false`, `null`, a string, a number, an object, and an absent key
/// are all honest absence: a proved abort is a positive recognition, and any other value
/// says no more about the turn than the kind alone. Claude Code fires no such event at all.
///
/// `None` rather than `Some(false)` for everything unrecognized is what keeps a line
/// carrying no abort byte-identical to every line the format has ever written — the
/// reporter does not decide meanings, it decides what may enter a forever-file.
fn aborted_for(
    harness: HarnessKind,
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<bool> {
    let reads_abort = match harness {
        HarnessKind::ClaudeCode => false,
        HarnessKind::Opencode => kind == "session.error",
        HarnessKind::Omp => kind == "agent_end",
    };
    reads_abort
        .then(|| {
            object
                .get("aborted")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .filter(|aborted| *aborted)
}

/// The attach-time level an opencode `agentlemancer.session.attached` payload names, verbatim,
/// or `None` (Q12).
///
/// Exhaustive on the harness, no `_` arm, like the other detail readers: the level is read
/// for that one kind only — every other event, however it spells a `level` key, carries no
/// level here. The value is **forwarded verbatim**, never validated to the three known
/// spellings: recognizing which levels mean something is the fold's job, in the process
/// that can be fixed without rebuilding what runs inside users' opencode; a value this
/// agentlemancer has never heard of stays reportable instead of becoming an absence. The event
/// log caps what lands on disk ([`HookEventV1::MAX_LEVEL_CHARS`]).
fn level_for(
    harness: HarnessKind,
    kind: &str,
    object: &serde_json::Map<String, Value>,
) -> Option<String> {
    match harness {
        HarnessKind::Opencode if kind == "agentlemancer.session.attached" => {
            first_string(object, &["level"])
        }
        HarnessKind::ClaudeCode | HarnessKind::Opencode | HarnessKind::Omp => None,
    }
}

/// The first key that holds a non-empty string, or `None`.
///
/// Empty counts as absent throughout: an empty Session id names no Session, and minting one
/// would put a Card in the sidebar for nothing (`SessionId::new`, "an empty `SessionId` is
/// never minted to stand in for an id that was not read").
fn first_string(object: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|key| object.get(*key))
        .filter_map(Value::as_str)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
}

/// A pane id from a JSON value that may be a number or a string, or `None` for anything else.
///
/// The plugin forwards `process.env.WEZTERM_PANE`, which is a string; a hand-written or future
/// payload might use a number. Neither is coerced further: `null`, an object, or a string that
/// is not a plain number is an honest absence, never pane 0.
fn pane_from_json(value: &Value) -> Option<PaneId> {
    match value {
        Value::Number(number) => number.as_u64().map(PaneId::new),
        Value::String(text) => text.parse().ok().map(PaneId::new),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

/// The pane `$WEZTERM_PANE` names — the pane this process's *launcher* was in, which is only the
/// pane this process is in when nothing detached in between (module documentation, "The `pane`
/// field is a claim"). [`claimed_pane`] is what decides whether that claim may be made.
///
/// `None` when the variable is unset (the agent was not started under `WezTerm`) or holds
/// something that is not a pane number. Both are absences the event records as `null` — a
/// placeholder pane would eventually make agentlemancer focus somebody else's terminal.
fn pane_from_env() -> Option<PaneId> {
    std::env::var(WEZTERM_PANE_VAR)
        .ok()?
        .trim()
        .parse()
        .ok()
        .map(PaneId::new)
}

/// The whole of stdin, up to [`MAX_PAYLOAD_BYTES`].
///
/// **Documented assumption: the producer writes one payload and closes the pipe.** Both do —
/// Claude Code writes the hook payload and closes, and the generated opencode plugin calls
/// `stdin.end()` immediately (`agentlemancer_agents::opencode`, `plugin_source`). This read is
/// therefore bounded in practice by the producer, and the reporter waits on nothing else. The
/// byte cap is what makes it bounded even when that assumption fails: a producer that never
/// closes still hands over at most the cap, and a producer that closes late simply delays this
/// process, never the agent's — the reporter is spawned detached, with its output discarded.
///
/// # Errors
///
/// A reason, when stdin cannot be read or when the payload exceeds the cap. An over-cap payload
/// appends **nothing**: the bytes that would identify the Session are not necessarily inside the
/// first chunk, so a truncated read could only produce a guess or a half-event — and the honest
/// absence of an event derives `Unknown`, while a fabricated one derives a lie.
fn read_stdin() -> Result<Vec<u8>, String> {
    let mut buffer = Vec::new();
    // One byte past the cap, so hitting the cap is distinguishable from a payload that happens
    // to be exactly that long.
    io::stdin()
        .take(MAX_PAYLOAD_BYTES.saturating_add(1))
        .read_to_end(&mut buffer)
        .map_err(|error| format!("stdin could not be read: {error}"))?;
    if buffer.len() as u64 > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "payload is too large: expected at most {MAX_PAYLOAD_BYTES} bytes, \
             found more; nothing was appended"
        ));
    }
    Ok(buffer)
}

/// The JSON type name of a value, for a `found:` field.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// The message inside a caught panic, or a stand-in when it is not a string.
fn panic_message(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = panic.downcast_ref::<&str>() {
        return (*message).to_owned();
    }
    if let Some(message) = panic.downcast_ref::<String>() {
        return message.clone();
    }
    "a non-string panic payload".to_owned()
}

/// Writes one diagnostic to stderr, ignoring a failure to write it.
///
/// The one deliberate swallow in this crate, and the reason is the contract: stderr may be
/// closed or full inside an agent session, and a reporter that failed *because it could not
/// complain* would be exactly the harm it exists to avoid. Nothing downstream depends on the
/// line — the absent event is already the honest signal.
fn complain(reason: &str) {
    let _ = writeln!(crate::terminal::stderr(), "agentlemancer hook: {reason}");
}

#[cfg(test)]
mod tests {
    use super::{
        ControllingTerminal, Payload, Stamp, claimed_pane, parse_payload, report, start_time_ticks,
        started_promptly, uptime_centiseconds,
    };
    use agentlemancer_core::domain::{HarnessKind, PaneId, Timestamp};
    use std::path::{Path, PathBuf};

    /// A record stamped at `at` without a `pid` — every record before ADR-0039, and every one
    /// whose start could not be proved prompt.
    fn unstamped(at: i64) -> Stamp {
        Stamp {
            at: Timestamp::new(at),
            pid: None,
        }
    }

    /// A `/proc/self/stat` line for a process named `comm` whose field 22 is `starttime`.
    fn stat(comm: &str, starttime: &str) -> String {
        // Fields 3 (state) through 21, then 22, then the rest of a real line's tail.
        let middle: Vec<String> = (4..=21).map(|field| field.to_string()).collect();
        format!(
            "4242 ({comm}) S {} {starttime} 1000 200 0 0\n",
            middle.join(" ")
        )
    }

    /// `(uptime text, stat line, whether the record earns its pid)`, ADR-0039 decision 2.
    fn prompt_start_cases() -> Vec<(&'static str, String, bool)> {
        vec![
            // A bound of 3 ticks: uptime 1000 cs + 1 − 998.
            ("10.00 4242.10\n", stat("omp-hook", "998"), true),
            // The edge: exactly 100 ticks still earns it.
            ("10.00 4242.10\n", stat("omp-hook", "901"), true),
            // 101 ticks: one tick too slow.
            ("10.00 4242.10\n", stat("omp-hook", "900"), false),
            // −1 tick: a kernel whose two values disagree.
            ("10.00 4242.10\n", stat("omp-hook", "1002"), false),
            // Quantization: started at 100 ticks, uptime read as `2.00` while the real boot
            // time was 2.009 s — the conservative bound is 101 ticks.
            ("2.00 1.00\n", stat("omp-hook", "100"), false),
            // A hostile `comm` holding `) (`, spaces and a prompt-looking field 22: only the
            // fields after the last `)` count, and there the start is slow.
            (
                "10.00 4242.10\n",
                stat(
                    "a) (b 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 998",
                    "500",
                ),
                false,
            ),
            // The same hostile name with a prompt start reads it right.
            ("10.00 4242.10\n", stat("a) (b c", "998"), true),
            // A short line: no field 22.
            ("10.00 4242.10\n", "4242 (omp) S 1 2 3\n".to_owned(), false),
            // A non-numeric or signed field 22.
            ("10.00 4242.10\n", stat("omp", "99x"), false),
            ("10.00 4242.10\n", stat("omp", "+998"), false),
            // `/proc/uptime` garbage.
            ("", stat("omp", "998"), false),
            ("garbage", stat("omp", "998"), false),
            ("10.0 1.00\n", stat("omp", "998"), false),
            ("10.000 1.00\n", stat("omp", "998"), false),
            ("-10.00 1.00\n", stat("omp", "998"), false),
            (".00 1.00\n", stat("omp", "998"), false),
        ]
    }

    #[test]
    fn only_a_proved_prompt_start_earns_the_pid() {
        for (uptime, stat, earns) in prompt_start_cases() {
            assert_eq!(
                started_promptly(uptime, &stat),
                earns,
                "uptime {uptime:?}, stat {stat:?}"
            );
        }
    }

    #[test]
    fn the_kernels_two_values_parse_as_written() {
        assert_eq!(uptime_centiseconds("4242.07 1.00\n"), Some(424_207));
        assert_eq!(start_time_ticks(&stat("a) (b", "123456")), Some(123_456));
    }

    /// The acquisition over each case: `at` is the value sampled first in every one, and the
    /// pid, when earned, is this process's own.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_acquisition_stamps_the_first_sampled_at_and_the_earned_pid() {
        for (uptime, stat, earns) in prompt_start_cases() {
            let mut reads = Vec::new();
            let stamp = super::acquire_stamp(
                || Timestamp::new(7),
                |path: &Path| {
                    reads.push(path.to_path_buf());
                    if path == Path::new(super::PROC_UPTIME) {
                        Ok(uptime.to_owned())
                    } else {
                        Ok(stat.clone())
                    }
                },
            );
            assert_eq!(
                stamp,
                Stamp {
                    at: Timestamp::new(7),
                    pid: earns.then(std::process::id),
                },
                "uptime {uptime:?}, stat {stat:?}"
            );
            assert_eq!(
                reads,
                [
                    PathBuf::from(super::PROC_UPTIME),
                    PathBuf::from(super::PROC_SELF_STAT)
                ],
                "the boot clock first, then the start stamp"
            );
        }
        let unreadable = super::acquire_stamp(
            || Timestamp::new(7),
            |_: &Path| Err(std::io::Error::other("no /proc")),
        );
        assert_eq!(unreadable, unstamped(7), "an unreadable /proc earns no pid");
    }

    /// The order, behaviourally: one fake clock, read by both callbacks, where reading
    /// `/proc/uptime` first pauses 1.5 s (a stall after `at` was sampled). Sampling `at` first
    /// keeps the early `at` and, since the boot clock now shows the stall, earns no pid. An
    /// acquisition that read `/proc` first would stamp the late `at` instead.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_stall_after_at_was_sampled_costs_the_pid_and_keeps_the_early_at() {
        // Boot at clock 0; this process started at 10.000 s (1 000 ticks); `at` is due at
        // 10.010 s.
        for (stall_millis, earns) in [(1_500_i64, false), (0, true)] {
            let clock = std::cell::Cell::new(10_010_i64);
            let stamp = super::acquire_stamp(
                || Timestamp::new(clock.get()),
                |path: &Path| {
                    if path == Path::new(super::PROC_UPTIME) {
                        clock.set(clock.get() + stall_millis);
                        let centis = clock.get() / 10;
                        Ok(format!("{}.{:02} 0.00\n", centis / 100, centis % 100))
                    } else {
                        Ok(stat("omp-hook", "1000"))
                    }
                },
            );
            assert_eq!(
                stamp,
                Stamp {
                    at: Timestamp::new(10_010),
                    pid: earns.then(std::process::id),
                },
                "stall {stall_millis} ms"
            );
        }
    }

    /// The kernel's real format: a parser that never matches it would silently stamp no record
    /// in production, so the test process's own `/proc` must parse.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_test_processes_own_proc_files_parse() {
        let stat = match std::fs::read_to_string(super::PROC_SELF_STAT) {
            Ok(text) => text,
            Err(error) => panic!("/proc/self/stat must be readable on Linux: {error}"),
        };
        let uptime = match std::fs::read_to_string(super::PROC_UPTIME) {
            Ok(text) => text,
            Err(error) => panic!("/proc/uptime must be readable on Linux: {error}"),
        };
        let start_ticks = start_time_ticks(&stat);
        let boot_centis = uptime_centiseconds(&uptime);
        assert!(start_ticks.is_some(), "starttime must parse from {stat:?}");
        assert!(
            boot_centis.is_some(),
            "the uptime must parse from {uptime:?}"
        );
        assert!(
            start_ticks <= boot_centis.map(|centis| centis + 1),
            "this process started before now: {stat:?} vs {uptime:?}"
        );
    }

    /// One payload of `harness`'s own shape. Exhaustive: a new Harness must say what its
    /// reporter is handed before the production-path tests below compile.
    fn payload_for(harness: HarnessKind) -> &'static [u8] {
        match harness {
            HarnessKind::ClaudeCode => {
                br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"Stop"}"#
            }
            HarnessKind::Opencode => br#"{"type":"session.idle","session":"s1","directory":"/w"}"#,
            HarnessKind::Omp => {
                br#"{"type":"tool_execution_start","session":"s1","directory":"/w","toolName":"read"}"#
            }
        }
    }

    /// Runs the production orchestration ([`super::report_with`]) for `harness` against a temp
    /// root with `now` and `read_proc` as its clock and `/proc`, and reads the one appended event
    /// back through the real event log.
    fn produced(
        harness: HarnessKind,
        now: impl FnOnce() -> Timestamp,
        read_proc: impl FnMut(&Path) -> std::io::Result<String>,
        read_payload: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> agentlemancer_event_log::HookEventV1 {
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = super::report_with(
            harness,
            super::Sources {
                now,
                read_proc,
                events_root: || Ok(root.path().to_path_buf()),
                read_payload,
                surroundings: || (None, ControllingTerminal::Present),
            },
        );
        assert!(outcome.is_ok(), "{harness:?}: {outcome:?}");
        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        assert!(read.skipped.is_empty(), "{:?}", read.skipped);
        match read.events.as_slice() {
            [delivered] => delivered.event.clone(),
            other => panic!("{harness:?}: exactly one event must be appended, got {other:?}"),
        }
    }

    /// A `/proc` reader answering `uptime` and `stat` for the two files the stamp reads.
    fn fake_proc(
        uptime: &'static str,
        stat: String,
    ) -> impl FnMut(&Path) -> std::io::Result<String> {
        move |path: &Path| {
            if path == Path::new("/proc/uptime") {
                Ok(uptime.to_owned())
            } else if path == Path::new("/proc/self/stat") {
                Ok(stat.clone())
            } else {
                Err(std::io::Error::other(format!(
                    "unexpected read of {path:?}"
                )))
            }
        }
    }

    /// E1: every Harness's record carries the pid its reporter earned, through the
    /// production record and the real event log — not only the stamp in isolation.
    #[cfg(target_os = "linux")]
    #[test]
    fn every_harnesss_record_carries_the_earned_pid_through_the_production_path() {
        for harness in HarnessKind::ALL {
            let event = produced(
                harness,
                || Timestamp::new(7_000),
                // A bound of 3 ticks.
                fake_proc("10.00 4242.10\n", stat("agentlemancer", "998")),
                || Ok(payload_for(harness).to_vec()),
            );
            assert_eq!(event.program, harness.wire_name());
            assert_eq!(event.at, Timestamp::new(7_000), "{harness:?}");
            assert_eq!(event.pid, Some(std::process::id()), "{harness:?}");
        }
    }

    /// The refusal controls of the test above: a slow start, or a `/proc` that cannot be read,
    /// writes the record exactly as before ADR-0039 — every Harness, every OS.
    #[test]
    fn a_record_whose_start_was_not_proved_prompt_carries_no_pid() {
        for harness in HarnessKind::ALL {
            let slow = produced(
                harness,
                || Timestamp::new(7_000),
                // A bound of 201 ticks.
                fake_proc("10.00 4242.10\n", stat("agentlemancer", "800")),
                || Ok(payload_for(harness).to_vec()),
            );
            assert_eq!(
                (slow.at, slow.pid),
                (Timestamp::new(7_000), None),
                "{harness:?}"
            );
            let unreadable = produced(
                harness,
                || Timestamp::new(7_000),
                |_: &Path| Err(std::io::Error::other("no /proc")),
                || Ok(payload_for(harness).to_vec()),
            );
            assert_eq!(
                (unreadable.at, unreadable.pid),
                (Timestamp::new(7_000), None),
                "{harness:?}"
            );
        }
    }

    /// The production order, behaviourally: one fake clock shared by every source, where reading
    /// the payload takes 5 s (a producer slow to close its pipe). `at` is the clock before the
    /// payload was read, and the start still proves prompt; an orchestration that read the
    /// payload first would stamp the late `at` and, its boot clock 5 s later too, no pid.
    #[test]
    fn the_stamp_is_sampled_before_the_payload_is_read() {
        for harness in HarnessKind::ALL {
            // Boot at clock 0; this process started at 10.000 s (1 000 ticks).
            let clock = std::cell::Cell::new(10_010_i64);
            let event = produced(
                harness,
                || Timestamp::new(clock.get()),
                |path: &Path| {
                    if path == Path::new("/proc/uptime") {
                        let centis = clock.get() / 10;
                        Ok(format!("{}.{:02} 0.00\n", centis / 100, centis % 100))
                    } else {
                        Ok(stat("agentlemancer", "1000"))
                    }
                },
                || {
                    clock.set(clock.get() + 5_000);
                    Ok(payload_for(harness).to_vec())
                },
            );
            assert_eq!(event.at, Timestamp::new(10_010), "{harness:?}");
            assert_eq!(
                event.pid,
                cfg!(target_os = "linux").then(std::process::id),
                "{harness:?}"
            );
        }
    }

    fn parsed(harness: HarnessKind, payload: &str) -> Payload {
        match parse_payload(harness, payload.as_bytes()) {
            Ok(parsed) => parsed,
            Err(reason) => panic!("{payload} must parse, got {reason}"),
        }
    }

    fn refused(harness: HarnessKind, payload: &str) -> String {
        match parse_payload(harness, payload.as_bytes()) {
            Ok(_) => panic!("{payload} must be refused"),
            Err(reason) => reason,
        }
    }

    #[test]
    fn a_claude_payload_yields_identity_folder_and_the_kind_verbatim() {
        let payload = parsed(
            HarnessKind::ClaudeCode,
            r#"{"session_id":"abc-123","cwd":"/home/u/proj","hook_event_name":"Stop",
                "transcript_path":"/home/u/.claude/projects/x/abc-123.jsonl"}"#,
        );

        assert_eq!(payload.session.as_str(), "abc-123");
        assert_eq!(payload.kind, "Stop");
        assert_eq!(payload.cwd, PathBuf::from("/home/u/proj"));
        assert_eq!(payload.pane, None, "no pane key, and none invented");
    }

    #[test]
    fn a_claude_payload_in_camel_case_is_the_same_payload() {
        let payload = parsed(
            HarnessKind::ClaudeCode,
            r#"{"sessionId":"abc-123","cwd":"/p","hookEventName":"Notification"}"#,
        );

        assert_eq!(payload.session.as_str(), "abc-123");
        assert_eq!(payload.kind, "Notification");
    }

    #[test]
    fn an_opencode_payload_is_the_plugins_four_fields() {
        let payload = parsed(
            HarnessKind::Opencode,
            r#"{"type":"permission.asked","session":"ses_9","directory":"/w","pane":"7"}"#,
        );

        assert_eq!(payload.session.as_str(), "ses_9");
        assert_eq!(payload.kind, "permission.asked");
        assert_eq!(payload.cwd, PathBuf::from("/w"));
        assert_eq!(
            payload.pane,
            Some(PaneId::new(7)),
            "the plugin forwards $WEZTERM_PANE as a string"
        );
    }

    #[test]
    fn an_unrecognized_kind_travels_verbatim_rather_than_being_mapped() {
        // Add-only: a kind a newer harness fires is a valid event the fold ignores. Mapping it
        // here would be an older opinion about state living in users' configs forever.
        let payload = parsed(
            HarnessKind::Opencode,
            r#"{"type":"session.compacting","session":"s","directory":"/w"}"#,
        );

        assert_eq!(payload.kind, "session.compacting");
    }

    #[test]
    fn a_notification_forwards_its_structured_type_as_the_note() {
        // The whole point of the field: `Notification` fires for a permission prompt and for
        // the idle nag alike, and only `notification_type` tells the fold which one this was.
        for (payload, expected) in [
            (
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"Notification",
                    "notification_type":"idle_prompt",
                    "message":"Claude is waiting for your input"}"#,
                "idle_prompt",
            ),
            (
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"Notification",
                    "notificationType":"permission_prompt"}"#,
                "permission_prompt",
            ),
        ] {
            let parsed = parsed(HarnessKind::ClaudeCode, payload);

            assert_eq!(
                parsed.note.as_deref(),
                Some(expected),
                "the structured type wins over the prose beside it: {payload}"
            );
        }
    }

    #[test]
    fn a_notification_without_a_structured_type_falls_back_to_its_message() {
        let parsed = parsed(
            HarnessKind::ClaudeCode,
            r#"{"session_id":"s","cwd":"/p","hook_event_name":"Notification",
                "message":"Claude is waiting for your input"}"#,
        );

        assert_eq!(
            parsed.note.as_deref(),
            Some("Claude is waiting for your input")
        );
    }

    #[test]
    fn a_notification_carrying_neither_field_records_the_absence_rather_than_a_guess() {
        let parsed = parsed(
            HarnessKind::ClaudeCode,
            r#"{"session_id":"s","cwd":"/p","hook_event_name":"Notification","message":""}"#,
        );

        assert_eq!(
            parsed.note, None,
            "an empty message says nothing, and nothing is what is recorded"
        );
        assert_eq!(parsed.kind, "Notification", "the event is still reported");
    }

    #[test]
    fn a_tool_hook_forwards_the_tools_name_and_nothing_else_from_its_payload() {
        // ADR-0006: the tool *name* is a short identifier the fold compares exactly; the
        // payload's `tool_input`/`tool_response` are the agent's actual work, and this file is
        // forever.
        for (payload, expected) in [
            (
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"PreToolUse",
                    "tool_name":"AskUserQuestion",
                    "tool_input":{"questions":["which branch?"]}}"#,
                "AskUserQuestion",
            ),
            (
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"PostToolUse",
                    "toolName":"Bash",
                    "tool_response":{"stdout":"a secret"}}"#,
                "Bash",
            ),
        ] {
            let parsed = parsed(HarnessKind::ClaudeCode, payload);

            assert_eq!(parsed.tool.as_deref(), Some(expected), "{payload}");
            assert_eq!(parsed.note, None, "no note for a tool hook: {payload}");
        }
    }

    #[test]
    fn no_other_kind_and_no_other_program_has_a_tool_read_from_its_payload() {
        // The tool is scoped exactly like the note: one pair of kinds, one harness. A payload
        // offering `tool_name` under any other kind is not read.
        for (harness, payload) in [
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"Stop","tool_name":"Bash"}"#,
            ),
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"Notification",
                    "tool_name":"Bash"}"#,
            ),
            (
                HarnessKind::Opencode,
                r#"{"type":"permission.asked","session":"s","directory":"/w",
                    "tool_name":"Bash"}"#,
            ),
        ] {
            assert_eq!(parsed(harness, payload).tool, None, "{payload}");
        }
    }

    #[test]
    fn a_tool_hooks_name_reaches_the_event_log() {
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::ClaudeCode,
            root.path(),
            br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"PreToolUse",
                "tool_name":"AskUserQuestion"}"#,
            None,
            ControllingTerminal::Present,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        match read.events.as_slice() {
            [delivered] => {
                assert_eq!(delivered.event.kind, "PreToolUse");
                assert_eq!(delivered.event.tool.as_deref(), Some("AskUserQuestion"));
            }
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn no_other_kind_and_no_other_program_has_anything_read_from_its_payload() {
        // The reporter still looks at no prompt text and no tool argument: the one detail it
        // forwards is scoped to the one kind that needs it.
        for (harness, payload) in [
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"UserPromptSubmit",
                    "message":"secret prompt text","prompt":"secret prompt text"}"#,
            ),
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"s","cwd":"/p","hook_event_name":"Stop",
                    "notification_type":"idle_prompt"}"#,
            ),
            (
                HarnessKind::Opencode,
                r#"{"type":"permission.asked","session":"s","directory":"/w",
                    "message":"anything at all"}"#,
            ),
        ] {
            assert_eq!(parsed(harness, payload).note, None, "{payload}");
        }
    }

    #[test]
    fn a_notifications_note_reaches_the_event_log() {
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::ClaudeCode,
            root.path(),
            br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"Notification",
                "notification_type":"idle_prompt"}"#,
            None,
            ControllingTerminal::Present,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        match read.events.as_slice() {
            [delivered] => {
                assert_eq!(delivered.event.kind, "Notification");
                assert_eq!(delivered.event.note.as_deref(), Some("idle_prompt"));
            }
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn a_notification_with_no_note_still_writes_a_valid_line() {
        // Fire-and-forget is unchanged: a payload that carries nothing extra is reported
        // exactly as it always was, with an honest absence where the note would be.
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::ClaudeCode,
            root.path(),
            br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"Notification"}"#,
            None,
            ControllingTerminal::Present,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        assert!(read.skipped.is_empty(), "{:?}", read.skipped);
        match read.events.as_slice() {
            [delivered] => assert_eq!(delivered.event.note, None),
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn a_missing_folder_is_an_absence_not_a_guess() {
        let payload = parsed(
            HarnessKind::ClaudeCode,
            r#"{"session_id":"s","hook_event_name":"Stop"}"#,
        );

        assert_eq!(payload.cwd, PathBuf::new());
    }

    #[test]
    fn an_over_long_session_id_is_dropped_rather_than_truncated_for_every_program() {
        // Defense in depth (`ADR-0011`): the generated opencode TUI plugin already refuses to
        // report an id this long, but this reporter enforces the same cap independently, for
        // every harness's payload — a hand-written hook, a future adapter, anything that reaches
        // this stdin at all.
        let over_long = "s".repeat(super::MAX_SESSION_CHARS + 1);
        for (harness, payload) in [
            (
                HarnessKind::ClaudeCode,
                format!(r#"{{"session_id":"{over_long}","cwd":"/p","hook_event_name":"Stop"}}"#),
            ),
            (
                HarnessKind::Opencode,
                format!(r#"{{"type":"session.idle","session":"{over_long}","directory":"/w"}}"#),
            ),
        ] {
            let reason = refused(harness, &payload);
            assert!(
                reason.contains(&super::MAX_SESSION_CHARS.to_string()),
                "{payload}: {reason}"
            );
            assert!(
                reason.contains("dropped rather than truncated"),
                "{payload}: {reason}"
            );
        }
    }

    #[test]
    fn a_session_id_exactly_at_the_cap_is_still_accepted() {
        // Off-by-one, the honest direction: the cap must never refuse an id that fits.
        let exactly_at_cap = "s".repeat(super::MAX_SESSION_CHARS);
        let payload = parsed(
            HarnessKind::ClaudeCode,
            &format!(r#"{{"session_id":"{exactly_at_cap}","cwd":"/p","hook_event_name":"Stop"}}"#),
        );

        assert_eq!(payload.session.as_str(), exactly_at_cap);
    }

    #[test]
    fn a_payload_with_no_session_or_no_kind_is_refused_naming_the_keys() {
        for (harness, payload, expected_key) in [
            (
                HarnessKind::ClaudeCode,
                r#"{"cwd":"/p","hook_event_name":"Stop"}"#,
                "session_id",
            ),
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"","hook_event_name":"Stop"}"#,
                "session_id",
            ),
            (
                HarnessKind::ClaudeCode,
                r#"{"session_id":"s","cwd":"/p"}"#,
                "hook_event_name",
            ),
            (
                HarnessKind::Opencode,
                r#"{"type":"session.idle","session":null,"directory":"/w"}"#,
                "session",
            ),
        ] {
            let reason = refused(harness, payload);
            assert!(reason.contains(expected_key), "{payload}: {reason}");
            assert!(reason.contains("expected"), "{payload}: {reason}");
        }
    }

    #[test]
    fn garbage_on_stdin_is_refused_with_what_was_expected() {
        for payload in ["", "not json at all", "[1,2,3]", "\"a string\"", "{"] {
            let reason = refused(HarnessKind::ClaudeCode, payload);
            assert!(reason.contains("expected"), "{payload:?}: {reason}");
        }
    }

    #[test]
    fn an_appended_line_is_readable_as_the_event_it_reported() {
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::ClaudeCode,
            root.path(),
            br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"Stop"}"#,
            Some(PaneId::new(4)),
            ControllingTerminal::Present,
            unstamped(1_700_000_000_000),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };

        assert!(read.skipped.is_empty(), "{:?}", read.skipped);
        match read.events.as_slice() {
            [delivered] => {
                assert_eq!(delivered.event.program, "claude-code");
                assert_eq!(delivered.event.session.as_str(), "s1");
                assert_eq!(delivered.event.kind, "Stop");
                assert_eq!(delivered.event.cwd, Path::new("/home/u/proj"));
                assert_eq!(delivered.event.pane, Some(PaneId::new(4)));
                assert_eq!(delivered.event.at, Timestamp::new(1_700_000_000_000));
            }
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn the_environments_pane_wins_over_the_payloads() {
        // `$WEZTERM_PANE` is set by the pane the agent actually runs in; a payload field is
        // whatever the plugin managed to read.
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::Opencode,
            root.path(),
            br#"{"type":"session.idle","session":"s","directory":"/w","pane":"99"}"#,
            Some(PaneId::new(4)),
            ControllingTerminal::Present,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        match read.events.first() {
            Some(delivered) => assert_eq!(delivered.event.pane, Some(PaneId::new(4))),
            None => panic!("one event must be appended"),
        }
    }

    #[test]
    fn a_process_with_a_controlling_terminal_reports_the_pane_it_inherited() {
        assert_eq!(
            claimed_pane(ControllingTerminal::Present, Some(PaneId::new(4))),
            Some(PaneId::new(4))
        );
    }

    #[test]
    fn a_detached_process_reports_no_pane_at_all() {
        // The whole of FIX A: `$WEZTERM_PANE` in a process with no controlling terminal was
        // inherited from whoever launched it, and claiming that pane evicts its real occupant
        // from its own liveness (`reconcile` Rule L2's lapse).
        assert_eq!(
            claimed_pane(ControllingTerminal::Absent, Some(PaneId::new(4))),
            None,
            "a detached daemon claims nothing"
        );
    }

    #[test]
    fn a_check_that_could_not_be_made_changes_nothing() {
        // Deliberate failure direction: a possibly-wrong pane is the status quo `reconcile`
        // already weighs; a hook that behaved differently because it could not look would be a
        // new failure mode inside somebody else's agent session.
        assert_eq!(
            claimed_pane(ControllingTerminal::Unknown, Some(PaneId::new(4))),
            Some(PaneId::new(4))
        );
    }

    #[test]
    fn no_pane_in_the_environment_stays_no_pane_however_the_check_answered() {
        for terminal in [
            ControllingTerminal::Present,
            ControllingTerminal::Absent,
            ControllingTerminal::Unknown,
        ] {
            assert_eq!(
                claimed_pane(terminal, None),
                None,
                "nothing is invented for {terminal:?}"
            );
        }
    }

    #[test]
    fn a_detached_reporter_still_trusts_the_payloads_own_pane_claim() {
        // Wave 24, inverting the bug this test used to pin (ADR-0002, 2026-08-10 addendum): the
        // plugin's `pane` field is read *inside opencode itself*, by the claimant, and forwarded
        // by hand — it is not this reporter's own environment, so the controlling-terminal guard
        // must never touch it. agentlemancer's own generated plugin spawns the reporter detached on
        // every single event (Node's `{ detached: true }`), so refusing to trust this field would
        // mean *no* opencode event, ever, carries a pane — exactly the regression observed live
        // on 2026-08-10 (`"pane":null` on every opencode event since wave 17).
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::Opencode,
            root.path(),
            br#"{"type":"session.idle","session":"s","directory":"/w","pane":"99"}"#,
            Some(PaneId::new(4)),
            ControllingTerminal::Absent,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        match read.events.as_slice() {
            [delivered] => {
                assert_eq!(
                    delivered.event.pane,
                    Some(PaneId::new(99)),
                    "the payload's own pane claim survives a detached reporter — only the \
                     environment's claim is guarded"
                );
                assert_eq!(
                    delivered.event.kind, "session.idle",
                    "the event itself is reported exactly as before"
                );
            }
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn a_detached_reporter_with_only_the_environments_pane_still_reports_none() {
        // FIX A (2026-08-09) stays fixed: an env-only claim — the wave-17 shape, five Claude Code
        // Sessions claiming one pane, the freshest a detached run with no tty at all — is still
        // dropped by a detached reporter. Claude Code's own payload never carries a `pane` field
        // at all, so this is that exact scenario: nothing to fall back to, and nothing invented.
        let root = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let outcome = report(
            HarnessKind::ClaudeCode,
            root.path(),
            br#"{"session_id":"s1","cwd":"/home/u/proj","hook_event_name":"Stop"}"#,
            Some(PaneId::new(4)),
            ControllingTerminal::Absent,
            unstamped(1),
        );
        assert!(outcome.is_ok(), "{outcome:?}");

        let log = match agentlemancer_event_log::EventLog::open(root.path().to_path_buf()) {
            Ok(log) => log,
            Err(error) => panic!("opening the log must succeed, got {error:?}"),
        };
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("reading the log must succeed, got {error:?}"),
        };
        match read.events.as_slice() {
            [delivered] => assert_eq!(
                delivered.event.pane, None,
                "the environment's claim from a detached process is never resurrected just \
                 because the payload has nothing to offer instead"
            ),
            other => panic!("exactly one event must be appended, got {other:?}"),
        }
    }

    #[test]
    fn the_real_check_answers_one_of_its_three_values_without_disturbing_anything() {
        // The check runs here exactly as it runs inside a user's agent session. Which answer is
        // correct depends on how the test harness was launched — that is the point of the pure
        // function above — so what this pins is the part that must hold either way: it returns,
        // it does not panic, and asking twice gives the same answer.
        let first = super::controlling_terminal();
        let second = super::controlling_terminal();

        assert_eq!(
            first, second,
            "the question is about this process, and it is stable"
        );
    }
}

#[cfg(test)]
mod t4_tests {
    //! The three tool-event fields of the exact-wire addendum (ADR-0049), key by key.

    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use super::*;

    fn fields(harness: HarnessKind, kind: &str, json: &str) -> Result<T4Fields, String> {
        let value: Value = serde_json::from_str(json).unwrap();
        t4_fields_for(harness, kind, value.as_object().unwrap())
    }

    #[test]
    fn a_tool_event_carries_identity_duration_and_agent_and_nothing_else_is_read() {
        let got = fields(
            HarnessKind::ClaudeCode,
            "PostToolUse",
            r#"{"tool_use_id":"toolu_1","duration_ms":0,"agent_id":"a1","agent_type":"x"}"#,
        );
        assert_eq!(
            got,
            Ok((Some("toolu_1".to_owned()), Some(0), Some("a1".to_owned())))
        );
        // `PreToolUse` has no duration; the subagent events carry only an agent.
        assert_eq!(
            fields(
                HarnessKind::ClaudeCode,
                "PreToolUse",
                r#"{"tool_use_id":"t","duration_ms":5,"agent_id":"a"}"#
            ),
            Ok((Some("t".to_owned()), None, Some("a".to_owned())))
        );
        assert_eq!(
            fields(
                HarnessKind::ClaudeCode,
                "SubagentStop",
                r#"{"tool_use_id":"t","agent_id":"a"}"#
            ),
            Ok((None, None, Some("a".to_owned())))
        );
        assert_eq!(
            fields(HarnessKind::Opencode, "PostToolUse", r#"{"duration_ms":5}"#),
            Ok((None, None, None))
        );
    }

    #[test]
    fn a_null_is_absence_and_any_other_type_refuses_the_payload() {
        assert_eq!(
            fields(
                HarnessKind::ClaudeCode,
                "PostToolUse",
                r#"{"tool_use_id":null,"duration_ms":null,"agent_id":null}"#
            ),
            Ok((None, None, None))
        );
        for json in [
            r#"{"duration_ms":"5"}"#,
            r#"{"duration_ms":5.5}"#,
            r#"{"duration_ms":-1}"#,
            r#"{"duration_ms":18446744073709551616}"#,
            r#"{"tool_use_id":1}"#,
            r#"{"agent_id":[]}"#,
        ] {
            assert!(
                fields(HarnessKind::ClaudeCode, "PostToolUse", json).is_err(),
                "{json}"
            );
        }
    }
}
