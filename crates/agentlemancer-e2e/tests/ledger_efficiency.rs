//! Arc 20 slice 1, acceptance A8 (L1.6, instrument only), and slice 3's A6 (L3.4): `desk_comparison`,
//! P6/P8's baseline-versus-candidate protocol (ADR-0050), over three
//! harnesses since slice 3, with the operator's final limits enforced.
//!
//! Two given binaries — `$AGENTLEMANCER_E2E_BASELINE_BIN` (the retained `main` release) and
//! `$AGENTLEMANCER_E2E_CANDIDATE_BIN` — each run three times, alternating, for
//! `$AGENTLEMANCER_E2E_DESK_RUN_SECS` seconds (the protocol's 60 when unset) as the cockpit in a
//! private headless `WezTerm` over the same estate. No production telemetry, no env-gated counter
//! in the shipped binary, no Cargo feature, no tick-trace schema change, no tracer (`strace` is
//! installed neither on the development machine nor in the worker image).
//!
//! **Four named sources, none a proxy for another:**
//!
//! 1. **Per-path read categories, in-process** (`support/desk_reads.rs`): the real Claude reader and
//!    the real lane driver driven in this process, read-only, over the same estate, with a counting
//!    `SourceFs` injected through the reader's seam. Bytes are classified by path and by
//!    `(file identity, offset)` as cold / appended / verification — never from the reader's own
//!    report, which is cross-checked against them — and the Catalog is the own process's `rchar`
//!    around the real adapter's `observe`. Windows: `cold`, `renewal` (a renewed demand, nothing
//!    changed), `refresh` (a heard change with unchanged bytes), `append` (hermetic estate only),
//!    `catalog`.
//! 2. **The two binaries, black-box**: CPU % from `/proc/<pid>/stat`, logical `rchar` and storage
//!    `read_bytes` from `/proc/<pid>/io`, and the existing tick trace.
//! 3. **Input latency, black-box**: a key sent to the private mux, its latency to the frame that
//!    shows the overlay opened; keys not answered within a second are counted.
//! 4. **Frames, black-box (Arc 20 slice 6, ADR-0054)**: `desk_comparison_motion` runs the
//!    candidate under util-linux `script` (`support/frame_record.rs`) and counts its draws per
//!    window; a still window holding more than its ordinary wakes allow is named `still frames`.
//!    `desk_comparison` itself runs with animation off and records no frames.
//!
//! **Three harnesses, all required (slice 3).** Claude Code's and omp's session files are counted per
//! path through `CountingFs`; `SQLite`'s database, WAL and `-shm` (opencode's, and omp's model
//! cache), the models file and the catalog are read outside any seam, so each window records the
//! calling thread's own `rchar` less what the counting source saw (`/proc/thread-self/io`, immune to
//! the parallel tests of this binary). No tracer exists to attribute those bytes to a path, so each
//! path's share is found **by exclusion** (`Probe::attribute_outside`: the window run whole and
//! without that path), gated per path, with the aggregate as the outer cross-check.
//! Every Session of the estate's database is discovered from it and demanded; a Session that does not
//! complete or whose read fails is an error, not an estate that "read nothing"; an estate missing
//! a harness is a violation; a same-stamp mutation of the committed cut must reach the lane's
//! reading; and stand-in readers (a database rereader, a `time_updated`-only reader, a failing one)
//! show each limit failing by name. Since slice 5b (I30, ADR-0053)
//! omp's and opencode's windows run on **one writable copy** of their folders made by the
//! instrument (the estate itself is only read), the attribution's *whole* is that same run, the paths'
//! shares are judged against it with the models file's interaction allowance, and a window lookup
//! that cannot read the model cache (`CatalogUnreadable`, `CatalogMalformed`) fails the measurement by
//! name instead of passing with unknown windows.
//!
//! The Session the cockpit selected is the one demanded and mutated (read from `I`). Every window
//! ends on an **observation**, never a sleep. `cold` ends in two phases: first the selected
//! Session's current ledger reading is on screen (a baseline: the first gather and the open overlay;
//! a stand-in: its progress file has reached the selected transcript's length), then — after `I`
//! has closed — **the first reads of every drawn row have settled** (Arc 20 slice 5b, I28): the
//! cockpit's selection is walked from its top edge to its bottom edge (never a count of screen
//! rows) and every agent row, visited with `I`, shows a ledger block that is no longer `pending`,
//! checked again at the first look on the sweep back up; a stand-in's progress file has reached the
//! whole estate. The process's `rchar` is no
//! settle signal: an idle cockpit reads tens of MB per window gathering (measured at slices 1 and 3),
//! and per-thread counters are proxies the operator's ruling R4 removed. So the still window and its
//! idle-CPU and no-re-read limits judge the steady state, and cold reports the drawn rows' first
//! reads with the time they took. `append` ends when the appended bytes are in the reading. `still`
//! is a quiet period by definition and the input probe's interval is a stimulus cadence; neither is
//! a state wait. Animation is off in the harness's config.
//!
//! The no-re-read limit of the `still` window is judged on the **kernel's file watch** (`support/read_witness.rs`, Arc 22
//! slice 4's desk, D-7): an `inotify` watch beside the black-box program reports every open and read of the estate's
//! transcripts during the window, none being the limit — for a cockpit and a stand-in alike. A cockpit's whole-process
//! `rchar` cannot judge it: its process-table scan moves that figure by 17–20 MB between two seats of one binary, against
//! an estate of 13 MB. The whole-process figure still judges a stand-in, whose every read is the estate's.
//!
//! The instrument is itself tested: hermetic controls for its counting source and its parsers, and
//! (ignored, a real `wezterm`) fixture programs in `src/bin/desk-standin.rs` — a good one, a
//! whole-history rereader and a deaf cockpit.
//!
//! The estate is hermetic — copies of the committed native fixtures: Claude Code transcripts, omp
//! sessions with their models file and model cache, and an opencode database with its config and
//! catalog — unless the operator opts in with `$AGENTLEMANCER_E2E_DESK_ESTATE`, a frozen estate
//! folder holding `claude/projects` and optionally `omp/`, `opencode/{data,config,cache}` and
//! agentlemancer's own `events/` (the hook event histories the timing input reads; Arc 21 T9.8) —
//! observed read-only through symlinks; the in-process side only reads — and `state.json` (copied). A missing
//! binary, counter or prerequisite fails, never skips. The final limits (the operator's calibration of
//! 2026-10-29) are enforced by `limit_violations` and a miss fails by the limit's name;
//! since slice 4 (L3.5 proved P2 for omp, ADR-0050) omp's refresh is judged by the same
//! 4 KiB. No subprocess of this file is launched outside the harness's sealed environment: the
//! clock-tick rate is read from the kernel's auxiliary vector, not from a helper program.

#![cfg(target_os = "linux")]
#![expect(
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "a failed `expect` is the test's failure; each journey is one story told end to end"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentlemancer_agents::claude_code::ClaudeCode;
use agentlemancer_agents::ledger_jsonl::SourceFs;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_core::ledger::{
    Coverage, LedgerFacts, LedgerReading, LedgerTarget, SourceGeneration,
};
use agentlemancer_core::ports::{
    HarnessAdapter, LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan,
    ReadCost, Retry,
};
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    Harness, Looked, Placement, Step, agent_rows, draws_agent_row, draws_busy_row,
    draws_section_header, identity_lines, info_overlay_open, mascot_speaks, row_state, subject_of,
};
use anyhow::{Context as _, Result, anyhow, bail};

#[path = "support/desk_reads.rs"]
mod desk_reads;
#[path = "support/frame_record.rs"]
mod frame_record;
#[path = "support/motion_frames.rs"]
mod motion_frames;
#[path = "support/read_witness.rs"]
mod read_witness;
use desk_reads::{
    Attributed, CountingFs, Probe, WindowReads, copy_tree, omp_targets_under, targets_under,
};

use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};
use agentlemancer_agents::opencode::{
    OpencodeConfigEnv, OpencodeLedgerReader, OpencodeLedgerRoots,
};
use agentlemancer_core::ports::{LEDGER_CHUNK_BYTES, ReadBudget};

const BASELINE_VAR: &str = "AGENTLEMANCER_E2E_BASELINE_BIN";
const CANDIDATE_VAR: &str = "AGENTLEMANCER_E2E_CANDIDATE_BIN";
const ESTATE_VAR: &str = "AGENTLEMANCER_E2E_DESK_ESTATE";
const RUN_SECS_VAR: &str = "AGENTLEMANCER_E2E_DESK_RUN_SECS";
/// P6/P8 step 1: three runs of each binary.
const RUNS: usize = 3;
/// The protocol's run length.
const DEFAULT_RUN_SECS: u64 = 60;
/// A key not answered by its frame within this is unanswered.
const ANSWER_WITHIN: Duration = Duration::from_secs(1);

const P59: &str = "/work/project-59cf08a9";
const C1: &str = "1bd7366f-8a8a-466e-976b-02da5b629fe0";
const C5: &str = "01eff6b7-5f31-478f-8fce-9de3d422e6ae";
const P91: &str = "/work/project-91d248fb";
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const P78: &str = "/work/project-78eee4ed";
const C8: &str = "2ed6036b-bdb2-40f5-b785-6b272d25e7f6";
/// Arc 20 slice 4 (carry-over 1, L3.4): the live fork pair of the slice-3 capture (the originals
/// are kept in the maintainers' private process records, byte copies in the agents crate's
/// `claude-ledger-live` fixtures) — L1 and its `--fork-session` fork L2, whose ancestor proof reads
/// L1's transcript.
const PLIVE: &str = "/work/project-c570b666";
const L1: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
const L2: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";
/// Arc 20 slice 3: the hermetic estate's omp Sessions (O1, O3 of the native cut) and opencode
/// Sessions (LOCAL, DEEPSEEK of the cut database).
const OMP_SLUG: &str = "-work-project-59cf08a9";
const O1_FILE: &str = "2026-01-25T09-44-04-755Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl";
const O1: &str = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
const O3_FILE: &str = "2026-01-03T15-52-54-615Z_019b848f-ca57-7aae-8af0-dc03d82cccd7.jsonl";
const O3: &str = "019b848f-ca57-7aae-8af0-dc03d82cccd7";
const OC_LOCAL: &str = "ses_3eebe4cceffey60cmz0an1soF2";
const OC_DEEPSEEK: &str = "ses_47b86573bffe6fE5kUzwImnKcT";
/// The final limits (the operator's calibration of 2026-10-29): enforced, each failure
/// named by the limit it misses.
/// +0.20 points since Arc 20 slice 6 (ruling I34, encoding I26's accepted drawing cost).
const LIMIT_IDLE_CPU_POINTS: f64 = 0.20;
const LIMIT_INPUT_P95_MS: u64 = 100;
const LIMIT_READY_BACKFILL_MS: u64 = 5_000;
const LIMIT_READY_WARM_MS: u64 = 1_000;
const LIMIT_VERIFICATION_BYTES: u64 = 4096;

fn agents_fixtures(dir: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures")
        .join(dir)
}

/// Lays O1 and O3 (each header's `cwd` the work folder — constructed, that value only) and the
/// cut's `models.yml` and `models.db` into the omp agent dir.
fn lay_omp(agent_dir: &Path, work: &Path) -> Result<()> {
    let slug = agent_dir.join("sessions").join(OMP_SLUG);
    fs::create_dir_all(&slug)?;
    for file in [O1_FILE, O3_FILE] {
        let text = fs::read_to_string(
            agents_fixtures("omp-ledger/sessions")
                .join(OMP_SLUG)
                .join(file),
        )?;
        let text = text.replacen(
            "\"cwd\":\"/work/project-59cf08a9\"",
            &format!("\"cwd\":{}", serde_json::to_string(work)?),
            1,
        );
        fs::write(slug.join(file), text)?;
    }
    for file in ["models.yml", "models.db"] {
        fs::copy(
            agents_fixtures("omp-ledger").join(file),
            agent_dir.join(file),
        )?;
    }
    Ok(())
}

/// The opencode roots under a home whose XDG dirs are `xdg_data`/`xdg_config`.
fn opencode_roots(home: &Path, xdg_data: &Path, xdg_config: &Path) -> OpencodeLedgerRoots {
    OpencodeLedgerRoots {
        data_dir: xdg_data.join("opencode"),
        config_dir: xdg_config.join("opencode"),
        cache_dir: home.join(".cache/opencode"),
        home_dir: home.to_path_buf(),
        managed_dir: home.join("managed-opencode"),
        env: OpencodeConfigEnv::default(),
    }
}

/// Lays the cut's opencode database (every Session's folder the work folder — the test's own
/// writer), config and catalog cache.
fn lay_opencode(roots: &OpencodeLedgerRoots, work: &Path) -> Result<()> {
    let cut = agents_fixtures("opencode-ledger");
    fs::create_dir_all(&roots.data_dir)?;
    let db = roots.data_dir.join("opencode.db");
    fs::copy(cut.join("opencode-fixture.db"), &db)?;
    rusqlite::Connection::open(&db)?.execute(
        "UPDATE session SET directory = ?1",
        [work.to_string_lossy().as_ref()],
    )?;
    fs::create_dir_all(&roots.config_dir)?;
    fs::copy(
        cut.join("opencode.jsonc"),
        roots.config_dir.join("opencode.jsonc"),
    )?;
    fs::create_dir_all(&roots.cache_dir)?;
    fs::copy(cut.join("models.json"), roots.cache_dir.join("models.json"))?;
    Ok(())
}

/// The harness's opencode roots.
fn harness_opencode_roots(harness: &Harness) -> Result<OpencodeLedgerRoots> {
    let home = harness
        .claude_home()
        .parent()
        .context("the harness's Claude home has a parent, its HOME")?
        .to_path_buf();
    Ok(opencode_roots(
        &home,
        &harness.xdg_data_dir(),
        &harness.xdg_config_dir(),
    ))
}

/// Where the cockpit's Sessions come from.
#[derive(Debug, Clone)]
enum Estate {
    /// Copies of the committed native fixtures.
    Fixtures,
    /// The operator's frozen estate folder (explicit opt-in).
    Frozen(PathBuf),
}

/// What ends a window in a program that is not told: the observation the instrument waits on.
#[derive(Debug, Clone, Copy)]
enum Observe {
    /// A cockpit with a ledger — **both seats of the comparison** since OP-14 (the retained baseline carries the
    /// ledger, so the walk of every drawn row is defined for it): the selected Session's current ledger reading in
    /// `I` (generation and coverage), the appended bytes in it.
    Ledger,
    /// A fixture program that writes `consumed=<bytes>` to `$HOME/standin-progress.txt`: the bytes
    /// of the estate it has read to. The stand-ins only.
    Progress,
}

/// One program the instrument measures.
#[derive(Debug, Clone)]
struct Binary {
    which: &'static str,
    path: PathBuf,
    args: Vec<String>,
    /// A real cockpit: needs the tick trace and an agent row for the `I` probe.
    cockpit: bool,
    observe: Observe,
}

/// Where the cold window ends (Arc 20 slice 5b, I28).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Settle {
    /// The protocol: after the selected Session's reading, the first reads of every drawn row.
    EveryDrawnRow,
    /// The instrument's own control only: at the selected Session's reading, as before slice 5b —
    /// the first reads of the other drawn rows then fall into the still window.
    SelectedOnly,
}

#[derive(Debug, Clone)]
struct Config {
    baseline: PathBuf,
    candidate: PathBuf,
    estate: Estate,
    run: Duration,
    settle: Settle,
}

fn executable(var: &str, value: Option<OsString>) -> Result<PathBuf> {
    let value = value.ok_or_else(|| {
        anyhow!(
            "${var} is not set: desk_comparison needs the retained `main` release as \
             ${BASELINE_VAR} and the candidate release as ${CANDIDATE_VAR} (P6/P8)"
        )
    })?;
    let path = PathBuf::from(value);
    let metadata = fs::metadata(&path)
        .with_context(|| format!("${var} = {} is not an executable file", path.display()))?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        bail!("${var} = {} is not an executable file", path.display());
    }
    Ok(path)
}

/// The run's configuration from `env`, refusing anything missing or unusable by name.
fn config_from(env: &dyn Fn(&str) -> Option<OsString>) -> Result<Config> {
    let baseline = executable(BASELINE_VAR, env(BASELINE_VAR))?;
    let candidate = executable(CANDIDATE_VAR, env(CANDIDATE_VAR))?;
    let estate = match env(ESTATE_VAR) {
        None => Estate::Fixtures,
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if !dir.join("claude/projects").is_dir() {
                bail!(
                    "${ESTATE_VAR} = {} holds no claude/projects folder: nothing to observe",
                    dir.display()
                );
            }
            Estate::Frozen(dir)
        }
    };
    let run = match env(RUN_SECS_VAR) {
        None => Duration::from_secs(DEFAULT_RUN_SECS),
        Some(secs) => Duration::from_secs(
            secs.to_string_lossy()
                .parse::<u64>()
                .ok()
                .filter(|s| *s > 0)
                .ok_or_else(|| {
                    anyhow!("${RUN_SECS_VAR} must be a positive whole number of seconds")
                })?,
        ),
    };
    Ok(Config {
        baseline,
        candidate,
        estate,
        run,
        settle: Settle::EveryDrawnRow,
    })
}

/// The configuration of the gauge's own calibration: **the baseline alone** (`$AGENTLEMANCER_E2E_BASELINE_BIN`), which
/// [`calibration_config`] then puts in both seats. `$AGENTLEMANCER_E2E_CANDIDATE_BIN` is neither required nor read: the
/// calibration measures no candidate, and the standing control runs before one is built (Arc 22 slice 4's desk, OP-14).
fn calibration_config_from_env(env: &dyn Fn(&str) -> Option<OsString>) -> Result<Config> {
    let config = config_from(&|name| match name {
        CANDIDATE_VAR => env(BASELINE_VAR),
        _ => env(name),
    })?;
    Ok(calibration_config(&config))
}

/// The configuration of an instrument control (`s6_*` against the built cockpit). A control needs one
/// cockpit binary, not a baseline to compare: it is `$AGENTLEMANCER_E2E_CANDIDATE_BIN` when set and
/// otherwise the workspace's own built `agentlemancer` (the one every journey drives), and the baseline
/// is never read, so the battery's `--ignored` selection runs the controls without the desk's binaries.
fn control_config() -> Result<Config> {
    let built = if std::env::var_os(CANDIDATE_VAR).is_some() {
        None
    } else {
        Some(agentlemancer_e2e::find_agentlemancer_bin()?.into_os_string())
    };
    config_from(&|name| match name {
        _ if std::env::var_os(name).is_some() => std::env::var_os(name),
        BASELINE_VAR | CANDIDATE_VAR => built.clone().or_else(|| std::env::var_os(CANDIDATE_VAR)),
        _ => None,
    })
}

/// Counters read from outside one process (`/proc/<pid>/{stat,io}`): the black-box source 2.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counters {
    cpu_ticks: u64,
    /// Logical bytes the process read (every `read` and `pread`, page cache included).
    rchar: u64,
    /// Bytes fetched from storage.
    read_bytes: u64,
    syscr: u64,
}

/// What a window changed.
type Delta = Counters;

impl Counters {
    /// The window from `start` to `self`.
    fn since(&self, start: &Self) -> Delta {
        Delta {
            cpu_ticks: self.cpu_ticks.saturating_sub(start.cpu_ticks),
            rchar: self.rchar.saturating_sub(start.rchar),
            read_bytes: self.read_bytes.saturating_sub(start.read_bytes),
            syscr: self.syscr.saturating_sub(start.syscr),
        }
    }
}

fn proc_field(text: &str, key: &str, path: &str) -> Result<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key))
        .and_then(|rest| rest.trim().parse().ok())
        .ok_or_else(|| anyhow!("{path} has no `{key}` counter: this protocol cannot be measured"))
}

/// Reads `pid`'s counters, failing by the counter's own path.
fn read_counters(pid: u32) -> Result<Counters> {
    let io_path = format!("/proc/{pid}/io");
    let io = fs::read_to_string(&io_path).with_context(|| {
        format!("{io_path} could not be read: rchar/read_bytes are unavailable")
    })?;
    let stat_path = format!("/proc/{pid}/stat");
    let stat = fs::read_to_string(&stat_path)
        .with_context(|| format!("{stat_path} could not be read: CPU is unavailable"))?;
    // Fields after the parenthesised command: state is field 3, utime 14, stime 15.
    let after = stat
        .rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace().collect::<Vec<_>>())
        .ok_or_else(|| anyhow!("{stat_path} is not a stat line"))?;
    let field = |n: usize| -> Result<u64> {
        after
            .get(n - 3)
            .and_then(|f| f.parse().ok())
            .ok_or_else(|| anyhow!("{stat_path} has no field {n}"))
    };
    Ok(Counters {
        cpu_ticks: field(14)? + field(15)?,
        rchar: proc_field(&io, "rchar:", &io_path)?,
        read_bytes: proc_field(&io, "read_bytes:", &io_path)?,
        syscr: proc_field(&io, "syscr:", &io_path)?,
    })
}

/// The kernel's clock-tick rate (`USER_HZ`, what `/proc/<pid>/stat` counts in), from the
/// auxiliary vector (`AT_CLKTCK`): a file read, so no helper program is ever launched with the
/// operator's environment.
fn clock_ticks_per_second() -> Result<u64> {
    const AT_CLKTCK: u64 = 17;
    let auxv = fs::read("/proc/self/auxv")
        .context("/proc/self/auxv could not be read: CPU cannot be converted")?;
    auxv.as_chunks::<16>()
        .0
        .iter()
        .find_map(|pair| {
            let key = u64::from_ne_bytes(pair[..8].try_into().ok()?);
            let value = u64::from_ne_bytes(pair[8..].try_into().ok()?);
            (key == AT_CLKTCK).then_some(value)
        })
        .filter(|hz| *hz > 0)
        .ok_or_else(|| anyhow!("/proc/self/auxv has no AT_CLKTCK: CPU cannot be converted"))
}

/// One classified window of one run.
#[derive(Debug, Clone)]
struct WindowResult {
    name: &'static str,
    seconds: f64,
    delta: Delta,
}

#[derive(Debug, Clone)]
struct RunResult {
    which: &'static str,
    run: usize,
    windows: Vec<WindowResult>,
    /// Bytes of every transcript of the estate (what a whole-history reread would read).
    estate_bytes: u64,
    /// The bytes the `append` window appended (hermetic estate only).
    appended_bytes: Option<u64>,
    /// The Session the cockpit selected and the instrument demanded and mutated.
    target: Option<String>,
    /// Milliseconds from the pid to the selected Session's current ledger reading (a candidate).
    ledger_ready_ms: Option<u64>,
    /// Milliseconds from the append to the observation that it was seen (every observed program).
    append_observed_ms: Option<u64>,
    latencies_ms: Vec<u64>,
    probes: usize,
    unanswered: usize,
    trace_lines: usize,
    gather_ms_median: Option<f64>,
    /// What a stand-in wrote about its own environment (`desk-standin` only).
    env_report: Option<String>,
    /// Milliseconds from the pid to the end of the cold window when it waited for every drawn row's
    /// first read (Arc 20 slice 5b, I28); `None` when no settle ran (a baseline, the control).
    settled_ms: Option<u64>,
    /// The agent rows the settle visited with `I` going down (a ledger cockpit only).
    settled_rows: Option<usize>,
    /// The Sessions those rows settled (a ledger cockpit only): the estate's own Sessions are the
    /// walk's independent check.
    settled_sessions: Option<BTreeSet<String>>,
    /// The subject of every row the walk down met (a ledger cockpit only): what `I` named it, the
    /// whole identity lines — the control of a long folder path reads them.
    settled_subjects: Option<BTreeSet<String>>,
    /// Whether the program is a cockpit (reads the process table and more beside the estate) rather
    /// than a stand-in whose every read is the estate's.
    cockpit: bool,
    /// The estate's transcripts the program's still window opened or read, seen by the kernel's file watch beside the
    /// program (Arc 22 slice 4's desk, D-7): `None` where no witness ran (a hand-built run).
    still_touched: Option<read_witness::Touched>,
}

impl RunResult {
    fn window(&self, name: &str) -> Option<&WindowResult> {
        self.windows.iter().find(|w| w.name == name)
    }

    fn input_p95_ms(&self) -> Option<u64> {
        let mut sorted = self.latencies_ms.clone();
        sorted.sort_unstable();
        (!sorted.is_empty()).then(|| sorted[(sorted.len() * 95).div_ceil(100).saturating_sub(1)])
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger/projects")
}

/// The live capture's transcripts (the fork pair, carry-over 1).
fn live_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger-live/projects")
}

fn dir_name(folder: &Path) -> String {
    agentlemancer_agents::claude_code::project_dir_name(folder)
}

/// Lays the hermetic estate's transcripts (and C7's forked subagent, and the live fork pair L1/L2)
/// into `claude_home` as `projects/<dashed work>/<id>.jsonl`, the recorded folder replaced by
/// `work`; answers each laid Session's main transcript by id.
fn lay_transcripts(claude_home: &Path, work: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let target = claude_home.join("projects").join(dir_name(work));
    fs::create_dir_all(&target)?;
    let mut laid = BTreeMap::new();
    let native = fixtures();
    let live = live_fixtures();
    for (root, folder, stem) in [
        (&native, P59, C1),
        (&native, P59, C5),
        (&native, P91, C7),
        (&native, P78, C8),
        (&live, PLIVE, L1),
        (&live, PLIVE, L2),
    ] {
        let from = root.join(dir_name(Path::new(folder)));
        let bytes = String::from_utf8(fs::read(from.join(format!("{stem}.jsonl")))?)?
            .replace(folder, &work.to_string_lossy());
        let path = target.join(format!("{stem}.jsonl"));
        fs::write(&path, bytes)?;
        laid.insert(stem.to_owned(), path);
        let subagents = from.join(stem).join("subagents");
        if subagents.is_dir() {
            let to = target.join(stem).join("subagents");
            fs::create_dir_all(&to)?;
            for entry in fs::read_dir(subagents)? {
                let entry = entry?;
                let text = String::from_utf8(fs::read(entry.path())?)?
                    .replace(folder, &work.to_string_lossy());
                fs::write(to.join(entry.file_name()), text)?;
            }
        }
    }
    Ok(laid)
}

/// Arc 22 slice 4 (ADR-0058): three keyed Spell files in the harness's spells folder — what a candidate that draws
/// the Spell bar scans every 2 000 ms and draws in every window. The baseline sits on the same folder and never reads it
/// while idle, so the idle CPU delta measures exactly the bar's cost.
fn lay_spell_bar(harness: &Harness) -> Result<()> {
    let dir = harness.spells_dir();
    fs::create_dir_all(&dir)?;
    for (file, name, key, glyph) in [
        ("build.toml", "Build", 1, "🔥"),
        ("freeze.toml", "Freeze", 2, "❄\\uFE0F"),
        ("cluster.toml", "Cluster", 3, "⎈"),
    ] {
        let path = dir.join(file);
        fs::write(
            &path,
            format!(
                "version = 1\nname = \"{name}\"\nkey = {key}\nglyph = \"{glyph}\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\n"
            ),
        )?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

/// Lays the estate into the harness's private home and data dir; answers each laid Session's main
/// transcript by id (hermetic estate only: a frozen estate is observed, never written).
fn lay_estate(harness: &Harness, estate: &Estate) -> Result<BTreeMap<String, PathBuf>> {
    match estate {
        Estate::Frozen(dir) => {
            let projects = harness.claude_home().join("projects");
            fs::create_dir_all(harness.claude_home())?;
            if projects.exists() {
                fs::remove_dir_all(&projects)?;
            }
            std::os::unix::fs::symlink(dir.join("claude/projects"), &projects)?;
            // Slice 3: the frozen estate's omp agent dir and opencode roots, when it holds them
            // (`<estate>/omp`, `<estate>/opencode/{data,config,cache}`), observed through links.
            let link = |from: PathBuf, to: PathBuf| -> Result<()> {
                if from.exists() {
                    if let Some(parent) = to.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    if to.exists() {
                        fs::remove_dir_all(&to)?;
                    }
                    std::os::unix::fs::symlink(from, to)?;
                }
                Ok(())
            };
            link(dir.join("omp"), harness.omp_agent_dir())?;
            let roots = harness_opencode_roots(harness)?;
            link(dir.join("opencode/data"), roots.data_dir)?;
            link(dir.join("opencode/config"), roots.config_dir)?;
            link(dir.join("opencode/cache"), roots.cache_dir)?;
            let state = dir.join("state.json");
            if state.is_file() {
                fs::create_dir_all(harness.data_dir())?;
                fs::copy(&state, harness.data_dir().join("state.json"))?;
            }
            link(dir.join("events"), harness.data_dir().join("events"))?;
            Ok(BTreeMap::new())
        }
        Estate::Fixtures => {
            let work = harness.work_dir();
            let laid = lay_transcripts(&harness.claude_home(), &work)?;
            lay_omp(&harness.omp_agent_dir(), &work)?;
            lay_opencode(&harness_opencode_roots(harness)?, &work)?;
            let group = CryptId::new(work);
            let card = |harness: HarnessKind, session: &str| CardId {
                harness,
                session: SessionId::new(session.to_owned()),
            };
            let mut cards: Vec<CardId> = [C1, C5, C7, C8, L1, L2]
                .iter()
                .map(|s| card(HarnessKind::ClaudeCode, s))
                .collect();
            cards.extend([O1, O3].iter().map(|s| card(HarnessKind::Omp, s)));
            cards.extend(
                [OC_LOCAL, OC_DEEPSEEK]
                    .iter()
                    .map(|s| card(HarnessKind::Opencode, s)),
            );
            let tracking = TrackingState::from_parts(TrackingStateParts {
                tracked: cards.iter().cloned().collect::<BTreeSet<_>>(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![group.clone()],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::from([(group, cards)]),
                lineage_expanded: BTreeSet::new(),
                seen: BTreeMap::new(),
                crypts_added: BTreeSet::new(),
                crypts_hidden: BTreeSet::new(),
                folded_chambers: BTreeSet::new(),
            });
            agentlemancer_store::Store::open(harness.data_dir())?.save(&tracking)?;
            Ok(laid)
        }
    }
}

/// The bytes of every `*.jsonl` under `root` (links followed: a frozen estate is a link).
fn transcript_bytes(root: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(root) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match fs::metadata(entry.path()) {
            Ok(m) if m.is_dir() => transcript_bytes(&entry.path()),
            Ok(m) if m.is_file() && entry.path().extension().is_some_and(|e| e == "jsonl") => {
                m.len()
            }
            _ => 0,
        })
        .sum()
}

/// A small count (clock ticks, a 60-second window's CPU ticks) as a float; one past `u32::MAX`
/// saturates, which can only make a limit stricter.
fn small(count: u64) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX))
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    Some(values[values.len() / 2])
}

/// Counters across `work`: one classified window.
fn window(pid: u32, name: &'static str, work: impl FnOnce() -> Result<()>) -> Result<WindowResult> {
    let start = read_counters(pid)?;
    let began = Instant::now();
    work()?;
    let seconds = began.elapsed().as_secs_f64();
    Ok(WindowResult {
        name,
        seconds,
        delta: read_counters(pid)?.since(&start),
    })
}

/// The constructed record the `append` window appends to the selected Session: one human prompt.
/// Constructed, not native evidence.
fn appended_record(session: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "user", "sessionId": session,
            "uuid": "c0000000-0000-4000-8000-0000000000d1", "origin": {"kind": "human"},
            "promptSource": "typed",
            "message": {"role": "user", "content": "constructed desk append"},
        })
    )
}

/// The Session `I` is open on: the id after `session ` on its whole `harness: ` line (the overlay
/// may wrap the id onto the row after it: `agentlemancer_e2e::identity_lines`).
fn selected_session(screen: &str) -> Option<String> {
    let lines = identity_lines(screen).ok()?;
    let line = lines.iter().find(|l| l.starts_with("harness: "))?;
    line.split("session ")
        .nth(1)?
        .split_whitespace()
        .next()
        .map(str::to_owned)
}

/// The generation and the main source's covered bytes of the ledger block `I` presents as
/// **current**, for any of the three harnesses (the cockpit selects whichever
/// Session an estate puts first): a pending, stale or failed header is not one.
fn ledger_current(screen: &str) -> Option<(u64, u64)> {
    const HEADS: [&str; 3] = [
        "ledger: Claude Code transcript · generation ",
        "ledger: opencode database · generation ",
        "ledger: omp session file · generation ",
    ];
    let rows: Vec<&str> = screen.lines().map(str::trim).collect();
    let (at, generation) = rows.iter().enumerate().find_map(|(at, row)| {
        HEADS
            .iter()
            .find_map(|head| row.strip_prefix(head))
            .map(|rest| (at, rest))
    })?;
    let generation = generation.trim().parse().ok()?;
    let coverage = rows.get(at + 1)?.strip_prefix("coverage: ")?;
    let bytes = coverage
        .split(" byte")
        .next()?
        .replace(',', "")
        .trim()
        .parse()
        .ok()?;
    Some((generation, bytes))
}

fn trace_lines(trace: &Path) -> usize {
    fs::read_to_string(trace).map_or(0, |t| t.lines().count())
}

/// Whether `text` is an info overlay: the cockpit's (its key line, in either presentation) or the
/// stand-in's one `harness: ` line.
fn overlay_drawn(text: &str) -> bool {
    info_overlay_open(text) || text.contains("harness: ")
}

/// Opens `I` and answers its facts as a user reaches them: the cockpit's immersive narrow `I`
/// opens on the sheet, so [`Harness::read_info`] scrolls to the complete facts (the stand-in's
/// overlay is answered as drawn).
fn open_overlay(harness: &Harness, sidebar: u64) -> Result<String> {
    harness.send(sidebar, "I")?;
    harness.wait_for("the info overlay of the selected Session", |h| {
        if !overlay_drawn(&h.text(sidebar)?) {
            return Ok(None);
        }
        let facts = h.read_info(sidebar)?;
        Ok(facts.contains("harness: ").then_some(facts))
    })
}

fn close_overlay(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the overlay to close", |text| !overlay_drawn(text))?;
    Ok(())
}

/// Whether `I`'s ledger block has **settled**: its header (`ledger: <source> · …`) names a reading
/// (`generation`), a stale one (`stale`) or a failure (`unknown`) — anything but `pending`, which is
/// a first read under way or never begun (ADR-0053). `false` without a ledger block.
fn ledger_settled(screen: &str) -> bool {
    const HEADS: [&str; 3] = [
        "ledger: Claude Code transcript",
        "ledger: opencode database",
        "ledger: omp session file",
    ];
    screen
        .lines()
        .map(str::trim)
        .find_map(|row| HEADS.iter().find_map(|head| row.strip_prefix(head)))
        .is_some_and(|rest| {
            let rest = rest.trim_start_matches([' ', '·', '-']);
            ["generation", "stale", "unknown"]
                .iter()
                .any(|word| rest.starts_with(word))
        })
}

/// One row the sidebar's selection landed on, as the cockpit's own `I` showed it at the first look.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Landing {
    /// Whether it is an agent's row (an attention row, a row under its worktree, an expanded or a
    /// folded Lineage ancestor): `I` names a Session. The overlay decides, not the row's colours.
    card: bool,
    /// Its text, trimmed: the name a failure gives it (several rows may read alike).
    line: String,
    /// Its identity: the overlay's subject lines (`agentlemancer_e2e::subject_of`) — what tells the
    /// row from its neighbour, never its rendered text and never an age.
    subject: String,
    /// The Session `I` named, for an agent's row.
    session: Option<String>,
    /// Whether `I`'s ledger block was settled at the first look ([`ledger_settled`]).
    settled: bool,
}

impl Landing {
    fn of(looked: &Looked) -> Self {
        let session = selected_session(&looked.facts);
        Self {
            card: session.is_some(),
            line: looked
                .screen
                .selected_line()
                .map_or_else(String::new, |(_, line)| line.trim().to_owned()),
            subject: looked.subject.clone(),
            session,
            settled: ledger_settled(&looked.facts),
        }
    }

    /// The row as a failure names it: its text, and its Session when it has one.
    fn name(&self) -> String {
        self.session.as_ref().map_or_else(
            || format!("`{}`", self.line),
            |session| format!("`{}` (Session {session})", self.line),
        )
    }
}

/// What one step of a [`ListWalker`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stepped {
    /// The selection moved onto another row.
    Moved(Landing),
    /// The key left the selection where it was: the edge, and the row it holds.
    Edge(Landing),
}

/// What the settle needs of a list: a selection that moves one selectable row at a time, with its
/// edges observed, and `I` on the selected agent. [`SidebarWalker`] is the built cockpit's; the
/// instrument's hermetic controls script their own (an expanded ancestor, a list longer than any
/// climb, a climb that stops short).
trait ListWalker {
    /// Moves the selection to the top edge of the list and answers the row it holds.
    fn to_top(&mut self) -> Result<Landing>;
    /// Moves the selection one selectable row down (`down`) or up: the row it lands on, or — at
    /// that edge, where the key left the selection where it was — the row it holds, looked at
    /// afresh.
    fn step(&mut self, down: bool) -> Result<Stepped>;
    /// Waits until the ledger of the agent row `at` has settled (opening `I` again only when it had
    /// not at the first look); answers its Session.
    fn settle(&mut self, at: &Landing) -> Result<String>;
}

/// What a settle walk covered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Walked {
    /// The agent rows visited going down (an agent's attention copy and its row under its
    /// worktree are two).
    rows: usize,
    /// The Sessions those rows settled.
    sessions: BTreeSet<String>,
    /// The subject of every row met going down, agent or not (`subject_of`).
    subjects: BTreeSet<String>,
}

/// The cold window's second phase for a ledger cockpit (Arc 20 slice 5b, I28): the first reads of
/// **every drawn row** have settled. The cockpit's own selection is the enumeration — every drawn
/// agent row is selectable, so no count read off a screen's text (a viewport scrolled off its Crypt
/// header, an expanded Lineage ancestor and a grown row all defeat one) and no comparison of
/// rendered lines (rows that read alike, an age that ticks) decides the walk. Every landing is
/// identified by its subject in the cockpit's own `I`, and an edge is a key that left the subject
/// where it was:
///
/// 1. *Down*: the selection is taken to the top edge, then down row by row to the bottom edge, each
///    edge observed ([`ListWalker::step`]); on every agent row the walk waits until its ledger
///    block has settled ([`ledger_settled`]).
/// 2. *Back up*: from the bottom edge to the top the walk goes again. At the first look every agent
///    row's `I` must read settled, and every landing must be the subject the walk down met at that
///    place: the sequence going up is the reverse of the sequence going down, and ends where the
///    walk down began. A row the first sweep missed (a climb that stopped short of the top), an
///    edge that was not one, a list that is not the list the walk down saw, or a ledger that fell
///    back to pending fails the walk naming the row.
///
/// Rows the cockpit draws beyond the viewport are visited too: a superset of the rows drawn at
/// rest, by design (ADR-0053). With I28 an overlay keeps the drawn rows demanded, so the walk
/// observes reads the cockpit makes of its own accord; a cockpit without it reads each row as the
/// selection reaches it. Either way the still window starts after every drawn row's first read.
fn settle_every_row(list: &mut impl ListWalker) -> Result<Walked> {
    let mut at = list.to_top()?;
    let (mut rows, mut sessions) = (0, BTreeSet::new());
    let mut down = Vec::new();
    loop {
        down.push(at.subject.clone());
        if at.card {
            sessions.insert(list.settle(&at)?);
            rows += 1;
        }
        match list.step(true)? {
            Stepped::Moved(next) => at = next,
            // The bottom row, looked at afresh: the walk back up starts from this look.
            Stepped::Edge(bottom) => {
                at = bottom;
                break;
            }
        }
    }
    // `down[..left]` is what the walk up has still to meet; the row it is on is `down[left - 1]`.
    let mut left = down.len();
    loop {
        if at.card && !at.settled {
            bail!(
                "the first reads of every drawn row had not settled: the row {} is still \
                 pending in `I` on the sweep back up",
                at.name()
            );
        }
        match left.checked_sub(1).and_then(|last| down.get(last)) {
            Some(want) if *want == at.subject => left -= 1,
            want => bail!(
                "the walk back up is not the walk down reversed: it met the row {} ({:?}) where \
                 the walk down had {} rows left to meet, the next being {:?}",
                at.name(),
                at.subject,
                left,
                want
            ),
        }
        match list.step(false)? {
            Stepped::Moved(next) => at = next,
            Stepped::Edge(_) => break,
        }
    }
    if left != 0 {
        bail!(
            "the walk back up ended at its top edge with {left} row(s) the walk down began above \
             its first: the walk down did not start at the top"
        );
    }
    Ok(Walked {
        rows,
        sessions,
        subjects: down.into_iter().collect(),
    })
}

/// [`ListWalker`] over the built cockpit's sidebar pane.
struct SidebarWalker<'a> {
    harness: &'a Harness,
    sidebar: u64,
    within: Duration,
    /// The row the selection is on: what the next key is pressed from.
    here: Option<Looked>,
}

impl SidebarWalker<'_> {
    fn here(&self) -> Result<&Looked> {
        self.here
            .as_ref()
            .context("the walk has no row it stands on: `to_top` comes first")
    }
}

impl ListWalker for SidebarWalker<'_> {
    fn to_top(&mut self) -> Result<Landing> {
        // A burst of `k` (a user's key-repeat), then single presses until one leaves the subject
        // where it was: the burst may still be in flight, so the cockpit's own `I`, handled after
        // it, is the answer.
        self.harness.send(self.sidebar, &"k".repeat(30))?;
        self.harness
            .wait_for_sidebar(self.sidebar, "a row to hold the selection", |screen| {
                screen.selected_line().is_some()
            })?;
        let mut at = self.harness.look_at_selection(self.sidebar, "")?;
        loop {
            match self.harness.step_selection(self.sidebar, 'k', &at)? {
                Step::Moved(next) => at = next,
                Step::Edge(top) => {
                    self.here = Some(top.clone());
                    return Ok(Landing::of(&top));
                }
            }
        }
    }

    fn step(&mut self, down: bool) -> Result<Stepped> {
        let key = if down { 'j' } else { 'k' };
        Ok(
            match self
                .harness
                .step_selection(self.sidebar, key, self.here()?)?
            {
                Step::Moved(next) => {
                    let landing = Landing::of(&next);
                    self.here = Some(next);
                    Stepped::Moved(landing)
                }
                Step::Edge(held) => {
                    let landing = Landing::of(&held);
                    self.here = Some(held);
                    Stepped::Edge(landing)
                }
            },
        )
    }

    fn settle(&mut self, at: &Landing) -> Result<String> {
        let session = at
            .session
            .clone()
            .with_context(|| format!("`I` on the row {} names no Session", at.name()))?;
        if at.settled {
            return Ok(session);
        }
        let sidebar = self.sidebar;
        open_overlay(self.harness, sidebar)?;
        self.harness.wait_for_within(
            &format!(
                "the ledger of Session {session} (row {}) to settle in `I` (no longer pending)",
                at.name()
            ),
            self.within,
            |h| Ok(ledger_settled(&h.read_info(sidebar)?).then_some(())),
        )?;
        close_overlay(self.harness, sidebar)?;
        Ok(session)
    }
}

/// [`settle_every_row`] over the built cockpit; the protocol's selection (the first tree Card) is
/// restored after the sweep back up.
fn settle_drawn_rows(harness: &Harness, sidebar: u64, within: Duration) -> Result<Walked> {
    settle_drawn_rows_restoring(harness, sidebar, within, 0)
}

/// [`settle_drawn_rows`], the selection restored afterwards to the tree Card at `index` — the one the protocol chose
/// to demand and to mutate ([`mutation_card`]).
fn settle_drawn_rows_restoring(
    harness: &Harness,
    sidebar: u64,
    within: Duration,
    index: usize,
) -> Result<Walked> {
    let walked = settle_every_row(&mut SidebarWalker {
        harness,
        sidebar,
        within,
        here: None,
    })?;
    harness.select_tree_card(sidebar, index)?;
    Ok(walked)
}

/// How many tree Cards [`mutation_card`] looks through before it names the estate.
const MUTATION_SEARCH_CARDS: usize = 16;

/// The tree Card the protocol demands and mutates, and its Session, read from the cockpit's own `I`: **the first tree
/// Card whose Session the instrument can append to**. The hermetic three-harness estate lays one transcript per Claude
/// Session only (`lay_estate`), and the cockpit's first tree Card is whichever Harness's Card the list orders first
/// (omp's O3 `019b848f-…` in the fixture estate): the first Card the instrument can mutate is the one it demands, in
/// **both** seats alike — the same walk, the same Card, so the two seats' windows are comparable. A frozen estate is
/// observed and never written: its first Card is the demand. The overlay is left open on the chosen Card.
///
/// An estate with no mutable Card among the first [`MUTATION_SEARCH_CARDS`] fails naming what was met.
fn mutation_card(
    harness: &Harness,
    sidebar: u64,
    estate: &Estate,
    laid: &BTreeMap<String, PathBuf>,
) -> Result<(usize, String)> {
    let mut met = Vec::new();
    for index in 0..MUTATION_SEARCH_CARDS {
        if harness.select_tree_card(sidebar, index).is_err() {
            break;
        }
        let screen = open_overlay(harness, sidebar)?;
        let session = selected_session(&screen)
            .context("the info overlay names no Session: the selected one is unknown")?;
        if matches!(estate, Estate::Frozen(_)) || laid.contains_key(&session) {
            return Ok((index, session));
        }
        met.push(session);
        close_overlay(harness, sidebar)?;
    }
    bail!(
        "no tree Card among the first {MUTATION_SEARCH_CARDS} names a Session the instrument can append to \
         (the Sessions met, in order: {met:?}; it can append to {:?})",
        laid.keys().collect::<Vec<_>>()
    )
}

/// One run of `binary` for `config.run`, as the four windows.
fn run_once(binary: &Binary, run: usize, config: &Config) -> Result<RunResult> {
    let Some(harness) = Harness::start()? else {
        bail!("desk_comparison needs a real WezTerm and /bin/zsh; nothing was measured");
    };
    // Animation off: a frame painted while nothing was touched is then not an animation frame.
    harness.write_config("[list]\nanimation = \"off\"\n")?;
    let laid = lay_estate(&harness, &config.estate)?;
    lay_spell_bar(&harness)?;
    let estate_bytes = transcript_bytes(&harness.claude_home().join("projects"));
    let scratch = tempfile::tempdir()?;
    let pid_file = scratch.path().join("pid");
    let trace = scratch.path().join("trace.jsonl");
    // Quoted words joined by spaces (the stand-ins' `--mode x`): no string is built per item.
    let quoted: Vec<String> = binary.args.iter().map(|a| format!("'{a}'")).collect();
    let args = if quoted.is_empty() {
        String::new()
    } else {
        format!(" {}", quoted.join(" "))
    };
    // The tick trace is on only for a cockpit (its writes come from a worker thread, so they are
    // not the UI thread's frames). `exec` keeps the measured pid the program's own.
    let trace_env = if binary.cockpit {
        format!("AGENTLEMANCER_TICK_TRACE='{}' ", trace.display())
    } else {
        String::new()
    };
    let script = format!(
        "echo $$ > '{}'; exec env {trace_env}'{}'{args}",
        pid_file.display(),
        binary.path.display(),
    );
    let sidebar = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/sh", "-c", &script],
    )?;
    // The cold window opens as soon as the pid is known: before the first frame, the first gather
    // and the demand of any Session.
    let pid: u32 = harness.wait_for("the program's pid", |_| {
        Ok(fs::read_to_string(&pid_file)
            .ok()
            .and_then(|text| text.trim().parse().ok()))
    })?;
    let began = Instant::now();
    let cold_start = read_counters(pid)?;
    harness.wait_for_text(sidebar, "the first frame", |text| text.contains("q quit"))?;
    // The Session the cockpit selected — the one it demands — read from `I`; a stand-in selects
    // the first by name (`desk-standin`).
    let mut card_index = 0_usize;
    let session = if binary.cockpit {
        harness.wait_for("the first gather in the tick trace", |_| {
            Ok((trace_lines(&trace) > 0).then_some(()))
        })?;
        harness.wait_for_text(sidebar, "an agent row to select", |text| {
            !agent_rows(text).is_empty()
        })?;
        // The cockpit's selection is what the ledger demands, and `I` then names the Session the instrument will
        // mutate: the first tree Card it can mutate (`mutation_card`), the same walk in either seat.
        let (index, session) = mutation_card(&harness, sidebar, &config.estate, &laid)?;
        card_index = index;
        session
    } else {
        laid.keys()
            .next()
            .cloned()
            .context("a stand-in needs the hermetic estate")?
    };
    let append_to = match (&config.estate, laid.get(&session)) {
        (Estate::Fixtures, Some(path)) => Some(path.clone()),
        (Estate::Fixtures, None) => bail!(
            "the cockpit selected {session}, which is not one of the estate's Sessions: the \
             Session the instrument would mutate is not the one demanded"
        ),
        (Estate::Frozen(_), _) => None,
    };
    let within = config.run.max(Duration::from_secs(60));

    // Cold, phase 1: ends when the demanded Session is *observed* ready, not after a sleep.
    let home = harness
        .claude_home()
        .parent()
        .context("the harness's home")?
        .to_path_buf();
    let (mut ledger_ready_ms, mut covered_bytes) = (None, None);
    match binary.observe {
        Observe::Ledger => {
            let (_, bytes) = harness.wait_for_within(
                "the selected Session's current ledger reading in `I` (the candidate demanded it)",
                within,
                |h| Ok(ledger_current(&h.read_info(sidebar)?)),
            )?;
            covered_bytes = Some(bytes);
            ledger_ready_ms = Some(u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
        }
        Observe::Progress => {
            let selected = laid.get(&session).map_or(0, |path| file_len(path));
            harness.wait_for_within(
                "the stand-in to have read its selected transcript to its end",
                within,
                |_| {
                    Ok(standin_consumed(&home)
                        .filter(|c| *c >= selected)
                        .map(|_| ()))
                },
            )?;
        }
    }
    // The overlay closes; a stand-in, which has none open, is sent the same `esc`.
    if binary.cockpit {
        close_overlay(&harness, sidebar)?;
    } else {
        harness.send(sidebar, "\u{1b}")?;
    }
    // Cold, phase 2 (Arc 20 slice 5b, I28): the first reads of every drawn row settle.
    let (mut settled_ms, mut settled_rows, mut settled_sessions, mut settled_subjects) =
        (None, None, None, None);
    if config.settle == Settle::EveryDrawnRow {
        match binary.observe {
            Observe::Ledger => {
                let walked = settle_drawn_rows_restoring(&harness, sidebar, within, card_index)?;
                settled_rows = Some(walked.rows);
                settled_sessions = Some(walked.sessions);
                settled_subjects = Some(walked.subjects);
                settled_ms = Some(u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
            }
            Observe::Progress => {
                harness.wait_for_within(
                    "the stand-in to have read the whole estate (every drawn row's first read)",
                    within,
                    |_| {
                        Ok(standin_consumed(&home)
                            .filter(|c| *c >= estate_bytes)
                            .map(|_| ()))
                    },
                )?;
                settled_ms = Some(u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
            }
        }
    }
    let cold = WindowResult {
        name: "cold",
        seconds: began.elapsed().as_secs_f64(),
        delta: read_counters(pid)?.since(&cold_start),
    };

    let still_for = (config.run / 4).max(Duration::from_secs(1));
    let mut windows = vec![cold];
    let witness = read_witness::ReadWitness::over(&harness.claude_home().join("projects"))?;
    let mut still_touched = None;
    windows.push(window(pid, "still", || {
        let ((), touched) = witness.during(|| {
            std::thread::sleep(still_for);
            Ok(())
        })?;
        still_touched = Some(touched);
        Ok(())
    })?);
    let (mut appended_bytes, mut append_observed_ms) = (None, None);
    if let Some(path) = &append_to {
        if binary.cockpit {
            open_overlay(&harness, sidebar)?;
        }
        let record = appended_record(&session);
        windows.push(window(pid, "append", || {
            let began = Instant::now();
            let mut file = fs::OpenOptions::new().append(true).open(path)?;
            file.write_all(record.as_bytes())?;
            appended_bytes = Some(record.len() as u64);
            match binary.observe {
                Observe::Ledger => {
                    let want = covered_bytes.unwrap_or(0) + record.len() as u64;
                    harness.wait_for_within(
                        "the appended record in the selected Session's current ledger reading",
                        within,
                        |h| {
                            Ok(ledger_current(&h.read_info(sidebar)?)
                                .filter(|(_, bytes)| *bytes == want))
                        },
                    )?;
                }
                Observe::Progress => {
                    let want = estate_bytes + record.len() as u64;
                    harness.wait_for_within(
                        "the stand-in to have read the appended record",
                        within,
                        |_| Ok(standin_consumed(&home).filter(|c| *c >= want).map(|_| ())),
                    )?;
                }
            }
            append_observed_ms =
                Some(u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX));
            Ok(())
        })?);
        if binary.cockpit {
            close_overlay(&harness, sidebar)?;
        }
    }
    // The input window: alternating `I` and `esc`, each answered by the frame that shows it.
    let remaining = config
        .run
        .saturating_sub(began.elapsed())
        .max(Duration::from_secs(3));
    let every = (remaining / 3).min(Duration::from_secs(5));
    let (mut latencies, mut unanswered, mut probes) = (Vec::new(), 0_usize, 0_usize);
    windows.push(window(pid, "input", || {
        let began = Instant::now();
        while began.elapsed() < remaining {
            std::thread::sleep(every);
            probes += 1;
            let sent = Instant::now();
            harness.send(sidebar, "I")?;
            let mut answered = false;
            while sent.elapsed() < ANSWER_WITHIN {
                if overlay_drawn(&harness.text(sidebar)?) {
                    latencies.push(u64::try_from(sent.elapsed().as_millis()).unwrap_or(u64::MAX));
                    answered = true;
                    break;
                }
            }
            if !answered {
                unanswered += 1;
            }
            // Close it again (a deaf program ignores that too).
            harness.send(sidebar, "\u{1b}")?;
            let closing = Instant::now();
            while closing.elapsed() < ANSWER_WITHIN {
                if !overlay_drawn(&harness.text(sidebar)?) {
                    break;
                }
            }
        }
        Ok(())
    })?);
    let env_report = fs::read_to_string(
        harness
            .claude_home()
            .parent()
            .context("the harness's home")?
            .join("standin-env.txt"),
    )
    .ok();
    let _ = harness.cli(&["kill-pane", "--pane-id", &sidebar.to_string()]);

    let trace_text = fs::read_to_string(&trace).unwrap_or_default();
    let mut gathers: Vec<f64> = trace_text
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|record| record.get("gather_ms").and_then(serde_json::Value::as_f64))
        .collect();
    Ok(RunResult {
        which: binary.which,
        run,
        windows,
        estate_bytes,
        appended_bytes,
        target: matches!(config.estate, Estate::Fixtures).then_some(session),
        ledger_ready_ms,
        append_observed_ms,
        latencies_ms: latencies,
        probes,
        unanswered,
        trace_lines: trace_text.lines().count(),
        gather_ms_median: median(&mut gathers),
        env_report,
        settled_ms,
        settled_rows,
        settled_sessions,
        settled_subjects,
        cockpit: binary.cockpit,
        still_touched,
    })
}

/// How many times the estate's transcripts the process read in `name` (its `rchar`).
#[expect(clippy::cast_precision_loss, reason = "byte counts far below 2^52")]
fn rchar_factor(result: &RunResult, name: &str) -> Option<f64> {
    let window = result.window(name)?;
    (result.estate_bytes > 0).then(|| window.delta.rchar as f64 / result.estate_bytes as f64)
}

/// The bytes a stand-in says it has consumed (`consumed=<n>` in `$HOME/standin-progress.txt`).
fn standin_consumed(home: &Path) -> Option<u64> {
    fs::read_to_string(home.join("standin-progress.txt"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("consumed="))?
        .trim()
        .parse()
        .ok()
}

#[expect(
    clippy::cast_precision_loss,
    reason = "tick, byte and second counts far below 2^52"
)]
fn publish(config: &Config, results: &[RunResult], ticks: u64) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "desk_comparison: baseline {}, candidate {}, estate {:?}, {} runs × {} s",
        config.baseline.display(),
        config.candidate.display(),
        config.estate,
        RUNS,
        config.run.as_secs()
    );
    let _ = writeln!(
        out,
        "black-box, per window: process cpu% / rchar / read_bytes / syscr from /proc/<pid>; the per-path \
         read categories (cold / appended / verification, catalog, other) are the in-process table below"
    );
    let _ = writeln!(
        out,
        "binary     run window    secs   cpu%     rchar  read_bytes   syscr"
    );
    for r in results {
        for w in &r.windows {
            let d = &w.delta;
            let cpu = d.cpu_ticks as f64 / ticks as f64 / w.seconds.max(f64::EPSILON) * 100.0;
            let _ = writeln!(
                out,
                "{:<9} {:>4} {:<7} {:>7.1} {:>6.3} {:>9} {:>11} {:>7}",
                r.which, r.run, w.name, w.seconds, cpu, d.rchar, d.read_bytes, d.syscr,
            );
        }
        let _ = writeln!(
            out,
            "{:<9} {:>4} input: P95 {} ms over {} probe(s), {} unanswered; trace {} line(s), median gather {} ms; estate {} bytes{}{}; ledger ready {} ms; first reads of every drawn row settled {} ms ({} row(s) visited); append observed {} ms",
            r.which,
            r.run,
            r.input_p95_ms().map_or("-".to_owned(), |v| v.to_string()),
            r.probes,
            r.unanswered,
            r.trace_lines,
            r.gather_ms_median
                .map_or("-".to_owned(), |v| format!("{v:.1}")),
            r.estate_bytes,
            r.appended_bytes
                .map_or(String::new(), |b| format!(", appended {b} bytes")),
            r.target
                .as_ref()
                .map_or(String::new(), |t| format!(", target {t}")),
            r.ledger_ready_ms.map_or("-".to_owned(), |v| v.to_string()),
            r.settled_ms.map_or("-".to_owned(), |v| v.to_string()),
            r.settled_rows.map_or("-".to_owned(), |v| v.to_string()),
            r.append_observed_ms
                .map_or("-".to_owned(), |v| v.to_string()),
        );
        let _ = writeln!(
            out,
            "{:<9} {:>4} still window, estate transcripts opened or read (kernel file watch): {}",
            r.which,
            r.run,
            r.still_touched.as_ref().map_or_else(
                || "not watched".to_owned(),
                |t| if t.total() == 0 {
                    "none".to_owned()
                } else {
                    format!("{} — {}", t.total(), t.describe())
                }
            ),
        );
    }
    let medians = |which: &str, pick: &dyn Fn(&RunResult) -> Option<f64>| {
        let mut values: Vec<f64> = results
            .iter()
            .filter(|r| r.which == which)
            .filter_map(pick)
            .collect();
        median(&mut values)
    };
    let line =
        |out: &mut String, label: &str, pick: &dyn Fn(&RunResult) -> Option<f64>, note: &str| {
            let (b, c) = (medians("baseline", pick), medians("candidate", pick));
            let show = |v: Option<f64>| v.map_or("-".to_owned(), |v| format!("{v:.3}"));
            let delta = match (b, c) {
                (Some(b), Some(c)) => format!("{:+.3}", c - b),
                _ => "-".to_owned(),
            };
            let _ = writeln!(
                out,
                "median {label}: baseline {}, candidate {} (Δ {delta}){note}",
                show(b),
                show(c)
            );
        };
    let field = |name: &'static str, pick: fn(&Delta) -> u64| {
        move |r: &RunResult| r.window(name).map(|w| pick(&w.delta) as f64)
    };
    line(
        &mut out,
        "cold-window process rchar",
        &field("cold", |d| d.rchar),
        "",
    );
    line(
        &mut out,
        "cold-window process read_bytes (storage)",
        &field("cold", |d| d.read_bytes),
        "",
    );
    line(
        &mut out,
        "still-window process rchar (nothing was touched)",
        &field("still", |d| d.rchar),
        "; final limit: no re-read of the estate while still — judged on the kernel's file watch for every program (its opens and reads of the estate's transcripts, printed per run above) and on this whole-process figure too for a stand-in, whose every read is the estate's; a cockpit's own process-table scan moves this figure by more than the estate (D-7)",
    );
    line(
        &mut out,
        "append-window process rchar",
        &field("append", |d| d.rchar),
        "; compare the appended bytes printed per run",
    );
    line(
        &mut out,
        "append-window process rchar beyond the appended bytes",
        &|r| {
            let read = r.window("append")?.delta.rchar;
            Some(read.saturating_sub(r.appended_bytes?) as f64)
        },
        "",
    );
    line(
        &mut out,
        "ledger ready (ms from the pid to the selected Session's current reading)",
        &|r| r.ledger_ready_ms.map(|v| v as f64),
        "",
    );
    line(
        &mut out,
        "append observed (ms from the append to the observation that it was seen)",
        &|r| r.append_observed_ms.map(|v| v as f64),
        "",
    );
    line(
        &mut out,
        "still-window process cpu%",
        &|r| {
            r.window("still").map(|w| {
                w.delta.cpu_ticks as f64 / ticks as f64 / w.seconds.max(f64::EPSILON) * 100.0
            })
        },
        "; final limit +0.20 points over baseline (I34), enforced by limit_violations",
    );
    let worst_p95 = results
        .iter()
        .filter(|r| r.which == "candidate")
        .filter_map(RunResult::input_p95_ms)
        .max();
    let _ = writeln!(
        out,
        "candidate worst input P95: {} ms (final limit 100 ms, enforced by limit_violations); unanswered keys: baseline {}, candidate {}",
        worst_p95.map_or("-".to_owned(), |v| v.to_string()),
        results
            .iter()
            .filter(|r| r.which == "baseline")
            .map(|r| r.unanswered)
            .sum::<usize>(),
        results
            .iter()
            .filter(|r| r.which == "candidate")
            .map(|r| r.unanswered)
            .sum::<usize>(),
    );
    let _ = writeln!(
        out,
        "frames and wakes: not recorded by desk_comparison; desk_comparison_motion records them"
    );
    out
}

/// What the in-process side measured (ADR-0050): the real Claude reader and the
/// real lane driver, read-only, through a counting `SourceFs`.
struct InProcess {
    cold: WindowReads,
    /// A renewed demand over unchanged sources.
    renewal: WindowReads,
    /// A heard change whose bytes did not change: the refresh's bounded verification.
    refresh: WindowReads,
    /// The appended record's bytes and the window it cost (hermetic estate only).
    append: Option<(u64, WindowReads)>,
    /// The process's own `rchar` around the real adapter's `observe`, nothing else reading. (Other
    /// threads of a test binary could add to it; an ignored desk run has none.)
    catalog_rchar: u64,
}

fn measure_in_process(
    claude_home: &Path,
    laid: Option<&BTreeMap<String, PathBuf>>,
) -> Result<InProcess> {
    let targets = targets_under(claude_home);
    let (selected, selected_target) = targets
        .first()
        .context("the estate holds no Claude Code transcript to read")?
        .clone();
    let all: Vec<_> = targets.iter().map(|(_, t)| t.clone()).collect();
    let mut probe = Probe::claude(claude_home, CountingFs::new());
    probe.demand(&all);
    let cold = probe.run()?;
    let demanded: Vec<SessionId> = all.iter().map(|t| t.card.session.clone()).collect();
    require_read("Claude Code cold", &cold, &demanded)?;
    probe.demand(&all);
    let renewal = probe.run()?;
    probe.dirty(&selected_target.card);
    let refresh = probe.run()?;
    let append = match laid.and_then(|laid| laid.get(&selected)) {
        Some(path) => {
            let record = appended_record(&selected);
            fs::OpenOptions::new()
                .append(true)
                .open(path)?
                .write_all(record.as_bytes())?;
            probe.dirty(&selected_target.card);
            Some((record.len() as u64, probe.run()?))
        }
        None => None,
    };
    let events = tempfile::tempdir()?;
    let adapter = ClaudeCode::new(
        claude_home.to_path_buf(),
        PathBuf::from("agentlemancer-not-run"),
        events.path().to_path_buf(),
    );
    let before = read_counters(std::process::id())?.rchar;
    let _ = adapter.observe(Timestamp::new(0));
    let catalog_rchar = read_counters(std::process::id())?
        .rchar
        .saturating_sub(before);
    Ok(InProcess {
        cold,
        renewal,
        refresh,
        append,
        catalog_rchar,
    })
}

impl InProcess {
    fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&self.cold.render("cold"));
        out.push_str(&self.renewal.render("renewal"));
        out.push_str(&self.refresh.render("refresh"));
        match &self.append {
            Some((bytes, window)) => {
                let _ = writeln!(out, "in-process append: {bytes} bytes appended");
                out.push_str(&window.render("append"));
            }
            None => {
                let _ = writeln!(
                    out,
                    "in-process append: skipped (personal estate is never written)"
                );
            }
        }
        let _ = writeln!(
            out,
            "in-process catalog: {} bytes (the process's own rchar around the real adapter's `observe`, nothing else reading)",
            self.catalog_rchar
        );
        out
    }
}

/// The comparison itself: `RUNS` alternating runs of the configured baseline and the configured
/// candidate (ADR-0050; each result labelled by the executable that was run).
fn compare<T>(
    config: &Config,
    mut run_once: impl FnMut(&Binary, usize, &Config) -> Result<T>,
) -> Result<Vec<T>> {
    let baseline = Binary {
        which: "baseline",
        path: config.baseline.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let candidate = Binary {
        which: "candidate",
        path: config.candidate.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let mut results = Vec::new();
    for run in 1..=RUNS {
        results.push(run_once(&baseline, run, config)?);
        results.push(run_once(&candidate, run, config)?);
    }
    Ok(results)
}

/// The configuration of the gauge's calibration: the **baseline binary in both seats**, the same estate, settle and
/// length (Arc 22 slice 4's desk, ruling OP-14, ADR-0050).
fn calibration_config(config: &Config) -> Config {
    Config {
        candidate: config.baseline.clone(),
        ..config.clone()
    }
}

/// The gauge measured against itself: [`compare`] over [`calibration_config`], judged by [`limit_violations`] with no
/// in-process table (a calibration compares the two seats' cockpits, nothing else). A gauge that finds a binary
/// slower than itself — the idle CPU of the two seats differing by more than +0.20 points of one core — is not a
/// gauge, and no verdict it gives of a candidate stands. Empty when it passes; every miss named otherwise.
#[cfg(feature = "desk-checks")]
fn calibration(config: &Config, ticks: u64) -> Result<Vec<String>> {
    let results = compare(&calibration_config(config), run_once)?;
    Ok(limit_violations(&results, ticks, None, None))
}

#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature): needs $AGENTLEMANCER_E2E_BASELINE_BIN, \
            $AGENTLEMANCER_E2E_CANDIDATE_BIN and a real wezterm; three 60 s runs of each"]
fn desk_comparison() -> Result<()> {
    let config = config_from(&|name| std::env::var_os(name))?;
    let ticks = clock_ticks_per_second()?;
    read_counters(std::process::id())?;
    // The verdict depends on the instrument passing against itself (OP-14): the baseline in both seats, first.
    let uncalibrated = calibration(&config, ticks)?;
    if !uncalibrated.is_empty() {
        bail!(
            "desk_comparison: the instrument missed its own calibration — the verdict is withheld:\n{}",
            uncalibrated.join("\n")
        );
    }
    let results = compare(&config, run_once)?;
    println!("{}", publish(&config, &results, ticks));
    let (claude, others) = in_process(&config)?;
    println!("{}{}", claude.render(), others.render());
    // The final limits are enforced, every miss named.
    let missed = limit_violations(&results, ticks, Some(&claude), Some(&others));
    if !missed.is_empty() {
        bail!(
            "desk_comparison: the final limits are missed:\n{}",
            missed.join("\n")
        );
    }
    println!("desk_comparison: every final limit met");
    Ok(())
}

/// The standing control of the gauge (OP-14): the baseline binary in both seats must meet every limit the gauge
/// judges. The desk's first run of the fixed instrument; `desk_comparison` runs the same calibration first.
#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature): needs $AGENTLEMANCER_E2E_BASELINE_BIN and a real wezterm; three 60 s runs of each seat"]
fn desk_calibration_the_gauge_passes_a_binary_against_itself() -> Result<()> {
    let config = calibration_config_from_env(&|name| std::env::var_os(name))?;
    let ticks = clock_ticks_per_second()?;
    read_counters(std::process::id())?;
    let missed = calibration(&config, ticks)?;
    if !missed.is_empty() {
        bail!(
            "the gauge fails a binary against itself — its verdicts are not trusted:\n{}",
            missed.join("\n")
        );
    }
    println!("desk_calibration: the baseline against itself meets every limit");
    Ok(())
}

/// What the in-process side measured for omp and opencode (Arc 20 slice 3, ADR-0050): the real
/// omp reader through the counting source (its model cache and models file counted beside it by the
/// thread's own `rchar`), and the real opencode reader's database, WAL and side files counted by
/// that same thread `rchar` (`SQLite` does not read through `SourceFs`, and no tracer exists, so a
/// path's share of those reads is found by exclusion, `Probe::attribute_outside`).
struct Others {
    /// omp's windows, when the estate holds omp Sessions.
    omp: Option<OmpWindows>,
    /// opencode's windows, when the estate holds its database.
    opencode: Option<OpencodeWindows>,
}

struct OmpWindows {
    /// The Sessions demanded.
    demanded: u64,
    /// The writable copy of the omp folder the windows below read (I30: one situation).
    measured: PathBuf,
    cold: WindowReads,
    renewal: WindowReads,
    refresh: WindowReads,
    append: Option<(u64, WindowReads)>,
    /// omp's models file and model cache with their side files, by exclusion (ADR-0050).
    by_path: Vec<Attributed>,
    /// The models file's size: what excluding it may move in the cache's reads (I30).
    allowance: u64,
    /// The scratch folder holding `measured`, alive while the windows are judged.
    _copy: tempfile::TempDir,
}

/// opencode's measured windows over the estate's database, and the controlled same-stamp mutation.
struct OpencodeWindows {
    /// Every Session of the database, most recently updated first (the selected one).
    demanded: Vec<SessionId>,
    /// The database file, its WAL and its `-shm` as they were laid, in bytes.
    database_set_bytes: u64,
    /// The regular files directly in opencode's config and cache folders, in bytes.
    side_bytes: u64,
    cold: WindowReads,
    /// A renewed demand over an unchanged database: nothing may be read.
    renewal: WindowReads,
    /// A heard change whose rows did not change: one Session's rows once, never the database again.
    refresh: WindowReads,
    mutation: MutationProbe,
    /// The database, its WAL and `-shm`, the config files and the catalog, by exclusion
    /// (ADR-0050): each path's share of the windows above.
    by_path: Vec<Attributed>,
    /// The writable copy of the data folder the windows above read (I30: one situation).
    measured: PathBuf,
    /// The config files' size: what excluding one may move in the catalog's reads (I30).
    allowance: u64,
    /// The scratch folder holding the copies, alive while the windows are judged.
    _copy: tempfile::TempDir,
}

/// A same-stamp mutation of a row (`time_updated` untouched, M7): what the reader said before, what
/// it said after the lane heard the change, and what a reader with no memory says of the mutated
/// database.
struct MutationProbe {
    before: String,
    after: String,
    fresh: String,
    /// What the refresh after the mutation read outside the counting source.
    reread_bytes: u64,
}

impl MutationProbe {
    /// The mutation is seen when the lane's reading moved to the memory-less reader's.
    fn seen(&self) -> bool {
        self.after == self.fresh && self.after != self.before
    }
}

/// What a quiet window may read outside the counting source: the thread counter's own rounding.
const QUIET_SLACK_BYTES: u64 = 64;

/// One row per path of the side-file set: its share of each window, by exclusion.
fn render_by_path(out: &mut String, label: &str, by_path: &[Attributed]) {
    for a in by_path {
        let _ = writeln!(
            out,
            "in-process {label} by exclusion {:<60} cold {:>10} renewal {:>6} refresh {:>10} (size {})",
            a.path.display(),
            a.cold,
            a.renewal,
            a.refresh,
            a.size
        );
    }
}

impl Others {
    fn render(&self) -> String {
        let mut out = String::new();
        match &self.omp {
            Some(omp) => {
                out.push_str(&omp.cold.render("omp cold"));
                out.push_str(&omp.renewal.render("omp renewal"));
                out.push_str(&omp.refresh.render("omp refresh"));
                let _ = writeln!(
                    out,
                    "in-process omp refresh verification {} bytes (the bounded check: P2 proved for \
                     omp by L3.5)",
                    omp.refresh.total().verification
                );
                render_by_path(&mut out, "omp", &omp.by_path);
                render_whole(
                    &mut out,
                    "omp",
                    &omp.measured,
                    [&omp.cold, &omp.renewal, &omp.refresh],
                    &omp.by_path,
                    (omp.allowance, "models.yml"),
                );
                match &omp.append {
                    Some((bytes, window)) => {
                        let _ = writeln!(out, "in-process omp append: {bytes} bytes appended");
                        out.push_str(&window.render("omp append"));
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "in-process omp append: skipped (personal estate is never written)"
                        );
                    }
                }
            }
            None => {
                let _ = writeln!(out, "in-process omp: no omp Sessions in the estate");
            }
        }
        match &self.opencode {
            Some(oc) => {
                let _ = writeln!(
                    out,
                    "in-process opencode: {} Session(s); database+wal+shm {} bytes, side files {} bytes \
                     (SQLite's reads are attributed to a path by exclusion: no tracer exists)",
                    oc.demanded.len(),
                    oc.database_set_bytes,
                    oc.side_bytes
                );
                out.push_str(&oc.cold.render("oc cold"));
                out.push_str(&oc.renewal.render("oc renewal"));
                out.push_str(&oc.refresh.render("oc refresh"));
                render_by_path(&mut out, "opencode", &oc.by_path);
                render_whole(
                    &mut out,
                    "opencode",
                    &oc.measured,
                    [&oc.cold, &oc.renewal, &oc.refresh],
                    &oc.by_path,
                    (oc.allowance, "the config files"),
                );
                let _ = writeln!(
                    out,
                    "in-process opencode same-stamp mutation (committed cut): before {} after {} \
                     fresh reader {} ({}); the refresh read {} bytes",
                    oc.mutation.before,
                    oc.mutation.after,
                    oc.mutation.fresh,
                    if oc.mutation.seen() { "seen" } else { "MISSED" },
                    oc.mutation.reread_bytes
                );
            }
            None => {
                let _ = writeln!(
                    out,
                    "in-process opencode: no opencode database in the estate"
                );
            }
        }
        out
    }
}

/// The path of omp Session `id` under `agent_dir` (depth 2), if any.
fn omp_file(agent_dir: &Path, id: &str) -> Option<PathBuf> {
    let suffix = format!("_{id}.jsonl");
    fs::read_dir(agent_dir.join("sessions"))
        .ok()?
        .flatten()
        .filter_map(|slug| fs::read_dir(slug.path()).ok())
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.to_string_lossy().ends_with(&suffix))
}

/// Every Session of the opencode database under `roots`, most recently updated first, as lane
/// targets. The database is opened read-only, as the reader opens it.
fn opencode_targets(roots: &OpencodeLedgerRoots) -> Result<Vec<LedgerTarget>> {
    let db = roots.data_dir.join("opencode.db");
    let conn =
        rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {} read-only", db.display()))?;
    let mut statement = conn.prepare("SELECT id FROM session ORDER BY time_updated DESC, id")?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<String>, _>>()?;
    Ok(ids
        .into_iter()
        .map(|id| LedgerTarget {
            card: CardId {
                harness: HarnessKind::Opencode,
                session: SessionId::new(id),
            },
            folder: PathBuf::from("/"),
        })
        .collect())
}

fn file_len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| m.len())
}

/// The sizes of the regular files directly in `dir`.
fn folder_bytes(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| file_len(&e.path()))
        .sum()
}

/// A reader driven to `Complete` with no memory of an earlier one.
fn read_whole(reader: &mut dyn LedgerReader, target: &LedgerTarget) -> Result<LedgerReading> {
    let request = LedgerRequest {
        session: target.card.session.clone(),
        folder: target.folder.clone(),
        budget: ReadBudget::new(LEDGER_CHUNK_BYTES),
    };
    for _ in 0..4096 {
        match reader
            .read(&request)
            .map_err(|e| anyhow!("reading {}: {e:?}", target.card.session.as_str()))?
        {
            LedgerStep::Complete { reading, .. } => return Ok(*reading),
            LedgerStep::InProgress { .. } => {}
        }
    }
    bail!("{} never completed", target.card.session.as_str())
}

/// The facts a same-stamp mutation moves, as one comparable string.
fn mutable_facts(reading: &LedgerReading) -> String {
    format!(
        "output {:?} tool calls {:?}",
        reading.facts.output.fact, reading.facts.tool_calls.fact
    )
}

/// Fails by name when `window` did not complete every Session of `demanded`, or any read failed.
fn require_read(label: &str, window: &WindowReads, demanded: &[SessionId]) -> Result<()> {
    if let Some((session, error)) = window.failed.first() {
        bail!(
            "{label}: reading {} failed ({error}): the Session was not measured",
            session.as_str()
        );
    }
    let missing = window.missing(demanded);
    if !missing.is_empty() {
        bail!(
            "{label}: {} of {} demanded Session(s) never completed (first {}): nothing was measured",
            missing.len(),
            demanded.len(),
            missing[0].as_str()
        );
    }
    Ok(())
}

/// The copies of `dirs` (in their order) under `scratch`, made as the attribution makes its own
/// (I30 "like with like"): `measured-<i>`.
fn estate_copy(scratch: &Path, dirs: &[PathBuf]) -> Result<Vec<PathBuf>> {
    dirs.iter()
        .enumerate()
        .map(|(index, dir)| {
            let copy = scratch.join(format!("measured-{index}"));
            copy_tree(dir, &copy)?;
            Ok(copy)
        })
        .collect()
}

/// Fails the measurement by name when a demanded Session's model window could not be looked up
/// because the model cache could not be read or parsed (I30): unknown windows measure a
/// path the product does not take, so the run is not a measurement.
fn require_windows<R: LedgerReader>(
    label: &str,
    probe: &Probe<R>,
    demanded: &[SessionId],
) -> Result<()> {
    use agentlemancer_core::ledger::WindowMiss;
    for session in demanded {
        let Some(reading) = probe.reading(session) else {
            continue;
        };
        if let Some(miss @ (WindowMiss::CatalogUnreadable(_) | WindowMiss::CatalogMalformed(_))) =
            &reading.facts.window_miss
        {
            bail!(
                "broken estate: {label}: the model window of Session {} could not be looked up ({}): \
                 the measurement would not read what the product reads, so nothing was measured \
                 (keep the model cache readable: copy it with its -wal and -shm)",
                session.as_str(),
                agentlemancer_core::ledger::words::window_miss_words(miss)
            );
        }
    }
    Ok(())
}

/// opencode's windows over a writable copy of `roots`' folders, read by the reader `make` builds,
/// the per-path attribution against that run, and the controlled same-stamp mutation on the
/// committed cut (a personal estate is never written, so the mutation is always the cut's, laid in a
/// scratch folder). `None` when the estate holds no database.
fn measure_opencode<R: LedgerReader>(
    roots: &OpencodeLedgerRoots,
    make: &dyn Fn(OpencodeLedgerRoots) -> R,
) -> Result<Option<OpencodeWindows>> {
    let db = roots.data_dir.join("opencode.db");
    if !db.is_file() {
        return Ok(None);
    }
    let dirs = [
        roots.data_dir.clone(),
        roots.config_dir.clone(),
        roots.cache_dir.clone(),
    ];
    let copy = tempfile::tempdir()?;
    let copies = estate_copy(copy.path(), &dirs)?;
    let roots_over = |copies: &[PathBuf]| OpencodeLedgerRoots {
        data_dir: copies[0].clone(),
        config_dir: copies[1].clone(),
        cache_dir: copies[2].clone(),
        ..roots.clone()
    };
    let measured_roots = roots_over(&copies);
    let targets = opencode_targets(&measured_roots)?;
    let demanded: Vec<SessionId> = targets.iter().map(|t| t.card.session.clone()).collect();
    let selected = targets
        .first()
        .context("the opencode database holds no Session to read")?
        .clone();
    let database_set_bytes = file_len(&db)
        + file_len(&roots.data_dir.join("opencode.db-wal"))
        + file_len(&roots.data_dir.join("opencode.db-shm"));
    let side_bytes = folder_bytes(&roots.config_dir) + folder_bytes(&roots.cache_dir);
    let mut probe = Probe::with(make(measured_roots), CountingFs::new()).reading_outside_fs();
    probe.demand(&targets);
    let cold = probe.run()?;
    require_read("opencode cold", &cold, &demanded)?;
    require_windows("opencode cold", &probe, &demanded)?;
    probe.demand(&targets);
    let renewal = probe.run()?;
    probe.dirty(&selected.card);
    let refresh = probe.run()?;
    require_read("opencode refresh", &refresh, &demanded[..1])?;
    let by_path = Probe::attribute_outside(
        &dirs,
        &opencode_side_files(roots),
        &targets,
        [cold.outside_fs, renewal.outside_fs, refresh.outside_fs],
        &|copies: &[PathBuf]| {
            Probe::with(make(roots_over(copies)), CountingFs::new()).reading_outside_fs()
        },
    )?;
    Ok(Some(OpencodeWindows {
        demanded,
        database_set_bytes,
        side_bytes,
        cold,
        renewal,
        refresh,
        mutation: mutation_probe(make)?,
        by_path,
        measured: copies[0].clone(),
        allowance: folder_bytes(&roots.config_dir),
        _copy: copy,
    }))
}

/// Every path opencode's reader may read outside the counting source that exists: the database, its
/// WAL and `-shm`, the regular files directly in the config and cache folders (its config and the
/// models catalog).
fn opencode_side_files(roots: &OpencodeLedgerRoots) -> Vec<PathBuf> {
    let db = roots.data_dir.join("opencode.db");
    let mut out: Vec<PathBuf> = [
        db.clone(),
        roots.data_dir.join("opencode.db-wal"),
        roots.data_dir.join("opencode.db-shm"),
    ]
    .into_iter()
    .filter(|path| path.is_file())
    .collect();
    for dir in [&roots.config_dir, &roots.cache_dir] {
        let mut files: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.path())
            .collect();
        files.sort();
        out.extend(files);
    }
    out
}

/// omp's models file and model cache with their side files that exist.
fn omp_side_files(agent_dir: &Path) -> Vec<PathBuf> {
    [
        "models.yml",
        "models.db",
        "models.db-wal",
        "models.db-journal",
    ]
    .iter()
    .map(|name| agent_dir.join(name))
    .filter(|path| path.is_file())
    .collect()
}

/// A same-stamp mutation on the committed cut: `LOCAL`'s `tokens_output` raised at an unchanged
/// `time_updated` by a real `SQLite` writer, the change announced as the watcher would, and the lane's
/// reading compared with a reader that has no memory (M7: a cursor on `time_updated` would miss it).
fn mutation_probe<R: LedgerReader>(
    make: &dyn Fn(OpencodeLedgerRoots) -> R,
) -> Result<MutationProbe> {
    let scratch = tempfile::tempdir()?;
    let roots = opencode_roots(
        &scratch.path().join("home"),
        &scratch.path().join("xdg-data"),
        &scratch.path().join("xdg-config"),
    );
    lay_opencode(&roots, &scratch.path().join("work"))?;
    let target = LedgerTarget {
        card: CardId {
            harness: HarnessKind::Opencode,
            session: SessionId::new(OC_LOCAL.to_owned()),
        },
        folder: PathBuf::from("/"),
    };
    let session = [target.card.session.clone()];
    let mut probe = Probe::with(make(roots.clone()), CountingFs::new()).reading_outside_fs();
    probe.demand(std::slice::from_ref(&target));
    require_read("opencode mutation, cold", &probe.run()?, &session)?;
    let before = mutable_facts(
        &probe
            .reading(&session[0])
            .context("the cold read left no reading")?,
    );
    let changed = rusqlite::Connection::open(roots.data_dir.join("opencode.db"))?.execute(
        "UPDATE session SET tokens_output = tokens_output + 68 WHERE id = ?1",
        [OC_LOCAL],
    )?;
    if changed != 1 {
        bail!("the same-stamp mutation changed {changed} rows, not one");
    }
    probe.dirty(&target.card);
    let window = probe.run()?;
    require_read("opencode mutation, refresh", &window, &session)?;
    let after = mutable_facts(
        &probe
            .reading(&session[0])
            .context("the refresh left no reading")?,
    );
    let fresh = mutable_facts(&read_whole(
        &mut OpencodeLedgerReader::new(roots.clone()),
        &target,
    )?);
    Ok(MutationProbe {
        before,
        after,
        fresh,
        reread_bytes: window.outside_fs,
    })
}

/// omp's windows over `agent_dir`, by the probe `build` makes over a given agent dir (the real
/// reader, or a stand-in), and the per-path attribution of its models file and model cache. `None`
/// when the estate holds no omp Session.
fn measure_omp<R: LedgerReader>(
    agent_dir: &Path,
    append: bool,
    build: &dyn Fn(&Path) -> Probe<R>,
) -> Result<Option<OmpWindows>> {
    let targets = omp_targets_under(agent_dir);
    let Some((selected, selected_target)) = targets.first() else {
        return Ok(None);
    };
    let all: Vec<_> = targets.iter().map(|(_, t)| t.clone()).collect();
    let demanded: Vec<SessionId> = all.iter().map(|t| t.card.session.clone()).collect();
    // I30 "like with like": the windows run on a writable copy; the estate is only read.
    let copy = tempfile::tempdir()?;
    let measured = estate_copy(copy.path(), &[agent_dir.to_path_buf()])?.remove(0);
    let mut probe = build(&measured);
    probe.demand(&all);
    let cold = probe.run()?;
    require_read("omp cold", &cold, &demanded)?;
    require_windows("omp cold", &probe, &demanded)?;
    probe.demand(&all);
    let renewal = probe.run()?;
    probe.dirty(&selected_target.card);
    let refresh = probe.run()?;
    require_read("omp refresh", &refresh, &demanded[..1])?;
    let by_path = Probe::attribute_outside(
        &[agent_dir.to_path_buf()],
        &omp_side_files(agent_dir),
        &all,
        [cold.outside_fs, renewal.outside_fs, refresh.outside_fs],
        &|copies: &[PathBuf]| build(&copies[0]),
    )?;
    let appended = match (append, omp_file(&measured, selected)) {
        (true, Some(path)) => {
            // Constructed: one human prompt in omp 18.13's shape.
            let record = format!(
                "{}\n",
                serde_json::json!({"type": "message", "id": "d35c0001", "parentId":
                    null, "timestamp": "2026-10-29T00:00:00.000Z", "message": {"role":
                    "user", "content": [{"type": "text", "text": "desk"}], "attribution":
                    "user", "timestamp": 1_793_232_000_000_u64}})
            );
            fs::OpenOptions::new()
                .append(true)
                .open(path)?
                .write_all(record.as_bytes())?;
            probe.dirty(&selected_target.card);
            let window = probe.run()?;
            require_read("omp append", &window, &demanded[..1])?;
            Some((record.len() as u64, window))
        }
        _ => None,
    };
    Ok(Some(OmpWindows {
        demanded: demanded.len() as u64,
        measured,
        cold,
        renewal,
        refresh,
        append: appended,
        by_path,
        allowance: file_len(&agent_dir.join("models.yml")),
        _copy: copy,
    }))
}

fn measure_others(
    agent_dir: &Path,
    opencode: &OpencodeLedgerRoots,
    append: bool,
) -> Result<Others> {
    let omp = measure_omp(agent_dir, append, &|dir: &Path| {
        Probe::omp(dir, CountingFs::new())
    })?;
    let opencode = measure_opencode(opencode, &OpencodeLedgerReader::new)?;
    Ok(Others { omp, opencode })
}

/// Both in-process tables for the configured estate: the hermetic fixtures laid in a scratch folder
/// (and appended to there), or the operator's frozen estate read-only.
#[cfg(feature = "desk-checks")]
fn in_process(config: &Config) -> Result<(InProcess, Others)> {
    let scratch = tempfile::tempdir()?;
    let home = scratch.path().join("home");
    let roots = opencode_roots(
        &home,
        &scratch.path().join("xdg-data"),
        &scratch.path().join("xdg-config"),
    );
    match &config.estate {
        Estate::Fixtures => {
            let claude = scratch.path().join("claude");
            let work = scratch.path().join("work");
            let laid = lay_transcripts(&claude, &work)?;
            let agent = scratch.path().join("omp");
            lay_omp(&agent, &work)?;
            lay_opencode(&roots, &work)?;
            Ok((
                measure_in_process(&claude, Some(&laid))?,
                measure_others(&agent, &roots, true)?,
            ))
        }
        Estate::Frozen(dir) => {
            let frozen = OpencodeLedgerRoots {
                data_dir: dir.join("opencode/data"),
                config_dir: dir.join("opencode/config"),
                cache_dir: dir.join("opencode/cache"),
                ..roots
            };
            Ok((
                measure_in_process(&dir.join("claude"), None)?,
                measure_others(&dir.join("omp"), &frozen, false)?,
            ))
        }
    }
}

/// The final limits (the operator's calibration of 2026-10-29) over the black-box runs and
/// the in-process tables; each miss is named by its limit. A limit whose measure is absent (no
/// baseline in a control, no in-process table) is not judged.
fn limit_violations(
    results: &[RunResult],
    ticks: u64,
    claude: Option<&InProcess>,
    others: Option<&Others>,
) -> Vec<String> {
    let mut missed = Vec::new();
    let still_cpu = |r: &RunResult| {
        r.window("still")
            .map(|w| small(w.delta.cpu_ticks) / small(ticks) / w.seconds.max(f64::EPSILON) * 100.0)
    };
    let median_of = |which: &str, pick: &dyn Fn(&RunResult) -> Option<f64>| {
        let mut values: Vec<f64> = results
            .iter()
            .filter(|r| r.which == which)
            .filter_map(pick)
            .collect();
        median(&mut values)
    };
    if let (Some(b), Some(c)) = (
        median_of("baseline", &still_cpu),
        median_of("candidate", &still_cpu),
    ) && c - b > LIMIT_IDLE_CPU_POINTS
    {
        missed.push(format!(
            "idle CPU: candidate {c:.3}% vs baseline {b:.3}% of one core (limit +{LIMIT_IDLE_CPU_POINTS} points)"
        ));
    }
    let still_rchar = |r: &RunResult| r.window("still").map(|w| w.delta.rchar);
    let mut baseline_rchars: Vec<u64> = results
        .iter()
        .filter(|r| r.which == "baseline")
        .filter_map(still_rchar)
        .collect();
    baseline_rchars.sort_unstable();
    let baseline_still = baseline_rchars
        .get(baseline_rchars.len() / 2)
        .copied()
        .unwrap_or(0);
    for r in results.iter().filter(|r| r.which == "candidate") {
        let at = format!("candidate run {}", r.run);
        if r.unanswered > 0 {
            missed.push(format!(
                "input P95: {at}: {} of {} keys unanswered within {ANSWER_WITHIN:?}",
                r.unanswered, r.probes
            ));
        } else if let Some(p95) = r.input_p95_ms()
            && p95 > LIMIT_INPUT_P95_MS
        {
            missed.push(format!(
                "input P95: {at}: {p95} ms (limit {LIMIT_INPUT_P95_MS} ms)"
            ));
        }
        if let Some(ready) = r.ledger_ready_ms
            && ready > LIMIT_READY_BACKFILL_MS
        {
            missed.push(format!(
                "ledger ready (backfill): {at}: {ready} ms (limit {LIMIT_READY_BACKFILL_MS} ms)"
            ));
        }
        if r.target.is_some()
            && r.ledger_ready_ms.is_some()
            && let Some(warm) = r.append_observed_ms
            && warm > LIMIT_READY_WARM_MS
        {
            missed.push(format!(
                "ledger ready (warm): {at}: an append seen after {warm} ms (limit {LIMIT_READY_WARM_MS} ms)"
            ));
        }
        // No re-read while nothing changes. For every program the measure is what the kernel's file watch saw beside it:
        // the estate's transcripts opened or read during the still window (`ReadWitness`), none being the limit. A
        // cockpit's whole-process `rchar` cannot say it: the process-table scan of every tick moves it, 17–20 MB between
        // two seats of one binary against an estate of 13 MB (D-7). The whole-process figure still judges a stand-in,
        // whose every read is the estate's.
        if let Some(touched) = &r.still_touched
            && touched.total() > 0
        {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {at}: the estate's transcripts were opened or read {} time(s) while \
                 still ({})",
                touched.total(),
                touched.describe()
            ));
        }
        if !r.cockpit
            && let Some(still) = still_rchar(r)
            && still.saturating_sub(baseline_still) >= r.estate_bytes
            && r.estate_bytes > 0
        {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {at}: {still} bytes read while still \
                 (baseline {baseline_still}, estate {} bytes)",
                r.estate_bytes
            ));
        }
    }
    let unchanged = |label: &str, window: &WindowReads, missed: &mut Vec<String>| {
        let total = window.total();
        if total.content() + total.verification > 0 {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {label}: a renewed demand read {} new and {} \
                 re-read bytes",
                total.content(),
                total.verification
            ));
        }
    };
    let cold_once = |label: &str, window: &WindowReads, missed: &mut Vec<String>| {
        for (path, tally) in &window.per_path {
            if let Ok(meta) = fs::metadata(path)
                && tally.cold > meta.len()
            {
                missed.push(format!(
                    "no ledger re-read of unchanged bytes: {label}: {} read {} cold bytes of {}",
                    path.display(),
                    tally.cold,
                    meta.len()
                ));
            }
        }
    };
    if let Some(claude) = claude {
        cold_once("Claude Code cold", &claude.cold, &mut missed);
        unchanged("Claude Code renewal", &claude.renewal, &mut missed);
        for (path, tally) in &claude.refresh.per_path {
            if tally.verification > LIMIT_VERIFICATION_BYTES {
                missed.push(format!(
                    "continuity verification: {} re-read {} bytes on a refresh with nothing \
                     appended (limit {LIMIT_VERIFICATION_BYTES} per transcript)",
                    path.display(),
                    tally.verification
                ));
            }
        }
        if let Some((bytes, window)) = &claude.append
            && window.total().content() != *bytes
        {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: Claude Code append: {} new bytes for {bytes} appended",
                window.total().content()
            ));
        }
    }
    if let Some(others) = others {
        match &others.omp {
            None => missed.push(
                "required measurement absent: the estate holds no omp Session, so omp's windows \
                 were not measured (the final limits are judged over all three harnesses)"
                    .to_owned(),
            ),
            Some(omp) => {
                cold_once("omp cold", &omp.cold, &mut missed);
                unchanged("omp renewal", &omp.renewal, &mut missed);
                // Since slice 4 omp is a proved harness (L3.5): its refresh is judged like Claude
                // Code's, per transcript, by the counting source.
                for (path, tally) in &omp.refresh.per_path {
                    if tally.verification > LIMIT_VERIFICATION_BYTES {
                        missed.push(format!(
                            "continuity verification: {} re-read {} bytes on a refresh with nothing \
                             appended (limit {LIMIT_VERIFICATION_BYTES} per transcript)",
                            path.display(),
                            tally.verification
                        ));
                    }
                }
                if omp.renewal.outside_fs > QUIET_SLACK_BYTES {
                    missed.push(format!(
                        "no ledger re-read of unchanged bytes: omp renewal: a renewed demand read {} \
                         bytes of its models file and cache",
                        omp.renewal.outside_fs
                    ));
                }
                missed.extend(attribution_violations(
                    "omp",
                    &omp.by_path,
                    omp.demanded,
                    [
                        omp.cold.outside_fs,
                        omp.renewal.outside_fs,
                        omp.refresh.outside_fs,
                    ],
                    omp.allowance,
                ));
                if let Some((bytes, window)) = &omp.append
                    && window.total().content() != *bytes
                {
                    missed.push(format!(
                        "no ledger re-read of unchanged bytes: omp append: {} new bytes for {bytes} appended",
                        window.total().content()
                    ));
                }
            }
        }
        match &others.opencode {
            None => missed.push(
                "required measurement absent: the estate holds no opencode database, so opencode's \
                 windows were not measured (the final limits are judged over all three harnesses)"
                    .to_owned(),
            ),
            Some(oc) => missed.extend(opencode_violations(oc)),
        }
    }
    missed
}

/// The gates per path (ADR-0050): over what each path of the side-file set was attributed by
/// exclusion, a renewed demand reads at most the counter's own rounding, one heard change with
/// nothing changed reads the path at most once, and the cold window reads it at most once per
/// demanded Session (`SQLite` re-reads pages per query, so the bound is a whole file per Session, not
/// per page). Then the shares against the **copy's whole** — `whole`, the same three windows of the
/// main run on the writable copy the shares were measured against (Arc 20 slice 5b, I30): per-path
/// shares overlap (excluding the models file changes the reader's path through the cache), so
/// their sum may exceed the whole by at most `allowance`, the models file's
/// size, plus the counter's rounding. A harness whose estate holds a side file and no attribution is
/// not judged: the absence is the violation.
fn attribution_violations(
    label: &str,
    by_path: &[Attributed],
    demanded: u64,
    whole: [u64; 3],
    allowance: u64,
) -> Vec<String> {
    let mut missed = Vec::new();
    if by_path.is_empty() {
        missed.push(format!(
            "required measurement absent: {label} has no per-path attribution (nothing it reads \
             outside the counting source was attributed)"
        ));
    }
    for a in by_path {
        let path = a.path.display();
        if a.renewal > QUIET_SLACK_BYTES {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {label} renewal: {path} read {} bytes on a \
                 renewed demand over unchanged sources (limit {QUIET_SLACK_BYTES})",
                a.renewal
            ));
        }
        if a.refresh > a.size {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {label} refresh: {path} read {} bytes on one \
                 heard change with nothing changed, more than its own size ({})",
                a.refresh, a.size
            ));
        }
        if a.cold > a.size.saturating_mul(demanded) {
            missed.push(format!(
                "no ledger re-read of unchanged bytes: {label} cold: {path} read {} bytes for {demanded} \
                 Session(s), more than its size ({}) once each",
                a.cold, a.size
            ));
        }
    }
    let shares: [(&str, u64); 3] = [
        ("cold", by_path.iter().map(|a| a.cold).sum()),
        ("renewal", by_path.iter().map(|a| a.renewal).sum()),
        ("refresh", by_path.iter().map(|a| a.refresh).sum()),
    ];
    for ((window, sum), whole) in shares.into_iter().zip(whole) {
        if sum
            > whole
                .saturating_add(allowance)
                .saturating_add(QUIET_SLACK_BYTES)
        {
            missed.push(format!(
                "per-path attribution: {label} {window}: the paths explain {sum} bytes, more than \
                 the copy's whole {whole} read outside the counting source with the models file \
                 allowance {allowance}"
            ));
        }
    }
    missed
}

/// The published comparison of the shares with the copy's whole (I30): the copy the windows read,
/// and per window the whole, the sum of the shares and the allowance.
fn render_whole(
    out: &mut String,
    label: &str,
    measured: &Path,
    windows: [&WindowReads; 3],
    by_path: &[Attributed],
    (allowance, of): (u64, &str),
) {
    let sums = [
        by_path.iter().map(|a| a.cold).sum::<u64>(),
        by_path.iter().map(|a| a.renewal).sum::<u64>(),
        by_path.iter().map(|a| a.refresh).sum::<u64>(),
    ];
    for ((name, window), sum) in ["cold", "renewal", "refresh"].iter().zip(windows).zip(sums) {
        let _ = writeln!(
            out,
            "in-process {label} {name}: the copy's whole {} bytes outside the counting source, the \
             paths' shares {sum} (allowance {allowance}: {of}); measured on the writable copy {}",
            window.outside_fs,
            measured.display()
        );
    }
}

/// The final limits over opencode's windows (ADR-0050). One *pass* is everything the reader
/// may touch for a Session — the database, its WAL and `-shm`, and the config and catalog files —
/// read once; a reader that needs more than a pass per Session re-read what had not changed.
fn opencode_violations(oc: &OpencodeWindows) -> Vec<String> {
    let mut missed = Vec::new();
    let pass = oc.database_set_bytes + oc.side_bytes;
    if oc.cold.outside_fs == 0 {
        missed.push(
            "opencode cold: no byte was read outside the counting source, so the SQLite reads \
             were not measured"
                .to_owned(),
        );
    }
    let cold_bound = oc.demanded.len() as u64 * pass;
    if oc.cold.outside_fs > cold_bound {
        missed.push(format!(
            "no ledger re-read of unchanged bytes: opencode cold: {} bytes read for {} Session(s), \
             more than one pass ({pass} bytes) each",
            oc.cold.outside_fs,
            oc.demanded.len()
        ));
    }
    if oc.renewal.outside_fs > QUIET_SLACK_BYTES || !oc.renewal.completed.is_empty() {
        missed.push(format!(
            "no ledger re-read of unchanged bytes: opencode renewal: a renewed demand over an \
             unchanged database read {} bytes and {} Session(s)",
            oc.renewal.outside_fs,
            oc.renewal.completed.len()
        ));
    }
    if oc.refresh.outside_fs > pass {
        missed.push(format!(
            "no ledger re-read of unchanged bytes: opencode refresh: one heard change with nothing \
             changed read {} bytes, more than one pass ({pass} bytes)",
            oc.refresh.outside_fs
        ));
    }
    missed.extend(attribution_violations(
        "opencode",
        &oc.by_path,
        oc.demanded.len() as u64,
        [
            oc.cold.outside_fs,
            oc.renewal.outside_fs,
            oc.refresh.outside_fs,
        ],
        oc.allowance,
    ));
    if !oc.mutation.seen() {
        missed.push(format!(
            "missed same-stamp SQLite mutation: the lane read `{}` after the change, a reader with \
             no memory reads `{}` (before: `{}`)",
            oc.mutation.after, oc.mutation.fresh, oc.mutation.before
        ));
    }
    missed
}

#[test]
fn desk_comparison_refuses_a_missing_or_unusable_binary() {
    let none = |_: &str| None;
    let Err(error) = config_from(&none) else {
        panic!("no baseline is a refusal");
    };
    assert!(format!("{error:#}").contains(BASELINE_VAR));
    let scratch = tempfile::tempdir().expect("a temp dir");
    let not_executable = scratch.path().join("agentlemancer");
    fs::write(&not_executable, b"").expect("a file");
    let exe = std::env::current_exe().expect("this test's own binary");
    let given = move |name: &str| match name {
        BASELINE_VAR => Some(exe.clone().into_os_string()),
        CANDIDATE_VAR => Some(not_executable.clone().into_os_string()),
        _ => None,
    };
    let Err(error) = config_from(&given) else {
        panic!("a candidate that is not executable is a refusal");
    };
    let words = format!("{error:#}");
    assert!(
        words.contains(CANDIDATE_VAR) && words.contains("not an executable file"),
        "{words}"
    );
}

#[test]
fn desk_comparison_refuses_a_missing_proc_counter() {
    let Err(error) = read_counters(u32::MAX) else {
        panic!("a process that does not exist has no counters");
    };
    assert!(format!("{error:#}").contains(&format!("/proc/{}/io", u32::MAX)));
    let own = read_counters(std::process::id()).expect("this process's own counters");
    assert!(own.rchar > 0, "a running test has read something");
    assert!(own.cpu_ticks > 0 || own.syscr > 0, "a running test has run");
}

#[test]
fn the_clock_rate_comes_from_the_kernel_without_a_child_process() {
    // `getconf CLK_TCK` would inherit the operator's HOME/XDG/PI_CODING_AGENT_DIR: the rate is
    // the auxiliary vector's `AT_CLKTCK`, a file read.
    let hz = clock_ticks_per_second().expect("the kernel's clock-tick rate");
    assert!((1..=10_000).contains(&hz), "USER_HZ is {hz}");
}

/// Whether a transcript's first 32 records (`LINEAGE_CANDIDATE_RECORDS`) name a Session other than
/// its own by `session_id` — the Catalog's one lineage candidate generator (Rule Fk).
fn names_lineage_candidate(path: &Path, stem: &str) -> Result<bool> {
    let text = fs::read_to_string(path)?;
    for line in text.lines().take(32) {
        let record: serde_json::Value = serde_json::from_str(line)?;
        if let Some(named) = record.get("session_id").and_then(|v| v.as_str())
            && named != stem
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The Rule-R4 counting source, against the real Claude reader and the real lane driver: every byte
/// by path and category, from `(identity, offset, length)` alone, each step cross-checked against
/// the reader's own `ReadCost` (ADR-0050).
#[test]
fn desk_reads_classify_every_byte_by_path_and_category() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let home = scratch.path().join("claude");
    let laid = lay_transcripts(&home, &scratch.path().join("work"))?;
    let targets = targets_under(&home);
    let all: Vec<_> = targets.iter().map(|(_, t)| t.clone()).collect();
    let mut probe = Probe::claude(&home, CountingFs::new());

    probe.demand(&all);
    let cold = probe.run()?;

    // Cold, a transcript that names no lineage candidate: every byte exactly once, as `cold`, and
    // nothing else; the main transcript and a subagent's are different paths. A transcript that
    // names a candidate (C1) is the separate assertion below: Rule Ar's fresh pass may re-prove
    // its bounded tail, which the exact-once subject must not absorb.
    let mut naming = Vec::new();
    for (stem, path) in &laid {
        if names_lineage_candidate(path, stem)? {
            naming.push((stem, path));
            continue;
        }
        let len = fs::metadata(path)?.len();
        let t = cold
            .per_path
            .get(path)
            .with_context(|| format!("{stem} was never read"))?;
        if stem.as_str() == L1 {
            // EDITED (slice 4, carry-over 1): L1 is also L2's ancestor. Its bytes are read once for
            // its own Session and once to prove L2's copies (Rule Fp: the first proof of a parent is
            // whole, ADR-0050) — once more at most, never per fork read.
            assert_eq!((t.cold, t.appended), (len, 0), "{stem}: once as cold");
            assert!(
                t.verification <= len + LIMIT_VERIFICATION_BYTES,
                "{stem}: one proof for its fork at most, re-read {} of {len}",
                t.verification
            );
            continue;
        }
        assert_eq!(
            (t.cold, t.appended, t.verification),
            (len, 0, 0),
            "{stem}: every byte once, as cold"
        );
    }
    assert!(
        naming.iter().any(|(stem, _)| stem.as_str() == C1),
        "C1 is the estate's transcript that names a lineage candidate"
    );
    // A transcript that names candidates (C1): cold equals its length exactly — never a second
    // cold pass — nothing appended, and at most 4096 bytes of verification per source.
    for (stem, path) in naming {
        let len = fs::metadata(path)?.len();
        let t = cold
            .per_path
            .get(path)
            .with_context(|| format!("{stem} was never read"))?;
        assert_eq!(
            (t.cold, t.appended),
            (len, 0),
            "{stem}: its bytes once as cold, never a second cold pass"
        );
        assert!(
            t.verification <= LIMIT_VERIFICATION_BYTES,
            "{stem}: verification {} exceeds {LIMIT_VERIFICATION_BYTES} bytes",
            t.verification
        );
    }
    let subagents: Vec<_> = cold
        .per_path
        .iter()
        .filter(|(p, _)| p.components().any(|c| c.as_os_str() == "subagents"))
        .collect();
    assert!(
        !subagents.is_empty(),
        "C7's forked subagent is its own path"
    );
    for (path, t) in subagents {
        assert_eq!(
            (t.cold, t.appended, t.verification),
            (fs::metadata(path)?.len(), 0, 0),
            "{}: its own path, its own bytes",
            path.display()
        );
    }
    assert!(
        cold.steps > targets.len() as u64,
        "a transcript larger than one chunk is read in more than one step"
    );

    // A renewed demand over unchanged sources reads nothing: an unchanged transcript costs nothing
    // while the watcher works.
    probe.demand(&all);
    let renewal = probe.run()?;
    assert_eq!(
        (renewal.total().content(), renewal.total().verification),
        (0, 0)
    );

    // A heard change whose bytes did not change: the last 4 KiB before the consumed end are
    // verified (Rule Jb, Claude Code's P2 proved), no new content, and only the selected
    // Session's transcript.
    let (selected, target) = &targets[0];
    let path = &laid[selected];
    let old_len = fs::metadata(path)?.len();
    let tail = old_len.min(LIMIT_VERIFICATION_BYTES);
    probe.dirty(&target.card);
    let refresh = probe.run()?;
    let t = refresh
        .per_path
        .get(path)
        .context("the refresh read the selected transcript")?;
    assert_eq!((t.content(), t.verification), (0, tail));
    assert_eq!(refresh.total().verification, tail, "no other path was read");

    // An append: exactly the appended bytes as `appended`, and the tail as `verification`.
    let record = appended_record(selected);
    fs::OpenOptions::new()
        .append(true)
        .open(path)?
        .write_all(record.as_bytes())?;
    probe.dirty(&target.card);
    let append = probe.run()?;
    let t = append
        .per_path
        .get(path)
        .context("the append read the selected transcript")?;
    assert_eq!(
        (t.cold, t.appended, t.verification),
        (0, record.len() as u64, tail)
    );

    // A replacement (a new inode, shorter): cold again, nothing to verify.
    let bytes = fs::read(path)?;
    let cut = bytes[..bytes.len() / 2]
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |i| i + 1);
    let staged = path.with_extension("staged");
    fs::write(&staged, &bytes[..cut])?;
    fs::rename(&staged, path)?;
    probe.dirty(&target.card);
    let replaced = probe.run()?;
    let t = replaced
        .per_path
        .get(path)
        .context("the replacement was read")?;
    assert_eq!(
        (t.cold, t.appended, t.verification),
        (cut as u64, 0, 0),
        "a replaced file starts again as cold"
    );
    Ok(())
}

/// A reader that rereads its whole file at every step through the same source and reports nothing:
/// the counting source sees what it read, and the cross-check fails by name.
struct Underreporter {
    fs: CountingFs,
    path: PathBuf,
}

impl LedgerReader for Underreporter {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }

    fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let mut file = self
            .fs
            .open(&self.path)
            .map_err(|_| LedgerReadError::Unreadable {
                retry: Retry::Terminal,
            })?;
        let (mut offset, mut buffer) = (0_u64, vec![0_u8; 64 * 1024]);
        while let Ok(n) = file.read_at(offset, &mut buffer) {
            if n == 0 {
                break;
            }
            offset += n as u64;
        }
        Ok(LedgerStep::Complete {
            reading: Box::new(LedgerReading {
                generation: SourceGeneration::new(1),
                coverage: Coverage {
                    bytes: 0,
                    lines: 0,
                    files: 1,
                },
                prices: None,
                facts: LedgerFacts::pending(),
                timing: agentlemancer_core::ledger::TimingEvidence::default(),
                timing_revision: 0,
            }),
            cost: ReadCost::default(),
        })
    }

    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        LedgerWatchPlan::default()
    }

    fn forget(&mut self, _session: &SessionId) {}
}

#[test]
fn desk_reads_fail_when_a_reader_reports_less_than_it_read() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let home = scratch.path().join("claude");
    let laid = lay_transcripts(&home, &scratch.path().join("work"))?;
    let targets = targets_under(&home);
    let counting = CountingFs::new();
    let reader = Underreporter {
        fs: counting.clone(),
        path: laid[C5].clone(),
    };
    let mut probe = Probe::with(reader, counting);
    probe.demand(&[targets[0].1.clone()]);
    let Err(error) = probe.run() else {
        panic!("a reader that reports less than it read must be caught by name");
    };
    let words = format!("{error:#}");
    assert!(
        words.contains("the reader reported content 0") && words.contains("not what it read"),
        "{words}"
    );
    Ok(())
}

#[test]
fn desk_reads_measure_in_process_publishes_every_window() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let home = scratch.path().join("claude");
    let laid = lay_transcripts(&home, &scratch.path().join("work"))?;
    let measured = measure_in_process(&home, Some(&laid))?;
    assert!(measured.cold.total().cold > 0);
    assert_eq!(
        (
            measured.renewal.total().content(),
            measured.renewal.total().verification
        ),
        (0, 0)
    );
    assert!(measured.refresh.total().verification > 0);
    let (bytes, append) = measured
        .append
        .as_ref()
        .context("the hermetic estate is appended to")?;
    assert_eq!(append.total().appended, *bytes);
    assert!(measured.catalog_rchar > 0, "the catalog read something");
    let text = measured.render();
    for window in [
        "in-process cold",
        "in-process renewal",
        "in-process refresh",
        "in-process append",
        "in-process catalog",
    ] {
        assert!(text.contains(window), "{window} is published:\n{text}");
    }
    // A personal estate is never written: without `laid`, the append is skipped and said so.
    let frozen = measure_in_process(&home, None)?;
    assert!(frozen.append.is_none());
    assert!(
        frozen
            .render()
            .contains("append: skipped (personal estate is never written)")
    );
    Ok(())
}

#[test]
fn desk_reads_measure_three_harnesses_and_judge_the_final_limits() -> Result<()> {
    // A6: the hermetic three-harness estate, measured in process, meets the final limits
    // that apply to it; a refresh that re-read a proved transcript's prefix is named.
    let scratch = tempfile::tempdir()?;
    let work = scratch.path().join("work");
    let claude = scratch.path().join("claude");
    let laid = lay_transcripts(&claude, &work)?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &work)?;
    let roots = opencode_roots(
        &scratch.path().join("home"),
        &scratch.path().join("xdg-data"),
        &scratch.path().join("xdg-config"),
    );
    lay_opencode(&roots, &work)?;
    // Sizes before the instrument appends its constructed prompt to the selected Session.
    let omp_file_len = |file: &str| {
        fs::metadata(agent.join("sessions").join(OMP_SLUG).join(file)).map_or(0, |m| m.len())
    };
    let omp_bytes: u64 = [O1_FILE, O3_FILE].iter().map(|f| omp_file_len(f)).sum();
    let selected_len = omp_file_len(O3_FILE);
    let claude_reads = measure_in_process(&claude, Some(&laid))?;
    let others = measure_others(&agent, &roots, true)?;
    let omp = others
        .omp
        .as_ref()
        .context("the estate holds omp Sessions")?;
    assert_eq!(
        omp.cold.total().cold,
        omp_bytes,
        "omp's cold window reads every byte once"
    );
    assert_eq!(
        omp.renewal.total().content() + omp.renewal.total().verification,
        0,
        "a renewed omp demand reads nothing"
    );
    assert_eq!(
        omp.refresh.total().verification,
        selected_len.min(LIMIT_VERIFICATION_BYTES),
        "EDITED (slice 4, carry-over 2): omp is proved (L3.5), so the selected Session (O3, the \
         newest) is re-proved by its last 4 KiB, never its whole prefix"
    );
    let (appended, window) = omp.append.as_ref().context("the omp append ran")?;
    assert_eq!(window.total().content(), *appended);
    let opencode = others
        .opencode
        .as_ref()
        .context("the estate holds an opencode database")?;
    let in_database: i64 = rusqlite::Connection::open_with_flags(
        roots.data_dir.join("opencode.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?
    .query_row("SELECT COUNT(*) FROM session", [], |row| row.get(0))?;
    assert_eq!(
        i64::try_from(opencode.demanded.len())?,
        in_database,
        "every Session of the database is demanded, discovered from it"
    );
    for session in [OC_LOCAL, OC_DEEPSEEK] {
        assert!(
            opencode.demanded.iter().any(|s| s.as_str() == session),
            "{session} is among the demanded Sessions"
        );
    }
    assert!(
        opencode.cold.outside_fs > 0,
        "the opencode reads are counted (thread rchar)"
    );
    assert!(
        opencode.renewal.outside_fs <= QUIET_SLACK_BYTES && opencode.renewal.completed.is_empty(),
        "a renewed opencode demand reads nothing: {} bytes",
        opencode.renewal.outside_fs
    );
    assert!(
        opencode.mutation.seen(),
        "a same-stamp mutation reaches the lane's reading: {} -> {} (fresh {})",
        opencode.mutation.before,
        opencode.mutation.after,
        opencode.mutation.fresh
    );
    // Every path of the side-file set is attributed by exclusion, and the cut's reads land on the
    // files that were read: the database, the config and the catalog; the models cache and file.
    let share = |by_path: &[Attributed], name: &str| -> Result<Attributed> {
        by_path
            .iter()
            .find(|a| a.path.file_name().is_some_and(|n| n == name))
            .cloned()
            .with_context(|| format!("no per-path attribution for {name}"))
    };
    let named: Vec<&str> = opencode
        .by_path
        .iter()
        .filter_map(|a| a.path.file_name()?.to_str())
        .collect();
    assert_eq!(named, ["opencode.db", "opencode.jsonc", "models.json"]);
    let database = share(&opencode.by_path, "opencode.db")?;
    assert!(
        database.cold > 0 && database.cold <= database.size * opencode.demanded.len() as u64,
        "the database's cold reads are attributed to it and bounded by one file per Session: {database:?}"
    );
    assert_eq!(database.renewal, 0, "a renewal reads no database byte");
    let config = share(&opencode.by_path, "opencode.jsonc")?;
    assert!(config.cold > 0, "opencode's config is read: {config:?}");
    let omp_paths: Vec<&str> = omp
        .by_path
        .iter()
        .filter_map(|a| a.path.file_name()?.to_str())
        .collect();
    assert_eq!(omp_paths, ["models.yml", "models.db"]);
    assert!(
        share(&omp.by_path, "models.db")?.cold > 0 && share(&omp.by_path, "models.yml")?.cold > 0,
        "omp's models file and cache are read and attributed: {:?}",
        omp.by_path
    );
    let text = others.render();
    for line in [
        "in-process omp by exclusion",
        "in-process opencode by exclusion",
        "in-process omp cold",
        "in-process omp refresh",
        "P2 proved for omp by L3.5",
        "in-process opencode:",
        "in-process oc cold",
        "in-process oc renewal",
        "in-process oc refresh",
        "in-process opencode same-stamp mutation",
    ] {
        assert!(text.contains(line), "{line} is published:\n{text}");
    }
    assert!(
        !text.contains("not proved"),
        "omp's P2 is proved (L3.5) and the report never says otherwise:\n{text}"
    );
    let missed = limit_violations(&[], 100, Some(&claude_reads), Some(&others));
    assert!(
        missed.is_empty(),
        "the hermetic estate meets the final limits: {missed:#?}"
    );
    // The negative control: a refresh that re-read a whole proved transcript is named.
    let mut whole = claude_reads;
    if let Some(tally) = whole.refresh.per_path.values_mut().next() {
        tally.verification = LIMIT_VERIFICATION_BYTES + 1;
    }
    let named = limit_violations(&[], 100, Some(&whole), None);
    assert!(
        named
            .iter()
            .any(|m| m.starts_with("continuity verification")),
        "{named:#?}"
    );
    // An estate that lacks a harness is not judged on the others: the absence is a violation.
    let absent = limit_violations(
        &[],
        100,
        None,
        Some(&Others {
            omp: None,
            opencode: None,
        }),
    );
    for harness in ["omp", "opencode"] {
        assert!(
            absent
                .iter()
                .any(|m| m.starts_with("required measurement absent") && m.contains(harness)),
            "{harness}: {absent:#?}"
        );
    }
    Ok(())
}

/// A hermetic opencode estate (the cut's database, config and catalog).
fn hermetic_opencode() -> Result<(tempfile::TempDir, OpencodeLedgerRoots)> {
    let scratch = tempfile::tempdir()?;
    let roots = opencode_roots(
        &scratch.path().join("home"),
        &scratch.path().join("xdg-data"),
        &scratch.path().join("xdg-config"),
    );
    lay_opencode(&roots, &scratch.path().join("work"))?;
    Ok((scratch, roots))
}

/// A reader that re-reads the whole database three times before each read: the negative control of
/// "no re-read of unchanged bytes" for `SQLite`.
struct Rereading {
    inner: OpencodeLedgerReader,
    db: PathBuf,
}

impl LedgerReader for Rereading {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        for _ in 0..3 {
            let _ = fs::read(&self.db);
        }
        self.inner.read(request)
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        self.inner.forget(session);
    }
}

/// A reader that trusts `time_updated`: it answers each Session once and then the same reading
/// again — the negative control of a missed same-stamp mutation.
struct StampOnly {
    inner: OpencodeLedgerReader,
    held: BTreeMap<SessionId, LedgerReading>,
}

impl LedgerReader for StampOnly {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        if let Some(held) = self.held.get(&request.session) {
            return Ok(LedgerStep::Complete {
                reading: Box::new(held.clone()),
                cost: ReadCost::default(),
            });
        }
        let step = self.inner.read(request)?;
        if let LedgerStep::Complete { reading, .. } = &step {
            self.held
                .insert(request.session.clone(), reading.as_ref().clone());
        }
        Ok(step)
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        self.held.remove(session);
        self.inner.forget(session);
    }
}

/// A reader whose every read fails: the instrument must not call that a measurement.
struct Failing;

impl LedgerReader for Failing {
    fn harness(&self) -> HarnessKind {
        HarnessKind::Opencode
    }

    fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        Err(LedgerReadError::Unreadable {
            retry: Retry::Terminal,
        })
    }

    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        LedgerWatchPlan::default()
    }

    fn forget(&mut self, _session: &SessionId) {}
}

fn only_opencode(windows: OpencodeWindows) -> Others {
    Others {
        omp: None,
        opencode: Some(windows),
    }
}

#[test]
fn desk_reads_a_sqlite_reread_is_named_by_its_limit() -> Result<()> {
    // A6 negative control: a reader that re-reads the database on every read exceeds one pass.
    let (_scratch, roots) = hermetic_opencode()?;
    let windows = measure_opencode(&roots, &|r: OpencodeLedgerRoots| Rereading {
        db: r.data_dir.join("opencode.db"),
        inner: OpencodeLedgerReader::new(r),
    })?
    .context("the hermetic estate holds a database")?;
    let named = limit_violations(&[], 100, None, Some(&only_opencode(windows)));
    assert!(
        named
            .iter()
            .any(|m| m.starts_with("no ledger re-read of unchanged bytes: opencode refresh")),
        "{named:#?}"
    );
    Ok(())
}

#[test]
fn desk_reads_a_missed_same_stamp_mutation_is_named_by_its_limit() -> Result<()> {
    // A6 negative control: a reader that trusts `time_updated` never sees the mutation.
    let (_scratch, roots) = hermetic_opencode()?;
    let windows = measure_opencode(&roots, &|r: OpencodeLedgerRoots| StampOnly {
        inner: OpencodeLedgerReader::new(r),
        held: BTreeMap::new(),
    })?
    .context("the hermetic estate holds a database")?;
    assert!(!windows.mutation.seen());
    let named = limit_violations(&[], 100, None, Some(&only_opencode(windows)));
    assert!(
        named
            .iter()
            .any(|m| m.starts_with("missed same-stamp SQLite mutation")),
        "{named:#?}"
    );
    Ok(())
}

#[test]
fn desk_reads_a_session_that_cannot_be_read_is_not_a_measurement() -> Result<()> {
    // A6: a failing reader is an error naming the Session, not an estate that "read nothing".
    let (_scratch, roots) = hermetic_opencode()?;
    let Err(error) = measure_opencode(&roots, &|_: OpencodeLedgerRoots| Failing) else {
        bail!("a reader that fails every read was measured");
    };
    let text = format!("{error:#}");
    assert!(
        text.contains("opencode cold") && text.contains("failed"),
        "{text}"
    );
    Ok(())
}

#[test]
fn desk_reads_a_renewal_that_reads_the_database_is_named_by_its_limit() -> Result<()> {
    // A6 negative control at the limit: a renewed demand that read bytes or re-read a Session.
    let (_scratch, roots) = hermetic_opencode()?;
    let mut windows = measure_opencode(&roots, &OpencodeLedgerReader::new)?
        .context("the hermetic estate holds a database")?;
    windows.renewal.outside_fs = windows.database_set_bytes;
    let named = limit_violations(&[], 100, None, Some(&only_opencode(windows)));
    assert!(
        named
            .iter()
            .any(|m| m.starts_with("no ledger re-read of unchanged bytes: opencode renewal")),
        "{named:#?}"
    );
    Ok(())
}

/// Opens the cut's database in WAL mode and leaves its rewritten pages in the WAL: the connection
/// is the one that keeps the WAL (the last connection's close would checkpoint and delete it).
fn hold_wal(roots: &OpencodeLedgerRoots) -> Result<rusqlite::Connection> {
    let conn = rusqlite::Connection::open(roots.data_dir.join("opencode.db"))?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "wal_autocheckpoint", 0)?;
    conn.execute("UPDATE session SET tokens_output = tokens_output + 1", [])?;
    let wal = roots.data_dir.join("opencode.db-wal");
    if file_len(&wal) == 0 {
        bail!("the held connection left no WAL at {}", wal.display());
    }
    Ok(conn)
}

/// A reader that re-reads only the WAL, three whole reads before each read: the negative control of
/// per-path attribution (the aggregate cannot say which file was re-read).
struct WalRereading {
    inner: OpencodeLedgerReader,
    wal: PathBuf,
}

impl LedgerReader for WalRereading {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        for _ in 0..3 {
            let _ = fs::read(&self.wal);
        }
        self.inner.read(request)
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        self.inner.forget(session);
    }
}

/// A reader that re-reads omp's model cache, three whole reads before each read.
struct CacheRereading {
    inner: OmpLedgerReader,
    cache: PathBuf,
}

impl LedgerReader for CacheRereading {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        for _ in 0..3 {
            let _ = fs::read(&self.cache);
        }
        self.inner.read(request)
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        self.inner.forget(session);
    }
}

#[test]
fn desk_reads_a_wal_reread_is_named_by_the_wal_path() -> Result<()> {
    // F-5: the aggregate cannot say which file a reader re-read; the attribution by exclusion does.
    let (_scratch, roots) = hermetic_opencode()?;
    let _writer = hold_wal(&roots)?;
    let windows = measure_opencode(&roots, &|r: OpencodeLedgerRoots| WalRereading {
        wal: r.data_dir.join("opencode.db-wal"),
        inner: OpencodeLedgerReader::new(r),
    })?
    .context("the hermetic estate holds a database")?;
    assert!(
        windows
            .by_path
            .iter()
            .any(|a| a.path.ends_with("opencode.db-wal") && a.size > 0),
        "the WAL is in the attributed set: {:?}",
        windows.by_path
    );
    let named = limit_violations(&[], 100, None, Some(&only_opencode(windows)));
    assert!(
        named
            .iter()
            .any(|m| m.contains("opencode refresh") && m.contains("opencode.db-wal read")),
        "the refresh that re-read the WAL is named by the WAL's path: {named:#?}"
    );
    assert!(
        !named.iter().any(|m| m.contains("opencode.db read")),
        "the database itself was not re-read: {named:#?}"
    );
    Ok(())
}

#[test]
fn desk_reads_a_model_cache_reread_is_named_by_its_path() -> Result<()> {
    // F-5: omp's model cache re-read on every read fails `omp refresh`, naming `models.db`.
    let scratch = tempfile::tempdir()?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &scratch.path().join("work"))?;
    let omp = measure_omp(&agent, false, &|dir: &Path| {
        let fs = CountingFs::new();
        let inner = OmpLedgerReader::with_fs(
            OmpLedgerRoots {
                agent_dir: dir.to_path_buf(),
            },
            Box::new(fs.clone()),
        );
        Probe::with(
            CacheRereading {
                inner,
                cache: dir.join("models.db"),
            },
            fs,
        )
    })?
    .context("the hermetic estate holds omp Sessions")?;
    let named = limit_violations(
        &[],
        100,
        None,
        Some(&Others {
            omp: Some(omp),
            opencode: None,
        }),
    );
    assert!(
        named
            .iter()
            .any(|m| m.contains("omp refresh") && m.contains("models.db read")),
        "{named:#?}"
    );
    assert!(
        !named.iter().any(|m| m.contains("models.yml read")),
        "the models file was not re-read: {named:#?}"
    );
    Ok(())
}

#[test]
fn desk_reads_a_model_cache_read_on_a_renewal_is_named_by_its_path() -> Result<()> {
    // F-5 at the gate: a renewed demand attributed bytes of the model cache fails `omp renewal`
    // naming `models.db` (a renewed demand makes the driver read nothing, so the measured window
    // is the real one and the share is set, as the database renewal control sets its aggregate).
    let scratch = tempfile::tempdir()?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &scratch.path().join("work"))?;
    let mut omp = measure_omp(&agent, false, &|dir: &Path| {
        Probe::omp(dir, CountingFs::new())
    })?
    .context("the hermetic estate holds omp Sessions")?;
    let cache = omp
        .by_path
        .iter_mut()
        .find(|a| a.path.ends_with("models.db"))
        .context("models.db is in the attributed set")?;
    cache.renewal = cache.size;
    let named = limit_violations(
        &[],
        100,
        None,
        Some(&Others {
            omp: Some(omp),
            opencode: None,
        }),
    );
    assert!(
        named
            .iter()
            .any(|m| m.contains("omp renewal") && m.contains("models.db read")),
        "{named:#?}"
    );
    Ok(())
}

#[test]
fn desk_reads_an_estate_with_no_attribution_is_not_a_measurement() -> Result<()> {
    // F-5: a window whose outside reads were not attributed to any path is a named absence.
    let (_scratch, roots) = hermetic_opencode()?;
    let mut windows = measure_opencode(&roots, &OpencodeLedgerReader::new)?
        .context("the hermetic estate holds a database")?;
    windows.by_path.clear();
    let named = limit_violations(&[], 100, None, Some(&only_opencode(windows)));
    assert!(
        named
            .iter()
            .any(|m| m.starts_with("required measurement absent")
                && m.contains("per-path attribution")),
        "{named:#?}"
    );
    Ok(())
}

#[test]
fn desk_comparison_reads_the_selected_session_and_the_current_reading_from_the_overlay() {
    let overlay = "harness: claude-code · session 8aa25d28-12c8-489c-99e2-f827388352a6\n\
                   ledger: Claude Code transcript · generation 12\n\
                   coverage: 1,234 bytes, 56 lines, 1 file · read 3s ago\nturns: 1";
    assert_eq!(
        selected_session(overlay).as_deref(),
        Some("8aa25d28-12c8-489c-99e2-f827388352a6")
    );
    assert_eq!(ledger_current(overlay), Some((12, 1_234)));
    // A personal estate may select an omp or opencode Session first: their current blocks count.
    for (head, coverage) in [
        (
            "ledger: omp session file · generation 1",
            "coverage: 2,833,746 bytes, 1,059 lines, 3 files · read 1s ago",
        ),
        (
            "ledger: opencode database · generation 4",
            "coverage: 2,833,746 bytes, 12 rows, 1 file · read 1s ago",
        ),
    ] {
        let generation = if head.ends_with('1') { 1 } else { 4 };
        assert_eq!(
            ledger_current(&format!("harness: x · session s\n{head}\n{coverage}")),
            Some((generation, 2_833_746)),
            "{head}"
        );
    }
    for header in [
        "ledger: omp session file · stale 3s · generation 1",
        "ledger: opencode database · pending",
    ] {
        assert_eq!(
            ledger_current(&format!(
                "harness: x · session s\n{header}\ncoverage: 9 bytes"
            )),
            None,
            "{header}"
        );
    }
    // A pending, stale or failed block is not a current reading: the cold window does not end.
    for header in [
        "ledger: Claude Code transcript · pending",
        "ledger: Claude Code transcript · stale 3s · generation 12",
        "ledger: Claude Code transcript · unknown · not recorded",
        "ledger: not yet observed",
    ] {
        assert_eq!(
            ledger_current(&format!(
                "harness: x · session s\n{header}\ncoverage: 9 bytes"
            )),
            None,
            "{header}"
        );
    }
    assert_eq!(selected_session("no overlay here"), None);
}

// ================================================================================================
// The instrument's own negative controls (A8): a measurement that cannot see a fault proves
// nothing about the program it measured.
// ================================================================================================

fn standin(mode: &str) -> Binary {
    Binary {
        which: "candidate",
        path: PathBuf::from(env!("CARGO_BIN_EXE_desk-standin")),
        args: vec!["--mode".to_owned(), mode.to_owned()],
        cockpit: false,
        // The stand-ins write `consumed=<bytes>` after every pass: windows end on that observation.
        observe: Observe::Progress,
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn desk_comparison_instrument_exposes_a_reread_and_a_deaf_cockpit() -> Result<()> {
    if Harness::start()?.is_none() {
        bail!("the instrument's controls need a real WezTerm and /bin/zsh; nothing was measured");
    }
    let config = Config {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        estate: Estate::Fixtures,
        run: Duration::from_secs(12),
        settle: Settle::EveryDrawnRow,
    };
    let good = run_once(&standin("good"), 1, &config)?;
    let rescan = run_once(&standin("rescan"), 1, &config)?;
    let deaf = run_once(&standin("deaf"), 1, &config)?;
    // The final limits judge the stand-ins by name: the good one meets them, the
    // whole-history rereader misses the re-read limit, the deaf one the input limit.
    let judged = |r: &RunResult| limit_violations(std::slice::from_ref(r), 100, None, None);
    assert_eq!(
        judged(&good),
        Vec::<String>::new(),
        "the good stand-in meets every limit"
    );
    assert!(
        judged(&rescan)
            .iter()
            .any(|m| m.starts_with("no ledger re-read of unchanged bytes")),
        "a whole-history reread is named: {:?}",
        judged(&rescan)
    );
    // The kernel's file watch is what saw it, whatever the stand-in's whole-process figure says (D-7): the rereader's
    // still window opened the estate's transcripts, the good one's touched none.
    assert_eq!(good.still_touched, Some(read_witness::Touched::default()));
    assert!(
        rescan.still_touched.as_ref().is_some_and(|t| t.total() > 0),
        "the rereader's still window is seen opening the estate: {:?}",
        rescan.still_touched
    );
    assert!(
        judged(&rescan)
            .iter()
            .any(|m| m.contains("transcripts were opened or read")),
        "the file watch names the reread: {:?}",
        judged(&rescan)
    );
    assert!(
        judged(&deaf).iter().any(|m| m.starts_with("input P95")),
        "a deaf cockpit is named: {:?}",
        judged(&deaf)
    );

    // The control passes everything: it read nothing while still, only about the appended bytes
    // after it, and answered the key.
    let still = |r: &RunResult| r.window("still").map(|w| w.delta);
    assert!(
        still(&good).is_some_and(|d| d.rchar < 64 * 1024),
        "a reader that rereads nothing reads ~nothing while still: {:?}",
        good.window("still")
    );
    assert_eq!(good.unanswered, 0, "the good program answers every key");
    assert!(good.probes > 0 && good.input_p95_ms().is_some());
    let good_append = good.window("append").context("the append window ran")?;
    assert!(
        good_append.delta.rchar < 64 * 1024,
        "a program that reads what was appended reads ~that: {good_append:?}"
    );
    assert_eq!(
        good.target.as_deref(),
        Some(C5),
        "the stand-in's selection is the estate's first Session by name, and it is the one mutated"
    );
    // A whole-history reread is read as whole histories while nothing changed, and again in the
    // append window, whose appended record is a few hundred bytes: the published ratio.
    assert!(
        rchar_factor(&rescan, "still").is_some_and(|f| f >= 1.0),
        "a whole-history reread is a factor of the estate: {:?}",
        rescan.window("still")
    );
    let appended = rescan.appended_bytes.context("the append window ran")?;
    assert!(
        rescan
            .window("append")
            .is_some_and(|w| w.delta.rchar > 100 * appended),
        "the append window shows bytes read ≫ bytes appended: {:?}",
        rescan.window("append")
    );
    // A key that is never answered is counted, not averaged away.
    assert_eq!(deaf.unanswered, deaf.probes, "{deaf:?}");
    assert!(deaf.probes > 0 && deaf.input_p95_ms().is_none());
    // Hermetic by construction: what the program was given as roots is the harness's, never the
    // operator's (the parent's values, when set, must not reach the child).
    let report = good
        .env_report
        .as_deref()
        .context("the stand-in wrote its environment")?;
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "PI_CODING_AGENT_DIR",
    ] {
        let given = report
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .with_context(|| format!("the stand-in recorded {name}"))?;
        if let Some(parent) = std::env::var_os(name) {
            assert_ne!(
                given,
                parent.to_string_lossy(),
                "{name} of the operator reached a child of the instrument"
            );
        }
    }
    println!("{}", publish(&config, &[good, rescan, deaf], 100));
    Ok(())
}

#[test]
fn desk_comparison_runs_each_configured_executable_alternately_and_labels_it_truly() -> Result<()> {
    // P6/P8: the baseline and the candidate are two different executables, run alternately. The
    // comparison is driven through its real configuration → run decision with a recording runner:
    // a candidate result measured on the baseline executable would be a program compared with
    // itself, whatever label it carries.
    let config = Config {
        baseline: PathBuf::from("/configured/baseline"),
        candidate: PathBuf::from("/configured/candidate"),
        estate: Estate::Fixtures,
        run: Duration::from_secs(1),
        settle: Settle::EveryDrawnRow,
    };
    let ran = compare(&config, |binary, run, given| {
        assert_eq!(given.run, config.run, "the run is the configured one");
        assert!(binary.cockpit, "both sides are the real cockpit");
        Ok((binary.which, binary.path.clone(), run))
    })?;
    let want = |which, path: &str, run| (which, PathBuf::from(path), run);
    let mut expected = Vec::new();
    for run in 1..=RUNS {
        expected.push(want("baseline", "/configured/baseline", run));
        expected.push(want("candidate", "/configured/candidate", run));
    }
    assert_eq!(
        ran, expected,
        "each configured executable runs {RUNS} times, alternately, under its own label"
    );
    Ok(())
}

// ================================================================================================
// The idle CPU limit's direction (S-18): candidate minus baseline, never the reverse.
// ================================================================================================

/// A run of `which` whose `still` window of `seconds` spent `cpu_ticks`, and nothing else measured.
fn idle_run(which: &'static str, cpu_ticks: u64, seconds: f64) -> RunResult {
    RunResult {
        which,
        run: 1,
        windows: vec![WindowResult {
            name: "still",
            seconds,
            delta: Delta {
                cpu_ticks,
                ..Delta::default()
            },
        }],
        estate_bytes: 0,
        appended_bytes: None,
        target: None,
        ledger_ready_ms: None,
        append_observed_ms: None,
        latencies_ms: Vec::new(),
        probes: 0,
        unanswered: 0,
        trace_lines: 0,
        gather_ms_median: None,
        env_report: None,
        settled_ms: None,
        settled_rows: None,
        settled_sessions: None,
        settled_subjects: None,
        still_touched: None,
        cockpit: true,
    }
}

/// A `still`-window run whose process read `rchar` bytes over an estate of `estate_bytes`.
fn still_reading_run(
    which: &'static str,
    cockpit: bool,
    rchar: u64,
    estate_bytes: u64,
) -> RunResult {
    let mut run = idle_run(which, 0, 15.0);
    run.cockpit = cockpit;
    run.estate_bytes = estate_bytes;
    for window in &mut run.windows {
        window.delta.rchar = rchar;
    }
    run
}

/// D-7: the whole-process `still` read is the re-read limit's measure only for a program whose
/// every read is the estate's (a stand-in). A cockpit's own gather (its process-table scan) reads
/// tens of MB per window and moved by 17–20 MB between two seats of one binary against an estate
/// of 13 MB, so its re-read is judged by the kernel's file watch beside it (`ReadWitness`, the
/// next tests), not by this figure.
#[test]
fn desk_reads_whole_process_still_rchar_judges_a_stand_in_and_never_a_cockpit() {
    const MB: u64 = 1_000_000;
    let reread = |violations: Vec<String>| {
        violations
            .into_iter()
            .filter(|m| m.starts_with("no ledger re-read of unchanged bytes"))
            .collect::<Vec<_>>()
    };
    let judged = |cockpit: bool, baseline: u64, candidate: u64| {
        reread(limit_violations(
            &[
                still_reading_run("baseline", cockpit, baseline, 13 * MB),
                still_reading_run("candidate", cockpit, candidate, 13 * MB),
            ],
            100,
            None,
            None,
        ))
    };
    // The measured calibration: the same binary in both seats, 168.7 MB against 185.9 MB.
    assert_eq!(judged(true, 168_700_000, 185_900_000), Vec::<String>::new());
    // A stand-in whose still window read the estate again (a whole-history reread) is named, and
    // one that read less than the estate is not.
    assert_eq!(judged(false, 0, 13 * MB).len(), 1);
    assert_eq!(judged(false, 0, 13 * MB - 1), Vec::<String>::new());
    assert_eq!(judged(false, 0, 100 * 13 * MB).len(), 1);
}

/// D-7: a cockpit whose still window opened or read the estate's transcripts is named whatever its whole-process
/// `rchar` was, and one the kernel's file watch saw touch nothing is clean at the measured 17–20 MB seat noise.
#[test]
fn desk_reads_a_cockpit_that_touched_the_estate_while_still_is_named_by_the_file_watch() {
    const MB: u64 = 1_000_000;
    let reread = |violations: Vec<String>| {
        violations
            .into_iter()
            .filter(|m| m.starts_with("no ledger re-read of unchanged bytes"))
            .collect::<Vec<_>>()
    };
    let judged = |touched: &[(&str, u64)], rchar: u64| {
        let mut candidate = still_reading_run("candidate", true, rchar, 13 * MB);
        candidate.still_touched = Some(read_witness::Touched(
            touched
                .iter()
                .map(|(name, n)| (PathBuf::from(format!("/estate/{name}")), *n))
                .collect(),
        ));
        reread(limit_violations(
            &[
                still_reading_run("baseline", true, 168_700_000, 13 * MB),
                candidate,
            ],
            100,
            None,
            None,
        ))
    };
    // Nothing touched: clean, at the measured seat noise and at an rchar far above any estate.
    assert_eq!(judged(&[], 185_900_000), Vec::<String>::new());
    assert_eq!(judged(&[], 100 * 13 * MB), Vec::<String>::new());
    // One open of one transcript is named, with the transcript, however little the process read.
    let named = judged(&[("a.jsonl", 1)], 168_700_000);
    assert_eq!(named.len(), 1, "{named:?}");
    assert!(
        named[0].contains("opened or read 1 time(s) while still (a.jsonl ×1)"),
        "{named:?}"
    );
    // Several are summed and each is named.
    let named = judged(&[("a.jsonl", 2), ("b.jsonl", 1)], 0);
    assert!(
        named[0].contains("3 time(s)") && named[0].contains("a.jsonl ×2, b.jsonl ×1"),
        "{named:?}"
    );
}

/// D-7: the witness sees an `open` and a `read` of a transcript in a watched directory, from a descriptor opened
/// before the window too, and sees no other file, no `stat`, nothing before its window and nothing in a quiet one.
#[test]
fn read_witness_sees_what_opens_or_reads_a_transcript_and_nothing_else() -> Result<()> {
    use std::io::Read as _;
    let root = tempfile::tempdir()?;
    let project = root.path().join("-work-project");
    fs::create_dir(&project)?;
    let (a, b) = (project.join("a.jsonl"), project.join("b.jsonl"));
    fs::write(&a, "{}\n")?;
    fs::write(&b, "{}\n")?;
    fs::write(project.join("note.txt"), "x")?;
    let nested = project.join("subagents");
    fs::create_dir(&nested)?;
    let c = nested.join("c.jsonl");
    fs::write(&c, "{}\n")?;

    let witness = read_witness::ReadWitness::over(root.path())?;
    // Before the window: a read the window must not see.
    fs::read(&a)?;
    let mut held = fs::File::open(&b)?;
    let ((), quiet) = witness.during(|| {
        fs::metadata(&a)?;
        let _listed = fs::read_dir(&project)?.count();
        fs::read(project.join("note.txt"))?;
        Ok(())
    })?;
    assert_eq!(
        quiet,
        read_witness::Touched::default(),
        "stat, a listing and a non-transcript are no read"
    );

    let ((), opened) = witness.during(|| {
        fs::read(&a)?;
        fs::read(&c)?;
        Ok(())
    })?;
    assert_eq!(
        opened.0.keys().cloned().collect::<Vec<_>>(),
        vec![a.clone(), c.clone()],
        "an open and a read of a transcript, a nested one included: {opened:?}"
    );
    assert!(opened.0.values().all(|n| *n >= 1));

    // A descriptor opened before the window and read inside it is a read.
    let ((), held_read) = witness.during(|| {
        let mut text = String::new();
        held.read_to_string(&mut text)?;
        Ok(())
    })?;
    assert_eq!(
        held_read.0.keys().cloned().collect::<Vec<_>>(),
        vec![b],
        "{held_read:?}"
    );

    let ((), after) = witness.during(|| Ok(()))?;
    assert_eq!(after, read_witness::Touched::default());
    Ok(())
}

/// D-7: a witness over an estate with no transcript is refused, never an empty and always-clean watch.
#[test]
fn read_witness_refuses_an_estate_with_no_transcript() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::write(root.path().join("note.txt"), "x")?;
    let error = read_witness::ReadWitness::over(root.path())
        .err()
        .map(|e| e.to_string());
    assert!(
        error.is_some_and(|e| e.contains("holds no transcript")),
        "an estate with no transcript is no estate to watch"
    );
    Ok(())
}

#[test]
fn desk_reads_idle_cpu_is_judged_candidate_minus_baseline() {
    // 100 ticks per second over 100 s: one tick is 0.01 points of one core, in exact integers.
    let judged = |baseline: u64, candidate: u64| {
        limit_violations(
            &[
                idle_run("baseline", baseline, 100.0),
                idle_run("candidate", candidate, 100.0),
            ],
            100,
            None,
            None,
        )
        .into_iter()
        .filter(|m| m.starts_with("idle CPU"))
        .collect::<Vec<_>>()
    };
    // I34 (Arc 20 slice 6): 0.00 -> 0.21: over the +0.20 limit, named.
    assert_eq!(judged(0, 21).len(), 1, "{:?}", judged(0, 21));
    // 0.00 -> 0.19 and 0.00 -> 0.20: within it.
    assert_eq!(judged(0, 19), Vec::<String>::new());
    assert_eq!(judged(0, 20), Vec::<String>::new(), "exactly the limit");
    // The same difference from a non-zero baseline is judged the same way.
    assert_eq!(judged(20, 41).len(), 1, "{:?}", judged(20, 41));
    assert_eq!(judged(20, 40), Vec::<String>::new());
    // A candidate cheaper than the baseline never misses, however large the gap.
    assert_eq!(judged(11, 0), Vec::<String>::new());
    assert_eq!(judged(500, 20), Vec::<String>::new());
}

// ================================================================================================
// Arc 20 slice 5b, acceptance A5 (ADR-0053): the still window after every drawn row's first
// read (I28), and omp's and opencode's windows on one writable copy (I30).
// ================================================================================================

#[test]
fn s5b_a5_the_settle_reads_whether_a_drawn_rows_ledger_is_still_pending_in_i() {
    // I28: the cold window's second phase waits, row by row, until `I`'s ledger block is a reading,
    // a stale one or a failure — a first read that has ended either way — never on a pending one.
    for (screen, settled) in [
        (
            "harness: claude-code · session c5\nledger: Claude Code transcript · generation 3\n\
             coverage: 1,024 bytes, 3 lines, 1 file · read 1s ago",
            true,
        ),
        ("ledger: opencode database · stale 4s · generation 2", true),
        (
            "ledger: omp session file · unknown · source unreadable",
            true,
        ),
        ("  ledger: omp session file - unknown - x", true),
        ("ledger: Claude Code transcript · pending", false),
        (
            "ledger: omp session file · pending\nlast read: 3s ago · generation 2",
            false,
        ),
        ("harness: claude-code · session c5\nturns: 12", false),
    ] {
        assert_eq!(ledger_settled(screen), settled, "{screen}");
    }
}

/// A scripted list for the settle walk's hermetic controls: `(is an agent row, its line, its
/// Session)` per selectable row, the selection, how far a climb to the top gets, and the rows whose
/// `I` reads settled.
struct ScriptedList {
    rows: Vec<(bool, String, String)>,
    at: usize,
    climb: Option<usize>,
    falls_back: Option<usize>,
    settled: BTreeSet<usize>,
}

impl ScriptedList {
    /// Three attention copies, a Crypt header, a worktree, a Lineage head, its **expanded
    /// ancestor**, the agents' rows under the worktree and forty quiet rows: fifty rows, longer
    /// than any viewport, the selection at the bottom.
    fn estate() -> Self {
        let mut rows = Vec::new();
        let mut card =
            |line: &str, session: &str| rows.push((true, line.to_owned(), session.to_owned()));
        for n in 0..3 {
            card(&format!("attention row {n}"), &format!("s{n}"));
        }
        rows.push((false, "▾ project".to_owned(), String::new()));
        rows.push((false, "⌂ main".to_owned(), String::new()));
        let mut card =
            |line: &str, session: &str| rows.push((true, line.to_owned(), session.to_owned()));
        card("lineage head", "s3");
        card("expanded ancestor", "s4");
        for n in 0..3 {
            card(&format!("tree row {n}"), &format!("s{n}"));
        }
        for n in 10..50 {
            card(&format!("quiet row {n}"), &format!("s{n}"));
        }
        let at = rows.len() - 1;
        Self {
            rows,
            at,
            climb: None,
            falls_back: None,
            settled: BTreeSet::new(),
        }
    }

    fn landing(&self) -> Landing {
        let (card, line, session) = &self.rows[self.at];
        Landing {
            card: *card,
            line: line.clone(),
            // The row's place: scripted rows may read alike, no two places are one subject.
            subject: format!("row {}", self.at),
            session: card.then(|| session.clone()),
            settled: self.settled.contains(&self.at),
        }
    }
}

impl ListWalker for ScriptedList {
    fn to_top(&mut self) -> Result<Landing> {
        self.at = self
            .climb
            .map_or(0, |presses| self.at.saturating_sub(presses));
        Ok(self.landing())
    }

    fn step(&mut self, down: bool) -> Result<Stepped> {
        if down && self.at + 1 < self.rows.len() {
            self.at += 1;
        } else if !down && self.at > 0 {
            self.at -= 1;
        } else {
            return Ok(Stepped::Edge(self.landing()));
        }
        Ok(Stepped::Moved(self.landing()))
    }

    fn settle(&mut self, _: &Landing) -> Result<String> {
        if self.falls_back != Some(self.at) {
            self.settled.insert(self.at);
        }
        Ok(self.rows[self.at].2.clone())
    }
}

#[test]
fn s5b_a5_the_settle_walk_visits_every_selectable_agent_row_edge_to_edge() {
    // I28 (review finding D1): the walk's enumeration is the cockpit's own selection, edge to
    // edge — an expanded Lineage ancestor (no row a screen count recognises), rows below the
    // viewport and a selection that starts deep in a list longer than any climb are all visited;
    // the sweep back up ends at the top.
    let mut list = ScriptedList::estate();
    let walked = settle_every_row(&mut list).expect("a complete walk settles every row");
    assert_eq!(
        walked.rows, 48,
        "every agent row, an attention copy and its tree row apiece"
    );
    let want: BTreeSet<String> = list
        .rows
        .iter()
        .filter(|row| row.0)
        .map(|row| row.2.clone())
        .collect();
    assert_eq!(
        walked.sessions, want,
        "every Session, the ancestor's included"
    );
    assert!(walked.sessions.contains("s4"), "the expanded ancestor");
    assert_eq!(list.at, 0, "the sweep back up ends at the top edge");
}

#[test]
fn s5b_a5_a_walk_that_misses_rows_fails_naming_the_first_it_meets_on_the_way_back_up() {
    // The control: a climb that stops short of the top (the 30-press limit of a key burst on a list
    // deeper than it) starts the first sweep mid-list; the sweep back up finds a row whose `I`
    // reads pending at the first look and names it. A ledger that falls back to pending after its
    // wait is caught the same way.
    let mut short = ScriptedList::estate();
    short.climb = Some(30);
    let failure = settle_every_row(&mut short)
        .expect_err("rows above the stopped climb were never settled")
        .to_string();
    assert!(
        failure.contains("`quiet row 18`") && failure.contains("still pending in `I`"),
        "{failure}"
    );

    let mut reverting = ScriptedList::estate();
    reverting.falls_back = Some(6);
    let failure = settle_every_row(&mut reverting)
        .expect_err("a ledger that fell back to pending is not settled")
        .to_string();
    assert!(failure.contains("`expanded ancestor`"), "{failure}");
}

#[test]
fn s5b_a5_a_short_climb_over_rows_that_all_read_settled_still_fails_on_the_sequence() {
    // D1 (round 3): the walk back up certifies completeness itself. Every row reads settled, so no
    // row is pending anywhere — the only evidence the walk down began below the top is that the
    // walk back up meets a row the walk down never met.
    let mut short = ScriptedList::estate();
    short.climb = Some(30);
    short.settled = (0..short.rows.len()).collect();
    let failure = settle_every_row(&mut short)
        .expect_err("a walk down that began mid-list is not the walk back up reversed")
        .to_string();
    assert!(
        failure.contains("not the walk down reversed") && failure.contains("`quiet row 18`"),
        "{failure}"
    );
}

#[test]
fn s5b_a5_rows_that_read_alike_are_told_apart_by_their_subject_not_their_text() {
    // D1 (round 3): fifty rows whose rendered line is one and the same (a title the list truncates
    // alike, ages that tick between presses) are still fifty places: every one is visited and
    // named by its Session.
    let mut list = ScriptedList::estate();
    for row in &mut list.rows {
        if row.0 {
            row.1 = "same title".to_owned();
        }
    }
    let walked = settle_every_row(&mut list).expect("rows that read alike are rows");
    assert_eq!(walked.rows, 48);
    assert_eq!(list.at, 0);

    let mut reverting = ScriptedList::estate();
    for row in &mut reverting.rows {
        if row.0 {
            row.1 = "same title".to_owned();
        }
    }
    reverting.falls_back = Some(30);
    let failure = settle_every_row(&mut reverting)
        .expect_err("a row that fell back to pending is named even among rows that read alike")
        .to_string();
    assert!(
        failure.contains("`same title` (Session s30)") && failure.contains("still pending"),
        "{failure}"
    );
}

#[test]
fn s5b_a5_a_subject_is_what_the_overlay_names_and_never_what_changes_under_an_unmoved_row() {
    // D1 (round 3): `subject_of` reads the overlay's identity lines only. An agent's facts at two
    // moments (the age, the state, the ledger moved) are one subject; two Sessions that share a
    // title, a folder and a project are two; a project's facts and its main worktree's — the same
    // path — are two because the lines come in another order.
    let facts = |session: &str, since: &str, ledger: &str| {
        format!(
            "state: Idle\nsince: {since}\nharness: Claude Code · session {session}\n\
             folder: /work/p\nproject: p\nbranch: main\nledger: {ledger}\n"
        )
    };
    let subject = |facts: &str| subject_of(facts).expect("the facts name their subject");
    assert_eq!(
        subject(&facts("s1", "59s ago", "pending")),
        subject(&facts(
            "s1",
            "1m ago",
            "Claude Code transcript · generation 3"
        )),
    );
    assert_ne!(
        subject(&facts("s1", "1m ago", "pending")),
        subject(&facts("s2", "1m ago", "pending")),
    );
    let header = "project: p\npath: /work/p\nlisting: fresh\n";
    let worktree = |age: &str| {
        format!("path: /work/p\nproject: p\nbranch: main\nfolder: present · {age} ago\n")
    };
    assert_ne!(subject(header), subject(&worktree("0s")));
    // A worktree's own `folder:` fact carries an age: it ticks under an unmoved selection.
    assert_eq!(subject(&worktree("0s")), subject(&worktree("1m")));
    assert!(
        subject_of("nothing here\nledger: pending").is_err(),
        "facts with no identity line name no subject"
    );
}

/// The rows the overlay draws for `label: value` when `value` is one word wider than the pane
/// (`wrap_words`' hard break, as a long folder path is): `label:` alone, then the value in
/// `width`-cell chunks.
fn hard_broken(label: &str, value: &str, width: usize) -> String {
    let chars: Vec<char> = value.chars().collect();
    let chunks: Vec<String> = chars.chunks(width).map(|c| c.iter().collect()).collect();
    format!("{label}:\n{}", chunks.join("\n"))
}

#[test]
fn s5b_f1_a_subject_is_whole_when_the_overlay_wraps_its_identity_lines() {
    // Round-1 F-1: two worktrees whose folders share a prefix longer than the overlay is wide draw
    // `path:` alone on a row and the folder in chunks after it; the first form of `subject_of`
    // kept the `path:` row only and so read both as `project: proj` — one subject, a walk that
    // called a moved selection an edge. The continuation rows are the identity too.
    let prefix = format!("/tmp/estate/{}", "w".repeat(110));
    let worktree = |tail: &str| {
        format!(
            "{}\nproject: proj\nbranch: {tail}\nfolder: present · 0s ago\n",
            hard_broken("path", &format!("{prefix}-{tail}"), 40)
        )
    };
    let (alpha, beta) = (worktree("alpha"), worktree("beta"));
    assert_eq!(
        alpha.lines().next(),
        beta.lines().next(),
        "control: the first rows are the same"
    );
    let subject = |facts: &str| subject_of(facts).expect("the facts name their subject");
    assert_ne!(subject(&alpha), subject(&beta));
    assert_eq!(subject(&alpha), subject(&alpha.replace("0s ago", "9m ago")));
    assert!(
        subject(&alpha).ends_with("project: proj")
            && subject(&alpha).contains(
                &format!("{prefix}-alpha")
                    .chars()
                    .take(40)
                    .collect::<String>()
            ),
        "the lines keep their order and their text: {}",
        subject(&alpha)
    );
    // The project's header and a worktree of the same folder stay two kinds: the order differs.
    let header = format!(
        "project: proj\n{}\nlisting: fresh\n",
        hard_broken("path", &format!("{prefix}-alpha"), 40)
    );
    assert_ne!(subject(&header), subject(&alpha));
}

#[test]
fn s5b_f1_a_session_id_the_overlay_wrapped_away_is_still_the_row_s_session() {
    // The same class on the agent's own line: `harness: … · session <id>` wraps its id onto the
    // next row in a narrow overlay. Two Sessions are two subjects and the Session is read.
    let facts = |session: &str| {
        format!(
            "state: Idle\nharness: Claude Code · session\n{session}\nfolder: /work/p\nproject: p\nbranch: main\n"
        )
    };
    let one = "00000000-0000-4000-8000-000000000001";
    let two = "00000000-0000-4000-8000-000000000002";
    assert_ne!(
        subject_of(&facts(one)).expect("a subject"),
        subject_of(&facts(two)).expect("a subject")
    );
    assert_eq!(selected_session(&facts(one)).as_deref(), Some(one));
    assert_eq!(selected_session(&facts(two)).as_deref(), Some(two));
}

#[test]
fn s5b_f1_an_identity_line_that_may_be_cut_off_is_an_incomplete_read() {
    // A read whose last row is still an identity line's continuation may have lost the rest of
    // it to the screen's edge: it names no subject rather than a prefix that two rows could share.
    let cut = hard_broken("path", &"w".repeat(100), 40);
    let failure = subject_of(&cut).expect_err("a path that runs to the last row is incomplete");
    assert!(failure.to_string().contains("cut off"), "{failure}");
    assert!(subject_of(&format!("{cut}\nproject: p\nbranch: main")).is_ok());
    // A blank row ends a line too.
    assert!(subject_of(&format!("{cut}\n\nledger: pending")).is_ok());
    assert_eq!(selected_session(&cut), None);
}

/// Converts the `SQLite` database at `path` to WAL mode, as omp's own `models.db` is; the last
/// connection's close leaves no `-wal` or `-shm` behind.
fn into_wal(path: &Path) -> Result<()> {
    let connection = rusqlite::Connection::open(path)?;
    let mode: String = connection.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    if mode != "wal" {
        bail!("{} did not become WAL mode: {mode}", path.display());
    }
    Ok(())
}

/// The frozen estate's modes over one folder (`chmod -R a-w`, as at slice 5's desk): `files` and
/// then `dir` read-only, restored when dropped so the scratch folder can be removed.
struct ReadOnly {
    dir: PathBuf,
    files: Vec<PathBuf>,
}

impl ReadOnly {
    fn new(dir: &Path, files: &[PathBuf]) -> Result<Self> {
        for file in files {
            fs::set_permissions(file, fs::Permissions::from_mode(0o444))?;
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o555))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            files: files.to_vec(),
        })
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o755));
        for file in &self.files {
            let _ = fs::set_permissions(file, fs::Permissions::from_mode(0o644));
        }
    }
}

#[test]
fn s5b_a5_the_main_windows_and_the_attribution_share_one_writable_copy() -> Result<()> {
    // I30: an estate laid as the frozen one is — omp's folder and its WAL-mode model
    // cache read-only — is measured on one writable copy: every window reads the copy (never the
    // estate), the model cache is read there, and the shares, measured against that same run's
    // whole, meet the gate. (The slice-5 instrument read the estate itself: its lookups failed after
    // ~4.3 KB while the attribution's copies read the cache, and 174,560 > 9,462 was the result.)
    let scratch = tempfile::tempdir()?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &scratch.path().join("work"))?;
    into_wal(&agent.join("models.db"))?;
    let frozen = ReadOnly::new(&agent, &[agent.join("models.db"), agent.join("models.yml")])?;
    let omp = measure_omp(&agent, false, &|dir: &Path| {
        Probe::omp(dir, CountingFs::new())
    })?
    .context("the estate holds omp Sessions")?;
    drop(frozen);
    assert!(
        !omp.measured.starts_with(&agent) && !agent.starts_with(&omp.measured),
        "the windows read a copy, not the estate: {}",
        omp.measured.display()
    );
    for window in [&omp.cold, &omp.refresh] {
        assert!(!window.per_path.is_empty(), "the window read its sessions");
        for path in window.per_path.keys() {
            assert!(
                path.starts_with(&omp.measured),
                "{} was read outside the measured copy {}",
                path.display(),
                omp.measured.display()
            );
        }
    }
    let cache = omp
        .by_path
        .iter()
        .find(|a| a.path.file_name().is_some_and(|n| n == "models.db"))
        .context("models.db is attributed")?;
    assert!(
        cache.cold > 0,
        "the model cache was read in the copy, so its exclusion moved the cold window: {cache:?}"
    );
    assert_eq!(
        omp.allowance,
        file_len(&agent.join("models.yml")),
        "the allowance is the models file's size"
    );
    let missed = attribution_violations(
        "omp",
        &omp.by_path,
        omp.demanded,
        [
            omp.cold.outside_fs,
            omp.renewal.outside_fs,
            omp.refresh.outside_fs,
        ],
        omp.allowance,
    );
    assert_eq!(
        missed,
        Vec::<String>::new(),
        "one situation: the shares fit the copy's whole"
    );
    let text = Others {
        omp: Some(omp),
        opencode: None,
    }
    .render();
    for line in [
        "in-process omp cold: the copy's whole",
        "measured on the writable copy",
    ] {
        assert!(text.contains(line), "{line} is published:\n{text}");
    }
    Ok(())
}

#[test]
fn s5b_a5_an_unreadable_model_cache_fails_the_measurement_by_name() -> Result<()> {
    // I30: the copy the measurement reads is put in the failing situation —
    // a WAL-mode `models.db` and its folder read-only, so `SQLite` cannot make the `-shm` and every
    // window lookup fails. The real omp reader answers the window unknown, honestly; the instrument
    // must refuse to call that a measurement, by name.
    let scratch = tempfile::tempdir()?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &scratch.path().join("work"))?;
    into_wal(&agent.join("models.db"))?;
    let locked: std::cell::RefCell<Vec<ReadOnly>> = std::cell::RefCell::default();
    let measured = measure_omp(&agent, false, &|dir: &Path| {
        if let Ok(lock) = ReadOnly::new(dir, &[dir.join("models.db")]) {
            locked.borrow_mut().push(lock);
        }
        Probe::omp(dir, CountingFs::new())
    });
    // The measurement's own scratch could not remove the locked copy: unlock it and remove it here.
    let leftovers: Vec<PathBuf> = locked
        .borrow()
        .iter()
        .filter_map(|lock| lock.dir.parent().map(Path::to_path_buf))
        .collect();
    locked.borrow_mut().clear();
    for leftover in leftovers {
        let _ = fs::remove_dir_all(leftover);
    }
    let error = match measured {
        Ok(_) => panic!("a measurement whose model cache could not be read passed"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.starts_with("broken estate: omp cold") && error.contains("catalog"),
        "named by what broke: {error}"
    );
    Ok(())
}

#[test]
fn s5b_a5_an_unparseable_model_cache_fails_the_measurement_by_name() -> Result<()> {
    // I30, ADR-0053 decision 7: a cache SQLite reports as not a database reads every
    // window `CatalogMalformed`; the instrument must refuse that too (S-14), by name.
    let scratch = tempfile::tempdir()?;
    let agent = scratch.path().join("omp");
    lay_omp(&agent, &scratch.path().join("work"))?;
    fs::write(agent.join("models.db"), [b'x'; 4096])?;
    let error = match measure_omp(&agent, false, &|dir: &Path| {
        Probe::omp(dir, CountingFs::new())
    }) {
        Ok(_) => panic!("a measurement whose model cache could not be parsed passed"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.starts_with("broken estate: omp cold") && error.contains("catalog"),
        "named by what broke: {error}"
    );
    Ok(())
}

#[test]
fn s5b_a5_the_shares_are_judged_against_the_copys_whole_with_the_models_file_allowance() {
    // I30: per-path shares overlap — excluding `models.yml` changes the reader's path
    // through the cache — so their sum is compared with the copy's whole plus the models file's size
    // (and the counter's rounding, `QUIET_SLACK_BYTES`). Slice 4's desk numbers: models.yml 1,114,
    // models.db 114,932 against a whole of 115,958 — 88 bytes of overlap, inside a 535-byte file.
    let share = |name: &str, size: u64, cold: u64| Attributed {
        path: PathBuf::from(format!("/estate/omp/{name}")),
        size,
        cold,
        renewal: 0,
        refresh: 0,
    };
    let by_path = [
        share("models.yml", 535, 1_114),
        share("models.db", 200_000, 114_932),
    ];
    let attribution = |whole: u64, allowance: u64| {
        attribution_violations("omp", &by_path, 10, [whole, 0, 0], allowance)
            .into_iter()
            .filter(|m| m.starts_with("per-path attribution"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        attribution(115_958, 535),
        Vec::<String>::new(),
        "slice 4's overlap is allowed"
    );
    // 116,046 explained: allowed down to a whole of 116,046 − 535 − 64.
    assert_eq!(
        attribution(115_447, 535),
        Vec::<String>::new(),
        "the boundary"
    );
    let named = attribution(115_446, 535);
    assert_eq!(named.len(), 1, "one byte beyond: {named:?}");
    assert!(
        named[0].contains("the copy's whole 115446") && named[0].contains("allowance 535"),
        "{named:?}"
    );
    // Without the allowance the same overlap is a miss: the allowance is what accepts it.
    assert_eq!(attribution(115_958, 0).len(), 1);
    // Slice 5's desk: a whole measured where the cache could not be read. Named, whatever the file.
    assert_eq!(attribution(9_462, 1_649).len(), 1);
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn desk_comparison_instrument_starts_the_still_window_after_every_first_read() -> Result<()> {
    // I28: a stand-in that reads its selected transcript first (C5, about 1 % of the estate) and
    // every other one only after the overlay closes (`late`). With the settle, those first reads are
    // cold and the still window reads ~nothing; the control — the cold window ending at the selected
    // reading, as before slice 5b — puts them into the still window.
    if Harness::start()?.is_none() {
        bail!("the instrument's controls need a real WezTerm and /bin/zsh; nothing was measured");
    }
    let config = |settle| Config {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        estate: Estate::Fixtures,
        run: Duration::from_secs(12),
        settle,
    };
    let settled = run_once(&standin("late"), 1, &config(Settle::EveryDrawnRow))?;
    let control = run_once(&standin("late"), 1, &config(Settle::SelectedOnly))?;
    let half = settled.estate_bytes / 2;
    let still = |r: &RunResult| r.window("still").map_or(u64::MAX, |w| w.delta.rchar);
    let cold = |r: &RunResult| r.window("cold").map_or(0, |w| w.delta.rchar);
    assert!(
        settled.settled_ms.is_some() && cold(&settled) >= settled.estate_bytes,
        "the cold window ends after every first read: {settled:?}"
    );
    assert!(
        still(&settled) < 64 * 1024,
        "the still window starts after them and reads ~nothing: {:?}",
        settled.window("still")
    );
    assert_eq!(
        limit_violations(std::slice::from_ref(&settled), 100, None, None),
        Vec::<String>::new(),
        "the late stand-in meets every limit once its first reads are cold"
    );
    assert!(
        control.settled_ms.is_none() && cold(&control) < half && still(&control) > half,
        "without the settle the first reads land in the still window: cold {:?}, still {:?}",
        control.window("cold"),
        control.window("still")
    );
    println!(
        "{}",
        publish(&config(Settle::EveryDrawnRow), &[settled, control], 100)
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn desk_comparison_settles_every_drawn_row_of_the_built_cockpit() -> Result<()> {
    // I28: the walk over the built agentlemancer — the selection taken edge to edge, every agent row
    // opened with `I` until its ledger has settled, the protocol's selection restored. The estate is
    // laid as an operator's frozen one is given (Claude Code transcripts and a `state.json` tracking
    // them, the live fork pair's Lineage **expanded**, so its ancestor has a row of its own that no
    // count of a screen's rows recognises), so the instrument observes it read-only and runs no
    // append window. The estate's own Sessions are the independent check: every tracked Session —
    // the ancestor's included — must have been settled.
    if Harness::start()?.is_none() {
        bail!("the settle needs a real WezTerm and /bin/zsh; nothing was measured");
    }
    let estate = tempfile::tempdir()?;
    let work = estate.path().join("work");
    fs::create_dir_all(&work)?;
    let laid = lay_transcripts(&estate.path().join("claude"), &work)?;
    let group = CryptId::new(work);
    let cards: Vec<CardId> = laid
        .keys()
        .map(|session| CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.clone()),
        })
        .collect();
    agentlemancer_store::Store::open(estate.path().to_path_buf())?.save(
        &TrackingState::from_parts(TrackingStateParts {
            tracked: cards.iter().cloned().collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group.clone()],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::from([(group, cards.clone())]),
            lineage_expanded: [L1, L2]
                .iter()
                .map(|session| CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new((*session).to_owned()),
                })
                .collect(),
            seen: BTreeMap::new(),
            crypts_added: BTreeSet::new(),
            crypts_hidden: BTreeSet::new(),
            folded_chambers: BTreeSet::new(),
        }),
    )?;
    let config = Config {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        estate: Estate::Frozen(estate.path().to_path_buf()),
        run: Duration::from_secs(12),
        settle: Settle::EveryDrawnRow,
    };
    let cockpit = Binary {
        which: "candidate",
        path: agentlemancer_e2e::find_agentlemancer_bin()?,
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let result = run_once(&cockpit, 1, &config)?;
    let (ready, settled) = (
        result
            .ledger_ready_ms
            .context("the selected reading was observed")?,
        result.settled_ms.context("the settle ran")?,
    );
    assert!(settled >= ready, "the settle follows the selected reading");
    let visited = result
        .settled_sessions
        .as_ref()
        .context("the settle recorded the Sessions it settled")?;
    let tracked: BTreeSet<String> = laid.keys().cloned().collect();
    assert!(
        tracked.is_subset(visited) && visited.contains(L1) && visited.contains(L2),
        "every tracked Session, the expanded Lineage's ancestor included, was settled: visited \
         {visited:?} of {tracked:?}"
    );
    assert!(
        result.settled_rows.is_some_and(|rows| rows >= cards.len()),
        "an agent row for each of the {} Cards (and their attention copies) was visited: {result:?}",
        cards.len()
    );
    assert_eq!(
        result.unanswered, 0,
        "the cockpit answered every key after the walk"
    );
    Ok(())
}

/// Lays `count` Claude Code Sessions that read alike — one title, one folder, one project, ages
/// the list prints at minute granularity — as `projects/<dashed work>/<id>.jsonl`: each a human
/// prompt and an assistant answer with record uuids of its own (a shared uuid would prove a
/// Lineage and fold them). Answers the Session ids, in order.
fn lay_look_alikes(claude_home: &Path, work: &Path, count: usize) -> Result<Vec<String>> {
    let target = claude_home.join("projects").join(dir_name(work));
    fs::create_dir_all(&target)?;
    let mut ids = Vec::new();
    for n in 0..count {
        let id = format!("00000000-0000-4000-8000-{n:012}");
        let minute = n % 60;
        let records = [
            serde_json::json!({"type": "ai-title", "aiTitle": "same title", "sessionId": id}),
            serde_json::json!({
                "type": "user", "sessionId": id, "uuid": format!("10000000-0000-4000-8000-{n:012}"),
                "parentUuid": null, "isSidechain": false, "cwd": work,
                "timestamp": format!("2026-01-03T08:{minute:02}:00.000Z"),
                "origin": {"kind": "human"}, "promptSource": "typed", "userType": "external",
                "entrypoint": "cli", "version": "2.1.282",
                "message": {"role": "user", "content": "hello"},
            }),
            serde_json::json!({
                "type": "assistant", "sessionId": id, "uuid": format!("20000000-0000-4000-8000-{n:012}"),
                "parentUuid": format!("10000000-0000-4000-8000-{n:012}"), "isSidechain": false,
                "cwd": work, "timestamp": format!("2026-01-03T08:{minute:02}:30.000Z"),
                "message": {
                    "model": "claude-opus-5-5", "id": format!("msg_{n:012}"), "type": "message",
                    "role": "assistant", "content": [{"type": "text", "text": "hi"}],
                    "stop_reason": "end_turn", "stop_sequence": null,
                    "usage": {"input_tokens": 2, "output_tokens": 3,
                              "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0},
                },
            }),
        ];
        let text: Vec<String> = records.iter().map(ToString::to_string).collect();
        fs::write(target.join(format!("{id}.jsonl")), text.join("\n") + "\n")?;
        ids.push(id);
    }
    Ok(ids)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn desk_comparison_settles_fifty_five_rows_that_read_alike_on_the_built_cockpit() -> Result<()> {
    // D1 (round 3): fifty-five tracked Sessions with one title, one folder and ages the list prints
    // alike — more rows than the pane draws — are walked edge to edge. Comparing the selected line
    // of two screens takes the first row whose neighbour reads alike for the list's end (and an age
    // that ticks between two presses for a move); the cockpit's own `I` names each Session, so every
    // one must be in `settled_sessions` and the walk back up must meet the same rows. The walk
    // takes long (an overlay per row): the ages tick across it.
    if Harness::start()?.is_none() {
        bail!("the settle needs a real WezTerm and /bin/zsh; nothing was measured");
    }
    let estate = tempfile::tempdir()?;
    let work = estate.path().join("work");
    fs::create_dir_all(&work)?;
    let ids = lay_look_alikes(&estate.path().join("claude"), &work, 55)?;
    let group = CryptId::new(work);
    let cards: Vec<CardId> = ids
        .iter()
        .map(|session| CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.clone()),
        })
        .collect();
    agentlemancer_store::Store::open(estate.path().to_path_buf())?.save(
        &TrackingState::from_parts(TrackingStateParts {
            tracked: cards.iter().cloned().collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group.clone()],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::from([(group, cards)]),
            lineage_expanded: BTreeSet::new(),
            seen: BTreeMap::new(),
            crypts_added: BTreeSet::new(),
            crypts_hidden: BTreeSet::new(),
            folded_chambers: BTreeSet::new(),
        }),
    )?;
    let config = Config {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        estate: Estate::Frozen(estate.path().to_path_buf()),
        run: Duration::from_secs(12),
        settle: Settle::EveryDrawnRow,
    };
    let cockpit = Binary {
        which: "candidate",
        path: agentlemancer_e2e::find_agentlemancer_bin()?,
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let result = run_once(&cockpit, 1, &config)?;
    let visited = result
        .settled_sessions
        .as_ref()
        .context("the settle recorded the Sessions it settled")?;
    let tracked: BTreeSet<String> = ids.iter().cloned().collect();
    assert!(
        tracked.is_subset(visited),
        "every one of the 55 Sessions that read alike was settled: missing {:?}",
        tracked.difference(visited).collect::<Vec<_>>()
    );
    assert!(
        result.settled_rows.is_some_and(|rows| rows >= 55),
        "an agent row for each of the 55 Sessions was visited: {result:?}"
    );
    assert_eq!(
        result.unanswered, 0,
        "the cockpit answered every key after the walk"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn desk_comparison_walks_worktrees_whose_folders_wrap_in_the_overlay_on_the_built_cockpit()
-> Result<()> {
    // Round-1 F-1: two linked worktrees whose folders share a 110-character prefix — longer than
    // the sidebar's overlay is wide, so `I` draws `path:` alone on a row and the folder in chunks
    // after it — are two rows of the walk, each named by its whole folder. A subject read off the
    // `path:` row alone is one and the same for both (`project: …` only), and the walk would call
    // the move from one to the other an edge.
    if Harness::start()?.is_none() {
        bail!("the settle needs a real WezTerm and /bin/zsh; nothing was measured");
    }
    let estate = tempfile::tempdir()?;
    let sandbox = GitSandbox::new(&estate.path().join("git"))?;
    let repo = sandbox.root().join("repo");
    sandbox.git(
        sandbox.root(),
        &["init", "--quiet", &repo.to_string_lossy()],
    )?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    let long = "w".repeat(110);
    let linked: Vec<PathBuf> = ["alpha", "beta"]
        .iter()
        .map(|tail| sandbox.root().join(format!("{long}-{tail}")))
        .collect();
    for (branch, path) in ["alpha", "beta"].iter().zip(&linked) {
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &path.to_string_lossy(),
                "main",
            ],
        )?;
    }
    let ids = lay_look_alikes(&estate.path().join("claude"), &repo, 2)?;
    let group = CryptId::new(repo);
    let cards: Vec<CardId> = ids
        .iter()
        .map(|session| CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.clone()),
        })
        .collect();
    agentlemancer_store::Store::open(estate.path().to_path_buf())?.save(
        &TrackingState::from_parts(TrackingStateParts {
            tracked: cards.iter().cloned().collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group.clone()],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::from([(group, cards)]),
            lineage_expanded: BTreeSet::new(),
            seen: BTreeMap::new(),
            crypts_added: BTreeSet::new(),
            crypts_hidden: BTreeSet::new(),
            folded_chambers: BTreeSet::new(),
        }),
    )?;
    let config = Config {
        baseline: PathBuf::new(),
        candidate: PathBuf::new(),
        estate: Estate::Frozen(estate.path().to_path_buf()),
        run: Duration::from_secs(12),
        settle: Settle::EveryDrawnRow,
    };
    let cockpit = Binary {
        which: "candidate",
        path: agentlemancer_e2e::find_agentlemancer_bin()?,
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let result = run_once(&cockpit, 1, &config)?;
    let subjects = result
        .settled_subjects
        .as_ref()
        .context("the settle recorded the subjects it met")?;
    // The overlay's chunks are joined by one space: the folder is what they spell without them.
    let paths: BTreeSet<String> = subjects
        .iter()
        .flat_map(|subject| subject.lines())
        .filter_map(|line| line.strip_prefix("path: "))
        .map(|chunks| chunks.replace(' ', ""))
        .collect();
    for path in &linked {
        assert!(
            paths.contains(path.to_string_lossy().as_ref()),
            "the worktree {} was met as a row of its own, named by its whole folder: met {paths:?}",
            path.display()
        );
    }
    let visited = result
        .settled_sessions
        .as_ref()
        .context("the settle recorded the Sessions it settled")?;
    assert!(
        ids.iter().all(|id| visited.contains(id)),
        "both Sessions were settled: {visited:?}"
    );
    assert_eq!(
        result.unanswered, 0,
        "the cockpit answered every key after the walk"
    );
    Ok(())
}

// ================================================================================================
// Arc 20 slice 6 (ADR-0054, I29, I34): the settle and reading progress, the
// draw recorder, and the motion windows.
// ================================================================================================

#[test]
fn s6_a9_the_settle_never_takes_reading_progress_for_a_settled_ledger() {
    // I29: a first read under way says `reading <p>%` (or `reading`) where `pending` stood; it is
    // still a first read under way, never a settled ledger.
    for head in [
        "ledger: Claude Code transcript · reading 38%",
        "ledger: Claude Code transcript · reading 100%",
        "ledger: opencode database · reading",
        "ledger: omp session file - reading 0%",
    ] {
        assert!(!ledger_settled(head), "{head}");
    }
    assert!(ledger_settled(
        "ledger: Claude Code transcript · generation 2"
    ));
}

/// A `script` output log: its header line, `chunks` concatenated, its footer.
fn script_log(chunks: &[(&str, &[u8])]) -> (String, Vec<u8>) {
    let mut timing = String::from("H 0.000000 START_TIME 2026-10-31 18:01:22+00:00\n");
    let mut out = b"Script started on 2026-10-31 18:01:22+00:00 [COMMAND=\"x\"]\n".to_vec();
    for (delay, bytes) in chunks {
        let _ = writeln!(timing, "O {delay} {}", bytes.len());
        out.extend_from_slice(bytes);
    }
    timing.push_str("H 0.000000 DURATION 1.0\n");
    out.extend_from_slice(
        b"\nScript done on 2026-10-31 18:01:23+00:00 [COMMAND_EXIT_CODE=\"0\"]\n",
    );
    (timing, out)
}

#[test]
fn s6_frame_record_counts_every_draw_and_stamps_it() -> Result<()> {
    // Three draws: one whole in a chunk, one split across two chunks (stamped by the chunk that
    // completes it), one at the end of the last chunk.
    let (timing, out) = script_log(&[
        ("0.100000", b"\x1b[2J frame one \x1b[?25l"),
        ("0.250000", b"frame two \x1b[?"),
        ("0.050000", b"25l idle"),
        ("1.000000", b"frame three\x1b[?25l"),
    ]);
    let draws = frame_record::draws(&timing, &out)?;
    assert_eq!(
        draws,
        vec![
            Duration::from_millis(100),
            Duration::from_millis(400),
            Duration::from_millis(1_400)
        ]
    );
    assert_eq!(
        frame_record::draws_between(&draws, Duration::ZERO, Duration::from_millis(400)),
        1
    );
    // A timing log claiming bytes the output never had is refused, not read short.
    let mut short = out.clone();
    short.truncate(70);
    assert!(frame_record::draws(&timing, &short).is_err());
    assert!(frame_record::draws(&timing, b"no header line").is_err());
    Ok(())
}

#[test]
fn s6_frame_record_reads_inputs_on_the_same_clock() -> Result<()> {
    // Records are relative to the previous record of any kind; a signal record moves the clock.
    let timing = "H 0.000000 START_TIME x\nO 0.100000 5\nI 0.400000 1\nO 0.050000 6\n\
                  S 0.010000 SIGWINCH\nI 0.040000 1\n";
    assert_eq!(
        frame_record::inputs(timing)?,
        vec![Duration::from_millis(500), Duration::from_millis(600)]
    );
    Ok(())
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// Ten observed gathers: each starts at `k s + 50 ms` and lasts 40 ms (the wrapper's log, on the draw
/// log's clock).
fn gathers_of(seconds: u64) -> Vec<frame_record::Gather> {
    (0..seconds)
        .map(|k| frame_record::Gather {
            start: ms(k * 1_000 + 50),
            end: ms(k * 1_000 + 90),
        })
        .collect()
}

/// Ordinary wakes of two draws a gather: the ticker's at `k s + 60 ms` (10 ms after its gather starts) and
/// the gather's answer at `k s + 200 ms` (150 ms after).
fn ordinary_wakes(seconds: u64) -> Vec<Duration> {
    (0..seconds)
        .flat_map(|k| [ms(k * 1_000 + 60), ms(k * 1_000 + 200)])
        .collect()
}

/// Ordinary wakes of one draw a gather (the tick and its answer drained together), at `k s + 60 ms`.
fn single_wakes(seconds: u64) -> Vec<Duration> {
    (0..seconds).map(|k| ms(k * 1_000 + 60)).collect()
}

/// The profile an ordinary stream measures over its observed gathers, as a control window does.
fn profile_of(control: &[Duration], seconds: u64) -> frame_record::OrdinaryProfile {
    match frame_record::ordinary_profile(control, &gathers_of(seconds)) {
        Ok(profile) => profile,
        Err(error) => panic!("a periodic control measures a profile: {error}"),
    }
}

/// The accounting of `draws` over `[0, span)` with `extra` events beside the observed gathers' ordinary
/// events, the way a window is judged against the `profile` its control measured.
fn account_window(
    draws: &[Duration],
    seconds: u64,
    extra: Vec<frame_record::Event>,
    profile: &frame_record::OrdinaryProfile,
) -> frame_record::Accounting {
    let span = Duration::from_secs(seconds);
    let mut events =
        frame_record::ordinary_events(&gathers_of(seconds), Duration::ZERO, span, profile);
    events.extend(extra);
    frame_record::account(draws, &events)
}

#[test]
fn s6_accounting_explains_ordinary_wakes_keys_and_deadlines() {
    // The control against a false positive: observed gathers' two draws each, a key and its draw, a
    // predicted deadline's draw — every draw is explained and no ordinary wake is short.
    let profile = profile_of(&ordinary_wakes(10), 10);
    assert_eq!(profile.k, 2, "the tick's draw and its answer's");
    let mut draws = ordinary_wakes(10);
    draws.push(ms(3_520));
    draws.push(ms(7_000));
    let mut extra = frame_record::input_events(&[ms(3_500)]);
    extra.push(frame_record::deadline_event(ms(7_000)));
    let accounting = account_window(&draws, 10, extra, &profile);
    assert_eq!(accounting.unexplained, Vec::<Duration>::new());
    assert_eq!(accounting.short, Vec::<Duration>::new());
    assert_eq!(accounting.explained, draws.len());
    assert_eq!(
        frame_record::unexplained_violation("still", &accounting),
        None
    );
}

#[test]
fn s6_accounting_names_a_leak_wherever_it_lands() {
    // R3: capacity is exactly one per observed ordinal, never per second. A draw that is not an observed
    // gather's ordinary draw is named whether it lands between gathers, beside the ordinary draw inside its
    // envelope, or again every second.
    let control = single_wakes(10);
    let profile = profile_of(&control, 10);
    assert_eq!(profile.k, 1);
    let judged = |leaks: Vec<Duration>| {
        let mut draws = single_wakes(10);
        draws.extend(leaks);
        account_window(&draws, 10, Vec::new(), &profile)
    };
    // One cosmetic draw at 4.25 s, between gathers.
    let accounting = judged(vec![ms(4_250)]);
    assert_eq!(accounting.unexplained, vec![ms(4_250)]);
    let violation =
        frame_record::unexplained_violation("gap", &accounting).expect("one leaked wake is named");
    assert!(
        violation.starts_with("still frames: gap: 1 animation wake(s)"),
        "{violation}"
    );
    assert!(violation.contains("4.25s"), "{violation}");
    // A 1 Hz leak (ten of them) at the same offset in every second.
    let accounting = judged((0..10).map(|k| ms(k * 1_000 + 350)).collect());
    assert_eq!(accounting.unexplained.len(), 10, "a persistent leak");
    // A leak beside the ordinary draw, inside its envelope: that ordinal's capacity is one.
    let accounting = judged((0..10).map(|k| ms(k * 1_000 + 75)).collect());
    assert_eq!(
        accounting.unexplained.len(),
        10,
        "an envelope holds one draw"
    );
    // Two draws a gather: a third, inside the second ordinal's envelope, is named.
    let profile = profile_of(&ordinary_wakes(10), 10);
    let mut draws = ordinary_wakes(10);
    draws.push(ms(2_210));
    let accounting = account_window(&draws, 10, Vec::new(), &profile);
    assert_eq!(
        accounting.unexplained,
        vec![ms(2_210)],
        "a third draw in a full gather"
    );
}

#[test]
fn s6_a_recurring_main_thread_deadline_beside_one_ordinary_draw_is_named_by_name() {
    // The critic's negative control (D17): the control's gathers made two ordinary draws each; the
    // candidate makes one ordinary draw plus one erroneous main-thread deadline draw a second, between
    // the two ordinals. The old per-second allowance explained all twenty draws; observed capacity names
    // both the leak and the ordinary draw that is missing.
    let profile = profile_of(&ordinary_wakes(10), 10);
    let mut draws: Vec<Duration> = (0..10).map(|k| ms(k * 1_000 + 60)).collect();
    draws.extend((0..10).map(|k| ms(k * 1_000 + 130)));
    let accounting = account_window(&draws, 10, Vec::new(), &profile);
    assert_eq!(accounting.unexplained.len(), 10, "the leak, every second");
    assert_eq!(
        accounting.short.len(),
        10,
        "the answer draw that never came"
    );
    let violation = frame_record::unexplained_violation("overlay", &accounting)
        .expect("a recurring in-slot deadline fails by name");
    assert!(
        violation.contains("still frames: overlay: 10 animation wake(s) no event explains"),
        "{violation}"
    );
    assert!(
        violation.contains("10 ordinary wake(s) without their draw"),
        "{violation}"
    );
}

#[test]
fn s6_accounting_names_a_ten_hertz_clock_in_a_still_window() {
    let profile = profile_of(&ordinary_wakes(10), 10);
    let mut draws = ordinary_wakes(10);
    draws.extend((0..100).map(|n| ms(n * 100 + 30)));
    let accounting = account_window(&draws, 10, Vec::new(), &profile);
    assert!(
        accounting.unexplained.len() >= 60,
        "a 10 Hz clock cannot hide among the gathers: {}",
        accounting.unexplained.len()
    );
    let violation = frame_record::unexplained_violation("overlay", &accounting)
        .expect("a 10 Hz clock in a still window is named");
    assert!(
        violation.starts_with("still frames: overlay"),
        "{violation}"
    );
}

#[test]
fn s6_the_ordinary_profile_fails_the_run_instead_of_guessing() {
    let gathers = gathers_of(10);
    let none = frame_record::ordinary_profile(&[], &gathers).expect_err("no control draws");
    assert!(none.to_string().contains("drew nothing"), "{none}");
    // Gathers that made different counts are not a control.
    let mut uneven = ordinary_wakes(10);
    uneven.retain(|draw| *draw != ms(5_200));
    let error = frame_record::ordinary_profile(&uneven, &gathers).expect_err("5 s has one draw");
    assert!(error.to_string().contains("not uniform"), "{error}");
    // Four draws a gather is not periodic.
    let four: Vec<Duration> = (0..10)
        .flat_map(|k| [60, 120, 200, 260].map(|at| ms(k * 1_000 + at)))
        .collect();
    let error = frame_record::ordinary_profile(&four, &gathers).expect_err("four a gather");
    assert!(error.to_string().contains("not periodic"), "{error}");
    // Two ordinals closer than their margins (the real cockpit's: its answer lands ~30 ms after its tick)
    // are explained as a pair: one group of capacity two, and a third draw inside it is still named.
    let close: Vec<Duration> = (0..10)
        .flat_map(|k| [ms(k * 1_000 + 60), ms(k * 1_000 + 110)])
        .collect();
    let merged = frame_record::ordinary_profile(&close, &gathers).expect("a merged pair");
    assert_eq!(merged.k, 2);
    assert_eq!(merged.groups.len(), 1, "one group");
    assert_eq!(merged.groups[0].capacity, 2);
    let mut third = close.clone();
    third.push(ms(3_130));
    let events = frame_record::ordinary_events(&gathers, Duration::ZERO, ms(10_000), &merged);
    let accounting = frame_record::account(&third, &events);
    assert_eq!(
        accounting.unexplained,
        vec![ms(3_130)],
        "a third draw in a pair's window"
    );
    assert_eq!(accounting.short, Vec::<Duration>::new());
    // Disjoint ordinals stay two groups of one.
    let apart = frame_record::ordinary_profile(&ordinary_wakes(10), &gathers).expect("two groups");
    assert_eq!(apart.groups.len(), 2);
    // Fewer than three gathers measure nothing.
    let error = frame_record::ordinary_profile(&ordinary_wakes(2), &gathers_of(2))
        .expect_err("two gathers");
    assert!(error.to_string().contains("three are needed"), "{error}");
}

#[test]
fn s6_gathers_are_clustered_from_the_wrappers_log() {
    let base: u128 = 1_000_000_000_000;
    let to_log = |ns: u128| Duration::from_nanos(u64::try_from(ns - base).unwrap_or(0));
    let line = |start_ms: u128, end_ms: u128, kind: &str| {
        format!(
            "{} {} none {kind}\n",
            base + start_ms * 1_000_000,
            base + end_ms * 1_000_000
        )
    };
    // The held first gather (`list` waits 5 s), then two ticks of `list` + `list-clients`, and a
    // preview's `get-text` that is no part of any gather.
    let log = [
        line(0, 5_000, "cli list").replacen(" none ", " expired ", 1),
        line(5_020, 5_060, "cli list-clients"),
        line(6_000, 6_030, "cli list"),
        line(6_040, 6_070, "cli list-clients"),
        line(6_500, 6_520, "cli get-text"),
        line(7_000, 7_030, "cli list"),
        line(7_040, 7_070, "cli list-clients"),
    ]
    .concat();
    let invocations = frame_record::parse_wrapper_log(&log).expect("a well-formed log");
    assert_eq!(invocations.len(), 7);
    let gathers = frame_record::gathers(&invocations, &to_log);
    assert_eq!(
        gathers,
        vec![
            frame_record::Gather {
                start: ms(6_000),
                end: ms(6_070)
            },
            frame_record::Gather {
                start: ms(7_000),
                end: ms(7_070)
            },
        ],
        "the held run is dropped and a get-text is no gather"
    );
    let error = frame_record::parse_wrapper_log("12 notanumber cli list\n").expect_err("malformed");
    assert!(error.to_string().contains("without an end"), "{error}");
    let error = frame_record::parse_wrapper_log("1 2 weird cli list\n").expect_err("unknown gate");
    assert!(error.to_string().contains("without a gate"), "{error}");
}

fn call(
    start_ms: u128,
    end_ms: u128,
    gate: frame_record::Gate,
    kind: &str,
) -> frame_record::Invocation {
    frame_record::Invocation {
        start_ns: start_ms * 1_000_000,
        end_ns: end_ms * 1_000_000,
        gate,
        kind: kind.to_owned(),
    }
}

const LIST: &str = "cli --no-auto-start list --format json";
const CLIENTS: &str = "cli --no-auto-start list-clients --format json";

#[test]
fn s6_the_hold_is_checked_against_the_call_deadline_and_the_exact_release() {
    use frame_record::Gate::{Expired, Released};
    // D19: the first gather's two gated calls, each held under production's 2 s call deadline.
    let held = vec![
        call(0, 1_650, Expired, LIST),
        call(1_660, 3_000, Released, CLIENTS),
    ];
    assert!(
        frame_record::check_held(&held, 2_500 * 1_000_000).is_ok(),
        "a release met by the call in progress is acknowledged"
    );
    // A call that ran as long as production's deadline would have been killed and its snapshot accepted as
    // `wezterm cli unreadable`: the hold is not the journey's.
    let killed = vec![call(0, 2_100, Expired, LIST)];
    let error =
        frame_record::check_held(&killed, 500 * 1_000_000).expect_err("outlived the deadline");
    assert!(
        error.to_string().contains("outlived the call deadline"),
        "{error}"
    );
    // A release the call in progress did not see (it ended `expired`) is the gate's end, not the release.
    let late = vec![
        call(0, 1_650, Expired, LIST),
        call(1_660, 3_300, Expired, CLIENTS),
    ];
    let error = frame_record::check_held(&late, 2_500 * 1_000_000).expect_err("not acknowledged");
    assert!(error.to_string().contains("not acknowledged"), "{error}");
    // A release after every held call ended: the gate expired first.
    let error =
        frame_record::check_held(&held, 3_500 * 1_000_000).expect_err("nothing in progress");
    assert!(
        error.to_string().contains("no held call was in progress"),
        "{error}"
    );
    let error = frame_record::check_held(&[], 0).expect_err("never held");
    assert!(error.to_string().contains("was not held"), "{error}");
}

#[test]
fn s6_the_held_gather_is_the_leading_run_cut_after_its_last_long_call() {
    use frame_record::Gate::{Expired, Released, Ungated};
    // The held `list`, the held `list-clients`, the follow-up gather the coalesced ticks owed (instant: the
    // release exists), a preview's `get-text` and a later tick's gather.
    let invocations = vec![
        call(0, 1_650, Expired, LIST),
        call(1_660, 3_250, Expired, CLIENTS),
        call(3_260, 3_300, Released, LIST),
        call(3_310, 3_340, Released, CLIENTS),
        call(3_500, 3_520, Ungated, "cli get-text --pane-id 3"),
        call(4_000, 4_030, Released, LIST),
    ];
    let held = frame_record::held_calls(&invocations);
    assert_eq!(
        held.len(),
        2,
        "the follow-up is not part of the hold: {held:?}"
    );
    assert_eq!(held[1].end_ns, 3_250 * 1_000_000);
    assert!(
        frame_record::held_calls(&invocations[2..]).is_empty(),
        "a first call that was not held is no hold"
    );
    assert_eq!(
        frame_record::leading_calls(&invocations).len(),
        4,
        "the follow-up gather merges into the leading run; a `get-text` and a later tick's gather do not"
    );
}

/// The `PATH` a fixture-owned child gets: the utilities the wrapper script runs (`date`, `sleep`), and
/// nothing inherited.
const FIXTURE_UTILITY_PATH: &str = "/usr/bin:/bin";
/// The outer bound of one wrapper-control call: past the wrapper's own hold (`GATE_HOLD_MS`) and the
/// cockpit's call deadline, so a hang is a named failure and never a stuck test.
const CONTROL_CALL_BOUND: Duration = Duration::from_secs(10);

/// The wrapper as the control runs it: a cleared environment holding only fixture-owned roots under
/// `dir` and a fixed utility `PATH` — never the operator's `HOME`, `XDG_*` or `PI_CODING_AGENT_DIR`.
fn sealed_wrapper_command(dir: &Path, wrapper: &Path, argv: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new(wrapper);
    command
        .env_clear()
        .current_dir(dir)
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("xdg-config"))
        .env("XDG_DATA_HOME", dir.join("xdg-data"))
        .env("XDG_STATE_HOME", dir.join("xdg-state"))
        .env("XDG_CACHE_HOME", dir.join("xdg-cache"))
        .env("PI_CODING_AGENT_DIR", dir.join("pi-agent"))
        .env("PATH", FIXTURE_UTILITY_PATH)
        .args(argv);
    command
}

/// A control fixture: a `real` stand-in (`real_body` is its script after the shebang), the release
/// marker, the log and the wrapper script, all under `dir`.
fn control_fixture(dir: &Path, real_body: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let (real, release, log, wrapper) = (
        dir.join("real"),
        dir.join("release"),
        dir.join("log"),
        dir.join("wezterm"),
    );
    fs::write(&real, format!("#!/bin/sh\n{real_body}"))?;
    fs::write(
        &wrapper,
        frame_record::wrapper_script(&real, &release, &log),
    )?;
    for path in [&real, &wrapper] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok((wrapper, release, log))
}

/// The wrapper's gate, judged by the state it logs rather than by how long a call took: a held call
/// with no release runs to the wrapper's own bound and ends `Expired`, an ungated call never enters
/// the wait, and a release that appears once the wait has begun ends it `Released`.
#[test]
fn s6_the_wrapper_script_holds_inside_the_call_deadline_and_hears_the_release() -> Result<()> {
    use frame_record::Gate::{Expired, Released, Ungated};
    assert!(
        ms(frame_record::GATE_HOLD_MS) + ms(100) < frame_record::CALL_DEADLINE,
        "the wrapper's hold ends inside the cockpit's {:?} call deadline",
        frame_record::CALL_DEADLINE
    );
    let dir = tempfile::tempdir()?;
    let (wrapper, release, log) = control_fixture(dir.path(), "echo real \"$@\"\n")?;
    // The `sleep` the wrapper runs between its release checks, shimmed to mark that the wait began.
    let shims = dir.path().join("shims");
    fs::create_dir(&shims)?;
    let waiting = dir.path().join("waiting");
    agentlemancer_testkit::write_executable(
        &shims.join("sleep"),
        &format!(
            "#!/bin/sh\n: > '{}'\nPATH={FIXTURE_UTILITY_PATH} exec sleep \"$@\"\n",
            waiting.display()
        ),
    )?;
    let path = format!("{}:{FIXTURE_UTILITY_PATH}", shims.display());
    let run = |argv: &[&str]| -> Result<frame_record::Invocation> {
        if log.exists() {
            fs::remove_file(&log)?;
        }
        let mut command = sealed_wrapper_command(dir.path(), &wrapper, argv);
        command.env("PATH", &path);
        let output = agentlemancer_e2e::bounded::run_bounded(
            command,
            "the wezterm wrapper control",
            CONTROL_CALL_BOUND,
        )?;
        assert!(output.status.success(), "the wrapper keeps the real status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            format!("real {}", argv.join(" "))
        );
        let mut lines = frame_record::parse_wrapper_log(&fs::read_to_string(&log)?)?;
        assert_eq!(lines.len(), 1, "one call, one log line: {lines:?}");
        Ok(lines.remove(0))
    };
    // No release: held to the wrapper's own bound, and it says the bound ended it.
    let held = run(&["cli", "--no-auto-start", "list", "--format", "json"])?;
    assert_eq!(held.gate, Expired, "{held:?}");
    assert!(
        held.span() >= ms(frame_record::GATE_HOLD_MS),
        "an expired gate waited out its bound: {held:?}"
    );
    // Not a gated call: no wait at all.
    fs::remove_file(&waiting)?;
    let ungated = run(&["cli", "get-text", "--pane-id", "3"])?;
    assert_eq!(ungated.gate, Ungated, "{ungated:?}");
    assert!(!waiting.exists(), "an ungated call never entered the wait");
    // The release arrives once the wait has begun: the wait ends on it and says so.
    let writer = {
        let (release, waiting) = (release.clone(), waiting.clone());
        std::thread::spawn(move || -> Result<()> {
            let deadline = Instant::now() + CONTROL_CALL_BOUND;
            while !waiting.exists() {
                if Instant::now() >= deadline {
                    bail!("the gated call never began its wait");
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            fs::write(release, "")?;
            Ok(())
        })
    };
    let released = run(&["cli", "--no-auto-start", "list-clients", "--format", "json"])?;
    writer
        .join()
        .map_err(|_| anyhow::anyhow!("the release writer panicked"))??;
    assert_eq!(released.gate, Released, "{released:?}");
    Ok(())
}

/// The inheritance control: the real `wezterm` stand-in, run through the wrapper, sees exactly the
/// fixture's roots and the fixed `PATH` — nothing of this process's `HOME`, `XDG_*`,
/// `PI_CODING_AGENT_DIR` or `PATH`, and no variable beyond the ones the fixture set (a shell adds only
/// `PWD`, `OLDPWD`, `SHLVL` and `_`).
#[test]
fn s6_the_wrapper_control_runs_in_a_sealed_environment() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let seen = dir.path().join("seen");
    let (wrapper, _, _) = control_fixture(
        dir.path(),
        &format!("env > '{}'\necho real \"$@\"\n", seen.display()),
    )?;
    let output = agentlemancer_e2e::bounded::run_bounded(
        sealed_wrapper_command(dir.path(), &wrapper, &["cli", "get-text"]),
        "the sealed wezterm wrapper control",
        CONTROL_CALL_BOUND,
    )?;
    assert!(
        output.status.success(),
        "the sealed wrapper ran: {output:?}"
    );
    let text = fs::read_to_string(&seen)?;
    let env: BTreeMap<&str, &str> = text.lines().filter_map(|l| l.split_once('=')).collect();
    let root = dir.path();
    for (name, folder) in [
        ("HOME", "home"),
        ("XDG_CONFIG_HOME", "xdg-config"),
        ("XDG_DATA_HOME", "xdg-data"),
        ("XDG_STATE_HOME", "xdg-state"),
        ("XDG_CACHE_HOME", "xdg-cache"),
        ("PI_CODING_AGENT_DIR", "pi-agent"),
    ] {
        assert_eq!(
            env.get(name).copied(),
            root.join(folder).to_str(),
            "{name} is the fixture's own root; saw {text:?}"
        );
    }
    assert_eq!(env.get("PATH").copied(), Some(FIXTURE_UTILITY_PATH));
    let allowed = [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "PI_CODING_AGENT_DIR",
        "PATH",
        "PWD",
        "OLDPWD",
        "SHLVL",
        "_",
    ];
    let extra: Vec<&&str> = env.keys().filter(|name| !allowed.contains(name)).collect();
    assert!(
        extra.is_empty(),
        "inherited variables {extra:?} in {text:?}"
    );
    Ok(())
}

/// The deadline control: a wrapped `real` that never ends — and leaves a descendant holding its output —
/// is killed whole at the outer bound and reported by name, never waited on.
#[test]
fn s6_the_wrapper_control_is_bounded_by_an_outer_deadline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (wrapper, _, _) = control_fixture(dir.path(), "sleep 30 &\nwait\n")?;
    let began = Instant::now();
    let error = agentlemancer_e2e::bounded::run_bounded(
        sealed_wrapper_command(dir.path(), &wrapper, &["cli", "get-text"]),
        "a hung wezterm wrapper control",
        ms(400),
    )
    .expect_err("a child past the deadline is an error");
    assert!(
        error.to_string().contains("a hung wezterm wrapper control"),
        "{error}"
    );
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "the deadline cost {:?}",
        began.elapsed()
    );
    Ok(())
}

#[test]
fn s6_the_tick_trace_is_read_for_its_snapshots() {
    let text = "{\"gather_started_at\":1000,\"gather_ms\":3100,\"coalesced_ticks\":3,\"dropped_records\":0}\n\
                {\"event_at\":5,\"frame\":\"drawn\",\"dropped_records\":0}\n\
                {\"gather_started_at\":4200,\"gather_ms\":40,\"coalesced_ticks\":0,\"dropped_records\":0}\n";
    let found = frame_record::snapshots(text).expect("a well-formed trace");
    assert_eq!(
        found,
        vec![
            frame_record::Snapshot {
                start_ns: 1_000_000_000,
                gather: ms(3_100),
                coalesced: 3
            },
            frame_record::Snapshot {
                start_ns: 4_200_000_000,
                gather: ms(40),
                coalesced: 0
            },
        ],
        "key lines are no snapshot"
    );
    let dropped =
        "{\"gather_started_at\":1,\"gather_ms\":1,\"coalesced_ticks\":0,\"dropped_records\":2}\n";
    let error = frame_record::snapshots(dropped).expect_err("a dropped record");
    assert!(error.to_string().contains("dropped a record"), "{error}");
    let error = frame_record::snapshots("not json\n").expect_err("malformed");
    assert!(error.to_string().contains("malformed"), "{error}");
}

#[test]
fn s6_the_tickers_lattice_places_the_held_gathers_wakes_and_checks_the_trace() {
    // The phase: the gathers of a steady ticker start at one point of its period, wrapping included.
    let phase = frame_record::tick_phase(&[ms(5_050), ms(6_050), ms(7_050)]).expect("steady");
    assert_eq!(phase, ms(50));
    assert_eq!(
        frame_record::tick_phase(&[ms(1_990), ms(3_010), ms(4_000)]).expect("wrapping"),
        ms(0)
    );
    let error = frame_record::tick_phase(&[ms(50), ms(1_300), ms(2_050)]).expect_err("spread");
    assert!(error.to_string().contains("not steady"), "{error}");
    let error = frame_record::tick_phase(&[ms(50), ms(1_050)]).expect_err("two gathers");
    assert!(error.to_string().contains("three are needed"), "{error}");
    // The held gather spans 300 ms to 3 400 ms: wakes on the lattice at 1 050, 2 050 and 3 050 ms, each one
    // draw in the first ordinal's envelope (`k s + 20 ms` to `+ 100 ms` here).
    let profile = profile_of(&ordinary_wakes(10), 10);
    let held = frame_record::Gather {
        start: ms(300),
        end: ms(3_400),
    };
    let events = frame_record::tick_events(ms(50), held, 3, &profile, ms(0), ms(4_000))
        .expect("three wakes, as the trace says");
    assert_eq!(events.len(), 3);
    let ticks = [ms(1_060), ms(2_060), ms(3_060)];
    let accounting = frame_record::account(&ticks, &events);
    assert_eq!(
        accounting.unexplained,
        Vec::<Duration>::new(),
        "the ticker's own draws pass"
    );
    assert_eq!(accounting.short, Vec::<Duration>::new());
    // The review's cosmetic deadline, injected: between ticks, beside a tick, or recurring at 1 Hz — each
    // is named, and every tick draw it displaces is not.
    for injected in [vec![ms(1_560)], vec![ms(2_070)], vec![ms(1_560), ms(2_560)]] {
        let mut draws = ticks.to_vec();
        draws.extend(injected.iter().copied());
        let accounting = frame_record::account(&draws, &events);
        assert_eq!(
            accounting.unexplained.len(),
            injected.len(),
            "{injected:?}: {accounting:?}"
        );
        assert!(frame_record::unexplained_violation("title-held", &accounting).is_some());
    }
    // A tick whose draw never came while an injected draw stands elsewhere is `short`: required events
    // inside the window name the ordinary wake that drew nothing.
    let accounting = frame_record::account(&[ms(1_060), ms(3_060), ms(2_500)], &events);
    assert_eq!(accounting.unexplained, vec![ms(2_500)]);
    assert_eq!(accounting.short, vec![ms(2_020)]);
    // The lattice and the trace must agree, or the run fails naming both.
    let error = frame_record::tick_events(ms(50), held, 2, &profile, ms(0), ms(4_000))
        .expect_err("the trace saw two wakes");
    assert!(
        error.to_string().contains("disagrees with the trace"),
        "{error}"
    );
    // A window that holds only part of the hold requires nothing of the ticks outside it.
    let partial = frame_record::tick_events(ms(50), held, 3, &profile, ms(2_000), ms(3_200))
        .expect("same wakes");
    assert_eq!(
        partial.iter().filter(|event| event.required).count(),
        2,
        "the 2 050 and 3 050 ms wakes lie wholly inside; 1 050 ms does not"
    );
    // The held gather's first call may sit just before or just after the lattice point of the tick that
    // started it (the phase is a mean of such calls): that tick is the gather's own, never a wake folded into
    // it. First call 30 ms before the point at 50 ms, or 40 ms after it: the same three wakes.
    for start in [ms(20), ms(90)] {
        let near = frame_record::Gather {
            start,
            end: ms(3_400),
        };
        let events = frame_record::tick_events(ms(50), near, 3, &profile, ms(0), ms(4_000))
            .expect("its own tick is not a wake");
        assert_eq!(events.len(), 3, "first call at {start:?}");
    }
}

#[test]
fn s6_frame_events_come_only_from_what_the_census_saw() {
    let base = Instant::now();
    let at = |millis: u64| base + ms(millis);
    let to_log = |instant: Instant| instant.duration_since(base);
    // A steady set builds no event: a strict-still window has no Frame cause to hide behind.
    let steady: Vec<(Instant, usize)> = (0..100).map(|n| (at(n * 10), 9)).collect();
    assert_eq!(frame_record::frame_events(&steady, 9, &to_log), Vec::new());
    // A tenth task for a second (the shimmer's clock): one event, capacity ceil((990 + 10) / 100) + 1.
    let moving: Vec<(Instant, usize)> = (0..200)
        .map(|n| (at(n * 10), if (50..150).contains(&n) { 10 } else { 9 }))
        .collect();
    let events = frame_record::frame_events(&moving, 9, &to_log);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].capacity, 11);
    // Ten draws a second inside the census's run are explained; a clock the census never saw is not.
    let inside: Vec<Duration> = (0..10).map(|n| ms(550 + n * 100)).collect();
    assert_eq!(
        frame_record::account(&inside, &events).unexplained,
        Vec::<Duration>::new()
    );
    let outside: Vec<Duration> = (0..10).map(|n| ms(1_800 + n * 100)).collect();
    assert_eq!(
        frame_record::account(&outside, &events).unexplained.len(),
        10
    );
}

#[test]
fn s6_a_held_calls_threads_are_the_worlds_and_a_frame_clock_beside_them_is_not() {
    // D20: a gated `wezterm` call holds the runner's two drain threads for as long as it is held (1.6 s,
    // sustained), and a slow gather is no frame clock. The observed invocation takes exactly those two
    // out; a frame thread beside it is still one over the baseline, and the same two extra threads with
    // no observed call stay named.
    let base = Instant::now();
    let at = |millis: u64| base + ms(millis);
    let hold = (at(300), at(1_900));
    let held_only: Vec<(Instant, usize)> = (0..250)
        .map(|n| (at(n * 10), if (30..190).contains(&n) { 12 } else { 10 }))
        .collect();
    let net = frame_record::net_of_calls(&held_only, &[hold]);
    assert!(net.iter().all(|(_, tasks)| *tasks <= 10), "{net:?}");
    assert_eq!(frame_record::clock_over(&net, at(0), at(2_500), 10).over, 0);
    let beside: Vec<(Instant, usize)> = (0..250)
        .map(|n| (at(n * 10), if (30..190).contains(&n) { 13 } else { 10 }))
        .collect();
    let net = frame_record::net_of_calls(&beside, &[hold]);
    assert!(
        frame_record::clock_over(&net, at(0), at(2_500), 10).over >= 150,
        "a clock beside the held call is seen"
    );
    let unobserved = frame_record::net_of_calls(&held_only, &[]);
    assert!(
        frame_record::clock_over(&unobserved, at(0), at(2_500), 10).over >= 150,
        "two extra threads with no observed call are named"
    );
    // An ordinary gather's call (40 ms) is no sustained run and is not netted: the clock's thread is never
    // hidden by the padded span of every gather (measured on the built cockpit: 877 of 994 samples).
    let ordinary = frame_record::net_of_calls(&beside, &[(at(500), at(540))]);
    assert_eq!(
        ordinary, beside,
        "a call shorter than a sustained run takes nothing out"
    );
}

#[test]
fn s6_the_census_names_a_frame_clock_and_requires_one_where_the_list_moves() {
    // D11: the frame clock is a thread. Synthetic samples at 10 ms: a steady set of 9 tasks, then a
    // tenth for 120 ms (a clock that lived one interval), then steady again.
    let base = Instant::now();
    let at = |ms: u64| base + Duration::from_millis(ms);
    let samples: Vec<(Instant, usize)> = (0..100)
        .map(|n| (at(n * 10), if (30..42).contains(&n) { 10 } else { 9 }))
        .collect();
    assert_eq!(
        frame_record::steady_baseline(&samples, at(0), at(290)).expect("a steady control"),
        9
    );
    let still = frame_record::clock_over(&samples, at(0), at(1_000), 9);
    assert_eq!(still.over, 12);
    let violation = frame_record::clock_violation("overlay", &still)
        .expect("a clock that lived one frame interval is named");
    assert!(
        violation.contains("the frame clock existed (12 of 100 samples"),
        "{violation}"
    );
    assert!(violation.contains("+0.30s"), "{violation}");
    let quiet = frame_record::clock_over(&samples, at(500), at(1_000), 9);
    assert_eq!(frame_record::clock_violation("gap", &quiet), None);
    // A control whose thread set moves is not a baseline.
    let error = frame_record::steady_baseline(&samples, at(0), at(1_000))
        .expect_err("9 to 10 tasks is not steady");
    assert!(error.to_string().contains("not steady"), "{error}");
    assert!(frame_record::steady_baseline(&samples, at(5_000), at(6_000)).is_err());
    // A moving window must show the clock nearly always; a deaf census fails the run.
    let moving: Vec<(Instant, usize)> = (0..100).map(|n| (at(n * 10), 10)).collect();
    let report = frame_record::clock_over(&moving, at(0), at(1_000), 9);
    assert!(frame_record::clock_required("still", &report).is_ok());
    let deaf = frame_record::clock_over(&samples, at(0), at(1_000), 9);
    let error = frame_record::clock_required("still", &deaf).expect_err("12 % is not 90 %");
    assert!(error.to_string().contains("deaf"), "{error}");
}

#[test]
fn s6_count_tasks_counts_a_task_directory_and_none_for_a_gone_process() {
    let dir = tempfile::tempdir().expect("a scratch directory");
    for task in ["1", "2", "3"] {
        fs::create_dir(dir.path().join(task)).expect("a task");
    }
    assert_eq!(frame_record::count_tasks(dir.path()), Some(3));
    fs::remove_dir(dir.path().join("2")).expect("a task ends");
    assert_eq!(frame_record::count_tasks(dir.path()), Some(2));
    assert_eq!(
        frame_record::count_tasks(&dir.path().join("gone")),
        None,
        "a process that is gone has no tasks to count"
    );
    assert_eq!(
        frame_record::task_dir(4_242),
        PathBuf::from("/proc/4242/task")
    );
}

#[test]
fn s6_a_window_whose_stimulus_did_not_happen_fails_the_run() {
    assert!(frame_record::require("bout", "the bubble's pointer", true).is_ok());
    let error = frame_record::require("bout", "the bubble's pointer within 80 s", false)
        .expect_err("a missing stimulus is an error, never a skip");
    let message = error.to_string();
    assert!(
        message.contains("bout") && message.contains("pointer"),
        "{message}"
    );
}

/// One look of the motion windows (ADR-0054).
struct MotionLook {
    name: &'static str,
    config: &'static str,
    env: &'static str,
    /// A title screen, a tip line and a sprite exist (immersive, with animation on or off).
    #[cfg(feature = "desk-checks")]
    immersive: bool,
    /// `[list] animation = "on"`: today's shimmer and Busy glyph exist.
    animates: bool,
    /// Immersive with animation on: effects, bouts and a rotating tip exist.
    #[cfg(feature = "desk-checks")]
    moving: bool,
    /// The bout's drawn-change instants in this look's cells (ADR-0054; its start and end draw nothing).
    #[cfg(feature = "desk-checks")]
    bout_instants: &'static [u64],
}

/// The instants (ms from the bout's start) at which what is drawn changes (ADR-0054): neither
/// the start nor the end, which draw what rest draws.
#[cfg(feature = "desk-checks")]
const COLOUR_INSTANTS: [u64; 15] = [
    400, 1_200, 1_600, 2_000, 2_400, 2_800, 3_200, 3_400, 3_600, 4_000, 4_400, 4_800, 5_200, 5_400,
    5_600,
];
#[cfg(feature = "desk-checks")]
const ASCII_INSTANTS: [u64; 11] = [
    400, 1_200, 2_000, 2_400, 3_200, 3_400, 3_600, 4_000, 4_800, 5_200, 5_400,
];
#[cfg(feature = "desk-checks")]
const FLAT_INSTANTS: [u64; 2] = [400, 5_400];

const MOTION_LOOKS: [MotionLook; 5] = [
    MotionLook {
        name: "immersive",
        config: "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"on\"\n",
        env: "",
        #[cfg(feature = "desk-checks")]
        immersive: true,
        animates: true,
        #[cfg(feature = "desk-checks")]
        moving: true,
        #[cfg(feature = "desk-checks")]
        bout_instants: &COLOUR_INSTANTS,
    },
    MotionLook {
        name: "off",
        config: "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"off\"\n",
        env: "",
        #[cfg(feature = "desk-checks")]
        immersive: true,
        animates: false,
        #[cfg(feature = "desk-checks")]
        moving: false,
        #[cfg(feature = "desk-checks")]
        bout_instants: &[],
    },
    MotionLook {
        name: "ascii",
        config: "[theme]\nmode = \"immersive\"\ntier = \"ascii\"\n[list]\nanimation = \"on\"\n",
        env: "",
        #[cfg(feature = "desk-checks")]
        immersive: true,
        animates: true,
        #[cfg(feature = "desk-checks")]
        moving: true,
        #[cfg(feature = "desk-checks")]
        bout_instants: &ASCII_INSTANTS,
    },
    MotionLook {
        name: "no-color",
        config: "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"on\"\n",
        env: "NO_COLOR=1 ",
        #[cfg(feature = "desk-checks")]
        immersive: true,
        animates: true,
        #[cfg(feature = "desk-checks")]
        moving: true,
        #[cfg(feature = "desk-checks")]
        bout_instants: &FLAT_INSTANTS,
    },
    MotionLook {
        name: "plain",
        config: "[theme]\nmode = \"plain\"\n[list]\nanimation = \"on\"\n",
        env: "",
        #[cfg(feature = "desk-checks")]
        immersive: false,
        animates: true,
        #[cfg(feature = "desk-checks")]
        moving: false,
        #[cfg(feature = "desk-checks")]
        bout_instants: &[],
    },
];

/// The pane's rows for the main windows (the mascot needs an empty corner) and for `offscreen` (the
/// list must overflow so its sections scroll away).
const MOTION_ROWS: u16 = 40;
const SHORT_ROWS: u16 = 12;

/// The `script` program on this process's `PATH`, or a failure naming it.
fn script_program() -> Result<PathBuf> {
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .map(|dir| dir.join("script"))
        .find(|path| path.is_file())
        .context("util-linux `script` is not on PATH: the draw recorder needs it")
}

/// Whether the list moves by itself with animation on (a NEEDS YOU or WORKING section or a Busy row
/// is drawn, in any glyph tier — bugfix-3 #15): its still windows then hold today's frames and are
/// reported, not judged.
fn moves_by_itself(screen: &str) -> bool {
    draws_section_header(screen) || draws_busy_row(screen)
}

/// The tip line's words (`tip: …` of either mark), if the screen draws one.
fn tip_words(screen: &str) -> Option<String> {
    screen
        .lines()
        .find_map(|line| line.split_once("tip: "))
        .map(|(_, words)| words.trim().to_owned())
}

/// A cockpit under the draw recorder in a private mux: the pane, its pid, its logs and the gate
/// that holds its first `wezterm cli list`.
struct Cockpit {
    harness: Harness,
    sidebar: u64,
    pid: u32,
    began: Instant,
    timing: PathBuf,
    out: PathBuf,
    release: PathBuf,
    /// The `wezterm` wrapper's log: `<start ns> <end ns> <gate> <argv…>` per invocation (D19).
    wrapper_log: PathBuf,
    /// The cockpit's tick trace (`AGENTLEMANCER_TICK_TRACE`): each gather's `coalesced_ticks` (D20).
    trace: PathBuf,
    /// The wall instant (and the epoch time) of the sync key and the log time of its input record.
    sync: std::cell::Cell<Option<(Instant, std::time::SystemTime, Duration)>>,
    /// Samples the cockpit's task count every 10 ms from its start (ADR-0054).
    census: std::cell::RefCell<Option<frame_record::CensusGuard>>,
    _scratch: tempfile::TempDir,
}

impl Cockpit {
    /// Starts `binary` in `look` under `script` with a `wezterm` wrapper first on its `PATH` that holds
    /// every `cli list` until `release` exists (ADR-0054); `held` false releases it at once.
    fn start(
        binary: &Binary,
        look: &MotionLook,
        config: &Config,
        rows: u16,
        held: bool,
    ) -> Result<Self> {
        let lua = format!("config.initial_cols = 92\nconfig.initial_rows = {rows}");
        let Some(harness) = Harness::start_with_mux_lua(&lua)? else {
            bail!("desk_comparison_motion needs a real WezTerm and /bin/zsh; nothing was measured");
        };
        harness.write_config_verbatim(look.config)?;
        lay_estate(&harness, &config.estate)?;
        lay_spell_bar(&harness)?;
        let scratch = tempfile::tempdir()?;
        let release = scratch.path().join("release");
        if !held {
            fs::write(&release, "")?;
        }
        let bin = scratch.path().join("bin");
        fs::create_dir(&bin)?;
        let real = Harness::wezterm_dir()
            .context("the wezterm directory is known once a harness started")?
            .join("wezterm");
        let wrapper = bin.join("wezterm");
        let wrapper_log = scratch.path().join("wezterm.log");
        // Not an `exec`: the wrapper stamps the start (before the gate), holds a gated call at most
        // `GATE_HOLD_MS` — inside the cockpit's own 2 s call deadline (D19) — runs the real `wezterm`, stamps
        // the end and appends one line, so every gather the cockpit makes is observed (ADR-0054).
        fs::write(
            &wrapper,
            frame_record::wrapper_script(&real, &release, &wrapper_log),
        )?;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755))?;
        let (pid_file, trace) = (
            scratch.path().join("pid"),
            scratch.path().join("trace.jsonl"),
        );
        let (timing, out, input) = (
            scratch.path().join("timing"),
            scratch.path().join("out"),
            scratch.path().join("in"),
        );
        let command = format!(
            "echo $$ > '{}'; exec env PATH='{}':\"$PATH\" {}AGENTLEMANCER_TICK_TRACE='{}' '{}'",
            pid_file.display(),
            bin.display(),
            look.env,
            trace.display(),
            binary.path.display()
        );
        let mut argv = frame_record::script_argv(&timing, &out, &input, &command);
        argv[0] = script_program()?.display().to_string();
        // `script -c` runs `command` with `$SHELL`, and with no `$SHELL` — the harness's cleared
        // environment — with the user's login shell from the password database; `command` is a POSIX
        // shell line (`$$`), which a login shell such as fish does not run (the development machine, slice 6's desk).
        let argv: Vec<String> = ["/usr/bin/env".to_owned(), "SHELL=/bin/sh".to_owned()]
            .into_iter()
            .chain(argv)
            .collect();
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        let began = Instant::now();
        let sidebar = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &argv)?;
        let pid: u32 = harness.wait_for("the cockpit's pid", |_| {
            Ok(fs::read_to_string(&pid_file)
                .ok()
                .and_then(|text| text.trim().parse().ok()))
        })?;
        Ok(Self {
            harness,
            sidebar,
            pid,
            began,
            timing,
            out,
            release,
            wrapper_log,
            trace,
            sync: std::cell::Cell::new(None),
            census: std::cell::RefCell::new(Some(frame_record::census_start(
                frame_record::task_dir(pid),
                Duration::from_millis(10),
            ))),
            _scratch: scratch,
        })
    }

    /// Sends `Esc` (a no-op at every point it is used) and ties the wall clock to the log's: the
    /// input record it earns is the log time of this instant.
    fn sync(&self) -> Result<()> {
        let before = frame_record::inputs(&fs::read_to_string(&self.timing)?)?.len();
        let (wall, epoch) = (Instant::now(), std::time::SystemTime::now());
        self.harness.send(self.sidebar, "\u{1b}")?;
        let log = self
            .harness
            .wait_for("the sync key in the input log", |_| {
                let inputs = frame_record::inputs(&fs::read_to_string(&self.timing)?)?;
                Ok((inputs.len() > before).then(|| inputs[inputs.len() - 1]))
            })?;
        self.sync.set(Some((wall, epoch, log)));
        Ok(())
    }

    /// The log time of a wall instant, through the sync key.
    fn log_time(&self, at: Instant) -> Result<Duration> {
        let (wall, _, log) = self.sync.get().context("the log was never synced")?;
        Ok(if at >= wall {
            log + (at - wall)
        } else {
            log.saturating_sub(wall - at)
        })
    }

    /// The log time of a wrapper stamp (`date +%s%N`, nanoseconds since the epoch), through the sync key.
    fn epoch_log_time(&self, ns: u128) -> Duration {
        let Some((_, epoch, log)) = self.sync.get() else {
            return Duration::ZERO;
        };
        let synced = epoch
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let nanos = |value: u128| u64::try_from(value).unwrap_or(u64::MAX);
        if ns >= synced {
            log + Duration::from_nanos(nanos(ns - synced))
        } else {
            log.saturating_sub(Duration::from_nanos(nanos(synced - ns)))
        }
    }

    /// The census clock's instant of a wrapper stamp (`date +%s%N`), through the sync key.
    fn epoch_instant(&self, ns: u128) -> Option<Instant> {
        let (wall, epoch, _) = self.sync.get()?;
        let synced = epoch
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos());
        let nanos = |value: u128| Duration::from_nanos(u64::try_from(value).unwrap_or(u64::MAX));
        if ns >= synced {
            Some(wall + nanos(ns - synced))
        } else {
            wall.checked_sub(nanos(synced - ns))
        }
    }

    /// The gathers the wrapper observed, on the draw log's clock (ADR-0054).
    fn gathers(&self) -> Result<Vec<frame_record::Gather>> {
        let log = fs::read_to_string(&self.wrapper_log).unwrap_or_default();
        let invocations = frame_record::parse_wrapper_log(&log)?;
        let found = frame_record::gathers(&invocations, &|ns| self.epoch_log_time(ns));
        if found.is_empty() {
            let kinds: std::collections::BTreeSet<&str> =
                invocations.iter().map(|call| call.kind.as_str()).collect();
            bail!(
                "the wezterm wrapper observed no gather: {} invocation(s) logged ({kinds:?}); the cockpit \
                 may not run `wezterm` from the wrapper's PATH",
                invocations.len()
            );
        }
        Ok(found)
    }

    /// Stops the census and answers its samples: `(when, tasks)` every 10 ms since the start.
    fn take_census(&self) -> Vec<(Instant, usize)> {
        self.census
            .borrow_mut()
            .take()
            .map(frame_record::CensusGuard::finish)
            .unwrap_or_default()
    }

    /// Writes the release — the journey's own — and answers the wall nanoseconds since the epoch it was
    /// written at, taken first: the call in progress at that instant is the one that must hear it
    /// (`check_held`).
    fn release_now(&self) -> Result<u128> {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        fs::write(&self.release, "")?;
        Ok(at)
    }

    /// Every invocation the wrapper has logged so far.
    fn invocations(&self) -> Result<Vec<frame_record::Invocation>> {
        frame_record::parse_wrapper_log(&fs::read_to_string(&self.wrapper_log).unwrap_or_default())
    }

    /// The first gather's held calls, checked against the cockpit's call deadline and `release_ns`, the
    /// release's own instant (D19).
    fn check_hold(&self, release_ns: u128) -> Result<()> {
        frame_record::check_held(
            &frame_record::leading_calls(&self.invocations()?),
            release_ns,
        )
    }

    /// Ends the pane and takes every observation a judgment needs, once.
    fn observe(&self) -> Result<Observed> {
        let (draws, inputs) = self.logs()?;
        // The threads of every subprocess wait the wrapper observed are the world's (a held call holds two
        // drain threads for 1.6 s): taken out, so the frame clock is still seen on top of them (D20).
        let calls: Vec<(Instant, Instant)> = self
            .invocations()?
            .iter()
            .filter_map(|call| {
                Some((
                    self.epoch_instant(call.start_ns)?,
                    self.epoch_instant(call.end_ns)?,
                ))
            })
            .collect();
        let census = frame_record::net_of_calls(&self.take_census(), &calls);
        let gathers = self.gathers()?;
        let calls = frame_record::held_calls(&self.invocations()?);
        let held = match (calls.first(), calls.last()) {
            (Some(first), Some(last)) => Some(frame_record::Gather {
                start: self.epoch_log_time(first.start_ns),
                end: self.epoch_log_time(last.end_ns),
            }),
            _ => None,
        };
        let snapshots =
            frame_record::snapshots(&fs::read_to_string(&self.trace).unwrap_or_default())?;
        Ok(Observed {
            draws,
            inputs,
            census,
            gathers,
            held,
            snapshots,
        })
    }

    /// Ends the pane and reads the draws and the inputs it logged.
    fn logs(&self) -> Result<(Vec<Duration>, Vec<Duration>)> {
        let _ = self
            .harness
            .cli(&["kill-pane", "--pane-id", &self.sidebar.to_string()])?;
        let timing = fs::read_to_string(&self.timing)?;
        Ok((
            frame_record::draws(&timing, &fs::read(&self.out)?)?,
            frame_record::inputs(&timing)?,
        ))
    }
}

/// What a window knows beyond the ordinary wakes and the keys: a deadline's wall instant (a bout's
/// drawn change, a tip's turn, an effect's colourless edge).
enum Extra {
    #[cfg(feature = "desk-checks")]
    Deadline(Instant),
    /// The window lies inside the held first gather: the ticker's wakes in it are placed on its lattice and
    /// checked against the tick trace (D20).
    HeldGather,
}

/// Everything a judgment reads, taken once (`Cockpit::observe`), so a control can judge the same
/// observations twice, once with a cosmetic deadline injected.
struct Observed {
    draws: Vec<Duration>,
    inputs: Vec<Duration>,
    census: Vec<(Instant, usize)>,
    gathers: Vec<frame_record::Gather>,
    /// The held first gather's span on the draw log's clock, when one was held.
    held: Option<frame_record::Gather>,
    snapshots: Vec<frame_record::Snapshot>,
}

/// The ticker's wakes inside the held first gather, as events (D20): placed on the lattice the cockpit's own
/// ordinary gathers show and checked against the tick trace's `coalesced_ticks` for that very gather — never
/// a per-second allowance.
fn held_ticks(
    cockpit: &Cockpit,
    observed: &Observed,
    control: &Control,
    from: Duration,
    to: Duration,
) -> Result<Vec<frame_record::Event>> {
    let held = observed
        .held
        .context("the held window found no held first gather in the wrapper's log")?;
    let apart = |a: Duration, b: Duration| a.abs_diff(b);
    let snapshot = observed
        .snapshots
        .iter()
        .copied()
        .filter(|snap| apart(cockpit.epoch_log_time(snap.start_ns), held.start) < ms(500))
        .min_by_key(|snap| apart(cockpit.epoch_log_time(snap.start_ns), held.start))
        .context("the tick trace has no snapshot for the held first gather")?;
    let after: Vec<Duration> = observed
        .gathers
        .iter()
        .filter(|gather| gather.start >= held.end)
        .map(|gather| gather.start)
        .collect();
    let phase = frame_record::tick_phase(&after)?;
    frame_record::tick_events(phase, held, snapshot.coalesced, &control.ordinary, from, to)
}

/// A window's world class (ADR-0054): what may legitimately move in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum World {
    /// Nothing moves by itself: any frame clock is named.
    Still,
    /// Animation is on and a NEEDS YOU or WORKING section or a Busy row is drawn at the window's start or
    /// end: the shimmer's and the Busy glyph's frame clock is legitimate, accounted by census-built Frame
    /// events.
    Moving,
    /// A cancellation window (`overlay`, `unfocused`, `offscreen`, `title-held` after its letters): no Frame
    /// event is built, whatever the world, so any frame and any sustained census run over the baseline is
    /// named.
    Cancelled,
}

/// One window of the motion run.
struct Span {
    name: String,
    start: Instant,
    end: Instant,
    /// Skipped at the start: the draws a window's own opening causes.
    skip: Duration,
    extras: Vec<Extra>,
    judged: bool,
    world: World,
    /// The census **must** see the frame clock here, or the instrument is deaf (ADR-0054).
    clock_required: bool,
    note: &'static str,
    delta: Delta,
}

/// The windows of one cockpit, run in order.
struct Spans<'a> {
    cockpit: &'a Cockpit,
    /// `[list] animation = "on"` in this look: only then can a world move by itself.
    animates: bool,
    list: Vec<Span>,
}

impl Spans<'_> {
    /// Runs `work` as the window `name` starting at `start` (now when `None`): its counters, its
    /// end, the extras it reports, and its world class from the screen before and after.
    fn run(
        &mut self,
        name: &str,
        start: Option<Instant>,
        skip: Duration,
        judged: bool,
        note: &'static str,
        work: &mut dyn FnMut() -> Result<Vec<Extra>>,
    ) -> Result<()> {
        let counters = read_counters(self.cockpit.pid)?;
        let start = start.unwrap_or_else(Instant::now);
        let before = self.cockpit.harness.text(self.cockpit.sidebar)?;
        let extras = work()?;
        let after = self.cockpit.harness.text(self.cockpit.sidebar)?;
        self.list.push(Span {
            name: name.to_owned(),
            start,
            end: Instant::now(),
            skip,
            extras,
            judged,
            world: if self.animates && (moves_by_itself(&before) || moves_by_itself(&after)) {
                World::Moving
            } else {
                World::Still
            },
            clock_required: false,
            note,
            delta: read_counters(self.cockpit.pid)?.since(&counters),
        });
        Ok(())
    }

    /// Marks the window just run a cancellation window: strict whatever the world.
    fn strict(&mut self) {
        if let Some(span) = self.list.last_mut() {
            span.world = World::Cancelled;
        }
    }
}

/// Sleeps until `at`.
fn sleep_until(at: Instant) {
    std::thread::sleep(at.saturating_duration_since(Instant::now()));
}

/// What the `off` look's `still` window measured, the independent control of every look
/// (ADR-0054): the ordinary wakes' draws per observed gather and the cockpit's steady task count,
/// with no animation able to exist in it.
#[derive(Clone)]
struct Control {
    ordinary: frame_record::OrdinaryProfile,
    tasks: usize,
}

/// The report, the violations and the control of `spans` against the cockpit's logs, wrapper log and
/// census. The control is the look's own `still` window when `control` is `None` (the `off` look) and the
/// given one otherwise.
fn judge(
    cockpit: &Cockpit,
    look: &MotionLook,
    spans: &[Span],
    control: Option<Control>,
) -> Result<(String, Vec<String>, Control)> {
    let observed = cockpit.observe()?;
    judge_with(cockpit, look, spans, control, &observed, &[])
}

/// [`judge`] over observations already taken, with `injected` draws added to the cockpit's own: a control's
/// cosmetic deadline (D20).
fn judge_with(
    cockpit: &Cockpit,
    look: &MotionLook,
    spans: &[Span],
    control: Option<Control>,
    observed: &Observed,
    injected: &[Duration],
) -> Result<(String, Vec<String>, Control)> {
    let mut draws = observed.draws.clone();
    draws.extend_from_slice(injected);
    draws.sort();
    let (census, gathers) = (&observed.census, &observed.gathers);
    let input_events = frame_record::input_events(&observed.inputs);
    let ticks = clock_ticks_per_second()?;
    let bounds = |span: &Span| -> Result<(Duration, Duration)> {
        Ok((
            cockpit.log_time(span.start).unwrap_or_default() + span.skip,
            cockpit.log_time(span.end)?,
        ))
    };
    let draws_in = |span: &Span| -> Result<Vec<Duration>> {
        let (from, to) = bounds(span)?;
        Ok(draws
            .iter()
            .copied()
            .filter(|at| *at >= from && *at < to)
            .collect())
    };
    let control = if let Some(control) = control {
        control
    } else {
        let still = spans
            .iter()
            .find(|span| span.name == "still")
            .context("the control look has no `still` window")?;
        let (from, to) = bounds(still)?;
        let inside: Vec<frame_record::Gather> = gathers
            .iter()
            .copied()
            .filter(|gather| gather.start >= from && gather.end < to)
            .collect();
        Control {
            ordinary: frame_record::ordinary_profile(&draws_in(still)?, &inside)?,
            tasks: frame_record::steady_baseline(census, still.start + still.skip, still.end)?,
        }
    };
    let mut report = String::new();
    let mut violations = Vec::new();
    for span in spans {
        let (from, to) = bounds(span)?;
        let inside = draws_in(span)?;
        let mut events = frame_record::ordinary_events(gathers, from, to, &control.ordinary);
        events.extend(input_events.iter().copied());
        for extra in &span.extras {
            match extra {
                #[cfg(feature = "desk-checks")]
                Extra::Deadline(at) => {
                    events.push(frame_record::deadline_event(cockpit.log_time(*at)?));
                }
                Extra::HeldGather => {
                    events.extend(held_ticks(cockpit, observed, &control, from, to)?);
                }
            }
        }
        // The frame clock is a cause only where the census saw it, and only in a moving, non-strict
        // window: a cancellation window builds none, so any frame there is unexplained.
        if span.world == World::Moving {
            let seen: Vec<(Instant, usize)> = census
                .iter()
                .copied()
                .filter(|(at, _)| *at >= span.start + span.skip && *at < span.end)
                .collect();
            events.extend(frame_record::frame_events(&seen, control.tasks, &|at| {
                cockpit.log_time(at).unwrap_or_default()
            }));
        }
        let accounting = frame_record::account(&inside, &events);
        let clock =
            frame_record::clock_over(census, span.start + span.skip, span.end, control.tasks);
        let seconds = to.saturating_sub(from).as_secs_f64();
        let cpu = small(span.delta.cpu_ticks)
            / small(ticks)
            / span
                .end
                .saturating_duration_since(span.start)
                .as_secs_f64()
                .max(f64::EPSILON)
            * 100.0;
        let _ = writeln!(
            report,
            "  {:<10} {:<13} {:<6} {seconds:>6.1}s draws {:>4} explained {:>4} unexplained {:>3} short {:>3} clock {:>4}/{:<4} cpu {cpu:.3}% rchar {}{}",
            look.name,
            span.name,
            match span.world {
                World::Still => "still",
                World::Moving => "moving",
                World::Cancelled => "cancel",
            },
            inside.len(),
            accounting.explained,
            accounting.unexplained.len(),
            accounting.short.len(),
            clock.over,
            clock.samples,
            span.delta.rchar,
            if span.judged { "" } else { span.note }
        );
        let window = format!("{} {}", look.name, span.name);
        if span.judged {
            violations.extend(frame_record::unexplained_violation(&window, &accounting));
            if span.world != World::Moving {
                violations.extend(frame_record::clock_violation(&window, &clock));
            }
        }
        if span.clock_required
            && let Err(error) = frame_record::clock_required(&window, &clock)
        {
            violations.push(error.to_string());
        }
    }
    Ok((report, violations, control))
}

/// The `title-held` window (ADR-0054; D19, D20), shared by the motion run and the held-gather control.
///
/// The wrapper holds each gated call (`cli list`, then `cli list-clients`) at most `GATE_HOLD_MS`, inside the
/// cockpit's own 2 s call deadline — a longer hold is killed by production and its snapshot accepted as
/// `wezterm cli unreadable`, ending the title by the gate's timing. The first gather is then held about 3 s;
/// the window ends 1.1 s into the second call (500 ms inside its bound). The title is **required** on screen at
/// the window's start and end, and the wrapper's log must show the second call still running at its end.
/// `letters` is the skip: in the colour looks the title's 14 letter frames light first. Afterwards the journey
/// releases the gate and the wrapper's log must show the call in progress acknowledging **that** release, none
/// outliving the call deadline (`check_hold`).
fn title_window(
    cockpit: &Cockpit,
    spans: &mut Spans<'_>,
    startup: &str,
    letters: Duration,
) -> Result<()> {
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    spans.run(
        "title-held",
        Some(cockpit.began),
        letters,
        true,
        "",
        &mut || {
            let screen = harness.wait_for_text(sidebar, "the held first gather's screen", |t| {
                t.contains(startup)
            })?;
            frame_record::require("title-held", startup, screen.contains(startup))?;
            cockpit.sync()?;
            harness.wait_for("the first held call's end in the wrapper's log", |_| {
                Ok((!cockpit.invocations()?.is_empty()).then_some(()))
            })?;
            sleep_until(Instant::now() + Duration::from_millis(1_100));
            let screen = harness.text(sidebar)?;
            frame_record::require(
                "title-held",
                "the title still drawn 1.1 s into the second held call, no `unreadable` notice, and that call still running",
                screen.contains(startup)
                    && !screen.contains("unreadable")
                    && cockpit.invocations()?.len() == 1,
            )?;
            Ok(vec![Extra::HeldGather])
        },
    )?;
    spans.strict();
    let released = cockpit.release_now()?;
    harness.wait_for_text(sidebar, "an agent row", |text| !agent_rows(text).is_empty())?;
    cockpit.check_hold(released)
}

/// The candidate over the estate in `look` under the draw recorder: every motion window
/// but `offscreen`. Answers the published lines and the violations; a stimulus that did not happen
/// is an error.
#[cfg(feature = "desk-checks")]
fn motion_run(
    binary: &Binary,
    look: &MotionLook,
    config: &Config,
    control: Option<Control>,
) -> Result<(String, Vec<String>, Control)> {
    let cockpit = Cockpit::start(binary, look, config, MOTION_ROWS, true)?;
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    let mut spans = Spans {
        cockpit: &cockpit,
        animates: look.animates,
        list: Vec::new(),
    };
    let pause = |seconds: u64| {
        move || -> Result<Vec<Extra>> {
            std::thread::sleep(Duration::from_secs(seconds));
            Ok(Vec::new())
        }
    };
    // The first gather is held: the title (plain: today's line) is drawn and stays still.
    let startup = if look.immersive {
        "Waiting for the first observation"
    } else {
        "observing the first tick..."
    };
    let letters = if look.moving {
        Duration::from_millis(2_000)
    } else {
        Duration::from_millis(1_000)
    };
    title_window(&cockpit, &mut spans, startup, letters)?;
    settle_drawn_rows(harness, sidebar, config.run.max(Duration::from_secs(60)))?;
    // The control and the windows after it are the same kind of world: the selection on a worktree row
    // (the tip line says `Space folds this row`; plain draws no tip and reads no preview at this width),
    // so the ordinary wakes of every window are the control's (ADR-0054).
    if look.immersive {
        let mut on_row = false;
        for _ in 0..60 {
            if tip_words(&harness.text(sidebar)?).is_some_and(|tip| tip.starts_with("Space folds"))
            {
                on_row = true;
                break;
            }
            harness.send(sidebar, "k")?;
        }
        frame_record::require("still", "the selection on a worktree row", on_row)?;
    }
    spans.run("still", None, Duration::ZERO, true, "", &mut pause(10))?;
    if let Some(still) = spans.list.last_mut() {
        still.clock_required = still.world == World::Moving;
    }
    harness.send(sidebar, "?")?;
    harness.wait_for_text(sidebar, "the key map", |text| text.contains("NAVIGATE"))?;
    spans.run(
        "overlay",
        None,
        Duration::from_millis(500),
        true,
        "",
        &mut pause(10),
    )?;
    spans.strict();
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the key map closed", |text| {
        !text.contains("NAVIGATE")
    })?;
    harness.send(sidebar, "\u{1b}[O")?;
    spans.run(
        "unfocused",
        None,
        Duration::from_millis(500),
        true,
        "",
        &mut pause(10),
    )?;
    spans.strict();
    harness.send(sidebar, "\u{1b}[I")?;
    // The tip: a worktree row offers `Space folds this row` and `I shows all facts` — two tips.
    let mut last_key = Instant::now();
    if look.immersive {
        let mut found = false;
        for _ in 0..60 {
            if tip_words(&harness.text(sidebar)?).is_some_and(|tip| tip.starts_with("Space folds"))
            {
                found = true;
                break;
            }
            harness.send(sidebar, "k")?;
            last_key = Instant::now();
        }
        frame_record::require(
            "tip",
            "a row offering two tips (Space folds this row, I shows all facts)",
            found,
        )?;
        let before = tip_words(&harness.text(sidebar)?);
        if look.moving {
            spans.run(
                "tip",
                Some(last_key),
                Duration::from_millis(500),
                true,
                "",
                &mut || {
                    sleep_until(last_key + Duration::from_secs(16));
                    Ok(vec![Extra::Deadline(last_key + Duration::from_secs(15))])
                },
            )?;
            let after = tip_words(&harness.text(sidebar)?);
            frame_record::require(
                "tip",
                "the tip line's words changed after 15 s",
                before != after,
            )?;
        } else {
            spans.run(
                "tip-frozen",
                None,
                Duration::from_millis(500),
                true,
                "",
                &mut pause(16),
            )?;
            let after = tip_words(&harness.text(sidebar)?);
            frame_record::require(
                "tip-frozen",
                "the first eligible tip stays on screen, unchanged",
                before.is_some() && before == after,
            )?;
        }
    } else {
        frame_record::require(
            "tip",
            "plain draws no tip",
            tip_words(&harness.text(sidebar)?).is_none(),
        )?;
    }
    if look.moving {
        // The first bout: a minute after the last key; the bubble's pointer marks it (any glyph tier).
        let spoke = harness.wait_for_within("the mascot's bubble", Duration::from_secs(80), |h| {
            Ok(bubble_drawn(&h.text(sidebar)?).then_some(()))
        });
        frame_record::require(
            "bout",
            "the bubble's pointer within 80 s of the last key",
            spoke.is_ok(),
        )?;
        // The pointer shows at 0.4 s, seen within one poll of it: the bout began about half a second ago.
        let bout_start = Instant::now()
            .checked_sub(Duration::from_millis(500))
            .unwrap_or_else(Instant::now);
        let instants = look.bout_instants;
        // Every tip turn a window holds is a deadline of its own (`last key + 15 s × n`; the selection is
        // on a row with two tips): the one other legitimate one-shot source in these windows.
        let tip_turns = |from: Instant, to: Instant| -> Vec<Extra> {
            (1..=20)
                .map(|turn| last_key + Duration::from_secs(15 * turn))
                .filter(|at| *at >= from && *at <= to)
                .map(Extra::Deadline)
                .collect()
        };
        spans.run(
            "bout",
            Some(bout_start),
            Duration::ZERO,
            true,
            "",
            &mut || {
                sleep_until(bout_start + Duration::from_secs(6));
                let mut extras: Vec<Extra> = instants
                    .iter()
                    .map(|ms| Extra::Deadline(bout_start + Duration::from_millis(*ms)))
                    .collect();
                extras.extend(tip_turns(bout_start, bout_start + Duration::from_secs(6)));
                Ok(extras)
            },
        )?;
        let gap_from = Instant::now();
        spans.run(
            "gap",
            None,
            Duration::from_millis(500),
            true,
            "",
            &mut || {
                std::thread::sleep(Duration::from_secs(10));
                Ok(tip_turns(gap_from, gap_from + Duration::from_secs(10)))
            },
        )?;
    }
    // An effect: Bury the tree's first agent row (the estate is the instrument's private copy). A
    // refused `b` fails the run: the Bury must be confirmed. Its row goes — or, when it was a Lineage
    // head, its Dead ancestor takes the place, so the row count need not drop (the operator's estate,
    // slice 6's desk): the footer's flash is the confirmation either way — `buried "<title>"` in the
    // necromancer words immersive speaks, `hid "<title>"` in plain's. The row is reached through the
    // tree, never "the list's last row": since every worktree is a row (`ADR-0037`) an estate's list
    // can end on a worktree row, where `b` buries nothing (Arc 21's desk, 2026-11-09).
    harness.select_tree_card(sidebar, 0)?;
    let rows_before = agent_rows(&harness.text(sidebar)?).len();
    let buried = Instant::now();
    spans.run(
        "effect",
        Some(buried),
        Duration::ZERO,
        false,
        " (the Bury's own wakes: reported)",
        &mut || {
            harness.send(sidebar, "b")?;
            let gone = harness.wait_for_text(sidebar, "the Bury confirmed", |text| {
                agent_rows(text).len() + 1 == rows_before
                    || text.lines().any(|line| {
                        let line = line.trim_start();
                        line.starts_with("buried \"") || line.starts_with("hid \"")
                    })
            });
            frame_record::require("effect", "a Bury was confirmed", gone.is_ok()).with_context(
                || match &gone {
                    Err(error) => format!("{error:#}"),
                    Ok(_) => String::new(),
                },
            )?;
            sleep_until(buried + Duration::from_secs(2));
            Ok(Vec::new())
        },
    )?;
    spans.run(
        "after-effect",
        None,
        Duration::ZERO,
        true,
        "",
        &mut pause(5),
    )?;
    // Arc 22 slice 4 (ADR-0058): the bar's first Spell cast by its digit — its 1500 ms Bar fade where the look
    // draws one — reported; then the settled bar, judged: it holds no frame clock and no deadline of its own (Rule V).
    let cast = Instant::now();
    spans.run(
        "spell-fade",
        Some(cast),
        Duration::ZERO,
        false,
        " (a Spell's cast and its fade: reported)",
        &mut || {
            harness.send(sidebar, "1")?;
            let finished = harness.wait_for_text(sidebar, "the bar's Spell finished", |text| {
                text.contains("'Build' finished")
            });
            frame_record::require("spell-fade", "the bar's Spell finished", finished.is_ok())
                .with_context(|| match &finished {
                    Err(error) => format!("{error:#}"),
                    Ok(_) => String::new(),
                })?;
            sleep_until(cast + Duration::from_secs(2));
            Ok(Vec::new())
        },
    )?;
    spans.run(
        "after-spell-fade",
        None,
        Duration::ZERO,
        true,
        "",
        &mut pause(5),
    )?;
    let screen = harness.text(sidebar)?;
    let (report, mut violations, control) = judge(&cockpit, look, &spans.list, control)?;
    if !look.moving && (bubble_drawn(&screen) || screen.contains("All quiet")) {
        violations.push(format!("{}: a bubble without motion:\n{screen}", look.name));
    }
    Ok((report, violations, control))
}

/// A pane's rows as the mux reports them (`size.rows` of `wezterm cli list --format json`).
fn pane_rows(harness: &Harness, pane: u64) -> Result<u64> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: serde_json::Value = serde_json::from_str(&stdout)?;
    value
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry.get("pane_id").and_then(serde_json::Value::as_u64) == Some(pane))
        .and_then(|entry| entry.pointer("/size/rows"))
        .and_then(serde_json::Value::as_u64)
        .with_context(|| format!("the mux reports no size.rows for pane {pane}"))
}

/// Shortens the sidebar to about [`SHORT_ROWS`] **after** the settle (D21): a filler pane split below it takes
/// the rest of its rows and the cockpit is resized (its first resize cancels every motion, as a user's would).
/// The complete-facts reader (`I`) is only ever run at the tall height it supports.
fn shorten(harness: &Harness, sidebar: u64) -> Result<u64> {
    let tall = pane_rows(harness, sidebar)?;
    let cells = tall.saturating_sub(u64::from(SHORT_ROWS)).to_string();
    harness.cli(&[
        "split-pane",
        "--pane-id",
        &sidebar.to_string(),
        "--bottom",
        "--cells",
        &cells,
        "--",
        "/bin/sh",
    ])?;
    harness.wait_for("the sidebar to be short", |h| {
        let rows = pane_rows(h, sidebar)?;
        Ok((rows <= u64::from(SHORT_ROWS) + 2).then_some(rows))
    })
}

/// Whether the screen draws an agent row at all, **header or no header**, in any glyph tier: a short
/// list scrolled to its last row has scrolled its crypt header away, and `agent_rows` reads the tree
/// only below one.
fn offscreen_drawn(screen: &str) -> bool {
    draws_agent_row(screen)
}

/// Whether anything that moves by itself is drawn in a scrolled list, in any glyph tier (bugfix-3
/// #15): a NEEDS YOU or WORKING header, a Busy glyph on any agent row (read header-independently, see
/// [`offscreen_drawn`]) or the mascot's bubble.
fn offscreen_moves(screen: &str) -> bool {
    draws_section_header(screen) || draws_busy_row(screen) || mascot_speaks(screen)
}

/// What the `offscreen` window's wait accepts as the stimulus having happened (bugfix-3 #15, in any glyph tier): an
/// agent row drawn, header or no header, and nothing that moves by itself.
fn offscreen_ready(screen: &str) -> bool {
    offscreen_drawn(screen) && !offscreen_moves(screen)
}

/// What the bout's wait and the "a bubble without motion" check read: the mascot's bubble drawn, in any glyph tier.
fn bubble_drawn(screen: &str) -> bool {
    mascot_speaks(screen)
}

/// What the gauge's setup wait accepts: a Waiting agent's row and a Busy agent's row, in any glyph tier and on any
/// frame of the Busy glyph's turn.
fn waiting_and_busy_drawn(screen: &str) -> bool {
    let rows = agent_rows(screen);
    rows.iter()
        .any(|row| row_state(row) == Some(agentlemancer_core::domain::CardState::Waiting))
        && rows
            .iter()
            .any(|row| row_state(row) == Some(agentlemancer_core::domain::CardState::Busy))
}

/// `offscreen`: the list scrolled to its last row in a short pane, so no NEEDS YOU header, no
/// WORKING row and no Busy glyph is drawn — **required** from the screen — then 10 s, judged.
fn offscreen_run(
    binary: &Binary,
    look: &MotionLook,
    config: &Config,
    control: Control,
) -> Result<(String, Vec<String>)> {
    let cockpit = Cockpit::start(binary, look, config, MOTION_ROWS, false)?;
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    harness.wait_for_text(sidebar, "an agent row", |text| !agent_rows(text).is_empty())?;
    cockpit.sync()?;
    // D21: settle at the tall height the complete-facts reader supports; only then shorten the pane and
    // scroll. The final positioning is made after every helper that moves the selection, and the absence
    // of every motion source is **required** before the window and checked again after it.
    settle_drawn_rows(harness, sidebar, config.run.max(Duration::from_secs(60)))?;
    shorten(harness, sidebar)?;
    harness.send(sidebar, &"j".repeat(40))?;
    let shown = harness.wait_for_within(
        "the last row scrolled into the short list",
        Duration::from_secs(10),
        |h| {
            let text = h.text(sidebar)?;
            Ok(offscreen_ready(&text).then_some(text))
        },
    );
    frame_record::require(
        "offscreen",
        "agent rows drawn and no NEEDS YOU header, WORKING row, Busy glyph or mascot (the estate overflows the short pane)",
        shown.is_ok(),
    )
    .with_context(|| {
        format!(
            "the sidebar read:\n{}",
            harness.text(sidebar).unwrap_or_default()
        )
    })?;
    let mut spans = Spans {
        cockpit: &cockpit,
        animates: look.animates,
        list: Vec::new(),
    };
    spans.run(
        "offscreen",
        None,
        Duration::from_millis(500),
        true,
        "",
        &mut || {
            std::thread::sleep(Duration::from_secs(10));
            Ok(Vec::new())
        },
    )?;
    let after = harness.text(sidebar)?;
    frame_record::require(
        "offscreen",
        "still no NEEDS YOU header, WORKING row, Busy glyph or mascot after the window",
        !offscreen_moves(&after),
    )?;
    spans.strict();
    let (report, violations, _) = judge(&cockpit, look, &spans.list, Some(control))?;
    Ok((report, violations))
}

#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature), motion: needs $AGENTLEMANCER_E2E_BASELINE_BIN, \
            $AGENTLEMANCER_E2E_CANDIDATE_BIN, a real wezterm and util-linux script"]
fn desk_comparison_motion() -> Result<()> {
    let config = config_from(&|var| std::env::var_os(var))?;
    let candidate = Binary {
        which: "candidate",
        path: config.candidate.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let mut published = String::from("desk_comparison_motion (ADR-0054):\n");
    let mut violations = Vec::new();
    // The `off` look first: its `still` window is the independent control — the ordinary wakes and
    // the steady thread set with no animation able to exist — of every look, itself included.
    let order = MOTION_LOOKS
        .iter()
        .filter(|look| look.name == "off")
        .chain(MOTION_LOOKS.iter().filter(|look| look.name != "off"));
    let mut control = None;
    for look in order {
        let (report, missed, measured) = motion_run(&candidate, look, &config, control.clone())?;
        let control = control.get_or_insert(measured).clone();
        published.push_str(&report);
        violations.extend(missed);
        let (report, missed) = offscreen_run(&candidate, look, &config, control)?;
        published.push_str(&report);
        violations.extend(missed);
    }
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{published}");
    if !violations.is_empty() {
        bail!("{}", violations.join("\n"));
    }
    Ok(())
}

/// One look of the built cockpit's exercise (ADR-0054: before the gauge is claimed as a landing
/// gate): the estate, **a living Waiting agent and a living Busy one** (the stub agents, so a NEEDS YOU
/// section and a WORKING row are drawn and the shimmer and the Busy glyph are real), and a 10 s `still`
/// window judged by the instrument. Answers the report, the violations, the window's world class and the
/// control this look measured.
fn exercise_run(
    binary: &Binary,
    look: &MotionLook,
    config: &Config,
    control: Option<Control>,
) -> Result<(String, Vec<String>, bool, Control)> {
    let cockpit = Cockpit::start(binary, look, config, MOTION_ROWS, false)?;
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    let waiting = harness.start_fixture(Placement::NewTab, "gauge-waiting")?;
    harness.send_line(waiting, "busy ask the gauge")?;
    harness.send_line(waiting, "permission")?;
    let working = harness.start_fixture(Placement::NewTab, "gauge-busy")?;
    harness.send_line(working, "busy work the gauge")?;
    harness.wait_for_text(
        sidebar,
        "a Waiting row and a Busy row",
        waiting_and_busy_drawn,
    )?;
    // The fixtures' tabs were spawned after the cockpit, and WezTerm's mux reports a focus-out to the
    // pane it left: while the cockpit is unfocused it holds no frame clock (Q58, ADR-0054), so
    // the world would be still. The terminal's focus-in report puts it back in front of the window.
    harness.send(sidebar, "\u{1b}[I")?;
    cockpit.sync()?;
    settle_drawn_rows(harness, sidebar, config.run.max(Duration::from_secs(60)))?;
    let mut spans = Spans {
        cockpit: &cockpit,
        animates: look.animates,
        list: Vec::new(),
    };
    spans.run("still", None, Duration::ZERO, true, "", &mut || {
        std::thread::sleep(Duration::from_secs(10));
        Ok(Vec::new())
    })?;
    let moving = spans
        .list
        .last()
        .is_some_and(|span| span.world == World::Moving);
    if let Some(still) = spans.list.last_mut() {
        still.clock_required = still.world == World::Moving;
    }
    let (report, violations, control) = judge(&cockpit, look, &spans.list, control)?;
    Ok((report, violations, moving, control))
}

#[test]
#[ignore = "P6/P8 instrument control, motion (Arc 20 slice 6): needs a real wezterm and util-linux \
            script and the built `agentlemancer` (or $AGENTLEMANCER_E2E_CANDIDATE_BIN)"]
fn s6_the_gauge_sees_the_built_cockpits_clock_and_ordinary_wakes() -> Result<()> {
    // R3: before any motion window is trusted, the instrument is proved against the real binary with a
    // visible Waiting and Busy population. The `off` look measures the ordinary wakes (uniform per observed
    // gather) and the steady thread set while the world is moving; the immersive look with animation on must
    // show the shimmer's frame clock to the census (≥ 90 % of ≥ 10 samples) and have every draw explained
    // by an observed gather, a key or a census-observed run of the clock.
    let config = control_config()?;
    let candidate = Binary {
        which: "candidate",
        path: config.candidate.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let off = MOTION_LOOKS
        .iter()
        .find(|look| look.name == "off")
        .context("the off look")?;
    let immersive = MOTION_LOOKS
        .iter()
        .find(|look| look.name == "immersive")
        .context("the immersive look")?;
    let (off_report, off_violations, off_moving, control) =
        exercise_run(&candidate, off, &config, None)?;
    frame_record::require(
        "exercise off",
        "no animation can move with animation off",
        !off_moving,
    )?;
    let (report, violations, moving, _) =
        exercise_run(&candidate, immersive, &config, Some(control))?;
    frame_record::require(
        "exercise immersive",
        "a visible Waiting and Busy population: the world moves by itself",
        moving,
    )?;
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{off_report}{report}");
    let all: Vec<String> = off_violations.into_iter().chain(violations).collect();
    if !all.is_empty() {
        bail!("{}", all.join("\n"));
    }
    Ok(())
}

#[test]
#[ignore = "P6/P8 instrument control, motion (Arc 20 slice 6): needs a real wezterm and util-linux \
            script and the built `agentlemancer` (or $AGENTLEMANCER_E2E_CANDIDATE_BIN)"]
fn s6_the_gauge_accounts_a_held_gather_by_its_ticker_and_names_an_injected_deadline() -> Result<()>
{
    // D19/D20 against the built cockpit: while the first gather is held the cockpit's 1 s ticker keeps
    // waking and drawing; those draws are the world's, explained by the ticker's lattice and the tick
    // trace's `coalesced_ticks` for that very gather — no spare capacity — while a cosmetic deadline
    // injected into the same observed draws is named. The `plain` look: its startup line is today's
    // (`observing the first tick...`), the slice adds no motion to it, and the held-gather mechanics —
    // which this proves — are the same under every look the motion run judges.
    let config = control_config()?;
    let candidate = Binary {
        which: "candidate",
        path: config.candidate.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let off = MOTION_LOOKS
        .iter()
        .find(|look| look.name == "plain")
        .context("the plain look")?;
    let cockpit = Cockpit::start(&candidate, off, &config, MOTION_ROWS, true)?;
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    let mut spans = Spans {
        cockpit: &cockpit,
        animates: off.animates,
        list: Vec::new(),
    };
    title_window(
        &cockpit,
        &mut spans,
        "observing the first tick...",
        Duration::from_millis(1_000),
    )?;
    settle_drawn_rows(harness, sidebar, config.run.max(Duration::from_secs(60)))?;
    // Plain reads no preview and draws no tip, so the selection needs no positioning.
    frame_record::require(
        "still",
        "the plain look draws no tip",
        tip_words(&harness.text(sidebar)?).is_none(),
    )?;
    spans.run("still", None, Duration::ZERO, true, "", &mut || {
        std::thread::sleep(Duration::from_secs(6));
        Ok(Vec::new())
    })?;
    let observed = cockpit.observe()?;
    frame_record::require(
        "held-control",
        "the trace saw the ticker's wakes fold into the held gather (two or more)",
        observed
            .snapshots
            .iter()
            .any(|snapshot| snapshot.coalesced >= 2),
    )?;
    // As measured: every draw of the held window is explained — the ticker's wakes by the lattice.
    let (report, violations, control) =
        judge_with(&cockpit, off, &spans.list, None, &observed, &[])?;
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{report}");
    assert!(
        violations.is_empty(),
        "the ticker's own draws pass:\n{}",
        violations.join("\n")
    );
    // The same draws with a cosmetic deadline injected into the held window, and with a recurring 1 Hz one:
    // each is named, in the title window.
    let held = &spans.list[0];
    let (from, to) = (
        cockpit.log_time(held.start)? + held.skip,
        cockpit.log_time(held.end)?,
    );
    let middle = from + to.saturating_sub(from) / 2;
    let recurring: Vec<Duration> = (0..10)
        .map(|n| from + ms(250) + Duration::from_secs(n))
        .filter(|at| *at < to)
        .collect();
    for injected in [vec![middle], recurring] {
        let (_, violations, _) = judge_with(
            &cockpit,
            off,
            &spans.list,
            Some(control.clone()),
            &observed,
            &injected,
        )?;
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("plain title-held")),
            "an injected cosmetic deadline {injected:?} is named in the held window: {violations:?}"
        );
    }
    Ok(())
}

/// The control a look's own `still` window measures over the estate alone (no living agents): the ordinary
/// wakes and the steady thread set, as `motion_run` measures them in the `off` look.
fn estate_control(binary: &Binary, look: &MotionLook, config: &Config) -> Result<Control> {
    let cockpit = Cockpit::start(binary, look, config, MOTION_ROWS, false)?;
    let (harness, sidebar) = (&cockpit.harness, cockpit.sidebar);
    harness.wait_for_text(sidebar, "an agent row", |text| !agent_rows(text).is_empty())?;
    cockpit.sync()?;
    settle_drawn_rows(harness, sidebar, config.run.max(Duration::from_secs(60)))?;
    // On a worktree row (read from the selected line, not from a tip: the control is valid before and after
    // the tips exist), so no preview is read and the ordinary wakes are the windows' own kind.
    let mut on_row = false;
    for _ in 0..60 {
        if harness.sidebar(sidebar)?.marked() == agentlemancer_e2e::Marked::Worktree {
            on_row = true;
            break;
        }
        harness.send(sidebar, "k")?;
    }
    frame_record::require("still", "the selection on a worktree row", on_row)?;
    let mut spans = Spans {
        cockpit: &cockpit,
        animates: look.animates,
        list: Vec::new(),
    };
    spans.run("still", None, Duration::ZERO, true, "", &mut || {
        std::thread::sleep(Duration::from_secs(10));
        Ok(Vec::new())
    })?;
    Ok(judge(&cockpit, look, &spans.list, None)?.2)
}

#[test]
#[ignore = "P6/P8 instrument control, motion (Arc 20 slice 6): needs a real wezterm and util-linux \
            script and the built `agentlemancer` (or $AGENTLEMANCER_E2E_CANDIDATE_BIN)"]
fn s6_the_offscreen_runner_settles_tall_shortens_after_and_judges_both_presentations() -> Result<()>
{
    // D21 against the built cockpit: the settle runs at the tall height the complete-facts reader supports,
    // the pane is shortened and the list scrolled to its last row only afterwards, the absence of every
    // motion source is required before and after the 10 s window, and the window is judged — in immersive
    // and in plain. The control is the `off` look's own estate `still` window.
    let config = control_config()?;
    let candidate = Binary {
        which: "candidate",
        path: config.candidate.clone(),
        args: Vec::new(),
        cockpit: true,
        observe: Observe::Ledger,
    };
    let look = |name: &str| {
        MOTION_LOOKS
            .iter()
            .find(|look| look.name == name)
            .with_context(|| format!("the {name} look"))
    };
    let control = estate_control(&candidate, look("off")?, &config)?;
    let mut violations = Vec::new();
    let mut published = String::new();
    for name in ["immersive", "plain"] {
        let (report, missed) = offscreen_run(&candidate, look(name)?, &config, control.clone())?;
        published.push_str(&report);
        violations.extend(missed);
    }
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{published}");
    if !violations.is_empty() {
        bail!("{}", violations.join("\n"));
    }
    Ok(())
}

/// OP-14: both seats of the comparison are observed alike — the same settle and the same observation — and the
/// calibration runs the baseline in both. Red against the instrument that gave the baseline `Observe::TickTrace` and
/// settled only the candidate (the baseline measured against itself at +0.667 / +0.333 points).
#[test]
fn desk_comparison_observes_both_seats_alike() -> Result<()> {
    let config = Config {
        baseline: PathBuf::from("/configured/baseline"),
        candidate: PathBuf::from("/configured/candidate"),
        estate: Estate::Fixtures,
        run: Duration::from_secs(1),
        settle: Settle::EveryDrawnRow,
    };
    let seats = compare(&config, |binary, _run, given| {
        Ok((
            binary.which,
            format!("{:?}", binary.observe),
            given.settle == Settle::EveryDrawnRow,
        ))
    })?;
    for (which, observe, settles) in &seats {
        assert!(
            *settles && observe == "Ledger",
            "{which}'s seat is observed through the ledger and settled over every drawn row, like the other's: {observe}"
        );
    }
    let calibrating = calibration_config(&config);
    assert_eq!(
        calibrating.candidate, config.baseline,
        "the calibration puts the baseline binary in the candidate's seat"
    );
    assert_eq!(calibrating.baseline, config.baseline);
    let seats = compare(&calibrating, |binary, _run, _given| {
        Ok((binary.which, binary.path.clone()))
    })?;
    assert!(
        seats
            .iter()
            .all(|(_, path)| path == &PathBuf::from("/configured/baseline")),
        "every run of the calibration is the one baseline binary: {seats:?}"
    );
    Ok(())
}

/// OP-14: a binary measured against itself — two seats of equal idle CPU — misses no limit.
#[test]
fn desk_calibration_judges_equal_seats_clean() {
    let results = [
        idle_run("baseline", 100, 10.0),
        idle_run("candidate", 100, 10.0),
    ];
    assert_eq!(
        limit_violations(&results, 100, None, None),
        Vec::<String>::new()
    );
}

/// OP-14 (review finding D6): the standing calibration needs the **baseline alone** — `$AGENTLEMANCER_E2E_CANDIDATE_BIN`
/// is neither required nor read, and both seats are the baseline — while `desk_comparison`'s own configuration still
/// refuses a missing candidate by name.
#[test]
fn desk_calibration_needs_the_baseline_binary_alone() -> Result<()> {
    let baseline = std::env::current_exe()?.into_os_string();
    let only_baseline = |name: &str| (name == BASELINE_VAR).then(|| baseline.clone());
    let config = calibration_config_from_env(&only_baseline)?;
    assert_eq!(
        (&config.baseline, &config.candidate),
        (&config.baseline, &config.baseline),
        "the baseline is in both seats"
    );
    assert_eq!(config.baseline, PathBuf::from(&baseline));
    let refused = config_from(&only_baseline)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        refused.contains(CANDIDATE_VAR),
        "the comparison still names a missing candidate: {refused:?}"
    );
    Ok(())
}

// bugfix-3 slice 1, S1-A4 (#15): the gauge's own window predicates over frames the real renderer draws, in every glyph
// tier and both presentations (the library readers' per-tier pins are in `motion_stimulus_tiers.rs`).

/// A pane height at which the quiet world's list is scrolled to its last row: no crypt header, no chamber header
/// above the first agent row.
const SCROLLED_ROWS: u16 = 4;

/// The sidebar of the immersive mascot's first bout, a minute after the last input (ADR-0054).
const BOUT_MS: i64 = 61_000;

#[test]
fn s1_a4_offscreen_ready_accepts_a_scrolled_list_with_no_header_in_every_tier() {
    use motion_frames::{MODES, TIERS, W, draw, id, quiet, ui_of};
    for tier in TIERS {
        for mode in MODES {
            let mut ui = ui_of(mode, tier);
            ui.select(agentlemancer_ui::Selection::Card(id(
                agentlemancer_core::domain::HarnessKind::Opencode,
                "dead",
            )));
            let frame = draw(&mut ui, &quiet(), 0, W, SCROLLED_ROWS);
            let say = |what: &str| format!("{tier:?} {mode:?}: {what}:\n{frame}");
            assert!(
                !frame.contains("proj"),
                "{}",
                say("the test's premise: the crypt header is scrolled away")
            );
            assert!(
                !draws_section_header(&frame),
                "{}",
                say("the test's premise: no section header")
            );
            assert!(
                offscreen_drawn(&frame),
                "{}",
                say("an agent row is drawn with no header")
            );
            assert!(!offscreen_moves(&frame), "{}", say("nothing moves"));
            assert!(
                offscreen_ready(&frame),
                "{}",
                say("the window's wait accepts the frame")
            );
        }
    }
}

#[test]
fn s1_a4_offscreen_window_refuses_a_drawn_animated_section_header_in_every_tier() {
    use agentlemancer_core::domain::CardState;
    use motion_frames::{H, MODES, TIERS, W, draw, only, ui_of};
    for tier in TIERS {
        for mode in MODES {
            let mut ui = ui_of(mode, tier);
            let frame = draw(
                &mut ui,
                &only(CardState::Waiting, "waiting", "answer me"),
                0,
                W,
                H,
            );
            let say = |what: &str| format!("{tier:?} {mode:?}: {what}:\n{frame}");
            assert!(
                draws_section_header(&frame),
                "{}",
                say("the test's premise: a NEEDS YOU header")
            );
            assert!(
                !draws_busy_row(&frame),
                "{}",
                say("the test's premise: no Busy row")
            );
            assert!(
                !mascot_speaks(&frame),
                "{}",
                say("the test's premise: no bubble")
            );
            assert!(
                offscreen_moves(&frame),
                "{}",
                say("the header moves by itself")
            );
            assert!(
                !offscreen_ready(&frame),
                "{}",
                say("the window's wait refuses the frame")
            );
        }
    }
}

#[test]
fn s1_a4_the_bout_wait_reads_the_bubble_in_every_tier_and_only_the_bubble() {
    use motion_frames::{H, MODES, TIERS, W, draw, quiet, ui_of};
    for tier in TIERS {
        for mode in MODES {
            let mut ui = ui_of(mode, tier);
            let scene = quiet();
            let before = draw(&mut ui, &scene, 0, W, H);
            draw(&mut ui, &scene, 60_000, W, H);
            let speech = draw(&mut ui, &scene, BOUT_MS, W, H);
            let say = |what: &str, frame: &str| format!("{tier:?} {mode:?}: {what}:\n{frame}");
            assert!(
                !bubble_drawn(&before),
                "{}",
                say("no bubble before a bout", &before)
            );
            assert_eq!(
                bubble_drawn(&speech),
                mode == agentlemancer_ui::ThemeMode::Immersive,
                "{}",
                say(
                    "the bubble is read at a bout's speech in immersive only",
                    &speech
                )
            );
        }
    }
}

#[test]
fn s1_a4_the_setup_wait_accepts_a_waiting_and_a_busy_row_on_every_frame_in_every_tier() {
    use agentlemancer_core::domain::CardState;
    use motion_frames::{H, MODES, TIERS, W, draw, only, ui_of, world};
    for tier in TIERS {
        for mode in MODES {
            let scene = world();
            let mut ui = ui_of(mode, tier);
            let mut ms = 0_i64;
            while ms <= 6_000 {
                let frame = draw(&mut ui, &scene, ms, W, H);
                assert!(
                    waiting_and_busy_drawn(&frame),
                    "{tier:?} {mode:?} at {ms} ms: a Waiting and a Busy row:\n{frame}"
                );
                ms += agentlemancer_ui::FRAME_MILLIS;
            }
            for (state, title) in [
                (CardState::Waiting, "answer me"),
                (CardState::Busy, "working hard"),
            ] {
                let frame = draw(
                    &mut ui_of(mode, tier),
                    &only(state, "alone", title),
                    0,
                    W,
                    H,
                );
                assert!(
                    !waiting_and_busy_drawn(&frame),
                    "{tier:?} {mode:?}: a lone {state:?} row is not the pair:\n{frame}"
                );
            }
        }
    }
}
