//! Claude Code behind the `HarnessAdapter` seam: its `~/.claude` tree as a slice of the
//! Catalog, its two zero-config corroborating signals, and the hook Integration.
//!
//! Every root is injected. This module never resolves `$HOME`, never assumes `~/.claude`, and
//! never touches a path outside the roots it was handed — which is what lets its tests build a
//! whole fixture tree in a temp directory and what keeps a test run from ever reading the
//! developer's own Claude Code state (PRINCIPLES.md "Testing").
//!
//! # Documented assumptions about Claude Code (researched 2026-08)
//!
//! These are another harness's internals: undocumented, versioned on their own schedule, and
//! expected to drift (Hyrum's Law). Each is written here so that a failure is recognizable as
//! drift rather than as a bug in agentlemancer, and each degrades to a recorded absence rather than
//! to a guess.
//!
//! ```text
//! <claude_home>/
//!   projects/<dashed-cwd>/<session-id>.jsonl   # transcripts — the Catalog
//!   sessions/<pid>.json                        # per-process status — corroboration only
//!   settings.json                              # user config — where the Integration installs
//! ```
//!
//! 1. **A transcript file is a Session.** `projects/<dashed-cwd>/<session-id>.jsonl`, one JSON
//!    object per line. The file stem is the Session's id, verbatim and authoritative: it is
//!    the string `claude --resume` takes, so it is never reconstructed from a line's own
//!    `sessionId` field even when the two disagree.
//! 2. **The folder comes from the transcript, never from the directory name.** Claude Code
//!    names a project directory by replacing the separators in the Session's cwd with `-`,
//!    which is lossy and not invertible: `-Users-u-my-proj` could be `/Users/u/my-proj` or
//!    `/Users/u/my/proj`. This adapter therefore reads the `cwd` field out of the transcript's
//!    own lines and skips a transcript that has none, rather than un-dashing a plausible path
//!    and filing the Card under a folder — and therefore a Crypt — that may not exist
//!    (prime directive: never lie about state).
//! 3. **The title is the transcript's own latest title record — or, absent that, derived from
//!    the first real user prompt.** Claude Code names a Session in a line of its own, one JSON
//!    object like every other line, and re-emits it whenever the name changes. Three record
//!    kinds are read, all of them native (`native_title`), and they do not all rank the same
//!    (ADR-0002 addendum, 2026-08-11):
//!
//!    - `{"type":"ai-title","aiTitle":"…"}` (the name Claude Code generated) and
//!      `{"type":"custom-title","customTitle":"…"}` (the user's own `/rename`) are the **modern**
//!      pair, and among them **the last one in the scanned bytes wins**: the file is append-only,
//!      so a later record is by construction the more current name, which is what makes a
//!      `/rename` beat the `ai-title` written before it.
//!    - `{"type":"summary","summary":"…"}` is **legacy, honoured only in the absence of a modern
//!      record** — wherever it falls. It names a conversation *branch leaf* (it carries a
//!      `leafUuid`), not the Session's current name, and no transcript on the 2026-08 census
//!      machine contained one at all. So a modern record beats it whether it comes before or
//!      after, and among summaries the **first** one read wins — exactly the behaviour legacy
//!      transcripts already had.
//!    - `{"type":"agent-name","agentName":"…"}` is **deliberately ignored**. All 220 such records
//!      on the census machine were immediate echoes of the `ai-title` or `custom-title` record on
//!      the line before, carrying the identical text, so reading it adds nothing — and if Claude
//!      Code ever writes a *subagent's* name under that type, last-wins would quietly rename the
//!      Card after something that is not the Session.
//!
//!    A record whose text is empty or blank states no title and is ignored rather than allowed to
//!    blank out a good earlier one.
//!
//!    **Every title is scrubbed on the way in** (`scrub_title_text`), native and derived alike:
//!    runs of whitespace collapse to single spaces, and control characters and the Unicode format
//!    characters that reorder or hide text are removed — otherwise the text is the harness's own,
//!    verbatim and at full length (only the *derived* fallback is additionally capped). A title
//!    that scrubs down to nothing states no title. This is not cosmetic: a transcript is another
//!    harness's file holding arbitrary agent-written text, and a raw `ESC` byte in it reached a
//!    `Paragraph`-rendered overlay and renamed agentlemancer's own pane via `OSC 0` in a QA pass
//!    (2026-08-11). Another harness's file must never be able to speak escape sequences to our
//!    terminal.
//!
//!    Because the newest records are at the *end* of a file that grows to megabytes, the scan
//!    reads the first `TRANSCRIPT_SCAN_LIMIT_BYTES` **and the last** (`read_prefix`,
//!    `read_suffix`) — the only two places a title can be without reading everything in
//!    between, and enough for both a young Session and an old one. **The middle is never read,
//!    so "last wins" means last *in the windows*, never last in the file**: a title record that
//!    falls between them is not seen at all, and the Card keeps whatever the head last stated —
//!    which, in a transcript past twice the window whose `/rename` landed in that unread middle,
//!    is a name the user has already replaced. That is the price of the bound, and it is stated
//!    here rather than papered over.
//!
//!    Claude Code writes that first record lazily, though — often not at all in a session's
//!    early turns — so a freshly started Session can go a long while with no native title.
//!    Rather than surface the generic folder-name fallback for that whole stretch, this adapter
//!    falls back to a title *derived* from the first genuine user message in the **head**
//!    window: sanitized to one line, control characters stripped, and capped at
//!    `DERIVED_TITLE_MAX_CHARS` (see `first_prompt_title` and `sanitize_prompt_title`).
//!    Slash-command invocations, their `<local-command-stdout>` / `<local-command-caveat>` /
//!    `<system-reminder>` wrapper content, the `isCompactSummary` carry-over a compaction
//!    injects ("This session is being continued from a previous conversation…"), and tool
//!    results riding back in as a user-role message are all recognized as synthetic and skipped
//!    while looking for that first real prompt. This is documented at the call site as a
//!    *derived* title, never confused with a native one — and when neither a title record nor an
//!    extractable prompt exists within the scanned bytes, the title is still empty, never the
//!    folder name, never anything else agentlemancer made up (`SessionListing::title`: "Empty when
//!    the harness stores none — never invented").
//!
//!    Unknown record types stay ignored and unparseable lines stay dropped, here as everywhere:
//!    these are another harness's files, they change under us by design, and none of that is a
//!    reason to crash or to name a Session something it is not.
//!
//!    The same tail window is walked backwards once more for a **refused permission request's
//!    ending** (`refusal_ending`, `ADR-0040`): the user record `[Request interrupted by user for
//!    tool use]` (2.1.303) or `[Request interrupted by user]` (2.1.312) followed by `system`
//!    `turn_duration`, with every non-conversational and sidechain record between them skipped.
//!    It yields `Evidence::RefusalEndedTurn`, a literal reading that `reconcile`'s Rule Tr alone
//!    reads, and only together with the status file's `idle`.
//! 4. **`sessions/<pid>.json` is corroboration only** (ADR-0002 demoted it: the format appeared
//!    between minor versions and may vanish the same way). Read for a `sessionId`, a `status`
//!    and, for `idle` alone, the integer `statusUpdatedAt` (`Evidence::IdleSince`, Rule Tr's
//!    second record); the pid comes from the file name, and the file outliving its process is
//!    the normal case, which is why the pid is `Evidence::Process` — weak, and only liveness in
//!    combination with a `ProcessObservation` for the same pid.
//! 5. **`--resume <session-id>` resumes a Session**, and a bare `claude` starts a fresh one.
//!
//! # Which files this adapter claims
//!
//! Only entries matching the shapes above are *claimed*: `projects/*/*.jsonl` and
//! `sessions/*.json`. A file that does not match — a `README.md`, an editor swap file, a
//! nested directory — is ignored, silently and by design, because agentlemancer never claimed to be
//! able to read it. A file that *does* match and cannot be read is a `SkippedSession` carrying
//! path, expectation, and finding. That line is where "no silent failures" is drawn: the rule
//! is not "report everything in the directory", it is "never drop something you claimed".
//!
//! # The `settings.json` merge — the highest-review-bar code in this crate
//!
//! This is the only place agentlemancer edits a file another harness owns and the user hand-writes.
//! The whole contract (`docs/acceptance/integration.feature`, Fail at Install Time):
//!
//! - **Parsed as `serde_json::Value`, never as a typed struct.** A struct would silently drop
//!   every field this agentlemancer does not know about — including fields a *newer* Claude Code
//!   added — on the first write. Unknown fields, unknown hook events, and unknown keys inside
//!   a hook entry are all carried through untouched.
//! - **Foreign hooks are preserved, not refused.** Another tool's `PreToolUse` hook, or its
//!   entry sitting next to agentlemancer's in the same `Stop` array, is left exactly as it is. The
//!   "something the installer does not recognize" that aborts an install is an unrecognized
//!   *shape* — `hooks` that is not an object, an event whose value is not an array, an entry
//!   that is not an object — never a stranger's content.
//! - **The merge is add-or-replace, per event.** For each event in `HOOK_EVENTS`, the entry
//!   list gains one matcher group holding one command entry whose command is
//!   `hook::command_line`. An entry already recognized as agentlemancer's
//!   (`hook::is_agentlemancer_command`, which matches across binary paths and agentlemancer versions) is
//!   *replaced in place*, preserving its position among the user's other hooks. Two agentlemancer
//!   entries for one event is an `IntegrationError::ConfigUnexpected`: the merge refuses to
//!   guess which one the user meant to keep, and the remedy in the message is to uninstall
//!   first.
//! - **An agentlemancer entry under an event agentlemancer never installs aborts the install.** One
//!   under `PreToolUse` was moved there by hand or by another tool, and it is firing agentlemancer's
//!   reporter on an event agentlemancer does not expect. That is drift, not a stranger's content, so
//!   it is surfaced with the event, the command, and the remedy — uninstall (which sweeps every
//!   event) and install again — rather than merged around and left firing invisibly.
//! - **Idempotence is semantic, not textual.** The merged document is compared against the
//!   *parsed* original, not against the file's bytes: when they are equal the plan holds no
//!   writes at all. So re-installing over a config that already says what agentlemancer would say —
//!   four-space indented, keys in the user's own order, whatever it looks like — reports
//!   "already installed" and rewrites nothing.
//! - **Formatting is not preserved when a write does happen.** The file is re-serialized as
//!   two-space-indented JSON with a trailing newline, and `serde_json`'s object key order is
//!   alphabetical, so a written file may have its keys reordered and its whitespace
//!   normalized. Every byte of that is shown in the `PlannedWrite` before the user confirms,
//!   so nothing is hidden — but it is a real cost, and the alternative (turning on
//!   `serde_json`'s `preserve_order` feature, which pulls in `indexmap`) is a dependency
//!   decision left to a human (Boring Tech First).
//! - **Uninstall removes exactly what install wrote**: every entry `is_agentlemancer_command`
//!   recognizes, plus the matcher group, event array, and `hooks` object that *this uninstall*
//!   emptied by removing one — and nothing else. Emptiness alone is never the trigger: a
//!   user's own `"Stop": []` or empty matcher group was not written by install, so it survives
//!   untouched even while agentlemancer's entries are removed from other events in the same file. A
//!   file holding no agentlemancer entry is not rewritten at all, so uninstalling something that was
//!   never installed cannot reformat a user's config.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::ReadDir;
use std::io::{self, Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agentlemancer_core::domain::{
    CardId, HarnessKind, SessionId, SessionListing, SkippedSession, Timestamp,
};
use agentlemancer_core::lineage::{LineageCandidate, LineageFacts, Presence};
use agentlemancer_core::options_end;
use agentlemancer_core::ports::{
    ActivityHint, Argv, Evidence, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan,
    IntegrationError, Pid, PromptRefusal, RenameError, SessionSignal, SignalSource, SummonPrompt,
};
use serde_json::{Map, Value};

use crate::{briefly, describe_shape, hook, mtime_millis};

mod ledger;
pub use ledger::ClaudeLedgerReader;

/// The directory under `claude_home` holding one folder of transcripts per project.
pub const TRANSCRIPTS_DIR_NAME: &str = "projects";

/// The directory under `claude_home` holding one status file per running Claude Code process.
pub const STATUS_DIR_NAME: &str = "sessions";

/// The user's Claude Code settings file, under `claude_home` — where the Integration installs.
pub const SETTINGS_FILE_NAME: &str = "settings.json";

/// The extension of a transcript file; its stem is the Session id.
pub const TRANSCRIPT_EXTENSION: &str = "jsonl";

/// The extension of a per-process status file; its stem is the pid.
pub const STATUS_EXTENSION: &str = "json";

/// The harness to exec for Summon and Resurrect — a bare name, never a stored path, so a user
/// who upgrades or relocates Claude Code needs no action from agentlemancer.
///
/// Resolved by the **login shell** every spawn runs through (`ADR-0010`,
/// `agentlemancer_system::login_shell`), not by whatever `PATH` the mux server inherited: a
/// Dock-launched `WezTerm` carries launchd's bare default, which `~/.local/bin` — where Claude
/// Code installs — is not in. A user who wants no resolution at all names the path themselves
/// with `[programs] claude` ([`ClaudeCode::with_program`]).
pub const CLAUDE_BIN: &str = "claude";

/// The flag that resumes a Session by id.
pub const RESUME_FLAG: &str = "--resume";

/// The top-level key in `settings.json` under which hook configuration lives.
pub const HOOKS_KEY: &str = "hooks";

/// The key naming the command entries inside one matcher group.
pub const GROUP_HOOKS_KEY: &str = "hooks";

/// The key holding a hook entry's kind; agentlemancer only ever writes `command` entries.
pub const ENTRY_TYPE_KEY: &str = "type";

/// The value of `ENTRY_TYPE_KEY` for the only kind of entry agentlemancer writes or recognizes.
pub const ENTRY_TYPE_COMMAND: &str = "command";

/// The key holding a command entry's shell command line.
pub const ENTRY_COMMAND_KEY: &str = "command";

/// The key on a *matcher group* naming which tools its entries fire for.
///
/// Written by agentlemancer for the events [`matcher_for`] names; absent on every other group it
/// writes, which is Claude Code's own spelling of "every invocation of this event".
pub const ENTRY_MATCHER_KEY: &str = "matcher";

/// The tool whose use *is* a state: Claude Code's questionnaire (ADR-0006).
///
/// The matcher `PreToolUse` is installed with, and the same string
/// `agentlemancer_core::events_fold::ASK_USER_QUESTION_TOOL` compares an event's `tool` against —
/// the settings file and the fold have to agree about it, and both sides say so.
pub const ASK_USER_QUESTION_MATCHER: &str = "AskUserQuestion";

/// The matcher `PostToolUse` is installed with: every tool except `WebFetch` and `WebSearch`.
///
/// Measured on Claude Code 2.1.312 (Arc 21 desk capture D5, O11/O12): a `PostToolUse` hook that
/// matches a tool keeps Claude Code from moving that tool's running call to the background — the
/// user's "send now" on a loading `WebFetch` then **cancels** the fetch and aborts the turn instead
/// of detaching it. Only `WebFetch` and `WebSearch` can detach, so the heartbeat keeps every other
/// tool and leaves those two alone (prime directive: the observer must not change what it
/// observes). Claude Code evaluates the matcher as a regular expression over the tool name.
pub const POST_TOOL_USE_MATCHER: &str = "^(?!WebFetch$|WebSearch$).*";

/// The events whose agentlemancer entry earlier versions installed with **no** matcher and this
/// version narrows ([`matcher_for`]): an install finds the old shape — a group holding agentlemancer's
/// entry alone, with no matcher key — and sets the matcher on it in place, because that whole group
/// is agentlemancer's own writing. Any other shape is refused as for every matched event.
const NARROWED_SINCE_UNMATCHED: [&str; 1] = ["PostToolUse"];

/// The hook events the Integration installs a reporter for.
///
/// ONE-WAY DOOR by consequence (ADR-0002): these names are written into users' settings and
/// keep firing forever. Add-only — a later agentlemancer may install a reporter for more events; an
/// event is never renamed here, and dropping one means uninstalling it, not forgetting it.
///
/// Why the first five: `SessionStart` and `SessionEnd` bracket a Session's life (identity, cwd,
/// pane), `UserPromptSubmit` and `Stop` bracket a turn (Busy → Idle), and `Notification`
/// distinguishes one of the ways Waiting happens — the state that summons a human — from Busy.
///
/// Why the last three (ADR-0006, verified against Claude Code's own docs on 2026-08-09):
/// `Notification` fires for a closed set of `notification_type`s that includes neither the
/// **questionnaire** (`AskUserQuestion`, which fires no `Notification` at all) nor **plan
/// approval** (which fires `PermissionRequest`), so two of the three ways a Session waits for a
/// human were unobservable. `PermissionRequest` closes the second. `PreToolUse`, matched on
/// `AskUserQuestion` ([`matcher_for`]), closes the first. And `PostToolUse` fires per tool call,
/// which is the only **heartbeat** in the set: without it a working Session's newest signal was
/// exactly as old as its task.
pub const HOOK_EVENTS: [&str; 8] = [
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "SessionEnd",
    "Notification",
    "PostToolUse",
    "PreToolUse",
    "PermissionRequest",
];

/// The tool-name matcher agentlemancer installs `event`'s hook entry under, or `None` for an event it
/// installs unmatched (every invocation).
///
/// A matcher is a **narrowing installed into the user's own session**, so it is spent only where
/// the narrowed event carries a meaning agentlemancer would otherwise have to filter out afterwards,
/// or where firing at all would change the session: an unmatched `PreToolUse` would double the
/// reporter's invocation rate inside a live agent session for a signal the fold discards (prime
/// directive — the cheapest hook is the one that never runs), and an unmatched `PostToolUse`
/// keeps `WebFetch` and `WebSearch` from detaching ([`POST_TOOL_USE_MATCHER`]).
///
/// It is a narrowing and never a guarantee: the fold still classifies on the event's own `tool`
/// field, positively, so a hand-edited config that drops the matcher degrades to liveness-only
/// noise rather than to a fabricated `Waiting`.
#[must_use]
pub fn matcher_for(event: &str) -> Option<&'static str> {
    match event {
        "PreToolUse" => Some(ASK_USER_QUESTION_MATCHER),
        "PostToolUse" => Some(POST_TOOL_USE_MATCHER),
        _ => None,
    }
}

/// How much of a transcript is read at each end while looking for the Session's `cwd` and title.
///
/// A bound, not a guess: transcripts grow to megabytes and `observe` runs every tick, so the scan
/// reads this much from the head and, for a longer file, this much again from the tail
/// (`read_prefix`, `read_suffix`) — never the middle. The honest consequences are documented
/// rather than hidden, and there are two:
///
/// - A Session whose `cwd` appears only past the head is *skipped*, not filed under a folder
///   guessed from somewhere else.
/// - A title record that falls between the two windows **is never read**. It does not merely lose
///   to a later one — it is not seen, so the Card keeps whatever the head last stated, which in a
///   transcript renamed in that unread middle is a name the user has already replaced. The scan
///   promises the newest title *in the windows it reads*, and nothing about the middle.
pub const TRANSCRIPT_SCAN_LIMIT_BYTES: u64 = 64 * 1024;

/// Claude Code behind the Adapter seam.
///
/// Cheap to construct and safe to share across the shell's threads.
///
/// **Amended 2026-08-11 (`ADR-0012`).** This used to say "caches nothing, and opens every file
/// fresh on each `observe`". It now carries a `TranscriptCache`, because **Lineage** resolution
/// needs a bounded substring scan of a candidate predecessor's whole file and a transcript grows
/// to megabytes. The promise the old sentence was making is kept by the cache's key rather than by
/// re-reading: every entry is stamped with the file's length **and** mtime, so a file that has
/// changed in any way an append can change it misses the cache and is read again. An append-only
/// file that has not changed cannot change its answer, which is the whole of the argument.
#[derive(Debug, Clone)]
pub struct ClaudeCode {
    /// The root of Claude Code's own state — `~/.claude` in production, a temp tree in tests.
    claude_home: PathBuf,
    /// The agentlemancer binary the installed hook command line invokes. Recorded as given: an
    /// absolute path in production, because the hook must resolve without depending on the
    /// `PATH` an agent session happens to have.
    agentlemancer_bin: PathBuf,
    /// The event-log root the reporter appends to, pinned into the hook command line (see
    /// `crate::hook` for why it travels there rather than being re-derived).
    events_root: PathBuf,
    /// What Summon and Resurrect exec, when the user named it themselves
    /// (`[programs] claude` in `config.toml`, `ADR-0010`). `None` — the default — is
    /// [`CLAUDE_BIN`], resolved by the login shell every spawn runs through.
    harness: Option<String>,
    /// What has already been read out of transcript files that have not changed since
    /// ([`TranscriptCache`]).
    ///
    /// Shared between **clones** on purpose: the shell clones this adapter across its threads, and
    /// the clones must not each pay for the same megabyte or hold two answers about one file. That
    /// is genuine shared ownership rather than a lifetime escape hatch (PRINCIPLES "Ownership
    /// before cleverness").
    ///
    /// It is *not* a process-wide cache, and nothing here pretends otherwise: every
    /// [`ClaudeCode::new`] builds its own, so two independently constructed adapters over one
    /// `claude_home` hold two caches. That costs a re-read and nothing else — an entry is keyed on
    /// bytes that have not changed, so two caches over one file cannot disagree about it, they can
    /// only both be right. Today there is one adapter per process anyway.
    cache: Arc<Mutex<TranscriptCache>>,
}

impl ClaudeCode {
    /// An adapter reading `claude_home`, whose Integration invokes `agentlemancer_bin` and reports
    /// into `events_root`.
    ///
    /// Pure: nothing is read, created, or validated here. A `claude_home` that does not exist
    /// is a perfectly valid adapter whose `observe` reports `HarnessReach::Absent` — "Claude
    /// Code is not installed" is an answer, not an error, and it must not be decided at
    /// construction time when it can change while agentlemancer runs.
    #[must_use]
    pub fn new(claude_home: PathBuf, agentlemancer_bin: PathBuf, events_root: PathBuf) -> Self {
        Self {
            claude_home,
            agentlemancer_bin,
            events_root,
            harness: None,
            cache: Arc::new(Mutex::new(TranscriptCache::default())),
        }
    }

    /// Execs `harness` for Summon and Resurrect instead of a bare [`CLAUDE_BIN`] — the
    /// `[programs] claude` config override (`ADR-0010`).
    ///
    /// Takes the spelling **verbatim** and validates nothing: `agentlemancer::config` has already
    /// refused anything that is not an absolute path, at startup, where a typo is worth stopping
    /// for (Fail at Install Time). Whether that path still exists is discovered when it is
    /// exec'd, and reported as the spawn's own failure rather than as a staler answer here.
    ///
    /// The override changes only *which* harness is exec'd, never *how*: the spawn still runs
    /// through the login shell (`agentlemancer_system::login_shell`), so an agent started from a
    /// configured path still gets the environment the user's own panes have.
    #[must_use]
    pub fn with_program(self, harness: String) -> Self {
        Self {
            harness: Some(harness),
            ..self
        }
    }

    /// The spelling Summon and Resurrect exec: the `[programs] claude` override, or
    /// [`CLAUDE_BIN`] for the login shell to resolve.
    #[must_use]
    pub fn harness_spelling(&self) -> String {
        self.harness
            .clone()
            .unwrap_or_else(|| CLAUDE_BIN.to_owned())
    }

    /// The transcript root, `<claude_home>/projects` — the store `HarnessReach` describes.
    #[must_use]
    pub fn transcripts_root(&self) -> PathBuf {
        self.claude_home.join(TRANSCRIPTS_DIR_NAME)
    }

    /// The status-file root, `<claude_home>/sessions`.
    ///
    /// Corroboration only: its absence is *not* a `HarnessReach` — a Claude Code with no
    /// running process has no status files, which says nothing about the Catalog.
    #[must_use]
    pub fn status_root(&self) -> PathBuf {
        self.claude_home.join(STATUS_DIR_NAME)
    }

    /// The settings file the Integration installs into, `<claude_home>/settings.json`.
    #[must_use]
    pub fn settings_path(&self) -> PathBuf {
        self.claude_home.join(SETTINGS_FILE_NAME)
    }

    /// The exact command line this adapter would install into `settings.json`, or `None` when
    /// either injected path is not valid UTF-8 and therefore cannot be written into JSON.
    ///
    /// Public so the CLI can show it and tests can pin it without rebuilding the string —
    /// there is one owner of this text (`crate::hook`), and this is the accessor to it.
    #[must_use]
    pub fn hook_command(&self) -> Option<String> {
        hook::command_line(
            &self.agentlemancer_bin,
            HarnessKind::ClaudeCode,
            &self.events_root,
        )
    }
}

impl HarnessAdapter for ClaudeCode {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }

    /// Scans `<claude_home>/projects` for Sessions and `<claude_home>/sessions` for
    /// corroborating signals.
    ///
    /// Contract beyond the trait's:
    /// - `reach` describes `transcripts_root` and nothing else: `Absent` when it is not there
    ///   (Claude Code is not installed, or has never run), `Unreadable` when it exists but
    ///   cannot be listed, `Read` otherwise — including when individual entries under it
    ///   failed, which is what `skipped` is for.
    /// - One `SessionListing` per readable `projects/*/*.jsonl`, with `id` from the file stem,
    ///   `folder` from the transcript's own `cwd`, `title` from its summary line or empty, and
    ///   `last_active` from the file's mtime.
    /// - One `SignalSource::Transcript` signal per listed Session carrying `Evidence::Touched`
    ///   stamped with that same mtime — the file was touched, and nothing more is claimed.
    /// - For each readable `sessions/*.json`: a `SignalSource::StatusFile` signal carrying
    ///   `Evidence::Process` for the pid in the file name, and a second one carrying
    ///   `Evidence::Activity` for its `status` field — `busy` maps to `ActivityHint::Working`
    ///   and every other value to `ActivityHint::Unrecognized` holding it verbatim, so a
    ///   status this agentlemancer has not been taught is visible instead of being mapped to a
    ///   plausible state. Both are stamped with the status file's mtime. A file saying `idle`
    ///   whose `statusUpdatedAt` is an integer adds a third, `Evidence::IdleSince` for that pid,
    ///   stamped with `statusUpdatedAt` (`ADR-0040`).
    /// - One more `SignalSource::Transcript` signal, `Evidence::RefusalEndedTurn`, for a
    ///   transcript whose newest records are a refused permission request's ending, stamped with
    ///   the marker record's own timestamp (`ADR-0040`).
    /// - Signals appear in read order and may contradict each other; weighing them is
    ///   `reconcile`'s, never this adapter's.
    fn observe(&self, now: Timestamp) -> HarnessObservation {
        let harness = self.harness();
        let transcripts_root = self.transcripts_root();

        let mut scans = Vec::new();
        let mut skipped = Vec::new();
        let reach = observe_transcripts(
            &transcripts_root,
            harness,
            &self.cache,
            &mut scans,
            &mut skipped,
        );
        let lineage = lineage_facts(&scans, &self.cache);
        // Only a pass that actually listed `projects/` knows which files are gone
        // ([`TranscriptCache::evict`]).
        let listed = match &reach {
            HarnessReach::Read => true,
            HarnessReach::Absent { .. } | HarnessReach::Unreadable { .. } => false,
        };
        if listed && let Ok(mut guard) = self.cache.lock() {
            let seen: Vec<PathBuf> = scans.iter().map(|scan| scan.path.clone()).collect();
            guard.evict(&seen);
        }
        // The transcript's refusal ending (`ADR-0040`), stamped by the marker record itself and
        // read by `reconcile`'s Rule Tr alone.
        let refusals: Vec<SessionSignal> = scans
            .iter()
            .filter_map(|scan| {
                scan.refused_at.map(|at| SessionSignal {
                    session: scan.listing.id.session.clone(),
                    source: SignalSource::Transcript,
                    observed_at: Some(at),
                    evidence: Evidence::RefusalEndedTurn,
                })
            })
            .collect();
        let sessions: Vec<SessionListing> = scans.into_iter().map(|scan| scan.listing).collect();

        let mut signals: Vec<SessionSignal> = sessions
            .iter()
            .map(|listing| SessionSignal {
                session: listing.id.session.clone(),
                source: SignalSource::Transcript,
                observed_at: listing.last_active,
                evidence: Evidence::Touched,
            })
            .chain(refusals)
            .collect();

        observe_status_files(&self.status_root(), harness, &mut signals, &mut skipped);

        HarnessObservation {
            harness,
            at: now,
            reach,
            sessions,
            signals,
            skipped,
            lineage,
            non_sessions: Vec::new(),
        }
    }

    /// `claude --resume <session-id>` — or `<configured path> --resume <session-id>` when
    /// `[programs] claude` names one ([`Self::harness_spelling`]).
    fn resume_argv(&self, session: &SessionId) -> Argv {
        Argv::new(
            self.harness_spelling(),
            vec![RESUME_FLAG.to_owned(), session.as_str().to_owned()],
        )
    }

    /// A bare `claude` ([`Self::harness_spelling`]), or — with a prompt — `claude -- <prompt>`:
    /// the prompt as one argument after the `--` that ends Claude Code's options (measured, C1:
    /// a leading dash and flag-shaped prose are its literal first message in this form; a leading
    /// `/` runs that slash command or skill and an `@path` attaches that file; a prompt that is
    /// exactly one of its command names runs that command, which [`prompt_refusal`] refuses at
    /// the check). The new Session's id is minted by Claude Code and learned from a later
    /// observation pass.
    fn summon_argv(&self, prompt: Option<&SummonPrompt>) -> Argv {
        let args = prompt.map_or_else(Vec::new, |prompt| {
            vec![
                options_end::TERMINATOR.to_owned(),
                prompt.as_str().to_owned(),
            ]
        });
        Argv::new(self.harness_spelling(), args)
    }

    /// Always `None`, and **on purpose rather than for want of a flag** (`ADR-0002`'s 2026-08-09
    /// addendum).
    ///
    /// `claude --resume <id>` does put a session id on the command line — [`resume_argv`] writes
    /// exactly that — so the parse would be as easy as opencode's. What makes it wrong is what
    /// Claude Code does with it: **a resumed Session forks a new id**. The process running that
    /// command line belongs to the *successor*; the id in its argv names the **predecessor**,
    /// which genuinely ended.
    ///
    /// Reading it would therefore hand a live process's liveness — and, through Rule V's C-tty, a
    /// pane link — to the Card of a Session that is over, and it would do so *permanently*, for as
    /// long as the successor runs. That is the immortal-`Idle` lie `core::reconcile`'s Rule L2
    /// lapse was written to remove, arriving through a new door: a Card reporting *working* or
    /// *finished* about a Session that ended, on evidence belonging to its heir.
    ///
    /// Nothing is lost by declining: Claude Code's own store names a pid (`Evidence::Process`),
    /// so Rule L1 and Rule V's C-tty already have the strong path for this harness — which is
    /// exactly what opencode lacks and why the channel exists at all.
    ///
    /// A dated, verifiable assumption (Working Practices — other programs' internals are
    /// re-verified, not remembered). If a future Claude Code prints the *successor's* id in its
    /// own argv, or gains a resume that does not fork, this becomes a two-line change here and
    /// nothing else moves.
    ///
    /// [`resume_argv`]: Self::resume_argv
    fn session_in_argv(&self, _args: &str) -> Option<SessionId> {
        None
    }

    /// Always `RenameError::Unsupported`.
    ///
    /// Claude Code has no way to retitle a Session that already exists: its own naming
    /// happens at start time (a `-n`-style title on the next invocation, which belongs to
    /// Resurrect, not to rename) and its transcript is an append-only log agentlemancer must never
    /// edit — rewriting another harness's session data is precisely the harm the prime
    /// directive forbids. The user's local alias applies regardless and is never blocked by
    /// this.
    ///
    /// `Unsupported`, not `RenameError::NotYetImplemented`: the distinction those two variants
    /// draw is *where the missing capability lives*, and for Claude Code it is in the harness —
    /// there is no interface to write through, so no future agentlemancer wave changes this answer.
    /// `NotYetImplemented` is the honest variant only where the harness does offer a rename that
    /// agentlemancer has not wired up yet, which is opencode's case, not this one.
    fn rename_session(&self, session: &SessionId, title: &str) -> Result<(), RenameError> {
        let _ = (session, title);
        Err(RenameError::Unsupported {
            harness: self.harness(),
        })
    }

    /// Reads `settings.json`, merges one hook entry per [`HOOK_EVENTS`] event into a
    /// `serde_json::Value` copy of it, and returns the resulting whole-file write — writing nothing.
    ///
    /// The merge contract is the module docs; the failure modes are below. Every one of them
    /// leaves the file byte-for-byte unchanged, because nothing is written by this call at all.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnparseable` when the file is not UTF-8 or not JSON, and
    /// `ConfigUnexpected` when it is JSON of a shape the merge will not edit: a non-object
    /// document, a `hooks` that is not an object, an event whose value is not an array, an
    /// entry that is not an object, a command entry whose `command` is not a string, two
    /// agentlemancer entries for one event, or an agentlemancer entry under an event outside
    /// `HOOK_EVENTS`. Also `ConfigUnexpected` when an injected path is not valid UTF-8 and
    /// therefore cannot be written into a JSON string (`ClaudeCode::hook_command` returning
    /// `None`). `Io` when the file could not be read.
    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError> {
        let path = self.settings_path();
        let before = crate::install::read_existing(&path)?;

        let mut root: Value = match &before {
            None => Value::Object(Map::new()),
            Some(text) => {
                serde_json::from_str(text).map_err(|error| IntegrationError::ConfigUnparseable {
                    path: path.clone(),
                    expected: "a JSON object".to_owned(),
                    found: briefly(&error.to_string()),
                })?
            }
        };
        // The baseline for semantic idempotence: the user's config exactly as parsed, before a
        // single key is touched. Comparing the merged document against *this* — rather than
        // against the file's bytes — is what keeps a re-install from rewriting a config that
        // already says what agentlemancer would say, only formatted differently.
        let original = root.clone();

        let Some(root_obj) = root.as_object_mut() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: "a JSON object at the top level".to_owned(),
                found: briefly(&describe_shape(&root)),
            });
        };

        let Some(command) = self.hook_command() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: "a UTF-8 agentlemancer binary path and events root".to_owned(),
                found: "a path that is not valid UTF-8".to_owned(),
            });
        };

        let hooks_value = root_obj
            .entry(HOOKS_KEY.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let Some(hooks_obj) = hooks_value.as_object_mut() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: format!("`{HOOKS_KEY}` to be a JSON object"),
                found: briefly(&describe_shape(hooks_value)),
            });
        };

        refuse_foreign_event_entries(hooks_obj, self.harness(), &path)?;

        for event in HOOK_EVENTS {
            merge_event(hooks_obj, event, &command, self.harness(), &path)?;
        }

        // Semantic idempotence (module docs): the merged document says exactly what the user's
        // config already said, so there is nothing to install and nothing to reformat. Only
        // reachable when there *was* a config — a fresh install always adds `HOOK_EVENTS`.
        if before.is_some() && root == original {
            return Ok(InstallPlan {
                harness: self.harness(),
                writes: Vec::new(),
            });
        }

        let after = match serde_json::to_string_pretty(&root) {
            Ok(text) => format!("{text}\n"),
            Err(error) => {
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.clone(),
                    expected: "the merged configuration to serialize as JSON".to_owned(),
                    found: briefly(&error.to_string()),
                });
            }
        };

        Ok(InstallPlan {
            harness: self.harness(),
            writes: crate::install::planned_write(&path, before, after)
                .into_iter()
                .collect(),
        })
    }

    /// Applies a plan from `plan_integration_install` through the shared write machinery
    /// (`crate::install::apply`): harness checked, every write classified against disk, then —
    /// only if all are clean — the write itself, atomically.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ProgramMismatch`, `PlanStale` (nothing written — re-run install),
    /// `ConfigUnparseable`, or `Io`, exactly as `crate::install::apply` reports them.
    fn apply_integration(&self, plan: &InstallPlan) -> Result<(), IntegrationError> {
        crate::install::apply(plan, self.harness())
    }

    /// Removes every agentlemancer hook entry from `settings.json`, and the containers left empty
    /// by their removal, leaving everything else exactly as it was.
    ///
    /// Idempotent in the strongest sense available: a file with no agentlemancer entry is not
    /// rewritten at all, so an uninstall that has nothing to do cannot even reformat the
    /// user's config. A missing settings file is success.
    ///
    /// Unlike install, uninstall does not refuse a shape it does not recognize — leaving a
    /// hook firing forever because a neighbouring key looked odd would be the worse failure.
    /// It walks defensively instead: anything it does not recognize is stepped over and left
    /// untouched. The two exceptions are a file that is not UTF-8 or not JSON, and a `hooks`
    /// value that is not an object, where there is no way to remove anything without
    /// rewriting what it cannot read.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnparseable` when the file is not UTF-8 or not JSON;
    /// `ConfigUnexpected` when `hooks` is present but not an object; `Io` when the file could
    /// not be read or written. Nothing is written on any of them.
    fn uninstall_integration(&self) -> Result<(), IntegrationError> {
        let path = self.settings_path();
        let Some(before) = crate::install::read_existing(&path)? else {
            return Ok(());
        };

        let mut root: Value =
            serde_json::from_str(&before).map_err(|error| IntegrationError::ConfigUnparseable {
                path: path.clone(),
                expected: "a JSON object".to_owned(),
                found: briefly(&error.to_string()),
            })?;

        let Some(root_obj) = root.as_object_mut() else {
            // Nothing that looks like a `hooks` object can live at this shape; there is
            // nothing to remove.
            return Ok(());
        };

        let Some(hooks_value) = root_obj.get_mut(HOOKS_KEY) else {
            return Ok(());
        };

        let Some(hooks_obj) = hooks_value.as_object_mut() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: format!("`{HOOKS_KEY}` to be a JSON object"),
                found: briefly(&describe_shape(hooks_value)),
            });
        };

        let changed = remove_agentlemancer_entries(hooks_obj, self.harness());
        let hooks_emptied = hooks_obj.is_empty();
        if !changed {
            // Nothing of agentlemancer's was in here. The file is not rewritten at all — not even to
            // tidy a `hooks` object the user left empty themselves.
            return Ok(());
        }
        if hooks_emptied {
            root_obj.remove(HOOKS_KEY);
        }

        let after = match serde_json::to_string_pretty(&root) {
            Ok(text) => format!("{text}\n"),
            Err(error) => {
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.clone(),
                    expected: "the edited configuration to serialize as JSON".to_owned(),
                    found: briefly(&error.to_string()),
                });
            }
        };

        crate::install::write_atomically(&path, &after)
    }
}

/// The name Claude Code gives the project directory for `folder`.
///
/// Lossy and **not invertible** — that is the whole point of exposing it: it exists so a test
/// can build a fixture tree the way Claude Code would, and so the rule is written down once.
/// Nothing in `observe` uses it to recover a folder; a Session's folder comes from its
/// transcript's own `cwd` (see the module docs, assumption 2).
///
/// *Documented assumption, researched 2026-08*: every path separator and `.` becomes `-`.
#[must_use]
pub fn project_dir_name(folder: &Path) -> String {
    folder
        .to_string_lossy()
        .chars()
        .map(|character| match character {
            '/' | '.' => '-',
            other => other,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// observe: transcripts (`projects/*/*.jsonl`)
// ---------------------------------------------------------------------------------------

/// Determines `HarnessReach` for `transcripts_root` and, when it is readable, scans every
/// `projects/*/*.jsonl` into `scans`/`skipped`.
///
/// The single place that decides `Absent` vs `Unreadable` vs `Read` (module docs, assumption
/// 1): a missing root is Claude Code never having run, a root that cannot be listed is a
/// degradation that must not blank the Catalog, and everything else is a positive `Read` even
/// when individual entries under it failed.
fn observe_transcripts(
    transcripts_root: &Path,
    harness: HarnessKind,
    cache: &Mutex<TranscriptCache>,
    scans: &mut Vec<TranscriptScan>,
    skipped: &mut Vec<SkippedSession>,
) -> HarnessReach {
    match std::fs::metadata(transcripts_root) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => HarnessReach::Absent {
            path: transcripts_root.to_path_buf(),
        },
        Err(error) => HarnessReach::Unreadable {
            path: transcripts_root.to_path_buf(),
            expected: "a readable `projects` directory".to_owned(),
            found: briefly(&error.to_string()),
        },
        Ok(metadata) if !metadata.is_dir() => HarnessReach::Unreadable {
            path: transcripts_root.to_path_buf(),
            expected: "`projects` to be a directory".to_owned(),
            found: "a non-directory entry".to_owned(),
        },
        Ok(_) => match std::fs::read_dir(transcripts_root) {
            Ok(project_dirs) => {
                scan_projects(project_dirs, harness, cache, scans, skipped);
                HarnessReach::Read
            }
            Err(error) => HarnessReach::Unreadable {
                path: transcripts_root.to_path_buf(),
                expected: "a listable `projects` directory".to_owned(),
                found: briefly(&error.to_string()),
            },
        },
    }
}

/// Walks every project directory directly under `projects/`, claiming only the `*.jsonl`
/// files sitting directly inside each one — never recursing further and never a directory
/// entry that is not itself a directory (module docs: "which files this adapter claims").
///
/// Subagent transcripts live one level deeper, in `<project>/<session-uuid>/subagents/`, and are
/// therefore never claimed here and never were: they are not Sessions a human resumes, and they
/// are not copied on a fork either, so they take no part in a **Lineage** (`ADR-0012`).
fn scan_projects(
    project_dirs: ReadDir,
    harness: HarnessKind,
    cache: &Mutex<TranscriptCache>,
    scans: &mut Vec<TranscriptScan>,
    skipped: &mut Vec<SkippedSession>,
) {
    let mut dirs: Vec<PathBuf> = project_dirs
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        paths.sort();

        for path in paths {
            if !path.is_file() {
                continue;
            }
            if path.extension().and_then(OsStr::to_str) != Some(TRANSCRIPT_EXTENSION) {
                continue;
            }
            match cached_scan(&path, harness, cache) {
                Ok(scan) => scans.push(scan),
                Err(skip) => skipped.push(skip),
            }
        }
    }
}

/// One transcript file, read once: the `SessionListing` the Catalog shows, the three cheap facts
/// **Lineage** resolution needs (`ADR-0012`), and whether the file ends with a refusal
/// (`ADR-0040`).
///
/// The lineage facts cost nothing extra — all three come out of the same head and tail windows
/// the title and folder are already read from, and none of them requires parsing the middle.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TranscriptScan {
    /// Where the file is, so a candidate predecessor's id can be resolved to a file to search.
    path: PathBuf,
    /// The Catalog entry.
    listing: SessionListing,
    /// The uuid of the **first** uuid-bearing record in the head window — which, because the head
    /// window starts at byte 0, is genuinely the file's first. `None` when no record in the window
    /// carries one, which makes every lineage question about this file unprovable rather than
    /// answered "no".
    first_uuid: Option<String>,
    /// The uuid of the **last** uuid-bearing record in the scanned bytes — the tail window when
    /// there is one, otherwise the head, which for a file inside one window *is* the whole file.
    ///
    /// `None` for the one shape that has neither: a file whose single line is longer than the
    /// window, where `read_suffix` honestly yields nothing.
    last_uuid: Option<String>,
    /// Every **other** Session id this file's opening records stamp on themselves — the
    /// `snake_case` `session_id` a fork-with-copy leaves on the records it copied.
    ///
    /// A **candidate generator and nothing else**: `/clear` stamps the old id on a file that
    /// shares no history at all, and a cross-session injection plants one mid-file. Each of these
    /// is confirmed or refuted by uuid overlap before it links anything (`agentlemancer_core::lineage`).
    named_predecessors: Vec<String>,
    /// The marker record's own stamp when the newest conversational records are a refused
    /// permission request's ending ([`refusal_ending`]); `None` for every other ending.
    refused_at: Option<Timestamp>,
}

/// A file's identity for cache purposes: length **and** mtime.
///
/// Both, not either. A transcript is appended to constantly, so the length moves on almost every
/// write; an editor or a rewrite could leave the length identical while the content changed, and
/// the mtime catches that. `None` for an mtime the platform would not give — which simply makes
/// the stamp weaker, never absent, because a stamp that could not be read must not compare equal
/// to one that could.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FileStamp {
    len: u64,
    mtime: Option<i64>,
}

/// What bounded scans of **one file at one stamp** established, needle by needle.
///
/// Keyed by what was actually read, which is the whole of its correctness. A probe reads one
/// candidate predecessor looking for one 36-character needle and learns exactly that: whether
/// *that* uuid is in *those* bytes. It learns nothing about any other needle, so no other needle
/// may be answered from it — a cache entry that claimed otherwise would be inventing a link, and a
/// link is the one thing this module must never invent (`ADR-0012`: proven or absent).
///
/// The predecessor's bytes are the stable half of a lineage probe and the successor's are the
/// moving one — a live successor appends a new last uuid every second — so keying on the file that
/// does *not* move is what makes the memoization work at all: the first-uuid answer, which is the
/// expensive one, survives every append to the successor.
#[derive(Debug)]
struct ProbedFile {
    /// The exact bytes [`Self::needles`] describes. A stamp that moved replaces the whole entry
    /// rather than adding to it: those are different bytes, and nothing learned about the old ones
    /// carries over.
    stamp: FileStamp,
    /// needle → what a scan of these bytes found. One entry per uuid ever asked about.
    needles: HashMap<String, Presence>,
    /// Whether some scan of these bytes reached true end of file.
    ///
    /// The provenance of every [`Presence::Absent`] above: only a read that reached the end may
    /// say "it is not in there", so an entry with this `false` holds no `Absent` at all. Recorded
    /// rather than re-derived because a later scan of the same bytes that gave up at the cap must
    /// not be able to quietly downgrade what an earlier complete one proved.
    scanned_to_end: bool,
}

impl ProbedFile {
    /// An entry that has learned nothing yet about the bytes `stamp` describes.
    fn empty(stamp: FileStamp) -> Self {
        Self {
            stamp,
            needles: HashMap::new(),
            scanned_to_end: false,
        }
    }

    /// Files one needle's answer, forgetting the whole entry first if it has grown past
    /// [`MAX_PROBED_NEEDLES`].
    ///
    /// The bound is needed because one of the two needles is genuinely new every tick: a live
    /// successor appends a record, so its *last* uuid is one nobody will ever ask about again,
    /// and those would otherwise pile up for as long as the predecessor sits still. Forgetting
    /// everything rather than evicting the oldest keeps this a few lines instead of a policy —
    /// the one answer worth keeping, the first uuid, is simply re-found by the next pass's scan.
    /// Correctness is untouched either way: a forgotten answer is re-read, never guessed.
    fn learn(&mut self, needle: &str, presence: Presence) {
        if self.needles.len() >= MAX_PROBED_NEEDLES {
            self.needles.clear();
        }
        self.needles.insert(needle.to_owned(), presence);
    }
}

/// How many needles one file's [`ProbedFile`] holds before it is forgotten wholesale.
///
/// Sized for the shape it exists for — a handful of candidates, one stable first uuid each, plus
/// one throwaway last uuid per tick — so a pair that sits untouched pays one extra scan roughly
/// every [`MAX_PROBED_NEEDLES`] ticks instead of one every tick, with a fixed ceiling on what the
/// map can hold.
const MAX_PROBED_NEEDLES: usize = 64;

/// What this adapter has already read out of files that have not changed since.
///
/// Correct because a transcript is **append-only**: an entry keyed on a file's exact length and
/// mtime describes bytes that are still there and still say the same thing. Anything else — a
/// rewrite, a truncation, a reap and a re-create at the same path — moves the stamp and misses.
///
/// Bounded by the tree it describes: [`TranscriptCache::evict`] drops every entry whose file was
/// not seen in the pass that just ran, so a reaped transcript takes its cache entries with it and
/// the map can never outgrow the Catalog.
#[derive(Debug, Default)]
struct TranscriptCache {
    /// One entry per readable transcript.
    scans: HashMap<PathBuf, (FileStamp, TranscriptScan)>,
    /// One entry per file that has been searched for a uuid — the expensive half.
    probes: HashMap<PathBuf, ProbedFile>,
}

impl TranscriptCache {
    /// Drops every entry about a file this pass did not see. Called once per `observe`, and only
    /// when that pass actually listed the transcript root — a pass that could not list it saw no
    /// files at all, and treating "we could not look" as "they are all gone" would throw away
    /// every memoized megabyte over one transient `read_dir` failure (cost, never correctness:
    /// re-reading the files would give the same answers).
    fn evict(&mut self, seen: &[PathBuf]) {
        let live: std::collections::HashSet<&PathBuf> = seen.iter().collect();
        self.scans.retain(|path, _| live.contains(path));
        self.probes.retain(|path, _| live.contains(path));
    }
}

/// How many records at the head of a transcript are read for a foreign `session_id`.
///
/// A fork-with-copy puts the copied records at the very start of the successor, so the predecessor's
/// id — if it is stated at all — is stated here. Bounding the search is not merely an
/// optimization: the injected-id trap on the probe machine planted one foreign `session_id`
/// *mid-file*, and a search that read the whole file would generate that candidate too. It would
/// be refuted by uuid overlap, but the cheapest refutation is the one never run.
pub(crate) const LINEAGE_CANDIDATE_RECORDS: usize = 32;

/// How many bytes of a candidate predecessor a containment probe will read before it gives up.
///
/// A bound, and the honest kind: past it the probe answers [`Presence::Undetermined`] for whatever
/// it has not found, which links nothing (`agentlemancer_core::lineage`: proven or absent, never
/// guessed). 32 MiB comfortably covers the largest transcript on the 2026-08-11 probe machine
/// (12 MB), and the scan runs **only when a candidate exists** — rare — and only once per
/// (uuid, candidate contents) pair thereafter ([`ProbedFile`]).
///
/// This is deliberately *not* the head-plus-tail window the title scan uses. The successor's first
/// uuid is copied from the predecessor's last compact-window start, and in the real observed pair
/// it sat at predecessor lines 232-1041 — squarely in the middle. Confirming from the windows alone would
/// have missed the one link this whole module exists to find.
const LINEAGE_SCAN_LIMIT_BYTES: u64 = 32 * 1024 * 1024;

/// The read size of one containment-probe chunk. Consecutive chunks overlap by one needle's
/// length minus one, so a uuid straddling a boundary is still found.
const LINEAGE_SCAN_CHUNK_BYTES: usize = 64 * 1024;

/// [`read_transcript`], served from [`TranscriptCache`] when the file's length and mtime are
/// unchanged since the last pass.
fn cached_scan(
    path: &Path,
    harness: HarnessKind,
    cache: &Mutex<TranscriptCache>,
) -> Result<TranscriptScan, SkippedSession> {
    let metadata = std::fs::metadata(path).map_err(|error| SkippedSession {
        harness,
        path: path.to_path_buf(),
        expected: "a readable transcript file".to_owned(),
        found: briefly(&error.to_string()),
    })?;
    let stamp = FileStamp {
        len: metadata.len(),
        mtime: mtime_millis(&metadata).map(Timestamp::as_millis),
    };

    // A poisoned lock is not a reason to fail an observation: the cache is an optimization, and
    // the honest fallback is to read the file (No Silent Failures — nothing is fabricated, the
    // work is simply done again).
    if let Ok(guard) = cache.lock()
        && let Some((cached_stamp, scan)) = guard.scans.get(path)
        && *cached_stamp == stamp
    {
        return Ok(scan.clone());
    }

    let scan = read_transcript(path, &metadata, harness)?;
    if let Ok(mut guard) = cache.lock() {
        guard
            .scans
            .insert(path.to_path_buf(), (stamp, scan.clone()));
    }
    Ok(scan)
}

/// Reads one claimed transcript's head — and, when the file is longer than the scan window, its
/// tail as well — and turns it into a [`TranscriptScan`], or a `SkippedSession` naming exactly what
/// went wrong (module docs, assumptions 1-3).
///
/// - The **id** is the file stem.
/// - The **folder** is the first `cwd` field found in a parseable line of the *head*, and only
///   the head: a Session's `cwd` is stated in its opening lines, and reading it from a sliding
///   tail window would make the answer depend on how long the conversation has since grown.
/// - The **title** is the *last* **modern** title record in the scanned bytes — head first, then
///   tail, which is later — recognized by [`native_title`]. Last wins because the file is
///   append-only and Claude Code re-emits the record whenever the name changes, so the last one is
///   the current name. A **legacy** `summary` is the fallback used only when neither window held a
///   modern record at all, and the *first* summary read wins (module docs, assumption 3): it names
///   a branch leaf, so a later one is not a newer name for the Session.
/// - Absent any native title, the title is *derived* from the first genuine user prompt in the
///   **head** ([`first_prompt_title`]), for the same reason the `cwd` is: a derived title read out
///   of a sliding window would change as the file grew, and a Card's name jumping around is its
///   own kind of dishonesty.
/// - The **lineage facts** — first uuid, last uuid, and the foreign `session_id`s the opening
///   records name — come out of the same two windows and cost no extra read (`ADR-0012`).
///
/// A transcript that never states a `cwd` — whether because it is garbage, empty, or simply
/// silent about it — is skipped rather than filed under a folder un-dashed from the directory
/// name (never a guess).
fn read_transcript(
    path: &Path,
    metadata: &std::fs::Metadata,
    harness: HarnessKind,
) -> Result<TranscriptScan, SkippedSession> {
    let unreadable = |error: &io::Error| SkippedSession {
        harness,
        path: path.to_path_buf(),
        expected: "a readable transcript file".to_owned(),
        found: briefly(&error.to_string()),
    };

    let text =
        read_prefix(path, TRANSCRIPT_SCAN_LIMIT_BYTES).map_err(|error| unreadable(&error))?;
    // Only when the file is longer than one window is there anything the head did not already
    // show; below that, head and tail would be the same bytes read twice.
    let tail = if metadata.len() > TRANSCRIPT_SCAN_LIMIT_BYTES {
        Some(read_suffix(path, TRANSCRIPT_SCAN_LIMIT_BYTES).map_err(|error| unreadable(&error))?)
    } else {
        None
    };

    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut folder: Option<PathBuf> = None;
    let mut titles = TitleStanding::default();
    let mut derived_title: Option<String> = None;
    let mut first_uuid: Option<String> = None;
    let mut last_uuid: Option<String> = None;
    let mut named_predecessors: Vec<String> = Vec::new();

    for (index, value) in records(&text).enumerate() {
        if folder.is_none()
            && let Some(cwd) = value.get("cwd").and_then(Value::as_str)
        {
            folder = Some(PathBuf::from(cwd));
        }
        titles.note(&value);
        if derived_title.is_none() {
            derived_title = first_prompt_title(&value);
        }
        if let Some(uuid) = record_uuid(&value) {
            if first_uuid.is_none() {
                first_uuid = Some(uuid.clone());
            }
            last_uuid = Some(uuid);
        }
        if index < LINEAGE_CANDIDATE_RECORDS
            && let Some(named) = named_predecessor(&value, &stem)
            && !named_predecessors.contains(&named)
        {
            named_predecessors.push(named);
        }
    }

    // The tail is *later* than the head, so a modern title found here supersedes one found
    // above — and nothing else is harvested from it (see this function's doc comment), which is
    // why these lines are prefiltered down to the ones that could be title records at all.
    for value in tail.iter().flat_map(|tail| title_records(tail)) {
        titles.note(&value);
    }
    // The last uuid, though, is exactly what the tail is for: it is the one fact whose answer is
    // at the *end* of an append-only file — so the tail is walked backwards and stops at the first
    // answer, which is the same record the old forward walk ended on, found without parsing the
    // hundreds of lines before it.
    if let Some(found) = tail.as_deref().and_then(last_record_uuid) {
        last_uuid = Some(found);
    }
    // The ending is the newest bytes, so it is read from the tail — or, for a file inside one
    // window, from the head, which then is the whole file.
    let refused_at = refusal_ending(tail.as_deref().unwrap_or(&text));

    // A native title always wins; the derived title is strictly the last resort before the UI's
    // own folder-name fallback (module docs, assumption 3).
    let native = titles.resolve();
    let title_is_derived = native.is_none() && derived_title.is_some();
    let title = native.or(derived_title).unwrap_or_default();

    let Some(folder) = folder else {
        let found = if text.trim().is_empty() {
            "<empty file>".to_owned()
        } else {
            briefly(&text)
        };
        return Err(SkippedSession {
            harness,
            path: path.to_path_buf(),
            expected: "a session line carrying a string `cwd` field".to_owned(),
            found,
        });
    };

    Ok(TranscriptScan {
        path: path.to_path_buf(),
        listing: SessionListing {
            id: CardId {
                harness,
                session: SessionId::new(stem),
            },
            title,
            title_is_derived,
            folder,
            last_active: mtime_millis(metadata),
        },
        first_uuid,
        last_uuid,
        named_predecessors,
        refused_at,
    })
}

/// The names of Claude Code's own commands — the 21 of the installed 2.1.312's `claude --help`
/// "Commands:" section. A Summon prompt that is **exactly** one of them runs that command even
/// after `--` instead of starting a session (measured, C1: `update` starts a real self-update).
pub const CLAUDE_COMMAND_NAMES: [&str; 21] = [
    "agents",
    "attach",
    "auth",
    "auto-mode",
    "doctor",
    "gateway",
    "import",
    "install",
    "logs",
    "mcp",
    "plugin",
    "plugins",
    "purge",
    "respawn",
    "rm",
    "setup-token",
    "stop",
    "kill",
    "ultrareview",
    "update",
    "upgrade",
];

/// Why Claude Code cannot start with `prompt` as its literal first message: the **whole** prompt
/// equals, byte for byte, one of [`CLAUDE_COMMAND_NAMES`]. `update please` and `mcp list` are
/// literal (measured, C1); every other prompt — a leading `-`, a leading `/` (which runs that
/// slash command or skill), an `@path` (which attaches that file) — reaches Claude Code as typed.
#[must_use]
pub fn prompt_refusal(prompt: &str) -> Option<PromptRefusal> {
    CLAUDE_COMMAND_NAMES
        .contains(&prompt)
        .then_some(PromptRefusal::CommandName)
}

/// The two whole texts Claude Code writes as a `user` record when the operator dismisses a
/// permission request (Esc, or "No"): 2.1.303 wrote `[Request interrupted by user for tool use]`
/// (measured, `docs/captures/2026-10-20-claude-2.1.303-*`) and 2.1.312 the bare `[Request
/// interrupted by user]` (C7 cc2F6). Whole-text equality only: a prefix, a suffix, a trailing
/// full stop or a quotation is no marker. One user act, one reading (`ADR-0040`).
const REFUSAL_MARKERS: [&str; 2] = [
    "[Request interrupted by user for tool use]",
    "[Request interrupted by user]",
];

/// The stamp of a refused permission request's ending, when `text`'s newest conversational
/// records are exactly that ending (`ADR-0040`), or `None`.
///
/// Walks the lines **backwards**. Every record whose `type` is not `user`, `assistant` or
/// `system` (`last-prompt`, `mode`, `attachment`, `api-request*`, `queue-operation`, any future
/// kind) is skipped, and so is every sidechain record. The first conversational record must be
/// `system` with `subtype` `turn_duration`, and the next must be `user` whose content is exactly
/// one text block equal to one of [`REFUSAL_MARKERS`]; its own `timestamp` stamps the answer. Any other
/// shape — a newer prompt, a normal `stop_hook_summary` end, an API error's end, a marker with no
/// `turn_duration` after it, another text — answers `None`, and so does a line that does not parse
/// (a record cut mid-write, or a window that starts inside one): the walk never steps over bytes
/// it cannot read.
fn refusal_ending(text: &str) -> Option<Timestamp> {
    let mut turn_ended = false;
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).ok()?;
        let kind = value.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("user" | "assistant" | "system"))
            || value.get("isSidechain").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        if !turn_ended {
            if kind == Some("system")
                && value.get("subtype").and_then(Value::as_str) == Some("turn_duration")
            {
                turn_ended = true;
                continue;
            }
            return None;
        }
        if kind != Some("user") || !is_refusal_marker(&value) {
            return None;
        }
        return value
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(Timestamp::parse_utc);
    }
    None
}

/// Whether a `user` record's `message.content` is exactly one text block whose whole text is one
/// of [`REFUSAL_MARKERS`].
fn is_refusal_marker(record: &Value) -> bool {
    let Some([block]) = record
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
    else {
        return false;
    };
    block.get("type").and_then(Value::as_str) == Some("text")
        && block
            .get("text")
            .and_then(Value::as_str)
            .is_some_and(|text| REFUSAL_MARKERS.contains(&text))
}

/// One record's own `uuid`, when it states a non-empty string one **of the right shape**
/// ([`is_uuid_shaped`]).
///
/// **The `sessionId` and `session_id` fields are both left alone here.** This reads the
/// one field a fork-with-copy does *not* rewrite, which is the entire reason the predicate rests
/// on it (`ADR-0012`).
fn record_uuid(line: &Value) -> Option<String> {
    stated_text(line, "uuid").filter(|uuid| is_uuid_shaped(uuid))
}

/// The last uuid-bearing record's uuid in `text`, found by walking the lines **backwards**.
///
/// The answer is the last one either way — the file is append-only and a later record's uuid
/// supersedes an earlier one — so walking from the end and stopping at the first hit is the same
/// answer for one parse instead of one per line. The substring prefilter is the same trick
/// [`title_records`] uses: a line that does not even contain the field name cannot state one, and
/// a line that contains it only because a message quoted it costs exactly one parse and then
/// states no uuid of the right shape.
fn last_record_uuid(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .filter(|line| line.contains(UUID_FIELD_MARKER))
        .find_map(|line| {
            let value = serde_json::from_str::<Value>(line.trim()).ok()?;
            record_uuid(&value)
        })
}

/// The `uuid` field name as a plain substring — the cheap test a line must pass before
/// [`last_record_uuid`] spends a JSON parse on it.
const UUID_FIELD_MARKER: &str = "\"uuid\"";

/// The number of characters a Claude Code record uuid has.
const RECORD_UUID_CHARS: usize = 36;

/// Whether `text` has the *shape* of a record uuid: exactly [`RECORD_UUID_CHARS`] characters, each
/// a hex digit or a dash.
///
/// A shape check and deliberately not a parse — `ADR-0012` treats a uuid as an opaque
/// 36-character string, and this module has no business ruling on version or variant bits of
/// another harness's identifiers. What it does have business refusing is a *needle that would
/// match anything*: the confirmation probe is a substring search, so a record stating
/// `"uuid":"a"` would be found inside essentially every transcript on the machine and forge a
/// [`agentlemancer_core::lineage::Continuation::Confirmed`] out of nothing.
///
/// A uuid of an unrecognized shape is therefore treated as an **absent fact** rather than a
/// usable one: the scan records no uuid, every lineage question about that file is
/// [`Presence::Undetermined`], and it links nothing — this module's one failure direction.
fn is_uuid_shaped(text: &str) -> bool {
    text.len() == RECORD_UUID_CHARS
        && text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

// ---------------------------------------------------------------------------------------
// Lineage: candidate confirmation (`ADR-0012`)
// ---------------------------------------------------------------------------------------

/// Turns this pass's scans into the [`LineageFacts`] `agentlemancer_core::lineage` resolves.
///
/// Nothing here decides anything. For each Session that named a predecessor:
///
/// - a named id with a transcript in *this* pass becomes a [`LineageCandidate`] carrying the two
///   [`Presence`] answers a bounded scan of that file found;
/// - a named id with **no** transcript sets `rooted_here` — the normal case, because Claude Code
///   reaps old transcripts, and never an error;
/// - a Session with no first or last uuid of its own asks nothing at all, because there is nothing
///   to look for and "not found" would be a claim the read did not support.
fn lineage_facts(scans: &[TranscriptScan], cache: &Mutex<TranscriptCache>) -> Vec<LineageFacts> {
    let by_session: HashMap<&str, &TranscriptScan> = scans
        .iter()
        .map(|scan| (scan.listing.id.session.as_str(), scan))
        .collect();

    scans
        .iter()
        .map(|scan| {
            let mut candidates = Vec::new();
            let mut rooted_here = false;
            for named in &scan.named_predecessors {
                let Some(predecessor) = by_session.get(named.as_str()) else {
                    rooted_here = true;
                    continue;
                };
                if predecessor.path == scan.path {
                    continue;
                }
                let (first_uuid, last_uuid) = probe_predecessor(scan, predecessor, cache);
                candidates.push(LineageCandidate {
                    predecessor: predecessor.listing.id.clone(),
                    first_uuid,
                    last_uuid,
                });
            }
            LineageFacts {
                id: scan.listing.id.clone(),
                candidates,
                rooted_here,
            }
        })
        .collect()
}

/// Whether `successor`'s first and last uuids are in `predecessor`'s file — the two byte-level
/// answers the predicate is applied to, memoized **per needle** against the predecessor's exact
/// bytes ([`ProbedFile`]).
///
/// Per needle, and not per pair, because the two files change at different rates. A live successor
/// gains a record — and therefore a new last uuid — every few seconds, while the predecessor it
/// forked from typically never changes again. Asking the question as "is *this* uuid in *those*
/// bytes" means the first-uuid answer, which is the one that decides the link, is found once and
/// then held for as long as the predecessor sits still; only the moving needle is ever searched
/// for again. A verdict keyed on both files' stamps instead would miss on every tick and re-read
/// megabytes for an answer it already had.
///
/// It is also the honest key. An answer describes the needle that was searched for, so that is
/// what it is filed under; nothing here can serve an answer computed for a uuid the successor has
/// since replaced.
fn probe_predecessor(
    successor: &TranscriptScan,
    predecessor: &TranscriptScan,
    cache: &Mutex<TranscriptCache>,
) -> (Presence, Presence) {
    let (Some(first), Some(last)) = (successor.first_uuid.as_ref(), successor.last_uuid.as_ref())
    else {
        // Nothing to look for. Saying `Undetermined` rather than `Absent` is the whole rule: an
        // unasked question has no answer.
        return (Presence::Undetermined, Presence::Undetermined);
    };
    let Some(stamp) = stamp_of(&predecessor.path) else {
        return (Presence::Undetermined, Presence::Undetermined);
    };

    // A poisoned lock degrades to doing the work again, never to a fabricated answer.
    let (mut first_answer, mut last_answer) = (None, None);
    if let Ok(guard) = cache.lock()
        && let Some(probed) = guard.probes.get(&predecessor.path)
        && probed.stamp == stamp
    {
        first_answer = probed.needles.get(first.as_str()).copied();
        last_answer = probed.needles.get(last.as_str()).copied();
    }
    if let (Some(first_answer), Some(last_answer)) = (first_answer, last_answer) {
        return (first_answer, last_answer);
    }

    // One pass for whatever is still unknown — at most the two needles, and a file whose single
    // record is both first and last is asked about once.
    let mut wanted: Vec<&str> = Vec::new();
    if first_answer.is_none() {
        wanted.push(first.as_str());
    }
    if last_answer.is_none() && last != first {
        wanted.push(last.as_str());
    }
    let outcome = search_for_uuids(&predecessor.path, &wanted, stamp.len);

    if let Ok(mut guard) = cache.lock() {
        let entry = guard
            .probes
            .entry(predecessor.path.clone())
            .or_insert_with(|| ProbedFile::empty(stamp));
        if entry.stamp != stamp {
            *entry = ProbedFile::empty(stamp);
        }
        for (needle, presence) in wanted.iter().zip(&outcome.answers) {
            entry.learn(needle, *presence);
        }
        entry.scanned_to_end |= outcome.reached_end;
    }

    let answered = |needle: &str, known: Option<Presence>| -> Presence {
        known.unwrap_or_else(|| {
            wanted
                .iter()
                .position(|asked| *asked == needle)
                .and_then(|index| outcome.answers.get(index).copied())
                .unwrap_or(Presence::Undetermined)
        })
    };
    (
        answered(first.as_str(), first_answer),
        answered(last.as_str(), last_answer),
    )
}

/// A file's [`FileStamp`], or `None` when its metadata cannot be read at all.
fn stamp_of(path: &Path) -> Option<FileStamp> {
    let metadata = std::fs::metadata(path).ok()?;
    Some(FileStamp {
        len: metadata.len(),
        mtime: mtime_millis(&metadata).map(Timestamp::as_millis),
    })
}

/// What one call to [`search_for_uuids`] established.
struct ScanOutcome {
    /// One [`Presence`] per needle, in the order they were asked about.
    answers: Vec<Presence>,
    /// Whether the read reached the true end of the file — every byte the stamp promised, and then
    /// end of file. The only condition under which an unfound needle may be called
    /// [`Presence::Absent`].
    reached_end: bool,
}

/// One bounded, single-pass substring search of `path` for `needles`.
///
/// A **substring** search, deliberately, and not a parse: a uuid is a 36-character opaque string
/// and finding it anywhere in the bytes is exactly the question ("does this file hold that
/// record"). Parsing megabytes of another harness's JSON to ask a string question would cost
/// orders of magnitude more and could fail on a line agentlemancer has no business understanding.
///
/// Chunks overlap by one needle's length minus one, so a uuid split across a chunk boundary is
/// still found. The read stops at [`LINEAGE_SCAN_LIMIT_BYTES`], at end of file, or as soon as
/// every needle is found; whatever was not found by then is [`Presence::Absent`] if the file ended
/// and [`Presence::Undetermined`] if the cap did — the difference between "it is not there" and
/// "we stopped looking", which is the difference between a refutation and a shrug.
///
/// `expected_len` is the length the caller's stamp promised, and it is what makes a **short read**
/// honest: a file that shrank under the scan (a truncation, a reap-and-recreate) ends early with
/// fewer bytes than that, and calling that end of file would let a partial read refute a link. It
/// answers [`Presence::Undetermined`] instead — the same shrug the cap gets, for the same reason.
///
/// An unreadable file answers [`Presence::Undetermined`] for every needle. It is another harness's
/// file and it may be reaped mid-pass; that is not an error, and it is certainly not evidence.
fn search_for_uuids(path: &Path, needles: &[&str], expected_len: u64) -> ScanOutcome {
    let undetermined = || ScanOutcome {
        answers: vec![Presence::Undetermined; needles.len()],
        reached_end: false,
    };
    let Ok(mut file) = std::fs::File::open(path) else {
        return undetermined();
    };
    let overlap = needles
        .iter()
        .map(|needle| needle.len())
        .max()
        .unwrap_or_default()
        .saturating_sub(1);
    let mut found = vec![false; needles.len()];
    let mut carry: Vec<u8> = Vec::new();
    let mut read_total: u64 = 0;
    let mut chunk = vec![0_u8; LINEAGE_SCAN_CHUNK_BYTES];
    let mut hit_end = false;

    while read_total < LINEAGE_SCAN_LIMIT_BYTES && !found.iter().all(|found| *found) {
        let read = match file.read(&mut chunk) {
            Ok(0) => {
                hit_end = true;
                break;
            }
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        read_total = read_total.saturating_add(read as u64);
        let mut haystack = std::mem::take(&mut carry);
        haystack.extend_from_slice(&chunk[..read]);
        for (needle, found) in needles.iter().zip(found.iter_mut()) {
            if !*found {
                *found = contains_slice(&haystack, needle.as_bytes());
            }
        }
        let keep = haystack.len().min(overlap);
        carry = haystack[haystack.len() - keep..].to_vec();
    }

    // Only a read that reached the end of the file, having seen every byte the file was stamped
    // as holding, may say "not in there". A cap, an I/O error, or a file that shrank under the
    // scan says `Undetermined` instead, and `Undetermined` links nothing.
    let reached_end = hit_end && read_total >= expected_len;
    let unfound = if reached_end {
        Presence::Absent
    } else {
        Presence::Undetermined
    };
    ScanOutcome {
        answers: found
            .into_iter()
            .map(|found| if found { Presence::Present } else { unfound })
            .collect(),
        reached_end,
    }
}

/// Whether `needle` occurs in `haystack`. Naive, and deliberately so: the needle is 36 bytes and
/// the chunks are 64 KiB, so this is memory-bandwidth bound either way and a clever search would
/// buy nothing but a place for an off-by-one to hide.
fn contains_slice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// The first `limit_bytes` of `path`, decoded permissively: another harness's file is input
/// that may not be valid UTF-8, and a byte that is not is never a reason to fail the whole
/// scan (invalid sequences become the Unicode replacement character).
///
/// The window's own trailing line is usually cut in half, and — unlike [`read_suffix`]'s leading
/// one — needs no explicit drop: a truncated JSON object has lost its closing brace and cannot
/// parse, and a truncated bare scalar carries neither a `type` nor a `cwd` field for anything
/// here to read. The cut end of a head window is silent by construction, not by trust.
fn read_prefix(path: &Path, limit_bytes: u64) -> io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut buffer = Vec::new();
    file.take(limit_bytes).read_to_end(&mut buffer)?;
    Ok(String::from_utf8_lossy(&buffer).into_owned())
}

/// The last `limit_bytes` of `path`, decoded as permissively as `read_prefix` and cut back to
/// **whole lines**.
///
/// A byte offset into a JSONL file lands wherever it lands, which is usually the middle of a
/// line, so the window's first line is dropped: half a record is not a record, and — worse than
/// unparseable — half a record can still parse as perfectly valid JSON of some *other* shape,
/// which is exactly how a fabricated title would get in. The cut is therefore never trusted, and
/// the drop is unconditional rather than "when it fails to parse".
///
/// Dropping a *whole* line that merely happened to start on the boundary would be a real loss, so
/// the read starts one byte early when there is one: if that byte is the newline ending the
/// previous line, the drop consumes just it and the window's own first line survives intact.
///
/// **The drop is tied to that backed-up byte, not to the window's nominal start.** When backing
/// up would run past the beginning of the file, the read simply begins at byte 0 — which opens a
/// line by definition — and nothing is dropped at all. That is exactly the file one byte longer
/// than the window, where the window starts at byte 1: seeking to 0 and still dropping would
/// throw away a whole valid first line while the doc above promised it survives.
///
/// A file with no newline inside the window at all — one line longer than the window — yields an
/// empty string: there is no complete record in there to read, and saying so is the honest answer.
fn read_suffix(path: &Path, limit_bytes: u64) -> io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let length = file.metadata()?.len();
    let start = length.saturating_sub(limit_bytes);
    let begin = start.saturating_sub(1);

    file.seek(io::SeekFrom::Start(begin))?;
    let mut buffer = Vec::new();
    file.take(limit_bytes.saturating_add(start - begin))
        .read_to_end(&mut buffer)?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    if begin == 0 {
        // Byte 0 opens a line, so nothing here is partial and nothing is dropped.
        return Ok(text);
    }
    Ok(text
        .split_once('\n')
        .map_or_else(String::new, |(_, rest)| rest.to_owned()))
}

/// Every line of a scanned window that is a JSON value, in the order the file states them.
///
/// Blank lines and lines that do not parse are dropped, silently and by design: a transcript is
/// another harness's file, it is appended to while this runs, and one line agentlemancer cannot read is
/// never a reason to fail the whole scan — or to crash (module docs). The tail window's own first
/// line is already gone before this sees it (`read_suffix`).
fn records(text: &str) -> impl Iterator<Item = Value> {
    text.lines().filter_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return None;
        }
        serde_json::from_str::<Value>(trimmed).ok()
    })
}

/// Every line of a scanned window that *could* be a title record, parsed — the tail window's own
/// iterator, since a title is the only thing harvested from there.
///
/// The prefilter is the point: a tail window is 64 KiB of somebody else's conversation, every
/// tick, and handing all of it to a JSON parser to find the handful of lines that name the
/// Session is work nobody asked for. A line holding none of [`TITLE_RECORD_MARKERS`] cannot be a
/// record [`native_title`] recognizes, so it is skipped before it is parsed. A line that holds one
/// only because a *message* mentioned it is a false positive that costs exactly what today
/// costs — one parse — and then states no title, so the filter is a speed-up and never a rule.
///
/// Blank and unparseable lines are dropped exactly as in [`records`], and for the same reasons.
fn title_records(text: &str) -> impl Iterator<Item = Value> {
    text.lines().filter_map(|line| {
        if !TITLE_RECORD_MARKERS
            .iter()
            .any(|marker| line.contains(marker))
        {
            return None;
        }
        serde_json::from_str::<Value>(line.trim()).ok()
    })
}

/// The `type` values [`native_title`] recognizes, as plain substrings — the cheap test a line must
/// pass before [`title_records`] spends a JSON parse on it.
///
/// Kept next to the match it mirrors: a record kind added there and forgotten here would be
/// invisible in the tail window, which is exactly where the current names live.
const TITLE_RECORD_MARKERS: [&str; 3] = ["ai-title", "custom-title", "summary"];

// ---------------------------------------------------------------------------------------
// Title text: the one scrubber every title — native or derived — passes through
// ---------------------------------------------------------------------------------------

/// The title scrubber, reached in its home in the pure core.
///
/// It lived here until `ADR-0017` (R6), which is where it belonged while a Claude Code transcript
/// was the only text that needed it. The armed banner is the second caller, so the rule moved to
/// `agentlemancer_core::domain` — where its own `is_title_text` companion went with it — and this
/// module reaches it like everybody else. One scrubber, one home. The name is unchanged, so every
/// call site below and every test that pins this adapter's behaviour reads exactly as it did.
use agentlemancer_core::domain::scrub_title_text;

/// The native title one already-parsed transcript line states, and which kind of record said it —
/// or `None` when the line states none.
///
/// The record kinds Claude Code names a Session with (module docs, assumption 3), each a `type`
/// field paired with its own text field:
///
/// | `type` | text field | standing |
/// | --- | --- | --- |
/// | `ai-title` | `aiTitle` | modern: the name Claude Code generated |
/// | `custom-title` | `customTitle` | modern: the name the user gave it with `/rename` |
/// | `summary` | `summary` | legacy: a branch leaf's name, honoured only absent both of the above |
///
/// `agent-name` is **not** in the table on purpose (module docs, assumption 3, and ADR-0002's
/// 2026-08-11 addendum): observed only as an immediate echo of the record before it, so it adds
/// nothing, and a subagent's name arriving under it would rename the wrong thing.
///
/// Both standings are **native**: they are the owning harness's own words for the Session, never
/// agentlemancer's, so a title from either leaves `SessionListing::title_is_derived` false.
///
/// A record whose text is empty or nothing but whitespace states no title and is treated as
/// though it were not there — it never clobbers a good earlier one, because "the name was blanked"
/// is not something Claude Code has ever been observed to mean by it, and showing a Card as
/// suddenly nameless on the strength of a guess would be the lie this adapter exists to avoid.
/// The text is stored [scrubbed](scrub_title_text) — whitespace collapsed, control and
/// text-reordering format characters removed, trimmed — and otherwise verbatim, at full length.
fn native_title(line: &Value) -> Option<NativeTitle> {
    match line.get("type").and_then(Value::as_str)? {
        "ai-title" => stated_text(line, "aiTitle").map(NativeTitle::Modern),
        "custom-title" => stated_text(line, "customTitle").map(NativeTitle::Modern),
        "summary" => stated_text(line, "summary").map(NativeTitle::Legacy),
        _ => None,
    }
}

/// The Session a record names in its `snake_case` `session_id` when that is not `stem`'s own: the
/// Catalog's Lineage candidate generator, which the ledger reader's fork rule shares so both read
/// one definition of "names another Session".
pub(crate) fn named_predecessor(record: &Value, stem: &str) -> Option<String> {
    stated_text(record, "session_id").filter(|named| named != stem)
}

/// One title record's text, [scrubbed](scrub_title_text), or `None` when the field is absent, not
/// a string, or states nothing once scrubbed.
fn stated_text(line: &Value, field: &str) -> Option<String> {
    scrub_title_text(line.get(field).and_then(Value::as_str)?)
}

/// A title record's standing — which is what decides precedence, so it travels with the text
/// rather than being re-derived from it.
enum NativeTitle {
    /// `ai-title` or `custom-title`: what current Claude Code writes when the name changes.
    /// Later beats earlier.
    Modern(String),
    /// `summary`: the legacy record, naming a conversation branch leaf rather than the Session.
    /// Used only when no modern record was found in either window, and then the first one read.
    Legacy(String),
}

/// What the scan knows about a transcript's native title so far — the two standings kept apart,
/// because they resolve by opposite rules.
///
/// `Default` is the honest starting point: nothing read yet says nothing about the name.
#[derive(Default)]
struct TitleStanding {
    /// The last modern record seen, across both windows in the order they are read.
    modern: Option<String>,
    /// The first legacy `summary` seen, and never replaced by a later one.
    legacy: Option<String>,
}

impl TitleStanding {
    /// Folds one already-parsed line in, keeping the last modern record and the first legacy one.
    fn note(&mut self, line: &Value) {
        match native_title(line) {
            Some(NativeTitle::Modern(text)) => self.modern = Some(text),
            // The first summary read is the one kept: a later one is another branch's leaf, not a
            // newer name for the Session.
            Some(NativeTitle::Legacy(text)) if self.legacy.is_none() => self.legacy = Some(text),
            Some(NativeTitle::Legacy(_)) | None => {}
        }
    }

    /// The native title, or `None` when no record stated one: a modern record wherever it fell
    /// beats a legacy `summary` wherever *it* fell (module docs, assumption 3).
    fn resolve(self) -> Option<String> {
        self.modern.or(self.legacy)
    }
}

// ---------------------------------------------------------------------------------------
// The derived-title fallback (module docs, assumption 3)
// ---------------------------------------------------------------------------------------

/// The maximum length, in `char`s, of a title `sanitize_prompt_title` derives from a user
/// prompt — long enough to be recognizable on a card, short enough not to dominate one.
/// Chosen, not measured; revisit if a real card layout disagrees.
pub const DERIVED_TITLE_MAX_CHARS: usize = 60;

/// Whether one already-parsed transcript line is a genuine user prompt worth deriving a title
/// from, and if so, that title — sanitized and capped — or `None` when the line is not a
/// `"type":"user"` line at all, is Claude Code's own synthetic wrapper around a slash command, is
/// the boilerplate a compaction injects, is a tool result riding back in as a user-role message,
/// or carries no extractable text.
///
/// **This produces a *derived* title, never a native one.** It exists only because Claude Code
/// writes its own title lazily (module docs, assumption 3): the caller uses this solely as the
/// fallback tried after every native title record comes up empty, and only ever on the
/// transcript's own words — never inventing text that is not there.
fn first_prompt_title(line: &Value) -> Option<String> {
    if line.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    // A subagent turn (`Task`-tool sidechain) or a line Claude Code itself marked meta is not
    // the top-level user's own prompt.
    if line.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if line.get("isMeta").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    // A compacted session opens with Claude Code's own "This session is being continued from a
    // previous conversation…" carry-over, written as an ordinary user line and marked with this
    // flag. It is the harness talking to itself about the *previous* conversation, so titling a
    // Card with it names every compacted Session the same wrong thing.
    if line.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
        return None;
    }

    let content = line
        .get("message")
        .and_then(|message| message.get("content"))?;
    let prompt = prompt_text(content)?;
    if is_synthetic_prompt(&prompt) {
        return None;
    }

    sanitize_prompt_title(&prompt)
}

/// The first plain-text form of a user message's `content` field: the string itself in the
/// older shape, or the first `"type":"text"` block's `text` field in the array-of-blocks shape
/// newer transcripts use. `None` for content with no text at all — a content array holding only
/// `tool_result`/image blocks, or a shape this adapter does not recognize.
fn prompt_text(content: &Value) -> Option<String> {
    match content {
        Value::String(text) => Some(text.clone()),
        Value::Array(blocks) => blocks.iter().find_map(|block| {
            if block.get("type").and_then(Value::as_str) != Some("text") {
                return None;
            }
            block.get("text").and_then(Value::as_str).map(str::to_owned)
        }),
        _ => None,
    }
}

/// Whether a prompt's raw text is one of Claude Code's own synthetic wrappers rather than
/// something the user typed: a slash-command invocation, its caveat, or its stdout, and a
/// system reminder — each identified by the literal tag Claude Code opens it with (module docs
/// research, 2026-08). These ride in as ordinary `"type":"user"` lines, so `isMeta` alone does
/// not catch every one of them; the tag does.
fn is_synthetic_prompt(text: &str) -> bool {
    const SYNTHETIC_PREFIXES: [&str; 5] = [
        "<command-message>",
        "<command-name>",
        "<local-command-caveat>",
        "<local-command-stdout>",
        "<system-reminder>",
    ];
    let trimmed = text.trim_start();
    SYNTHETIC_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// [`scrub_title_text`] plus the derived path's own cap: the scrubbed one-line text when it fits
/// `DERIVED_TITLE_MAX_CHARS` `char`s, otherwise its first `DERIVED_TITLE_MAX_CHARS` `char`s and a
/// trailing `…`. Truncation is on a `char` boundary, never a byte boundary, so multi-byte text is
/// never cut mid-codepoint. `None` when nothing survives the scrub, so the caller never mistakes
/// an all-whitespace or all-control prompt for a title.
///
/// The cap is what separates this from the native path, which keeps its text whole: a prompt is
/// agentlemancer's *approximation* of a name, and an approximation that dominates a Card is worse than
/// a short one.
fn sanitize_prompt_title(text: &str) -> Option<String> {
    let scrubbed = scrub_title_text(text)?;

    if scrubbed.chars().count() <= DERIVED_TITLE_MAX_CHARS {
        return Some(scrubbed);
    }

    let truncated: String = scrubbed.chars().take(DERIVED_TITLE_MAX_CHARS).collect();
    Some(format!("{truncated}…"))
}

// ---------------------------------------------------------------------------------------
// observe: status files (`sessions/<pid>.json`)
// ---------------------------------------------------------------------------------------

/// Scans every claimed `sessions/*.json` for corroborating signals.
///
/// The status root's own absence, or any error listing it, is silently not a degradation
/// (module docs, assumption 4: corroboration only) — a Claude Code with no running process
/// has no status files, which says nothing about the Catalog. Only entries that *are* claimed
/// (matched by `STATUS_EXTENSION`) and then fail to read become `SkippedSession`s.
fn observe_status_files(
    status_root: &Path,
    harness: HarnessKind,
    signals: &mut Vec<SessionSignal>,
    skipped: &mut Vec<SkippedSession>,
) {
    let Ok(entries) = std::fs::read_dir(status_root) else {
        return;
    };

    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    paths.sort();

    for path in paths {
        if !path.is_file() {
            continue;
        }
        if path.extension().and_then(OsStr::to_str) != Some(STATUS_EXTENSION) {
            continue;
        }
        match read_status_file(&path, harness) {
            Ok(observed) => push_status_signals(signals, observed),
            Err(skip) => skipped.push(skip),
        }
    }
}

/// One `sessions/<pid>.json` read into its claims: liveness evidence for the pid the file's own
/// name carries, the harness's own view of what that Session is doing, and — when it says `idle`
/// with an integer `statusUpdatedAt` — since when (`ADR-0040`).
struct StatusObservation {
    session: SessionId,
    pid: Pid,
    observed_at: Option<Timestamp>,
    activity: Option<ActivityHint>,
    idle_since: Option<Timestamp>,
}

/// Turns one `StatusObservation` into its `SessionSignal`s: the pid is `Evidence::Process`,
/// and the harness's own activity claim — when the file carried one — is a separate
/// `Evidence::Activity` (module docs, assumption 4: "the pid and the reported activity are
/// separate claims"). An `idle` with its stamp is a third, `Evidence::IdleSince`, stamped by
/// `statusUpdatedAt` rather than the mtime.
fn push_status_signals(signals: &mut Vec<SessionSignal>, observed: StatusObservation) {
    signals.push(SessionSignal {
        session: observed.session.clone(),
        source: SignalSource::StatusFile,
        observed_at: observed.observed_at,
        evidence: Evidence::Process { pid: observed.pid },
    });
    if let Some(hint) = observed.activity {
        signals.push(SessionSignal {
            session: observed.session.clone(),
            source: SignalSource::StatusFile,
            observed_at: observed.observed_at,
            evidence: Evidence::Activity(hint),
        });
    }
    if let Some(at) = observed.idle_since {
        signals.push(SessionSignal {
            session: observed.session,
            source: SignalSource::StatusFile,
            observed_at: Some(at),
            evidence: Evidence::IdleSince { pid: observed.pid },
        });
    }
}

/// Reads one claimed status file, or reports exactly what kept it from being read: a stem
/// that is not a pid, or content that is not the JSON object with a `sessionId` this adapter
/// expects (module docs, assumption 4).
fn read_status_file(
    path: &Path,
    harness: HarnessKind,
) -> Result<StatusObservation, SkippedSession> {
    let stem = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let Ok(pid_num) = stem.parse::<u32>() else {
        return Err(SkippedSession {
            harness,
            path: path.to_path_buf(),
            expected: "a status file named `<pid>.json`".to_owned(),
            found: briefly(&format!("file name `{stem}`")),
        });
    };

    let observed_at = std::fs::metadata(path)
        .ok()
        .and_then(|metadata| mtime_millis(&metadata));

    let text = std::fs::read_to_string(path).map_err(|error| SkippedSession {
        harness,
        path: path.to_path_buf(),
        expected: "a readable status file".to_owned(),
        found: briefly(&error.to_string()),
    })?;

    let value: Value = serde_json::from_str(&text).map_err(|error| SkippedSession {
        harness,
        path: path.to_path_buf(),
        expected: "a JSON object with a `sessionId` field".to_owned(),
        found: briefly(&error.to_string()),
    })?;

    let Some(session_id) = value.get("sessionId").and_then(Value::as_str) else {
        return Err(SkippedSession {
            harness,
            path: path.to_path_buf(),
            expected: "a `sessionId` string field".to_owned(),
            found: briefly(&value.to_string()),
        });
    };

    let status = value.get("status").and_then(Value::as_str);
    let activity = status.map(|status| match status {
        "busy" => ActivityHint::Working,
        other => ActivityHint::Unrecognized {
            found: other.to_owned(),
        },
    });
    // `idle` with its own stamp (`ADR-0040`): only an integer `statusUpdatedAt` stamps it, and
    // only Rule Tr reads it — `idle` is still the unrecognized hint above for Rule S.
    let idle_since = (status == Some("idle"))
        .then(|| value.get("statusUpdatedAt").and_then(Value::as_i64))
        .flatten()
        .map(Timestamp::new);

    Ok(StatusObservation {
        session: SessionId::new(session_id.to_owned()),
        pid: Pid::new(pid_num),
        observed_at,
        activity,
        idle_since,
    })
}

// ---------------------------------------------------------------------------------------
// The `settings.json` merge
// ---------------------------------------------------------------------------------------

/// Merges the one hook entry for `event` into `hooks_obj`, add-or-replace (module docs, "The
/// merge is add-or-replace, per event"): an existing agentlemancer entry, recognized by
/// `hook::is_agentlemancer_command` regardless of which binary path or version wrote it, has its
/// `command` field replaced in place; otherwise a fresh matcher group holding one command
/// entry is appended, after every entry the user already had.
///
/// # Errors
///
/// `IntegrationError::ConfigUnexpected` on any shape this merge will not edit: `event`'s value
/// not an array, an array element not an object, a group's own `hooks` present but not an
/// array, a hook entry not an object, a `command` field present but not a string, or two
/// agentlemancer entries found for one event.
fn merge_event(
    hooks_obj: &mut Map<String, Value>,
    event: &str,
    command: &str,
    harness: HarnessKind,
    path: &Path,
) -> Result<(), IntegrationError> {
    let entry = hooks_obj
        .entry(event.to_owned())
        .or_insert_with(|| Value::Array(Vec::new()));

    let Value::Array(groups) = entry else {
        return Err(IntegrationError::ConfigUnexpected {
            path: path.to_path_buf(),
            expected: format!("`{event}` to hold a JSON array of hook entries"),
            found: briefly(&describe_shape(entry)),
        });
    };

    let matches = find_agentlemancer_entries(groups, event, harness, path)?;

    match matches.as_slice() {
        [] => groups.push(new_hook_group(command, matcher_for(event))),
        [(group_index, entry_index)] => {
            replace_command(groups, *group_index, *entry_index, command);
            narrow_legacy_group(groups, *group_index, event);
        }
        several => {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.to_path_buf(),
                expected: format!("at most one agentlemancer hook entry for `{event}`"),
                found: format!("{} agentlemancer hook entries", several.len()),
            });
        }
    }

    Ok(())
}

/// Refuses the install when an agentlemancer hook entry sits under an event outside `HOOK_EVENTS`.
///
/// Such an entry is real drift, not a stranger's content: agentlemancer only ever writes the events
/// in `HOOK_EVENTS`, so one under `PreToolUse` was moved there by hand or by a tool, and it is
/// firing agentlemancer's reporter on an event agentlemancer does not expect. Merging around it would
/// leave it firing forever, invisibly, while install reported success — so it is surfaced,
/// never stepped over (Fail at Install Time; No Silent Failures). The remedy is in the message,
/// and it works: uninstall removes agentlemancer entries under *every* event, so
/// uninstall-then-install cleans this up without the user editing JSON by hand.
///
/// Deliberately tolerant about shape: a value that is not an array of objects cannot hold an
/// entry this recognizes, so it is left for `merge_event` to judge (for a known event) or left
/// alone entirely (for an unknown one).
///
/// # Errors
///
/// `IntegrationError::ConfigUnexpected` naming the event, the command found, and the remedy.
fn refuse_foreign_event_entries(
    hooks_obj: &Map<String, Value>,
    harness: HarnessKind,
    path: &Path,
) -> Result<(), IntegrationError> {
    for (event, value) in hooks_obj {
        if HOOK_EVENTS.contains(&event.as_str()) {
            continue;
        }
        let Some(groups) = value.as_array() else {
            continue;
        };
        for group in groups {
            let found = group
                .as_object()
                .and_then(|group_obj| group_obj.get(GROUP_HOOKS_KEY))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|hook_entry| is_agentlemancer_entry(hook_entry, harness));
            if let Some(hook_entry) = found {
                let command = hook_entry
                    .as_object()
                    .and_then(|entry| entry.get(ENTRY_COMMAND_KEY))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.to_path_buf(),
                    expected: format!(
                        "agentlemancer hook entries only under {}",
                        HOOK_EVENTS.join(", ")
                    ),
                    found: format!(
                        "an agentlemancer hook entry under `{event}` ({}) — run \
                         `agentlemancer integration uninstall claude`, then install again",
                        briefly(command)
                    ),
                });
            }
        }
    }

    Ok(())
}

/// Every `(group index, entry index)` inside `groups` whose command entry is recognized as
/// agentlemancer's own, in read order.
///
/// **Matcher-aware for the events that have one** ([`matcher_for`], ADR-0006): an agentlemancer entry
/// found under such an event in a group whose [`ENTRY_MATCHER_KEY`] is absent or different is
/// refused, naming the matcher expected, the one found, and the remedy. Replacing it in place
/// would leave a hook firing under a narrowing agentlemancer did not choose — an unmatched
/// `PreToolUse` invokes the reporter on *every* tool call — and *moving* it would be a
/// multi-step edit of another harness's file decided from a shape agentlemancer never wrote
/// (Fail at Install Time: validate first, abort untouched, remedy in the message).
///
/// For an event with **no** matcher requirement — the five installed since ADR-0002 — a group's
/// matcher key is not consulted at all, exactly as before: agentlemancer has never written one there,
/// so tightening that case would refuse existing installations for no signal.
///
/// One shape is accepted although its matcher is absent: the group an earlier version wrote for an
/// event it now narrows ([`NARROWED_SINCE_UNMATCHED`]) — no matcher key at all and agentlemancer's
/// entry its only entry ([`is_legacy_unmatched_group`]). That group is agentlemancer's own writing
/// whole, so the install sets the matcher on it in place ([`narrow_legacy_group`]); a group that
/// also holds a user's entry is still refused, since narrowing it would narrow theirs.
///
/// # Errors
///
/// `IntegrationError::ConfigUnexpected` the moment a shape cannot be read safely enough to
/// keep looking — a foreign group or entry is preserved either way, but one that cannot be
/// classified aborts the whole install rather than being guessed past — and on the matcher
/// mismatch above.
fn find_agentlemancer_entries(
    groups: &[Value],
    event: &str,
    harness: HarnessKind,
    path: &Path,
) -> Result<Vec<(usize, usize)>, IntegrationError> {
    let mut matches = Vec::new();

    for (group_index, group) in groups.iter().enumerate() {
        let Some(group_obj) = group.as_object() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.to_path_buf(),
                expected: format!("each `{event}` entry to be a JSON object"),
                found: briefly(&describe_shape(group)),
            });
        };
        let Some(entries_value) = group_obj.get(GROUP_HOOKS_KEY) else {
            continue;
        };
        let Some(entries) = entries_value.as_array() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.to_path_buf(),
                expected: format!("`{GROUP_HOOKS_KEY}` to hold a JSON array"),
                found: briefly(&describe_shape(entries_value)),
            });
        };

        for (entry_index, hook_entry) in entries.iter().enumerate() {
            let Some(entry_obj) = hook_entry.as_object() else {
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.to_path_buf(),
                    expected: "each hook entry to be a JSON object".to_owned(),
                    found: briefly(&describe_shape(hook_entry)),
                });
            };
            let Some(command_value) = entry_obj.get(ENTRY_COMMAND_KEY) else {
                continue;
            };
            let Some(command_str) = command_value.as_str() else {
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.to_path_buf(),
                    expected: format!("`{ENTRY_COMMAND_KEY}` to be a string"),
                    found: briefly(&describe_shape(command_value)),
                });
            };
            if hook::is_agentlemancer_command(command_str, harness) {
                if let Some(required) = matcher_for(event) {
                    let found = group_obj.get(ENTRY_MATCHER_KEY).and_then(Value::as_str);
                    if found != Some(required) && !is_legacy_unmatched_group(group_obj, event) {
                        return Err(IntegrationError::ConfigUnexpected {
                            path: path.to_path_buf(),
                            expected: format!(
                                "agentlemancer's `{event}` hook entry under a group matching \
                                 `{required}`"
                            ),
                            found: format!(
                                "one under {} — run `agentlemancer integration uninstall claude`, \
                                 then install again",
                                found.map_or_else(
                                    || "no matcher (it would fire for every tool call)".to_owned(),
                                    |found| format!("matcher `{}`", briefly(found))
                                )
                            ),
                        });
                    }
                }
                matches.push((group_index, entry_index));
            }
        }
    }

    Ok(matches)
}

/// Whether `group_obj` is the shape an earlier version wrote for `event` before narrowing it: no
/// matcher key at all and exactly one hook entry (agentlemancer's, which the caller has recognized).
fn is_legacy_unmatched_group(group_obj: &Map<String, Value>, event: &str) -> bool {
    NARROWED_SINCE_UNMATCHED.contains(&event)
        && !group_obj.contains_key(ENTRY_MATCHER_KEY)
        && group_obj
            .get(GROUP_HOOKS_KEY)
            .and_then(Value::as_array)
            .is_some_and(|entries| entries.len() == 1)
}

/// Sets `event`'s matcher on the group at `group_index` when it is the legacy unmatched shape
/// ([`is_legacy_unmatched_group`]); every other group is left exactly as it was.
fn narrow_legacy_group(groups: &mut [Value], group_index: usize, event: &str) {
    let Some(matcher) = matcher_for(event) else {
        return;
    };
    let Some(group_obj) = groups.get_mut(group_index).and_then(Value::as_object_mut) else {
        return;
    };
    if is_legacy_unmatched_group(group_obj, event) {
        group_obj.insert(
            ENTRY_MATCHER_KEY.to_owned(),
            Value::String(matcher.to_owned()),
        );
    }
}

/// The events in `settings` (a parsed `settings.json`) whose agentlemancer hook entry sits in a group
/// whose matcher is not the one [`matcher_for`] installs — an install from before that event was
/// narrowed, or a hand edit. `gentle integration install claude` corrects the legacy shape in place
/// and refuses any other with its remedy; `doctor` names these events so the user knows to run it.
#[must_use]
pub fn events_off_their_matcher(settings: &Value, harness: HarnessKind) -> Vec<&'static str> {
    let Some(hooks_obj) = settings.get(HOOKS_KEY).and_then(Value::as_object) else {
        return Vec::new();
    };
    HOOK_EVENTS
        .iter()
        .copied()
        .filter(|event| {
            let Some(required) = matcher_for(event) else {
                return false;
            };
            hooks_obj
                .get(*event)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_object)
                .any(|group_obj| {
                    let ours = group_obj
                        .get(GROUP_HOOKS_KEY)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .any(|entry| is_agentlemancer_entry(entry, harness));
                    ours && group_obj.get(ENTRY_MATCHER_KEY).and_then(Value::as_str)
                        != Some(required)
                })
        })
        .collect()
}

/// Overwrites the `command` field of one already-recognized agentlemancer entry in place, leaving
/// every other field of that entry — and every other group and entry — exactly as it was.
fn replace_command(groups: &mut [Value], group_index: usize, entry_index: usize, command: &str) {
    let Some(entries) = groups
        .get_mut(group_index)
        .and_then(Value::as_object_mut)
        .and_then(|group_obj| group_obj.get_mut(GROUP_HOOKS_KEY))
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    if let Some(entry_obj) = entries.get_mut(entry_index).and_then(Value::as_object_mut) {
        entry_obj.insert(
            ENTRY_COMMAND_KEY.to_owned(),
            Value::String(command.to_owned()),
        );
    }
}

/// A fresh matcher group holding exactly one command entry — the shape installing a new
/// event's hook writes.
///
/// `matcher` is written as the group's [`ENTRY_MATCHER_KEY`] when the event has one
/// ([`matcher_for`]) and omitted otherwise, which is Claude Code's own spelling of "every
/// invocation": agentlemancer never writes an empty matcher, because an empty string is a value with
/// a meaning of its own in somebody else's schema and we do not know which.
fn new_hook_group(command: &str, matcher: Option<&str>) -> Value {
    let mut entry = Map::new();
    entry.insert(
        ENTRY_TYPE_KEY.to_owned(),
        Value::String(ENTRY_TYPE_COMMAND.to_owned()),
    );
    entry.insert(
        ENTRY_COMMAND_KEY.to_owned(),
        Value::String(command.to_owned()),
    );

    let mut group = Map::new();
    if let Some(matcher) = matcher {
        group.insert(
            ENTRY_MATCHER_KEY.to_owned(),
            Value::String(matcher.to_owned()),
        );
    }
    group.insert(
        GROUP_HOOKS_KEY.to_owned(),
        Value::Array(vec![Value::Object(entry)]),
    );
    Value::Object(group)
}

/// Removes every hook entry `hook::is_agentlemancer_command` recognizes from `hooks_obj`, along
/// with the matcher groups and event arrays *this call* emptied, walking defensively past
/// anything it does not recognize instead of refusing it (module docs: uninstall does not abort
/// on an unrecognized shape). Returns whether anything at all was removed, so the caller can
/// skip rewriting a file that held nothing of agentlemancer's.
///
/// Emptiness alone is never a reason to drop a container: "remove exactly what install wrote"
/// means a container is removed only when removing an agentlemancer entry is what emptied it. A
/// user's own `"Stop": []`, or their own empty matcher group, was not written by install and is
/// therefore not install's to clean up — it survives an uninstall untouched, even one that
/// removes agentlemancer entries from other events in the same file.
fn remove_agentlemancer_entries(hooks_obj: &mut Map<String, Value>, harness: HarnessKind) -> bool {
    let mut changed = false;
    let mut emptied_events = Vec::new();

    for (event, value) in hooks_obj.iter_mut() {
        let Some(groups) = value.as_array_mut() else {
            continue;
        };
        let mut removed_here = false;

        groups.retain_mut(|group| {
            retain_group_without_agentlemancer_entries(group, harness, &mut removed_here)
        });

        if removed_here {
            changed = true;
            if groups.is_empty() {
                emptied_events.push(event.clone());
            }
        }
    }

    for event in &emptied_events {
        hooks_obj.remove(event);
    }

    changed
}

/// Strips agentlemancer's own entries out of one matcher group's `hooks` array, setting `removed`
/// when it removed any, and reports whether the group should be kept.
///
/// A group nothing was removed from is always kept, exactly as found — including an already
/// empty one, which install did not write and uninstall therefore does not tidy. A group left
/// with no entries *because* agentlemancer's were taken out is dropped: that container is residue of
/// the install.
fn retain_group_without_agentlemancer_entries(
    group: &mut Value,
    harness: HarnessKind,
    removed: &mut bool,
) -> bool {
    let Some(group_obj) = group.as_object_mut() else {
        return true;
    };
    let Some(entries_value) = group_obj.get_mut(GROUP_HOOKS_KEY) else {
        return true;
    };
    let Some(entries) = entries_value.as_array_mut() else {
        return true;
    };

    let entries_before = entries.len();
    entries.retain(|hook_entry| !is_agentlemancer_entry(hook_entry, harness));
    if entries.len() == entries_before {
        return true;
    }

    *removed = true;
    !entries.is_empty()
}

/// Whether one hook entry's `command` field is recognized as agentlemancer's own — the predicate
/// both the merge and the uninstall walk apply, so recognition can never drift between the
/// two directions.
fn is_agentlemancer_entry(hook_entry: &Value, harness: HarnessKind) -> bool {
    hook_entry
        .as_object()
        .and_then(|entry| entry.get(ENTRY_COMMAND_KEY))
        .and_then(Value::as_str)
        .is_some_and(|command| hook::is_agentlemancer_command(command, harness))
}

#[cfg(test)]
mod tests {
    use super::{CLAUDE_COMMAND_NAMES, ClaudeCode, project_dir_name, prompt_refusal, read_suffix};
    use agentlemancer_core::domain::{HarnessKind, SessionId};
    use agentlemancer_core::ports::HarnessAdapter as _;
    use agentlemancer_core::ports::{PromptRefusal, SummonPrompt};
    use std::path::{Path, PathBuf};

    fn adapter() -> ClaudeCode {
        ClaudeCode::new(
            PathBuf::from("/home/u/.claude"),
            PathBuf::from("/opt/agentlemancer"),
            PathBuf::from("/home/u/.local/share/agentlemancer/events"),
        )
    }

    #[test]
    fn the_roots_are_derived_from_the_injected_home_and_nothing_ambient() {
        let claude = adapter();

        assert_eq!(
            claude.transcripts_root(),
            PathBuf::from("/home/u/.claude/projects")
        );
        assert_eq!(
            claude.status_root(),
            PathBuf::from("/home/u/.claude/sessions")
        );
        assert_eq!(
            claude.settings_path(),
            PathBuf::from("/home/u/.claude/settings.json")
        );
        assert_eq!(claude.harness(), HarnessKind::ClaudeCode);
    }

    #[test]
    fn the_hook_command_names_the_injected_binary_and_events_root() {
        let Some(command) = adapter().hook_command() else {
            panic!("UTF-8 paths must yield a command line")
        };

        assert_eq!(
            command,
            "'/opt/agentlemancer' 'hook' 'claude' '--events-root' \
             '/home/u/.local/share/agentlemancer/events'"
        );
    }

    #[test]
    fn resume_and_summon_argv_are_claude_codes_own_mechanisms() {
        let claude = adapter();
        let session = SessionId::new("6f0b-uuid".to_owned());

        assert_eq!(
            claude.resume_argv(&session).to_vec(),
            vec![
                "claude".to_owned(),
                "--resume".to_owned(),
                "6f0b-uuid".to_owned()
            ]
        );
        assert_eq!(claude.summon_argv(None).to_vec(), vec!["claude".to_owned()]);
        assert_eq!(claude.harness_spelling(), "claude");
    }

    #[test]
    fn a_prompt_is_one_argument_after_the_double_dash_and_the_last_word() {
        let claude = adapter();
        for prompt in [
            "Fix the bug",
            "-x",
            "--print this sentence please",
            "/pr-walkthrough 42",
            "@notes.txt summarize",
            "line one\nline two",
            "it's $HOME; `id`",
            "--resume 6f0b",
        ] {
            let prompt = SummonPrompt::new(prompt.to_owned()).unwrap_or_else(|| panic!("{prompt}"));
            let argv = claude.summon_argv(Some(&prompt)).to_vec();
            assert_eq!(
                argv,
                vec![
                    "claude".to_owned(),
                    "--".to_owned(),
                    prompt.as_str().to_owned()
                ]
            );
        }
    }

    #[test]
    fn only_a_prompt_that_is_exactly_one_of_claudes_command_names_is_refused() {
        for name in CLAUDE_COMMAND_NAMES {
            assert_eq!(
                prompt_refusal(name),
                Some(PromptRefusal::CommandName),
                "{name}"
            );
        }
        for literal in [
            "update please",
            "mcp list",
            "Update",
            "update ",
            " update",
            "-x",
            "/help",
            "@update",
            "",
            "Fix the bug",
        ] {
            assert_eq!(prompt_refusal(literal), None, "{literal:?}");
        }
    }

    #[test]
    fn a_configured_program_replaces_the_bare_name_in_both_invocations() {
        // `[programs] claude = "/Users/u/.local/bin/claude"` (`ADR-0010`): verbatim into both
        // argvs, and nowhere else — the flag and the id are untouched.
        let claude = adapter().with_program("/Users/u/.local/bin/claude".to_owned());
        let session = SessionId::new("6f0b-uuid".to_owned());

        assert_eq!(
            claude.resume_argv(&session).to_vec(),
            vec![
                "/Users/u/.local/bin/claude".to_owned(),
                "--resume".to_owned(),
                "6f0b-uuid".to_owned()
            ]
        );
        assert_eq!(
            claude.summon_argv(None).to_vec(),
            vec!["/Users/u/.local/bin/claude".to_owned()]
        );
    }

    #[test]
    fn a_session_id_with_odd_characters_reaches_argv_verbatim() {
        // Argv is a vector, never a shell string: an id Claude Code minted with a space in it
        // is one argument, not two. The adapter passes it through *verbatim* rather than
        // sanitising it, which is what lets the one place that does build a shell command line
        // — `agentlemancer_system::login_shell` (`ADR-0010`) — refuse this exact id outright instead
        // of quietly escaping it into something that runs.
        let session = SessionId::new("a b'c".to_owned());

        assert_eq!(
            adapter().resume_argv(&session).args(),
            ["--resume".to_owned(), "a b'c".to_owned()]
        );
    }

    #[test]
    fn a_file_one_byte_past_the_window_keeps_its_first_line() {
        // The off-by-one this pins: at exactly `limit + 1` the window starts at byte 1, so
        // backing up one byte lands on byte 0 — the first byte of the first *line*, not the
        // newline ending a previous one. Dropping there threw a whole valid record away and
        // contradicted `read_suffix`'s own promise that "the window's own first line survives
        // intact".
        //
        // Pinned here rather than through `observe` deliberately: at this one size the head
        // window already covers every complete line the tail does, so the adapter's answer is the
        // same either way and no fixture transcript could tell the two apart. The function is
        // where the bug is, so the function is where the test goes.
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("creating a temp dir must succeed, got {error:?}"),
        };
        let path = dir.path().join("one-past.jsonl");
        let limit: usize = 64;
        let first = "{\"type\":\"ai-title\",\"aiTitle\":\"kept\"}\n";
        let mut content = String::from(first);
        content.push_str(&"y".repeat(limit + 1 - first.len()));
        assert_eq!(
            content.len(),
            limit + 1,
            "the fixture's whole point is its size"
        );
        if let Err(error) = std::fs::write(&path, &content) {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        let tail = match read_suffix(&path, limit as u64) {
            Ok(tail) => tail,
            Err(error) => panic!("reading the fixture must succeed, got {error:?}"),
        };

        assert_eq!(
            tail, content,
            "a window backed up to byte 0 opens a line, so it drops nothing"
        );
    }

    #[test]
    fn the_project_dir_rule_is_lossy_which_is_why_it_is_never_inverted() {
        assert_eq!(
            project_dir_name(Path::new("/Users/u/git/proj")),
            "-Users-u-git-proj"
        );
        assert_eq!(
            project_dir_name(Path::new("/Users/u/my.proj")),
            "-Users-u-my-proj"
        );
        assert_eq!(
            project_dir_name(Path::new("/Users/u/my-proj")),
            project_dir_name(Path::new("/Users/u/my.proj")),
            "two different folders collide on one directory name: un-dashing would be a guess"
        );
    }
}
