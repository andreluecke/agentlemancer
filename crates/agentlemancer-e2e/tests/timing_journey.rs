//! **J56 — one set of timing stats for every Harness, through the real lane, cockpit, `I` and
//! doctor** (Arc 21 slice 2; ADR-0049's 2026-11-08 addendum).
//!
//! A real agentlemancer in a private headless `WezTerm` over three native trees — Claude Code D1 (with
//! its hook payloads as event history), opencode D3 (the root family, its event log and its
//! whole-session fork) and omp D4 (P, its advisor and subagent, and the fork F) — plus one
//! constructed Claude Code Session for the event-only append:
//!
//! 1. every tree's four stats in the complete `I`: wall and busy each with its own quality, source
//!    and raw exact milliseconds, the timing notes, in the run's vocabulary; doctor agrees;
//! 2. the idle gaps out and the waits in (omp P, D1), a fork's copies owned by nobody but their
//!    origin (omp F, opencode's fork);
//! 3. **C6**: omp P seeded as it was at D4's step s04b, then rewritten in place to its final bytes
//!    (D4 O9): the lane rebuilds — a newer generation whose facts equal a fresh doctor's — never an
//!    append read over shifted bytes. Run first: F's copies are matched against P's final records;
//! 4. **T9.6**: an event-only append — hook lines for a transcript that does not change — moves the
//!    constructed Session's tool time and its quality;
//! 5. a second instance (a restart) reads the same facts from a cold start; keys stay answered.
//!
//! Further journeys, each its own test:
//!
//! 6. **D2 class, T9.6** `j56_event_history_replacement_*`: D3's event log split over an archive
//!    (carrying a skipped line) and the live file; the live file replaced by a new inode, truncated
//!    in place, rotated, and the archive replaced by a clean one — every read the real lane's, every
//!    value against D3's hand total (84,771 ms) and a cold doctor, so a restart's replay can neither
//!    drop an unchanged archive's waits nor its skipped line;
//! 7. **T9.2** `j56_claude_deferral_turn_walls_*`: D5's nine sessions' turn wall to the millisecond;
//! 8. **T9.3** `j56_opencode_every_o3_turn_kind_*` (the database cut after each of D3's 21 turns) and
//!    `j56_opencode_a_child_inserted_*` (a real SQLite writer between two lane reads);
//! 9. **T9.7** `j56_the_four_stats_hold_at_every_cut_*`: the real cockpit resized to every cut — `I`
//!    in order with its notes, the pane's detail with compact marks and no timing-reason prose, no
//!    timing on any list row.
//!
//! Expected values are ADR-0049's 2026-11-08 recipes over the committed fixtures, cross-checked by
//! an independent oracle and D1–D5's own tables; constructed records say so. Nothing here
//! touches the operator's HOME, `PI_CODING_AGENT_DIR`, Claude Code's home, opencode data or `WezTerm`.
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test timing_journey -- --ignored --test-threads=1
//! ```
#![expect(
    clippy::too_many_lines,
    reason = "each journey is one story told end to end"
)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::lexicon::Words;
use agentlemancer_e2e::{
    Harness, Placement, agent_rows, detail_column, info_overlay_open, list_column, window_cols_lua,
};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use rusqlite::Connection;

const D1: &str = "58b6b221-d9b7-406c-ba3c-27b156b94c28";
const OC_ROOT: &str = "ses_e44b67af1ffeEFt7vK11pfocuU";
const OC_FORK: &str = "ses_e44a57ffdffeg1QSg9mdMi3q1t";
const OMP_P: &str = "01a1bb48-34eb-736e-8df4-691f2882bc5b";
const OMP_F: &str = "01a1bb58-fa88-75c3-ae09-1079a2d71a0e";
const OMP_SLUG: &str = "--work-arc21-capture-scratch--";
const P_FILE: &str = "2026-11-08T13-10-33-963Z_01a1bb48-34eb-736e-8df4-691f2882bc5b.jsonl";
const NATIVE_CWD: &str = "/work/arc21-capture/scratch";
/// The constructed Claude Code Session of step 4.
const APPEND: &str = "0a956000-0000-4000-8000-000000000001";

macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}
macro_rules! wide_harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(240))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../agentlemancer-agents/tests/fixtures")
}

/// The four stats' labels and `busy` in the run's vocabulary (ADR-0049's amendment, T5).
struct Labels {
    turn: &'static str,
    model: &'static str,
    tool: &'static str,
    waiting: &'static str,
}

const fn labels(words: Words) -> Labels {
    match words {
        Words::Plain => Labels {
            turn: "turn time",
            model: "model time",
            tool: "tool time",
            waiting: "waiting time",
        },
        Words::Necromancer => Labels {
            turn: "in service",
            model: "pondering",
            tool: "handiwork",
            waiting: "awaiting",
        },
    }
}

/// `text` with the native capture folder replaced by the harness's work folder (constructed: that
/// one value, so the Catalog files every native Session under the harness's project).
fn at_work(harness: &Harness, text: &str) -> Result<String> {
    let work = harness.work_dir();
    let work = work.to_str().context("a UTF-8 work folder")?;
    Ok(text.replace(NATIVE_CWD, work))
}

/// How a copied file's bytes are mapped on their way into the harness.
type MapBytes<'a> = &'a dyn Fn(&Path, Vec<u8>) -> Result<Vec<u8>>;

fn copy_tree(from: &Path, to: &Path, map: MapBytes<'_>) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target, map)?;
        } else {
            fs::write(&target, map(&entry.path(), fs::read(entry.path())?)?)?;
        }
    }
    Ok(())
}

/// D1's transcripts under the harness's Claude home, and its `PostToolUse`/`PostToolUseFailure`
/// payloads as agentlemancer event-log lines in the reviewed T4 wire form (constructed from D1's
/// native payloads exactly as the reporter maps them).
fn seed_claude(harness: &Harness) -> Result<()> {
    let work = harness.work_dir();
    let slug = agentlemancer_agents::claude_code::project_dir_name(&work);
    let source = fixtures().join("claude-ledger-d1/projects/-work-arc21-capture-scratch");
    copy_tree(
        &source,
        &harness.claude_home().join("projects").join(&slug),
        &|_, bytes| Ok(at_work(harness, &String::from_utf8(bytes)?)?.into_bytes()),
    )?;
    let hooks = fs::read_to_string(fixtures().join("claude-ledger-d1/hooks.jsonl"))?;
    let mut lines = String::new();
    for record in hooks.lines() {
        let record: serde_json::Value = serde_json::from_str(record)?;
        let kind = record["argv1"].as_str().unwrap_or_default();
        if kind != "PostToolUse" && kind != "PostToolUseFailure" {
            continue;
        }
        let raw: serde_json::Value =
            serde_json::from_str(record["raw"].as_str().context("a raw payload")?)?;
        let mut event = serde_json::json!({
            "v": 1, "program": "claude-code", "session": raw["session_id"], "kind": kind,
            "cwd": work, "pane": null,
            "at": record["recv_ns"].as_u64().context("recv_ns")? / 1_000_000,
            "tool": raw["tool_name"], "tool_use_id": raw["tool_use_id"],
            "duration_ms": raw["duration_ms"],
        });
        if let Some(agent) = raw.get("agent_id") {
            event["agent_id"] = agent.clone();
        }
        writeln!(lines, "{event}")?;
    }
    fs::create_dir_all(harness.events_root())?;
    fs::write(
        harness
            .events_root()
            .join(format!("claude-code-{D1}.jsonl")),
        lines,
    )?;
    Ok(())
}

/// D3's database (its `session.directory` the harness's work folder — constructed: that one
/// column, as J47 does) and its event log.
fn seed_opencode(harness: &Harness) -> Result<()> {
    let db = harness.xdg_data_dir().join("opencode/opencode.db");
    fs::create_dir_all(db.parent().context("a database folder")?)?;
    fs::copy(fixtures().join("opencode-d3/opencode.db"), &db)?;
    Connection::open(&db)?.execute(
        "UPDATE session SET directory = ?1",
        [harness.work_dir().to_string_lossy().as_ref()],
    )?;
    fs::create_dir_all(harness.events_root())?;
    for entry in fs::read_dir(fixtures().join("opencode-d3/events"))? {
        let entry = entry?;
        let text = fs::read_to_string(entry.path())?;
        fs::write(
            harness.events_root().join(entry.file_name()),
            at_work(harness, &text)?,
        )?;
    }
    Ok(())
}

fn omp_session(harness: &Harness, file: &str) -> PathBuf {
    harness
        .omp_agent_dir()
        .join("sessions")
        .join(OMP_SLUG)
        .join(file)
}

/// D4's P (as it was at step s04b), F, and both session folders.
fn seed_omp(harness: &Harness) -> Result<()> {
    let source = fixtures().join("omp-d4/sessions").join(OMP_SLUG);
    copy_tree(
        &source,
        &harness.omp_agent_dir().join("sessions").join(OMP_SLUG),
        &|_, bytes| Ok(at_work(harness, &String::from_utf8(bytes)?)?.into_bytes()),
    )?;
    let s04b = fs::read_to_string(fixtures().join("omp-d4/steps/s04b-ask-timed").join(P_FILE))?;
    fs::write(omp_session(harness, P_FILE), at_work(harness, &s04b)?)?;
    Ok(())
}

/// The final P bytes written over the s04b file in place: same inode, the earlier lines rewritten
/// and the rest appended, as omp 18.18 did (D4 O9).
fn rewrite_p_in_place(harness: &Harness) -> Result<()> {
    let final_bytes = fs::read_to_string(
        fixtures()
            .join("omp-d4/sessions")
            .join(OMP_SLUG)
            .join(P_FILE),
    )?;
    let path = omp_session(harness, P_FILE);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&path)?;
    std::io::Write::write_all(&mut file, at_work(harness, &final_bytes)?.as_bytes())?;
    Ok(())
}

/// The constructed 2.1.312-shaped Session of step 4: two parallel Bash calls, A `[1000, 11000]` and
/// B `[1001, 10500]` by their stamps, inside one 12,011 ms turn (`timing_doctor.rs`'s `T4_*`).
fn seed_append_session(harness: &Harness) -> Result<()> {
    let cwd = harness.work_dir();
    let iso = |offset: u64| {
        format!(
            "2027-01-15T08:00:{:02}.{:03}Z",
            offset / 1000,
            offset % 1000
        )
    };
    let common = |kind: &str, uuid: &str, at: u64| {
        serde_json::json!({"type": kind, "uuid": format!("{APPEND}-{uuid}"), "sessionId": APPEND,
            "cwd": cwd, "version": "2.1.312", "isSidechain": false, "timestamp": iso(at)})
    };
    let mut user = common("user", "u1", 0);
    user["promptId"] = "p1".into();
    user["turnOrigin"] = "human".into();
    user["promptSource"] = "typed".into();
    user["message"] = serde_json::json!({"role": "user", "content": "constructed"});
    let mut r1 = common("api-request", "r1", 0);
    r1["id"] = format!("{APPEND}-r1").into();
    let block = |uuid: &str, at: u64, request: &str, content: serde_json::Value| {
        let mut b = common("assistant", uuid, at);
        b["requestRef"] = format!("{APPEND}-{request}").into();
        b["message"] = serde_json::json!({"id": format!("msg-{request}"), "role": "assistant",
            "model": "LOCAL", "type": "message", "content": [content],
            "usage": {"input_tokens": 1, "output_tokens": 1}});
        b
    };
    let result = |uuid: &str, at: u64, id: &str| {
        let mut r = common("user", uuid, at);
        r["message"] = serde_json::json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]});
        r
    };
    let mut r2 = common("api-request", "r2", 11_001);
    r2["id"] = format!("{APPEND}-r2").into();
    let mut summary = common("system", "s1", 12_010);
    summary["subtype"] = "stop_hook_summary".into();
    let mut duration = common("system", "s2", 12_011);
    duration["subtype"] = "turn_duration".into();
    duration["durationMs"] = 12_011.into();
    let mut body = String::new();
    for record in [
        user,
        r1,
        block(
            "a1",
            1000,
            "r1",
            serde_json::json!({"type": "tool_use", "id": "toolu_A", "name": "Bash", "input": {}}),
        ),
        block(
            "a2",
            1001,
            "r1",
            serde_json::json!({"type": "tool_use", "id": "toolu_B", "name": "Bash", "input": {}}),
        ),
        result("t2", 10_500, "toolu_B"),
        result("t1", 11_000, "toolu_A"),
        r2,
        block(
            "a3",
            12_000,
            "r2",
            serde_json::json!({"type": "text", "text": "ok"}),
        ),
        summary,
        duration,
    ] {
        writeln!(body, "{record}")?;
    }
    let dir = harness
        .claude_home()
        .join("projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(&cwd));
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(format!("{APPEND}.jsonl")), body)?;
    Ok(())
}

/// Constructed hook lines for the step-4 Session in the reviewed T4 wire form.
fn append_hooks(harness: &Harness) -> Result<()> {
    let cwd = harness.work_dir();
    let mut lines = String::new();
    for (id, duration) in [("toolu_A", 1234), ("toolu_B", 2000)] {
        let event = serde_json::json!({"v": 1, "program": "claude-code", "session": APPEND,
            "kind": "PostToolUse", "cwd": cwd, "pane": null, "at": 1_800_000_011_000_u64,
            "tool": "Bash", "tool_use_id": id, "duration_ms": duration});
        writeln!(lines, "{event}")?;
    }
    let path = harness
        .events_root()
        .join(format!("claude-code-{APPEND}.jsonl"));
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    std::io::Write::write_all(&mut file, lines.as_bytes())?;
    Ok(())
}

// ---- `I` and doctor ----------------------------------------------------------------------------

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
        // Flattened: at a narrow pane `session <uuid>` wraps at its space.
        if flat(&info).contains(&format!("session {session}")) {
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

/// The overlay's text with its frame stripped and its wrapped lines joined by single spaces, so a
/// fact line `I` wraps at the pane's width reads as one (`wrap_words` breaks at spaces only).
fn flat(info: &str) -> String {
    info.lines()
        .map(|line| line.trim().trim_matches(|c| c == '│' || c == '|').trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Opens `I` on `session`, waits until it shows every one of `pieces`, and closes it; answers the
/// flattened overlay ([`flat`]).
fn info_shows(harness: &Harness, sidebar: u64, session: &str, pieces: &[String]) -> Result<String> {
    open_info(harness, sidebar, session)?;
    let info = harness.wait_for_info_pages(
        sidebar,
        &format!("`I` on {session} to show {pieces:?}"),
        |text| {
            let text = flat(text);
            text.contains(&format!("session {session}"))
                && pieces.iter().all(|p| text.contains(p.as_str()))
        },
    );
    close_info(harness, sidebar)?;
    info.map(|text| flat(&text))
}

fn doctor_row(harness: &Harness, session: &str) -> Result<String> {
    let report = harness.run_agentlemancer(&["doctor", "--full"])?;
    report
        .lines()
        .skip_while(|line| line.trim() != "== Ledger ==")
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .find(|line| line.trim_start().starts_with(session))
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("no doctor ledger row for {session}:\n{report}"))
}

fn doctor_has(harness: &Harness, session: &str, pieces: &[String]) -> Result<String> {
    harness.wait_for(
        &format!("doctor's ledger row for {session} to show {pieces:?}"),
        |harness| {
            let row = doctor_row(harness, session)?;
            Ok(pieces
                .iter()
                .all(|p| row.contains(p.as_str()))
                .then_some(row))
        },
    )
}

/// The generation in `I`'s current ledger header, if the reading is current.
fn header_generation(info: &str) -> Option<u64> {
    let header = info.split("ledger: ").nth(1)?.split(" coverage: ").next()?;
    if header.contains("stale") || header.contains("unknown") || header.contains("pending") {
        return None;
    }
    header
        .rsplit("generation ")
        .next()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

// ---- the steps ---------------------------------------------------------------------------------

/// Steps 1–2: every tree's four stats in `I` and doctor.
fn journey_trees(harness: &Harness, sidebar: u64, l: &Labels) -> Result<()> {
    // omp F (D4 O1, O14): its own 4 main + 3 advisor requests; the 87 copies by record id are P's.
    info_shows(
        harness,
        sidebar,
        OMP_F,
        &[
            format!(
                "{}: 48.8 s · exact · transcript and subagents · raw 48833.846019000005 ms · busy \
                 68.7 s · exact · transcript and subagents · raw 68732.2224010000075 ms",
                l.model
            ),
            format!(
                "{}: 6.2 s · exact · transcript and subagents · raw 6187 ms",
                l.tool
            ),
            format!("{}: 40.6 s · estimated · transcript · raw 40641 ms", l.turn),
            format!("note: permission waits unobserved ({})", l.waiting),
        ],
    )?;
    doctor_has(
        harness,
        OMP_F,
        &[
            format!("{} 48.8 s (busy 68.7 s)", l.model),
            format!("{} ~40.6 s", l.turn),
        ],
    )?;

    // opencode D3 (O3, O4): the root family by amendment B; waiting from the question parts and
    // the plugin's family edges, clipped to their turns, unproved before the log's first line.
    info_shows(
        harness,
        sidebar,
        OC_ROOT,
        &[
            format!("{}: 351.4 s · exact · message rows · raw 351362 ms", l.turn),
            format!(
                "{}: 260.1 s · estimated · message and part rows · raw 260094 ms · busy 265.7 s · \
                 estimated · message and part rows · raw 265734 ms",
                l.model
            ),
            format!(
                "{}: 165.9 s · exact · tool parts · raw 165858 ms · busy 176.5 s · exact · tool \
                 parts · raw 176478 ms",
                l.tool
            ),
            format!(
                "{}: 84.8 s · partial · question parts and event log · raw 84771 ms",
                l.waiting
            ),
            format!("note: missing hook history ({})", l.waiting),
        ],
    )?;
    doctor_has(
        harness,
        OC_ROOT,
        &[format!("{} 165.9 s (busy 176.5 s)", l.tool)],
    )?;
    let fork = info_shows(
        harness,
        sidebar,
        OC_FORK,
        &[format!("note: ownership unproved ({}", l.turn)],
    )?;
    ensure!(
        !fork.contains("raw 351362 ms") && !fork.contains("raw 176478 ms"),
        "a whole-session fork owns none of its copies (D3 O11):\n{fork}"
    );

    // Claude Code D1 (O3, O5, O8) with its hook history. Its two background launches (D1 l.209/l.226:
    // 30,059 ms; the subagent's `sleep 45`, l.23/l.28: 45,055 ms) are timed to their notifications in
    // wall and busy, whole — their hooks (3 ms and 10 ms) are the launch calls' own and refine
    // nothing; the twelve counted executions union to 105,713 ms and sum to the same (Rule Cu,
    // computed by a scratch oracle over the committed bytes).
    let d1 = info_shows(
        harness,
        sidebar,
        D1,
        &[
            format!(
                "{}: 199.4 s · estimated · turn records · raw 199395 ms",
                l.turn
            ),
            format!(
                "{}: 159.5 s · estimated · request stamps · raw 159452 ms · busy 178.4 s · exact · \
                 checkpoint · raw 178445 ms",
                l.model
            ),
            format!(
                "{}: 105.7 s · estimated · tool stamps and hook durations · raw 105713 ms · busy \
                 105.7 s · estimated · tool stamps and hook durations · raw 105713 ms",
                l.tool
            ),
            format!(
                "{}: 37.9 s · partial · turn records · raw 37893 ms",
                l.waiting
            ),
        ],
    )?;
    // T9.2: the waiting wall is the two dialogs (20,126 + 17,766 ms, the records' `gap −
    // durationMs`) and 1 ms, within 0.2 s of D1 O3's independent clock (20,112 + 17,746 ms).
    let waited = raw_of(&d1, l.waiting)?;
    ensure!(
        waited.abs_diff(20_112 + 17_746) <= 200,
        "D1's waiting {waited} ms is not within 0.2 s of the independent dialogs:\n{d1}"
    );
    doctor_has(
        harness,
        D1,
        &[
            format!("{} ~199.4 s", l.turn),
            format!("{} ~159.5 s (busy 178.4 s)", l.model),
            format!("{} ~105.7 s", l.tool),
        ],
    )?;
    Ok(())
}

/// Step 3 (C6): P's in-place rewrite is rebuilt, never read as an append.
fn journey_rewrite(harness: &Harness, sidebar: u64, l: &Labels) -> Result<()> {
    let generation = harness.wait_for("a current reading of P as it was at s04b", |harness| {
        let info = info_shows(harness, sidebar, OMP_P, &[format!("{}: ", l.turn)])?;
        Ok(header_generation(&info))
    })?;
    rewrite_p_in_place(harness)?;
    let pieces = vec![
        format!(
            "{}: 616.5 s · estimated · transcript · raw 616546 ms",
            l.turn
        ),
        format!(
            "{}: 590.1 s · partial · transcript and subagents · raw 590139.9374690001667 ms · busy \
             794.3 s · partial · transcript and subagents · raw 794272.8668820002031 ms",
            l.model
        ),
        format!(
            "{}: 232.5 s · partial · transcript and subagents · raw 232479 ms · busy 235.7 s · \
             partial · transcript and subagents · raw 235650 ms",
            l.tool
        ),
        format!(
            "{}: 37.2 s · partial · transcript and subagents · raw 37211 ms",
            l.waiting
        ),
        format!("note: native interval incomplete ({}", l.model),
        format!("note: advisor interval unavailable ({}", l.tool),
    ];
    let rebuilt = harness.wait_for("`I` on P to show the rewritten file rebuilt", |harness| {
        let info = info_shows(harness, sidebar, OMP_P, &pieces)?;
        Ok(header_generation(&info)
            .filter(|now| *now > generation)
            .map(|_| info))
    })?;
    ensure!(
        !rebuilt.contains("stale"),
        "the rebuilt reading is current:\n{rebuilt}"
    );
    doctor_has(
        harness,
        OMP_P,
        &[
            format!("{} ~616.5 s", l.turn),
            format!("{} ? (native interval incomplete)", l.model),
        ],
    )?;
    Ok(())
}

/// Step 4b (D1, T9.6): D3's root log gains a pid-inverted pair in two appends, each its own read
/// through the real lane — the idle at 104,600 ms (pid H) first, the ask at 104,000 ms (pid H−1,
/// forked a moment before it) second. Both are one spawn run whose pid offset puts the ask first
/// (ADR-0039), inside turn 5 and clear of the log's own waits: the family wait grows by exactly
/// 600 ms, 84,771 → 85,371, however the two appends fall across reads. (Line order would leave the
/// ask open and add nothing closed.) A boundary between reads the harness cannot observe is pinned
/// where it can be forced: the event-log and `timing_input` inline split-at-every-byte cases.
fn journey_inverted_append(harness: &Harness, sidebar: u64, l: &Labels) -> Result<()> {
    let cwd = harness.work_dir();
    let path = harness
        .events_root()
        .join(format!("opencode-{OC_ROOT}.jsonl"));
    let line = |kind: &str, at: u64, pid: u64| {
        format!(
            "{}\n",
            serde_json::json!({"v": 1, "program": "opencode", "session": OC_ROOT, "kind": kind,
                "cwd": cwd, "pane": 0, "at": at, "pid": pid})
        )
    };
    let append = |text: String| -> Result<()> {
        let mut file = fs::OpenOptions::new().append(true).open(&path)?;
        std::io::Write::write_all(&mut file, text.as_bytes())?;
        Ok(())
    };
    let waiting = |value: &str, raw: u64| {
        format!(
            "{}: {value} · partial · question parts and event log · raw {raw} ms",
            l.waiting
        )
    };
    info_shows(harness, sidebar, OC_ROOT, &[waiting("84.8 s", 84_771)])?;
    append(line("session.idle", 1_794_143_624_624, 3_552_000))?;
    append(line("permission.asked", 1_794_143_624_024, 3_551_999))?;
    info_shows(harness, sidebar, OC_ROOT, &[waiting("85.4 s", 85_371)])?;
    Ok(())
}

/// Step 4 (T9.6): hook lines for an unchanged transcript move tool time and its quality.
fn journey_event_only_append(harness: &Harness, sidebar: u64, l: &Labels) -> Result<()> {
    info_shows(
        harness,
        sidebar,
        APPEND,
        &[format!(
            "{}: 10.0 s · estimated · tool stamps · raw 10000 ms · busy 19.5 s · estimated · tool \
             stamps · raw 19499 ms",
            l.tool
        )],
    )?;
    let transcript = harness
        .claude_home()
        .join("projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(
            &harness.work_dir(),
        ))
        .join(format!("{APPEND}.jsonl"));
    let unchanged = fs::read(&transcript)?;
    append_hooks(harness)?;
    info_shows(
        harness,
        sidebar,
        APPEND,
        &[format!(
            "{}: 2.5 s · estimated · tool stamps and hook durations · raw 2500 ms · busy 3.2 s · \
             exact · hook durations · raw 3234 ms",
            l.tool
        )],
    )?;
    ensure!(
        fs::read(&transcript)? == unchanged,
        "the transcript did not change: the event history alone moved the stat"
    );
    doctor_has(
        harness,
        APPEND,
        &[format!("{} ~2.5 s (busy 3.2 s)", l.tool)],
    )?;
    Ok(())
}

/// Step 5: a second instance reads the same facts cold; keys stay answered.
fn journey_restart(harness: &Harness, l: &Labels) -> Result<()> {
    let second = harness.start_agentlemancer(Placement::NewTab)?;
    info_shows(
        harness,
        second,
        APPEND,
        &[format!(
            "{}: 2.5 s · estimated · tool stamps and hook durations · raw 2500 ms · busy 3.2 s · \
             exact · hook durations · raw 3234 ms",
            l.tool
        )],
    )?;
    info_shows(
        harness,
        second,
        OMP_P,
        &[format!(
            "{}: 616.5 s · estimated · transcript · raw 616546 ms",
            l.turn
        )],
    )?;
    let before = harness.sidebar(second)?.selected_line().map(|(row, _)| row);
    harness.send(second, "j")?;
    harness.wait_for("the selection to move on `j`", |harness| {
        let now = harness.sidebar(second)?.selected_line().map(|(row, _)| row);
        Ok((now != before).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_three_native_trees_read_comparable_timings_through_the_real_lane() -> Result<()> {
    let harness = harness!();
    seed_claude(&harness)?;
    seed_opencode(&harness)?;
    seed_omp(&harness)?;
    seed_append_session(&harness)?;
    harness.track_cards(&[
        (HarnessKind::ClaudeCode, D1),
        (HarnessKind::ClaudeCode, APPEND),
        (HarnessKind::Opencode, OC_ROOT),
        (HarnessKind::Opencode, OC_FORK),
        (HarnessKind::Omp, OMP_P),
        (HarnessKind::Omp, OMP_F),
    ])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let l = labels(harness.words());

    journey_rewrite(&harness, sidebar, &l)?;
    journey_trees(&harness, sidebar, &l)?;
    journey_event_only_append(&harness, sidebar, &l)?;
    journey_inverted_append(&harness, sidebar, &l)?;
    journey_reselect(&harness, sidebar, &l)?;
    journey_restart(&harness, &l)?;
    Ok(())
}
// ---- helpers for the further journeys ------------------------------------------------------------

/// The first `raw <n> ms` after `<label>: ` in a flattened overlay (an integer token only).
fn raw_of(info: &str, label: &str) -> Result<u64> {
    let from = info
        .find(&format!("{label}: "))
        .with_context(|| format!("no `{label}:` line in\n{info}"))?;
    let rest = &info[from..];
    let at = rest
        .find(" raw ")
        .with_context(|| format!("no raw figure after `{label}:` in\n{info}"))?
        + " raw ".len();
    let token = rest[at..]
        .split_whitespace()
        .next()
        .context("a raw number")?;
    token
        .parse()
        .with_context(|| format!("`{token}` after `{label}:` is not whole milliseconds"))
}

/// The compact spelling of whole milliseconds: `N ms` below a second, else one half-up decimal.
fn compact(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        let tenths = (ms + 50) / 100;
        format!("{}.{} s", tenths / 10, tenths % 10)
    }
}

/// Opens `I` on `session` and closes it again: the Card stays selected.
fn select_session(harness: &Harness, sidebar: u64, session: &str) -> Result<()> {
    open_info(harness, sidebar, session)?;
    close_info(harness, sidebar)
}

/// Step 6b (T9.6): deselect and reselect — the facts and the reading's generation are unchanged.
fn journey_reselect(harness: &Harness, sidebar: u64, l: &Labels) -> Result<()> {
    let tool = format!("{}: ", l.tool);
    let before = info_shows(harness, sidebar, OMP_P, std::slice::from_ref(&tool))?;
    select_session(harness, sidebar, OC_ROOT)?;
    let after = info_shows(harness, sidebar, OMP_P, std::slice::from_ref(&tool))?;
    let facts = |info: &str| -> Vec<String> {
        [l.turn, l.model, l.tool, l.waiting]
            .iter()
            .map(|label| {
                let from = info.find(&format!("{label}: ")).unwrap_or(0);
                info[from..]
                    .split(" · raw ")
                    .take(2)
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    };
    ensure!(
        facts(&before) == facts(&after),
        "reselecting P changed its four stats:\n{before}\n--\n{after}"
    );
    ensure!(
        header_generation(&before) == header_generation(&after),
        "reselecting P read it again: {:?} → {:?}",
        header_generation(&before),
        header_generation(&after)
    );
    Ok(())
}

// ---- 6: D2 class, T9.6 — the event history replaced beneath an unchanged archive ------------------

/// D3's root event log with one constructed attach line before the first turn (complete coverage,
/// `timing_doctor.rs` `oc_complete`): 67 lines.
fn oc_event_lines(harness: &Harness) -> Result<Vec<String>> {
    let attach = serde_json::json!({"v": 1, "program": "opencode", "session": OC_ROOT,
        "kind": "agentlemancer.session.attached", "cwd": harness.work_dir(), "pane": 0,
        "at": 1_794_143_519_024_u64, "pid": 3_425_000_u64})
    .to_string();
    let native = fs::read_to_string(
        fixtures().join(format!("opencode-d3/events/opencode-{OC_ROOT}.jsonl")),
    )?;
    let mut lines = vec![attach];
    lines.extend(at_work(harness, &native)?.lines().map(str::to_owned));
    Ok(lines)
}

fn joined(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Writes `text` to `name` in the events root through a name the log does not read, then renames it
/// over `name`: a new inode, as a replaced file is.
fn replace_file(harness: &Harness, name: &str, text: &str) -> Result<()> {
    let root = harness.events_root();
    let swap = root.join("opencode-swap.tmp");
    fs::write(&swap, text)?;
    fs::rename(&swap, root.join(name))?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_event_history_replacement_beside_an_unchanged_archive_reads_as_a_cold_start() -> Result<()> {
    let harness = harness!();
    seed_opencode(&harness)?;
    let all = oc_event_lines(&harness)?;
    let (zero, rest) = all.split_at(24);
    let (one, two) = rest.split_at(22);
    let live = format!("opencode-{OC_ROOT}.jsonl");
    let mut junk = zero.to_vec();
    junk.insert(5, "this line is not an event".to_owned());
    // Generation 0 (archive) holds four of D3's wait pairs and a line that is not an event; the
    // live file (generation 1) holds the next 22 lines.
    fs::write(
        harness.events_root().join(format!("{live}.0")),
        joined(&junk),
    )?;
    fs::write(harness.events_root().join(&live), joined(one))?;
    harness.track_cards(&[(HarnessKind::Opencode, OC_ROOT)])?;
    // The skipped line is a startup notice, and the footer shows it in place of the key hint:
    // `start_agentlemancer` would wait for `q quit` that this fixture replaces.
    let sidebar =
        harness.start_agentlemancer_expecting_footer(Placement::NewTab, "event line skipped")?;
    let l = labels(harness.words());
    let partial = "· partial · question parts and event log · raw ";

    // The first reading: partial (the skipped line), a value from both files.
    let first = info_shows(
        &harness,
        sidebar,
        OC_ROOT,
        &[format!("{}: ", l.waiting), partial.to_owned()],
    )?;
    let v1 = raw_of(&first, l.waiting)?;
    ensure!(
        0 < v1 && v1 < 84_771,
        "the archive's and the live file's waits, short of the whole: {v1}"
    );

    // 1. The live file replaced by a new inode holding the rest as well. The archive is unchanged
    //    and must still count: D3's whole 84,771 ms, still partial for its skipped line.
    let whole = [one, two].concat();
    replace_file(&harness, &live, &joined(&whole))?;
    let all_waits = format!(
        "{}: 84.8 s · partial · question parts and event log · raw 84771 ms",
        l.waiting
    );
    info_shows(&harness, sidebar, OC_ROOT, std::slice::from_ref(&all_waits))?;
    doctor_has(
        &harness,
        OC_ROOT,
        &[format!("{} ? (missing hook history)", l.waiting)],
    )?;

    // 2. The live file truncated in place (`fs::write` keeps the inode, the file falls to 22 lines):
    //    back to the first reading's value, the archive still counted and its skipped line still
    //    there.
    fs::write(harness.events_root().join(&live), joined(one))?;
    info_shows(
        &harness,
        sidebar,
        OC_ROOT,
        &[format!(
            "{}: {} · partial · question parts and event log · raw {v1} ms",
            l.waiting,
            compact(v1)
        )],
    )?;

    // 3. A rotation: the live file becomes archive 1 and a new live file holds the rest — the same
    //    lines in three generations, read to the same 84,771 ms.
    fs::rename(
        harness.events_root().join(&live),
        harness.events_root().join(format!("{live}.1")),
    )?;
    fs::write(harness.events_root().join(&live), joined(two))?;
    info_shows(&harness, sidebar, OC_ROOT, &[all_waits])?;

    // 4. The archive replaced by a clean copy of the same lines: the skipped line is gone from the
    //    files, so a restart's replay finds none — complete coverage, estimated, as a cold start
    //    reads the three clean generations.
    replace_file(&harness, &format!("{live}.0"), &joined(zero))?;
    info_shows(
        &harness,
        sidebar,
        OC_ROOT,
        &[format!(
            "{}: 84.8 s · estimated · question parts and event log · raw 84771 ms",
            l.waiting
        )],
    )?;
    doctor_has(&harness, OC_ROOT, &[format!("{} ~84.8 s", l.waiting)])?;
    Ok(())
}

// ---- 7: T9.2 — D5's deferral sessions, to the millisecond -----------------------------------------

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_claude_deferral_turn_walls_are_exact_to_the_millisecond() -> Result<()> {
    // The nine sessions of D5 (`claude-ledger-d5`) as one project of the harness. The turn wall of
    // each, from the independent classifier and scanner of this slice's oracle (which
    // names exactly the entries' aggregates — `timing_doctor.rs`
    // `t9_2_the_independent_classifier_*` — and unions every turn's `[start, end]`), is pinned to the
    // millisecond: a counted aggregate or a dropped ordinary record moves it by at least D5's 17 s.
    const SESSIONS: [(&str, &str, u64, &str); 9] = [
        (
            "874c6345-2afe-481a-8412-c9cbfc412216",
            "W",
            165_044,
            "exact",
        ),
        (
            "d08a7da3-c037-48b5-b853-691cd13ec9eb",
            "S",
            61_587,
            "estimated",
        ),
        (
            "3f7dbd35-3215-4513-ba38-32fce580b3c3",
            "X",
            49_482,
            "estimated",
        ),
        (
            "f9dfb13e-1bd7-4838-9dc9-9351cfad314d",
            "Ga",
            24_898,
            "estimated",
        ),
        (
            "04b5a9fc-faf1-49b5-8f4d-670f448467a6",
            "Gb",
            15_504,
            "estimated",
        ),
        (
            "311596fa-fcba-4f12-b0fc-ea66957dc012",
            "Gc",
            19_529,
            "estimated",
        ),
        (
            "9698b5a4-7169-42f3-aa9b-b9ba2a2fa9b4",
            "Gd",
            39_051,
            "estimated",
        ),
        (
            "168d6ba2-b1bd-4e63-a4ce-986b6d988ec8",
            "Gdm",
            36_704,
            "exact",
        ),
        (
            "452e1204-f0e6-462b-8627-4d30c8de5c76",
            "Gf",
            32_518,
            "estimated",
        ),
    ];
    let harness = harness!();
    let work = harness.work_dir();
    let slug = agentlemancer_agents::claude_code::project_dir_name(&work);
    let work = work.to_str().context("a UTF-8 work folder")?.to_owned();
    let projects = fixtures().join("claude-ledger-d5/projects");
    for project in fs::read_dir(&projects)? {
        copy_tree(
            &project?.path(),
            &harness.claude_home().join("projects").join(&slug),
            &|_, bytes| {
                // Longest native folder first: `scratch-gate-dm` before `scratch-gate-d`.
                let mut text = String::from_utf8(bytes)?;
                for shape in [
                    "scratch-gate-dm",
                    "scratch-gate-a",
                    "scratch-gate-b",
                    "scratch-gate-c",
                    "scratch-gate-d",
                    "scratch-gate-f",
                    "scratch-workflow",
                    "scratch-swarm",
                    "scratch-detach",
                ] {
                    text = text.replace(&format!("/work/arc21-capture/{shape}"), &work);
                }
                Ok(text.into_bytes())
            },
        )?;
    }
    let cards: Vec<(HarnessKind, &str)> = SESSIONS
        .iter()
        .map(|(id, ..)| (HarnessKind::ClaudeCode, *id))
        .collect();
    harness.track_cards(&cards)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let l = labels(harness.words());
    for (id, name, wall, quality) in SESSIONS {
        info_shows(
            &harness,
            sidebar,
            id,
            &[format!(
                "{}: {} · {quality} · turn records · raw {wall} ms",
                l.turn,
                compact(wall)
            )],
        )
        .with_context(|| format!("D5 {name}"))?;
    }
    Ok(())
}

// ---- 8: T9.3 — D3's turn table, cut after each turn; the family under a writer --------------------

/// D3's 21 turns by amendment B: `(first start of the next turn, Σ of the union through this
/// turn)` in epoch ms — the next start is where the database is cut, the prefix total what the
/// real doctor must read. From an independent oracle over the database's `message` and
/// `part` rows (a human start by native shape, ends by `parentID`, `noReply` no turn, the mid-turn
/// prompt merged, the background wake a segment); the 21st total is D3 O3's 351,362 ms.
const O3_PREFIXES: [(Option<u64>, u64); 21] = [
    (Some(1_794_143_549_193), 6_354),
    (Some(1_794_143_563_136), 13_338),
    (Some(1_794_143_596_538), 30_504),
    (Some(1_794_143_623_408), 46_056),
    (Some(1_794_143_655_086), 67_599),
    (Some(1_794_143_712_459), 90_073),
    (Some(1_794_143_749_193), 117_598),
    (Some(1_794_143_780_786), 140_414),
    (Some(1_794_143_806_529), 157_290),
    // Turn 10 is O3's mid-turn pair (`V1NMqF`/`RVG58t`, 293,074 and 298,229 after the capture's
    // clock): one turn, 806,529 → 850,163.
    (Some(1_794_143_866_145), 200_924),
    // Turn 11: the `!cmd` shell message (`RePdQT`): a human start by its synthetic text.
    (Some(1_794_143_883_102), 202_961),
    // Turn 12: `@general` (`2MHZr9`); the `/compact` that follows is no turn.
    (Some(1_794_143_974_907), 217_453),
    (Some(1_794_144_028_210), 253_235),
    // Turn 14: the aborted prompt (`w3kqoe`), ended by its assistant's `completed`, after the idle.
    (Some(1_794_144_095_805), 270_549),
    // Turn 15 follows the `noReply` prompt (`y09Tv1`), which is no turn and merges into nothing.
    (Some(1_794_144_230_706), 274_265),
    // Turn 16: `/subcheck` (`xUbJav`) and its continuation (`tQGLtM`): two segments, a 2 ms gap.
    (Some(1_794_144_282_613), 314_832),
    // Turn 17 holds the background wake (`DhMw8Y`) as a second segment, 33.1 s after the idle.
    (Some(1_794_144_347_388), 325_538),
    (Some(1_794_144_367_750), 332_426),
    (Some(1_794_144_398_068), 339_906),
    (Some(1_794_144_445_347), 349_858),
    (None, 351_362),
];

/// The harness's copy of D3's database cut so that nothing created at or after `cut` remains.
fn cut_opencode(harness: &Harness, cut: Option<u64>) -> Result<()> {
    let db = harness.xdg_data_dir().join("opencode/opencode.db");
    fs::copy(fixtures().join("opencode-d3/opencode.db"), &db)?;
    let conn = Connection::open(&db)?;
    conn.execute(
        "UPDATE session SET directory = ?1",
        [harness.work_dir().to_string_lossy().as_ref()],
    )?;
    if let Some(cut) = cut {
        let cut = i64::try_from(cut)?;
        conn.execute(
            "DELETE FROM part WHERE message_id IN (SELECT id FROM message WHERE time_created >= ?1)",
            [cut],
        )?;
        conn.execute("DELETE FROM message WHERE time_created >= ?1", [cut])?;
        conn.execute(
            "DELETE FROM part WHERE session_id IN \
             (SELECT id FROM session WHERE parent_id IS NOT NULL AND time_created >= ?1)",
            [cut],
        )?;
        conn.execute(
            "DELETE FROM message WHERE session_id IN \
             (SELECT id FROM session WHERE parent_id IS NOT NULL AND time_created >= ?1)",
            [cut],
        )?;
        conn.execute(
            "DELETE FROM session WHERE parent_id IS NOT NULL AND time_created >= ?1",
            [cut],
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_opencode_every_o3_turn_kind_reads_its_amended_start_and_end() -> Result<()> {
    let harness = harness!();
    seed_opencode(&harness)?;
    harness.track_cards(&[(HarnessKind::Opencode, OC_ROOT)])?;
    let l = labels(harness.words());
    let mut previous = 0;
    for (turn, (cut, total)) in O3_PREFIXES.iter().enumerate() {
        cut_opencode(&harness, *cut)?;
        // The cold doctor over the cut database: the union through turn `turn + 1`, exact.
        let piece = format!("{} {} ·", l.turn, compact(*total));
        doctor_has(&harness, OC_ROOT, &[piece])
            .with_context(|| format!("D3 turn {} (prefix {total} ms)", turn + 1))?;
        ensure!(*total > previous, "the prefixes grow with every turn");
        previous = *total;
    }
    ensure!(previous == 351_362, "D3 O3's whole: 21 turns, 351,362 ms");
    Ok(())
}

/// A copy of one of D3's bash tool calls under a new child session of the root, at `[start, end]`.
fn insert_child_tool(harness: &Harness, start: u64, end: u64) -> Result<()> {
    let conn = Connection::open(harness.xdg_data_dir().join("opencode/opencode.db"))?;
    let (session, message, data): (String, String, String) = conn.query_row(
        "SELECT p.session_id, p.message_id, p.data FROM part p \
         JOIN session s ON s.id = p.session_id WHERE s.parent_id = ?1 \
         AND json_extract(p.data, '$.type') = 'tool' AND json_extract(p.data, '$.tool') = 'bash' \
         ORDER BY p.id LIMIT 1",
        [OC_ROOT],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let (new_session, new_message, new_part) = (
        "ses_zzzzzzzzzzzzTESTCHILD00001",
        "msg_zzzzzzzzzzzzTESTCHILD00001",
        "prt_zzzzzzzzzzzzTESTCHILD00001",
    );
    let mut part: serde_json::Value = serde_json::from_str(&data)?;
    part["state"]["time"] = serde_json::json!({"start": start, "end": end});
    conn.execute_batch(&format!(
        "CREATE TEMP TABLE s AS SELECT * FROM session WHERE id = '{session}';
         UPDATE s SET id = '{new_session}', slug = '{new_session}';
         INSERT INTO session SELECT * FROM s; DROP TABLE s;
         CREATE TEMP TABLE m AS SELECT * FROM message WHERE id = '{message}';
         UPDATE m SET id = '{new_message}', session_id = '{new_session}';
         INSERT INTO message SELECT * FROM m; DROP TABLE m;
         CREATE TEMP TABLE p AS SELECT * FROM part WHERE message_id = '{message}'
             AND json_extract(data, '$.type') = 'tool' AND json_extract(data, '$.tool') = 'bash' LIMIT 1;
         UPDATE p SET id = '{new_part}', message_id = '{new_message}', session_id = '{new_session}';
         INSERT INTO part SELECT * FROM p; DROP TABLE p;"
    ))?;
    conn.execute(
        "UPDATE part SET data = ?1 WHERE id = ?2",
        [part.to_string().as_str(), new_part],
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_opencode_a_child_inserted_after_the_first_read_is_in_the_family_next_time() -> Result<()> {
    let harness = harness!();
    seed_opencode(&harness)?;
    harness.track_cards(&[(HarnessKind::Opencode, OC_ROOT)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let l = labels(harness.words());
    // The family as D3 recorded it: wall 165,858 < busy 176,478 (O4).
    info_shows(
        &harness,
        sidebar,
        OC_ROOT,
        &[format!(
            "{}: 165.9 s · exact · tool parts · raw 165858 ms · busy 176.5 s · exact · tool parts \
             · raw 176478 ms",
            l.tool
        )],
    )?;
    // A real writer adds a child of the root with one 10 s bash call after everything D3 ran: the
    // next read's family holds it, whole — wall and busy each grow by exactly 10,000 ms. A reader
    // that mixed the old members with the new database could not reach both figures.
    insert_child_tool(&harness, 1_794_145_000_000, 1_794_145_010_000)?;
    info_shows(
        &harness,
        sidebar,
        OC_ROOT,
        &[format!(
            "{}: 175.9 s · exact · tool parts · raw 175858 ms · busy 186.5 s · exact · tool parts \
             · raw 186478 ms",
            l.tool
        )],
    )?;
    doctor_has(
        &harness,
        OC_ROOT,
        &[format!("{} 175.9 s (busy 186.5 s)", l.tool)],
    )?;
    Ok(())
}

// ---- 9: T9.7 — every cut, through the real cockpit ------------------------------------------------

/// The five timing reasons' words: none may be a note line of the pane's detail (sheet or plain).
const TIMING_REASONS: [&str; 5] = [
    "missing hook history",
    "native interval incomplete",
    "ownership unproved",
    "permission waits unobserved",
    "advisor interval unavailable",
];

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j56_the_four_stats_hold_at_every_cut_and_the_sheet_carries_no_timing_prose() -> Result<()> {
    let harness = wide_harness!();
    // omp P at its final bytes: three timing reasons (model, tool, waiting), the richest notes.
    seed_omp(&harness)?;
    rewrite_p_in_place(&harness)?;
    harness.track_cards(&[(HarnessKind::Omp, OMP_P)])?;
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let sidebar = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    let l = labels(harness.words());
    let stats = [l.turn, l.model, l.tool, l.waiting];
    for cols in [40_u16, 79, 80, 92, 104, 105, 124, 125, 187, 124, 80, 40] {
        harness.resize_to(sidebar, u64::from(cols))?;
        harness.wait_for_text(
            sidebar,
            &format!("the list drawn at {cols} columns"),
            |text| !agent_rows(&list_column(text, cols)).is_empty(),
        )?;
        // Complete `I`, read through every page (`wait_for_info_pages`; at 40 columns omp P's `I`
        // wraps to ~60 rows before the waiting line): the four labels in order, each with its
        // quality, and the timing notes.
        {
            let info = info_shows(&harness, sidebar, OMP_P, &[format!("{}: ", l.waiting)])?;
            let mut at = 0;
            for label in stats {
                let found = info[at..].find(&format!("{label}: ")).with_context(|| {
                    format!("`{label}:` after offset {at} at {cols} columns:\n{info}")
                })?;
                at += found + label.len();
            }
            for reason in [
                "native interval incomplete",
                "advisor interval unavailable",
                "permission waits unobserved",
            ] {
                ensure!(
                    info.contains(&format!("note: {reason} (")),
                    "no `note: {reason}` in `I` at {cols} columns:\n{info}"
                );
            }
        }
        // The pane: no timing on any list row; no timing-reason note line in the detail.
        select_session(&harness, sidebar, OMP_P)?;
        let screen = harness.wait_for_text(sidebar, "the selected Card drawn", |text| {
            !agent_rows(&list_column(text, cols)).is_empty()
        })?;
        let list = list_column(&screen, cols);
        for label in stats {
            ensure!(
                !list.contains(label),
                "a timing label `{label}` on a list row at {cols} columns:\n{list}"
            );
        }
        let detail = detail_column(&screen, cols);
        for line in detail.lines() {
            let line = line.trim().trim_matches('│').trim();
            for reason in TIMING_REASONS {
                ensure!(
                    !line.starts_with(&format!("? {reason}")),
                    "the pane's detail carries the timing note `{line}` at {cols} columns:\n{detail}"
                );
            }
        }
        if cols == 187 {
            // The full sheet's Stats: the four labels, in order.
            let mut at = 0;
            for label in stats {
                let found = detail[at..]
                    .find(label)
                    .with_context(|| format!("`{label}` in the full sheet at 187:\n{detail}"))?;
                at += found + label.len();
            }
        }
    }
    Ok(())
}
