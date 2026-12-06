//! The desk instrument's draw accounting (Arc 20 slice 6, ADR-0054;
//! P6/P8 step 2 "fixture-only input/wake/frame recorder"): a test instrument outside the
//! binary, never a production counter.
//!
//! The cockpit runs under util-linux `script` in its pane, which logs every byte the program writes
//! (`-O`), every byte it is sent (`-I`) and when (`-m advanced`: `O <delay> <bytes>` and `I <delay>
//! <bytes>` records on one clock). Every `ratatui` draw ends with crossterm's hide-cursor sequence
//! (`ratatui-core` `apply_buffer_with_cursor(None)` → `hide_cursor`), so a **draw** is one occurrence
//! of [`HIDE_CURSOR`] in the output, stamped by the output record that completes it.
//!
//! A draw is **explained** by an [`Event`] whose cause the instrument itself *observed* in the same
//! window — a gather the `wezterm` wrapper logged (its ordinary wakes), a key the test sent, a deadline
//! the design predicts, a frame clock the census saw — or it is an **animation wake** ([`account`]).
//! No cause is granted capacity it did not observe (ADR-0054, R3): there is no per-second
//! allowance. A window after a cancellation must have none.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

/// `ESC [ ? 2 5 l`: crossterm's `Hide`, the last thing every `ratatui` draw writes.
pub const HIDE_CURSOR: &[u8] = b"\x1b[?25l";

/// The `script` argv that runs `command` (a shell command line) recording its output to `out`, its
/// input to `input` and both's timing to `timing`.
pub fn script_argv(timing: &Path, out: &Path, input: &Path, command: &str) -> Vec<String> {
    vec![
        "script".to_owned(),
        "-q".to_owned(),
        "-f".to_owned(),
        "-E".to_owned(),
        "never".to_owned(),
        "-m".to_owned(),
        "advanced".to_owned(),
        "-T".to_owned(),
        timing.display().to_string(),
        "-O".to_owned(),
        out.display().to_string(),
        "-I".to_owned(),
        input.display().to_string(),
        "-c".to_owned(),
        command.to_owned(),
    ]
}

/// One `I`/`O` record of the advanced timing log: its kind, the time since the log began and its
/// size. The delay of every record is since the previous record **of any kind**, so a log with
/// inputs is read on one clock.
pub fn records(timing: &str) -> Result<Vec<(char, Duration, usize)>> {
    let mut found = Vec::new();
    let mut now = Duration::ZERO;
    for line in timing.lines() {
        let mut fields = line.split_whitespace();
        let kind = fields.next();
        let delay = fields.next();
        let size = fields.next();
        let Some(kind @ ("I" | "O" | "S")) = kind else {
            continue;
        };
        let delay: f64 = delay
            .with_context(|| format!("a {kind} record without a delay"))?
            .parse()
            .with_context(|| format!("a {kind} record's delay: {line:?}"))?;
        now += Duration::from_secs_f64(delay);
        if kind == "S" {
            continue;
        }
        let size: usize = size
            .with_context(|| format!("a {kind} record without a size"))?
            .parse()
            .with_context(|| format!("a {kind} record's size: {line:?}"))?;
        found.push((if kind == "I" { 'I' } else { 'O' }, now, size));
    }
    Ok(found)
}

/// Every draw in a `script` log, as the time since the log began. `out` is the output log as
/// `script` writes it — its one header line, the program's bytes, and a footer — and `timing` its
/// advanced timing log. A timing log whose output records claim more bytes than the log holds is
/// refused, never read short.
pub fn draws(timing: &str, out: &[u8]) -> Result<Vec<Duration>> {
    let body_start = out
        .iter()
        .position(|byte| *byte == b'\n')
        .map(|at| at + 1)
        .context("the output log has no header line: not a `script` log")?;
    let chunks: Vec<(Duration, usize)> = records(timing)?
        .into_iter()
        .filter(|(kind, _, _)| *kind == 'O')
        .map(|(_, at, size)| (at, size))
        .collect();
    let total: usize = chunks.iter().map(|(_, size)| size).sum();
    if body_start + total > out.len() {
        bail!(
            "the timing log claims {total} output bytes, the output log holds {}",
            out.len().saturating_sub(body_start)
        );
    }
    let body = &out[body_start..body_start + total];
    // Each chunk's end offset in `body`, to stamp an occurrence by the chunk completing it.
    let mut ends = Vec::with_capacity(chunks.len());
    let mut end = 0;
    for (at, size) in &chunks {
        end += size;
        ends.push((end, *at));
    }
    let mut stamps = Vec::new();
    let mut from = 0;
    while let Some(found) = find(&body[from..], HIDE_CURSOR) {
        let last = from + found + HIDE_CURSOR.len();
        let stamp = ends
            .iter()
            .find(|(end, _)| *end >= last)
            .map(|(_, at)| *at)
            .context("an occurrence past the last chunk")?;
        stamps.push(stamp);
        from = last;
    }
    Ok(stamps)
}

/// Every chunk of input the pane sent the program (a key, a mouse or focus report), as the time
/// since the log began, on the clock [`draws`] uses.
pub fn inputs(timing: &str) -> Result<Vec<Duration>> {
    Ok(records(timing)?
        .into_iter()
        .filter(|(kind, _, _)| *kind == 'I')
        .map(|(_, at, _)| at)
        .collect())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The draws in `[from, to)`.
pub fn draws_between(draws: &[Duration], from: Duration, to: Duration) -> usize {
    draws.iter().filter(|at| **at >= from && **at < to).count()
}

/// What explains a draw. Every cause is an observed one (ADR-0054).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// One draw of one observed gather's ordinary wakes (the ticker's wake, its gather's answer), in
    /// the envelope the control measured for that ordinal: capacity exactly 1 ([`ordinary_events`]).
    Ordinary,
    /// A key, mouse or focus report the test sent.
    Input,
    /// A one-shot deadline the design predicts (a tip's turn, a bout's visible change).
    Deadline,
    /// The frame clock's own draws, only where the census saw its thread ([`frame_events`]): a moving
    /// world's shimmer and Busy clock.
    Frame,
}

/// One explanation: up to `capacity` draws in `[from, to)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    /// What this event is.
    pub cause: Cause,
    /// The window's start since the log began.
    pub from: Duration,
    /// The window's end (exclusive).
    pub to: Duration,
    /// How many draws it may explain.
    pub capacity: usize,
    /// Whether it **must** take `capacity` draws (an ordinary wake the instrument saw happen): one
    /// that took fewer is [`Accounting::short`].
    pub required: bool,
}

/// The draws of a window, explained or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accounting {
    /// Draws an event took.
    pub explained: usize,
    /// Draws no event with room held: **animation wakes** (the frame clock, a leaked deadline, a
    /// hidden redraw).
    pub unexplained: Vec<Duration>,
    /// The `from` of every `required` event that took fewer draws than its capacity: an ordinary wake
    /// the instrument saw that drew nothing — the swap case, where a deadline's draw stands in its place.
    pub short: Vec<Duration>,
}

/// Takes each draw, in time order, into the open event with room whose window holds it — an
/// [`Cause::Ordinary`] event before any other, then the one that ends first; a draw no event takes is
/// unexplained. A `required` event left with room is `short`.
pub fn account(draws: &[Duration], events: &[Event]) -> Accounting {
    let mut room: Vec<usize> = events.iter().map(|event| event.capacity).collect();
    let mut sorted = draws.to_vec();
    sorted.sort();
    let mut explained = 0;
    let mut unexplained = Vec::new();
    for draw in sorted {
        let taker = events
            .iter()
            .enumerate()
            .filter(|(at, event)| room[*at] > 0 && event.from <= draw && draw < event.to)
            .min_by_key(|(_, event)| (event.cause != Cause::Ordinary, event.to))
            .map(|(at, _)| at);
        match taker {
            Some(at) => {
                room[at] -= 1;
                explained += 1;
            }
            None => unexplained.push(draw),
        }
    }
    let short = events
        .iter()
        .enumerate()
        .filter(|(at, event)| event.required && room[*at] > 0)
        .map(|(_, event)| event.from)
        .collect();
    Accounting {
        explained,
        unexplained,
        short,
    }
}

/// Slack either side of the offsets a control's ordinary draws were measured at.
const PROFILE_MARGIN: i128 = 40_000_000;
/// The widest envelope an ordinal's draws may spread over.
const ENVELOPE_MAX: i128 = 400_000_000;
/// A draw belongs to the gather that started at the latest at or before `draw + GATHER_LEAD`.
const GATHER_LEAD: Duration = Duration::from_millis(200);
/// Invocations starting closer than this to the previous one's end are one gather.
const GATHER_GAP_NS: u128 = 400_000_000;
/// A run longer than this is a held gather (the first, with its `list` gated), not a tick's.
const GATHER_MAX: Duration = Duration::from_secs(2);

fn nanos(duration: Duration) -> i128 {
    i128::try_from(duration.as_nanos()).unwrap_or(0)
}

fn from_nanos(value: i128) -> Duration {
    Duration::from_nanos(u64::try_from(value.max(0)).unwrap_or(0))
}

/// How one gated `wezterm` invocation's wait ended (ADR-0054, D19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Not a call the wrapper gates (`get-text`, `spawn`…).
    Ungated,
    /// The `release` file existed when the wait began or appeared during it: the **journey's own** release,
    /// acknowledged by this invocation.
    Released,
    /// [`GATE_HOLD_MS`] passed first: the wrapper's own bound, never the cockpit's call deadline.
    Expired,
}

/// One line of the `wezterm` wrapper's log: when the real `wezterm` started and ended (wall clock,
/// nanoseconds since the epoch), how its gate ended and its arguments (`cli --no-auto-start list --format
/// json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    /// `date +%s%N` before the gate.
    pub start_ns: u128,
    /// `date +%s%N` after the real `wezterm` returned.
    pub end_ns: u128,
    /// How the gate ended.
    pub gate: Gate,
    /// Its arguments, joined by a space.
    pub kind: String,
}

impl Invocation {
    /// How long the invocation ran, gate included.
    pub fn span(&self) -> Duration {
        Duration::from_nanos(
            u64::try_from(self.end_ns.saturating_sub(self.start_ns)).unwrap_or(u64::MAX),
        )
    }
}

/// How long the wrapper holds one `cli list` / `cli list-clients` call, at most. **Below the cockpit's own
/// call deadline** ([`CALL_DEADLINE`]): a held call that outlived it would be killed by production and its
/// snapshot accepted as `wezterm cli unreadable` — the title screen gone, the hold over, the instrument
/// measuring something else (D19). Production's timeout is never lengthened for an instrument.
pub const GATE_HOLD_MS: u64 = 1_600;
/// The cockpit's call deadline: production's own `agentlemancer_system::wezterm::CALL_TIMEOUT_MILLIS`.
pub const CALL_DEADLINE: Duration =
    Duration::from_millis(agentlemancer_system::wezterm::CALL_TIMEOUT_MILLIS);
/// A held call must end this far inside [`CALL_DEADLINE`] (`check_held`).
const DEADLINE_MARGIN: Duration = Duration::from_millis(100);
/// A call that ran at least this long was gated: the held part of the first gather.
const HELD_CALL: Duration = Duration::from_millis(500);

/// The `wezterm` wrapper's script: stamps the start, **holds** a `cli list` / `cli list-clients` call until
/// `release` exists or [`GATE_HOLD_MS`] has passed on the wall clock (whichever is first), runs the real
/// `wezterm`, stamps the end and appends `<start ns> <end ns> <gate> <argv…>` to `log`, with the real
/// `wezterm`'s status. Not an `exec`: every invocation is observed (ADR-0054). The argv the cockpit
/// really passes is `cli --no-auto-start list --format json`, so the gate matches the words, not `$1`/`$2`.
pub fn wrapper_script(real: &Path, release: &Path, log: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         start=$(date +%s%N)\n\
         gate=none\n\
         case \" $* \" in\n\
         *\" cli \"*\" list \"*|*\" cli \"*\" list-clients \"*)\n  \
           gate=expired\n  \
           while [ $(( $(date +%s%N) - start )) -lt {bound} ]; do\n    \
             if [ -e '{release}' ]; then gate=released; break; fi\n    \
             sleep 0.05\n  \
           done;;\n\
         esac\n\
         '{real}' \"$@\"\n\
         status=$?\n\
         end=$(date +%s%N)\n\
         echo \"$start $end $gate $*\" >> '{log}'\n\
         exit $status\n",
        bound = u128::from(GATE_HOLD_MS) * 1_000_000,
        release = release.display(),
        real = real.display(),
        log = log.display(),
    )
}

/// Parses the wrapper's log: `<start ns> <end ns> <gate> <argv…>` per line. A malformed line fails
/// the run, naming it.
pub fn parse_wrapper_log(text: &str) -> Result<Vec<Invocation>> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let mut fields = line.split_whitespace();
            let start_ns = fields
                .next()
                .and_then(|field| field.parse().ok())
                .with_context(|| format!("a wrapper line without a start: {line:?}"))?;
            let end_ns = fields
                .next()
                .and_then(|field| field.parse().ok())
                .with_context(|| format!("a wrapper line without an end: {line:?}"))?;
            let gate = match fields.next() {
                Some("none") => Gate::Ungated,
                Some("released") => Gate::Released,
                Some("expired") => Gate::Expired,
                _ => bail!("a wrapper line without a gate: {line:?}"),
            };
            let kind = fields.collect::<Vec<_>>().join(" ");
            Ok(Invocation {
                start_ns,
                end_ns,
                gate,
                kind,
            })
        })
        .collect()
}

/// One tick's gather as the wrapper saw it: the span of its `cli list` / `cli list-clients` calls, on the
/// draw log's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gather {
    /// When its first call started.
    pub start: Duration,
    /// When its last call ended.
    pub end: Duration,
}

/// The gathers of `invocations`: a run of `cli list` / `cli list-clients` calls, each starting less than
/// 400 ms after the previous one ended; a run longer than 2 s (the held first gather) is dropped.
/// `to_log` maps a wrapper stamp to the draw log's clock.
pub fn gathers(invocations: &[Invocation], to_log: &dyn Fn(u128) -> Duration) -> Vec<Gather> {
    let mut calls: Vec<&Invocation> = invocations
        .iter()
        .filter(|call| {
            let words: Vec<&str> = call.kind.split_whitespace().collect();
            words.first() == Some(&"cli")
                && words.iter().any(|w| *w == "list" || *w == "list-clients")
        })
        .collect();
    calls.sort_by_key(|call| call.start_ns);
    let mut runs: Vec<(u128, u128)> = Vec::new();
    for call in calls {
        match runs.last_mut() {
            Some((_, end)) if call.start_ns < *end + GATHER_GAP_NS => {
                *end = (*end).max(call.end_ns);
            }
            _ => runs.push((call.start_ns, call.end_ns)),
        }
    }
    runs.into_iter()
        .map(|(start, end)| Gather {
            start: to_log(start),
            end: to_log(end),
        })
        .filter(|gather| gather.end.saturating_sub(gather.start) <= GATHER_MAX)
        .collect()
}

/// The first gather's calls as the wrapper saw them: the leading run of `cli list` / `cli list-clients`
/// calls, each starting less than 400 ms after the previous one ended (a follow-up gather the held one owed
/// merges into it).
pub fn leading_calls(invocations: &[Invocation]) -> Vec<Invocation> {
    let mut calls: Vec<&Invocation> = invocations
        .iter()
        .filter(|call| {
            let words: Vec<&str> = call.kind.split_whitespace().collect();
            words.first() == Some(&"cli")
                && words.iter().any(|w| *w == "list" || *w == "list-clients")
        })
        .collect();
    calls.sort_by_key(|call| call.start_ns);
    let mut run: Vec<&Invocation> = Vec::new();
    for call in calls {
        match run.last() {
            Some(last) if call.start_ns >= last.end_ns + GATHER_GAP_NS => break,
            _ => run.push(call),
        }
    }
    run.into_iter().cloned().collect()
}

/// The calls of the **held** part of the first gather: [`leading_calls`] cut after the last call that itself
/// ran at least 500 ms — a gated one. Empty when the first call was not held.
pub fn held_calls(invocations: &[Invocation]) -> Vec<Invocation> {
    let mut run = leading_calls(invocations);
    while run.last().is_some_and(|call| call.span() < HELD_CALL) {
        run.pop();
    }
    run
}

/// The hold's own checks (D19), after the journey or window released it at `release_ns` (wall nanoseconds):
/// the first gather was held; **no held call outlived the cockpit's call deadline** (production would have
/// killed it and accepted `wezterm cli unreadable`, so the title would have ended by the gate's timing and not
/// by the release); and the call in progress at the release **acknowledged it** (`released`) — a release that
/// found every call already `expired` or none in progress is the gate's end, not the journey's.
pub fn check_held(calls: &[Invocation], release_ns: u128) -> Result<()> {
    if calls.is_empty() {
        bail!("the first gather was not held: no call ran 500 ms or more");
    }
    for call in calls {
        if call.span() + DEADLINE_MARGIN >= CALL_DEADLINE {
            bail!(
                "the gate outlived the call deadline: `{}` ran {} ms against the cockpit's {} ms",
                call.kind,
                call.span().as_millis(),
                CALL_DEADLINE.as_millis()
            );
        }
    }
    match calls
        .iter()
        .find(|call| call.start_ns <= release_ns && release_ns < call.end_ns)
    {
        Some(call) if call.gate == Gate::Released => Ok(()),
        Some(call) => bail!(
            "the release was not acknowledged: the call in progress at the release ended {:?}",
            call.gate
        ),
        None => bail!(
            "no held call was in progress at the release: the gate expired before the journey released it"
        ),
    }
}

/// One accepted gather as the tick trace records it (`AGENTLEMANCER_TICK_TRACE`, an existing line of
/// `agentlemancer-system`'s `tick_trace.rs`): when it started (wall ms since the epoch, as ns), how long it
/// ran and how many of the ticker's wakes arrived while it ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    /// `gather_started_at`, in nanoseconds since the epoch.
    pub start_ns: u128,
    /// `gather_ms`.
    pub gather: Duration,
    /// `coalesced_ticks`: ticker wakes folded into this gather. Each drew once.
    pub coalesced: u64,
}

/// The snapshot lines of a tick trace (key lines have no `gather_ms`). A malformed line, or a trace that
/// reports it dropped a record, fails the run: the ticker's wakes cannot then be accounted.
pub fn snapshots(trace: &str) -> Result<Vec<Snapshot>> {
    let mut found = Vec::new();
    for line in trace.lines().filter(|line| !line.trim().is_empty()) {
        let value: serde_json::Value = serde_json::from_str(line)
            .with_context(|| format!("a malformed trace line: {line:?}"))?;
        let Some(gather_ms) = value.get("gather_ms").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        if value
            .get("dropped_records")
            .and_then(serde_json::Value::as_u64)
            .is_some_and(|dropped| dropped > 0)
        {
            bail!("the tick trace dropped a record: the ticker's wakes cannot be accounted");
        }
        let started_ms = value
            .get("gather_started_at")
            .and_then(serde_json::Value::as_u64)
            .with_context(|| format!("a snapshot line without gather_started_at: {line:?}"))?;
        found.push(Snapshot {
            start_ns: u128::from(started_ms) * 1_000_000,
            gather: Duration::from_millis(gather_ms),
            coalesced: value
                .get("coalesced_ticks")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0),
        });
    }
    Ok(found)
}

/// The ticker's period (`agentlemancer`'s private `poll::TICK_INTERVAL`, the 1 s ticker).
pub const TICKER_PERIOD: Duration = Duration::from_secs(1);
/// The widest spread the gather starts of a steady ticker may show modulo its period.
const PHASE_SPREAD_MAX: i128 = 150_000_000;

/// The ticker's phase: where, modulo [`TICKER_PERIOD`], its gathers start — the circular mean of the observed
/// gather starts. A tick that finds no gather in flight starts one, so the ordinary gathers the wrapper saw
/// sit on the ticker's own lattice; the held first gather's ticks are placed on it, backwards in time
/// (ADR-0054). Fails the run when fewer than three gathers are given or their starts spread over more
/// than 150 ms (`the ticker's phase is not steady`).
pub fn tick_phase(starts: &[Duration]) -> Result<Duration> {
    let period = nanos(TICKER_PERIOD);
    let [first, ..] = starts else {
        bail!("the ticker's phase cannot be measured: no gather observed");
    };
    if starts.len() < 3 {
        bail!(
            "the ticker's phase cannot be measured: {} gather(s) observed, three are needed",
            starts.len()
        );
    }
    let origin = nanos(*first);
    let offsets: Vec<i128> = starts
        .iter()
        .map(|at| {
            let d = (nanos(*at) - origin).rem_euclid(period);
            if d > period / 2 { d - period } else { d }
        })
        .collect();
    let (lo, hi) = (
        offsets.iter().copied().min().unwrap_or(0),
        offsets.iter().copied().max().unwrap_or(0),
    );
    if hi - lo > PHASE_SPREAD_MAX {
        bail!(
            "the ticker's phase is not steady: gather starts spread over {} ms of its {} ms period",
            (hi - lo) / 1_000_000,
            period / 1_000_000
        );
    }
    let mean = offsets.iter().sum::<i128>() / i128::try_from(offsets.len()).unwrap_or(1);
    Ok(from_nanos((origin + mean).rem_euclid(period)))
}

/// The ticker's wakes inside the held first gather, placed on its lattice and **checked against the trace**
/// (D20; no spare capacity, no per-second allowance): for each lattice instant `g` (`phase + j × 1 s`) in
/// `[held.start, held.end)` one [`Cause::Ordinary`] event of capacity 1 in the first ordinal's envelope of
/// `profile` from `g` — the tick's own draw; a gather that is already in flight answers nothing until it ends.
/// `required` when the whole envelope lies in `[from, to)`. The count must equal the trace's `coalesced`
/// for that gather, or the run fails naming both (`the ticker lattice disagrees with the trace`).
pub fn tick_events(
    phase: Duration,
    held: Gather,
    coalesced: u64,
    profile: &OrdinaryProfile,
    from: Duration,
    to: Duration,
) -> Result<Vec<Event>> {
    let period = nanos(TICKER_PERIOD);
    let group = profile
        .groups
        .first()
        .context("an ordinary profile without a group")?;
    let (start, end) = (nanos(held.start), nanos(held.end));
    // The gather's own tick is the lattice point nearest its first call (the phase is the lattice of the
    // gathers' first calls, which sit within `PHASE_SPREAD_MAX` of it, either side): it started the gather
    // and is no wake folded into it. The wakes are the lattice points after it, before the gather ends.
    let ahead = (nanos(phase) - start).rem_euclid(period);
    let own = if ahead > period / 2 {
        start + ahead - period
    } else {
        start + ahead
    };
    let mut instants = Vec::new();
    let mut at = own + period;
    while at < end {
        instants.push(at);
        at += period;
    }
    if u64::try_from(instants.len()).ok() != Some(coalesced) {
        bail!(
            "the ticker lattice disagrees with the trace: {} wake(s) placed in the held gather \
             [{} ms, {} ms) on a lattice at {} ms, the trace says {coalesced}",
            instants.len(),
            start / 1_000_000,
            end / 1_000_000,
            nanos(phase) / 1_000_000
        );
    }
    Ok(instants
        .into_iter()
        .map(|g| {
            let (begin, finish) = (from_nanos(g + group.lo), from_nanos(g + group.hi));
            Event {
                cause: Cause::Ordinary,
                from: begin,
                to: finish,
                capacity: 1,
                required: begin >= from && finish <= to,
            }
        })
        .collect())
}

/// One window of offsets from a gather's `start` that holds `capacity` of its ordinary draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrdinaryGroup {
    /// The earliest offset (ns), a margin included.
    pub lo: i128,
    /// The latest offset (ns), a margin included.
    pub hi: i128,
    /// How many ordinary draws it holds: 1 for a separated ordinal, `k` for a merged pair.
    pub capacity: usize,
}

/// What the control measured of the ordinary wakes: how many draws each gather's wakes make (`k`, 1 or
/// 2) and the offsets from the gather's `start` between which they fell, a margin included — one group
/// per ordinal when the two ordinals' envelopes are disjoint, else one group holding both (the pair
/// is then explained as a unit, and the report says so). Never a literal and never the candidate's own
/// draws (ADR-0054).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrdinaryProfile {
    /// Draws per gather: 1 or 2.
    pub k: usize,
    /// The groups, in time order.
    pub groups: Vec<OrdinaryGroup>,
}

/// The [`OrdinaryProfile`] of a control window. Fails the run — never a skip — for fewer than three
/// gathers, a control that drew nothing, gathers that made different counts, more than two draws a gather
/// or an envelope wider than 400 ms (`not periodic`).
pub fn ordinary_profile(control: &[Duration], gathers: &[Gather]) -> Result<OrdinaryProfile> {
    if gathers.len() < 3 {
        bail!(
            "ordinary wakes cannot be measured: {} gather(s) observed, three are needed",
            gathers.len()
        );
    }
    let mut per: Vec<Vec<i128>> = Vec::new();
    for at in 1..gathers.len() - 1 {
        let from = gathers[at].start.saturating_sub(GATHER_LEAD);
        let to = gathers[at + 1].start.saturating_sub(GATHER_LEAD);
        let mut offsets: Vec<i128> = control
            .iter()
            .filter(|draw| **draw >= from && **draw < to)
            .map(|draw| nanos(*draw) - nanos(gathers[at].start))
            .collect();
        offsets.sort_unstable();
        per.push(offsets);
    }
    let counts: Vec<usize> = per
        .iter()
        .map(Vec::len)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let k = match counts.as_slice() {
        [0] => bail!("the control window drew nothing: ordinary wakes cannot be measured"),
        [k] if *k <= 2 => *k,
        [k] => bail!("ordinary wakes are not periodic: {k} draws a gather"),
        many => bail!("ordinary wakes are not uniform: gathers made {many:?} draws"),
    };
    let mut envelopes = Vec::new();
    for ordinal in 0..k {
        let offsets = per.iter().map(|offsets| offsets[ordinal]);
        let lo = offsets.clone().min().unwrap_or(0) - PROFILE_MARGIN;
        let hi = offsets.max().unwrap_or(0) + PROFILE_MARGIN;
        if hi - lo > ENVELOPE_MAX {
            bail!(
                "ordinary wakes are not periodic: ordinal {ordinal} spreads over {} ms",
                (hi - lo) / 1_000_000
            );
        }
        envelopes.push((lo, hi));
    }
    let groups = match envelopes.as_slice() {
        [first, second] if first.1 >= second.0 => vec![OrdinaryGroup {
            lo: first.0.min(second.0),
            hi: first.1.max(second.1),
            capacity: 2,
        }],
        many => many
            .iter()
            .map(|(lo, hi)| OrdinaryGroup {
                lo: *lo,
                hi: *hi,
                capacity: 1,
            })
            .collect(),
    };
    Ok(OrdinaryProfile { k, groups })
}

/// One [`Cause::Ordinary`] event per observed gather and group over `[from, to)`: the group's capacity,
/// in the group's envelope from the gather's own `start`; `required` when the whole envelope is inside.
pub fn ordinary_events(
    gathers: &[Gather],
    from: Duration,
    to: Duration,
    profile: &OrdinaryProfile,
) -> Vec<Event> {
    let mut events = Vec::new();
    for gather in gathers {
        for group in &profile.groups {
            let begin = from_nanos(nanos(gather.start) + group.lo);
            let end = from_nanos(nanos(gather.start) + group.hi);
            if end <= from || begin >= to {
                continue;
            }
            events.push(Event {
                cause: Cause::Ordinary,
                from: begin,
                to: end,
                capacity: group.capacity,
                required: begin >= from && end <= to,
            });
        }
    }
    events
}

/// One [`Cause::Input`] event per input, `[at, at + 300 ms)`, two draws each (its own and the
/// preview or ledger answer it may cause).
pub fn input_events(inputs: &[Duration]) -> Vec<Event> {
    inputs
        .iter()
        .map(|at| Event {
            cause: Cause::Input,
            from: *at,
            to: *at + Duration::from_millis(300),
            capacity: 2,
            required: false,
        })
        .collect()
}

/// A [`Cause::Deadline`] event at `at`, ± 250 ms (a bout's observed start is not exact), one draw.
pub fn deadline_event(at: Duration) -> Event {
    Event {
        cause: Cause::Deadline,
        from: at.saturating_sub(Duration::from_millis(250)),
        to: at + Duration::from_millis(250),
        capacity: 1,
        required: false,
    }
}

/// The frame clock's draws as the census saw it: one [`Cause::Frame`] event per **sustained** run of
/// consecutive samples over `baseline` ([`sustained_runs`]), `[first − 20 ms, last + 120 ms]`, capacity
/// `⌈(last − first + 10 ms) / 100 ms⌉ + 1`. No sustained run, no event: a frame beyond what the census saw
/// is unexplained.
pub fn frame_events(
    samples: &[(Instant, usize)],
    baseline: usize,
    to_log: &dyn Fn(Instant) -> Duration,
) -> Vec<Event> {
    sustained_runs(samples, baseline)
        .into_iter()
        .map(|(first, last)| {
            let length = last.duration_since(first) + CENSUS_PERIOD;
            Event {
                cause: Cause::Frame,
                from: to_log(first).saturating_sub(Duration::from_millis(20)),
                to: to_log(last) + Duration::from_millis(120),
                capacity: usize::try_from(length.as_millis().div_ceil(100)).unwrap_or(usize::MAX)
                    + 1,
                required: false,
            }
        })
        .collect()
}

/// How often the census samples (ADR-0054).
const CENSUS_PERIOD: Duration = Duration::from_millis(10);
/// A run of samples over the baseline that lasted at least this long is a thread that lived long enough
/// to send a frame wake (a frame thread lives at least one 100 ms interval; the margin is the sampling's);
/// a shorter one is the cockpit's own transient work (a gather's subprocess wait, a preview read).
const SUSTAINED: Duration = Duration::from_millis(90);

/// The runs of consecutive `samples` over `baseline` that lasted at least 90 ms, as `(first, last)`.
pub fn sustained_runs(samples: &[(Instant, usize)], baseline: usize) -> Vec<(Instant, Instant)> {
    let mut runs: Vec<(Instant, Instant)> = Vec::new();
    let mut open: Option<(Instant, Instant)> = None;
    for (at, tasks) in samples {
        if *tasks > baseline {
            open = Some(open.map_or((*at, *at), |(first, _)| (first, *at)));
        } else if let Some(run) = open.take() {
            runs.push(run);
        }
    }
    runs.extend(open);
    runs.retain(|(first, last)| last.duration_since(*first) + CENSUS_PERIOD >= SUSTAINED);
    runs
}

/// The violation a window with animation wakes is named by, or `None`: draws no observed cause explains
/// and, separately, ordinary wakes the instrument saw that drew nothing (the swap).
pub fn unexplained_violation(window: &str, accounting: &Accounting) -> Option<String> {
    let list = |draws: &[Duration]| {
        let at: Vec<String> = draws
            .iter()
            .take(8)
            .map(|draw| format!("{:.2}s", draw.as_secs_f64()))
            .collect();
        format!(
            "{}{}",
            at.join(", "),
            if draws.len() > at.len() { ", …" } else { "" }
        )
    };
    let mut parts = Vec::new();
    if !accounting.unexplained.is_empty() {
        parts.push(format!(
            "still frames: {window}: {} animation wake(s) no event explains, at {}",
            accounting.unexplained.len(),
            list(&accounting.unexplained)
        ));
    }
    if !accounting.short.is_empty() {
        parts.push(format!(
            "still frames: {window}: {} ordinary wake(s) without their draw, at {}",
            accounting.short.len(),
            list(&accounting.short)
        ));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// A window whose stimulus did not happen fails the run, naming it: never a skip.
pub fn require(window: &str, stimulus: &str, happened: bool) -> Result<()> {
    if happened {
        Ok(())
    } else {
        bail!("window {window}: the stimulus did not happen: {stimulus}")
    }
}

// ================================================================================================
// The frame clock, counted apart from every draw: a task census (ADR-0054)
// ================================================================================================

/// `/proc/<pid>/task`: one entry per thread of the process. The animation frame clock is a thread
/// (`poll::spawn_frames`), held exactly while the shell animates and gone when it stops; so a
/// thread over the still cockpit's own set *is* a frame clock (or the refusal shake's thread), and
/// a clock that never lived a frame interval sent no wake.
pub fn task_dir(pid: u32) -> PathBuf {
    PathBuf::from(format!("/proc/{pid}/task"))
}

/// How many tasks `dir` holds, or `None` when it cannot be read (the process is gone).
pub fn count_tasks(dir: &Path) -> Option<usize> {
    std::fs::read_dir(dir).ok().map(Iterator::count)
}

/// A sampler of [`count_tasks`] on its own thread.
pub struct CensusGuard {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Vec<(Instant, usize)>>,
}

/// Starts sampling `dir` every `period` (10 ms: a frame thread lives at least 100 ms).
pub fn census_start(dir: PathBuf, period: Duration) -> CensusGuard {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        let mut samples = Vec::new();
        while !flag.load(Ordering::Relaxed) {
            if let Some(count) = count_tasks(&dir) {
                samples.push((Instant::now(), count));
            }
            std::thread::sleep(period);
        }
        samples
    });
    CensusGuard { stop, thread }
}

impl CensusGuard {
    /// Stops sampling and answers every sample, in time order.
    pub fn finish(self) -> Vec<(Instant, usize)> {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.join().unwrap_or_default()
    }
}

/// The samples of a window over a baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockReport {
    /// Samples in the window.
    pub samples: usize,
    /// Those that belong to a **sustained** run over the baseline ([`sustained_runs`]).
    pub over: usize,
    /// When the first sustained run began, since the window's start.
    pub first: Option<Duration>,
}

/// The census of `[from, to)` against `baseline` tasks.
pub fn clock_over(
    samples: &[(Instant, usize)],
    from: Instant,
    to: Instant,
    baseline: usize,
) -> ClockReport {
    let inside: Vec<(Instant, usize)> = samples
        .iter()
        .copied()
        .filter(|(at, _)| *at >= from && *at < to)
        .collect();
    let runs = sustained_runs(&inside, baseline);
    let over = inside
        .iter()
        .filter(|(at, _)| runs.iter().any(|(first, last)| at >= first && at <= last))
        .count();
    ClockReport {
        samples: inside.len(),
        over,
        first: runs.first().map(|(first, _)| first.duration_since(from)),
    }
}

/// The task count a control window usually held — its most frequent count — or an error naming the
/// thread that did not belong: the ordinary thread set of a cockpit with no animation has no sustained
/// run over its usual count (transient work shorter than one frame interval is no clock).
pub fn steady_baseline(samples: &[(Instant, usize)], from: Instant, to: Instant) -> Result<usize> {
    let inside: Vec<(Instant, usize)> = samples
        .iter()
        .copied()
        .filter(|(at, _)| *at >= from && *at < to)
        .collect();
    let mut tally: std::collections::BTreeMap<usize, usize> = std::collections::BTreeMap::new();
    for (_, tasks) in &inside {
        *tally.entry(*tasks).or_default() += 1;
    }
    let Some((usual, _)) = tally
        .iter()
        .max_by_key(|(tasks, seen)| (**seen, std::cmp::Reverse(**tasks)))
    else {
        bail!("the control window has no census samples: the cockpit's tasks cannot be counted");
    };
    if let Some((first, last)) = sustained_runs(&inside, *usual).first() {
        bail!(
            "the ordinary thread set is not steady: a thread beyond the usual {usual} lived {} ms",
            (last.duration_since(*first) + CENSUS_PERIOD).as_millis()
        );
    }
    Ok(*usual)
}

/// The violation of a post-cancellation window whose census saw a frame clock, or `None`.
pub fn clock_violation(window: &str, report: &ClockReport) -> Option<String> {
    let first = report.first?;
    Some(format!(
        "still frames: {window}: the frame clock existed ({} of {} samples over the baseline, first at +{:.2}s)",
        report.over,
        report.samples,
        first.as_secs_f64()
    ))
}

/// A moving window **requires** the census to see the clock in at least 90 % of its samples: an
/// instrument deaf to the real binary's clock fails the run, never passes a still window.
pub fn clock_required(window: &str, report: &ClockReport) -> Result<()> {
    if report.samples >= 10 && report.over * 10 >= report.samples * 9 {
        Ok(())
    } else {
        bail!(
            "window {window}: the census did not see the frame clock ({} of {} samples over the baseline): the instrument is deaf",
            report.over,
            report.samples
        )
    }
}

/// The threads one wait on a child process holds while the child runs: the stdout and stderr drains of
/// `agentlemancer-system`'s runner (`lib.rs`' `run_classified_with`, `drain` ×2).
pub const CALL_THREADS: usize = 2;
/// A drain thread starts just before the wrapper stamps its start and ends just after the call's exit.
const CALL_LEAD: Duration = Duration::from_millis(20);
const CALL_TAIL: Duration = Duration::from_millis(40);

/// The census with the threads of **observed** slow subprocess waits taken out (D20, class D17: a slow call is
/// the world's, and the frame clock is still seen on top of it): for each sample, [`CALL_THREADS`] per
/// wrapper invocation that ran at least [`SUSTAINED`] — the only calls whose drain threads could make a
/// sustained run — and whose `[start − 20 ms, end + 40 ms]` holds it, saturating at zero. A held call (1.6 s)
/// is then no thread beyond the baseline, and a frame clock beside it is still one. Shorter calls are left
/// alone: netting every ordinary gather's pair would hide the clock's thread for the ~12 % of samples their
/// padded spans cover (measured on the built cockpit: 877 of 994 samples, a deaf instrument).
/// `calls` are the invocations' spans on the census's clock.
pub fn net_of_calls(
    samples: &[(Instant, usize)],
    calls: &[(Instant, Instant)],
) -> Vec<(Instant, usize)> {
    let slow: Vec<&(Instant, Instant)> = calls
        .iter()
        .filter(|(start, end)| end.saturating_duration_since(*start) >= SUSTAINED)
        .collect();
    samples
        .iter()
        .map(|(at, tasks)| {
            let running = slow
                .iter()
                .filter(|(start, end)| *at + CALL_LEAD >= *start && *at <= *end + CALL_TAIL)
                .count();
            (*at, tasks.saturating_sub(running * CALL_THREADS))
        })
        .collect()
}
