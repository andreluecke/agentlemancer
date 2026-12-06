//! **J47 — the opencode ledger reaches `I` and `gentle doctor`** (Arc 20 slice 2).
//!
//! - `fixture_journey` (A4, L2.4): a real agentlemancer in a private headless `WezTerm` over a copy of
//!   the native opencode cut — its database in the harness's private `$XDG_DATA_HOME/opencode`, its
//!   JSONC config in `$XDG_CONFIG_HOME/opencode`, its models.dev catalog cache in `$HOME/.cache/
//!   opencode`. The native facts reach `I` and doctor; a real SQLite writer's mutation at an unchanged
//!   stamp reaches both; a held lock makes the facts `unknown · unreadable source` at once while keys
//!   are answered, and the commit recovers; opencode's attach, Busy and Done read as before (the e2e
//!   opencode stub's events through the real detached reporter) beside the ledger; an older Session
//!   without opencode's event history reads its owned facts unknown until the test's writer
//!   constructs the history; a constructed fork of LOCAL (one event per copied message) reads its
//!   owned facts unknown and says how many assistant messages are not proved. Arc 20 slice 3 (A8):
//!   the database turned to WAL and held open by the test's quiet writer reads
//!   current and stays current — agentlemancer's own read-only connections, which open the `-wal`
//!   for write, never dirty it — and omp's doctor row is its reader's.
//! - `relay_closes_every_connection_after_its_response` (D3, not ignored): the live protocol's retry
//!   relay against a stand-in upstream — every request on a reused connection is seen.
//! - `live_protocol` (A5, L2.5; a manual check, compiled only with the `desk-checks` feature) — a
//!   real opencode 1.18.29 on the LOCAL
//!   model under `bwrap`, an accepted prompt with a timed tool, a retried prompt and a real
//!   `opencode run --fork`, under a two-layer window config; compared with the observer at raw
//!   precision by this file's own reading of opencode's rows and by opencode's own `models --verbose`
//!   for the effective window; the schema, config, rows after each step and the version captured.
//!   Every missing prerequisite **fails** naming it; it never skips. Its first draw is bounded by
//!   opencode's own activity, not a guessed deadline.
//!
//! The fixtures are the agents crate's committed copies (`crates/agentlemancer-agents/tests/fixtures/
//! opencode-ledger/`, originals in the maintainers' private process records). Every row this file
//! writes itself is **constructed** and says so. Nothing here touches the operator's HOME, opencode
//! data, Claude Code's home, `PI_CODING_AGENT_DIR` or `WezTerm`: every child runs in the harness's
//! sealed environment.

#![expect(
    clippy::too_many_lines,
    reason = "each journey is one story told end to end"
)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::CardState;
use agentlemancer_core::lexicon::Term;
use agentlemancer_e2e::bounded::run_bounded;
use agentlemancer_e2e::{
    Harness, Placement, Presentation, REQUIRE_VAR, agent_row, agent_rows, info_overlay_open,
};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

#[cfg(feature = "desk-checks")]
use {
    agentlemancer_e2e::live_sandbox, rusqlite::OpenFlags, std::collections::BTreeSet,
    std::net::ToSocketAddrs,
};

/// The LOCAL zero-cost Session of the cut (`local/LOCAL`).
const LOCAL: &str = "ses_3eebe4cceffey60cmz0an1soF2";
/// The costed openrouter Session of the cut.
const DEEPSEEK: &str = "ses_47b86573bffe6fE5kUzwImnKcT";
/// LOCAL's last assistant message (constructed tool parts are filed under it).
const LOCAL_A5: &str = "msg_c1141ed63001SMBmCgHV0q3dyc";
/// The constructed fork of LOCAL (see [`seed_fork`]).
const FORK: &str = "ses_zzzj47forkofLOCAL00";

/// Names the LOCAL model's endpoint as `host:port` (the existing live-arm opt-in).
#[cfg(feature = "desk-checks")]
const LOCAL_MODEL_VAR: &str = "AGENTLEMANCER_E2E_LOCAL_MODEL";
/// Names the directory `live_protocol` captures into (absolute; created; must be empty).
#[cfg(feature = "desk-checks")]
const CAPTURE_VAR: &str = "AGENTLEMANCER_E2E_OPENCODE_CAPTURE";
/// The opencode version the protocol is measured against.
#[cfg(feature = "desk-checks")]
const OPENCODE_VERSION: &str = "1.18.29";
/// The bound on a quick native command (`--version`, `debug …`, `models …`) run by `live_protocol`.
#[cfg(feature = "desk-checks")]
const NATIVE_QUICK: Duration = Duration::from_secs(120);
/// How long `live_protocol`'s first draw may go with no draw and no change in opencode's log or
/// cache (J40 measures the TUI-only start within it).
#[cfg(feature = "desk-checks")]
const FIRST_DRAW_IDLE: Duration = Duration::from_secs(60);
/// The first draw's absolute bound, however busy opencode's first start is.
#[cfg(feature = "desk-checks")]
const FIRST_DRAW_CAP: Duration = Duration::from_secs(600);

/// What changes in `folders` while a program works: files, bytes and the newest mtime, walked to a
/// bounded number of entries. Equal answers mean nothing was written there in between.
#[cfg(feature = "desk-checks")]
fn folder_activity(folders: &[PathBuf]) -> (u64, u64, Option<std::time::SystemTime>) {
    let (mut files, mut bytes, mut newest) = (0_u64, 0_u64, None);
    let mut stack: Vec<PathBuf> = folders.to_vec();
    let mut budget = 200_000_u32;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            budget = budget.saturating_sub(1);
            if budget == 0 {
                return (files, bytes, newest);
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                files += 1;
                bytes += meta.len();
                newest = newest.max(meta.modified().ok());
            }
        }
    }
    (files, bytes, newest)
}

macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/opencode-ledger")
}

/// The harness's private `$HOME` (Claude Code's home is `$HOME/.claude`).
fn home(harness: &Harness) -> Result<PathBuf> {
    harness
        .claude_home()
        .parent()
        .map(Path::to_path_buf)
        .context("the harness's Claude home has a parent, its HOME")
}

fn database(harness: &Harness) -> PathBuf {
    harness.xdg_data_dir().join("opencode/opencode.db")
}

/// The cut's database, config and catalog in the harness's private roots, every Session's folder
/// the harness's work folder (the test's own SQLite writer; no number, id or order changes).
fn seed(harness: &Harness) -> Result<()> {
    let db = database(harness);
    fs::create_dir_all(db.parent().context("the database has a folder")?)?;
    fs::copy(fixtures().join("opencode-fixture.db"), &db)?;
    Connection::open(&db)?.execute(
        "UPDATE session SET directory = ?1",
        [harness.work_dir().to_string_lossy().as_ref()],
    )?;
    let config = harness.xdg_config_dir().join("opencode");
    fs::create_dir_all(&config)?;
    fs::copy(
        fixtures().join("opencode.jsonc"),
        config.join("opencode.jsonc"),
    )?;
    let cache = home(harness)?.join(".cache/opencode");
    fs::create_dir_all(&cache)?;
    fs::copy(fixtures().join("models.json"), cache.join("models.json"))?;
    Ok(())
}

/// A message id as opencode 1.18.29 mints it (`packages/opencode/src/id/id.ts`): `msg_`, the low 48
/// bits of `minted_ms * 0x1000 + counter` as 12 hex digits, 14 characters of tail.
fn native_message_id(minted_ms: i64, counter: u64) -> String {
    let stamp = (minted_ms.cast_unsigned() * 0x1000 + counter) & 0xFFFF_FFFF_FFFF;
    format!("msg_{stamp:012x}{counter:014}")
}

/// Appends one `message.updated.1` event to `aggregate`'s history the way opencode's projector stores
/// it (`event_sequence` row, then the `event` at the aggregate's next `seq`). Constructed.
fn push_message_event(conn: &Connection, aggregate: &str, info: &Value) -> Result<()> {
    let seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq) + 1, 0) FROM event WHERE aggregate_id = ?1",
        [aggregate],
        |row| row.get(0),
    )?;
    conn.execute(
        "INSERT INTO event_sequence (aggregate_id, seq) VALUES (?1, ?2) \
         ON CONFLICT(aggregate_id) DO UPDATE SET seq = ?2",
        params![aggregate, seq],
    )?;
    let data = json!({"sessionID": aggregate, "info": info});
    conn.execute(
        "INSERT INTO event (id, aggregate_id, seq, type, data) \
         VALUES (?1, ?2, ?3, 'message.updated.1', ?4)",
        params![
            format!("evt_constructed_{aggregate}_{seq:06}"),
            aggregate,
            seq,
            data.to_string()
        ],
    )?;
    Ok(())
}

/// A message's `info` as an event records it: the stored `data` under its id and Session.
fn event_info(id: &str, session: &str, data: &Value) -> Value {
    let mut info = data.clone();
    info["id"] = json!(id);
    info["sessionID"] = json!(session);
    info
}

/// What a message created and held by a process in the Session leaves: its first event in progress
/// (`time.completed` not yet there), then the finished `info`. Constructed.
fn write_own_history(conn: &Connection, session: &str, id: &str, data: &Value) -> Result<()> {
    let finished = event_info(id, session, data);
    let mut running = finished.clone();
    if let Some(time) = running.get_mut("time").and_then(Value::as_object_mut) {
        time.remove("completed");
    }
    push_message_event(conn, session, &running)?;
    push_message_event(conn, session, &finished)
}

/// What `Session.fork` leaves for a copy: one event, the `info` as the origin had it. Constructed.
fn write_copy_history(conn: &Connection, session: &str, id: &str, data: &Value) -> Result<()> {
    push_message_event(conn, session, &event_info(id, session, data))
}

/// A constructed fork of LOCAL, from `Session.fork`'s semantics (opencode 1.18.29 `session.ts:
/// 691-725`, `projector.ts:274-326`): a new Session, `parent_id` NULL, created after every LOCAL
/// message; LOCAL's six messages and their parts **copied** with their original `time.created` and
/// data under **fresh ids** (as `Session.fork` mints them), parts following their message, **one
/// event per copied assistant message** (the clone); one prompt and one answer of its own, the
/// answer with the history a process in the Session leaves (a `step-finish` of 1000 input and 10
/// output). opencode's projector added each copied `step-finish` to the fork's row, so its row is
/// LOCAL's totals plus the own step.
fn seed_fork(harness: &Harness) -> Result<()> {
    let conn = Connection::open(database(harness))?;
    let created = 1_769_816_100_000_i64;
    conn.execute_batch(
        "CREATE TEMP TABLE fork_row AS SELECT * FROM session WHERE id = 'ses_3eebe4cceffey60cmz0an1soF2'",
    )?;
    conn.execute(
        "UPDATE fork_row SET id = ?1, slug = 'slug-j47-fork', title = 'constructed (fork #1)', \
         tokens_input = tokens_input + 1000, tokens_output = tokens_output + 10, \
         time_created = ?2, time_updated = ?2",
        params![FORK, created],
    )?;
    conn.execute_batch("INSERT INTO main.session SELECT * FROM fork_row; DROP TABLE fork_row")?;
    let local_messages: Vec<[rusqlite::types::Value; 4]> = {
        let mut statement = conn.prepare(
            "SELECT id, time_created, time_updated, data FROM message WHERE session_id = ?1 \
             ORDER BY time_created, id",
        )?;
        statement
            .query_map([LOCAL], |row| {
                Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut minted: BTreeMap<String, String> = BTreeMap::new();
    for (k, [id, time_created, time_updated, data]) in local_messages.into_iter().enumerate() {
        let new_id = native_message_id(created + 1 + i64::try_from(k)?, 1);
        if let rusqlite::types::Value::Text(old) = &id {
            minted.insert(old.clone(), new_id.clone());
        }
        conn.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![new_id, FORK, time_created, time_updated, data],
        )?;
        if let rusqlite::types::Value::Text(text) = &data {
            let parsed: Value = serde_json::from_str(text)?;
            if parsed["role"] == "assistant" {
                write_copy_history(&conn, FORK, &new_id, &parsed)?;
            }
        }
    }
    let local_parts: Vec<[rusqlite::types::Value; 5]> = {
        let mut statement = conn.prepare(
            "SELECT id, message_id, time_created, time_updated, data FROM part \
             WHERE session_id = ?1 ORDER BY rowid",
        )?;
        statement
            .query_map([LOCAL], |row| {
                Ok([
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ])
            })?
            .collect::<rusqlite::Result<_>>()?
    };
    for [id, message_id, time_created, time_updated, data] in local_parts {
        let (rusqlite::types::Value::Text(id), rusqlite::types::Value::Text(message_id)) =
            (&id, &message_id)
        else {
            bail!("a LOCAL part row with a non-text id");
        };
        let owner = minted
            .get(message_id)
            .with_context(|| format!("a LOCAL part of an unknown message {message_id}"))?;
        conn.execute(
            "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                format!("fprt_{id}"),
                owner,
                FORK,
                time_created,
                time_updated,
                data
            ],
        )?;
    }
    let (user, answer) = (
        native_message_id(created + 1000, 1),
        native_message_id(created + 1010, 1),
    );
    let (user, answer) = (user.as_str(), answer.as_str());
    let at = created + 1000;
    let rows = [
        (
            "message",
            user,
            None,
            at,
            json!({"role": "user", "time": {"created": at}, "agent": "build",
                   "model": {"providerID": "local", "modelID": "LOCAL"}}),
        ),
        (
            "part",
            "prt_zzzfork_t",
            Some(user),
            at,
            json!({"type": "text", "text": "constructed prompt"}),
        ),
        (
            "message",
            answer,
            None,
            at + 10,
            json!({"role": "assistant", "parentID": user, "providerID": "local",
                   "modelID": "LOCAL", "finish": "stop",
                   "time": {"created": at + 10, "completed": at + 510}}),
        ),
        (
            "part",
            "prt_zzzfork_v",
            Some(answer),
            at + 520,
            json!({"type": "step-finish", "reason": "stop", "cost": 0,
                   "tokens": {"input": 1000, "output": 10, "reasoning": 0,
                              "cache": {"read": 0, "write": 0}}}),
        ),
    ];
    for (table, id, owner, stamp, data) in rows {
        if table == "message" {
            conn.execute(
                "INSERT INTO message (id, session_id, time_created, time_updated, data) \
                 VALUES (?1, ?2, ?3, ?3, ?4)",
                params![id, FORK, stamp, data.to_string()],
            )?;
            if data["role"] == "assistant" {
                write_own_history(&conn, FORK, id, &data)?;
            }
        } else {
            conn.execute(
                "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
                params![id, owner, FORK, stamp, data.to_string()],
            )?;
        }
    }
    Ok(())
}

/// The history opencode would have written for every assistant message of `session` (the cut's older
/// Sessions predate event sourcing and have none): constructed, in native shape.
fn seed_history(harness: &Harness, session: &str) -> Result<()> {
    let conn = Connection::open(database(harness))?;
    let rows: Vec<(String, String)> = {
        let mut statement = conn.prepare(
            "SELECT id, data FROM message WHERE session_id = ?1 ORDER BY time_created, id",
        )?;
        statement
            .query_map([session], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (id, data) in rows {
        let data: Value = serde_json::from_str(&data)?;
        if data["role"] == "assistant" {
            write_own_history(&conn, session, &id, &data)?;
        }
    }
    Ok(())
}

// ---- reading the real `I` and doctor --------------------------------------------------------------

/// Opens `I` on the Card of `session` by walking the tree's agent rows until the overlay names it.
fn open_info(harness: &Harness, sidebar: u64, session: &str) -> Result<String> {
    let screen = harness.wait_for_text(sidebar, "the tracked Cards", |text| {
        !agent_rows(text).is_empty()
    })?;
    let rows = agent_rows(&screen).len();
    for index in 0..rows.max(1) {
        harness.select_tree_card(sidebar, index)?;
        harness.send(sidebar, "I")?;
        let info = harness.wait_for_info(sidebar, "the info overlay's facts", |text| {
            text.contains("harness: ")
        })?;
        if info.contains(&format!("session {session}")) {
            return Ok(info);
        }
        close_info(harness, sidebar)?;
    }
    bail!("no agent row of the sidebar opens `I` on {session}:\n{screen}")
}

fn close_info(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        !info_overlay_open(text)
    })?;
    Ok(())
}

/// The four timing stats' labels in this run's vocabulary (`Term::TurnTime` and its three
/// siblings): the necromancer's or the plain words, never spelled twice.
struct TimingWords {
    turn: &'static str,
    model: &'static str,
    tool: &'static str,
    waiting: &'static str,
}

fn timing_words(harness: &Harness) -> TimingWords {
    let words = harness.words();
    TimingWords {
        turn: Term::TurnTime.display(words),
        model: Term::ModelTime.display(words),
        tool: Term::ToolTime.display(words),
        waiting: Term::WaitingTime.display(words),
    }
}

/// Waits until `I` (open on `session`) shows every one of `pieces`.
fn info_shows(harness: &Harness, sidebar: u64, session: &str, pieces: &[&str]) -> Result<String> {
    harness.wait_for_info_pages(
        sidebar,
        &format!("`I` on {session} to show {pieces:?}"),
        |text| {
            text.contains(&format!("session {session}")) && pieces.iter().all(|p| text.contains(p))
        },
    )
}

fn doctor_ledger(harness: &Harness) -> Result<Vec<String>> {
    let report = harness.run_agentlemancer(&["doctor", "--full"])?;
    Ok(report
        .lines()
        .skip_while(|line| line.trim() != "== Ledger ==")
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .map(str::to_owned)
        .collect())
}

fn doctor_row(section: &[String], session: &str) -> Result<String> {
    section
        .iter()
        .find(|line| line.trim_start().starts_with(session))
        .cloned()
        .ok_or_else(|| {
            anyhow!(
                "no doctor ledger row for {session}:\n{}",
                section.join("\n")
            )
        })
}

fn doctor_row_has(harness: &Harness, session: &str, pieces: &[&str]) -> Result<String> {
    harness.wait_for(
        &format!("doctor's ledger row for {session} to show {pieces:?}"),
        |harness| {
            let row = doctor_row(&doctor_ledger(harness)?, session)?;
            Ok(pieces.iter().all(|p| row.contains(p)).then_some(row))
        },
    )
}

/// doctor's `--explain` state of an opencode Session.
fn explained_state(harness: &Harness, session: &str, state: &str) -> Result<String> {
    harness.wait_for(
        &format!("doctor --explain to read {session} as {state}"),
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", session])?;
            Ok(report
                .contains(&format!("opencode / {session}: state={state}"))
                .then_some(report))
        },
    )
}

/// A constructed completed tool part of `millis` ms, filed under LOCAL's last assistant message.
fn insert_tool(writer: &Connection, id: &str, start: i64, millis: i64) -> Result<()> {
    let data = json!({"type": "tool", "tool": "bash", "callID": "call_constructed",
        "state": {"status": "completed", "input": {}, "output": "", "metadata": {}, "title": "",
                  "time": {"start": start, "end": start + millis}}});
    writer.execute(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
         VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
        params![id, LOCAL_A5, LOCAL, start, data.to_string()],
    )?;
    Ok(())
}

// ================================================================================================
// J47 — A4 (L2.4)
// ================================================================================================

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn fixture_journey() -> Result<()> {
    let Some(detacher) = agentlemancer_e2e::resolve_detacher() else {
        let reason = "no `setsid`, `perl` or `python3` at the absolute paths \
                      `agentlemancer_e2e::resolve_detacher` trusts (step 4's stub needs one)";
        if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
            bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
        }
        eprintln!("agentlemancer-e2e J47: SKIPPED — {reason}");
        return Ok(());
    };
    eprintln!("agentlemancer-e2e J47: detacher {detacher}");
    let harness = harness!();
    seed(&harness)?;
    seed_fork(&harness)?;
    harness.track_opencode(&[LOCAL, DEEPSEEK, FORK])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let t = timing_words(&harness);

    // 1. The native facts in the real `I` and doctor.
    open_info(&harness, sidebar, LOCAL)?;
    info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "ledger: opencode database · generation ",
            "turns: 1 · exact · message rows",
            "tool calls: 4 · exact · tool parts",
            "input: 34,789 tokens · exact · session row",
            "output: 532 tokens · exact · session row",
            "reasoning: 63 tokens · exact · session row · beside output",
            "context left: 97% · 7,486 of 262,144 tokens used",
            "window: 262,144 tokens · exact · opencode config",
            "cost: $0.00 · exact · session row · raw 0 USD",
            "model: LOCAL · exact · latest request · provider local",
            // The four stats (Rules Ob, Om, Ot, Ow), in the run's own words: the turn wall
            // from the message rows, the model's request intervals from the message and part rows,
            // the tool parts, and the waiting the event history cannot yet vouch for.
            &format!("{}: 16.3 s · exact · message rows · raw 16286 ms", t.turn),
            &format!(
                "{}: 15.7 s · estimated · message and part rows · raw 15735 ms",
                t.model
            ),
            &format!("{}: 139 ms · exact · tool parts · raw 139 ms", t.tool),
            &format!(
                "{}: 0 ms · partial · question parts and event log · raw 0 ms",
                t.waiting
            ),
            &format!("note: missing hook history ({})", t.waiting),
        ],
    )?;
    close_info(&harness, sidebar)?;
    // A Session older than opencode's event history: nothing proves its assistant messages the
    // Session's own, so its owned facts read unknown (ruling R1) while its conversation reads.
    open_info(&harness, sidebar, DEEPSEEK)?;
    let unproved = info_shows(
        &harness,
        sidebar,
        DEEPSEEK,
        &[
            "ownership: ownership not proved for 10 of 10 assistant messages",
            "cost: unknown · unsupported format",
            "input: unknown · unsupported format",
            "tool calls: unknown · unsupported format",
            "turns: 1 · exact · message rows",
            "window: 1,048,576 tokens · exact · models.dev catalog cache",
            "model: deepseek/deepseek-v4.1-flash · exact · latest request · provider openrouter",
        ],
    )?;
    ensure!(
        !unproved.contains("cost: $0.02"),
        "no number is shown for an unproved Session:\n{unproved}"
    );
    close_info(&harness, sidebar)?;
    // The test's writer constructs the history opencode would have written: the next reading is exact.
    seed_history(&harness, DEEPSEEK)?;
    open_info(&harness, sidebar, DEEPSEEK)?;
    let proved = info_shows(
        &harness,
        sidebar,
        DEEPSEEK,
        &[
            "cost: $0.02 · exact · session row",
            "raw 0.024387522000000002 USD",
            "window: 1,048,576 tokens · exact · models.dev catalog cache",
            "model: deepseek/deepseek-v4.1-flash · exact · latest request · provider openrouter",
        ],
    )?;
    ensure!(
        !proved.contains("ownership:"),
        "the history proves the Session's messages own:\n{proved}"
    );
    close_info(&harness, sidebar)?;
    let section = doctor_ledger(&harness)?;
    let source = section
        .iter()
        .find(|line| line.starts_with("opencode: "))
        .ok_or_else(|| anyhow!("an opencode source row:\n{}", section.join("\n")))?;
    ensure!(
        source.starts_with("opencode: reader opencode-sqlite 1 · database ")
            && source.ends_with(" · 3 tracked"),
        "doctor's opencode source row names its reader, database and tracked count:\n{source}"
    );
    ensure!(
        section
            .iter()
            .any(|line| line.starts_with("omp: reader omp-session 1 · ")),
        "omp has its reader (slice 3):\n{}",
        section.join("\n")
    );
    doctor_row_has(
        &harness,
        LOCAL,
        &[
            "turns 1",
            "tool calls 4",
            "input 34.8k",
            "output 532",
            "context left 97%",
            "cost $0.00",
            "model LOCAL",
            &format!("{} 139 ms", t.tool),
            &format!("{} 16.3 s", t.turn),
            &format!("{} ~15.7 s", t.model),
        ],
    )?;

    // 2. A real SQLite writer (constructed rows): the session row updated at an unchanged stamp,
    //    one more completed tool of 1000 ms.
    let db = database(&harness);
    let writer = Connection::open(&db)?;
    writer.execute(
        "UPDATE session SET tokens_output = tokens_output + 100 WHERE id = ?1",
        [LOCAL],
    )?;
    insert_tool(&writer, "prt_zzzj47tool", 1_769_816_061_000, 1000)?;
    open_info(&harness, sidebar, LOCAL)?;
    info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "output: 632 tokens · exact",
            "tool calls: 5 · exact",
            &format!("{}: 1.1 s · exact", t.tool),
        ],
    )?;
    doctor_row_has(
        &harness,
        LOCAL,
        &["output 632", "tool calls 5", &format!("{} 1.1 s", t.tool)],
    )?;

    // 3. Held work: the writer holds the database's lock (the cut's rollback journal) and writes;
    //    the journal's file event dirties the Card. The read is answered at once — unknown, the
    //    last reading kept — and the cockpit answers keys while the lock is held.
    let mode: String = writer.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
    ensure!(
        mode == "delete",
        "the cut keeps a rollback journal, got {mode}"
    );
    writer.execute_batch("BEGIN EXCLUSIVE")?;
    writer.execute(
        "UPDATE session SET tokens_output = tokens_output + 1 WHERE id = ?1",
        [LOCAL],
    )?;
    info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "ledger: opencode database · unknown · unreadable source",
            "turns: unknown · unreadable source",
            "last read",
        ],
    )?;
    close_info(&harness, sidebar)?;
    writer.execute_batch("COMMIT")?;
    open_info(&harness, sidebar, LOCAL)?;
    let recovered = info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "ledger: opencode database · generation ",
            "output: 633 tokens · exact",
        ],
    )?;
    ensure!(
        !recovered.contains("unreadable source"),
        "the commit's reading replaces the failure:\n{recovered}"
    );
    close_info(&harness, sidebar)?;

    // 4. Attach, Busy and Done unchanged: the e2e opencode stub runs LOCAL in a pane and reports
    //    through the real detached reporter, as the TUI and server plugins would.
    let stub = harness.opencode_stub_bin().to_string_lossy().into_owned();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&stub, "--session", LOCAL],
    )?;
    harness.wait_for_text(pane, "the opencode stub to be ready", |text| {
        text.contains("opencode fixture ready")
    })?;
    for kind in ["agentlemancer.session.attached", "session.status"] {
        harness.send_line(pane, &format!("hook {kind}"))?;
        harness.wait_for_text(pane, &format!("the stub to dispatch {kind}"), |text| {
            text.contains(&format!("hook {kind} for "))
        })?;
    }
    let attached = harness.wait_for("doctor to verify the stub's pane for LOCAL", |harness| {
        let report = harness.run_agentlemancer(&["doctor", "--explain", LOCAL])?;
        Ok(report
            .contains(&format!("pane {pane} (verified tick"))
            .then_some(report))
    })?;
    ensure!(
        attached.contains("agentlemancer.session.attached"),
        "the attach event is in doctor's events, under its own spelling:\n{attached}"
    );
    explained_state(&harness, LOCAL, "Busy")?;
    open_info(&harness, sidebar, LOCAL)?;
    info_shows(
        &harness,
        sidebar,
        LOCAL,
        &["tool calls: 5 · exact · tool parts", "output: 633 tokens"],
    )?;
    close_info(&harness, sidebar)?;
    harness.send_line(pane, "hook session.idle")?;
    harness.wait_for_text(pane, "the stub to dispatch session.idle", |text| {
        text.contains("hook session.idle for ")
    })?;
    // The Done mark is the cockpit's (a fresh `doctor --explain` process has no delivery watermark,
    // so it reads Idle): the claim is on the sidebar, as J21 and J22 make it. Plain's M row names
    // the harness (`oc`); immersive's first line carries the bar and the gold in its place
    // (ADR-0052, I24), so there the Done row is the world's only one — the stub dispatched
    // `session.idle` for LOCAL alone, whose `I` was just read.
    let plain = harness.presentation() == Some(Presentation::Plain);
    harness.wait_for_text(sidebar, "the opencode Card to read Done", |text| {
        agent_row(text, CardState::Done, "")
            .is_some_and(|row| !plain || row.split_whitespace().any(|word| word == "oc"))
    })?;

    // 5. A constructed fork (seed_fork): its copies carry one event each, so nothing proves them the
    //    fork's own and every owned fact reads unknown — its own pair's included — while the
    //    conversation reads; LOCAL's own `I` (read before and after) is unchanged; doctor agrees.
    open_info(&harness, sidebar, FORK)?;
    info_shows(
        &harness,
        sidebar,
        FORK,
        &[
            "ownership: ownership not proved for 5 of 6 assistant messages",
            "turns: 2 · exact · message rows",
            "tool calls: unknown · unsupported format",
            "input: unknown · unsupported format",
            "output: unknown · unsupported format",
            "cost: unknown · unsupported format",
        ],
    )?;
    close_info(&harness, sidebar)?;
    doctor_row_has(
        &harness,
        FORK,
        &[
            "turns 2",
            "tool calls ? (unsupported format)",
            "input ? (unsupported format)",
        ],
    )?;
    open_info(&harness, sidebar, LOCAL)?;
    info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "input: 34,789 tokens · exact · session row",
            "tool calls: 5 · exact · tool parts",
        ],
    )?;
    close_info(&harness, sidebar)?;
    doctor_row_has(&harness, LOCAL, &["tool calls 5", "output 633"])?;

    // 6. (Arc 20 slice 3, A8) A quiet live database settles. opencode runs its
    //    database in WAL mode and keeps it open; agentlemancer's own read-only connections open the
    //    `-wal` for write, and their closes must never dirty the Card. The test's writer turns the
    //    cut to WAL (constructed: the journal mode only), commits one change and stays open, as
    //    opencode does; then nothing writes. The reading must be current and stay current: every
    //    fresh look at `I` shows the same generation, never `stale`, and its age grows.
    writer.busy_timeout(Duration::from_secs(5))?;
    let mode: String = writer.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    ensure!(
        mode == "wal",
        "the test's writer could not turn the cut to WAL: {mode}"
    );
    writer.execute(
        "UPDATE session SET tokens_output = tokens_output + 1 WHERE id = ?1",
        [LOCAL],
    )?;
    ensure!(
        db.with_file_name("opencode.db-wal").exists(),
        "the committed change is in the WAL, as opencode's are"
    );
    open_info(&harness, sidebar, LOCAL)?;
    let settled = info_shows(
        &harness,
        sidebar,
        LOCAL,
        &[
            "ledger: opencode database · generation ",
            "output: 634 tokens · exact",
        ],
    )?;
    close_info(&harness, sidebar)?;
    let generation = header_generation(&settled)
        .with_context(|| format!("a current reading's generation:\n{settled}"))?;
    harness.wait_for_within(
        "the quiet database's reading to stay current while it ages to 5 s",
        Duration::from_secs(60),
        |harness| {
            let info = open_info(harness, sidebar, LOCAL)?;
            close_info(harness, sidebar)?;
            ensure!(
                !info.contains("stale") && header_generation(&info) == Some(generation),
                "agentlemancer's own reads dirtied a quiet database (defect a, slice 2):\n{info}"
            );
            Ok(reading_age_secs(&info).filter(|age| *age >= 5))
        },
    )?;
    drop(writer);
    Ok(())
}

/// The generation in `I`'s current ledger header (`ledger: … · generation <n>`), if current.
fn header_generation(info: &str) -> Option<u64> {
    let header = info.lines().find(|line| line.starts_with("ledger: "))?;
    if header.contains("stale") || header.contains("unknown") || header.contains("pending") {
        return None;
    }
    header.rsplit("generation ").next()?.trim().parse().ok()
}

/// The age of `I`'s current reading (`coverage: … · read <n>s ago`), in seconds; `None` past a
/// minute or when absent. The immersive narrow `I` draws its facts padded to the pane's width, so
/// the line's trailing cells are dropped before the suffix is read.
fn reading_age_secs(info: &str) -> Option<u64> {
    let coverage = info
        .lines()
        .find(|line| line.starts_with("coverage: "))?
        .trim_end();
    let age = coverage.rsplit("read ").next()?.strip_suffix(" ago")?;
    age.trim().strip_suffix('s')?.parse().ok()
}

// ================================================================================================
// L2.5 — the live protocol (the development machine; A5 in the run: it compiles and fails without its opt-in)
// ================================================================================================

/// The first executable named `name` on the test process's own `PATH`.
#[cfg(feature = "desk-checks")]
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Whether the LOCAL model's endpoint at `host` answers `GET /v1/models` naming `LOCAL`.
#[cfg(feature = "desk-checks")]
fn local_model_answers(host: &str) -> bool {
    let Some(address) = host.to_socket_addrs().ok().and_then(|mut all| all.next()) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(3)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!("GET /v1/models HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = stream.read_to_string(&mut body);
    body.contains("\"LOCAL\"")
}

/// The fixture-owned relay between opencode and the LOCAL endpoint: it forwards every
/// connection, except that while `armed` is above zero the next chat request is answered `503`
/// (a retryable failure) and `armed` counts down. `served` counts the 503s; `log` records each
/// request line and what was done with it.
struct Relay {
    port: u16,
    armed: Arc<AtomicU32>,
    served: Arc<AtomicU32>,
    #[cfg(feature = "desk-checks")]
    log: Arc<Mutex<Vec<String>>>,
}

impl Relay {
    fn start(upstream: &str) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let armed = Arc::new(AtomicU32::new(0));
        let served = Arc::new(AtomicU32::new(0));
        let log = Arc::new(Mutex::new(Vec::new()));
        let (a, s, l, up) = (
            armed.clone(),
            served.clone(),
            log.clone(),
            upstream.to_owned(),
        );
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (a, s, l, up) = (a.clone(), s.clone(), l.clone(), up.clone());
                std::thread::spawn(move || {
                    let _ = relay_one(client, &up, &a, &s, &l);
                });
            }
        });
        Ok(Self {
            port,
            armed,
            served,
            #[cfg(feature = "desk-checks")]
            log,
        })
    }
}

/// One relayed connection (D3): its request head is read; a chat request while armed is refused
/// with 503; otherwise the head — with `Connection: close` forced — and the body are piped to
/// `upstream`, and the response head comes back with `Connection: close` too, after which the
/// connection ends. So **every** request a client sends arrives on a connection of its own and is
/// seen here: a reused (keep-alive) connection can no longer carry an unseen second request.
fn relay_one(
    mut client: TcpStream,
    upstream: &str,
    armed: &AtomicU32,
    served: &AtomicU32,
    log: &Mutex<Vec<String>>,
) -> Result<()> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&head)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned();
    let chat = line.contains("/chat/completions");
    // Take one arming, if any is left (a compare-and-swap loop: two connections never both take
    // the last one).
    let mut left = armed.load(Ordering::SeqCst);
    let mut refuse = false;
    while chat && left > 0 {
        match armed.compare_exchange(left, left - 1, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => {
                refuse = true;
                break;
            }
            Err(now) => left = now,
        }
    }
    if refuse {
        served.fetch_add(1, Ordering::SeqCst);
        log.lock()
            .map_err(|_| anyhow!("relay log"))?
            .push(format!("503 {line}"));
        client.write_all(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\n\
              Content-Length: 2\r\nConnection: close\r\n\r\n{}",
        )?;
        let _ = client.shutdown(Shutdown::Both);
        return Ok(());
    }
    log.lock()
        .map_err(|_| anyhow!("relay log"))?
        .push(format!("forwarded {line}"));
    let mut upstream_stream = TcpStream::connect(upstream)?;
    upstream_stream.write_all(&with_connection_close(&head))?;
    let (mut from_client, mut to_server) = (client.try_clone()?, upstream_stream.try_clone()?);
    let upward = std::thread::spawn(move || {
        let _ = std::io::copy(&mut from_client, &mut to_server);
        let _ = to_server.shutdown(Shutdown::Write);
    });
    let _ = relay_response(&mut upstream_stream, &mut client);
    let _ = client.shutdown(Shutdown::Both);
    let _ = upward.join();
    Ok(())
}

/// `head` (a request or response head ending `\r\n\r\n`) with its `Connection` and `Keep-Alive`
/// headers replaced by `Connection: close`.
fn with_connection_close(head: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(head);
    let mut out = String::new();
    for (index, line) in text.split("\r\n").enumerate() {
        let lower = line.to_ascii_lowercase();
        if line.is_empty()
            || (index > 0 && (lower.starts_with("connection:") || lower.starts_with("keep-alive:")))
        {
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    out.into_bytes()
}

/// Copies the upstream's response to the client: its head rewritten to close, the rest verbatim.
fn relay_response(upstream: &mut TcpStream, client: &mut TcpStream) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if upstream.read(&mut byte)? == 0 {
            return client.write_all(&head);
        }
        head.push(byte[0]);
    }
    client.write_all(&with_connection_close(&head))?;
    std::io::copy(upstream, client).map(drop)
}

/// F-1: the runner's cleanup is bounded and observed. A leader that exits at once and leaves a
/// member in its group has the member killed (the group is signalled on the normal path too); a
/// leader still running at the deadline is a prompt error, naming the deadline and reporting no
/// cleanup failure, with its whole group dead. Nothing here reads `PATH`.
#[test]
fn run_bounded_kills_the_group_and_answers_within_its_deadline() -> Result<()> {
    let sh = |script: &str| {
        let mut command = Command::new("/bin/sh");
        command.env_clear().args(["-c", script]);
        command
    };
    let gone = |pid: &str| -> bool {
        // Dead means absent from `/proc`, or a zombie awaiting a reaper outside this process.
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let dead = match fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => true,
                Ok(stat) => stat
                    .rsplit_once(')')
                    .is_some_and(|(_, rest)| rest.trim_start().starts_with('Z')),
            };
            if dead || Instant::now() >= end {
                return dead;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    // A finished leader, a straggler left in its group.
    let output = run_bounded(
        sh("sleep 300 & echo $!"),
        "a leader that leaves a member",
        Duration::from_secs(30),
    )?;
    let member = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    ensure!(
        member.parse::<u32>().is_ok(),
        "the stand-in printed no pid: {member:?}"
    );
    ensure!(
        gone(&member),
        "the group's member {member} outlived the runner"
    );

    // A leader that outlives its deadline.
    let started = Instant::now();
    let error = run_bounded(
        sh("sleep 300 & echo $!; wait"),
        "a held leader",
        Duration::from_millis(300),
    )
    .err()
    .context("a leader running past its deadline must be an error")?;
    let said = format!("{error:#}");
    ensure!(
        started.elapsed() < Duration::from_secs(4),
        "the deadline answered after {:?}: {said}",
        started.elapsed()
    );
    ensure!(
        said.contains("did not finish within") && !said.contains("CLEANUP FAILED"),
        "unexpected error: {said}"
    );
    let member = said
        .split("stdout: \"")
        .nth(1)
        .and_then(|rest| rest.split("\\n").next())
        .map(str::to_owned)
        .context("the error names what the child had printed")?;
    ensure!(
        gone(&member),
        "the held group's member {member} outlived the runner"
    );
    Ok(())
}

/// D3's control (no opt-in, no wezterm): the relay against a stand-in upstream that keeps its
/// connections alive unless told to close. A client that offers keep-alive gets `Connection: close`
/// and then end-of-stream — nothing can be sent on that connection again — so the armed request,
/// on its new connection, is answered 503 and never reaches the upstream, and its retry (a third
/// connection) does.
#[test]
fn relay_closes_every_connection_after_its_response() -> Result<()> {
    let upstream = TcpListener::bind("127.0.0.1:0")?;
    let upstream_port = upstream.local_addr()?.port();
    let hits = Arc::new(AtomicU32::new(0));
    let upstream_hits = hits.clone();
    std::thread::spawn(move || {
        for stream in upstream.incoming().flatten() {
            let hits = upstream_hits.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                loop {
                    let mut head = Vec::new();
                    let mut byte = [0_u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        match stream.read(&mut byte) {
                            Ok(1) => head.push(byte[0]),
                            _ => return,
                        }
                    }
                    hits.fetch_add(1, Ordering::SeqCst);
                    let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
                    let length = text
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    let mut body = vec![0_u8; length];
                    if stream.read_exact(&mut body).is_err() {
                        return;
                    }
                    let close = text.contains("connection: close");
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: {}\r\n\r\nok",
                        if close { "close" } else { "keep-alive" }
                    );
                    if stream.write_all(reply.as_bytes()).is_err() || close {
                        return;
                    }
                }
            });
        }
    });
    let relay = Relay::start(&format!("127.0.0.1:{upstream_port}"))?;

    // One request over a fresh connection, offering keep-alive: the response head, after the relay
    // has ended the stream (a timeout there is the failure: the connection was left open).
    let ask = |what: &str| -> Result<String> {
        let mut stream = TcpStream::connect(("127.0.0.1", relay.port))?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.write_all(
            b"POST /v1/chat/completions HTTP/1.1\r\nHost: relay\r\nConnection: keep-alive\r\n\
              Content-Length: 2\r\n\r\n{}",
        )?;
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            ensure!(stream.read(&mut byte)? == 1, "{what}: no response head");
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let mut rest = Vec::new();
        stream
            .read_to_end(&mut rest)
            .with_context(|| format!("{what}: the relay left the connection open"))?;
        Ok(head)
    };

    let first = ask("request 1")?;
    ensure!(first.starts_with("HTTP/1.1 200"), "request 1: {first}");
    ensure!(
        first.to_ascii_lowercase().contains("connection: close"),
        "request 1's response must end its connection: {first}"
    );
    ensure!(
        hits.load(Ordering::SeqCst) == 1,
        "request 1 reached the upstream"
    );

    relay.armed.store(1, Ordering::SeqCst);
    let second = ask("request 2 (armed)")?;
    ensure!(
        second.starts_with("HTTP/1.1 503"),
        "request 2 was not refused: {second}"
    );
    ensure!(relay.served.load(Ordering::SeqCst) == 1, "one 503 served");
    ensure!(
        hits.load(Ordering::SeqCst) == 1,
        "the refused request never reached the upstream"
    );

    let third = ask("request 3 (the retry)")?;
    ensure!(third.starts_with("HTTP/1.1 200"), "the retry: {third}");
    ensure!(
        hits.load(Ordering::SeqCst) == 2,
        "the retry reached the upstream"
    );
    Ok(())
}

/// One row of opencode's database, as captured.
#[cfg(feature = "desk-checks")]
fn rows_of(db: &Path, session: &str) -> Result<Vec<Value>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::ZERO)?;
    let mut rows = Vec::new();
    let mut statement = conn.prepare(
        "SELECT json_object('cost', cost, 'tokens_input', tokens_input, 'tokens_output', \
         tokens_output, 'tokens_reasoning', tokens_reasoning, 'tokens_cache_read', \
         tokens_cache_read, 'tokens_cache_write', tokens_cache_write, 'model', model, 'revert', \
         revert, 'parent_id', parent_id, 'version', version) FROM session WHERE id = ?1 \
         OR parent_id = ?1",
    )?;
    for row in statement.query_map([session], |row| row.get::<_, String>(0))? {
        rows.push(json!({"table": "session", "row": serde_json::from_str::<Value>(&row?)?}));
    }
    // A message's own id stands in its `message_id` column, so the two tables read alike.
    for (table, owner) in [("message", "id"), ("part", "message_id")] {
        let mut statement = conn.prepare(&format!(
            "SELECT id, {owner}, data FROM {table} WHERE session_id = ?1 ORDER BY id"
        ))?;
        let found = statement.query_map([session], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        for row in found {
            let (id, message_id, data) = row?;
            rows.push(json!({"table": table, "id": id, "message_id": message_id,
                             "data": serde_json::from_str::<Value>(&data)?}));
        }
    }
    Ok(rows)
}

/// The test's own reading of one Session's rows (written independently of
/// the reader): what `I` must show.
#[derive(Debug, Default)]
#[cfg(feature = "desk-checks")]
struct Oracle {
    turns: u64,
    tools: u64,
    totals: [u64; 5],
    cost_zero: bool,
    context: Option<u64>,
    tool_ms: u64,
    turn_ms: u64,
    model_wall_ms: u64,
    tool_wall_ms: u64,
    model: Option<(String, String)>,
    finished_stop: u64,
}

#[cfg(feature = "desk-checks")]
fn oracle(rows: &[Value]) -> Result<Oracle> {
    let mut out = Oracle::default();
    let session = rows
        .iter()
        .find(|r| r["table"] == "session" && r["row"]["parent_id"].is_null())
        .context("the session row")?;
    let row = &session["row"];
    for (i, key) in [
        "tokens_input",
        "tokens_output",
        "tokens_reasoning",
        "tokens_cache_read",
        "tokens_cache_write",
    ]
    .iter()
    .enumerate()
    {
        out.totals[i] = row[key].as_u64().context("a token column")?;
    }
    out.cost_zero = row["cost"].as_f64() == Some(0.0);
    let messages: Vec<&Value> = rows.iter().filter(|r| r["table"] == "message").collect();
    let parts: Vec<&Value> = rows.iter().filter(|r| r["table"] == "part").collect();
    for message in &messages {
        let data = &message["data"];
        let owned: Vec<&&Value> = parts
            .iter()
            .filter(|p| p["message_id"] == message["id"])
            .collect();
        match data["role"].as_str() {
            Some("user") => {
                let text = owned.iter().any(|p| {
                    p["data"]["type"] == "text" && p["data"]["synthetic"].as_bool() != Some(true)
                });
                let compaction = owned.iter().any(|p| p["data"]["type"] == "compaction");
                if text && !compaction {
                    out.turns += 1;
                }
            }
            Some("assistant") => {
                if data["finish"] == "stop" && data["time"]["completed"].is_u64() {
                    out.finished_stop += 1;
                }
                if data["summary"].as_bool() != Some(true) {
                    out.model = Some((
                        data["providerID"].as_str().unwrap_or_default().to_owned(),
                        data["modelID"].as_str().unwrap_or_default().to_owned(),
                    ));
                }
            }
            _ => bail!("a message role the protocol does not know: {data}"),
        }
    }
    for part in &parts {
        let data = &part["data"];
        match data["type"].as_str() {
            Some("tool") => {
                out.tools += 1;
                let time = &data["state"]["time"];
                if let (Some(start), Some(end)) = (time["start"].as_u64(), time["end"].as_u64()) {
                    out.tool_ms += end - start;
                }
            }
            Some("step-finish") => {
                let t = &data["tokens"];
                out.context = Some(
                    t["input"].as_u64().context("step input")?
                        + t["cache"]["read"].as_u64().context("step cache read")?
                        + t["cache"]["write"].as_u64().context("step cache write")?,
                );
            }
            _ => {}
        }
    }
    let (turn_ms, model_wall_ms, tool_wall_ms) = rule_walls(&messages, &parts);
    out.turn_ms = turn_ms;
    out.model_wall_ms = model_wall_ms;
    out.tool_wall_ms = tool_wall_ms;
    Ok(out)
}

/// Rules Ob, Om and Ot over the rows, written independently of the reader: the
/// turn wall (a human start or a segment to the latest `completed` of the assistants answering
/// it), the model wall (each assistant with a `step-start`, from `created` to its latest
/// text/reasoning end or tool start) and the tool wall (each tool part's `state.time`), each the
/// union of its intervals in milliseconds.
#[cfg(feature = "desk-checks")]
fn rule_walls(messages: &[&Value], parts: &[&Value]) -> (u64, u64, u64) {
    let union = |mut spans: Vec<(u64, u64)>| -> u64 {
        spans.sort_unstable();
        let (mut total, mut reach) = (0, 0);
        for (start, end) in spans {
            let from = start.max(reach);
            if end > from {
                total += end - from;
            }
            reach = reach.max(end);
        }
        total
    };
    let of = |id: &Value| -> Vec<&Value> {
        parts
            .iter()
            .copied()
            .filter(|p| p["message_id"] == *id)
            .collect()
    };
    let (mut turns, mut requests, mut tools) = (Vec::new(), Vec::new(), Vec::new());
    for message in messages {
        let data = &message["data"];
        let owned = of(&message["id"]);
        match data["role"].as_str() {
            Some("user") => {
                let texts: Vec<&&Value> = owned
                    .iter()
                    .filter(|p| p["data"]["type"] == "text")
                    .collect();
                let synthetic = |p: &&&Value| p["data"]["synthetic"].as_bool() == Some(true);
                let human = texts.iter().any(|p| !synthetic(p))
                    || owned.iter().any(|p| p["data"]["type"] == "subtask");
                let segment = !texts.is_empty() && texts.iter().all(synthetic);
                let compaction = owned.iter().any(|p| p["data"]["type"] == "compaction");
                let ends: Vec<u64> = messages
                    .iter()
                    .filter(|m| {
                        m["data"]["role"] == "assistant" && m["data"]["parentID"] == message["id"]
                    })
                    .filter_map(|m| m["data"]["time"]["completed"].as_u64())
                    .collect();
                if (human || segment)
                    && !compaction
                    && let (Some(start), Some(end)) =
                        (data["time"]["created"].as_u64(), ends.into_iter().max())
                {
                    turns.push((start, end));
                }
            }
            Some("assistant") if owned.iter().any(|p| p["data"]["type"] == "step-start") => {
                let end = owned
                    .iter()
                    .filter_map(|p| match p["data"]["type"].as_str() {
                        Some("text" | "reasoning") => p["data"]["time"]["end"].as_u64(),
                        Some("tool") => p["data"]["state"]["time"]["start"].as_u64(),
                        _ => None,
                    })
                    .max();
                if let (Some(start), Some(end)) = (data["time"]["created"].as_u64(), end) {
                    requests.push((start, end));
                }
            }
            _ => {}
        }
    }
    for part in parts {
        let data = &part["data"];
        if data["type"] == "tool" && !matches!(data["tool"].as_str(), Some("question" | "task")) {
            let time = &data["state"]["time"];
            if let (Some(start), Some(end)) = (time["start"].as_u64(), time["end"].as_u64()) {
                tools.push((start, end));
            }
        }
    }
    (union(turns), union(requests), union(tools))
}

/// What a fork's copies are, by **content correspondence** with its origin — independent of the
/// observer's rule (opencode's event history): `Session.fork` copies each message with its data
/// unchanged but for its ids, so the fork's leading messages that equal the origin's, in time order,
/// are the copies; every later message is the fork's own.
#[derive(Debug, Default)]
#[cfg(feature = "desk-checks")]
struct ForkOracle {
    inherited: u64,
    copied_assistants: BTreeSet<String>,
    own_assistants: BTreeSet<String>,
    own_steps: u64,
}

#[cfg(feature = "desk-checks")]
fn fork_oracle(origin: &[Value], fork: &[Value]) -> Result<ForkOracle> {
    fn comparable(data: &Value) -> Value {
        let mut data = data.clone();
        if let Some(object) = data.as_object_mut() {
            for key in ["parentID", "id", "sessionID"] {
                object.remove(key);
            }
        }
        data
    }
    let messages = |rows: &[Value]| {
        let mut found: Vec<Value> = rows
            .iter()
            .filter(|row| row["table"] == "message")
            .cloned()
            .collect();
        found.sort_by_key(|row| row["data"]["time"]["created"].as_u64().unwrap_or(0));
        found
    };
    let (origin_messages, fork_messages) = (messages(origin), messages(fork));
    let inherited = origin_messages
        .iter()
        .zip(&fork_messages)
        .take_while(|(a, b)| comparable(&a["data"]) == comparable(&b["data"]))
        .count();
    ensure!(
        inherited > 0,
        "the fork copied none of its origin's messages"
    );
    let mut out = ForkOracle {
        inherited: inherited as u64,
        ..ForkOracle::default()
    };
    for (i, row) in fork_messages.iter().enumerate() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        if row["data"]["role"] != "assistant" {
            continue;
        }
        if i < inherited {
            out.copied_assistants.insert(id.to_owned());
        } else {
            out.own_assistants.insert(id.to_owned());
        }
    }
    for part in fork.iter().filter(|row| row["table"] == "part") {
        let owner = part["message_id"].as_str().unwrap_or_default();
        if out.own_assistants.contains(owner) && part["data"]["type"] == "step-finish" {
            out.own_steps += 1;
        }
    }
    Ok(out)
}

/// The `message.updated.1` history of `aggregate` in opencode's own database, read-only: per message
/// id, one entry per event in `seq` order — whether that event already carries `time.completed`.
#[cfg(feature = "desk-checks")]
fn events_of(db: &Path, aggregate: &str) -> Result<BTreeMap<String, Vec<bool>>> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::ZERO)?;
    let mut statement = conn.prepare(
        "SELECT data FROM event WHERE aggregate_id = ?1 AND type = 'message.updated.1' ORDER BY seq",
    )?;
    let mut out: BTreeMap<String, Vec<bool>> = BTreeMap::new();
    for data in statement.query_map([aggregate], |row| row.get::<_, String>(0))? {
        let data: Value = serde_json::from_str(&data?)?;
        let id = data["info"]["id"]
            .as_str()
            .context("an event's message id")?
            .to_owned();
        out.entry(id)
            .or_default()
            .push(!data["info"]["time"]["completed"].is_null());
    }
    Ok(out)
}

/// `ledger::words`' duration, for a whole number of ms.
#[cfg(feature = "desk-checks")]
fn duration_words(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        let tenths = (ms + 50) / 100;
        format!("{}.{} s", tenths / 10, tenths % 10)
    }
}

/// `ledger::words`' comma-grouped integer.
#[cfg(feature = "desk-checks")]
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(feature = "desk-checks")]
fn require(var: &str, what: &str) -> Result<String> {
    std::env::var(var)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            anyhow!("${var} is unset: live_protocol needs {what}; it fails, it never skips")
        })
}

#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature): real opencode 1.18.29, the LOCAL model, bwrap"]
fn live_protocol() -> Result<()> {
    let host = require(
        LOCAL_MODEL_VAR,
        "the LOCAL model's OpenAI-compatible endpoint (host:port)",
    )?;
    let capture = PathBuf::from(require(
        CAPTURE_VAR,
        "an empty capture directory (absolute)",
    )?);
    ensure!(
        capture.is_absolute(),
        "${CAPTURE_VAR} must be absolute: {}",
        capture.display()
    );
    fs::create_dir_all(&capture)?;
    ensure!(
        fs::read_dir(&capture)?.next().is_none(),
        "${CAPTURE_VAR} must name an empty directory: {}",
        capture.display()
    );
    ensure!(
        local_model_answers(&host),
        "the LOCAL model's endpoint at {host} does not answer GET /v1/models with LOCAL"
    );
    let opencode = on_path("opencode").context("there is no `opencode` on PATH")?;
    let bwrap = live_sandbox::usable_bwrap().context("the live opencode's sandbox")?;
    let harness =
        Harness::start()?.context("no usable wezterm: live_protocol fails, it never skips")?;
    let canary = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "live-opencode-ledger-canary-{}",
        std::process::id()
    ));
    live_sandbox::prove_sandbox(&harness, &bwrap, &canary)?;
    let opencode = opencode.to_string_lossy().into_owned();

    // The version, asked inside the sandbox with the harness's sealed environment.
    let argv = live_sandbox::sandbox_argv(&harness, &bwrap, &[&opencode, "--version"]);
    let (program, rest) = argv.split_first().context("a sandbox argv")?;
    let mut command = Command::new(program);
    command.args(rest);
    harness.seal_env(&mut command);
    let version = run_bounded(command, "`opencode --version`", NATIVE_QUICK)?;
    let version = String::from_utf8_lossy(&version.stdout).trim().to_owned();
    fs::write(capture.join("version.txt"), format!("{version}\n"))?;
    ensure!(
        version == OPENCODE_VERSION,
        "live_protocol measures opencode {OPENCODE_VERSION}; `opencode --version` says {version:?}"
    );

    // The model config: JSONC (a comment, a trailing comma), the custom window 262,144, the base
    // URL the relay.
    let relay = Relay::start(&host)?;
    let config_dir = harness.xdg_config_dir().join("opencode");
    fs::create_dir_all(&config_dir)?;
    let config = format!(
        "// live_protocol's own config\n{{ \"$schema\": \"https://opencode.ai/config.json\",\n  \
         \"autoupdate\": false, \"share\": \"disabled\",\n  \"provider\": {{ \"local\": {{ \
         \"npm\": \"@ai-sdk/openai-compatible\", \"name\": \"LOCAL\",\n    \"options\": {{ \
         \"baseURL\": \"http://127.0.0.1:{}/v1\", \"apiKey\": \"none\" }},\n    \"models\": {{ \
         \"LOCAL\": {{ \"name\": \"LOCAL\", \"tool_call\": true, \"limit\": {{ \"context\": 262144, \
         \"output\": 32768 }}, }} }} }} }},\n  \"model\": \"local/LOCAL\", \"small_model\": \
         \"local/LOCAL\",\n  \"permission\": {{ \"bash\": \"allow\", \"edit\": \"deny\", \
         \"webfetch\": \"deny\" }},\n}}\n",
        relay.port
    );
    fs::write(config_dir.join("opencode.jsonc"), &config)?;
    fs::write(capture.join("opencode.jsonc"), &config)?;

    // A second, higher-precedence layer — the project's own `opencode.json` in the work folder —
    // gives the same model a smaller window. Which layer wins is opencode's to say, not this test's:
    // the oracles below are opencode's own commands, run inside the same sandbox with the sealed
    // environment and the work folder as cwd (P4: never derived from the config text above).
    let project_config = format!(
        "{}\n",
        json!({"provider": {"local": {"models": {"LOCAL": {"limit":
            {"context": 131_072, "output": 32_768}}}}}})
    );
    fs::write(harness.work_dir().join("opencode.json"), &project_config)?;
    fs::write(capture.join("opencode-project.json"), &project_config)?;
    let native_within = |deadline: Duration, args: &[&str]| -> Result<String> {
        let mut argv: Vec<&str> = vec![opencode.as_str()];
        argv.extend_from_slice(args);
        let full = live_sandbox::sandbox_argv(&harness, &bwrap, &argv);
        let (program, rest) = full.split_first().context("a sandbox argv")?;
        let mut command = Command::new(program);
        command.args(rest).current_dir(harness.work_dir());
        harness.seal_env(&mut command);
        let output = run_bounded(command, &format!("`opencode {}`", args.join(" ")), deadline)?;
        ensure!(
            output.status.success(),
            "`opencode {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let native = |args: &[&str]| native_within(NATIVE_QUICK, args);
    let paths = native(&["debug", "paths"])?;
    fs::write(capture.join("paths.txt"), &paths)?;
    let native_path = |name: &str| -> Option<PathBuf> {
        paths.lines().find_map(|line| {
            let (key, value) = line.split_once(char::is_whitespace)?;
            (key == name).then(|| PathBuf::from(value.trim()))
        })
    };
    ensure!(
        native_path("config") == Some(config_dir.clone())
            && native_path("data") == Some(harness.xdg_data_dir().join("opencode"))
            && native_path("cache") == Some(home(&harness)?.join(".cache/opencode")),
        "P4: opencode's own roots are not the ones the observer is given:\n{paths}"
    );
    fs::write(
        capture.join("native-config.json"),
        native(&["debug", "config"])?,
    )?;
    let models = native(&["models", "local", "--verbose"])?;
    fs::write(capture.join("native-models.txt"), &models)?;
    let start = models
        .find('{')
        .context("`opencode models local --verbose` printed no model")?;
    let native_model: Value = serde_json::Deserializer::from_str(&models[start..])
        .into_iter::<Value>()
        .next()
        .context("a model object")??;
    let native_window = native_model["limit"]["context"]
        .as_u64()
        .context("opencode's effective limit.context")?;
    ensure!(
        native_window == 131_072,
        "the two-layer setup must make the project layer win natively (global 262144, project \
         131072): opencode itself reports {native_window}"
    );
    harness.run_agentlemancer(&["integration", "install", "opencode", "--yes"])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let argv = live_sandbox::sandbox_argv(&harness, &bwrap, &[&opencode]);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &argv)?;
    let long = Duration::from_secs(300);
    // opencode's first draw in this private headless mux took about 75 s at slice 2's desk; in the
    // operator's own WezTerm the same fresh start draws in 1.6-4.0 s, with or without the
    // Integration's plugin and with or without bwrap (measured 2026-10-29), so the wait belongs to
    // the headless terminal, cause not proved. The bound is the step's own activity:
    // wait while opencode's log and cache folders keep changing, fail after
    // FIRST_DRAW_IDLE of no change and no draw (J40's measured TUI-only start), and never past
    // FIRST_DRAW_CAP.
    let watched = [
        harness.xdg_data_dir().join("opencode/log"),
        home(&harness)?.join(".cache/opencode"),
    ];
    let started = Instant::now();
    let mut last_progress = (folder_activity(&watched), Instant::now());
    // `Some(true)`: drawn; `Some(false)`: idle past the bound (an `Err` would only be retried).
    let drawn = harness.wait_for_within("the opencode TUI to draw", FIRST_DRAW_CAP, |harness| {
        if harness.text(pane)?.contains("Ask anything") {
            return Ok(Some(true));
        }
        let now = folder_activity(&watched);
        if now != last_progress.0 {
            last_progress = (now, Instant::now());
        }
        Ok((last_progress.1.elapsed() >= FIRST_DRAW_IDLE).then_some(false))
    })?;
    ensure!(
        drawn,
        "opencode drew nothing and changed nothing in its log or cache for {FIRST_DRAW_IDLE:?} \
         ({:?} since its start)",
        started.elapsed()
    );
    let db = database(&harness);

    // Prompt 1: accepted, with a timed tool.
    let prompt =
        "Use the bash tool exactly once to run `sleep 1`, then reply with the single word done.";
    harness.send(pane, prompt)?;
    harness.wait_for_text(pane, "the typed first prompt", |text| {
        text.contains("sleep 1")
    })?;
    harness.send(pane, "\r")?;
    let session: String = harness.wait_for_within("opencode's Session row", long, |_| {
        if !db.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::ZERO)?;
        Ok(conn
            .query_row(
                "SELECT id FROM session WHERE parent_id IS NULL LIMIT 1",
                [],
                |row| row.get(0),
            )
            .ok())
    })?;
    let after_first =
        harness.wait_for_within("prompt 1's timed tool and final answer", long, |_| {
            let Ok(rows) = rows_of(&db, &session) else {
                return Ok(None);
            };
            let o = oracle(&rows)?;
            Ok((o.tools >= 1 && o.tool_ms >= 1000 && o.finished_stop >= 1).then_some(rows))
        })?;
    write_rows(&capture.join("rows-1.jsonl"), &after_first)?;

    // Prompt 2: retried — the relay answers its first chat request 503.
    harness.wait_for_text_within(pane, "opencode to stop working", long, |text| {
        !text.contains("esc interrupt")
    })?;
    relay.armed.store(1, Ordering::SeqCst);
    harness.send(pane, "Reply with the single word again.")?;
    harness.wait_for_text(pane, "the typed second prompt", |text| {
        text.contains("word again")
    })?;
    harness.send(pane, "\r")?;
    let after_second = harness.wait_for_within("prompt 2, retried, to finish", long, |_| {
        let Ok(rows) = rows_of(&db, &session) else {
            return Ok(None);
        };
        let o = oracle(&rows)?;
        Ok(
            (relay.served.load(Ordering::SeqCst) == 1 && o.turns == 2 && o.finished_stop >= 2)
                .then_some(rows),
        )
    })?;
    write_rows(&capture.join("rows-2.jsonl"), &after_second)?;
    let schema: Vec<String> = {
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let mut statement =
            conn.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    fs::write(capture.join("schema.sql"), schema.join(";\n") + ";\n")?;
    fs::write(
        capture.join("relay.log"),
        relay
            .log
            .lock()
            .map_err(|_| anyhow!("relay log"))?
            .join("\n")
            + "\n",
    )?;

    // The comparison: the cockpit's current `I` block and doctor's row against the rows.
    let o = oracle(&after_second)?;
    ensure!(
        o.turns == 2,
        "P3: two prompts were sent, the rows hold {} turns",
        o.turns
    );
    let (provider, model) = o.model.clone().context("the latest request's model")?;
    ensure!(
        (provider.as_str(), model.as_str()) == ("local", "LOCAL"),
        "the LOCAL model ran"
    );
    let context = o.context.context("a completed request's context")?;
    let left = native_window
        .checked_sub(context)
        .context("inside the window")?;
    let percent = (left * 200 + native_window) / (2 * native_window);
    let [input, output, reasoning, read, write] = o.totals;
    let pieces = vec![
        ("P3", format!("turns: {} · exact", o.turns)),
        ("P3", format!("tool calls: {} · exact", o.tools)),
        (
            "totals",
            format!("input: {} tokens · exact · session row", grouped(input)),
        ),
        (
            "totals",
            format!("output: {} tokens · exact · session row", grouped(output)),
        ),
        (
            "totals",
            format!("reasoning: {} tokens · exact", grouped(reasoning)),
        ),
        (
            "totals",
            format!("cache read: {} tokens · exact", grouped(read)),
        ),
        (
            "totals",
            format!("cache write: {} tokens · exact", grouped(write)),
        ),
        (
            "P4",
            format!(
                "window: {} tokens · exact · opencode config",
                grouped(native_window)
            ),
        ),
        (
            "P4",
            format!(
                "context left: {percent}% · {} of {} tokens used",
                grouped(context),
                grouped(native_window)
            ),
        ),
        (
            "cost",
            "cost: $0.00 · exact · session row · raw 0 USD".to_owned(),
        ),
        (
            "model",
            "model: LOCAL · exact · latest request · provider local".to_owned(),
        ),
        (
            "P5",
            format!(
                "{}: {} · exact",
                timing_words(&harness).tool,
                duration_words(o.tool_wall_ms)
            ),
        ),
        ("P5", format!("raw {} ms", o.tool_wall_ms)),
        (
            "P5",
            format!(
                "{}: {} · exact · message rows · raw {} ms",
                timing_words(&harness).turn,
                duration_words(o.turn_ms),
                o.turn_ms
            ),
        ),
        (
            "P5",
            format!(
                "{}: {} · estimated · message and part rows · raw {} ms",
                timing_words(&harness).model,
                duration_words(o.model_wall_ms),
                o.model_wall_ms
            ),
        ),
    ];
    ensure!(o.cost_zero, "the LOCAL model records cost 0");
    let screen = open_info(&harness, sidebar, &session)?;
    let shown = harness
        .wait_for_info_within(sidebar, "the current opencode ledger block", long, |text| {
            text.contains(&format!("session {session}"))
                && text.contains("ledger: opencode database · generation ")
                && pieces
                    .iter()
                    .all(|(_, piece)| text.contains(piece.as_str()))
        })
        .map_err(|error| {
            let missing: BTreeSet<&str> = pieces
                .iter()
                .filter(|(_, piece)| !screen.contains(piece.as_str()))
                .map(|(claim, _)| *claim)
                .collect();
            error.context(format!("claims the observer disagrees with: {missing:?}"))
        })?;
    fs::write(capture.join("info.txt"), &shown)?;
    let row = doctor_row_has(
        &harness,
        &session,
        &[
            &format!("turns {}", o.turns),
            &format!("tool calls {}", o.tools),
            "cost $0.00",
            &format!("context left {percent}%"),
        ],
    )?;
    fs::write(capture.join("doctor-row.txt"), format!("{row}\n"))?;

    // The real fork (R1): `opencode run --session <S> --fork`, a one-shot child in the same sandbox.
    // Its copied assistant messages, by content correspondence with the origin (equal but for their
    // ids), are what a second cockpit must report as not proved — while the origin's block is
    // unchanged — and the proof's premise is checked on the native event rows: each copy has exactly
    // one `message.updated.1` event, each own message two or more, the first in progress.
    native_within(
        long,
        &[
            "run",
            "--session",
            &session,
            "--fork",
            "--model",
            "local/LOCAL",
            "Reply with the single word fork.",
        ],
    )?;
    let fork: String = harness.wait_for_within("the fork's Session row", long, |_| {
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(Duration::ZERO)?;
        Ok(conn
            .query_row(
                "SELECT id FROM session WHERE parent_id IS NULL AND id != ?1 \
                 ORDER BY time_created DESC LIMIT 1",
                [&session],
                |row| row.get(0),
            )
            .ok())
    })?;
    let fork_rows = harness.wait_for_within("the fork's own answer", long, |_| {
        let Ok(rows) = rows_of(&db, &fork) else {
            return Ok(None);
        };
        Ok(fork_oracle(&after_second, &rows)
            .ok()
            .filter(|own| own.own_steps >= 1)
            .map(|_| rows))
    })?;
    write_rows(&capture.join("rows-fork.jsonl"), &fork_rows)?;
    let own = fork_oracle(&after_second, &fork_rows)?;
    harness.track_opencode(&[session.as_str(), fork.as_str()])?;
    let second = harness.start_agentlemancer(Placement::NewTab)?;
    let events = harness.wait_for_within(
        "the fork's own messages to carry their history",
        long,
        |_| {
            let events = events_of(&db, &fork)?;
            Ok(own
                .own_assistants
                .iter()
                .all(|id| events.get(id).is_some_and(|seen| seen.len() >= 2))
                .then_some(events))
        },
    )?;
    for id in &own.copied_assistants {
        ensure!(
            events.get(id).map(Vec::len) == Some(1),
            "premise: the copied message {id} must have exactly one event, got {:?}",
            events.get(id)
        );
    }
    for id in &own.own_assistants {
        let seen = events.get(id).cloned().unwrap_or_default();
        ensure!(
            seen.len() >= 2 && !seen[0],
            "premise: the fork's own message {id} must have two or more events, the first in \
             progress, got {seen:?}"
        );
    }
    fs::write(
        capture.join("fork-events.json"),
        serde_json::to_string_pretty(&events)?,
    )?;
    fs::write(
        capture.join("fork-oracle.txt"),
        format!(
            "{} copied messages, {} copied assistant messages, {} own\n",
            own.inherited,
            own.copied_assistants.len(),
            own.own_assistants.len()
        ),
    )?;
    let copied = own.copied_assistants.len();
    let all = copied + own.own_assistants.len();
    let fork_pieces = [
        format!("ownership: ownership not proved for {copied} of {all} assistant messages"),
        "input: unknown · unsupported format".to_owned(),
        "output: unknown · unsupported format".to_owned(),
        "cost: unknown · unsupported format".to_owned(),
        "tool calls: unknown · unsupported format".to_owned(),
    ];
    open_info(&harness, second, &fork)?;
    let pieces_ref: Vec<&str> = fork_pieces.iter().map(String::as_str).collect();
    let fork_info = info_shows(&harness, second, &fork, &pieces_ref).map_err(|error| {
        error.context("ownership: the observer's fork block disagrees with the content oracle")
    })?;
    fs::write(capture.join("info-fork.txt"), &fork_info)?;
    close_info(&harness, second)?;
    open_info(&harness, second, &session)?;
    let origin_pieces: Vec<&str> = pieces.iter().map(|(_, piece)| piece.as_str()).collect();
    info_shows(&harness, second, &session, &origin_pieces)
        .map_err(|error| error.context("the origin's block changed after its fork was read"))?;
    Ok(())
}

#[cfg(feature = "desk-checks")]
fn write_rows(path: &Path, rows: &[Value]) -> Result<()> {
    let mut text = String::new();
    for row in rows {
        text.push_str(&row.to_string());
        text.push('\n');
    }
    fs::write(path, text)?;
    Ok(())
}
