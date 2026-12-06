//! Arc 20 slice 1, acceptance A4 (doctor half): `gentle doctor`'s `== Ledger ==` section
//! (ADR-0049) through the built binary — one source row per harness, one compact row per
//! tracked Claude Code Session, in its compact
//! words: `?` with its reason, a recorded zero `0`, `~` before an estimate, Claude's context
//! `*` and its note, k/M tokens, USD to two decimals and `<$0.01`, ms below a second and seconds
//! with one decimal above, `over by <tokens>`, opencode's and omp's reader rows (slices 2 and 3:
//! this test's home holds no opencode database and no omp `sessions/`), and every foreign string inert.
//!
//! Arc 21 slice 2: the timing pieces are the four stats — `turn time`, `model time`,
//! `tool time`, `waiting time`, a model or tool busy total in brackets when it differs — read in the
//! plain words (the home's config sets `[theme] mode = "plain"`; doctor speaks the configured
//! vocabulary). Expectations that pinned a stat `not recorded` now computed are rewritten to the
//! computed result; the checkpoint's `totalToolDuration` is no longer the Session's tool time.
//!
//! Hermetic: `env_clear`, then `HOME`, the XDG dirs, `PI_CODING_AGENT_DIR`,
//! `AGENTLEMANCER_DATA_DIR` and `AGENTLEMANCER_CONFIG_DIR` inside this test's temp dir, and a
//! `PATH` holding only `ps` and `git`: no mux is asked, no harness root of the operator is read.
//! The native transcripts are the agents crate's committed fixtures; the records this file writes
//! itself are **constructed** and say so.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};

const P59: &str = "/work/project-59cf08a9";
const C1: &str = "1bd7366f-8a8a-466e-976b-02da5b629fe0";
const P4B: &str = "/work/project-4b5fa6ab";
const C2: &str = "9f1190df-ce9a-4f6f-a3e0-7d9c988c0ced";
const P91: &str = "/work/project-91d248fb";
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const P78: &str = "/work/project-78eee4ed";
const C8: &str = "2ed6036b-bdb2-40f5-b785-6b272d25e7f6";
/// The folder of the constructed Sessions.
const PA4: &str = "/work/project-a4";
/// C1's first 2952 lines, as a second Session (constructed: C1's records under another id).
const K: &str = "0a4c1000-0000-4000-8000-00000000c1c1";
const TINY: &str = "0a4c1000-0000-4000-8000-000000000001";
const OVER: &str = "0a4c1000-0000-4000-8000-000000000002";
const HOSTILE: &str = "0a4c1000-0000-4000-8000-000000000003";
const EST: &str = "0a4c1000-0000-4000-8000-000000000004";
/// Constructed (D19): a checkpoint recording 1e-10 USD of cost, 0.1 ms of API time and 0.25 ms of
/// tool time — positive amounts below every display unit.
const SUBUNIT: &str = "0a4c1000-0000-4000-8000-000000000005";
/// Arc 21's D1 desk capture (Claude Code 2.1.312), and its folder.
const D1: &str = "58b6b221-d9b7-406c-ba3c-27b156b94c28";
const PD1: &str = "/work/arc21-capture/scratch";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger/projects")
}

fn dir_name(folder: &str) -> String {
    agentlemancer_agents::claude_code::project_dir_name(Path::new(folder))
}

fn native(folder: &str, stem: &str) -> Vec<u8> {
    fs::read(
        fixtures()
            .join(dir_name(folder))
            .join(format!("{stem}.jsonl")),
    )
    .unwrap()
}

fn first_lines(bytes: &[u8], n: usize) -> Vec<u8> {
    bytes
        .split_inclusive(|b| *b == b'\n')
        .take(n)
        .flatten()
        .copied()
        .collect()
}

/// `bytes` with every occurrence of one Session id replaced by another (same length).
fn rename_session(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .replace(from, to)
        .into_bytes()
}

/// Writes a transcript and, for every Session its first 32 records name in `session_id` that has no
/// file beside it, a surviving one-record transcript sharing none of its records: the named Session
/// is present and unrelated, so the Session reads as its own (Rule Fk — a named Session with
/// no file would leave every own-scope fact unknown).
fn write(home: &Path, folder: &str, stem: &str, bytes: &[u8]) {
    let dir = home.join(".claude/projects").join(dir_name(folder));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{stem}.jsonl")), bytes).unwrap();
    let mut named: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(bytes).lines().take(32) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(id) = value.get("session_id").and_then(|v| v.as_str())
            && id != stem
            && !named.iter().any(|n| n == id)
        {
            named.push(id.to_owned());
        }
    }
    for id in named {
        let path = dir.join(format!("{id}.jsonl"));
        if !path.exists() {
            let survivor = format!(
                "{{\"type\":\"user\",\"uuid\":\"survivor-{id}\",\"sessionId\":\"{id}\",\"message\":{{\"role\":\"user\",\"content\":\"survivor\"}}}}\n"
            );
            fs::write(path, survivor).unwrap();
        }
    }
}

/// A constructed 2.1.303-shaped prompt and one assistant request with `usage` on `model`.
fn constructed(stem: &str, prompt: &str, model: &str, usage: &serde_json::Value) -> Vec<u8> {
    let user = serde_json::json!({
        "type": "user", "sessionId": stem, "cwd": PA4, "uuid": format!("{stem}-u"),
        "isSidechain": false, "timestamp": "2026-02-01T00:00:00.000Z",
        "origin": {"kind": "human"}, "promptSource": "typed",
        "message": {"role": "user", "content": prompt},
    });
    let assistant = serde_json::json!({
        "type": "assistant", "sessionId": stem, "cwd": PA4, "uuid": format!("{stem}-a"),
        "isSidechain": false, "timestamp": "2026-02-01T00:00:01.000Z",
        "message": {"id": format!("msg_{}", &stem[24..]), "model": model, "role": "assistant",
            "type": "message", "content": [{"type": "text", "text": "ok"}], "usage": usage},
    });
    format!("{user}\n{assistant}\n").into_bytes()
}

fn usage(input: u64, output: u64, read: u64) -> serde_json::Value {
    serde_json::json!({
        "input_tokens": input, "output_tokens": output, "cache_read_input_tokens": read,
        "cache_creation_input_tokens": 0,
        "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 0},
        "output_tokens_details": {"thinking_tokens": 0},
        "server_tool_use": {"web_search_requests": 0, "web_fetch_requests": 0},
        "service_tier": "standard", "speed": "standard",
    })
}

fn track(data: &Path, sessions: &[&str]) {
    let cards: Vec<CardId> = sessions
        .iter()
        .map(|s| CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new((*s).to_owned()),
        })
        .collect();
    let group = CryptId::new(PathBuf::from(PA4));
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: cards.iter().cloned().collect::<BTreeSet<_>>(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![group],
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

fn doctor(home: &Path) -> String {
    let config = home.join("config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("config.toml"), "[theme]\nmode = \"plain\"\n").unwrap();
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
        .env("PI_CODING_AGENT_DIR", home.join("omp"))
        .env("AGENTLEMANCER_DATA_DIR", home.join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", home.join("config"))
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

fn has(row: &str, piece: &str) {
    assert!(
        row.contains(piece),
        "expected `{piece}` in the ledger row:\n{row}"
    );
}

/// One doctor run over every case, shared by the tests below: its temp dir, the `== Ledger ==`
/// section and the whole report.
static REPORT: LazyLock<(tempfile::TempDir, Vec<String>, String)> = LazyLock::new(run_once);

fn report() -> &'static Vec<String> {
    &REPORT.1
}

fn raw_report() -> &'static str {
    &REPORT.2
}

fn run_once() -> (tempfile::TempDir, Vec<String>, String) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().to_path_buf();
    write(&home, P59, C1, &native(P59, C1));
    write(&home, P4B, C2, &native(P4B, C2));
    write(&home, P78, C8, &native(P78, C8));
    // C7 before its checkpoint, with its forked subagent: an estimate.
    write(
        &home,
        P91,
        EST,
        &rename_session(&first_lines(&native(P91, C7), 61), C7, EST),
    );
    let sub_from = fixtures().join(dir_name(P91)).join(C7).join("subagents");
    let sub_to = home
        .join(".claude/projects")
        .join(dir_name(P91))
        .join(EST)
        .join("subagents");
    fs::create_dir_all(&sub_to).unwrap();
    for entry in fs::read_dir(sub_from).unwrap() {
        let entry = entry.unwrap();
        let bytes = fs::read(entry.path()).unwrap();
        fs::write(
            sub_to.join(entry.file_name()),
            rename_session(&bytes, C7, EST),
        )
        .unwrap();
    }
    write(
        &home,
        P59,
        K,
        &rename_session(&first_lines(&native(P59, C1), 2952), C1, K),
    );
    // Constructed: one haiku request costing 6 000 nano-USD (1 × $1 + 1 × $5 per MTok).
    write(
        &home,
        PA4,
        TINY,
        &constructed(TINY, "tiny", "claude-haiku-4-5-20251001", &usage(1, 1, 0)),
    );
    // Constructed: a request whose context (12 345 + 1 000 000) exceeds the window.
    write(
        &home,
        PA4,
        OVER,
        &constructed(
            OVER,
            "over",
            "claude-sonnet-5",
            &usage(12_345, 1, 1_000_000),
        ),
    );
    // Constructed: hostile text in the prompt (the title) and the model name.
    write(
        &home,
        PA4,
        HOSTILE,
        &constructed(
            HOSTILE,
            "evil\u{1b}[31m\u{202e}title",
            "claude-\u{1b}[31m\u{202e}x",
            &usage(1, 1, 0),
        ),
    );
    // Constructed (D19): one request, then the checkpoint that covers it, recording amounts below
    // every display unit. Exact, positive: never `$0.00`, never `0 ms`.
    let mut subunit = constructed(
        SUBUNIT,
        "subunit",
        "claude-haiku-4-5-20251001",
        &usage(1, 1, 0),
    );
    subunit.extend_from_slice(
        format!(
            "{}\n",
            serde_json::json!({
                "type": "cost-state", "sessionId": SUBUNIT, "totalCostUSD": 1e-10,
                "totalAPIDuration": 0.1, "totalToolDuration": 0.25,
                "startTime": 1_769_816_148_805_u64,
                "modelUsage": {"claude-haiku-4-5-20251001": {
                    "inputTokens": 1, "outputTokens": 1, "thinkingTokens": 0,
                    "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0,
                    "webSearchRequests": 0, "costUSD": 1e-10,
                }},
                "hasUnknownModelCost": false,
            })
        )
        .as_bytes(),
    );
    write(&home, PA4, SUBUNIT, &subunit);
    write_d1(&home);
    track(
        &home.join("data"),
        &[C1, C2, C8, EST, K, TINY, OVER, HOSTILE, SUBUNIT, D1],
    );
    let raw = doctor(&home);
    let section = ledger_section(&raw);
    (dir, section, raw)
}

/// Arc 21 slice 1, T10.2: the D1 desk capture (Claude Code 2.1.312) with its two background
/// agents' transcripts — two aggregate `turn_duration` records Rule Tb leaves out.
fn write_d1(home: &Path) {
    let from = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger-d1/projects")
        .join(dir_name(PD1));
    write(
        home,
        PD1,
        D1,
        &fs::read(from.join(format!("{D1}.jsonl"))).unwrap(),
    );
    let to = home
        .join(".claude/projects")
        .join(dir_name(PD1))
        .join(D1)
        .join("subagents");
    fs::create_dir_all(&to).unwrap();
    for entry in fs::read_dir(from.join(D1).join("subagents")).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

#[test]
fn a4_each_harness_has_a_source_row_and_none_is_not_yet_observed() {
    let section = report();
    assert!(
        section.iter().any(|line| line.starts_with("Claude Code: ")),
        "a Claude Code source row:\n{}",
        section.join("\n")
    );
    // Slice 2: opencode has a reader; this home has no opencode database.
    let database = REPORT.0.path().join("xdg-data/opencode/opencode.db");
    let opencode = format!(
        "opencode: reader opencode-sqlite 1 · no database at {}",
        database.display()
    );
    assert!(
        section.contains(&opencode),
        "expected `{opencode}` in:\n{}",
        section.join("\n")
    );
    // Slice 3: omp has a reader; this home's agent dir holds no `sessions/`.
    let sessions = REPORT.0.path().join("omp/sessions");
    let omp = format!(
        "omp: reader omp-session 1 · no sessions at {}",
        sessions.display()
    );
    assert!(
        section.contains(&omp),
        "expected `{omp}` in:\n{}",
        section.join("\n")
    );
    assert!(
        !section.iter().any(|line| line.contains("not yet observed")),
        "every harness has a reader:\n{}",
        section.join("\n")
    );
    assert!(
        section.iter().any(|line| line.trim()
            == "note: assumed 1,000,000-token window; Claude Code is ground truth"),
        "the assumption's note:\n{}",
        section.join("\n")
    );
}

#[test]
fn a4_a_recorded_zero_is_0_never_unknown() {
    let section = report();
    let zero = row(section, C2);
    for piece in [
        "turns 0",
        "tool calls 0",
        "input 0",
        "output 0",
        "cost $0.00",
        "model time 0 ms",
        "tool time 0 ms",
        "cached n/a",
    ] {
        has(zero, piece);
    }
}

#[test]
fn a4_tokens_read_k_and_m_and_durations_ms_and_seconds() {
    let section = report();
    let k = row(section, K);
    for piece in [
        "turns 8",
        "tool calls 429",
        "input 1.3M",
        "output 711.2k",
        "cache read 208.5M",
        "cache write 2.2M",
        "cached 98%",
        "context left 88%*",
        "cost $67.78",
        "model claude-opus-5-5",
    ] {
        has(k, piece);
    }
    // Arc 21 slice 2: C1 is 2.1.282, before `api-request`; model time's wall is the
    // older-version fallback (trigger → last block, estimated), its busy the own covering
    // checkpoint's `totalAPIDuration` (exact) — was `model time 8893.1 s`, the checkpoint alone.
    has(k, "model time ~");
    has(k, "(busy 8893.1 s)");
    // Tool time is the tool executions' own intervals, never the checkpoint's `totalToolDuration`
    // relabelled (was `tool time 3378.5 s`).
    has(k, "tool time ~");
    assert!(!k.contains("3378.5 s"), "{k}");
    // Turn time is the wall of K's turns, waits included, the two aggregates left out (Rule Ta) —
    // never S1's sum of records (5 282 599 ms) nor the double count (7 275 436 ms).
    has(k, "turn time ~");
    assert!(
        !k.contains("turn time 5282.6 s") && !k.contains("turn time 7275.4 s"),
        "{k}"
    );
    let c8 = row(section, C8);
    // D2's quoted pair: per-request wall 3 400 ms beside the covering checkpoint's 3 435 ms.
    has(c8, "model time ~3.4 s (busy 3.4 s)");
    // The one Write call, tool_use → tool_result by its stamps (was the checkpoint's 2 ms).
    has(c8, "tool time ~12 ms");
    has(c8, "cost $0.11");
}

#[test]
fn t10_2_doctor_reads_turn_time_without_the_background_aggregates() {
    // Arc 21 slice 1's T10.2, under slice 2's definitions (Rule Ta): turn time is the
    // wall of the turns, so the aggregates' spans are never added — neither as S1's double count
    // (C1: Σ 7 339 292 ms; D1: Σ 216 210 ms) nor as S1's sum of the other records (5 346 455 and
    // 145 659 ms), which is not wall time. D1: 19 segments, s10's interrupted turn estimated.
    let section = report();
    let c1 = row(section, C1);
    has(c1, "turn time ~");
    for sum in ["turn time 7339.3 s", "turn time 5346.5 s"] {
        assert!(!c1.contains(sum), "{sum}: {c1}");
    }
    let d1 = row(section, D1);
    has(d1, "turn time ~199.4 s");
    for sum in ["turn time 216.2 s", "turn time 145.7 s"] {
        assert!(!d1.contains(sum), "{sum}: {d1}");
    }
}

#[test]
fn a4_unknown_is_a_question_mark_with_its_reason_never_zero() {
    let section = report();
    let c1 = row(section, C1);
    has(c1, "cost ? (price unavailable)");
    // Arc 21 slice 2: model and tool time are computed for C1 now (estimated), never `not recorded`.
    has(c1, "model time ~");
    has(c1, "tool time ~");
    assert!(!c1.contains("time ? (not recorded)"), "{c1}");
    assert!(!c1.contains("cost $0.00") && !c1.contains("cost ~$0.00"));
}

#[test]
fn a4_an_estimate_is_marked_with_a_tilde_and_below_a_cent_is_less_than_a_cent() {
    let section = report();
    let est = row(section, EST);
    for piece in [
        "cost ~$0.36",
        "input ~30",
        "output ~3.8k",
        "cache read ~568.5k",
        "cache write ~60.5k",
    ] {
        has(est, piece);
    }
    has(row(section, TINY), "cost ~<$0.01");
}

#[test]
fn a4_over_the_window_says_by_how_much_with_the_assumption_mark() {
    has(row(report(), OVER), "context left over by 12.3k*");
}

#[test]
fn a4_a_positive_amount_below_the_display_unit_is_never_zero() {
    // D19: `<$0.01` and `<1 ms` for a positive amount, `0` only for a recorded
    // zero. The checkpoint's own digits are exact, so no tilde. Arc 21 slice 2: the checkpoint's
    // 0.1 ms is model time's busy (exact) beside its wall (the request's trigger → block, 1 000 ms,
    // estimated); there is no tool call, so tool time is a recorded zero.
    let section = report();
    let sub = row(section, SUBUNIT);
    for piece in [
        "cost <$0.01",
        "model time ~1.0 s (busy <1 ms)",
        "tool time 0 ms",
    ] {
        has(sub, piece);
    }
    assert!(
        !sub.contains("cost $0.00") && !sub.contains("busy 0 ms") && !sub.contains("cost ~"),
        "{sub}"
    );
}

#[test]
fn a4_every_foreign_string_is_inert() {
    let hostile = row(report(), HOSTILE);
    has(hostile, "claude-<U+001B>[31m<U+202E>x");
    let all = raw_report();
    assert!(!all.contains('\u{1b}'), "no raw ESC reaches the report");
    assert!(
        !all.contains('\u{202e}'),
        "no raw bidi override reaches the report"
    );
}
