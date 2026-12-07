//! The hook event-file format — a one-way door (ADR-0002): versioned and add-only from
//! day one, reviewed like a public trait. Appended by the fire-and-forget hook reporter,
//! read (backfill + incremental) by the sidebar. Unparseable lines are skipped honestly
//! with position, never dropped silently, never fabricated.

//!
//! # The on-disk contract
//!
//! An *event root* (a directory agentlemancer owns, injected by the caller; `agentlemancer-store` owns
//! where it sits in the data dir) holds one file per program+Session, each named
//! `<program>-<session>.jsonl` (see [`EventLog::event_file`]). Every line is one UTF-8 JSON
//! object terminated by `\n`, appended and never rewritten:
//!
//! ```text
//! {"v":1,"program":"claude-code","session":"abc-123","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":1700000000000}
//! ```
//!
//! The keys are exactly `v`, `program`, `session`, `kind`, `cwd`, `pane`, `at`, and the
//! optional `note`, `tool`, `aborted`, `level`, and `pid` — see [`HookEventV1`] for each one's
//! meaning and type.
//! **ONE-WAY DOOR** (Reversibility): hooks
//! installed into a user's `~/.claude/settings.json` by *any* agentlemancer version keep firing
//! forever, so these lines arrive in every future agentlemancer's event root. Keys and event kinds
//! may be *added*; none may be renamed, retyped, or removed. Adding a key keeps `v` at `1`
//! (readers ignore keys they do not know); `v` is bumped only for a change that an old reader
//! must *not* attempt to interpret — and an old reader then records that line as a
//! [`SkippedLine`] rather than guessing.
//!
//! # What this crate does not decide
//!
//! Nothing here interprets an event: `program` and `kind` stay open strings, carried verbatim
//! to `agentlemancer-core`'s fold, which parses them (`HarnessKind::from_wire`) and records
//! honest absence for what it does not recognize. Reading is best-effort by policy
//! (Hyrum's Law): a bad line is data about degradation, never an error for the whole read and
//! never an invented event.
//!
//! # Failure model
//!
//! I/O conditions are typed errors ([`EventLogError`], all retriable). Bad *content* is never
//! an error: it lands in [`EventLogRead::skipped`] with file, line number, expectation, and
//! finding (No Silent Failures, Errors Are Written for Agents). The only terminal error is an
//! event that cannot be represented on the wire at all
//! ([`EventLogError::Unrepresentable`]) — refused rather than written lossily.
//!
//! # Privacy (unix)
//!
//! A line names a Session's folder and what it did, so a root this crate creates is `0700` (and
//! so is any missing parent: the reporter can be first to create the whole data dir), and an
//! event file it creates is `0600`. On Linux and macOS an append never follows a symlink planted
//! in a file's place. An existing folder's or file's mode is the user's and is left as found.
//!
//! # Rotation, and why an event's position survives it (ADR-0006)
//!
//! `PostToolUse` fires per tool call, so a live file grows without bound. [`EventLog::rotate`]
//! — called by the sidebar, **never** by the reporter — *renames* a live file over
//! [`EVENT_FILE_MAX_BYTES`] to `<stem>.jsonl.<n>`, keeping at most
//! [`MAX_ARCHIVED_GENERATIONS`] archives per Session and removing the oldest beyond that.
//!
//! Rename rather than copy-and-truncate, because a rename is atomic and keeps the inode: a hook
//! appending at that instant lands in exactly one of the two files and **no line is ever lost**.
//! The archive's extension is `<n>` rather than `jsonl`, so it is invisible to the extension
//! rule *every* agentlemancer already applies — a downgraded agentlemancer reads only the live file, loses
//! history, and can never mis-order an archived line against a live one.
//!
//! Ordering across the two is [`DeliveredEvent::generation`]: an archive's generation is its own
//! index, the live file's is one greater than the highest index present (or `0`). Rotation only
//! ever *adds* a higher index and pruning only ever removes lower ones, so an event's
//! `(generation, line)` is **identical before and after** the rotation that archived it — which
//! is exactly what keeps the fold's duplicate absorption exact across a rotation.
//!
//! # The order of a spawn run (ADR-0039 and its bugfix-2 addendum)
//!
//! omp's extension and opencode's plugins each spawn one detached reporter per event, and the
//! reporters race on their appends, so a file's line order is not always the Integration's own
//! order. Each reporter that proved it started promptly stamps its own process id
//! ([`HookEventV1::pid`]); the kernel allocates pids at fork, before the race, system-wide in
//! fork order. A read therefore groups consecutive lines of one Harness — omp's or opencode's,
//! never the two together — that carry `pid` into a **spawn run** under three guards (see
//! [`SpawnRunPlace`]) and hands each line its place in that run beside its physical line. The
//! place is computed from the lines before it only, and the [`Cursor`] carries the run's tail, so
//! an incremental read and [`EventLog::read_all`] give every line the same place. A rotation
//! starts a new run.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{HarnessKind, PaneId, SessionId, Timestamp};

/// The extension of every event file in the root: `jsonl`, one JSON object per line.
///
/// Part of the one-way door, and public because reads are defined in terms of it: a read
/// consumes *every* file in the root with this extension, whatever its stem, so a future
/// change to the naming scheme still reads files written by older agentlemancers, and tests can
/// place fixture files under any stem they like.
pub const EVENT_FILE_EXTENSION: &str = "jsonl";

/// How large a live event file may grow before [`EventLog::rotate`] archives it, in bytes.
///
/// One mebibyte. A hook line is ~150 bytes, so this is roughly 7 000 events — several days of
/// ordinary use for one Session, and a few hours of a `PostToolUse`-heavy one (ADR-0006). Not a
/// tuning knob discovered by measurement; a bound chosen so a single Session cannot fill a disk
/// while staying far above any volume a user would notice losing history at.
pub const EVENT_FILE_MAX_BYTES: u64 = 1024 * 1024;

/// How many archived generations of one Session's event file survive a rotation.
///
/// Two, so bounded growth per Session is `EVENT_FILE_MAX_BYTES × 3` including the live file.
/// **At least one archive is always kept**, and pruning removes only the *lowest* indices: the
/// highest index is what makes the live file's generation monotonic, and dropping it would let a
/// later rotation reuse a generation number that older events already carry.
pub const MAX_ARCHIVED_GENERATIONS: usize = 2;

/// One hook event, exactly as version 1 of the wire format carries it.
///
/// ONE-WAY DOOR (Reversibility, ADR-0002): versioned, add-only — fields and kinds may be
/// added, never renamed/retyped/removed; reviewed like a public trait. Old installed hooks
/// will emit v1 lines into every future agentlemancer's data dir.
///
/// The wire mapping, pinned field by field (JSON key = field name in every case):
///
/// | key | JSON | field |
/// |---|---|---|
/// | `v` | integer, `1` | [`Self::v`] |
/// | `program` | string | [`Self::program`] |
/// | `session` | string | [`Self::session`] |
/// | `kind` | string | [`Self::kind`] |
/// | `cwd` | string | [`Self::cwd`] |
/// | `pane` | integer or `null` | [`Self::pane`] |
/// | `at` | integer | [`Self::at`] |
/// | `note` | string, or the key absent | [`Self::note`] |
/// | `tool` | string, or the key absent | [`Self::tool`] |
/// | `aborted` | boolean, or the key absent | [`Self::aborted`] |
/// | `level` | string, or the key absent | [`Self::level`] |
/// | `pid` | integer, or the key absent (a `null` reads as absent) | [`Self::pid`] |
///
/// Reading is deliberately lenient in exactly four ways, and strict everywhere else: keys the
/// reader does not know are ignored (that is how a field gets added), a missing `pane` key
/// reads as `None` (same as `null`), and a missing `note`, `tool`, `aborted`, `level`, or `pid`
/// key reads as `None` too — and `pid`, like `pane`, reads an explicit `null` as `None`. Any
/// other missing key, any wrong type, and any `v` other than [`Self::VERSION`] makes the line a
/// [`SkippedLine`] — never a partially filled event.
///
/// **Ordering** (amended by ADR-0039 and its bugfix-2 addendum): within one Session's event file,
/// line order — the order [`EventLog::append`] wrote lines in — is the authoritative event
/// ordering for that Session, **corrected within a spawn run by the reporter's pid**
/// ([`Self::pid`], [`SpawnRunPlace`]): consecutive lines of one Harness — omp's, or opencode's,
/// never the two together and never Claude Code's — that each carry `pid`. Every line outside
/// such a run, and every line an older reporter wrote, keeps exactly its line
/// order. [`Self::at`] is an informational wall-clock stamp only: a skewed or adjusted clock can
/// make it repeat or invert relative to line order, and no reader may resort events by it — a
/// read uses it only to *refuse* to extend a spawn run, never to sort. This cannot be revisited
/// once hooks are installed (ONE-WAY DOOR): it is pinned here for every future reader.
///
/// This type is owned data with no borrows and no serde derives of its own: the serialization
/// lives in this crate's private DTO, so the field layout here can be refactored without
/// touching the door (the same split `agentlemancer-store` uses for `state.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookEventV1 {
    /// The wire format version of the line this event came from — always [`Self::VERSION`]
    /// for a value that this crate produced or accepted.
    ///
    /// Kept as data rather than implied so that a round-trip is exact and the version is
    /// visible to anyone inspecting an event. [`EventLog::append`] writes this field
    /// verbatim; callers building an event set it to [`Self::VERSION`].
    pub v: u32,
    /// Which Harness's hook fired, as `HarnessKind::wire_name` spells it
    /// (`claude-code`, `opencode`).
    ///
    /// `program` is the wire spelling; the concept is the **Harness** (CONTEXT.md). It stays
    /// `program` here on purpose: this field is the hook event format, a one-way door
    /// (`ADR-0014`'s identifier sweep names it explicitly) — hooks installed by an older
    /// agentlemancer keep emitting this exact key.
    ///
    /// An open string on disk *by design*: a line naming a harness this agentlemancer does not know
    /// (written by a newer one, or by a hook that outlived a rename) is still a valid line and
    /// is carried through verbatim, for the core to parse and record as an honest absence.
    /// Parsing it here would turn "a harness I do not know" into "a corrupt file".
    pub program: String,
    /// The Session the event belongs to, as its program minted it — opaque, verbatim.
    pub session: SessionId,
    /// The hook that fired: `SessionStart`, `UserPromptSubmit`, `Stop`, `SessionEnd`,
    /// `Notification`, … spelled exactly as the Harness names it.
    ///
    /// An open string, and add-only like the rest of the format: a kind this agentlemancer does not
    /// know is a *valid* event that the fold ignores, never a skipped line — otherwise adding
    /// a kind would break every older reader, which is exactly what the door forbids.
    pub kind: String,
    /// The Session's working directory as the hook reported it — the folder its Crypt is
    /// derived from. Must be valid UTF-8 to be representable on the wire; see
    /// [`EventLogError::Unrepresentable`].
    pub cwd: PathBuf,
    /// The `WezTerm` pane the hook fired in, from `$WEZTERM_PANE` when the variable was present.
    ///
    /// `None` is honest absence — the agent was not started under `WezTerm`, or the variable was
    /// unset or unparseable — never a placeholder pane. An *observed* id: it says the pane
    /// existed when the hook fired, which is why acting on a pane needs `VerifiedPane` instead.
    pub pane: Option<PaneId>,
    /// When the hook fired, in wall-clock milliseconds since the Unix epoch, as stamped by the
    /// reporter — sampled when the reporter starts, before it reads its payload (ADR-0039).
    /// Unvalidated: a skewed clock yields a stamp in the future or before the epoch, and that is
    /// recorded as read rather than clamped into something plausible.
    ///
    /// Informational only — never authoritative for ordering. A Session's event file's line
    /// order, corrected within a spawn run (omp's or opencode's) by [`Self::pid`], is what an
    /// event's position
    /// means; `at` may invert relative to it, and no reader may resort by it. A read uses it
    /// only to refuse to extend a spawn run past [`SpawnRunPlace`]'s span.
    pub at: Timestamp,
    /// The one detail a [`Self::kind`] alone cannot carry: what *sort* of event of that kind
    /// this was, when the Harness said so. `None` is honest absence — the hook carried
    /// no such detail, the reporter that wrote the line predates this field, or the kind has
    /// none to carry.
    ///
    /// Today exactly one kind fills it. Claude Code fires `Notification` for two semantically
    /// different things — a permission prompt (the agent needs a human) and the idle nag it
    /// sends after roughly a minute of user inactivity (the agent needs nothing) — and
    /// distinguishes them only *inside* the payload, by its `notification_type` field
    /// (`permission_prompt`, `idle_prompt`, …) with a human `message` beside it. Without this
    /// field every `Notification` read as an attention claim, so an idle Session showed
    /// `Waiting` for the whole attention window. The reporter therefore writes the structured
    /// type when the payload has one and the message otherwise; `agentlemancer-core`'s fold is the
    /// single place the value is interpreted, and it *only* departs from the old behaviour when
    /// it positively recognizes the idle nag.
    ///
    /// **Backward compatible at `v` = 1, which is why the version does not move**: the key is
    /// absent on every line written before it existed and on every event that carries no
    /// detail, and a reader that has never heard of it ignores it like any other unknown key
    /// (the add-only leniency this format is built on). A line is *never* refused for lacking
    /// it. Add-only applies here as everywhere: `note` stays a string forever — retyping it to
    /// an object would make every older reader skip the whole line.
    ///
    /// Capped at [`Self::MAX_NOTE_CHARS`] characters by [`EventLog::append`], which truncates
    /// rather than refuses: the value is a hint about one event, never an identity, and losing
    /// the tail of a long message must not cost the event itself. A longer note therefore does
    /// not round-trip byte for byte — the file, as always, is the truth.
    pub note: Option<String>,
    /// The **name** of the tool a `PreToolUse` or `PostToolUse` hook fired for, exactly as the
    /// Harness spelled it (`AskUserQuestion`, `Bash`, …). `None` for every other kind,
    /// every other program, and every line written before this field existed.
    ///
    /// Added by ADR-0006 together with the two tool hooks. `PreToolUse` is installed *with* an
    /// `AskUserQuestion` matcher, so in an unmodified installation this field confirms what the
    /// matcher already narrowed — but the fold classifies on it **positively** anyway
    /// (`agentlemancer_core::events_fold::HookEventKind::transition_with_detail`), so a hand-edited
    /// config that drops the matcher degrades to liveness-only noise instead of fabricating
    /// `Waiting` for every tool call.
    ///
    /// The tool's **name and nothing else**: the reporter never forwards `tool_input` or
    /// `tool_response`, which carry file contents, commands, and prompt text into a file that is
    /// append-only and long-lived (`agentlemancer::reporter`, "What is deliberately *not* read").
    ///
    /// **Backward compatible at `v` = 1, for the same reason [`Self::note`] is**: absent on every
    /// older line, ignored by every reader that has never heard of it, and never a reason to
    /// refuse a line. Add-only — it stays a string forever. Capped at [`Self::MAX_TOOL_CHARS`]
    /// characters by [`EventLog::append`], which truncates rather than refuses.
    pub tool: Option<String>,
    /// A proved abort (`ADR-0006` addendum, Q9/Q12): `Some(true)` only when the reporter read a
    /// literal JSON `true` — opencode's `MessageAbortedError`, or omp's stamped `agent_end`.
    ///
    /// **Backward compatible at `v` = 1**: absent on every older line (reads `None`), written
    /// only when present, so a line carrying neither new key is byte-identical to every line
    /// ever written. A wrong-typed value skips the line exactly as a wrong-typed `note` does.
    pub aborted: Option<bool>,
    /// The opencode TUI plugin's attach-time level (`busy`/`waiting`/`idle`), verbatim (Q12).
    ///
    /// Backward compatible at `v` = 1 like [`Self::aborted`]. Capped at
    /// [`Self::MAX_LEVEL_CHARS`] characters by [`EventLog::append`], which truncates rather than
    /// refuses — [`Self::MAX_TOOL_CHARS`]' reason.
    pub level: Option<String>,
    /// The reporting process's own id, stamped only when the reporter proved it started
    /// promptly (ADR-0039): on Linux its `at` was sampled within 1 s after the kernel's start
    /// stamp of the process, by the boot clock. `None` is honest absence — another OS, an
    /// unreadable `/proc`, a slow start, or a reporter that predates the field.
    ///
    /// The kernel allocates the pid at fork, before the reporters race on their appends, and
    /// system-wide in fork order, so two pids order two spawns. A read uses it to order an omp
    /// or an opencode spawn run ([`SpawnRunPlace`]); Claude Code's `pid` is inert data, never an
    /// order.
    ///
    /// **Backward compatible at `v` = 1** like [`Self::aborted`]: absent on every older line
    /// (reads `None`), written only when present and only as an integer, ignored by every reader
    /// that has never heard of it. An explicit `null` reads as absent, the leniency `pane` has;
    /// any other non-integer value skips the line. Add-only — it stays an integer forever.
    pub pid: Option<u32>,
    /// The Claude Code tool event's `tool_use_id`, whole (no cap); `None` = absent. Arc 21 slice 2
    /// (ADR-0049's exact-wire addendum): read for timing only — a hook's `duration_ms` matches the
    /// transcript's `tool_use` through it. Backward compatible at `v` = 1 like [`Self::pid`]: absent
    /// on every older line, written only when present, `null` reads as absent, any other non-string
    /// value skips the line.
    pub tool_use_id: Option<String>,
    /// `duration_ms` of a received `PostToolUse`/`PostToolUseFailure`: the tool's execution only
    /// (Claude Code excludes permission and `PreToolUse` time). Integer form, `0..=u64::MAX`: every
    /// token measured on Claude Code 2.1.312 is a non-negative JSON integer, so a float, an
    /// exponent, a negative, a string or a number past `u64` skips the line. `None` = absent;
    /// `Some(0)` is a recorded zero. Backward compatible like [`Self::tool_use_id`].
    pub duration_ms: Option<u64>,
    /// The subagent's `agent_id` when the event fired inside one; `None` = absent. Backward
    /// compatible like [`Self::tool_use_id`].
    pub agent_id: Option<String>,
}

impl HookEventV1 {
    /// The wire format version this type describes.
    ///
    /// Callers building an event put this in [`Self::v`]. A line carrying any other version is
    /// skipped honestly — this reader will not guess at a format it was not written for.
    pub const VERSION: u32 = 1;

    /// The most characters [`Self::level`] keeps; [`EventLog::append`] truncates beyond it.
    pub const MAX_LEVEL_CHARS: usize = 32;

    /// The most of a [`Self::note`] [`EventLog::append`] will write, in characters.
    ///
    /// Counted in `char`s so truncation can never split a UTF-8 sequence and produce a line
    /// this crate's own reader would refuse. Generous for what it carries — a wire enum value
    /// like `idle_prompt`, or one sentence of prose — and small enough that a payload gone
    /// wrong cannot grow the append-only file without bound.
    pub const MAX_NOTE_CHARS: usize = 256;

    /// The most of a [`Self::tool`] [`EventLog::append`] will write, in characters.
    ///
    /// Counted in `char`s for the same reason [`Self::MAX_NOTE_CHARS`] is — truncation may never
    /// split a UTF-8 sequence — and much smaller, because a tool name is an identifier: every
    /// name either program uses is well under this, so a value that reaches the cap is already
    /// something other than a tool name and is recorded as the prefix of whatever it was.
    pub const MAX_TOOL_CHARS: usize = 64;

    /// `note`, truncated to [`Self::MAX_NOTE_CHARS`] characters — what [`EventLog::append`]
    /// actually writes.
    fn capped_note(&self) -> Option<String> {
        capped(self.note.as_deref(), Self::MAX_NOTE_CHARS)
    }

    /// `tool`, truncated to [`Self::MAX_TOOL_CHARS`] characters — what [`EventLog::append`]
    /// actually writes.
    fn capped_tool(&self) -> Option<String> {
        capped(self.tool.as_deref(), Self::MAX_TOOL_CHARS)
    }

    /// `level`, truncated to [`Self::MAX_LEVEL_CHARS`] characters — what [`EventLog::append`]
    /// actually writes.
    fn capped_level(&self) -> Option<String> {
        capped(self.level.as_deref(), Self::MAX_LEVEL_CHARS)
    }
}

/// `text` truncated to `max_chars` `char`s — the shared body of [`HookEventV1`]'s three capped
/// fields, so they can never drift into three truncation rules.
fn capped(text: Option<&str>, max_chars: usize) -> Option<String> {
    text.map(|text| {
        if text.chars().count() <= max_chars {
            text.to_owned()
        } else {
            text.chars().take(max_chars).collect()
        }
    })
}

/// One event as delivered by a read, paired with its position within its Session's event file.
///
/// The position is a stable per-session delivery marker for callers that need one (the fold's
/// dedup, `core::events_fold`): [`Self::line`] is the physical 1-based line number the event
/// was read from — the exact same counter [`SkippedLine::line`] uses, so events and skipped
/// lines share one monotonic count per file (a skipped line still consumes a number, so the two
/// never collide). It is *not* a global sequence number and carries no meaning across files.
///
/// Re-reading a file from its start — a stale cursor, or the identity/shrinkage re-read
/// documented on [`Cursor`] — re-mints the *same* line number for the *same* line, because the
/// number is computed from physical position, never from a running counter that could drift
/// between reads. A caller relying on [`Self::line`] to de-duplicate therefore sees identical
/// positions for a re-delivered event, exactly like the rest of an at-least-once read.
///
/// **The order key** (ADR-0039) is `(generation, run.head_line, run.pid_offset, line)`
/// ([`Self::order_key`]): line order, corrected within a spawn run (omp's or opencode's) by the
/// reporter's pid.
/// [`Self::run`] depends only on the lines before this one, so it is as stable across re-reads
/// as [`Self::line`] is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredEvent {
    /// Which generation of its Session's event file the event was read from: `0` for a Session
    /// that has never rotated, an archive's own index for an archived line, and one greater than
    /// the highest archive index for the live file (ADR-0006, module docs "Rotation").
    ///
    /// Ordered **before** [`Self::line`]: line numbers restart at 1 in each generation, so the
    /// pair is the ordering and neither half is on its own. An event keeps the same pair when
    /// the rotation that archived it renames its file, which is what makes a re-delivered event
    /// absorb as the duplicate it is.
    pub generation: u64,
    /// The event's 1-based physical line number within its file.
    pub line: u64,
    /// The event's place in its spawn run (omp's or opencode's) — [`SpawnRunPlace::alone`] for
    /// every line in
    /// none, which is every line but a run's continuations.
    pub run: SpawnRunPlace,
    /// The event itself, exactly as [`EventLog::append`] wrote it or a fixture wrote it by hand.
    pub event: HookEventV1,
}

impl DeliveredEvent {
    /// `(generation, run head line, pid offset, line)`: the event's position in its Session's
    /// order, compared lexicographically — line order, corrected within a spawn run (omp's or
    /// opencode's) by the
    /// reporter's pid. Total and unique per file: the physical line breaks the last tie.
    #[must_use]
    pub const fn order_key(&self) -> (u64, u64, i64, u64) {
        (
            self.generation,
            self.run.head_line,
            self.run.pid_offset,
            self.line,
        )
    }
}

/// Where a delivered line sits in its **spawn run** — omp's or opencode's (ADR-0039 and its
/// bugfix-2 addendum).
///
/// A line *continues* the spawn run of the line immediately before it in the same file and
/// generation when all three hold, and otherwise *heads* a run of its own — so a run is always a
/// contiguous range of lines:
///
/// 1. both lines are records of **the same** Harness, and that Harness is omp or opencode
///    (`program` is `omp` for both, or `opencode` for both), each carrying [`HookEventV1::pid`]
///    — a run never mixes Harnesses, and a Claude Code line or a line whose `program` this build
///    does not know can neither head nor continue one;
/// 2. their pids differ, by at most [`SPAWN_RUN_MAX_PID_STEP`] either way (an ordinary pid
///    wrap, a jump of nearly `pid_max`, is therefore a new run);
/// 3. the run's `at` values, this line's included, span at most [`SPAWN_RUN_MAX_SPAN_MILLIS`].
///
/// Every guard can only *refuse* to reorder, never invent an order: a failed guard leaves the
/// line in line order. `at` is that refusal and never a sort key. Within a run, lines sort by
/// pid — the order their reporters were forked, which for one omp or opencode process is the
/// order it ran its
/// handlers; runs, and every line in none, sort by line order. A pid repeated inside one run
/// (possible only after the residuals ADR-0039 accepts) is ordered by its line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnRunPlace {
    /// The physical line of the run's head — this line's own for a head and for a line in no
    /// run.
    pub head_line: u64,
    /// This line's pid minus the head's, signed: `0` for a head and for a line in no run.
    pub pid_offset: i64,
}

impl SpawnRunPlace {
    /// The place of a line that heads its run or sits in none: its own line, offset `0` — the
    /// place that keeps it in line order.
    #[must_use]
    pub const fn alone(line: u64) -> Self {
        Self {
            head_line: line,
            pid_offset: 0,
        }
    }
}

/// The most two consecutive lines' pids may differ by, either way, and still share a spawn run
/// ([`SpawnRunPlace`], rule 2).
///
/// Far above the handful of forks between two of one omp or opencode process's spawns, and far
/// below an ordinary
/// wrap (Linux wraps from `pid_max` to 300), so a wrap reads as a new run, never as a reorder.
pub const SPAWN_RUN_MAX_PID_STEP: u32 = 1024;

/// The widest span of `at` values one spawn run may hold, in milliseconds ([`SpawnRunPlace`],
/// rule 3). With the reporter's own 1 s start bound, a run's forks span at most 2 s.
pub const SPAWN_RUN_MAX_SPAN_MILLIS: i64 = 1000;

/// A line that could not be read as an event, recorded rather than dropped.
///
/// Carries position, expectation, and finding so a report is actionable without ambient
/// context (Errors Are Written for Agents). One of these is the honest alternative to both
/// crashing on someone else's file and inventing an event.
///
/// A skipped line is *consumed*: the cursor moves past it, so an incremental read reports it
/// once rather than on every tick. Its [`Self::line`] shares one monotonic counter per file with
/// [`DeliveredEvent::line`] — see that type for what the shared counter means and how a re-read
/// from the start affects it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedLine {
    /// The event file the line sits in — absolute, inside the event root.
    pub path: PathBuf,
    /// Its 1-based line number within that file, counting every line including good and
    /// blank ones, so the position matches what an editor shows.
    pub line: u64,
    /// What the reader expected there, in prose an agent can act on.
    pub expected: String,
    /// The line itself, without its terminating newline, exactly as it was read. Bytes that
    /// are not valid UTF-8 are replaced by `U+FFFD` — the file stays the truth, this is the
    /// report. Never elided here; callers truncate for display.
    pub found: String,
}

/// How far a read has consumed each event file: an opaque per-run bookmark.
///
/// [`Default`] is the start — nothing consumed — so `read_since(&Cursor::default())` is
/// exactly [`EventLog::read_all`]. Deliberately not serializable and never persisted: a new
/// agentlemancer run backfills from disk (Idempotency & Replay), which is cheaper to be right about
/// than a bookmark that survived a crash.
///
/// Delivery is at-least-once: reading with a stale cursor re-delivers events already seen, and
/// `FoldedEvents` absorbs duplicates idempotently. A file that shrank (truncated, replaced, or
/// a fresh file reusing a name) is re-read from its start for the same reason — re-delivery is
/// harmless, skipping content is not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    /// Per-file progress, keyed by file name within the root: bytes already consumed plus
    /// enough of that read's file identity to notice a name reused by a different file.
    ///
    /// File *names*, not paths: a cursor belongs to the [`EventLog`] that produced it, and the
    /// root is that log's, not the cursor's.
    consumed: BTreeMap<String, FileProgress>,
}

/// What one read produced: the events, what could not be read, and where to resume.
///
/// The three are one value because they are one observation — a caller cannot take the events
/// and lose the degradation report (Best-effort surfaces record absence). An empty `skipped` is
/// a positive claim that every *complete* line in every *event* file parsed as a v1 event — it
/// does not claim more than that: an unterminated tail (a write in flight) is deferred rather
/// than reported, and a file without the [`EVENT_FILE_EXTENSION`] extension is not an event
/// file and is never inspected at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLogRead {
    /// Every event read, in a deterministic order: files in ascending file-name order, each
    /// file's lines in append order.
    ///
    /// The order is determinism, not chronology: hooks from different Sessions interleave in
    /// wall-clock time, and [`HookEventV1::at`] may be skewed. Within one Session's file,
    /// though, line order — exactly the order [`EventLog::append`] wrote lines in, corrected
    /// within a spawn run (omp's or opencode's) by the reporter's pid
    /// ([`DeliveredEvent::order_key`], ADR-0039)
    /// — *is* the authoritative event ordering for that Session, and `at` must never be used to
    /// resort it. This vector stays in physical line order; the order key travels on each entry.
    /// Across files the order is deterministic tie-breaking only; the fold is order-tolerant
    /// there precisely so no caller has to care.
    ///
    /// Each entry pairs the event with its per-file line number and spawn-run place
    /// ([`DeliveredEvent`]) — the stable per-session delivery position the fold keys its dedup
    /// on.
    pub events: Vec<DeliveredEvent>,
    /// Every line that could not be read, in the same file-then-line order.
    pub skipped: Vec<SkippedLine>,
    /// Where to resume: pass to [`EventLog::read_since`] for the next incremental read.
    pub cursor: Cursor,
}

/// A per-Session cursor: per **generation** the consumed bytes, the file's identity (device,
/// inode) and the spawn-run tail — [`EventLog::read_since`]'s per-file progress, keyed by
/// generation instead of file name, so a rotation's rename (same inode: the live file becomes
/// archive `n`) continues at its offset instead of re-reading the file — plus the identities of
/// files this cursor read that are now gone. Opaque and never persisted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionCursor {
    generations: BTreeMap<u64, GenerationProgress>,
    vanished: BTreeSet<FileIdentity>,
}

/// What a [`SessionCursor`] knows of one generation's file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct GenerationProgress {
    /// Bytes accounted for: every complete line consumed and every byte of a line dropped for
    /// its length.
    offset: u64,
    /// Complete lines consumed (every one, event or not), so a resumed read numbers lines as one
    /// read from zero does.
    lines: u64,
    /// The file's identity at that read.
    identity: Option<FileIdentity>,
    /// The spawn run the last line read belongs to.
    run_tail: Option<RunTail>,
    /// Bytes read after `offset` that do not yet end in a newline: a line in flight, or longer than
    /// one step's budget. The next step reads on from the end of these, so no step reads more than
    /// its budget and no byte is read twice.
    pending: Vec<u8>,
    /// The line being read is past [`MAX_EVENT_LINE_BYTES`]: its bytes are dropped up to its newline.
    discarding: bool,
    /// Lines dropped for their length whose newline was found this step.
    overlong: Vec<u64>,
}

impl GenerationProgress {
    fn new(identity: Option<FileIdentity>) -> Self {
        Self {
            offset: 0,
            lines: 0,
            identity,
            run_tail: None,
            pending: Vec::new(),
            discarding: false,
            overlong: Vec::new(),
        }
    }

    /// Where the next read starts.
    fn read_end(&self) -> u64 {
        self.offset + self.pending.len() as u64
    }

    /// Takes a freshly read `chunk`: kept as pending bytes, or, while a line past the cap is being
    /// dropped, discarded up to its newline (the rest after it is pending).
    fn take_in(&mut self, chunk: &[u8]) {
        if !self.discarding {
            self.pending.extend_from_slice(chunk);
            return;
        }
        match chunk.iter().position(|&byte| byte == b'\n') {
            None => self.offset += chunk.len() as u64,
            Some(newline) => {
                self.offset += newline as u64 + 1;
                self.lines += 1;
                self.run_tail = None;
                self.overlong.push(self.lines);
                self.discarding = false;
                self.pending.extend_from_slice(&chunk[newline + 1..]);
            }
        }
    }
}

/// One bounded read of one Session's event files ([`EventLog::read_session`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRead {
    /// Each with its final [`DeliveredEvent::order_key`]: a run's place is fixed by its head and
    /// the tail the cursor keeps, so a read split at any byte computes the places one read
    /// computes.
    pub events: Vec<DeliveredEvent>,
    /// `(generation, line)` of every line consumed that is not an event (unparseable, other
    /// version, not UTF-8).
    pub skipped: Vec<(u64, u64)>,
    /// Generations known lost: absent between the oldest readable and the newest present one,
    /// plus files this cursor read that are gone — the cursor's whole current count, not a
    /// delta.
    pub lost_generations: u64,
    /// Where to resume.
    pub cursor: SessionCursor,
    /// Content bytes read in this step.
    pub bytes: u64,
    /// Every present file was read to its end.
    pub complete: bool,
    /// A generation's identity changed or its size fell below the cursor. **The step stops
    /// there**: `events` and `skipped` are empty, `bytes` is zero, `complete` is `false` and
    /// `cursor` is the *cold* cursor — no generation keeps a consumed offset, only the identities
    /// of vanished files survive — so the caller's history is void and the next call replays the
    /// **whole Session** from zero.
    pub restarted: bool,
}

/// One present event file of a Session at the start of a step.
struct PresentFile {
    generation: u64,
    path: PathBuf,
    identity: Option<FileIdentity>,
    len: u64,
}

/// The longest line a session read keeps while it waits for its newline; a longer one is dropped as
/// it is read and skipped. A hook event is a few hundred bytes.
const MAX_EVENT_LINE_BYTES: usize = 1024 * 1024;

/// Append and read the hook event files under one root directory.
///
/// Concrete by design, not a port: the format is ours, so a test points [`Self::open`] at a
/// temp dir and exercises the real appends, the real partially written file, and the real
/// corruption handling — a mock would test less (ARCHITECTURE.md "Dependency strategy").
///
/// Holds no open file handle and no cached state: every call opens what it needs and closes
/// it. That is what makes a value shareable across threads (the reporter forks per hook, and
/// several hooks fire at once) and what makes "the file on disk is the truth" literally true.
#[derive(Debug, Clone)]
pub struct EventLog {
    /// The event root; every file this log touches is directly inside it.
    root: PathBuf,
    /// Whether [`Self::append`] may recreate a vanished root: `true` for [`Self::open`]'s log,
    /// `false` for [`Self::existing`]'s, which creates nothing.
    recreates_root: bool,
}

impl EventLog {
    /// Opens the event root, creating the directory (and its parents) if it does not exist.
    ///
    /// Creation belongs here because both callers need it and neither can wait: the reporter
    /// runs when agentlemancer never has (ADR-0002), and the sidebar must not depend on a hook
    /// having fired first. Idempotent — opening an existing root changes nothing on disk.
    ///
    /// # Errors
    ///
    /// [`EventLogError::Unavailable`] when the root cannot be created or is not a directory
    /// (a file in its place, a permission denial). Retriable: the condition is in the
    /// environment and may clear.
    pub fn open(root: PathBuf) -> Result<Self, EventLogError> {
        create_private_dir_all(&root).map_err(|source| EventLogError::Unavailable {
            path: root.clone(),
            source,
        })?;
        Ok(Self {
            root,
            recreates_root: true,
        })
    }

    /// A log over `root` that creates nothing (`ADR-0043`): [`Self::read_all`] and
    /// [`Self::read_since`] read it (a missing root is no events, their documented contract),
    /// and [`Self::append`] fails when `root` is not there instead of creating it. For a
    /// one-shot reader that must leave the data dir as it found it (`gentle worktree remove`).
    #[must_use]
    pub fn existing(root: PathBuf) -> Self {
        Self {
            root,
            recreates_root: false,
        }
    }

    /// The event root, as opened — the directory the shell's file watcher watches.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The file [`Self::append`] writes an event for this program and Session to.
    ///
    /// Absolute, always directly inside [`Self::root`], always ending in `.jsonl`
    /// ([`EVENT_FILE_EXTENSION`]). The name is `<program>-<session>.jsonl` with both parts
    /// sanitized: every byte that is not ASCII alphanumeric, `-`, `_`, or `.` becomes `_`, the
    /// program is capped at 32 bytes and the Session at 96. Sanitizing is a safety property,
    /// not cosmetics — `program` and `session` are strings other programs chose, and a `/` or
    /// `..` in one must never make agentlemancer's reporter write outside its own root (prime
    /// directive: do no harm). The `<program>-` prefix and the extension also make the name
    /// itself impossible to degenerate into `.` or `..`.
    ///
    /// Capping means two absurdly long ids can share a file. That is deliberate and harmless:
    /// every line carries its own `program` and `session`, so readers identify events from
    /// content and *never* from the file name — the name is for humans grepping the directory.
    #[must_use]
    pub fn event_file(&self, program: &str, session: &SessionId) -> PathBuf {
        let program = sanitize_component(program, MAX_PROGRAM_COMPONENT_BYTES);
        let session = sanitize_component(session.as_str(), MAX_SESSION_COMPONENT_BYTES);
        self.root
            .join(format!("{program}-{session}.{EVENT_FILE_EXTENSION}"))
    }

    /// Appends one event as a single JSON line to its per-Session file, creating the file if
    /// needed.
    ///
    /// The hook reporter's hot path, and the reason the whole format is line-oriented: one
    /// `O_APPEND` write of one newline-terminated line, no locks, no read-modify-write, no
    /// temp file. Concurrent hook invocations — several agents, or one agent firing several
    /// hooks at once — therefore interleave whole lines and cannot corrupt each other. A
    /// caller must not batch by hand: one call, one line, one write.
    ///
    /// Never rewrites or truncates: bytes already in the file are exactly as they were, so an
    /// append is safe against a reader working through the same file at the same time.
    ///
    /// # Errors
    ///
    /// - [`EventLogError::Unrepresentable`] (terminal) when the event cannot be expressed in
    ///   the v1 format: a `cwd` that is not valid UTF-8, or a `v` other than
    ///   [`HookEventV1::VERSION`] — the door's only writer must never emit a line that its own
    ///   reader would refuse. Refused with nothing written, because the alternative is either a
    ///   lossily re-spelled path or a line stamped v1 that is not, both lies about state.
    /// - [`EventLogError::AppendFailed`] (retriable) on any I/O failure. A vanished root is
    ///   *not* one: it is recreated and the write retried once, since the reporter has no
    ///   second chance and the sidebar may not have run yet.
    ///
    /// Both are surfaced, never swallowed. The reporter's own policy of exiting 0 regardless
    /// (ADR-0002) is the *binary's* decision, made once, where it is visible — not something
    /// this function hides.
    pub fn append(&self, event: &HookEventV1) -> Result<(), EventLogError> {
        if event.v != HookEventV1::VERSION {
            return Err(EventLogError::Unrepresentable {
                expected: format!("wire format version {}", HookEventV1::VERSION),
                found: event.v.to_string(),
            });
        }

        let path = self.event_file(&event.program, &event.session);

        let cwd = event.cwd.to_str().map(str::to_owned).ok_or_else(|| {
            EventLogError::Unrepresentable {
                expected: "a cwd that is valid UTF-8".to_owned(),
                found: event.cwd.display().to_string(),
            }
        })?;

        let dto = HookEventDto {
            v: event.v,
            program: event.program.clone(),
            session: event.session.as_str().to_owned(),
            kind: event.kind.clone(),
            cwd,
            pane: event.pane.map(PaneId::as_u64),
            at: event.at.as_millis(),
            note: event.capped_note(),
            tool: event.capped_tool(),
            aborted: event.aborted,
            level: event.capped_level(),
            pid: event.pid,
            tool_use_id: event.tool_use_id.clone(),
            duration_ms: event.duration_ms,
            agent_id: event.agent_id.clone(),
        };

        let mut line = match serde_json::to_string(&dto) {
            Ok(line) => line,
            Err(error) => {
                // Not reachable for any value this crate can build (every DTO field is a
                // primitive or `String`), but the fallible call is honoured rather than
                // unwrapped: a future field that genuinely cannot serialize surfaces as a
                // retriable append failure instead of a panic.
                return Err(EventLogError::AppendFailed {
                    path,
                    source: std::io::Error::other(error),
                });
            }
        };
        line.push('\n');

        match append_line(&path, line.as_bytes()) {
            Ok(()) => Ok(()),
            Err(first_attempt) if !self.recreates_root => Err(EventLogError::AppendFailed {
                path,
                source: first_attempt,
            }),
            Err(first_attempt) => {
                // The reporter has no second chance (ADR-0002): a vanished root is recreated
                // and the write retried once before giving up. A failure to recreate the root
                // is reported against the root itself, never the event file it was blocking.
                if let Err(source) = create_private_dir_all(&self.root) {
                    return Err(EventLogError::AppendFailed {
                        path: self.root.clone(),
                        source,
                    });
                }
                // If the retry also fails, the first attempt's error is what is reported: it is
                // the one that reflects the original condition, not an artifact of recovery.
                append_line(&path, line.as_bytes()).map_err(|_retry_error| {
                    EventLogError::AppendFailed {
                        path,
                        source: first_attempt,
                    }
                })
            }
        }
    }

    /// Backfill: every event in every file in the root.
    ///
    /// Exactly `read_since(&Cursor::default())`. This is how a starting agentlemancer reconstructs
    /// current state from events written while it was not running (ADR-0002); it is also how a
    /// state-derivation bug becomes retroactively fixable — the events are kept as received
    /// and the states derived (Observability Before Optimization).
    ///
    /// # Errors
    ///
    /// [`EventLogError::Unavailable`] when the root exists but cannot be listed, and
    /// [`EventLogError::ReadFailed`] when a file cannot be read — both retriable. A *missing*
    /// root is not an error: no directory means no events, which is the honest answer for a
    /// machine where no hook has ever fired.
    ///
    /// Unreadable *lines* never fail the read; they land in [`EventLogRead::skipped`].
    pub fn read_all(&self) -> Result<EventLogRead, EventLogError> {
        self.read_since(&Cursor::default())
    }

    /// Incremental read: everything appended since `cursor`.
    ///
    /// Consumes each file from its recorded offset up to its last newline. Content after the
    /// last newline is a write in flight, not data: it is neither returned nor reported, and
    /// the returned cursor stops before it, so the line is delivered once it is complete. The
    /// trade-off is named deliberately — Idempotency & Replay (never publish half a line, and
    /// never fabricate the rest of it) over No Silent Failures (a writer that died mid-line
    /// leaves a tail that is never delivered and never reported).
    ///
    /// Delivery is at-least-once: a stale cursor re-delivers, and a file that shrank is re-read
    /// from the start. Pure with respect to the log — calling twice with the same cursor
    /// returns the same result; nothing on disk is modified by a read.
    ///
    /// # Errors
    ///
    /// As [`Self::read_all`].
    pub fn read_since(&self, cursor: &Cursor) -> Result<EventLogRead, EventLogError> {
        let families = self.families()?;

        let mut events = Vec::new();
        let mut skipped = Vec::new();
        let mut consumed = BTreeMap::new();

        for (live_name, family) in families {
            // Archives first, oldest generation first, then the live file — the same order the
            // generations already impose, so a caller that ignores `generation` still sees a
            // Session's lines in their true order.
            for (generation, name) in family.read_order(&live_name) {
                let path = self.root.join(&name);
                let previous = cursor.consumed.get(&name);
                let file_read = read_one_file(&path, previous, generation)?;
                events.extend(file_read.events);
                skipped.extend(file_read.skipped);
                consumed.insert(name, file_read.progress);
            }
        }

        Ok(EventLogRead {
            events,
            skipped,
            cursor: Cursor { consumed },
        })
    }

    /// Reads `program`/`session`'s live file and archives from `cursor`, at most `budget` bytes of
    /// content, with the decoder, the generations (oldest archive first, then the live file) and the order keys
    /// [`Self::read_since`] uses. Delivery is exact, not at-least-once: an event is returned once
    /// per cursor (a rotation continues the renamed file at its offset).
    ///
    /// **One rule for every file-local change** (class: an incremental read must equal the cold
    /// read of the same files). A replaced or truncated live file, a replaced or truncated
    /// archive and a deleted newest archive (whose index the live file then reuses) each make the
    /// step answer [`SessionRead::restarted`] with the cold cursor: the caller replays the whole
    /// Session, so the unchanged archives contribute their events and skipped lines exactly as a
    /// cold read of the same files does. The only state that survives is the identity of a file
    /// this cursor read whose generation is now absent: unrecoverable content, counted in
    /// [`SessionRead::lost_generations`].
    ///
    /// # Errors
    ///
    /// As [`Self::read_all`].
    #[expect(
        clippy::too_many_lines,
        reason = "one step: list, judge the files, restart or read each in order"
    )]
    pub fn read_session(
        &self,
        program: &str,
        session: &SessionId,
        cursor: &SessionCursor,
        budget: u64,
    ) -> Result<SessionRead, EventLogError> {
        let live_name = self
            .event_file(program, session)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let families = self.families()?;
        let order = families
            .get(&live_name)
            .map(|family| family.read_order(&live_name))
            .unwrap_or_default();

        let mut present = Vec::new();
        for (generation, name) in order {
            let path = self.root.join(&name);
            match std::fs::metadata(&path) {
                Ok(metadata) => present.push(PresentFile {
                    generation,
                    identity: FileIdentity::of(&metadata),
                    len: metadata.len(),
                    path,
                }),
                // Gone between the listing and the stat: absent, like any other lost file.
                Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
                Err(source) => return Err(EventLogError::ReadFailed { path, source }),
            }
        }
        let present_generations: BTreeSet<u64> = present.iter().map(|p| p.generation).collect();

        let mut vanished = cursor.vanished.clone();
        for (generation, progress) in &cursor.generations {
            if !present_generations.contains(generation)
                && let Some(identity) = progress.identity
            {
                vanished.insert(identity);
            }
        }
        let holes = match (present_generations.first(), present_generations.last()) {
            (Some(first), Some(last)) => (last - first + 1) - present_generations.len() as u64,
            _ => 0,
        };
        let lost_generations = holes + vanished.len() as u64;

        let restart = present.iter().any(|file| {
            cursor
                .generations
                .get(&file.generation)
                .is_some_and(|known| known.identity != file.identity || file.len < known.read_end())
        });
        if restart {
            return Ok(SessionRead {
                events: Vec::new(),
                skipped: Vec::new(),
                lost_generations,
                cursor: SessionCursor {
                    generations: BTreeMap::new(),
                    vanished,
                },
                bytes: 0,
                complete: false,
                restarted: true,
            });
        }

        let mut generations: BTreeMap<u64, GenerationProgress> = cursor
            .generations
            .iter()
            .filter(|(generation, _)| present_generations.contains(generation))
            .map(|(generation, progress)| (*generation, progress.clone()))
            .collect();
        let mut events = Vec::new();
        let mut skipped = Vec::new();
        let mut bytes = 0_u64;
        let mut left = budget.max(1);
        let mut complete = true;
        for file in &present {
            let known = generations
                .entry(file.generation)
                .or_insert_with(|| GenerationProgress::new(file.identity));
            if known.read_end() >= file.len {
                continue;
            }
            if left == 0 {
                complete = false;
                continue;
            }
            let start = known.read_end();
            let chunk = read_chunk(&file.path, start, left)?;
            bytes += chunk.len() as u64;
            left = left.saturating_sub(chunk.len() as u64);
            let read_to = start + chunk.len() as u64;
            known.take_in(&chunk);
            let mut file_skipped = Vec::new();
            if known.pending.contains(&b'\n') {
                let consumed = consume_lines(
                    &file.path,
                    &known.pending,
                    file.generation,
                    &mut known.lines,
                    &mut known.run_tail,
                    &mut events,
                    &mut file_skipped,
                    MAX_EVENT_LINE_BYTES,
                );
                known.offset += consumed as u64;
                known.pending.drain(..consumed);
            }
            // A line past the cap is no event: its bytes are dropped as they arrive and it is
            // skipped, as an unparseable line is, once its newline is found.
            if known.pending.len() > MAX_EVENT_LINE_BYTES && !known.discarding {
                known.offset += known.pending.len() as u64;
                known.pending = Vec::new();
                known.discarding = true;
            }
            skipped.extend(
                file_skipped
                    .into_iter()
                    .map(|skip| (file.generation, skip.line)),
            );
            skipped.extend(known.overlong.drain(..).map(|line| (file.generation, line)));
            // An unterminated tail is a write in flight: reaching the end of the file is done.
            if read_to < file.len {
                complete = false;
            }
        }
        Ok(SessionRead {
            events,
            skipped,
            lost_generations,
            cursor: SessionCursor {
                generations,
                vanished,
            },
            bytes,
            complete,
            restarted: false,
        })
    }

    /// Archives every live event file over [`EVENT_FILE_MAX_BYTES`] and prunes what is beyond
    /// [`MAX_ARCHIVED_GENERATIONS`].
    ///
    /// **The sidebar's call, never the reporter's** (ADR-0006): the reporter does exactly one
    /// `O_APPEND` write and must never need to look at a directory. Idempotent in the only sense
    /// that matters — a root with nothing oversized rotates nothing and returns an empty vector,
    /// so it is safe to call every tick.
    ///
    /// One live file becomes one [`Rotated`]: the file is `rename`d to `<stem>.jsonl.<n>` with
    /// `n` one greater than the highest archive index present, then the oldest archives beyond
    /// the cap are removed. A rename is atomic and keeps the inode, so a hook appending at that
    /// instant lands in exactly one of the two files and no line is lost; because pruning only
    /// removes the *lowest* indices, the highest one never decreases and an event's
    /// `(generation, line)` is unchanged by the rotation that archived it.
    ///
    /// # Errors
    ///
    /// [`EventLogError::Unavailable`] when the root cannot be listed, and
    /// [`EventLogError::RotationFailed`] when a rename or a removal fails — both retriable, and
    /// both leaving a log that is still perfectly readable, because a rotation that did not
    /// happen costs disk space and nothing else.
    pub fn rotate(&self) -> Result<Vec<Rotated>, EventLogError> {
        let mut rotations = Vec::new();

        for (live_name, family) in self.families()? {
            let live = self.root.join(&live_name);
            let Ok(metadata) = std::fs::metadata(&live) else {
                // The live file is gone (a Session whose only file is an archive), or cannot be
                // stat'd. Either way there is nothing to rotate and nothing to report: rotation
                // never prunes a family it did not just archive, so a partial view here cannot
                // remove anybody's history.
                continue;
            };
            if metadata.len() <= EVENT_FILE_MAX_BYTES {
                continue;
            }

            let generation = family.live_generation();
            let archive = self.root.join(archive_name(&live_name, generation));
            std::fs::rename(&live, &archive).map_err(|source| EventLogError::RotationFailed {
                path: live.clone(),
                source,
            })?;

            let mut indices: Vec<u64> = family.archives.keys().copied().collect();
            indices.push(generation);
            indices.sort_unstable();
            let prune = indices.len().saturating_sub(MAX_ARCHIVED_GENERATIONS);
            let mut removed = Vec::new();
            for index in indices.into_iter().take(prune) {
                let path = self.root.join(archive_name(&live_name, index));
                match std::fs::remove_file(&path) {
                    Ok(()) => removed.push(path),
                    Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
                    Err(source) => return Err(EventLogError::RotationFailed { path, source }),
                }
            }

            rotations.push(Rotated {
                live,
                archive,
                generation,
                removed,
            });
        }

        Ok(rotations)
    }

    /// Every event-file family in the root, keyed by the live file's name, with the archives
    /// found for each — the shared listing behind [`Self::read_since`] and [`Self::rotate`], so
    /// the two can never disagree about which generation a file is.
    ///
    /// A family may have no live file (rotated, and nothing has fired since) or no archives (the
    /// ordinary case). Files that are neither are not event files and are never inspected.
    fn families(&self) -> Result<BTreeMap<String, Family>, EventLogError> {
        let mut families: BTreeMap<String, Family> = BTreeMap::new();

        match std::fs::read_dir(&self.root) {
            Ok(entries) => {
                for entry in entries {
                    let entry = entry.map_err(|source| EventLogError::Unavailable {
                        path: self.root.clone(),
                        source,
                    })?;
                    let path = entry.path();
                    if !path.is_file() {
                        continue;
                    }
                    let Some(name) = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                    else {
                        continue;
                    };
                    if path.extension().and_then(std::ffi::OsStr::to_str)
                        == Some(EVENT_FILE_EXTENSION)
                    {
                        families.entry(name).or_default().live = true;
                    } else if let Some((live_name, index)) = parse_archive_name(&name) {
                        families
                            .entry(live_name)
                            .or_default()
                            .archives
                            .insert(index, name);
                    }
                }
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                // No root means no hook has ever fired here: an honest absence, not an error.
            }
            Err(source) => {
                return Err(EventLogError::Unavailable {
                    path: self.root.clone(),
                    source,
                });
            }
        }

        Ok(families)
    }
}

/// One rotation: which live file was archived, as what, and what pruning removed.
///
/// Returned rather than logged so the shell owns the reporting (No Silent Failures — the caller
/// decides whether an archived generation is worth a notice), and so a test can assert on the
/// exact paths instead of on a side effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rotated {
    /// The live file that was renamed — the path a hook appends to, which now names a fresh,
    /// empty file (or no file at all until the next append).
    pub live: PathBuf,
    /// Where its bytes are now.
    pub archive: PathBuf,
    /// The generation the archived lines carry — and, by construction, the generation the live
    /// file had while they were in it, which is why re-reading them absorbs as duplicates.
    pub generation: u64,
    /// Archives removed because they were beyond [`MAX_ARCHIVED_GENERATIONS`], oldest first.
    /// Empty until a Session has rotated more times than the cap allows.
    pub removed: Vec<PathBuf>,
}

/// One Session's event files: the live one, and the archives found beside it.
#[derive(Debug, Default)]
struct Family {
    /// Whether the live file (`<stem>.jsonl`) is present.
    live: bool,
    /// Archive file names by generation index.
    archives: BTreeMap<u64, String>,
}

impl Family {
    /// The generation the live file's lines carry: one past the highest archive index, or `0`
    /// when nothing has ever been archived.
    fn live_generation(&self) -> u64 {
        self.archives
            .keys()
            .next_back()
            .map_or(0, |highest| highest.saturating_add(1))
    }

    /// `(generation, file name)` in read order: archives by ascending index, then the live file.
    fn read_order(&self, live_name: &str) -> Vec<(u64, String)> {
        let mut order: Vec<(u64, String)> = self
            .archives
            .iter()
            .map(|(index, name)| (*index, name.clone()))
            .collect();
        if self.live {
            order.push((self.live_generation(), live_name.to_owned()));
        }
        order
    }
}

/// The name [`EventLog::rotate`] archives `live_name`'s generation `index` under.
///
/// `<live name>.<index>` — so the extension is the index and **not** [`EVENT_FILE_EXTENSION`],
/// which is what makes an archive invisible to every agentlemancer's own "only `.jsonl` files are
/// event files" rule (module docs, "Rotation").
fn archive_name(live_name: &str, index: u64) -> String {
    format!("{live_name}.{index}")
}

/// The live file name and generation index an archive name carries, or `None` for anything that
/// is not one.
///
/// Strict: the stem must itself end in `.jsonl` and the last component must parse as a `u64`
/// with no sign, padding, or leading zeros beyond a bare `0`. Anything else is not agentlemancer's
/// archive and is left alone — a file this does not recognize is never read and never removed.
fn parse_archive_name(name: &str) -> Option<(String, u64)> {
    let (live_name, index) = name.rsplit_once('.')?;
    if !live_name.ends_with(&format!(".{EVENT_FILE_EXTENSION}")) {
        return None;
    }
    if index.is_empty() || (index.len() > 1 && index.starts_with('0')) {
        return None;
    }
    let index: u64 = index.parse().ok()?;
    Some((live_name.to_owned(), index))
}

/// The naming scheme's cap on the sanitized `program` component, in bytes.
const MAX_PROGRAM_COMPONENT_BYTES: usize = 32;

/// The naming scheme's cap on the sanitized `session` component, in bytes.
const MAX_SESSION_COMPONENT_BYTES: usize = 96;

/// Sanitizes one file-name component: every byte that is not ASCII alphanumeric, `-`, `_`, or
/// `.` becomes `_`, and the result is capped at `max_bytes`. Operates byte-wise so a multi-byte
/// UTF-8 character (never itself one of the allowed bytes) safely becomes one `_` per byte,
/// keeping the output pure ASCII and therefore valid UTF-8 without re-checking it.
fn sanitize_component(input: &str, max_bytes: usize) -> String {
    input
        .bytes()
        .take(max_bytes)
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' || byte == b'.' {
                byte as char
            } else {
                '_'
            }
        })
        .collect()
}

/// `root` and any missing parent, `0700` on unix (the module docs' "Privacy"); an existing
/// directory is success and keeps its mode.
fn create_private_dir_all(root: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(root)
}

/// `O_NOFOLLOW` as each platform's own `fcntl.h` spells it (the arm and arm64 Linux ABIs differ
/// from the generic one). A platform not listed asks for no flag rather than a value borrowed
/// from another kernel.
#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const O_NOFOLLOW: i32 = 0o400_000;
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const O_NOFOLLOW: i32 = 0;

/// One `O_APPEND` write of an already-newline-terminated line, creating the file if needed
/// (`0600` on unix) and never following a symlink in its place (`O_NOFOLLOW`: `ELOOP`).
/// No locking: append-mode writes of a single line are what keeps concurrent writers from
/// corrupting each other's lines.
fn append_line(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600).custom_flags(O_NOFOLLOW);
    }
    options.open(path)?.write_all(bytes)
}

/// Per-file progress recorded in a [`Cursor`]: bytes consumed plus the identity of the file
/// they were consumed from.
///
/// Carrying identity is what lets a name-reuse (a file deleted and replaced by an unrelated
/// one under the same name) be told apart from ordinary growth: a byte offset alone cannot make
/// that distinction, and guessing wrong in either direction is the one thing this format must
/// never do — silently losing lines is worse than the harmless cost of re-delivering them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FileProgress {
    /// Bytes already consumed, up to the end of the last complete line seen.
    offset: u64,
    /// The file's identity as observed at that read, when the platform can report one.
    /// `None` means identity could not be established (an unsupported platform, or the read
    /// that produced this progress could not stat the file); a future read then treats that as
    /// an identity mismatch and re-reads from the start rather than trust a bare offset.
    identity: Option<FileIdentity>,
    /// The spawn run the last line read belongs to, when that line could be continued by the
    /// next ([`SpawnRunPlace`] rule 1: an omp or opencode record carrying `pid`). `None` after
    /// any other line — Claude Code, an unknown program, no `pid`, a skipped or empty line — and
    /// at the start, so a read split anywhere computes the same places as one
    /// [`EventLog::read_all`].
    run_tail: Option<RunTail>,
}

/// What the next line needs to know about the spawn run of the line before it.
///
/// Always the *immediately preceding* line's run: it is replaced or cleared on every line, so
/// it never needs that line's number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunTail {
    /// The run's Harness (rule 1: a run never mixes Harnesses).
    harness: HarnessKind,
    /// The preceding line's pid (rule 2 compares against it).
    pid: u32,
    /// The physical line of the run's head.
    head_line: u64,
    /// The head's pid, which every place's offset is measured from.
    head_pid: u32,
    /// The earliest `at` in the run, in milliseconds (rule 3).
    min_at: i64,
    /// The latest `at` in the run, in milliseconds (rule 3).
    max_at: i64,
}

impl RunTail {
    /// The tail of a run `event` heads at `line`, or `None` when `event` cannot be continued
    /// at all (rule 1).
    fn heading(line: u64, event: &HookEventV1) -> Option<Self> {
        let (harness, pid) = run_pid(event)?;
        let at = event.at.as_millis();
        Some(Self {
            harness,
            pid,
            head_line: line,
            head_pid: pid,
            min_at: at,
            max_at: at,
        })
    }

    /// The run extended by `event`, when it continues this one under rules 1–3.
    fn continued_by(self, event: &HookEventV1) -> Option<Self> {
        let (harness, pid) = run_pid(event)?;
        if harness != self.harness {
            return None;
        }
        let step = i64::from(pid) - i64::from(self.pid);
        if step == 0 || step.unsigned_abs() > u64::from(SPAWN_RUN_MAX_PID_STEP) {
            return None;
        }
        let at = event.at.as_millis();
        let min_at = self.min_at.min(at);
        let max_at = self.max_at.max(at);
        if i128::from(max_at) - i128::from(min_at) > i128::from(SPAWN_RUN_MAX_SPAN_MILLIS) {
            return None;
        }
        Some(Self {
            pid,
            min_at,
            max_at,
            ..self
        })
    }

    /// The place of the line this tail's last line is.
    fn place(self) -> SpawnRunPlace {
        SpawnRunPlace {
            head_line: self.head_line,
            pid_offset: i64::from(self.pid) - i64::from(self.head_pid),
        }
    }
}

/// The Harness and pid that may place `event` in a spawn run (rule 1): an omp or an opencode
/// record's own `pid`; `None` for Claude Code, for a `program` this build does not know, and
/// for a line without one.
fn run_pid(event: &HookEventV1) -> Option<(HarnessKind, u32)> {
    let harness = HarnessKind::from_wire(&event.program)?;
    match harness {
        HarnessKind::Omp | HarnessKind::Opencode => Some((harness, event.pid?)),
        HarnessKind::ClaudeCode => None,
    }
}

/// Places the event read at `line` in its spawn run given the tail of the line before it, and
/// returns the tail the next line sees.
fn place_in_run(
    tail: Option<RunTail>,
    line: u64,
    event: &HookEventV1,
) -> (SpawnRunPlace, Option<RunTail>) {
    match tail.and_then(|tail| tail.continued_by(event)) {
        Some(continued) => (continued.place(), Some(continued)),
        None => (SpawnRunPlace::alone(line), RunTail::heading(line, event)),
    }
}

/// A file's device and inode, the cheapest reliable proof that two reads saw the same file
/// rather than two different files that happened to share a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FileIdentity {
    device: u64,
    inode: u64,
}

impl FileIdentity {
    /// Reads the identity from already-open file metadata. `None` when the platform exposes no
    /// such identity — an honest absence, never a fabricated identity that could coincidentally
    /// "match"; a future read then treats that absence as a mismatch and re-reads from the
    /// start rather than trust a bare offset.
    fn of(metadata: &std::fs::Metadata) -> Option<Self> {
        // On unix this is always available, so it is never actually `None` in that build —
        // named as a variable rather than returned directly so the platform split stays in one
        // place instead of two differently-shaped functions.
        #[cfg(unix)]
        let identity = Some(Self::of_unix(metadata));
        #[cfg(not(unix))]
        let identity = None;
        identity
    }

    #[cfg(unix)]
    fn of_unix(metadata: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt as _;
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        }
    }
}

/// What reading one file from its recorded progress produced.
struct FileRead {
    /// Events found at or after the starting offset, in append order, each paired with its
    /// physical line number.
    events: Vec<DeliveredEvent>,
    /// Lines at or after the starting offset that could not be read.
    skipped: Vec<SkippedLine>,
    /// Where this read left off: the resume point for the next [`EventLog::read_since`] call.
    progress: FileProgress,
}

/// Reads one event file from its recorded `previous` progress, honoring the identity-mismatch,
/// shrunk-file, and unterminated-tail rules documented on [`Cursor`] and
/// [`EventLog::read_since`].
///
/// A file whose path still names the identity `previous` recorded, at exactly the length it
/// consumed, is not opened: the read of it would start at its end, consume nothing and keep the
/// progress as it is, so the progress is returned unchanged. Every gather reads the whole log, and
/// an open of each unchanged file each time is work — and, for a watcher of the event root that
/// hears opens, a flood (Arc 21 G4). A file with an unterminated tail is longer than its offset
/// and is still opened, so its completion is seen; a replaced file fails the identity check.
fn read_one_file(
    path: &Path,
    previous: Option<&FileProgress>,
    generation: u64,
) -> Result<FileRead, EventLogError> {
    if let Some(progress) = previous
        && progress.identity.is_some()
        && let Ok(metadata) = std::fs::metadata(path)
        && FileIdentity::of(&metadata) == progress.identity
        && metadata.len() == progress.offset
    {
        return Ok(FileRead {
            events: Vec::new(),
            skipped: Vec::new(),
            progress: progress.clone(),
        });
    }
    let mut file = std::fs::File::open(path).map_err(|source| EventLogError::ReadFailed {
        path: path.to_path_buf(),
        source,
    })?;
    let metadata = file
        .metadata()
        .map_err(|source| EventLogError::ReadFailed {
            path: path.to_path_buf(),
            source,
        })?;
    let current_identity = FileIdentity::of(&metadata);

    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes).map_err(|source| {
        EventLogError::ReadFailed {
            path: path.to_path_buf(),
            source,
        }
    })?;
    let total_len = bytes.len() as u64;

    let stored_offset = previous.map_or(0, |progress| progress.offset);
    let stored_identity = previous.and_then(|progress| progress.identity);

    // A file is only trusted to be the *same* file the offset was recorded against when both
    // the identity matches (rules out a name reused by an unrelated file) and the offset still
    // fits inside it (rules out in-place truncation). Either failing means re-read from 0:
    // re-delivery is harmless, skipping content that was never actually consumed is not.
    let identity_matches = current_identity.is_some() && current_identity == stored_identity;
    let effective_start = if identity_matches && stored_offset <= total_len {
        stored_offset
    } else {
        0
    };
    let start = usize::try_from(effective_start).unwrap_or(usize::MAX);
    // The run tail is only as trustworthy as the offset it was recorded beside: a re-read from
    // the start begins with no run, exactly as `read_all` does.
    let mut run_tail = if effective_start == stored_offset && effective_start > 0 {
        previous.and_then(|progress| progress.run_tail)
    } else {
        None
    };

    // The starting line number is the count of complete lines already before `start`: `start`
    // is always exactly the byte after some line's terminating `\n` (or 0), so this count is
    // exact without re-parsing what came before.
    let mut line_no: u64 = 0;
    for &byte in &bytes[..start] {
        if byte == b'\n' {
            line_no += 1;
        }
    }

    let mut events = Vec::new();
    let mut skipped = Vec::new();
    let consumed_in_rest = consume_lines(
        path,
        &bytes[start..],
        generation,
        &mut line_no,
        &mut run_tail,
        &mut events,
        &mut skipped,
        usize::MAX,
    );

    // Content after the last newline is a write in flight, not data: never delivered, never
    // reported, and excluded from the resume point so it is picked up once it is terminated.
    let new_offset = effective_start + consumed_in_rest as u64;

    Ok(FileRead {
        events,
        skipped,
        progress: FileProgress {
            offset: new_offset,
            identity: current_identity,
            run_tail,
        },
    })
}

/// Parses every complete line of `rest` (a chunk that begins at a line boundary), appending the
/// events and skipped lines found, and returns the bytes consumed — up to and including the last
/// newline. `line_no` counts lines consumed so far in the file and `run_tail` is the spawn run the
/// last line read belongs to; both are advanced.
#[expect(
    clippy::too_many_arguments,
    reason = "the line walker's whole state, passed as the caller holds it"
)]
fn consume_lines(
    path: &Path,
    rest: &[u8],
    generation: u64,
    line_no: &mut u64,
    run_tail: &mut Option<RunTail>,
    events: &mut Vec<DeliveredEvent>,
    skipped: &mut Vec<SkippedLine>,
    max_line: usize,
) -> usize {
    let mut consumed_in_rest: usize = 0;
    while let Some(relative_newline) = rest[consumed_in_rest..]
        .iter()
        .position(|&byte| byte == b'\n')
    {
        let newline_index = consumed_in_rest + relative_newline;
        let line_bytes = &rest[consumed_in_rest..newline_index];
        consumed_in_rest = newline_index + 1;
        *line_no += 1;

        // A truly empty line (back-to-back newlines, or a leading one) carries no event and no
        // information: nothing was lost, so it is neither reported nor delivered. Anything else
        // — including a line of only whitespace — is a claim about content and is judged like
        // any other line below, never silently dropped.
        if line_bytes.is_empty() {
            // Not a line a run can span: the next line heads its own (rule 1).
            *run_tail = None;
            continue;
        }
        // A line past the cap is skipped whole, whichever step its newline arrived in.
        if line_bytes.len() > max_line {
            *run_tail = None;
            skipped.push(SkippedLine {
                path: path.to_path_buf(),
                line: *line_no,
                expected: format!("a line of at most {max_line} bytes"),
                found: String::from_utf8_lossy(line_bytes.get(..256).unwrap_or(line_bytes))
                    .into_owned(),
            });
            continue;
        }

        match parse_line(path, *line_no, line_bytes) {
            Ok(event) => {
                let (run, next_tail) = place_in_run(*run_tail, *line_no, &event);
                *run_tail = next_tail;
                events.push(DeliveredEvent {
                    generation,
                    line: *line_no,
                    run,
                    event,
                });
            }
            Err(skip) => {
                // A skipped line is not a line a run can span either.
                *run_tail = None;
                skipped.push(skip);
            }
        }
    }
    consumed_in_rest
}

/// Reads at most `want` bytes from `offset`: a step never reads past its budget, and a line longer
/// than the budget is carried by the cursor across steps ([`GenerationProgress::pending`]).
fn read_chunk(path: &Path, offset: u64, want: u64) -> Result<Vec<u8>, EventLogError> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let failed = |source| EventLogError::ReadFailed {
        path: path.to_path_buf(),
        source,
    };
    let mut file = std::fs::File::open(path).map_err(failed)?;
    file.seek(SeekFrom::Start(offset)).map_err(failed)?;
    let mut buffer = Vec::new();
    (&mut file)
        .take(want)
        .read_to_end(&mut buffer)
        .map_err(failed)?;
    Ok(buffer)
}

/// One non-empty line at `line_no` of `path`, as the v1 event it is or the [`SkippedLine`]
/// that says why it is not one.
fn parse_line(path: &Path, line_no: u64, line_bytes: &[u8]) -> Result<HookEventV1, SkippedLine> {
    // The wire format is UTF-8 JSON (module doc). Bytes are decoded strictly, never lossily,
    // before being handed to the parser: substituting U+FFFD first and parsing that would let a
    // line with corrupted bytes inside an otherwise-well-formed object parse into a fabricated
    // event, silently losing exactly the bytes that were wrong. The lossy form is used only for
    // the human-facing report.
    let Ok(text) = std::str::from_utf8(line_bytes) else {
        return Err(SkippedLine {
            path: path.to_path_buf(),
            line: line_no,
            expected: "a line encoded as valid UTF-8".to_owned(),
            found: String::from_utf8_lossy(line_bytes).into_owned(),
        });
    };

    match serde_json::from_str::<HookEventDto>(text) {
        Ok(dto) if dto.v == HookEventV1::VERSION => Ok(dto.into_event()),
        Ok(dto) => Err(SkippedLine {
            path: path.to_path_buf(),
            line: line_no,
            expected: format!(
                "a hook event at wire format version {}, found version {}",
                HookEventV1::VERSION,
                dto.v
            ),
            found: text.to_owned(),
        }),
        Err(error) => Err(SkippedLine {
            path: path.to_path_buf(),
            line: line_no,
            expected: format!(
                "a JSON object with keys v, program, session, kind, cwd, pane (optional), at, \
                 note (optional), tool (optional), aborted (optional), level (optional), \
                 pid (optional), tool_use_id, duration_ms and agent_id (optional): {error}"
            ),
            found: text.to_owned(),
        }),
    }
}

/// The private wire DTO for [`HookEventV1`] — the only place `serde` touches this crate's
/// domain type (the same split `agentlemancer-store` uses for `state.json`, ADR-0002): field names,
/// types, and the `#[serde(default)]` leniency on `pane` are the pinned v1 shape. Unknown keys
/// are ignored by `serde_json`'s ordinary behavior, which is exactly the add-only leniency the
/// door requires — no `deny_unknown_fields` here, ever.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct HookEventDto {
    v: u32,
    program: String,
    session: String,
    kind: String,
    cwd: String,
    #[serde(default)]
    pane: Option<u64>,
    at: i64,
    /// Absent rather than `null` when there is nothing to say, so a line written by an
    /// agentlemancer that has this field is byte-identical to one written before it existed
    /// whenever the event carries no note (`skip_serializing_if`), and a line written before
    /// it existed still parses (`default`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    /// Absent rather than `null` when there is nothing to say, for exactly the reasons `note`
    /// is: a line carrying no tool is byte-identical to one written before the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<String>,
    /// Absent rather than `null` when nothing was proved, for exactly the reasons `note`
    /// is: a line carrying neither new key is byte-identical to one written before the
    /// fields existed, and a line written before still parses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    aborted: Option<bool>,
    /// Absent rather than `null` when no level was read, for the same reasons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    level: Option<String>,
    /// Absent rather than `null` when the reporter proved no prompt start, for the same
    /// reasons (ADR-0039).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    /// Absent rather than `null` when the payload carried none, for the same reasons (Arc 21
    /// slice 2): a line without the three T4 keys is byte-identical to one written before them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool_use_id: Option<String>,
    /// Strictly `u64` on read: serde's own refusal of a float, exponent, negative, string or
    /// overflow is the line's skip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    /// As `tool_use_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_id: Option<String>,
}

impl HookEventDto {
    /// Converts a parsed v1 line into the domain event. Only called after `v` has already been
    /// checked to be [`HookEventV1::VERSION`]; the field is still carried through verbatim.
    fn into_event(self) -> HookEventV1 {
        HookEventV1 {
            v: self.v,
            program: self.program,
            session: SessionId::new(self.session),
            kind: self.kind,
            cwd: PathBuf::from(self.cwd),
            pane: self.pane.map(PaneId::new),
            at: Timestamp::new(self.at),
            note: self.note,
            tool: self.tool,
            aborted: self.aborted,
            level: self.level,
            pid: self.pid,
            tool_use_id: self.tool_use_id,
            duration_ms: self.duration_ms,
            agent_id: self.agent_id,
        }
    }
}

/// Boundary error for the event log. Retriable-vs-terminal is structural
/// ([`Self::retriable`]), never recovered by inspecting a message.
///
/// Deliberately small: the failure that dominates this crate — a line that cannot be parsed —
/// is *not* in here. Bad content is data ([`SkippedLine`]), so every variant of this enum is
/// about the environment (a root that cannot be created, listed, written, or read) except the
/// one input this format genuinely cannot carry.
#[derive(Debug, thiserror::Error)]
pub enum EventLogError {
    /// The event root itself could not be created, listed, or is not a directory. Retriable:
    /// creating it, fixing permissions, or removing what sits in its place makes the same call
    /// succeed.
    #[error("event log root {path} is unusable: {source}")]
    Unavailable {
        /// The root that was being opened or listed.
        path: PathBuf,
        /// The underlying I/O failure.
        source: std::io::Error,
    },
    /// One event file could not be appended to.
    #[error("appending to event file {path} failed: {source}")]
    AppendFailed {
        /// The event file the line was destined for.
        path: PathBuf,
        /// The underlying I/O failure.
        source: std::io::Error,
    },
    /// One event file could not be read. The rest of the read is abandoned: a partial
    /// backfill silently missing one Session's events would be a lie about state, so the
    /// caller retries the whole read next tick.
    #[error("reading event file {path} failed: {source}")]
    ReadFailed {
        /// The event file that could not be read.
        path: PathBuf,
        /// The underlying I/O failure.
        source: std::io::Error,
    },
    /// One event file could not be archived or pruned by [`EventLog::rotate`].
    ///
    /// Retriable, and never a correctness problem: the log is exactly as readable as it was, and
    /// the next rotation tries again. Reported rather than swallowed because a rotation that
    /// keeps failing means a root that keeps growing (No Silent Failures).
    #[error("rotating event file {path} failed: {source}")]
    RotationFailed {
        /// The file the failing step targeted — the live file for a rename, the archive for a
        /// removal.
        path: PathBuf,
        /// The underlying I/O failure.
        source: std::io::Error,
    },
    /// The event cannot be expressed in the v1 wire format, so nothing was written.
    ///
    /// Terminal: retrying the same event can never succeed. The only case today is a `cwd`
    /// that is not valid UTF-8; it is refused rather than transliterated, because a
    /// plausible-looking wrong path is exactly the kind of quiet lie the prime directive
    /// forbids.
    #[error("event is not representable in the v1 wire format: expected {expected}, found {found}")]
    Unrepresentable {
        /// What the format requires, in prose an agent can act on.
        expected: String,
        /// What the event carried instead.
        found: String,
    },
}

impl EventLogError {
    /// Whether retrying the identical call could succeed.
    ///
    /// `true` for every I/O condition: the root may appear, permissions may be fixed, a busy
    /// filesystem may settle — the poll loop simply tries again next tick. `false` for
    /// [`Self::Unrepresentable`], which is about the event, not the environment: the caller
    /// must surface it, never spin on it.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. }
            | Self::AppendFailed { .. }
            | Self::ReadFailed { .. }
            | Self::RotationFailed { .. } => true,
            Self::Unrepresentable { .. } => false,
        }
    }
}

#[cfg(test)]
mod existing_tests {
    //! `ADR-0043`: a log that creates nothing.

    use super::{EventLog, HookEventV1};
    use agentlemancer_core::domain::{PaneId, SessionId, Timestamp};
    use std::path::PathBuf;

    #[test]
    fn an_existing_log_reads_a_missing_root_as_no_events_and_never_creates_it() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let root = dir.path().join("events");
        let log = EventLog::existing(root.clone());
        let read = log
            .read_all()
            .unwrap_or_else(|error| panic!("a missing root is no events: {error}"));
        assert!(read.events.is_empty() && read.skipped.is_empty());
        let event = HookEventV1 {
            v: HookEventV1::VERSION,
            program: "claude-code".to_owned(),
            session: SessionId::new("s-1".to_owned()),
            kind: "Stop".to_owned(),
            cwd: PathBuf::from("/w/proj"),
            pane: Some(PaneId::new(7)),
            at: Timestamp::new(1_700_000_000_000),
            note: None,
            tool: None,
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        };
        assert!(log.append(&event).is_err(), "append never creates the root");
        assert!(!root.exists(), "nothing was created");
        let opened = EventLog::open(root.clone()).unwrap_or_else(|error| panic!("{error}"));
        assert!(root.is_dir());
        assert!(opened.append(&event).is_ok());
        assert_eq!(
            log.read_all()
                .unwrap_or_else(|error| panic!("{error}"))
                .events
                .len(),
            1,
            "an existing log reads what is there"
        );
    }

    /// The module docs' "Privacy": a created root (and its missing parent) is `0700`, a created
    /// event file `0600`, and a symlink in an event file's place is refused with its target
    /// untouched.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_created_root_and_event_file_are_private_and_a_planted_symlink_is_not_followed() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path)
                .unwrap_or_else(|error| panic!("{error}"))
                .permissions()
                .mode()
                & 0o777
        };
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let data = dir.path().join("data");
        let log = EventLog::open(data.join("events")).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&data.join("events")), 0o700);
        let event = |session: &str| HookEventV1 {
            v: HookEventV1::VERSION,
            program: "claude-code".to_owned(),
            session: SessionId::new(session.to_owned()),
            kind: "Stop".to_owned(),
            cwd: PathBuf::from("/w/proj"),
            pane: None,
            at: Timestamp::new(1_700_000_000_000),
            note: None,
            tool: None,
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        };
        assert!(log.append(&event("s-1")).is_ok());
        let written = log.event_file("claude-code", &SessionId::new("s-1".to_owned()));
        assert_eq!(mode(&written), 0o600);

        let target = dir.path().join("operator-file");
        std::fs::write(&target, b"keep").unwrap_or_else(|error| panic!("{error}"));
        let planted = log.event_file("claude-code", &SessionId::new("s-2".to_owned()));
        std::os::unix::fs::symlink(&target, &planted).unwrap_or_else(|error| panic!("{error}"));
        assert!(log.append(&event("s-2")).is_err());
        assert_eq!(
            std::fs::read(&target).unwrap_or_else(|error| panic!("{error}")),
            b"keep"
        );
    }
}

#[cfg(test)]
mod session_tests {
    //! `read_session`: a split read equals the one-shot read, a rotation continues,
    //! every file-local change restarts the whole Session, and a lost generation is counted.

    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use super::{EventLog, MAX_EVENT_LINE_BYTES, SessionCursor, SessionRead};
    use agentlemancer_core::domain::SessionId;
    use std::path::Path;

    fn line(kind: &str, pid: u32, at: i64) -> String {
        format!(
            r#"{{"v":1,"program":"opencode","session":"s","kind":"{kind}","cwd":"/w","pane":null,"at":{at},"pid":{pid}}}"#
        )
    }

    fn write(root: &Path, name: &str, lines: &[String]) {
        let mut text = lines.join("\n");
        text.push('\n');
        std::fs::write(root.join(name), text).unwrap();
    }

    fn session() -> SessionId {
        SessionId::new("s".to_owned())
    }

    /// Reads to completion in steps of `budget`, collecting `(key, kind)`, skipped and the last read.
    type Drained = (
        Vec<((u64, u64, i64, u64), String)>,
        Vec<(u64, u64)>,
        SessionRead,
    );

    fn drain(log: &EventLog, budget: u64) -> Drained {
        let (mut events, mut skipped) = (Vec::new(), Vec::new());
        let mut cursor = SessionCursor::default();
        loop {
            let read = log
                .read_session("opencode", &session(), &cursor, budget)
                .unwrap();
            assert!(!read.restarted, "no file changed under the reader");
            events.extend(
                read.events
                    .iter()
                    .map(|d| (d.order_key(), d.event.kind.clone())),
            );
            skipped.extend(read.skipped.iter().copied());
            cursor = read.cursor.clone();
            if read.complete {
                events.sort();
                return (events, skipped, read);
            }
        }
    }

    fn estate() -> (tempfile::TempDir, EventLog) {
        let dir = tempfile::tempdir().unwrap();
        let log = EventLog::open(dir.path().to_path_buf()).unwrap();
        (dir, log)
    }

    #[test]
    fn a_read_split_at_every_budget_equals_the_one_shot_read_keys_included() {
        let (dir, log) = estate();
        // A pid-inverted spawn run [pids 12, 11, 13] (the physical lines read 2, 1, 3 by pid).
        let lines = vec![
            line("session.status", 10, 1_000),
            line("a", 12, 5_000),
            line("b", 11, 5_001),
            line("c", 13, 5_002),
            "not an event".to_owned(),
            line("session.idle", 20, 9_000),
        ];
        write(dir.path(), "opencode-s.jsonl", &lines);
        let (whole, skipped_whole, _) = drain(&log, u64::MAX);
        assert_eq!(skipped_whole, vec![(0, 5)]);
        let kinds: Vec<&str> = whole.iter().map(|(_, k)| k.as_str()).collect();
        assert_eq!(
            kinds,
            ["session.status", "b", "a", "c", "session.idle"],
            "pid order inside the run"
        );
        for budget in [1, 7, 64, 150, 151, 1_000] {
            let (split, skipped, _) = drain(&log, budget);
            assert_eq!(split, whole, "budget {budget}");
            assert_eq!(skipped, skipped_whole, "budget {budget}");
        }
    }

    /// Reads to completion in steps of `budget`, asserting that no step reads or holds more than it
    /// may; the `(kind)` of each event in delivery order and the skipped lines.
    fn drain_bounded(log: &EventLog, budget: u64) -> (Vec<String>, Vec<(u64, u64)>) {
        let (mut kinds, mut skipped) = (Vec::new(), Vec::new());
        let mut cursor = SessionCursor::default();
        for _ in 0..1_000_000 {
            let read = log
                .read_session("opencode", &session(), &cursor, budget)
                .unwrap();
            assert!(!read.restarted);
            assert!(
                read.bytes <= budget.max(1),
                "a step read {} bytes at budget {budget}",
                read.bytes
            );
            for progress in read.cursor.generations.values() {
                assert!(
                    progress.pending.len()
                        <= MAX_EVENT_LINE_BYTES
                            .saturating_add(usize::try_from(budget).unwrap_or(usize::MAX)),
                    "a line in flight is held within its cap"
                );
            }
            kinds.extend(read.events.iter().map(|d| d.event.kind.clone()));
            skipped.extend(read.skipped.iter().copied());
            cursor = read.cursor.clone();
            if read.complete {
                return (kinds, skipped);
            }
        }
        panic!("never completed");
    }

    /// Budget 1 runs over a 3 KB line and the larger budgets over a 300 KB one: a budget of 1 over
    /// 300 KB is 300 000 steps of the same carry, which proves nothing a shorter line does not.
    #[test]
    fn a_line_longer_than_the_budget_is_carried_across_steps_never_read_whole_in_one() {
        for (length, budgets) in [(3_000, &[1][..]), (300_000, &[64, 4_096][..])] {
            let (dir, log) = estate();
            let big = "k".repeat(length);
            write(
                dir.path(),
                "opencode-s.jsonl",
                &[line("one", 1, 1), line(&big, 2, 2), line("three", 3, 3)],
            );
            let (whole, skipped) = drain_bounded(&log, u64::MAX);
            assert_eq!(whole.len(), 3);
            assert_eq!(skipped, Vec::<(u64, u64)>::new());
            for &budget in budgets {
                let (split, skipped) = drain_bounded(&log, budget);
                assert_eq!(split, whole, "{length}-byte line, budget {budget}");
                assert!(skipped.is_empty(), "{length}-byte line, budget {budget}");
            }
        }
    }

    #[test]
    fn a_line_past_the_cap_is_dropped_as_it_is_read_and_skipped_then_the_next_line_is_read() {
        let (dir, log) = estate();
        let huge = "k".repeat(MAX_EVENT_LINE_BYTES + 10_000);
        write(
            dir.path(),
            "opencode-s.jsonl",
            &[line("one", 1, 1), line(&huge, 2, 2), line("three", 3, 3)],
        );
        for budget in [4_096, 65_536] {
            let (kinds, skipped) = drain_bounded(&log, budget);
            assert_eq!(kinds, ["one", "three"], "budget {budget}");
            assert_eq!(skipped, vec![(0, 2)], "budget {budget}: line 2 is skipped");
        }
    }

    #[test]
    fn an_unterminated_tail_is_a_write_in_flight_until_its_newline_arrives() {
        let (dir, log) = estate();
        let path = dir.path().join("opencode-s.jsonl");
        let second = line("two", 2, 2);
        let (head, rest) = second.split_at(20);
        std::fs::write(&path, format!("{}\n{head}", line("one", 1, 1))).unwrap();
        let (kinds, _) = drain_bounded(&log, 7);
        assert_eq!(kinds, ["one"]);
        // Resumed from a cursor that already holds the partial line.
        let mut cursor = SessionCursor::default();
        let mut seen = Vec::new();
        for stage in 0..2 {
            loop {
                let read = log
                    .read_session("opencode", &session(), &cursor, 7)
                    .unwrap();
                seen.extend(read.events.iter().map(|d| d.event.kind.clone()));
                cursor = read.cursor.clone();
                if read.complete {
                    break;
                }
            }
            if stage == 0 {
                assert_eq!(seen, ["one"]);
                let mut text = std::fs::read_to_string(&path).unwrap();
                text.push_str(rest);
                text.push('\n');
                std::fs::write(&path, text).unwrap();
            }
        }
        assert_eq!(seen, ["one", "two"]);
    }
    #[test]
    fn a_rotation_continues_the_renamed_file_at_its_offset() {
        let (dir, log) = estate();
        write(
            dir.path(),
            "opencode-s.jsonl",
            &[line("one", 1, 1), line("two", 2, 2)],
        );
        let first = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        assert_eq!(first.events.len(), 2);
        // The live file becomes archive 0 (the generation it had) and a new live file follows.
        std::fs::rename(
            dir.path().join("opencode-s.jsonl"),
            dir.path().join("opencode-s.jsonl.0"),
        )
        .unwrap();
        write(dir.path(), "opencode-s.jsonl", &[line("three", 3, 3)]);
        let second = log
            .read_session("opencode", &session(), &first.cursor, u64::MAX)
            .unwrap();
        assert!(!second.restarted);
        let kinds: Vec<&str> = second
            .events
            .iter()
            .map(|d| d.event.kind.as_str())
            .collect();
        assert_eq!(kinds, ["three"], "the renamed file is not read again");
        assert_eq!(second.lost_generations, 0);
    }

    #[test]
    fn a_replaced_or_truncated_live_file_restarts_the_whole_session_and_the_replay_equals_a_cold_read()
     {
        let (dir, log) = estate();
        write(
            dir.path(),
            "opencode-s.jsonl.0",
            &[line("old", 1, 1), "junk".to_owned()],
        );
        write(
            dir.path(),
            "opencode-s.jsonl",
            &[line("a", 2, 2), line("b", 3, 3)],
        );
        let first = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        // Truncated in place (same inode, shorter).
        std::fs::write(
            dir.path().join("opencode-s.jsonl"),
            format!("{}\n", line("a", 2, 2)),
        )
        .unwrap();
        let restart = log
            .read_session("opencode", &session(), &first.cursor, u64::MAX)
            .unwrap();
        assert!(restart.restarted && restart.events.is_empty() && !restart.complete);
        assert_eq!(restart.bytes, 0);
        let replay = log
            .read_session("opencode", &session(), &restart.cursor, u64::MAX)
            .unwrap();
        let cold = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        assert_eq!(
            replay.events, cold.events,
            "the archive's lines are replayed with the changed file's"
        );
        assert_eq!(replay.skipped, cold.skipped);
        assert_eq!(
            replay.skipped,
            vec![(0, 2)],
            "the archive's skipped line is still there"
        );
        assert_eq!(replay.lost_generations, cold.lost_generations);
    }

    #[test]
    fn a_replaced_archive_beside_an_unchanged_live_file_restarts_without_counting_a_lost_file() {
        let (dir, log) = estate();
        write(dir.path(), "opencode-s.jsonl.0", &[line("old", 1, 1)]);
        write(dir.path(), "opencode-s.jsonl", &[line("a", 2, 2)]);
        let first = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        let swap = dir.path().join("swap.tmp");
        std::fs::write(&swap, format!("{}\n", line("new", 1, 1))).unwrap();
        std::fs::rename(&swap, dir.path().join("opencode-s.jsonl.0")).unwrap();
        let restart = log
            .read_session("opencode", &session(), &first.cursor, u64::MAX)
            .unwrap();
        assert!(restart.restarted);
        assert_eq!(
            restart.lost_generations, 0,
            "a replaced file is not a vanished one"
        );
    }

    #[test]
    fn an_absent_middle_generation_is_a_hole_and_a_pruned_head_is_not() {
        let (dir, log) = estate();
        write(dir.path(), "opencode-s.jsonl.0", &[line("zero", 1, 1)]);
        write(dir.path(), "opencode-s.jsonl.2", &[line("two", 2, 2)]);
        write(dir.path(), "opencode-s.jsonl", &[line("live", 3, 3)]);
        let holed = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        assert_eq!(
            holed.lost_generations, 1,
            "generation 1 is absent between 0 and 3"
        );
        std::fs::remove_file(dir.path().join("opencode-s.jsonl.0")).unwrap();
        std::fs::write(
            dir.path().join("opencode-s.jsonl.1"),
            format!("{}\n", line("one", 1, 1)),
        )
        .unwrap();
        let (dir2, log2) = estate();
        write(dir2.path(), "opencode-s.jsonl.1", &[line("one", 1, 1)]);
        write(dir2.path(), "opencode-s.jsonl", &[line("live", 3, 3)]);
        let pruned = log2
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        assert_eq!(
            pruned.lost_generations, 0,
            "the oldest archives are pruned from the head"
        );
    }

    #[test]
    fn a_pruned_head_the_cursor_read_counts_as_lost_and_keeps_counting() {
        let (dir, log) = estate();
        write(dir.path(), "opencode-s.jsonl.0", &[line("old", 1, 1)]);
        write(dir.path(), "opencode-s.jsonl.1", &[line("mid", 2, 2)]);
        write(dir.path(), "opencode-s.jsonl", &[line("a", 3, 3)]);
        let first = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        std::fs::remove_file(dir.path().join("opencode-s.jsonl.0")).unwrap();
        let next = log
            .read_session("opencode", &session(), &first.cursor, u64::MAX)
            .unwrap();
        assert!(!next.restarted, "the surviving generations keep their keys");
        assert_eq!(next.lost_generations, 1);
        let later = log
            .read_session("opencode", &session(), &next.cursor, u64::MAX)
            .unwrap();
        assert_eq!(
            later.lost_generations, 1,
            "the count is the cursor's whole, not a delta"
        );
    }

    #[test]
    fn a_deleted_newest_archive_makes_the_live_file_reuse_its_index_and_restarts() {
        let (dir, log) = estate();
        write(dir.path(), "opencode-s.jsonl.0", &[line("old", 1, 1)]);
        write(dir.path(), "opencode-s.jsonl", &[line("a", 2, 2)]);
        let first = log
            .read_session("opencode", &session(), &SessionCursor::default(), u64::MAX)
            .unwrap();
        std::fs::remove_file(dir.path().join("opencode-s.jsonl.0")).unwrap();
        let next = log
            .read_session("opencode", &session(), &first.cursor, u64::MAX)
            .unwrap();
        assert!(
            next.restarted,
            "the live file is now generation 0 and its identity differs"
        );
        assert_eq!(next.lost_generations, 1, "the old content is unrecoverable");
    }
}
