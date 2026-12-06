//! The omp Harness behind the `HarnessAdapter` seam.
//!
//! Every root is injected. This module never resolves `$HOME`, never assumes a path, and
//! never touches a path outside the roots it was handed — which is what lets its tests build
//! a whole fixture tree in a temp directory and keeps a test run from ever reading the
//! developer's own omp state (PRINCIPLES.md "Testing").
//!
//! # Documented assumptions about omp (measured 2026-10-04, omp 18.6.0)
//!
//! ```text
//! <agentDir>/
//!   sessions/<slug>/<ts>_<uuid>.jsonl           # depth-2 Session files — the Catalog
//!   sessions/<slug>/<ts>_<uuid>/<id>.jsonl      # depth-3 subagent/advisor records, never Sessions
//!   terminal-sessions/<tty id>                  # per-terminal breadcrumb: cwd, Session file
//!   extensions/agentlemancer.js                  # where the Integration installs
//! ```
//!
//! 1. **Depth-2 files are Sessions.** `<agentDir>/sessions/<slug>/<ts>_<uuid>.jsonl` is one
//!    Session; its id is the `<uuid>` component of the file name. The `<ts>_<uuid>.jsonl`
//!    basename is also what `omp --resume` accepts. The folder name `<slug>` is lossy and
//!    may collide, so it is never inverted into a path.
//! 2. **The title is the 256-byte slot on line 1.** omp rewrites it in place with
//!    `pwrite`; an empty slot means untitled, not a parse failure. The `source` property
//!    may be absent on an empty slot, so the parser must not require it. The header's own
//!    `title` field is stale by design and is never read.
//! 3. **The folder is the header's `cwd` (line 2).**
//! 4. **Lines split on `\n` only.** Message text may carry U+2028/U+2029.
//! 5. **Depth-3 files are subagent or advisor records, never Sessions.**
//! 6. **Resume is `omp --resume <session-id>`**; a bare `omp` starts a fresh Session.
//!
//! # Which files this adapter claims
//!
//! Only entries at depth 2 under `sessions/` whose file name matches
//! `<ts>_<uuid>.jsonl`. A directory, a file with a different name, or anything at a
//! different depth is ignored. A claimed file that cannot be read is a `SkippedSession`;
//! an unreadable `sessions/` tree is a `HarnessReach::Unreadable`, a missing tree an
//! `HarnessReach::Absent`.
//!
//! Only the head of a claimed file is read: a [`SESSION_HEAD_LIMIT_BYTES`] window plus one byte
//! of lookahead, of which only lines 1 and 2 are parsed; whatever of the transcript falls inside
//! the window is ignored, and nothing past it is read. The walk runs every tick, and a working
//! desk's files are tens of MB each.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, HarnessKind, SessionId, SessionListing, SkippedSession, Timestamp,
};
use agentlemancer_core::options_end::{self, OptionsEnd};
use agentlemancer_core::ports::{
    Argv, Evidence, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan,
    IntegrationError, OpenFileProbe, Pid, ProcessStart, PromptRefusal, RenameError, SessionSignal,
    SignalSource, SummonPrompt, TtyName,
};
use serde_json::Value;

mod ledger;
pub use ledger::{MODEL_CACHE_FILE_NAME, MODELS_FILE_NAME, OmpLedgerReader, OmpLedgerRoots};

/// The directory under the agent dir holding the per-Slug session files.
pub const SESSIONS_DIR_NAME: &str = "sessions";

/// The directory under the agent dir holding omp's per-terminal breadcrumbs, one file per
/// terminal ([`breadcrumb`]).
pub const TERMINAL_SESSIONS_DIR_NAME: &str = "terminal-sessions";

/// The directory under the agent dir holding the generated Integration.
pub const EXTENSIONS_DIR_NAME: &str = "extensions";

/// The file name of the generated Integration extension.
pub const EXTENSION_FILE_NAME: &str = "agentlemancer.js";

/// The window of a Session file the catalog walk reads (plus one byte of lookahead): only its
/// two record lines are parsed, and nothing past the window is read.
///
/// The walk runs on every tick, so reading whole files cost a working desk 100 MB per second
/// (measured 2026-10-15: 32 files, the largest 21 MB). Line 1 is a fixed 256-byte slot and line
/// 2 a header of a few hundred bytes (M10), so 64 KiB holds a `cwd` of any `PATH_MAX` many times
/// over. Records that do not end within it are skipped with that finding, never cut and parsed.
pub const SESSION_HEAD_LIMIT_BYTES: u64 = 64 * 1024;

/// The marker line that starts the generated Integration file.
///
/// ONE-WAY DOOR: `crate::install` recognizes this marker to tell agentlemancer's own file
/// from a stranger's, and to make install idempotent. Add-only.
///
/// `omp-v2` (Arc 14) adds one detail to an `agent_end`: `"aborted":true`, carried only when the
/// last assistant message's `stopReason` is the literal `"aborted"` — the one fact that says the
/// turn was interrupted rather than finished. Every other payload is byte-identical to what
/// `omp-v1` wrote. `omp-v3` is the rename (`ADR-0046`): the binary its argv names moved; the
/// payloads did not. Recognition keys on the shared `crate::install::GENERATED_MARKER_PREFIX`,
/// so an installed `v1` or `v2` extension is rewritten in place rather than refused as a
/// stranger's file.
pub const OMP_EXTENSION_MARKER: &str = "agentlemancer-integration omp-v3";

/// The harness to exec for Summon and Resurrect — a bare name, never a stored path, so a user
/// who upgrades or relocates omp needs no action from agentlemancer.
///
/// Resolved by the **login shell** every spawn runs through (`ADR-0010`,
/// `agentlemancer_system::login_shell`), not by whatever `PATH` the mux server inherited. A user
/// who wants no resolution at all names the path themselves with `[programs] omp`
/// ([`Omp::with_program`]).
pub const OMP_BIN: &str = "omp";

/// The flag that resumes a Session by id.
pub const RESUME_FLAG: &str = "--resume";

/// The alternative flag spelling for resume.
pub const RESUME_SHORT_FLAG: &str = "-r";

/// omp's alias of [`RESUME_FLAG`]: it selects its Session exactly as `--resume` does.
pub const SESSION_FLAG: &str = "--session";

/// Resume, then continue what the last process left unfinished. Selects its Session as
/// [`RESUME_FLAG`] does, except that a bare `--restore` keeps a Session an earlier selector named.
/// omp's own `/restart` and its OSC 7577 terminal restore relaunch as `omp --restore <file>`
/// (measured: omp 19.4.7, `utils/program-resume.ts`).
pub const RESTORE_FLAG: &str = "--restore";

/// Opens the Session with this lowercase uuid, or starts one under it (omp 19.4.2). Either way the
/// process's Session carries this id; omp refuses it beside a resume selector.
pub const SESSION_ID_FLAG: &str = "--session-id";

/// A sessionless invocation: starts a fresh Session and persists nothing a Card could be, so
/// its argv names no Session regardless of what else it carries.
pub const NO_SESSION_FLAG: &str = "--no-session";

/// The word that ends omp's own options in an observed command line: the `--` a Summon prompt
/// follows ([`HarnessAdapter::summon_argv`]), so a prompt's words are never read as a flag.
/// `recognition::is_excluded_process` reads its omp exclusion markers up to this same boundary.
pub const OPTIONS_END: OptionsEnd = OptionsEnd::Terminator;

/// Why omp cannot start with `prompt` as its literal first message: never. Its supported form
/// (`omp -- <prompt>`) carries every prompt literally (measured, C1; `@` and `/` are plain text).
#[must_use]
pub const fn prompt_refusal(_prompt: &str) -> Option<PromptRefusal> {
    None
}

/// omp behind the Adapter seam.
///
/// Cheap to construct and safe to share across the shell's threads. Construction reads
/// nothing: an `agent_dir` that does not exist is a perfectly valid adapter whose `observe`
/// reports `HarnessReach::Absent` — "omp is not installed" is an answer, not an error, and
/// it must not be decided at construction time when it can change while agentlemancer runs.
#[derive(Debug, Clone)]
pub struct Omp {
    /// omp's agent directory — the root of its `sessions/` and `extensions/` trees.
    agent_dir: PathBuf,
    /// What Summon and Resurrect exec, when the user named it themselves
    /// (`[programs] omp` in `config.toml`, `ADR-0010`). `None` — the default — is
    /// [`OMP_BIN`], resolved by the login shell every spawn runs through.
    program: Option<String>,
    /// The agentlemancer binary the generated extension spawns as its reporter.
    agentlemancer_bin: PathBuf,
    /// The event-log root the reporter appends to, pinned into the extension's argv.
    events_root: PathBuf,
}

impl Omp {
    /// An adapter reading `agent_dir`, whose Integration spawns `agentlemancer_bin` reporting
    /// into `events_root` (the same reporter argv as every other Harness, [`crate::hook::argv`]).
    ///
    /// Pure: nothing is read, created, or validated here.
    #[must_use]
    pub fn new(
        agent_dir: impl Into<PathBuf>,
        agentlemancer_bin: PathBuf,
        events_root: PathBuf,
    ) -> Self {
        Self {
            agent_dir: agent_dir.into(),
            program: None,
            agentlemancer_bin,
            events_root,
        }
    }

    /// Execs `program` for Summon and Resurrect instead of a bare [`OMP_BIN`] — the
    /// `[programs] omp` config override (`ADR-0010`).
    ///
    /// Takes the spelling verbatim and validates nothing: `agentlemancer::config` has already
    /// refused anything that is not an absolute path, at startup. The override changes only
    /// *which* harness is exec'd, never *how*: the spawn still runs through the login shell.
    #[must_use]
    pub fn with_program(self, program: String) -> Self {
        Self {
            program: Some(program),
            ..self
        }
    }

    /// The spelling Summon and Resurrect exec: the `[programs] omp` override, or [`OMP_BIN`]
    /// for the login shell to resolve.
    #[must_use]
    pub fn harness_spelling(&self) -> String {
        self.program.clone().unwrap_or_else(|| OMP_BIN.to_owned())
    }

    /// The session root, `<agent_dir>/sessions` — the store `HarnessReach` describes.
    #[must_use]
    pub fn sessions_root(&self) -> PathBuf {
        self.agent_dir.join(SESSIONS_DIR_NAME)
    }

    /// The extension file the Integration installs, `<agent_dir>/extensions/agentlemancer.js`.
    #[must_use]
    pub fn extension_path(&self) -> PathBuf {
        self.agent_dir
            .join(EXTENSIONS_DIR_NAME)
            .join(EXTENSION_FILE_NAME)
    }

    /// The exact bytes this build writes to [`Self::extension_path`] — the same call
    /// [`Self::plan_integration_install`] makes, so a read of what is installed and the install
    /// itself can never disagree about what "current" means.
    ///
    /// `None` is the one honest failure: the binary path or the events root cannot be spelled in
    /// UTF-8, so no command line could be pinned into the file, and this build cannot have written
    /// what is at that path either. A caller then reports what it *cannot* say, never an absence
    /// it did not observe.
    #[must_use]
    pub fn extension_source(&self) -> Option<String> {
        let argv = crate::hook::argv(&self.agentlemancer_bin, HarnessKind::Omp, &self.events_root)
            .and_then(|argv| serde_json::to_string(&argv).ok())?;
        Some(generated_extension_body(&argv))
    }
}
/// The full content of the generated extension file: the marker line, the reporter argv
/// pinned as `ARGV` (`argv_json`, [`crate::hook::argv`] serialised — the one-way door
/// command line), then the fire-and-forget JS body.
///
/// The body subscribes to omp's extension events and spawns the agentlemancer reporter as a
/// detached, unref'd child for each event. All handler errors are caught; no timers, no
/// `await`, no subscriptions to `tool_call` or veto-prone events.
///
/// The `agent_end` handler is the only place that reads an event payload beyond its presence: it
/// adds `"aborted":true` to the payload when omp's own `stopReason` proves the turn was
/// interrupted. It reads nothing else of the messages, and a payload that cannot be read is
/// simply the plain four-field payload.
fn generated_extension_body(argv_json: &str) -> String {
    format!(
        "// {OMP_EXTENSION_MARKER}\nconst ARGV = {argv_json};\n{}\n",
        r#"
import { spawn } from "node:child_process";

/**
 * agentlemancer omp Integration — fire-and-forget reporter.
 *
 * Default-exports a factory: (pi) => void.
 * pi.on(event, handler) registers a handler; the handler is called as
 * (event, ctx) — the event payload first, the per-session context second.
 * Identity (session id, cwd) comes from ctx, not from the event payload:
 * most omp events carry no session id in their payload at all.
 * Every handler line is inside try/catch and returns synchronously. No timers,
 * no await, no subscription to tool_call / tool_result / message_* events.
 * The reporter is spawned detached and unref'd so omp can exit first.
 */
export default function (pi) {
  function report(kind, ctx, tool, aborted) {
    try {
      if (!ctx) return;
      // Fail closed: report only when the context positively says it is the main agent.
      // A missing or null `agent` — or a `kind` that throws or is not "main" — is never
      // proven main, and the read sits inside the handler's try/catch, so a hostile getter
      // is contained (it lands on the catch, not a throw out of the event loop).
      if (!ctx.agent || ctx.agent.kind !== "main") return;
      var session = ctx.sessionManager
        ? ctx.sessionManager.getSessionId()
        : undefined;
      if (typeof session !== "string" || !session || session.length > 256) return;
      var cwd = ctx.cwd;
      if (typeof cwd !== "string" || !cwd) return;
      var pane = process.env.WEZTERM_PANE || null;
      var payload = JSON.stringify({
        session: session,
        type: kind,
        directory: cwd,
        pane: pane,
      });
      if (tool !== undefined) payload = payload.slice(0, -1) + ', "toolName": ' + JSON.stringify(tool) + "}";
      // One field, added only on a proved interrupt, and after every field the contract already
      // has: a report that says nothing about the interrupt is exactly the byte-for-byte payload
      // this extension shipped with.
      if (aborted === true) payload = payload.slice(0, -1) + ',"aborted":true}';
      var child = spawn(ARGV[0], ARGV.slice(1), {
        detached: true,
        stdio: ["pipe", "ignore", "ignore"],
      });
      child.on("error", function () {});
      child.stdin.on("error", function () {});
      try { child.stdin.write(payload); } catch (_) {}
      try { child.stdin.end(); } catch (_) {}
      try { child.stdin.unref(); } catch (_) {}
      child.unref();
    } catch (_) {}
  }

  try { pi.on("session_start", function (_e, ctx) { report("session_start", ctx); }); } catch (_) {}
  try { pi.on("session_switch", function (_e, ctx) { report("session_switch", ctx); }); } catch (_) {}
  try { pi.on("session_branch", function (_e, ctx) { report("session_branch", ctx); }); } catch (_) {}
  try { pi.on("agent_start", function (_e, ctx) { report("agent_start", ctx); }); } catch (_) {}
  try {
    pi.on("tool_execution_start", function (e, ctx) {
      try {
        var name = e ? e.toolName : undefined;
        if (typeof name === "string") report("tool_execution_start", ctx, name);
      } catch (_) {}
    });
  } catch (_) {}
  try { pi.on("tool_execution_end", function (_e, ctx) { report("tool_execution_end", ctx); }); } catch (_) {}
  try { pi.on("tool_approval_requested", function (_e, ctx) { report("tool_approval_requested", ctx); }); } catch (_) {}
  // omp 18.8.6 puts the turn's messages on `agent_end`; the last assistant one's `stopReason`
  // names why the turn ended. Only the literal "aborted" proves an interrupt — a missing array,
  // a message that is not an object, a getter that throws, a later message that completed
  // normally, and a different spelling all say nothing, and say nothing stamps nothing.
  function turnWasAborted(event) {
    try {
      var messages = event ? event.messages : undefined;
      if (!Array.isArray(messages)) return false;
      for (var i = messages.length - 1; i >= 0; i -= 1) {
        var message = messages[i];
        if (!message || typeof message !== "object" || message.role !== "assistant") continue;
        return message.stopReason === "aborted";
      }
      return false;
    } catch (_) {
      return false;
    }
  }

  try {
    pi.on("agent_end", function (e, ctx) {
      try {
        if (e && e.willContinue === true) return;
        report("agent_end", ctx, undefined, turnWasAborted(e));
      } catch (_) {}
    });
  } catch (_) {}
  try { pi.on("session_shutdown", function (_e, ctx) { report("session_shutdown", ctx); }); } catch (_) {}
}
"#
    )
}

/// What one omp pid's open files say about which Session it currently owns — the open-fd
/// channel (ADR-0028), identical whichever
/// [`OpenFileProbe`] produced the paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OmpFdEvidence {
    /// Exactly one distinct depth-2 `<ts>_<uuid>.jsonl` under the sessions root is open: the
    /// pid owns that Session now, corroborating — or overriding — its argv hint.
    Owns(SessionId),
    /// No depth-2 Session file is open (depth-3 subagent/advisor files and everything outside
    /// the sessions root do not count): the argv hint stands uncorroborated.
    NoSessionFile,
    /// Two or more distinct depth-2 Sessions are open: no fd claim (Contested's spirit,
    /// never a pick).
    Ambiguous,
    /// The pid's table could not be read whole: no fd claim, never a guess.
    Unreadable,
}

/// Asks `probe` for `pid`'s open files and classifies them against `sessions_root`
/// (`<agentDir>/sessions`, [`Omp::sessions_root`]).
///
/// Both the root and every reported path are canonicalised before comparison, so lsof's
/// physical `/private/tmp/…` and omp's own `/tmp/…` name one Session; a path that cannot be
/// canonicalised (already gone) is compared as reported. A path counts only when it lies
/// exactly two components under the canonical root and its file name is `<ts>_<uuid>.jsonl`
/// with a canonical uuid; the same Session open on several fds counts once. Any probe error
/// is [`OmpFdEvidence::Unreadable`].
#[must_use]
pub fn fd_evidence(sessions_root: &Path, probe: &dyn OpenFileProbe, pid: Pid) -> OmpFdEvidence {
    let Ok(paths) = probe.open_files(pid) else {
        return OmpFdEvidence::Unreadable;
    };

    let root = canonical_or_as_given(sessions_root);
    let ids: std::collections::BTreeSet<SessionId> = paths
        .into_iter()
        .filter_map(|path| top_level_session(&root, &path))
        .collect();

    match ids.len() {
        0 => OmpFdEvidence::NoSessionFile,
        1 => match ids.into_iter().next() {
            Some(id) => OmpFdEvidence::Owns(id),
            None => OmpFdEvidence::NoSessionFile,
        },
        _ => OmpFdEvidence::Ambiguous,
    }
}

/// `path` canonicalised, or as given when it cannot be (already gone, not yet materialized).
fn canonical_or_as_given(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The Session whose top-level file `path` is, judged against `canonical_root` (an already
/// canonical `<agentDir>/sessions`): exactly two components under it, the file name
/// `<ts>_<uuid>.jsonl` with a canonical uuid. The one rule both the open-file channel and the
/// breadcrumb apply, so a depth-3 subagent record or a file under another agent dir can name a
/// Session through neither.
fn top_level_session(canonical_root: &Path, path: &Path) -> Option<SessionId> {
    let canonical = canonical_or_as_given(path);
    let rel = canonical.strip_prefix(canonical_root).ok()?;
    let mut components = rel.components();
    match (components.next(), components.next(), components.next()) {
        (Some(_), Some(file_name), None) => {
            parse_session_file_name(&file_name.as_os_str().to_string_lossy())
        }
        _ => None,
    }
}

/// One reading of omp's per-terminal breadcrumb: the Session it names and when it was last written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breadcrumb {
    /// The Session (the rule of [`breadcrumb`]: a top-level `<ts>_<uuid>.jsonl` under this agent dir's
    /// `sessions/`).
    pub session: SessionId,
    /// The file's mtime in whole milliseconds, read on the open handle before and after its bytes and `None` unless
    /// both readings agree (or when the platform gives none): a crumb rewritten during the read has no time.
    pub modified: Option<Timestamp>,
}

impl Breadcrumb {
    /// ADR-0028's 2026-11-16 amendment: whether this crumb names its Session — it was written after the process
    /// started, or, where the OS gives the start only to the whole second (`start.whole_second`), it is not provably
    /// before the start's second. One rule: `modified > start.latest` for a fine start; `modified > start.earliest`
    /// (i.e. at or after the start's second) for a whole-second one. `false` for an unknown mtime, and never `true`
    /// for a crumb provably before the start.
    #[must_use]
    pub fn written_after(&self, start: &ProcessStart) -> bool {
        let Some(modified) = self.modified else {
            return false;
        };
        let bound = if start.whole_second {
            start.earliest
        } else {
            start.latest
        };
        modified > bound
    }
}

/// The crumb for `tty` with its mtime; `None` exactly where the Session cannot be named (a missing, unreadable or
/// malformed crumb, and a tty spelling that names no single device file).
///
/// omp keeps `<agent_dir>/terminal-sessions/<terminalId>` — a **hint**, never proof and never liveness (Arc 13
/// operator ruling Q14; ADR-0028 "The terminal breadcrumb") — rewritten at startup (before the Session file exists,
/// marked `fresh`), when the Session file materializes at the first reply (`fresh` dropped, the same file; measured
/// at 18.12.1), and on every resume, `/new`, fork and move. `terminalId` is omp's own spelling of the tty: the
/// device path without `/dev/`, every `/` replaced by `-` (`pts-7` on Linux, `ttys005` on macOS; both measured). A
/// tty spelled without `/dev/` (the mux's `pts/7`) names the same device. Line 1 is the cwd, line 2 the Session
/// file — resolved against the cwd when relative, as omp resolves it — and it names a Session only when it is a
/// top-level `<ts>_<uuid>.jsonl` under this agent dir's `sessions/`, the open-file channel's rule.
///
/// Crumbs outlive their process, so whether this answer applies to any process at all is the caller's to decide:
/// [`Breadcrumb::written_after`] against the process's start.
#[must_use]
pub fn breadcrumb(agent_dir: &Path, tty: &TtyName) -> Option<Breadcrumb> {
    read_breadcrumb(agent_dir, tty, |file| {
        file.metadata()
            .ok()
            .and_then(|meta| crate::mtime_millis(&meta))
    })
}

/// [`breadcrumb`] with the mtime read injected: `mtime` is asked once before and once after the crumb's bytes, and a
/// crumb whose two readings differ (or are unknown) was being rewritten while it was read — it names a Session but
/// carries no mtime, so [`Breadcrumb::written_after`] is false.
fn read_breadcrumb(
    agent_dir: &Path,
    tty: &TtyName,
    mut mtime: impl FnMut(&std::fs::File) -> Option<Timestamp>,
) -> Option<Breadcrumb> {
    let device = tty.as_str();
    let terminal_id = device
        .strip_prefix("/dev/")
        .unwrap_or(device)
        .replace('/', "-");
    if terminal_id.is_empty() || terminal_id == "." || terminal_id == ".." {
        return None;
    }
    let mut file = std::fs::File::open(
        agent_dir
            .join(TERMINAL_SESSIONS_DIR_NAME)
            .join(&terminal_id),
    )
    .ok()?;
    let first = mtime(&file);
    let mut content = String::new();
    file.read_to_string(&mut content).ok()?;
    let second = mtime(&file);
    let modified = if first == second { first } else { None };
    let mut lines = content.trim().lines();
    let cwd = lines.next()?;
    let session_file = lines.next()?;
    let root = canonical_or_as_given(&agent_dir.join(SESSIONS_DIR_NAME));
    let session = top_level_session(&root, &Path::new(cwd).join(session_file))?;
    Some(Breadcrumb { session, modified })
}

/// Parses omp's argv to extract the session id its selector flags name.
///
/// The selectors are read left to right as omp's own parser reads them (`cli/flag-tables.ts`,
/// measured on omp 19.4.7): `--resume`, `-r`, `--session` and `--restore` all select a Session to
/// resume, the last one given wins, and a bare `--restore` keeps a Session an earlier selector
/// named. Without any of them, `--session-id <uuid>` names the Session the process opens or starts.
/// omp's own `/restart` relaunches as `omp --restore <file>`, which is why `--restore` matters.
///
/// A selector names a Session only when its value is a full session id (a canonical uuid), or a
/// `<ts>_<uuid>.jsonl` basename whose uuid component is the id (an absolute path to the file is
/// reduced to its basename first). Returns `None` for: a prefix or partial id, a bare selector
/// without a following value (the picker), `-c` / `--continue`, `--no-session`, and any argv with
/// no omp executable in it.
///
/// The omp executable is the first token whose final path component is `omp` — not always
/// argv0: recognition also accepts a runtime in front (`bun /tmp/omp`) and an executable path
/// that splits on a space (`/tmp/Application Support/omp`), and a resumed process of every shape
/// it accepts must name its Session (Arc 13 QA-OMP-RESUME-ATTRIBUTION). Flags are read only
/// after that token.
#[must_use]
pub fn omp_session_in_argv(args: &str) -> Option<SessionId> {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    // Where the omp executable sits; with none, this argv is not an omp invocation at all and
    // nothing in it names a Session.
    let executable = tokens.iter().position(|token| {
        Path::new(token)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(token)
            == OMP_BIN
    })?;
    // The words of a Summon prompt follow the end of options and are never a flag.
    let arguments = OPTIONS_END.options(&tokens[executable + 1..]);
    // A sessionless invocation persists nothing a Card could be; whatever else the argv
    // carries, it names no Session.
    if arguments.contains(&NO_SESSION_FLAG) {
        return None;
    }
    let mut selected = Selected::Nothing;
    let mut session_id = None;
    for (index, token) in arguments.iter().enumerate() {
        // omp splits `=` off long options only.
        let (flag, inline) = match token.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (*token, None),
        };
        let rest = arguments.get(index + 1..).unwrap_or_default();
        if flag == SESSION_ID_FLAG {
            // A string flag: it takes the next token whatever it looks like.
            session_id = inline
                .or_else(|| rest.first().copied())
                .filter(|value| is_uuid(value))
                .map(|value| SessionId::new(value.to_owned()));
            continue;
        }
        if ![RESUME_FLAG, RESUME_SHORT_FLAG, SESSION_FLAG, RESTORE_FLAG].contains(&flag) {
            continue;
        }
        // An optional value: the next token, unless it is empty or the next flag.
        let named = match inline {
            Some(value) => Some(resume_value(value, rest)),
            None => rest
                .first()
                .filter(|next| !next.is_empty() && !next.starts_with('-'))
                .map(|first| resume_value(first, rest.get(1..).unwrap_or_default())),
        };
        selected = match (named, flag, selected) {
            (Some(named), _, _) => Selected::Resume(named),
            (None, RESTORE_FLAG, Selected::Resume(Some(kept))) => Selected::Resume(Some(kept)),
            (None, _, _) => Selected::Resume(None),
        };
    }
    match selected {
        Selected::Resume(named) => named,
        Selected::Nothing => session_id,
    }
}

/// What omp's resume selectors chose so far, read left to right ([`omp_session_in_argv`]).
enum Selected {
    /// No selector yet.
    Nothing,
    /// A selector was given: the Session its value names, or `None` for one agentlemancer cannot
    /// read (a prefix, or the picker of a bare selector).
    Resume(Option<SessionId>),
}

/// The Session a resume value names, starting at its first token `first` and possibly continuing
/// into `rest`.
///
/// The process table joins argv with spaces, so a session-file path that holds a space arrives as
/// several tokens (Arc 13 QA-OMP-SPACED-RESUME-VALUE). When `first` alone names nothing, the value
/// is rejoined with single spaces up to the first token ending in `.jsonl`, the file the value
/// must name. A token that starts with `-` ends the value (it is the next flag), so nothing is
/// stitched across a flag; a value that never reaches `.jsonl` names nothing.
fn resume_value(first: &str, rest: &[&str]) -> Option<SessionId> {
    if first.starts_with('-') {
        return None;
    }
    if let Some(id) = resume_value_to_session_id(first) {
        return Some(id);
    }
    let mut joined = first.to_owned();
    for token in rest {
        if token.starts_with('-') {
            return None;
        }
        joined.push(' ');
        joined.push_str(token);
        if Path::new(token)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl"))
        {
            return resume_value_to_session_id(&joined);
        }
    }
    None
}

/// The value following a `--resume`/`-r` flag, reduced to a session id: a full uuid is the
/// id as-is; a `<ts>_<uuid>.jsonl` basename (or a path ending in one) yields its uuid
/// component; anything else is `None`.
fn resume_value_to_session_id(value: &str) -> Option<SessionId> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    // A file basename or a path to one: strip to the last path component, then the
    // `.jsonl` extension, then the `<ts>_` prefix.
    let stem = value
        .rsplit('/')
        .next()
        .and_then(|name| name.strip_suffix(".jsonl"))
        .and_then(|name| name.split_once('_'))
        .map(|(_, uuid)| uuid.to_owned());
    if let Some(uuid) = stem {
        return is_uuid(&uuid).then(|| SessionId::new(uuid));
    }
    is_uuid(value).then(|| SessionId::new(value.to_owned()))
}

/// Whether `text` is a canonical lowercase-UUID shape: 8-4-4-4-12 hex.
fn is_uuid(text: &str) -> bool {
    let bytes = text.bytes();
    let mut group = 0usize;
    let mut digits = 0usize;
    let mut groups = [0usize; 4];
    for (index, byte) in bytes.enumerate() {
        match byte {
            b'-' if index > 0 => {
                if group >= 4 {
                    return false;
                }
                groups[group] = digits;
                group += 1;
                digits = 0;
            }
            b @ (b'0'..=b'9' | b'a'..=b'f') => {
                let _ = b;
                digits += 1;
            }
            _ => return false,
        }
    }
    group == 4 && digits == 12 && groups == [8, 4, 4, 4]
}

/// Parses a `<ts>_<uuid>.jsonl` file name into its session id.
///
/// Returns `Some(SessionId)` only when the name has the shape
/// `<timestamp>_<uuid>.jsonl` and the uuid component is a canonical
/// lowercase-UUID (8-4-4-4-12 hex). Returns `None` for any other name.
fn parse_session_file_name(file_name: &str) -> Option<SessionId> {
    let stem = file_name.strip_suffix(".jsonl")?;
    let (_, uuid_str) = stem.split_once('_')?;
    is_uuid(uuid_str).then(|| SessionId::new(uuid_str.to_owned()))
}

/// A parse failure for one of the two record lines of a Session file.
///
/// Carries the expectation and the finding so [`SkippedSession`] can state them honestly.
#[derive(Debug)]
enum RecordParseError {
    /// Line 1 is not valid JSON.
    Line1NotJson,
    /// Line 1's top-level `"type"` is not `"title"`.
    Line1WrongType(String),
    /// Line 1's top-level `"title"` is present but not a string (Arc 13
    /// QA-OMP-TITLE-RECORD-SHAPE); carries the JSON value as found.
    Line1TitleNotString(String),
    /// Line 2 is not valid JSON.
    Line2NotJson,
    /// Line 2's top-level `"type"` is not `"session"`.
    Line2WrongType(String),
    /// Line 2 has no top-level `"cwd"` string.
    Line2NoCwd,
    /// Lines 1 and 2 do not end within the first [`SESSION_HEAD_LIMIT_BYTES`]; the walk never
    /// reads further, and a cut record is never parsed.
    HeadBeyondLimit,
    /// Line 2's `"cwd"` is a relative path.
    Line2CwdRelative(String),
}

impl RecordParseError {
    fn expected(&self) -> String {
        match self {
            RecordParseError::Line1NotJson => {
                "a JSON title record on line 1 (type \"title\")".to_owned()
            }
            RecordParseError::Line1WrongType(_) => {
                "a JSON object with top-level \"type\": \"title\" on line 1".to_owned()
            }
            RecordParseError::Line1TitleNotString(_) => {
                "a top-level \"title\" string (possibly empty) on line 1".to_owned()
            }
            RecordParseError::Line2NotJson => {
                "a JSON session header on line 2 (type \"session\")".to_owned()
            }
            RecordParseError::Line2WrongType(_) => {
                "a JSON object with top-level \"type\": \"session\" on line 2".to_owned()
            }
            RecordParseError::HeadBeyondLimit => format!(
                "the title record and session header within the first \
                 {SESSION_HEAD_LIMIT_BYTES} bytes"
            ),
            RecordParseError::Line2NoCwd => {
                "a top-level \"cwd\" string (absolute path) on line 2".to_owned()
            }
            RecordParseError::Line2CwdRelative(_) => {
                "an absolute \"cwd\" path on line 2".to_owned()
            }
        }
    }

    fn found(&self) -> String {
        match self {
            RecordParseError::Line1NotJson => "line 1 is not valid JSON".to_owned(),
            RecordParseError::Line1WrongType(t) => format!("line 1 has type {t:?}"),
            RecordParseError::Line1TitleNotString(value) => {
                format!("line 1's title is not a string: {value}")
            }
            RecordParseError::Line2NotJson => "line 2 is not valid JSON".to_owned(),
            RecordParseError::HeadBeyondLimit => {
                format!("line 2 does not end within the first {SESSION_HEAD_LIMIT_BYTES} bytes")
            }
            RecordParseError::Line2WrongType(t) => format!("line 2 has type {t:?}"),
            RecordParseError::Line2NoCwd => "line 2 has no top-level \"cwd\" string".to_owned(),
            RecordParseError::Line2CwdRelative(cwd) => {
                format!("cwd is relative: {cwd}")
            }
        }
    }
}

/// Parses the two record lines of a Session file into `(title, folder)`.
///
/// Line 1 must be a JSON object with top-level `"type": "title"`; its top-level `"title"`
/// string is the Session's title (JSON escapes decoded by the parser; `source` is never
/// required — M10). An absent `"title"` is an empty title, not a failure; a present
/// non-string one (a number, `null`, an object) is a malformed record.
///
/// Line 2 must be a JSON object with top-level `"type": "session"` and a top-level `"cwd"`
/// string that is an absolute path.
///
/// Both lines are bytes as read: a line that is not UTF-8 is not JSON, and says so.
fn parse_session_records(
    title_line: &[u8],
    header_line: &[u8],
) -> Result<(String, PathBuf), RecordParseError> {
    let title_record: Value =
        serde_json::from_slice(title_line).map_err(|_| RecordParseError::Line1NotJson)?;
    let title_type = title_record.get("type").and_then(|v| v.as_str());
    if title_type != Some("title") {
        let found = title_type.unwrap_or("(absent)").to_owned();
        return Err(RecordParseError::Line1WrongType(found));
    }
    let title = match title_record.get("title") {
        None => String::new(),
        Some(Value::String(title)) => title.clone(),
        Some(other) => return Err(RecordParseError::Line1TitleNotString(other.to_string())),
    };

    let header_record: Value =
        serde_json::from_slice(header_line).map_err(|_| RecordParseError::Line2NotJson)?;
    let header_type = header_record.get("type").and_then(|v| v.as_str());
    if header_type != Some("session") {
        let found = header_type.unwrap_or("(absent)").to_owned();
        return Err(RecordParseError::Line2WrongType(found));
    }
    let Some(cwd_str) = header_record.get("cwd").and_then(|v| v.as_str()) else {
        return Err(RecordParseError::Line2NoCwd);
    };
    if !cwd_str.starts_with('/') {
        return Err(RecordParseError::Line2CwdRelative(cwd_str.to_owned()));
    }
    Ok((title, PathBuf::from(cwd_str)))
}

/// The first [`SESSION_HEAD_LIMIT_BYTES`] of a Session file plus one byte, and nothing more.
///
/// One byte past the limit is read so that a line 2 whose newline is the very next byte still
/// counts as ending within the limit — and so that [`split_session_head`] can tell a file that
/// simply ended from one that goes on past what was read.
fn read_session_head(path: &Path) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut head = Vec::new();
    file.take(SESSION_HEAD_LIMIT_BYTES + 1)
        .read_to_end(&mut head)?;
    Ok(head)
}

/// Lines 1 and 2 of a head [`read_session_head`] returned, split on `\n` only.
///
/// A head shorter than the read means the file ended there, so a missing line is empty —
/// exactly what splitting the whole file gave, and [`parse_session_records`] names it. A full
/// read with no end of line 2 in it is [`RecordParseError::HeadBeyondLimit`]: line 2 goes on
/// past what was read, and half a record must not be parsed as if it were whole.
fn split_session_head(head: &[u8]) -> Result<(&[u8], &[u8]), RecordParseError> {
    let (title_line, rest) = match head.iter().position(|&byte| byte == b'\n') {
        Some(end) => (&head[..end], &head[end + 1..]),
        None => (head, &head[head.len()..]),
    };
    match rest.iter().position(|&byte| byte == b'\n') {
        Some(end) => Ok((title_line, &rest[..end])),
        None if head.len() as u64 > SESSION_HEAD_LIMIT_BYTES => {
            Err(RecordParseError::HeadBeyondLimit)
        }
        None => Ok((title_line, rest)),
    }
}

/// Walks the `sessions/` directory, populating `sessions`, `skipped`, and `signals`.
///
/// Depth-2 files matching `<ts>_<uuid>.jsonl` are Sessions. Their title comes from the
/// 256-byte title slot on line 1; their folder from the `cwd` field of the line-2 header.
/// Files that fail to parse are recorded in `skipped`. Every listed session gets a
/// `Touched` signal.
fn walk_sessions(
    entries: impl Iterator<Item = std::result::Result<std::fs::DirEntry, std::io::Error>>,
    sessions: &mut Vec<SessionListing>,
    skipped: &mut Vec<SkippedSession>,
    signals: &mut Vec<SessionSignal>,
) {
    let harness = HarnessKind::Omp;
    for entry in entries.flatten() {
        let slug_dir = entry.path();
        let is_dir = match std::fs::symlink_metadata(&slug_dir) {
            Ok(meta) => meta.is_dir(),
            Err(_) => false,
        };
        if !is_dir {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&slug_dir) else {
            skipped.push(SkippedSession {
                harness,
                path: slug_dir.clone(),
                expected: "a readable slug directory".to_owned(),
                found: "unreadable slug directory".to_owned(),
            });
            continue;
        };
        for file in files.flatten() {
            let name = file.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.to_ascii_lowercase().ends_with(".jsonl") {
                continue;
            }
            let Some(stem) = name_str.strip_suffix(".jsonl") else {
                continue;
            };
            let Some((_, uuid)) = stem.split_once('_') else {
                continue;
            };
            if !is_uuid(uuid) {
                continue;
            }
            let file_path = file.path();
            let Ok(head) = read_session_head(&file_path) else {
                skipped.push(SkippedSession {
                    harness,
                    path: file_path.clone(),
                    expected: "a readable session .jsonl file".to_owned(),
                    found: "unreadable file".to_owned(),
                });
                continue;
            };
            match split_session_head(&head).and_then(|(title_line, header_line)| {
                parse_session_records(title_line, header_line)
            }) {
                Ok((title, folder)) => {
                    sessions.push(SessionListing {
                        id: CardId {
                            harness,
                            session: SessionId::new(uuid.to_owned()),
                        },
                        title,
                        title_is_derived: false,
                        folder,
                        last_active: None,
                    });
                    signals.push(SessionSignal {
                        session: SessionId::new(uuid.to_owned()),
                        source: SignalSource::Transcript,
                        observed_at: None,
                        evidence: Evidence::Touched,
                    });
                }
                Err(err) => {
                    skipped.push(SkippedSession {
                        harness,
                        path: file_path.clone(),
                        expected: err.expected(),
                        found: err.found(),
                    });
                }
            }
        }
    }
}

/// The `HarnessAdapter` implementation for omp.
impl HarnessAdapter for Omp {
    /// Reports the Harness this adapter observes.
    fn harness(&self) -> HarnessKind {
        HarnessKind::Omp
    }

    /// Observes the omp store: depth-2 Sessions under `<agent_dir>/sessions`, with their
    /// titles (line 1) and folders (line 2 header `cwd`).
    ///
    /// An unreadable `sessions/` tree is `HarnessReach::Unreadable` — including one whose
    /// `metadata` itself is denied — and only a tree that is NOT FOUND is `HarnessReach::Absent`
    /// (Arc 13 QA-OMP-UNREADABLE-AS-ABSENT; the same rule as `claude_code`'s store probe).
    /// A claimed file that cannot be parsed is a `skipped` entry naming the path, expectation,
    /// and finding.
    fn observe(&self, now: Timestamp) -> HarnessObservation {
        let harness = self.harness();
        let sessions_root = self.sessions_root();
        let Ok(entries) = std::fs::read_dir(&sessions_root) else {
            let reach = match std::fs::metadata(&sessions_root) {
                Ok(metadata) if metadata.is_dir() => HarnessReach::Unreadable {
                    path: sessions_root,
                    expected: "a readable sessions directory".to_owned(),
                    found: "a sessions directory that could not be listed".to_owned(),
                },
                Ok(_) => HarnessReach::Unreadable {
                    path: sessions_root,
                    expected: "a sessions directory".to_owned(),
                    found: "a non-directory at the sessions path".to_owned(),
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    HarnessReach::Absent {
                        path: sessions_root,
                    }
                }
                Err(error) => HarnessReach::Unreadable {
                    path: sessions_root,
                    expected: "a sessions directory agentlemancer can reach".to_owned(),
                    found: format!("its metadata could not be read ({:?})", error.kind()),
                },
            };
            return HarnessObservation {
                harness,
                at: now,
                reach,
                sessions: Vec::new(),
                signals: Vec::new(),
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            };
        };
        let mut sessions = Vec::new();
        let mut skipped = Vec::new();
        let mut signals = Vec::new();
        walk_sessions(entries, &mut sessions, &mut skipped, &mut signals);
        HarnessObservation {
            harness,
            at: now,
            reach: HarnessReach::Read,
            sessions,
            signals,
            skipped,
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }
    }

    /// `omp --resume <session-id>` — or `<configured path> --resume <session-id>` when
    /// `[programs] omp` names one ([`Self::harness_spelling`]).
    fn resume_argv(&self, session: &SessionId) -> Argv {
        Argv::new(
            self.harness_spelling(),
            vec![RESUME_FLAG.to_owned(), session.as_str().to_owned()],
        )
    }

    /// With no prompt, a bare `omp`: the new Session's id is minted by omp and learned from a
    /// later observation pass. With one, `omp -- <prompt>` — the prompt as one argument after
    /// the `--` that ends omp's options (measured, C1: every prompt, a leading `-` and
    /// flag-shaped prose included, is omp's literal first message in this form; `@` and `/`
    /// are plain text).
    fn summon_argv(&self, prompt: Option<&SummonPrompt>) -> Argv {
        let args = prompt.map_or_else(Vec::new, |prompt| {
            vec![
                options_end::TERMINATOR.to_owned(),
                prompt.as_str().to_owned(),
            ]
        });
        Argv::new(self.harness_spelling(), args)
    }

    /// [`Self::resume_argv`] read in reverse: the Session omp's selector flags name
    /// ([`omp_session_in_argv`]: `--resume`/`-r`/`--session`/`--restore`, else `--session-id`).
    ///
    /// omp's Sessions have no other start signal that names an id: the selectors are the one
    /// place the process's own record of how it was invoked names the Session, and they are a
    /// hint only until the fd channel corroborates or overrides it (stale-argv, Q1 item 1).
    fn session_in_argv(&self, args: &str) -> Option<SessionId> {
        omp_session_in_argv(args)
    }

    /// Always `RenameError::Unsupported` for omp: there is no native rename to write
    /// through, so the honest answer is "this harness can't do it" rather than a false
    /// `Ok`. The local alias still applies (the shell's business, not this adapter's).
    fn rename_session(&self, _session: &SessionId, _title: &str) -> Result<(), RenameError> {
        Err(RenameError::Unsupported {
            harness: self.harness(),
        })
    }

    /// Plans the omp Integration: the generated extension file at
    /// `<agent_dir>/extensions/agentlemancer.js`, with [`OMP_EXTENSION_MARKER`] as its first
    /// line.
    ///
    /// One file, no config edit: a project-level `extensions:` array would replace the
    /// user-level one, so the user-level file is the only safe install target. Refuses a
    /// stranger's file at that path (Fail at Install Time).
    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError> {
        let path = self.extension_path();
        let before = crate::install::read_existing(&path)?;
        if let Some(existing) = &before
            && !crate::install::is_generated(existing)
        {
            return Err(crate::install::foreign_file_error(&path, existing));
        }
        // The one spelling of the file's content ([`Omp::extension_source`]), so what install
        // writes and what `gentle doctor` compares against are the same call, not two renderings.
        let after = self
            .extension_source()
            .ok_or_else(|| IntegrationError::ConfigUnexpected {
                path: self.extension_path(),
                expected: "an agentlemancer binary and events root spelled in UTF-8".to_owned(),
                found: format!(
                    "{} / {}",
                    self.agentlemancer_bin.display(),
                    self.events_root.display()
                ),
            })?;
        Ok(InstallPlan {
            harness: self.harness(),
            writes: crate::install::planned_write(&path, before, after)
                .into_iter()
                .collect(),
        })
    }

    /// Applies a plan through the shared write machinery (`crate::install::apply`).
    fn apply_integration(&self, plan: &InstallPlan) -> Result<(), IntegrationError> {
        crate::install::apply(plan, self.harness())
    }

    /// Removes the generated extension file, recognizing it by its marker
    /// (`crate::install::is_generated`) and leaving a stranger's file at its path untouched.
    /// Idempotent: uninstalling twice is a no-op the second time.
    fn uninstall_integration(&self) -> Result<(), IntegrationError> {
        crate::install::remove_generated_file(&self.extension_path())
    }
}

#[cfg(test)]
mod tests {
    use super::{Omp, omp_session_in_argv, prompt_refusal};
    use agentlemancer_core::ports::{HarnessAdapter as _, SummonPrompt};
    use std::path::PathBuf;

    fn adapter() -> Omp {
        Omp::new(
            PathBuf::from("/agent"),
            PathBuf::from("/bin/agentlemancer"),
            PathBuf::from("/events"),
        )
    }

    #[test]
    fn a_prompt_is_one_argument_after_the_double_dash_and_the_last_word() {
        for prompt in [
            "Fix the bug",
            "-x",
            "--print this sentence please",
            "@notes.txt summarize",
            "/help",
            "commit",
            "line one\nline two",
            "it's $HOME; `id`",
        ] {
            let prompt = SummonPrompt::new(prompt.to_owned()).unwrap_or_else(|| panic!("{prompt}"));
            assert_eq!(
                adapter().summon_argv(Some(&prompt)).to_vec(),
                vec![
                    "omp".to_owned(),
                    "--".to_owned(),
                    prompt.as_str().to_owned()
                ]
            );
        }
        assert_eq!(adapter().summon_argv(None).to_vec(), vec!["omp".to_owned()]);
    }

    #[test]
    fn omp_refuses_no_prompt() {
        for prompt in ["commit", "/help", "@x", "-p", "--version"] {
            assert_eq!(prompt_refusal(prompt), None, "{prompt}");
        }
    }

    #[test]
    fn a_session_id_after_the_end_of_options_is_a_prompts_word() {
        let id = "0197c1b2-0000-7000-8000-000000000001";
        assert!(omp_session_in_argv(&format!("omp --resume {id}")).is_some());
        assert_eq!(
            omp_session_in_argv(&format!("omp -- explain --resume {id} please")),
            None
        );
    }
}

#[cfg(test)]
mod breadcrumb_tests {
    #![expect(
        clippy::expect_used,
        reason = "a test's failed `expect` is its failure, named by its message"
    )]

    use super::{Breadcrumb, breadcrumb, read_breadcrumb};
    use agentlemancer_core::domain::{SessionId, Timestamp};
    use agentlemancer_core::ports::{ProcessStart, TtyName};

    fn crumb(modified: Option<i64>) -> Breadcrumb {
        Breadcrumb {
            session: SessionId::new("s".to_owned()),
            modified: modified.map(Timestamp::new),
        }
    }

    fn start(earliest: i64, latest: i64, whole_second: bool) -> ProcessStart {
        ProcessStart {
            earliest: Timestamp::new(earliest),
            latest: Timestamp::new(latest),
            whole_second,
        }
    }

    #[test]
    fn an_unknown_mtime_never_names() {
        assert!(!crumb(None).written_after(&start(0, 20, false)));
        assert!(!crumb(None).written_after(&start(0, 1_000, true)));
    }

    #[test]
    fn a_fine_start_needs_an_mtime_past_latest() {
        let fine = start(990, 1_020, false);
        assert!(!crumb(Some(500)).written_after(&fine), "before the start");
        assert!(
            !crumb(Some(1_005)).written_after(&fine),
            "inside the interval"
        );
        assert!(!crumb(Some(1_020)).written_after(&fine), "at latest");
        assert!(crumb(Some(1_021)).written_after(&fine), "past latest");
    }

    #[test]
    fn a_whole_second_start_names_from_its_second_on() {
        // S = 1 000: `[S − 1 ms, S + 1 000 ms]`.
        let second = start(999, 2_000, true);
        assert!(!crumb(Some(999)).written_after(&second), "S − 1 ms");
        assert!(!crumb(Some(0)).written_after(&second), "a second earlier");
        assert!(crumb(Some(1_000)).written_after(&second), "at S");
        assert!(
            crumb(Some(1_500)).written_after(&second),
            "inside the second"
        );
        assert!(crumb(Some(2_001)).written_after(&second), "after it");
    }

    /// A crumb whose mtime moved while its bytes were read was being rewritten: it keeps its Session but no mtime,
    /// so it can never prove it is newer than a process.
    #[test]
    fn a_crumb_whose_mtime_moves_during_its_read_has_none_and_names_nothing() {
        let agent = tempfile::tempdir().expect("temp dir");
        let tty = TtyName::new("/dev/pts/7".to_owned());
        let sessions = agent.path().join("sessions").join("-git-proj");
        std::fs::create_dir_all(&sessions).expect("sessions");
        let file =
            sessions.join("2026-10-04T16-33-33-394Z_01a107c3-78d2-706b-991e-cc4d842ea131.jsonl");
        std::fs::write(&file, "").expect("session file");
        let crumbs = agent.path().join("terminal-sessions");
        std::fs::create_dir_all(&crumbs).expect("crumbs");
        std::fs::write(
            crumbs.join("pts-7"),
            format!("/git/proj\n{}\n", file.display()),
        )
        .expect("crumb");
        let fresh = start(0, 20, false);
        let scripted = |readings: [Option<i64>; 2]| {
            let mut left = readings.into_iter();
            read_breadcrumb(agent.path(), &tty, move |_| {
                left.next().flatten().map(Timestamp::new)
            })
            .expect("a crumb naming a Session")
        };
        let steady = scripted([Some(5_000), Some(5_000)]);
        assert_eq!(steady.modified, Some(Timestamp::new(5_000)));
        assert!(steady.written_after(&fresh));
        for moved in [
            [Some(5_000), Some(6_000)],
            [Some(6_000), Some(5_000)],
            [Some(5_000), None],
            [None, Some(5_000)],
        ] {
            let read = scripted(moved);
            assert_eq!(read.modified, None, "{moved:?}");
            assert!(!read.written_after(&fresh), "{moved:?}");
        }
    }

    #[test]
    fn the_crumb_carries_the_files_mtime_and_a_missing_one_is_none() {
        let agent = tempfile::tempdir().expect("temp dir");
        let tty = TtyName::new("/dev/pts/7".to_owned());
        assert_eq!(breadcrumb(agent.path(), &tty), None);
        let sessions = agent.path().join("sessions").join("-git-proj");
        std::fs::create_dir_all(&sessions).expect("sessions");
        let file =
            sessions.join("2026-10-04T16-33-33-394Z_01a107c3-78d2-706b-991e-cc4d842ea131.jsonl");
        std::fs::write(&file, "").expect("session file");
        let crumbs = agent.path().join("terminal-sessions");
        std::fs::create_dir_all(&crumbs).expect("crumbs");
        std::fs::write(
            crumbs.join("pts-7"),
            format!("/git/proj\n{}\n", file.display()),
        )
        .expect("crumb");
        let read = breadcrumb(agent.path(), &tty).expect("a crumb naming a Session");
        let meta = std::fs::metadata(crumbs.join("pts-7")).expect("meta");
        assert_eq!(read.modified, crate::mtime_millis(&meta));
        assert!(read.modified.is_some());
        assert_eq!(
            read.session.as_str(),
            "01a107c3-78d2-706b-991e-cc4d842ea131"
        );
    }
}
