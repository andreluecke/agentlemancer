//! Arc 20 slice 2, acceptance A1–A3 (L2.1–L2.3): the opencode ledger reader
//! (`agentlemancer_agents::opencode::OpencodeLedgerReader`, ADR-0049)
//! over opencode 1.18.29's own SQLite database, config and models.dev catalog cache.
//!
//! - **A1** — values and deduplication: M3's anchors, the session row's totals never added to their
//!   `message`/`step-finish` copies, the 4 ms tool and the 2565 ms assistant message each in its own
//!   scope, a missing field unknown and never zero, the Catalog kept.
//! - **A2** — a mutable read-only store, through a real SQLite writer this test owns: insert,
//!   update and delete at equal timestamps, a revert, WAL and rollback, a held lock, an unknown
//!   schema, a replacement; nothing written; the actual query plans recorded; a large history of
//!   other Sessions never read.
//! - **A3** — windows: the config's `limit.context` over the catalog by full provider/model, a
//!   collision, `local/LOCAL`, a JSONC config, every miss with its reason, a selected model change.
//!
//! Fixtures: `tests/fixtures/opencode-ledger/` — `opencode-fixture.db`, `models.json` and
//! `opencode.jsonc` are byte copies of the operator's own opencode files, redacted (the originals,
//! with their provenance, substitutions and ABSENT list, are kept in the maintainers' private
//! process records: no compaction, revert or child session was on the machine). `m3-excerpt.json`
//! is a byte copy of a lossy forge excerpt of opencode 1.18.29's rows and
//! `anthropic-catalog-excerpt.json` of a models.dev catalog excerpt. Every row or file
//! this test writes itself is **constructed** and says so. The database is copied into each test's
//! own temp dir before anything reads or writes it; no test reads the originals, the operator's
//! HOME or any harness root.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "a test's failed `unwrap` or `expect` is its failure; each test walks one fixture whole; the database's `i64` columns hold small non-negative counts"
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use agentlemancer_agents::opencode::{
    LEDGER_QUERIES, MIN_SIDE_CHUNK_BYTES, Opencode, OpencodeConfigEnv, OpencodeLedgerReader,
    OpencodeLedgerRoots,
};
use agentlemancer_core::domain::{HarnessKind, SessionId, Timestamp};
use agentlemancer_core::ledger::OwnershipMiss;
use agentlemancer_core::ledger::timing::{HistoryGaps, TimingHistory, compose};
use agentlemancer_core::ledger::{
    Fact, FactSource, LedgerFacts, LedgerReading, ModelName, Reason, Sourced, Span, TimeComponent,
    Tokens, Usd, WindowMiss,
};
use agentlemancer_core::ports::{
    HarnessAdapter, HarnessReach, LEDGER_CHUNK_BYTES, LedgerReadError, LedgerReader, LedgerRequest,
    LedgerStep, ReadBudget, ReadCost, Retry,
};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use tempfile::TempDir;

/// The LOCAL zero-cost Session (`local/LOCAL`, 5 assistant messages, 4 tools).
const LOCAL: &str = "ses_3eebe4cceffey60cmz0an1soF2";
/// The costed openrouter Session (`openrouter` / `deepseek/deepseek-v4.1-flash`).
const DEEPSEEK: &str = "ses_47b86573bffe6fE5kUzwImnKcT";
/// The small costed openrouter Session (`openrouter` / `z-ai/glm-5.3`).
const GLM: &str = "ses_489064814ffelIEswY5hbrdCbz";
/// A catalog model with a recorded cost of 0 (`openai` / `gpt-6-sol`).
const SOL: &str = "ses_48906619fffeSmKnpXgnGMBTXW";
/// A provider named only by the operator (`custom-58d426` / `LOCAL`).
const CUSTOM: &str = "ses_4892556c3ffeI42aWbx0kdNPGO";
/// An assistant message ending in `APIError`, no tokens (`openai` / `gpt-5.4-mini`).
const APIERR: &str = "ses_3dd2c6fe4ffeyi1vHpsI2wlD1E";
/// The constructed M3 Session.
const M3: &str = "ses_m3constructedfromexcerpt0";

/// LOCAL's user message and its five assistant messages, in order.
const LOCAL_USER: &str = "msg_c1141b34d001yEHcZfYGeHKXS2";
const LOCAL_A3: &str = "msg_c1141d05d001HPoRWUQfkCk5Zu";
const LOCAL_A5: &str = "msg_c1141ed63001SMBmCgHV0q3dyc";
/// LOCAL's first tool part (73 ms) and its last `step-finish` (input 7486, cache 0/0).
const LOCAL_TOOL_1: &str = "prt_c1141bce0001qp9eVieTKQkQxa";
const LOCAL_LAST_STEP: &str = "prt_c1141f2e6001qldf6uN8mUpheS";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode-ledger")
}

// ---- the sandbox --------------------------------------------------------------------------------

/// One test's own opencode roots: `data/opencode.db` (a copy of the cut), `config/opencode.jsonc`
/// (the cut's config, its comment kept), `cache/models.json` (the cut's catalog), `home/`,
/// `managed/`, and `work/`, the folder every request names. The sandbox's root holds a `.git`
/// directory, so the project's config files are looked for no higher than the sandbox: no file of
/// the host reaches a test.
struct Sandbox {
    _dir: TempDir,
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let sandbox = Self::bare();
        fs::copy(fixtures().join("opencode-fixture.db"), sandbox.db()).unwrap();
        fs::copy(
            fixtures().join("opencode.jsonc"),
            sandbox.config_dir().join("opencode.jsonc"),
        )
        .unwrap();
        fs::copy(fixtures().join("models.json"), sandbox.catalog()).unwrap();
        sandbox
    }

    /// The directories only: no database, config or catalog.
    fn bare() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        for sub in ["data", "config", "cache", "work", "home", "managed", ".git"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        Self { _dir: dir, root }
    }

    fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }
    fn config_dir(&self) -> PathBuf {
        self.root.join("config")
    }
    fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    fn work(&self) -> PathBuf {
        self.root.join("work")
    }
    fn db(&self) -> PathBuf {
        self.data_dir().join("opencode.db")
    }
    fn catalog(&self) -> PathBuf {
        self.cache_dir().join("models.json")
    }

    fn roots(&self) -> OpencodeLedgerRoots {
        self.roots_with(OpencodeConfigEnv::default())
    }

    fn roots_with(&self, env: OpencodeConfigEnv) -> OpencodeLedgerRoots {
        OpencodeLedgerRoots {
            data_dir: self.data_dir(),
            config_dir: self.config_dir(),
            cache_dir: self.cache_dir(),
            home_dir: self.root.join("home"),
            managed_dir: self.root.join("managed"),
            env,
        }
    }

    fn reader(&self) -> OpencodeLedgerReader {
        OpencodeLedgerReader::new(self.roots())
    }

    fn reader_with(&self, env: OpencodeConfigEnv) -> OpencodeLedgerReader {
        OpencodeLedgerReader::new(self.roots_with(env))
    }

    /// The test's own read-write connection: the fixture writer.
    fn writer(&self) -> Connection {
        Connection::open(self.db()).unwrap()
    }

    /// The Catalog through the real adapter, over the same database.
    fn catalog_lists(&self, session: &str) -> bool {
        let observation = Opencode::new(
            self.data_dir(),
            self.config_dir().join("plugins"),
            self.config_dir(),
            self.root.join("agentlemancer/integrations/opencode-tui"),
            self.root.join("bin/agentlemancer"),
            self.root.join("agentlemancer/events"),
        )
        .observe(Timestamp::new(1_800_000_000_000));
        matches!(observation.reach, HarnessReach::Read)
            && observation
                .sessions
                .iter()
                .any(|listing| listing.id.session.as_str() == session)
    }
}

fn request(session: &str, folder: &Path) -> LedgerRequest {
    LedgerRequest {
        session: SessionId::new(session.to_owned()),
        folder: folder.to_path_buf(),
        budget: ReadBudget::new(LEDGER_CHUNK_BYTES),
    }
}

/// Reads `session` to a settled answer (one step; a few are tolerated).
fn read_in(
    reader: &mut OpencodeLedgerReader,
    session: &str,
    folder: &Path,
) -> Result<(LedgerReading, ReadCost), LedgerReadError> {
    let request = request(session, folder);
    for _ in 0..8 {
        match reader.read(&request)? {
            LedgerStep::Complete { reading, cost } => return Ok((composed(*reading), cost)),
            LedgerStep::InProgress { .. } => {}
        }
    }
    panic!("the opencode reader never completed a read of {session}");
}

fn read(sandbox: &Sandbox, session: &str) -> Result<LedgerReading, LedgerReadError> {
    read_in(&mut sandbox.reader(), session, &sandbox.work()).map(|(reading, _)| reading)
}

fn facts(sandbox: &Sandbox, session: &str) -> LedgerFacts {
    match read(sandbox, session) {
        Ok(reading) => reading.facts,
        Err(error) => panic!("{session} must read, got {error:?}"),
    }
}

fn request_with(session: &str, folder: &Path, budget: u64) -> LedgerRequest {
    LedgerRequest {
        session: SessionId::new(session.to_owned()),
        folder: folder.to_path_buf(),
        budget: ReadBudget::new(budget),
    }
}

/// Bytes this thread's `read`/`pread` calls have returned so far — Linux task I/O accounting
/// (`/proc/thread-self/io`). SQLite runs on the calling thread, so a delta around `reader.read` is
/// the production path's own I/O, measured by the kernel, not reported by the reader (D4).
#[cfg(target_os = "linux")]
fn thread_rchar() -> u64 {
    fs::read_to_string("/proc/thread-self/io")
        .expect("A2's I/O instrument needs /proc/thread-self/io (Linux task I/O accounting)")
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .expect("rchar in /proc/thread-self/io")
        .trim()
        .parse()
        .unwrap()
}

#[cfg(not(target_os = "linux"))]
fn thread_rchar() -> u64 {
    0
}

/// Runs `work` and returns it with the bytes this thread read meanwhile.
#[cfg(target_os = "linux")]
fn measured<T>(work: impl FnOnce() -> T) -> (T, u64) {
    let before = thread_rchar();
    let out = work();
    (out, thread_rchar().saturating_sub(before))
}

/// What one build did, step by step.
struct Build {
    /// Every step's cost and the bytes this thread read during it, the last step included.
    steps: Vec<(ReadCost, u64)>,
    /// How many steps answered `InProgress` (all but the last, when it completed).
    in_progress: usize,
    outcome: Result<LedgerReading, LedgerReadError>,
}

/// Steps one read to its settled answer at `budget`.
fn build_at(reader: &mut OpencodeLedgerReader, session: &str, folder: &Path, budget: u64) -> Build {
    let request = request_with(session, folder, budget);
    let mut steps = Vec::new();
    let mut in_progress = 0;
    for _ in 0..100_000 {
        let before = thread_rchar();
        let answer = reader.read(&request);
        let io = thread_rchar().saturating_sub(before);
        match answer {
            Ok(LedgerStep::Complete { reading, cost }) => {
                steps.push((cost, io));
                return Build {
                    steps,
                    in_progress,
                    outcome: Ok(composed(*reading)),
                };
            }
            Ok(LedgerStep::InProgress { cost, .. }) => {
                steps.push((cost, io));
                in_progress += 1;
            }
            Err(error) => {
                return Build {
                    steps,
                    in_progress,
                    outcome: Err(error),
                };
            }
        }
    }
    panic!("the opencode reader never settled a read of {session} at budget {budget}");
}

fn tokens(n: u64) -> Tokens {
    Tokens::new(n)
}

fn exact_tokens(n: u64, source: FactSource) -> Sourced<Tokens> {
    Sourced::new(Fact::Exact(tokens(n)), source)
}

fn usd(value: f64) -> Usd {
    Usd::from_native(value).unwrap()
}

fn model(provider: &str, id: &str) -> Fact<ModelName> {
    Fact::Exact(ModelName {
        provider: Some(provider.to_owned()),
        model: id.to_owned(),
    })
}

// ---- the four stats: composition and the independent oracle (ADR-0049) -------------------------

/// What the lane does with a reading: the four stats composed from its native evidence, with no
/// event history (waiting is then only what the transcript itself records).
fn composed(mut reading: LedgerReading) -> LedgerReading {
    let timed = compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::Opencode,
    );
    reading.facts.model_time = timed.model;
    reading.facts.tool_time = timed.tool;
    reading.facts.turn_time = timed.turn;
    reading.facts.waiting_time = timed.waiting;
    reading
}

/// One stat component as the oracle states it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Want {
    /// A quality word and whole milliseconds.
    Value(&'static str, i64),
    /// Unknown: nothing usable.
    Unknown,
}

/// The oracle's five figures for one root Session.
struct OcWant {
    turn: Want,
    model_wall: Want,
    model_busy: Want,
    tool_wall: Want,
    tool_busy: Want,
}

/// Union length of `[start, end]` intervals, milliseconds.
fn union_ms(mut intervals: Vec<(i64, i64)>) -> i64 {
    intervals.sort_unstable();
    let mut total = 0;
    let mut reach = i64::MIN;
    for (start, end) in intervals {
        let from = start.max(reach);
        if end > from {
            total += end - from;
        }
        reach = reach.max(end);
    }
    total
}

/// A set as the design's quality table reads it: usable intervals beside lost ones.
fn want_of(usable: &[(i64, i64)], lost: bool, quality: &'static str, busy: bool) -> Want {
    match (usable.is_empty(), lost) {
        (true, true) => Want::Unknown,
        (true, false) => Want::Value("exact", 0),
        (false, lost) => {
            let ms = if busy {
                usable.iter().map(|(s, e)| e - s).sum()
            } else {
                union_ms(usable.to_vec())
            };
            Want::Value(if lost { "partial" } else { quality }, ms)
        }
    }
}

/// Rules Ob, Om and Ot (ADR-0049), written from the rules and the SQLite rows of the root
/// Session alone (the cut has no descendant): nothing of the reader in common. A `user` message is
/// a human start (typed text, a `subtask`, a `!cmd`) or a segment (synthetic continuation); its
/// end is the latest `completed` of the assistants whose `parentID` it is; a human start no
/// assistant answers is no turn. A request is an assistant with a `step-start` part, from its
/// creation to the latest text/reasoning end or tool start. A tool interval is its part's `state.time`.
fn oc_want(db: &Path, root: &str) -> OcWant {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut messages = conn
        .prepare("SELECT id, time_created, data FROM message WHERE session_id = ?1 ORDER BY time_created, id")
        .unwrap();
    let messages: Vec<(String, i64, Value)> = messages
        .query_map([root], |row| {
            let data: String = row.get(2)?;
            Ok((
                row.get(0)?,
                row.get(1)?,
                serde_json::from_str(&data).unwrap(),
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut parts = conn
        .prepare("SELECT message_id, data FROM part WHERE session_id = ?1 ORDER BY id")
        .unwrap();
    let parts: Vec<(String, Value)> = parts
        .query_map([root], |row| {
            let data: String = row.get(1)?;
            Ok((row.get(0)?, serde_json::from_str(&data).unwrap()))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let of = |message: &str| -> Vec<&Value> {
        parts
            .iter()
            .filter(|(owner, _)| owner == message)
            .map(|(_, data)| data)
            .collect()
    };
    let created = |data: &Value| data["time"]["created"].as_i64();

    // Rule Ob.
    let mut turn_lost = false;
    let mut segments: Vec<(i64, i64)> = Vec::new();
    for (id, at, data) in &messages {
        if data["role"] != "user" {
            continue;
        }
        let parts = of(id);
        if parts.iter().any(|p| p["type"] == "compaction") {
            continue;
        }
        let texts: Vec<&Value> = parts
            .iter()
            .copied()
            .filter(|p| p["type"] == "text")
            .collect();
        let all_synthetic = !texts.is_empty() && texts.iter().all(|p| p["synthetic"] == true);
        let first = texts.first().and_then(|p| p["text"].as_str()).unwrap_or("");
        let human = texts.iter().any(|p| p["synthetic"] != true)
            || parts.iter().any(|p| p["type"] == "subtask")
            || (all_synthetic && first.starts_with("The following tool was executed by the user"));
        let segment = all_synthetic && !human;
        if !human && !segment {
            continue;
        }
        let answers: Vec<&Value> = messages
            .iter()
            .filter(|(_, _, a)| a["role"] == "assistant" && a["parentID"] == json!(id))
            .map(|(_, _, a)| a)
            .collect();
        if answers.is_empty() {
            continue;
        }
        let ends: Vec<i64> = answers
            .iter()
            .filter_map(|a| a["time"]["completed"].as_i64())
            .collect();
        if ends.len() < answers.len() {
            turn_lost = true;
        }
        if let Some(end) = ends.into_iter().max() {
            segments.push((*at, end));
        }
    }

    // Rule Om.
    let mut requests: Vec<(i64, i64)> = Vec::new();
    let mut model_lost = false;
    for (id, _, data) in &messages {
        if data["role"] != "assistant" {
            continue;
        }
        let parts = of(id);
        if !parts.iter().any(|p| p["type"] == "step-start") {
            continue;
        }
        let ends = parts.iter().filter_map(|p| match p["type"].as_str() {
            Some("text" | "reasoning") => p["time"]["end"].as_i64(),
            Some("tool") => p["state"]["time"]["start"].as_i64(),
            _ => None,
        });
        match (created(data), ends.max()) {
            (Some(start), Some(end)) => requests.push((start, end)),
            _ => model_lost = true,
        }
    }

    // Rule Ot.
    let mut tools: Vec<(i64, i64)> = Vec::new();
    let mut tool_lost = false;
    for (_, data) in &parts {
        if data["type"] != "tool" || matches!(data["tool"].as_str(), Some("question" | "task")) {
            continue;
        }
        match (
            data["state"]["time"]["start"].as_i64(),
            data["state"]["time"]["end"].as_i64(),
        ) {
            (Some(start), Some(end)) => tools.push((start, end)),
            _ => tool_lost = true,
        }
    }
    OcWant {
        turn: want_of(&segments, turn_lost, "exact", false),
        model_wall: want_of(&requests, model_lost, "estimated", false),
        model_busy: want_of(&requests, model_lost, "estimated", true),
        tool_wall: want_of(&tools, tool_lost, "exact", false),
        tool_busy: want_of(&tools, tool_lost, "exact", true),
    }
}

/// One component as the oracle's [`Want`].
fn got(component: &TimeComponent) -> Want {
    let ms = |span: &Span| {
        let text = span.text();
        text.split('.').next().unwrap().parse::<i64>().unwrap()
    };
    match &component.fact {
        Fact::Exact(span) => Want::Value("exact", ms(span)),
        Fact::Estimated(span) => Want::Value("estimated", ms(span)),
        Fact::Partial(span) => Want::Value("partial", ms(span)),
        Fact::Unknown(_) => Want::Unknown,
        other => panic!("not a timing value: {other:?}"),
    }
}

/// The composed turn, model and tool stats of `facts` equal the oracle's over the same rows.
fn assert_timing_oracle(sandbox: &Sandbox, facts: &LedgerFacts, session: &str) {
    let want = oc_want(&sandbox.db(), session);
    assert_eq!(
        got(&facts.turn_time.wall),
        want.turn,
        "{session}: turn wall"
    );
    assert_eq!(
        got(&facts.model_time.wall),
        want.model_wall,
        "{session}: model wall"
    );
    assert_eq!(
        got(&facts.model_time.busy),
        want.model_busy,
        "{session}: model busy"
    );
    assert_eq!(
        got(&facts.tool_time.wall),
        want.tool_wall,
        "{session}: tool wall"
    );
    assert_eq!(
        got(&facts.tool_time.busy),
        want.tool_busy,
        "{session}: tool busy"
    );
}

// ---- the fixture writer -------------------------------------------------------------------------

fn row_data(conn: &Connection, table: &str, id: &str) -> Value {
    let text: String = conn
        .query_row(
            &format!("SELECT data FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Rewrites one row's `data` in place, `time_updated` untouched (an equal-stamp mutation, M7).
fn edit(conn: &Connection, table: &str, id: &str, change: impl FnOnce(&mut Value)) {
    let mut data = row_data(conn, table, id);
    change(&mut data);
    let changed = conn
        .execute(
            &format!("UPDATE {table} SET data = ?1 WHERE id = ?2"),
            params![data.to_string(), id],
        )
        .unwrap();
    assert_eq!(changed, 1, "{table} {id} exists");
}

/// A constructed message row **and the history opencode would have written for it** (ADR-0049):
/// an assistant message is created by a process in the Session, which leaves two
/// `message.updated.1` events, the first in progress; a user message leaves no event the reader
/// looks at. (`insert_copied_message` is the clone; `insert_message_row` is a row and nothing else.)
fn insert_message(conn: &Connection, id: &str, session: &str, created: i64, data: &Value) {
    insert_message_row(conn, id, session, created, data);
    if data["role"] == "assistant" {
        write_own_history(conn, session, id, data);
    }
}

/// A constructed message row as `Session.fork` writes a copy: the same row under a fresh id and
/// **one** event, the `info` as the origin had it (opencode 1.18.29 `session.ts:709-720`).
fn insert_copied_message(conn: &Connection, id: &str, session: &str, created: i64, data: &Value) {
    insert_message_row(conn, id, session, created, data);
    write_copy_history(conn, session, id, data);
}

/// A constructed message row and nothing else: no history (a Session older than event sourcing).
fn insert_message_row(conn: &Connection, id: &str, session: &str, created: i64, data: &Value) {
    conn.execute(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) \
         VALUES (?1, ?2, ?3, ?3, ?4)",
        params![id, session, created, data.to_string()],
    )
    .unwrap();
}

/// opencode's message-write event type (native: `event.type`).
const MESSAGE_EVENT: &str = "message.updated.1";

/// Appends one event to `aggregate`'s history the way opencode's projector stores it: the
/// `event_sequence` row (created on first use), then an `event` row at the aggregate's next `seq`.
/// Constructed; `data` is stored as given (a test may store text that is not JSON).
fn push_event_raw(conn: &Connection, aggregate: &str, kind: &str, data: &str) {
    let seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(seq) + 1, 0) FROM event WHERE aggregate_id = ?1",
            [aggregate],
            |row| row.get(0),
        )
        .unwrap();
    conn.execute(
        "INSERT INTO event_sequence (aggregate_id, seq) VALUES (?1, ?2) \
         ON CONFLICT(aggregate_id) DO UPDATE SET seq = ?2",
        params![aggregate, seq],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO event (id, aggregate_id, seq, type, data) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            format!("evt_constructed_{aggregate}_{seq:06}"),
            aggregate,
            seq,
            kind,
            data
        ],
    )
    .unwrap();
}

/// [`push_event_raw`] of a JSON value.
fn push_event(conn: &Connection, aggregate: &str, kind: &str, data: &Value) {
    push_event_raw(conn, aggregate, kind, &data.to_string());
}

/// A message's `info` as an event records it: the stored `data` under its id and Session.
fn event_info(id: &str, session: &str, data: &Value) -> Value {
    let mut info = data.clone();
    info["id"] = json!(id);
    info["sessionID"] = json!(session);
    info
}

/// `info` as written at creation: `time.completed` not yet there.
fn in_progress(info: &Value) -> Value {
    let mut info = info.clone();
    if let Some(time) = info.get_mut("time").and_then(Value::as_object_mut) {
        time.remove("completed");
    }
    info
}

/// The `message.updated.1` payload of one message write.
fn message_event(session: &str, info: &Value) -> Value {
    json!({"sessionID": session, "info": info})
}

/// What a message created and held by a process in the Session leaves: its first event in
/// progress, then the finished `info` (two events; a message that never finishes repeats itself).
fn write_own_history(conn: &Connection, session: &str, id: &str, data: &Value) {
    let info = event_info(id, session, data);
    for info in [in_progress(&info), info] {
        push_event(conn, session, MESSAGE_EVENT, &message_event(session, &info));
    }
}

/// What `Session.fork` leaves for a copy: one event, the `info` as the origin had it.
fn write_copy_history(conn: &Connection, session: &str, id: &str, data: &Value) {
    let info = event_info(id, session, data);
    push_event(conn, session, MESSAGE_EVENT, &message_event(session, &info));
}

/// Writes the history opencode would have written for every assistant message of `session` (the
/// cut's four older Sessions predate event sourcing and have none). Constructed.
fn prove_own(conn: &Connection, session: &str) {
    let rows: Vec<(String, String)> = {
        let mut statement = conn
            .prepare("SELECT id, data FROM message WHERE session_id = ?1 ORDER BY time_created, id")
            .unwrap();
        statement
            .query_map([session], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    for (id, data) in rows {
        let data: Value = serde_json::from_str(&data).unwrap();
        if data["role"] == "assistant" {
            write_own_history(conn, session, &id, &data);
        }
    }
}

/// A constructed part row.
fn insert_part(
    conn: &Connection,
    id: &str,
    message: &str,
    session: &str,
    created: i64,
    data: &Value,
) {
    conn.execute(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
         VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
        params![id, message, session, created, data.to_string()],
    )
    .unwrap();
}

/// A constructed session row with its own totals, optionally a child of `parent`.
fn insert_session(conn: &Connection, id: &str, parent: Option<&str>, cost: f64, totals: [i64; 5]) {
    insert_session_at(conn, id, parent, cost, totals, 1_769_816_000_000);
}

/// A constructed session row created at `created` (its date proves nothing about its messages).
fn insert_session_at(
    conn: &Connection,
    id: &str,
    parent: Option<&str>,
    cost: f64,
    totals: [i64; 5],
    created: i64,
) {
    conn.execute(
        "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, cost, \
         tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, tokens_cache_write, \
         time_created, time_updated) VALUES (?1, 'project-constructed', ?2, 'slug-constructed', \
         '/work/constructed', 'constructed', '1.18.29', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
        params![
            id, parent, cost, totals[0], totals[1], totals[2], totals[3], totals[4], created
        ],
    )
    .unwrap();
}

/// A constructed completed tool part of `millis` ms.
fn tool_part(start: i64, millis: i64) -> Value {
    json!({"type": "tool", "tool": "bash", "callID": "call_constructed",
           "state": {"status": "completed", "input": {}, "output": "", "metadata": {},
                     "title": "", "time": {"start": start, "end": start + millis}}})
}

/// The native DDL, verbatim from the cut's `sqlite_master` (tables first, then indexes).
fn native_ddl() -> Vec<String> {
    let source = Connection::open_with_flags(
        fixtures().join("opencode-fixture.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let mut statement = source
        .prepare(
            "SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' \
             ORDER BY type = 'index', rowid",
        )
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A new database at `sandbox.db()` with the native DDL and no rows.
fn native_schema_db(sandbox: &Sandbox) -> Connection {
    let conn = Connection::open(sandbox.db()).unwrap();
    for sql in native_ddl() {
        conn.execute_batch(&sql).unwrap();
    }
    conn
}

/// The constructed M3 Session, built from the lossy forge excerpt (strings redacted): the excerpt's
/// session-row columns, its assistant message, and its tool and `step-finish` parts, both owned by
/// that message. The excerpt has no human prompt.
fn construct_m3(sandbox: &Sandbox) {
    let excerpt: Value =
        serde_json::from_slice(&fs::read(fixtures().join("m3-excerpt.json")).unwrap()).unwrap();
    let conn = native_schema_db(sandbox);
    let row = &excerpt["session_row"];
    let total = |key: &str| row[key].as_i64().unwrap();
    insert_session(
        &conn,
        M3,
        None,
        row["cost"].as_f64().unwrap(),
        [
            total("tokens_input"),
            total("tokens_output"),
            total("tokens_reasoning"),
            total("tokens_cache_read"),
            total("tokens_cache_write"),
        ],
    );
    let message = &excerpt["message"];
    let created = message["time"]["created"].as_i64().unwrap();
    insert_message(&conn, "msg_m3assistant", M3, created, message);
    let tool = &excerpt["tool_part"];
    let start = tool["state"]["time"]["start"].as_i64().unwrap();
    insert_part(&conn, "prt_m3a_tool", "msg_m3assistant", M3, start, tool);
    insert_part(
        &conn,
        "prt_m3b_step",
        "msg_m3assistant",
        M3,
        created + 2565,
        &excerpt["step_finish"],
    );
}

/// The test's own reading of one session row's six totals.
fn session_row(sandbox: &Sandbox, session: &str) -> (f64, [u64; 5]) {
    let conn = Connection::open_with_flags(sandbox.db(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.query_row(
        "SELECT cost, tokens_input, tokens_output, tokens_reasoning, tokens_cache_read, \
         tokens_cache_write FROM session WHERE id = ?1",
        [session],
        |row| {
            Ok((
                row.get(0)?,
                [
                    row.get::<_, i64>(1)? as u64,
                    row.get::<_, i64>(2)? as u64,
                    row.get::<_, i64>(3)? as u64,
                    row.get::<_, i64>(4)? as u64,
                    row.get::<_, i64>(5)? as u64,
                ],
            ))
        },
    )
    .unwrap()
}

fn label(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The longest `data` of the Session's message and part rows, in bytes: the most one step can
/// overshoot its budget by.
fn largest_row(sandbox: &Sandbox, session: &str) -> u64 {
    let conn = Connection::open_with_flags(sandbox.db(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let longest: i64 = conn
        .query_row(
            "SELECT MAX(IFNULL((SELECT MAX(length(CAST(data AS BLOB))) FROM message \
             WHERE session_id = ?1), 0), IFNULL((SELECT MAX(length(CAST(data AS BLOB))) FROM part \
             WHERE session_id = ?1), 0))",
            [session],
            |row| row.get(0),
        )
        .unwrap();
    longest as u64
}

const T0: i64 = 1_769_816_000_000;

/// A constructed completed `step-finish` part.
fn step_finish(input: i64, output: i64, reasoning: i64, read: i64, cost: f64) -> Value {
    json!({"type": "step-finish", "reason": "stop", "cost": cost,
           "tokens": {"input": input, "output": output, "reasoning": reasoning,
                      "cache": {"read": read, "write": 0}}})
}

/// A message id as opencode 1.18.29 mints it (`packages/opencode/src/id/id.ts`,
/// `Identifier.ascending`): `msg_`, the low 48 bits of `minted_ms * 0x1000 + counter` as 12 hex digits
/// (the creation time in ms modulo 2^36, shifted 12 bits), then 14 characters of tail. The
/// concurrent-fork tests give a **copy** an id whose stamp agrees with its `time.created` — what a
/// copy of a message the origin created during the fork looks like: no date or id stamp tells it from
/// an own message, and the reader must not try.
fn native_id(minted_ms: i64, counter: u64) -> String {
    let stamp = (minted_ms as u64 * 0x1000 + counter) & 0xFFFF_FFFF_FFFF;
    format!("msg_{stamp:012x}{counter:014}")
}

/// Who wrote a constructed answer: a process in the Session (two events, the first in progress) or
/// `Session.fork`'s clone (one event).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Own,
    Copy,
}

/// Where and by whom one constructed pair is written: its creation stamp, its writer and, when a
/// test needs them, the ids of its prompt and answer (default `msg_<tag>u` / `msg_<tag>a`, which
/// carry no information).
struct PairAt {
    created: i64,
    origin: Origin,
    ids: Option<(String, String)>,
}

/// One constructed prompt and its answer in `session`, **written by a process in the Session**:
/// messages `msg_<tag>u` / `msg_<tag>a` (`created` and `created + 10`; the answer completes 500 ms
/// later), the prompt's text part `prt_<tag>t`, the answer's tool part `prt_<tag>u` (`tool_ms`) and
/// its `step-finish` `prt_<tag>v`.
fn add_pair(
    conn: &Connection,
    session: &str,
    tag: &str,
    created: i64,
    tool_ms: i64,
    step: &Value,
    filler: &str,
) {
    let at = PairAt {
        created,
        origin: Origin::Own,
        ids: None,
    };
    add_pair_at(conn, session, tag, at, tool_ms, step, filler);
}

/// [`add_pair`] as `Session.fork` writes a copy of a pair: the same rows, the answer with one
/// event; `ids` optionally gives the copy ids.
fn add_copied_pair(
    conn: &Connection,
    session: &str,
    tag: &str,
    created: i64,
    ids: Option<(String, String)>,
    tool_ms: i64,
    step: &Value,
) {
    let at = PairAt {
        created,
        origin: Origin::Copy,
        ids,
    };
    add_pair_at(conn, session, tag, at, tool_ms, step, "");
}

/// The one writer of a pair.
fn add_pair_at(
    conn: &Connection,
    session: &str,
    tag: &str,
    at: PairAt,
    tool_ms: i64,
    step: &Value,
    filler: &str,
) {
    let PairAt {
        created,
        origin,
        ids,
    } = at;
    let (user, answer) = ids.unwrap_or_else(|| (format!("msg_{tag}u"), format!("msg_{tag}a")));
    insert_message(
        conn,
        &user,
        session,
        created,
        &json!({"role": "user", "time": {"created": created}, "agent": "build",
                "model": {"providerID": "openai", "modelID": "gpt-6-sol"}}),
    );
    insert_part(
        conn,
        &format!("prt_{tag}t"),
        &user,
        session,
        created,
        &json!({"type": "text", "text": "constructed prompt"}),
    );
    let info = json!({"role": "assistant", "parentID": user, "providerID": "openai",
                      "modelID": "gpt-6-sol", "finish": "stop",
                      "time": {"created": created + 10, "completed": created + 510}});
    match origin {
        Origin::Own => insert_message(conn, &answer, session, created + 10, &info),
        Origin::Copy => insert_copied_message(conn, &answer, session, created + 10, &info),
    }
    let mut tool = tool_part(created + 20, tool_ms);
    tool["state"]["output"] = json!(filler);
    insert_part(
        conn,
        &format!("prt_{tag}u"),
        &answer,
        session,
        created + 20,
        &tool,
    );
    insert_part(
        conn,
        &format!("prt_{tag}v"),
        &answer,
        session,
        created + 530,
        step,
    );
}

const BIG: &str = "ses_bigconstructed0000";

/// The constructed large Session at `sandbox.db()`: `pairs` prompts and answers, each answer with
/// a 100 ms tool part carrying `output_bytes` of output and a `step-finish` of 1000 input, 10
/// output and cost 0.5; the session row holds their sums. (≈ 8 MiB at 100 × 80 KiB.)
fn construct_big(sandbox: &Sandbox, pairs: usize, output_bytes: usize) {
    let conn = native_schema_db(sandbox);
    let n = pairs as i64;
    insert_session_at(
        &conn,
        BIG,
        None,
        0.5 * pairs as f64,
        [1000 * n, 10 * n, 0, 0, 0],
        T0,
    );
    let filler = "x".repeat(output_bytes);
    conn.execute_batch("BEGIN").unwrap();
    for p in 0..pairs {
        add_pair(
            &conn,
            BIG,
            &format!("{p:05}"),
            T0 + 1000 + p as i64 * 1000,
            100,
            &step_finish(1000, 10, 0, 0, 0.5),
            &filler,
        );
    }
    conn.execute_batch("COMMIT").unwrap();
}

/// The id of the `p`-th pair's tool part in [`construct_big`].
fn big_tool(p: usize) -> String {
    format!("prt_{p:05}u")
}

const ORIG: &str = "ses_forkorigin00000000";
const FORK: &str = "ses_forkcopy0000000000";
const T1: i64 = T0 + 100_000;

/// A constructed fork, from `Session.fork`'s own semantics (opencode 1.18.29 `session.ts:691-725`,
/// `projector.ts:274-326`): the origin has two prompt/answer pairs (each answer written by a
/// process in the Session: two events); the fork is a new Session (`parent_id` NULL, created at
/// `T1`) holding **copies** of both pairs — the original `time.created` and data, a fresh id, **one
/// event each** — and one pair of its own; opencode's projector added every copied `step-finish` to
/// the fork's row, so the fork's row is the sum of all three steps.
fn construct_fork(sandbox: &Sandbox) {
    let conn = native_schema_db(sandbox);
    let two = (
        step_finish(1000, 10, 5, 200, 0.5),
        step_finish(2000, 20, 0, 400, 0.7),
    );
    insert_session_at(&conn, ORIG, None, 1.2, [3000, 30, 5, 600, 0], T0);
    add_pair(&conn, ORIG, "ia1", T0 + 1000, 100, &two.0, "");
    add_pair(&conn, ORIG, "ia2", T0 + 2000, 300, &two.1, "");
    insert_session_at(&conn, FORK, None, 1.45, [7000, 70, 5, 1400, 0], T1);
    add_copied_pair(&conn, FORK, "ib1", T0 + 1000, None, 100, &two.0);
    add_copied_pair(&conn, FORK, "ib2", T0 + 2000, None, 300, &two.1);
    add_pair(
        &conn,
        FORK,
        "ib3",
        T1 + 1000,
        50,
        &step_finish(4000, 40, 0, 800, 0.25),
        "",
    );
}

/// A constructed Session whose latest request ran `provider`/`model_id`.
const PM: &str = "ses_pmconstructed00000";

fn construct_model_session(sandbox: &Sandbox, provider: &str, model_id: &str) {
    let conn = native_schema_db(sandbox);
    insert_session(&conn, PM, None, 0.0, [10, 1, 0, 0, 0]);
    let at = T0 + 100_000;
    insert_message(
        &conn,
        "msg_pm1",
        PM,
        at,
        &json!({"role": "assistant", "providerID": provider, "modelID": model_id,
                "time": {"created": at, "completed": at + 10}}),
    );
    insert_part(
        &conn,
        "prt_pm1",
        "msg_pm1",
        PM,
        at + 5,
        &step_finish(10, 1, 0, 0, 0.0),
    );
}

/// A config file giving `p`/`m` the context window `context`.
fn limit_json(context: u64) -> String {
    json!({"provider": {"p": {"models": {"m": {"limit": {"context": context, "output": 1}}}}}})
        .to_string()
}

/// A FIFO at `path`, made by a sealed child: nothing of the host's environment reaches it — a
/// cleared environment, a fixed `PATH`, and the fixture directory as `HOME`, every `XDG_*` root and
/// the agent root.
fn mkfifo(path: &Path) {
    let root = path.parent().unwrap_or(path);
    let status = Command::new("mkfifo")
        .arg(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", root)
        .env("XDG_CONFIG_HOME", root)
        .env("XDG_DATA_HOME", root)
        .env("XDG_CACHE_HOME", root)
        .env("XDG_STATE_HOME", root)
        .env("PI_CODING_AGENT_DIR", root)
        .status()
        .expect("mkfifo (coreutils) is needed to make a FIFO");
    assert!(status.success(), "mkfifo {}", path.display());
}

/// Runs `work` on its own thread and fails the test when it has not answered in 10 s — which is
/// what a read parked on a FIFO looks like (the thread is abandoned).
fn answers_within_10s<T: Send + 'static>(
    what: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> T {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(answer) => answer,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("{what}: no answer in 10 s — the read blocked on a FIFO")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => panic!("{what}: the reading thread panicked"),
    }
}

// ================================================================================================
// A1 (L2.1) — values and deduplication
// ================================================================================================

/// M3: the excerpt's session row is the Session's spend and tokens — 0 USD exactly and
/// 2775/64/0/2560/0 — with its message's and its `step-finish`'s identical usage (152/4/0/2560/0)
/// never added to it. Constructed from the lossy excerpt.
#[test]
fn a1_the_m3_anchor_reads_the_session_row_once() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_m3(&sandbox);
    let f = facts(&sandbox, M3);
    assert_eq!(
        f.cost,
        Sourced::new(Fact::Exact(usd(0.0)), FactSource::SessionRow)
    );
    assert_eq!(f.cost.fact.value().map(|u| u.text()).as_deref(), Some("0"));
    assert_eq!(f.input, exact_tokens(2775, FactSource::SessionRow));
    assert_eq!(f.output, exact_tokens(64, FactSource::SessionRow));
    assert_eq!(f.reasoning, exact_tokens(0, FactSource::SessionRow));
    assert_eq!(f.cache_read, exact_tokens(2560, FactSource::SessionRow));
    assert_eq!(f.cache_write, exact_tokens(0, FactSource::SessionRow));
    // The copies are the latest request's context, never extra spend.
    assert_eq!(
        f.context_used,
        exact_tokens(152 + 2560, FactSource::LatestRequest)
    );
    assert_eq!(f.model.fact, model("openai", "gpt-6.1-sol"));
    assert_eq!(
        f.tool_calls,
        Sourced::new(Fact::Exact(1), FactSource::ToolParts)
    );
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(0), FactSource::MessageRows)
    );
    assert_eq!(f.checkpoint, None);
}

/// No `message` or `step-finish` copy is ever summed with the session row: every native
/// Session's totals are exactly its own row's (on the cut the copies are equal to the row, so a
/// sum would double or triple it), and a further copy of LOCAL's last step — a duplicated
/// `step-finish` part and a message whose tokens repeat it (constructed) — changes no total and
/// no context.
#[test]
fn a1_no_message_or_step_finish_copy_is_added() {
    let sandbox = Sandbox::new();
    // The cut's four older Sessions predate event sourcing and carry no history, so (ruling R1)
    // their owned facts are unknown; constructed history proves them own here, and this test pins
    // only that no copy is ever summed with the row.
    let conn = sandbox.writer();
    for session in [DEEPSEEK, GLM, SOL, CUSTOM] {
        prove_own(&conn, session);
    }
    drop(conn);
    for session in [LOCAL, DEEPSEEK, GLM, SOL, CUSTOM, APIERR] {
        let (cost, [input, output, reasoning, read, write]) = session_row(&sandbox, session);
        let f = facts(&sandbox, session);
        assert_eq!(f.cost.fact, Fact::Exact(usd(cost)), "{session}: cost");
        for (what, fact, want) in [
            ("input", &f.input, input),
            ("output", &f.output, output),
            ("reasoning", &f.reasoning, reasoning),
            ("cache read", &f.cache_read, read),
            ("cache write", &f.cache_write, write),
        ] {
            assert_eq!(
                *fact,
                exact_tokens(want, FactSource::SessionRow),
                "{session}: {what}"
            );
        }
    }
    // Constructed: one more copy of LOCAL's last request's usage.
    let conn = sandbox.writer();
    let step = row_data(&conn, "part", LOCAL_LAST_STEP);
    insert_part(
        &conn,
        "prt_zzzcopyofthelaststep",
        LOCAL_A5,
        LOCAL,
        1_769_816_060_700,
        &step,
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.input, exact_tokens(34_789, FactSource::SessionRow));
    assert_eq!(f.output, exact_tokens(532, FactSource::SessionRow));
    assert_eq!(f.reasoning, exact_tokens(63, FactSource::SessionRow));
    assert_eq!(
        f.context_used,
        exact_tokens(7486, FactSource::LatestRequest)
    );
}

/// M3's timing: the excerpt's tool ran 4 ms and ends 76 ms before its 2565 ms assistant message is
/// created. Each is reported with its own scope — tool time from the tool parts, assistant time
/// from the message rows — and nothing decomposes them: model (generation) time is not recorded,
/// never 2565 − 4. Constructed from the lossy excerpt.
#[test]
fn a1_tool_and_assistant_times_keep_their_own_scopes() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_m3(&sandbox);
    let f = facts(&sandbox, M3);
    assert_eq!(
        f.tool_time.busy,
        TimeComponent::new(Fact::Exact(Span::from_millis(4)), FactSource::ToolParts)
    );
    // The assistant message's 2565 ms is no stat: the turn and the model request are each read by
    // their own rule over the same rows, never 2565 − 4.
    assert_timing_oracle(&sandbox, &f, M3);
}

/// What one native Session reads.
struct Expect {
    session: &'static str,
    cost: f64,
    totals: [u64; 5],
    turns: u64,
    tools: u64,
    tool_ms: u64,
    assistant: (u64, u64),
    context: Option<u64>,
    model: (&'static str, &'static str),
    window: Result<(u64, FactSource), WindowMiss>,
}

/// Every native Session's facts, each from its own rows (computed independently from the cut with
/// a read-only script, 2026-10-28): totals from the session row, turns from user messages, tool
/// calls and tool time from tool parts, assistant time from assistant messages, the context from
/// the latest `step-finish`, the model from the latest assistant message, the window from the
/// config (LOCAL) or the catalog, and none for a provider neither lists.
#[test]
fn a1_every_native_session_reads_its_own_facts() {
    let sandbox = Sandbox::new();
    let cases = [
        Expect {
            session: LOCAL,
            cost: 0.0,
            totals: [34_789, 532, 63, 0, 0],
            turns: 1,
            tools: 4,
            tool_ms: 139,
            assistant: (16_023, 5),
            context: Some(7486),
            model: ("local", "LOCAL"),
            window: Ok((262_144, FactSource::ModelConfig)),
        },
        Expect {
            session: DEEPSEEK,
            cost: 0.024_387_522_000_000_002,
            totals: [29_438, 2011, 6616, 271_616, 0],
            turns: 1,
            tools: 12,
            tool_ms: 245_035,
            assistant: (290_420, 10),
            context: Some(36_372),
            model: ("openrouter", "deepseek/deepseek-v4.1-flash"),
            window: Ok((1_048_576, FactSource::ModelCatalog)),
        },
        Expect {
            session: GLM,
            cost: 0.011_033_832,
            totals: [10_173, 104, 260, 9792, 0],
            turns: 1,
            tools: 1,
            tool_ms: 12,
            assistant: (21_689, 2),
            context: Some(10_163),
            model: ("openrouter", "z-ai/glm-5.3"),
            window: Ok((1_048_576, FactSource::ModelCatalog)),
        },
        Expect {
            session: SOL,
            cost: 0.0,
            totals: [9444, 80, 20, 8960, 0],
            turns: 1,
            tools: 1,
            tool_ms: 5,
            assistant: (5587, 2),
            context: Some(9255),
            model: ("openai", "gpt-6-sol"),
            window: Ok((1_050_000, FactSource::ModelCatalog)),
        },
        Expect {
            session: CUSTOM,
            cost: 0.0,
            totals: [20_861, 310, 0, 0, 0],
            turns: 1,
            tools: 1,
            tool_ms: 7,
            assistant: (12_610, 2),
            context: Some(10_567),
            model: ("custom-58d426", "LOCAL"),
            window: Err(WindowMiss::NoEntry),
        },
        Expect {
            session: APIERR,
            cost: 0.0,
            totals: [0, 0, 0, 0, 0],
            turns: 1,
            tools: 0,
            tool_ms: 0,
            assistant: (584, 1),
            context: None,
            model: ("openai", "gpt-5.4-mini"),
            window: Ok((400_000, FactSource::ModelCatalog)),
        },
    ];
    // The four Sessions older than event sourcing (ADR-0049) have no history: ownership is not
    // proved, so every owned fact is unknown — while turns, model and window read as ever. Then the
    // history opencode would have written is constructed for them, and the expectations below hold.
    let proven = |s: &str| ![LOCAL, APIERR].contains(&s);
    for want in &cases {
        if !proven(want.session) {
            continue;
        }
        let f = facts(&sandbox, want.session);
        assert_owned_facts_unknown(&f, want.session, want.assistant.1, want.assistant.1);
        assert_eq!(
            f.turns,
            Sourced::new(Fact::Exact(want.turns), FactSource::MessageRows),
            "{}: turns read without ownership",
            want.session
        );
        assert_eq!(
            f.model.fact,
            model(want.model.0, want.model.1),
            "{}: model reads without ownership",
            want.session
        );
    }
    let conn = sandbox.writer();
    for want in &cases {
        if proven(want.session) {
            prove_own(&conn, want.session);
        }
    }
    drop(conn);
    for want in cases {
        let s = want.session;
        let reading = read(&sandbox, s).unwrap();
        let f = &reading.facts;
        assert_eq!(f.ownership_miss, None, "{s}: ownership is proved");
        assert_eq!(reading.prices, None, "{s}: no price table is used");
        assert_eq!(
            f.cost,
            Sourced::new(Fact::Exact(usd(want.cost)), FactSource::SessionRow),
            "{s}: cost"
        );
        let [input, output, reasoning, read, write] = want.totals;
        assert_eq!(f.input, exact_tokens(input, FactSource::SessionRow), "{s}");
        assert_eq!(
            f.output,
            exact_tokens(output, FactSource::SessionRow),
            "{s}"
        );
        assert_eq!(
            f.reasoning,
            exact_tokens(reasoning, FactSource::SessionRow),
            "{s}"
        );
        assert_eq!(
            f.cache_read,
            exact_tokens(read, FactSource::SessionRow),
            "{s}"
        );
        assert_eq!(
            f.cache_write,
            exact_tokens(write, FactSource::SessionRow),
            "{s}"
        );
        assert_eq!(
            f.turns,
            Sourced::new(Fact::Exact(want.turns), FactSource::MessageRows),
            "{s}"
        );
        assert_eq!(
            f.tool_calls,
            Sourced::new(Fact::Exact(want.tools), FactSource::ToolParts),
            "{s}"
        );
        assert_eq!(
            f.tool_time.busy,
            TimeComponent::new(
                Fact::Exact(Span::from_millis(want.tool_ms)),
                FactSource::ToolParts
            ),
            "{s}: tool busy"
        );
        // Model, turn and tool walls: the independent oracle over the same rows (the old
        // `assistant time` — Σ of the assistant messages' lifetimes — is no stat any more).
        assert_timing_oracle(&sandbox, f, s);
        match want.context {
            Some(n) => assert_eq!(
                f.context_used,
                exact_tokens(n, FactSource::LatestRequest),
                "{s}"
            ),
            None => assert_eq!(
                f.context_used.fact,
                Fact::Unknown(Reason::NotRecorded),
                "{s}"
            ),
        }
        assert_eq!(
            f.model.fact,
            model(want.model.0, want.model.1),
            "{s}: model"
        );
        assert_eq!(f.model.source, FactSource::LatestRequest, "{s}");
        match want.window {
            Ok((n, source)) => {
                assert_eq!(f.window, exact_tokens(n, source), "{s}: window");
                assert_eq!(f.window_miss, None, "{s}");
            }
            Err(miss) => {
                assert_eq!(
                    f.window.fact,
                    Fact::Unknown(Reason::WindowUnavailable),
                    "{s}"
                );
                assert_eq!(f.window_miss, Some(miss), "{s}");
            }
        }
    }
    // The recorded decimal, digit for digit.
    let f = facts(&sandbox, DEEPSEEK);
    assert_eq!(
        f.cost.fact.value().map(|u| u.text()).as_deref(),
        Some("0.024387522000000002")
    );
}

/// A field the rows do not record is unknown — never zero — and only the facts that need it are:
/// the totals stay exact, and the Catalog still lists the Session. Each case on its own copy
/// (constructed edits of LOCAL's native rows, `time_updated` untouched).
#[test]
fn a1_a_missing_field_is_unknown_not_zero() {
    // The last request's cache counts.
    let sandbox = Sandbox::new();
    edit(&sandbox.writer(), "part", LOCAL_LAST_STEP, |data| {
        data["tokens"].as_object_mut().unwrap().remove("cache");
    });
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(f.input, exact_tokens(34_789, FactSource::SessionRow));
    assert!(sandbox.catalog_lists(LOCAL));

    // A completed tool's end.
    let sandbox = Sandbox::new();
    edit(&sandbox.writer(), "part", LOCAL_TOOL_1, |data| {
        data["state"]["time"].as_object_mut().unwrap().remove("end");
    });
    let f = facts(&sandbox, LOCAL);
    // One tool without an end is lost: the others' wall stays, partial — never a smaller exact.
    assert_timing_oracle(&sandbox, &f, LOCAL);
    assert!(matches!(f.tool_time.wall.fact, Fact::Partial(_)));
    assert_eq!(f.tool_calls.fact, Fact::Exact(4));
    assert!(sandbox.catalog_lists(LOCAL));

    // An assistant message's creation stamp.
    let sandbox = Sandbox::new();
    edit(&sandbox.writer(), "message", LOCAL_A3, |data| {
        data["time"].as_object_mut().unwrap().remove("created");
    });
    let f = facts(&sandbox, LOCAL);
    // The assistant with no creation stamp has no request interval: the model stat is partial.
    assert_timing_oracle(&sandbox, &f, LOCAL);
    assert!(matches!(f.model_time.wall.fact, Fact::Partial(_)));
    assert!(sandbox.catalog_lists(LOCAL));

    // The latest request's provider: no model, so no window to look up.
    let sandbox = Sandbox::new();
    edit(&sandbox.writer(), "message", LOCAL_A5, |data| {
        data.as_object_mut().unwrap().remove("providerID");
    });
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.model.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(f.window.fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(f.window_miss, Some(WindowMiss::NoModel));
    assert_eq!(f.cost.fact, Fact::Exact(usd(0.0)));
    assert!(sandbox.catalog_lists(LOCAL));
}

/// A session table without the `cost` column is a schema this reader does not know: the ledger
/// reads `unsupported format`, and the Catalog, which needs no `cost`, still lists every Session.
#[test]
fn a1_a_missing_column_is_unsupported_and_the_catalog_keeps_the_session() {
    let sandbox = Sandbox::new();
    sandbox
        .writer()
        .execute_batch("ALTER TABLE session DROP COLUMN cost")
        .unwrap();
    let error = read(&sandbox, LOCAL).unwrap_err();
    assert!(
        matches!(error, LedgerReadError::Unsupported { .. }),
        "got {error:?}"
    );
    assert_eq!(error.reason(), Reason::UnsupportedFormat);
    for session in [LOCAL, DEEPSEEK, GLM, SOL, CUSTOM, APIERR] {
        assert!(
            sandbox.catalog_lists(session),
            "the Catalog keeps {session}"
        );
    }
}

/// A task-tool subagent run is its own `session` row with `parent_id` (constructed: ABSENT from
/// the cut). Its work is never added to its parent's; while one exists, the parent's totals and
/// tool calls read `partial` with the parent's own values; the child reads its own, exact.
#[test]
fn a1_a_child_sessions_work_is_never_added_and_the_totals_read_partial() {
    let sandbox = Sandbox::new();
    let conn = sandbox.writer();
    insert_session(
        &conn,
        "ses_zzzchildconstructed",
        Some(LOCAL),
        0.5,
        [1000, 10, 0, 0, 0],
    );
    insert_message(
        &conn,
        "msg_zzzchild",
        "ses_zzzchildconstructed",
        1_769_816_050_000,
        &json!({"role": "assistant", "providerID": "local", "modelID": "LOCAL",
                "time": {"created": 1_769_816_050_000_i64, "completed": 1_769_816_051_000_i64}}),
    );
    insert_part(
        &conn,
        "prt_zzzchildtool",
        "msg_zzzchild",
        "ses_zzzchildconstructed",
        1_769_816_050_100,
        &tool_part(1_769_816_050_100, 300),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(
        f.input,
        Sourced::new(Fact::Partial(tokens(34_789)), FactSource::SessionRow)
    );
    assert_eq!(
        f.output,
        Sourced::new(Fact::Partial(tokens(532)), FactSource::SessionRow)
    );
    assert_eq!(
        f.cost,
        Sourced::new(Fact::Partial(usd(0.0)), FactSource::SessionRow)
    );
    assert_eq!(f.tool_calls.fact, Fact::Partial(4));
    let child = facts(&sandbox, "ses_zzzchildconstructed");
    assert_eq!(child.input, exact_tokens(1000, FactSource::SessionRow));
    assert_eq!(child.cost.fact, Fact::Exact(usd(0.5)));
    assert_eq!(child.tool_calls.fact, Fact::Exact(1));
}

// ================================================================================================
// Ownership (ruling R1): a Session-owned fact is exact only when opencode's own event history proves
// every assistant message of the Session its own (ADR-0049). Every Session below is
// constructed, and the history rows follow opencode's projector (`message.updated.1`, first event in
// progress for a message created by a process in the Session, one event for `Session.fork`'s clone).
// ================================================================================================

fn is_unknown<T>(fact: &Fact<T>, reason: Reason) -> bool {
    matches!(fact, Fact::Unknown(r) if *r == reason)
}

/// Every Session-owned fact — the five token totals, cost, tool calls, tool time and assistant time —
/// reads `unknown` for `reason`, not a number.
fn assert_owned_facts_unknown_as(f: &LedgerFacts, why: &str, reason: Reason) {
    for (what, unknown) in [
        ("input", is_unknown(&f.input.fact, reason)),
        ("output", is_unknown(&f.output.fact, reason)),
        ("reasoning", is_unknown(&f.reasoning.fact, reason)),
        ("cache read", is_unknown(&f.cache_read.fact, reason)),
        ("cache write", is_unknown(&f.cache_write.fact, reason)),
        ("cost", is_unknown(&f.cost.fact, reason)),
        ("tool calls", is_unknown(&f.tool_calls.fact, reason)),
        ("tool time", is_unknown(&f.tool_time.busy.fact, reason)),
        ("model time", is_unknown(&f.model_time.busy.fact, reason)),
        ("turn time", is_unknown(&f.turn_time.wall.fact, reason)),
    ] {
        assert!(
            unknown,
            "{why}: {what} must read unknown · {}, not a number",
            reason.words()
        );
    }
}

/// Rule Ou's verdict: every owned fact `unknown · unsupported format` and the miss naming how many
/// of the Session's `assistants` assistant messages are not proved.
fn assert_owned_facts_unknown(f: &LedgerFacts, why: &str, unproved: u64, assistants: u64) {
    assert_owned_facts_unknown_as(f, why, Reason::UnsupportedFormat);
    assert_eq!(
        f.ownership_miss,
        Some(OwnershipMiss::NotProved {
            unproved,
            assistants
        }),
        "{why}: the miss counts the unproved messages"
    );
}

/// A fork's copied history (constructed from `Session.fork`'s semantics, `construct_fork`) is in the
/// conversation and in **no** owned fact: the fork's row counts the ancestor's three steps and
/// nothing marks the two copied answers (one event each, finished, dated before the fork), so every
/// owned fact — its own pair's included — reads unknown, and the miss says 2 of 3. The
/// conversation (three prompts, the latest request, the window) reads; the origin read beside it is
/// exact and unchanged.
#[test]
fn a1_a_forks_copied_history_makes_every_owned_fact_unknown() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_fork(&sandbox);

    let f = facts(&sandbox, FORK);
    assert_owned_facts_unknown(&f, "a fork with finished copies", 2, 3);
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(3), FactSource::MessageRows)
    );
    assert_eq!(
        f.context_used,
        exact_tokens(4800, FactSource::LatestRequest)
    );
    assert_eq!(f.model.fact, model("openai", "gpt-6-sol"));
    assert_eq!(f.window, exact_tokens(1_050_000, FactSource::ModelCatalog));

    let origin = facts(&sandbox, ORIG);
    assert_eq!(origin.ownership_miss, None);
    assert_eq!(origin.input, exact_tokens(3000, FactSource::SessionRow));
    assert_eq!(origin.cost.fact, Fact::Exact(usd(1.2)));
    assert_eq!(origin.tool_calls.fact, Fact::Exact(2));
    assert_eq!(origin.turns.fact, Fact::Exact(2));
}

/// A fork created at `T1` whose copies are dated as given — each a pair copied from an origin that
/// kept running while it was forked, under ids minted when the copy was made (so every copy's date
/// and id stamp agree, as an own message's do) — beside own pairs written by a process in the
/// Session under ids minted at their creation. The row is the sum of every step (1000/10, 0.25 each).
fn construct_concurrent_fork(sandbox: &Sandbox, copies: &[i64], own: &[i64]) {
    let conn = native_schema_db(sandbox);
    let n = (copies.len() + own.len()) as i64;
    insert_session_at(
        &conn,
        FORK,
        None,
        0.25 * n as f64,
        [1000 * n, 10 * n, 0, 0, 0],
        T1,
    );
    let step = step_finish(1000, 10, 0, 0, 0.25);
    let ids = |created: i64| Some((native_id(created, 1), native_id(created + 10, 2)));
    for (i, created) in copies.iter().enumerate() {
        add_copied_pair(
            &conn,
            FORK,
            &format!("cc{i}"),
            *created,
            ids(*created),
            100,
            &step,
        );
    }
    for (i, created) in own.iter().enumerate() {
        let at = PairAt {
            created: *created,
            origin: Origin::Own,
            ids: ids(*created),
        };
        add_pair_at(&conn, FORK, &format!("co{i}"), at, 100, &step, "");
    }
}

/// The concurrent fork (the critic's counterexample to a timestamp tolerance): the origin kept
/// running while it was forked, so every copy is dated **after** the fork row was created and
/// carries an id minted in the same millisecond as its `time.created` — the clock says own and the id
/// stamp agrees. Each copy is one event. Every owned fact is unknown, fact by fact, with or without
/// the fork's own pair beside them.
#[test]
fn a1_a_concurrent_fork_with_only_post_fork_copies_is_unknown() {
    let only = Sandbox::bare();
    construct_concurrent_fork(&only, &[T1 + 5, T1 + 400], &[]);
    let f = facts(&only, FORK);
    assert_owned_facts_unknown(&f, "post-fork copies only", 2, 2);
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(2), FactSource::MessageRows)
    );

    let beside = Sandbox::bare();
    construct_concurrent_fork(&beside, &[T1 + 5, T1 + 400], &[T1 + 2000]);
    let f = facts(&beside, FORK);
    assert_owned_facts_unknown(&f, "post-fork copies beside an own pair", 2, 3);
}

/// Copies dated before the fork, a copy dated in its own millisecond, a copy dated after it, an own
/// pair written under a clock that had stepped backwards and an own pair after: the copies and the
/// own messages are indistinguishable by date and by id stamp, and the history proves only the own
/// ones — so every owned fact is unknown (4 of the 6 assistant messages not proved), never the
/// total of the messages that look own.
#[test]
fn a1_a_concurrent_fork_with_mixed_pre_and_post_fork_copies_is_unknown() {
    let sandbox = Sandbox::bare();
    construct_concurrent_fork(
        &sandbox,
        &[T0 + 1000, T1 - 10, T1, T1 + 7],
        &[T1 - 50, T1 + 2000],
    );
    let f = facts(&sandbox, FORK);
    assert_owned_facts_unknown(&f, "mixed pre- and post-fork copies", 4, 6);
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(6), FactSource::MessageRows)
    );
}

/// A copy of a request that was still running when the fork read the origin: one event, in
/// progress, and nothing will ever update it. It is not proved own, so every owned fact is unknown.
#[test]
fn a1_a_copy_of_a_running_message_is_unknown() {
    let sandbox = Sandbox::bare();
    let conn = native_schema_db(&sandbox);
    insert_session_at(&conn, FORK, None, 0.25, [1000, 10, 0, 0, 0], T1);
    add_pair(
        &conn,
        FORK,
        "cr0",
        T1 + 1000,
        100,
        &step_finish(1000, 10, 0, 0, 0.25),
        "",
    );
    insert_copied_message(
        &conn,
        "msg_copy_of_a_running_request",
        FORK,
        T1 - 500,
        &json!({"role": "assistant", "providerID": "openai", "modelID": "gpt-6-sol",
                "time": {"created": T1 - 500}}),
    );
    drop(conn);
    let f = facts(&sandbox, FORK);
    assert_owned_facts_unknown(&f, "a copy of a running request", 1, 2);
}

const NG: &str = "ses_ownershipcase00000";
const NG_ANSWER: &str = "msg_ngsanswer";

fn ng_answer() -> Value {
    json!({"role": "assistant", "parentID": "msg_ngsprompt", "providerID": "openai",
           "modelID": "gpt-6-sol", "finish": "stop",
           "time": {"created": T1 + 10, "completed": T1 + 510}})
}

/// What each case of the table leaves in the event history of [`NG_ANSWER`].
fn write_ng_history(conn: &Connection, case: &str) {
    let finished = event_info(NG_ANSWER, NG, &ng_answer());
    let running = in_progress(&finished);
    let event = |kind: &str, aggregate: &str, info: &Value| {
        push_event(conn, aggregate, kind, &message_event(aggregate, info));
    };
    match case {
        "own" => write_own_history(conn, NG, NG_ANSWER, &ng_answer()),
        "no event" => {}
        "one finished event" => event(MESSAGE_EVENT, NG, &finished),
        "one in-progress event" => event(MESSAGE_EVENT, NG, &running),
        "two events whose first is finished" => {
            event(MESSAGE_EVENT, NG, &finished);
            event(MESSAGE_EVENT, NG, &finished);
        }
        "two events of another version" => {
            event("message.updated.2", NG, &running);
            event("message.updated.2", NG, &finished);
        }
        "two events of another aggregate" => {
            event(MESSAGE_EVENT, "ses_someoneelse", &running);
            event(MESSAGE_EVENT, "ses_someoneelse", &finished);
        }
        "two events naming another message" => {
            let other = event_info("msg_another", NG, &ng_answer());
            event(MESSAGE_EVENT, NG, &in_progress(&other));
            event(MESSAGE_EVENT, NG, &other);
        }
        other => panic!("no such case: {other}"),
    }
}

/// A Session of one prompt and one answer (a 100 ms tool, a 1000/10 step; the row says so), the
/// answer's row written **without** history, then the history of `case`.
fn construct_ng(sandbox: &Sandbox, case: &str) {
    let conn = native_schema_db(sandbox);
    insert_session_at(&conn, NG, None, 0.25, [1000, 10, 0, 0, 0], T1);
    insert_message(
        &conn,
        "msg_ngsprompt",
        NG,
        T1,
        &json!({"role": "user", "time": {"created": T1}, "agent": "build",
                "model": {"providerID": "openai", "modelID": "gpt-6-sol"}}),
    );
    insert_part(
        &conn,
        "prt_ngsprompt",
        "msg_ngsprompt",
        NG,
        T1,
        &json!({"type": "text", "text": "constructed prompt"}),
    );
    insert_message_row(&conn, NG_ANSWER, NG, T1 + 10, &ng_answer());
    insert_part(
        &conn,
        "prt_ngstool",
        NG_ANSWER,
        NG,
        T1 + 20,
        &tool_part(T1 + 20, 100),
    );
    insert_part(
        &conn,
        "prt_ngsstep",
        NG_ANSWER,
        NG,
        T1 + 530,
        &step_finish(1000, 10, 0, 0, 0.25),
    );
    write_ng_history(&conn, case);
}

/// Ownership is the event history and nothing else. **Positive control:** own messages whose date
/// is before their Session (a clock stepped back), exactly at its stamp, and whose ids carry no
/// stamp at all, each with the history a process in the Session leaves, read **exact**, all eight
/// facts. **Negative table:** each case alone — a copy's one finished event, one in-progress event,
/// two events whose first is finished, no event, events of another version, of another aggregate,
/// of another message — makes every owned fact unknown (1 of 1 assistant messages), while the
/// conversation reads.
#[test]
fn a1_ownership_is_proved_by_the_event_history_never_by_a_date_or_an_id() {
    let sandbox = Sandbox::bare();
    let conn = native_schema_db(&sandbox);
    let step = step_finish(1000, 10, 0, 0, 0.25);
    insert_session_at(&conn, CLK, None, 0.75, [3000, 30, 0, 0, 0], T1);
    add_pair(&conn, CLK, "ic1", T1 - 50, 100, &step, "");
    add_pair(&conn, CLK, "ic2", T1, 100, &step, "");
    let unstamped = PairAt {
        created: T1 + 1000,
        origin: Origin::Own,
        ids: Some(("x".to_owned(), "an-answer-id-with-no-stamp".to_owned())),
    };
    add_pair_at(&conn, CLK, "ic3", unstamped, 100, &step, "");
    drop(conn);
    let f = facts(&sandbox, CLK);
    assert_eq!(f.ownership_miss, None);
    assert_eq!(f.input, exact_tokens(3000, FactSource::SessionRow));
    assert_eq!(f.output, exact_tokens(30, FactSource::SessionRow));
    assert_eq!(f.reasoning, exact_tokens(0, FactSource::SessionRow));
    assert_eq!(f.cache_read, exact_tokens(0, FactSource::SessionRow));
    assert_eq!(f.cache_write, exact_tokens(0, FactSource::SessionRow));
    assert_eq!(
        f.cost,
        Sourced::new(Fact::Exact(usd(0.75)), FactSource::SessionRow)
    );
    assert_eq!(
        f.tool_calls,
        Sourced::new(Fact::Exact(3), FactSource::ToolParts)
    );
    assert_eq!(
        f.tool_time.busy,
        TimeComponent::new(Fact::Exact(Span::from_millis(300)), FactSource::ToolParts)
    );
    // Three pairs, each answered 510 ms after its prompt: the first two (50 ms apart) overlap — the
    // union of [−50, 460], [0, 510] and [1000, 1510] is 560 + 510 = 1,070 ms.
    assert_eq!(f.turn_time.wall.fact, Fact::Exact(Span::from_millis(1070)));
    assert_timing_oracle(&sandbox, &f, CLK);

    let control = Sandbox::bare();
    construct_ng(&control, "own");
    let f = facts(&control, NG);
    assert_eq!(f.ownership_miss, None, "the table's own control");
    assert_eq!(f.input, exact_tokens(1000, FactSource::SessionRow));

    for case in [
        "no event",
        "one finished event",
        "one in-progress event",
        "two events whose first is finished",
        "two events of another version",
        "two events of another aggregate",
        "two events naming another message",
    ] {
        let sandbox = Sandbox::bare();
        construct_ng(&sandbox, case);
        let f = facts(&sandbox, NG);
        assert_owned_facts_unknown(&f, case, 1, 1);
        assert_eq!(
            f.turns,
            Sourced::new(Fact::Exact(1), FactSource::MessageRows),
            "{case}: the conversation still reads"
        );
    }
}

/// The opening of a request: its message has only its first event, in progress, so ownership is not
/// proved and every owned fact reads unknown; the process's second event, committed beside the
/// reader, makes the next read exact — a row change, so the generation is kept.
#[test]
fn a1_an_own_message_before_its_second_event_is_unknown_until_it_arrives() {
    let sandbox = Sandbox::bare();
    construct_ng(&sandbox, "one in-progress event");
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    let (first, _) = read_in(&mut reader, NG, &work).unwrap();
    assert_owned_facts_unknown(&first.facts, "the opening of a request", 1, 1);

    let conn = sandbox.writer();
    let finished = event_info(NG_ANSWER, NG, &ng_answer());
    push_event(&conn, NG, MESSAGE_EVENT, &message_event(NG, &finished));
    drop(conn);
    let (now, _) = read_in(&mut reader, NG, &work).unwrap();
    assert_eq!(now.facts.ownership_miss, None);
    assert_eq!(now.facts.input, exact_tokens(1000, FactSource::SessionRow));
    assert_eq!(
        now.facts.tool_calls,
        Sourced::new(Fact::Exact(1), FactSource::ToolParts)
    );
    assert_eq!(now.generation, first.generation);
}

/// An event row that cannot be attributed to a message — not JSON, an `info.id` that is a number, a
/// `time.completed` that is a string — beside a message that would otherwise be proved: ownership
/// is unproved as a whole, every owned fact `unknown · malformed record`, and the conversation reads.
#[test]
fn a1_a_malformed_event_row_makes_ownership_unknown() {
    let cases = [
        ("not JSON", "this is not json".to_owned()),
        (
            "an id that is a number",
            json!({"sessionID": NG, "info": {"id": 7, "role": "assistant"}}).to_string(),
        ),
        (
            "a completed stamp that is a string",
            json!({"sessionID": NG, "info": {"id": NG_ANSWER, "role": "assistant",
                   "time": {"created": T1, "completed": "soon"}}})
            .to_string(),
        ),
    ];
    for (label, raw) in cases {
        let sandbox = Sandbox::bare();
        construct_ng(&sandbox, "own");
        push_event_raw(&sandbox.writer(), NG, MESSAGE_EVENT, &raw);
        let f = facts(&sandbox, NG);
        assert_owned_facts_unknown_as(&f, label, Reason::MalformedRecord);
        assert_eq!(
            f.ownership_miss,
            Some(OwnershipMiss::EventsMalformed),
            "{label}"
        );
        assert_eq!(
            f.turns,
            Sourced::new(Fact::Exact(1), FactSource::MessageRows),
            "{label}: the conversation still reads"
        );
    }
}

/// A fork at the origin's first prompt copied a user message and nothing else: there is no assistant
/// message to doubt, so the (zero) totals read exact and the copied prompt is a turn. Constructed.
#[test]
fn a1_a_fork_that_copied_only_prompts_reads_exact() {
    let sandbox = Sandbox::bare();
    let conn = native_schema_db(&sandbox);
    insert_session_at(&conn, FORK, None, 0.0, [0, 0, 0, 0, 0], T1);
    insert_message(
        &conn,
        "msg_copied_prompt",
        FORK,
        T0 + 1000,
        &json!({"role": "user", "time": {"created": T0 + 1000}, "agent": "build",
                "model": {"providerID": "openai", "modelID": "gpt-6-sol"}}),
    );
    insert_part(
        &conn,
        "prt_copied_prompt",
        "msg_copied_prompt",
        FORK,
        T0 + 1000,
        &json!({"type": "text", "text": "constructed prompt"}),
    );
    drop(conn);
    let f = facts(&sandbox, FORK);
    assert_eq!(f.ownership_miss, None);
    assert_eq!(f.input, exact_tokens(0, FactSource::SessionRow));
    assert_eq!(f.cost.fact, Fact::Exact(usd(0.0)));
    assert_eq!(f.tool_calls.fact, Fact::Exact(0));
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(1), FactSource::MessageRows)
    );
}

/// A database with no `event` table is not an opencode whose history this reader knows: the whole
/// reading is `unsupported format` (a schema it does not know), never a guess, and the Catalog,
/// which needs no `event`, still lists every Session. Constructed (the cut's `event` tables dropped).
#[test]
fn a1_a_database_without_an_event_table_is_an_unknown_schema() {
    let sandbox = Sandbox::new();
    sandbox
        .writer()
        .execute_batch("DROP TABLE event; DROP TABLE event_sequence")
        .unwrap();
    let error = read(&sandbox, LOCAL).unwrap_err();
    assert!(
        matches!(error, LedgerReadError::Unsupported { .. }),
        "got {error:?}"
    );
    assert_eq!(error.reason(), Reason::UnsupportedFormat);
    for session in [LOCAL, DEEPSEEK, GLM, SOL, CUSTOM, APIERR] {
        assert!(
            sandbox.catalog_lists(session),
            "the Catalog keeps {session}"
        );
    }
}

const CLK: &str = "ses_clockstep000000000";

// ================================================================================================
// Turns (ruling R3): one accepted human prompt is one turn, whatever its parts.
// The cut's every prompt is one text part; the file-only, agent-only and generated records below
// are constructed.
// ================================================================================================

const TP: &str = "ses_turnsconstructed00";

fn text_part(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn synthetic_text_part(text: &str) -> Value {
    json!({"type": "text", "text": text, "synthetic": true})
}

fn file_part() -> Value {
    json!({"type": "file", "mime": "text/plain", "url": "file:///work/constructed.txt",
           "filename": "constructed.txt"})
}

fn agent_part() -> Value {
    json!({"type": "agent", "name": "explore"})
}

/// A Session with one real prompt and its answer (history, a 1000/10 step) and, after them, one
/// user message per entry of `extra`, each with exactly those parts (none for an empty entry).
fn construct_turns(sandbox: &Sandbox, extra: &[Vec<Value>]) {
    let conn = native_schema_db(sandbox);
    insert_session_at(&conn, TP, None, 0.25, [1000, 10, 0, 0, 0], T0);
    add_pair(
        &conn,
        TP,
        "tp0",
        T0 + 1000,
        100,
        &step_finish(1000, 10, 0, 0, 0.25),
        "",
    );
    for (i, parts) in extra.iter().enumerate() {
        let id = format!("msg_tpx{i:02}");
        let created = T0 + 10_000 + i as i64 * 100;
        insert_message(
            &conn,
            &id,
            TP,
            created,
            &json!({"role": "user", "time": {"created": created}, "agent": "build",
                    "model": {"providerID": "openai", "modelID": "gpt-6-sol"}}),
        );
        for (j, part) in parts.iter().enumerate() {
            insert_part(
                &conn,
                &format!("prt_tpx{i:02}{j}"),
                &id,
                TP,
                created + j as i64,
                part,
            );
        }
    }
}

/// A typed prompt, a prompt that is only a file, a prompt that is only an `@agent` mention, a file
/// and an agent, text with both, and a non-synthetic file beside a synthetic text: six messages of
/// 1, 1, 1, 2, 3 and 2 parts are **six** turns, and with the base prompt seven — never one per part
/// and never only the ones with a text part.
#[test]
fn a1_one_accepted_human_prompt_is_one_turn_whatever_its_parts() {
    let sandbox = Sandbox::bare();
    construct_turns(
        &sandbox,
        &[
            vec![text_part("a typed prompt")],
            vec![file_part()],
            vec![agent_part()],
            vec![file_part(), agent_part()],
            vec![text_part("with both"), file_part(), agent_part()],
            vec![synthetic_text_part("Called the Read tool"), file_part()],
        ],
    );
    let f = facts(&sandbox, TP);
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(7), FactSource::MessageRows)
    );
    assert_eq!(f.input, exact_tokens(1000, FactSource::SessionRow));

    // Each alone, to show none of them is counted by luck of a neighbour.
    for (label, parts) in [
        ("file only", vec![file_part()]),
        ("agent only", vec![agent_part()]),
        ("file and agent", vec![file_part(), agent_part()]),
    ] {
        let sandbox = Sandbox::bare();
        construct_turns(&sandbox, &[parts]);
        assert_eq!(
            facts(&sandbox, TP).turns,
            Sourced::new(Fact::Exact(2), FactSource::MessageRows),
            "{label}"
        );
    }
}

/// The negative controls: a synthetic-only message (opencode's generated echoes), a `compaction`
/// message (also with a text part), a message with no part yet and a message whose parts are all
/// synthetic files are **not** turns (the base prompt is the one); a part of an unknown type
/// (`subtask`, a `tool` part in a user message, a type nobody knows) makes `turns` unknown for
/// `unsupported format` and a `synthetic` that is a string for `malformed record` — never a count of
/// the others. The assistant's own `tool` part, in the base, is no turn. Owned facts are untouched.
#[test]
fn a1_generated_prompts_are_never_turns_and_unprovable_ones_are_unknown() {
    let sandbox = Sandbox::bare();
    construct_turns(
        &sandbox,
        &[
            vec![synthetic_text_part("Called the Read tool")],
            vec![
                json!({"type": "compaction", "auto": false}),
                text_part("summary"),
            ],
            vec![],
            vec![
                synthetic_text_part("generated"),
                json!({"type": "file", "mime": "text/plain", "url": "file:///work/c.txt",
                       "synthetic": true}),
            ],
        ],
    );
    let f = facts(&sandbox, TP);
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(1), FactSource::MessageRows),
        "only the base prompt is a turn"
    );
    assert_eq!(f.tool_calls.fact, Fact::Exact(1));

    for (label, part, reason) in [
        (
            "a subtask part",
            json!({"type": "subtask", "prompt": "p", "description": "d", "agent": "explore"}),
            Reason::UnsupportedFormat,
        ),
        (
            "a tool part in a user message",
            tool_part(T0, 1),
            Reason::UnsupportedFormat,
        ),
        (
            "a type nobody knows",
            json!({"type": "hologram"}),
            Reason::UnsupportedFormat,
        ),
        (
            "a synthetic that is a string",
            json!({"type": "text", "text": "x", "synthetic": "yes"}),
            Reason::MalformedRecord,
        ),
    ] {
        let sandbox = Sandbox::bare();
        construct_turns(&sandbox, &[vec![text_part("a real prompt")], vec![part]]);
        let f = facts(&sandbox, TP);
        assert_eq!(
            f.turns.fact,
            Fact::Unknown(reason),
            "{label}: never a narrowed count"
        );
        assert_eq!(f.ownership_miss, None, "{label}");
        assert_eq!(
            f.input,
            exact_tokens(1000, FactSource::SessionRow),
            "{label}: only the turns are unknown"
        );
    }
}

/// A constructor of one user-message part.
type PartBuilder = fn() -> Value;

/// F-1 (the operator's ruling R6, class: **provenance is proved or unknown**): a `synthetic` that is
/// *present* and not a boolean — `null` included — is a malformed record on every part kind that can
/// carry it, and it beats every other classification of the message (Rule Ot item 1 comes first: a
/// `compaction` part, an unknown type and a real prompt beside it do not matter). `null` is **not**
/// "absent": it used to read as a prompt (exact 1) beside `text`, `file` and `agent` and as a clean
/// `compaction` (exact 0), both counts opencode never recorded. A boolean in either state, or no
/// `synthetic` at all, is still proved.
#[test]
fn a1_a_present_non_boolean_synthetic_is_malformed_whatever_the_part_kind() {
    let with = |part: Value, value: &Value| -> Value {
        let mut part = part;
        part["synthetic"] = value.clone();
        part
    };
    // Controls (first, so they run against today's code too): booleans and an absent `synthetic`
    // are proved — with the base prompt and a real prompt, a real part is the third turn, a
    // generated one is none.
    for (label, parts, turns) in [
        (
            "synthetic false",
            vec![with(text_part("x"), &json!(false))],
            3,
        ),
        ("synthetic absent", vec![text_part("x")], 3),
        (
            "synthetic true",
            vec![with(text_part("x"), &json!(true))],
            2,
        ),
    ] {
        let sandbox = Sandbox::bare();
        construct_turns(&sandbox, &[vec![text_part("a real prompt")], parts]);
        assert_eq!(
            facts(&sandbox, TP).turns.fact,
            Fact::Exact(turns),
            "control: {label}"
        );
    }

    let kinds: [(&str, PartBuilder); 4] = [
        ("text", || text_part("x")),
        ("file", file_part),
        ("agent", agent_part),
        (
            "compaction",
            || json!({"type": "compaction", "auto": false}),
        ),
    ];
    let values = [
        ("null", Value::Null),
        ("a number", json!(1)),
        ("zero", json!(0)),
        ("a string", json!("true")),
        ("an array", json!([])),
        ("an object", json!({})),
    ];
    for (kind, build) in kinds {
        for (label, value) in &values {
            // The malformed part alone, and beside a real prompt in the same message and in a
            // message of its own: the whole fact is unknown, never a count of the others.
            for (arrangement, messages) in [
                ("alone", vec![vec![with(build(), value)]]),
                (
                    "beside a real text part",
                    vec![vec![text_part("a real prompt"), with(build(), value)]],
                ),
                (
                    "in a later message after a real prompt",
                    vec![vec![text_part("a real prompt")], vec![with(build(), value)]],
                ),
                (
                    "beside a part of an unknown type (item 1 before item 2)",
                    vec![vec![json!({"type": "hologram"}), with(build(), value)]],
                ),
                (
                    "beside a compaction part (item 1 before item 3)",
                    vec![vec![
                        json!({"type": "compaction", "auto": false}),
                        with(build(), value),
                    ]],
                ),
            ] {
                let sandbox = Sandbox::bare();
                construct_turns(&sandbox, &messages);
                let f = facts(&sandbox, TP);
                assert_eq!(
                    f.turns.fact,
                    Fact::Unknown(Reason::MalformedRecord),
                    "a {kind} part whose synthetic is {label}, {arrangement}"
                );
                assert_eq!(f.ownership_miss, None, "{kind}/{label}/{arrangement}");
                assert_eq!(
                    f.input,
                    exact_tokens(1000, FactSource::SessionRow),
                    "{kind}/{label}/{arrangement}: only the turns are unknown"
                );
            }
        }
    }

    // An unknown-type part carries the same rule: `synthetic: null` there is malformed, not
    // unsupported, because item 1 reads every part before item 2 classifies it.
    let sandbox = Sandbox::bare();
    construct_turns(
        &sandbox,
        &[vec![with(json!({"type": "hologram"}), &Value::Null)]],
    );
    assert_eq!(
        facts(&sandbox, TP).turns.fact,
        Fact::Unknown(Reason::MalformedRecord),
        "an unknown type whose synthetic is null"
    );
}

// ================================================================================================
// A2 (L2.2) — a mutable read-only store
// ================================================================================================

/// Rows change, appear and disappear without their `time_updated` moving (M7). One reader, so no
/// cursor of its could hide a change: each mutation is the next read's, and a deleted session row
/// is `not recorded`.
#[test]
fn a2_insert_update_and_delete_at_equal_timestamps_are_each_observed() {
    let sandbox = Sandbox::new();
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    let first = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_eq!(first.facts.output.fact, Fact::Exact(tokens(532)));
    let conn = sandbox.writer();

    // An update of the session row at an unchanged stamp.
    conn.execute(
        "UPDATE session SET tokens_output = 600 WHERE id = ?1",
        [LOCAL],
    )
    .unwrap();
    let now = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_eq!(now.facts.output.fact, Fact::Exact(tokens(600)));
    assert_eq!(
        now.generation, first.generation,
        "a row change keeps the generation"
    );

    // An update of a part's data at an unchanged stamp: the first tool now ran 1073 ms.
    edit(&conn, "part", LOCAL_TOOL_1, |data| {
        let start = data["state"]["time"]["start"].as_i64().unwrap();
        data["state"]["time"]["end"] = json!(start + 1073);
    });
    let now = read_in(&mut reader, LOCAL, &work).unwrap().0;
    // 139 ms on the cut, the first tool's 73 ms now 1073 ms.
    assert_eq!(
        now.facts.tool_time.busy.fact,
        Fact::Exact(Span::from_millis(1139))
    );

    // An insert (constructed): one more completed tool of 50 ms.
    insert_part(
        &conn,
        "prt_zzzinsertedtool",
        LOCAL_A5,
        LOCAL,
        1_769_816_060_000,
        &tool_part(1_769_816_060_000, 50),
    );
    let now = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_eq!(now.facts.tool_calls.fact, Fact::Exact(5));
    assert_eq!(
        now.facts.tool_time.busy.fact,
        Fact::Exact(Span::from_millis(1139 + 50))
    );

    // A delete.
    conn.execute("DELETE FROM part WHERE id = 'prt_zzzinsertedtool'", [])
        .unwrap();
    let now = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_eq!(now.facts.tool_calls.fact, Fact::Exact(4));
    assert_eq!(
        now.facts.tool_time.busy.fact,
        Fact::Exact(Span::from_millis(1139))
    );

    // The session row itself deleted.
    conn.execute("DELETE FROM session WHERE id = ?1", [LOCAL])
        .unwrap();
    let error = read_in(&mut reader, LOCAL, &work).unwrap_err();
    assert_eq!(error, LedgerReadError::Absent);
    assert_eq!(error.reason(), Reason::NotRecorded);
}

/// A revert (constructed: ABSENT from the cut) narrows the active conversation to the messages
/// before `revert.messageID`: turns, context and model follow it; the Session-owned totals and
/// tool calls do not. A partial revert leaves context and model unknown; a revert that is not JSON
/// is malformed; clearing it restores the whole conversation.
#[test]
fn a2_a_revert_moves_turns_and_context_and_keeps_the_totals() {
    let sandbox = Sandbox::new();
    let conn = sandbox.writer();
    let revert = |value: Option<String>| {
        conn.execute(
            "UPDATE session SET revert = ?1 WHERE id = ?2",
            params![value, LOCAL],
        )
        .unwrap();
    };

    revert(Some(json!({"messageID": LOCAL_A3}).to_string()));
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.turns.fact, Fact::Exact(1));
    assert_eq!(
        f.context_used,
        exact_tokens(6552, FactSource::LatestRequest),
        "the latest step before the revert point: the second assistant message's"
    );
    assert_eq!(f.model.fact, model("local", "LOCAL"));
    assert_eq!(f.input, exact_tokens(34_789, FactSource::SessionRow));
    assert_eq!(f.tool_calls.fact, Fact::Exact(4));

    revert(Some(json!({"messageID": LOCAL_USER}).to_string()));
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.turns.fact, Fact::Exact(0));
    assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(f.model.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(f.output, exact_tokens(532, FactSource::SessionRow));

    revert(Some(
        json!({"messageID": LOCAL_A3, "partID": "prt_c1141d50a001RCGsaeEPBaJOAr"}).to_string(),
    ));
    let f = facts(&sandbox, LOCAL);
    assert_eq!(
        f.context_used.fact,
        Fact::Unknown(Reason::UnsupportedFormat)
    );
    assert_eq!(f.model.fact, Fact::Unknown(Reason::UnsupportedFormat));

    revert(Some("not json".to_owned()));
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.turns.fact, Fact::Unknown(Reason::MalformedRecord));
    assert_eq!(f.input, exact_tokens(34_789, FactSource::SessionRow));

    revert(None);
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.turns.fact, Fact::Exact(1));
    assert_eq!(
        f.context_used,
        exact_tokens(7486, FactSource::LatestRequest)
    );
}

/// Only committed state is ever observed: a commit through the WAL is read before any
/// checkpoint; an open write transaction and a rolled-back one are invisible, and neither makes
/// the reader wait.
#[test]
fn a2_only_committed_state_is_observed_through_wal_and_rollback() {
    let sandbox = Sandbox::new();
    let conn = sandbox.writer();
    let mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    conn.execute_batch("PRAGMA wal_autocheckpoint = 0").unwrap();
    let mut reader = sandbox.reader();
    let work = sandbox.work();

    conn.execute(
        "UPDATE session SET tokens_output = 700 WHERE id = ?1",
        [LOCAL],
    )
    .unwrap();
    let wal = sandbox.data_dir().join("opencode.db-wal");
    assert!(
        fs::metadata(&wal).unwrap().len() > 0,
        "the commit is in the WAL"
    );
    let f = read_in(&mut reader, LOCAL, &work).unwrap().0.facts;
    assert_eq!(f.output.fact, Fact::Exact(tokens(700)));

    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn.execute(
        "UPDATE session SET tokens_output = 800 WHERE id = ?1",
        [LOCAL],
    )
    .unwrap();
    let f = read_in(&mut reader, LOCAL, &work).unwrap().0.facts;
    assert_eq!(
        f.output.fact,
        Fact::Exact(tokens(700)),
        "an open transaction is invisible"
    );
    conn.execute_batch("ROLLBACK").unwrap();
    let f = read_in(&mut reader, LOCAL, &work).unwrap().0.facts;
    assert_eq!(
        f.output.fact,
        Fact::Exact(tokens(700)),
        "a rolled-back one too"
    );

    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    conn.execute(
        "UPDATE session SET tokens_output = 900 WHERE id = ?1",
        [LOCAL],
    )
    .unwrap();
    conn.execute_batch("COMMIT").unwrap();
    let f = read_in(&mut reader, LOCAL, &work).unwrap().0.facts;
    assert_eq!(f.output.fact, Fact::Exact(tokens(900)));
}

/// A writer holding the lock (rollback journal, as the cut is): the read is `unreadable source`,
/// retriable, **at once** — rusqlite's default busy handler would wait five seconds — and the
/// next read after the commit succeeds.
#[test]
fn a2_a_locked_database_is_retriable_at_once_never_a_wait() {
    let sandbox = Sandbox::new();
    let conn = sandbox.writer();
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "delete", "the cut keeps a rollback journal");
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    read_in(&mut reader, LOCAL, &work).unwrap();

    conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
    conn.execute(
        "UPDATE session SET tokens_output = 610 WHERE id = ?1",
        [LOCAL],
    )
    .unwrap();
    let began = Instant::now();
    let error = read_in(&mut reader, LOCAL, &work).unwrap_err();
    let waited = began.elapsed();
    assert_eq!(
        error,
        LedgerReadError::Unreadable {
            retry: Retry::Retriable
        }
    );
    assert_eq!(error.reason(), Reason::UnreadableSource);
    // Under the 5 s rusqlite's default busy handler would wait, with room to spare for a loaded
    // machine.
    assert!(
        waited < Duration::from_secs(4),
        "a locked database is answered at once, not after a busy wait: {waited:?}"
    );
    conn.execute_batch("COMMIT").unwrap();
    let f = read_in(&mut reader, LOCAL, &work).unwrap().0.facts;
    assert_eq!(f.output.fact, Fact::Exact(tokens(610)));
}

/// A schema the reader does not know — a missing table, a renamed column — is `unsupported
/// format`, never a guess and never a Catalog loss. A file that is not a database is unreadable,
/// and repeating the read of the same bytes cannot help.
#[test]
fn a2_an_unknown_schema_is_unsupported_format() {
    let sandbox = Sandbox::new();
    sandbox
        .writer()
        .execute_batch("ALTER TABLE part RENAME COLUMN data TO body")
        .unwrap();
    let error = read(&sandbox, LOCAL).unwrap_err();
    assert!(
        matches!(error, LedgerReadError::Unsupported { .. }),
        "got {error:?}"
    );
    assert!(sandbox.catalog_lists(LOCAL));

    let sandbox = Sandbox::new();
    sandbox.writer().execute_batch("DROP TABLE part").unwrap();
    let error = read(&sandbox, LOCAL).unwrap_err();
    assert!(
        matches!(error, LedgerReadError::Unsupported { .. }),
        "got {error:?}"
    );
    assert!(sandbox.catalog_lists(LOCAL));

    let sandbox = Sandbox::bare();
    fs::write(sandbox.db(), vec![0x5a_u8; 8192]).unwrap();
    let error = read(&sandbox, LOCAL).unwrap_err();
    assert_eq!(
        error,
        LedgerReadError::Unreadable {
            retry: Retry::Terminal
        }
    );
}

/// A replacement — another file renamed over the database, even with identical bytes — is a new
/// generation, read whole: its facts, never the old file's.
#[test]
fn a2_a_replacement_is_a_new_generation() {
    let sandbox = Sandbox::new();
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    let first = read_in(&mut reader, LOCAL, &work).unwrap().0;

    let staged = sandbox.data_dir().join("opencode.db.staged");
    fs::copy(sandbox.db(), &staged).unwrap();
    fs::rename(&staged, sandbox.db()).unwrap();
    let same = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_ne!(
        same.generation, first.generation,
        "a new file is a new generation"
    );
    assert_eq!(
        same.facts, first.facts,
        "with identical bytes, identical facts"
    );

    fs::copy(sandbox.db(), &staged).unwrap();
    Connection::open(&staged)
        .unwrap()
        .execute(
            "UPDATE session SET tokens_output = 999 WHERE id = ?1",
            [LOCAL],
        )
        .unwrap();
    fs::rename(&staged, sandbox.db()).unwrap();
    let replaced = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_ne!(replaced.generation, same.generation);
    assert_eq!(replaced.facts.output.fact, Fact::Exact(tokens(999)));
}

/// D6: a replacement **while a build is under way** — the path is renamed over by another database
/// holding the same Session with different rows, after the build has taken three steps on the old
/// file's retained connection (SQLite 3.46.1 keeps reading the old file there and `data_version`
/// does not move). Only the replacement's own complete reading is published, as a new generation;
/// nothing of the old file's 24 pairs appears. Constructed.
#[cfg(target_os = "linux")]
#[test]
fn a2_a_replacement_between_steps_publishes_only_the_replacements_reading() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_big(&sandbox, 24, 80 * 1024);
    let work = sandbox.work();
    let budget = 128 * 1024;
    let mut reader = sandbox.reader();
    let old = build_at(&mut reader, BIG, &work, budget).outcome.unwrap();
    assert_big_facts(&old.facts, 24);

    let request = request_with(BIG, &work, budget);
    for _ in 0..3 {
        assert!(matches!(
            reader.read(&request).unwrap(),
            LedgerStep::InProgress { .. }
        ));
    }
    let other = Sandbox::bare();
    construct_big(&other, 12, 80 * 1024);
    let staged = sandbox.data_dir().join("opencode.db.staged");
    fs::copy(other.db(), &staged).unwrap();
    fs::rename(&staged, sandbox.db()).unwrap();

    let mut steps_after = 0;
    let published = loop {
        steps_after += 1;
        assert!(steps_after < 1000, "the build never settled");
        match reader.read(&request).unwrap() {
            LedgerStep::Complete { reading, .. } => break composed(*reading),
            LedgerStep::InProgress { .. } => {}
        }
    };
    assert_big_facts(&published.facts, 12);
    assert_eq!(
        published.facts.tool_calls,
        Sourced::new(Fact::Exact(12), FactSource::ToolParts),
        "the replacement's rows, none of the old file's"
    );
    assert_ne!(
        published.generation, old.generation,
        "a replacement is a new generation"
    );
    let fresh = build_at(&mut sandbox.reader(), BIG, &work, u64::MAX)
        .outcome
        .unwrap();
    assert_eq!(
        format!("{:?}", published.facts),
        format!("{:?}", fresh.facts),
        "the replacement, whole"
    );
}

fn directory_listing(dir: &Path) -> Vec<(String, u64)> {
    let mut names: Vec<(String, u64)> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.metadata().unwrap().len(),
            )
        })
        .collect();
    names.sort();
    names
}

fn schema_version(db: &Path) -> i64 {
    Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap()
        .query_row("PRAGMA schema_version", [], |row| row.get(0))
        .unwrap()
}

/// Reading writes nothing: not a byte of the database or its WAL, not its schema, no new file —
/// with a rollback journal and with a WAL holding uncheckpointed commits and a live writer. Under a
/// WAL, SQLite's own `-shm` coordination file is permitted (ADR-0049's 2026-10-29 ruling): the
/// assertions are on the database's and the WAL's bytes, never on the absence of an `-shm`.
#[test]
fn a2_reading_writes_nothing_to_the_database_or_its_schema() {
    let all = [LOCAL, DEEPSEEK, GLM, SOL, CUSTOM, APIERR];

    let sandbox = Sandbox::new();
    let bytes = fs::read(sandbox.db()).unwrap();
    let listing = directory_listing(&sandbox.data_dir());
    let version = schema_version(&sandbox.db());
    let mut reader = sandbox.reader();
    for _ in 0..3 {
        for session in all {
            read_in(&mut reader, session, &sandbox.work()).unwrap();
        }
    }
    assert_eq!(
        fs::read(sandbox.db()).unwrap(),
        bytes,
        "the database's bytes"
    );
    assert_eq!(
        directory_listing(&sandbox.data_dir()),
        listing,
        "no file made or grown"
    );
    assert_eq!(schema_version(&sandbox.db()), version, "the schema");

    let sandbox = Sandbox::new();
    let writer = sandbox.writer();
    writer
        .query_row("PRAGMA journal_mode = WAL", [], |row| {
            row.get::<_, String>(0)
        })
        .unwrap();
    writer
        .execute_batch("PRAGMA wal_autocheckpoint = 0")
        .unwrap();
    writer
        .execute(
            "UPDATE session SET tokens_output = 701 WHERE id = ?1",
            [LOCAL],
        )
        .unwrap();
    let wal = sandbox.data_dir().join("opencode.db-wal");
    let (db_bytes, wal_bytes) = (fs::read(sandbox.db()).unwrap(), fs::read(&wal).unwrap());
    let mut reader = sandbox.reader();
    for session in all {
        read_in(&mut reader, session, &sandbox.work()).unwrap();
    }
    assert_eq!(
        fs::read(sandbox.db()).unwrap(),
        db_bytes,
        "the database's bytes under WAL"
    );
    assert_eq!(
        fs::read(&wal).unwrap(),
        wal_bytes,
        "the WAL's bytes: no checkpoint"
    );
    drop(writer);
}

/// The plan of one statement over `conn`, every row's detail (parameters bound `NULL`: the plan
/// does not depend on their values).
fn plan(conn: &Connection, sql: &str) -> Vec<String> {
    let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let nulls: Vec<rusqlite::types::Value> = (0..statement.parameter_count())
        .map(|_| rusqlite::types::Value::Null)
        .collect();
    statement
        .query_map(rusqlite::params_from_iter(nulls), |row| {
            row.get::<_, String>(3)
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The **native-plan evidence**: every statement the reader prepares searches an index on the
/// native DDL — none scans `session`, `message` or `part`, none sorts — the two page statements
/// range over their keyset cursor, and each plan is recorded in this test's output. It is not the
/// proof the production path does not scan: that is measured on the real call below.
#[test]
fn a2_every_statement_searches_an_index_and_its_plan_is_recorded() {
    let sandbox = Sandbox::new();
    let conn = Connection::open_with_flags(sandbox.db(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let version: String = conn
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .unwrap();
    println!("opencode ledger query plans, SQLite {version}, native opencode 1.18.29 DDL:");
    let expected = [
        "sqlite_autoindex_session_1",
        "session_parent_idx",
        "message_session_time_created_id_idx",
        "event_aggregate_type_seq_idx",
        "part_session_idx",
    ];
    for (sql, index) in LEDGER_QUERIES.iter().zip(expected) {
        let rows = plan(&conn, sql);
        println!("  {sql}");
        for row in &rows {
            println!("    {row}");
        }
        assert!(
            rows.iter()
                .any(|row| row.starts_with("SEARCH") && row.contains(index)),
            "{sql} must SEARCH {index}: {rows:?}"
        );
        for table in ["session", "message", "event", "part"] {
            assert!(
                !rows
                    .iter()
                    .any(|row| row.starts_with(&format!("SCAN {table}"))),
                "{sql} scans {table}: {rows:?}"
            );
        }
        assert!(
            !rows.iter().any(|row| row.contains("TEMP B-TREE")),
            "{sql} sorts the Session's whole set on every page: {rows:?}"
        );
    }
    assert!(
        plan(&conn, LEDGER_QUERIES[2])
            .iter()
            .any(|row| row.contains("(time_created,id)>")),
        "the message page ranges over its keyset cursor"
    );
    assert!(
        plan(&conn, LEDGER_QUERIES[3])
            .iter()
            .any(|row| row.contains("seq>")),
        "the event page ranges over its seq cursor"
    );
    assert!(
        plan(&conn, LEDGER_QUERIES[4])
            .iter()
            .any(|row| row.contains("rowid>")),
        "the part page ranges over its rowid cursor"
    );
}

/// `db_with_local(sandbox, n)`: at `sandbox.db()` the native DDL with LOCAL's own rows (copied from
/// the cut) beneath `n` constructed other Sessions of 25 messages × 4 parts of ≈ 400 bytes each.
fn db_with_local(sandbox: &Sandbox, others: usize) {
    let source = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    let conn = native_schema_db(sandbox);
    conn.execute_batch("BEGIN").unwrap();
    let filler = "x".repeat(400);
    for s in 0..others {
        let session = format!("ses_other{s:05}");
        insert_session_at(&conn, &session, None, 0.01, [100, 10, 0, 0, 0], T0);
        for m in 0..25 {
            let message = format!("msg_other{s:05}{m:03}");
            let created = T0 + 1000 + s as i64 * 1000 + i64::from(m);
            insert_message(
                &conn,
                &message,
                &session,
                created,
                &json!({"role": "assistant", "providerID": "openai", "modelID": "gpt-6-sol",
                        "time": {"created": created, "completed": created + 1}, "pad": filler}),
            );
            for p in 0..4 {
                insert_part(
                    &conn,
                    &format!("prt_other{s:05}{m:03}{p}"),
                    &message,
                    &session,
                    created,
                    &json!({"type": "text", "text": filler}),
                );
            }
        }
    }
    conn.execute_batch("COMMIT").unwrap();
    // LOCAL's native rows, copied from the cut (ATTACH is refused inside a transaction).
    conn.execute_batch(&format!(
        "ATTACH DATABASE '{}' AS native",
        source.db().to_string_lossy()
    ))
    .unwrap();
    for (table, column) in [
        ("session", "id"),
        ("message", "session_id"),
        ("part", "session_id"),
        ("event", "aggregate_id"),
        ("event_sequence", "aggregate_id"),
    ] {
        conn.execute(
            &format!("INSERT INTO main.{table} SELECT * FROM native.{table} WHERE {column} = ?1"),
            [LOCAL],
        )
        .unwrap();
    }
    conn.execute_batch("DETACH DATABASE native").unwrap();
}

/// The deliberately wrong implementation the instrument must catch: read **every** Session's
/// `message` and `part` rows, filter in Rust, and count only the retained rows' bytes — a reader
/// whose self-reported coverage would look exactly like LOCAL's own.
#[cfg(target_os = "linux")]
fn whole_history_scan(db: &Path, session: &str) -> u64 {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut kept = 0;
    for sql in [
        "SELECT session_id, data FROM message",
        "SELECT session_id, data FROM part",
    ] {
        let mut statement = conn.prepare(sql).unwrap();
        let mut rows = statement.query([]).unwrap();
        while let Some(row) = rows.next().unwrap() {
            let owner: String = row.get(0).unwrap();
            let data: String = row.get(1).unwrap();
            if owner == session {
                kept += data.len() as u64;
            }
        }
    }
    kept
}

/// A large history of other Sessions (constructed: 400 Sessions × 25 messages × 4 parts on the
/// native DDL, ≈ 20 MB, beside LOCAL's native rows) is never read — **measured on the real call**:
/// the bytes this thread's `read`/`pread` returned during the reader's `read` of LOCAL are what the
/// same read costs over a database holding LOCAL alone, plus 256 KiB of index pages. The negative
/// control runs the whole-history implementation through the same instrument and must read many
/// times more, so a reader that scanned everything and counted only what it kept would fail here.
#[cfg(target_os = "linux")]
#[test]
fn a2_a_large_history_of_other_sessions_is_never_read() {
    let only = Sandbox::new();
    db_with_local(&only, 0);
    let large = Sandbox::new();
    db_with_local(&large, 400);
    let size = fs::metadata(large.db()).unwrap().len();
    assert!(size > 15_000_000, "the large fixture is {size} bytes");

    let read_io = |sandbox: &Sandbox| {
        let mut reader = sandbox.reader();
        let build = build_at(&mut reader, LOCAL, &sandbox.work(), LEDGER_CHUNK_BYTES);
        let io: u64 = build.steps.iter().map(|step| step.1).sum();
        (io, build.outcome.unwrap())
    };
    let (io_only, reading_only) = read_io(&only);
    let (io_large, reading_large) = read_io(&large);
    println!("rchar: LOCAL alone {io_only}, beside 400 other Sessions {io_large} (file {size})");
    assert_eq!(reading_large.facts.tool_calls.fact, Fact::Exact(4));
    assert_eq!(
        (reading_large.coverage.lines, reading_large.coverage.bytes),
        (reading_only.coverage.lines, reading_only.coverage.bytes),
        "the same rows"
    );
    let bound = io_only + 256 * 1024;
    assert!(
        io_large <= bound,
        "reading LOCAL read {io_large} bytes beside the history and {io_only} without it \
         (bound {bound}): the history of other Sessions was read"
    );

    let (kept, io_scan) = measured(|| whole_history_scan(&large.db(), LOCAL));
    println!("negative control: a whole-history scan kept {kept} bytes and read {io_scan}");
    assert!(kept > 0);
    assert!(
        io_scan > 8 * bound,
        "negative control: the instrument must see a whole-history scan ({io_scan} bytes read, \
         bound {bound})"
    );
}

/// The oracle for [`construct_big`]'s Session of `pairs` pairs, written from the construction (not
/// from the reader): the facts a complete build must publish.
fn assert_big_facts(f: &LedgerFacts, pairs: u64) {
    assert_eq!(f.input, exact_tokens(1000 * pairs, FactSource::SessionRow));
    assert_eq!(f.output, exact_tokens(10 * pairs, FactSource::SessionRow));
    assert_eq!(
        f.cost,
        Sourced::new(Fact::Exact(usd(0.5 * pairs as f64)), FactSource::SessionRow)
    );
    assert_eq!(
        f.turns,
        Sourced::new(Fact::Exact(pairs), FactSource::MessageRows)
    );
    assert_eq!(
        f.tool_calls,
        Sourced::new(Fact::Exact(pairs), FactSource::ToolParts)
    );
    assert_eq!(
        f.tool_time.busy,
        TimeComponent::new(
            Fact::Exact(Span::from_millis(100 * pairs)),
            FactSource::ToolParts
        )
    );
    assert_eq!(
        f.tool_time.wall,
        TimeComponent::new(
            Fact::Exact(Span::from_millis(100 * pairs)),
            FactSource::ToolParts
        ),
        "the tools never overlap: wall = busy"
    );
    // Each prompt is answered 510 ms later (`created` → `completed`) and the pairs are 1 s apart:
    // the turns' union is 510 ms per pair.
    assert_eq!(
        f.turn_time.wall,
        TimeComponent::new(
            Fact::Exact(Span::from_millis(510 * pairs)),
            FactSource::MessageRows
        )
    );
    assert_eq!(
        f.context_used,
        exact_tokens(1000, FactSource::LatestRequest)
    );
    assert_eq!(f.model.fact, model("openai", "gpt-6-sol"));
}

/// A large selected Session (constructed: 100 prompts and answers, each answer with an 80 KiB tool
/// output, ≈ 8 MiB of rows) is built in bounded steps (D1): at a 128 KiB budget every step costs at
/// most its budget plus one row — by the reader's own `ReadCost` **and** by the bytes the kernel
/// returned to this thread — the build answers `InProgress` until its last step, and the one
/// `Complete` equals both the one-step read at an unbounded budget and the oracle.
#[cfg(target_os = "linux")]
#[test]
fn a2_a_large_session_is_built_in_bounded_steps() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_big(&sandbox, 100, 80 * 1024);
    let size = fs::metadata(sandbox.db()).unwrap().len();
    assert!(size > 8_000_000, "the big fixture is {size} bytes");
    let largest = largest_row(&sandbox, BIG);
    let budget = 128 * 1024;

    let build = build_at(&mut sandbox.reader(), BIG, &sandbox.work(), budget);
    println!(
        "{} steps; the largest row is {largest} bytes; per-step rchar max {}",
        build.steps.len(),
        build.steps.iter().map(|s| s.1).max().unwrap()
    );
    assert!(
        build.in_progress >= 20,
        "{} InProgress steps for ≈ 8 MiB at a {budget}-byte budget",
        build.in_progress
    );
    assert_eq!(
        build.steps.len(),
        build.in_progress + 1,
        "one Complete, last"
    );
    for (i, (cost, io)) in build.steps.iter().enumerate() {
        assert!(
            cost.content_bytes <= budget + largest,
            "step {i} reported {} content bytes (budget {budget}, largest row {largest})",
            cost.content_bytes
        );
        assert!(
            *io <= 2 * (budget + largest) + 64 * 1024,
            "step {i} read {io} bytes from disk (budget {budget}, largest row {largest})"
        );
    }
    let chunked = build.outcome.unwrap();
    assert_big_facts(&chunked.facts, 100);
    assert_eq!(chunked.coverage.lines, 1 + 200 + 200 + 300);

    let whole = build_at(&mut sandbox.reader(), BIG, &sandbox.work(), u64::MAX);
    assert_eq!(whole.steps.len(), 1, "an unbounded budget is one step");
    assert_eq!(
        format!("{:?}", chunked.facts),
        format!("{:?}", whole.outcome.unwrap().facts),
        "the chunked build equals the one-step read"
    );
}

/// Another connection commits between two steps of a build: the build restarts in a fresh snapshot
/// and publishes the post-commit database whole — never old rows from before the commit beside new
/// ones. (Constructed: 24 pairs of 80 KiB outputs; after three steps the first tool part is
/// rewritten to 2000 ms at an unchanged `time_updated` and the last tool part deleted.)
#[cfg(target_os = "linux")]
#[test]
fn a2_a_commit_between_steps_restarts_the_build_and_never_mixes() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_big(&sandbox, 24, 80 * 1024);
    let work = sandbox.work();
    let budget = 128 * 1024;
    let whole = build_at(&mut sandbox.reader(), BIG, &work, budget);
    let whole_steps = whole.steps.len();
    assert!(whole_steps > 6, "{whole_steps} steps");
    let before = whole.outcome.unwrap();
    assert_eq!(before.facts.tool_calls.fact, Fact::Exact(24));

    let mut reader = sandbox.reader();
    let request = request_with(BIG, &work, budget);
    for _ in 0..3 {
        assert!(matches!(
            reader.read(&request).unwrap(),
            LedgerStep::InProgress { .. }
        ));
    }
    let writer = sandbox.writer();
    edit(&writer, "part", &big_tool(0), |data| {
        data["state"]["time"]["end"] = json!(T0 + 1000 + 20 + 2000);
    });
    writer
        .execute("DELETE FROM part WHERE id = ?1", [big_tool(23)])
        .unwrap();

    let mut steps_after = 0;
    let published = loop {
        steps_after += 1;
        assert!(steps_after < 1000, "the build never settled");
        match reader.read(&request).unwrap() {
            LedgerStep::Complete { reading, .. } => break composed(*reading),
            LedgerStep::InProgress { .. } => {}
        }
    };
    assert_eq!(
        published.facts.tool_calls,
        Sourced::new(Fact::Exact(23), FactSource::ToolParts)
    );
    assert_eq!(
        published.facts.tool_time.busy,
        TimeComponent::new(
            Fact::Exact(Span::from_millis(22 * 100 + 2000)),
            FactSource::ToolParts
        ),
        "the rewritten first tool part and the deleted last one, both"
    );
    let fresh = build_at(&mut sandbox.reader(), BIG, &work, u64::MAX)
        .outcome
        .unwrap();
    assert_eq!(
        format!("{:?}", published.facts),
        format!("{:?}", fresh.facts),
        "the post-commit database, whole"
    );
    assert!(
        steps_after + 1 >= whole_steps,
        "the build took {steps_after} more steps after the commit; a whole build takes \
         {whole_steps}: it did not start over"
    );
}

/// A database another connection changes between **every** step never publishes a mixture: the
/// build ends `unreadable source`, retriable, and a read after the writer stops completes.
#[cfg(target_os = "linux")]
#[test]
fn a2_a_database_that_keeps_changing_is_retriable_never_a_mixture() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_big(&sandbox, 24, 80 * 1024);
    let work = sandbox.work();
    let request = request_with(BIG, &work, 128 * 1024);
    let mut reader = sandbox.reader();
    let writer = sandbox.writer();
    let mut commits = 0_i64;
    let error = loop {
        match reader.read(&request) {
            Ok(LedgerStep::Complete { .. }) => {
                panic!("a database that changed under every step was published")
            }
            Ok(LedgerStep::InProgress { .. }) => {}
            Err(error) => break error,
        }
        commits += 1;
        assert!(commits < 500, "the reader never gave up");
        edit(&writer, "part", &big_tool(0), |data| {
            data["state"]["time"]["end"] = json!(T0 + 1000 + 20 + 100 + commits);
        });
    };
    assert_eq!(
        error,
        LedgerReadError::Unreadable {
            retry: Retry::Retriable
        }
    );
    let settled = build_at(&mut reader, BIG, &work, 128 * 1024)
        .outcome
        .unwrap();
    assert_eq!(
        settled.facts.tool_time.busy.fact,
        Fact::Exact(Span::from_millis(23 * 100 + 100 + commits as u64)),
        "the last committed state, whole"
    );
}

/// A FIFO where a source should be is refused without parking the reader (D1): at the database
/// (`unreadable source`, terminal), at a config layer and at the catalog cache (each a
/// `window unavailable` naming it); a sparse 1 GiB catalog or config is refused from its length,
/// unread (the kernel returned this thread under 2 MiB).
#[cfg(target_os = "linux")]
#[test]
fn a2_a_nonregular_source_is_refused_without_blocking() {
    let sandbox = Sandbox::bare();
    mkfifo(&sandbox.db());
    let roots = sandbox.roots();
    let work = sandbox.work();
    let answer = answers_within_10s("a FIFO as the database", move || {
        read_in(&mut OpencodeLedgerReader::new(roots), LOCAL, &work).map(|(reading, _)| reading)
    });
    assert_eq!(
        answer.err(),
        Some(LedgerReadError::Unreadable {
            retry: Retry::Terminal
        })
    );

    // The window of `session`, and the bytes the reading thread itself read (measured there: the
    // reader runs on the spawned thread, not on this one).
    let window_in_thread = |sandbox: &Sandbox, session: &'static str| {
        let roots = sandbox.roots();
        let work = sandbox.work();
        answers_within_10s("a FIFO as a side file", move || {
            let (reading, io) = measured(|| {
                read_in(&mut OpencodeLedgerReader::new(roots), session, &work)
                    .unwrap()
                    .0
            });
            ((reading.facts.window.fact, reading.facts.window_miss), io)
        })
    };
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.catalog()).unwrap();
    mkfifo(&sandbox.catalog());
    assert_eq!(
        window_in_thread(&sandbox, SOL).0,
        unavailable(WindowMiss::CatalogUnreadable(label(&sandbox.catalog())))
    );

    let sandbox = Sandbox::new();
    let fifo = sandbox.config_dir().join("opencode.json");
    mkfifo(&fifo);
    assert_eq!(
        window_in_thread(&sandbox, LOCAL).0,
        unavailable(WindowMiss::ConfigUnreadable(label(&fifo)))
    );

    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.catalog()).unwrap();
    let sparse = fs::File::create(sandbox.catalog()).unwrap();
    sparse.set_len(1 << 30).unwrap();
    let (answer, io) = window_in_thread(&sandbox, SOL);
    assert_eq!(
        answer,
        unavailable(WindowMiss::CatalogUnreadable(label(&sandbox.catalog())))
    );
    assert!(
        io < 2 << 20,
        "a sparse 1 GiB catalog cost {io} bytes of reads"
    );

    let sandbox = Sandbox::new();
    let config = sandbox.config_dir().join("opencode.json");
    let sparse = fs::File::create(&config).unwrap();
    sparse.set_len(1 << 30).unwrap();
    let (answer, io) = window_in_thread(&sandbox, LOCAL);
    assert_eq!(
        answer,
        unavailable(WindowMiss::ConfigUnreadable(label(&config)))
    );
    assert!(
        io < 2 << 20,
        "a sparse 1 GiB config cost {io} bytes of reads"
    );
}

/// A models.dev-shaped catalog of ≈ 3 MiB (constructed: `openai`/`gpt-6-sol` with `context`, and
/// 3000 filler models of ≈ 1 KiB each).
fn big_catalog(context: u64) -> String {
    let mut models = serde_json::Map::new();
    models.insert(
        "gpt-6-sol".to_owned(),
        json!({"id": "gpt-6-sol", "limit": {"context": context, "output": 128_000}}),
    );
    let mut catalog = serde_json::Map::new();
    catalog.insert(
        "openai".to_owned(),
        json!({"id": "openai", "models": models}),
    );
    let filler = "y".repeat(1000);
    for n in 0..3000 {
        catalog.insert(
            format!("filler-{n:04}"),
            json!({"id": format!("filler-{n:04}"), "models": {"m": {"id": "m",
                   "description": filler, "limit": {"context": 1000, "output": 10}}}}),
        );
    }
    Value::Object(catalog).to_string()
}

/// A catalog of ≈ 3 MiB is read in budget-sized chunks (256 KiB: every step within its budget plus
/// one row, by `ReadCost` and by the kernel's count), parsed **once**: a second read over an
/// unchanged file costs no catalog bytes, a rewritten file is read again.
#[cfg(target_os = "linux")]
#[test]
fn a2_side_files_are_bounded_and_the_catalog_is_read_in_chunks_and_parsed_once() {
    let sandbox = Sandbox::new();
    write(&sandbox.catalog(), &big_catalog(1_050_000));
    let size = fs::metadata(sandbox.catalog()).unwrap().len();
    assert!(size > 3_000_000, "the catalog is {size} bytes");
    let largest = largest_row(&sandbox, SOL).max(MIN_SIDE_CHUNK_BYTES);
    let budget = 256 * 1024;
    let work = sandbox.work();
    let mut reader = sandbox.reader();

    let first = build_at(&mut reader, SOL, &work, budget);
    assert!(
        first.in_progress >= 8,
        "{} InProgress steps for a {size}-byte catalog at {budget}",
        first.in_progress
    );
    for (i, (cost, io)) in first.steps.iter().enumerate() {
        assert!(
            cost.content_bytes <= budget + largest,
            "step {i}: {} content bytes",
            cost.content_bytes
        );
        assert!(
            *io <= 2 * (budget + largest) + 64 * 1024,
            "step {i} read {io} bytes from disk"
        );
    }
    let f = first.outcome.unwrap().facts;
    assert_eq!(f.window, exact_tokens(1_050_000, FactSource::ModelCatalog));

    let second = build_at(&mut reader, SOL, &work, budget);
    assert_eq!(second.steps.len(), 1, "the parse is reused: one step");
    assert!(
        second.steps[0].0.content_bytes < 64 * 1024 && second.steps[0].1 < 256 * 1024,
        "an unchanged catalog was read again: {:?}",
        second.steps
    );
    assert_eq!(
        second.outcome.unwrap().facts.window,
        exact_tokens(1_050_000, FactSource::ModelCatalog)
    );

    write(&sandbox.catalog(), &big_catalog(777_777));
    let third = build_at(&mut reader, SOL, &work, budget);
    assert!(third.in_progress >= 8, "a rewritten catalog is read again");
    assert_eq!(
        third.outcome.unwrap().facts.window,
        exact_tokens(777_777, FactSource::ModelCatalog)
    );
}

/// A valid JSONC layer of about `bytes` bytes: a comment, trailing commas, filler entries for other
/// models, and `p`/`m`'s `limit.context` last. Constructed.
fn big_config(context: u64, bytes: usize) -> String {
    let mut text = String::from(
        "// constructed: a large but valid JSONC layer\n{\n  \"provider\": {\n    \"filler\": {\n      \"models\": {\n",
    );
    let mut i = 0;
    while text.len() < bytes {
        writeln!(
            text,
            "        \"m{i}\": {{\"name\": \"{}\", \"limit\": {{\"context\": 8000, \"output\": 1,}},}},",
            "x".repeat(900)
        )
        .unwrap();
        i += 1;
    }
    text.push_str("      },\n    },\n    \"p\": {\"models\": {\"m\": {\"limit\": {\"context\": ");
    write!(text, "{context}, \"output\": 1,}},}},}},}},\n  }},\n}}\n").unwrap();
    text
}

/// D1: a legal 900 KiB config layer (under `MAX_CONFIG_BYTES`) is read in budget-sized slices across
/// steps, through the real reader: every step within `budget + max(largest row, MIN_SIDE_CHUNK_BYTES)`
/// by `ReadCost` and by the kernel's own count of the thread's reads. The instrument's negative
/// control: a plain whole-file read of the same file is seen as at least its size.
#[cfg(target_os = "linux")]
#[test]
fn a2_a_large_valid_config_layer_is_read_in_budgeted_slices() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    let layer = sandbox.config_dir().join("opencode.jsonc");
    write(&layer, &big_config(123_456, 900 * 1024));
    let size = fs::metadata(&layer).unwrap().len();
    assert!(
        size > 900_000 && size < 1024 * 1024,
        "the layer is {size} bytes"
    );
    let (_, whole) = measured(|| fs::read(&layer).unwrap());
    assert!(
        whole >= size,
        "the instrument must see a whole-file read ({whole} < {size})"
    );

    let budget = 128 * 1024;
    let largest = largest_row(&sandbox, PM).max(MIN_SIDE_CHUNK_BYTES);
    let build = build_at(&mut sandbox.reader(), PM, &sandbox.work(), budget);
    assert!(
        build.in_progress >= 6,
        "{} InProgress steps for a {size}-byte layer at {budget}",
        build.in_progress
    );
    for (i, (cost, io)) in build.steps.iter().enumerate() {
        assert!(
            cost.content_bytes <= budget + largest,
            "step {i}: {} content bytes",
            cost.content_bytes
        );
        assert!(
            *io <= 2 * (budget + largest) + 64 * 1024,
            "step {i} read {io} bytes from disk"
        );
    }
    let counted: u64 = build.steps.iter().map(|(cost, _)| cost.content_bytes).sum();
    assert!(counted >= size, "the layer's bytes are counted: {counted}");
    assert_eq!(
        build.outcome.unwrap().facts.window,
        exact_tokens(123_456, FactSource::ModelConfig)
    );
}

/// D1: the inline config (`OPENCODE_CONFIG_CONTENT`, already in memory) goes through the same
/// slicer: a 100 KiB layer at a 32 KiB budget takes several steps, each within its bound, and its
/// bytes are counted. Constructed.
#[test]
fn a2_the_inline_config_is_sliced_and_counted_like_a_file() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    let content = big_config(654_321, 100 * 1024);
    let length = content.len() as u64;
    let env = OpencodeConfigEnv {
        content: Some(content),
        ..OpencodeConfigEnv::default()
    };
    let budget = 32 * 1024;
    let largest = largest_row(&sandbox, PM).max(MIN_SIDE_CHUNK_BYTES);
    let build = build_at(&mut sandbox.reader_with(env), PM, &sandbox.work(), budget);
    assert!(
        build.in_progress >= 2,
        "{} InProgress steps for a {length}-byte inline layer at {budget}",
        build.in_progress
    );
    for (i, (cost, _)) in build.steps.iter().enumerate() {
        assert!(
            cost.content_bytes <= budget + largest,
            "step {i}: {} content bytes",
            cost.content_bytes
        );
    }
    let counted: u64 = build.steps.iter().map(|(cost, _)| cost.content_bytes).sum();
    assert!(counted >= length, "the inline layer's bytes are counted");
    assert_eq!(
        build.outcome.unwrap().facts.window,
        exact_tokens(654_321, FactSource::ModelConfig)
    );
}

// ================================================================================================
// A3 (L2.3) — windows and model identity
// ================================================================================================

fn write(path: &Path, text: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, text).unwrap();
}

fn window_of(sandbox: &Sandbox, session: &str) -> (Sourced<Tokens>, Option<WindowMiss>) {
    let f = facts(sandbox, session);
    (f.window, f.window_miss)
}

fn unavailable(miss: WindowMiss) -> (Fact<Tokens>, Option<WindowMiss>) {
    (Fact::Unknown(Reason::WindowUnavailable), Some(miss))
}

/// The config's `limit.context` overrides the catalog for the same full provider/model
/// (constructed `config.json` beside the cut's `opencode.jsonc`): `openai`/`gpt-6-sol` reads the
/// config's 777,777 though the catalog says 1,050,000; `local/LOCAL` reads 262,144 from the cut's
/// own JSONC config (its comment kept); a model only the catalog lists reads the catalog's.
#[test]
fn a3_the_config_window_overrides_the_catalog_by_full_provider_and_model() {
    let sandbox = Sandbox::new();
    assert_eq!(
        window_of(&sandbox, SOL).0,
        exact_tokens(1_050_000, FactSource::ModelCatalog)
    );
    write(
        &sandbox.config_dir().join("config.json"),
        r#"{"provider": {"openai": {"models": {"gpt-6-sol": {"limit": {"context": 777777}}}}}}"#,
    );
    assert_eq!(
        window_of(&sandbox, SOL),
        (exact_tokens(777_777, FactSource::ModelConfig), None)
    );
    assert_eq!(
        window_of(&sandbox, LOCAL),
        (exact_tokens(262_144, FactSource::ModelConfig), None)
    );
    assert_eq!(
        window_of(&sandbox, DEEPSEEK),
        (exact_tokens(1_048_576, FactSource::ModelCatalog), None)
    );
}

/// Identity is the recorded `(providerID, modelID)` pair, never one half and never a joined
/// string: a config entry for `openrouter` / `openai/gpt-6-sol` or for `local` / `gpt-6-sol`
/// (constructed) is not `openai` / `gpt-6-sol`'s; `custom-58d426` / `LOCAL` never takes
/// `local` / `LOCAL`'s 262,144; and M3's `openai` / `gpt-6.1-sol` against an anthropic-only catalog
/// (constructed from the forge's models.dev excerpt) has no window — never an anthropic one.
#[test]
fn a3_a_collision_never_borrows_another_providers_window() {
    let sandbox = Sandbox::new();
    write(
        &sandbox.config_dir().join("opencode.json"),
        r#"{"provider": {
             "openrouter": {"models": {"openai/gpt-6-sol": {"limit": {"context": 555}}}},
             "local": {"models": {"gpt-6-sol": {"limit": {"context": 444}}}}}}"#,
    );
    assert_eq!(
        window_of(&sandbox, SOL),
        (exact_tokens(1_050_000, FactSource::ModelCatalog), None)
    );
    let (window, miss) = window_of(&sandbox, CUSTOM);
    assert_eq!((window.fact, miss), unavailable(WindowMiss::NoEntry));

    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.db()).unwrap();
    construct_m3(&sandbox);
    let excerpt: Value = serde_json::from_slice(
        &fs::read(fixtures().join("anthropic-catalog-excerpt.json")).unwrap(),
    )
    .unwrap();
    let catalog = json!({"anthropic": {"id": "anthropic", "models": excerpt["anthropic"]}});
    write(&sandbox.catalog(), &catalog.to_string());
    let (window, miss) = window_of(&sandbox, M3);
    assert_eq!((window.fact, miss), unavailable(WindowMiss::NoEntry));
}

/// S-3: a catalog that lists only `q`/`m` has no entry for `p`/`m`: the same model id under another
/// provider is never borrowed (constructed; no config names `p`/`m`).
#[test]
fn a3_a_catalog_only_same_id_other_provider_entry_is_no_window() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(
        &sandbox.catalog(),
        r#"{"q": {"id": "q", "models": {"m": {"id": "m", "limit": {"context": 999999, "output": 1}}}}}"#,
    );
    let (window, miss) = window_of(&sandbox, PM);
    assert_eq!((window.fact, miss), unavailable(WindowMiss::NoEntry));
}

/// A one-model catalog giving `p`/`m` the context `context` (six digits: equal length for any two).
fn small_catalog(context: u64) -> String {
    format!(
        r#"{{"p": {{"id": "p", "models": {{"m": {{"id": "m", "limit": {{"context": {context}, "output": 1}}}}}}}}}}"#
    )
}

/// S-2: a catalog replaced by a file of **equal length** is read again — the parse is reused only
/// for the same full file identity, never for the same size. One reader throughout (constructed).
#[test]
fn a3_an_equal_size_catalog_replacement_is_read_again() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(&sandbox.catalog(), &small_catalog(111_111));
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    let first = read_in(&mut reader, PM, &work).unwrap().0;
    assert_eq!(
        first.facts.window,
        exact_tokens(111_111, FactSource::ModelCatalog)
    );

    let staged = sandbox.cache_dir().join("models.json.staged");
    write(&staged, &small_catalog(222_222));
    assert_eq!(
        fs::metadata(&staged).unwrap().len(),
        fs::metadata(sandbox.catalog()).unwrap().len(),
        "the replacement is exactly as long"
    );
    fs::rename(&staged, sandbox.catalog()).unwrap();
    let second = read_in(&mut reader, PM, &work).unwrap().0;
    assert_eq!(
        second.facts.window,
        exact_tokens(222_222, FactSource::ModelCatalog)
    );
}

/// S-1: a config layer already folded into a window while a later, larger layer is still being
/// read is checked again by its whole identity before anything is published: an equal-length
/// replacement in between publishes the replacement's window, never the old one (constructed).
#[test]
fn a3_a_layer_replaced_at_equal_size_during_a_later_layers_read_is_never_published_old() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    let global = sandbox.config_dir().join("opencode.jsonc");
    write(&global, &limit_json(111_111));
    // The highest layer: large, for another provider, so the global layer's value stands.
    write(
        &sandbox.root.join("managed").join("opencode.jsonc"),
        &big_config(1, 100 * 1024).replace("\"p\":", "\"q\":"),
    );
    let mut reader = sandbox.reader();
    let request = request_with(PM, &sandbox.work(), 8192);
    match reader.read(&request) {
        Ok(LedgerStep::InProgress { .. }) => {}
        other => panic!("the first step must leave the managed layer unread: {other:?}"),
    }

    let staged = sandbox.config_dir().join("opencode.jsonc.staged");
    write(&staged, &limit_json(222_222));
    assert_eq!(
        fs::metadata(&staged).unwrap().len(),
        fs::metadata(&global).unwrap().len(),
        "the replacement is exactly as long"
    );
    fs::rename(&staged, &global).unwrap();
    for _ in 0..1000 {
        match reader.read(&request) {
            Ok(LedgerStep::InProgress { .. }) => {}
            Ok(LedgerStep::Complete { reading, .. }) => {
                assert_eq!(
                    reading.facts.window,
                    exact_tokens(222_222, FactSource::ModelConfig)
                );
                return;
            }
            Err(error) => panic!("the read must settle, got {error:?}"),
        }
    }
    panic!("the read never settled");
}

/// S-12: `forget` releases a Session's source identity and generation, not only its unfinished
/// build: the same unchanged database read again after it is a new generation with the same facts.
#[test]
fn a2_forget_drops_the_sessions_generation() {
    let sandbox = Sandbox::new();
    let mut reader = sandbox.reader();
    let work = sandbox.work();
    let first = read_in(&mut reader, LOCAL, &work).unwrap().0;
    let again = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_eq!(
        again.generation, first.generation,
        "unchanged: the same generation"
    );

    reader.forget(&SessionId::new(LOCAL.to_owned()));
    let after = read_in(&mut reader, LOCAL, &work).unwrap().0;
    assert_ne!(
        after.generation, first.generation,
        "forgotten: a new generation"
    );
    assert_eq!(after.facts, first.facts);
}

/// JSONC, as opencode writes it: line and block comments and trailing commas (constructed) are
/// read by the config parser, never stripped by hand.
#[test]
fn a3_a_jsonc_config_with_comments_and_trailing_commas_is_read() {
    let sandbox = Sandbox::new();
    write(
        &sandbox.config_dir().join("opencode.jsonc"),
        "// the operator's local model\n{\n  /* a block comment */\n  \"provider\": {\n    \
         \"local\": {\"models\": {\"LOCAL\": {\"limit\": {\"context\": 131072,},},},},\n  },\n}\n",
    );
    assert_eq!(
        window_of(&sandbox, LOCAL),
        (exact_tokens(131_072, FactSource::ModelConfig), None)
    );
}

/// opencode reads a config layer with `jsonc-parser`'s `parse(text, errors, { allowTrailingComma:
/// true })` and refuses it on any error (`config/parse.ts:10`): comments and trailing commas are
/// its whole dialect (ruling R2). The valid control — a line comment, a block comment, trailing
/// commas in an array and an object, JSON's own `\u` and `\n` escapes — reads 4242 from a file layer
/// **and** from `OPENCODE_CONFIG_CONTENT`; each construct that only `jsonc-parser`'s JSON5 options
/// allow (bare-word and single-quoted keys, a missing comma, hex, a unary plus, a leading or
/// trailing decimal point, `NaN`, `Infinity`, `\x41`, `\v`, a line continuation) in the same
/// otherwise valid config is `window unavailable` with `ConfigMalformed` naming the layer — never
/// 4242, which a permissive parse would yield. Constructed.
#[test]
fn a3_a_config_outside_opencodes_own_dialect_is_window_unavailable_with_its_reason() {
    fn window_config(extra: &str) -> String {
        [
            "{\"provider\": {\"local\": {\"models\": {\"LOCAL\": {\"limit\": {\"context\": 4242}}}}}",
            extra,
            "}",
        ]
        .concat()
    }
    let base = window_config("");
    let valid = window_config(
        ", // a line comment\n \"x\": [1, 2,], /* a block comment */\n \"y\": \"\\u0041\\n\",",
    );
    let outside = [
        ("a bare-word key", base.replace("\"provider\"", "provider")),
        ("a missing comma", window_config(" \"x\": 1")),
        (
            "a single-quoted key",
            base.replace("\"provider\"", "'provider'"),
        ),
        ("a hexadecimal number", base.replace("4242", "0x1092")),
        ("a unary plus", base.replace("4242", "+4242")),
        ("a trailing decimal point", base.replace("4242", "4242.")),
        ("a leading decimal point", window_config(", \"x\": .5")),
        ("NaN", window_config(", \"x\": NaN")),
        ("Infinity", window_config(", \"x\": Infinity")),
        (
            "a hexadecimal string escape",
            window_config(", \"x\": \"\\x41\""),
        ),
        (
            "a vertical-tab string escape",
            window_config(", \"x\": \"\\v\""),
        ),
        (
            "a line continuation in a string",
            window_config(", \"x\": \"a\\\nb\""),
        ),
    ];
    let inline = |text: &str| OpencodeConfigEnv {
        content: Some(text.to_owned()),
        ..OpencodeConfigEnv::default()
    };
    let inline_window = |sandbox: &Sandbox, text: &str| {
        let mut reader = sandbox.reader_with(inline(text));
        let f = read_in(&mut reader, LOCAL, &sandbox.work())
            .unwrap()
            .0
            .facts;
        (f.window, f.window_miss)
    };

    // The valid control, as a file and inline.
    let sandbox = Sandbox::new();
    let config = sandbox.config_dir().join("opencode.jsonc");
    write(&config, &valid);
    assert_eq!(
        window_of(&sandbox, LOCAL),
        (exact_tokens(4242, FactSource::ModelConfig), None),
        "the valid control, as a file layer"
    );
    assert_eq!(
        inline_window(&Sandbox::new(), &valid),
        (exact_tokens(4242, FactSource::ModelConfig), None),
        "the valid control, inline"
    );

    for (what, text) in &outside {
        let sandbox = Sandbox::new();
        let config = sandbox.config_dir().join("opencode.jsonc");
        write(&config, text);
        let (window, miss) = window_of(&sandbox, LOCAL);
        assert_eq!(
            (window.fact, miss),
            unavailable(WindowMiss::ConfigMalformed(label(&config))),
            "{what}: as a file layer"
        );
        let (window, miss) = inline_window(&Sandbox::new(), text);
        assert_eq!(
            (window.fact, miss),
            unavailable(WindowMiss::ConfigMalformed(
                "OPENCODE_CONFIG_CONTENT".to_owned()
            )),
            "{what}: inline"
        );
    }
}

/// Every miss is `window unavailable` with its reason, and a broken config is never skipped for
/// the catalog (it could hold the custom window): no catalog, a catalog that is not JSON, a
/// catalog limit that is not a token count, a config that is not JSONC, a config limit that is not
/// a token count, a config that cannot be read, and no config with no catalog entry. Constructed.
#[test]
fn a3_a_missing_or_malformed_catalog_or_config_is_window_unavailable_with_its_reason() {
    let sandbox = Sandbox::new();
    fs::remove_file(sandbox.catalog()).unwrap();
    let (window, miss) = window_of(&sandbox, SOL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::CatalogAbsent(label(&sandbox.catalog())))
    );
    assert_eq!(
        window_of(&sandbox, LOCAL).0,
        exact_tokens(262_144, FactSource::ModelConfig),
        "a config window needs no catalog"
    );
    let f = facts(&sandbox, SOL);
    assert_eq!(f.context_left(), Fact::Unknown(Reason::WindowUnavailable));

    write(&sandbox.catalog(), "{");
    let (window, miss) = window_of(&sandbox, SOL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::CatalogMalformed(label(&sandbox.catalog())))
    );

    write(
        &sandbox.catalog(),
        r#"{"openai": {"models": {"gpt-6-sol": {"limit": {"context": "big"}}}}}"#,
    );
    let (window, miss) = window_of(&sandbox, SOL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::CatalogMalformed(label(&sandbox.catalog())))
    );

    let sandbox = Sandbox::new();
    let config = sandbox.config_dir().join("opencode.jsonc");
    write(&config, "{ \"provider\": ");
    for session in [LOCAL, SOL] {
        let (window, miss) = window_of(&sandbox, session);
        assert_eq!(
            (window.fact, miss),
            unavailable(WindowMiss::ConfigMalformed(label(&config))),
            "{session}"
        );
    }

    write(
        &config,
        r#"{"provider": {"local": {"models": {"LOCAL": {"limit": {"context": "262144"}}}}}}"#,
    );
    let (window, miss) = window_of(&sandbox, LOCAL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::ConfigMalformed(label(&config)))
    );

    fs::remove_file(&config).unwrap();
    let unreadable = sandbox.config_dir().join("opencode.json");
    fs::create_dir_all(&unreadable).unwrap();
    let (window, miss) = window_of(&sandbox, LOCAL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::ConfigUnreadable(label(&unreadable)))
    );

    fs::remove_dir(&unreadable).unwrap();
    let (window, miss) = window_of(&sandbox, LOCAL);
    assert_eq!(
        (window.fact, miss),
        unavailable(WindowMiss::NoEntry),
        "no config entry and no catalog entry for local/LOCAL"
    );
}

/// The config layers' precedence is the one **measured on opencode 1.18.29** (`fixtures/
/// opencode-ledger/config-precedence.json`: `opencode debug config`, one value per file, the winner
/// removed and the run repeated). All 23 layers are written with distinct windows and peeled off
/// from the top: at every step the window the reader reports is the highest remaining layer's, which
/// reproduces the whole measured order — global files, `OPENCODE_CONFIG`, the project's files outer
/// to inner, `.opencode` directories innermost first, `~/.opencode`, `OPENCODE_CONFIG_DIR`,
/// `OPENCODE_CONFIG_CONTENT`, the managed directory. With none left the (empty) catalog has no
/// entry. Constructed files; the layer order is the capture's, not the reader's.
#[test]
fn a3_the_measured_native_precedence_decides_between_layers() {
    let capture: Value =
        serde_json::from_slice(&fs::read(fixtures().join("config-precedence.json")).unwrap())
            .unwrap();
    let order: Vec<String> = capture["layers_lowest_to_highest"]
        .as_array()
        .unwrap()
        .iter()
        .map(|layer| layer.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(order.len(), 23, "the capture's layers");

    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(&sandbox.catalog(), "{}");
    let repo = sandbox.root.join("repo");
    let folder = repo.join("mid/inner");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(repo.join(".git")).unwrap();
    let custom = sandbox.root.join("custom.json");
    let config_dir = sandbox.root.join("cfgdir");
    let scope = |name: &str| match name {
        "outer" => repo.clone(),
        "mid" => repo.join("mid"),
        "inner" => folder.clone(),
        other => panic!("a project scope the capture names and the test does not: {other}"),
    };
    // Where each layer's file lives; `None` is the inline layer (no file).
    let path_of = |id: &str| -> Option<PathBuf> {
        let parts: Vec<&str> = id.split('/').collect();
        Some(match parts.as_slice() {
            ["global", file] => sandbox.config_dir().join(file),
            ["env", "OPENCODE_CONFIG"] => custom.clone(),
            ["env", "OPENCODE_CONFIG_DIR", file] => config_dir.join(file),
            ["env", "OPENCODE_CONFIG_CONTENT"] => return None,
            ["project", which, file] => scope(which).join(file),
            ["dot", which, file] => scope(which).join(".opencode").join(file),
            ["home", file] => sandbox.root.join("home/.opencode").join(file),
            ["managed", file] => sandbox.root.join("managed").join(file),
            other => panic!("a layer the capture names and the test does not know: {other:?}"),
        })
    };
    let window_of_layer = |index: usize| 1000 + index as u64;
    for (index, id) in order.iter().enumerate() {
        if let Some(path) = path_of(id) {
            write(&path, &limit_json(window_of_layer(index)));
        }
    }
    let content_index = order
        .iter()
        .position(|id| id == "env/OPENCODE_CONFIG_CONTENT")
        .unwrap();

    let mut alive: std::collections::BTreeSet<usize> = (0..order.len()).collect();
    while let Some(&top) = alive.iter().next_back() {
        let env = OpencodeConfigEnv {
            config: Some(custom.clone()),
            config_dir: Some(config_dir.clone()),
            content: alive
                .contains(&content_index)
                .then(|| limit_json(window_of_layer(content_index))),
            disable_project: false,
        };
        let reading = read_in(&mut sandbox.reader_with(env), PM, &folder)
            .unwrap()
            .0;
        assert_eq!(
            (reading.facts.window, reading.facts.window_miss),
            (
                exact_tokens(window_of_layer(top), FactSource::ModelConfig),
                None
            ),
            "with {} layers left the winner must be {}",
            alive.len(),
            order[top]
        );
        alive.remove(&top);
        if let Some(path) = path_of(&order[top]) {
            fs::remove_file(path).unwrap();
        }
    }
    let reading = read_in(&mut sandbox.reader(), PM, &folder).unwrap().0;
    assert_eq!(
        (reading.facts.window.fact, reading.facts.window_miss),
        unavailable(WindowMiss::NoEntry),
        "no layer and no catalog entry"
    );
}

/// D2: `OPENCODE_DISABLE_PROJECT_CONFIG` (opencode's `truthy`: `true`/`1`) removes both project
/// walks — the project files and the project `.opencode` directories — from the window lookup and
/// from the watch plan, and only those: `~/.opencode` and `OPENCODE_CONFIG_DIR` still apply.
/// Conflicting windows: global 111, project file 222, project `.opencode` 333. Constructed (the
/// guards are `config.ts:420` and `paths.ts:22-36` at v1.18.29).
#[test]
fn a3_a_disabled_project_config_is_ignored_by_both_project_walks_and_the_watch_plan() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(
        &sandbox.config_dir().join("opencode.json"),
        &limit_json(111),
    );
    write(&sandbox.work().join("opencode.json"), &limit_json(222));
    write(
        &sandbox.work().join(".opencode").join("opencode.jsonc"),
        &limit_json(333),
    );
    let work = sandbox.work();
    let disabled = |extra: &dyn Fn(&mut OpencodeConfigEnv)| {
        let mut env = OpencodeConfigEnv {
            disable_project: true,
            ..OpencodeConfigEnv::default()
        };
        extra(&mut env);
        env
    };
    let window = |env: OpencodeConfigEnv| {
        let reading = read_in(&mut sandbox.reader_with(env), PM, &work).unwrap().0;
        (reading.facts.window, reading.facts.window_miss)
    };
    let exact = |n: u64| (exact_tokens(n, FactSource::ModelConfig), None);

    assert_eq!(
        window(OpencodeConfigEnv::default()),
        exact(333),
        "enabled: the project `.opencode` layer is the highest"
    );
    assert_eq!(
        window(disabled(&|_| {})),
        exact(111),
        "disabled: neither project layer is read"
    );

    let extra_dir = sandbox.root.join("extra-config-dir");
    write(&extra_dir.join("opencode.json"), &limit_json(555));
    assert_eq!(
        window(disabled(&|env| env.config_dir = Some(extra_dir.clone()))),
        exact(555),
        "OPENCODE_CONFIG_DIR is not a project walk"
    );
    write(
        &sandbox.root.join("home/.opencode/opencode.json"),
        &limit_json(444),
    );
    assert_eq!(
        window(disabled(&|_| {})),
        exact(444),
        "~/.opencode is not a project walk"
    );

    let sources = |env: OpencodeConfigEnv| {
        sandbox
            .reader_with(env)
            .watch_plan(&request(PM, &work))
            .sources
    };
    assert!(
        sources(OpencodeConfigEnv::default())
            .iter()
            .any(|path| path.starts_with(&work)),
        "enabled: the project layers are watched"
    );
    assert!(
        !sources(disabled(&|_| {}))
            .iter()
            .any(|path| path.starts_with(&work)),
        "disabled: no project path is watched"
    );
}

/// Layers merge deeply (measured: a higher layer naming the model without `limit.context` leaves
/// the lower layer's value): a project layer with only a `name`, and one with only
/// `limit.output`, do not mask the global layer's window. Constructed.
#[test]
fn a3_a_layer_that_names_the_model_without_a_limit_keeps_the_lower_window() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(&sandbox.catalog(), "{}");
    write(
        &sandbox.config_dir().join("opencode.jsonc"),
        &limit_json(55),
    );
    let folder = sandbox.work();
    let window = |sandbox: &Sandbox| {
        let reading = read_in(&mut sandbox.reader(), PM, &folder).unwrap().0;
        (reading.facts.window, reading.facts.window_miss)
    };
    write(
        &folder.join("opencode.json"),
        r#"{"provider": {"p": {"models": {"m": {"name": "renamed"}}}}}"#,
    );
    assert_eq!(
        window(&sandbox),
        (exact_tokens(55, FactSource::ModelConfig), None)
    );
    write(
        &folder.join("opencode.json"),
        r#"{"provider": {"p": {"models": {"m": {"limit": {"output": 9}}}}}}"#,
    );
    assert_eq!(
        window(&sandbox),
        (exact_tokens(55, FactSource::ModelConfig), None)
    );
}

/// An effective `limit.context` of 0 is opencode's "no limit" (measured: it wins and reads 0): the
/// window is unavailable naming that layer and the catalog's entry for the model is **not** used;
/// a higher layer's real value beats a lower layer's 0. Constructed.
#[test]
fn a3_a_zero_limit_is_no_limit_and_never_falls_back_to_the_catalog() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(
        &sandbox.catalog(),
        r#"{"p": {"models": {"m": {"limit": {"context": 777, "output": 1}}}}}"#,
    );
    let folder = sandbox.work();
    let window = |sandbox: &Sandbox| {
        let reading = read_in(&mut sandbox.reader(), PM, &folder).unwrap().0;
        (reading.facts.window, reading.facts.window_miss)
    };
    assert_eq!(
        window(&sandbox),
        (exact_tokens(777, FactSource::ModelCatalog), None),
        "the catalog alone"
    );
    let global = sandbox.config_dir().join("opencode.json");
    write(&global, &limit_json(0));
    let (fact, miss) = window(&sandbox);
    assert_eq!(
        (fact.fact, miss),
        unavailable(WindowMiss::ZeroLimit(label(&global)))
    );
    write(&folder.join("opencode.json"), &limit_json(55));
    assert_eq!(
        window(&sandbox),
        (exact_tokens(55, FactSource::ModelConfig), None),
        "a higher layer's value beats the lower layer's 0"
    );
}

/// Project config is looked for from the Session's folder up to and including the nearest ancestor
/// holding `.git` — a directory, or the file a linked worktree has — and no higher (measured: a
/// file above a linked worktree's root, or in the main checkout, is ignored): the catalog's window
/// stands until a file at or below the root gives another. Constructed.
#[test]
fn a3_project_config_stops_at_the_git_root() {
    let sandbox = Sandbox::bare();
    construct_model_session(&sandbox, "p", "m");
    write(
        &sandbox.catalog(),
        r#"{"p": {"models": {"m": {"limit": {"context": 7000, "output": 1}}}}}"#,
    );
    let outer = sandbox.root.join("outer");
    let repo = outer.join("repo");
    let folder = repo.join("sub");
    fs::create_dir_all(&folder).unwrap();
    write(
        &repo.join(".git"),
        "gitdir: /elsewhere/.git/worktrees/repo\n",
    );
    write(&outer.join("opencode.json"), &limit_json(1));
    write(&outer.join(".opencode/opencode.json"), &limit_json(2));
    let window = || {
        let reading = read_in(&mut sandbox.reader(), PM, &folder).unwrap().0;
        (reading.facts.window, reading.facts.window_miss)
    };
    assert_eq!(
        window(),
        (exact_tokens(7000, FactSource::ModelCatalog), None),
        "files above the git root are not the project's"
    );
    write(&repo.join("opencode.json"), &limit_json(3));
    assert_eq!(
        window(),
        (exact_tokens(3, FactSource::ModelConfig), None),
        "a file at the root is"
    );
    write(&folder.join(".opencode/opencode.jsonc"), &limit_json(4));
    assert_eq!(
        window(),
        (exact_tokens(4, FactSource::ModelConfig), None),
        "and a `.opencode` directory beside the folder"
    );
}

/// A selected model change (constructed rows: a new prompt under `openai` / `gpt-6-sol`, then its
/// assistant message, then its step): the context is unknown from the prompt until a request under
/// the new model completes — never the old model's context against the new model's window — and
/// then model, window and context are all the new model's.
#[test]
fn a3_a_selected_model_change_invalidates_the_context_until_its_request_completes() {
    let sandbox = Sandbox::new();
    let conn = sandbox.writer();
    let at = 1_769_816_070_000_i64;

    insert_message(
        &conn,
        "msg_zzz1prompt",
        LOCAL,
        at,
        &json!({"role": "user", "time": {"created": at}, "agent": "build",
                "model": {"providerID": "openai", "modelID": "gpt-6-sol"}}),
    );
    insert_part(
        &conn,
        "prt_zzz1text",
        "msg_zzz1prompt",
        LOCAL,
        at,
        &json!({"type": "text", "text": "constructed"}),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.turns.fact, Fact::Exact(2));
    assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(f.model.fact, model("local", "LOCAL"));

    insert_message(
        &conn,
        "msg_zzz2assistant",
        LOCAL,
        at + 10,
        &json!({"parentID": "msg_zzz1prompt", "role": "assistant", "providerID": "openai",
                "modelID": "gpt-6-sol", "time": {"created": at + 10}}),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.model.fact, model("openai", "gpt-6-sol"));
    assert_eq!(f.window, exact_tokens(1_050_000, FactSource::ModelCatalog));
    assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));
    assert_timing_oracle(&sandbox, &f, LOCAL);
    assert!(
        matches!(f.turn_time.wall.fact, Fact::Partial(_)),
        "an assistant with no `completed` leaves its turn without an end: partial"
    );

    insert_part(
        &conn,
        "prt_zzz2step",
        "msg_zzz2assistant",
        LOCAL,
        at + 900,
        &json!({"type": "step-finish", "reason": "stop", "cost": 0,
                "tokens": {"input": 9000, "output": 5, "reasoning": 0,
                           "cache": {"read": 1000, "write": 0}}}),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(
        f.context_used,
        exact_tokens(10_000, FactSource::LatestRequest)
    );
    assert_eq!(f.window, exact_tokens(1_050_000, FactSource::ModelCatalog));
    assert_eq!(f.model.fact, model("openai", "gpt-6-sol"));

    // S-16: the same model id under another provider is a different selection. A user message
    // selecting `openrouter`/`gpt-6-sol` after the completed `openai`/`gpt-6-sol` request leaves
    // the last request's model alone and the context unknown until its own request completes.
    insert_message(
        &conn,
        "msg_zzz3prompt",
        LOCAL,
        at + 1_000,
        &json!({"role": "user", "time": {"created": at + 1_000}, "agent": "build",
                "model": {"providerID": "openrouter", "modelID": "gpt-6-sol"}}),
    );
    insert_part(
        &conn,
        "prt_zzz3text",
        "msg_zzz3prompt",
        LOCAL,
        at + 1_000,
        &json!({"type": "text", "text": "constructed"}),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.model.fact, model("openai", "gpt-6-sol"));
    assert_eq!(f.context_used.fact, Fact::Unknown(Reason::NotRecorded));

    insert_message(
        &conn,
        "msg_zzz4assistant",
        LOCAL,
        at + 1_010,
        &json!({"parentID": "msg_zzz3prompt", "role": "assistant", "providerID": "openrouter",
                "modelID": "gpt-6-sol", "time": {"created": at + 1_010}}),
    );
    insert_part(
        &conn,
        "prt_zzz4step",
        "msg_zzz4assistant",
        LOCAL,
        at + 1_900,
        &json!({"type": "step-finish", "reason": "stop", "cost": 0,
                "tokens": {"input": 400, "output": 5, "reasoning": 0,
                           "cache": {"read": 100, "write": 0}}}),
    );
    let f = facts(&sandbox, LOCAL);
    assert_eq!(f.model.fact, model("openrouter", "gpt-6-sol"));
    assert_eq!(f.context_used, exact_tokens(500, FactSource::LatestRequest));
}
