//! **J46 — the Claude Code ledger reaches `I` and `gentle doctor`** (Arc 20 slice 1),
//! and the L1.5 instrument.
//!
//! - `fixture_journey` (A5, L1.4): a real agentlemancer in a private headless `WezTerm` over the
//!   native redacted fixtures: an append reaches the real `I` and `gentle doctor`; a malformed line
//!   makes the facts unknown while the Catalog and the Card survive, and a replacement recovers.
//!   Its step 2b holds the cockpit still while a real inotify queue overflows and an append is
//!   lost to it: only the watcher's rescan flag reads it (ADR-0050 decision 3).
//! - `a_subagent_created_after_a_clean_reading_is_heard` (A5):
//!   a `subagents/` folder and file created after a clean reading reach `I` through the real
//!   `notify` path, and their deletion too.
//! - `the_finder_shows_a_buried_sessions_ledger_without_raising_it` (A5): a
//!   Catalog-only Session's ledger in the Finder's info, no Card made.
//! - `a_held_cold_backfill_keeps_keys_answered_and_a_replacement_ends_it` (A5, L1.4): a cold
//!   backfill held by a 1 TiB hole — in flight by observation of `/proc/<pid>/io`, not by a
//!   timing assumption — leaves keys answered; a replacement installs the new generation's totals
//!   and never the old one's. The race of an old read *completing* after its replacement needs a
//!   gate inside the lane and is pinned there (`ledger_lane_tests`, A6).
//! - `fixture_info_words` (A4, the `I` half): every coverage and quality word and number format
//!   in the real `I`.
//! - `live_protocol` (A7, L1.5; a manual check, compiled only with the `desk-checks` feature): the
//!   verifier over a private capture made
//!   with `ledger-capture` (`src/bin/ledger-capture.rs`) while driving Claude Code 2.1.303+ by
//!   hand. It never launches `claude`. It compares the observer's *current* reading with the
//!   independent oracle fact by fact at raw precision. Missing capture or
//!   prerequisites fail, never skip.
//! - `capture_instrument_records_a_native_lifecycle`,
//!   `capture_instrument_refuses_every_alias_into_an_observed_transcript`,
//!   `live_protocol_fails_explicitly_without_a_capture` and the verifier's own negative controls
//!   (A7, hermetic, not ignored) and `protocol_over_a_capture_of_the_native_fixture` (A7, the
//!   verifier passing over a capture the instrument made from the native fixture).
//!
//! Every Session here is a tracked Dead Card over a transcript the test writes into the harness's
//! private `~/.claude`; no harness runs. The records the test writes itself are **constructed**
//! and each says so.

#![expect(
    clippy::too_many_lines,
    clippy::expect_used,
    reason = "each journey is one story told end to end; a failed `expect` is the test's failure"
)]

use std::fmt::Write as _;
#[path = "../../agentlemancer-agents/tests/support/claude_oracle.rs"]
mod claude_oracle;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_e2e::{Harness, Placement, agent_rows, info_overlay_open};
use anyhow::{Context as _, Result, anyhow, bail};
use claude_oracle::{Amount, Cost, Count, Dec, Expected, Subagent};
use serde_json::Value;

/// The capture directory `live_protocol` verifies.
const CAPTURE_VAR: &str = "AGENTLEMANCER_E2E_LEDGER_CAPTURE";

const P59: &str = "/work/project-59cf08a9";
const C1: &str = "1bd7366f-8a8a-466e-976b-02da5b629fe0";
const P4B: &str = "/work/project-4b5fa6ab";
const C2: &str = "9f1190df-ce9a-4f6f-a3e0-7d9c988c0ced";
const P91: &str = "/work/project-91d248fb";
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const C7A: &str = "agent-83e82020927e543d7";
const P78: &str = "/work/project-78eee4ed";
const C8: &str = "2ed6036b-bdb2-40f5-b785-6b272d25e7f6";
const TINY: &str = "0a4c1000-0000-4000-8000-000000000001";
const OVER: &str = "0a4c1000-0000-4000-8000-000000000002";
const HOSTILE: &str = "0a4c1000-0000-4000-8000-000000000003";
/// Constructed (D19): a checkpoint of 1e-10 USD, 0.1 ms of API time and 0.25 ms of tool time.
const SUBUNIT: &str = "0a4c1000-0000-4000-8000-000000000005";
const OPENCODE: &str = "ses_0a4c1000opencodeA4ses";
const SUBLATE: &str = "0a4c1000-0000-4000-8000-000000000004";
/// The hole that holds a cold backfill: a 1 TiB sparse file takes minutes to read on any machine,
/// so the backfill is in flight for as long as the test needs, whatever its speed.
const HELD_LEN: u64 = 1 << 40;
/// How much the process must read (`rchar`) after the hold is laid for a backfill to be *seen*
/// in flight: eight of the lane's 1 MiB chunks.
const SEEN_IN_FLIGHT: u64 = 8 << 20;

macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

// ---- fixtures -----------------------------------------------------------------------------------

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger/projects")
}

fn dir_name(folder: &Path) -> String {
    agentlemancer_agents::claude_code::project_dir_name(folder)
}

fn native(folder: &str, stem: &str) -> Result<Vec<u8>> {
    let path = fixtures()
        .join(dir_name(Path::new(folder)))
        .join(format!("{stem}.jsonl"));
    fs::read(&path).with_context(|| format!("reading {}", path.display()))
}

fn native_subagent(name: &str) -> Result<Vec<u8>> {
    let path = fixtures()
        .join(dir_name(Path::new(P91)))
        .join(C7)
        .join("subagents")
        .join(name);
    fs::read(&path).with_context(|| format!("reading {}", path.display()))
}

fn first_lines(bytes: &[u8], n: usize) -> Vec<u8> {
    bytes
        .split_inclusive(|b| *b == b'\n')
        .take(n)
        .flatten()
        .copied()
        .collect()
}

/// `bytes` with the fixture's fake project path replaced by `folder` (the recorded `cwd` only;
/// no number, id or record order changes).
fn relocated(bytes: &[u8], from: &str, folder: &Path) -> Result<Vec<u8>> {
    Ok(String::from_utf8(bytes.to_vec())?
        .replace(from, &folder.to_string_lossy())
        .into_bytes())
}

fn transcript_path(harness: &Harness, stem: &str) -> PathBuf {
    harness
        .claude_home()
        .join("projects")
        .join(dir_name(&harness.work_dir()))
        .join(format!("{stem}.jsonl"))
}

/// Writes a transcript and, for every Session its first 32 records name that has no file in the
/// folder yet, a [`claude_oracle::survivor`]: the named Session is present and unrelated, so the
/// Session reads as the slice-1 rule reads it (a named Session with no file leaves
/// every own-scope fact unknown, which a test of that wants through [`write_transcript_alone`]).
fn write_transcript(harness: &Harness, stem: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = write_transcript_alone(harness, stem, bytes)?;
    lay_survivors(harness, stem, bytes)?;
    Ok(path)
}

/// [`write_transcript`] without the survivors: the Sessions it names stay without a file.
fn write_transcript_alone(harness: &Harness, stem: &str, bytes: &[u8]) -> Result<PathBuf> {
    let path = transcript_path(harness, stem);
    fs::create_dir_all(path.parent().context("a transcript has a folder")?)?;
    fs::write(&path, bytes)?;
    Ok(path)
}

/// A survivor for each Session `bytes` (Session `stem`) names that has no transcript yet.
fn lay_survivors(harness: &Harness, stem: &str, bytes: &[u8]) -> Result<()> {
    let named = claude_oracle::named_ids(bytes, stem)
        .map_err(|at| anyhow!("line {} of {stem} is not a record", at.0))?;
    for id in named {
        let path = transcript_path(harness, &id);
        if !path.exists() {
            fs::write(&path, claude_oracle::survivor(&id))?;
        }
    }
    Ok(())
}

fn append(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new().append(true).open(path)?;
    file.write_all(bytes)?;
    Ok(())
}

/// A rename over the transcript: a new inode at the same path.
fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let staged = path.with_extension("staged");
    fs::write(&staged, bytes)?;
    fs::rename(&staged, path)?;
    Ok(())
}

/// Writes `state.json` tracking `claude` Claude Code Sessions and `opencode` opencode ones in
/// one save, through the real `Store` (the harness's own `track` overwrites per harness).
fn track(harness: &Harness, claude: &[&str], opencode: &[&str]) -> Result<()> {
    let group = CryptId::new(harness.work_dir());
    let cards: Vec<CardId> = claude
        .iter()
        .map(|s| (HarnessKind::ClaudeCode, *s))
        .chain(opencode.iter().map(|s| (HarnessKind::Opencode, *s)))
        .map(|(harness, session)| CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        })
        .collect();
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: cards.iter().cloned().collect::<BTreeSet<_>>(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![group.clone()],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(group, cards)]),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    });
    agentlemancer_store::Store::open(harness.data_dir())?.save(&tracking)?;
    Ok(())
}

/// A constructed 2.1.303-shaped human prompt.
fn constructed_prompt(stem: &str, uuid: &str, folder: &Path, text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "user", "sessionId": stem, "uuid": uuid, "cwd": folder.to_string_lossy(),
            "isSidechain": false, "timestamp": "2026-02-01T00:00:00.000Z",
            "origin": {"kind": "human"}, "promptSource": "typed",
            "message": {"role": "user", "content": text},
        })
    )
}

/// A constructed 2.1.303-shaped assistant request with one `tool_use`.
fn constructed_assistant(
    stem: &str,
    id: &str,
    folder: &Path,
    model: &str,
    usage: &Value,
    tool: &str,
) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "assistant", "sessionId": stem, "uuid": format!("{id}-uuid"),
            "cwd": folder.to_string_lossy(), "isSidechain": false,
            "timestamp": "2026-02-01T00:00:01.000Z",
            "message": {"id": id, "model": model, "role": "assistant", "type": "message",
                "content": [{"type": "tool_use", "id": tool, "name": "Read", "input": {}}],
                "usage": usage},
        })
    )
}

fn usage(input: u64, output: u64, read: u64, write_1h: u64) -> Value {
    serde_json::json!({
        "input_tokens": input, "output_tokens": output, "cache_read_input_tokens": read,
        "cache_creation_input_tokens": write_1h,
        "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": write_1h},
        "output_tokens_details": {"thinking_tokens": 0},
        "server_tool_use": {"web_search_requests": 0, "web_fetch_requests": 0},
        "service_tier": "standard", "speed": "standard",
    })
}

// ---- reading the real `I` -------------------------------------------------------------------------

/// Opens `I` on the tracked Card of `session` (Claude Code or opencode), by walking the tree's
/// agent rows until the overlay names it. Leaves the overlay open and answers its screen.
///
/// The tree may still be moving when this is called — a replayed fork appears and Lineage folds
/// its parent behind it, the selection leaving the folded row for a header — so an overlay that
/// names no agent (a header's "not drawn" line) or never opens is closed and the walk starts again,
/// a bounded time (45 s), each wait on the observed state. Only the *opening* is bounded short (8 s):
/// reading the facts of an opened overlay scrolls the immersive narrow `I` past its sheet, which
/// takes many frames on a loaded machine, so it gets the harness's own timeout.
fn open_info(harness: &Harness, sidebar: u64, session: &str) -> Result<String> {
    let mut screen = harness.wait_for_text(sidebar, "the tracked Cards", |text| {
        !agent_rows(text).is_empty()
    })?;
    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    while std::time::Instant::now() < deadline {
        let rows = agent_rows(&screen).len();
        for index in 0..rows.max(1) {
            if harness.select_tree_card(sidebar, index).is_err() {
                break;
            }
            harness.send(sidebar, "I")?;
            let opened = harness
                .wait_for_text_within(
                    sidebar,
                    "the info overlay to open",
                    Duration::from_secs(8),
                    info_overlay_open,
                )
                .and_then(|_| {
                    harness.wait_for_info(sidebar, "the info overlay's facts", |text| {
                        text.contains("harness: ") || text.contains("is not drawn this tick")
                    })
                });
            if let Ok(info) = opened
                && info.contains(&format!("session {session}"))
            {
                return Ok(info);
            }
            harness.send(sidebar, "\u{1b}")?;
            harness.wait_for_text(sidebar, "the info overlay to close", |text| {
                !info_overlay_open(text)
            })?;
        }
        screen = harness.wait_for_text(sidebar, "the tracked Cards", |text| {
            !agent_rows(text).is_empty()
        })?;
    }
    bail!("no agent row of the sidebar opens `I` on {session}:\n{screen}")
}

/// Waits until `I` (open on `session`) shows every one of `pieces`, reading it as a user does —
/// scrolled through every page of the complete facts, which the immersive narrow `I` draws after
/// its sheet and which the timing lines and notes lengthen past one screen: the Card's identity
/// and a fact need not share a viewport.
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

// ================================================================================================
// J46 — A5 (L1.4)
// ================================================================================================

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn fixture_journey() -> Result<()> {
    let harness = harness!();
    let work = harness.work_dir();
    // C7 (native, 2.1.303 headless, a checkpoint on its last line) and its forked subagent.
    let c7 = relocated(&native(P91, C7)?, P91, &work)?;
    let c7_path = write_transcript(&harness, C7, &c7)?;
    let sub_dir = c7_path.with_extension("").join("subagents");
    fs::create_dir_all(&sub_dir)?;
    for name in [format!("{C7A}.jsonl"), format!("{C7A}.meta.json")] {
        fs::write(
            sub_dir.join(&name),
            relocated(&native_subagent(&name)?, P91, &work)?,
        )?;
    }
    // C1 (native, interactive): its first 509 lines for now — demanded only later.
    let c1 = relocated(&native(P59, C1)?, P59, &work)?;
    write_transcript(&harness, C1, &first_lines(&c1, 509))?;
    track(&harness, &[C7, C1], &[])?;
    let (sidebar, pid) = start_cockpit_with_pid(&harness)?;

    // 1. The native reading in the real `I`: Claude Code's own checkpoint, exact.
    open_info(&harness, sidebar, C7)?;
    info_shows(
        &harness,
        sidebar,
        C7,
        &[
            "turns: 1 · exact",
            "tool calls: 22 · exact",
            "cost: $0.38 · exact",
        ],
    )?;
    let section = doctor_ledger(&harness)?;
    let row = doctor_row(&section, C7)?;
    if !row.contains("turns 1") || !row.contains("cost $0.38") {
        bail!("doctor's row agrees with `I` before the append:\n{row}");
    }

    // 2. An append (constructed: a resume after a 2.1.303 checkpoint is ABSENT from the cut)
    //    reaches `I` and doctor: one more prompt, one more priced request and tool call.
    append(
        &c7_path,
        constructed_prompt(C7, "c0000000-0000-4000-8000-0000000000a1", &work, "again").as_bytes(),
    )?;
    append(
        &c7_path,
        constructed_assistant(
            C7,
            "msg_constructed_a1",
            &work,
            "claude-sonnet-5",
            &usage(3, 100, 40_000, 1_000),
            "toolu_constructed_a1",
        )
        .as_bytes(),
    )?;
    info_shows(
        &harness,
        sidebar,
        C7,
        &[
            "turns: 2 · exact",
            "tool calls: 23 · exact",
            "cost: $0.39 · estimated",
        ],
    )?;
    let row = doctor_row(&doctor_ledger(&harness)?, C7)?;
    if !row.contains("turns 2") || !row.contains("cost ~$0.39") {
        bail!("the append reaches doctor too:\n{row}");
    }
    let good = fs::read(&c7_path)?;

    // 2b. A notification overflow, `I` still open on the Card: the cockpit is held still while the
    //    kernel's queue overflows and a further append (constructed) is lost to it; the watcher's
    //    rescan flag alone brings it to `I`. (`good` above stays the two-turn transcript: step 4's
    //    replacement is a new generation with fewer records.)
    append_through_an_overflow(&harness, pid, &c7_path, C7)?;
    info_shows(
        &harness,
        sidebar,
        C7,
        &["turns: 3 · exact", "tool calls: 24 · exact"],
    )?;

    // 3. A ledger error: a malformed complete line. The facts read unknown with the last reading
    //    kept under `last read`; the Card and the Catalog are untouched.
    append(&c7_path, b"{\"type\":\"assistant\",\n")?;
    info_shows(
        &harness,
        sidebar,
        C7,
        &["turns: unknown · malformed record"],
    )?;
    // The four timing lines and their notes lengthen the block: the `last read` rows are below the
    // first screen. Scroll to them, then back to the Card's own facts.
    for _ in 0..40 {
        harness.send(sidebar, "j")?;
    }
    harness.wait_for_text(sidebar, "the last reading kept under `last read`", |text| {
        text.contains("last read")
    })?;
    for _ in 0..120 {
        harness.send(sidebar, "k")?;
    }
    // The sheet's own rows: the Card's state word and the stats table stay drawn beside the error.
    harness.wait_for_text(
        sidebar,
        "the Card's own facts, readable beside the ledger error",
        // The error's own words in the run's presentation: the immersive sheet's stats table reads
        // `? (malformed record)`, plain's facts `unknown · malformed record`.
        |text| {
            text.contains("Dead")
                && text.contains(agentlemancer_e2e::per_words(
                    "? (malformed record)",
                    "turns: unknown · malformed record",
                ))
        },
    )?;
    harness.send(sidebar, "\u{1b}")?;
    let list = harness.wait_for_text(sidebar, "the list after the ledger error", |text| {
        !info_overlay_open(text)
    })?;
    if agent_rows(&list).len() != 2 {
        bail!("both Cards stay listed after a ledger error:\n{list}");
    }
    let row = doctor_row(&doctor_ledger(&harness)?, C7)?;
    if !row.contains("? (malformed record)") {
        bail!("doctor says the source failed, and why:\n{row}");
    }

    // 4. Recovery: a replacement without the bad line is a new generation, read whole.
    replace(&c7_path, &good)?;
    open_info(&harness, sidebar, C7)?;
    info_shows(
        &harness,
        sidebar,
        C7,
        &["turns: 2 · exact", "cost: $0.39 · estimated"],
    )?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the overlay to close", |text| {
        !info_overlay_open(text)
    })?;

    Ok(())
}

// ================================================================================================
// A4 — the `I` half: words and formats
// ================================================================================================

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn fixture_info_words() -> Result<()> {
    let harness = harness!();
    let work = harness.work_dir();
    write_transcript(&harness, C2, &relocated(&native(P4B, C2)?, P4B, &work)?)?;
    write_transcript(&harness, C8, &relocated(&native(P78, C8)?, P78, &work)?)?;
    // C1 up to its exit checkpoint: Claude Code's own totals, nothing after them.
    write_transcript(
        &harness,
        C1,
        &relocated(&first_lines(&native(P59, C1)?, 2952), P59, &work)?,
    )?;
    // C7 before its checkpoint, with its subagent: an estimate.
    let c7_path = write_transcript(
        &harness,
        C7,
        &relocated(&first_lines(&native(P91, C7)?, 61), P91, &work)?,
    )?;
    let sub_dir = c7_path.with_extension("").join("subagents");
    fs::create_dir_all(&sub_dir)?;
    for name in [format!("{C7A}.jsonl"), format!("{C7A}.meta.json")] {
        fs::write(
            sub_dir.join(&name),
            relocated(&native_subagent(&name)?, P91, &work)?,
        )?;
    }
    // Constructed: 6 000 nano-USD of haiku; a context over the window; hostile model text.
    for (stem, model, u) in [
        (TINY, "claude-haiku-4-5-20251001", usage(1, 1, 0, 0)),
        (OVER, "claude-sonnet-5", usage(12_345, 1, 1_000_000, 0)),
        (HOSTILE, "claude-\u{1b}[31m\u{202e}x", usage(1, 1, 0, 0)),
    ] {
        let mut bytes = constructed_prompt(stem, &format!("{stem}-u"), &work, stem);
        bytes.push_str(&constructed_assistant(
            stem,
            &format!("msg_{stem}"),
            &work,
            model,
            &u,
            &format!("toolu_{stem}"),
        ));
        write_transcript(&harness, stem, bytes.as_bytes())?;
    }
    // Constructed (D19): amounts below every display unit, recorded by a checkpoint: positive,
    // exact, never `0`, with the raw digits beside the formatted word.
    let mut subunit = constructed_prompt(SUBUNIT, &format!("{SUBUNIT}-u"), &work, SUBUNIT);
    subunit.push_str(&constructed_assistant(
        SUBUNIT,
        &format!("msg_{SUBUNIT}"),
        &work,
        "claude-haiku-4-5-20251001",
        &usage(1, 1, 0, 0),
        &format!("toolu_{SUBUNIT}"),
    ));
    let checkpoint = serde_json::json!({
        "type": "cost-state", "sessionId": SUBUNIT, "totalCostUSD": 1e-10,
        "totalAPIDuration": 0.1, "totalToolDuration": 0.25,
        "startTime": 1_769_816_148_805_u64,
        "modelUsage": {"claude-haiku-4-5-20251001": {
            "inputTokens": 1, "outputTokens": 1, "thinkingTokens": 0,
            "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0,
            "webSearchRequests": 0, "costUSD": 1e-10,
        }},
        "hasUnknownModelCost": false,
    });
    subunit.push_str(&checkpoint.to_string());
    subunit.push('\n');
    write_transcript(&harness, SUBUNIT, subunit.as_bytes())?;
    harness.seed_opencode_catalog(OPENCODE)?;
    track(
        &harness,
        &[C2, C8, C1, C7, TINY, OVER, HOSTILE, SUBUNIT],
        &[OPENCODE],
    )?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    let cases: [(&str, &[&str]); 9] = [
        (
            C2,
            &[
                "turns: 0 · exact",
                "input: 0 tokens · exact",
                "cost: $0.00 · exact",
                "raw 0 USD",
                "cached: not applicable",
                "context left: unknown · not recorded",
                "model: unknown · not recorded",
                "0 ms · exact · request stamps",
                "raw 0 ms",
            ],
        ),
        (
            C1,
            &[
                "input: 1,296,032 tokens · exact",
                "output: 711,246 tokens · exact",
                "cache read: 208,488,977 tokens · exact",
                "cost: $67.78 · exact",
                "raw 67.77601639999995 USD",
                "last checkpoint: $67.78 · raw 67.77601639999995 USD",
                "context left: 88%* · 116,789 of 1,000,000 tokens used",
                "note: assumed 1,000,000-token window; Claude Code is ground truth",
                "model: claude-opus-5-5",
                "raw 8893099 ms",
                // Arc 21 slice 2 (Rule Ta): C1's two background-agent aggregates
                // (lines 680 and 2947) are left out of a wall of held and ordinary turns.
                "· estimated · turn records · raw",
            ],
        ),
        (
            C7,
            &[
                "cost: $0.36 · estimated",
                "raw 0.3599141 USD",
                "input: 30 tokens · estimated",
            ],
        ),
        (
            C8,
            &[
                "3.4 s · estimated · request stamps",
                "raw 3400 ms",
                "raw 3435 ms",
                "cost: $0.11 · exact",
                "raw 0.1071721 USD",
            ],
        ),
        (TINY, &["cost: <$0.01 · estimated", "raw 0.000006 USD"]),
        (SUBUNIT, &["cost: <$0.01 · exact", "raw 0.0000000001 USD"]),
        (OVER, &["context left: 0%* · over by 12,345 tokens"]),
        (HOSTILE, &["model: claude-<U+001B>[31m<U+202E>x"]),
        // Slice 2: opencode has a reader now. The seeded Catalog's minimal `session`
        // table has no `cost` column — a schema the ledger does not know, said so, never guessed.
        (
            OPENCODE,
            &["ledger: opencode database · unknown · unsupported format"],
        ),
    ];
    for (session, pieces) in cases {
        open_info(&harness, sidebar, session)?;
        info_shows(&harness, sidebar, session, pieces)?;
        harness.send(sidebar, "\u{1b}")?;
        harness.wait_for_text(sidebar, "the overlay to close", |text| {
            !info_overlay_open(text)
        })?;
    }
    Ok(())
}

// ================================================================================================
// A7 (L1.5) — the capture instrument and the live protocol's verifier
// ================================================================================================

/// FNV-1a 64, spelled as `ledger-capture` spells it.
fn fnv1a64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

fn capture_step(transcript: &Path, capture: &Path, label: &str) -> Result<std::process::Output> {
    Command::new(env!("CARGO_BIN_EXE_ledger-capture"))
        .args(["step", "--transcript"])
        .arg(transcript)
        .arg("--capture")
        .arg(capture)
        .args(["--label", label])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output()
        .context("running ledger-capture")
}

fn step_record(capture: &Path, n: u64) -> Result<Value> {
    let path = capture.join("steps").join(format!("{n:04}.json"));
    Ok(serde_json::from_slice(
        &fs::read(&path).with_context(|| format!("reading {}", path.display()))?,
    )?)
}

/// Builds a capture of a native lifecycle out of C1 in `root`: lines 1–2948 (before the exit),
/// 1–2952 (the exit checkpoint), 1–2972 (the resume), the same bytes under a new inode, and an
/// equal-size rewrite in place. Returns the transcript's path and the capture's.
fn native_capture(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let projects = root.join("claude/projects").join(dir_name(Path::new(P59)));
    fs::create_dir_all(&projects)?;
    let transcript = projects.join(format!("{C1}.jsonl"));
    let capture = root.join("capture");
    let c1 = native(P59, C1)?;
    let before_exit = first_lines(&c1, 2948);
    let at_exit = first_lines(&c1, 2952);
    // The in-place rewrite changes one placeholder's digit (free text, valid JSON, same size).
    let rewritten = String::from_utf8(c1.clone())?
        .replacen("<text 819 bytes>", "<text 818 bytes>", 1)
        .into_bytes();
    if rewritten == c1 || rewritten.len() != c1.len() {
        bail!("C1 holds the placeholder the in-place rewrite changes");
    }
    let record = |label: &str| -> Result<()> {
        let before = fs::read(&transcript)?;
        let modified = fs::metadata(&transcript)?.modified()?;
        let output = capture_step(&transcript, &capture, label)?;
        if !output.status.success() {
            bail!(
                "ledger-capture failed at {label}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        if fs::read(&transcript)? != before || fs::metadata(&transcript)?.modified()? != modified {
            bail!("ledger-capture changed the transcript at {label}");
        }
        Ok(())
    };
    fs::write(&transcript, &before_exit)?;
    record("prompt with tools")?;
    append(&transcript, &at_exit[before_exit.len()..])?;
    record("exit")?;
    append(&transcript, &c1[at_exit.len()..])?;
    record("resume")?;
    replace(&transcript, &c1)?;
    record("replaced")?;
    let file = fs::OpenOptions::new().write(true).open(&transcript)?;
    (&file).write_all(&rewritten)?;
    drop(file);
    record("rewritten in place")?;
    Ok((transcript, capture))
}

#[test]
fn capture_instrument_records_a_native_lifecycle() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (transcript, capture) = native_capture(root.path())?;
    let c1 = native(P59, C1)?;
    let steps: Vec<Value> = (1..=5)
        .map(|n| step_record(&capture, n))
        .collect::<Result<_>>()?;
    let sizes: Vec<u64> = steps
        .iter()
        .map(|s| s["size"].as_u64().unwrap_or(0))
        .collect();
    assert_eq!(
        sizes,
        vec![
            first_lines(&c1, 2948).len() as u64,
            first_lines(&c1, 2952).len() as u64,
            c1.len() as u64,
            c1.len() as u64,
            c1.len() as u64,
        ]
    );
    let intact: Vec<Option<bool>> = steps
        .iter()
        .map(|s| s["prefix_of_previous"]["intact"].as_bool())
        .collect();
    assert_eq!(
        intact,
        vec![None, Some(true), Some(true), Some(true), Some(false)]
    );
    let same_inode: Vec<Option<bool>> = steps
        .iter()
        .map(|s| s["same_inode_as_previous"].as_bool())
        .collect();
    assert_eq!(
        same_inode,
        vec![None, Some(true), Some(true), Some(false), Some(true)]
    );
    // The exit step recorded exactly the four appended records, the checkpoints among them.
    let appended: Vec<u64> = steps[1]["appended"]
        .as_array()
        .map(|a| a.iter().filter_map(|r| r["line"].as_u64()).collect())
        .unwrap_or_default();
    assert_eq!(appended, vec![2949, 2950, 2951, 2952]);
    let checkpoints: Vec<u64> = steps[1]["cost_states"]
        .as_array()
        .map(|a| a.iter().filter_map(|r| r["line"].as_u64()).collect())
        .unwrap_or_default();
    assert_eq!(checkpoints, vec![2949, 2951]);
    // The rewrite in place is recorded whole (its earlier bytes did not survive).
    assert_eq!(steps[4]["appended"].as_array().map(Vec::len), Some(2972));
    // Snapshots are the bytes as they were, and the hash says so.
    for (n, step) in steps.iter().enumerate() {
        let snapshot = fs::read(
            capture
                .join("steps")
                .join(format!("{:04}", n + 1))
                .join("transcript.jsonl"),
        )?;
        assert_eq!(
            Some(fnv1a64(&snapshot).as_str()),
            step["whole_hash"].as_str()
        );
    }
    // A capture inside the transcript's folder is refused; nothing is written beside it.
    let beside = transcript.parent().context("folder")?.join("capture-here");
    let output = capture_step(&transcript, &beside, "refused")?;
    assert!(!output.status.success());
    assert!(
        !beside.exists(),
        "a refused capture creates nothing beside the transcript"
    );
    Ok(())
}

/// Runs `capture_step` with a deadline: a capture that has not exited by then is killed and
/// reaped and the test fails, naming it — never a hung test.
fn capture_step_within(
    transcript: &Path,
    capture: &Path,
    label: &str,
    within: Duration,
) -> Result<(std::process::ExitStatus, String)> {
    let child = Command::new(env!("CARGO_BIN_EXE_ledger-capture"))
        .args(["step", "--transcript"])
        .arg(transcript)
        .arg("--capture")
        .arg(capture)
        .args(["--label", label])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("running ledger-capture")?;
    let pid = child.id();
    let (sender, receiver) = std::sync::mpsc::channel();
    let waiter = std::thread::spawn(move || {
        // A send fails only when the test has already given up on this answer.
        let _ = sender.send(child.wait_with_output());
    });
    let answered = receiver.recv_timeout(within);
    if answered.is_err() {
        // Still blocked: kill it so the waiter reaps it, then say so.
        Command::new("/bin/kill")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .args(["-KILL", &pid.to_string()])
            .status()
            .context("killing a ledger-capture that did not exit")?;
        waiter
            .join()
            .map_err(|_| anyhow!("the waiter thread panicked"))?;
        bail!("ledger-capture was still running {within:?} after it was started: {label}");
    }
    waiter
        .join()
        .map_err(|_| anyhow!("the waiter thread panicked"))?;
    let output = answered??;
    Ok((
        output.status,
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

/// F-6: a FIFO is not a transcript. Opening one read-only blocks until a writer appears, so the
/// instrument must decide the file's kind on a handle that cannot block — and refuse a FIFO as the
/// transcript at once, writing nothing, while a FIFO among the subagent files is passed over.
#[test]
fn capture_instrument_never_blocks_on_a_fifo() -> Result<()> {
    let deadline = Duration::from_secs(20);
    let mkfifo = |path: &Path| -> Result<()> {
        let status = Command::new("/usr/bin/mkfifo")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .arg(path)
            .status()?;
        if !status.success() {
            bail!("mkfifo {} failed: {status}", path.display());
        }
        Ok(())
    };
    let root = tempfile::tempdir()?;
    let projects = root
        .path()
        .join("claude/projects")
        .join(dir_name(Path::new(P59)));
    fs::create_dir_all(&projects)?;

    // The transcript itself is a FIFO: refused, exit 1, nothing recorded.
    let fifo = projects.join(format!("{C1}.jsonl"));
    mkfifo(&fifo)?;
    let capture = root.path().join("capture-fifo");
    let (status, said) = capture_step_within(&fifo, &capture, "fifo", deadline)?;
    assert_eq!(status.code(), Some(1), "a FIFO transcript fails: {said}");
    assert!(said.contains("not a regular file"), "says why: {said}");
    assert!(
        !capture.join("steps").exists(),
        "a refused transcript records no step"
    );

    // A regular transcript with a FIFO beside its subagent files: the step is recorded and the
    // FIFO is not part of the snapshot.
    let transcript = projects.join(format!("{C7}.jsonl"));
    fs::write(&transcript, first_lines(&native(P59, C1)?, 3))?;
    let subagents = projects.join(C7).join("subagents");
    fs::create_dir_all(&subagents)?;
    mkfifo(&subagents.join("agent-fifo.jsonl"))?;
    let capture = root.path().join("capture-sub");
    let (status, said) = capture_step_within(&transcript, &capture, "sub fifo", deadline)?;
    assert!(status.success(), "a subagent FIFO is passed over: {said}");
    assert!(
        capture.join("steps/0001/transcript.jsonl").is_file(),
        "the step was recorded"
    );
    assert!(
        !capture
            .join("steps/0001/subagents/agent-fifo.jsonl")
            .exists(),
        "a FIFO is never snapshotted"
    );
    Ok(())
}

/// Everything under `root`, without following links: path, bytes, inode, mtime and length — what
/// "an observed file is unchanged" means.
type Observed = Vec<(PathBuf, Vec<u8>, u64, i64, i64, u64)>;

fn observed(root: &Path) -> Result<Observed> {
    use std::os::unix::fs::MetadataExt as _;
    fn walk(path: &Path, out: &mut Observed) -> Result<()> {
        let metadata = fs::symlink_metadata(path)?;
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(&entry?.path(), out)?;
            }
        } else if metadata.is_file() {
            out.push((
                path.to_path_buf(),
                fs::read(path)?,
                metadata.ino(),
                metadata.mtime(),
                metadata.mtime_nsec(),
                metadata.len(),
            ));
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, &mut out)?;
    out.sort();
    Ok(out)
}

/// Every path under `root` (links included, not followed): what "nothing was created" means.
fn listing(root: &Path) -> Result<BTreeSet<PathBuf>> {
    fn walk(path: &Path, out: &mut BTreeSet<PathBuf>) -> Result<()> {
        out.insert(path.to_path_buf());
        if fs::symlink_metadata(path)?.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(&entry?.path(), out)?;
            }
        }
        Ok(())
    }
    let mut out = BTreeSet::new();
    walk(root, &mut out)?;
    Ok(out)
}

#[test]
fn capture_instrument_refuses_every_alias_into_an_observed_transcript() -> Result<()> {
    // Containment: the whole destination is validated before the first write, and
    // every path written is created, never opened over. Each case below is a capture whose
    // destination reaches an observed file by another road; the instrument must exit 2 having
    // changed nothing — not the observed files (bytes, inode, mtime, length) and not the capture.
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir()?;
    let projects = root
        .path()
        .join("claude/projects")
        .join(dir_name(Path::new(P59)));
    fs::create_dir_all(projects.join(C1).join("subagents"))?;
    let transcript = projects.join(format!("{C1}.jsonl"));
    let neighbour = projects.join(format!("{C2}.jsonl"));
    fs::write(&transcript, first_lines(&native(P59, C1)?, 30))?;
    fs::write(&neighbour, first_lines(&native(P4B, C2)?, 5))?;
    fs::write(
        projects.join(C1).join("subagents/agent-a.jsonl"),
        b"{\"type\":\"assistant\"}\n",
    )?;
    let before = observed(&projects)?;
    let claude = root.path().join("claude");
    let case = |name: &str| -> Result<PathBuf> {
        let dir = root.path().join(name);
        fs::create_dir_all(dir.join("steps"))?;
        Ok(dir)
    };

    // (label, capture argument, the capture tree to compare before/after)
    let mut cases: Vec<(&str, PathBuf, PathBuf)> = Vec::new();
    // 1. steps/0001 is a link to the observed folder: the snapshot would be written through it.
    let dir = case("link-step-dir")?;
    symlink(&projects, dir.join("steps/0001"))?;
    cases.push(("steps/0001 → the observed folder", dir.clone(), dir));
    // 2. steps/0001.json is a link to an unrelated observed transcript.
    let dir = case("link-step-file")?;
    symlink(&neighbour, dir.join("steps/0001.json"))?;
    cases.push(("steps/0001.json → an observed transcript", dir.clone(), dir));
    // 3. the staging name is a link to an observed transcript.
    let dir = case("link-staged")?;
    symlink(&neighbour, dir.join("steps/.0001.json.staged"))?;
    cases.push((
        ".0001.json.staged → an observed transcript",
        dir.clone(),
        dir,
    ));
    // 4. another name (a hard link) of an observed transcript inside the capture.
    let dir = case("hard-link")?;
    fs::hard_link(&neighbour, dir.join("steps/other.jsonl"))?;
    cases.push(("a hard link to an observed transcript", dir.clone(), dir));
    // 5. the capture root is a link to the observed folder.
    let dir = root.path().join("link-root");
    symlink(&projects, &dir)?;
    cases.push((
        "the capture root → the observed folder",
        dir,
        projects.clone(),
    ));
    // 6. the capture root contains the observed folder.
    cases.push((
        "the capture root contains the observed folder",
        claude.clone(),
        claude,
    ));
    // 7. the step's own folder already exists (a step is created, never written over).
    let dir = case("existing-step")?;
    fs::create_dir(dir.join("steps/0001"))?;
    cases.push(("steps/0001 already exists", dir.clone(), dir));

    for (label, capture, tree) in cases {
        let tree_before = listing(&tree)?;
        let output = capture_step(&transcript, &capture, label)?;
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(
            output.status.code(),
            Some(2),
            "{label}: a containment refusal exits 2, stderr: {said}"
        );
        assert!(said.contains("refused"), "{label}: says it refused: {said}");
        assert_eq!(
            observed(&projects)?,
            before,
            "{label}: every observed file is byte- and metadata-unchanged"
        );
        assert_eq!(listing(&tree)?, tree_before, "{label}: nothing was created");
    }
    // The control: a plain capture elsewhere still works, and still changes nothing observed.
    let output = capture_step(&transcript, &root.path().join("clean"), "control")?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(observed(&projects)?, before);
    Ok(())
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// A `Dec`'s exact text as its whole part and its fraction digits.
fn parts(d: Dec) -> (u128, String) {
    let text = d.text();
    match text.split_once('.') {
        Some((whole, frac)) => (whole.parse().expect("digits"), frac.to_owned()),
        None => (text.parse().expect("digits"), String::new()),
    }
}

/// USD words, from the exact decimal: cents half-up; `0 < x < 0.01` → `<$0.01`;
/// a recorded zero `$0.00`.
fn usd(d: Dec) -> String {
    if d.is_zero() {
        return "$0.00".to_owned();
    }
    let (whole, frac) = parts(d);
    let digit = |i: usize| frac.as_bytes().get(i).map_or(0, |b| u128::from(b - b'0'));
    if whole == 0 && digit(0) == 0 && digit(1) == 0 {
        return "<$0.01".to_owned();
    }
    let cents = whole * 100 + digit(0) * 10 + digit(1) + u128::from(digit(2) >= 5);
    format!("${}.{:02}", cents / 100, cents % 100)
}

// ================================================================================================
// A7 (L1.5) — the verifier compares the *current* reading, complete and at raw precision
// ================================================================================================

/// One fact the oracle expects in `I`'s current reading: the line under `label`, what it must
/// start with and contain, and the claim a mismatch disproves (P1–P5).
struct Line {
    label: &'static str,
    starts: String,
    contains: Vec<String>,
    claim: &'static str,
}

/// The full words of an absent fact.
fn absent(label: &str, reason: &str) -> String {
    if reason == claude_oracle::UNSUPPORTED {
        format!("{label}: unsupported · unsupported format")
    } else {
        format!("{label}: unknown · {reason}")
    }
}

/// `Ratio::percent`: half-up; a nonzero part never rounds to 0.
fn percent(part: u64, whole: u64) -> String {
    let p = (u128::from(part) * 200 + u128::from(whole)) / (2 * u128::from(whole));
    if p == 0 && part > 0 {
        "<1".to_owned()
    } else {
        p.to_string()
    }
}

/// The raw text beside a formatted amount: the exact digits, whole amounts
/// included (`2` for two dollars) — an estimate is always compared at its own digits, never only
/// at its cents.
fn raw_usd(d: Dec) -> String {
    format!("raw {} USD", d.text())
}

/// The raw text beside a formatted duration: the exact digits, in milliseconds.
fn raw_ms(d: Dec) -> String {
    format!("raw {} ms", d.text())
}

/// Every fact of `expected` as `I`'s current reading must say it: value, quality, scope and raw
/// precision — the model, the reasoning, both timings and the cost to the nano-USD included.
fn expected_lines(expected: &Expected, words: Words) -> Vec<Line> {
    let quality = if expected.tokens_estimated {
        "estimated"
    } else {
        "exact"
    };
    let mut lines = Vec::new();
    let mut push = |label: &'static str, starts: String, contains: Vec<String>, claim| {
        lines.push(Line {
            label,
            starts,
            contains,
            claim,
        });
    };
    let counted = |label: &str, count: Count, text: &dyn Fn(u64) -> String| match count {
        Count::Known(n) => text(n),
        Count::Unknown(reason) => absent(label, reason),
    };
    push(
        "turns",
        counted("turns", expected.turns, &|n| {
            format!("turns: {} · exact", grouped(n))
        }),
        vec![],
        "P3 (turn boundaries and identities)",
    );
    push(
        "tool calls",
        counted("tool calls", expected.tool_calls, &|n| {
            format!("tool calls: {} · exact", grouped(n))
        }),
        vec![],
        "P3 (tool identities)",
    );
    for (label, count, claim) in [
        (
            "input",
            expected.tokens.input,
            "P1/P2 (usage before and after the checkpoint, read once)",
        ),
        (
            "output",
            expected.tokens.output,
            "P1/P2 (usage before and after the checkpoint, read once)",
        ),
        (
            "cache read",
            expected.tokens.cache_read,
            "P1/P2 (usage before and after the checkpoint, read once)",
        ),
        (
            "cache write",
            expected.tokens.cache_write,
            "P1/P2 (usage before and after the checkpoint, read once)",
        ),
        (
            "reasoning",
            expected.reasoning,
            "P1/P2 (reasoning within output)",
        ),
    ] {
        push(
            label,
            counted(label, count, &|n| {
                format!("{label}: {} tokens · {quality}", grouped(n))
            }),
            vec![],
            claim,
        );
    }
    if let [Count::Known(input), Count::Known(read), Count::Known(write)] = [
        expected.tokens.input,
        expected.tokens.cache_read,
        expected.tokens.cache_write,
    ] {
        let whole = input + read + write;
        push(
            "cached",
            if whole == 0 {
                "cached: not applicable".to_owned()
            } else {
                format!(
                    "cached: {}% · {} of {} input tokens",
                    percent(read, whole),
                    grouped(read),
                    grouped(whole)
                )
            },
            vec![],
            "P1/P2 (cache accounting)",
        );
    }
    match &expected.cost {
        Cost::Exact { raw } => push(
            "cost",
            format!("cost: {} · exact", usd(*raw)),
            vec![raw_usd(*raw)],
            "P1 (the checkpoint's covered prefix)",
        ),
        Cost::Estimated { usd: sum } => push(
            "cost",
            format!("cost: {} · estimated", usd(*sum)),
            vec![raw_usd(*sum)],
            "P1 (the checkpoint's covered prefix)",
        ),
        Cost::Unknown(reason) => push(
            "cost",
            absent("cost", reason),
            vec![],
            "P1 (the checkpoint's covered prefix)",
        ),
    }
    if let Some(checkpoint) = &expected.checkpoint {
        let mut contains = vec![format!("line {}", checkpoint.line)];
        if checkpoint.inherited {
            // Rule Fk: a fork's `cost-state` carries its ancestor's spend — drawn as such, with no
            // times (they are not the fork's) and never as the Session's own `last checkpoint`.
            let starts = match checkpoint.cost {
                Some(cost) => {
                    contains.push(raw_usd(cost));
                    format!("inherited checkpoint: {}", usd(cost))
                }
                None => "inherited checkpoint: ".to_owned(),
            };
            contains.push("not this Session's spend".to_owned());
            push(
                "inherited checkpoint",
                starts,
                contains,
                "A3 (a fork's checkpoint is its ancestor's)",
            );
        } else {
            let starts = match checkpoint.cost {
                Some(cost) => {
                    contains.push(raw_usd(cost));
                    format!("last checkpoint: {}", usd(cost))
                }
                None => "last checkpoint: ".to_owned(),
            };
            for (what, time) in [("model", checkpoint.api), ("tool", checkpoint.tool)] {
                if let Some(time) = time {
                    contains.push(format!("{what} time {}", duration(time)));
                    contains.push(raw_ms(time));
                }
            }
            push(
                "last checkpoint",
                starts,
                contains,
                "P1 (the checkpoint's identity and covered prefix)",
            );
        }
    }
    if expected.ownership.is_some() {
        push(
            "ownership",
            "ownership: ".to_owned(),
            vec![],
            "A3 (an undecidable ancestry is named, never guessed)",
        );
    }
    push(
        "context left",
        match expected.context_used {
            Count::Known(used) if used <= 1_000_000 => {
                format!("context left: {}%*", percent(1_000_000 - used, 1_000_000))
            }
            Count::Known(used) => format!(
                "context left: 0%* · over by {} tokens",
                grouped(used - 1_000_000)
            ),
            Count::Unknown(reason) => absent("context left", reason),
        },
        match expected.context_used {
            Count::Known(used) if used <= 1_000_000 => {
                vec![format!("{} of 1,000,000 tokens used", grouped(used))]
            }
            _ => vec![],
        },
        "P2 (the latest request across compaction)",
    );
    push(
        "model",
        expected.model.as_ref().map_or_else(
            || absent("model", claude_oracle::NOT_RECORDED),
            |model| format!("model: {model} · exact"),
        ),
        vec![],
        "P3 (the latest request's model)",
    );
    // The four stats (ADR-0049): the model's busy is the checkpoint exactly where the oracle's
    // gate holds (Rule Cm); the tool time is the stamps' and the model wall the request stamps' —
    // no oracle here, J56's native pins carry their digits; the turn wall is Rule Ta's, from the
    // oracle's own derivation.
    let model = Term::ModelTime.display(words);
    push(
        model,
        format!("{model}: "),
        match expected.model_time {
            Amount::Known(ms) => vec![
                format!("busy {} · exact · checkpoint", duration(ms)),
                raw_ms(ms),
            ],
            Amount::Unknown(_) => vec![],
        },
        "P5 (Rule Cm: the checkpoint is the busy)",
    );
    let tool = Term::ToolTime.display(words);
    push(
        tool,
        format!("{tool}: "),
        if expected.ownership.is_none() {
            vec!["· tool stamps · raw".to_owned()]
        } else {
            vec![]
        },
        "P5 (Rule Cu: the stamps' tool time)",
    );
    let whole_ms = |wall: claude_oracle::TurnWall| {
        (wall.nanos % 1_000_000 == 0)
            .then(|| u64::try_from(wall.nanos / 1_000_000).ok())
            .flatten()
            .map(Dec::whole)
    };
    let turn = Term::TurnTime.display(words);
    push(
        turn,
        match (expected.ownership, expected.turn_wall) {
            (Some(reason), _) => absent(turn, reason),
            _ => format!("{turn}: "),
        },
        match expected
            .turn_wall
            .and_then(|wall| whole_ms(wall).map(|ms| (wall, ms)))
        {
            Some((wall, ms)) if expected.ownership.is_none() => vec![
                format!(
                    "{} · {} · turn records",
                    duration(ms),
                    match wall.quality {
                        claude_oracle::WallQuality::Exact => "exact",
                        claude_oracle::WallQuality::Estimated => "estimated",
                        claude_oracle::WallQuality::Partial => "partial",
                    }
                ),
                raw_ms(ms),
            ],
            _ => vec![],
        },
        "P5 (Rule Ta: the turn wall)",
    );
    lines
}

/// Every expected line against the observer's current reading; the first disagreement, as the
/// claim it disproves.
fn compare(block: &[String], expected: &[Line]) -> std::result::Result<(), String> {
    for line in expected {
        let prefix = format!("{}: ", line.label);
        let Some(at) = block.iter().position(|l| l.trim().starts_with(&prefix)) else {
            return Err(format!(
                "{}: the oracle expects `{}`; the observer's current reading has no `{}` line",
                line.claim, line.starts, line.label
            ));
        };
        // The overlay word-wraps at the pane's width (render.rs `wrap_words`): a fact whose words
        // outrun one screen row continues on the rows after it, which carry no `label: ` of their
        // own. Rejoin them with the single space the wrap consumed.
        let mut observed = block[at].trim().to_owned();
        for row in &block[at + 1..] {
            let row = row.trim();
            if row.is_empty() || is_label_row(row) {
                break;
            }
            observed.push(' ');
            observed.push_str(row);
        }
        if !observed.starts_with(&line.starts)
            || line.contains.iter().any(|piece| !observed.contains(piece))
        {
            return Err(format!(
                "{}: the oracle expects `{}` containing {:?}; the observer says `{observed}`",
                line.claim, line.starts, line.contains
            ));
        }
    }
    Ok(())
}

/// Whether a trimmed screen row opens a fact (`label: ...`, a lowercase label of letters and
/// spaces) rather than continues the wrapped words of the row before it.
fn is_label_row(row: &str) -> bool {
    row.split_once(": ").is_some_and(|(label, _)| {
        !label.is_empty()
            && label.len() <= 24
            && label.chars().all(|c| c.is_ascii_lowercase() || c == ' ')
    })
}

/// Duration words, from the exact decimal of milliseconds: recorded zero `0 ms`;
/// `0 < x < 1` → `<1 ms`; `1 <= x < 999.5` → whole ms half-up; otherwise tenths of a second
/// half-up. A positive amount is never `0`.
fn duration(d: Dec) -> String {
    if d.is_zero() {
        return "0 ms".to_owned();
    }
    let (whole, frac) = parts(d);
    let first = frac.as_bytes().first().map_or(0, |b| u128::from(b - b'0'));
    if whole == 0 {
        return "<1 ms".to_owned();
    }
    if whole < 999 || (whole == 999 && first < 5) {
        return format!("{} ms", whole + u128::from(first >= 5));
    }
    let tenths = whole / 100 + u128::from(whole % 100 >= 50);
    format!("{}.{} s", tenths / 10, tenths % 10)
}

/// The reading `I` presents as **current**: its generation and coverage, and the fact lines of
/// that block. A pending, stale or failed block (`… · pending`, `… · stale <age> · …`,
/// `… · unknown · …`) is not current, and nothing after a `last read` line is part of it.
#[derive(Debug, PartialEq, Eq)]
struct Current {
    generation: u64,
    bytes: u64,
    lines: u64,
    files: u64,
    block: Vec<String>,
}

fn counted_before(text: &str, units: &[&str]) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    units
        .contains(&unit)
        .then(|| number.replace(',', "").parse().ok())?
}

fn current_reading(screen: &str) -> Option<Current> {
    let rows: Vec<&str> = screen.lines().map(str::trim).collect();
    let at = rows
        .iter()
        .position(|l| l.starts_with("ledger: Claude Code transcript · generation "))?;
    let generation = rows[at]
        .strip_prefix("ledger: Claude Code transcript · generation ")?
        .trim()
        .parse()
        .ok()?;
    let coverage = rows.get(at + 1)?.strip_prefix("coverage: ")?;
    let mut parts = coverage.split(" · ").next()?.split(", ");
    let bytes = counted_before(parts.next()?, &["bytes", "byte"])?;
    let lines = counted_before(parts.next()?, &["lines", "line"])?;
    let files = counted_before(parts.next()?, &["files", "file"])?;
    let block = rows[at + 2..]
        .iter()
        .take_while(|l| !l.starts_with("last read"))
        .map(|l| (*l).to_owned())
        .collect();
    Some(Current {
        generation,
        bytes,
        lines,
        files,
        block,
    })
}

/// How a step changed the Session's sources, as the capture recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    First,
    Appended,
    RewrittenInPlace,
    /// Rewritten in place with the last 4 KiB before the old consumed end unchanged: Rule Jb's
    /// accepted residual (ADR-0050), which the observer by design does not see. Only the replay
    /// produces it, from the bytes it held and the bytes it lays.
    RewrittenOutsideTail,
    Replaced,
}

/// The reading the previous step of the same Session verified: its generation and its block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Previous {
    generation: u64,
    block: Vec<String>,
}

/// What the replay did to one subagent file between two steps (D15): the capture records the
/// main transcript's identity, but a subagent's change is known only by its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubChange {
    Added,
    Unchanged,
    Appended,
    /// The same name, bytes that are not an extension of the old ones: rewritten in place.
    Rewritten,
    /// As [`SubChange::Rewritten`] with the old bytes' last 4 KiB unchanged (Rule Jb's residual).
    RewrittenOutsideTail,
    Removed,
}

/// Whether Rule Jb's bounded continuity check sees the rewrite of `old` as `new`: the file shrank
/// below the consumed end (the old bytes' last complete line), or the last ≤ 4 KiB before that
/// end changed. A rewrite elsewhere is the accepted residual of a proved append-only harness.
fn tail_rewrite_seen(old: &[u8], new: &[u8]) -> bool {
    let consumed = old.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
    if new.len() < consumed {
        return true;
    }
    let from = consumed.saturating_sub(4096);
    new[from..consumed] != old[from..consumed]
}

fn subagent_changes(
    before: &BTreeMap<String, Vec<u8>>,
    now: &BTreeMap<String, Vec<u8>>,
) -> Vec<(String, SubChange)> {
    let mut changes: Vec<(String, SubChange)> = now
        .iter()
        .map(|(name, bytes)| {
            let change = match before.get(name) {
                None => SubChange::Added,
                Some(old) if old == bytes => SubChange::Unchanged,
                Some(old) if bytes.starts_with(old) => SubChange::Appended,
                Some(old) if tail_rewrite_seen(old, bytes) => SubChange::Rewritten,
                Some(_) => SubChange::RewrittenOutsideTail,
            };
            (name.clone(), change)
        })
        .collect();
    changes.extend(
        before
            .keys()
            .filter(|name| !now.contains_key(*name))
            .map(|name| (name.clone(), SubChange::Removed)),
    );
    changes
}

/// Whether the observer's generation must have advanced for the step's sources to be the ones it
/// read: a rewrite or a replacement of the main transcript, or a rewritten or removed `.jsonl`
/// subagent (the totals shrank or a file rebuilt). An append, or a file that appeared, keeps it.
fn needs_new_generation(main: Change, subagents: &[(String, SubChange)]) -> bool {
    matches!(main, Change::RewrittenInPlace | Change::Replaced)
        || subagents.iter().any(|(name, change)| {
            Path::new(name).extension().is_some_and(|e| e == "jsonl")
                && matches!(change, SubChange::Rewritten | SubChange::Removed)
        })
}

/// Whether `current` is the reading of this step's sources — every source, not only the main
/// transcript (D15). Three conditions, all observable:
///
/// 1. its coverage is the step's (the main transcript's bytes and lines, and the file count);
/// 2. a step that rewrote, replaced or removed a source is read as a **newer generation** than the
///    previous step's — an equal-size rewrite has the same bytes: only the generation tells the new
///    reading from the old;
/// 3. it has **left the old reading**: unless the previous step's verified block already says what
///    this step expects (then nothing visible could change), a block identical to the previous
///    one is the old reading — a subagent that appended while the main transcript did not leaves
///    every coverage figure as it was, and only the facts show the observer has not caught up.
fn settled(
    current: &Current,
    lines: &[Line],
    expected: &Expected,
    files: u64,
    previous: Option<&Previous>,
    newer_generation: bool,
) -> bool {
    let covers = current.bytes == expected.bytes
        && current.lines == expected.lines
        && current.files == files;
    let generation = previous.is_none_or(|p| {
        if newer_generation {
            current.generation > p.generation
        } else {
            current.generation >= p.generation
        }
    });
    let left_the_old_reading =
        previous.is_none_or(|p| compare(&p.block, lines).is_ok() || current.block != p.block);
    covers && generation && left_the_old_reading
}

/// The files of the replay's `subagents/` folder the step no longer has.
fn subagent_removals(existing: &BTreeSet<String>, wanted: &BTreeSet<String>) -> Vec<String> {
    existing.difference(wanted).cloned().collect()
}

/// The verifier: replays every step of the capture at `capture` into a private Claude home, to
/// the real agentlemancer in a private headless `WezTerm`, and compares each step's **current**
/// reading in `I` with the independent oracle over the same bytes. Answers its report, the P1–P5
/// evidence first.
fn verify_capture(capture: Option<PathBuf>) -> Result<String> {
    let capture = capture.ok_or_else(|| {
        anyhow!(
            "${CAPTURE_VAR} is not set: L1.5 verifies a capture the operator made with \
             `cargo run -p agentlemancer-e2e --bin ledger-capture -- step --transcript <path> \
             --capture <dir> --label <text>` after each step of driving Claude Code 2.1.303+ by \
             hand (docs/acceptance/session-ledger.feature, L1.5); nothing was verified"
        )
    })?;
    let steps_dir = capture.join("steps");
    let mut steps = Vec::new();
    for n in 1.. {
        let path = steps_dir.join(format!("{n:04}.json"));
        if !path.exists() {
            break;
        }
        steps.push(step_record(&capture, n)?);
    }
    if steps.is_empty() {
        bail!(
            "{} holds no recorded step: nothing was verified",
            capture.display()
        );
    }
    let mut report = String::new();
    let mut snapshots = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let n = index + 1;
        let dir = steps_dir.join(format!("{n:04}"));
        let bytes = fs::read(dir.join("transcript.jsonl"))
            .with_context(|| format!("step {n}'s snapshot"))?;
        if Some(fnv1a64(&bytes).as_str()) != step["whole_hash"].as_str() {
            bail!("step {n}'s snapshot does not hash to what was recorded: the capture is damaged");
        }
        let mut subagents = Vec::new();
        if let Ok(entries) = fs::read_dir(dir.join("subagents")) {
            for entry in entries {
                let path = entry?.path();
                subagents.push((
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    fs::read(&path)?,
                ));
            }
        }
        subagents.sort();
        let change = match (
            step["same_inode_as_previous"].as_bool(),
            step["prefix_of_previous"]["intact"].as_bool(),
        ) {
            (None, _) => Change::First,
            (Some(true), Some(true)) => Change::Appended,
            (Some(true), _) => Change::RewrittenInPlace,
            (Some(false), _) => Change::Replaced,
        };
        let _ = writeln!(
            report,
            "step {n} [{}] {}: {change:?}, {} bytes, {} checkpoint(s), Claude Code {}",
            step["label"].as_str().unwrap_or("?"),
            step["session"].as_str().unwrap_or("?"),
            bytes.len(),
            step["cost_states"].as_array().map_or(0, Vec::len),
            step["claude_version"].as_str().unwrap_or("unrecorded"),
        );
        snapshots.push((step.clone(), bytes, subagents, change));
    }

    let Some(harness) = Harness::start()? else {
        bail!("L1.5's verifier needs a real WezTerm and /bin/zsh; nothing was verified");
    };
    let work = harness.work_dir();
    let sessions: BTreeSet<String> = snapshots
        .iter()
        .filter_map(|(step, ..)| step["session"].as_str().map(str::to_owned))
        .collect();
    let session_refs: Vec<&str> = sessions.iter().map(String::as_str).collect();
    track(&harness, &session_refs, &[])?;
    let mut sidebar = None;
    let mut previous_readings: BTreeMap<String, Previous> = BTreeMap::new();
    let mut previous_subs: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();
    for (index, (step, bytes, subagents, change)) in snapshots.iter().enumerate() {
        let n = index + 1;
        let session = step["session"]
            .as_str()
            .context("a step names its Session")?;
        let cwd = recorded_cwd(bytes);
        let place = |bytes: &[u8]| match &cwd {
            Some(cwd) => String::from_utf8_lossy(bytes)
                .replace(cwd.as_str(), &work.to_string_lossy())
                .into_bytes(),
            None => bytes.to_vec(),
        };
        let placed = place(bytes);
        let path = transcript_path(&harness, session);
        fs::create_dir_all(path.parent().context("folder")?)?;
        // The replay applies what the step did, source by source: the main transcript's append,
        // in-place rewrite or replacement, and each subagent's append, in-place rewrite,
        // appearance or removal — never a rewrite of a file the step only extended.
        let applied = match change {
            Change::Appended if path.exists() => {
                let held = fs::read(&path)?;
                if placed.starts_with(&held) {
                    append(&path, &placed[held.len()..])?;
                    Change::Appended
                } else {
                    replace(&path, &placed)?;
                    Change::Replaced
                }
            }
            Change::RewrittenInPlace if path.exists() => {
                let held = fs::read(&path)?;
                let file = fs::OpenOptions::new()
                    .write(true)
                    .truncate(true)
                    .open(&path)?;
                (&file).write_all(&placed)?;
                if tail_rewrite_seen(&held, &placed) {
                    Change::RewrittenInPlace
                } else {
                    Change::RewrittenOutsideTail
                }
            }
            _ => {
                let existed = path.exists();
                replace(&path, &placed)?;
                if existed {
                    Change::Replaced
                } else {
                    Change::First
                }
            }
        };
        let sub_dir = path.with_extension("").join("subagents");
        let now_subs: BTreeMap<String, Vec<u8>> = subagents
            .iter()
            .map(|(name, sub)| (name.clone(), place(sub)))
            .collect();
        let before_subs = previous_subs.get(session).cloned().unwrap_or_default();
        if sub_dir.is_dir() {
            let existing: BTreeSet<String> = fs::read_dir(&sub_dir)?
                .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect::<std::io::Result<_>>()?;
            let wanted: BTreeSet<String> = now_subs.keys().cloned().collect();
            for name in subagent_removals(&existing, &wanted) {
                fs::remove_file(sub_dir.join(name))?;
            }
        }
        if !now_subs.is_empty() {
            fs::create_dir_all(&sub_dir)?;
        }
        let sub_changes = subagent_changes(&before_subs, &now_subs);
        for (name, sub_change) in &sub_changes {
            let target = sub_dir.join(name);
            match sub_change {
                SubChange::Unchanged | SubChange::Removed => {}
                SubChange::Added => fs::write(&target, &now_subs[name])?,
                SubChange::Appended => {
                    append(&target, &now_subs[name][before_subs[name].len()..])?;
                }
                SubChange::Rewritten | SubChange::RewrittenOutsideTail => {
                    let file = fs::OpenOptions::new()
                        .write(true)
                        .truncate(true)
                        .open(&target)?;
                    (&file).write_all(&now_subs[name])?;
                }
            }
        }
        let oracle_subs: Vec<&Vec<u8>> = now_subs
            .iter()
            .filter(|(name, _)| Path::new(name).extension().is_some_and(|e| e == "jsonl"))
            .map(|(_, sub)| sub)
            .collect();
        let subs: Vec<Subagent<'_>> = oracle_subs
            .iter()
            .map(|jsonl| Subagent {
                jsonl: jsonl.as_slice(),
            })
            .collect();
        // Rule Fk: what the Session names is read from the replay's own folder (the captured
        // ancestor where the capture holds one, else the survivor laid for it) — the corrected
        // oracle, never the `sessionId` rule, which the desk's L1.5 live check showed to count a
        // fork's copies as its own.
        lay_survivors(&harness, session, &placed)?;
        let named: Vec<(String, Option<Vec<u8>>)> = claude_oracle::named_ids(&placed, session)
            .map_err(|at| anyhow!("step {n}: the oracle could not parse line {}", at.0))?
            .into_iter()
            .map(|id| {
                let bytes = fs::read(transcript_path(&harness, &id)).ok();
                (id, bytes)
            })
            .collect();
        let candidates: Vec<claude_oracle::Named<'_>> = named
            .iter()
            .map(|(id, bytes)| claude_oracle::Named {
                id,
                jsonl: bytes.as_deref(),
            })
            .collect();
        let expected = claude_oracle::expect_with_candidates(&placed, session, &subs, &candidates)
            .map_err(|at| anyhow!("step {n}: the oracle could not parse line {}", at.0))?;
        let lines = expected_lines(&expected, harness.words());
        // Coverage counts the main transcript, each subagent's and each ancestor read.
        let files = 1
            + oracle_subs.len() as u64
            + named.iter().filter(|(_, bytes)| bytes.is_some()).count() as u64;
        let newer_generation = needs_new_generation(applied, &sub_changes);
        let previous = previous_readings.get(session);
        let pane = if let Some(pane) = sidebar {
            pane
        } else {
            let pane = harness.start_agentlemancer(Placement::NewTab)?;
            sidebar = Some(pane);
            pane
        };
        open_info(&harness, pane, session)?;
        // Wait for the observer's *current* reading of this step's sources — never a stale or
        // `last read` block — then compare it once, completely.
        let current = harness
            .wait_for_within(
                &format!("step {n}: the observer's current reading of the step's sources"),
                Duration::from_secs(60),
                |h| {
                    let screen = h.read_info(pane)?;
                    Ok(current_reading(&screen)
                        .filter(|_| screen.contains(&format!("session {session}")))
                        .filter(|c| {
                            settled(c, &lines, &expected, files, previous, newer_generation)
                        }))
                },
            )
            .with_context(|| {
                format!(
                    "step {n}: the observer never presented a current reading of the step\n{report}"
                )
            })?;
        compare(&current.block, &lines)
            .map_err(|disproved| anyhow!("step {n} disproves {disproved}\n{report}"))?;
        previous_readings.insert(
            session.to_owned(),
            Previous {
                generation: current.generation,
                block: current.block.clone(),
            },
        );
        previous_subs.insert(session.to_owned(), now_subs);
        harness.send(pane, "\u{1b}")?;
        harness.wait_for_text(pane, "the overlay to close", |text| {
            !info_overlay_open(text)
        })?;
        let _ = writeln!(
            report,
            "step {n}: the observer's generation {} agrees with the oracle on every fact",
            current.generation
        );
    }
    Ok(report)
}

fn recorded_cwd(bytes: &[u8]) -> Option<String> {
    bytes.split(|b| *b == b'\n').find_map(|line| {
        serde_json::from_slice::<Value>(line)
            .ok()
            .and_then(|r| r.get("cwd").and_then(Value::as_str).map(str::to_owned))
            .filter(|cwd| !cwd.is_empty())
    })
}

#[test]
fn live_protocol_fails_explicitly_without_a_capture() {
    let Err(error) = verify_capture(None) else {
        panic!("a verifier with no capture must fail");
    };
    let words = format!("{error:#}");
    assert!(words.contains(CAPTURE_VAR), "{words}");
    assert!(words.contains("nothing was verified"), "{words}");
    let empty = tempfile::tempdir().expect("a temp dir");
    let Err(error) = verify_capture(Some(empty.path().to_path_buf())) else {
        panic!("a capture with no step must fail");
    };
    assert!(format!("{error:#}").contains("no recorded step"));
}

/// The oracle's expectation over C7 with its forked subagent (native, 2.1.303, an exit checkpoint
/// on its last line): the reading every negative control below perturbs.
fn c7_expected() -> Result<Expected> {
    let sub = native_subagent(&format!("{C7A}.jsonl"))?;
    claude_oracle::expect(&native(P91, C7)?, C7, &[Subagent { jsonl: &sub }])
        .map_err(|at| anyhow!("the oracle could not parse C7 line {}", at.0))
}

/// A synthetic `I` block that says exactly what `lines` expect (the verifier's positive control).
fn block_of(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|l| format!("{} · {}", l.starts, l.contains.join(" · ")))
        .collect()
}

#[test]
fn the_verifier_compares_every_fact_at_raw_precision() -> Result<()> {
    let expected = c7_expected()?;
    let lines = expected_lines(&expected, Words::Plain);
    let block = block_of(&lines);
    compare(&block, &lines).map_err(|why| anyhow!("the control must pass: {why}"))?;
    // Each perturbation is one thing the old rounded-substring verifier could not see.
    let perturb = |from: &str, to: &str| -> Vec<String> {
        let changed: Vec<String> = block.iter().map(|l| l.replace(from, to)).collect();
        assert_ne!(changed, block, "the control block holds `{from}`");
        changed
    };
    // A sub-cent cost error: `$0.38` both, the raw decimal differs.
    let Cost::Exact { raw } = expected.cost else {
        bail!("C7's cost is its checkpoint's");
    };
    let wrong_raw = perturb(
        &raw_usd(raw),
        &raw_usd(
            raw.plus(Dec::from_nanos(100).expect("nano-USD"))
                .expect("a sum"),
        ),
    );
    let Err(why) = compare(&wrong_raw, &lines) else {
        bail!("a sub-cent cost error must be seen");
    };
    assert!(why.contains("P1"), "{why}");
    // The wrong model, the wrong reasoning, the wrong tool time and the wrong turn time.
    for (from, to, claim) in [
        (
            "model: claude-sonnet-5 · exact",
            "model: claude-opus-5-5 · exact",
            "P3",
        ),
        ("reasoning: ", "reasoning: 9", "P1/P2"),
        ("· tool stamps", "· tool results", "P5"),
        ("· turn records", "· turn record", "P5"),
    ] {
        if !block.iter().any(|l| l.contains(from)) {
            continue;
        }
        let Err(why) = compare(&perturb(from, to), &lines) else {
            bail!("`{from}` → `{to}` must be seen");
        };
        assert!(why.contains(claim), "{from}: {why}");
    }
    // An unknown the oracle does not have is not a match, and a missing line is not a pass.
    // A busy the checkpoint states is claimed to the digit: a wrong busy is seen. (The model wall
    // and the tool time are the stamps': no oracle here claims their digits.)
    if block.iter().any(|l| l.contains("· exact · checkpoint")) {
        assert!(compare(&perturb("busy ", "busy 9"), &lines).is_err());
    }
    assert!(compare(&[], &lines).is_err());
    // An estimate is compared at its own digits even when it is a whole number of dollars
    // (D15): `$2.00` both, the raw digits differ — the old verifier asserted nothing there.
    let mut whole = expected.clone();
    whole.cost = Cost::Estimated {
        usd: Dec::from_nanos(2_000_000_000).expect("two dollars"),
    };
    let whole_lines = expected_lines(&whole, Words::Plain);
    let whole_block = block_of(&whole_lines);
    compare(&whole_block, &whole_lines).map_err(|why| anyhow!("the control must pass: {why}"))?;
    assert!(
        whole_block.iter().any(|l| l.contains("raw 2 USD")),
        "a whole-dollar estimate still carries its raw digits"
    );
    for wrong in ["raw 2.000000001 USD", "raw 2.000000000001 USD", ""] {
        let changed: Vec<String> = whole_block
            .iter()
            .map(|l| l.replace("raw 2 USD", wrong))
            .collect();
        let Err(why) = compare(&changed, &whole_lines) else {
            bail!("`{wrong}` against a whole-dollar estimate must be seen");
        };
        assert!(why.contains("P1"), "{why}");
    }
    Ok(())
}

#[test]
fn the_verifier_waits_for_the_current_reading_never_a_stale_or_last_read_one() -> Result<()> {
    let expected = c7_expected()?;
    let lines = expected_lines(&expected, Words::Plain);
    let facts = block_of(&lines).join("\n");
    let coverage = format!(
        "coverage: {} bytes, {} lines, 2 files · read 1s ago",
        grouped(expected.bytes),
        grouped(expected.lines)
    );
    let current = |generation: u64| {
        format!("ledger: Claude Code transcript · generation {generation}\n{coverage}\n{facts}")
    };
    let read = current_reading(&current(4)).context("a current block parses")?;
    assert_eq!((read.generation, read.files), (4, 2));
    assert_eq!(read.bytes, expected.bytes);
    // A stale or pending header, with the very facts the oracle expects under `last read`: not
    // a current reading, so the verifier keeps waiting instead of matching the old one.
    let stale = format!(
        "ledger: Claude Code transcript · stale 3s · generation 4\n{coverage}\nlast read: 3s ago · generation 4\n{}",
        block_of(&lines)
            .iter()
            .map(|l| format!("last read {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(current_reading(&stale), None);
    assert_eq!(
        current_reading("ledger: Claude Code transcript · pending\nturns: pending"),
        None
    );
    // Nothing after a `last read` line belongs to the current block.
    let with_last = format!(
        "{}\nlast read: 9s ago · generation 3\nlast read turns: STALE-MARKER · exact",
        current(4)
    );
    let read = current_reading(&with_last).context("parses")?;
    assert!(read.block.iter().all(|l| !l.contains("STALE-MARKER")));
    // The previous step of this Session verified exactly the expected block (an equal-size
    // rewrite changes no visible fact): only a newer generation can tell the new reading from the
    // old, and only when the replay rewrote, replaced or removed a source.
    let previous = Previous {
        generation: 4,
        block: read.block.clone(),
    };
    assert!(
        settled(&read, &lines, &expected, 2, Some(&previous), false),
        "{:?}",
        compare(&read.block, &lines)
    );
    assert!(!settled(&read, &lines, &expected, 2, Some(&previous), true));
    let newer = current_reading(&current(5)).context("parses")?;
    assert!(settled(&newer, &lines, &expected, 2, Some(&previous), true));
    // Coverage that is not the step's — a removed subagent still counted — is not settled.
    assert!(!settled(
        &newer,
        &lines,
        &expected,
        1,
        Some(&previous),
        true
    ));
    // A subagent-only append (D15): the main transcript did not change, so coverage, file count
    // and generation are all as they were; the facts the oracle now expects are not. The old
    // reading, held, must not settle the step — the observer has not caught up — and the reading
    // that has left it must.
    let mut grown = expected.clone();
    grown.tool_calls = Count::Known(99);
    let grown_lines = expected_lines(&grown, Words::Plain);
    assert!(
        compare(&read.block, &grown_lines).is_err(),
        "the control differs"
    );
    assert!(
        !settled(&read, &grown_lines, &grown, 2, Some(&previous), false),
        "the old reading, with the old coverage and generation, is not the new step's reading"
    );
    let caught_up = current_reading(&format!(
        "ledger: Claude Code transcript · generation 4\n{coverage}\n{}",
        block_of(&grown_lines).join("\n")
    ))
    .context("parses")?;
    assert!(settled(
        &caught_up,
        &grown_lines,
        &grown,
        2,
        Some(&previous),
        false
    ));
    // The same, as the replay classifies it: bytes alone tell an append from a rewrite.
    let named = |pairs: &[(&str, &[u8])]| -> BTreeMap<String, Vec<u8>> {
        pairs
            .iter()
            .map(|(name, bytes)| ((*name).to_owned(), bytes.to_vec()))
            .collect()
    };
    let before = named(&[
        ("a.jsonl", b"x\n"),
        ("b.jsonl", b"y\n"),
        ("c.jsonl", b"z\n"),
        ("e.jsonl", b"k\n"),
        ("m.meta.json", b"{}"),
    ]);
    let now = named(&[
        ("a.jsonl", b"x\nw\n"),
        ("b.jsonl", b"Y\n"),
        ("d.jsonl", b"n\n"),
        ("e.jsonl", b"k\n"),
        ("m.meta.json", b"{\"a\":1}"),
    ]);
    let changes: BTreeMap<String, SubChange> =
        subagent_changes(&before, &now).into_iter().collect();
    assert_eq!(changes["a.jsonl"], SubChange::Appended);
    assert_eq!(changes["b.jsonl"], SubChange::Rewritten);
    assert_eq!(changes["c.jsonl"], SubChange::Removed);
    assert_eq!(changes["d.jsonl"], SubChange::Added);
    assert_eq!(changes["e.jsonl"], SubChange::Unchanged);
    let only = |name: &str, change: SubChange| vec![(name.to_owned(), change)];
    for (what, main, subs, needs) in [
        (
            "an append",
            Change::Appended,
            only("a.jsonl", SubChange::Appended),
            false,
        ),
        (
            "a new file",
            Change::Appended,
            only("a.jsonl", SubChange::Added),
            false,
        ),
        (
            "nothing",
            Change::Appended,
            only("a.jsonl", SubChange::Unchanged),
            false,
        ),
        (
            "an in-place rewrite",
            Change::Appended,
            only("a.jsonl", SubChange::Rewritten),
            true,
        ),
        (
            "a removal",
            Change::Appended,
            only("a.jsonl", SubChange::Removed),
            true,
        ),
        (
            "a rewritten meta file",
            Change::Appended,
            only("a.meta.json", SubChange::Rewritten),
            false,
        ),
        ("a main rewrite", Change::RewrittenInPlace, Vec::new(), true),
        (
            "a main rewrite outside the tail (Rule Jb's residual)",
            Change::RewrittenOutsideTail,
            Vec::new(),
            false,
        ),
        (
            "a subagent rewrite outside the tail (Rule Jb's residual)",
            Change::Appended,
            only("a.jsonl", SubChange::RewrittenOutsideTail),
            false,
        ),
        ("a main replacement", Change::Replaced, Vec::new(), true),
    ] {
        assert_eq!(needs_new_generation(main, &subs), needs, "{what}");
    }
    // Rule Jb's bounded check: a shrink or a change in the last 4 KiB is seen, a change before
    // it is the accepted residual.
    let old = vec![b'a'; 8190];
    let old: Vec<u8> = old.into_iter().chain(*b"\nb\n").collect();
    let mut far = old.clone();
    far[10] = b'z';
    let mut near = old.clone();
    let at = near.len() - 3;
    near[at] = b'z';
    assert!(!tail_rewrite_seen(&old, &far), "far outside the tail");
    assert!(tail_rewrite_seen(&old, &near), "inside the tail");
    assert!(tail_rewrite_seen(&old, &old[..100]), "a shrink");
    // The replay removes a subagent the step no longer has.
    let existing: BTreeSet<String> = ["a.jsonl", "b.jsonl"].map(str::to_owned).into();
    let wanted: BTreeSet<String> = ["a.jsonl"].map(str::to_owned).into();
    assert_eq!(subagent_removals(&existing, &wanted), vec!["b.jsonl"]);
    Ok(())
}

#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature): needs a private capture of a hand-driven Claude \
            Code 2.1.303+ lifecycle in $AGENTLEMANCER_E2E_LEDGER_CAPTURE and a real wezterm"]
fn live_protocol() -> Result<()> {
    let report = verify_capture(std::env::var_os(CAPTURE_VAR).map(PathBuf::from))?;
    println!("{report}");
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn protocol_over_a_capture_of_the_native_fixture() -> Result<()> {
    // No prerequisite pre-check that returns Ok: `verify_capture` itself fails, naming what is
    // missing, when there is no WezTerm.
    let root = tempfile::tempdir()?;
    let (_, capture) = native_capture(root.path())?;
    let report = verify_capture(Some(capture))?;
    println!("{report}");
    Ok(())
}

/// The live L1.5 capture's Session (steps 1–9) and its `--fork-session` fork: byte copies of the
/// desk's originals, which are kept in the maintainers' private process records; 40 of the fork's
/// 47 uuid-bearing records are the parent's.
const LIVE_PARENT: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
const LIVE_FORK: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";
const PLIVE: &str = "/work/project-c570b666";

fn live_fixture(stem: &str) -> Result<Vec<u8>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger-live/projects")
        .join(dir_name(Path::new(PLIVE)))
        .join(format!("{stem}.jsonl"));
    fs::read(&path).with_context(|| format!("reading {}", path.display()))
}

/// Review finding D3: the real verifier over a parent-plus-fork capture. The parent's lifecycle
/// is captured first, then the fork's two steps in the same capture; the verifier supplies the
/// captured ancestor's bytes to the corrected oracle and the observer's `I` must read the fork's
/// own work (turns 1, tool calls 0), the inherited checkpoint as such and the parent unchanged.
/// The old `sessionId` rule (`claude_oracle::expect`) would expect turns 3 and a `last checkpoint`
/// for the fork, which the real observer does not draw.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn protocol_over_a_capture_of_a_fork_and_its_parent() -> Result<()> {
    let root = tempfile::tempdir()?;
    let projects = root
        .path()
        .join("claude/projects")
        .join(dir_name(Path::new(PLIVE)));
    fs::create_dir_all(&projects)?;
    let capture = root.path().join("capture");
    let record = |transcript: &Path, label: &str| -> Result<()> {
        let output = capture_step(transcript, &capture, label)?;
        if !output.status.success() {
            bail!(
                "ledger-capture failed at {label}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(())
    };
    let parent = projects.join(format!("{LIVE_PARENT}.jsonl"));
    let (parent_bytes, fork_bytes) = (live_fixture(LIVE_PARENT)?, live_fixture(LIVE_FORK)?);
    let parent_head = first_lines(&parent_bytes, 140);
    fs::write(&parent, &parent_head)?;
    record(&parent, "parent, before its exit")?;
    append(&parent, &parent_bytes[parent_head.len()..])?;
    record(&parent, "parent, whole")?;
    let fork = projects.join(format!("{LIVE_FORK}.jsonl"));
    let fork_head = first_lines(&fork_bytes, 73);
    fs::write(&fork, &fork_head)?;
    record(&fork, "fork, one turn")?;
    append(&fork, &fork_bytes[fork_head.len()..])?;
    record(&fork, "fork, exit")?;
    // The corrected oracle reads the fork's own work only; the old `sessionId` rule disagrees, so
    // the replay's expectation cannot be the one the desk's L1.5 check showed to be wrong.
    let corrected = claude_oracle::expect_with_candidates(
        &fork_bytes,
        LIVE_FORK,
        &[],
        &[claude_oracle::Named {
            id: LIVE_PARENT,
            jsonl: Some(&parent_bytes),
        }],
    )
    .map_err(|at| anyhow!("line {} of the fork is not a record", at.0))?;
    let flat = claude_oracle::expect(&fork_bytes, LIVE_FORK, &[])
        .map_err(|at| anyhow!("line {} of the fork is not a record", at.0))?;
    if corrected.turns != Count::Known(1) || flat.turns == corrected.turns {
        bail!("the corrected oracle reads the fork's turns as 1 and the old rule disagrees");
    }
    let report = verify_capture(Some(capture))?;
    println!("{report}");
    Ok(())
}

// ================================================================================================
// A5 (L1.4) — the held backfill, the topology of sources, a Catalog-only Session
// ================================================================================================

/// `/proc/<pid>/io`'s `rchar`: every byte the process has read, logically.
fn rchar(pid: u32) -> Result<u64> {
    let path = format!("/proc/{pid}/io");
    fs::read_to_string(&path)
        .with_context(|| format!("{path} is unreadable: the backfill cannot be observed"))?
        .lines()
        .find_map(|line| line.strip_prefix("rchar:"))
        .and_then(|rest| rest.trim().parse().ok())
        .ok_or_else(|| anyhow!("{path} has no rchar counter"))
}

/// agentlemancer in a new tab, and its process id (the pane's shell records its own, then execs).
fn start_cockpit_with_pid(harness: &Harness) -> Result<(u64, u32)> {
    let pid_file = harness.work_dir().join("agentlemancer.pid");
    let bin = harness.agentlemancer_bin().to_string_lossy().into_owned();
    let script = format!("echo $$ > '{}'; exec '{bin}'", pid_file.display());
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/sh", "-c", &script],
    )?;
    harness.wait_for_text(pane, "agentlemancer's first frame", |text| {
        text.contains("q quit")
    })?;
    let pid = fs::read_to_string(&pid_file)
        .context("the cockpit's pid file")?
        .trim()
        .parse()
        .context("the cockpit's pid")?;
    Ok((pane, pid))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn a_held_cold_backfill_keeps_keys_answered_and_a_replacement_ends_it() -> Result<()> {
    let harness = harness!();
    let work = harness.work_dir();
    let c1 = relocated(&native(P59, C1)?, P59, &work)?;
    let path = write_transcript(&harness, C1, &first_lines(&c1, 509))?;
    track(&harness, &[C1], &[])?;
    let (sidebar, pid) = start_cockpit_with_pid(&harness)?;
    open_info(&harness, sidebar, C1)?;
    info_shows(&harness, sidebar, C1, &["turns: 2 · exact"])?;
    // The hold: C1 whole (turns 9) then a 1 TiB hole, renamed in. Its (re)build is a cold
    // backfill of a terabyte; it cannot finish while this test looks, on any machine.
    let staged = path.with_extension("staged");
    let mut file = fs::File::create(&staged)?;
    file.write_all(&c1)?;
    file.set_len(HELD_LEN)
        .context("a filesystem that holds a 1 TiB sparse file: the hold is a hole")?;
    drop(file);
    let before = rchar(pid)?;
    fs::rename(&staged, &path)?;
    // In flight *by observation*: the process has read eight more chunks since the rename.
    harness.wait_for("the backfill to be seen reading the held file", |_| {
        Ok((rchar(pid)? >= before + SEEN_IN_FLIGHT).then_some(()))
    })?;
    let held = |text: &str| text.contains("turns: pending") || text.contains("turns: stale ");
    // `open_info` waits for the list's agent rows, which the open overlay covers: close it first.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the first overlay to close", |text| {
        !info_overlay_open(text)
    })?;
    open_info(&harness, sidebar, C1)?;
    harness.wait_for_info(sidebar, "C1's totals to read pending or stale", |text| {
        text.contains(&format!("session {C1}")) && held(text)
    })?;
    // Keys are answered while it holds, and it is still being read afterwards.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "esc to be answered during the backfill", |text| {
        !info_overlay_open(text)
    })?;
    let mark = rchar(pid)?;
    harness.wait_for(
        "the held backfill to go on after the keys were answered",
        |_| Ok((rchar(pid)? >= mark + SEEN_IN_FLIGHT).then_some(())),
    )?;
    let again = open_info(&harness, sidebar, C1)?;
    if !held(&again) {
        bail!("a backfill that is still being read presents no current totals:\n{again}");
    }
    // The replacement: the new generation's totals (turns 4, C1's first 1147 lines) arrive, the
    // old generation's (turns 9) never do, and the abandoned hold stops being read.
    replace(&path, &first_lines(&c1, 1147))?;
    harness.wait_for_within("the replacement's totals", Duration::from_secs(60), |h| {
        let text = h.read_info(sidebar)?;
        if text.contains("turns: 9 ") {
            bail!("a replaced generation's totals were installed:\n{text}");
        }
        Ok(text.contains("turns: 4 · exact").then_some(()))
    })?;
    // (No fixed-interval `rchar` witness that the abandoned hold has stopped being read: a rate
    // over elapsed time is a state inferred from time, and a scheduling gap would satisfy it. The
    // replacement's visible reading is the evidence here; that the old read is not installed is
    // pinned at the lane, where a gate exists — D21.)
    Ok(())
}

// ================================================================================================
// Arc 20 slice 6, A7 (I29) — the reading shown, through the real lane and the real shell
// ================================================================================================

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn a7_a_first_read_under_way_shows_reading_and_its_percent_through_the_real_lane() -> Result<()> {
    // A7 (D13): the lane's own `Progress` wake reaches the real shell's book and the real
    // `I`. The Session's *first* read is a 1 TiB hole after its records, so nothing is held for it, it
    // cannot finish while this test looks, and its progress is 0 % of a total that does not change.
    let harness = harness!();
    let work = harness.work_dir();
    let c1 = relocated(&native(P59, C1)?, P59, &work)?;
    let path = write_transcript(&harness, C1, &first_lines(&c1, 509))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_len(HELD_LEN)
        .context("a filesystem that holds a 1 TiB sparse file: the hold is a hole")?;
    track(&harness, &[C1], &[])?;
    let (sidebar, pid) = start_cockpit_with_pid(&harness)?;
    let before = rchar(pid)?;
    // `I` first: a plain cockpit demands only the selected Card's ledger, so its
    // first read starts with the overlay; immersive's M rows demand it earlier. Both then show it.
    open_info(&harness, sidebar, C1)?;
    let shown = harness.wait_for_info(sidebar, "C1's head line to say what is read", |text| {
        text.contains(&format!("session {C1}")) && text.contains("reading 0%")
    })?;
    harness.wait_for("the first read to be seen under way", |_| {
        Ok((rchar(pid)? >= before + SEEN_IN_FLIGHT).then_some(()))
    })?;
    if shown.contains("· pending") {
        bail!("a first read under way says how far, not `pending`:\n{shown}");
    }
    // Keys are answered while it is read, and it is still being read afterwards: the progress is a
    // wake the lane already sends, no read of its own.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(
        sidebar,
        "esc to be answered during the first read",
        |text| !info_overlay_open(text),
    )?;
    let mark = rchar(pid)?;
    harness.wait_for("the first read to go on after the keys", |_| {
        Ok((rchar(pid)? >= mark + SEEN_IN_FLIGHT).then_some(()))
    })?;
    // A replacement that ends in a complete reading shows the vitals, never `reading`: `I` is
    // opened again on the Card (`esc` closed it), and the replacement is written under it.
    harness.send(sidebar, "I")?;
    harness.wait_for_text(sidebar, "I to open again on the Card", |text| {
        info_overlay_open(text)
    })?;
    replace(&path, &first_lines(&c1, 1147))?;
    harness.wait_for_within("the replacement's totals", Duration::from_secs(60), |h| {
        let text = h.read_info(sidebar)?;
        if text.contains("turns: 4 · exact") {
            if text.contains("· reading") {
                bail!("a held reading shows its vitals, not the reading:\n{text}");
            }
            return Ok(Some(()));
        }
        Ok(None)
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn a7_a_failed_first_read_shows_unknown_and_its_notice_never_a_percentage() -> Result<()> {
    // A7 (D13): a first read that fails is not a frozen percentage: `I` reads unknown with the
    // failure's reason, and the shell's notice says the source failed. The first read is the 1 TiB
    // hole with `I` open on the Card (so the failure is the attended transition that raises a
    // notice); a replacement whose last line is malformed then fails it.
    let harness = harness!();
    let work = harness.work_dir();
    let c1 = relocated(&native(P59, C1)?, P59, &work)?;
    let path = write_transcript(&harness, C1, &first_lines(&c1, 509))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_len(HELD_LEN)
        .context("a filesystem that holds a 1 TiB sparse file: the hold is a hole")?;
    track(&harness, &[C1], &[])?;
    let (sidebar, _pid) = start_cockpit_with_pid(&harness)?;
    open_info(&harness, sidebar, C1)?;
    harness.wait_for_info(sidebar, "the first read to say how far", |text| {
        text.contains(&format!("session {C1}")) && text.contains("reading 0%")
    })?;
    let mut broken = first_lines(&c1, 509);
    broken.extend_from_slice(b"{\"type\":\"assistant\",\n");
    replace(&path, &broken)?;
    let failed = info_shows(
        &harness,
        sidebar,
        C1,
        &["turns: unknown · malformed record"],
    )?;
    if failed.contains("· reading") || failed.contains("last read") {
        bail!("a failed first read shows no percentage and holds no earlier reading:\n{failed}");
    }
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the list after the failed read", |text| {
        !info_overlay_open(text)
    })?;
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "the notices to name the failed source", |text| {
        text.contains("ledger source failed")
    })?;
    Ok(())
}

/// More alternating one-byte writes than twice the kernel's default 16 384-event inotify queue.
const FLOOD_ROUNDS: usize = 12_000;

/// A process stopped with `SIGSTOP`, continued when this is dropped (a test that fails while the
/// cockpit is stopped must not leave it so).
struct Stopped(u32);

impl Stopped {
    fn signal(pid: u32, signal: &str) -> Result<()> {
        let status = Command::new("/usr/bin/kill")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .arg(signal)
            .arg(pid.to_string())
            .status()
            .context("kill is needed to hold the cockpit still")?;
        if !status.success() {
            bail!("kill {signal} {pid} failed: {status}");
        }
        Ok(())
    }

    /// Stops `pid` and answers once `/proc` says it is stopped.
    fn new(harness: &Harness, pid: u32) -> Result<Self> {
        Self::signal(pid, "-STOP")?;
        let stopped = Self(pid);
        harness.wait_for("the cockpit to be stopped", |_| {
            let stat = fs::read_to_string(format!("/proc/{pid}/stat"))?;
            let state = stat
                .rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .map(str::to_owned);
            Ok((state.as_deref() == Some("T")).then_some(()))
        })?;
        Ok(stopped)
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        let _ = Self::signal(self.0, "-CONT");
    }
}

/// Appends one constructed prompt and one constructed request to the transcript of `session` while
/// the cockpit (`pid`) is held still and more events than the kernel queues have been written into
/// the watched folder: the append's own event is lost to the overflow (the queue is full), and
/// nothing else tells the cockpit the transcript changed. Only the watcher's rescan flag — every
/// demanded Card dirty, its plan made again — can bring it to `I` (ADR-0050
/// decision 3; content is never polled).
fn append_through_an_overflow(
    harness: &Harness,
    pid: u32,
    transcript: &Path,
    session: &str,
) -> Result<()> {
    let work = harness.work_dir();
    let folder = transcript.parent().context("a transcript has a folder")?;
    let open = |name: &str| {
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(folder.join(name))
    };
    let (mut first, mut second) = (open("flood-a.txt")?, open("flood-b.txt")?);
    let held = Stopped::new(harness, pid)?;
    for _ in 0..FLOOD_ROUNDS {
        // Alternating names: the kernel merges only identical consecutive events.
        first.write_all(b"x")?;
        second.write_all(b"x")?;
    }
    // Constructed: a resume's prompt and request.
    append(
        transcript,
        constructed_prompt(session, "overflow-u3", &work, "once more").as_bytes(),
    )?;
    append(
        transcript,
        constructed_assistant(
            session,
            "msg_overflow_3",
            &work,
            "claude-sonnet-5",
            &usage(3, 100, 40_000, 1_000),
            "toolu_overflow_3",
        )
        .as_bytes(),
    )?;
    drop(held);
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn a_subagent_created_after_a_clean_reading_is_heard() -> Result<()> {
    let harness = harness!();
    let work = harness.work_dir();
    // Constructed: a prompt and one request with one tool call; no `subagents/` folder yet.
    let mut main = constructed_prompt(SUBLATE, "sublate-u1", &work, "go");
    main.push_str(&constructed_assistant(
        SUBLATE,
        "msg_sublate_1",
        &work,
        "claude-sonnet-5",
        &usage(3, 100, 40_000, 1_000),
        "toolu_sublate_1",
    ));
    let path = write_transcript(&harness, SUBLATE, main.as_bytes())?;
    track(&harness, &[SUBLATE], &[])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    open_info(&harness, sidebar, SUBLATE)?;
    info_shows(
        &harness,
        sidebar,
        SUBLATE,
        &["tool calls: 1 · exact", ", 1 file"],
    )?;
    // After that clean reading the folder and a subagent transcript appear — nothing in the
    // Card's own demand changes, only the filesystem does (the `notify` path).
    let sub_dir = path.with_extension("").join("subagents");
    fs::create_dir_all(&sub_dir)?;
    fs::write(
        sub_dir.join("agent-late.jsonl"),
        constructed_assistant(
            SUBLATE,
            "msg_sublate_sub1",
            &work,
            "claude-sonnet-5",
            &usage(1, 10, 0, 0),
            "toolu_sublate_sub1",
        ),
    )?;
    info_shows(
        &harness,
        sidebar,
        SUBLATE,
        &["tool calls: 2 · exact", ", 2 files"],
    )?;
    // And its deletion is heard too.
    fs::remove_file(sub_dir.join("agent-late.jsonl"))?;
    info_shows(
        &harness,
        sidebar,
        SUBLATE,
        &["tool calls: 1 · exact", ", 1 file"],
    )?;
    Ok(())
}

/// `state.json` holding `buried` Buried Claude Code Sessions and nothing tracked.
fn bury(harness: &Harness, buried: &[&str]) -> Result<()> {
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: buried
            .iter()
            .map(|s| CardId {
                harness: HarnessKind::ClaudeCode,
                session: SessionId::new((*s).to_owned()),
            })
            .collect(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    });
    agentlemancer_store::Store::open(harness.data_dir())?.save(&tracking)?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn the_finder_shows_a_buried_sessions_ledger_without_raising_it() -> Result<()> {
    let harness = harness!();
    let work = harness.work_dir();
    // C7 (native) and its subagent: in the Catalog, Buried, with no Card and nothing tracked.
    let c7_path = write_transcript(&harness, C7, &relocated(&native(P91, C7)?, P91, &work)?)?;
    let sub_dir = c7_path.with_extension("").join("subagents");
    fs::create_dir_all(&sub_dir)?;
    fs::write(
        sub_dir.join(format!("{C7A}.jsonl")),
        relocated(&native_subagent(&format!("{C7A}.jsonl"))?, P91, &work)?,
    )?;
    bury(&harness, &[C7])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.send(sidebar, "f")?;
    harness.wait_for_text(sidebar, "the Finder listing the buried Session", |text| {
        text.contains("buried")
    })?;
    // `ctrl-o`: the info overlay on the selected row — a Catalog-only Session, no agent facts —
    // and its ledger, read on demand.
    harness.send(sidebar, "\u{f}")?;
    let info = harness.wait_for_text(
        sidebar,
        "the Finder's info to show the buried Session's ledger",
        |text| {
            text.contains(C7)
                && text.contains("turns: 1 · exact")
                && text.contains("cost: $0.38 · exact")
        },
    )?;
    if info.contains("ledger: not yet observed") {
        bail!("a Claude Code Session has a reader:\n{info}");
    }
    // Nothing was Raised: the Finder and the overlay close onto a cockpit with no Card.
    harness.send(sidebar, "\u{1b}")?;
    harness.send(sidebar, "\u{1b}")?;
    let list = harness.wait_for_text(sidebar, "the cockpit without the overlays", |text| {
        text.contains("q quit") && !info_overlay_open(text)
    })?;
    if !agent_rows(&list).is_empty() {
        bail!("reading a ledger must not Raise the Session:\n{list}");
    }
    Ok(())
}
