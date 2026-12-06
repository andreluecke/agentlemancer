//! J16's state-driven production fixture for Arc 6.
//!
//! Every method drives a real sandboxed agentlemancer and controls blocked subprocess shims through
//! channels or files. The acceptance test receives observations, never timing measurements.
//!
//! # Shape of the fixture
//!
//! One `SnappyTickControl` root owns every control artefact:
//!
//! * `<root>/elapsed` — the injected monotonic elapsed value the running sidebar reads at each
//!   gather request (`AGENTLEMANCER_E2E_ELAPSED_MILLIS_FILE`).
//! * `<root>/commands` — the fixture's own append-only record of every [`ControlCommand`] issued.
//! * `<root>/observations.jsonl` — the shared append-only JSON-lines log both this fixture's
//!   PATH shims **and** the running sidebar's e2e probe write to (`run/e2e_probe.rs` names this
//!   exact file, `observations.jsonl`, inside the control root). Every debug build carries that
//!   probe; a release build has it only with `--features agentlemancer/e2e-probe`, and without
//!   it J16 fails saying so.
//! * `<root>/shims/` — the three executable forwarding shims (`wezterm`, `ps`, `git`).
//! * `<root>/gates/<probe>` — one file per probe holding its gate state
//!   (`armed` / `blocked <invocation>` / `released <invocation>`).
//! * `<root>/fails/<probe>` — a one-shot marker telling the next matching invocation to fail.
//! * `<root>/counters/<probe>` — the shared invocation counter each shim mints its number from.
//! * `<root>/world` — the currently selected [`DiscoveryWorld`], consumed by the shims for the
//!   unreadable-pane-list world.
//!
//! The subprocess shims are `/bin/sh` scripts (nothing but posix shell is needed on the
//! sandbox's own narrow `PATH`). Each invocation classifies itself by argv, appends a
//! `probe_called` observation, consumes a one-shot fail marker if one is armed, blocks behind an
//! armed gate until that exact invocation is released, and finally `exec`s the real binary the
//! fixture discovered. This lets the acceptance harness hold any one of the worker's subprocess
//! classes at a state-driven gate and release exactly the held invocation.
//!
//! No acceptance test in this arc sleeps: the polling loops live here, in the fixture's own
//! driver code, and the assertions in `tests/snappy_tick.rs` observe states the fixture exposes
//! after real synchronization happened.

// Operator amendment (2026-09-06): findings R55-T5-01, R55-T5-02 and R55-T5-03 of critic firing 52 were implemented by the operator after two coder attempts failed to emit a verdict; reviewers judge this as adversarially as any worker's change.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::{TrackingState, TrackingStateParts};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_store::Store;
use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;

/// The file holding the injected monotonic elapsed value the sidebar's e2e probe reads. The
/// binary's e2e probe mirrors this name; a unit test there pins the two together.
pub const ELAPSED_PATH_VAR: &str = "AGENTLEMANCER_E2E_ELAPSED_MILLIS_FILE";
/// The control root the sidebar's e2e probe appends `observations.jsonl` to (mirrored likewise).
pub const CONTROL_ROOT_VAR: &str = "AGENTLEMANCER_E2E_TICK_CONTROL_ROOT";
const TRACE_PATH_VAR: &str = "AGENTLEMANCER_TICK_TRACE";
/// The request for a trace sink whose first write fails, honoured by the probe only beside
/// [`CONTROL_ROOT_VAR`] (mirrored likewise).
pub const TRACE_FAILURE_VAR: &str = "AGENTLEMANCER_E2E_TICK_TRACE_FAILURE";

/// How long the fixture's own file-polling waits before it gives up on an observation.
const OBSERVATION_WAIT: Duration = Duration::from_secs(20);

/// The one trace-unavailable diagnostic summary, byte-for-byte (`run.rs`'s `trace_unavailable`).
/// Both startup/open and first-write failures share this wording (D9, A22), and the fixture
/// compares the frame's *actual* rendered line against it rather than a boolean `contains`.
const TRACE_UNAVAILABLE_DIAGNOSTIC: &str = "tick trace unavailable";

/// The shared `/bin/sh` forwarding-shim body. `__NAME__`, `__ROOT__`, `__REAL__` and the
/// `__CLASSIFY__` lines are substituted before writing.
const SHIM_TEMPLATE: &str = r#"#!/bin/sh
# J16 forwarding shim for __NAME__ (Arc 6): classify, observe, gate, then exec the real tool.
ROOT=__ROOT__
REAL=__REAL__
OBS="$ROOT/observations.jsonl"
observe() { printf '%s\n' "$1" >> "$OBS"; }
class_probe=unknown
PROBE_FOLDER=''
__CLASSIFY__
if [ "$class_probe" != unknown ]; then
  GATE="$ROOT/gates/$class_probe"
  FAIL="$ROOT/fails/$class_probe"
  COUNT="$ROOT/counters/$class_probe"
  LOCK="$ROOT/counters/$class_probe.lock"
  # One shared, locked invocation counter per probe, so `release` names one exact call.
  n=0
  while ! mkdir "$LOCK" 2>/dev/null; do sleep 0.02; done
  if [ -r "$COUNT" ]; then n=$(cat "$COUNT" 2>/dev/null); fi
  n=$((n+1))
  ctmp="$COUNT.tmp.$$"
  printf '%s\n' "$n" > "$ctmp"
  mv "$ctmp" "$COUNT"
  rmdir "$LOCK" 2>/dev/null
  printf '%s\n' "{\"observation\":\"probe_called\",\"probe\":\"$class_probe\",\"invocation\":$n,\"folder\":\"$PROBE_FOLDER\"}" >> "$OBS"
  # Per-shim world behaviour (the selected DiscoveryWorld), applied after the call is observed
  # so the invocation is always counted before the shim refuses or synthesizes.
  __TAIL__
  # One-shot fail marker: the next invocation of this probe fails like the real tool would.
  if [ -e "$FAIL" ]; then
    rm -f "$FAIL"
    echo "J16 injected failure for $class_probe" >&2
    exit 1
  fi
  # Armed gate: announce the block, then wait for this exact invocation's release.
  if [ "$(cat "$GATE" 2>/dev/null)" = "armed" ]; then
    printf '%s\n' "{\"observation\":\"probe_blocked\",\"probe\":\"$class_probe\",\"invocation\":$n}" >> "$OBS"
    gtmp="$GATE.tmp.$$"
    printf 'blocked %s\n' "$n" > "$gtmp"
    mv "$gtmp" "$GATE"
    while :; do
      g=$(cat "$GATE" 2>/dev/null)
      case "$g" in
        released\ *) r=${g#released }; if [ "$r" = "$n" ]; then break; fi ;;
      esac
      sleep 0.03
    done
    printf '%s\n' "{\"observation\":\"probe_released\",\"probe\":\"$class_probe\",\"invocation\":$n}" >> "$OBS"
  fi
fi
exec "$REAL" "$@"
"#;

/// The shared trace-launcher body; `__LABEL__`, `__SET__`, `__UNSET__` and `__AGENTLEMANCER__`
/// are substituted before writing.
const LAUNCHER_TEMPLATE: &str = r#"#!/bin/sh
# J16 trace launcher (__LABEL__): set or remove the trace startup environment, then run agentlemancer.
__SET____UNSET__exec __AGENTLEMANCER__ "$@"
"#;

/// The serde wire name of one probe; the shims use these as file names and JSON probe tags.
fn probe_name(probe: ControlledProbe) -> &'static str {
    match probe {
        ControlledProbe::WeztermList => "wezterm_list",
        ControlledProbe::PerTtyProcesses => "per_tty_processes",
        ControlledProbe::TtylessProcesses => "ttyless_processes",
        ControlledProbe::Repository => "repository",
        ControlledProbe::Screen => "screen",
        ControlledProbe::FinderRepository => "finder_repository",
        ControlledProbe::WorktreeRemove => "worktree_remove",
        ControlledProbe::Zoom => "zoom",
        ControlledProbe::Preview => "preview",
    }
}

/// One shell-safe single-quoted word: wrapped in quotes, embedded quotes escaped.
fn sh_single_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for character in text.chars() {
        if character == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(character);
        }
    }
    out.push('\'');
    out
}

/// Writes a file atomically: temp sibling, then rename.
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let temp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path)
}

/// Appends one line to `path`, creating it first if needed.
///
/// The observation log has many concurrent appenders — this fixture, every PATH shim, and the
/// running sidebar's observer — so a line is only safe if it lands whole: see [`write_line`].
fn append_line(path: &Path, line: &str) -> Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .with_context(|| format!("opening {} for appending", path.display()))?;
    write_line(&mut file, line).with_context(|| format!("appending to {}", path.display()))
}

/// Writes `line` and its newline as **one** write.
///
/// An `O_APPEND` write lands whole, but only one write is: `writeln!` issues the text and the
/// newline separately, and another appender's line landing between them corrupts both, so the
/// observation a wait was polling for is lost. The newline is part of the one buffer handed over.
fn write_line(out: &mut impl std::io::Write, line: &str) -> std::io::Result<()> {
    let mut whole = String::with_capacity(line.len() + 1);
    whole.push_str(line);
    whole.push('\n');
    out.write_all(whole.as_bytes())
}

/// Reads every complete line of `path`.
fn read_complete_lines(path: &Path) -> Result<Vec<String>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    Ok(text.lines().map(str::to_owned).collect())
}

/// The last path component, for the archive-dialog basename matching.
fn basename(path: &Path) -> Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .with_context(|| format!("{} has no file name", path.display()))
}

/// The frame's rendered trace-unavailable diagnostic occurrences and their count.
///
/// `lines` is every rendered line of `text` that carries the diagnostic (trailing whitespace
/// trimmed), for byte-for-byte wording comparison between the startup and first-write failure
/// modes; `count` is the total number of times the diagnostic summary itself occurs in the
/// frame. A genuine count, never a boolean: a frame rendering the notice twice cannot report
/// itself as exactly one (R55-T5-02).
fn diagnostic_occurrences(text: &str) -> (Vec<String>, u64) {
    let lines: Vec<String> = text
        .lines()
        .filter(|line| line.contains(TRACE_UNAVAILABLE_DIAGNOSTIC))
        .map(str::trim_end)
        .map(str::to_owned)
        .collect();
    let occurrences = text.matches(TRACE_UNAVAILABLE_DIAGNOSTIC).count();
    let count = u64::try_from(occurrences).unwrap_or(u64::MAX);
    (lines, count)
}

/// The sorted entry names inside `directory` — the before/after witness for the unset-trace
/// control: nothing the sandbox is allowed to create in the trace-target area may appear between
/// the two snapshots.
fn trace_target_entries(directory: &Path) -> Vec<String> {
    let mut entries: Vec<String> = match std::fs::read_dir(directory) {
        Ok(iter) => iter
            .filter_map(|entry| {
                entry
                    .ok()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    entries.sort();
    entries
}

/// Finds a named executable on the caller process's own `PATH` (never any child's).
fn find_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

/// The `wezterm` shim's argv classifier: `cli list` and `cli get-text` are the crossings Arc 6
/// witnesses, and `cli zoom-pane` (`z`, `ADR-0033`) is counted as its own class so a journey can
/// tell a zoom from every other crossing; any other subcommand passes through ungated.
///
/// A `get-text` carrying `--start-line` is the cockpit preview's read (`ADR-0034`, R8),
/// class `preview`; every other `get-text` stays `screen`, so `block_next(Screen)` and the screen
/// counters still see only the engine's reads.
pub(crate) fn classify_wezterm() -> String {
    "is_start_line=0
for a in \"$@\"; do
  case \"$a\" in
    list) class_probe=wezterm_list ;;
    get-text) class_probe=screen ;;
    --start-line) is_start_line=1 ;;
    zoom-pane) class_probe=zoom ;;
  esac
  done
case \"$class_probe:$is_start_line\" in
  screen:1) class_probe=preview ;;
esac
"
    .to_owned()
}

/// The `wezterm` shim's world behaviour: while A25.4's unreadable-pane-list world stands, every
/// `cli list` fails; while the no-panes world stands, `cli list --format json` is synthesized as
/// an empty pane array. Anything else passes through to the real binary unchanged.
fn tail_wezterm() -> String {
    "if [ \"$class_probe\" = \"wezterm_list\" ] && [ -e \"$ROOT/world\" ]; then
  world=$(cat \"$ROOT/world\" 2>/dev/null)
  case \"$world\" in
    unreadable_pane_list)
      echo \"J16 world: cli list unreadable\" >&2
      exit 1
      ;;
    no_panes)
      printf '[]\n'
      exit 0
      ;;
  esac
fi
"
    .to_owned()
}

/// The `ps` shim's argv classifier: `-A` is the whole-table discovery listing, `-t` a tty query.
fn classify_ps() -> String {
    "for a in \"$@\"; do
  case \"$a\" in
    -A) class_probe=ttyless_processes ;;
    -t) class_probe=per_tty_processes ;;
  esac
  done
"
    .to_owned()
}

/// The `git` shim's classifier: the gather's repo probe, the Finder's ancestor walk, and the
/// action path's `detached_head_facts` all invoke `rev-parse`/`branch`/`rev-list`, so those are
/// the `repository` class by default — and a repository-class probe whose `-C` folder is
/// exactly the fixture-declared Finder scope root is reclassified as `finder_repository` while
/// that scope file exists. The scope root is a fixture-owned file (`<root>/finder_scope`), so
/// the Finder's own ancestor walk emits and gates a distinct typed class without depending on
/// ordering to guess which `git rev-parse` belongs to it (R55-T5-04). agentlemancer's one git write —
/// `git -C <root> worktree remove <toplevel>` — is a distinct class, so a removal's own crossing
/// can never be counted as a cache re-probe. The worktree lanes' read-only observations
/// (`ADR-0032`: `worktree list`, `for-each-ref`, `rev-parse --is-shallow-repository`,
/// `rev-list`, …) are none of these classes: every one of them leads with
/// `--no-optional-locks`, which neither the repository resolver nor the removal passes, so they
/// pass through uncounted and ungated — they run on their own refs and fact caches, not the
/// repository cache J16 witnesses.
fn classify_git() -> String {
    "ctx=''
for a in \"$@\"; do
  case \"$ctx\" in
    next) PROBE_FOLDER=\"$a\"; ctx='' ;;
  esac
  if [ \"$a\" = \"-C\" ]; then ctx='next'; fi
  case \"$a\" in
    rev-parse) class_probe=repository ;;
    branch) class_probe=repository ;;
    rev-list) class_probe=repository ;;
    worktree) is_remove=1 ;;
    --no-optional-locks) is_lane=1 ;;
  esac
  done
case \"${is_remove:-0}\" in
  1) class_probe=worktree_remove ;;
esac
case \"${is_lane:-0}\" in
  1) class_probe=unknown ;;
esac
# The fixture-owned Finder-scope signal: only while <root>/finder_scope exists does the
# classifier separate the Finder's own walk from the gather-cache loop. The fixture writes the
# scope root after startup (so the *gather's* cache probe of that folder is still recorded as a
# plain repository call) and every later git call naming exactly that folder is the Finder's.
if [ \"$class_probe\" = \"repository\" ] && [ -r \"$ROOT/finder_scope\" ]; then
  scope=$(cat \"$ROOT/finder_scope\" 2>/dev/null)
  if [ -n \"$scope\" ] && [ \"$PROBE_FOLDER\" = \"$scope\" ]; then
    class_probe=finder_repository
  fi
fi
"
    .to_owned()
}

/// A subprocess class J16 can count, fail, or hold at a state-driven gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlledProbe {
    /// `wezterm cli list`.
    WeztermList,
    /// One `ps` query for an observed tty.
    PerTtyProcesses,
    /// The whole-table tty-less discovery query.
    TtylessProcesses,
    /// Repository resolution owned by the gather cache.
    Repository,
    /// `wezterm cli get-text` screen corroboration.
    Screen,
    /// Finder enrichment's repository walk.
    FinderRepository,
    /// agentlemancer's one git write: `git worktree remove` — a distinct class so its own crossing
    /// can never be counted, gated, or failed as a cache re-probe.
    WorktreeRemove,
    /// `wezterm cli zoom-pane`: `z` zooming agentlemancer's own pane, or back (`ADR-0033`). Counted;
    /// no fixture arms its gate.
    Zoom,
    /// `wezterm cli get-text --start-line 0`: the cockpit preview's read of the selected agent's
    /// pane (`ADR-0034`), counted separately from [`Self::Screen`] so the engine's screen counts
    /// and gates never see it. No current fixture arms its gate.
    Preview,
}

/// The five materially different worlds required by A14 and A25.4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryWorld {
    /// No panes and no Cards are visible to the gather.
    NoPanes,
    /// Panes exist but no Session is tracked.
    PanesPresent,
    /// Every tracked Session has an observed pane.
    PanedSessions,
    /// One Raised Card has no pane.
    PanelessRaised,
    /// The mux pane listing fails.
    UnreadablePaneList,
}

impl DiscoveryWorld {
    /// Every world the unconditional production cadence witness must drive.
    pub const ALL: [Self; 5] = [
        Self::NoPanes,
        Self::PanesPresent,
        Self::PanedSessions,
        Self::PanelessRaised,
        Self::UnreadablePaneList,
    ];
}

/// The result selected for a fixture-driven worktree-removal attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemovalOutcome {
    /// The git write reports success.
    Succeeded,
    /// The git write reports failure after it may have partially mutated the repository.
    Failed,
}

/// One typed instruction written by the fixture for its shims or running sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum ControlCommand {
    /// Supply monotonic elapsed data for subsequent production gather requests.
    SetElapsed {
        /// Monotonic elapsed milliseconds, never wall-clock time.
        millis: u64,
    },
    /// Construct one of A14's five worlds before sampling it.
    SelectWorld {
        /// The complete world shape to expose to the next gather.
        world: DiscoveryWorld,
    },
    /// Make the next invocation stop after announcing that it reached the gate.
    BlockNext {
        /// The subprocess class whose next invocation must stop.
        probe: ControlledProbe,
    },
    /// Release the exact invocation previously observed as blocked.
    Release {
        /// The subprocess class previously armed.
        probe: ControlledProbe,
        /// The exact blocked invocation to release.
        invocation: u64,
    },
    /// Make the next invocation return its adapter's ordinary typed failure.
    FailNext {
        /// The subprocess class whose next invocation must fail.
        probe: ControlledProbe,
    },
    /// Drive the separately routed worktree-removal outcome.
    RemoveWorktree {
        /// The success or failure returned after the attempted write.
        outcome: RemovalOutcome,
    },
}

/// One control command with its fixture-minted sequence — the shape the `commands` log holds,
/// so the record is an ordered, complete history rather than a bare command list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct CommandEnvelope {
    /// The monotonically increasing fixture command number.
    sequence: u64,
    /// The commanded side effect.
    #[serde(flatten)]
    command: ControlCommand,
}

/// One typed fact emitted by the PATH shims or running sidebar into J16's observation log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "observation", rename_all = "snake_case")]
pub enum ControlObservation {
    /// The named control sequence was consumed.
    CommandApplied {
        /// The monotonically increasing fixture command number.
        sequence: u64,
    },
    /// One subprocess crossing began.
    ProbeCalled {
        /// The subprocess class entered.
        probe: ControlledProbe,
        /// Its run-local invocation number.
        invocation: u64,
        /// The `-C` folder a repository probe named, when the crossing is a git probe of a
        /// folder; `None` for every other probe class (and for a git call that named no folder).
        #[serde(default)]
        folder: Option<String>,
    },
    /// The invocation reached its armed gate and cannot finish until released.
    ProbeBlocked {
        /// The subprocess class held.
        probe: ControlledProbe,
        /// Its run-local invocation number.
        invocation: u64,
    },
    /// The exact blocked invocation consumed its release.
    ProbeReleased {
        /// The subprocess class released.
        probe: ControlledProbe,
        /// Its run-local invocation number.
        invocation: u64,
    },
    /// Production posted one complete gather request, naming the elapsed reading it was built
    /// from — the only thing that tells a request posted *after* an injected write from one that
    /// was already in flight when the write landed (R55-T5-05).
    GatherRequested {
        /// The run-local gather request number.
        request: u64,
        /// The injected monotonic reading this exact request was composed with.
        elapsed: u64,
    },
    /// Production published one whole snapshot, with every field carrying one marker and the
    /// state the shell held once that snapshot had been installed.
    SnapshotPublished {
        /// The gather request whose result reached the frame.
        request: u64,
        /// The accepted snapshot's own wall-clock stamp — the tick trace's `gather_started_at`.
        started_at: i64,
        /// Independently sourced field markers used to reject a mixed frame.
        markers: SnapshotMarkers,
        /// What that envelope's four fields actually installed, read back after installation.
        installed: InstalledState,
    },
    /// Production rejected the complete request as stale.
    SnapshotDropped {
        /// The stale gather request omitted from publication.
        request: u64,
        /// The stamp the dropped envelope would have written into the trace had it been accepted.
        started_at: i64,
    },
    /// The shared clear-only handle invalidated all repo answers for this write attempt.
    RepoCacheInvalidated {
        /// The worktree-removal attempt that caused the clear.
        attempt: u64,
    },
    /// The UI exposed a worktree-removal outcome; ordering is compared with invalidation above.
    RemovalReported {
        /// The worktree-removal attempt shown to the user.
        attempt: u64,
        /// The attempt's reported result.
        outcome: RemovalOutcome,
    },
    /// One hook event reached the authoritative fold.
    EventFolded {
        /// The fixture event's run-local identity.
        event: u64,
    },
    /// The trace writer confirmed its queued records were drained.
    TraceDrained,
}

impl ControlObservation {
    /// Whether the running sidebar's e2e probe wrote this fact, rather than a shim or the fixture.
    const fn is_the_sidebars(&self) -> bool {
        match self {
            Self::CommandApplied { .. }
            | Self::ProbeCalled { .. }
            | Self::ProbeBlocked { .. }
            | Self::ProbeReleased { .. } => false,
            Self::GatherRequested { .. }
            | Self::SnapshotPublished { .. }
            | Self::SnapshotDropped { .. }
            | Self::RepoCacheInvalidated { .. }
            | Self::RemovalReported { .. }
            | Self::EventFolded { .. }
            | Self::TraceDrained => true,
        }
    }
}

/// Distinguishable facts carried by one rendered snapshot in the whole-publication witness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMarkers {
    /// Marker carried by pane facts.
    pub panes: u64,
    /// Marker carried by process facts.
    pub processes: u64,
    /// Marker carried by repository facts.
    pub repositories: u64,
    /// Marker carried by screen facts.
    pub screens: u64,
}

/// What one accepted envelope's four fields actually *installed*, read back out of the running
/// shell's own state after the installation returned (R55-T5-07).
///
/// `SnapshotMarkers` is what the envelope carried; this is the consequence. One entry per gathered
/// field — `panes` and `processes` are the installed vectors, `enriched_folders` and `crypts` are
/// the two things only `repos` can move, `screen_corroborated` is the only trace a screen read
/// leaves — plus `cards`, which every field feeds at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledState {
    /// Panes held by the shell after installation.
    pub panes: u64,
    /// Process observations held by the shell after installation.
    pub processes: u64,
    /// Cards in the installed derived truth.
    pub cards: u64,
    /// Crypts in the installed derived truth.
    pub crypts: u64,
    /// W1 folder facts this installation recorded from the envelope's repository answers.
    pub enriched_folders: u64,
    /// Cards whose installed state was produced by Rule Sc — a screen read's only trace.
    pub screen_corroborated: u64,
}

/// One accepted publication, whole: which request produced it, when that gather started, what the
/// envelope carried, and what it installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Publication {
    /// The gather request whose result reached the frame.
    pub request: u64,
    /// The gather's own wall-clock stamp, shared with the tick trace's `gather_started_at`.
    pub started_at: i64,
    /// Independently sourced field markers the envelope carried.
    pub markers: SnapshotMarkers,
    /// What that envelope installed, observed afterwards.
    pub installed: InstalledState,
}

/// How one correlated gather request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestOutcome {
    /// The request's whole envelope was installed and published.
    Published(Publication),
    /// The request's envelope was refused as stale, with the stamp it would have traced.
    Dropped {
        /// The stale request.
        request: u64,
        /// The stamp the dropped envelope would have written into the trace.
        started_at: i64,
    },
}

#[expect(
    dead_code,
    reason = "`Open` is the resting state the gate protocol's state machine names."
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GateState {
    Open,
    Armed,
    Blocked { invocation: u64 },
    Released { invocation: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockedProbe {
    probe: ControlledProbe,
    invocation: u64,
}

#[derive(Debug)]
struct ShimTools {
    wezterm: PathBuf,
    ps: PathBuf,
    git: PathBuf,
}

#[derive(Debug)]
struct PathShims {
    directory: PathBuf,
}

/// How one separately started sidebar configures tracing before its first frame.
enum TraceLaunch {
    /// Neither trace environment variable reaches this sidebar.
    Unset,
    /// Use the ordinary regular-file production path. A directory here exercises startup refusal.
    File { target: PathBuf },
    /// Name a normal target but inject a deterministic first-write failure through J16's gated seam.
    FirstWriteFailure { target: PathBuf },
}

/// A running private `WezTerm` prepared with Arc 6's controllable subprocess shims.
pub struct SnappyTickHarness {
    harness: crate::Harness,
    control: SnappyTickControl,
}

/// Files shared with the sandbox's shims and monotonic elapsed-time source.
struct SnappyTickControl {
    root: TempDir,
    elapsed: PathBuf,
    commands: PathBuf,
    observations: PathBuf,
    shims: PathBuf,
    next_sequence: u64,
    gates: BTreeMap<ControlledProbe, GateState>,
    /// Byte offset of the first not-yet-observed byte of the observation log.
    observations_offset: u64,
}

impl SnappyTickControl {
    /// Creates the control root: the four named paths plus the shim-visible subdirectories.
    ///
    /// # Errors
    ///
    /// Any failure creating a temp directory or an initial file under it.
    fn create() -> Result<Self> {
        let root = TempDir::new().context("a temp dir for J16's control root must be creatable")?;
        let elapsed = root.path().join("elapsed");
        std::fs::write(&elapsed, b"0")
            .with_context(|| format!("initializing {}", elapsed.display()))?;
        let commands = root.path().join("commands");
        std::fs::write(&commands, b"")
            .with_context(|| format!("creating {}", commands.display()))?;
        let observations = root.path().join("observations.jsonl");
        std::fs::write(&observations, b"")
            .with_context(|| format!("creating {}", observations.display()))?;
        let shims = root.path().join("shims");
        std::fs::create_dir_all(&shims).with_context(|| format!("creating {}", shims.display()))?;
        for sub in ["gates", "fails", "counters"] {
            let dir = root.path().join(sub);
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Ok(Self {
            root,
            elapsed,
            commands,
            observations,
            shims,
            next_sequence: 0,
            gates: BTreeMap::new(),
            observations_offset: 0,
        })
    }

    /// The directory the shims' gate files live in.
    fn gates_dir(&self) -> PathBuf {
        self.root.path().join("gates")
    }

    /// The directory the one-shot fail markers live in.
    fn fails_dir(&self) -> PathBuf {
        self.root.path().join("fails")
    }

    /// Writes three executable forwarding shims and answers their directory.
    ///
    /// # Errors
    ///
    /// Any failure writing a shim script or marking it executable.
    fn install_path_shims(&self, tools: &ShimTools) -> Result<PathShims> {
        self.write_shim(
            "wezterm",
            &tools.wezterm,
            &classify_wezterm(),
            &tail_wezterm(),
        )?;
        self.write_shim("ps", &tools.ps, &classify_ps(), "")?;
        self.write_shim("git", &tools.git, &classify_git(), "")?;
        Ok(PathShims {
            directory: self.shims.clone(),
        })
    }

    /// Writes one named forwarding shim over the shared body plus its classifier and tail.
    fn write_shim(&self, name: &str, real: &Path, classify: &str, tail: &str) -> Result<()> {
        let body = SHIM_TEMPLATE
            .replace("__NAME__", name)
            .replace(
                "__ROOT__",
                &sh_single_quote(&self.root.path().to_string_lossy()),
            )
            .replace("__REAL__", &sh_single_quote(&real.to_string_lossy()))
            .replace("__CLASSIFY__", classify)
            .replace("__TAIL__", tail);
        let path = self.shims.join(name);
        agentlemancer_testkit::write_executable(&path, &body)?;
        Ok(())
    }

    /// The environment a running sidebar needs: the injected elapsed source and control root.
    fn environment(&self) -> BTreeMap<String, OsString> {
        BTreeMap::from([
            (
                ELAPSED_PATH_VAR.to_owned(),
                self.elapsed.clone().into_os_string(),
            ),
            (
                CONTROL_ROOT_VAR.to_owned(),
                self.root.path().as_os_str().to_owned(),
            ),
        ])
    }

    /// Applies one control command: performs its side effect, records the command and its
    /// sequence, and only then announces that it was applied, so a reader of the observation
    /// log can treat `command_applied` as "the commanded side effect is installed".
    ///
    /// # Errors
    ///
    /// Any failure writing the elapsed value, a gate, a fail marker, the command record, or the
    /// applied observation.
    fn issue(&mut self, command: ControlCommand) -> Result<u64> {
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.saturating_add(1);
        match &command {
            ControlCommand::SetElapsed { millis } => self.write_elapsed(*millis)?,
            ControlCommand::BlockNext { probe } => {
                let probe = *probe;
                self.gates.insert(probe, GateState::Armed);
                self.write_gate(probe, "armed", None)?;
            }
            ControlCommand::Release { probe, invocation } => {
                let probe = *probe;
                self.gates.insert(
                    probe,
                    GateState::Released {
                        invocation: *invocation,
                    },
                );
                self.write_gate(probe, "released", Some(*invocation))?;
            }
            ControlCommand::FailNext { probe } => {
                let marker = self.fails_dir().join(probe_name(*probe));
                std::fs::write(&marker, b"armed")
                    .with_context(|| format!("arming the fail marker {}", marker.display()))?;
            }
            ControlCommand::SelectWorld { .. } | ControlCommand::RemoveWorktree { .. } => {}
        }
        // The command log holds a sequenced envelope rather than a bare command, so the log is
        // a complete, ordered history of what was commanded (F48-A2-07).
        let envelope = CommandEnvelope { sequence, command };
        let line = serde_json::to_string(&envelope).context("serializing a J16 control command")?;
        append_line(&self.commands, &line)?;
        // The applied observation is appended only after the commanded side effect is installed,
        // so downstream sequencing can wait on it.
        let applied = serde_json::to_string(&ControlObservation::CommandApplied { sequence })
            .context("serializing the J16 command-applied observation")?;
        append_line(&self.observations, &applied)?;
        Ok(sequence)
    }

    /// Writes the injected elapsed value so the sidebar's next request reads it.
    fn write_elapsed(&self, millis: u64) -> Result<()> {
        atomic_write(&self.elapsed, millis.to_string().as_bytes()).with_context(|| {
            format!(
                "writing the injected elapsed value {millis} to {}",
                self.elapsed.display()
            )
        })
    }

    /// Replaces one probe's gate file; a `None` invocation writes the bare state.
    fn write_gate(
        &self,
        probe: ControlledProbe,
        state: &str,
        invocation: Option<u64>,
    ) -> Result<()> {
        let content = match invocation {
            Some(invocation) => format!("{state} {invocation}\n"),
            None => format!("{state}\n"),
        };
        let path = self.gates_dir().join(probe_name(probe));
        atomic_write(&path, content.as_bytes())
            .with_context(|| format!("writing the gate for {probe:?} at {}", path.display()))
    }

    /// Polls the observation log for a new line satisfying `predicate`, with a bounded timeout.
    ///
    /// Polling inside this fixture's own driver is permitted by the arc's standing clauses: the
    /// no-sleep rule binds the assertions in `tests/snappy_tick.rs`, not this driver's reads of
    /// a file an external process appends to.
    ///
    /// # Errors
    ///
    /// The predicate, and the observation log's path, when no observation satisfied it inside
    /// [`OBSERVATION_WAIT`].
    fn wait_for_observation(
        &mut self,
        predicate: impl Fn(&ControlObservation) -> bool,
    ) -> Result<ControlObservation> {
        let deadline = Instant::now() + OBSERVATION_WAIT;
        let offset: usize = usize::try_from(self.observations_offset).unwrap_or(0);
        loop {
            let text = std::fs::read_to_string(&self.observations).unwrap_or_default();
            let total = text.len();
            let offset = offset.min(total);
            let mut consumed = offset;
            for line in text[offset..].split_inclusive('\n') {
                if !line.ends_with('\n') {
                    break;
                }
                consumed += line.len();
                if let Ok(observation) = serde_json::from_str::<ControlObservation>(line.trim_end())
                    && predicate(&observation)
                {
                    self.observations_offset = u64::try_from(consumed).unwrap_or(u64::MAX);
                    return Ok(observation);
                }
            }
            self.observations_offset = u64::try_from(consumed).unwrap_or(u64::MAX);
            if Instant::now() >= deadline {
                // Not one fact from the sidebar itself: the binary under test has no e2e probe
                // (a release build without the feature), and every later wait would time out
                // the same way. Say so, with the fix.
                if !self
                    .observation_log()
                    .iter()
                    .any(ControlObservation::is_the_sidebars)
                {
                    bail!(
                        "no running agentlemancer wrote a single observation to {} — the binary \
                         under test has no e2e probe, which happens in a release build without \
                         `--features agentlemancer/e2e-probe`; use a debug build (`cargo build \
                         --workspace`) or that feature",
                        self.observations.display()
                    );
                }
                let log_text = std::fs::read_to_string(&self.observations).unwrap_or_default();
                let gates = std::fs::read_dir(self.gates_dir())
                    .map(|entries| {
                        entries
                            .filter_map(|entry| {
                                entry.ok().map(|entry| {
                                    let content =
                                        std::fs::read_to_string(entry.path()).unwrap_or_default();
                                    format!(
                                        "{}={}",
                                        entry.file_name().to_string_lossy(),
                                        content.trim()
                                    )
                                })
                            })
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                bail!(
                    "timed out waiting for a J16 observation satisfying the predicate; \
                     observation log so far ({}):\n{log_text}\ngates: {gates}; offsets: {}",
                    self.observations.display(),
                    self.observations_offset
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The whole observation log, parsed best-effort in order.
    fn observation_log(&self) -> Vec<ControlObservation> {
        let text = std::fs::read_to_string(&self.observations).unwrap_or_default();
        text.lines()
            .filter_map(|line| serde_json::from_str::<ControlObservation>(line).ok())
            .collect()
    }

    /// How many `probe_called` observations the shims have recorded for `probe`.
    fn count_probe(&self, probe: ControlledProbe) -> u64 {
        self.observation_log()
            .iter()
            .filter(|observation| {
                matches!(
                    observation,
                    ControlObservation::ProbeCalled {
                        probe: called,
                        ..
                    } if *called == probe
                )
            })
            .count()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// How many production `snapshot_published` observations have been recorded.
    fn count_snapshots_published(&self) -> u64 {
        self.observation_log()
            .iter()
            .filter(|observation| {
                matches!(observation, ControlObservation::SnapshotPublished { .. })
            })
            .count()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// How many `snapshot_published` observations the cursor ([`Self::wait_for_observation`]) has
    /// already consumed — the log up to `observations_offset` and not one byte further.
    ///
    /// [`Self::count_snapshots_published`] counts the whole log, which can already hold a
    /// publication the cursor has not reached; a quiet window opened at that count skips the very
    /// publication the next cursor wait returns, and reads empty (Arc 13 F02, measured: 5/5 with a
    /// 70 ms delay before the count, on the launch tree and on the arc's tree alike).
    fn count_snapshots_consumed(&self) -> u64 {
        let text = std::fs::read_to_string(&self.observations).unwrap_or_default();
        let consumed = usize::try_from(self.observations_offset)
            .unwrap_or(usize::MAX)
            .min(text.len());
        text.get(..consumed)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<ControlObservation>(line).ok())
            .filter(|observation| {
                matches!(observation, ControlObservation::SnapshotPublished { .. })
            })
            .count()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// Every production snapshot publication parsed from the log, in order — each with its
    /// request identity, its gather stamp, its envelope markers and what it installed.
    fn published_snapshots(&self) -> Vec<Publication> {
        self.observation_log()
            .iter()
            .filter_map(|observation| match observation {
                ControlObservation::SnapshotPublished {
                    request,
                    started_at,
                    markers,
                    installed,
                } => Some(Publication {
                    request: *request,
                    started_at: *started_at,
                    markers: *markers,
                    installed: *installed,
                }),
                _ => None,
            })
            .collect()
    }

    /// Waits for the **next** gather request production composed from exactly `elapsed`.
    ///
    /// This is the correlation T5-05 asked for. `post_gather` reads the injected value while
    /// building the request and records that exact reading with the request's own identity, so a
    /// request already in flight when the fixture wrote `elapsed` cannot answer here: it carries
    /// the previous reading. A caller that has just written `elapsed` therefore names one request
    /// it knows was composed afterwards, and can then wait for **that** request's own outcome
    /// instead of accepting whichever publication happens to arrive next.
    ///
    /// # Errors
    ///
    /// No such request was posted inside the bounded wait.
    fn wait_for_request_with_elapsed(&mut self, elapsed: u64) -> Result<u64> {
        let observation = self.wait_for_observation(|observation| {
            matches!(
                observation,
                ControlObservation::GatherRequested { elapsed: found, .. } if *found == elapsed
            )
        })?;
        match observation {
            ControlObservation::GatherRequested { request, .. } => Ok(request),
            other => bail!("waiting for a request built from elapsed {elapsed} returned {other:?}"),
        }
    }

    /// Waits for exactly `request`'s own publication or stale drop, ignoring every other one.
    ///
    /// # Errors
    ///
    /// Neither outcome arrived for that request inside the bounded wait.
    fn wait_for_request_outcome(&mut self, request: u64) -> Result<RequestOutcome> {
        let observation = self.wait_for_observation(|observation| match observation {
            ControlObservation::SnapshotPublished { request: found, .. }
            | ControlObservation::SnapshotDropped { request: found, .. } => *found == request,
            _ => false,
        })?;
        match observation {
            ControlObservation::SnapshotPublished {
                request,
                started_at,
                markers,
                installed,
            } => Ok(RequestOutcome::Published(Publication {
                request,
                started_at,
                markers,
                installed,
            })),
            ControlObservation::SnapshotDropped {
                request,
                started_at,
            } => Ok(RequestOutcome::Dropped {
                request,
                started_at,
            }),
            other => bail!("waiting for request {request}'s outcome returned {other:?}"),
        }
    }

    /// Counts the repository probes naming `folder` that landed after the first `RemovalReported`
    /// for `attempt` and before the first `SnapshotPublished` after it: the next gather's cache
    /// re-probes, with the action path's own git calls excluded by their position before the
    /// attempt's report.
    fn reprobes_for_folder_after_attempt(&self, attempt: u64, folder: &Path) -> u64 {
        let log = self.observation_log();
        let Some(report_at) = log.iter().position(|observation| {
            matches!(
                observation,
                ControlObservation::RemovalReported {
                    attempt: found,
                    ..
                } if *found == attempt
            )
        }) else {
            return 0;
        };
        let Some(publish_at) = log[report_at + 1..].iter().position(|observation| {
            matches!(observation, ControlObservation::SnapshotPublished { .. })
        }) else {
            return 0;
        };
        let publish_at = report_at + 1 + publish_at;
        log[report_at + 1..publish_at]
            .iter()
            .filter(|observation| {
                matches!(
                    observation,
                    ControlObservation::ProbeCalled {
                        probe: ControlledProbe::Repository,
                        folder: Some(found),
                        ..
                    } if Path::new(found) == folder
                )
            })
            .count()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// Counts the per-tty probes of exactly the gather whose publication names `request`: the
    /// calls logged after the previous gather's outcome and before this publication.
    ///
    /// Exact by the sidebar's own ordering, not by timing: gathers run one at a time, and each
    /// outcome line is appended before the next request is posted (`run.rs`), so every probe
    /// between two outcome lines belongs to the later gather alone.
    ///
    /// Request numbers are run-local, and J16 starts several sidebars over one log, so this
    /// names the **latest** publication of `request` — the one the caller just observed. That
    /// publication must not be its sidebar's first, or the window's start would be another
    /// process's outcome.
    ///
    /// # Errors
    ///
    /// The publication is not in the log, or no earlier outcome bounds the window's start.
    fn per_tty_calls_of(&self, request: u64) -> Result<u64> {
        let log = self.observation_log();
        let published_at = log
            .iter()
            .rposition(|observation| {
                matches!(
                    observation,
                    ControlObservation::SnapshotPublished { request: found, .. } if *found == request
                )
            })
            .with_context(|| format!("no publication of request {request} in the log"))?;
        let previous_outcome_at = log[..published_at]
            .iter()
            .rposition(|observation| {
                matches!(
                    observation,
                    ControlObservation::SnapshotPublished { .. }
                        | ControlObservation::SnapshotDropped { .. }
                )
            })
            .with_context(|| {
                format!("request {request}'s gather has no earlier outcome to bound its window")
            })?;
        Ok(log[previous_outcome_at + 1..published_at]
            .iter()
            .filter(|observation| {
                matches!(
                    observation,
                    ControlObservation::ProbeCalled {
                        probe: ControlledProbe::PerTtyProcesses,
                        ..
                    }
                )
            })
            .count()
            .try_into()
            .unwrap_or(u64::MAX))
    }

    /// How many production `snapshot_dropped` observations have been recorded.
    fn count_snapshots_dropped(&self) -> u64 {
        self.observation_log()
            .iter()
            .filter(|observation| matches!(observation, ControlObservation::SnapshotDropped { .. }))
            .count()
            .try_into()
            .unwrap_or(u64::MAX)
    }

    /// Every fold delivery's event line identity, in order.
    fn folded_event_lines(&self) -> Vec<u64> {
        self.observation_log()
            .iter()
            .filter_map(|observation| match observation {
                ControlObservation::EventFolded { event } => Some(*event),
                _ => None,
            })
            .collect()
    }

    /// Arms the gate so the next invocation of `probe` blocks until released.
    ///
    /// # Errors
    ///
    /// The gate file cannot be written.
    fn block_next(&mut self, probe: ControlledProbe) -> Result<()> {
        let _ = self.issue(ControlCommand::BlockNext { probe })?;
        Ok(())
    }

    /// Waits for the shim's `probe_blocked` observation and names that exact invocation.
    ///
    /// # Errors
    ///
    /// The observation never arrived inside the bounded wait.
    fn wait_until_blocked(&mut self, probe: ControlledProbe) -> Result<BlockedProbe> {
        let observation = self.wait_for_observation(|observation| {
            matches!(
                observation,
                ControlObservation::ProbeBlocked {
                    probe: blocked,
                    ..
                } if *blocked == probe
            )
        })?;
        match observation {
            ControlObservation::ProbeBlocked {
                probe: blocked,
                invocation,
            } => {
                self.gates
                    .insert(blocked, GateState::Blocked { invocation });
                Ok(BlockedProbe {
                    probe: blocked,
                    invocation,
                })
            }
            other => bail!("waiting for a blocked {probe:?} returned {other:?}"),
        }
    }

    /// Releases exactly the blocked invocation `blocked` names, then waits for that invocation's
    /// own `probe_released`: the shim's witness that it was still held when the release landed.
    ///
    /// A hold is not the fixture's alone to end. Production bounds every gated crossing by its
    /// own call timeout (`wezterm`'s 2 s, `ps`'s 1 s, `git`'s 2 s) and kills the held shim's
    /// process group when that runs out, after which the gather goes on **unheld** — and every
    /// claim the episode around the hold makes about a held gather is silently about another
    /// timeline. So a release no shim consumes is reported here, by name, rather than as
    /// whatever symptom follows downstream. The log is scanned whole and the consumption offset
    /// is left alone, so every later wait still sees every observation after the release.
    ///
    /// # Errors
    ///
    /// The gate file cannot be written, or the held invocation never consumed its release
    /// inside [`OBSERVATION_WAIT`] — production's own call timeout ended it first.
    fn release(&mut self, blocked: BlockedProbe) -> Result<()> {
        let _ = self.issue(ControlCommand::Release {
            probe: blocked.probe,
            invocation: blocked.invocation,
        })?;
        let deadline = Instant::now() + OBSERVATION_WAIT;
        loop {
            let consumed = self.observation_log().iter().any(|observation| {
                matches!(
                    observation,
                    ControlObservation::ProbeReleased { probe, invocation }
                        if *probe == blocked.probe && *invocation == blocked.invocation
                )
            });
            if consumed {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!(
                    "the held {:?} invocation {} never consumed its release: production's own \
                     call timeout ended it first, so the gather went on unheld and the hold \
                     witnessed nothing (keep only the witnessed action inside a hold)",
                    blocked.probe,
                    blocked.invocation
                );
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Selects a [`DiscoveryWorld`] at the control plane: records it and writes the world's wire
    /// name where the wezterm shim's `__TAIL__` reads it, so the shim synthesizes the empty
    /// no-pane listing and fails every `cli list` while the respective worlds stand.
    ///
    /// The mux-side construction of each world (panes, catalogued Sessions) happens in
    /// [`SnappyTickHarness`], which owns the private mux; this method owns the control-plane half
    /// shared with the PATH shims.
    ///
    /// # Errors
    ///
    /// A control file cannot be written.
    fn select_world(&mut self, world: DiscoveryWorld) -> Result<()> {
        let _ = self.issue(ControlCommand::SelectWorld { world })?;
        let marker = self.root.path().join("world");
        let wire = match world {
            DiscoveryWorld::NoPanes => "no_panes",
            DiscoveryWorld::PanesPresent => "panes_present",
            DiscoveryWorld::PanedSessions => "paned_sessions",
            DiscoveryWorld::PanelessRaised => "paneless_raised",
            DiscoveryWorld::UnreadablePaneList => "unreadable_pane_list",
        };
        atomic_write(&marker, wire.as_bytes())
            .with_context(|| format!("marking world {wire} in {}", marker.display()))?;
        Ok(())
    }

    /// Declares the fixture-owned Finder scope: the one repository root whose ancestor walk the
    /// `git` shim must classify as [`ControlledProbe::FinderRepository`], distinct from the
    /// gather-cache's ordinary `repository` calls (R55-T5-04).
    ///
    /// Written *after* the sidebar's startup gather so the gather's own successful cache probe of
    /// the same folder is still recorded as a plain `repository` call; from then on every git
    /// call naming exactly this folder is the Finder's ancestor walk, because the gather's D7
    /// cache serves that folder without spawning git. The scope root is the Finder rows' own
    /// folder — a git repository *root*, so `repo_root_for`'s ancestor walk stops at it after one
    /// `rev-parse` rather than wandering into the gather's ordinary folders.
    ///
    /// # Errors
    ///
    /// The scope file cannot be written.
    fn set_finder_scope(&self, root: &Path) -> Result<()> {
        let marker = self.root.path().join("finder_scope");
        atomic_write(&marker, root.to_string_lossy().as_bytes()).with_context(|| {
            format!(
                "declaring the Finder scope root {} in {}",
                root.display(),
                marker.display()
            )
        })
    }

    /// Writes an executable launcher that sets or removes the complete trace startup environment.
    ///
    /// Separate launchers are required because startup/open failure is decided before the first
    /// frame. The first-write arm is accepted by production only while `CONTROL_ROOT_VAR` is set.
    ///
    /// # Errors
    ///
    /// Any failure writing a launcher or marking it executable.
    fn trace_launcher(&self, agentlemancer: &Path, launch: TraceLaunch) -> Result<PathBuf> {
        let (label, set, unset) = match launch {
            TraceLaunch::Unset => (
                "unset".to_owned(),
                String::new(),
                format!("unset {TRACE_PATH_VAR}\n"),
            ),
            TraceLaunch::File { target } => (
                "file".to_owned(),
                format!(
                    "export {TRACE_PATH_VAR}={}\n",
                    sh_single_quote(&target.to_string_lossy())
                ),
                String::new(),
            ),
            // The first-write arm is accepted by `run.rs` only while `CONTROL_ROOT_VAR` is also
            // present (`e2e_trace_failure_from_environment`), so this launcher must supply that
            // root itself rather than inherit it from the mux's global environment (R55-T5-03): a
            // typed launch mode that cannot drive the failure it names — because the root it
            // depends on was globally inherited this run and a later run stops exporting it — is
            // not a typed mode.
            TraceLaunch::FirstWriteFailure { target } => {
                let set = format!(
                    "export {TRACE_PATH_VAR}={}\n",
                    sh_single_quote(&target.to_string_lossy())
                ) + &format!(
                    "export {TRACE_FAILURE_VAR}=first_write\nexport {CONTROL_ROOT_VAR}={}\n",
                    sh_single_quote(&self.root.path().to_string_lossy())
                );
                ("first-write".to_owned(), set, String::new())
            }
        };
        let body = LAUNCHER_TEMPLATE
            .replace("__LABEL__", &label)
            .replace("__SET__", &set)
            .replace("__UNSET__", &unset)
            .replace(
                "__AGENTLEMANCER__",
                &sh_single_quote(&agentlemancer.to_string_lossy()),
            );
        let path = self.shims.join(format!("trace-launch-{label}.sh"));
        agentlemancer_testkit::write_executable(&path, &body)?;
        Ok(path)
    }
}

impl ShimTools {
    /// Locates the real `wezterm`, `ps`, and `git` binaries on the ambient environment so the
    /// shims in [`SnappyTickControl::install_path_shims`] have something real to exec.
    ///
    /// `wezterm` is resolved the same way the harness resolves it (the `WEZTERM_DIR_VAR`
    /// override, then the ambient `PATH`, then the macOS application bundle), so the shim's
    /// `wezterm cli` talks to the same mux generation the harness started. `ps` and `git` are
    /// found on the test process's own `PATH`, which never contains the fixture's shims.
    ///
    /// # Errors
    ///
    /// Any of the three binaries cannot be found; the error names each binary searched.
    fn discover() -> Result<Self> {
        let wezterm_dir = crate::find_wezterm_dir().ok_or_else(|| {
            anyhow!(
                "no real `wezterm` + `wezterm-mux-server` pair reachable for J16's shims \
                 (expected in $AGENTLEMANCER_E2E_WEZTERM_DIR, on `PATH`, or in \
                 /Applications/WezTerm.app/Contents/MacOS)"
            )
        })?;
        let wezterm = wezterm_dir.join("wezterm");
        let ps = find_on_path("ps").ok_or_else(|| anyhow!("no real `ps` on the ambient PATH"))?;
        let git =
            find_on_path("git").ok_or_else(|| anyhow!("no real `git` on the ambient PATH"))?;
        Ok(Self { wezterm, ps, git })
    }
}

impl PathShims {
    fn directory(&self) -> &Path {
        &self.directory
    }
}

/// Production observation for input delivered while initial and later gathers are blocked.
pub struct BlockedGatherObservation {
    /// The initial frame while startup's gather is held.
    pub startup: StartupObservation,
    /// Input and screen-probe observations at the worker boundary.
    pub boundary: WorkerBoundaryObservation,
    /// Whether an action while the next gather waited used the latest accepted snapshot.
    pub action_used_latest_accepted_snapshot: bool,
    /// Whether two distinguishable accepted gathers published only whole snapshots.
    pub whole_snapshots_only: bool,
    /// Whether the **screens** field of one named request left its own observable trace in the
    /// installed shell state (Rule Sc's corroboration), rather than only in the envelope on its
    /// way in (R55-T5-07).
    pub screens_installed_observable: bool,
}

/// What the running sidebar rendered before its first snapshot arrived.
pub struct StartupObservation {
    /// Whether the running sidebar selected the startup diagnostic while the first gather waited.
    pub placeholder_visible: bool,
    /// Whether any Card was rendered before the first snapshot was accepted.
    pub card_visible: bool,
}

/// What remained responsive while worker-side subprocess work was blocked.
pub struct WorkerBoundaryObservation {
    /// Whether the key's rendered effect was observed before either shim was released.
    pub key_visible_before_release: bool,
    /// Whether a blocked screen read remained on the gather side while input continued.
    pub screen_probe_blocked_with_gather: bool,
}

/// Production observations for repo-cache reuse and both write outcomes.
pub struct RepoCacheObservation {
    /// Whether a second gather inside the injected TTL made no additional git call.
    pub reused_without_git: bool,
    /// Cache and ordering facts for a successful removal.
    pub success: RemovalInvalidationObservation,
    /// Cache and ordering facts for a failed removal.
    pub failure: RemovalInvalidationObservation,
}

/// What one worktree-removal outcome proved about the shared repo-cache invalidator.
pub struct RemovalInvalidationObservation {
    /// Whether every primed folder was re-probed after the attempt.
    pub cleared_all: bool,
    /// Whether invalidation was observed before the matching outcome report.
    pub cleared_before_report: bool,
}

/// Production observation of the sidebar's opt-in trace file.
pub struct TraceObservation {
    /// Every complete line read after the writer confirmed a drain.
    pub lines: Vec<String>,
    /// Whether the unset-variable control created any trace target.
    pub file_created_without_environment: bool,
    /// Whether opening an existing trace preserved its bytes and appended new lines.
    pub existing_lines_preserved: bool,
    /// Snapshot/key delivery observations from the running loop.
    pub delivery: TraceDeliveryObservation,
    /// Once-only failure observations from the running loop.
    pub failures: TraceFailureObservation,
}

/// Production observations of which trace events earn records and endpoints.
pub struct TraceDeliveryObservation {
    /// Whether a stale snapshot emitted no snapshot record.
    pub stale_snapshot_omitted: bool,
    /// Whether the next accepted snapshot carried the omitted stale-snapshot count.
    pub stale_snapshot_counted: bool,
    /// Whether a handled no-op key ended at the first successful redraw attempt.
    pub no_op_key_reached_first_redraw: bool,
}

/// Production observations of the trace diagnostic's shared, once-only failure class.
pub struct TraceFailureObservation {
    /// Startup validation or open failure notices observed through the running sidebar.
    pub startup_failure_notices: u64,
    /// First-write failure notices observed through the running sidebar.
    pub write_failure_notices: u64,
    /// Whether both trace failures used the same diagnostic wording.
    pub failures_shared_wording: bool,
}

/// Production call counts for materially different worlds at injected elapsed values.
pub struct DiscoveryObservation {
    /// Calls in a world with no panes and no Cards.
    pub no_panes_calls: u64,
    /// Calls in a world with panes but no tracked Sessions.
    pub panes_present_calls: u64,
    /// Calls in a world whose tracked Sessions all have panes.
    pub paned_sessions_calls: u64,
    /// Calls in a world with a paneless Raised Card.
    pub paneless_raised_calls: u64,
    /// Calls in a world whose pane list is unreadable.
    pub unreadable_pane_list_calls: u64,
    /// Calls after the injected successful-sample interval has elapsed.
    pub after_interval_calls: u64,
    /// Whether a failed due listing reached the existing process-degradation notice.
    pub failed_attempt_was_visible: bool,
    /// Whether each observed tty was queried on every gather, including reused discovery gathers.
    pub per_tty_ran_every_gather: bool,
    /// Whether panes sharing one tty still produced only one per-tty query per gather.
    pub shared_tty_was_deduplicated: bool,
}

/// Production observation for a key arriving while Finder enrichment's git shim is blocked.
pub struct FinderObservation {
    /// Whether the key effect appeared before git was released.
    pub key_visible_before_release: bool,
    /// Whether new facts reordered rows only after a query-mutating key.
    pub published_only_on_query_mutation: bool,
    /// Cache-lifetime observations for same and replaced openings.
    pub opening: FinderOpeningObservation,
}

/// Production observations of the Finder enrichment cache's per-opening lifetime.
pub struct FinderOpeningObservation {
    /// Whether the repeated folder used its existing enrichment cache in the same opening.
    pub cache_reused: bool,
    /// Whether facts released after closing and reopening stayed out of the new opening's cache.
    pub old_opening_facts_ignored: bool,
}

/// Production observation of a failed action completing during a blocked gather.
pub struct StaleObservation {
    /// Whether any Card, state, or ordering from the stale result reached a frame.
    pub stale_truth_rendered: bool,
    /// Replacement gathers observed after several tick wakes during the blocked attempt.
    pub replacement_gathers: u64,
    /// Times the hook event that landed during the attempt reached the fold.
    pub event_fold_count: u64,
    /// Whether stale provisional cache effects were absent from the replacement.
    pub replacement_cache: ReplacementCacheObservation,
    /// Whether any screen observation from the stale envelope reached authoritative state.
    pub stale_screen_rendered: bool,
    /// Generation advancement observed through both production dispatch paths.
    pub generation: GenerationObservation,
}

/// Production observations that a stale envelope seeded neither worker-owned cache.
pub struct ReplacementCacheObservation {
    /// Whether replacement discovery ran again instead of using the stale envelope's sample.
    pub discovery_reprobed: bool,
    /// Whether replacement repository resolution ran again instead of using stale answers.
    pub repositories_reprobed: bool,
}

/// Production observations of the ordinary and separately routed command funnels.
pub struct GenerationObservation {
    /// Whether a failed mutating batch through the ordinary command funnel made its gather stale.
    pub ordinary_failed_batch_advanced_generation: bool,
    /// Whether a failed `RemoveWorktree` through its separate dispatch made its gather stale.
    pub failed_worktree_remove_advanced_generation: bool,
}

/// The one blocked-gather stale episode the canonical scenario observes.
struct StaleEpisode {
    /// Drops observed since the episode began.
    dropped_in_episode: u64,
    /// The stale request's own production identity.
    dropped_request: u64,
    /// The request identity of the first snapshot published after the drop.
    next_published_request: u64,
    /// Tty-less listings the *replacement* ran (windowed between drop and publication).
    discovery_calls: u64,
    /// Repository resolutions the *replacement* ran (windowed between drop and publication).
    repo_calls: u64,
    /// Screen reads the *replacement* ran (windowed between drop and publication).
    screen_calls: u64,
    /// Whether any publication ever carried the dropped request's own identity.
    stale_screen_rendered: bool,
    /// Whether the frame between the drop and the replacement publication showed pre-action truth.
    transient_frame_stale: bool,
    /// Newly folded event identities since the episode began.
    event_folds: Vec<u64>,
}

impl StaleEpisode {
    /// The number of replacement gathers the stale drop requested before its publication.
    ///
    /// One when every wake delivered while the failed batch completed — natural ticks and the
    /// injected event wake alike — coalesced into a single replacement (D4, A10).
    fn replacement_gathers(&self) -> u64 {
        self.next_published_request
            .saturating_sub(self.dropped_request)
    }

    /// Whether any stale snapshot was dropped in this episode.
    fn dropped(&self) -> bool {
        self.dropped_in_episode > 0
    }
}

/// The captured Claude Code permission dialog, compiled in from the capture itself — the same
/// `include_str!` `agentlemancer_core::screen`'s own tests and J9 use, never a second copy that could
/// drift from it.
const PERMISSION_DIALOG_CAPTURE: &str =
    include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

/// The question the shipped rule manifest's `bash_permission_prompt` rule requires
/// (`crates/agentlemancer/src/rules/claude.toml`), spelled out here because this crate asserts against
/// the *rendered world* and deliberately links neither `agentlemancer-core` nor `agentlemancer-ui`.
const DIALOG_QUESTION: &str = "Do you want to proceed?";

/// The reason a screen-corroborated Card's attention row draws: the shipped `bash_permission_prompt`
/// rule's own `word` (`crates/agentlemancer/src/rules/claude.toml`), which the row's reason column
/// spells for a `ScreenCorroborated` state (`agentlemancer_ui::render`'s `reason_word`, Q1).
const SCREEN_RULE_WORD: &str = "permission";

/// Whether the frame draws a screen-corroborated Card: a Waiting row in the Needs you section whose
/// reason column reads [`SCREEN_RULE_WORD`] (`ADR-0035`). No hook in this fixture ever
/// reports a permission request, so only the screen rule can put that word there.
fn waiting_by_screen(text: &str) -> bool {
    crate::section_rows(text, crate::NEEDS_YOU)
        .into_iter()
        .any(|row| {
            crate::row_state(row) == Some(agentlemancer_core::domain::CardState::Waiting)
                && row.contains(&format!(" {SCREEN_RULE_WORD} "))
        })
}

/// The dialog cut out of the capture, trailing whitespace dropped so this harness's narrow panes
/// do not wrap every row three times and push the dialog off the top of the screen (J9's own
/// treatment of the same bytes; what the rule engine matches on is untouched).
fn captured_dialog() -> String {
    let body: Vec<&str> = PERMISSION_DIALOG_CAPTURE.lines().collect();
    let start = body
        .iter()
        .position(|line| line.trim_start().starts_with('\u{2500}'))
        .unwrap_or(0);
    let end = body
        .iter()
        .position(|line| line.trim().starts_with("Esc to cancel"))
        .unwrap_or(body.len().saturating_sub(1));
    let mut cut: Vec<String> = body
        .get(start..=end)
        .unwrap_or_default()
        .iter()
        .map(|line| line.trim_end().to_owned())
        .collect();
    cut.push(String::new());
    cut.join("\n")
}

/// How many successive requests composed from one injected elapsed reading a correlated wait will
/// follow before it reports that every one of them was dropped as stale.
///
/// Three: a drop needs an action generation to advance, no cadence or TTL phase performs one, and
/// a fixture that retried forever would turn a real production defect into a timeout.
const ELAPSED_CORRELATION_ATTEMPTS: usize = 3;

/// How many consecutive accepted publications must carry one identical **complete** marker tuple
/// before this fixture adopts that tuple as a world's own expectation (R55-T5-02).
const SETTLED_PUBLICATIONS: usize = 3;

/// How many publications the settling loop reads before it gives up on a world settling.
const SETTLE_ATTEMPTS: usize = 16;

/// World B's own folder, and therefore the Crypt header the sidebar draws for it: `crypt_title`
/// is a total function of a path whose answer for an ordinary folder is its basename.
const SECOND_CRYPT: &str = "j16-second";

/// The Finder query typed while enrichment's `git` is held. Present in both rows' folders and in
/// neither row's title, so it keeps both rows and scores neither of them.
const FINDER_QUERY: &str = "rep";

/// The one query-mutating keystroke that publishes: [`FINDER_QUERY`] plus this.
const FINDER_QUERY_TAIL: &str = "o";

/// The query after that keystroke — still a folder hit for both rows, and now also a hit on row
/// B's published repository name, which is the only thing that may reorder them.
const FINDER_QUERY_MUTATED: &str = "repo";

/// Row A's transcript prompt, and therefore its drawn Finder title. Carries neither
/// [`FINDER_QUERY`] nor [`FINDER_QUERY_MUTATED`], so the query can only reach this row through
/// its folder and can never score it.
const ROW_A_TITLE: &str = "alpha prompt one";

/// Row B's drawn Finder title — see [`ROW_A_TITLE`].
const ROW_B_TITLE: &str = "beta prompt two";

/// Row C's drawn Finder title — see [`ROW_A_TITLE`].
const ROW_C_TITLE: &str = "gamma prompt three";

/// How many Cards a frame draws Unknown, counted through the one state a J9-shape Session can
/// honestly carry: `Unknown`, a quiet row under its worktree (`ADR-0035`). Each of this
/// fixture's worlds has its own count, which is the rendered half of that world's own expectation
/// (R55-T5-02).
fn unknown_cards(text: &str) -> usize {
    crate::quiet_count(text, agentlemancer_core::domain::CardState::Unknown)
}

/// Whether the stale episode's only Card (`stale worktree prompt`) is drawn as an agent row — an
/// attention row in a section or a quiet row of the projects' tree — never counting the footer's
/// `buried "…" · u to undo` news, which names it too.
fn stale_card_row(text: &str) -> bool {
    crate::attention_rows(text)
        .into_iter()
        .chain(crate::quiet_rows(text))
        .any(|line| line.contains("stale worktree prompt"))
}

/// The stale episode's post-action world: its repository's project still drawn (projects are
/// observed from git, `ADR-0031`) with no attention count on its header, and no row of its Card.
fn stale_post_action(text: &str) -> bool {
    crate::crypt_tree(text)
        .lines()
        .any(|line| crate::is_crypt_header(line) && line.trim_end().ends_with('❯'))
        && !stale_card_row(text)
}

/// Whether the frame draws a landed Bury's own report, `buried … · u to undo`
/// (`agentlemancer_core::plan`'s `bury_done_summary`).
///
/// This is what an action inside a hold can show: a mutating action leaves the previously
/// accepted view on screen until a snapshot is accepted (`ADR-0024`, `tick-worker.feature`), so
/// the Card list itself cannot change before the held gather is released — only the batch's own
/// report can.
fn bury_reported(text: &str) -> bool {
    (text.contains("buried ") || text.contains("hid ")) && text.contains("· u to undo")
}

/// The failed Bury's own flash, `Bury: <the store's own words>` — `agentlemancer_ui`'s
/// `"{action}: {detail}"` spelling of a failed outcome, which a successful Bury never draws (it
/// reports `buried … · u to undo`). See [`bury_reported`] for why a report is what a hold can
/// witness.
const FAILED_BURY_REPORTS: [&str; 2] = ["Bury: ", "Hide: "];

/// One settled world: the complete four-field marker tuple every publication over it must carry,
/// and where that world's quiet window opens in the publication log.
///
/// Observed, never computed — see [`SnappyTickHarness::settle_world`].
struct SettledWorld {
    /// The request whose publication closed the settling run.
    request: u64,
    /// The world's own complete tuple: what the envelope carried, and what it installed.
    expectation: WorldExpectation,
    /// Index into the publication log at which this world's quiet window begins.
    window_start: usize,
}

/// One world's whole expectation — the envelope markers **and** the installed state they must
/// produce, held together because a publication is only whole if both halves are (R55-T5-07).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WorldExpectation {
    /// The four field markers the envelope must carry.
    markers: SnapshotMarkers,
    /// The state installing that envelope must leave the shell in.
    installed: InstalledState,
}

impl WorldExpectation {
    /// The expectation one publication itself represents.
    const fn of(publication: &Publication) -> Self {
        Self {
            markers: publication.markers,
            installed: publication.installed,
        }
    }
}

impl SnappyTickHarness {
    /// Starts the isolated fixture, or skips loudly when its real-system prerequisites are absent.
    ///
    /// # Errors
    ///
    /// Returns a setup or subprocess error from the private sandbox.
    pub fn start() -> Result<Option<Self>> {
        let control = SnappyTickControl::create()?;
        let tools = ShimTools::discover()?;
        let shims = control.install_path_shims(&tools)?;
        let environment = control.environment();
        let Some(harness) = crate::Harness::start_with_child_environment(
            "",
            crate::AgentResolution::OnPath,
            &[shims.directory().to_path_buf()],
            &environment,
        )?
        else {
            return Ok(None);
        };
        Ok(Some(Self { harness, control }))
    }

    /// Writes one injected monotonic elapsed-time value for the running binary's next request.
    ///
    /// # Errors
    ///
    /// Returns a control-file write error.
    fn set_elapsed(&mut self, elapsed: ElapsedMillis) -> Result<()> {
        self.control.issue(ControlCommand::SetElapsed {
            millis: elapsed.as_u64(),
        })?;
        Ok(())
    }

    /// Starts one sidebar with a typed trace startup mode in the existing private mux.
    fn start_trace_sidebar(&self, launch: TraceLaunch) -> Result<u64> {
        let launcher = self
            .control
            .trace_launcher(&self.harness.agentlemancer, launch)?;
        let launcher = launcher.to_string_lossy().into_owned();
        self.harness.spawn_pane(
            crate::Placement::NewTab,
            &self.harness.work_dir(),
            &[&launcher],
        )
    }

    /// Starts an ordinary sidebar in its own tab and waits for its first rendered frame.
    ///
    /// # Errors
    ///
    /// The spawn or first-frame wait failed.
    fn start_sidebar(&self) -> Result<u64> {
        let bin = self.harness.agentlemancer.to_string_lossy().into_owned();
        let pane =
            self.harness
                .spawn_pane(crate::Placement::NewTab, &self.harness.work_dir(), &[&bin])?;
        self.harness.wait_for_text(
            pane,
            "the sidebar's first frame (its footer hint)",
            |text| text.contains("q quit"),
        )?;
        Ok(pane)
    }

    /// Starts an ordinary sidebar as the 40-column plain split of a shell in its own tab
    /// ([`crate::Placement::SidebarOf`]) and waits for its first rendered frame.
    ///
    /// For the Finder scenario, which reads the Finder's two-line cards — a row's title on one
    /// line, its gone-folder marker on the next — and the rank order of whole titles: the shape
    /// the Finder keeps below 80 columns. At 80 or more it is the full-screen table (`ADR-0033`),
    /// which clips a title's marker first and repeats the selected row's title in its detail pane;
    /// that table is J31's and the slice-7 journeys' to witness, not this fixture's.
    ///
    /// # Errors
    ///
    /// The spawn or first-frame wait failed.
    fn start_narrow_sidebar(&self) -> Result<u64> {
        let bin = self.harness.agentlemancer.to_string_lossy().into_owned();
        let work = self.harness.work_dir();
        let shell = self
            .harness
            .spawn_pane(crate::Placement::NewTab, &work, &["/bin/sh"])?;
        let pane = self
            .harness
            .spawn_pane(crate::Placement::SidebarOf(shell), &work, &[&bin])?;
        self.harness.wait_for_text(
            pane,
            "the narrow sidebar's first frame (its footer hint)",
            |text| text.contains("q quit"),
        )?;
        Ok(pane)
    }

    /// Starts a sidebar over one discovery world and waits for its first rendered frame.
    ///
    /// In [`DiscoveryWorld::UnreadablePaneList`] every listing fails, so from the first gather
    /// on a standing mux notice occupies the footer line where the hint was: the hint is drawn
    /// only until that gather publishes, and a hint-only wait races it. Either footer proves a
    /// frame was rendered.
    ///
    /// # Errors
    ///
    /// The spawn or first-frame wait failed.
    fn start_sidebar_in(&self, world: DiscoveryWorld) -> Result<u64> {
        match world {
            DiscoveryWorld::NoPanes
            | DiscoveryWorld::PanesPresent
            | DiscoveryWorld::PanedSessions
            | DiscoveryWorld::PanelessRaised => self.start_sidebar(),
            DiscoveryWorld::UnreadablePaneList => {
                let bin = self.harness.agentlemancer.to_string_lossy().into_owned();
                let pane = self.harness.spawn_pane(
                    crate::Placement::NewTab,
                    &self.harness.work_dir(),
                    &[&bin],
                )?;
                self.harness.wait_for_text(
                    pane,
                    "the sidebar's first frame (its footer hint, or the mux notice replacing it)",
                    |text| text.contains("q quit") || text.contains("wezterm cli unreadable"),
                )?;
                Ok(pane)
            }
        }
    }

    /// Waits for a **new** `snapshot_published` observation to appear in the log.
    fn wait_next_publish(&mut self, what: &str) -> Result<()> {
        self.wait_next_publish_observed(what).map(|_| ())
    }

    /// Waits for a **new** `snapshot_published` observation and answers the whole publication —
    /// its request identity, its gather stamp, its four-field marker tuple and what it installed —
    /// so a caller can correlate the running frame with the one request production installed to
    /// produce it (R55-T5-03).
    ///
    /// Unqualified on purpose: this accepts *whichever* publication arrives next, which is honest
    /// only where the caller has not just changed something a request must be composed after. Any
    /// caller that has is required to use [`Self::wait_publish_for_elapsed`] instead (R55-T5-05).
    ///
    /// # Errors
    ///
    /// The observation never arrived inside the bounded wait.
    fn wait_next_publish_observed(&mut self, what: &str) -> Result<Publication> {
        let observation = self
            .control
            .wait_for_observation(|observation| {
                matches!(observation, ControlObservation::SnapshotPublished { .. })
            })
            .with_context(|| {
                format!("no new snapshot_published observation while waiting for {what}")
            })?;
        match observation {
            ControlObservation::SnapshotPublished {
                request,
                started_at,
                markers,
                installed,
            } => Ok(Publication {
                request,
                started_at,
                markers,
                installed,
            }),
            other => bail!("waiting for a publication while waiting for {what} returned {other:?}"),
        }
    }

    /// Waits for the publication of a gather request **production composed from `elapsed`**.
    ///
    /// The whole of T5-05's correction. Writing an injected elapsed value and then accepting the
    /// next publication proves nothing about *which* reading produced it: a request already in
    /// flight when the write landed publishes just the same, and its answer is the pre-write
    /// world's. This names a request whose own recorded reading is the value just written — a
    /// request that therefore cannot predate the write — and then waits for that exact request's
    /// outcome, following the replacement when the request it named was dropped as stale.
    ///
    /// The caller must have written `elapsed` (and a value distinct from the previous one) before
    /// calling; nothing here writes it, so a phase that must arm a gate or start a process between
    /// the write and the wait can still do so.
    ///
    /// # Errors
    ///
    /// No request carrying that reading was posted, or none of them ever reached an outcome,
    /// inside the bounded waits — or every one of `ELAPSED_CORRELATION_ATTEMPTS` such requests was
    /// dropped as stale, which is reported rather than retried forever.
    fn wait_publish_for_elapsed(
        &mut self,
        elapsed: ElapsedMillis,
        what: &str,
    ) -> Result<Publication> {
        let elapsed = elapsed.as_u64();
        let mut dropped = Vec::new();
        for _ in 0..ELAPSED_CORRELATION_ATTEMPTS {
            let request = self
                .control
                .wait_for_request_with_elapsed(elapsed)
                .with_context(|| {
                    format!(
                        "no gather request composed from elapsed {elapsed} while waiting for {what}"
                    )
                })?;
            match self
                .control
                .wait_for_request_outcome(request)
                .with_context(|| {
                    format!(
                        "request {request} (elapsed {elapsed}) never completed while waiting for \
                         {what}"
                    )
                })? {
                RequestOutcome::Published(publication) => return Ok(publication),
                RequestOutcome::Dropped { request, .. } => dropped.push(request),
            }
        }
        bail!(
            "every gather request composed from elapsed {elapsed} was dropped as stale while \
             waiting for {what}: {dropped:?}"
        )
    }

    /// Writes one injected elapsed value and waits for the publication of a request composed from
    /// it — [`Self::set_elapsed`] and [`Self::wait_publish_for_elapsed`] as one step.
    ///
    /// # Errors
    ///
    /// A control-file write error, or either half of the correlated wait.
    fn set_elapsed_and_wait_publish(
        &mut self,
        elapsed: ElapsedMillis,
        what: &str,
    ) -> Result<Publication> {
        self.set_elapsed(elapsed)?;
        self.wait_publish_for_elapsed(elapsed, what)
    }

    /// Selects the `n`th Card from the top of the projects' tree (0-based), every step confirmed
    /// ([`crate::Harness::step_to_next_tree_card`]): the first Crypt header, then each Card in
    /// turn, crossing the worktree rows and headers between them.
    ///
    /// Valid for a sidebar whose worktree rows each hold at most one Card.
    ///
    /// # Errors
    ///
    /// A send or a marker wait failed.
    fn select_nth_card(&self, sidebar: u64, n: usize) -> Result<()> {
        self.harness.select_first_crypt_header(sidebar)?;
        for _ in 0..=n {
            self.harness.step_to_next_tree_card(sidebar)?;
        }
        Ok(())
    }

    /// The Finder's rendered row identities, in rendered order — this scenario's three seeded
    /// titles ([`ROW_A_TITLE`], [`ROW_B_TITLE`], [`ROW_C_TITLE`], each a transcript's own first
    /// user prompt, per the claude-code adapter's title derivation).
    ///
    /// Order and identity, never the per-row markers: a row may gain fact-derived ink without
    /// changing identity, which is exactly what this helper must ignore. None of the three titles
    /// carries the query word this scenario types, so what a row is *called* can never be what
    /// ranks it — only a published enrichment fact can (R55-T5-01).
    ///
    /// # Errors
    ///
    /// A failed `get-text` on the sidebar pane.
    fn finder_rows(&self, sidebar: u64) -> Result<Vec<String>> {
        let text = self.harness.text(sidebar)?;
        let mut rows = Vec::new();
        for line in text.lines() {
            if line.contains(ROW_A_TITLE) {
                rows.push("one".to_owned());
            } else if line.contains(ROW_B_TITLE) {
                rows.push("two".to_owned());
            } else if line.contains(ROW_C_TITLE) {
                rows.push("three".to_owned());
            }
        }
        Ok(rows)
    }

    /// Whether the Finder row whose title line holds `title` currently draws
    /// `Phrase::FinderGoneFolder` on its own second line.
    ///
    /// Line-precise on purpose: a Finder card is two lines, its marker is drawn on the line
    /// *below* its title, and this scenario deliberately keeps more than one gone folder in the
    /// Catalog — a whole-frame `contains` could be satisfied by a different row's marker.
    ///
    /// # Errors
    ///
    /// A failed `get-text` on the sidebar pane.
    fn row_marker(&self, sidebar: u64, title: &str) -> Result<bool> {
        let text = self.harness.text(sidebar)?;
        let lines: Vec<&str> = text.lines().collect();
        let Some(index) = lines.iter().position(|line| line.contains(title)) else {
            return Ok(false);
        };
        Ok(lines.get(index + 1).is_some_and(|line| {
            line.contains(Phrase::FinderGoneFolder.display(self.harness.words()))
        }))
    }

    /// [`Self::row_marker`], polled until it answers `true` or the fixture's bounded wait expires.
    ///
    /// `false` is a **real answer** here rather than a timeout to report: when the old opening's
    /// late facts are accepted, the folder is marked known, is never re-probed, and no marker can
    /// ever appear — so this must be reportable as a failed observation, not as an error that
    /// hides which contract broke (R55-T5-01).
    ///
    /// # Errors
    ///
    /// None today: a transient `get-text` failure is retried until the deadline. The signature
    /// stays `Result` because it reads a live pane.
    fn wait_for_row_marker(&self, sidebar: u64, title: &str) -> Result<bool> {
        let deadline = Instant::now() + OBSERVATION_WAIT;
        loop {
            if self.row_marker(sidebar, title).unwrap_or(false) {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The number of distinct ttys the private mux currently reports for its panes.
    ///
    /// # Errors
    ///
    /// A failed or unparseable `wezterm cli list`.
    fn distinct_ttys(&self) -> Result<usize> {
        let stdout = self.harness.cli(&["list", "--format", "json"])?;
        let value: serde_json::Value = serde_json::from_str(&stdout)
            .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
        let mut ttys = std::collections::BTreeSet::new();
        for pane in value.as_array().into_iter().flatten() {
            if let Some(tty) = pane.get("tty_name").and_then(serde_json::Value::as_str)
                && !tty.is_empty()
            {
                ttys.insert(tty.to_owned());
            }
        }
        Ok(ttys.len())
    }

    /// Builds one [`DiscoveryWorld`]'s mux-side state, then its control-plane half.
    ///
    /// Each world stands alone: tracking is reset to an explicit empty store (so no world sees a
    /// stale world's standing) and the previous world's seeded catalog transcripts are removed,
    /// giving every named world exactly its contracted shape (F48-A2-04). The initial mux pane
    /// (id 0) is always kept: it is the spawn anchor [`crate::Harness::spawn_pane`] uses.
    ///
    /// # Errors
    ///
    /// A spawn, transcript write, or tracking write failed.
    fn select_world(&mut self, world: DiscoveryWorld) -> Result<()> {
        // Remove every pane but the initial anchor from the previous world.
        let mut others = Vec::new();
        for pane in self.harness.panes().unwrap_or_default() {
            if pane.pane_id != 0 {
                others.push(pane.pane_id.to_string());
            }
        }
        for pane in others {
            let _ = self.harness.cli(&["kill-pane", "--pane-id", &pane]);
        }
        self.reset_world_state()?;
        match world {
            DiscoveryWorld::NoPanes | DiscoveryWorld::UnreadablePaneList => {}
            DiscoveryWorld::PanesPresent => {
                self.harness.spawn_pane(
                    crate::Placement::NewTab,
                    &self.harness.work_dir(),
                    &["/bin/sh"],
                )?;
                self.harness.spawn_pane(
                    crate::Placement::NewTab,
                    &self.harness.work_dir(),
                    &["/bin/sh"],
                )?;
            }
            DiscoveryWorld::PanedSessions => {
                self.harness
                    .start_fixture(crate::Placement::NewTab, "world-paned")?;
                self.harness.track(&["world-paned"])?;
            }
            DiscoveryWorld::PanelessRaised => {
                self.harness
                    .write_transcript("world-paneless", "paneless prompt")?;
                self.harness.track(&["world-paneless"])?;
            }
        }
        self.control.select_world(world)
    }

    /// Resets tracking to an explicit empty store and removes this scenario's seeded catalog
    /// transcripts, so each world starts with exactly the standing and Catalog its contract names.
    ///
    /// The store is written empty (not deleted): an existing store is never "untouched", so no
    /// first-start adoption can re-Raise catalog Sessions behind the world's back.
    ///
    /// # Errors
    ///
    /// A store that could not be opened in the temp data dir, or a save that failed.
    fn reset_world_state(&self) -> Result<()> {
        let tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::new(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });
        let store = Store::open(self.harness.data_dir())
            .context("opening the temp tracking store for the world reset")?;
        store
            .save(&tracking)
            .context("saving the blank tracking store for the world reset")?;
        // Remove the transcripts this scenario seeds, so a Catalog-only Session cannot leak
        // from one world into the next.
        let projects = self
            .harness
            .claude_home()
            .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
            .join(agentlemancer_agents::claude_code::project_dir_name(
                &self.harness.work_dir(),
            ));
        for session in ["world-paned", "world-paneless"] {
            let _ = std::fs::remove_file(projects.join(format!("{session}.jsonl")));
        }
        Ok(())
    }

    /// Waits for a quitted sidebar's process to actually leave the pane, so a world reset cannot
    /// race a dying sidebar's last bookkeeping.
    ///
    /// A `q` quits the sidebar's serve loop and restores the terminal, so the pane's text
    /// switching away from the TUI footer is the observable transition.
    ///
    /// # Errors
    ///
    /// A read failure, or the transition never arriving inside the bounded wait.
    fn wait_sidebar_quits(&self, sidebar: u64) -> Result<()> {
        let deadline = Instant::now() + OBSERVATION_WAIT;
        loop {
            let quit = self
                .harness
                .text(sidebar)
                .map_or(true, |text| !text.contains("q quit"));
            if quit {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("sidebar {sidebar} never left its TUI after `q`");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Blocks the startup gather and later tick-driven ones, sends keys during each, and observes
    /// frames before release — the whole of A1's state-driven witness, plus a genuinely blocked
    /// screen read on the gather side (D8) and a state-dependent action against the accepted
    /// snapshot (A11).
    ///
    /// # Whole publications, against a complete expected tuple (R55-T5-02)
    ///
    /// The scenario drives three materially different worlds and, for each, **observes** the
    /// complete four-field marker tuple rather than computing one: a world is settled once
    /// `SETTLED_PUBLICATIONS` consecutive accepted publications carry one identical tuple, and
    /// that tuple becomes the world's expectation. Production's own arithmetic for panes,
    /// processes, repositories and screens is therefore never guessed at — which is the only
    /// honest way to hold a fixture to *all four* fields rather than to the one it can predict.
    ///
    /// * **World A** — one live screen-eligible Session, in the `proj` Crypt.
    /// * **World B** — a second live screen-eligible Session in its own second folder, so every
    ///   one of the four markers moves at once: one more pane, one more process on one more tty,
    ///   one more resolved folder, one more planned screen read. The fixture asserts all four
    ///   genuinely differ from world A's, so a publication that took even one field from the
    ///   wrong gather can match neither world's tuple.
    /// * **World C** — world B with the first Card buried: the same panes, processes and folders,
    ///   one screen read fewer, and one Crypt header fewer on screen.
    ///
    /// Every accepted publication inside each world's quiet window is compared field by field
    /// against that world's whole tuple (`Self::window_offenders`), and the two publications
    /// this scenario deliberately produces while a subprocess was held — the released screen read
    /// and the replacement after the stale gather — are compared against theirs too, each paired
    /// with the frame it installed.
    ///
    /// # Errors
    ///
    /// Returns a sandbox control or observation error.
    #[expect(
        clippy::too_many_lines,
        reason = "Three settled worlds, each with its own world change, block, release, publication and frame; splitting would obscure the one timeline."
    )]
    pub fn blocked_gather_input(&mut self) -> Result<BlockedGatherObservation> {
        // World A's Session: one live Session whose Card reads `Unknown` with a verified pane, so
        // a gather plans a screen probe for it. The stub emits only `SessionStart` (which bears no
        // state) and then nothing state-bearing ever again — the J9 shape, which the sandbox has
        // already proven reads `Unknown` (tests/screen_corroboration.rs).
        let agent_proj = self
            .harness
            .start_fixture(crate::Placement::NewTab, "snappy-screen")?;

        // Phase A — hold the very first (startup) gather on its own channel, and show that a key
        // is handled while it is: the `?` key map opens with still no snapshot accepted.
        self.control.block_next(ControlledProbe::WeztermList)?;
        let sidebar = self.start_sidebar()?;
        let blocked_a = self
            .control
            .wait_until_blocked(ControlledProbe::WeztermList)?;
        // Plain's diagnostic line, or immersive's title screen (Arc 20 slice 6).
        let startup = |text: &str| {
            text.contains("observing the first tick...")
                || text.contains("Waiting for the first observation")
        };
        let startup_text = self.harness.wait_for_text(
            sidebar,
            "the startup diagnostic while the first gather is held",
            startup,
        )?;
        let placeholder_visible = startup(&startup_text);
        // The seeded Session's own Card identity, checked independently of the placeholder: the
        // J9-shape `snappy-screen` stub emits only `SessionStart`, so its Card reads `Unknown`,
        // and `Unknown` is the Card's rendered state label — it cannot be drawn while no Card
        // exists. A broken frame holding both the placeholder and a Card therefore reports
        // `card_visible = true` instead of hiding the Card behind the placeholder's presence.
        let card_visible = unknown_cards(&startup_text) > 0;
        self.harness.send(sidebar, "?")?;
        let key_frame = self.harness.wait_for_text(
            sidebar,
            "the key map overlay while the startup gather is still held",
            |text| text.contains("go to the agent"),
        )?;
        let startup_key_visible = key_frame.contains("go to the agent");
        self.control.release(blocked_a)?;
        let req0 = self
            .wait_next_publish_observed("the startup gather's snapshot")?
            .request;
        self.harness.send(sidebar, "\u{1b}")?;

        // World A settles: three consecutive publications carrying one identical whole tuple,
        // which is the tuple every later publication over this world must also carry.
        let world_a = self.settle_world("world A (one Card, one Crypt)")?;
        let frame_a = self.harness.wait_for_text(
            sidebar,
            "world A's single screen-eligible Card in the `proj` Crypt",
            |text| unknown_cards(text) == 1 && text.contains(crate::PROJECT_NAME),
        )?;
        let frame_holds_a = unknown_cards(&frame_a) == 1
            && frame_a.contains(crate::PROJECT_NAME)
            && !frame_a.contains(SECOND_CRYPT);
        // One further publication before the window is read, so the check can never pass by
        // covering nothing: `window_offenders` is only a witness over publications that exist.
        self.wait_next_publish("a publication inside world A's quiet window")?;
        let a_offenders = self.window_offenders(&world_a)?;

        // World B — a second live screen-eligible Session in its own folder, which is what moves
        // all four markers at once (one pane, one tty's processes, one folder, one screen read).
        // Its own Crypt header is the rendered half of the same change.
        let second = self.harness.work_dir().join(SECOND_CRYPT);
        std::fs::create_dir_all(&second)
            .with_context(|| format!("creating world B's own folder {}", second.display()))?;
        let agent_second =
            self.harness
                .start_fixture_in(crate::Placement::NewTab, "snappy-screen-2", &second)?;
        let world_b = self.settle_world("world B (two Cards, two Crypts)")?;
        let frame_b = self.harness.wait_for_text(
            sidebar,
            "world B's two screen-eligible Cards, one per Crypt",
            |text| {
                unknown_cards(text) == 2
                    && text.contains(crate::PROJECT_NAME)
                    && text.contains(SECOND_CRYPT)
            },
        )?;
        let frame_holds_b = unknown_cards(&frame_b) == 2
            && frame_b.contains(crate::PROJECT_NAME)
            && frame_b.contains(SECOND_CRYPT);

        // Phase B1 — hold one screen read on the gather side (D8): the first `get-text` of the
        // tick is blocked, and a key is handled while it is held.
        self.control.block_next(ControlledProbe::Screen)?;
        let blocked_screen = self.control.wait_until_blocked(ControlledProbe::Screen)?;
        self.harness.send(sidebar, "?")?;
        let screen_key_frame = self.harness.wait_for_text(
            sidebar,
            "the key map overlay while the screen read is held",
            |text| text.contains("go to the agent"),
        )?;
        let screen_key_visible = screen_key_frame.contains("go to the agent");
        self.control.release(blocked_screen)?;
        let published_1 =
            self.wait_next_publish_observed("the gather whose screen read was held")?;
        self.harness.send(sidebar, "\u{1b}")?;
        // The frame request `req1` installed: still world B's own two Cards in their two Crypts.
        let frame_1 = self.harness.wait_for_text(
            sidebar,
            "both screen-eligible Cards to survive the released screen gather",
            |text| {
                unknown_cards(text) == 2
                    && text.contains(crate::PROJECT_NAME)
                    && text.contains(SECOND_CRYPT)
            },
        )?;
        let frame_holds_1 = unknown_cards(&frame_1) == 2
            && frame_1.contains(crate::PROJECT_NAME)
            && frame_1.contains(SECOND_CRYPT);
        // World B's quiet window closes here — its settling run plus the publication the held
        // screen read produced, every one of which must carry world B's whole tuple.
        self.wait_next_publish("a further publication inside world B's quiet window")?;
        let b_offenders = self.window_offenders(&world_b)?;

        // Phase B2 — a state-dependent action while a later gather is blocked (A11): Bury can
        // only succeed if input is planned against the accepted snapshot's Card (an empty or
        // in-flight truth has nothing to bury and would be refused), so the Bury's own report
        // drawn before release is the honest witness that it landed against accepted truth. Bury
        // is a `SaveTracking` batch, so it also advances the action generation and the blocked
        // gather is dropped on arrival (D3) rather than rolling the screen back.
        //
        // What a held gather lets the frame show is the report and nothing more: a drop "leaves
        // the previous `Derived` value on screen" (`ADR-0024`), so the Card list changes only when
        // a snapshot is accepted — the replacement, after release. A wait for the one-Card list
        // inside the hold can therefore only be answered by production's own `wezterm` call
        // timeout (2 s) ending the hold unheld; the list is read after release instead.
        //
        // The Card is selected before the gate is armed: selecting is a UI-only walk of confirmed
        // keystrokes, each a `wezterm cli` round trip, and nothing about it needs the gather held.
        self.select_nth_card(sidebar, 0)?;
        self.control.block_next(ControlledProbe::WeztermList)?;
        let blocked_b = self
            .control
            .wait_until_blocked(ControlledProbe::WeztermList)?;
        self.harness.send(sidebar, "b")?;
        let landed_frame = self.harness.wait_for_text(
            sidebar,
            "the Bury's own report while the later gather is held",
            bury_reported,
        )?;
        let bury_landed_while_held = bury_reported(&landed_frame);
        self.control.release(blocked_b)?;
        let published_2 =
            self.wait_next_publish_observed("the replacement after the stale later gather")?;
        let bury_frame = self.harness.wait_for_text(
            sidebar,
            "the replacement's frame with the buried Card gone",
            |text| unknown_cards(text) == 1,
        )?;
        // Which Crypt survived is read off the frame rather than assumed from the persisted Crypt
        // order: exactly one of the two headers must be gone, and world C's own rendered shape is
        // then held to that same answer.
        let survived_second =
            bury_frame.contains(SECOND_CRYPT) && !bury_frame.contains(crate::PROJECT_NAME);
        let survived_proj =
            bury_frame.contains(crate::PROJECT_NAME) && !bury_frame.contains(SECOND_CRYPT);
        let state_dependent_frame = bury_landed_while_held
            && unknown_cards(&bury_frame) == 1
            && (survived_second != survived_proj);
        let (survivor, vanished) = if survived_second {
            (SECOND_CRYPT, crate::PROJECT_NAME)
        } else {
            (crate::PROJECT_NAME, SECOND_CRYPT)
        };
        let world_c = self.settle_world("world C (one Card, after the Bury)")?;
        let frame_c = self.harness.wait_for_text(
            sidebar,
            "the replacement's post-action single-Card frame",
            |text| unknown_cards(text) == 1 && text.contains(survivor) && !text.contains(vanished),
        )?;
        let frame_holds_c = unknown_cards(&frame_c) == 1
            && frame_c.contains(survivor)
            && !frame_c.contains(vanished);
        self.wait_next_publish("a publication inside world C's quiet window")?;
        let c_offenders = self.window_offenders(&world_c)?;

        // Phase D — the **screens** field's own post-install observable (R55-T5-07). Every other
        // field's installed consequence is a count the shell holds directly; a screen read leaves
        // exactly one trace behind, Rule Sc's `ScreenCorroborated`, and it leaves that trace only
        // when the pane it read actually held a dialog. World C's own settled expectation carries
        // zero of them, so putting the captured dialog on the surviving Session's pane makes the
        // screens field move something *after* installation — and that movement is correlated with
        // the one request that installed it, and cross-checked against the rendered line a user
        // could walk to the pane and verify.
        let dialog = self.harness.work_dir().join("j16-permission-dialog.txt");
        std::fs::write(&dialog, captured_dialog())
            .with_context(|| format!("writing the captured dialog to {}", dialog.display()))?;
        let survivor_pane = if survived_second {
            agent_second
        } else {
            agent_proj
        };
        self.harness
            .send_line(survivor_pane, &format!("screen {}", dialog.display()))?;
        self.harness.wait_for_text(
            survivor_pane,
            "the captured permission dialog on the surviving Session's own pane",
            |text| text.contains(DIALOG_QUESTION),
        )?;
        let screen_frame = self.harness.wait_for_text(
            sidebar,
            "the surviving Card to read Waiting, by the screen rule's word, in Needs you",
            waiting_by_screen,
        )?;
        let corroborated = self.wait_for_corroborated_publication()?;
        // The screens field reached installed state: world C installed no corroboration at all,
        // this request installed exactly one, and the frame says the same thing in the user's own
        // words. A publication that took its screens from another gather cannot satisfy all three.
        let screens_installed_observable = world_c.expectation.installed.screen_corroborated == 0
            && corroborated.installed.screen_corroborated == 1
            && corroborated.request > world_c.request
            && waiting_by_screen(&screen_frame);
        self.harness.send(sidebar, "q")?;

        // Distinguishable in every field: unless world A and world B genuinely disagree about
        // panes *and* processes *and* repositories *and* screens, a mixed publication could still
        // match a world's tuple by accident, and the whole-snapshot witness would be worth less
        // than it claims (R55-T5-02).
        let markers_a = world_a.expectation.markers;
        let markers_b = world_b.expectation.markers;
        let distinguishable = markers_a.panes != markers_b.panes
            && markers_a.processes != markers_b.processes
            && markers_a.repositories != markers_b.repositories
            && markers_a.screens != markers_b.screens;
        // And distinguishable in every *installed* field too, which is what makes the whole-tuple
        // comparison a witness over what production put into the shell rather than over what the
        // fixture read out of the envelope on its way in (R55-T5-07). `screen_corroborated` is the
        // one installed field a change of world cannot move — a screen read that matches nothing
        // installs nothing — so phase D witnesses it instead.
        let installed_a = world_a.expectation.installed;
        let installed_b = world_b.expectation.installed;
        let installed_distinguishable = installed_a.panes != installed_b.panes
            && installed_a.processes != installed_b.processes
            && installed_a.enriched_folders != installed_b.enriched_folders
            && installed_a.cards != installed_b.cards
            && installed_a.crypts != installed_b.crypts;
        // Every publication this scenario produced installed the panes and processes its own
        // envelope carried — not a count that merely agreed, the shell's own vectors read back
        // afterwards (R55-T5-07). Correct code cannot make these differ; an installation that
        // took either vector from anywhere but this envelope can.
        let envelope_installed_mismatches: Vec<Publication> = self
            .control
            .published_snapshots()
            .into_iter()
            .filter(|publication| {
                publication.installed.panes != publication.markers.panes
                    || publication.installed.processes != publication.markers.processes
            })
            .collect();
        let whole_snapshots_only = distinguishable
            && installed_distinguishable
            && screens_installed_observable
            && envelope_installed_mismatches.is_empty()
            && world_b.expectation != world_c.expectation
            && req0 < world_a.request
            && world_a.request < world_b.request
            && world_b.request < published_1.request
            && published_1.request < published_2.request
            && published_2.request <= world_c.request
            && WorldExpectation::of(&published_1) == world_b.expectation
            && WorldExpectation::of(&published_2) == world_c.expectation
            && a_offenders.is_empty()
            && b_offenders.is_empty()
            && c_offenders.is_empty()
            && frame_holds_a
            && frame_holds_b
            && frame_holds_1
            && frame_holds_c;
        if !whole_snapshots_only {
            // A failed witness names what it saw, in the same spirit as `Harness::diagnostics`:
            // "some tuple differed" was the finding, so a bare `false` would repeat the mistake.
            eprintln!(
                "J16 whole-publication witness failed\n  \
                 world A: request {} expectation {:?}\n  \
                 world B: request {} expectation {:?}\n  \
                 world C: request {} expectation {:?}\n  \
                 req0={req0} published_1={published_1:?} published_2={published_2:?}\n  \
                 corroborated={corroborated:?}\n  \
                 offenders: A={a_offenders:?} B={b_offenders:?} C={c_offenders:?}\n  \
                 frames: a={frame_holds_a} b={frame_holds_b} req1={frame_holds_1} \
                 c={frame_holds_c}; distinguishable={distinguishable} \
                 installed_distinguishable={installed_distinguishable} \
                 screens_installed_observable={screens_installed_observable}\n  \
                 publications whose installed panes/processes were not their envelope's: \
                 {envelope_installed_mismatches:?}",
                world_a.request,
                world_a.expectation,
                world_b.request,
                world_b.expectation,
                world_c.request,
                world_c.expectation,
            );
        }

        Ok(BlockedGatherObservation {
            startup: StartupObservation {
                placeholder_visible,
                card_visible,
            },
            boundary: WorkerBoundaryObservation {
                key_visible_before_release: startup_key_visible || state_dependent_frame,
                screen_probe_blocked_with_gather: screen_key_visible,
            },
            // Derived from the Bury's landing while the gather was held: the action was planned
            // against the latest accepted snapshot, never against the in-flight gather.
            action_used_latest_accepted_snapshot: state_dependent_frame,
            whole_snapshots_only,
            screens_installed_observable,
        })
    }

    /// Waits for the first publication whose **installed** state carries a screen corroboration.
    ///
    /// The screens field's post-install observable (R55-T5-07): Rule Sc is the only thing a screen
    /// read can leave behind in the shell, so this is where a screens field is witnessed *arriving*
    /// rather than merely being counted on its way in.
    ///
    /// # Errors
    ///
    /// No such publication arrived inside the bounded wait.
    fn wait_for_corroborated_publication(&mut self) -> Result<Publication> {
        let observation = self
            .control
            .wait_for_observation(|observation| {
                matches!(
                    observation,
                    ControlObservation::SnapshotPublished { installed, .. }
                        if installed.screen_corroborated > 0
                )
            })
            .context("no publication ever installed a screen corroboration")?;
        match observation {
            ControlObservation::SnapshotPublished {
                request,
                started_at,
                markers,
                installed,
            } => Ok(Publication {
                request,
                started_at,
                markers,
                installed,
            }),
            other => bail!("waiting for a corroborated publication returned {other:?}"),
        }
    }

    /// Reads accepted publications until `SETTLED_PUBLICATIONS` consecutive ones carry one
    /// identical complete marker tuple, and adopts that tuple as the world's own expectation.
    ///
    /// A world this fixture has just changed takes a tick or two to reach the gather, and a run
    /// of identical *whole* tuples is what makes the adopted expectation an **observation of the
    /// world the fixture built** rather than an arithmetic guess at how production counts panes,
    /// processes, folders and screen reads — the only way a fixture can honestly hold every one
    /// of the four fields (R55-T5-02).
    ///
    /// # Errors
    ///
    /// The world never settled inside [`SETTLE_ATTEMPTS`] publications; the message names every
    /// tuple that was seen, so an unstable field is identifiable rather than merely reported.
    fn settle_world(&mut self, what: &str) -> Result<SettledWorld> {
        let mut seen: Vec<Publication> = Vec::new();
        let mut run = 0_usize;
        for _ in 0..SETTLE_ATTEMPTS {
            let observed = self.wait_next_publish_observed(what)?;
            let expectation = WorldExpectation::of(&observed);
            run = match seen.last() {
                Some(previous) if WorldExpectation::of(previous) == expectation => {
                    run.saturating_add(1)
                }
                _ => 1,
            };
            seen.push(observed);
            if run >= SETTLED_PUBLICATIONS {
                // The window opens after the last publication the settle loop CONSUMED, never
                // after the last one in the log (F02: see `count_snapshots_consumed`).
                let window_start =
                    usize::try_from(self.control.count_snapshots_consumed()).unwrap_or(usize::MAX);
                return Ok(SettledWorld {
                    request: observed.request,
                    expectation,
                    window_start,
                });
            }
        }
        bail!(
            "{what} never settled: no {SETTLED_PUBLICATIONS} consecutive publications shared one \
             complete marker tuple inside {SETTLE_ATTEMPTS} publications; observed {seen:?}"
        )
    }

    /// Every publication recorded since `world`'s quiet window opened whose complete marker tuple
    /// is not `world`'s own — empty when every publication over that world was whole.
    ///
    /// This is the per-publication half of the whole-snapshot witness: a frame assembled from two
    /// different gathers' fields matches no world's tuple and turns up here (R55-T5-02).
    ///
    /// # Errors
    ///
    /// The window is **empty** — an empty answer over no publications at all would be a witness
    /// that covers nothing, which is the shape of check this amendment exists to remove.
    fn window_offenders(&self, world: &SettledWorld) -> Result<Vec<Publication>> {
        let window: Vec<Publication> = self
            .control
            .published_snapshots()
            .into_iter()
            .skip(world.window_start)
            .collect();
        if window.is_empty() {
            bail!(
                "world (request {}, expectation {:?}) has an empty quiet window: nothing was \
                 published after it settled, so there is nothing for the whole-publication check \
                 to check",
                world.request,
                world.expectation
            );
        }
        Ok(window
            .into_iter()
            .filter(|publication| WorldExpectation::of(publication) != world.expectation)
            .collect())
    }

    /// Primes two repo entries and drives successful and failed worktree-removal attempts.
    ///
    /// # Errors
    ///
    /// Returns a sandbox, git-fixture, or observation error.
    pub fn repo_cache_use_and_invalidation(
        &mut self,
        inside_ttl: ElapsedMillis,
    ) -> Result<RepoCacheObservation> {
        let inside_ttl = inside_ttl.as_u64().min(9_999);
        let base = self.harness.work_dir();
        let root_a = base.join("j16-repo-a");
        let root_b = base.join("j16-repo-b");
        let fixture_a = crate::git_fixture::GitFixture::build(&root_a)
            .with_context(|| format!("building git fixture under {}", root_a.display()))?;
        let fixture_b = crate::git_fixture::GitFixture::build(&root_b)
            .with_context(|| format!("building git fixture under {}", root_b.display()))?;
        let worktree_a = fixture_a.worktree.clone();
        let worktree_b = fixture_b.worktree.clone();
        let basename_a = basename(&worktree_a)?;
        let basename_b = basename(&worktree_b)?;

        // Seed and track one Session per worktree. `repo-a` first so its Crypt is the first row.
        // Transcript-seeded, no live stub: the archive offer follows only the Bury of a Dead
        // Card (`bury.rs`: no removal offer for a living agent, `ADR-0043` L21), and what this
        // scenario witnesses is the cache's reaction to a removal, which needs that offer.
        self.harness
            .write_transcript_in("repo-a", "repo a prompt", &worktree_a)
            .context("seeding the Session transcript in fixture A's worktree")?;
        self.harness
            .write_transcript_in("repo-b", "repo b prompt", &worktree_b)
            .context("seeding the Session transcript in fixture B's worktree")?;
        self.harness.track(&["repo-a", "repo-b"])?;
        let sidebar = self.start_sidebar()?;
        self.wait_next_publish("the repo sidebar's first accepted snapshot")?;
        // The first acceptance makes each Raised Card's repository root a known project
        // (`ADR-0031`: `group_order` membership), so the gather after it resolves those roots for
        // the first time — new folders, not cache misses. The priming gather is therefore one
        // composed after that acceptance, correlated by its own injected reading.
        self.set_elapsed_and_wait_publish(
            ElapsedMillis::new(1),
            "the priming gather, which resolves the repository roots",
        )?;

        // Inside the injected TTL since the priming gather, the next gather serves the cache. The
        // publication waited for is the one whose request production actually composed from the
        // injected reading — an in-flight request posted before the write would answer for the
        // pre-write world and the count below would be measuring the wrong gather (R55-T5-05).
        let git_after_prime = self.control.count_probe(ControlledProbe::Repository);
        self.set_elapsed_and_wait_publish(ElapsedMillis::new(inside_ttl), "the TTL-reuse gather")?;
        let git_after_reuse = self.control.count_probe(ControlledProbe::Repository);
        let reused_without_git = git_after_reuse == git_after_prime;

        // Successful removal of fixture A's chamber. The archive dialog names the worktree's own
        // basename, which is what tells us the Bury landed on the right Card. D7's whole-cache
        // clear is witnessed through the entry that must still be resolved after the attempt.
        // Each attempt is windowed between its report and the next publication, where the action
        // path's own git calls (which finish before the report) cannot masquerade as a cache
        // re-probe (F48-A2-02).
        let success = {
            // Both Cards drawn before the first key: `select_nth_card` sends `j` and only then
            // waits, so a key that arrived while the list was still empty would be lost.
            self.harness.wait_for_text(
                sidebar,
                "both repository Cards to be drawn before any key is sent",
                |text| text.contains(&basename_a) && text.contains(&basename_b),
            )?;
            self.select_nth_card(sidebar, 0)?;
            self.harness.send(sidebar, "b")?;
            let dialog = format!("Delete the worktree \"{basename_a}\"? Yes / No");
            self.harness
                .wait_for_text(sidebar, "the archive offer for fixture A", |text| {
                    text.contains(&dialog)
                })?;
            self.harness.send(sidebar, "y")?;
            let cleared_before_report = self.observe_removal(0, RemovalOutcome::Succeeded)?;
            self.wait_next_publish("the gather after the successful removal")?;
            // The whole-clear witness is worktree B: it is the entry that MUST still be resolved
            // after the attempt (A's own folder leaves the re-probing set the moment the Bury
            // untracks it and its removed directory stops being reported as a pane cwd), so a
            // cache that kept B's old answer would be exposed by its re-probe (F48-A2-02). Each
            // attempt is windowed from its own report to the next publication, so the successful
            // attempt's git calls can never satisfy the failure attempt's check.
            let cleared_all = self
                .control
                .reprobes_for_folder_after_attempt(0, &worktree_b)
                >= 1;
            RemovalInvalidationObservation {
                cleared_all,
                cleared_before_report,
            }
        };

        // Failed removal of fixture B: dirty its worktree so git's own removal errors after
        // what may be a partial mutation, then bury and confirm. Worktree B survives (the
        // attempted write refused), so its cached answer must still be struck whole — the next
        // gather re-probes every primed folder all the same (F48-A2-02).
        let dirt = worktree_b.join("untracked.txt");
        std::fs::write(&dirt, b"untracked").context("dirtying fixture B's worktree")?;
        let failure = {
            self.harness.select_only_card(sidebar)?;
            self.harness.send(sidebar, "b")?;
            let dialog = format!("Delete the worktree \"{basename_b}\"? Yes / No");
            self.harness
                .wait_for_text(sidebar, "the archive offer for fixture B", |text| {
                    text.contains(&dialog)
                })?;
            self.harness.send(sidebar, "y")?;
            let cleared_before_report = self.observe_removal(1, RemovalOutcome::Failed)?;
            self.wait_next_publish("the gather after the failed removal")?;
            // Worktree B survives the refused write, so it is still resolved by the next gather —
            // its re-probe in attempt 1's own report-to-publication window is the whole-clear
            // witness for the negative outcome (F48-A2-02).
            let cleared_all = self
                .control
                .reprobes_for_folder_after_attempt(1, &worktree_b)
                >= 1;
            RemovalInvalidationObservation {
                cleared_all,
                cleared_before_report,
            }
        };

        Ok(RepoCacheObservation {
            reused_without_git,
            success,
            failure,
        })
    }

    /// Waits for a worktree-removal attempt's invalidation-then-report pair, in that order.
    ///
    /// The production observer mints one attempt id shared by both observations, so this is where
    /// the clear-before-report ordering is witnessed.
    ///
    /// # Errors
    ///
    /// Either observation never arrived, or they arrived for different attempts.
    fn observe_removal(&mut self, attempt: u64, outcome: RemovalOutcome) -> Result<bool> {
        let invalidated = self.control.wait_for_observation(|observation| {
            matches!(
                observation,
                ControlObservation::RepoCacheInvalidated { attempt: found } if *found == attempt
            )
        })?;
        if !matches!(invalidated, ControlObservation::RepoCacheInvalidated { .. }) {
            bail!("waiting for an invalidation returned {invalidated:?}");
        }
        let reported = self.control.wait_for_observation(|observation| {
            matches!(
                observation,
                ControlObservation::RemovalReported {
                    attempt: found,
                    outcome: found_outcome,
                } if *found == attempt && *found_outcome == outcome
            )
        })?;
        if !matches!(reported, ControlObservation::RemovalReported { .. }) {
            bail!("waiting for a removal report returned {reported:?}");
        }
        Ok(true)
    }

    /// Runs the sidebar with tracing set, then an unset-variable control, and observes both.
    ///
    /// # Errors
    ///
    /// Returns a sandbox or trace-file observation error.
    #[expect(
        clippy::too_many_lines,
        reason = "Four separately driven trace sidebars, each with its own assertion half; splitting this would obscure the sequencing it exists to pin."
    )]
    pub fn trace_lines(&mut self) -> Result<TraceObservation> {
        let base = self.control.root.path().to_path_buf();
        let targets = base.join("trace-targets");
        std::fs::create_dir_all(&targets).context("creating the trace target directory")?;
        let append_target = targets.join("trace-append.log");
        std::fs::write(&append_target, b"existing-first-line\n")
            .context("seeding the trace file with a pre-existing line")?;
        let dir_target = targets.join("trace-directory.log");
        std::fs::create_dir_all(&dir_target).context("creating the directory trace target")?;
        let failure_target = targets.join("trace-failure.log");

        // Sidebar 1: ordinary append over a pre-existing file, with a stale drop driven by a
        // Bury. The observation log is shared by every sidebar in this harness, so this
        // sidebar's own publications are the delta between the counts captured before it starts
        // and after it drains — the window `stale_snapshot_omitted` is measured against.
        let published_before_trace = self.control.count_snapshots_published();
        let sidebar = self.start_trace_sidebar(TraceLaunch::File {
            target: append_target.clone(),
        })?;
        self.harness
            .wait_for_text(sidebar, "the traced sidebar's first frame", |text| {
                text.contains("q quit")
            })?;
        // Track one plain-folder Session so there is something to Bury (a main-checkout Bury is a
        // clean SaveTracking generation advance with no archive dialog).
        self.harness
            .write_transcript("trace-session", "trace prompt")?;
        self.harness.track(&["trace-session"])?;
        self.wait_next_publish("the traced sidebar's first accepted snapshot")?;
        // Drawn, not merely published: the Bury below sends `j` before it waits, so a key that
        // reached an empty list would be lost rather than retried.
        self.harness.wait_for_text(
            sidebar,
            "the traced sidebar's only Card to be drawn before any key is sent",
            |text| text.contains("trace prompt"),
        )?;
        // Selected before the gate is armed, so the hold — bounded by `wezterm`'s own 2 s call
        // timeout — carries only the Bury it witnesses, never the selection walk's round trips.
        self.harness.select_only_card(sidebar)?;
        self.control.block_next(ControlledProbe::WeztermList)?;
        let blocked = self
            .control
            .wait_until_blocked(ControlledProbe::WeztermList)?;
        self.harness.send(sidebar, "b")?;
        // The Bury's own report is what a held gather lets the frame show; the emptied list is the
        // replacement's to draw (`ADR-0024`: a drop leaves the previous `Derived` on screen), so
        // it is waited for after release.
        self.harness.wait_for_text(
            sidebar,
            "the Bury's own report while the gather is held",
            bury_reported,
        )?;
        self.control.release(blocked)?;
        // The dropped envelope is named, not merely counted: its own `gather_started_at` is the
        // join key the trace writes for every accepted snapshot, so the record this stale envelope
        // must NOT have earned is identifiable in the file rather than inferred from an aggregate
        // (R55-T5-06).
        let dropped_started_at = match self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::SnapshotDropped { .. })
        })? {
            ControlObservation::SnapshotDropped { started_at, .. } => started_at,
            other => bail!("waiting for the trace episode's stale drop returned {other:?}"),
        };
        self.wait_next_publish("the replacement after the stale trace snapshot")?;
        self.harness.wait_for_text(
            sidebar,
            "the replacement's frame with the buried Card gone",
            |text| text.contains(Phrase::EmptySidebar.display(self.harness.words())),
        )?;
        // A no-op key: its effect is nothing, but its endpoint is the first redraw attempted.
        self.harness.send(sidebar, "\u{1b}")?;
        self.harness
            .wait_for_pane("the sidebar pane to keep standing", |pane| {
                pane.pane_id == sidebar
            })?;
        self.harness.send(sidebar, "q")?;
        self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::TraceDrained)
        })?;
        // The publications this sidebar earned, read **before** the trace file, so a publication
        // landing between the two reads can only ever add a trace line this check does not require
        // — never demand a line the file was read too early to hold (R55-T5-06).
        let accepted_stamps: Vec<i64> = self
            .control
            .published_snapshots()
            .into_iter()
            .skip(usize::try_from(published_before_trace).unwrap_or(usize::MAX))
            .map(|publication| publication.started_at)
            .collect();
        if accepted_stamps.contains(&dropped_started_at) {
            bail!(
                "the dropped envelope's stamp {dropped_started_at} is also an accepted \
                 publication's, so the trace's silence about it cannot be read; accepted stamps \
                 were {accepted_stamps:?}"
            );
        }
        // Every line after the seeded one — malformed included — is returned verbatim, so the
        // acceptance test's own per-line JSON parse is checking the writer's real bytes, never a
        // fixture-filtered subset (F48-A2-03). The seed line is the one deliberate exception: an
        // ordinary pre-existing file's first line is not a trace record, and it is witnessed
        // separately through `existing_lines_preserved`.
        let read = read_complete_lines(&append_target)?;
        let existing_lines_preserved =
            read.first().map(String::as_str) == Some("existing-first-line");
        let lines: Vec<String> = read
            .into_iter()
            .filter(|line| line != "existing-first-line")
            .collect();
        // Snapshot and key records are told apart structurally: only a snapshot record carries
        // `gather_started_at`, only a key record carries `frame` (D9's register). The stamp is
        // kept with the drop count, because it is the join key back to the exact envelope
        // production accepted or refused (R55-T5-06).
        let mut snapshot_drops: Vec<u64> = Vec::new();
        let mut traced_stamps: Vec<i64> = Vec::new();
        let mut records_lost = 0_u64;
        let mut key_frames: Vec<String> = Vec::new();
        for line in &lines {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            records_lost = records_lost.max(
                value
                    .get("dropped_records")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
            );
            if let Some(dropped) = value
                .get("dropped_as_stale")
                .and_then(serde_json::Value::as_u64)
            {
                snapshot_drops.push(dropped);
                if let Some(stamp) = value
                    .get("gather_started_at")
                    .and_then(serde_json::Value::as_i64)
                {
                    traced_stamps.push(stamp);
                }
            } else if let Some(frame) = value.get("frame").and_then(serde_json::Value::as_str) {
                key_frames.push(frame.to_owned());
            }
        }
        // stale_snapshot_counted: the stale drop was folded into a later accepted snapshot
        // record (some record's dropped_as_stale rose above zero).
        let stale_snapshot_counted = snapshot_drops.iter().any(|dropped| *dropped > 0);
        // stale_snapshot_omitted, correlated to the driven episode rather than counted over it
        // (R55-T5-06). Two halves, and both are about named envelopes:
        //
        // * the envelope production actually refused wrote **no** line — its own stamp is absent
        //   from the trace, so an implementation that emits a record for a stale snapshot is
        //   caught by the record it wrote, not by an aggregate it might still satisfy;
        // * every envelope production **accepted** in this sidebar's own run wrote one — each
        //   accepted publication's stamp appears exactly once, so an implementation that pays for
        //   its extra stale line by omitting an accepted one is caught by the record it did not
        //   write.
        //
        // The bounded writer's own omissions are read from the trace itself (`dropped_records`):
        // a queue that overflowed would make the second half unfair, so it is reported rather
        // than assumed away. It has never been non-zero here — the queue holds 256 records and
        // this episode produces single digits.
        let dropped_envelope_traced = traced_stamps.contains(&dropped_started_at);
        let missing_accepted: Vec<i64> = accepted_stamps
            .iter()
            .copied()
            .filter(|stamp| !traced_stamps.contains(stamp))
            .collect();
        let stale_snapshot_omitted = !dropped_envelope_traced
            && missing_accepted.is_empty()
            && records_lost == 0
            && !accepted_stamps.is_empty();
        if !stale_snapshot_omitted {
            eprintln!(
                "J16 stale-omission witness failed: dropped envelope stamp {dropped_started_at} \
                 traced={dropped_envelope_traced}; accepted stamps with no trace record \
                 {missing_accepted:?}; accepted={accepted_stamps:?}; traced={traced_stamps:?}; \
                 writer-dropped records={records_lost}"
            );
        }
        // The driven no-op key (`esc`) is the last key handled before `q` quits: its own record
        // is the last non-quit key record, and reaching the first successful redraw attempt
        // makes it a `drawn` record.
        let last_handled_key = key_frames
            .iter()
            .rposition(|frame| frame != "quit")
            .map(|index| key_frames[index].as_str());
        let no_op_key_reached_first_redraw = last_handled_key == Some("drawn");

        // Sidebar 2: a directory target — one startup validation/open failure notice. The
        // rendered occurrence count is a genuine count of the wording in the frame, and the
        // rendered diagnostic line itself (badge prefix included) is kept for byte-for-byte
        // comparison against the first-write failure's, so a boolean `contains` on the fixture's
        // own literal can no longer report any number of rendered notices as exactly one
        // (R55-T5-02).
        let dir_sidebar = self.start_trace_sidebar(TraceLaunch::File { target: dir_target })?;
        let dir_text = self.harness.wait_for_text(
            dir_sidebar,
            "the single trace-startup failure notice",
            |text| text.contains(TRACE_UNAVAILABLE_DIAGNOSTIC),
        )?;
        let (startup_diag_lines, startup_failure_notices) = diagnostic_occurrences(&dir_text);
        self.harness.send(dir_sidebar, "q")?;

        // Sidebar 3: an injected first-write failure through the control-gated sink. Quitting
        // drains the writer, so its completion reaches the observer as TraceDrained.
        let fw_sidebar = self.start_trace_sidebar(TraceLaunch::FirstWriteFailure {
            target: failure_target,
        })?;
        let fw_text = self.harness.wait_for_text(
            fw_sidebar,
            "the single first-write failure notice",
            |text| text.contains(TRACE_UNAVAILABLE_DIAGNOSTIC),
        )?;
        let (write_diag_lines, write_failure_notices) = diagnostic_occurrences(&fw_text);
        self.harness.send(fw_sidebar, "q")?;
        self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::TraceDrained)
        })?;
        // Both failure modes render the same actual diagnostic line — the arc's one shared
        // wording — not merely the same literal somewhere in each frame. The two sidebars run
        // the same glyph tier, so byte-identical lines are the comparison, never a substring.
        let failures_shared_wording = startup_failure_notices == 1
            && write_failure_notices == 1
            && startup_diag_lines.first() == write_diag_lines.first()
            && !startup_diag_lines.is_empty();

        // Sidebar 4: environment unset — no writer is constructed, so nothing may appear in the
        // trace-target area between opening the unset launcher and its process being gone. The
        // directory listing itself is the before/after witness, never the existence of a path
        // the unset process was never even given (F48-A2-03).
        let before_unset = trace_target_entries(&targets);
        let unset_sidebar = self.start_trace_sidebar(TraceLaunch::Unset)?;
        self.harness
            .wait_for_text(unset_sidebar, "the unset sidebar's first frame", |text| {
                text.contains("q quit")
            })?;
        self.wait_next_publish("the unset sidebar's first accepted snapshot")?;
        self.harness.send(unset_sidebar, "q")?;
        self.wait_sidebar_quits(unset_sidebar)?;
        let after_unset = trace_target_entries(&targets);
        let file_created_without_environment = before_unset != after_unset;

        Ok(TraceObservation {
            lines,
            file_created_without_environment,
            existing_lines_preserved,
            delivery: TraceDeliveryObservation {
                stale_snapshot_omitted,
                stale_snapshot_counted,
                no_op_key_reached_first_redraw,
            },
            failures: TraceFailureObservation {
                startup_failure_notices,
                write_failure_notices,
                failures_shared_wording,
            },
        })
    }

    /// Counts the production tty-less listing across worlds without adding a world precondition.
    ///
    /// # Errors
    ///
    /// Returns a sandbox shim or observation error.
    pub fn discovery_cadence(
        &mut self,
        inside_interval: ElapsedMillis,
        at_interval: ElapsedMillis,
    ) -> Result<DiscoveryObservation> {
        // Every world is sampled by a fresh sidebar process, so each process's successful-sample
        // cadence starts empty and its first gather probes unconditionally (D5), with the second
        // gather at the same injected elapsed reusing the listing (no world-fact precondition).
        let mut per_world = Vec::new();
        let mut ttyless_baseline = 0_u64;
        for world in DiscoveryWorld::ALL {
            self.select_world(world)?;
            // A fresh sidebar's first gather reads elapsed 0 and probes unconditionally;
            // a second gather inside the successful-sample interval (at `inside`, which the
            // caller keeps below 5000) reuses the listing — no world fact can change that.
            self.set_elapsed(ElapsedMillis::new(0))?;
            let sidebar = self.start_sidebar_in(world)?;
            // Correlated, never "whichever publication is next": the count below is the whole
            // measurement, and a publication whose request was composed *before* the injected
            // write would be counted against the wrong reading (R55-T5-05).
            self.wait_publish_for_elapsed(ElapsedMillis::new(0), "world start")?;
            self.set_elapsed_and_wait_publish(inside_interval, "world reuse")?;
            let now = self.control.count_probe(ControlledProbe::TtylessProcesses);
            per_world.push(now.saturating_sub(ttyless_baseline));
            ttyless_baseline = now;
            self.harness.send(sidebar, "q")?;
            // Wait for the quitted sidebar to leave the pane before the next world's reset, so
            // the dying process cannot race the tracking/catalog reset with a last save.
            self.wait_sidebar_quits(sidebar)?;
        }
        if per_world.len() != 5 {
            bail!("DiscoveryWorld::ALL must name exactly five worlds");
        }
        let no_panes_calls = per_world[0];
        let panes_present_calls = per_world[1];
        let paned_sessions_calls = per_world[2];
        let paneless_raised_calls = per_world[3];
        let unreadable_pane_list_calls = per_world[4];

        // A fresh sidebar over a normal (panes-present) world: a due failed fresh listing surfaces
        // through the existing process-degradation notice and is retried on every gather (D5),
        // while per-tty liveness still runs on every gather (D6).
        self.select_world(DiscoveryWorld::PanesPresent)?;
        self.set_elapsed(ElapsedMillis::new(0))?;
        let sidebar = self.start_sidebar()?;
        self.wait_publish_for_elapsed(ElapsedMillis::new(0), "the failure sidebar's first gather")?;
        let per_tty_before = self.control.count_probe(ControlledProbe::PerTtyProcesses);
        // The degradation notice is not a standing one: it is derived from the latest gather's
        // reading, so the next successful gather clears it — and gathers run back to back, so on
        // a loaded host it could come and go between two screen reads (the J16 flake measured
        // 2026-09-14, a 60s wait for a notice that had already been cleared). The following
        // gather is therefore parked while the screen is read. Both arms are on the tty-less
        // listing, and the shim checks the fail marker before the gate: the failing call exits
        // without blocking, and the next due call — the retry, since a failure is never cached
        // (D5) — parks with the failed reading still current.
        self.control.issue(ControlCommand::FailNext {
            probe: ControlledProbe::TtylessProcesses,
        })?;
        self.control.block_next(ControlledProbe::TtylessProcesses)?;
        // The one-shot fail marker is consumed by the first *due* listing, which is the first
        // request composed from `at` — so that request, and no other, is what is waited for here
        // before the notice is read (R55-T5-05).
        self.set_elapsed_and_wait_publish(at_interval, "the due listing that was made to fail")?;
        let retry = self
            .control
            .wait_until_blocked(ControlledProbe::TtylessProcesses)?;
        let failure_text = self.harness.wait_for_text(
            sidebar,
            "the process-degradation notice after a failed due listing",
            |text| {
                text.contains("process table unreadable") || text.contains("processes unreadable")
            },
        )?;
        let failed_attempt_was_visible = failure_text.contains("process table unreadable")
            || failure_text.contains("processes unreadable");
        // The failed listing retries on the next gather until one succeeds (D5), and per-tty
        // liveness runs on every gather (D6), the reused/failed-discovery ones included. This is
        // the parked retry's own publication.
        self.control.release(retry)?;
        self.wait_next_publish("the retried failure gather")?;
        let per_tty_after = self.control.count_probe(ControlledProbe::PerTtyProcesses);
        let per_tty_ran_every_gather = per_tty_after > per_tty_before;
        let ttys = self.distinct_ttys().unwrap_or(1);
        // De-duplication is a property of **one** gather, so its window must be *exactly* one
        // gather — and it is cut from the observation log's order, never from counts read at two
        // wall-clock moments. Gathers run back to back, so a count read after a publication
        // already includes the start of the *next* gather's per-tty calls; that was the J16 flake
        // measured 2026-10-03 (4 calls per gather, 6 counted). The 2026-09-08 fix parked the
        // window's start at a blocked list but still read its end from the clock.
        let dedup =
            self.wait_next_publish_observed("one gather, whose per-tty calls are the window")?;
        let per_tty_calls_in_gather = self.control.per_tty_calls_of(dedup.request)?;
        let bound = u64::try_from(ttys).unwrap_or(u64::MAX);
        let shared_tty_was_deduplicated = per_tty_calls_in_gather <= bound;
        // The failure sidebar leaves before the interval sidebar arrives. Two sidebars share one
        // injected elapsed file, so a request correlated by its reading could otherwise belong to
        // either process, and the interval measurement below is a count over one process
        // (R55-T5-05). Its own numbers are already read, and the tty bound above was taken while
        // its pane still stood.
        self.harness.send(sidebar, "q")?;
        self.wait_sidebar_quits(sidebar)?;

        // One further fresh sidebar: a sample at elapsed 0, a reuse inside the interval, then a
        // sample after crossing it — exactly two listings over one process.
        self.set_elapsed(ElapsedMillis::new(0))?;
        let sidebar2 = self.start_sidebar()?;
        self.wait_publish_for_elapsed(
            ElapsedMillis::new(0),
            "the interval sidebar's first gather",
        )?;
        self.set_elapsed_and_wait_publish(inside_interval, "the interval sidebar's reuse gather")?;
        let before_crossing = self.control.count_probe(ControlledProbe::TtylessProcesses);
        self.set_elapsed_and_wait_publish(at_interval, "the interval-crossing gather")?;
        let after_crossing = self.control.count_probe(ControlledProbe::TtylessProcesses);
        // One listing before the boundary (the fresh sample at 0) plus one after it (the next
        // fresh sample at `at`) over the same process.
        let after_interval_calls = after_crossing.saturating_sub(before_crossing) + 1;
        self.harness.send(sidebar2, "q")?;

        Ok(DiscoveryObservation {
            no_panes_calls,
            panes_present_calls,
            paned_sessions_calls,
            paneless_raised_calls,
            unreadable_pane_list_calls,
            after_interval_calls,
            failed_attempt_was_visible,
            per_tty_ran_every_gather,
            shared_tty_was_deduplicated,
        })
    }

    /// Blocks Finder git enrichment and observes input, cache reuse, publication ordering, and
    /// rejection of a result released after the Finder was closed and reopened.
    ///
    /// # Publication is witnessed as a rank change, not as free text hiding rows (R55-T5-01)
    ///
    /// Two Catalog-only rows carry the query word in their **folders** and in nothing else —
    /// neither title contains it, and the rank table has no folder row — so both survive the
    /// filter with an equal score of zero while the released facts are still unpublished, and the
    /// tie orders them A-before-B under every one of `sort_key`'s tiebreaks at once (A is the
    /// newer transcript, A's folded title sorts first, and A's folder sorts first in the
    /// Catalog's own read order). Row B's folder is a real repository **root named `repo`**, so
    /// the moment its enrichment fact becomes published it collects `WEIGHT_REPO` and leads.
    ///
    /// The witness is therefore the rendered order on both sides of one query-mutating key:
    /// `[A, B]` before it, `[B, A]` after it. Publishing on the tick that recorded the facts
    /// fails the first half; never publishing at all fails the second.
    ///
    /// That the facts *arrived* is a separate, publication-independent reading: row A's folder
    /// does not exist, so its probe answers `exists: false` and its own second line draws
    /// `Phrase::FinderGoneFolder` — read from `Enrichment::all`, which the query-mutation seam does
    /// not gate. Without it the pre-mutation order would prove nothing, since facts that never
    /// landed and facts that landed unpublished render identically.
    ///
    /// # The two openings answer differently (R55-T5-01)
    ///
    /// Row C's folder exists when the first opening's probe is held and is **deleted before that
    /// probe is released**, so the two openings' answers are genuinely distinguishable:
    /// `exists: true` from the old opening, `exists: false` from the new one. The reopened row
    /// draws `Phrase::FinderGoneFolder` only if the old opening's late facts were discarded — an
    /// accepted leak would both seed `exists: true` and mark the folder known, so the new opening
    /// would never probe it and the marker could never appear. `old_opening_facts_ignored`
    /// therefore fails, as a reported observation rather than as a timeout, exactly when the old
    /// opening's late facts are accepted.
    ///
    /// # Errors
    ///
    /// Returns a sandbox control or observation error.
    #[expect(
        clippy::too_many_lines,
        reason = "Two full Finder-opening careers, each with its own world, block, key, release and published-outcome read; splitting would obscure the sequencing."
    )]
    pub fn blocked_finder_enrichment(&mut self) -> Result<FinderObservation> {
        // Row A's folder is deliberately never created; row B's is a real repository root whose
        // own name is `repo`. Both paths carry the query word, so the filter keeps both rows on
        // both sides of the mutating key and only the rank is free to move. The `agone-`/`zbox/`
        // spellings make A sort first in the Catalog's own path order as well.
        let base = self.harness.work_dir().join("j16-finder");
        std::fs::create_dir_all(&base)
            .with_context(|| format!("creating the Finder scenario's root {}", base.display()))?;
        let gone = base.join("agone-repo");
        let boxed = base.join("zbox");
        let fixture = crate::git_fixture::GitFixture::build(&boxed)
            .with_context(|| format!("building the Finder repository under {}", boxed.display()))?;
        let repo = fixture.repo.clone();
        // B's transcript first, so A is also the newer row: every tiebreak `sort_key` can reach
        // agrees on A while the scores are tied, and only a published fact can overturn it.
        self.harness
            .write_transcript_in("finder-b", ROW_B_TITLE, &repo)?;
        self.harness
            .write_transcript_in("finder-a", ROW_A_TITLE, &gone)?;
        let sidebar = self.start_narrow_sidebar()?;
        // The startup gather primes D7's cache for row B's folder while no scope is declared, so
        // from then on the *gather's* own resolution of that folder costs no `git` at all and
        // every later crossing naming it is the Finder's own ancestor walk — typed, never guessed
        // from ordering (R55-T5-04).
        self.wait_for_repository_probe(&repo)?;
        self.wait_next_publish("the gather that primed row B's folder")?;
        self.control.set_finder_scope(&repo)?;

        // ---- The publication seam: one rank change, witnessed on both sides ----
        // The query word is absent from the frame before it is typed, so its appearance is the
        // key's own effect and not something the Finder already drew.
        let before_open = self.harness.text(sidebar)?;
        let query_absent_before = !before_open.contains(FINDER_QUERY);
        self.control.block_next(ControlledProbe::FinderRepository)?;
        self.harness.send(sidebar, "f")?;
        self.harness
            .wait_for_text(sidebar, "the Finder to open", |text| {
                text.contains("esc cancel")
            })?;
        let blocked = self
            .control
            .wait_until_blocked(ControlledProbe::FinderRepository)?;
        self.harness.send(sidebar, FINDER_QUERY)?;
        let key_frame = self.harness.wait_for_text(
            sidebar,
            "the query to reach the Finder while enrichment's git is held",
            |text| text.contains(FINDER_QUERY),
        )?;
        let key_visible_before_release = query_absent_before && key_frame.contains(FINDER_QUERY);
        self.control.release(blocked)?;

        // The facts arrived: row A's own second line draws the gone-folder marker, which is read
        // from the one view publication does not gate.
        let recorded = self.wait_for_row_marker(sidebar, ROW_A_TITLE)?;
        // …and they are still unpublished: the scores are tied at zero, so the rendered order is
        // the tie's, A before B. Had recording published, B's `repo` hit would already lead.
        let pre_mutation = self.finder_rows(sidebar)?;
        // One query-mutating key: `rep` becomes `repo`. Both rows still match through their own
        // folders, and row B's now-published repository name is the only thing that moved.
        self.harness.send(sidebar, FINDER_QUERY_TAIL)?;
        let post_frame = self.harness.wait_for_text(
            sidebar,
            "the query-mutating key to reach the Finder",
            |text| text.contains(FINDER_QUERY_MUTATED),
        )?;
        let post_mutation = self.finder_rows(sidebar)?;
        let published_only_on_query_mutation = recorded
            && post_frame.contains(FINDER_QUERY_MUTATED)
            && pre_mutation == vec!["one".to_owned(), "two".to_owned()]
            && post_mutation == vec!["two".to_owned(), "one".to_owned()];
        if !published_only_on_query_mutation {
            eprintln!(
                "J16 Finder publication witness failed: recorded={recorded} \
                 pre_mutation={pre_mutation:?} post_mutation={post_mutation:?}"
            );
        }

        // The same opening re-probes a folder only once: repeat gathers with the Finder still
        // open cost no further Finder `git`, because the per-opening cache served row B's folder.
        // Non-vacuous — the class fired at least once, which is what the `>= 1` is for.
        let probes_before = self.control.count_probe(ControlledProbe::FinderRepository);
        self.wait_next_publish("a repeat gather with the Finder still open")?;
        self.wait_next_publish("a second repeat gather with the Finder still open")?;
        let probes_after = self.control.count_probe(ControlledProbe::FinderRepository);
        let cache_reused = probes_before >= 1 && probes_after == probes_before;
        self.harness.send(sidebar, "\u{1b}")?;
        self.harness
            .wait_for_text(sidebar, "the Finder to close", |text| {
                !text.contains("esc cancel")
            })?;

        // ---- Two openings, two distinguishable answers ----
        // Row C's folder exists now and is deleted while the first opening's probe is held. Its
        // name carries the query word too, so it is a visible row whatever query the reopened
        // Finder happens to carry.
        let leak = base.join("repoleak");
        std::fs::create_dir_all(&leak)
            .with_context(|| format!("creating row C's folder {}", leak.display()))?;
        self.harness
            .write_transcript_in("finder-c", ROW_C_TITLE, &leak)?;
        // A new Session folder changes the gather's folder set, which clears D7's cache whole, so
        // wait until the gather has resolved (and therefore re-cached) the new folder *before*
        // the scope moves onto it — otherwise an ordinary gather crossing could be the one that
        // hits the Finder's armed gate.
        self.wait_for_repository_probe(&leak)?;
        self.wait_next_publish("the gather that primed row C's folder")?;
        self.control.set_finder_scope(&leak)?;
        self.control.block_next(ControlledProbe::FinderRepository)?;
        self.harness.send(sidebar, "f")?;
        self.harness
            .wait_for_text(sidebar, "the Finder to open (opening one)", |text| {
                text.contains("esc cancel")
            })?;
        let blocked_late = self
            .control
            .wait_until_blocked(ControlledProbe::FinderRepository)?;
        // The world changes while the old opening's probe is still held in flight, so the two
        // openings can no longer answer the same thing about this folder.
        std::fs::remove_dir_all(&leak)
            .with_context(|| format!("removing row C's folder {}", leak.display()))?;
        // Close and reopen while the old probe is still held: the reopen wipes the per-opening
        // cache and mints a new opening identity, so the old opening's facts — released right
        // after — install with the *new* opening standing and must be discarded.
        self.harness.send(sidebar, "\u{1b}")?;
        self.harness.wait_for_text(
            sidebar,
            "the Finder to close between the two openings",
            |text| !text.contains("esc cancel"),
        )?;
        self.harness.send(sidebar, "f")?;
        self.harness
            .wait_for_text(sidebar, "the Finder to reopen (opening two)", |text| {
                text.contains("esc cancel")
            })?;
        self.control.release(blocked_late)?;
        self.wait_next_publish("the old opening's released envelope")?;
        self.wait_next_publish("the reopened opening's own enrichment")?;
        // The new opening's own answer, drawn on row C's own second line. It can only be there if
        // the old opening's `exists: true` was discarded: a leak marks the folder known, so no
        // second probe would ever run and no marker could ever appear.
        let old_opening_facts_ignored = self.wait_for_row_marker(sidebar, ROW_C_TITLE)?;
        self.harness.send(sidebar, "q")?;

        Ok(FinderObservation {
            key_visible_before_release,
            published_only_on_query_mutation,
            opening: FinderOpeningObservation {
                cache_reused,
                old_opening_facts_ignored,
            },
        })
    }

    /// Waits for one ordinary `repository`-class git crossing naming exactly `folder` — the
    /// gather's own resolution of it, made while no Finder scope stands over that folder.
    ///
    /// This is what makes "the D7 cache holds this folder" a **state** the scenario waits on
    /// rather than a number of ticks it guesses at, so a later armed Finder gate can only ever be
    /// reached by the Finder's own ancestor walk.
    ///
    /// # Errors
    ///
    /// The crossing never happened inside the bounded observation wait.
    fn wait_for_repository_probe(&mut self, folder: &Path) -> Result<()> {
        let wanted = folder.to_string_lossy().into_owned();
        self.control
            .wait_for_observation(|observation| {
                matches!(
                    observation,
                    ControlObservation::ProbeCalled {
                        probe: ControlledProbe::Repository,
                        folder: Some(found),
                        ..
                    } if *found == wanted
                )
            })
            .with_context(|| format!("no gather-side repository probe of {wanted}"))?;
        Ok(())
    }

    /// Completes a failed mutating batch during a blocked gather after injecting multiple ticks.
    ///
    /// Scenario 6 (`A25.6`, R46) drives two stale episodes, each on its own fresh sidebar so its
    /// world has exactly one Card and the lifecycle is unambiguous: the canonical one — a failed
    /// `RemoveWorktree` through its separate dispatch, with a hook event folded exactly once,
    /// stale truth never rendered, and exactly one replacement gather — and a second one through
    /// the ordinary command funnel (a `SaveTracking` whose save genuinely fails I/O), whose drop
    /// proves a failed ordinary batch also advances the generation (D3 advances on success or
    /// failure).
    ///
    /// # Errors
    ///
    /// Returns a sandbox control or observation error.
    pub fn failed_action_during_gather(&mut self) -> Result<StaleObservation> {
        let base = self.harness.work_dir();

        // ---- Canonical episode: a failed RemoveWorktree (dirty worktree) with a hook event in
        // flight while the gather is held; several tick wakes coalesce into the held request.
        // The dirty worktree makes git's own removal error after what may be a partial mutation,
        // while the Bury that emptied the chamber still persists and the removal reports failure
        // (R46). ----
        //
        // The Bury lands, and its post-action world is accepted, **before** the gate is
        // armed; only the confirmed removal happens inside the hold. A mutating action leaves the
        // previously accepted view on screen until a snapshot is accepted (`ADR-0024`,
        // `tick-worker.feature`), so a post-action frame can only exist inside a hold that some
        // earlier acceptance already put there — and a wait for one inside the hold is answered
        // only by production's own `wezterm` call timeout (2 s) ending the hold unheld, after
        // which the hook lands with nothing in flight and the episode witnesses another
        // timeline. Held this way, the drop is the failed removal's alone, and the frame between
        // the drop and the replacement is the accepted post-action view A8 holds it to.
        let root = base.join("j16-stale-repo");
        let fixture = crate::git_fixture::GitFixture::build(&root)
            .with_context(|| format!("building git fixture under {}", root.display()))?;
        let worktree = fixture.worktree.clone();
        let worktree_basename = basename(&worktree)?;
        // Transcript-seeded, no live stub: this scenario owns the event log so it can prove
        // exactly-once folding of one injected event.
        self.harness
            .write_transcript_in("stale-wt", "stale worktree prompt", &worktree)?;
        self.harness.track(&["stale-wt"])?;
        let dirt = worktree.join("untracked.txt");
        std::fs::write(&dirt, b"untracked").context("dirtying the stale-episode worktree")?;
        let sidebar = self.start_sidebar()?;
        self.wait_next_publish("the stale sidebar's first accepted snapshot")?;
        // The canonical world has one Card (the worktree Session in its Crypt), so the Bury and
        // the archive offer it raises are unambiguous — and it is drawn before the first key is
        // sent, because `select_only_card` sends its keys and only then waits.
        self.harness.wait_for_text(
            sidebar,
            "the canonical episode's only Card to be drawn before any key is sent",
            |text| text.contains("stale worktree prompt"),
        )?;
        self.harness.select_only_card(sidebar)?;
        self.harness.send(sidebar, "b")?;
        let dialog = format!("Delete the worktree \"{worktree_basename}\"? Yes / No");
        self.harness
            .wait_for_text(sidebar, "the archive offer for the stale episode", |text| {
                text.contains(&dialog)
            })?;
        // The post-action world, accepted while the offer stands: the Bury that emptied the
        // chamber persists regardless of the removal's outcome, so a snapshot accepted after it
        // installs no Card — the view the stale envelope must not roll back to (A8). The offer's
        // overlay covers the list, so the acceptance is read off the observer's own record of what
        // it installed, and the offer is then confirmed still standing.
        self.control.wait_for_observation(|observation| {
            matches!(
                observation,
                ControlObservation::SnapshotPublished { installed, .. } if installed.cards == 0
            )
        })?;
        self.harness.wait_for_text(
            sidebar,
            "the archive offer still standing over the accepted post-action world",
            |text| text.contains(&dialog),
        )?;
        // Measured here, after the Bury's own generation advance and whatever drop it caused, so
        // the episode counts only what happens across the hold.
        let dropped_before = self.control.count_snapshots_dropped();
        let events_before = self.control.folded_event_lines().len();
        // Stamp the injected elapsed value past both cadence bounds BEFORE the gate is armed, so
        // every request posted while the gather is held — and the stale-drop replacement itself —
        // reads the cadences as due (D3/R54: a dropped envelope's own samples seed nothing, so the
        // replacement must re-probe them from scratch). Setting it after the action races the
        // drop-then-replace cycle the fixture is there to witness (F48-A2-06).
        self.set_elapsed(ElapsedMillis::new(100_000))?;
        self.control.block_next(ControlledProbe::WeztermList)?;
        let blocked = self
            .control
            .wait_until_blocked(ControlledProbe::WeztermList)?;
        // No wall-clock moment stands in for a tick wake here: the blocked gather is the A10/A9
        // window, and the wake this episode injects is observable. The hook event appended
        // mid-flight is watched by the sidebar's file watcher (Wake::Events), a real, injectable
        // wake whose delivery is witnessed later by its exactly-once fold; every wake delivered
        // while the gather is held — natural ticks included — coalesces into exactly one
        // replacement request, which the episode's request arithmetic measures from the observer
        // (D4, A10).
        //
        // Inside the hold: only the confirmed removal. Its own completion is the state waited
        // on — the removal report, which `act` records after the batch's generation advance — so
        // nothing here waits for a frame only an accepted snapshot could draw.
        self.harness.send(sidebar, "y")?;
        {
            let observed = self.observe_removal(0, RemovalOutcome::Failed)?;
            if !observed {
                bail!("the failed removal's invalidation-before-report ordering did not hold");
            }
        }
        // A hook event landing mid-flight must reach the fold exactly once (A9). Its append is
        // also the injected wake: the sidebar's file watcher raises Wake::Events, a real
        // observable wake delivered while the gather is held and coalesced with the natural
        // ticks into the single replacement request (D4, A10). Only then is the held gather
        // released, so the failed batch's generation advance — the drop's cause — happens first.
        self.harness.hook("stale-wt", "PreToolUse", None)?;
        self.control.release(blocked)?;
        let canonical = self.observe_stale_episode(sidebar, dropped_before, events_before)?;
        // The archive path Buried the only Card, so the running sidebar must stay in the empty
        // post-action world all the way to the replacement: the stale pre-action truth — a
        // Raised "stale worktree prompt" Card — must never be the frame after release (A8).
        // `observe_stale_episode` already caught the transient frame between the drop and the
        // replacement; this state-wait pins the eventual frame too.
        let final_frame = self.harness.wait_for_text(
            sidebar,
            "the post-action sidebar (the project with no Card)",
            stale_post_action,
        )?;
        let final_stale = stale_card_row(&final_frame);
        let stale_truth_rendered = final_stale || canonical.transient_frame_stale;
        // The replacement's own screen reads were counted by request; they are not one of the
        // acceptance assertions, but only the replacement may earn them (F48-A2-06).
        let _ = canonical.screen_calls;
        self.harness.send(sidebar, "q")?;
        // The canonical sidebar leaves before the ordinary one arrives. Two sidebars publish into
        // one shared observation log, so the "first accepted snapshot" waited for below could
        // otherwise be the departing process's last one — and the key sent after it would then
        // reach a sidebar that has no rows yet, which is a keystroke lost rather than a wait
        // retried.
        self.wait_sidebar_quits(sidebar)?;

        let ordinary = self.drive_ordinary_funnel(&base)?;

        Ok(StaleObservation {
            stale_truth_rendered,
            replacement_gathers: canonical.replacement_gathers(),
            event_fold_count: u64::try_from(canonical.event_folds.len()).unwrap_or(u64::MAX),
            replacement_cache: ReplacementCacheObservation {
                discovery_reprobed: canonical.discovery_calls > 0,
                repositories_reprobed: canonical.repo_calls > 0,
            },
            stale_screen_rendered: canonical.stale_screen_rendered,
            generation: GenerationObservation {
                ordinary_failed_batch_advanced_generation: ordinary,
                failed_worktree_remove_advanced_generation: canonical.dropped(),
            },
        })
    }

    /// Drives the ordinary funnel: a genuinely **failed** `SaveTracking` batch during a blocked
    /// gather, and whether that failure advanced the action generation.
    ///
    /// The tracking store's own directory is made read-only after it opened, so the next save
    /// genuinely fails I/O (the project's own `archive_undo_tests` idiom) and the generation
    /// advances on failure, dropping the in-flight gather. The gone-folder Session's Bury is a
    /// clean `SaveTracking` — no archive dialog, because a gone folder is no chamber.
    ///
    /// # Errors
    ///
    /// A sandbox, permission, control or observation error.
    fn drive_ordinary_funnel(&mut self, base: &Path) -> Result<bool> {
        let gone = base.join("j16-gone-folder");
        self.harness
            .write_transcript_in("stale-dead", "stale dead prompt", &gone)?;
        self.harness.track(&["stale-dead"])?;
        let ordinary_sidebar = self.start_sidebar()?;
        self.wait_next_publish("the ordinary sidebar's first accepted snapshot")?;
        // A publication is not a frame. `select_only_card` sends its keys and then waits, so the
        // row it is meant to select must already be drawn: a key that arrives before the first
        // Card is rendered is consumed by an empty list and is not retried by anything.
        self.harness.wait_for_text(
            ordinary_sidebar,
            "the ordinary funnel's only Card to be drawn before any key is sent",
            |text| text.contains("stale dead prompt"),
        )?;
        // Selected before the window opens, so the hold — bounded by `wezterm`'s own 2 s call
        // timeout — carries only the failing batch, never the selection walk's round trips.
        self.harness.select_only_card(ordinary_sidebar)?;
        let data_dir = self.harness.data_dir();
        let previous = std::fs::metadata(&data_dir).map_or(0o755, |meta| meta.permissions().mode());
        std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o555)).context(
            "making the tracking store's own directory read-only for the ordinary-funnel failure",
        )?;
        let ordinary = self.drive_stale_window(ordinary_sidebar, |harness| {
            harness.harness.send(ordinary_sidebar, "b")?;
            // The failed SaveTracking batch is complete only when its own report is on screen;
            // releasing the blocked gather before that would let it complete with the generation
            // unchanged and the drop never happen (F48-A2-06). The report — the failure flash,
            // `Bury: <the store's own words>` — is what a held gather lets the frame show: the
            // Card list keeps the previously accepted view until the replacement is accepted
            // (`ADR-0024`), so the emptied list is waited for after release.
            harness.harness.wait_for_text(
                ordinary_sidebar,
                "the failed SaveTracking batch's own report while the gather is held",
                |text| {
                    FAILED_BURY_REPORTS
                        .iter()
                        .any(|report| text.contains(report))
                },
            )?;
            Ok(())
        })?;
        self.harness.wait_for_text(
            ordinary_sidebar,
            "the replacement's frame with the Card the failed save still buried in memory gone",
            |text| text.contains(Phrase::EmptySidebar.display(self.harness.words())),
        )?;
        let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(previous));
        self.harness.send(ordinary_sidebar, "q")?;
        Ok(ordinary)
    }

    /// Holds one gather, performs `action` mid-flight (the closure waits for the failed batch's
    /// own completion state), and releases after tallying the drop.
    ///
    /// Answers whether the in-flight gather was dropped as stale — the witness that the action
    /// advanced the action generation (D3 advances on success or failure). No wall-clock moment
    /// is used: the action closure returns only once the batch's observable effect is on screen,
    /// and the drop then follows deterministically.
    ///
    /// # Errors
    ///
    /// A control, observation, or driver error.
    fn drive_stale_window(
        &mut self,
        sidebar: u64,
        action: impl FnOnce(&SnappyTickHarness) -> Result<()>,
    ) -> Result<bool> {
        let dropped_before = self.control.count_snapshots_dropped();
        let _ = sidebar;
        // The same ordering rule as the canonical episode: the elapsed file is stamped past both
        // cadence bounds before the gate is armed, so the held request and the stale-drop
        // replacement both read a due cadence (F48-A2-06).
        self.set_elapsed(ElapsedMillis::new(100_000))?;
        self.control.block_next(ControlledProbe::WeztermList)?;
        let blocked = self
            .control
            .wait_until_blocked(ControlledProbe::WeztermList)?;
        action(self)?;
        self.control.release(blocked)?;
        self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::SnapshotDropped { .. })
        })?;
        self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::SnapshotPublished { .. })
        })?;
        Ok(self.control.count_snapshots_dropped() > dropped_before)
    }

    /// Measures one canonical stale episode's drop, replacement, and cache effects.
    ///
    /// # Errors
    ///
    /// A control or observation error.
    #[expect(
        clippy::too_many_lines,
        reason = "One windowed measurement over four independently sourced probe classes; splitting it would obscure the drop/publication arithmetic it pins."
    )]
    fn observe_stale_episode(
        &mut self,
        sidebar: u64,
        dropped_before: u64,
        events_before: usize,
    ) -> Result<StaleEpisode> {
        let dropped = self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::SnapshotDropped { .. })
        })?;
        let dropped_request = match dropped {
            ControlObservation::SnapshotDropped { request, .. } => request,
            other => bail!("waiting for a stale drop returned {other:?}"),
        };
        // Between the drop and the replacement publication, the previously derived post-action
        // frame must hold exactly as it was (A8): if the stale envelope had been installed, its
        // pre-action Card would be the frame here. The wait accepts either outcome and the
        // verdict below reads which one arrived.
        let transient = self.harness.wait_for_text(
            sidebar,
            "the frame after the drop to be either post-action or (wrongly) stale",
            |text| stale_post_action(text) || stale_card_row(text),
        )?;
        let transient_frame_stale = stale_card_row(&transient);
        let published = self.control.wait_for_observation(|observation| {
            matches!(observation, ControlObservation::SnapshotPublished { .. })
        })?;
        let next_published_request = match published {
            ControlObservation::SnapshotPublished { request, .. } => request,
            other => bail!("waiting for the replacement publication returned {other:?}"),
        };
        let dropped_in_episode = self
            .control
            .count_snapshots_dropped()
            .saturating_sub(dropped_before);
        // Discovery/repository/screen effects are counted by request: only the probes that fall
        // between the drop and the replacement publication belong to the replacement, so the
        // stale envelope's own probes and the action path's git calls never earn a cache result
        // (F48-A2-06).
        let log = self.control.observation_log();
        let drop_at = log
            .iter()
            .position(|observation| {
                matches!(
                    observation,
                    ControlObservation::SnapshotDropped {
                        request: found,
                        ..
                    } if *found == dropped_request
                )
            })
            .unwrap_or(0);
        let publish_at = log
            .iter()
            .position(|observation| {
                matches!(
                    observation,
                    ControlObservation::SnapshotPublished {
                        request: found,
                        ..
                    } if *found == next_published_request
                )
            })
            .unwrap_or(usize::MAX);
        let window = &log[drop_at + 1..publish_at];
        let count_in_window = |probe: ControlledProbe| {
            window
                .iter()
                .filter(|observation| {
                    matches!(
                        observation,
                        ControlObservation::ProbeCalled {
                            probe: found,
                            ..
                        } if *found == probe
                    )
                })
                .count()
                .try_into()
                .unwrap_or(u64::MAX)
        };
        let discovery_calls = count_in_window(ControlledProbe::TtylessProcesses);
        let repo_calls = count_in_window(ControlledProbe::Repository);
        let screen_calls = count_in_window(ControlledProbe::Screen);
        // A screen fact from the stale envelope can only reach authoritative state through a
        // publication of that envelope itself; any publication carrying the dropped request's
        // identity would be the leak (D2, D3).
        let stale_screen_rendered = self
            .control
            .published_snapshots()
            .iter()
            .any(|publication| publication.request == dropped_request);
        // A9's exactly-once fold is a state, never a time: the Events wake can deliver to a
        // later request than the one this episode observed, so the fold may land after the
        // replacement publication. Polling the full log (no shared-offset consumption) until at
        // least one fold since the baseline appears is the honest wait — a fold that never
        // arrives simply times out, and a second fold keeps the count at two (F48-A2-06).
        let deadline = Instant::now() + OBSERVATION_WAIT;
        let mut event_folds = self
            .control
            .folded_event_lines()
            .into_iter()
            .skip(events_before)
            .collect::<Vec<_>>();
        while event_folds.is_empty() {
            if Instant::now() >= deadline {
                bail!(
                    "the injected hook event never reached the fold after the stale drop; \
                     folded lines so far: {:?}",
                    self.control.folded_event_lines()
                );
            }
            std::thread::sleep(Duration::from_millis(50));
            event_folds = self
                .control
                .folded_event_lines()
                .into_iter()
                .skip(events_before)
                .collect::<Vec<_>>();
        }
        Ok(StaleEpisode {
            dropped_in_episode,
            dropped_request,
            next_published_request,
            discovery_calls,
            repo_calls,
            screen_calls,
            stale_screen_rendered,
            transient_frame_stale,
            event_folds,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::write_line;

    /// A sink recording every write call it is handed, each accepted whole.
    #[derive(Default)]
    struct WriteCalls(Vec<Vec<u8>>);

    impl Write for WriteCalls {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.to_vec());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// The fixture's own observation lines share one log with the shims and the sidebar's
    /// observer: a line handed over as two writes can have another appender's line land between
    /// its text and its newline, which corrupts both (measured in J16's stale episode: a
    /// `command_applied` landed inside an `event_folded`, and the fold was never seen).
    #[test]
    fn a_line_and_its_newline_are_one_write() -> std::io::Result<()> {
        let mut calls = WriteCalls::default();
        write_line(
            &mut calls,
            r#"{"observation":"command_applied","sequence":2}"#,
        )?;
        assert_eq!(
            calls.0,
            vec![b"{\"observation\":\"command_applied\",\"sequence\":2}\n".to_vec()]
        );
        Ok(())
    }

    /// The `wezterm` shim's classifier, run through `sh` on the argvs agentlemancer really builds:
    /// `zoom-pane` is its own counted class (`zoom`), never folded into the
    /// pass-through, and the existing classes are unchanged beside it.
    #[test]
    fn the_wezterm_shim_counts_zoom_pane_as_its_own_class() -> std::io::Result<()> {
        let script = format!(
            "class_probe=unknown\n{}printf %s \"$class_probe\"",
            super::classify_wezterm()
        );
        for (argv, class) in [
            (
                &[
                    "cli",
                    "--no-auto-start",
                    "zoom-pane",
                    "--pane-id",
                    "4",
                    "--zoom",
                ][..],
                "zoom",
            ),
            (
                &[
                    "cli",
                    "--no-auto-start",
                    "zoom-pane",
                    "--pane-id",
                    "4",
                    "--unzoom",
                ][..],
                "zoom",
            ),
            (
                &["cli", "--no-auto-start", "list", "--format", "json"][..],
                "wezterm_list",
            ),
            (
                &["cli", "--no-auto-start", "get-text", "--pane-id", "4"][..],
                "screen",
            ),
            (
                &["cli", "--no-auto-start", "activate-pane", "--pane-id", "4"][..],
                "unknown",
            ),
        ] {
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&script)
                .arg("shim")
                .args(argv)
                .env_clear()
                .output()?;
            assert_eq!(String::from_utf8_lossy(&output.stdout), class, "{argv:?}");
        }
        Ok(())
    }

    /// The `wezterm` shim's classifier on the two `get-text` argvs agentlemancer really builds
    /// (R8): the preview's `--start-line 0` read is class `preview`, and the engine's plain
    /// read stays `screen`, so the engine's screen counts and `block_next(Screen)` never see a
    /// preview read.
    #[test]
    fn the_wezterm_shim_counts_a_start_line_read_as_preview_and_a_plain_get_text_as_screen()
    -> std::io::Result<()> {
        let script = format!(
            "class_probe=unknown\n{}printf %s \"$class_probe\"",
            super::classify_wezterm()
        );
        for (argv, class) in [
            (
                &[
                    "cli",
                    "--no-auto-start",
                    "get-text",
                    "--pane-id",
                    "4",
                    "--start-line",
                    "0",
                ][..],
                "preview",
            ),
            (
                &["cli", "--no-auto-start", "get-text", "--pane-id", "4"][..],
                "screen",
            ),
        ] {
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg(&script)
                .arg("shim")
                .args(argv)
                .env_clear()
                .output()?;
            assert_eq!(String::from_utf8_lossy(&output.stdout), class, "{argv:?}");
        }
        assert_eq!(
            super::probe_name(super::ControlledProbe::Preview),
            "preview",
            "the shim's class name is the observation's wire name"
        );
        Ok(())
    }

    /// Set only in the child process [`the_production_preview_read_is_a_preview_crossing_and_the_engine_read_stays_screen`]
    /// starts: the fixture directory the child runs the adapter's reads in.
    const ADAPTER_CHILD_VAR: &str = "AGENTLEMANCER_E2E_PREVIEW_ADAPTER_CHILD";

    /// Slice 4 r1 F-3: the **production** adapter's two reads, through the real port methods and
    /// the shim's real classifier. `WeztermCli` runs a stand-in that classifies its argv exactly as
    /// the journeys' shim does and records it: `Mux::read_preview` must be one `preview` crossing
    /// of the requested pane and `Mux::read_screen` one `screen` crossing, so a preview read can
    /// never be counted, gated or failed as the engine's — whatever argv helper the adapter calls.
    ///
    /// Slice 4 r2 F-2: `WeztermCli` hands its children this process's environment, so the reads
    /// run in a child of this test binary started with an **exact** environment — `PATH`, and
    /// `HOME`, every `XDG_*`, `PI_CODING_AGENT_DIR` and `AGENTLEMANCER_DATA_DIR` inside the test's own
    /// `TempDir`, no `GH_*`/`GITHUB_*` credential — and the stand-in records what it received. The
    /// parallel runner's own environment is never changed.
    #[test]
    fn the_production_preview_read_is_a_preview_crossing_and_the_engine_read_stays_screen()
    -> std::io::Result<()> {
        if let Some(dir) = std::env::var_os(ADAPTER_CHILD_VAR) {
            return adapter_reads_in(std::path::Path::new(&dir));
        }
        let dir = tempfile::TempDir::new()?;
        let root = |name: &str| -> std::io::Result<std::path::PathBuf> {
            let path = dir.path().join(name);
            std::fs::create_dir_all(&path)?;
            Ok(path)
        };
        let home = root("home")?;
        let status = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "snappy_tick::tests::the_production_preview_read_is_a_preview_crossing_and_the_engine_read_stays_screen",
                "--test-threads=1",
                "--quiet",
            ])
            .env_clear()
            .env(ADAPTER_CHILD_VAR, dir.path())
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", root("config")?)
            .env("XDG_DATA_HOME", root("data")?)
            .env("XDG_STATE_HOME", root("state")?)
            .env("XDG_CACHE_HOME", root("cache")?)
            .env("XDG_RUNTIME_DIR", root("runtime")?)
            .env("PI_CODING_AGENT_DIR", root("pi")?)
            .env("AGENTLEMANCER_DATA_DIR", root("agentlemancer")?)
            .stdout(std::process::Stdio::null())
            .status()?;
        assert!(status.success(), "the adapter's reads ran: {status}");

        let crossings = std::fs::read_to_string(dir.path().join("crossings.log"))?;
        assert_eq!(
            crossings.lines().collect::<Vec<_>>(),
            [
                "preview|cli --no-auto-start get-text --pane-id 17 --start-line 0",
                "screen|cli --no-auto-start get-text --pane-id 17",
            ],
            "one crossing each, of the requested pane, in its own class"
        );
        let seen = std::fs::read_to_string(dir.path().join("environment.log"))?;
        let expected = format!("HOME={}|GH_TOKEN=unset|GITHUB_TOKEN=unset", home.display());
        assert_eq!(
            seen.lines().collect::<Vec<_>>(),
            [expected.as_str(), expected.as_str()],
            "both adapter children ran inside the test's own roots, with no credential"
        );
        Ok(())
    }

    /// The child half of the test above: writes the recording stand-in into `dir` and runs the
    /// production adapter's two reads against it.
    fn adapter_reads_in(dir: &std::path::Path) -> std::io::Result<()> {
        use agentlemancer_core::domain::{PaneId, TickId, VerifiedPane};
        use agentlemancer_core::ports::Mux;

        let stand_in = dir.join("wezterm");
        let body = format!(
            "#!/bin/sh\nclass_probe=unknown\n{}printf '%s|%s\\n' \"$class_probe\" \"$*\" >> {}\nprintf 'HOME=%s|GH_TOKEN=%s|GITHUB_TOKEN=%s\\n' \"$HOME\" \"${{GH_TOKEN-unset}}\" \"${{GITHUB_TOKEN-unset}}\" >> {}\nprintf 'quiet row\\n'\n",
            super::classify_wezterm(),
            super::sh_single_quote(&dir.join("crossings.log").to_string_lossy()),
            super::sh_single_quote(&dir.join("environment.log").to_string_lossy()),
        );
        // `agentlemancer_testkit`'s one writer: this process never holds the stand-in open for
        // writing, so a sibling test's fork cannot fail our exec with `ETXTBSY`.
        agentlemancer_testkit::write_executable(&stand_in, &body)?;
        let mux = agentlemancer_system::wezterm::WeztermCli::at(stand_in);
        let pane = VerifiedPane::for_test(PaneId::new(17), TickId::new(1));

        assert_eq!(mux.read_preview(&pane).ok().as_deref(), Some("quiet row\n"));
        assert_eq!(mux.read_screen(&pane).ok().as_deref(), Some("quiet row\n"));
        Ok(())
    }
}
