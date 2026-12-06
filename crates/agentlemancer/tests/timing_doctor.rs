//! Arc 21 slice 2 (#9), acceptance T9.1–T9.5 and T9.7 at the built binary: `gentle doctor`'s
//! `== Ledger ==` compact rows carry the four timing stats — turn, model, tool and waiting time, each
//! a wall clock (union) and, for model and tool time, a busy total (sum) in brackets when the two
//! differ (ADR-0049). Every expected value is derived from the desk captures' independent
//! tables (D1–D5) and ADR-0049's recipes, cross-checked by an independent scratch oracle, never by
//! the production recipes.
//!
//! Native: the agents crate's committed copies of D1 (`claude-ledger-d1`), D3 (`opencode-d3`), D4
//! (`omp-d4`) and D5 (`claude-ledger-d5`), and Arc 20's C8. Constructed: every record this file
//! writes itself, and every event-log line — each says so.
//!
//! Hermetic: `env_clear`, then `HOME`, the XDG dirs, `PI_CODING_AGENT_DIR`,
//! `AGENTLEMANCER_DATA_DIR` and `AGENTLEMANCER_CONFIG_DIR` inside this test's temp dir, and a `PATH`
//! holding only `ps` and `git`: no mux is asked, no harness root of the operator is read. The
//! opencode database is copied into the temp dir before it is read.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::cast_precision_loss,
    reason = "a test's failed `unwrap` is its failure; each case is one test read top to bottom with its helpers beside their use; the ratios are of small counts"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};

// ---- the native Sessions --------------------------------------------------------------------

/// D1 (Claude Code 2.1.312).
const D1: &str = "58b6b221-d9b7-406c-ba3c-27b156b94c28";
/// D5's three shape sessions and six gate sessions (Claude Code 2.1.312).
const W: &str = "874c6345-2afe-481a-8412-c9cbfc412216";
const S: &str = "d08a7da3-c037-48b5-b853-691cd13ec9eb";
const X: &str = "3f7dbd35-3215-4513-ba38-32fce580b3c3";
const GA: &str = "f9dfb13e-1bd7-4838-9dc9-9351cfad314d";
const GB: &str = "04b5a9fc-faf1-49b5-8f4d-670f448467a6";
const GC: &str = "311596fa-fcba-4f12-b0fc-ea66957dc012";
const GD: &str = "9698b5a4-7169-42f3-aa9b-b9ba2a2fa9b4";
const GDM: &str = "168d6ba2-b1bd-4e63-a4ce-986b6d988ec8";
const GF: &str = "452e1204-f0e6-462b-8627-4d30c8de5c76";
/// Arc 20's C8 (Claude Code 2.1.30x), one of D2's five quoted pairs: 3,400 / 3,435 ms.
const C8: &str = "2ed6036b-bdb2-40f5-b785-6b272d25e7f6";
const P78: &str = "/work/project-78eee4ed";
/// D3 (opencode 1.18.29): the driven root and its whole-session fork.
const OC_ROOT: &str = "ses_e44b67af1ffeEFt7vK11pfocuU";
const OC_FORK: &str = "ses_e44a57ffdffeg1QSg9mdMi3q1t";
/// D4 (omp 18.18.0): P and its fork F.
const OMP_P: &str = "01a1bb48-34eb-736e-8df4-691f2882bc5b";
const OMP_F: &str = "01a1bb58-fa88-75c3-ae09-1079a2d71a0e";

// ---- the constructed Sessions ---------------------------------------------------------------

/// The constructed omp Sessions' folder and slug.
const T91_CWD: &str = "/work/t91";
const T91_SLUG: &str = "--work-t91--";
const PAR: &str = "0a91a000-0000-7000-8000-000000000001";
const TOUCH: &str = "0a91a000-0000-7000-8000-000000000002";
const BACK: &str = "0a91a000-0000-7000-8000-000000000003";
const NEG: &str = "0a91a000-0000-7000-8000-000000000004";
const OVER: &str = "0a91a000-0000-7000-8000-000000000005";
const ZERO: &str = "0a91a000-0000-7000-8000-000000000006";
const FRAC: &str = "0a91a000-0000-7000-8000-000000000007";
const OPEN: &str = "0a91a000-0000-7000-8000-000000000008";
const ABORT: &str = "0a91a000-0000-7000-8000-000000000009";
const IDLE: &str = "0a91a000-0000-7000-8000-00000000000a";
const WAKE: &str = "0a91a000-0000-7000-8000-00000000000b";

/// The constructed Claude Code Sessions' folder.
const T4_CWD: &str = "/work/t4";
const T4_NONE: &str = "0a940000-0000-4000-8000-000000000001";
const T4_BOTH: &str = "0a940000-0000-4000-8000-000000000002";
const T4_HALF: &str = "0a940000-0000-4000-8000-000000000003";
const T4_CONFLICT: &str = "0a940000-0000-4000-8000-000000000004";
const T4_FOREIGN: &str = "0a940000-0000-4000-8000-000000000005";
const T4_DUP: &str = "0a940000-0000-4000-8000-000000000006";
/// Constructed copies of C8 for the whole-tree checkpoint proof (Rule Cm).
const T3_COVER: &str = "0a930000-0000-4000-8000-000000000001";
const T3_AFTER: &str = "0a930000-0000-4000-8000-000000000002";
const T3_TAIL: &str = "0a930000-0000-4000-8000-000000000003";
const T3_STRADDLE: &str = "0a930000-0000-4000-8000-000000000004";
/// A constructed Claude Code Session whose second tool call is a background launch (Rule Cu).
const T4_BG: &str = "0a940000-0000-4000-8000-000000000007";

/// 2027-01-15T08:00:00.000Z: every constructed stamp is this plus an offset below a minute.
const BASE_MS: u64 = 1_800_000_000_000;

fn iso(offset_ms: u64) -> String {
    assert!(
        offset_ms < 60_000,
        "constructed offsets stay inside one minute"
    );
    format!(
        "2027-01-15T08:00:{:02}.{:03}Z",
        offset_ms / 1000,
        offset_ms % 1000
    )
}

fn agents_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../agentlemancer-agents/tests/fixtures")
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

// ---- constructed omp records (raw lines, so every number token is exactly as written) ----------

fn omp_file(home: &Path, id: &str, records: &[String]) {
    let dir = home.join("omp/sessions").join(T91_SLUG);
    fs::create_dir_all(&dir).unwrap();
    let title = format!(
        r#"{{"type":"title","v":1,"title":"constructed","source":"auto","updatedAt":"{}","pad":"{}"}}"#,
        iso(0),
        " ".repeat(64)
    );
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{id}","timestamp":"{}","cwd":"{T91_CWD}"}}"#,
        iso(0)
    );
    let mut body = format!("{title}\n{header}\n");
    for record in records {
        body.push_str(record);
        body.push('\n');
    }
    fs::write(
        dir.join(format!("2027-01-15T08-00-00-000Z_{id}.jsonl")),
        body,
    )
    .unwrap();
}

fn prompt(rid: &str, at: u64) -> String {
    format!(
        r#"{{"type":"message","id":"{rid}","parentId":null,"timestamp":"{}","message":{{"role":"user","content":[{{"type":"text","text":"constructed"}}],"attribution":"user","timestamp":{}}}}}"#,
        iso(at),
        BASE_MS + at
    )
}

/// An assistant request at `at` with the raw `duration` token (or none), `completedAt` (or none).
fn request(
    rid: &str,
    at: u64,
    duration: Option<&str>,
    completed: Option<u64>,
    stop: &str,
) -> String {
    let duration = duration.map_or_else(String::new, |d| format!(r#","duration":{d}"#));
    let completed = completed.map_or_else(String::new, |c| {
        format!(r#","completedAt":{}"#, BASE_MS + c)
    });
    format!(
        r#"{{"type":"message","id":"{rid}","parentId":null,"timestamp":"{}","message":{{"role":"assistant","content":[],"api":"openai-completions","provider":"local","model":"LOCAL","usage":{{"input":1,"output":1,"cacheRead":0,"cacheWrite":0,"totalTokens":2}},"stopReason":"{stop}","timestamp":{}{duration}{completed}}}}}"#,
        iso(at),
        BASE_MS + at
    )
}

fn tool_start(rid: &str, call: &str, name: &str, at: u64) -> String {
    format!(
        r#"{{"type":"custom","customType":"tool_execution_start","data":{{"toolCallId":"{call}","toolName":"{name}","startedAt":"{}"}},"id":"{rid}","parentId":null,"timestamp":"{}"}}"#,
        iso(at),
        iso(at)
    )
}

fn tool_result(rid: &str, call: &str, name: &str, at: u64, details: &str) -> String {
    format!(
        r#"{{"type":"message","id":"{rid}","parentId":null,"timestamp":"{}","message":{{"role":"toolResult","toolCallId":"{call}","toolName":"{name}","details":{details},"isError":false,"timestamp":{}}}}}"#,
        iso(at),
        BASE_MS + at
    )
}

/// Constructed (T9.1 at the binary): each Session isolates one case of the
/// interval algebra through omp's recipe (Rule Mt).
#[expect(
    clippy::too_many_lines,
    reason = "one constructed Session per case, side by side"
)]
fn write_t91(home: &Path) {
    // Two parallel executions with the same endpoints and distinct identities each add busy; the
    // same result record written twice (one identity) adds once.
    let c1_result = tool_result("r5", "c1", "bash", 600, "{}");
    omp_file(
        home,
        PAR,
        &[
            prompt("r1", 0),
            request("r2", 10, Some("100.5"), Some(111), "toolUse"),
            tool_start("r3", "c1", "bash", 200),
            tool_start("r4", "c2", "bash", 200),
            c1_result.clone(),
            tool_result("r6", "c2", "bash", 600, "{}"),
            c1_result,
            request("r7", 610, Some("50"), Some(660), "stop"),
        ],
    );
    // Unsorted in the file, touching ([100, 500], [500, 900]) and gapped ([1000, 1200]).
    omp_file(
        home,
        TOUCH,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("1"), Some(2), "toolUse"),
            tool_start("r3", "c3", "bash", 1000),
            tool_start("r4", "c1", "bash", 100),
            tool_start("r5", "c2", "bash", 500),
            tool_result("r6", "c3", "bash", 1200, "{}"),
            tool_result("r7", "c2", "bash", 900, "{}"),
            tool_result("r8", "c1", "bash", 500, "{}"),
            request("r9", 1300, Some("1"), Some(1301), "stop"),
        ],
    );
    // A result stamped before its own start.
    omp_file(
        home,
        BACK,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("1"), Some(2), "toolUse"),
            tool_start("r3", "c1", "bash", 500),
            tool_result("r4", "c1", "bash", 400, "{}"),
            request("r5", 600, Some("1"), Some(601), "stop"),
        ],
    );
    // A negative duration.
    omp_file(
        home,
        NEG,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("-5"), Some(2), "stop"),
        ],
    );
    // Two durations whose sum leaves the exact decimal's bounds; their union does not.
    omp_file(
        home,
        OVER,
        &[
            prompt("r1", 0),
            request(
                "r2",
                1,
                Some("200000000000000000000000000000000000000"),
                None,
                "stop",
            ),
            prompt("r3", 2),
            request(
                "r4",
                3,
                Some("200000000000000000000000000000000000000"),
                None,
                "stop",
            ),
        ],
    );
    // A recorded zero, and a positive amount below every display unit.
    omp_file(
        home,
        ZERO,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("0"), Some(1), "stop"),
        ],
    );
    omp_file(
        home,
        FRAC,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("0.25"), Some(2), "stop"),
        ],
    );
    // A tool started and never ended.
    omp_file(
        home,
        OPEN,
        &[
            prompt("r1", 0),
            request("r2", 1, Some("1"), Some(2), "toolUse"),
            tool_start("r3", "c1", "bash", 100),
        ],
    );
    // An abort mid-request: its real start, `completedAt` the abort, no duration (D4 O10).
    omp_file(
        home,
        ABORT,
        &[
            prompt("r1", 0),
            request("r2", 200, None, Some(700), "aborted"),
        ],
    );
    // A `session_exit` with no pending tool after idle never extends the turn (D4 O8).
    omp_file(
        home,
        IDLE,
        &[
            prompt("r1", 0),
            request("r2", 10, Some("90"), Some(100), "stop"),
            format!(
                r#"{{"type":"custom","customType":"session_exit","data":{{"reason":"dispose","kind":"normal","recordedAt":"{}"}},"id":"r3","parentId":null,"timestamp":"{}"}}"#,
                iso(50_000),
                iso(50_000)
            ),
        ],
    );
    // A background job, the turn's end, idle, and the job's result waking the turn (D4 O6, O7).
    omp_file(
        home,
        WAKE,
        &[
            prompt("r1", 0),
            request("r2", 0, Some("100"), Some(100), "toolUse"),
            tool_start("r3", "c1", "bash", 100),
            tool_result(
                "r4",
                "c1",
                "bash",
                101,
                r#"{"async":{"state":"running","jobId":"bg_1","type":"bash"}}"#,
            ),
            request("r5", 102, Some("8"), Some(110), "stop"),
            format!(
                r#"{{"type":"custom_message","customType":"async-result","content":"constructed","display":true,"details":{{"jobs":[{{"jobId":"bg_1","type":"bash","status":"completed","durationMs":15000}}]}},"attribution":"agent","id":"r6","parentId":null,"timestamp":"{}"}}"#,
                iso(20_000)
            ),
            request("r7", 20_005, Some("95"), Some(20_100), "stop"),
        ],
    );
}

// ---- constructed Claude Code records and event-log lines --------------------------------------

/// A constructed 2.1.312-shaped turn: a human prompt at 0, request r1 whose two parallel tool
/// calls A (`[1000, 11000]`) and B (`[1001, 10500]`) run by the transcript's stamps, request r2's
/// text at 12000, the Stop hook's summary and the turn's own record (12011 ms, no pause).
fn t4_transcript(home: &Path, session: &str, launch_b: bool) {
    let line = |value: serde_json::Value| format!("{value}\n");
    let common = |kind: &str, uuid: &str, at: u64| {
        serde_json::json!({"type": kind, "uuid": format!("{session}-{uuid}"), "sessionId": session,
            "cwd": T4_CWD, "version": "2.1.312", "isSidechain": false, "timestamp": iso(at)})
    };
    let mut user = common("user", "u1", 0);
    user["promptId"] = "p1".into();
    user["turnOrigin"] = "human".into();
    user["promptSource"] = "typed".into();
    user["message"] = serde_json::json!({"role": "user", "content": "constructed"});
    let mut r1 = common("api-request", "r1", 0);
    r1["id"] = format!("{session}-r1").into();
    let block = |uuid: &str, at: u64, request: &str, content: serde_json::Value| {
        let mut b = common("assistant", uuid, at);
        b["requestRef"] = format!("{session}-{request}").into();
        b["message"] = serde_json::json!({"id": format!("msg-{request}"), "role": "assistant",
            "model": "LOCAL", "type": "message", "content": [content],
            "usage": {"input_tokens": 1, "output_tokens": 1}});
        b
    };
    let a = block(
        "a1",
        1000,
        "r1",
        serde_json::json!({"type": "tool_use", "id": "toolu_A", "name": "Bash", "input": {"command": "sleep 10"}}),
    );
    let b_input = if launch_b {
        serde_json::json!({"command": "sleep 9", "run_in_background": true})
    } else {
        serde_json::json!({"command": "sleep 9"})
    };
    let b = block(
        "a2",
        1001,
        "r1",
        serde_json::json!({"type": "tool_use", "id": "toolu_B", "name": "Bash", "input": b_input}),
    );
    let result = |uuid: &str, at: u64, id: &str| {
        let mut r = common("user", uuid, at);
        r["message"] = serde_json::json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]});
        r
    };
    let mut r2 = common("api-request", "r2", 11_001);
    r2["id"] = format!("{session}-r2").into();
    let text = block(
        "a3",
        12_000,
        "r2",
        serde_json::json!({"type": "text", "text": "ok"}),
    );
    let mut summary = common("system", "s1", 12_010);
    summary["subtype"] = "stop_hook_summary".into();
    let mut duration = common("system", "s2", 12_011);
    duration["subtype"] = "turn_duration".into();
    duration["durationMs"] = 12_011.into();
    let mut records = vec![user, r1, a, b];
    if launch_b {
        // B is a launch: its result is only the stub (D1 l.210's wording), the shell runs on to its
        // notification at 12500, written after the turn's own record (D1 l.226's shape).
        let mut stub = result("t2", 1060, "toolu_B");
        stub["message"]["content"][0]["content"] = "Command running in background with ID: bg1. Output is being written to: /tmp/bg1.output. You will be notified when it completes \u{2014} do not poll".into();
        records.push(stub);
    } else {
        records.push(result("t2", 10_500, "toolu_B"));
    }
    records.extend([result("t1", 11_000, "toolu_A"), r2, text, summary, duration]);
    if launch_b {
        let mut note = common("user", "n1", 12_500);
        note["isMeta"] = true.into();
        note["origin"] = serde_json::json!({"kind": "task-notification"});
        note["message"] = serde_json::json!({"role": "user", "content": "<task-notification>\n<task-id>bg1</task-id>\n<tool-use-id>toolu_B</tool-use-id>\n<status>completed</status>\n</task-notification>"});
        records.push(note);
    }
    let body: String = records.into_iter().map(line).collect();
    let dir =
        home.join(".claude/projects")
            .join(agentlemancer_agents::claude_code::project_dir_name(
                Path::new(T4_CWD),
            ));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{session}.jsonl")), body).unwrap();
}

/// Constructed event-log lines in the reviewed T4 wire form (ADR-0049): one `PostToolUse`
/// per `(tool_use_id, duration_ms, agent_id)`.
fn t4_events(home: &Path, session: &str, hooks: &[(&str, u64, Option<&str>)]) {
    let root = home.join("data/events");
    fs::create_dir_all(&root).unwrap();
    let mut body = String::new();
    for (index, (id, duration, agent)) in hooks.iter().enumerate() {
        let agent = agent.map_or_else(String::new, |a| format!(r#","agent_id":"{a}""#));
        writeln!(
            body,
            r#"{{"v":1,"program":"claude-code","session":"{session}","kind":"PostToolUse","cwd":"{T4_CWD}","pane":null,"at":{},"tool":"Bash","tool_use_id":"{id}","duration_ms":{duration}{agent}}}"#,
            BASE_MS + 11_000 + index as u64
        )
        .unwrap();
    }
    fs::write(root.join(format!("claude-code-{session}.jsonl")), body).unwrap();
}

fn write_t4(home: &Path) {
    for session in [T4_NONE, T4_BOTH, T4_HALF, T4_CONFLICT, T4_FOREIGN, T4_DUP] {
        t4_transcript(home, session, false);
    }
    t4_transcript(home, T4_BG, true);
    // A is hook-matched (1,234 ms); B is a launch, and its hook carries the launch call's own 3 ms.
    t4_events(
        home,
        T4_BG,
        &[("toolu_A", 1234, None), ("toolu_B", 3, None)],
    );
    t4_events(
        home,
        T4_BOTH,
        &[("toolu_A", 1234, None), ("toolu_B", 2000, None)],
    );
    t4_events(home, T4_HALF, &[("toolu_A", 1234, None)]);
    t4_events(
        home,
        T4_CONFLICT,
        &[
            ("toolu_A", 1234, None),
            ("toolu_A", 4321, None),
            ("toolu_B", 2000, None),
        ],
    );
    t4_events(
        home,
        T4_FOREIGN,
        &[
            ("toolu_A", 1234, Some("anotheragent0000")),
            ("toolu_B", 2000, None),
        ],
    );
    t4_events(
        home,
        T4_DUP,
        &[
            ("toolu_A", 1234, None),
            ("toolu_A", 1234, None),
            ("toolu_B", 2000, None),
        ],
    );
}

// ---- constructed copies of C8 for the whole-tree checkpoint proof ------------------------------

/// C8's bytes under another Session id (constructed: every record's `sessionId` follows).
fn c8_as(session: &str) -> String {
    let slug = agentlemancer_agents::claude_code::project_dir_name(Path::new(P78));
    fs::read_to_string(agents_fixtures().join(format!("claude-ledger/projects/{slug}/{C8}.jsonl")))
        .unwrap()
        .replace(C8, session)
}

/// One constructed subagent request `[at, end]` (a single text block) for `session`.
fn child_request(session: &str, request: &str, at: &str, end: &str) -> String {
    let base = |kind: &str| {
        serde_json::json!({"type": kind, "isSidechain": true, "agentId": "a1", "sessionId": session,
            "cwd": P78, "version": "2.1.311", "userType": "external"})
    };
    let mut api = base("api-request");
    api["id"] = request.into();
    api["timestamp"] = at.into();
    let mut block = base("assistant");
    block["uuid"] = format!("{session}-child-{request}").into();
    block["parentUuid"] = serde_json::Value::Null;
    block["timestamp"] = end.into();
    block["requestRef"] = request.into();
    block["message"] = serde_json::json!({"model": "claude-sonnet-5-5", "id": format!("msg-{request}"),
        "type": "message", "role": "assistant", "content": [{"type": "text", "text": "ok"}],
        "stop_reason": "end_turn", "usage": {"input_tokens": 1, "output_tokens": 1}});
    format!("{api}\n{block}\n")
}

/// C8 (main file: two requests `[42.324, 44.569]` and `[44.597, 45.752]`, the checkpoint last, no
/// timestamped record after it) with a 500 ms subagent request placed against the checkpoint four
/// ways. Each placement was classified once through today's reader (`Covered`, `Unattributed`,
/// `Tail`, and a straddling message all change today's checkpoint-only time as the rule says).
fn write_t3(home: &Path) {
    let slug = agentlemancer_agents::claude_code::project_dir_name(Path::new(P78));
    let dir = home.join(".claude/projects").join(slug);
    fs::create_dir_all(&dir).unwrap();
    for session in [T3_COVER, T3_AFTER, T3_TAIL, T3_STRADDLE] {
        let mut main = c8_as(session);
        let child = match session {
            // Inside the covered prefix (and inside the main request): the checkpoint holds it.
            T3_COVER => Some(("2026-02-03T22:47:43.000Z", "2026-02-03T22:47:43.500Z")),
            // After every main record: no main record follows the checkpoint to place it against.
            T3_AFTER => Some(("2026-02-03T22:48:43.000Z", "2026-02-03T22:48:43.500Z")),
            // After a main record that itself follows the checkpoint: provably tail.
            T3_TAIL => {
                let late = serde_json::json!({"parentUuid": null, "isSidechain": false,
                    "type": "system", "subtype": "informational", "content": "x",
                    "timestamp": "2026-02-03T22:47:50.000Z", "uuid": format!("{session}-late"),
                    "sessionId": session, "cwd": P78, "version": "2.1.311", "userType": "external"});
                main.push_str(&late.to_string());
                main.push('\n');
                Some(("2026-02-03T22:47:51.000Z", "2026-02-03T22:47:51.500Z"))
            }
            // A main message written again after the checkpoint: its fragments straddle it.
            _ => {
                let mut again: serde_json::Value =
                    serde_json::from_str(main.lines().nth(33).unwrap()).unwrap();
                again["uuid"] = format!("{session}-again").into();
                main.push_str(&again.to_string());
                main.push('\n');
                None
            }
        };
        fs::write(dir.join(format!("{session}.jsonl")), main).unwrap();
        if let Some((at, end)) = child {
            let subagents = dir.join(session).join("subagents");
            fs::create_dir_all(&subagents).unwrap();
            fs::write(
                subagents.join("agent-a1.jsonl"),
                child_request(session, "child-1", at, end),
            )
            .unwrap();
        }
    }
}

// ---- the native estates -----------------------------------------------------------------------

fn write_native(home: &Path) {
    let claude = home.join(".claude/projects");
    copy_tree(
        &agents_fixtures().join("claude-ledger-d1/projects"),
        &claude,
    );
    copy_tree(
        &agents_fixtures().join("claude-ledger-d5/projects"),
        &claude,
    );
    let c8 = agentlemancer_agents::claude_code::project_dir_name(Path::new(P78));
    fs::create_dir_all(claude.join(&c8)).unwrap();
    fs::copy(
        agents_fixtures().join(format!("claude-ledger/projects/{c8}/{C8}.jsonl")),
        claude.join(&c8).join(format!("{C8}.jsonl")),
    )
    .unwrap();
    let opencode = home.join("xdg-data/opencode");
    fs::create_dir_all(&opencode).unwrap();
    fs::copy(
        agents_fixtures().join("opencode-d3/opencode.db"),
        opencode.join("opencode.db"),
    )
    .unwrap();
    copy_tree(
        &agents_fixtures().join("opencode-d3/events"),
        &home.join("data/events"),
    );
    copy_tree(
        &agents_fixtures().join("omp-d4/sessions"),
        &home.join("omp/sessions"),
    );
}

fn track(data: &Path, cards: &[(HarnessKind, &str)]) {
    let cards: Vec<CardId> = cards
        .iter()
        .map(|(harness, session)| CardId {
            harness: *harness,
            session: SessionId::new((*session).to_owned()),
        })
        .collect();
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: cards.iter().cloned().collect::<BTreeSet<_>>(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(T4_CWD))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    });
    let store = agentlemancer_store::Store::open(data.to_path_buf()).unwrap();
    store.save(&tracking).unwrap();
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

fn doctor(home: &Path, mode: &str) -> String {
    let config = home.join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("config.toml"),
        format!("[theme]\nmode = \"{mode}\"\n"),
    )
    .unwrap();
    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    for tool in ["ps", "git"] {
        if let Some(real) = which(tool) {
            let _ = std::os::unix::fs::symlink(real, bin.join(tool));
        }
    }
    let output = Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
        .args(["doctor", "--full"])
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("xdg-config"))
        .env("XDG_DATA_HOME", home.join("xdg-data"))
        .env("XDG_CACHE_HOME", home.join("xdg-cache"))
        .env("XDG_STATE_HOME", home.join("xdg-state"))
        .env("PI_CODING_AGENT_DIR", home.join("omp"))
        .env("AGENTLEMANCER_DATA_DIR", home.join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", &config)
        .env("PATH", &bin)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn ledger_section(report: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| line.trim() != "== Ledger ==")
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .map(str::to_owned)
        .collect()
}

fn row<'a>(section: &'a [String], session: &str) -> &'a str {
    section
        .iter()
        .find(|line| line.trim_start().starts_with(session))
        .unwrap_or_else(|| panic!("no ledger row for {session} in:\n{}", section.join("\n")))
}

/// `row` holds `piece` as one whole ` · `-separated piece of the compact row.
fn has(row: &str, piece: &str) {
    assert!(
        row.split(" · ").any(|part| part.trim() == piece) || row.contains(&format!(": {piece} · ")),
        "expected the piece `{piece}` in the ledger row:\n{row}"
    );
}

const ALL_CARDS: &[(HarnessKind, &str)] = &[
    (HarnessKind::ClaudeCode, D1),
    (HarnessKind::ClaudeCode, W),
    (HarnessKind::ClaudeCode, S),
    (HarnessKind::ClaudeCode, X),
    (HarnessKind::ClaudeCode, GA),
    (HarnessKind::ClaudeCode, GB),
    (HarnessKind::ClaudeCode, GC),
    (HarnessKind::ClaudeCode, GD),
    (HarnessKind::ClaudeCode, GDM),
    (HarnessKind::ClaudeCode, GF),
    (HarnessKind::ClaudeCode, C8),
    (HarnessKind::ClaudeCode, T4_NONE),
    (HarnessKind::ClaudeCode, T4_BOTH),
    (HarnessKind::ClaudeCode, T4_HALF),
    (HarnessKind::ClaudeCode, T4_CONFLICT),
    (HarnessKind::ClaudeCode, T4_FOREIGN),
    (HarnessKind::ClaudeCode, T4_DUP),
    (HarnessKind::ClaudeCode, T4_BG),
    (HarnessKind::ClaudeCode, T3_COVER),
    (HarnessKind::ClaudeCode, T3_AFTER),
    (HarnessKind::ClaudeCode, T3_TAIL),
    (HarnessKind::ClaudeCode, T3_STRADDLE),
    (HarnessKind::Opencode, OC_ROOT),
    (HarnessKind::Opencode, OC_FORK),
    (HarnessKind::Omp, OMP_P),
    (HarnessKind::Omp, OMP_F),
    (HarnessKind::Omp, PAR),
    (HarnessKind::Omp, TOUCH),
    (HarnessKind::Omp, BACK),
    (HarnessKind::Omp, NEG),
    (HarnessKind::Omp, OVER),
    (HarnessKind::Omp, ZERO),
    (HarnessKind::Omp, FRAC),
    (HarnessKind::Omp, OPEN),
    (HarnessKind::Omp, ABORT),
    (HarnessKind::Omp, IDLE),
    (HarnessKind::Omp, WAKE),
];

/// One plain-mode doctor run over every Session, shared by the tests below.
static PLAIN: LazyLock<(tempfile::TempDir, Vec<String>)> = LazyLock::new(|| {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write_native(home);
    write_t91(home);
    write_t4(home);
    write_t3(home);
    track(&home.join("data"), ALL_CARDS);
    let section = ledger_section(&doctor(home, "plain"));
    (dir, section)
});

fn plain(session: &str) -> String {
    row(&PLAIN.1, session).to_owned()
}

// ---- T9.7: the four stats, in order, in both vocabularies ------------------------------------

#[test]
fn t9_7_every_row_names_turn_model_tool_and_waiting_time_in_that_order_and_no_assistant_time() {
    let section = &PLAIN.1;
    for (_, session) in ALL_CARDS {
        let row = row(section, session);
        let at = |label: &str| {
            row.find(&format!(" · {label} "))
                .unwrap_or_else(|| panic!("`{label}` in {session}'s row:\n{row}"))
        };
        let (turn, model, tool, waiting) = (
            at("turn time"),
            at("model time"),
            at("tool time"),
            at("waiting time"),
        );
        assert!(
            turn < model && model < tool && tool < waiting,
            "the order is turn, model, tool, waiting (the approved surfaces and words):\n{row}"
        );
    }
    assert!(
        !section.iter().any(|line| line.contains("assistant time")),
        "`assistant time` is gone everywhere:\n{}",
        section.join("\n")
    );
}

#[test]
fn t9_7_the_immersive_words_label_the_same_four_facts() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    write_t4(home);
    track(&home.join("data"), &[(HarnessKind::ClaudeCode, T4_BOTH)]);
    let section = ledger_section(&doctor(home, "immersive"));
    let both = row(&section, T4_BOTH);
    for piece in [
        "in service 12.0 s",
        "pondering ~2.0 s",
        "handiwork ~2.5 s (busy 3.2 s)",
        "awaiting 0 ms",
    ] {
        has(both, piece);
    }
    for plain_word in ["turn time", "model time", "tool time", "waiting time"] {
        assert!(
            !both.contains(plain_word),
            "{plain_word} in immersive:\n{both}"
        );
    }
}

#[test]
fn t9_7_unequal_busy_is_bracketed_even_when_the_rounded_text_is_equal() {
    // C8: per-request wall 3,400 ms (estimated) beside its own covering checkpoint's 3,435 ms
    // (exact busy, D2's quoted pair) — both read `3.4 s`, the represented values differ.
    has(&plain(C8), "model time ~3.4 s (busy 3.4 s)");
    // Equal values draw no brackets (TOUCH: wall = busy = 1,000 ms).
    has(&plain(TOUCH), "tool time 1.0 s");
}

// ---- T9.1: the interval algebra, through omp's recipe --------------------------------------------

#[test]
fn t9_1_parallel_executions_with_equal_endpoints_each_add_busy_and_a_repeated_identity_adds_once() {
    let par = plain(PAR);
    has(&par, "tool time 400 ms (busy 800 ms)");
    // [10, 110.5] and [610, 660]: 150.5 ms exact, half-up to whole ms; equal wall and busy.
    has(&par, "model time 151 ms");
    has(&par, "turn time ~660 ms");
}

#[test]
fn t9_1_touching_and_gapped_unsorted_intervals_union_to_their_covered_time() {
    let touch = plain(TOUCH);
    has(&touch, "tool time 1.0 s");
    has(&touch, "model time 2 ms");
}

#[test]
fn t9_1_backwards_negative_and_overflowing_evidence_is_malformed_never_clamped() {
    has(&plain(BACK), "tool time ? (malformed record)");
    has(&plain(NEG), "model time ? (malformed record)");
    let over = plain(OVER);
    assert!(
        over.contains("(busy ? (malformed record))"),
        "a sum past the exact decimal's bounds is malformed; the union is independent:\n{over}"
    );
}

#[test]
fn t9_1_a_recorded_zero_reads_zero_and_a_fraction_below_a_unit_never_does() {
    has(&plain(ZERO), "model time 0 ms");
    has(&plain(FRAC), "model time <1 ms");
}

#[test]
fn t9_1_a_missing_endpoint_is_partial_never_a_smaller_exact() {
    has(&plain(OPEN), "tool time ? (native interval incomplete)");
    has(&plain(ABORT), "model time ~500 ms");
}

// ---- T9.4: omp (D4) ----------------------------------------------------------------------------

#[test]
fn t9_4_omp_turns_end_at_their_own_activity_never_bridged_through_an_exit_after_idle() {
    has(&plain(IDLE), "turn time ~100 ms");
    // D4 P: 25 segments over 17 human prompts, every idle gap out; P:106's turn ends at P:122
    // (activity), not P:125's `session_exit` (O8).
    has(&plain(OMP_P), "turn time ~616.5 s");
}

#[test]
fn t9_4_omp_a_job_is_timed_from_its_registration_and_a_wake_is_a_segment() {
    let wake = plain(WAKE);
    has(&wake, "tool time 15.0 s");
    has(&wake, "turn time ~210 ms");
}

#[test]
fn t9_4_omp_p_tree_reads_every_lost_interval_as_partial_with_its_reason() {
    let p = plain(OMP_P);
    // P:101 and A:121 are aborts with no duration (O10): model time is partial; the advisor's
    // tools have no start (O12); omp's permission approvals are unobserved.
    has(&p, "model time ? (native interval incomplete)");
    has(&p, "tool time ? (advisor interval unavailable)");
    has(&p, "waiting time ? (permission waits unobserved)");
}

#[test]
fn t9_4_omp_the_fork_reads_only_its_own_requests_tools_and_turns() {
    // O1: F's own 4 main + 3 advisor requests, Σ 68,732.222 ms, union 48,833.846 ms; the 87 copies
    // by record id in all three files are P's (O14).
    let f = plain(OMP_F);
    has(&f, "model time 48.8 s (busy 68.7 s)");
    has(&f, "tool time 6.2 s");
    has(&f, "turn time ~40.6 s");
}

// ---- T9.3: opencode (D3) ------------------------------------------------------------------------

#[test]
fn t9_3_opencode_the_root_family_reads_d3s_turns_requests_and_tools() {
    let root = plain(OC_ROOT);
    // O3's 21 turns by amendment B: 351,362 ms, every one completed (exact).
    has(&root, "turn time 351.4 s");
    // O4 less the two pseudo-assistants (no step-start, not requests): Σ 265,734, union 260,094.
    has(&root, "model time ~260.1 s (busy ~265.7 s)");
    // O4: tool wall < busy, 165,858 vs 176,478 ms (task envelopes and `question` out).
    has(&root, "tool time 165.9 s (busy 176.5 s)");
    // The event log begins at E 7004, after the first turn began (6569): coverage unproved there.
    has(&root, "waiting time ? (missing hook history)");
}

#[test]
fn t9_3_opencode_a_whole_session_fork_owns_none_of_its_copies() {
    let fork = plain(OC_FORK);
    for stat in ["turn time", "model time", "tool time", "waiting time"] {
        has(&fork, &format!("{stat} ? (ownership unproved)"));
    }
}

// ---- T9.2: Claude Code (D1, D5) ------------------------------------------------------------------

#[test]
fn t9_2_claude_d1_reads_wall_turn_time_its_dialog_waits_and_checkpoint_busy() {
    let d1 = plain(D1);
    // 19 segments; the two aggregates (lines 141, 188) left out; s10's interrupted turn ends at its
    // last record (estimated, O7).
    has(&d1, "turn time ~199.4 s");
    // O8: 36 requests, union 159,452 ms (estimated); the own covering checkpoint 178,445 (exact).
    has(&d1, "model time ~159.5 s (busy 178.4 s)");
    // O3's two dialogs (20,126 + 17,766) and the aggregate-closed turns, whose waits are unknown.
    has(&d1, "waiting time ? (native interval incomplete)");
    // Slice 1's token proof reads D1's tokens and cost `? (not recorded)` (the checkpoint carries
    // `hasUnknownModelCost`); only the four timing pieces are pinned here.
    // The ledger line is one row of ` · ` pieces; the four timing pieces are pinned.
    for stat in ["turn time", "model time", "tool time", "waiting time"] {
        let piece = d1
            .split(" · ")
            .find(|piece| piece.starts_with(stat))
            .unwrap_or_else(|| panic!("no `{stat}` piece:\n{d1}"));
        assert!(!piece.contains("not recorded"), "{piece}");
    }
}

#[test]
fn t9_2_claude_the_reach_back_classifier_leaves_out_exactly_d5s_aggregates() {
    // W: l.78 and l.120 (workflow) out; the notification turns end at their stamps (exact).
    has(&plain(W), "turn time 165.0 s");
    // S: l.91 (swarm, mid-turn) out; the held turns end at their last record.
    has(&plain(S), "turn time ~61.6 s");
    // X: l.78 (result) and l.107 (outside any turn, at Esc) out.
    has(&plain(X), "turn time ~49.5 s");
    // The gate sessions: one detached aggregate each (a, c, d, f); none in b and dm.
    has(&plain(GA), "turn time ~24.9 s");
    has(&plain(GB), "turn time ~15.5 s");
    has(&plain(GC), "turn time ~19.5 s");
    has(&plain(GD), "turn time ~39.1 s");
    has(&plain(GDM), "turn time 36.7 s");
    has(&plain(GF), "turn time ~32.5 s");
}

#[test]
fn t9_2_claude_a_turn_whose_wait_is_unknown_makes_waiting_partial() {
    // W's notification turn l.49 held a 21.9 s dialog inside the aggregate (D5 O2): not
    // pause-subtracted, so its wait is unknown.
    has(&plain(W), "waiting time ? (native interval incomplete)");
    // Gdm: every turn closed by its own record, no dialog.
    has(&plain(GDM), "waiting time 0 ms");
}

// ---- T9.5: the T4 fields change the computed tool time ---------------------------------------------

#[test]
fn t9_5_a_matched_hook_duration_changes_tool_time_and_only_complete_coverage_is_exact() {
    // No hook history: both calls by their stamps, A [1000, 11000] and B [1001, 10500].
    has(&plain(T4_NONE), "tool time ~10.0 s (busy ~19.5 s)");
    // Both matched: A [9766, 11000], B [8500, 10500] — wall estimated, busy exact (3,234 ms).
    has(&plain(T4_BOTH), "tool time ~2.5 s (busy 3.2 s)");
    // A identical duplicate is one execution.
    has(&plain(T4_DUP), "tool time ~2.5 s (busy 3.2 s)");
    // One matched, one by stamps: never exact.
    has(&plain(T4_HALF), "tool time ~10.0 s (busy ~10.7 s)");
}

#[test]
fn t9_5_a_conflicting_or_foreign_hook_cannot_make_a_false_exact() {
    // Two different durations for A, or a hook whose `agent_id` names an agent A did not run in:
    // A falls back to its stamps; B's match stands.
    has(&plain(T4_CONFLICT), "tool time ~10.0 s (busy ~12.0 s)");
    has(&plain(T4_FOREIGN), "tool time ~10.0 s (busy ~12.0 s)");
    for session in [T4_NONE, T4_BOTH, T4_HALF, T4_CONFLICT] {
        let row = plain(session);
        has(&row, "turn time 12.0 s");
        has(&row, "waiting time 0 ms");
        has(&row, "model time ~2.0 s");
    }
}

#[test]
fn t9_2_claude_a_background_launch_is_timed_to_its_notification_and_its_hook_never_refines_it() {
    // A is foreground and hook-matched: [9766, 11000], busy 1,234 exact. B is a launch: [1001, 12500]
    // to its notification = 11,499 ms; its hook's 3 ms is the launch call's own and is ignored.
    // Union [1001, 12500] = 11,499; busy 1,234 + 11,499 = 12,733, estimated.
    has(&plain(T4_BG), "tool time ~11.5 s (busy ~12.7 s)");
}

// ---- T9.2: the checkpoint is busy only when it covers the whole tree -----------------------------

#[test]
fn t9_2_claude_checkpoint_busy_is_exact_only_when_it_covers_the_whole_tree() {
    // C8: sum 3,400 beside its covering checkpoint's 3,435.
    has(&plain(C8), "model time ~3.4 s (busy 3.4 s)");
    // A child request inside the covered prefix: the checkpoint still holds it (union 3,400).
    has(&plain(T3_COVER), "model time ~3.4 s (busy 3.4 s)");
    // A child request after every main record has nothing to be placed against: unattributed,
    // so the checkpoint is not used — Σ 3,400 + 500, never `busy 3.4 s` exact.
    has(&plain(T3_AFTER), "model time ~3.9 s");
    // A child request after a main record that follows the checkpoint is tail:
    // checkpoint 3,435 + 500 = 3,935 (estimated) beside the wall 3,900.
    has(&plain(T3_TAIL), "model time ~3.9 s (busy ~3.9 s)");
    // A main message with fragments on both sides of the checkpoint straddles it: unproved, Σ 3,400.
    has(&plain(T3_STRADDLE), "model time ~3.4 s");
}

// ---- T9.2: the historical request/checkpoint comparison, replayed over the committed fixtures -----

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` as epoch milliseconds (the transcripts' one stamp form).
fn stamp_ms(stamp: &str) -> i64 {
    let n = |range: std::ops::Range<usize>| stamp[range].parse::<i64>().unwrap();
    let (y, m, d) = (n(0..4), n(5..7), n(8..10));
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + n(11..13)) * 60 + n(14..16)) * 60_000 + n(17..19) * 1000 + n(20..23)
}

fn jsonl_under(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            jsonl_under(&path, found);
        } else if path.extension().is_some_and(|e| e == "jsonl") {
            found.push(path);
        }
    }
}

/// The per-request comparison of D2 (`compare14.py`'s definition), recomputed from the bytes:
/// `(Σ intervals, union, last own checkpoint's totalAPIDuration)` over the main file and every
/// subagent file, each request `[api-request.timestamp, last assistant block of that requestRef]`.
fn d2_scan(main: &Path) -> (i64, i64, i64) {
    let mut files = vec![main.to_path_buf()];
    jsonl_under(&main.with_extension(""), &mut files);
    let (mut starts, mut ends) = (BTreeMap::new(), BTreeMap::new());
    let mut checkpoint = None;
    for file in &files {
        for line in fs::read_to_string(file).unwrap().lines() {
            let record: serde_json::Value = serde_json::from_str(line).unwrap();
            let stamp = record["timestamp"].as_str().map(stamp_ms);
            match (record["type"].as_str(), stamp) {
                (Some("api-request"), Some(at)) => {
                    starts.insert(record["id"].as_str().unwrap().to_owned(), at);
                }
                (Some("assistant"), Some(at)) => {
                    if let Some(request) = record["requestRef"].as_str() {
                        let end = ends.entry(request.to_owned()).or_insert(at);
                        *end = (*end).max(at);
                    }
                }
                (Some("cost-state"), _) if file == main => {
                    checkpoint = record["totalAPIDuration"].as_i64();
                }
                _ => {}
            }
        }
    }
    let mut intervals: Vec<(i64, i64)> = starts
        .iter()
        .filter_map(|(id, start)| ends.get(id).map(|end| (*start, *end)))
        .collect();
    assert_eq!(
        intervals.len(),
        starts.len(),
        "complete coverage: no dangling request"
    );
    let sum = intervals.iter().map(|(s, e)| e - s).sum();
    intervals.sort_unstable();
    let (mut union, mut open) = (0, intervals[0]);
    for (start, end) in intervals.into_iter().skip(1) {
        if start <= open.1 {
            open.1 = open.1.max(end);
        } else {
            union += open.1 - open.0;
            open = (start, end);
        }
    }
    (sum, union + open.1 - open.0, checkpoint.unwrap())
}

/// The compact spelling of whole milliseconds: `N ms` below a second, else one half-up decimal.
fn compact(ms: i64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        let tenths = (ms + 50) / 100;
        format!("{}.{} s", tenths / 10, tenths % 10)
    }
}

#[test]
fn t9_2_d2_replay_the_committed_checkpoint_fixtures_stay_in_the_recorded_band() {
    // D2's check: Σ per-request intervals over the covering checkpoint stays in 0.98–1.00 for every
    // complete-coverage session (13 of 13 on the operator's transcripts, 0.985–0.996, pooled 0.994;
    // those files are not in the tree). The committed fixtures that carry a complete checkpoint:
    // C8 — one of D2's five quoted pairs, 3,400 / 3,435 — and D1 (D1 O8, 178,188 / 178,445).
    let slug = agentlemancer_agents::claude_code::project_dir_name(Path::new(P78));
    let c8 = agents_fixtures().join(format!("claude-ledger/projects/{slug}/{C8}.jsonl"));
    let d1 = agents_fixtures().join(format!(
        "claude-ledger-d1/projects/-work-arc21-capture-scratch/{D1}.jsonl"
    ));
    for (session, main, expected) in [
        (C8, c8, (3400, 3400, 3435)),
        (D1, d1, (178_188, 159_452, 178_445)),
    ] {
        let (sum, union, checkpoint) = d2_scan(&main);
        assert_eq!(
            (sum, union, checkpoint),
            expected,
            "{session}: the recorded figures"
        );
        let ratio = sum as f64 / checkpoint as f64;
        assert!(
            (0.98..=1.0).contains(&ratio),
            "{session}: {ratio} outside D2's band"
        );
        // The doctor reads the same three numbers: the union as the wall, the covering checkpoint
        // as the busy, bracketed because they differ.
        let piece = format!(
            "model time ~{} (busy {})",
            compact(union),
            compact(checkpoint)
        );
        has(&plain(session), &piece);
    }
}

// ---- T9.3: opencode waiting coverage and delivery order, over D3's own event log -----------------

fn oc_live() -> String {
    format!("opencode-{OC_ROOT}.jsonl")
}

/// D3's root event log, line by line.
fn oc_lines() -> Vec<String> {
    fs::read_to_string(agents_fixtures().join(format!("opencode-d3/events/{}", oc_live())))
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// One opencode event-log line of D3's shape (constructed: `kind`, `at` and `pid` are the case's).
fn oc_line(kind: &str, at: u64, pid: u64) -> String {
    format!(
        r#"{{"v":1,"program":"opencode","session":"{OC_ROOT}","kind":"{kind}","cwd":"/work/arc21-capture/scratch","pane":0,"at":{at},"pid":{pid}}}"#
    )
}

/// One constructed attach line 1,000 ms before D3's first turn (turn 1 began at 1794143520024).
fn oc_first() -> String {
    oc_line(
        "agentlemancer.session.attached",
        1_794_143_519_024,
        3_425_000,
    )
}

fn joined(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// The plain doctor row of the D3 root over a home holding only its database and `event_files`.
fn oc_row(event_files: &[(String, String)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let opencode = home.join("xdg-data/opencode");
    fs::create_dir_all(&opencode).unwrap();
    fs::copy(
        agents_fixtures().join("opencode-d3/opencode.db"),
        opencode.join("opencode.db"),
    )
    .unwrap();
    let events = home.join("data/events");
    fs::create_dir_all(&events).unwrap();
    for (name, body) in event_files {
        fs::write(events.join(name), body).unwrap();
    }
    track(&home.join("data"), &[(HarnessKind::Opencode, OC_ROOT)]);
    let section = ledger_section(&doctor(home, "plain"));
    row(&section, OC_ROOT).to_owned()
}

/// D3's log with a first line before the first turn: complete coverage, waiting 84,771 ms.
fn oc_complete() -> Vec<String> {
    let mut lines = vec![oc_first()];
    lines.extend(oc_lines());
    lines
}

#[test]
fn t9_3_opencode_waiting_is_complete_only_when_the_whole_history_was_read() {
    // Control: the whole log, with a first line before the first turn.
    let live = oc_live();
    has(
        &oc_row(&[(live.clone(), joined(&oc_complete()))]),
        "waiting time ~84.8 s",
    );
    // An unparseable line in the middle may have been a permission ask: coverage is lost.
    let mut junk = oc_complete();
    junk.insert(30, "this line is not an event".to_owned());
    has(
        &oc_row(&[(live.clone(), joined(&junk))]),
        "waiting time ? (missing hook history)",
    );
    // The same lines in contiguous generations 0, 1 and the live file (2): still complete.
    let all = oc_complete();
    let (zero, rest) = all.split_at(24);
    let (one, two) = rest.split_at(22);
    has(
        &oc_row(&[
            (format!("{live}.0"), joined(zero)),
            (format!("{live}.1"), joined(one)),
            (live.clone(), joined(two)),
        ]),
        "waiting time ~84.8 s",
    );
    // Generation 1 absent between 0 and 2: a hole in the middle of the history.
    has(
        &oc_row(&[
            (format!("{live}.0"), joined(zero)),
            (format!("{live}.2"), joined(one)),
            (live.clone(), joined(two)),
        ]),
        "waiting time ? (missing hook history)",
    );
    // The oldest generations pruned: the log begins after the first turn did.
    has(
        &oc_row(&[(format!("{live}.2"), joined(one)), (live, joined(two))]),
        "waiting time ? (missing hook history)",
    );
}

#[test]
fn t9_3_opencode_a_pid_inverted_wait_edge_is_read_in_delivery_order_not_line_order() {
    // Inside turn 5 (103,384–124,927 ms after the start), clear of the log's own waits: a reply
    // physically before its ask, from reporters forked one pid apart within a second — one spawn run
    // whose pid offsets put the ask first (ADR-0039). Key order reads ask 104,000 → reply 104,600:
    // +600 ms on 84,771 = 85,371 (`~85.4 s`). Line order would leave the ask open to the next
    // reply, 123,214: +1,560 (`~86.3 s`).
    let mut lines = oc_complete();
    let after_status = 1 + 14;
    lines.insert(
        after_status,
        oc_line("permission.asked", 1_794_143_624_024, 3_551_999),
    );
    lines.insert(
        after_status,
        oc_line("permission.replied", 1_794_143_624_624, 3_552_000),
    );
    has(
        &oc_row(&[(oc_live(), joined(&lines))]),
        "waiting time ~85.4 s",
    );
}

// ---- ownership and absence at the binary: one standing for every reader (ADR-0049) --------------

/// The plain doctor row of `card` over a fresh home that `setup` fills.
fn solo_row(card: (HarnessKind, &str), setup: impl FnOnce(&Path)) -> String {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    setup(home);
    track(&home.join("data"), &[card]);
    let section = ledger_section(&doctor(home, "plain"));
    row(&section, card.1).to_owned()
}

/// Copies the entries of `from` whose name holds `needle` into `to`.
fn copy_matching(from: &Path, to: &Path, needle: &str) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name().to_string_lossy().contains(needle) {
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }
}

#[test]
fn t9_4_omp_a_fork_whose_parent_is_gone_reads_unknown() {
    // D4's F with P absent from the Session folder: the copies cannot be told from F's own work
    // (Rule Mo, `AncestorMiss::Gone`), so none of the four stats is an own figure — `Unknown`, never
    // `Partial(0)`, never an exact zero.
    let sessions = agents_fixtures().join("omp-d4/sessions");
    let slug_dir = fs::read_dir(&sessions)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let fork = solo_row((HarnessKind::Omp, OMP_F), |home| {
        copy_matching(
            &slug_dir,
            &home
                .join("omp/sessions")
                .join(slug_dir.file_name().unwrap()),
            OMP_F,
        );
    });
    for stat in ["turn time", "model time", "tool time", "waiting time"] {
        has(&fork, &format!("{stat} ? (ownership unproved)"));
    }
}

#[test]
fn t9_2_claude_an_undecidable_ancestry_reads_unknown() {
    // Arc 20's live fork L2 beside its parent L1 with one line that is not a record (constructed,
    // as `claude_ledger.rs` A3's `Unreadable` case): Rule Fk cannot tell L2's own records.
    const L1: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
    const L2: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";
    const PLIVE: &str = "/work/project-c570b666";
    let live = agents_fixtures().join("claude-ledger-live/projects/-work-project-c570b666");
    let fork = solo_row((HarnessKind::ClaudeCode, L2), |home| {
        let project = home.join(".claude/projects").join(
            agentlemancer_agents::claude_code::project_dir_name(Path::new(PLIVE)),
        );
        fs::create_dir_all(&project).unwrap();
        let mut broken = fs::read(live.join(format!("{L1}.jsonl"))).unwrap();
        broken.extend_from_slice(b"not a record\n");
        fs::write(project.join(format!("{L1}.jsonl")), broken).unwrap();
        fs::copy(
            live.join(format!("{L2}.jsonl")),
            project.join(format!("{L2}.jsonl")),
        )
        .unwrap();
    });
    for stat in ["turn time", "model time", "tool time", "waiting time"] {
        has(&fork, &format!("{stat} ? (ownership unproved)"));
    }
}

// ---- T9.2: the classifier's independent oracle and D2's replay over every committed session -------

/// `message.content` holds a `tool_result` block.
fn is_tool_result(record: &serde_json::Value) -> bool {
    record["message"]["content"]
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_result"))
}

/// A user record's text blocks (or its string content), joined by spaces.
fn user_text(record: &serde_json::Value) -> String {
    match &record["message"]["content"] {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}

/// One turn of the independent oracle: its start stamp(s) and the first line that began it.
struct OracleTurn {
    stamps: Vec<i64>,
    start: i64,
    line: usize,
}

/// Rules Cs and Ta (ADR-0049), re-derived here from the transcript's bytes with nothing of
/// the production recipe in common: returns the 1-based lines of the `turn_duration` records
/// that reach back to exactly one earlier turn (the deferral aggregates) and the lines of those
/// that match none or several (unclassified). Bound B = 100 ms (D5 O10, D1 O8).
fn independent_aggregates(main: &Path) -> (Vec<usize>, Vec<usize>) {
    const B: i64 = 100;
    let records: Vec<(usize, serde_json::Value)> = fs::read_to_string(main)
        .unwrap()
        .lines()
        .enumerate()
        .map(|(n, line)| (n + 1, serde_json::from_str(line).unwrap()))
        .filter(|(_, r): &(usize, serde_json::Value)| {
            (r.get("timestamp").is_some() || r["type"] == "queue-operation")
                && r["isSidechain"] != true
        })
        .collect();
    // Start records, then a dequeue followed by a user start forms one turn.
    enum Start {
        User(i64, usize),
        Dequeue(i64, usize),
    }
    let mut starts = Vec::new();
    for (n, r) in &records {
        let Some(stamp) = r["timestamp"].as_str().map(stamp_ms) else {
            continue;
        };
        if r["type"] == "user" && !is_tool_result(r) {
            let origin = r["turnOrigin"].as_str();
            let text = user_text(r);
            let promptable = r.get("promptId").is_some();
            let peer = text.contains("<teammate-message") && promptable;
            let human = origin == Some("human")
                || (origin.is_none() && r["isMeta"] != true && promptable && !peer);
            let segment = (promptable && origin.is_some_and(|o| o != "human")) || peer;
            if human || segment {
                starts.push(Start::User(stamp, *n));
            }
        } else if r["type"] == "queue-operation" && r["operation"] == "dequeue" {
            starts.push(Start::Dequeue(stamp, *n));
        }
    }
    let mut turns: Vec<OracleTurn> = Vec::new();
    let mut index = 0;
    while index < starts.len() {
        match (&starts[index], starts.get(index + 1)) {
            (Start::Dequeue(a, line), Some(Start::User(b, _))) => {
                turns.push(OracleTurn {
                    stamps: vec![*a, *b],
                    start: (*a).min(*b),
                    line: *line,
                });
                index += 2;
            }
            (Start::User(a, line) | Start::Dequeue(a, line), _) => {
                turns.push(OracleTurn {
                    stamps: vec![*a],
                    start: *a,
                    line: *line,
                });
                index += 1;
            }
        }
    }
    let summaries: Vec<usize> = records
        .iter()
        .filter(|(_, r)| r["type"] == "system" && r["subtype"] == "stop_hook_summary")
        .map(|(n, _)| *n)
        .collect();
    let (mut aggregates, mut unclassified) = (Vec::new(), Vec::new());
    for (position, (n, r)) in records.iter().enumerate() {
        if !(r["type"] == "system" && r["subtype"] == "turn_duration") {
            continue;
        }
        let stamp = stamp_ms(r["timestamp"].as_str().unwrap());
        let implied = stamp - r["durationMs"].as_i64().unwrap();
        let own = turns.iter().rposition(|t| t.start <= stamp);
        // Rule 2: a stop-hook summary since the turn began, and not immediately before the record.
        let outside = own.is_some_and(|k| {
            let since = summaries.iter().any(|m| turns[k].line <= *m && m < n);
            let before = position
                .checked_sub(1)
                .map(|p| &records[p].1)
                .is_some_and(|p| p["type"] == "system" && p["subtype"] == "stop_hook_summary");
            since && !before
        });
        // Rule 3: ordinary.
        if let (Some(k), false) = (own, outside)
            && implied >= turns[k].start - B
        {
            turns[k].start = turns[k].start.min(implied);
            continue;
        }
        // Rule 4: reach back to the turns whose start lies within B of the implied start.
        let pool: Vec<&OracleTurn> = match (own, outside) {
            (Some(k), false) => turns.iter().filter(|t| t.start < turns[k].start).collect(),
            _ => turns.iter().collect(),
        };
        let candidates = pool
            .iter()
            .filter(|t| {
                t.stamps.iter().any(|s| (s - implied).abs() <= B) || (t.start - implied).abs() <= B
            })
            .count();
        if candidates == 1 {
            aggregates.push(*n);
        } else {
            unclassified.push(*n);
        }
    }
    (aggregates, unclassified)
}

/// The main transcript of `session` under one of the agents crate's native Claude Code fixture trees.
fn native_main(tree: &str, session: &str) -> PathBuf {
    let projects = agents_fixtures().join(tree).join("projects");
    for project in fs::read_dir(&projects).unwrap() {
        let candidate = project.unwrap().path().join(format!("{session}.jsonl"));
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!("no transcript of {session} under {}", projects.display());
}

#[test]
fn t9_2_the_independent_classifier_names_exactly_the_aggregates_the_entries_list() {
    // D1 O8: l.141 and l.188; D5's expected-interval table: W l.78 and l.120, S l.91, X l.78 (the
    // result's notification turn) and l.107 (outside any turn, at Esc), Ga l.71, Gc l.72, Gd l.71,
    // Gf l.71; Gb and Gdm have none. No other record — and none unclassified. This oracle shares no
    // code with the production classifier; it validates the table the black-box walls (J56) rest on.
    for (tree, session, lines) in [
        ("claude-ledger-d1", D1, &[141, 188][..]),
        ("claude-ledger-d5", W, &[78, 120]),
        ("claude-ledger-d5", S, &[91]),
        ("claude-ledger-d5", X, &[78, 107]),
        ("claude-ledger-d5", GA, &[71]),
        ("claude-ledger-d5", GB, &[]),
        ("claude-ledger-d5", GC, &[72]),
        ("claude-ledger-d5", GD, &[71]),
        ("claude-ledger-d5", GDM, &[]),
        ("claude-ledger-d5", GF, &[71]),
    ] {
        let (aggregates, unclassified) = independent_aggregates(&native_main(tree, session));
        assert_eq!(
            aggregates, lines,
            "{session}: the aggregates the entries list"
        );
        assert!(
            unclassified.is_empty(),
            "{session}: unclassified {unclassified:?}"
        );
    }
}

/// `compare14.py`'s per-session figures, recomputed from the bytes: `(Σ intervals, own checkpoint,
/// requests without a block, blocks without a request)`; `None` for a session with no
/// `api-request` record or no own checkpoint.
fn d2_report(main: &Path) -> Option<(i64, i64, usize, usize)> {
    let mut files = vec![main.to_path_buf()];
    jsonl_under(&main.with_extension(""), &mut files);
    let (mut starts, mut ends) = (BTreeMap::new(), BTreeMap::new());
    let mut checkpoint = None;
    for file in &files {
        for line in fs::read_to_string(file).unwrap().lines() {
            let Ok(record) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let stamp = record["timestamp"].as_str().map(stamp_ms);
            match (record["type"].as_str(), stamp) {
                (Some("api-request"), Some(at)) => {
                    starts.insert(record["id"].as_str()?.to_owned(), at);
                }
                (Some("assistant"), Some(at)) => {
                    if let Some(request) = record["requestRef"].as_str() {
                        let end = ends.entry(request.to_owned()).or_insert(at);
                        *end = (*end).max(at);
                    }
                }
                (Some("cost-state"), _) if file == main => {
                    checkpoint = record["totalAPIDuration"].as_i64();
                }
                _ => {}
            }
        }
    }
    let checkpoint = checkpoint.filter(|c| *c > 0)?;
    if starts.is_empty() {
        return None;
    }
    let sum = starts
        .iter()
        .filter_map(|(id, start)| ends.get(id).map(|end| end - start))
        .sum();
    let without_block = starts.keys().filter(|id| !ends.contains_key(*id)).count();
    let without_request = ends.keys().filter(|id| !starts.contains_key(*id)).count();
    Some((sum, checkpoint, without_block, without_request))
}

/// Every committed Claude Code main transcript: `claude-ledger*/projects/<project>/<id>.jsonl`.
fn committed_claude_transcripts() -> Vec<PathBuf> {
    let mut found = Vec::new();
    for tree in fs::read_dir(agents_fixtures()).unwrap() {
        let tree = tree.unwrap().path();
        let name = tree.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("claude-ledger") {
            continue;
        }
        let Ok(projects) = fs::read_dir(tree.join("projects")) else {
            continue;
        };
        for project in projects {
            for file in fs::read_dir(project.unwrap().path()).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_some_and(|e| e == "jsonl") {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found
}

#[test]
fn t9_2_d2_replay_sweeps_every_committed_checkpoint_session_by_the_entrys_own_rule() {
    // D2 (`compare14.py`): a session has complete coverage when no request lacks a block and no
    // block lacks a request; every complete one must lie in 0.98–1.00 (D2's failure condition), and
    // C8 — D2's quoted 3,400 / 3,435 — in its 0.985–0.996 band. D2's two incomplete entries
    // reproduce to the digit (0.3033, and 0.3323 with one dangling ref). The operator's 13 complete
    // transcripts are not committed: committing them under
    // `claude-ledger-d2/` adds them to this sweep with no edit here.
    let (mut complete, mut incomplete) = (Vec::new(), Vec::new());
    for main in committed_claude_transcripts() {
        let session = main.file_stem().unwrap().to_string_lossy().into_owned();
        if let Some((sum, checkpoint, no_block, no_request)) = d2_report(&main) {
            let bucket = if no_block == 0 && no_request == 0 {
                &mut complete
            } else {
                &mut incomplete
            };
            bucket.push((session, sum, checkpoint, no_block, no_request));
        }
    }
    let session_has =
        |list: &[(String, i64, i64, usize, usize)], id: &str| list.iter().any(|(s, ..)| s == id);
    assert!(
        session_has(&complete, C8) && session_has(&complete, D1),
        "{complete:?}"
    );
    let (mut pooled_sum, mut pooled_checkpoint) = (0, 0);
    for (session, sum, checkpoint, ..) in &complete {
        let ratio = *sum as f64 / *checkpoint as f64;
        assert!(
            (0.98..=1.0).contains(&ratio),
            "{session}: {ratio} outside D2's band"
        );
        if session == C8 {
            assert_eq!((*sum, *checkpoint), (3400, 3435), "D2's quoted pair");
            assert!(
                (0.985..=0.996).contains(&ratio),
                "C8 {ratio} outside 0.985–0.996"
            );
        }
        pooled_sum += sum;
        pooled_checkpoint += checkpoint;
    }
    let pooled = pooled_sum as f64 / pooled_checkpoint as f64;
    assert!((0.98..=1.0).contains(&pooled), "pooled {pooled}");
    // D2's incomplete entries (a fork subagent with dangling refs; a session with one dangling ref).
    for (sum, checkpoint, dangling) in [(23_251, 76_649, None), (8_215, 24_718, Some(1))] {
        let entry = incomplete
            .iter()
            .find(|(_, s, c, ..)| (*s, *c) == (sum, checkpoint))
            .unwrap_or_else(|| panic!("D2's incomplete entry {sum}/{checkpoint}: {incomplete:?}"));
        assert!(entry.4 > 0, "its blocks without a request: {entry:?}");
        if let Some(count) = dangling {
            assert_eq!(entry.4, count, "{entry:?}");
        }
        assert!((entry.1 as f64 / entry.2 as f64) < 0.98, "{entry:?}");
    }
    // The doctor reads the same union and checkpoint for each complete session.
    for (session, sum, checkpoint, ..) in &complete {
        let row = if session == C8 || session == D1 {
            plain(session)
        } else {
            continue;
        };
        let busy = compact(*checkpoint);
        assert!(
            row.contains(&busy),
            "{session}: busy {busy} (Σ {sum}) in {row}"
        );
    }
}
