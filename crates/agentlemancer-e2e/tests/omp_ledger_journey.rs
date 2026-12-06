//! **J48 — the omp ledger reaches `I` and `gentle doctor`** (Arc 20 slice 3).
//!
//! - `fixture_journey` (A5, L3.3): a real agentlemancer in a private headless `WezTerm` over copies of
//!   the native omp cut — O1 (a fork's parent), O2 (its fork), O3 (a model switch and a recorded zero
//!   cost) under the harness's private `PI_CODING_AGENT_DIR`, with the cut's `models.yml` and
//!   `models.db` — and one constructed Session whose request records no cost. The native facts reach
//!   `I` and doctor; the fork shows only its own work; native zero and missing stay distinct; an
//!   append, a model change and a rewrite each reach both; keys are answered.
//! - `live_protocol` (A7, L3.5; a manual check, compiled only with the `desk-checks` feature) — a
//!   real omp 18.13 on the LOCAL model under
//!   `bwrap`: a prompt with a tool, a resume, a rename, a compaction, a fork and a model change; after
//!   every step the session files' inode, size, line 1's length and whether every byte after line 1
//!   is unchanged (P2 for omp), and the observer compared with an independent
//!   full-source reading (`crates/agentlemancer-agents/tests/support/omp_oracle.rs`). Every missing
//!   prerequisite **fails** naming it; it never skips.
//!
//! The fixtures are the agents crate's committed copies (`crates/agentlemancer-agents/tests/fixtures/
//! omp-ledger/`; the originals are kept in the maintainers' private process records). Every record
//! this file writes itself is **constructed** and says so. Nothing here touches the operator's HOME,
//! `PI_CODING_AGENT_DIR`, Claude Code's home, opencode data or `WezTerm`: every child runs in the
//! harness's sealed environment.
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test omp_ledger_journey -- --ignored --exact fixture_journey --test-threads=1
//! ```

#[cfg(feature = "desk-checks")]
#[path = "../../agentlemancer-agents/tests/support/omp_oracle.rs"]
mod omp_oracle;

use std::fmt::Write as _;
use std::fs;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use agentlemancer_core::lexicon::Term;
use agentlemancer_e2e::{Harness, Placement, agent_rows, info_overlay_open};
use anyhow::{Context as _, Result, anyhow, bail, ensure};

#[cfg(feature = "desk-checks")]
use {
    agentlemancer_e2e::bounded::run_bounded,
    agentlemancer_e2e::live_omp::{self, LOCAL_MODEL_VAR},
    agentlemancer_e2e::live_sandbox,
    omp_oracle::{Amount, Ancestor, Count, Sources},
    std::os::unix::fs::MetadataExt as _,
    std::process::Command,
    std::time::Duration,
};

/// The cut's project slug of O1, O2 and O3.
const SLUG: &str = "-work-project-59cf08a9";
const O1: &str = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
const O1_FILE: &str = "2026-01-25T09-44-04-755Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl";
const O2: &str = "019bf833-3ed3-77ff-895f-6e4562ecbb36";
const O2_FILE: &str = "2026-01-26T02-47-46-643Z_019bf833-3ed3-77ff-895f-6e4562ecbb36.jsonl";
const O3: &str = "019b848f-ca57-7aae-8af0-dc03d82cccd7";
const O3_FILE: &str = "2026-01-03T15-52-54-615Z_019b848f-ca57-7aae-8af0-dc03d82cccd7.jsonl";
/// A constructed Session whose one request records no cost.
const MISSING: &str = "0c0c0c0c-0000-7000-8000-00000000c057";
const MISSING_FILE: &str = "2026-02-01T00-00-00-000Z_0c0c0c0c-0000-7000-8000-00000000c057.jsonl";
/// Where `live_protocol` writes what it captured (an empty, absolute directory).
#[cfg(feature = "desk-checks")]
const CAPTURE_VAR: &str = "AGENTLEMANCER_E2E_OMP_CAPTURE";
/// The omp version the live protocol measures.
#[cfg(feature = "desk-checks")]
const OMP_VERSION: &str = "18.13";

macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../agentlemancer-agents/tests/fixtures/omp-ledger")
}

fn session_path(harness: &Harness, file: &str) -> PathBuf {
    harness
        .omp_agent_dir()
        .join("sessions")
        .join(SLUG)
        .join(file)
}

/// `bytes` with line 2's (the header's) `cwd` the harness's work folder — constructed: that one
/// value, so the Catalog files the Session under the harness's project.
fn with_work_cwd(harness: &Harness, bytes: &[u8]) -> Result<Vec<u8>> {
    let text = String::from_utf8(bytes.to_vec())?;
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let header = lines
        .get(1)
        .context("a session file's second line is its header")?
        .replacen(
            "\"cwd\":\"/work/project-59cf08a9\"",
            &format!("\"cwd\":{}", serde_json::to_string(&harness.work_dir())?),
            1,
        );
    lines[1] = &header;
    Ok(lines.concat().into_bytes())
}

fn seed(harness: &Harness) -> Result<()> {
    let agent = harness.omp_agent_dir();
    fs::create_dir_all(agent.join("sessions").join(SLUG))?;
    for file in [O1_FILE, O2_FILE, O3_FILE] {
        let bytes = fs::read(fixtures().join("sessions").join(SLUG).join(file))?;
        fs::write(session_path(harness, file), with_work_cwd(harness, &bytes)?)?;
    }
    fs::copy(fixtures().join("models.yml"), agent.join("models.yml"))?;
    fs::copy(fixtures().join("models.db"), agent.join("models.db"))?;
    // Constructed: a Session whose one request records usage and no cost.
    let cwd = harness.work_dir();
    let lines = [
        serde_json::json!({"type": "title", "v": 1, "title": "", "updatedAt":
            "2026-02-01T00:00:00.000Z", "pad": " ".repeat(64)}),
        serde_json::json!({"type": "session", "version": 3, "id": MISSING, "timestamp":
            "2026-02-01T00:00:00.000Z", "cwd": cwd}),
        serde_json::json!({"type": "message", "id": "f0000001", "parentId": null, "timestamp":
            "2026-02-01T00:00:01.000Z", "message": {"role": "user", "content": [{"type": "text",
            "text": "constructed"}], "attribution": "user", "timestamp": 1_769_904_001_000_u64}}),
        serde_json::json!({"type": "message", "id": "f0000002", "parentId": "f0000001",
            "timestamp": "2026-02-01T00:00:02.000Z", "message": {"role": "assistant", "content":
            [{"type": "text", "text": "ok"}], "api": "anthropic-messages", "provider": "anthropic",
            "model": "claude-opus-5-5", "usage": {"input": 3, "output": 2, "cacheRead": 0,
            "cacheWrite": 0, "totalTokens": 5}, "stopReason": "stop", "timestamp":
            1_769_904_002_000_u64}}),
    ];
    let mut body = String::new();
    for line in lines {
        writeln!(body, "{line}")?;
    }
    fs::write(session_path(harness, MISSING_FILE), body)?;
    Ok(())
}

/// Appends `records` (each one JSON line) to the Session file `file`.
fn append(harness: &Harness, file: &str, records: &[serde_json::Value]) -> Result<()> {
    let mut handle = fs::OpenOptions::new()
        .append(true)
        .open(session_path(harness, file))?;
    for record in records {
        writeln!(handle, "{record}")?;
    }
    Ok(())
}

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

/// Opens `I` on `session`, waits until it shows every one of `pieces`, and closes it.
fn info_shows(harness: &Harness, sidebar: u64, session: &str, pieces: &[&str]) -> Result<String> {
    open_info(harness, sidebar, session)?;
    let info = harness.wait_for_info_pages(
        sidebar,
        &format!("`I` on {session} to show {pieces:?}"),
        |text| {
            text.contains(&format!("session {session}")) && pieces.iter().all(|p| text.contains(p))
        },
    );
    close_info(harness, sidebar)?;
    info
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

/// The generation in `I`'s current ledger header, if the reading is current.
fn header_generation(info: &str) -> Option<u64> {
    let header = info.lines().find(|line| line.starts_with("ledger: "))?;
    if header.contains("stale") || header.contains("unknown") || header.contains("pending") {
        return None;
    }
    header.rsplit("generation ").next()?.trim().parse().ok()
}

/// Steps 1–3: O1's native facts, the fork's own work and native zero against missing.
fn journey_native_facts(harness: &Harness, sidebar: u64) -> Result<()> {
    // 1. O1's native facts in the real `I` and doctor.
    let words = harness.words();
    let first = info_shows(
        harness,
        sidebar,
        O1,
        &[
            "ledger: omp session file · generation ",
            "turns: 6 · exact · transcript",
            "tool calls: 583 · exact · transcript",
            "input: 1,008 tokens · exact · transcript",
            "output: 307,846 tokens · exact · transcript",
            "context left: 49% · 505,529 of 1,000,000 tokens used",
            "window: 1,000,000 tokens · exact · omp model cache",
            "cost: $46.79 · exact · transcript · raw 46.79359860000000222 USD",
            "model: claude-opus-5-5 · exact · latest request · provider anthropic",
            // The four stats (Rules Mt, Mm, Mu, Mw; in the run's own words): the turn wall
            // estimated from the transcript, the request and tool stats from the transcript and its
            // subagents, and waiting a declared lower bound.
            &format!("{}: ", Term::TurnTime.display(words)),
            "· estimated · transcript · raw",
            &format!("{}: ", Term::ModelTime.display(words)),
            &format!("{}: ", Term::ToolTime.display(words)),
            &format!("{}: ", Term::WaitingTime.display(words)),
            &format!(
                "note: permission waits unobserved ({})",
                Term::WaitingTime.display(words)
            ),
        ],
    )?;
    ensure!(
        !first.contains("not yet observed") && !first.contains("ownership:"),
        "omp has a reader and O1 is nobody's fork:\n{first}"
    );
    let section = doctor_ledger(harness)?;
    let source = section
        .iter()
        .find(|line| line.starts_with("omp: "))
        .ok_or_else(|| anyhow!("an omp source row:\n{}", section.join("\n")))?;
    ensure!(
        source.starts_with("omp: reader omp-session 1 · sessions under ")
            && source.contains(" · models file ")
            && source.contains(" · model cache ")
            && source.ends_with(" · 4 tracked"),
        "doctor's omp source row names its reader, roots and tracked count:\n{source}"
    );
    doctor_row_has(
        harness,
        O1,
        &[
            "turns 6",
            "tool calls 583",
            "cost $46.79",
            "model claude-opus-5-5",
        ],
    )?;

    // 2. The fork reads only its own work (Rule Mo): its copies of O1 are O1's.
    let fork = info_shows(
        harness,
        sidebar,
        O2,
        &[
            "turns: 1 · exact",
            "tool calls: 32 · exact",
            "input: 56 tokens · exact",
            "cost: $7.01 · exact · transcript · raw 7.01252480000000018 USD",
        ],
    )?;
    ensure!(
        !fork.contains("ownership:"),
        "the parent was read: ownership is decided:\n{fork}"
    );
    doctor_row_has(harness, O2, &["turns 1", "tool calls 32", "cost $7.01"])?;

    // 3. Native zero and missing stay distinct.
    info_shows(
        harness,
        sidebar,
        O3,
        &["cost: $0.00 · exact · transcript · raw 0 USD"],
    )?;
    info_shows(harness, sidebar, MISSING, &["cost: unknown · not recorded"])?;
    doctor_row_has(harness, O3, &["cost $0.00"])?;
    doctor_row_has(harness, MISSING, &["cost ? (not recorded)"])?;
    Ok(())
}

/// Steps 4–5: an append and a model change reach `I` and doctor; the generation before the rewrite.
fn journey_append_and_model_change(harness: &Harness, sidebar: u64) -> Result<u64> {
    // 4. An append (constructed: a prompt and a request on O1's model) reaches both.
    append(
        harness,
        O1_FILE,
        &[
            serde_json::json!({"type": "message", "id": "e4800001", "parentId": "c1d2e3f4",
                "timestamp": "2026-01-26T00:00:00.000Z", "message": {"role": "user", "content":
                [{"type": "text", "text": "constructed"}], "attribution": "user", "timestamp":
                1_769_385_600_000_u64}}),
            serde_json::json!({"type": "message", "id": "e4800002", "parentId": "e4800001",
                "timestamp": "2026-01-26T00:00:01.000Z", "message": {"role": "assistant",
                "content": [{"type": "text", "text": "ok"}], "api": "anthropic-messages",
                "provider": "anthropic", "model": "claude-opus-5-5", "usage": {"input": 10,
                "output": 20, "cacheRead": 30, "cacheWrite": 40, "totalTokens": 100, "cost":
                {"input": 0.1, "output": 0.1, "cacheRead": 0.1, "cacheWrite": 0.2, "total": 0.5}},
                "stopReason": "stop", "timestamp": 1_769_385_601_000_u64}}),
        ],
    )?;
    info_shows(
        harness,
        sidebar,
        O1,
        &[
            "turns: 7 · exact",
            "output: 307,866 tokens · exact",
            "cost: $47.29 · exact",
        ],
    )?;
    doctor_row_has(harness, O1, &["turns 7", "cost $47.29"])?;

    // 5. A model change (constructed: to the custom `local/LOCAL`): no current context until a
    //    request on it; then its window from the custom models file.
    append(
        harness,
        O1_FILE,
        &[
            serde_json::json!({"type": "model_change", "id": "e4800003", "parentId": "e4800002",
            "timestamp": "2026-01-26T00:00:02.000Z", "model": "local/LOCAL", "role": "default"}),
        ],
    )?;
    info_shows(
        harness,
        sidebar,
        O1,
        &["context left: unknown · not recorded", "turns: 7 · exact"],
    )?;
    append(
        harness,
        O1_FILE,
        &[
            serde_json::json!({"type": "message", "id": "e4800004", "parentId": "e4800003",
            "timestamp": "2026-01-26T00:00:03.000Z", "message": {"role": "assistant", "content":
            [{"type": "text", "text": "ok"}], "api": "openai-completions", "provider": "local",
            "model": "LOCAL", "usage": {"input": 1000, "output": 5, "cacheRead": 0, "cacheWrite": 0,
            "totalTokens": 1005, "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0,
            "total": 0}}, "stopReason": "stop", "timestamp": 1_769_385_603_000_u64}}),
        ],
    )?;
    let switched = info_shows(
        harness,
        sidebar,
        O1,
        &[
            "model: LOCAL · exact · latest request · provider local",
            "window: 262,144 tokens · exact · omp models file",
            "context left: 100% · 1,000 of 262,144 tokens used",
            "output: 307,871 tokens · exact",
        ],
    )?;
    doctor_row_has(harness, O1, &["model LOCAL"])?;
    header_generation(&switched).with_context(|| format!("a current reading:\n{switched}"))
}

/// Step 6: a same-length rewrite inside the last 4 KiB is seen and rebuilds as a newer generation.
fn journey_rewrite(harness: &Harness, sidebar: u64, before_rewrite: u64) -> Result<()> {
    // 6. A rewrite (constructed: the last request's output 5 → 6, same length, in place). EDITED
    //    (Arc 20 slice 4, carry-over 2): omp is proved (L3.5) and checked by its last 4 KiB, so the
    //    rewrite is made inside that tail — a rewrite at line 8 is now the accepted residual
    //    (`crates/agentlemancer-agents/tests/omp_ledger.rs`). The expected total is unchanged:
    //    307,871 − 5 + 6 = 307,872, what line 8's 280 → 281 also made it.
    let path = session_path(harness, O1_FILE);
    let text = fs::read_to_string(&path)?;
    let at = text
        .rfind("\"output\":5,")
        .context("the last appended request records output 5")?;
    ensure!(
        at + 4096 >= text.len(),
        "the rewritten value lies inside the last 4 KiB"
    );
    let mut file = fs::OpenOptions::new().write(true).open(&path)?;
    file.seek(SeekFrom::Start(u64::try_from(at)?))?;
    file.write_all(b"\"output\":6,")?;
    drop(file);
    let rebuilt = harness.wait_for("`I` to show the rewrite as a new generation", |harness| {
        let info = info_shows(harness, sidebar, O1, &["output: 307,872 tokens · exact"])?;
        Ok(header_generation(&info)
            .filter(|generation| *generation > before_rewrite)
            .map(|_| info))
    })?;
    ensure!(
        !rebuilt.contains("stale"),
        "the rebuilt reading is current:\n{rebuilt}"
    );
    doctor_row_has(harness, O1, &["turns 7"])?;
    Ok(())
}

/// Step 7: keys are answered, the selection moves.
fn journey_keys(harness: &Harness, sidebar: u64) -> Result<()> {
    // 7. Keys are answered: the selection moves.
    let before = harness
        .sidebar(sidebar)?
        .selected_line()
        .map(|(row, _)| row);
    harness.send(sidebar, "j")?;
    harness.wait_for("the selection to move on `j`", |harness| {
        let now = harness
            .sidebar(sidebar)?
            .selected_line()
            .map(|(row, _)| row);
        Ok((now != before).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn fixture_journey() -> Result<()> {
    let harness = harness!();
    seed(&harness)?;
    harness.track_omp(&[O1, O2, O3, MISSING])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    journey_native_facts(&harness, sidebar)?;
    let before_rewrite = journey_append_and_model_change(&harness, sidebar)?;
    journey_rewrite(&harness, sidebar, before_rewrite)?;
    journey_keys(&harness, sidebar)?;
    Ok(())
}

// ================================================================================================
// L3.5 — the live protocol (the development machine; A7 in the run: it compiles and fails without its opt-in)
// ================================================================================================

#[cfg(feature = "desk-checks")]
fn require(var: &str, what: &str) -> Result<String> {
    std::env::var(var)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            anyhow!("${var} is unset: live_protocol needs {what}; it fails, it never skips")
        })
}

/// Every depth-2 session file under the agent dir (path, the Session id it names).
#[cfg(feature = "desk-checks")]
fn session_files(harness: &Harness) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let Ok(slugs) = fs::read_dir(harness.omp_agent_dir().join("sessions")) else {
        return out;
    };
    for slug in slugs.flatten() {
        let Ok(files) = fs::read_dir(slug.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            let name = file.file_name().to_string_lossy().into_owned();
            if let Some(stem) = name.strip_suffix(".jsonl")
                && let Some((_, id)) = stem.split_once('_')
                && path.is_file()
            {
                out.push((path, id.to_owned()));
            }
        }
    }
    out.sort();
    out
}

/// The `*.jsonl` files under a Session's folder (its subagents), sorted.
#[cfg(feature = "desk-checks")]
fn subagent_files(main: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![main.with_extension("")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "jsonl") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// One captured state of a session file.
#[cfg(feature = "desk-checks")]
struct Shot {
    bytes: Vec<u8>,
    ino: u64,
    line1: usize,
}

#[cfg(feature = "desk-checks")]
fn shot(path: &Path) -> Result<Shot> {
    let bytes = fs::read(path)?;
    let ino = fs::metadata(path)?.ino();
    let line1 = bytes
        .iter()
        .position(|b| *b == b'\n')
        .map_or(bytes.len(), |at| at + 1);
    Ok(Shot { bytes, ino, line1 })
}

/// P2 for omp: the same inode, line 1's length unchanged, and every byte after it
/// that `before` held unchanged; the answer names what broke it.
#[cfg(feature = "desk-checks")]
fn p2_holds(before: &Shot, after: &Shot) -> Result<(), String> {
    if before.ino != after.ino {
        return Err(format!("a new inode ({} → {})", before.ino, after.ino));
    }
    if after.bytes.len() < before.bytes.len() {
        return Err(format!(
            "shrank ({} → {})",
            before.bytes.len(),
            after.bytes.len()
        ));
    }
    if before.line1 != after.line1 {
        return Err(format!(
            "line 1 changed length ({} → {})",
            before.line1, after.line1
        ));
    }
    if before.bytes[before.line1..] != after.bytes[before.line1..before.bytes.len()] {
        return Err("bytes after line 1 changed".to_owned());
    }
    Ok(())
}

/// What a header's `parentSession` names, read off the disk the way the oracle needs it.
#[cfg(feature = "desk-checks")]
enum Named {
    /// No `parentSession`.
    None,
    /// The ancestor's files, main first.
    Files(Vec<Vec<u8>>),
    /// A Session no file of the sessions root holds.
    Gone,
    /// An absolute path outside the sessions root.
    Outside,
    /// A file of the sessions root that cannot be read.
    Unreadable,
}

#[cfg(feature = "desk-checks")]
fn named_ancestor(harness: &Harness, parent: Option<&str>) -> Named {
    let Some(parent) = parent else {
        return Named::None;
    };
    let named = Path::new(parent);
    if named.is_absolute() && !named.starts_with(harness.omp_agent_dir().join("sessions")) {
        return Named::Outside;
    }
    let Some((path, _)) = session_files(harness)
        .into_iter()
        .find(|(path, id)| id == parent || path == named)
    else {
        return Named::Gone;
    };
    let mut files = Vec::new();
    for file in std::iter::once(path.clone()).chain(subagent_files(&path)) {
        match fs::read(&file) {
            Ok(bytes) => files.push(bytes),
            Err(_) => return Named::Unreadable,
        }
    }
    Named::Files(files)
}

/// The independent full-source reading of `id`, its ancestor named by its header.
#[cfg(feature = "desk-checks")]
fn oracle_of(harness: &Harness, main: &Path) -> Result<omp_oracle::Expected> {
    let bytes = fs::read(main)?;
    let subs: Vec<Vec<u8>> = subagent_files(main)
        .iter()
        .map(fs::read)
        .collect::<std::io::Result<_>>()?;
    let header: serde_json::Value = serde_json::from_slice(
        bytes
            .split(|b| *b == b'\n')
            .nth(1)
            .context("a header line")?,
    )?;
    let named = named_ancestor(
        harness,
        header.get("parentSession").and_then(|v| v.as_str()),
    );
    let ancestor = match &named {
        Named::None => Ancestor::None,
        Named::Gone => Ancestor::Gone,
        Named::Outside => Ancestor::Outside,
        Named::Unreadable => Ancestor::Unreadable,
        Named::Files(files) => Ancestor::Files(files.iter().map(Vec::as_slice).collect()),
    };
    omp_oracle::expect(&Sources {
        main: &bytes,
        subagents: subs.iter().map(Vec::as_slice).collect(),
        ancestor,
    })
    .map_err(|at| {
        anyhow!(
            "the oracle could not read line {} of {}",
            at.0,
            main.display()
        )
    })
}

/// The window `models.yml` states for `provider`'s `LOCAL` (the independent config evidence: the
/// live arm's own `configure` writes 262,144 for `local`, and this test appends `local2` below).
#[cfg(feature = "desk-checks")]
const WINDOW_LOCAL: u64 = 262_144;
#[cfg(feature = "desk-checks")]
const WINDOW_LOCAL2: u64 = 131_072;

#[cfg(feature = "desk-checks")]
fn configured_window(provider: &str) -> Option<u64> {
    match provider {
        "local" => Some(WINDOW_LOCAL),
        "local2" => Some(WINDOW_LOCAL2),
        _ => None,
    }
}

#[cfg(feature = "desk-checks")]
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

/// Every fact of `expected` as the words the real `I` draws for it: turns, tool calls, the four
/// token counts and their quality, cost (exact, partial or why not) with its raw digits, the model
/// **with its provider**, the context against the window the config states for that provider, the
/// window and its source, and the tool time's raw digits. Nothing here comes from the reader.
#[cfg(feature = "desk-checks")]
fn info_pieces(expected: &omp_oracle::Expected) -> Vec<String> {
    let mut pieces = Vec::new();
    for (label, count) in [
        ("turns", expected.turns),
        ("tool calls", expected.tool_calls),
    ] {
        pieces.push(match count {
            Count::Known(n) => format!("{label}: {n} · exact"),
            Count::Unknown(words) => format!("{label}: unknown · {words}"),
        });
    }
    for (label, count) in [
        ("input", expected.input),
        ("output", expected.output),
        ("cache read", expected.cache_read),
        ("cache write", expected.cache_write),
    ] {
        pieces.push(match count {
            Count::Known(n) => format!("{label}: {} tokens · exact", grouped(n)),
            Count::Unknown(words) => format!("{label}: unknown · {words}"),
        });
    }
    pieces.push(match expected.cost {
        Amount::Exact(cost) => format!("· exact · transcript · raw {} USD", cost.text()),
        Amount::Unknown(words) => format!("cost: unknown · {words}"),
    });
    match &expected.model {
        Some((provider, model)) => {
            pieces.push(format!(
                "model: {model} · exact · latest request · provider {provider}"
            ));
            match (expected.context, configured_window(provider)) {
                (Count::Known(used), Some(window)) => {
                    pieces.push(format!(
                        "{} of {} tokens used",
                        grouped(used),
                        grouped(window)
                    ));
                    pieces.push(format!(
                        "window: {} tokens · exact · omp models file",
                        grouped(window)
                    ));
                }
                (Count::Unknown(words), _) => {
                    pieces.push(format!("context left: unknown · {words}"));
                }
                (Count::Known(_), None) => {}
            }
        }
        None => pieces.push("model: unknown".to_owned()),
    }
    // The request and tool stats of the complete `I` (Rules Mm and Mu): the quality the
    // oracle derives, with the reader's own source — the digits are `timing_doctor.rs`'s and J56's.
    for want in [expected.timing.model, expected.timing.tool] {
        if let omp_oracle::StatWant::Value(stat) = want {
            pieces.push(format!(
                "· {} · transcript and subagents · raw ",
                stat.quality
            ));
        }
    }
    pieces
}

/// Opens `I` on `id` and waits until it shows every fact the independent oracle reads, and doctor's
/// compact row agrees on the counts and the model.
#[cfg(feature = "desk-checks")]
fn compare(
    harness: &Harness,
    sidebar: u64,
    id: &str,
    expected: &omp_oracle::Expected,
) -> Result<String> {
    let pieces = info_pieces(expected);
    let refs: Vec<&str> = pieces.iter().map(String::as_str).collect();
    let info = info_shows(harness, sidebar, id, &refs)?;
    let mut row: Vec<String> = Vec::new();
    for (label, count) in [
        ("turns", expected.turns),
        ("tool calls", expected.tool_calls),
    ] {
        row.push(match count {
            Count::Known(n) => format!("{label} {n}"),
            Count::Unknown(words) => format!("{label} ? ({words})"),
        });
    }
    if let Some((_, model)) = &expected.model {
        row.push(format!("model {model}"));
    }
    let refs: Vec<&str> = row.iter().map(String::as_str).collect();
    doctor_row_has(harness, id, &refs)?;
    Ok(info)
}

#[cfg(feature = "desk-checks")]
fn known(count: Count) -> Option<u64> {
    match count {
        Count::Known(n) => Some(n),
        Count::Unknown(_) => None,
    }
}

/// The live arm's harness, sandbox and capture directory, proved and configured.
#[cfg(feature = "desk-checks")]
struct Live {
    arm: live_omp::LiveArm,
    harness: Harness,
    capture: PathBuf,
    omp: String,
}

#[cfg(feature = "desk-checks")]
impl Live {
    /// The opt-in, the capture directory, the sandbox's proof, omp's configuration with a second
    /// provider (the model change) and the version check.
    fn start() -> Result<Self> {
        let _host = require(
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
        let arm = live_omp::live_arm("J48")?.with_context(|| {
            format!("${LOCAL_MODEL_VAR} is required: live_protocol never skips")
        })?;
        let harness =
            Harness::start()?.context("no usable wezterm: live_protocol fails, it never skips")?;
        let canary = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("live-omp-ledger-canary-{}", std::process::id()));
        live_sandbox::prove_sandbox(&harness, &arm.bwrap, &canary)?;
        live_omp::configure(&harness, &arm.host, true)?;
        // A second provider serving the same LOCAL model with another window: the model change.
        let models = harness.omp_agent_dir().join("models.yml");
        let mut yml = fs::read_to_string(&models)?;
        ensure!(
            yml.contains(&format!("contextWindow: {WINDOW_LOCAL}")),
            "the live arm's models file no longer states local's window {WINDOW_LOCAL}: \
             {WINDOW_LOCAL} is this protocol's independent evidence and must be updated with it"
        );
        write!(
            yml,
            "  local2:\n    baseUrl: http://{}/v1\n    apiKey: none\n    api: openai-completions\n    \
             models:\n      - id: LOCAL\n        name: LOCAL2\n        reasoning: true\n        \
             contextWindow: {WINDOW_LOCAL2}\n        maxTokens: 32768\n",
            arm.host
        )?;
        fs::write(&models, &yml)?;
        fs::write(capture.join("models.yml"), &yml)?;
        // omp keeps the newest `compaction.keepRecentTokens` (20,000 by default) out of a
        // compaction, so this protocol's few short turns refuse `/compact` with "Nothing to
        // compact (session too small)" (measured 2026-10-29, omp 18.13.1). A small window keeps
        // the compaction step real without padding the session.
        let config = harness.omp_agent_dir().join("config.yml");
        let mut settings = fs::read_to_string(&config)?;
        settings.push_str("compaction:\n  keepRecentTokens: 256\n");
        fs::write(&config, &settings)?;
        fs::write(capture.join("config.yml"), &settings)?;
        let omp = arm.omp.to_string_lossy().into_owned();
        let live = Self {
            arm,
            harness,
            capture,
            omp,
        };
        let version =
            String::from_utf8_lossy(&live.native(&["--version"], Duration::from_secs(60))?.stdout)
                .trim()
                .to_owned();
        fs::write(live.capture.join("version.txt"), format!("{version}\n"))?;
        ensure!(
            version.contains(OMP_VERSION),
            "live_protocol measures omp {OMP_VERSION}; `omp --version` says {version:?}"
        );
        Ok(live)
    }

    /// The real `omp` with `args`, under the sandbox, bounded by `deadline`.
    fn native(&self, args: &[&str], deadline: Duration) -> Result<std::process::Output> {
        let mut inner: Vec<&str> = vec!["/usr/bin/env", "OMP_SKIP_SETUP=1", self.omp.as_str()];
        inner.extend_from_slice(args);
        let sandboxed = live_sandbox::sandbox_argv(&self.harness, &self.arm.bwrap, &inner);
        let (program, rest) = sandboxed.split_first().context("a sandbox argv")?;
        let mut command = Command::new(program);
        command.args(rest).current_dir(self.harness.work_dir());
        self.harness.seal_env(&mut command);
        let output = run_bounded(command, &format!("`omp {}`", args.join(" ")), deadline)?;
        ensure!(
            output.status.success(),
            "`omp {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(output)
    }
}

/// The protocol's running record: the log, every session file's last shot and the cockpit (started
/// with the Sessions it knew: a Session tracked later needs a new one).
#[cfg(feature = "desk-checks")]
struct Protocol {
    log: String,
    shots: Vec<(String, Shot)>,
    cockpit: Option<(u64, Vec<String>)>,
}

#[cfg(feature = "desk-checks")]
impl Protocol {
    /// After each step: P2 for every session file seen before, the capture, and every fact of every
    /// Session — in the real `I` and doctor — against the independent oracle and the config.
    /// Returns each Session's oracle reading.
    fn step(&mut self, live: &Live, label: &str) -> Result<Vec<(String, omp_oracle::Expected)>> {
        let harness = &live.harness;
        let files = session_files(harness);
        let ids: Vec<String> = files.iter().map(|(_, id)| id.clone()).collect();
        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        harness.track_omp(&id_refs)?;
        if self.cockpit.as_ref().is_none_or(|(_, seen)| seen != &ids) {
            let pane = harness.start_agentlemancer(Placement::NewTab)?;
            self.cockpit = Some((pane, ids.clone()));
        }
        let pane = self.cockpit.as_ref().map_or(0, |(pane, _)| *pane);
        let mut readings = Vec::new();
        for (path, id) in &files {
            let now = shot(path)?;
            let verdict = match self.shots.iter().find(|(seen, _)| seen == id) {
                Some((_, before)) => match p2_holds(before, &now) {
                    Ok(()) => "P2 holds".to_owned(),
                    Err(broke) => format!("P2 BROKEN: {broke}"),
                },
                None => "first seen".to_owned(),
            };
            writeln!(
                self.log,
                "{label}: {id} inode {} size {} line1 {} — {verdict}",
                now.ino,
                now.bytes.len(),
                now.line1
            )?;
            let dir = live.capture.join(label.replace(' ', "-"));
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(format!("{id}.jsonl")), &now.bytes)?;
            let expected = oracle_of(harness, path)?;
            writeln!(self.log, "{label}: {id} oracle {expected:?}")?;
            let info = compare(harness, pane, id, &expected)?;
            writeln!(self.log, "{label}: {id} `I`:\n{info}")?;
            self.shots.retain(|(seen, _)| seen != id);
            self.shots.push((id.clone(), now));
            readings.push((id.clone(), expected));
        }
        fs::write(live.capture.join("protocol.txt"), self.log.as_bytes())?;
        Ok(readings)
    }
}

#[cfg(feature = "desk-checks")]
fn reading_of(
    readings: &[(String, omp_oracle::Expected)],
    id: &str,
) -> Result<omp_oracle::Expected> {
    readings
        .iter()
        .find(|(seen, _)| seen == id)
        .map(|(_, expected)| expected.clone())
        .with_context(|| format!("the step read no Session {id}"))
}

/// Steps 1–2: a prompt with one tool (print mode: the tool must actually have run), then a resume
/// (it must append to the same Session, never write another). The Session's file and id.
#[cfg(feature = "desk-checks")]
fn live_prompt_and_resume(live: &Live, protocol: &mut Protocol) -> Result<(PathBuf, String)> {
    let harness = &live.harness;
    let model_wait = live_omp::MODEL_WAIT;
    live.native(
        &[
            "-p",
            "--model",
            "local/LOCAL",
            "Use the bash tool exactly once to run `ls`, then reply with the single word done.",
        ],
        model_wait,
    )?;
    let files = session_files(harness);
    ensure!(
        files.len() == 1,
        "step 1 wrote {} session file(s), not one: {files:?}",
        files.len()
    );
    let (main, id) = files
        .into_iter()
        .next()
        .context("step 1 wrote no session file")?;
    let first = reading_of(&protocol.step(live, "step 1 prompt and tool")?, &id)?;
    ensure!(
        known(first.turns) == Some(1),
        "step 1: one human prompt is one turn, the oracle reads {:?}",
        first.turns
    );
    ensure!(
        known(first.tool_calls).is_some_and(|calls| calls >= 1)
            && fs::read_to_string(&main)?.contains("toolResult"),
        "step 1: omp ran no tool (tool calls {:?}, no `toolResult` record): the protocol proved \
         nothing about tools",
        first.tool_calls
    );
    ensure!(
        matches!(&first.model, Some((provider, _)) if provider == "local"),
        "step 1 ran on {:?}, not `local`",
        first.model
    );
    let (size_before, ino_before) = (fs::metadata(&main)?.len(), fs::metadata(&main)?.ino());
    live.native(
        &["-p", "--resume", &id, "Reply with the single word again."],
        model_wait,
    )?;
    ensure!(
        session_files(harness).len() == 1
            && fs::metadata(&main)?.ino() == ino_before
            && fs::metadata(&main)?.len() > size_before,
        "step 2: the resume did not append to Session {id}'s own file (files now {:?})",
        session_files(harness)
    );
    let second = reading_of(&protocol.step(live, "step 2 resume")?, &id)?;
    ensure!(
        known(second.turns) == Some(2),
        "step 2: the resumed Session has two human prompts, the oracle reads {:?}",
        second.turns
    );
    Ok((main, id))
}

/// Steps 3–5, in the TUI: a rename, a compaction, a fork.
#[cfg(feature = "desk-checks")]
fn live_tui_steps(live: &Live, protocol: &mut Protocol, main: &Path, id: &str) -> Result<()> {
    let harness = &live.harness;
    let model_wait = live_omp::MODEL_WAIT;
    let argv = live_sandbox::sandbox_argv(
        harness,
        &live.arm.bwrap,
        &[
            "/usr/bin/env",
            "OMP_SKIP_SETUP=1",
            &live.omp,
            "--resume",
            id,
        ],
    );
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &argv)?;
    harness.wait_for_within("the resumed omp's title", model_wait, |h| {
        let title = h.pane(pane)?.title;
        Ok((title.starts_with("π")).then_some(()))
    })?;
    harness.send(pane, "/rename ledger-live\r")?;
    harness.wait_for_within("the rename in the session file", model_wait, |_| {
        Ok(fs::read_to_string(main)?
            .contains("ledger-live")
            .then_some(()))
    })?;
    protocol.step(live, "step 3 rename")?;
    harness.send(pane, "/compact\r")?;
    harness.wait_for_within("a compaction record", model_wait, |_| {
        Ok(fs::read_to_string(main)?
            .contains("\"type\":\"compaction\"")
            .then_some(()))
    })?;
    protocol.step(live, "step 4 compaction")?;
    harness.send(pane, "/fork\r")?;
    let fork =
        harness.wait_for_within("a fork naming the Session as its parent", model_wait, |h| {
            Ok(session_files(h).into_iter().find(|(path, other)| {
                other != id
                    && fs::read_to_string(path)
                        .is_ok_and(|text| text.contains(&format!("\"parentSession\":\"{id}\"")))
            }))
        })?;
    writeln!(protocol.log, "fork: {} names {id}", fork.1)?;
    let readings = protocol.step(live, "step 5 fork")?;
    let forked = reading_of(&readings, &fork.1)?;
    ensure!(
        forked.ownership.is_none(),
        "step 5: the fork's parent {id} is on disk, its ownership must be decided: {:?}",
        forked.ownership
    );
    harness.send(pane, "\u{3}\u{3}")?;
    Ok(())
}

#[cfg(feature = "desk-checks")]
#[test]
#[ignore = "manual check (desk-checks feature): real omp 18.13, the LOCAL model, bwrap"]
fn live_protocol() -> Result<()> {
    let live = Live::start()?;
    let mut protocol = Protocol {
        log: String::new(),
        shots: Vec::new(),
        cockpit: None,
    };
    let (main, id) = live_prompt_and_resume(&live, &mut protocol)?;
    live_tui_steps(&live, &mut protocol, &main, &id)?;
    // 6. A model change: the Session resumed on the second provider (print mode). The latest
    // request must name `local2` — the provider, not just the model id both providers share — and
    // the window must be the one `local2` states.
    live.native(
        &[
            "-p",
            "--resume",
            &id,
            "--model",
            "local2/LOCAL",
            "Reply with the single word switched.",
        ],
        live_omp::MODEL_WAIT,
    )?;
    let changed = reading_of(&protocol.step(&live, "step 6 model change")?, &id)?;
    ensure!(
        matches!(&changed.model, Some((provider, model)) if provider == "local2" && model == "LOCAL"),
        "step 6: the resume on local2/LOCAL did not make local2/LOCAL the latest request's model: {:?}",
        changed.model
    );
    let broken: Vec<&str> = protocol
        .log
        .lines()
        .filter(|line| line.contains("P2 BROKEN"))
        .collect();
    fs::write(live.capture.join("protocol.txt"), protocol.log.as_bytes())?;
    eprintln!("agentlemancer-e2e J48 live_protocol:\n{}", protocol.log);
    ensure!(
        broken.is_empty(),
        "P2 for omp does not hold at every step (the bounded check stays off for omp):\n{}",
        broken.join("\n")
    );
    Ok(())
}
