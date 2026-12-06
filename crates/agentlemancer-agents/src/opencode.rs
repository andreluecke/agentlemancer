//! opencode behind the `HarnessAdapter` seam: its `SQLite` session store read as a slice
//! of the Catalog, and the plugin Integration.
//!
//! Every root is injected — the data directory holding the database and the plugin directory
//! are separate arguments precisely because they are separate places on a real machine
//! (`~/.local/share/opencode` and `~/.config/opencode/plugins`), and because a test must be
//! able to point both at a temp directory and never at the developer's own opencode
//! (PRINCIPLES.md "Testing").
//!
//! # Documented assumptions about opencode (researched 2026-08)
//!
//! Another harness's internals, expected to drift (Hyrum's Law). Each degrades to a recorded
//! absence, never to a guess.
//!
//! ```text
//! <opencode_data>/opencode.db        # SQLite: table `session`
//! <plugin_dir>/agentlemancer.js       # the Integration — a file agentlemancer generates whole
//! ```
//!
//! 1. **`session` is the Catalog table**, with at least the columns `id` (the Session id
//!    `opencode --session` takes), `directory` (the folder it runs in), and `title` (opencode's
//!    own name for it). A missing column is not a partial read: the whole store is reported
//!    `HarnessReach::Unreadable` naming the column, because a Catalog built from a table whose
//!    shape we misunderstood is worse than no Catalog at all.
//! 2. **`OPTIONAL_UPDATED_COLUMN` is Unix epoch milliseconds when present.** Used for
//!    `SessionListing::last_active` and to stamp the corroborating signal. When the column is
//!    absent, or a row's value is not an integer, the stamp is `None` — an unstamped signal can
//!    never be treated as fresh, and no clock reading is substituted for it.
//! 3. **A row says nothing about what a Session is *doing*.** opencode's own state lives in its
//!    running server, not in this table, so the only evidence a row can honestly carry is
//!    `Evidence::Touched`. Waiting and Idle for opencode come from the plugin's events, never
//!    from here (ADR-0002).
//! 4. **`--session <id>` resumes a Session**, and a bare `opencode` starts a fresh one.
//!
//! 4a. **A row with a non-null `parent_id` is a task-tool subagent run, not a Session a human
//!    has** (`ADR-0012`, probed 2026-08-11). opencode stores subagent conversations as ordinary
//!    rows of this same table, marked by an indexed `parent_id` column it surfaces as
//!    `Session.parentID` and sets *only* from the task tool. Its own picker, `--continue`, and
//!    API all filter `parent_id IS NULL`, and so does this adapter's Catalog: without the filter,
//!    the moment a user runs a subagent agentlemancer mints a Card for a conversation nobody can
//!    resume. A subagent row is not merely left out, either: its id is reported positively as a
//!    `HarnessObservation::non_sessions` entry, because the plugin forwards the subagent's
//!    `session.created`/`session.idle` from inside its parent's process and pane, and only a
//!    positive classification lets `reconcile` tell those events from a root Session that is
//!    simply not in the table yet (issue #1). **The column is optional by contract** — a store
//!    whose schema does not have it reads every row as a Session and classifies nothing, which is
//!    exactly the old behaviour, because emptying the Catalog over a column that moved would be
//!    far worse than listing a few extra rows.
//!
//!    A **fork** is the opposite case and needs nothing: `--fork`, the TUI's fork, and the fork
//!    endpoint all create independent root sessions with no `parentID` and a `" (fork #N)"` title
//!    suffix. Two Cards is the correct answer there, and two Cards is what the absence of a
//!    `parent_id` already produces. opencode's compaction is likewise strictly **in place** — the
//!    summary is an appended message in the same Session and the id never changes — so opencode
//!    has no **Lineage** at all and reports none (`ADR-0012`).
//! 5. **Plugins are `.js` files in the plugin directory**, loaded by opencode's own runtime,
//!    which hands each one an event stream. An event carries a `type` and a `properties`
//!    object; the Session it concerns is `properties.sessionID` when it is there, and
//!    `properties.info.id` on the events whose payload nests it (opencode's own SDK types
//!    spell `session.created` both ways across generations).
//! 6. **No plugin event says that opencode exited**, and this is a verified absence rather
//!    than a gap left to fill later (researched 2026-08 against opencode's event schema).
//!    `session.deleted` means a Session was removed from storage, which is a destructive user
//!    action and not a quit. The two events that *do* fire when opencode goes away —
//!    `global.disposed`, whose payload is empty, and `server.instance.disposed`, which carries
//!    only a directory — name no Session, so nothing could attribute them to a Card; opencode's
//!    plugin runtime also drops events that carry no `location.directory` before they reach a
//!    plugin at all. The `dispose` *hook* in opencode's plugin API is teardown for the plugin
//!    itself and likewise names no Session. A quit opencode Session therefore reaches `Dead`
//!    the way `core::reconcile`'s Rule L says it should — through the absence of live-process
//!    evidence in a tick — and this adapter reports no exit event, because it has none to
//!    report and inventing one would be the lie the prime directive forbids.
//!
//! # What the plugin reports, and what it deliberately never sees
//!
//! The generated plugin is not a general event forwarder. Two limits are part of the content
//! contract, both enforced *inside opencode* so that anything excluded never reaches agentlemancer
//! at all:
//!
//! - **An allow-list of events**, `REPORTED_EVENTS`: the two ADR-0002 names
//!   (`permission.asked` → Waiting, `session.idle` → Idle) plus `session.created` → Started,
//!   which is what makes a Session visible before its first reply. No speculative lifecycle
//!   names are guessed at here — an event nobody has verified would be a hook that never fires,
//!   or worse, one that fires far more often than expected.
//! - **Four fixed payload fields** — `type`, `session`, `directory`, `pane` — and no
//!   `properties` passthrough. An opencode event's `properties` can carry conversation text,
//!   and agentlemancer's event files are append-only, long-lived, and a one-way door (ADR-0002):
//!   whatever is written there is written forever, into a file the user did not choose the
//!   shape of. Forwarding a blob "because the reporter can sort it out later" would put other
//!   people's prompts in it. The session id is forwarded only when it is a string, so no
//!   object can ride along inside that field either.
//!
//! Changing either limit changes what installed plugins write, so it moves
//! `install::GENERATED_MARKER`'s version (`v4` is this contract under the new name).
//!
//! # How the database is opened, and why not `immutable`
//!
//! Read-only (`SQLITE_OPEN_READ_ONLY`), one connection per `observe`, closed before it
//! returns. Read-only is what "do no harm to the observed" requires: agentlemancer never writes to,
//! checkpoints, or vacuums another harness's database, and never creates one that is not there
//! (a missing file is `HarnessReach::Absent`, not an empty database agentlemancer brought into
//! existence).
//!
//! The database is opened read-only, and deliberately **not** with `immutable=1`:
//! `immutable=1` is a *promise to `SQLite` that the file cannot change while it is open*, and
//! opencode writes to this database whenever the user types. Making that promise falsely does
//! not merely risk a `SQLITE_BUSY` — it lets `SQLite` skip locking and trust cached pages, whose
//! failure mode is silently garbled rows, i.e. a fabricated Catalog. Read-only alone gives the
//! do-no-harm guarantee, and it turns contention into an honest, retriable
//! `HarnessReach::Unreadable` instead.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, HarnessKind, SessionId, SessionListing, SkippedSession, Timestamp, scrub_title_text,
};
use agentlemancer_core::options_end::OptionsEnd;
use agentlemancer_core::ports::{
    Argv, Evidence, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan,
    IntegrationError, PlannedWrite, PromptRefusal, RenameError, SessionSignal, SignalSource,
    SummonPrompt,
};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, Row};
use serde_json::{Map, Value};

use crate::install::{GENERATED_MARKER, GENERATED_TUI_MARKER, MANIFEST_MARKER_KEY};
use crate::{describe_shape, hook};

mod ledger;
pub use ledger::{
    CATALOG_CACHE_FILE_NAME, LEDGER_QUERIES, MIN_SIDE_CHUNK_BYTES, OpencodeConfigEnv,
    OpencodeLedgerReader, OpencodeLedgerRoots,
};

/// The database file under `opencode_data`.
pub const DATABASE_FILE_NAME: &str = "opencode.db";

/// The table holding one row per Session.
pub const SESSION_TABLE: &str = "session";

/// The column holding the Session id `opencode --session` takes.
pub const ID_COLUMN: &str = "id";

/// The column holding the folder a Session runs in.
pub const DIRECTORY_COLUMN: &str = "directory";

/// The column holding opencode's own title for a Session.
pub const TITLE_COLUMN: &str = "title";

/// The column read for `SessionListing::last_active` **when the table has it**.
///
/// Optional by contract: opencode may rename or drop it, and losing a timestamp must not cost
/// the whole Catalog. Absent column, or a row whose value is not an integer, yields `None`.
pub const OPTIONAL_UPDATED_COLUMN: &str = "time_updated";

/// The column marking a row as a **task-tool subagent run** rather than a Session a human has
/// (module docs, assumption 4a; `ADR-0012`).
///
/// Optional by contract, exactly like [`OPTIONAL_UPDATED_COLUMN`]: when the schema does not carry
/// it, no filter is applied and the Catalog is what it has always been. A column that moved must
/// degrade to the old behaviour, never to an empty Catalog.
pub const OPTIONAL_PARENT_COLUMN: &str = "parent_id";

/// The harness to exec for Summon and Resurrect — a bare name, never a stored path.
///
/// Resolved by the **login shell** every spawn runs through (`ADR-0010`,
/// `agentlemancer_system::login_shell`), not by whatever `PATH` the mux server inherited. This is the
/// harness the 2026-08-10 incident was about: `~/.opencode/bin` is on no bare `PATH`, so a
/// Resurrect issued from a Dock-launched `WezTerm` died on arrival. A user who wants no
/// resolution at all names the path themselves with `[programs] opencode`
/// ([`Opencode::with_program`]).
pub const OPENCODE_BIN: &str = "opencode";

/// The flag that resumes a Session by id.
pub const SESSION_FLAG: &str = "--session";

/// The prefix of the one word a Summon prompt travels in: `--prompt=<prompt>`.
pub const PROMPT_FLAG_EQUALS: &str = "--prompt=";

/// Where opencode's own options end in an observed command line: from the first
/// [`PROMPT_FLAG_EQUALS`] word on. A prompt's words are never a flag or a Session id.
pub const OPTIONS_END: OptionsEnd = OptionsEnd::PromptWord(PROMPT_FLAG_EQUALS);

/// Why opencode cannot start with `prompt` as its literal first message: a prompt that starts
/// with `/` stays in the TUI's input box and is never submitted, so no session starts (measured,
/// C1). Every other prompt is its literal first message.
#[must_use]
pub fn prompt_refusal(prompt: &str) -> Option<PromptRefusal> {
    prompt.starts_with('/').then_some(PromptRefusal::SlashFirst)
}

/// The Session named by an `opencode --session <id>` command line, or `None`
/// (`HarnessAdapter::session_in_argv` for this harness; `ADR-0002`'s 2026-08-09 addendum).
///
/// `args` is a whole argv, space-joined, exactly as `ProcessObservation::args` carries it. Free
/// function rather than a method so the parse is testable — and readable — on its own, and so the
/// trait implementation is one line that cannot grow a second rule.
///
/// **Positive recognition only.** Two spellings are recognized, both exact:
/// [`SESSION_FLAG`] as a whole token followed by a separate argument, and `--session=<id>` as one
/// token. The first is what [`Opencode::resume_argv`] writes; the second is what a user typing
/// their own resume plausibly writes, and recognizing it is still an exact match rather than a
/// guess. Nothing else matches — no substring search, no "the last argument that looks like an
/// id", no bare `-s`.
///
/// `None`, honestly, for every one of: no flag, a flag with nothing after it, a flag followed by
/// another flag (the id is missing, not empty), an empty id, and **more than one occurrence of the
/// flag** — a command line that names two Sessions names none, the same `single(...)` discipline
/// `core::reconcile` applies wherever ambiguity could aim something.
///
/// Nothing here checks that the id exists: an id no Session in the Catalog carries contributes
/// nothing downstream, because `reconcile` only ever *matches* this against Cards it already
/// knows and never mints one from it.
#[must_use]
pub fn session_in_argv(args: &str) -> Option<SessionId> {
    let with_equals = format!("{SESSION_FLAG}=");
    let all_tokens: Vec<&str> = args.split_whitespace().collect();
    // Options end at the Summon prompt's `--prompt=` word, searched only after opencode's own
    // executable; a row that never spells the binary (recognised by `ucomm` alone) is read whole.
    let tokens: Vec<&str> = match all_tokens.iter().position(|token| {
        Path::new(token)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(token)
            == OPENCODE_BIN
    }) {
        Some(executable) => {
            let mut tokens = all_tokens[..=executable].to_vec();
            tokens.extend_from_slice(OPTIONS_END.options(&all_tokens[executable + 1..]));
            tokens
        }
        None => all_tokens,
    };
    let mut tokens = tokens.into_iter().peekable();
    let mut found: Option<&str> = None;
    while let Some(token) = tokens.next() {
        let candidate = if token == SESSION_FLAG {
            // A following token that is itself a flag means the id is absent, not empty.
            match tokens.peek() {
                Some(next) if !next.is_empty() && !next.starts_with('-') => Some(*next),
                _ => return None,
            }
        } else if let Some(rest) = token.strip_prefix(with_equals.as_str()) {
            if rest.is_empty() {
                return None;
            }
            Some(rest)
        } else {
            None
        };
        if let Some(candidate) = candidate {
            if found.is_some() {
                // Two Sessions named on one command line: ambiguity mints nothing.
                return None;
            }
            found = Some(candidate);
        }
    }
    found.map(|id| SessionId::new(id.to_owned()))
}

/// The file the plugin Integration writes, inside the injected plugin directory.
pub const PLUGIN_FILE_NAME: &str = "agentlemancer.js";

/// The opencode events the generated plugin reports, and the only ones it reports.
///
/// Three names, each verified against opencode's own event schema rather than guessed:
///
/// - `session.created` — a Session was created. Without it a freshly started opencode Session
///   was invisible to agentlemancer until the agent's *first reply*, because nothing else fires
///   before then and nothing else carries the new Session's id, folder, and pane.
/// - `permission.asked` — the signal that distinguishes Waiting, the state that summons a
///   human, from Busy.
/// - `session.idle` — Idle.
///
/// Nothing else is listed. A guessed event name either never fires (a silent gap agentlemancer shows
/// as `Unknown`, which is at least honest) or fires far more often than expected, spawning a
/// reporter inside the user's session for every token — which is why the high-frequency
/// spellings opencode also publishes (`message.part.updated`, `session.updated`, the whole
/// `session.next.*` family) are deliberately absent.
///
/// Add-only, and adding one moves `install::GENERATED_MARKER`'s version.
///
/// The allow-list is applied *inside* opencode, before anything is spawned, so an event that is
/// not here costs the observed harness nothing at all.
pub const REPORTED_EVENTS: [&str; 3] = ["session.created", "permission.asked", "session.idle"];

/// The directory name of the generated TUI plugin package, inside agentlemancer's **own** data dir
/// (`ADR-0011`).
///
/// Deliberately not inside opencode's config directory. opencode already manages a `package.json`,
/// a `node_modules` and a `.gitignore` there for its own plugin SDK, and agentlemancer adds nothing to
/// another harness's tree but the one config line that points at this one. The spec written into
/// `tui.json` is an absolute path, so the location is free — and a directory agentlemancer owns
/// outright is a directory uninstall can reason about without ambiguity.
pub const TUI_PACKAGE_DIR_NAME: &str = "opencode-tui";

/// The manifest file of the generated TUI package — the file opencode's loader requires to be
/// there at all (`Plugin directory … is missing package.json or index file`, verbatim from
/// opencode 1.18.16).
pub const TUI_MANIFEST_FILE_NAME: &str = "package.json";

/// The entry file of the generated TUI package, named by its manifest's `exports["./tui"]`.
pub const TUI_ENTRY_FILE_NAME: &str = "tui.js";

/// The `name` field of the generated TUI package's manifest.
pub const TUI_PACKAGE_NAME: &str = "agentlemancer-opencode-tui";

/// opencode's config file for **TUI** plugins — `tui.json` in its config directory, *not*
/// `opencode.json` (`ADR-0011`'s install-path probe).
///
/// opencode picks a config file by plugin kind: a `server` target is written to `opencode.json`,
/// a `tui` target to this one, and the two loaders are separate. Putting the entry in the other
/// file is what made ADR-0002's addendum conclude, wrongly, that a config entry could not
/// activate a TUI plugin at all.
pub const TUI_CONFIG_FILE_NAME: &str = "tui.json";

/// The alternative spelling of [`TUI_CONFIG_FILE_NAME`] that opencode also reads.
///
/// Its loader reads **both** `tui.json` and `tui.jsonc` and merges them, and its own installer
/// prefers whichever already exists. agentlemancer matches that rule exactly rather than inventing a
/// second one, so an install never lands in a file opencode would have skipped.
pub const TUI_CONFIG_ALT_FILE_NAME: &str = "tui.jsonc";

/// The array in [`TUI_CONFIG_FILE_NAME`] holding one entry per TUI plugin.
pub const TUI_CONFIG_PLUGIN_KEY: &str = "plugin";

/// How often the generated TUI plugin reads `api.route.current`, in milliseconds.
///
/// A poll rather than a subscription because opencode's TUI plugin API has **nothing to
/// subscribe to**: `route` exposes exactly `register`, `navigate`, and a `current` getter, and a
/// user-driven Session switch publishes no event on any bus (`ADR-0011`, findings 4).
///
/// Two seconds, and the trade-off both ways rather than a tuned number. It costs one property
/// read and one string comparison per tick on the user's render thread — no allocation that
/// survives the call, no I/O, and **no spawn unless the answer changed**. It is not made shorter
/// because the event only matters after a *human* switched Session and is now reading the screen.
/// It is not made longer because between the switch and the next tick agentlemancer believes the pane
/// still hosts the previous Session — a claim that is wrong, and one that Jump, Call and Slay aim
/// by. The interval is the width of that window.
pub const ROUTE_POLL_MILLIS: u64 = 2_000;

/// The longest Session id the generated TUI plugin will report.
///
/// The same 256-character limit used for event-log notes, and applied with the **opposite** rule:
/// a note is a hint about one event and may be truncated, but an identity may not be — a shortened
/// id is a *different* id, which is a lie about which Card an event belongs to. So an id longer
/// than this is not reported at all.
pub const MAX_SESSION_CHARS: usize = 256;

/// opencode behind the Adapter seam.
///
/// Holds only paths: no connection, no cache. Each `observe` opens the database fresh, so this
/// value can never serve rows from a store that has since changed, and it is safe to share
/// across the shell's threads.
#[derive(Debug, Clone)]
pub struct Opencode {
    /// The directory holding `opencode.db` — `~/.local/share/opencode` in production.
    data_dir: PathBuf,
    /// The directory opencode loads plugins from — `~/.config/opencode/plugins` in production.
    plugin_dir: PathBuf,
    /// opencode's own configuration directory — the parent of `plugin_dir`, and where
    /// [`TUI_CONFIG_FILE_NAME`]/[`TUI_CONFIG_ALT_FILE_NAME`] live (`ADR-0011`).
    config_dir: PathBuf,
    /// agentlemancer's own directory for the generated TUI plugin package — never inside `config_dir`
    /// (`ADR-0011`, [`TUI_PACKAGE_DIR_NAME`]'s docs).
    tui_package_dir: PathBuf,
    /// The agentlemancer binary the generated plugin spawns.
    agentlemancer_bin: PathBuf,
    /// The event-log root the reporter appends to, pinned into the plugin's argv.
    events_root: PathBuf,
    /// What Summon and Resurrect exec, when the user named it themselves
    /// (`[programs] opencode` in `config.toml`, `ADR-0010`). `None` — the default — is
    /// [`OPENCODE_BIN`], resolved by the login shell every spawn runs through.
    harness: Option<String>,
}

impl Opencode {
    /// An adapter reading `<opencode_data>/opencode.db`, whose Integrations are a server plugin
    /// in `plugin_dir` and a TUI plugin package in `tui_package_dir` — both spawning
    /// `agentlemancer_bin` and reporting into `events_root` — plus a `tui.json`/`tui.jsonc` edit in
    /// `config_dir` (`ADR-0011`).
    ///
    /// Pure: nothing is opened, created, or validated here. A missing database is an answer
    /// (`HarnessReach::Absent`) that `observe` gives, not a construction-time failure — opencode
    /// may be installed while agentlemancer runs.
    #[must_use]
    pub fn new(
        opencode_data: PathBuf,
        plugin_dir: PathBuf,
        config_dir: PathBuf,
        tui_package_dir: PathBuf,
        agentlemancer_bin: PathBuf,
        events_root: PathBuf,
    ) -> Self {
        Self {
            data_dir: opencode_data,
            plugin_dir,
            config_dir,
            tui_package_dir,
            agentlemancer_bin,
            events_root,
            harness: None,
        }
    }

    /// Execs `harness` for Summon and Resurrect instead of a bare [`OPENCODE_BIN`] — the
    /// `[programs] opencode` config override (`ADR-0010`), and the one this project's own
    /// incident was about: `~/.opencode/bin/opencode` is on no login shell's `PATH` until an rc
    /// file puts it there.
    ///
    /// Takes the spelling **verbatim** and validates nothing: `agentlemancer::config` has already
    /// refused anything that is not an absolute path, at startup (Fail at Install Time). Whether
    /// that path still exists is discovered when it is exec'd, and reported as the spawn's own
    /// failure.
    ///
    /// The override changes only *which* harness is exec'd, never *how*: the spawn still runs
    /// through the login shell (`agentlemancer_system::login_shell`).
    #[must_use]
    pub fn with_program(self, harness: String) -> Self {
        Self {
            harness: Some(harness),
            ..self
        }
    }

    /// The spelling Summon and Resurrect exec: the `[programs] opencode` override, or
    /// [`OPENCODE_BIN`] for the login shell to resolve.
    #[must_use]
    pub fn harness_spelling(&self) -> String {
        self.harness
            .clone()
            .unwrap_or_else(|| OPENCODE_BIN.to_owned())
    }

    /// The database this adapter reads, `<opencode_data>/opencode.db` — the store
    /// `HarnessReach` describes.
    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join(DATABASE_FILE_NAME)
    }

    /// The plugin file the Integration writes, `<plugin_dir>/agentlemancer.js`.
    #[must_use]
    pub fn plugin_path(&self) -> PathBuf {
        self.plugin_dir.join(PLUGIN_FILE_NAME)
    }

    /// The generated TUI package's manifest, `<tui_package_dir>/`[`TUI_MANIFEST_FILE_NAME`].
    #[must_use]
    pub fn tui_manifest_path(&self) -> PathBuf {
        self.tui_package_dir.join(TUI_MANIFEST_FILE_NAME)
    }

    /// The generated TUI package's entry file, `<tui_package_dir>/`[`TUI_ENTRY_FILE_NAME`].
    #[must_use]
    pub fn tui_entry_path(&self) -> PathBuf {
        self.tui_package_dir.join(TUI_ENTRY_FILE_NAME)
    }

    /// The directory the generated TUI package lives in — the exact path
    /// [`Self::plan_integration_install`] writes into `tui.json`'s `plugin` array.
    #[must_use]
    pub fn tui_package_dir(&self) -> &Path {
        &self.tui_package_dir
    }

    /// The two files opencode's own TUI-config loader reads, in the order
    /// [`Self::plan_integration_install`] prefers them: `tui.json` first, `tui.jsonc` second
    /// (`ADR-0011`'s install-path probe — "target selection mirrors opencode's own: first
    /// existing of `tui.json`/`tui.jsonc`, else create `tui.json`").
    #[must_use]
    pub fn tui_config_candidates(&self) -> [PathBuf; 2] {
        [
            self.config_dir.join(TUI_CONFIG_FILE_NAME),
            self.config_dir.join(TUI_CONFIG_ALT_FILE_NAME),
        ]
    }

    /// The exact content the Integration writes into `plugin_path`, or `None` when an injected
    /// path is not valid UTF-8 and therefore cannot be embedded in JavaScript source.
    ///
    /// Shown verbatim in the `InstallPlan` before the user confirms — this *is* the plan's
    /// `after` content, not a description of it (Fail at Install Time). Public so the CLI can
    /// show it and tests can pin it.
    ///
    /// The generated code is deliberately minimal and total: it drops every event outside
    /// `REPORTED_EVENTS` without spawning anything, and for the rest spawns the reporter
    /// detached with stdout and stderr discarded, writes one four-field JSON payload to its
    /// stdin, unreferences both the pipe and the child, and swallows every error — a spawn
    /// failure, a missing binary, a closed pipe. That is the ADR-0002 contract restated in
    /// JavaScript: the Integration runs inside the user's opencode session and must never block
    /// it, slow it, delay its exit, or fail it. The cost of swallowing is a gap in agentlemancer's
    /// signals, which agentlemancer shows honestly as `Unknown` rather than pushing back onto the
    /// observed harness.
    ///
    /// Unreferencing is structural, not an optimization: `child.unref()` alone leaves the
    /// *stdin socket* referenced, so the host's event loop waits for the payload to drain
    /// before it can exit — measurably, seconds on a large payload. `stdin.unref()` after
    /// `end()` removes that last handle, and the payload cap keeps what has to drain small
    /// enough to leave in one write anyway. Both halves are asserted in this module's tests.
    #[must_use]
    pub fn plugin_source(&self) -> Option<String> {
        let argv = hook::argv(
            &self.agentlemancer_bin,
            HarnessKind::Opencode,
            &self.events_root,
        )?;
        let argv_json = serde_json::to_string(&argv).ok()?;
        let events_json = serde_json::to_string(&REPORTED_EVENTS).ok()?;
        Some(format!(
            "// {GENERATED_MARKER} — generated by \
             `agentlemancer integration install opencode`.\n\
             {PLUGIN_HEAD}{argv_json}{PLUGIN_MIDDLE}{events_json}{PLUGIN_TAIL}"
        ))
    }

    /// The exact manifest the TUI Integration writes into
    /// `<package dir>/`[`TUI_MANIFEST_FILE_NAME`] (`ADR-0011`).
    ///
    /// Two things opencode's loader actually reads — a `name`, and an `exports["./tui"]` pointing
    /// at [`TUI_ENTRY_FILE_NAME`] — plus one field agentlemancer reads: the marker, which JSON has no
    /// comment syntax to carry, so it travels as a key opencode's manifest reader ignores. There
    /// are **no dependencies**, deliberately: nothing is ever installed onto the user's machine on
    /// agentlemancer's behalf, and the package needs no `node_modules` to load.
    ///
    /// Shown verbatim in the `InstallPlan` before the user confirms — this *is* the plan's `after`
    /// content, not a description of it (Fail at Install Time).
    #[must_use]
    pub fn tui_manifest_source(&self) -> String {
        // Written by hand rather than serialized, so the file the user is shown is the file in
        // this source: key order, indentation and all.
        format!(
            "{{\n  \"{MANIFEST_MARKER_KEY}\": \"{GENERATED_TUI_MARKER} — generated by \
             `agentlemancer integration install opencode`. Do not edit.\",\n  \
             \"name\": \"{TUI_PACKAGE_NAME}\",\n  \
             \"version\": \"1.0.0\",\n  \
             \"private\": true,\n  \
             \"type\": \"module\",\n  \
             \"exports\": {{\n    \"./tui\": \"./{TUI_ENTRY_FILE_NAME}\"\n  }}\n}}\n"
        )
    }

    /// The exact content the TUI Integration writes into
    /// `<package dir>/`[`TUI_ENTRY_FILE_NAME`], or `None` when an injected path is not valid
    /// UTF-8 and therefore cannot be embedded in JavaScript source.
    ///
    /// This is the door ADR-0011 opens, in the only shape ADR-0002's prime directive allows.
    /// **It runs on the user's TUI render thread**, which is a sharper promise than the server
    /// plugin's — a failure there is the user's screen stuttering, not a background subscription
    /// going quiet — so the discipline is stricter, not merely equal:
    ///
    /// - Every callback body is wrapped whole; nothing it can do escapes as an exception.
    /// - The poll does one property read and one string comparison, and **spawns nothing unless
    ///   the answer changed** ([`ROUTE_POLL_MILLIS`] carries that trade-off).
    /// - The timer is `unref`'d, so it can never be the reason opencode is still running, and it
    ///   is cleared on `api.lifecycle.onDispose`.
    /// - The reporter is spawned detached with both handles unreferenced, exactly as
    ///   [`Self::plugin_source`] does it and for the same reason.
    ///
    /// One Session named, or nothing at all: `route.current` is `{name:"session",params:…}` or
    /// `{name:"home"}`, so the `single(…)` discipline is structural here rather than parsed — a
    /// route cannot name two Sessions. An id that is absent, empty, not a string, or longer than
    /// [`MAX_SESSION_CHARS`] yields **no event**, never one whose `session` is null and never a
    /// truncated identity.
    #[must_use]
    pub fn tui_entry_source(&self) -> Option<String> {
        let argv = hook::argv(
            &self.agentlemancer_bin,
            HarnessKind::Opencode,
            &self.events_root,
        )?;
        let argv_json = serde_json::to_string(&argv).ok()?;
        Some(format!(
            "// {GENERATED_TUI_MARKER} — generated by \
             `agentlemancer integration install opencode`.\n\
             {TUI_HEAD}{argv_json}{TUI_TAIL}"
        ))
    }

    /// The writes that install the server plugin — the first of
    /// [`Self::plan_integration_install`]'s three targets: the file at [`Self::plugin_path`]
    /// when it is not already exactly what this build would write.
    ///
    /// # Errors
    ///
    /// See [`Self::plan_integration_install`].
    fn plan_server_plugin_writes(&self) -> Result<Vec<PlannedWrite>, IntegrationError> {
        let path = self.plugin_path();
        let before = crate::install::read_existing(&path)?;
        if let Some(existing) = &before
            && !crate::install::is_generated(existing)
        {
            return Err(crate::install::foreign_file_error(&path, existing));
        }
        let after = self
            .plugin_source()
            .ok_or_else(|| IntegrationError::ConfigUnexpected {
                path: self.agentlemancer_bin.clone(),
                expected: "paths that are valid UTF-8, so they can be written into JavaScript"
                    .to_owned(),
                found: format!(
                    "a non-UTF-8 agentlemancer binary or events root ({}, {})",
                    self.agentlemancer_bin.display(),
                    self.events_root.display()
                ),
            })?;
        Ok(crate::install::planned_write(&path, before, after)
            .into_iter()
            .collect())
    }

    /// The writes that install the generated TUI package — `<tui_package_dir>/package.json` and
    /// `.../tui.js`, both refused (never overwritten) when a stranger's file already occupies
    /// either path — the second of [`Self::plan_integration_install`]'s three targets, written
    /// **before** [`Self::plan_tui_config_write`]'s edit can ever point at it (`ADR-0011`).
    ///
    /// # Errors
    ///
    /// See [`Self::plan_integration_install`].
    fn plan_tui_package_writes(&self) -> Result<Vec<PlannedWrite>, IntegrationError> {
        let manifest_path = self.tui_manifest_path();
        let manifest_before = crate::install::read_existing(&manifest_path)?;
        if let Some(existing) = &manifest_before
            && !crate::install::is_generated(existing)
        {
            return Err(crate::install::foreign_file_error(&manifest_path, existing));
        }
        let manifest_write = crate::install::planned_write(
            &manifest_path,
            manifest_before,
            self.tui_manifest_source(),
        );

        let entry_path = self.tui_entry_path();
        let entry_before = crate::install::read_existing(&entry_path)?;
        if let Some(existing) = &entry_before
            && !crate::install::is_generated(existing)
        {
            return Err(crate::install::foreign_file_error(&entry_path, existing));
        }
        let entry_after =
            self.tui_entry_source()
                .ok_or_else(|| IntegrationError::ConfigUnexpected {
                    path: self.agentlemancer_bin.clone(),
                    expected: "paths that are valid UTF-8, so they can be written into \
                               JavaScript"
                        .to_owned(),
                    found: format!(
                        "a non-UTF-8 agentlemancer binary or events root ({}, {})",
                        self.agentlemancer_bin.display(),
                        self.events_root.display()
                    ),
                })?;
        let entry_write = crate::install::planned_write(&entry_path, entry_before, entry_after);

        Ok([manifest_write, entry_write]
            .into_iter()
            .flatten()
            .collect())
    }

    /// The write that adds this package's absolute path to `tui.json`'s (or `tui.jsonc`'s)
    /// `plugin` array, or `None` when it is already there — the third of
    /// [`Self::plan_integration_install`]'s three targets, and the one write that must land
    /// **after** [`Self::plan_tui_package_writes`]'s (`ADR-0011`).
    ///
    /// Target selection mirrors opencode's own installer: the first of
    /// [`Self::tui_config_candidates`] that already exists, else `tui.json` is created. Strict
    /// JSON only, exactly like `ClaudeCode`'s `settings.json` merge: a file that is not valid
    /// JSON aborts with `ConfigUnparseable` rather than being guessed at.
    ///
    /// **Every value is preserved; the formatting is not.** Only the `plugin` array is ever
    /// *changed* — `theme`, `keybinds`, `$schema`, and anything else the user or opencode itself
    /// wrote come through with their values intact — but the file is parsed and re-serialized
    /// whole, so indentation, blank lines, and key order are normalized to
    /// `serde_json::to_string_pretty`'s. That is the same trade-off `ClaudeCode`'s
    /// `settings.json` merge already makes and states, and it is stated here rather than
    /// described as byte-faithful preservation, which it is not: the user sees the reformatted
    /// result in the plan before confirming, which is what makes it honest rather than a
    /// surprise. Comments and trailing commas are not merely reformatted but *rejected* —
    /// a `tui.jsonc` holding either is `ConfigUnparseable` and aborts untouched, because
    /// silently deleting a user's comments would be worse than refusing to write at all.
    ///
    /// # Errors
    ///
    /// See [`Self::plan_integration_install`].
    fn plan_tui_config_write(&self) -> Result<Option<PlannedWrite>, IntegrationError> {
        let path = select_tui_config_target(&self.tui_config_candidates())?;
        let package =
            self.tui_package_dir
                .to_str()
                .ok_or_else(|| IntegrationError::ConfigUnexpected {
                    path: self.tui_package_dir.clone(),
                    expected: "a UTF-8 package path, so it can be written into JSON".to_owned(),
                    found: "a non-UTF-8 path".to_owned(),
                })?;

        let before = crate::install::read_existing(&path)?;
        let mut root: Value = match &before {
            None => Value::Object(Map::new()),
            Some(text) => {
                serde_json::from_str(text).map_err(|error| IntegrationError::ConfigUnparseable {
                    path: path.clone(),
                    expected: "a JSON object".to_owned(),
                    found: crate::briefly(&error.to_string()),
                })?
            }
        };
        // The baseline for semantic idempotence, exactly as `ClaudeCode`'s settings merge uses
        // one: the user's config exactly as parsed, before a single key is touched.
        let original = root.clone();

        let Some(root_obj) = root.as_object_mut() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: "a JSON object at the top level".to_owned(),
                found: crate::briefly(&describe_shape(&root)),
            });
        };
        let plugin_value = root_obj
            .entry(TUI_CONFIG_PLUGIN_KEY.to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
        let Some(plugin_array) = plugin_value.as_array_mut() else {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: format!("`{TUI_CONFIG_PLUGIN_KEY}` to be a JSON array"),
                found: crate::briefly(&describe_shape(plugin_value)),
            });
        };
        let already_present = plugin_array
            .iter()
            .any(|entry| entry.as_str() == Some(package));
        if !already_present {
            plugin_array.push(Value::String(package.to_owned()));
        }

        if before.is_some() && root == original {
            return Ok(None);
        }

        let after = match serde_json::to_string_pretty(&root) {
            Ok(text) => format!("{text}\n"),
            Err(error) => {
                return Err(IntegrationError::ConfigUnexpected {
                    path: path.clone(),
                    expected: "the merged configuration to serialize as JSON".to_owned(),
                    found: crate::briefly(&error.to_string()),
                });
            }
        };
        Ok(crate::install::planned_write(&path, before, after))
    }
}

/// The file [`Opencode::plan_tui_config_write`] writes into: the first of `candidates` that
/// already exists, or the first (`tui.json`) when neither does — opencode's own target-selection
/// rule, mirrored exactly (`ADR-0011`'s install-path probe).
///
/// # Errors
///
/// `IntegrationError::Io` when a candidate exists but its metadata could not be read.
fn select_tui_config_target(candidates: &[PathBuf; 2]) -> Result<PathBuf, IntegrationError> {
    for candidate in candidates {
        if crate::install::read_existing(candidate)?.is_some() {
            return Ok(candidate.clone());
        }
    }
    Ok(candidates[0].clone())
}

/// Removes `package` from `path`'s `plugin` array, if it is there — `Opencode::plan_tui_config_write`
/// read in reverse, and the config half of `uninstall_integration`.
///
/// A missing file is success. A file with no `plugin` key, or whose `plugin` array does not name
/// `package`, is left byte-for-byte unwritten — the same idempotence
/// `ClaudeCode::uninstall_integration`'s hook removal has: a file with nothing of agentlemancer's in
/// it is not even reformatted. Emptying the array removes the now-empty `plugin` key too, exactly
/// as an emptied `hooks` object is removed there.
///
/// # Errors
///
/// `IntegrationError::ConfigUnparseable` when the file exists but is not UTF-8 or not JSON;
/// `ConfigUnexpected` when `plugin` is present but is not a JSON array; `Io` when the file could
/// not be read or written. On any of these nothing is written.
fn remove_tui_plugin_entry(path: &Path, package: &str) -> Result<(), IntegrationError> {
    let Some(before) = crate::install::read_existing(path)? else {
        return Ok(());
    };
    let mut root: Value =
        serde_json::from_str(&before).map_err(|error| IntegrationError::ConfigUnparseable {
            path: path.to_path_buf(),
            expected: "a JSON object".to_owned(),
            found: crate::briefly(&error.to_string()),
        })?;
    let Some(root_obj) = root.as_object_mut() else {
        // Nothing that looks like a `plugin` array can live at this shape; there is nothing to
        // remove.
        return Ok(());
    };
    let Some(plugin_value) = root_obj.get_mut(TUI_CONFIG_PLUGIN_KEY) else {
        return Ok(());
    };
    let Some(plugin_array) = plugin_value.as_array_mut() else {
        return Err(IntegrationError::ConfigUnexpected {
            path: path.to_path_buf(),
            expected: format!("`{TUI_CONFIG_PLUGIN_KEY}` to be a JSON array"),
            found: crate::briefly(&describe_shape(plugin_value)),
        });
    };

    let original_len = plugin_array.len();
    plugin_array.retain(|entry| entry.as_str() != Some(package));
    if plugin_array.len() == original_len {
        // Nothing of agentlemancer's was in here. The file is not rewritten at all.
        return Ok(());
    }
    if plugin_array.is_empty() {
        root_obj.remove(TUI_CONFIG_PLUGIN_KEY);
    }

    let after = match serde_json::to_string_pretty(&root) {
        Ok(text) => format!("{text}\n"),
        Err(error) => {
            return Err(IntegrationError::ConfigUnexpected {
                path: path.to_path_buf(),
                expected: "the edited configuration to serialize as JSON".to_owned(),
                found: crate::briefly(&error.to_string()),
            });
        }
    };
    crate::install::write_atomically(path, &after)
}

/// A degraded `HarnessObservation` for a store that exists but could not be read at all —
/// wrong shape, locked, or not a database. Never partial: `sessions`, `signals`, and
/// `skipped` are all empty, because a store whose reach is `Unreadable` says nothing about
/// its Sessions (assumption in the module docs on `HarnessReach::Unreadable`).
fn unreadable(
    harness: HarnessKind,
    at: Timestamp,
    path: PathBuf,
    expected: String,
    found: String,
) -> HarnessObservation {
    HarnessObservation {
        harness,
        at,
        reach: HarnessReach::Unreadable {
            path,
            expected,
            found,
        },
        sessions: Vec::new(),
        signals: Vec::new(),
        skipped: Vec::new(),
        lineage: Vec::new(),
        non_sessions: Vec::new(),
    }
}

/// What `SESSION_TABLE` classifies into: the listings, their corroborating signals, the rows that
/// could not be read, and the ids positively found not to be Sessions (module docs, assumption 4a).
#[derive(Default)]
struct CatalogRead {
    sessions: Vec<SessionListing>,
    signals: Vec<SessionSignal>,
    skipped: Vec<SkippedSession>,
    non_sessions: Vec<SessionId>,
}

/// A position/expectation/finding pair — `unreadable`'s two trailing fields, threaded
/// through the helpers that validate and read the database before `observe` knows enough to
/// build the `HarnessObservation` itself.
type CatalogError = (String, String);

/// Opens `path` read-only and reads every row of `SESSION_TABLE` — the whole of
/// `observe`'s work once the caller has confirmed the file exists.
///
/// # Errors
///
/// A `CatalogError` when the connection cannot be opened, the schema does not match
/// `observe`'s documented assumptions, or a query fails partway — never a partial catalog.
fn read_catalog(path: &Path, harness: HarnessKind) -> Result<CatalogRead, CatalogError> {
    let connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|error| {
            (
                "a SQLite database openable read-only".to_owned(),
                error.to_string(),
            )
        })?;

    // Never wait on the observed harness's lock. `rusqlite` installs a five-second busy handler
    // by default, which would park the poll loop for five seconds every tick that lands while
    // opencode holds a write transaction — a wedged sidebar, caused by observing. Zero turns
    // contention into an immediate `SQLITE_BUSY`, which becomes an honest
    // `HarnessReach::Unreadable` and is simply retried on the next tick (ADR-0001: the observer
    // never blocks on the observed).
    connection
        .busy_timeout(std::time::Duration::ZERO)
        .map_err(|error| {
            (
                "a connection that can be told not to wait on locks".to_owned(),
                error.to_string(),
            )
        })?;

    let shape = validate_schema(&connection)?;
    let query = session_query(shape);

    let mut statement = connection
        .prepare(&query)
        .map_err(|error| query_error(&error))?;
    let mut rows = statement.query([]).map_err(|error| query_error(&error))?;

    let mut read = CatalogRead::default();
    while let Some(row) = rows.next().map_err(|error| query_error(&error))? {
        push_row(row, harness, path, &mut read);
    }
    Ok(read)
}

/// Which optional columns of `SESSION_TABLE` this store actually has.
///
/// Both are absences the adapter degrades around rather than failing on, and each degrades in the
/// direction that keeps the Catalog whole: no stamp, and no filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SchemaShape {
    /// `OPTIONAL_UPDATED_COLUMN` is present, so rows carry a `last_active` stamp.
    has_updated: bool,
    /// `OPTIONAL_PARENT_COLUMN` is present, so subagent rows can be told apart from Sessions
    /// (module docs, assumption 4a). `false` means every row reads as a Session, which is what
    /// this adapter did before the column was known to exist.
    has_parent: bool,
}

/// Confirms `SESSION_TABLE` exists with `ID_COLUMN`, `DIRECTORY_COLUMN`, and `TITLE_COLUMN`,
/// and reports which optional columns are also present.
///
/// # Errors
///
/// A position/expectation/finding pair when the table cannot be queried at all, does not
/// exist, or is missing a required column — a Catalog built from a misread shape is worse
/// than no Catalog (module docs, assumption 1).
fn validate_schema(connection: &Connection) -> Result<SchemaShape, CatalogError> {
    let columns = table_columns(connection).map_err(|error| {
        (
            format!("a queryable `{SESSION_TABLE}` table"),
            error.to_string(),
        )
    })?;
    if columns.is_empty() {
        return Err((
            format!("a `{SESSION_TABLE}` table"),
            "no such table".to_owned(),
        ));
    }

    let missing: Vec<&str> = [ID_COLUMN, DIRECTORY_COLUMN, TITLE_COLUMN]
        .into_iter()
        .filter(|required| !columns.iter().any(|found| found == required))
        .collect();
    if !missing.is_empty() {
        return Err((
            format!(
                "required column(s) {} in `{SESSION_TABLE}`",
                missing.join(", ")
            ),
            format!("columns found: {}", columns.join(", ")),
        ));
    }

    Ok(SchemaShape {
        has_updated: columns.iter().any(|found| found == OPTIONAL_UPDATED_COLUMN),
        has_parent: columns.iter().any(|found| found == OPTIONAL_PARENT_COLUMN),
    })
}

/// The `SELECT` that reads every row of `SESSION_TABLE`, shaped by whichever optional columns
/// `validate_schema` found, into five fixed positions: id, directory, title, stamp, subagent flag.
///
/// Two independent degradations, and each one keeps the Catalog rather than emptying it: without
/// `OPTIONAL_UPDATED_COLUMN` the stamp is a literal `NULL`, and without `OPTIONAL_PARENT_COLUMN`
/// the flag is a literal `0`, so every row reads as a Session (module docs, assumption 4a). The
/// flag is `IS NOT NULL` rather than a comparison, because SQL's three-valued logic makes
/// `parent_id != 'x'` misclassify the very rows that matter.
fn session_query(shape: SchemaShape) -> String {
    let updated = if shape.has_updated {
        OPTIONAL_UPDATED_COLUMN
    } else {
        "NULL"
    };
    let subagent = if shape.has_parent {
        format!("{OPTIONAL_PARENT_COLUMN} IS NOT NULL")
    } else {
        "0".to_owned()
    };
    format!(
        "SELECT {ID_COLUMN}, {DIRECTORY_COLUMN}, {TITLE_COLUMN}, {updated}, {subagent} \
         FROM {SESSION_TABLE} ORDER BY {ID_COLUMN}"
    )
}

/// Wraps a mid-query `rusqlite` failure as the `CatalogError` `read_catalog` returns.
fn query_error(error: &rusqlite::Error) -> CatalogError {
    ("a queryable session listing".to_owned(), error.to_string())
}

/// Classifies one row of `SESSION_TABLE`. A subagent row with a usable id is a non-Session and
/// nothing more — it is not a Session, so it is neither listed nor skipped; one without a usable id
/// names nothing and is dropped exactly as the old `WHERE` filter dropped it. Any other row with a
/// usable id and a directory becomes a `SessionListing` plus its `SessionStore` touch signal;
/// anything else becomes a `SkippedSession` naming what was expected and what was found (module
/// docs, assumptions 3 and 4a).
fn push_row(row: &Row<'_>, harness: HarnessKind, path: &Path, read: &mut CatalogRead) {
    let id_text = text_column(row, 0).filter(|id| !id.is_empty());
    if int_column(row, 4).is_some_and(|flag| flag != 0) {
        if let Some(id) = id_text {
            read.non_sessions.push(SessionId::new(id));
        }
        return;
    }

    let directory_text = text_column(row, 1);
    let title_text = text_column(row, 2)
        .and_then(|raw| scrub_title_text(&raw))
        .unwrap_or_default();
    let updated = int_column(row, 3);

    let Some(id) = id_text else {
        read.skipped.push(SkippedSession {
            harness,
            path: path.to_path_buf(),
            expected: format!("a non-empty {ID_COLUMN}"),
            found: describe_value(row.get_ref(0)),
        });
        return;
    };
    let Some(directory) = directory_text else {
        read.skipped.push(SkippedSession {
            harness,
            path: path.to_path_buf(),
            expected: format!("a non-null {DIRECTORY_COLUMN}"),
            found: describe_value(row.get_ref(1)),
        });
        return;
    };

    let session_id = SessionId::new(id);
    let observed_at = updated.map(Timestamp::new);

    read.sessions.push(SessionListing {
        id: CardId {
            harness,
            session: session_id.clone(),
        },
        title: title_text,
        title_is_derived: false,
        folder: PathBuf::from(directory),
        last_active: observed_at,
    });
    read.signals.push(SessionSignal {
        session: session_id,
        source: SignalSource::SessionStore,
        observed_at,
        evidence: Evidence::Touched,
    });
}

/// The column names of `SESSION_TABLE`, via `PRAGMA table_info`.
///
/// An empty result means the table does not exist — `PRAGMA table_info` of an absent table
/// returns zero rows rather than an error, so its emptiness is the caller's signal to report
/// "no such table" rather than "no such column".
///
/// # Errors
///
/// Whatever `rusqlite` reports for a connection that cannot be queried at all — a file that
/// is not a database, or one locked by another connection.
fn table_columns(connection: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({SESSION_TABLE})"))?;
    let mut rows = statement.query([])?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(name) = text_column(row, 1) {
            columns.push(name);
        }
    }
    Ok(columns)
}

/// A column's value as text, or `None` for `NULL`, a non-text type, or bytes that are not
/// UTF-8.
///
/// Never fails: another harness's row is data, and a type the adapter did not expect is an
/// honest absence rather than a propagated error (assumption 1 and 2 in the module docs).
fn text_column(row: &Row<'_>, index: usize) -> Option<String> {
    match row.get_ref(index) {
        Ok(ValueRef::Text(bytes)) => std::str::from_utf8(bytes).ok().map(str::to_owned),
        _ => None,
    }
}

/// A column's value as a 64-bit integer, or `None` for `NULL` or any non-integer type.
///
/// Backs `OPTIONAL_UPDATED_COLUMN` and the subagent flag: a value that is not an integer degrades
/// to `None` rather than a substituted or truncated number (assumption 2 in the module docs).
fn int_column(row: &Row<'_>, index: usize) -> Option<i64> {
    match row.get_ref(index) {
        Ok(ValueRef::Integer(value)) => Some(value),
        _ => None,
    }
}

/// A short, human-readable description of a column's raw value, for a `SkippedSession`'s
/// `found` field.
///
/// Describes what was actually in the row — `NULL`, a wrong type, or an empty string —
/// rather than the generic "could not read it" that discarding the value would leave behind
/// (Errors Are Written for Agents).
fn describe_value(value: rusqlite::Result<ValueRef<'_>>) -> String {
    match value {
        Ok(ValueRef::Null) => "NULL".to_owned(),
        Ok(ValueRef::Integer(found)) => format!("the integer {found}"),
        Ok(ValueRef::Real(found)) => format!("the real number {found}"),
        Ok(ValueRef::Text(bytes)) => match std::str::from_utf8(bytes) {
            Ok("") => "an empty string".to_owned(),
            Ok(text) => format!("the text {}", crate::briefly(text)),
            Err(_) => "non-UTF-8 text".to_owned(),
        },
        Ok(ValueRef::Blob(_)) => "a blob".to_owned(),
        Err(error) => format!("an unreadable value ({error})"),
    }
}

/// Everything in the generated plugin between its marker line and its argv literal.
///
/// Split into pieces around the two values that vary — the marker, owned by
/// `crate::install`, and the argv — so the JavaScript is written once, literally, and read as
/// JavaScript, rather than assembled by a formatter that would need every brace in it escaped.
const PLUGIN_HEAD: &str = concat!(
    "//\n",
    "// Do not edit. `agentlemancer integration uninstall opencode` deletes this file, and a\n",
    "// re-install overwrites it; both recognize it by the marker on the first line.\n",
    "//\n",
    "// Fire-and-forget by contract (ADR-0002): every failure here is swallowed on purpose.\n",
    "// This runs inside your opencode session, so it must never block it, slow it, or fail\n",
    "// it — not when agentlemancer is missing, broken, or mid-upgrade. The cost of a swallowed\n",
    "// failure is a gap in agentlemancer's signals, which agentlemancer shows as Unknown.\n",
    "import { spawn } from \"node:child_process\";\n",
    "\n",
    "const ARGV = "
);

/// Everything in the generated plugin between its argv literal and its event allow-list.
///
/// Carries the one decision Arc 14 added to this file: whether *this* opencode process owns the
/// lifecycle the plugin would report. State reporting moved into the TUI plugin (`ADR-0011`'s
/// addendum), and in the full TUI both plugins are loaded by the same worker process — two
/// reporters there means two claims per turn, and the worker's own `session.created` names every
/// task-tool subagent as though it were a Session (P9 and P4). The argv
/// rule is adapted from herdr (commit `a124eed7`, Apache-2.0 — attribution in `NOTICE`).
const PLUGIN_MIDDLE: &str = concat!(
    ";\n",
    "\n",
    "// Whether this process owns the lifecycle of the Sessions it sees — which decides whether\n",
    "// the server plugin reports them at all. The full TUI loads plugins inside its worker\n",
    "// process, whose argv names no subcommand: there the TUI plugin owns the shown Session.\n",
    "// `opencode run` and `opencode --mini` do own their lifecycle and report as they always\n",
    "// did; `serve`, `web` and `attach`, and any `--attach` client, share a server that no pane\n",
    "// belongs to, and report nothing — which agentlemancer reads as Unknown, never as a guess. A\n",
    "// rule that cannot read the command line answers the same way: silence, not a claim.\n",
    "//\n",
    "// Adapted from herdr (commit a124eed7, Apache-2.0; see agentlemancer's NOTICE).\n",
    "const ownsLocalLifecycle = () => {\n",
    "  try {\n",
    "    const all = process.argv.slice(2);\n",
    "    const cut = all.indexOf(\"--\");\n",
    "    const args = cut === -1 ? all : all.slice(0, cut);\n",
    "    if (args.some((arg) => arg === \"--attach\" || arg.startsWith(\"--attach=\"))) return false;\n",
    "    let at = 0;\n",
    "    // The global flags opencode takes before its command, and the tokens each eats:\n",
    "    // `--print-logs` and `--log-level=VALUE` carry themselves, so one; a bare `--log-level`\n",
    "    // takes its level as the next token, so two — skipping the flag alone would leave\n",
    "    // `DEBUG` holding the command's place, and a misread command mis-says who may report.\n",
    "    while (args[at] === \"--print-logs\" || args[at] === \"--log-level\" || String(args[at]).startsWith(\"--log-level=\")) {\n",
    "      at += args[at] === \"--log-level\" ? 2 : 1;\n",
    "    }\n",
    "    const command = args[at];\n",
    "    if (command === \"run\") return true;\n",
    "    return args.includes(\"--mini\") && command !== \"serve\" && command !== \"web\" && command !== \"attach\";\n",
    "  } catch {\n",
    "    return false;\n",
    "  }\n",
    "};\n",
    "\n",
    "// The only events reported (ADR-0002). Anything else is dropped here, inside opencode,\n",
    "// so it never reaches agentlemancer's append-only event files — and costs nothing to ignore.\n",
    "const REPORTED = new Set("
);

/// Everything in the generated plugin after its event allow-list.
const PLUGIN_TAIL: &str = concat!(
    ");\n",
    "\n",
    "// Four fields, never more. An opencode event's `properties` can carry conversation\n",
    "// text, and agentlemancer's event files are append-only and long-lived, so nothing that\n",
    "// could hold a message is forwarded — not even \"for the reporter to sort out later\".\n",
    "// The session id travels only when it is a string, so no object rides along in it.\n",
    "//\n",
    "// `properties.info.id` is the third place looked, and only the id is taken from it:\n",
    "// opencode's own SDK types spell `session.created` both ways — `{ sessionID, info }`\n",
    "// and, in the older generation, `{ info }` alone — so a plugin that read only the flat\n",
    "// field would report a null session on exactly the event that exists to make a new\n",
    "// session visible. Nothing else of `info` is read; it holds the session's title.\n",
    "const payload = (event, directory) => {\n",
    "  const id =\n",
    "    event?.properties?.sessionID ??\n",
    "    event?.properties?.sessionId ??\n",
    "    event?.properties?.info?.id;\n",
    "  return JSON.stringify({\n",
    "    type: event?.type ?? null,\n",
    "    session: typeof id === \"string\" ? id : null,\n",
    "    directory,\n",
    "    pane: process.env.WEZTERM_PANE ?? null,\n",
    "  });\n",
    "};\n",
    "\n",
    "// The one hook, and only where this process owns the lifecycle it would report (above).\n",
    "// Elsewhere the export returns an empty plugin: the TUI plugin owns the shown Session in\n",
    "// the worker, and opencode may add hooks to a returned `{}` without colliding with one.\n",
    "export const agentlemancer = async ({ directory }) => (ownsLocalLifecycle() ? {\n",
    "  event: async ({ event }) => {\n",
    "    if (!REPORTED.has(event?.type)) return;\n",
    "    try {\n",
    "      const reporter = spawn(ARGV[0], ARGV.slice(1), {\n",
    "        stdio: [\"pipe\", \"ignore\", \"ignore\"],\n",
    "        detached: true,\n",
    "      });\n",
    "      reporter.on(\"error\", () => {});\n",
    "      reporter.stdin.on(\"error\", () => {});\n",
    "      reporter.stdin.end(payload(event, directory));\n",
    "      // Unreference both handles: opencode must be free to exit the instant it wants\n",
    "      // to, without waiting for this pipe to drain or for the reporter to finish.\n",
    "      reporter.stdin.unref?.();\n",
    "      reporter.unref();\n",
    "    } catch {}\n",
    "  },\n",
    "} : {});\n"
);

/// Everything in the generated TUI plugin between its marker line and its argv literal.
///
/// Split around the one value that varies, for the same reason [`PLUGIN_HEAD`] is: the JavaScript
/// is written once, literally, and read as JavaScript.
const TUI_HEAD: &str = concat!(
    "//\n",
    "// Do not edit. `agentlemancer integration uninstall opencode` deletes this package, and a\n",
    "// re-install overwrites it; both recognize it by the marker on the first line.\n",
    "//\n",
    "// Fire-and-forget by contract (ADR-0002, ADR-0011): every failure here is swallowed on\n",
    "// purpose. This runs on your opencode TUI's *render thread* — the process that draws your\n",
    "// screen — so it must never block it, slow it, throw out of it, or delay its exit. The\n",
    "// cost of a swallowed failure is a gap in agentlemancer's signals, which agentlemancer shows as\n",
    "// Unknown; it is never a cost pushed back onto opencode.\n",
    "//\n",
    "// What it reports (ADR-0011 addendum, Arc 14): the Session this TUI is *showing*, at load and\n",
    "// after every in-TUI switch, as `agentlemancer.session.attached` — with the level it reads at that\n",
    "// moment when it can read one — and then that Session's turn as *edges*: one aggregate level\n",
    "// for the shown Session and its subagents together, written only when it changes. A subagent\n",
    "// is never reported under its own id; a Session this TUI is not showing is never reported.\n",
    "//\n",
    "// tui-v4 (Arc 21, slice 2): the family is idle only when every member is — a background\n",
    "// subagent still working after its root went idle keeps the turn busy, and the idle edge is\n",
    "// written when the last member goes idle — and a reply to an ask the family no longer holds\n",
    "// (one an abort or the turn's end already cleared) writes nothing.\n",
    "import { spawn } from \"node:child_process\";\n",
    "\n",
    "const ARGV = ",
);

/// Everything in the generated TUI plugin after its argv literal: the reviewed bytes of
/// `tests/fixtures/opencode-tui-v4/tui.js`.
///
/// `ADR-0011`'s addendum is what these bytes are — identity at attach time, the level it can
/// read at that moment, and then one *edge* per level change for the shown Session and its
/// subagents folded together.
const TUI_TAIL: &str = concat!(
    ";\n",
    "\n",
    "// A poll as well as `tui.session.select`: a user-driven switch publishes no event on every\n",
    "// version of the TUI bus (ADR-0011).\n",
    "const POLL_MS = 2000;\n",
    "\n",
    "// A note may be truncated; an identity may not — a shortened id is a *different* id, and\n",
    "// so a lie about which session an event belongs to. A longer one is dropped entirely.\n",
    "const MAX_SESSION_CHARS = 256;\n",
    "\n",
    "// How far a subagent's parent chain is walked before the event is dropped unreported.\n",
    "const MAX_PARENT_HOPS = 16;\n",
    "\n",
    "const idOf = (id) => {\n",
    "  if (typeof id !== \"string\" || id.length === 0) return null;\n",
    "  if (id.length > MAX_SESSION_CHARS) return null;\n",
    "  return id;\n",
    "};\n",
    "\n",
    "const sessionOf = (route) => {\n",
    "  if (route?.name !== \"session\") return null;\n",
    "  return idOf(route?.params?.sessionID);\n",
    "};\n",
    "\n",
    "const propsOf = (event) => event?.properties ?? event ?? {};\n",
    "\n",
    "export default {\n",
    "  // Required: opencode refuses a plugin installed from a path that exports no id.\n",
    "  id: \"agentlemancer\",\n",
    "  tui: async (api) => {\n",
    "    let disposed = false;\n",
    "    // The root Session the route shows, and a token that changes with it, so a hydration or\n",
    "    // an emission begun for an earlier root can never speak for a later one.\n",
    "    let selected = null;\n",
    "    let selection = 0;\n",
    "    // id -> root id, for ids whose whole parent chain resolved. Failures are not cached:\n",
    "    // the next event for that id walks again, so silence is never sticky.\n",
    "    const roots = new Map();\n",
    "    // root id -> its family's aggregate state. Kept per root, so switching back to a root\n",
    "    // never reuses another root's pending asks.\n",
    "    const families = new Map();\n",
    "    const unsubscribe = [];\n",
    "\n",
    "    const directory = () => {\n",
    "      try {\n",
    "        const named = api?.state?.path?.directory;\n",
    "        return typeof named === \"string\" && named.length > 0 ? named : process.cwd();\n",
    "      } catch {\n",
    "        return process.cwd();\n",
    "      }\n",
    "    };\n",
    "\n",
    "    const rootOf = (id) => {\n",
    "      try {\n",
    "        if (id === null) return null;\n",
    "        if (roots.has(id)) return roots.get(id);\n",
    "        const walked = [];\n",
    "        let at = id;\n",
    "        for (let hop = 0; hop <= MAX_PARENT_HOPS; hop += 1) {\n",
    "          if (walked.includes(at)) return null;\n",
    "          walked.push(at);\n",
    "          const info = api.state.session.get(at);\n",
    "          if (info === null || typeof info !== \"object\") return null;\n",
    "          const parent = info.parentID;\n",
    "          if (parent === undefined || parent === null) {\n",
    "            for (const seen of walked) roots.set(seen, at);\n",
    "            return at;\n",
    "          }\n",
    "          at = idOf(parent);\n",
    "          if (at === null) return null;\n",
    "        }\n",
    "        return null;\n",
    "      } catch {\n",
    "        return null;\n",
    "      }\n",
    "    };\n",
    "\n",
    "    const familyOf = (root) => {\n",
    "      let family = families.get(root);\n",
    "      if (family === undefined) {\n",
    "        family = { pending: new Set(), busy: new Set(), rootIdle: false, status: null, terminal: null, baseline: null, inflight: null, generation: 0 };\n",
    "        families.set(root, family);\n",
    "      }\n",
    "      return family;\n",
    "    };\n",
    "\n",
    "    const levelOf = (family) => {\n",
    "      if (family.pending.size > 0) return \"waiting\";\n",
    "      return family.status;\n",
    "    };\n",
    "\n",
    "    const send = (body, onSpawn, onFailure) => {\n",
    "      try {\n",
    "        const reporter = spawn(ARGV[0], ARGV.slice(1), {\n",
    "          stdio: [\"pipe\", \"ignore\", \"ignore\"],\n",
    "          detached: true,\n",
    "        });\n",
    "        reporter.on(\"spawn\", () => {\n",
    "          try {\n",
    "            onSpawn();\n",
    "          } catch {}\n",
    "        });\n",
    "        reporter.on(\"error\", () => {\n",
    "          try {\n",
    "            onFailure();\n",
    "          } catch {}\n",
    "        });\n",
    "        reporter.stdin.on(\"error\", () => {\n",
    "          try {\n",
    "            onFailure();\n",
    "          } catch {}\n",
    "        });\n",
    "        reporter.stdin.end(JSON.stringify(body));\n",
    "        // Unreference both handles: opencode must be free to exit the instant it wants to,\n",
    "        // without waiting for this pipe to drain or for the reporter to finish.\n",
    "        reporter.stdin.unref?.();\n",
    "        reporter.unref();\n",
    "      } catch {\n",
    "        try {\n",
    "          onFailure();\n",
    "        } catch {}\n",
    "      }\n",
    "    };\n",
    "\n",
    "    // One level edge for `root`. The level becomes the dedup baseline only once the reporter\n",
    "    // has actually started; a failed emission leaves the old baseline, so the next event that\n",
    "    // confirms the same level retries it. The generation keeps an older failure from rolling\n",
    "    // back a newer level. A repeat is judged against the newest level already spoken for — the\n",
    "    // one in flight, else the committed baseline — so a level that changes back while an\n",
    "    // earlier emission is still starting is an edge, never mistaken for a repeat.\n",
    "    const emit = (root, family, level, kind, extra) => {\n",
    "      if (disposed || root !== selected) return;\n",
    "      if (level === (family.inflight ?? family.baseline)) return;\n",
    "      family.generation += 1;\n",
    "      const generation = family.generation;\n",
    "      const previous = family.baseline;\n",
    "      family.inflight = level;\n",
    "      send(\n",
    "        { type: kind, session: root, directory: directory(), pane: process.env.WEZTERM_PANE ?? null, ...extra },\n",
    "        () => {\n",
    "          if (family.generation !== generation) return;\n",
    "          family.baseline = level;\n",
    "          family.inflight = null;\n",
    "        },\n",
    "        () => {\n",
    "          if (family.generation !== generation) return;\n",
    "          family.baseline = previous;\n",
    "          family.inflight = null;\n",
    "        },\n",
    "      );\n",
    "    };\n",
    "\n",
    "    // Identity and pane at once, exactly as the v1 plugin reported them; then, separately, the\n",
    "    // level read on attach, only if it settles while this root is still the one shown and\n",
    "    // before any edge has spoken for it. The asks pending at attach are hydrated by identity,\n",
    "    // not by count, so a reply to one of two still leaves the family waiting. A hydration that\n",
    "    // rejects or never settles costs nothing but the level.\n",
    "    const attach = (root) => {\n",
    "      const token = selection;\n",
    "      const body = () => ({ type: \"agentlemancer.session.attached\", session: root, directory: directory(), pane: process.env.WEZTERM_PANE ?? null });\n",
    "      send(body(), () => {}, () => {});\n",
    "      Promise.resolve()\n",
    "        .then(async () => {\n",
    "          const status = await api.state.session.status(root);\n",
    "          const permissions = await api.state.session.permission(root);\n",
    "          const questions = await api.state.session.question(root);\n",
    "          const pending = [];\n",
    "          const hydrate = (prefix, requests) => {\n",
    "            if (!Array.isArray(requests)) return;\n",
    "            requests.forEach((request, index) => {\n",
    "              // An ask whose id cannot be read is still an ask: it is held under a key no\n",
    "              // reply can name, so only the turn's own end clears it.\n",
    "              const id = idOf(request?.id);\n",
    "              pending.push(id === null ? `${prefix}:unidentified:${index}` : `${prefix}:${id}`);\n",
    "            });\n",
    "          };\n",
    "          hydrate(\"permission\", permissions);\n",
    "          hydrate(\"question\", questions);\n",
    "          if (pending.length > 0) return { level: \"waiting\", pending };\n",
    "          const type = status?.type;\n",
    "          if (type === \"busy\" || type === \"retry\") return { level: \"busy\", pending };\n",
    "          if (type === \"idle\") return { level: \"idle\", pending };\n",
    "          return null;\n",
    "        })\n",
    "        .then((read) => {\n",
    "          if (disposed || token !== selection || read === null) return;\n",
    "          const family = familyOf(root);\n",
    "          if (family.baseline !== null || family.inflight !== null) return;\n",
    "          for (const ask of read.pending) family.pending.add(ask);\n",
    "          if (read.level !== \"waiting\") family.status = read.level;\n",
    "          if (read.level === \"idle\") family.rootIdle = true;\n",
    "          if (read.level === \"busy\") family.busy.add(root);\n",
    "          emit(root, family, read.level, \"agentlemancer.session.attached\", { level: read.level });\n",
    "        })\n",
    "        .catch(() => {});\n",
    "    };\n",
    "\n",
    "    const look = () => {\n",
    "      try {\n",
    "        if (disposed) return;\n",
    "        const shown = sessionOf(api?.route?.current);\n",
    "        const root = shown === null ? null : rootOf(shown);\n",
    "        if (root === selected) return;\n",
    "        selected = root;\n",
    "        selection += 1;\n",
    "        if (root === null) return;\n",
    "        // A root shown again starts from nothing: its events were not followed while it was\n",
    "        // not shown, so nothing remembered about it may be trusted.\n",
    "        families.delete(root);\n",
    "        attach(root);\n",
    "      } catch {}\n",
    "    };\n",
    "\n",
    "    // `handler` receives the event's root, its family, and its properties — only for the\n",
    "    // Session this TUI is showing and its descendants; everything else writes nothing.\n",
    "    const on = (type, handler) => {\n",
    "      try {\n",
    "        const off = api.event.on(type, (event) => {\n",
    "          try {\n",
    "            if (disposed) return;\n",
    "            const props = propsOf(event);\n",
    "            const id = idOf(props.sessionID);\n",
    "            const root = rootOf(id);\n",
    "            if (root === null || root !== selected) return;\n",
    "            handler(root, familyOf(root), props, id === root, id);\n",
    "          } catch {}\n",
    "        });\n",
    "        if (typeof off === \"function\") unsubscribe.push(off);\n",
    "      } catch {}\n",
    "    };\n",
    "\n",
    "    try {\n",
    "      // The family goes idle once its root has gone idle and no member is still busy; the\n",
    "      // ending is the root's own (`session.error` when it errored, `session.idle` otherwise).\n",
    "      const settle = (root, family) => {\n",
    "        if (!family.rootIdle || family.busy.size > 0) return;\n",
    "        family.pending.clear();\n",
    "        family.status = \"idle\";\n",
    "        if (family.terminal !== null) {\n",
    "          emit(root, family, \"idle\", \"session.error\", family.terminal);\n",
    "        } else {\n",
    "          emit(root, family, \"idle\", \"session.idle\", {});\n",
    "        }\n",
    "      };\n",
    "      on(\"session.status\", (root, family, props, isRoot, id) => {\n",
    "        const type = props.status?.type;\n",
    "        if (type !== \"busy\" && type !== \"retry\") return;\n",
    "        family.busy.add(id);\n",
    "        if (isRoot) {\n",
    "          family.rootIdle = false;\n",
    "          family.terminal = null;\n",
    "        }\n",
    "        family.status = \"busy\";\n",
    "        emit(root, family, levelOf(family), \"session.status\", {});\n",
    "      });\n",
    "      on(\"permission.asked\", (root, family, props) => {\n",
    "        family.pending.add(`permission:${props.id}`);\n",
    "        emit(root, family, levelOf(family), \"permission.asked\", {});\n",
    "      });\n",
    "      on(\"question.asked\", (root, family, props) => {\n",
    "        family.pending.add(`question:${props.id}`);\n",
    "        emit(root, family, levelOf(family), \"question.asked\", {});\n",
    "      });\n",
    "      const replied = (kind, prefix) => (root, family, props) => {\n",
    "        if (!family.pending.delete(`${prefix}:${props.requestID ?? props.permissionID ?? props.id}`)) return;\n",
    "        if (family.pending.size > 0) return;\n",
    "        family.status = \"busy\";\n",
    "        emit(root, family, levelOf(family), kind, {});\n",
    "      };\n",
    "      on(\"permission.replied\", replied(\"permission.replied\", \"permission\"));\n",
    "      on(\"question.replied\", replied(\"question.replied\", \"question\"));\n",
    "      on(\"question.rejected\", replied(\"question.rejected\", \"question\"));\n",
    "      on(\"session.error\", (root, family, props, isRoot) => {\n",
    "        if (!isRoot) return;\n",
    "        const aborted = props.error?.name === \"MessageAbortedError\";\n",
    "        family.busy.delete(root);\n",
    "        family.rootIdle = true;\n",
    "        family.terminal = aborted ? { aborted: true } : {};\n",
    "        settle(root, family);\n",
    "      });\n",
    "      on(\"session.idle\", (root, family, props, isRoot, id) => {\n",
    "        family.busy.delete(id);\n",
    "        if (isRoot) family.rootIdle = true;\n",
    "        settle(root, family);\n",
    "      });\n",
    "    } catch {}\n",
    "    try {\n",
    "      const off = api.event.on(\"tui.session.select\", () => {\n",
    "        try {\n",
    "          look();\n",
    "        } catch {}\n",
    "      });\n",
    "      if (typeof off === \"function\") unsubscribe.push(off);\n",
    "    } catch {}\n",
    "\n",
    "    try {\n",
    "      // Read once immediately: on a resume the route already names the session, and waiting\n",
    "      // a whole tick to say so would be a gap for no reason.\n",
    "      look();\n",
    "      const timer = setInterval(look, POLL_MS);\n",
    "      timer.unref?.();\n",
    "      api?.lifecycle?.onDispose?.(() => {\n",
    "        disposed = true;\n",
    "        try {\n",
    "          clearInterval(timer);\n",
    "        } catch {}\n",
    "        for (const off of unsubscribe) {\n",
    "          try {\n",
    "            off();\n",
    "          } catch {}\n",
    "        }\n",
    "      });\n",
    "    } catch {}\n",
    "    return {};\n",
    "  },\n",
    "};\n",
);

impl HarnessAdapter for Opencode {
    fn harness(&self) -> HarnessKind {
        HarnessKind::Opencode
    }

    /// Reads every row of `session` out of `<opencode_data>/opencode.db`.
    ///
    /// Contract beyond the trait's:
    /// - `reach` describes the database file: `Absent` when it is not there, `Unreadable` when
    ///   it exists but cannot be opened (permissions, a file that is not a database), cannot be
    ///   queried (another connection holds an exclusive lock), or does not have the `session`
    ///   table with `ID_COLUMN`, `DIRECTORY_COLUMN`, and `TITLE_COLUMN`. `Read` otherwise —
    ///   including when individual rows failed, which is what `skipped` is for.
    /// - Rows are read `ORDER BY` `ID_COLUMN`, so the listing order is deterministic across
    ///   ticks and across machines. `SessionListing::title` is the row's title, or empty when
    ///   the column is `NULL` — opencode storing no title is an honest absence, never a folder
    ///   name pressed into service.
    /// - A row whose id is `NULL` or empty, or whose directory is `NULL`, is a `SkippedSession`
    ///   naming the database, what was expected, and what was found: an id that cannot be
    ///   resumed and a folder that cannot be grouped are not Sessions agentlemancer can honestly
    ///   show, and neither is invented.
    /// - One `SignalSource::SessionStore` signal per listed Session carrying `Evidence::Touched`
    ///   stamped from `OPTIONAL_UPDATED_COLUMN` — the row exists and was touched, and nothing
    ///   more is claimed (assumption 3).
    /// - Every row with a non-null `OPTIONAL_PARENT_COLUMN` and a usable id is a
    ///   `non_sessions` entry, never a listing (assumption 4a).
    fn observe(&self, now: Timestamp) -> HarnessObservation {
        let path = self.database_path();
        let harness = self.harness();

        if let Err(error) = std::fs::metadata(&path) {
            return if error.kind() == std::io::ErrorKind::NotFound {
                HarnessObservation {
                    harness,
                    at: now,
                    reach: HarnessReach::Absent { path },
                    sessions: Vec::new(),
                    signals: Vec::new(),
                    skipped: Vec::new(),
                    lineage: Vec::new(),
                    non_sessions: Vec::new(),
                }
            } else {
                unreadable(
                    harness,
                    now,
                    path,
                    "a readable opencode.db file".to_owned(),
                    format!("could not read its metadata: {error}"),
                )
            };
        }

        match read_catalog(&path, harness) {
            Ok(read) => HarnessObservation {
                harness,
                at: now,
                reach: HarnessReach::Read,
                sessions: read.sessions,
                signals: read.signals,
                skipped: read.skipped,
                // opencode has no **Lineage**: its compaction is strictly in place and one
                // Session keeps one id forever, so there is nothing to resolve and reporting
                // none is a positive statement rather than a gap (`ADR-0012`).
                lineage: Vec::new(),
                non_sessions: read.non_sessions,
            },
            Err((expected, found)) => unreadable(harness, now, path, expected, found),
        }
    }

    /// `opencode --session <session-id>` — or `<configured path> --session <session-id>` when
    /// `[programs] opencode` names one ([`Self::harness_spelling`]).
    fn resume_argv(&self, session: &SessionId) -> Argv {
        Argv::new(
            self.harness_spelling(),
            vec![SESSION_FLAG.to_owned(), session.as_str().to_owned()],
        )
    }

    /// A bare `opencode`, or — with a prompt — `opencode --prompt=<prompt>`: the flag, `=` and
    /// the prompt's bytes as **one** argv word (measured, C1: a leading dash, flag-shaped prose,
    /// a newline and quotes are all the TUI's literal first message in this form; the two-word
    /// `--prompt <p>` prints `--help` for a leading `-`). The prompt is the last word and the
    /// `--prompt=` word is where the observer's options end ([`OPTIONS_END`]). The new Session's
    /// id is minted by opencode and learned from a later observation pass.
    fn summon_argv(&self, prompt: Option<&SummonPrompt>) -> Argv {
        let args = prompt.map_or_else(Vec::new, |prompt| {
            vec![format!("{PROMPT_FLAG_EQUALS}{}", prompt.as_str())]
        });
        Argv::new(self.harness_spelling(), args)
    }

    /// [`resume_argv`] read in reverse: the argument after an exact [`SESSION_FLAG`] token
    /// (`ADR-0002`'s 2026-08-09 addendum).
    ///
    /// This is opencode's **only** start signal. Its plugin API fires `session.created` on
    /// creation and nothing at all on a resume, so a Session resumed after a `WezTerm` restart has
    /// no hook pane, and its store never names a pid — the process table's own record of how the
    /// process was invoked is the one place the Session's identity survives.
    ///
    /// [`resume_argv`]: Self::resume_argv
    fn session_in_argv(&self, args: &str) -> Option<SessionId> {
        session_in_argv(args)
    }

    /// Always `RenameError::NotYetImplemented` today, and deliberately never `Ok`: the
    /// write-through to opencode is not built.
    ///
    /// opencode does support renaming a Session, through the HTTP API of its *running server* —
    /// which means a write-through needs to know whether a server is running and how to reach
    /// it, and this adapter is given neither.
    /// Writing the title straight into the database instead is refused on principle: opencode
    /// owns that file, holds it open, and caches from it, so an outside write is the corruption
    /// the prime directive puts first. Returning `Ok` without an effect would be worse than
    /// either — the user would be told their rename reached opencode when it did not.
    ///
    /// `NotYetImplemented` rather than `Unsupported`: opencode genuinely has a native rename,
    /// so the honest claim is "agentlemancer hasn't wired this up yet", not "the harness can't do
    /// this" — the distinction `RenameError` exists to let an adapter make truthfully. The
    /// user-visible outcome is the same either way: the local alias applies and the failure to
    /// write through is surfaced.
    fn rename_session(&self, session: &SessionId, title: &str) -> Result<(), RenameError> {
        let _ = (session, title);
        Err(RenameError::NotYetImplemented {
            harness: self.harness(),
        })
    }

    /// Plans every write both opencode Integrations need, **as one plan** (`ADR-0011`): the
    /// server plugin, then the generated TUI package tree, then the `tui.json`/`tui.jsonc` edit
    /// that points at it — writing nothing.
    ///
    /// The order is load-bearing, not incidental: `crate::install::apply` performs pending
    /// writes in this same order, so the TUI package tree lands on disk *before* `tui.json` is
    /// ever made to name it — "install writes what nothing points at yet" (`ADR-0011`, "The
    /// install: two targets, one plan, one order"). Every write shown is the exact content that
    /// will land, and `crate::install::apply`'s existing validate-all-before-any discipline is
    /// what makes the whole plan all-or-nothing: a drift anywhere aborts every write, not just
    /// the one that drifted. An already-installed Integration — both halves matching exactly —
    /// yields a plan with no writes (`InstallPlan::is_already_installed`).
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnexpected` when a file that is not agentlemancer's — one without
    /// `GENERATED_MARKER_PREFIX` on it — already occupies `plugin_path`,
    /// `tui_manifest_path`, or `tui_entry_path`: overwriting a file somebody
    /// else wrote is exactly the harm install must refuse, and the remedy in the message is to
    /// move that file aside. Also `ConfigUnexpected` when an injected path is not valid UTF-8 and
    /// therefore cannot be embedded in generated JavaScript, when `tui.json`/`tui.jsonc` is not a
    /// JSON object at its top level, or when its `plugin` key is present but is not a JSON array.
    /// `ConfigUnparseable` when an existing file is not UTF-8 or not JSON, and `Io` when a file
    /// could not be read.
    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError> {
        let mut writes: Vec<PlannedWrite> = Vec::new();
        writes.extend(self.plan_server_plugin_writes()?);
        writes.extend(self.plan_tui_package_writes()?);
        writes.extend(self.plan_tui_config_write()?);

        Ok(InstallPlan {
            harness: self.harness(),
            writes,
        })
    }

    /// Applies a plan from `plan_integration_install` through the shared write machinery
    /// (`crate::install::apply`): harness checked, the write classified against disk, then the
    /// write itself, atomically, into a plugin directory created if it is missing.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ProgramMismatch`, `PlanStale` (nothing written — re-run install),
    /// `ConfigUnparseable`, or `Io`, exactly as `crate::install::apply` reports them.
    fn apply_integration(&self, plan: &InstallPlan) -> Result<(), IntegrationError> {
        crate::install::apply(plan, self.harness())
    }

    /// Removes both opencode Integrations, in the order `ADR-0011` requires: agentlemancer's entry
    /// out of `tui.json`/`tui.jsonc` first, then the generated TUI package files, then the server
    /// plugin.
    ///
    /// "Uninstall stops pointing before it removes" — the same ordering invariant install writes
    /// under, run in reverse. A `tui.json`/`tui.jsonc` holding no agentlemancer entry is not rewritten
    /// at all (the same idempotence `crate::claude_code`'s hook removal has), and every generated
    /// file — the TUI package's two files and the server plugin — is recognized
    /// by `crate::install::is_generated` and left alone if a stranger's file occupies its path.
    /// Idempotent throughout: nothing installed is success, and uninstalling twice is a no-op the
    /// second time.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnparseable` when `tui.json`/`tui.jsonc` exists but is not UTF-8
    /// or not JSON; `ConfigUnexpected` when its `plugin` key is present but is not a JSON array;
    /// `Io` when a file could not be read, written, or removed. On any of these the config edit
    /// is aborted untouched, and — because the ordering invariant forbids removing the package
    /// while an entry might still name it — nothing else is removed either; re-running uninstall
    /// once the config is fixed finishes the job.
    fn uninstall_integration(&self) -> Result<(), IntegrationError> {
        if let Some(package) = self.tui_package_dir.to_str() {
            for candidate in self.tui_config_candidates() {
                remove_tui_plugin_entry(&candidate, package)?;
            }
        }
        // A non-UTF-8 package path could never have been written into `tui.json` in the first
        // place (`plan_tui_config_write` refuses it) — there is no entry to remove, and skipping
        // silently here is honest rather than a guess.

        crate::install::remove_generated_file(&self.tui_manifest_path())?;
        crate::install::remove_generated_file(&self.tui_entry_path())?;
        crate::install::remove_generated_file(&self.plugin_path())
    }
}

#[cfg(test)]
mod tests {
    use super::{Opencode, PLUGIN_HEAD, REPORTED_EVENTS, prompt_refusal};
    use crate::install::GENERATED_MARKER;
    use agentlemancer_core::domain::{HarnessKind, SessionId};
    use agentlemancer_core::ports::HarnessAdapter as _;
    use agentlemancer_core::ports::{PromptRefusal, SummonPrompt};
    use std::path::PathBuf;

    /// ADR-0011's TUI door: what the generated package must say, and what it must never say.
    ///
    /// The JavaScript itself cannot be executed here — that needs an opencode, and the wave's
    /// probe drove one under a private pty in a temp tree instead (`docs/adr/0011-…`). What
    /// belongs at this level is that the *content contract* the probe validated is the content
    /// this code emits, so a later edit cannot quietly drop a clause the probe relied on.
    mod tui_door {
        use super::{PathBuf, adapter};
        use crate::install::{GENERATED_MARKER, GENERATED_TUI_MARKER, is_generated};

        fn entry_source() -> String {
            let Some(source) = adapter().tui_entry_source() else {
                panic!("UTF-8 paths must yield TUI entry source")
            };
            source
        }

        #[test]
        fn the_manifest_declares_the_tui_entry_opencodes_loader_looks_for_and_no_dependency() {
            let manifest = adapter().tui_manifest_source();
            let parsed: serde_json::Value = match serde_json::from_str(&manifest) {
                Ok(value) => value,
                Err(error) => panic!("the manifest must be strict JSON, got {error:?}: {manifest}"),
            };

            assert_eq!(
                parsed.pointer("/exports/.~1tui"),
                Some(&serde_json::Value::String(format!(
                    "./{}",
                    super::super::TUI_ENTRY_FILE_NAME
                ))),
                "opencode resolves a tui target through exports[\"./tui\"] and nothing else: \
                 {manifest}"
            );
            assert_eq!(
                parsed.get("name").and_then(serde_json::Value::as_str),
                Some(super::super::TUI_PACKAGE_NAME)
            );
            for absent in ["dependencies", "devDependencies", "peerDependencies"] {
                assert!(
                    parsed.get(absent).is_none(),
                    "nothing is ever installed onto the user's machine on agentlemancer's behalf, so \
                     the package declares no {absent}: {manifest}"
                );
            }
            assert!(
                is_generated(&manifest),
                "install must be able to recognize and replace it, and uninstall to remove it"
            );
            assert!(manifest.contains(GENERATED_TUI_MARKER), "{manifest}");
            assert!(
                !manifest.contains(GENERATED_MARKER),
                "the server plugin's version must not travel on the TUI package: two contracts, \
                 two versions that move independently"
            );
        }

        #[test]
        fn the_entry_exports_tui_and_an_id_and_never_a_server_half() {
            let source = entry_source();

            assert!(
                source.starts_with(&format!("// {GENERATED_TUI_MARKER}")),
                "{source}"
            );
            assert!(source.contains("tui: async (api) =>"), "{source}");
            assert!(
                source.contains("id: \"agentlemancer\""),
                "opencode refuses a path-installed plugin that exports no id: {source}"
            );
            assert!(
                !source.contains("server:"),
                "opencode refuses a module that exports both server() and tui(), and the server \
                 half is a separate file that must keep working untouched: {source}"
            );
        }

        #[test]
        fn the_event_is_agentlemancers_own_spelling_and_the_payload_is_the_same_four_fields() {
            let source = entry_source();

            assert!(
                source.contains("type: \"agentlemancer.session.attached\""),
                "the wire spelling `agentlemancer_core::events_fold::HookEventKind::SessionAttached` \
                 parses, verbatim: {source}"
            );
            for field in [
                "session: root,",
                "directory: directory(),",
                "pane: process.env.WEZTERM_PANE",
            ] {
                assert!(source.contains(field), "missing {field}: {source}");
            }
            assert!(
                !source.contains("...props") && !source.contains("properties:"),
                "an opencode event's properties can carry conversation text: the v2 plugin reads \
                 the ids and status it needs out of them, and never forwards them: {source}"
            );
            assert!(
                !source.contains("state.session.messages"),
                "`state.session.messages` sits right beside the status/permission/question \
                 readers the v2 attach uses and would read the observed conversation: {source}"
            );
        }

        #[test]
        fn one_session_named_or_nothing_at_all_and_never_a_truncated_identity() {
            let source = entry_source();

            assert!(
                source.contains("if (route?.name !== \"session\") return null;"),
                "a home route names no Session, honestly: {source}"
            );
            assert!(
                source.contains("typeof id !== \"string\" || id.length === 0"),
                "an absent, empty or non-string id yields no event, never a null session: \
                 {source}"
            );
            assert!(
                source.contains("if (id.length > MAX_SESSION_CHARS) return null;"),
                "an over-long id is dropped, never cut: a shortened id is a different id, and \
                 so a lie about which Card an event belongs to: {source}"
            );
            assert!(
                source.contains(&format!(
                    "const MAX_SESSION_CHARS = {};",
                    super::super::MAX_SESSION_CHARS
                )),
                "the cap has one owner, in Rust: {source}"
            );
        }

        #[test]
        fn the_render_thread_is_never_blocked_thrown_out_of_or_held_open() {
            let source = entry_source();

            assert!(
                source.contains(&format!(
                    "const POLL_MS = {};",
                    super::super::ROUTE_POLL_MILLIS
                )),
                "the interval has one owner, in Rust, with its trade-off documented there: \
                 {source}"
            );
            assert!(
                source.contains("timer.unref?.();"),
                "the timer must never be the reason opencode is still running: {source}"
            );
            assert!(
                source.contains("clearInterval(timer)") && source.contains("onDispose"),
                "the poll stops when the TUI tears the plugin down: {source}"
            );
            assert!(
                source.contains("if (root === selected) return;")
                    && source
                        .contains("if (level === (family.inflight ?? family.baseline)) return;"),
                "dedupe is on the value, not the tick: one attach per selection and one edge per \
                 level change, so a poll flood is structurally impossible: {source}"
            );
            assert_eq!(
                source.matches("} catch {}").count(),
                13,
                "every callback body is wrapped whole — the spawn and its callbacks, the poll, \
                 every handler, the setup, and the dispose — because a promise that agentlemancer \
                 dying affects nothing cannot be delegated to another program's error handling: \
                 {source}"
            );
            assert!(
                source.contains("detached: true")
                    && source.contains("reporter.stdin.unref?.();")
                    && source.contains("reporter.unref();"),
                "the same detached, doubly-unreferenced spawn the server plugin uses, and for \
                 the same reason — opencode must be free to exit the instant it wants to: \
                 {source}"
            );
            assert!(
                source.matches("await ").count() == 3
                    && source.matches("await api.state.session.").count() == 3
                    && source.matches(".then(").count() == 2,
                "the poll and every handler wait for nothing on the render thread: the only \
                 awaits are the three attach-time state reads, inside one detached promise \
                 chain: {source}"
            );
        }

        #[test]
        fn the_reporter_argv_is_the_one_way_door_and_a_non_utf8_root_refuses_rather_than_lies() {
            let source = entry_source();

            assert!(
                source.contains(
                    "[\"/opt/agentlemancer\",\"hook\",\"opencode\",\
                     \"--events-root\",\"/home/u/.local/share/agentlemancer/events\"]"
                ),
                "the TUI half reports through the *same* hook command line as the server half — \
                 one contract in users' configs, not two: {source}"
            );

            #[cfg(unix)]
            {
                use std::ffi::OsString;
                use std::os::unix::ffi::OsStringExt as _;

                let hostile = PathBuf::from(OsString::from_vec(vec![b'/', 0xff, b'x']));
                let refused = Opencode::new(
                    PathBuf::from("/d"),
                    PathBuf::from("/p"),
                    PathBuf::from("/c"),
                    PathBuf::from("/t"),
                    PathBuf::from("/opt/agentlemancer"),
                    hostile,
                );
                assert_eq!(
                    refused.tui_entry_source(),
                    None,
                    "a lossy events root would silently send events somewhere else"
                );
            }
        }

        use super::Opencode;
    }

    fn adapter() -> Opencode {
        Opencode::new(
            PathBuf::from("/home/u/.local/share/opencode"),
            PathBuf::from("/home/u/.config/opencode/plugins"),
            PathBuf::from("/home/u/.config/opencode"),
            PathBuf::from("/home/u/.local/share/agentlemancer/integrations/opencode-tui"),
            PathBuf::from("/opt/agentlemancer"),
            PathBuf::from("/home/u/.local/share/agentlemancer/events"),
        )
    }

    fn plugin_source() -> String {
        let Some(source) = adapter().plugin_source() else {
            panic!("UTF-8 paths must yield plugin source")
        };
        source
    }

    #[test]
    fn the_paths_are_derived_from_the_injected_roots_and_nothing_ambient() {
        let opencode = adapter();

        assert_eq!(
            opencode.database_path(),
            PathBuf::from("/home/u/.local/share/opencode/opencode.db")
        );
        assert_eq!(
            opencode.plugin_path(),
            PathBuf::from("/home/u/.config/opencode/plugins/agentlemancer.js")
        );
        assert_eq!(opencode.harness(), HarnessKind::Opencode);
    }

    #[test]
    fn resume_and_summon_argv_are_opencodes_own_mechanisms() {
        let opencode = adapter();
        let session = SessionId::new("ses_abc".to_owned());

        assert_eq!(
            opencode.resume_argv(&session).to_vec(),
            vec![
                "opencode".to_owned(),
                "--session".to_owned(),
                "ses_abc".to_owned()
            ]
        );
        assert_eq!(
            opencode.summon_argv(None).to_vec(),
            vec!["opencode".to_owned()]
        );
        assert_eq!(opencode.harness_spelling(), "opencode");
    }

    #[test]
    fn a_prompt_is_one_flag_word_and_the_last_word() {
        let opencode = adapter();
        for prompt in [
            "Fix the bug",
            "-x",
            "--print this sentence please",
            "--session ses_abc explain",
            "line one\nline two",
            "it's $HOME; `id`",
            "help/",
        ] {
            let prompt = SummonPrompt::new(prompt.to_owned()).unwrap_or_else(|| panic!("{prompt}"));
            assert_eq!(
                opencode.summon_argv(Some(&prompt)).to_vec(),
                vec![
                    "opencode".to_owned(),
                    format!("--prompt={}", prompt.as_str())
                ]
            );
        }
    }

    #[test]
    fn only_a_prompt_starting_with_a_slash_is_refused() {
        for refused in ["/help", "/", "/compact now"] {
            assert_eq!(
                prompt_refusal(refused),
                Some(PromptRefusal::SlashFirst),
                "{refused}"
            );
        }
        for literal in ["help/", "-x", "update", "@notes.txt x", " /help", "mcp"] {
            assert_eq!(prompt_refusal(literal), None, "{literal:?}");
        }
    }

    #[test]
    fn a_configured_program_replaces_the_bare_name_in_both_invocations() {
        // `[programs] opencode = "/Users/u/.opencode/bin/opencode"` (`ADR-0010`): the spelling
        // travels verbatim into both argvs and nowhere else — the flag, the id, and the order
        // are untouched, so `session_in_argv` reads the same command line back.
        let opencode = adapter().with_program("/Users/u/.opencode/bin/opencode".to_owned());
        let session = SessionId::new("ses_abc".to_owned());

        assert_eq!(
            opencode.resume_argv(&session).to_vec(),
            vec![
                "/Users/u/.opencode/bin/opencode".to_owned(),
                "--session".to_owned(),
                "ses_abc".to_owned()
            ]
        );
        assert_eq!(
            opencode.summon_argv(None).to_vec(),
            vec!["/Users/u/.opencode/bin/opencode".to_owned()]
        );
        assert_eq!(
            super::session_in_argv("/Users/u/.opencode/bin/opencode --session ses_abc"),
            Some(SessionId::new("ses_abc".to_owned())),
            "an absolute program spelling must not disturb argv attribution"
        );
    }

    #[test]
    fn the_generated_plugin_is_recognizable_and_spawns_the_injected_reporter() {
        let source = plugin_source();

        assert!(
            source.starts_with("// "),
            "the marker must be on the first line, where uninstall looks: {source}"
        );
        assert!(source.contains(GENERATED_MARKER), "{source}");
        assert!(source.contains(PLUGIN_HEAD), "{source}");
        assert!(
            source.contains(
                "[\"/opt/agentlemancer\",\"hook\",\"opencode\",\"--events-root\",\
                 \"/home/u/.local/share/agentlemancer/events\"]"
            ),
            "the argv must be a JSON literal naming the injected binary and root: {source}"
        );
        assert!(source.ends_with("});\n"), "{source}");
    }

    #[test]
    fn the_generated_plugin_swallows_every_failure_and_never_waits() {
        let source = plugin_source();

        assert!(source.contains("detached: true"), "{source}");
        assert!(source.contains("reporter.unref()"), "{source}");
        assert!(source.contains("} catch {}"), "{source}");
        assert!(
            source.contains("reporter.on(\"error\", () => {})"),
            "a spawn failure must not reach the opencode session: {source}"
        );
        assert!(
            !source.contains("await new Promise"),
            "nothing here may wait on the reporter: {source}"
        );
    }

    #[test]
    fn the_generated_plugin_unreferences_the_pipe_as_well_as_the_child() {
        // `child.unref()` alone leaves the stdin socket referenced, so the host's event loop
        // waits for the payload to drain before it can exit. Both handles, or the guarantee
        // that opencode may exit immediately is not structural.
        let source = plugin_source();

        let Some(end) = source.find("reporter.stdin.end(") else {
            panic!("the payload must be written to stdin: {source}")
        };
        let Some(stdin_unref) = source.find("reporter.stdin.unref") else {
            panic!("stdin must be unreferenced too: {source}")
        };
        let Some(child_unref) = source.find("reporter.unref()") else {
            panic!("the child must be unreferenced: {source}")
        };
        assert!(
            end < stdin_unref && stdin_unref < child_unref,
            "unreferencing must follow the write, or the payload never leaves: {source}"
        );
    }

    #[test]
    fn the_generated_plugin_reports_only_the_allow_listed_events() {
        let source = plugin_source();

        assert!(
            source.contains(
                "const REPORTED = new Set([\"session.created\",\"permission.asked\",\
                 \"session.idle\"])"
            ),
            "the allow-list is rendered from REPORTED_EVENTS, so it cannot drift: {source}"
        );
        assert!(
            source.contains("if (!REPORTED.has(event?.type)) return;"),
            "the drop must happen before anything is spawned: {source}"
        );
        for event in REPORTED_EVENTS {
            assert!(source.contains(event), "{event} missing from {source}");
        }
    }

    #[test]
    fn the_allow_list_holds_the_start_signal_and_no_high_frequency_event() {
        // The gap this closes: with only `permission.asked` and `session.idle`, a session the
        // user had just started stayed invisible until the agent's first reply. The events
        // deliberately *not* here are the ones that fire per token or per keystroke — reporting
        // one would spawn a process inside the user's session that often.
        assert!(
            REPORTED_EVENTS.contains(&"session.created"),
            "a fresh Session must be visible before it says anything"
        );
        for noisy in [
            "message.part.updated",
            "message.part.delta",
            "session.updated",
            "session.status",
            "file.edited",
            "tool.execute.before",
        ] {
            assert!(
                !REPORTED_EVENTS.contains(&noisy),
                "{noisy} fires far too often to spawn a reporter for"
            );
        }
        // No exit event: opencode publishes none that names a Session (module docs,
        // assumption 6), and listing one that cannot be attributed would put events in the log
        // that belong to no Card.
        for absent in [
            "session.deleted",
            "global.disposed",
            "server.instance.disposed",
        ] {
            assert!(
                !REPORTED_EVENTS.contains(&absent),
                "{absent} names no Session, so it is not reported"
            );
        }
    }

    #[test]
    fn the_session_id_is_read_from_a_nested_info_as_well_as_a_flat_field() {
        // opencode's own SDK types spell `session.created`'s payload both ways across
        // generations — `{ sessionID, info }` and `{ info }` alone — so reading only the flat
        // field would report a null session on the very event added to make a new session
        // visible. Only the id is taken from `info`; nothing else of it is read.
        let source = plugin_source();

        assert!(
            source.contains("event?.properties?.sessionID ??"),
            "{source}"
        );
        assert!(
            source.contains("event?.properties?.info?.id;"),
            "the nested spelling must be read too: {source}"
        );
        assert!(
            !source.contains("info?.title") && !source.contains("info,"),
            "and nothing else of `info` may travel: {source}"
        );
    }

    #[test]
    fn the_generated_plugin_never_forwards_event_properties() {
        // Privacy and a one-way door at once: an event's properties can carry conversation
        // text, and agentlemancer's event files are append-only and long-lived.
        let source = plugin_source();

        assert!(
            !source.contains("properties: event"),
            "no properties passthrough may ever be reintroduced: {source}"
        );
        assert!(
            source.contains("session: typeof id === \"string\" ? id : null"),
            "the session id travels only when it is a string: {source}"
        );
        for field in ["type:", "session:", "directory,", "pane:"] {
            assert!(source.contains(field), "{field} missing from {source}");
        }
        let Some(payload_start) = source.find("JSON.stringify({") else {
            panic!("the payload must be built with JSON.stringify: {source}")
        };
        let payload_end = match source[payload_start..].find("});") {
            Some(at) => payload_start + at,
            None => panic!("unterminated payload literal: {source}"),
        };
        let payload = &source[payload_start..payload_end];
        let fields: Vec<&str> = payload
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        assert_eq!(
            fields,
            [
                "type: event?.type ?? null,",
                "session: typeof id === \"string\" ? id : null,",
                "directory,",
                "pane: process.env.WEZTERM_PANE ?? null,",
            ],
            "exactly these four fields leave the observed program — nothing else"
        );
    }

    #[test]
    fn a_path_holding_a_quote_stays_inside_its_json_string() {
        let hostile = Opencode::new(
            PathBuf::from("/d"),
            PathBuf::from("/p"),
            PathBuf::from("/c"),
            PathBuf::from("/t"),
            PathBuf::from("/opt/it\"s/agentlemancer"),
            PathBuf::from("/e"),
        );

        let Some(source) = hostile.plugin_source() else {
            panic!("a UTF-8 path with a quote must still yield source")
        };

        assert!(
            source
                .contains(r#"["/opt/it\"s/agentlemancer","hook","opencode","--events-root","/e"]"#),
            "{source}"
        );
    }
}
