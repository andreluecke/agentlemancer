//! The opencode [`LedgerReader`] (ADR-0049): a Session's usage, turns, context and
//! window from opencode's own SQLite database and model metadata, read-only.
//!
//! **Mutable rows, short snapshots.** opencode updates, deletes and reverts rows, at equal
//! timestamps, under a WAL: no row-id or timestamp cursor outlives a build. A read is a build of
//! one or more steps; each step is a short read-only snapshot (`BEGIN DEFERRED`, `PRAGMA
//! data_version`, a bounded page of rows, `COMMIT`) with a zero busy timeout, and no transaction
//! spans steps. Within the SQL phases consistency across steps is proved instead: `data_version` on
//! the build's one idle connection (another connection committed to the same file) and the database
//! file's identity (a replacement), and a failed proof restarts the build — never a mixture, never
//! published. The proof ends with the connection: the Side phase (config layers and the catalog)
//! runs after the cut, guarded by its own file identities, and a database commit during it is not
//! seen here — the lane hears it and drops the in-flight answer as an older epoch (ADR-0050).
//!
//! The reader writes no opencode data: not the database or its `-wal`, no config, no pragma that
//! writes, no checkpoint, no index, no migration, no copy. Opening a WAL database read-only makes
//! SQLite itself create or update the `-shm` coordination file; that is the one permitted side
//! effect (ADR-0049, ruling 2026-10-29).

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use agentlemancer_core::domain::{HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    Coverage, LedgerReading, OwnershipMiss, Reason, SourceGeneration,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use rusqlite::{Connection, OpenFlags, Row, params, types::ValueRef};

use super::DATABASE_FILE_NAME;

mod fold;
mod timing;
mod window;

use fold::{Fold, data_bytes};
use timing::{MemberFold, Standing, TimingSet};
use window::{CatalogCache, LayerSource, Side, SideStep, WindowOutcome};

/// The session row's totals, `revert` and `time_compacting` (Rule Os, Ov, Oc).
pub const LEDGER_SESSION_QUERY: &str = "SELECT cost, tokens_input, tokens_output, tokens_reasoning, \
    tokens_cache_read, tokens_cache_write, revert, time_compacting, time_created \
    FROM session WHERE id = ?1";
/// One page of the Sessions that name one Session as their parent (Rule Of: the family, found by
/// `session.parent_id` only), keyed by `rowid` so the index `session_parent_idx` serves it with no
/// sort. Tokens and cost never add a child's work; timing does.
pub const LEDGER_FAMILY_CHILDREN_QUERY: &str = "SELECT rowid, id FROM session \
    WHERE parent_id = ?1 AND rowid > ?2 ORDER BY rowid LIMIT ?3";
/// Children read per page of the family discovery.
pub const FAMILY_PAGE: i64 = 64;
/// The most Sessions of one family a read follows; a 257th is not added and model and tool time
/// read partial.
pub const MAX_FAMILY_MEMBERS: usize = 256;
/// One page of the Session's messages, ordered by the index.
pub const LEDGER_MESSAGES_PAGE_QUERY: &str = "SELECT id, time_created, data FROM message \
    WHERE session_id = ?1 AND (time_created, id) > (?2, ?3) ORDER BY time_created, id";
/// One page of the Session's parts, ordered by rowid (an `ORDER BY id` would sort the whole set).
pub const LEDGER_PARTS_PAGE_QUERY: &str = "SELECT rowid, id, message_id, data FROM part \
    WHERE session_id = ?1 AND rowid > ?2 ORDER BY rowid";
/// The one event type Rule Oa reads (bound as `?2`): opencode's message write.
pub const LEDGER_MESSAGE_EVENT_TYPE: &str = "message.updated.1";
/// The Session's message-write events in order — opencode's own identity for a message (Rule Oa).
pub const LEDGER_EVENTS_PAGE_QUERY: &str = "SELECT seq, data FROM event \
    WHERE aggregate_id = ?1 AND type = ?2 AND seq > ?3 ORDER BY seq";
/// Every statement the reader prepares, in its order.
pub const LEDGER_QUERIES: [&str; 5] = [
    LEDGER_SESSION_QUERY,
    LEDGER_FAMILY_CHILDREN_QUERY,
    LEDGER_MESSAGES_PAGE_QUERY,
    LEDGER_EVENTS_PAGE_QUERY,
    LEDGER_PARTS_PAGE_QUERY,
];

/// The catalog cache's file name in opencode's cache directory.
pub const CATALOG_CACHE_FILE_NAME: &str = "models.json";
/// The global config files, lowest precedence first.
pub const GLOBAL_CONFIG_FILE_NAMES: [&str; 3] = ["config.json", "opencode.json", "opencode.jsonc"];
/// The project config files of one directory, lowest precedence first.
pub const PROJECT_CONFIG_FILE_NAMES: [&str; 2] = ["opencode.json", "opencode.jsonc"];
/// The config files of one `.opencode` directory, lowest precedence first.
pub const DOT_OPENCODE_FILE_NAMES: [&str; 2] = ["opencode.json", "opencode.jsonc"];
/// The longest config layer read.
pub const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// The longest catalog cache read.
pub const MAX_CATALOG_BYTES: u64 = 64 * 1024 * 1024;
/// The smallest slice of a side file one step reads when little of its budget is left (the
/// progress guarantee: a step always takes at least one row or one slice).
pub const MIN_SIDE_CHUNK_BYTES: u64 = 4096;

/// How many unfinished builds the reader holds.
const MAX_BUILDS: usize = 2;
/// How many restarts one build survives before it fails retriably.
const MAX_RESTARTS: u32 = 3;

/// Where opencode keeps what the ledger reads. Injected (paths are the shell's, `crate::paths`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpencodeLedgerRoots {
    /// Holds `opencode.db`.
    pub data_dir: PathBuf,
    /// opencode's global config directory.
    pub config_dir: PathBuf,
    /// opencode's cache directory, holding `models.json`.
    pub cache_dir: PathBuf,
    /// The home directory (opencode reads `~/.opencode`).
    pub home_dir: PathBuf,
    /// The managed config directory.
    pub managed_dir: PathBuf,
    /// opencode's configuration variables as the cockpit's own environment holds them.
    pub env: OpencodeConfigEnv,
}

/// `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR`, `OPENCODE_CONFIG_CONTENT` and
/// `OPENCODE_DISABLE_PROJECT_CONFIG`. Read by the shell, never by the reader: it assumes opencode
/// started under the environment the cockpit did, which an observer cannot check.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpencodeConfigEnv {
    /// `OPENCODE_CONFIG`: one extra config file.
    pub config: Option<PathBuf>,
    /// `OPENCODE_CONFIG_DIR`: one extra directory holding `opencode.json`/`opencode.jsonc`.
    pub config_dir: Option<PathBuf>,
    /// `OPENCODE_CONFIG_CONTENT`: an inline config.
    pub content: Option<String>,
    /// `OPENCODE_DISABLE_PROJECT_CONFIG` read as opencode reads it (`true` or `1`, any case). When
    /// true opencode loads no project file and walks no project `.opencode` directory: both are
    /// absent from the window lookup and from the watch plan; the global files, `config`,
    /// `~/.opencode`, `config_dir`, the inline layer and the managed directory still apply.
    pub disable_project: bool,
}

/// Why one opencode read failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum OpencodeLedgerError {
    #[error("no opencode database")]
    DatabaseAbsent,
    #[error("the database path is not a regular file")]
    NotAFile,
    #[error("no session row for this Session")]
    SessionAbsent,
    #[error("the database is locked")]
    Busy,
    #[error("the database kept changing under the read")]
    Changing,
    #[error("the database could not be read")]
    Io,
    #[error("the database is not a database")]
    Corrupt,
    #[error("the schema is not the one this reader knows")]
    Schema,
}

impl OpencodeLedgerError {
    /// The port's error. `line` is `0`: there are no lines.
    fn at(&self) -> LedgerReadError {
        match self {
            Self::DatabaseAbsent | Self::SessionAbsent => LedgerReadError::Absent,
            Self::Busy | Self::Changing | Self::Io => LedgerReadError::Unreadable {
                retry: Retry::Retriable,
            },
            Self::Corrupt | Self::NotAFile => LedgerReadError::Unreadable {
                retry: Retry::Terminal,
            },
            Self::Schema => LedgerReadError::Unsupported { line: 0 },
        }
    }
}

/// Classifies a SQLite failure by its primary code, never by its message.
fn classify(error: &rusqlite::Error, preparing: bool) -> OpencodeLedgerError {
    use rusqlite::ErrorCode as Code;
    match error {
        rusqlite::Error::SqliteFailure(failure, _) => match failure.code {
            Code::DatabaseBusy | Code::DatabaseLocked => OpencodeLedgerError::Busy,
            Code::DatabaseCorrupt | Code::NotADatabase => OpencodeLedgerError::Corrupt,
            Code::CannotOpen
            | Code::SystemIoFailure
            | Code::PermissionDenied
            | Code::AuthorizationForStatementDenied
            | Code::ReadOnly
            | Code::OutOfMemory
            | Code::FileLockingProtocolFailed => OpencodeLedgerError::Io,
            _ if preparing => OpencodeLedgerError::Schema,
            _ => OpencodeLedgerError::Io,
        },
        _ => OpencodeLedgerError::Schema,
    }
}

fn prepare_error(error: &rusqlite::Error) -> OpencodeLedgerError {
    classify(error, true)
}

fn step_error(error: &rusqlite::Error) -> OpencodeLedgerError {
    classify(error, false)
}

/// The database file's identity: `(dev, ino, birth time)`. A build whose identity differs from
/// the file at the path is a replacement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DbIdentity {
    dev: u64,
    ino: u64,
    birth: Option<SystemTime>,
}

fn identity_of(path: &Path) -> Result<DbIdentity, OpencodeLedgerError> {
    let meta = fs::metadata(path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            OpencodeLedgerError::DatabaseAbsent
        } else {
            OpencodeLedgerError::Io
        }
    })?;
    if !meta.is_file() {
        return Err(OpencodeLedgerError::NotAFile);
    }
    Ok(DbIdentity {
        dev: meta.dev(),
        ino: meta.ino(),
        birth: meta.created().ok(),
    })
}

/// One step's spending: row bytes and side-file bytes against the budget, checked after each row
/// or slice, always taking at least one.
#[derive(Debug)]
struct Spend {
    budget: u64,
    spent: u64,
    took: bool,
}

impl Spend {
    const fn new(budget: u64) -> Self {
        Self {
            budget,
            spent: 0,
            took: false,
        }
    }

    fn take(&mut self, bytes: u64) {
        self.spent = self.spent.saturating_add(bytes);
        self.took = true;
    }

    const fn exhausted(&self) -> bool {
        self.took && self.spent >= self.budget
    }

    const fn remaining(&self) -> u64 {
        self.budget.saturating_sub(self.spent)
    }
}

/// Where a build is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    Session,
    Messages {
        after: (i64, String),
    },
    Events {
        after: i64,
    },
    Parts {
        after: i64,
    },
    /// Rule Of: breadth-first discovery of the descendants by `parent_id`.
    Family {
        frontier: VecDeque<String>,
        members: Vec<String>,
        seen: BTreeSet<String>,
        after: i64,
    },
    /// Rule Of: each descendant's messages, then its parts, into the timing fold.
    Member {
        members: Vec<String>,
        index: usize,
        parts: bool,
        after: (i64, String),
    },
    Side,
    Done,
}

/// One Session's unfinished (or finishing) build.
struct Build {
    identity: DbIdentity,
    conn: Option<Connection>,
    data_version: Option<i64>,
    restarts: u32,
    phase: Phase,
    fold: Fold,
    /// The family's rows for timing: the root's, then each descendant's.
    timing: TimingSet,
    side: Option<Side>,
    window: Option<WindowOutcome>,
    /// Bytes consumed across steps (the `InProgress` count).
    total: u64,
}

impl Build {
    fn fresh(identity: DbIdentity, restarts: u32) -> Result<Self, OpencodeLedgerError> {
        if restarts > MAX_RESTARTS {
            return Err(OpencodeLedgerError::Changing);
        }
        Ok(Self {
            identity,
            conn: None,
            data_version: None,
            restarts,
            phase: Phase::Session,
            fold: Fold::default(),
            timing: TimingSet::default(),
            side: None,
            window: None,
            total: 0,
        })
    }

    /// Drops the half-built fold and starts over from the session row (the same connection and
    /// file: a same-file restart; or after the caller swapped `conn` and `identity`).
    fn restart(&mut self) -> Result<(), OpencodeLedgerError> {
        self.restarts += 1;
        if self.restarts > MAX_RESTARTS {
            return Err(OpencodeLedgerError::Changing);
        }
        self.phase = Phase::Session;
        self.fold = Fold::default();
        self.timing = TimingSet::default();
        self.side = None;
        self.window = None;
        Ok(())
    }

    /// A replacement restart: the old connection is closed, the new identity taken.
    fn replace(&mut self, identity: DbIdentity) -> Result<(), OpencodeLedgerError> {
        self.conn = None;
        self.data_version = None;
        self.identity = identity;
        self.restart()
    }
}

/// The last reading's file identity and generation, per Session.
struct Memo {
    identity: DbIdentity,
    generation: SourceGeneration,
}

/// The opencode [`LedgerReader`]: bounded steps of short read-only snapshots of the Session's
/// rows, then the model's window from the config layers and the catalog cache.
pub struct OpencodeLedgerReader {
    roots: OpencodeLedgerRoots,
    counter: u64,
    memos: HashMap<SessionId, Memo>,
    /// Least recently stepped first.
    builds: Vec<(SessionId, Build)>,
    catalog: Option<CatalogCache>,
}

impl OpencodeLedgerReader {
    /// A reader over `roots`.
    #[must_use]
    pub fn new(roots: OpencodeLedgerRoots) -> Self {
        Self {
            roots,
            counter: 0,
            memos: HashMap::new(),
            builds: Vec::new(),
            catalog: None,
        }
    }

    fn database(&self) -> PathBuf {
        self.roots.data_dir.join(DATABASE_FILE_NAME)
    }

    fn take_build(&mut self, session: &SessionId) -> Option<Build> {
        let at = self.builds.iter().position(|(s, _)| s == session)?;
        Some(self.builds.remove(at).1)
    }

    fn keep_build(&mut self, session: SessionId, build: Build) {
        while self.builds.len() >= MAX_BUILDS {
            self.builds.remove(0);
        }
        self.builds.push((session, build));
    }

    fn read_session(&mut self, request: &LedgerRequest) -> Result<LedgerStep, OpencodeLedgerError> {
        let path = self.database();
        let identity = identity_of(&path)?;
        let mut build = match self.take_build(&request.session) {
            Some(held) if held.identity == identity => held,
            Some(held) => Build::fresh(identity, held.restarts + 1)?,
            None => Build::fresh(identity, 0)?,
        };
        let mut spend = Spend::new(request.budget.get());
        let done = self.advance(&mut build, request, &path, &mut spend)?;
        let cost = ReadCost {
            content_bytes: spend.spent,
            verification_bytes: 0,
            ownership_bytes: 0,
        };
        build.total = build.total.saturating_add(spend.spent);
        if !done {
            let generation = self.memos.get(&request.session).map_or_else(
                || SourceGeneration::new(self.counter),
                |memo| memo.generation,
            );
            let total = build.total;
            self.keep_build(request.session.clone(), build);
            return Ok(LedgerStep::InProgress {
                generation,
                cost,
                read: total,
                // Rows, not a file: the spent bytes are no fraction of anything (I29).
                total: None,
            });
        }
        let window = build.window.take().unwrap_or_else(WindowOutcome::no_model);
        let coverage = Coverage {
            bytes: build.fold.bytes + window.bytes,
            lines: build.fold.lines,
            files: 1 + window.files,
        };
        let facts = build.fold.facts(window);
        let standing = match (build.fold.ownership_miss(), build.fold.row_reason()) {
            (Some(OwnershipMiss::NotProved { .. }), _) => {
                Standing::Unowned(Reason::UnsupportedFormat)
            }
            (Some(OwnershipMiss::EventsMalformed), _) => Standing::Unowned(Reason::MalformedRecord),
            (Some(OwnershipMiss::Ancestor(_)), _) => Standing::Unowned(Reason::NotRecorded),
            (None, Some(reason)) => Standing::Unobserved(reason),
            (None, None) => Standing::Observed,
        };
        let timing = build.timing.evidence(&standing);
        let generation = match self.memos.get(&request.session) {
            Some(memo) if memo.identity == build.identity => memo.generation,
            _ => {
                self.counter += 1;
                SourceGeneration::new(self.counter)
            }
        };
        self.memos.insert(
            request.session.clone(),
            Memo {
                identity: build.identity,
                generation,
            },
        );
        Ok(LedgerStep::Complete {
            reading: Box::new(LedgerReading {
                generation,
                coverage,
                prices: None,
                facts,
                timing,
                timing_revision: 0,
            }),
            cost,
        })
    }

    /// Runs the build until the budget is spent (`false`) or it is finished and its file proved
    /// the same (`true`).
    fn advance(
        &mut self,
        build: &mut Build,
        request: &LedgerRequest,
        path: &Path,
        spend: &mut Spend,
    ) -> Result<bool, OpencodeLedgerError> {
        loop {
            match build.phase {
                Phase::Done => {
                    // The file at the path must still be the one the fold describes.
                    let now = identity_of(path)?;
                    if now == build.identity {
                        return Ok(true);
                    }
                    build.replace(now)?;
                }
                Phase::Side => {
                    let roots = &self.roots;
                    let Some(side) = build.side.as_mut() else {
                        build.restart()?;
                        continue;
                    };
                    match side.step(roots, &mut self.catalog, spend) {
                        SideStep::More => return Ok(false),
                        SideStep::Restart => {
                            build.restarts += 1;
                            if build.restarts > MAX_RESTARTS {
                                return Err(OpencodeLedgerError::Changing);
                            }
                            build.side = self.new_side(build, request);
                        }
                        SideStep::Done(outcome) => {
                            build.window = Some(outcome);
                            build.phase = Phase::Done;
                        }
                    }
                }
                Phase::Session
                | Phase::Messages { .. }
                | Phase::Events { .. }
                | Phase::Parts { .. }
                | Phase::Family { .. }
                | Phase::Member { .. } => {
                    let conn = match build.conn.take() {
                        Some(conn) => conn,
                        None => open(path)?,
                    };
                    rows_step(&conn, request, build, spend)?;
                    match build.phase {
                        Phase::Side => {
                            build.side = self.new_side(build, request);
                            if build.side.is_none() {
                                build.window = Some(WindowOutcome::no_model());
                                build.phase = Phase::Done;
                            }
                        }
                        Phase::Done => {}
                        Phase::Session
                        | Phase::Messages { .. }
                        | Phase::Events { .. }
                        | Phase::Parts { .. }
                        | Phase::Family { .. }
                        | Phase::Member { .. } => {
                            build.conn = Some(conn);
                            return Ok(false);
                        }
                    }
                }
            }
        }
    }

    fn new_side(&self, build: &Build, request: &LedgerRequest) -> Option<Side> {
        build
            .fold
            .model_pair()
            .map(|model| Side::new(&self.roots, &request.folder, model))
    }
}

/// Opens the database read-only, never waiting on a lock.
fn open(path: &Path) -> Result<Connection, OpencodeLedgerError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| step_error(&e))?;
    conn.busy_timeout(Duration::ZERO)
        .map_err(|e| step_error(&e))?;
    Ok(conn)
}

/// One step's snapshot: `BEGIN DEFERRED`, `PRAGMA data_version` first (it starts the snapshot), the
/// phases within the budget, `COMMIT`.
fn rows_step(
    conn: &Connection,
    request: &LedgerRequest,
    build: &mut Build,
    spend: &mut Spend,
) -> Result<(), OpencodeLedgerError> {
    conn.execute_batch("BEGIN DEFERRED")
        .map_err(|e| step_error(&e))?;
    let version: i64 = conn
        .query_row("PRAGMA data_version", [], |row| row.get(0))
        .map_err(|e| step_error(&e))?;
    if build.data_version.is_some_and(|held| held != version) {
        // Another connection committed to this file since the previous step: a same-file
        // restart in the fresh snapshot, never a mixture with the rows already folded.
        build.restart()?;
    }
    build.data_version = Some(version);
    consume(conn, request, build, spend)?;
    conn.execute_batch("COMMIT").map_err(|e| step_error(&e))?;
    Ok(())
}

fn text_col<'a>(row: &'a Row<'_>, index: usize) -> Result<&'a str, OpencodeLedgerError> {
    match row.get_ref(index) {
        Ok(ValueRef::Text(bytes)) => {
            std::str::from_utf8(bytes).map_err(|_| OpencodeLedgerError::Schema)
        }
        Ok(_) => Err(OpencodeLedgerError::Schema),
        Err(e) => Err(step_error(&e)),
    }
}

fn int_col(row: &Row<'_>, index: usize) -> Result<i64, OpencodeLedgerError> {
    match row.get_ref(index) {
        Ok(ValueRef::Integer(n)) => Ok(n),
        Ok(_) => Err(OpencodeLedgerError::Schema),
        Err(e) => Err(step_error(&e)),
    }
}

fn data_col<'a>(row: &'a Row<'_>, index: usize) -> Result<Option<&'a [u8]>, OpencodeLedgerError> {
    row.get_ref(index)
        .map(data_bytes)
        .map_err(|e| step_error(&e))
}

fn ref_col<'a>(row: &'a Row<'_>, index: usize) -> Result<ValueRef<'a>, OpencodeLedgerError> {
    row.get_ref(index).map_err(|e| step_error(&e))
}

/// Runs the row phases from `build.phase` until the budget is spent or they end: one match over the
/// build's phases, each resuming from its stored cursor.
#[expect(
    clippy::too_many_lines,
    reason = "one match over the build's phases, each resuming from its stored cursor"
)]
fn consume(
    conn: &Connection,
    request: &LedgerRequest,
    build: &mut Build,
    spend: &mut Spend,
) -> Result<(), OpencodeLedgerError> {
    let session = request.session.as_str();
    loop {
        match build.phase.clone() {
            Phase::Session => {
                session_phase(conn, session, &mut build.fold)?;
                build.timing.members = vec![MemberFold::new(session)];
                build.phase = Phase::Messages {
                    after: (i64::MIN, String::new()),
                };
            }
            Phase::Messages { after } => {
                let mut stmt = conn
                    .prepare(LEDGER_MESSAGES_PAGE_QUERY)
                    .map_err(|e| prepare_error(&e))?;
                let mut rows = stmt
                    .query(params![session, after.0, after.1])
                    .map_err(|e| step_error(&e))?;
                let mut last = after;
                let mut finished = true;
                while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                    let id = text_col(row, 0)?;
                    let created = int_col(row, 1)?;
                    let data = data_col(row, 2)?;
                    spend.take(data.map_or(0, |d| d.len() as u64));
                    build.fold.message(id, data);
                    if let Some(root) = build.timing.members.first_mut() {
                        root.message(id, data);
                    }
                    last = (created, id.to_owned());
                    if spend.exhausted() {
                        finished = false;
                        break;
                    }
                }
                if finished {
                    build.phase = if build.fold.assistants() > 0 {
                        Phase::Events { after: -1 }
                    } else {
                        Phase::Parts { after: 0 }
                    };
                } else {
                    build.phase = Phase::Messages { after: last };
                }
            }
            Phase::Events { after } => {
                let mut stmt = conn
                    .prepare(LEDGER_EVENTS_PAGE_QUERY)
                    .map_err(|e| prepare_error(&e))?;
                let mut rows = stmt
                    .query(params![session, LEDGER_MESSAGE_EVENT_TYPE, after])
                    .map_err(|e| step_error(&e))?;
                let mut last = after;
                let mut finished = true;
                while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                    last = int_col(row, 0)?;
                    let data = data_col(row, 1)?;
                    spend.take(data.map_or(0, |d| d.len() as u64));
                    build.fold.event(data);
                    if spend.exhausted() {
                        finished = false;
                        break;
                    }
                }
                build.phase = if finished {
                    Phase::Parts { after: 0 }
                } else {
                    Phase::Events { after: last }
                };
            }
            Phase::Parts { after } => {
                let mut stmt = conn
                    .prepare(LEDGER_PARTS_PAGE_QUERY)
                    .map_err(|e| prepare_error(&e))?;
                let mut rows = stmt
                    .query(params![session, after])
                    .map_err(|e| step_error(&e))?;
                let mut last = after;
                let mut finished = true;
                while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                    last = int_col(row, 0)?;
                    let part = text_col(row, 1)?;
                    let message = text_col(row, 2)?;
                    let data = data_col(row, 3)?;
                    spend.take(data.map_or(0, |d| d.len() as u64));
                    build.fold.part(part, message, data);
                    if let Some(root) = build.timing.members.first_mut() {
                        root.part(part, message, data);
                    }
                    if spend.exhausted() {
                        finished = false;
                        break;
                    }
                }
                build.phase = if finished {
                    Phase::Family {
                        frontier: VecDeque::from([session.to_owned()]),
                        members: vec![session.to_owned()],
                        seen: BTreeSet::from([session.to_owned()]),
                        after: 0,
                    }
                } else {
                    Phase::Parts { after: last }
                };
            }
            Phase::Family {
                mut frontier,
                mut members,
                mut seen,
                after,
            } => {
                let Some(head) = frontier.front().cloned() else {
                    build.fold.children(members.len().saturating_sub(1) as u64);
                    build.phase = Phase::Member {
                        members,
                        index: 1,
                        parts: false,
                        after: (i64::MIN, String::new()),
                    };
                    continue;
                };
                let mut stmt = conn
                    .prepare(LEDGER_FAMILY_CHILDREN_QUERY)
                    .map_err(|e| prepare_error(&e))?;
                let mut rows = stmt
                    .query(params![head, after, FAMILY_PAGE])
                    .map_err(|e| step_error(&e))?;
                let (mut last, mut read, mut interrupted) = (after, 0_i64, false);
                while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                    last = int_col(row, 0)?;
                    let child = text_col(row, 1)?;
                    read += 1;
                    spend.take(child.len() as u64);
                    if seen.insert(child.to_owned()) {
                        if members.len() >= MAX_FAMILY_MEMBERS {
                            build.timing.truncated = true;
                        } else {
                            members.push(child.to_owned());
                            frontier.push_back(child.to_owned());
                        }
                    }
                    if spend.exhausted() {
                        interrupted = true;
                        break;
                    }
                }
                let page_done = !interrupted && read < FAMILY_PAGE;
                let after = if page_done {
                    frontier.pop_front();
                    0
                } else {
                    last
                };
                build.phase = Phase::Family {
                    frontier,
                    members,
                    seen,
                    after,
                };
            }
            Phase::Member {
                members,
                index,
                parts,
                after,
            } => {
                let Some(id) = members.get(index).cloned() else {
                    build.phase = Phase::Side;
                    continue;
                };
                if build.timing.members.len() <= index {
                    build.timing.members.push(MemberFold::new(&id));
                }
                let next_member = |members: Vec<String>, index: usize| Phase::Member {
                    members,
                    index: index + 1,
                    parts: false,
                    after: (i64::MIN, String::new()),
                };
                if parts {
                    let mut stmt = conn
                        .prepare(LEDGER_PARTS_PAGE_QUERY)
                        .map_err(|e| prepare_error(&e))?;
                    let mut rows = stmt
                        .query(params![id, after.0])
                        .map_err(|e| step_error(&e))?;
                    let (mut last, mut finished) = (after.0, true);
                    while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                        last = int_col(row, 0)?;
                        let part = text_col(row, 1)?;
                        let message = text_col(row, 2)?;
                        let data = data_col(row, 3)?;
                        spend.take(data.map_or(0, |d| d.len() as u64));
                        if let Some(member) = build.timing.members.get_mut(index) {
                            member.part(part, message, data);
                        }
                        if spend.exhausted() {
                            finished = false;
                            break;
                        }
                    }
                    build.phase = if finished {
                        next_member(members, index)
                    } else {
                        Phase::Member {
                            members,
                            index,
                            parts: true,
                            after: (last, String::new()),
                        }
                    };
                } else {
                    let mut stmt = conn
                        .prepare(LEDGER_MESSAGES_PAGE_QUERY)
                        .map_err(|e| prepare_error(&e))?;
                    let mut rows = stmt
                        .query(params![id, after.0, after.1])
                        .map_err(|e| step_error(&e))?;
                    let (mut last, mut finished) = (after, true);
                    while let Some(row) = rows.next().map_err(|e| step_error(&e))? {
                        let message = text_col(row, 0)?;
                        let created = int_col(row, 1)?;
                        let data = data_col(row, 2)?;
                        spend.take(data.map_or(0, |d| d.len() as u64));
                        if let Some(member) = build.timing.members.get_mut(index) {
                            member.message(message, data);
                        }
                        last = (created, message.to_owned());
                        if spend.exhausted() {
                            finished = false;
                            break;
                        }
                    }
                    build.phase = if finished {
                        Phase::Member {
                            members,
                            index,
                            parts: true,
                            after: (0, String::new()),
                        }
                    } else {
                        Phase::Member {
                            members,
                            index,
                            parts: false,
                            after: last,
                        }
                    };
                }
            }
            Phase::Side | Phase::Done => return Ok(()),
        }
        if spend.exhausted() {
            return Ok(());
        }
    }
}

fn session_phase(
    conn: &Connection,
    session: &str,
    fold: &mut Fold,
) -> Result<(), OpencodeLedgerError> {
    {
        let mut stmt = conn
            .prepare(LEDGER_SESSION_QUERY)
            .map_err(|e| prepare_error(&e))?;
        let mut rows = stmt.query([session]).map_err(|e| step_error(&e))?;
        let Some(row) = rows.next().map_err(|e| step_error(&e))? else {
            return Err(OpencodeLedgerError::SessionAbsent);
        };
        fold.session_row(
            ref_col(row, 0)?,
            [
                ref_col(row, 1)?,
                ref_col(row, 2)?,
                ref_col(row, 3)?,
                ref_col(row, 4)?,
                ref_col(row, 5)?,
            ],
            ref_col(row, 6)?,
            ref_col(row, 7)?,
        );
    }
    Ok(())
}

/// The directory to watch for a source: its parent when that exists, else the nearest existing
/// ancestor.
fn nearest_directory(path: &Path) -> Option<PathBuf> {
    path.parent()?
        .ancestors()
        .find(|dir| dir.is_dir())
        .map(Path::to_path_buf)
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

impl LedgerReader for OpencodeLedgerReader {
    fn harness(&self) -> HarnessKind {
        HarnessKind::Opencode
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        self.read_session(request).map_err(|error| error.at())
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        let database = self.database();
        let mut sources = vec![
            with_suffix(&database, "-wal"),
            with_suffix(&database, "-journal"),
        ];
        sources.insert(0, database);
        for layer in window::layers(&self.roots, &request.folder) {
            if let LayerSource::File(path) = layer.source {
                sources.push(path);
            }
        }
        sources.push(window::catalog_path(&self.roots));
        let dirs: BTreeSet<PathBuf> = sources
            .iter()
            .filter_map(|s| nearest_directory(s))
            .collect();
        LedgerWatchPlan {
            dirs: dirs.into_iter().collect(),
            sources,
            containers: Vec::new(),
        }
    }

    fn forget(&mut self, session: &SessionId) {
        self.memos.remove(session);
        self.builds.retain(|(held, _)| held != session);
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use rusqlite::ffi;

    use super::*;

    fn identity(ino: u64) -> DbIdentity {
        DbIdentity {
            dev: 1,
            ino,
            birth: None,
        }
    }

    #[test]
    fn every_error_maps_to_the_ports_error_by_variant() {
        use OpencodeLedgerError as E;
        let retriable = LedgerReadError::Unreadable {
            retry: Retry::Retriable,
        };
        let terminal = LedgerReadError::Unreadable {
            retry: Retry::Terminal,
        };
        for (error, want) in [
            (E::DatabaseAbsent, LedgerReadError::Absent),
            (E::SessionAbsent, LedgerReadError::Absent),
            (E::Busy, retriable.clone()),
            (E::Changing, retriable.clone()),
            (E::Io, retriable),
            (E::Corrupt, terminal.clone()),
            (E::NotAFile, terminal),
            (E::Schema, LedgerReadError::Unsupported { line: 0 }),
        ] {
            assert_eq!(error.at(), want, "{error}");
        }
    }

    fn failure(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    #[test]
    fn a_sqlite_failure_is_classified_by_its_code_never_its_words() {
        use OpencodeLedgerError as E;
        for (code, step, prepare) in [
            (ffi::SQLITE_BUSY, E::Busy, E::Busy),
            (ffi::SQLITE_LOCKED, E::Busy, E::Busy),
            (ffi::SQLITE_CORRUPT, E::Corrupt, E::Corrupt),
            (ffi::SQLITE_NOTADB, E::Corrupt, E::Corrupt),
            (ffi::SQLITE_CANTOPEN, E::Io, E::Io),
            (ffi::SQLITE_IOERR, E::Io, E::Io),
            (ffi::SQLITE_PERM, E::Io, E::Io),
            (ffi::SQLITE_READONLY, E::Io, E::Io),
            // The generic code: a missing table or column when preparing, anything else stepping.
            (ffi::SQLITE_ERROR, E::Io, E::Schema),
        ] {
            assert_eq!(classify(&failure(code), false), step, "step {code}");
            assert_eq!(classify(&failure(code), true), prepare, "prepare {code}");
        }
        assert_eq!(
            classify(&rusqlite::Error::InvalidQuery, false),
            E::Schema,
            "a value the schema does not promise"
        );
    }

    #[test]
    fn a_build_survives_three_restarts_and_the_fourth_fails_retriably() {
        let mut build = Build::fresh(identity(1), 0).unwrap();
        for _ in 0..MAX_RESTARTS {
            build.restart().unwrap();
        }
        assert_eq!(build.restart(), Err(OpencodeLedgerError::Changing));
        assert_eq!(
            Build::fresh(identity(1), MAX_RESTARTS + 1).err(),
            Some(OpencodeLedgerError::Changing)
        );
        let mut replaced = Build::fresh(identity(1), 0).unwrap();
        replaced.replace(identity(2)).unwrap();
        assert_eq!(replaced.identity, identity(2));
        assert_eq!(
            replaced.restarts, 1,
            "a replacement counts like any restart"
        );
        assert!(replaced.conn.is_none() && replaced.data_version.is_none());
    }

    #[test]
    fn at_most_two_unfinished_builds_are_held_the_least_recently_stepped_goes_first() {
        let mut reader = OpencodeLedgerReader::new(OpencodeLedgerRoots {
            data_dir: "/d".into(),
            config_dir: "/c".into(),
            cache_dir: "/k".into(),
            home_dir: "/h".into(),
            managed_dir: "/m".into(),
            env: OpencodeConfigEnv::default(),
        });
        let session = |n: &str| SessionId::new(n.to_owned());
        for n in ["a", "b", "c"] {
            reader.keep_build(session(n), Build::fresh(identity(1), 0).unwrap());
        }
        let held: Vec<&str> = reader.builds.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(held, ["b", "c"]);
        assert!(reader.take_build(&session("a")).is_none());
        let taken = reader.take_build(&session("b")).unwrap();
        reader.keep_build(session("d"), taken);
        reader.forget(&session("c"));
        let held: Vec<&str> = reader.builds.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(held, ["d"], "forget drops a Session's build");
    }

    #[test]
    fn the_open_seam_never_waits_on_a_lock_and_a_held_lock_is_retriable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("opencode.db");
        let writer = Connection::open(&path).unwrap();
        writer
            .execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
            .unwrap();
        let conn = open(&path).unwrap();
        let timeout: i64 = conn
            .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
            .unwrap();
        assert_eq!(timeout, 0, "a locked database is never waited on");
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let error = conn
            .query_row("SELECT x FROM t", [], |row| row.get::<_, i64>(0))
            .unwrap_err();
        let mapped = classify(&error, false);
        assert_eq!(mapped, OpencodeLedgerError::Busy);
        assert_eq!(
            mapped.at(),
            LedgerReadError::Unreadable {
                retry: Retry::Retriable
            }
        );
    }

    #[test]
    fn the_watch_plan_names_the_database_its_journals_and_the_catalog_last() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for sub in ["data", "config", "cache", "work"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        let reader = OpencodeLedgerReader::new(OpencodeLedgerRoots {
            data_dir: root.join("data"),
            config_dir: root.join("config"),
            cache_dir: root.join("cache"),
            home_dir: root.join("home"),
            managed_dir: root.join("managed"),
            env: OpencodeConfigEnv::default(),
        });
        let plan = reader.watch_plan(&LedgerRequest {
            session: SessionId::new("s".to_owned()),
            folder: root.join("work"),
            budget: agentlemancer_core::ports::ReadBudget::new(0),
        });
        assert_eq!(
            &plan.sources[..3],
            [
                root.join("data/opencode.db"),
                root.join("data/opencode.db-wal"),
                root.join("data/opencode.db-journal"),
            ]
        );
        assert_eq!(plan.sources.last(), Some(&root.join("cache/models.json")));
        assert!(plan.sources.contains(&root.join("config/opencode.jsonc")));
        // Every directory exists and none repeats: a source that is not there yet is watched
        // through its nearest existing ancestor.
        assert!(plan.dirs.iter().all(|dir| dir.is_dir()));
        assert!(plan.dirs.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(plan.dirs.contains(&root.join("data")));
        assert!(
            plan.sources
                .contains(&root.join("home/.opencode/opencode.json")),
            "an absent home directory is still a source"
        );
    }
}

#[cfg(test)]
mod family_tests {
    //! Rule Of (ADR-0050): the family read, over a copy of D3's database and a real SQLite
    //! writer between steps.

    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use agentlemancer_core::domain::SessionId;
    use agentlemancer_core::ledger::timing::compose;
    use agentlemancer_core::ledger::timing::{HistoryGaps, TimingHistory};
    use agentlemancer_core::ledger::{Fact, LedgerReading};
    use agentlemancer_core::ports::{LedgerReader as _, LedgerRequest, LedgerStep, ReadBudget};

    use super::{MAX_FAMILY_MEMBERS, OpencodeConfigEnv, OpencodeLedgerReader, OpencodeLedgerRoots};

    const ROOT: &str = "ses_e44b67af1ffeEFt7vK11pfocuU";

    struct Estate {
        dir: tempfile::TempDir,
    }

    fn estate() -> Estate {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("data")).unwrap();
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/opencode-d3/opencode.db"),
            dir.path().join("data/opencode.db"),
        )
        .unwrap();
        Estate { dir }
    }

    impl Estate {
        fn reader(&self) -> OpencodeLedgerReader {
            let at = |name: &str| self.dir.path().join(name);
            OpencodeLedgerReader::new(OpencodeLedgerRoots {
                data_dir: at("data"),
                config_dir: at("config"),
                cache_dir: at("cache"),
                home_dir: at("home"),
                managed_dir: at("managed"),
                env: OpencodeConfigEnv::default(),
            })
        }

        fn db(&self) -> rusqlite::Connection {
            rusqlite::Connection::open(self.dir.path().join("data/opencode.db")).unwrap()
        }
    }

    fn step(reader: &mut OpencodeLedgerReader, budget: u64) -> LedgerStep {
        reader
            .read(&LedgerRequest {
                session: SessionId::new(ROOT.to_owned()),
                folder: "/work/arc21-capture/scratch".into(),
                budget: ReadBudget::new(budget),
            })
            .unwrap()
    }

    fn settle(reader: &mut OpencodeLedgerReader, budget: u64) -> LedgerReading {
        for _ in 0..100_000 {
            if let LedgerStep::Complete { reading, .. } = step(reader, budget) {
                return *reading;
            }
        }
        panic!("never completed");
    }

    /// The tool wall and busy the family's evidence composes to.
    fn tool(
        reading: &LedgerReading,
    ) -> (
        Fact<agentlemancer_core::ledger::Span>,
        Fact<agentlemancer_core::ledger::Span>,
    ) {
        let facts = compose(
            &reading.timing,
            &TimingHistory {
                events: &[],
                gaps: HistoryGaps::default(),
            },
            agentlemancer_core::domain::HarnessKind::Opencode,
        );
        (facts.tool.wall.fact, facts.tool.busy.fact)
    }

    #[test]
    fn the_family_is_read_whole_at_any_budget_and_its_descendants_add_their_tools() {
        let e = estate();
        let whole = settle(&mut e.reader(), u64::MAX);
        let (wall, busy) = tool(&whole);
        // D3 O4: the tools of the root and its seven descendants, `question` and `task` out.
        assert_eq!(wall.value().map(|s| s.text()), Some("165858".to_owned()));
        assert_eq!(busy.value().map(|s| s.text()), Some("176478".to_owned()));
        for budget in [1, 300, 5_000] {
            let split = settle(&mut e.reader(), budget);
            assert_eq!(
                tool(&split),
                (wall.clone(), busy.clone()),
                "budget {budget}"
            );
        }
    }

    #[test]
    fn a_child_inserted_between_steps_restarts_the_whole_build() {
        let e = estate();
        let mut reader = e.reader();
        // A small budget leaves the build under way after the first step.
        let LedgerStep::InProgress { .. } = step(&mut reader, 200) else {
            panic!("the first step must not finish the family");
        };
        e.db()
            .execute(
                "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, \
                 time_created, time_updated) SELECT 'ses_added', project_id, ?1, 's', 'd', 't', 'v', 1, 1 \
                 FROM session WHERE id = ?1",
                [ROOT],
            )
            .unwrap();
        e.db()
            .execute(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) \
                 VALUES ('msg_a', 'ses_added', 1, 1, '{\"role\":\"assistant\",\"time\":{\"created\":1,\"completed\":2}}')",
                [],
            )
            .unwrap();
        e.db()
            .execute(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
                 VALUES ('prt_a', 'msg_a', 'ses_added', 1, 1, \
                 '{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"status\":\"completed\",\"time\":{\"start\":10,\"end\":17}}}')",
                [],
            )
            .unwrap();
        let after = settle(&mut reader, 200);
        let fresh = settle(&mut e.reader(), u64::MAX);
        let (_, busy) = tool(&after);
        assert_eq!(
            busy.value().map(|s| s.text()),
            Some("176485".to_owned()),
            "exactly the new part"
        );
        assert_eq!(
            tool(&after),
            tool(&fresh),
            "a build is never a mixture of two snapshots"
        );
    }

    #[test]
    fn a_cycle_lists_each_member_once_and_the_cap_marks_the_family_truncated() {
        let e = estate();
        // The root named as its own child's child: a two-cycle through a descendant.
        e.db()
            .execute(
                "UPDATE session SET parent_id = 'ses_e44b37760ffeSyHWWHkfRq8gx5' WHERE id = ?1",
                [ROOT],
            )
            .unwrap();
        let cyclic = settle(&mut e.reader(), u64::MAX);
        assert_eq!(
            tool(&cyclic).1.value().map(|s| s.text()),
            Some("176478".to_owned()),
            "no member is counted twice"
        );
        let e = estate();
        for n in 0..=MAX_FAMILY_MEMBERS + 3 {
            e.db()
                .execute(
                    "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, \
                     time_created, time_updated) SELECT ?2, project_id, ?1, 's', 'd', 't', 'v', 1, 1 \
                     FROM session WHERE id = ?1",
                    rusqlite::params![ROOT, format!("ses_fill_{n:04}")],
                )
                .unwrap();
        }
        let capped = settle(&mut e.reader(), u64::MAX);
        let (wall, _) = tool(&capped);
        assert!(
            matches!(wall, Fact::Partial(_)),
            "a truncated family is a lower bound: {wall:?}"
        );
    }

    /// Steps (budget `budget`) until the build is in the phase `want` names, `Err` if it finishes
    /// first.
    fn step_into(
        reader: &mut OpencodeLedgerReader,
        budget: u64,
        want: impl Fn(&super::Phase) -> bool,
    ) {
        for _ in 0..100_000 {
            let LedgerStep::InProgress { .. } = step(reader, budget) else {
                panic!("the build finished before it reached the phase");
            };
            if reader.builds.last().is_some_and(|(_, b)| want(&b.phase)) {
                return;
            }
        }
        panic!("never reached the phase");
    }

    /// A child of the root with one bash tool part of `7` ms, through a second connection.
    fn add_child(e: &Estate, id: &str) {
        e.db()
            .execute(
                "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, \
                 time_created, time_updated) SELECT ?2, project_id, ?1, 's', 'd', 't', 'v', 1, 1 \
                 FROM session WHERE id = ?1",
                rusqlite::params![ROOT, id],
            )
            .unwrap();
        e.db()
            .execute(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) \
                 VALUES (?1, ?2, 1, 1, '{\"role\":\"assistant\",\"time\":{\"created\":1,\"completed\":2}}')",
                rusqlite::params![format!("msg_{id}"), id],
            )
            .unwrap();
        e.db()
            .execute(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
                 VALUES (?1, ?2, ?3, 1, 1, \
                 '{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"status\":\"completed\",\"time\":{\"start\":10,\"end\":17}}}')",
                rusqlite::params![format!("prt_{id}"), format!("msg_{id}"), id],
            )
            .unwrap();
    }

    fn remove_child(e: &Estate, id: &str) {
        for sql in [
            "DELETE FROM part WHERE session_id = ?1",
            "DELETE FROM message WHERE session_id = ?1",
            "DELETE FROM session WHERE id = ?1",
        ] {
            e.db().execute(sql, [id]).unwrap();
        }
    }

    fn in_family_after_the_root_was_listed(phase: &super::Phase) -> bool {
        matches!(phase, super::Phase::Family { members, .. } if !members.is_empty())
    }

    fn in_member(phase: &super::Phase) -> bool {
        matches!(phase, super::Phase::Member { .. })
    }

    #[test]
    fn a_commit_inside_discovery_or_a_member_page_never_mixes_two_snapshots() {
        let baseline = {
            let e = estate();
            tool(&settle(&mut e.reader(), u64::MAX))
        };
        for (what, into) in [
            (
                "inside family discovery",
                in_family_after_the_root_was_listed as fn(&super::Phase) -> bool,
            ),
            (
                "inside the member pages",
                in_member as fn(&super::Phase) -> bool,
            ),
        ] {
            let e = estate();
            let mut reader = e.reader();
            step_into(&mut reader, 1, into);
            add_child(&e, "ses_added");
            let after = settle(&mut reader, 1);
            let fresh = settle(&mut e.reader(), u64::MAX);
            assert_eq!(
                tool(&after),
                tool(&fresh),
                "{what}: a build is the final store's reading, never a mixture"
            );
            assert_eq!(
                tool(&after).1.value().map(|s| s.text()),
                Some("176485".to_owned()),
                "{what}: exactly the new part is added to {:?}",
                baseline.1
            );
        }
    }

    #[test]
    fn a_deletion_or_a_revert_inside_the_phases_reads_the_final_store() {
        for (what, into) in [
            (
                "family discovery",
                in_family_after_the_root_was_listed as fn(&super::Phase) -> bool,
            ),
            ("member pages", in_member as fn(&super::Phase) -> bool),
        ] {
            // Deleted: a descendant's rows go between two steps.
            let e = estate();
            let mut reader = e.reader();
            step_into(&mut reader, 1, into);
            remove_child(&e, "ses_e44b37760ffeSyHWWHkfRq8gx5");
            let after = settle(&mut reader, 1);
            let fresh = settle(&mut e.reader(), u64::MAX);
            assert_eq!(tool(&after), tool(&fresh), "{what}: after a deletion");

            // Reverted: added then removed again between two steps; the final store is the
            // original, whatever the data_version did.
            let e = estate();
            let original = tool(&settle(&mut e.reader(), u64::MAX));
            let mut reader = e.reader();
            step_into(&mut reader, 1, into);
            add_child(&e, "ses_flicker");
            remove_child(&e, "ses_flicker");
            assert_eq!(
                tool(&settle(&mut reader, 1)),
                original,
                "{what}: a revert reads the original"
            );
        }
    }

    #[test]
    fn a_lock_held_between_steps_is_answered_and_the_build_still_ends_at_the_final_store() {
        for into in [
            in_family_after_the_root_was_listed as fn(&super::Phase) -> bool,
            in_member as fn(&super::Phase) -> bool,
        ] {
            let e = estate();
            let mut reader = e.reader();
            step_into(&mut reader, 1, into);
            let holder = e.db();
            holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
            let answer = reader.read(&LedgerRequest {
                session: SessionId::new(ROOT.to_owned()),
                folder: "/work/arc21-capture/scratch".into(),
                budget: ReadBudget::new(1),
            });
            assert!(
                answer.is_err() || matches!(answer, Ok(LedgerStep::InProgress { .. })),
                "a held lock never hangs the step and never completes a reading: {answer:?}"
            );
            holder.execute_batch("ROLLBACK").unwrap();
            drop(holder);
            let after = settle(&mut reader, 1);
            let fresh = settle(&mut e.reader(), u64::MAX);
            assert_eq!(tool(&after), tool(&fresh));
        }
    }
}
