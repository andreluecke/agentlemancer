//! Arc 20 slice 3, acceptance A1 (L3.1) and A4's omp half: the omp ledger reader
//! (`agentlemancer_agents::omp::OmpLedgerReader`, ADR-0049) over omp
//! 18.x's own session files and model metadata, against an independent complete-file oracle
//! (`tests/support/omp_oracle.rs`, which shares no code with the reader).
//!
//! - **M4's anchors** — context input 22,341, output 144, native cost 0.075668, tool wall time
//!   6.4613839983940125 ms; the assistant `duration` is not shown as model or elapsed time.
//! - **Turns** are human prompts (`attribution: user`), never a `toolResult` or an agent's task.
//! - **Ownership** — O2, a fork of O1, reads only its own work; an ancestor that is gone, outside the
//!   sessions root or unreadable leaves every owned fact unknown (Rule Mo).
//! - Compaction, a model switch, a missing end, a duplicate record and a header rewrite.
//! - **Windows** — the custom models file over the model cache by full provider/model, unmatched,
//!   malformed YAML, cache rows that disagree, no cache.
//! - **A6 of slice 4 (carry-over 2)** — L3.5 proved P2 for omp 18.13.1, so a refresh proves only the
//!   last 4 KiB before the consumed end (Rule Jb, ADR-0050): an
//!   unchanged file re-reads at most 4 KiB, a rewrite inside the tail, a truncation, a regrow that
//!   changes the consumed tail and a replacement rebuild, and a same-length rewrite outside the tail
//!   (line 1's title slot included) or a regrow that keeps the tail is the accepted residual.
//! - **A5 of slice 4 (carry-over 1)** — the parent's files a fork reads to prove its copies are
//!   `ownership_bytes`, never the fork's content, and one parent is proved once per reader (Rule Fp).
//!
//! Fixtures: `tests/fixtures/omp-ledger/` — `sessions/**`, `models.db` and `models.yml` are byte
//! copies of the operator's own omp files, redacted (the originals, with their provenance,
//! substitutions and ABSENT list, are kept in the maintainers' private process records),
//! `m4-excerpt.jsonl` a byte copy of a lossy forge sample of omp 18.13 (strings redacted, numbers
//! and types kept). Every
//! record or file this test writes itself is **constructed** and says so. Each test lays its own agent
//! dir in a temp dir; nothing reads the originals, the operator's HOME or `PI_CODING_AGENT_DIR`.
#![cfg(unix)]

/// Unwraps a step of a fixture or a read, failing the test with what the step answered.
trait Must<T> {
    fn must(self) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("a step of the test failed: {error:?}"),
        }
    }
}

impl<T> Must<T> for Option<T> {
    fn must(self) -> T {
        match self {
            Some(value) => value,
            None => panic!("a step of the test found nothing"),
        }
    }
}

#[path = "support/omp_oracle.rs"]
mod omp_oracle;

use std::fs;
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};
use agentlemancer_core::domain::{HarnessKind, SessionId};
use agentlemancer_core::ledger::timing::{HistoryGaps, TimingFacts, TimingHistory, compose};
use agentlemancer_core::ledger::{
    AncestorMiss, Fact, FactSource, LedgerReading, ModelName, OwnershipMiss, Reason, Span,
    TimeComponent, TimingReason, Tokens, Usd, WindowMiss, WindowNote,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, ReadBudget, ReadCost,
};
use omp_oracle::{Amount, Ancestor, Count, Expected, Sources, StatWant};

/// The project slug of O1, O2, O3 and O7 (`-work-project-59cf08a9`).
const S59: &str = "-work-project-59cf08a9";
/// The project slug of O4, O5 and O6.
const S4B: &str = "-work-project-4b5fa6ab";
/// O1: the fork's parent — compaction 574, `model_usage` 946, `session_exit` 1487 then a resume.
const O1: &str = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
const O1_FILE: &str = "2026-01-25T09-44-04-755Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl";
/// O2: O1's fork (`parentSession` = O1's id; lines 3–1698 byte-identical to O1's).
const O2: &str = "019bf833-3ed3-77ff-895f-6e4562ecbb36";
const O2_FILE: &str = "2026-01-26T02-47-46-643Z_019bf833-3ed3-77ff-895f-6e4562ecbb36.jsonl";
/// O3: two `model_change`s, one errored request with a recorded zero cost, `session_exit`.
const O3: &str = "019b848f-ca57-7aae-8af0-dc03d82cccd7";
const O3_FILE: &str = "2026-01-03T15-52-54-615Z_019b848f-ca57-7aae-8af0-dc03d82cccd7.jsonl";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/omp-ledger")
}

fn native(relative: &str) -> Vec<u8> {
    fs::read(fixtures().join("sessions").join(relative)).must()
}

fn o1() -> Vec<u8> {
    native(&format!("{S59}/{O1_FILE}"))
}

fn o2() -> Vec<u8> {
    native(&format!("{S59}/{O2_FILE}"))
}

fn o3() -> Vec<u8> {
    native(&format!("{S59}/{O3_FILE}"))
}

/// The first `n` complete lines of `bytes`, newline-terminated.
fn first_lines(bytes: &[u8], n: usize) -> Vec<u8> {
    bytes
        .split_inclusive(|b| *b == b'\n')
        .take(n)
        .flatten()
        .copied()
        .collect()
}

/// A private omp agent dir laid out as omp lays it out.
struct Agent {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Agent {
    /// An agent dir holding the cut's `models.yml` and `models.db`.
    fn new() -> Self {
        let agent = Self::bare();
        fs::copy(fixtures().join("models.yml"), agent.root.join("models.yml")).must();
        fs::copy(fixtures().join("models.db"), agent.root.join("models.db")).must();
        agent
    }

    /// An agent dir with no model metadata.
    fn bare() -> Self {
        let dir = tempfile::tempdir().must();
        let root = dir.path().join("agent");
        fs::create_dir_all(root.join("sessions")).must();
        Self { _dir: dir, root }
    }

    fn session_path(&self, slug: &str, file: &str) -> PathBuf {
        self.root.join("sessions").join(slug).join(file)
    }

    fn write(&self, slug: &str, file: &str, bytes: &[u8]) -> PathBuf {
        let path = self.session_path(slug, file);
        fs::create_dir_all(path.parent().must()).must();
        fs::write(&path, bytes).must();
        path
    }

    fn append(&self, slug: &str, file: &str, bytes: &[u8]) {
        let mut handle = fs::OpenOptions::new()
            .append(true)
            .open(self.session_path(slug, file))
            .must();
        handle.write_all(bytes).must();
    }

    fn reader(&self) -> OmpLedgerReader {
        OmpLedgerReader::new(OmpLedgerRoots {
            agent_dir: self.root.clone(),
        })
    }
}

fn request(session: &str, budget: u64) -> LedgerRequest {
    LedgerRequest {
        session: SessionId::new(session.to_owned()),
        folder: PathBuf::from("/work/project-59cf08a9"),
        budget: ReadBudget::new(budget),
    }
}

/// Reads until `Complete`, returning the reading and every step's cost.
fn read_through(
    reader: &mut OmpLedgerReader,
    session: &str,
    budget: u64,
) -> Result<(LedgerReading, Vec<ReadCost>), LedgerReadError> {
    let mut costs = Vec::new();
    for _ in 0..1_000_000_u64 {
        match reader.read(&request(session, budget))? {
            LedgerStep::Complete { reading, cost } => {
                costs.push(cost);
                return Ok((*reading, costs));
            }
            LedgerStep::InProgress { cost, .. } => costs.push(cost),
        }
    }
    panic!("the reader never completed {session} at budget {budget}");
}

fn complete(reader: &mut OmpLedgerReader, session: &str) -> LedgerReading {
    read_through(reader, session, u64::MAX).must().0
}

fn reason(words: &str) -> Reason {
    match words {
        omp_oracle::NOT_RECORDED => Reason::NotRecorded,
        omp_oracle::MALFORMED => Reason::MalformedRecord,
        omp_oracle::UNSUPPORTED => Reason::UnsupportedFormat,
        omp_oracle::UNREADABLE => Reason::UnreadableSource,
        other => panic!("the oracle names a reason the design does not have: {other}"),
    }
}

fn count_fact<T>(count: Count, make: impl Fn(u64) -> T) -> Fact<T> {
    match count {
        Count::Known(n) => Fact::Exact(make(n)),
        Count::Unknown(words) => Fact::Unknown(reason(words)),
    }
}

fn usd_text(fact: &Fact<Usd>) -> Option<String> {
    match fact {
        Fact::Exact(usd) => Some(usd.text()),
        _ => None,
    }
}

/// The four stats composed from a reading's native evidence with no event history (the
/// composition the lane runs; `timing_doctor.rs` runs it through the binary).
fn timing(reading: &LedgerReading) -> TimingFacts {
    compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::Omp,
    )
}

/// One component as `(quality, milliseconds)`; `None` where it carries no value.
fn valued(component: &TimeComponent) -> Option<(&'static str, f64)> {
    let ms = |span: &Span| span.text().parse::<f64>().unwrap_or(f64::NAN);
    match &component.fact {
        Fact::Exact(span) => Some(("exact", ms(span))),
        Fact::Estimated(span) => Some(("estimated", ms(span))),
        Fact::Partial(span) => Some(("partial", ms(span))),
        _ => None,
    }
}

/// A stat against the oracle: the wall and busy digits to a microsecond (the oracle sums floats),
/// and the quality word.
fn assert_stat(what: &str, wall: &TimeComponent, busy: &TimeComponent, want: StatWant) {
    match want {
        StatWant::Undefined => {}
        StatWant::Unknown => {
            assert!(
                matches!(wall.fact, Fact::Unknown(_)),
                "{what}: wall {wall:?}"
            );
            assert!(
                matches!(busy.fact, Fact::Unknown(_)),
                "{what}: busy {busy:?}"
            );
        }
        StatWant::Value(stat) => {
            let (quality, value) = valued(wall).unwrap_or_else(|| panic!("{what}: wall {wall:?}"));
            assert_eq!(quality, stat.quality, "{what}: wall quality");
            // Epoch-millisecond sums in f64 drift by a few 1e-4 ms: a dropped interval moves a
            // figure by whole milliseconds, never by 0.05.
            assert!(
                (value - stat.wall).abs() < 0.05,
                "{what}: wall {value} vs {}",
                stat.wall
            );
            let (quality, value) = valued(busy).unwrap_or_else(|| panic!("{what}: busy {busy:?}"));
            assert_eq!(quality, stat.quality, "{what}: busy quality");
            assert!(
                (value - stat.busy).abs() < 0.05,
                "{what}: busy {value} vs {}",
                stat.busy
            );
        }
    }
}

/// Asserts that `reading` says exactly what the oracle derived from the same bytes.
fn assert_oracle(reading: &LedgerReading, expected: &Expected, what: &str) {
    let f = &reading.facts;
    assert_eq!(reading.coverage.lines, expected.lines, "{what}: lines");
    assert_eq!(reading.coverage.bytes, expected.bytes, "{what}: bytes");
    assert_eq!(
        f.turns.fact,
        count_fact(expected.turns, |n| n),
        "{what}: turns"
    );
    assert_eq!(
        f.tool_calls.fact,
        count_fact(expected.tool_calls, |n| n),
        "{what}: tool calls"
    );
    for (label, fact, count) in [
        ("input", &f.input.fact, expected.input),
        ("output", &f.output.fact, expected.output),
        ("cache read", &f.cache_read.fact, expected.cache_read),
        ("cache write", &f.cache_write.fact, expected.cache_write),
    ] {
        assert_eq!(*fact, count_fact(count, Tokens::new), "{what}: {label}");
    }
    assert_eq!(
        f.reasoning.fact,
        Fact::Unknown(Reason::NotRecorded),
        "{what}: omp records no reasoning count"
    );
    match expected.cost {
        Amount::Exact(sum) => assert_eq!(
            usd_text(&f.cost.fact).as_deref(),
            Some(sum.text().as_str()),
            "{what}: cost {:?}",
            f.cost
        ),
        Amount::Unknown(words) => {
            assert_eq!(f.cost.fact, Fact::Unknown(reason(words)), "{what}: cost");
        }
    }
    assert_eq!(f.checkpoint, None, "{what}: omp has no checkpoint");
    assert_eq!(
        f.context_used.fact,
        count_fact(expected.context, Tokens::new),
        "{what}: context"
    );
    assert_eq!(f.context_used.source, FactSource::LatestRequest);
    match &expected.model {
        Some((provider, model)) => assert_eq!(
            f.model.fact,
            Fact::Exact(ModelName {
                provider: Some(provider.clone()),
                model: model.clone(),
            }),
            "{what}: model"
        ),
        None => assert_eq!(f.model.fact, Fact::Unknown(Reason::NotRecorded), "{what}"),
    }
    // The request and tool stats: Rules Mm and Mu, composed from the reading's evidence (no event
    // history), against the oracle's own derivation where it has one.
    let timed = timing(reading);
    assert_stat(
        &format!("{what}: model"),
        &timed.model.wall,
        &timed.model.busy,
        expected.timing.model,
    );
    assert_stat(
        &format!("{what}: tool"),
        &timed.tool.wall,
        &timed.tool.busy,
        expected.timing.tool,
    );
    // Waiting is a declared bound (omp records no approval): never exact, unknown when unowned.
    assert!(
        matches!(timed.waiting.wall.fact, Fact::Partial(_) | Fact::Unknown(_)),
        "{what}: waiting is a lower bound: {:?}",
        timed.waiting.wall.fact
    );
    assert_eq!(
        f.ownership_miss.is_some(),
        expected.ownership.is_some(),
        "{what}: ownership {:?}",
        f.ownership_miss
    );
}

fn oracle(main: &[u8]) -> Expected {
    omp_oracle::expect(&Sources {
        main,
        subagents: Vec::new(),
        ancestor: Ancestor::None,
    })
    .must()
}

/// A constructed title slot and session header (omp's own two first lines), `parent` optional.
fn constructed_head(session: &str, parent: Option<&str>) -> String {
    let title = serde_json::json!({"type": "title", "v": 1, "title": "", "updatedAt":
        "2026-02-01T00:00:00.000Z", "pad": " ".repeat(64)});
    let mut header = serde_json::json!({"type": "session", "version": 3, "id": session,
        "timestamp": "2026-02-01T00:00:00.000Z", "cwd": "/work/project-59cf08a9"});
    if let Some(parent) = parent {
        header["parentSession"] = serde_json::Value::String(parent.to_owned());
    }
    format!("{title}\n{header}\n")
}

/// A constructed human prompt (omp 18.13's shape).
fn constructed_prompt(id: &str, parent: &str, at: &str, attribution: Option<&str>) -> String {
    let mut message = serde_json::json!({"role": "user", "content": [{"type": "text", "text":
        "constructed"}], "timestamp": 1_770_000_000_000_u64});
    if let Some(attribution) = attribution {
        message["attribution"] = serde_json::Value::String(attribution.to_owned());
    }
    format!(
        "{}\n",
        serde_json::json!({"type": "message", "id": id, "parentId": parent, "timestamp": at,
            "message": message})
    )
}

/// A constructed completed assistant request on `provider/model` with `usage` (omp 18.13's shape).
fn constructed_request(
    id: &str,
    parent: &str,
    at: &str,
    provider: &str,
    model: &str,
    usage: &serde_json::Value,
) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type": "message", "id": id, "parentId": parent, "timestamp": at,
            "message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}],
                "api": "openai-completions", "provider": provider, "model": model,
                "usage": usage, "stopReason": "stop", "timestamp": 1_770_000_000_001_u64,
                "duration": 10.5, "completedAt": 1_770_000_000_012_u64}})
    )
}

fn usage(input: u64, output: u64, read: u64, write: u64, total: f64) -> serde_json::Value {
    serde_json::json!({"input": input, "output": output, "cacheRead": read, "cacheWrite": write,
        "totalTokens": input + output + read + write, "cost": {"input": 0, "output": 0,
        "cacheRead": 0, "cacheWrite": 0, "total": total}})
}

const CONSTRUCTED: &str = "0c0c0c0c-0000-7000-8000-000000000001";
const CONSTRUCTED_FILE: &str =
    "2026-02-01T00-00-00-000Z_0c0c0c0c-0000-7000-8000-000000000001.jsonl";

// ================================================================================================
// A1 — M4's anchors, turns, every native file
// ================================================================================================

#[test]
fn a1_m4_anchors_read_exact_and_duration_is_not_model_time() {
    // The lossy sample's three records, its collapsed redacted ids, parent ids and outer stamps
    // replaced by distinct constructed ones (M5: redaction made them equal); every number and every
    // type kept — the outer stamps strings, the inner `timestamp` and `completedAt` numbers.
    let sample = fs::read_to_string(fixtures().join("m4-excerpt.jsonl")).must();
    let mut body = constructed_head(CONSTRUCTED, None);
    for (index, line) in sample.lines().enumerate() {
        let line = line
            .replacen(
                "\"id\": \"<redacted 8 chars>\"",
                &format!("\"id\": \"0000000{index}\""),
                1,
            )
            .replacen(
                "\"parentId\": \"<redacted 8 chars>\"",
                &format!("\"parentId\": \"1000000{index}\""),
                1,
            )
            .replace(
                "\"timestamp\": \"<redacted 24 chars>\"",
                &format!("\"timestamp\": \"2026-02-01T00:00:0{index}.000Z\""),
            );
        body.push_str(&line);
        body.push('\n');
    }
    let agent = Agent::new();
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    let mut reader = agent.reader();
    let reading = complete(&mut reader, CONSTRUCTED);
    let f = &reading.facts;
    assert_eq!(
        f.context_used.fact,
        Fact::Exact(Tokens::new(22_341)),
        "M4 context input"
    );
    assert_eq!(f.output.fact, Fact::Exact(Tokens::new(144)), "M4 output");
    assert_eq!(
        usd_text(&f.cost.fact).as_deref(),
        Some("0.075668"),
        "M4 native cost"
    );
    assert_eq!(f.cost.source, FactSource::Transcript);
    assert_eq!(f.tool_calls.fact, Fact::Exact(1));
    // M4's `duration` (3266.990708991885 ms) is the request's interval from its own `timestamp`
    // (amendment C, Rule Mm): the model's wall and busy, exact, to the recorded digits.
    let timed = timing(&reading);
    assert_eq!(
        timed.model.busy.fact,
        Fact::Exact(Span::from_native(3_266.990_708_991_885).must())
    );
    assert_oracle(&reading, &oracle(body.as_bytes()), "M4 excerpt");
}

#[test]
fn a1_turns_are_human_prompts_never_tool_results_or_agent_tasks() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    let mut reader = agent.reader();
    let reading = complete(&mut reader, O1);
    // O1 holds 583 tool results and six human prompts.
    assert_eq!(reading.facts.turns.fact, Fact::Exact(6));
    assert_eq!(reading.facts.tool_calls.fact, Fact::Exact(583));

    // Constructed: an agent's task in the main file is not a turn; a prompt without attribution is
    // a shape this reader does not know.
    let mut body = constructed_head(CONSTRUCTED, None);
    body.push_str(&constructed_prompt(
        "a0000001",
        "00000000",
        "2026-02-01T00:00:01.000Z",
        Some("user"),
    ));
    body.push_str(&constructed_prompt(
        "a0000002",
        "a0000001",
        "2026-02-01T00:00:02.000Z",
        Some("agent"),
    ));
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    assert_eq!(
        complete(&mut reader, CONSTRUCTED).facts.turns.fact,
        Fact::Exact(1)
    );
    agent.append(
        S59,
        CONSTRUCTED_FILE,
        constructed_prompt("a0000003", "a0000002", "2026-02-01T00:00:03.000Z", None).as_bytes(),
    );
    assert_eq!(
        complete(&mut reader, CONSTRUCTED).facts.turns.fact,
        Fact::Unknown(Reason::UnsupportedFormat)
    );
}

/// A constructed main session for a native subagent file whose own main file the cut does not hold.
fn subagent_layout(agent: &Agent, slug: &str, folder: &str, subagent: &str) -> (String, Vec<u8>) {
    let id = folder.split_once('_').must().1.to_owned();
    let mut main = constructed_head(&id, None);
    main.push_str(&constructed_prompt(
        "b0000001",
        "00000000",
        "2026-02-01T00:00:01.000Z",
        Some("user"),
    ));
    agent.write(slug, &format!("{folder}.jsonl"), main.as_bytes());
    let bytes = native(&format!("{slug}/{folder}/{subagent}"));
    agent.write(slug, &format!("{folder}/{subagent}"), &bytes);
    (id, main.into_bytes())
}

#[test]
fn a1_every_native_session_matches_the_oracle() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    agent.write(S59, O3_FILE, &o3());
    let mut reader = agent.reader();
    for (id, bytes) in [(O1, o1()), (O3, o3())] {
        let reading = complete(&mut reader, id);
        assert_oracle(&reading, &oracle(&bytes), id);
        assert_eq!(reading.facts.turns.source, FactSource::Transcript);
    }
    // O4 (nested two folders deep), O5, O6, O7: each a subagent of a Session whose main file is
    // constructed here; the subagent's spend, tokens and tools are the Session's, never its turns.
    for (slug, folder, subagent) in [
        (
            S4B,
            "2026-01-14T14-38-04-414Z_019bbcf1-3a7e-7f99-a120-68f92126fb4c",
            "Agent1a1788/Agent1a1788.Agent469577.jsonl",
        ),
        (
            S4B,
            "2026-01-26T00-36-55-779Z_019bf7bb-7363-7bdd-bdd8-6f89f3d8bce1",
            "Agent2beead.jsonl",
        ),
        (
            S4B,
            "2026-01-19T03-10-09-264Z_019bd43b-3770-79f6-b518-22f06329ff36",
            "Agent836604.jsonl",
        ),
        (
            S59,
            "2026-02-03T22-20-41-072Z_019c2597-f2f0-7da5-9e69-a96d5525d8f5",
            "Agent0e8b23.jsonl",
        ),
    ] {
        let (id, main) = subagent_layout(&agent, slug, folder, subagent);
        let sub = native(&format!("{slug}/{folder}/{subagent}"));
        let expected = omp_oracle::expect(&Sources {
            main: &main,
            subagents: vec![&sub],
            ancestor: Ancestor::None,
        })
        .must();
        let reading = complete(&mut reader, &id);
        assert_oracle(&reading, &expected, subagent);
        assert_eq!(
            reading.facts.turns.fact,
            Fact::Exact(1),
            "{subagent}: the main prompt only"
        );
        assert_eq!(
            reading.facts.cost.source,
            FactSource::TranscriptAndSubagents,
            "{subagent}"
        );
        assert_eq!(
            reading.coverage.files, 2,
            "{subagent}: the main file and the subagent file"
        );
    }
}

// ================================================================================================
// A1 — ownership (Rule Mo)
// ================================================================================================

#[test]
fn a1_a_fork_reads_only_its_own_work() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    agent.write(S59, O2_FILE, &o2());
    let mut reader = agent.reader();
    let reading = complete(&mut reader, O2);
    let (parent, fork) = (o1(), o2());
    let expected = omp_oracle::expect(&Sources {
        main: &fork,
        subagents: Vec::new(),
        ancestor: Ancestor::Files(vec![&parent]),
    })
    .must();
    assert_oracle(&reading, &expected, "O2, its parent O1 read");
    let f = &reading.facts;
    assert_eq!(
        f.turns.fact,
        Fact::Exact(1),
        "one own human prompt (line 1699)"
    );
    assert_eq!(f.tool_calls.fact, Fact::Exact(32));
    assert_eq!(f.input.fact, Fact::Exact(Tokens::new(56)));
    assert_eq!(
        usd_text(&f.cost.fact).as_deref(),
        Some("7.01252480000000018")
    );
    assert_eq!(f.ownership_miss, None);
    // The conversation is the fork's whole active conversation: the latest request's context.
    assert_eq!(f.context_used.fact, Fact::Exact(Tokens::new(517_782)));
    // Negative control: the copies counted as the fork's own (no ancestor) disagree.
    let naive = oracle(&fork);
    assert_eq!(naive.turns, Count::Known(7));
    assert_ne!(f.turns.fact, Fact::Exact(7));
    assert_eq!(
        reading.coverage.files, 2,
        "the fork's file and its parent's"
    );
    // The parent's own reading is untouched by its fork.
    assert_oracle(
        &complete(&mut reader, O1),
        &oracle(&parent),
        "O1 beside its fork",
    );
}

#[test]
fn a1_a_fork_whose_parent_cannot_be_read_reads_its_owned_facts_unknown() {
    let fork = o2();
    let fork_oracle = |main: &[u8], ancestor: Ancestor<'static>| {
        omp_oracle::expect(&Sources {
            main,
            subagents: Vec::new(),
            ancestor,
        })
        .must()
    };
    // Gone: the parent's file is not there.
    let agent = Agent::new();
    agent.write(S59, O2_FILE, &fork);
    let mut reader = agent.reader();
    let gone = complete(&mut reader, O2);
    assert_oracle(&gone, &fork_oracle(&fork, Ancestor::Gone), "a gone parent");
    let f = &gone.facts;
    assert_eq!(
        f.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    for (label, fact) in [
        ("turns", f.turns.fact.clone().map(Tokens::new)),
        ("tool calls", f.tool_calls.fact.clone().map(Tokens::new)),
        ("input", f.input.fact.clone()),
        ("output", f.output.fact.clone()),
    ] {
        assert_eq!(fact, Fact::Unknown(Reason::NotRecorded), "gone: {label}");
    }
    assert_eq!(f.cost.fact, Fact::Unknown(Reason::NotRecorded));
    let timed = timing(&gone);
    assert_eq!(timed.tool.busy.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(timed.model.busy.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(timed.turn.wall.fact, Fact::Unknown(Reason::NotRecorded));
    // The active conversation still reads.
    assert_eq!(f.context_used.fact, Fact::Exact(Tokens::new(517_782)));
    assert!(matches!(f.model.fact, Fact::Exact(_)));

    // Unreadable: the parent's file is there and cannot be read whole (a line that is not JSON).
    agent.write(S59, O1_FILE, b"not json\n");
    reader.forget(&SessionId::new(O2.to_owned()));
    let unreadable = complete(&mut reader, O2);
    assert_oracle(
        &unreadable,
        &fork_oracle(&fork, Ancestor::Unreadable),
        "an unreadable parent",
    );
    assert_eq!(
        unreadable.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Unreadable))
    );
    assert_eq!(
        unreadable.facts.cost.fact,
        Fact::Unknown(Reason::UnreadableSource)
    );
    assert_eq!(
        unreadable.facts.turns.fact,
        Fact::Unknown(Reason::UnreadableSource)
    );

    // Outside: the header names a parent by a path outside the sessions root (constructed: the
    // header's `parentSession` value only).
    let text = String::from_utf8(fork).must();
    let outside = text.replacen(
        &format!("\"parentSession\":\"{O1}\""),
        "\"parentSession\":\"/elsewhere/sessions/x/2026-01-25T09-44-04-755Z_x.jsonl\"",
        1,
    );
    assert_ne!(outside, text, "the fixture's header names its parent by id");
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    agent.write(S59, O2_FILE, outside.as_bytes());
    let mut reader = agent.reader();
    let reading = complete(&mut reader, O2);
    assert_eq!(
        reading.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Outside))
    );
    assert_oracle(
        &reading,
        &fork_oracle(outside.as_bytes(), Ancestor::Outside),
        "a parent outside the sessions root",
    );
}

/// A constructed prompt record with its identity removed (omp writes one; a copy of it in a fork
/// could not be told from the fork's own prompt).
fn keyless_prompt(at: &str) -> String {
    let line = constructed_prompt("c0000001", "c0000000", at, Some("user"));
    let mut value: serde_json::Value = serde_json::from_str(line.trim_end()).must();
    value.as_object_mut().must().remove("id");
    format!("{value}\n")
}

const PARENT: &str = "0c0c0c0c-0000-7000-8000-000000000002";
const PARENT_FILE: &str = "2026-02-01T00-00-00-000Z_0c0c0c0c-0000-7000-8000-000000000002.jsonl";

#[test]
fn a1_an_ancestor_that_holds_an_identity_poor_record_decides_no_ownership() {
    let fork_body = {
        let mut body = constructed_head(CONSTRUCTED, Some(PARENT));
        body.push_str(&constructed_prompt(
            "f0000001",
            "f0000000",
            "2026-02-01T00:00:03.000Z",
            Some("user"),
        ));
        body
    };
    let read = |parent_prompt: &str| {
        let mut parent = constructed_head(PARENT, None);
        parent.push_str(parent_prompt);
        let agent = Agent::new();
        agent.write(S59, PARENT_FILE, parent.as_bytes());
        agent.write(S59, CONSTRUCTED_FILE, fork_body.as_bytes());
        let reading = complete(&mut agent.reader(), CONSTRUCTED);
        let expected = omp_oracle::expect(&Sources {
            main: fork_body.as_bytes(),
            subagents: Vec::new(),
            ancestor: Ancestor::Files(vec![parent.as_bytes()]),
        })
        .must();
        assert_oracle(&reading, &expected, "a fork beside its constructed parent");
        (reading, expected)
    };

    // The parent's only prompt has no identity: the fork's prompt may be a copy of it.
    let (reading, expected) = read(&keyless_prompt("2026-02-01T00:00:01.000Z"));
    assert_eq!(
        reading.facts.turns.fact,
        Fact::Unknown(Reason::NotRecorded),
        "never an exact count beside a parent whose records cannot be told from copies"
    );
    assert_eq!(
        reading.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::NoIdentity))
    );
    assert_eq!(expected.turns, Count::Unknown(omp_oracle::NOT_RECORDED));
    assert_eq!(expected.ownership, Some(omp_oracle::NOT_RECORDED));

    // The control: the same parent prompt with an identity decides it — the fork's prompt is its own.
    let (reading, expected) = read(&constructed_prompt(
        "c0000001",
        "c0000000",
        "2026-02-01T00:00:01.000Z",
        Some("user"),
    ));
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
    assert_eq!(reading.facts.ownership_miss, None);
    assert_eq!(expected.turns, Count::Known(1));
}

/// The header's one consumed field (Rule Mr): `parentSession` of the wrong type is `Malformed` at
/// line 2 in the main file and makes an ancestor unreadable, for the oracle as for the reader; the
/// title slot (line 1) is ignored whatever it holds. A numeric header is no "no ancestor".
#[test]
fn a1_a_wrong_typed_parent_session_is_malformed_and_the_title_slot_is_ignored() {
    let numeric = |session: &str| {
        constructed_head(session, None).replacen(
            "\"type\":\"session\"",
            "\"type\":\"session\",\"parentSession\":7",
            1,
        )
    };
    let body = numeric(CONSTRUCTED);
    assert!(
        body.contains("\"parentSession\":7"),
        "the header is laid out"
    );
    let agent = Agent::new();
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    match read_through(&mut agent.reader(), CONSTRUCTED, u64::MAX) {
        Err(LedgerReadError::Malformed { line }) => assert_eq!(line, 2),
        other => panic!("a numeric parentSession is Malformed at line 2, found {other:?}"),
    }
    assert_eq!(
        omp_oracle::expect(&Sources {
            main: body.as_bytes(),
            subagents: Vec::new(),
            ancestor: Ancestor::None,
        })
        .err(),
        Some(omp_oracle::MalformedAt(2)),
        "the oracle refuses the same header, independently"
    );

    // An ancestor whose header has the wrong type cannot be read: ownership is unknown.
    let parent = numeric(PARENT);
    let fork = {
        let mut body = constructed_head(CONSTRUCTED, Some(PARENT));
        body.push_str(&constructed_prompt(
            "f0000001",
            "f0000000",
            "2026-02-01T00:00:03.000Z",
            Some("user"),
        ));
        body
    };
    let agent = Agent::new();
    agent.write(S59, PARENT_FILE, parent.as_bytes());
    agent.write(S59, CONSTRUCTED_FILE, fork.as_bytes());
    let reading = complete(&mut agent.reader(), CONSTRUCTED);
    let expected = omp_oracle::expect(&Sources {
        main: fork.as_bytes(),
        subagents: Vec::new(),
        ancestor: Ancestor::Files(vec![parent.as_bytes()]),
    })
    .must();
    assert_eq!(expected.ownership, Some(omp_oracle::UNREADABLE));
    assert_oracle(
        &reading,
        &expected,
        "a fork beside a parent with a numeric header",
    );

    // The controls: a null `parentSession` is no ancestor, and a title slot of any shape is ignored.
    let ignored = constructed_head(CONSTRUCTED, None)
        .replacen("\"type\":\"title\"", "\"type\":5", 1)
        .replacen(
            "\"type\":\"session\"",
            "\"type\":\"session\",\"parentSession\":null",
            1,
        );
    assert!(ignored.contains("\"type\":5"), "the title slot is laid out");
    let agent = Agent::new();
    agent.write(S59, CONSTRUCTED_FILE, ignored.as_bytes());
    assert_oracle(
        &complete(&mut agent.reader(), CONSTRUCTED),
        &oracle(ignored.as_bytes()),
        "a null parentSession and an odd title slot",
    );
}

#[test]
fn a1_a_message_with_no_structure_is_never_evidence_for_an_exact_zero() {
    let head = constructed_head(CONSTRUCTED, None);
    let request = |content: Option<serde_json::Value>| {
        let mut value: serde_json::Value = serde_json::from_str(
            constructed_request(
                "d0000002",
                "d0000001",
                "2026-02-01T00:00:02.000Z",
                "anthropic",
                "claude-opus-5-5",
                &usage(10, 2, 0, 0, 0.5),
            )
            .trim_end(),
        )
        .must();
        match content {
            Some(content) => value["message"]["content"] = content,
            None => {
                value["message"].as_object_mut().must().remove("content");
            }
        }
        format!("{value}\n")
    };
    let record = |message: Option<serde_json::Value>| {
        let mut value = serde_json::json!({"type": "message", "id": "d0000002", "parentId":
            "d0000001", "timestamp": "2026-02-01T00:00:02.000Z"});
        if let Some(message) = message {
            value["message"] = message;
        }
        format!("{value}\n")
    };
    let read = |body: &str| {
        let bytes = format!("{head}{body}");
        let agent = Agent::new();
        agent.write(S59, CONSTRUCTED_FILE, bytes.as_bytes());
        let reading = complete(&mut agent.reader(), CONSTRUCTED);
        let expected = oracle(bytes.as_bytes());
        assert_oracle(&reading, &expected, "a constructed Session");
        (reading, expected)
    };
    let nothing = Reason::NotRecorded;

    // No `message` object, and a `message` object with no `role`: what the record was is not
    // recorded, so nothing it might have been is counted as zero.
    for (what, body) in [
        ("no message object", record(None)),
        ("no role", record(Some(serde_json::json!({"content": []})))),
    ] {
        let (reading, expected) = read(&body);
        let f = &reading.facts;
        assert_eq!(f.turns.fact, Fact::Unknown(nothing), "{what}: turns");
        assert_eq!(
            f.tool_calls.fact,
            Fact::Unknown(nothing),
            "{what}: tool calls"
        );
        assert_eq!(f.input.fact, Fact::Unknown(nothing), "{what}: input");
        assert_eq!(f.cost.fact, Fact::Unknown(nothing), "{what}: cost");
        // An unclassified record is neither a request nor a tool execution: the request and tool
        // stats are the oracle's over the same bytes (`assert_oracle` in `read`).
        assert_eq!(expected.turns, Count::Unknown(omp_oracle::NOT_RECORDED));
        assert_eq!(
            expected.tool_calls,
            Count::Unknown(omp_oracle::NOT_RECORDED)
        );
        assert_eq!(expected.input, Count::Unknown(omp_oracle::NOT_RECORDED));
        assert_eq!(expected.cost, Amount::Unknown(omp_oracle::NOT_RECORDED));
    }

    // An assistant message with no `content` says nothing of its tool calls; its usage is read.
    let (reading, expected) = read(&request(None));
    assert_eq!(reading.facts.tool_calls.fact, Fact::Unknown(nothing));
    assert_eq!(reading.facts.input.fact, Fact::Exact(Tokens::new(10)));
    assert_eq!(
        expected.tool_calls,
        Count::Unknown(omp_oracle::NOT_RECORDED)
    );
    assert_eq!(expected.input, Count::Known(10));

    // The control: `content: []` is a recorded absence of tool calls — a real zero.
    let (reading, expected) = read(&request(Some(serde_json::json!([]))));
    assert_eq!(reading.facts.tool_calls.fact, Fact::Exact(0));
    assert_eq!(expected.tool_calls, Count::Known(0));
}

// ================================================================================================
// A1 — compaction, model switch, missing end, duplicates, header rewrite, zero vs missing
// ================================================================================================

#[test]
fn a1_a_compaction_leaves_no_current_context_until_a_new_request() {
    let full = o1();
    let agent = Agent::new();
    // Through the compaction (574) and its custom message (575): no request after it yet.
    let head = first_lines(&full, 576);
    agent.write(S59, O1_FILE, &head);
    let mut reader = agent.reader();
    let compacted = complete(&mut reader, O1);
    assert_eq!(
        compacted.facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert!(
        matches!(compacted.facts.model.fact, Fact::Exact(_)),
        "the model stays known"
    );
    assert_oracle(&compacted, &oracle(&head), "O1 through its compaction");
    // The first request after it (577) is fresh evidence.
    agent.append(
        S59,
        O1_FILE,
        &full[head.len()..first_lines(&full, 577).len()],
    );
    let fresh = complete(&mut reader, O1);
    assert!(matches!(fresh.facts.context_used.fact, Fact::Exact(_)));
    assert_oracle(
        &fresh,
        &oracle(&first_lines(&full, 577)),
        "O1 after its compaction",
    );
}

#[test]
fn a1_a_model_switch_invalidates_the_context_until_a_request_on_the_new_model() {
    let agent = Agent::new();
    // O3: model_change 3 and 5, one errored request (no completed one): no context; the model and
    // its window are the request's own; the recorded zero cost stays 0.
    agent.write(S59, O3_FILE, &o3());
    let mut reader = agent.reader();
    let zero = complete(&mut reader, O3);
    assert_eq!(
        zero.facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(
        zero.facts.model.fact,
        Fact::Exact(ModelName {
            provider: Some("openai-codex".to_owned()),
            model: "gpt-5.6-sol".to_owned(),
        })
    );
    assert_eq!(zero.facts.window.fact, Fact::Exact(Tokens::new(1_000_000)));
    assert_eq!(zero.facts.window.source, FactSource::OmpModelCache);

    // Constructed: O1, then a model change to the custom `local/LOCAL`, then a request on it.
    let full = o1();
    agent.write(S59, O1_FILE, &full);
    let before = complete(&mut reader, O1);
    assert_eq!(before.facts.window.source, FactSource::OmpModelCache);
    let change = format!(
        "{}\n",
        serde_json::json!({"type": "model_change", "id": "c0000001", "parentId": "cfaf1358",
            "timestamp": "2026-01-26T00:00:00.000Z", "model": "local/LOCAL", "role": "default"})
    );
    agent.append(S59, O1_FILE, change.as_bytes());
    let switched = complete(&mut reader, O1);
    assert_eq!(
        switched.facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    let request = constructed_request(
        "c0000002",
        "c0000001",
        "2026-01-26T00:00:01.000Z",
        "local",
        "LOCAL",
        &usage(100, 5, 0, 0, 0.0),
    );
    agent.append(S59, O1_FILE, request.as_bytes());
    let fresh = complete(&mut reader, O1);
    assert_eq!(fresh.facts.context_used.fact, Fact::Exact(Tokens::new(100)));
    assert_eq!(
        fresh.facts.model.fact,
        Fact::Exact(ModelName {
            provider: Some("local".to_owned()),
            model: "LOCAL".to_owned(),
        })
    );
    assert_eq!(fresh.facts.window.fact, Fact::Exact(Tokens::new(262_144)));
    assert_eq!(fresh.facts.window.source, FactSource::OmpModelsFile);
    let mut grown = full;
    grown.extend_from_slice(change.as_bytes());
    grown.extend_from_slice(request.as_bytes());
    assert_oracle(&fresh, &oracle(&grown), "O1 switched to local/LOCAL");
}

#[test]
fn a1_a_missing_end_reads_complete_lines_only() {
    let full = o1();
    let agent = Agent::new();
    // The Session before its exit record (1487), its last line cut in the middle.
    let head = first_lines(&full, 1486);
    let next = first_lines(&full, 1487);
    let mut partial = head.clone();
    partial.extend_from_slice(&next[head.len()..head.len() + 40]);
    agent.write(S59, O1_FILE, &partial);
    let mut reader = agent.reader();
    let reading = complete(&mut reader, O1);
    assert_oracle(
        &reading,
        &oracle(&head),
        "O1 without its end, a partial line",
    );
    agent.append(S59, O1_FILE, &full[partial.len()..]);
    assert_oracle(&complete(&mut reader, O1), &oracle(&full), "O1 completed");
}

#[test]
fn a1_a_duplicate_record_counts_once_and_a_conflicting_one_is_malformed() {
    let full = o1();
    let lines: Vec<&[u8]> = full.split_inclusive(|b| *b == b'\n').collect();
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &full);
    let mut reader = agent.reader();
    let before = complete(&mut reader, O1);
    // Line 8 (an assistant request with a tool call), appended again byte for byte.
    agent.append(S59, O1_FILE, lines[7]);
    let again = complete(&mut reader, O1);
    assert_eq!(
        again.facts.output.fact, before.facts.output.fact,
        "counted once"
    );
    assert_eq!(
        again.facts.cost.fact, before.facts.cost.fact,
        "counted once"
    );
    assert_eq!(again.facts.tool_calls.fact, before.facts.tool_calls.fact);
    // The same identity with other bytes: which one is right is never guessed.
    let conflicting =
        String::from_utf8(lines[7].to_vec())
            .must()
            .replacen("\"output\":280", "\"output\":281", 1);
    agent.append(S59, O1_FILE, conflicting.as_bytes());
    match read_through(&mut reader, O1, u64::MAX) {
        Err(LedgerReadError::Malformed { line }) => assert_eq!(line, lines.len() as u64 + 2),
        other => panic!("a conflicting duplicate is Malformed at its line, found {other:?}"),
    }
}

#[test]
fn a1_a_header_rewrite_keeps_every_fact_and_its_generation() {
    // EDITED (Arc 20 slice 4, carry-over 2, ADR-0050): was `…_and_is_a_new_generation` —
    // omp's prefix was proved whole until L3.5. omp is proved now, and line 1 is outside the last
    // 4 KiB of O1: the title-slot rewrite is the accepted residual. Same facts, same generation.
    let full = o1();
    let agent = Agent::new();
    let path = agent.write(S59, O1_FILE, &full);
    let mut reader = agent.reader();
    let before = complete(&mut reader, O1);
    // omp rewrites its title slot (line 1) in place, same length (omp.rs's rule 2).
    let title = String::from_utf8(first_lines(&full, 1)).must();
    let renamed = title.replacen("<title 2>", "<title 9>", 1);
    assert_eq!(renamed.len(), title.len());
    assert_ne!(renamed, title);
    assert!(
        title.len() + 4096 < full.len(),
        "the fixture's line 1 lies outside the last 4 KiB"
    );
    let mut file = fs::OpenOptions::new().write(true).open(&path).must();
    file.seek(SeekFrom::Start(0)).must();
    file.write_all(renamed.as_bytes()).must();
    drop(file);
    let after = complete(&mut reader, O1);
    assert_eq!(after.facts, before.facts, "a title is not a ledger fact");
    assert_eq!(
        after.generation, before.generation,
        "omp is proved (L3.5): a rewrite outside the tail is the residual, not a rebuild"
    );
}

#[test]
fn a1_native_zero_and_missing_cost_are_distinct() {
    let agent = Agent::new();
    agent.write(S59, O3_FILE, &o3());
    let mut reader = agent.reader();
    let zero = complete(&mut reader, O3);
    assert_eq!(
        usd_text(&zero.facts.cost.fact).as_deref(),
        Some("0"),
        "a recorded zero is 0"
    );
    assert_eq!(zero.facts.input.fact, Fact::Exact(Tokens::new(0)));

    // Constructed: one request whose usage records no cost, then one whose total is a string.
    let mut body = constructed_head(CONSTRUCTED, None);
    body.push_str(&constructed_prompt(
        "d0000001",
        "00000000",
        "2026-02-01T00:00:01.000Z",
        Some("user"),
    ));
    let mut missing = usage(10, 1, 0, 0, 0.0);
    missing.as_object_mut().must().remove("cost");
    body.push_str(&constructed_request(
        "d0000002",
        "d0000001",
        "2026-02-01T00:00:02.000Z",
        "anthropic",
        "claude-opus-5-5",
        &missing,
    ));
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    let unknown = complete(&mut reader, CONSTRUCTED);
    assert_eq!(unknown.facts.cost.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(unknown.facts.input.fact, Fact::Exact(Tokens::new(10)));
    let mut refused = usage(1, 1, 0, 0, 0.0);
    refused["cost"]["total"] = serde_json::Value::String("0.5".to_owned());
    agent.append(
        S59,
        CONSTRUCTED_FILE,
        constructed_request(
            "d0000003",
            "d0000002",
            "2026-02-01T00:00:03.000Z",
            "anthropic",
            "claude-opus-5-5",
            &refused,
        )
        .as_bytes(),
    );
    match read_through(&mut reader, CONSTRUCTED, u64::MAX) {
        Ok((reading, _)) => assert_eq!(
            reading.facts.cost.fact,
            Fact::Unknown(Reason::MalformedRecord),
            "a cost total of the wrong type is never a number"
        ),
        Err(LedgerReadError::Malformed { line }) => assert_eq!(line, 5),
        Err(other) => panic!("a refused cost is malformed, found {other:?}"),
    }
}

/// A constructed completed request with `mutate` applied to its record.
fn mutated_request(mutate: &dyn Fn(&mut serde_json::Value)) -> String {
    let line = constructed_request(
        "d0000002",
        "d0000001",
        "2026-02-01T00:00:02.000Z",
        "anthropic",
        "claude-opus-5-5",
        &usage(10, 2, 0, 0, 0.5),
    );
    let mut value: serde_json::Value = serde_json::from_str(line.trim_end()).must();
    mutate(&mut value);
    format!("{value}\n")
}

/// Records each with one consumed field of the wrong JSON type, and what the wrong type is.
fn wrong_shaped_cases() -> Vec<(&'static str, String)> {
    vec![
        (
            "content is an object",
            mutated_request(&|v| v["message"]["content"] = serde_json::json!({})),
        ),
        (
            "content is a string",
            mutated_request(&|v| v["message"]["content"] = serde_json::json!("text")),
        ),
        (
            "a block's type is a number",
            mutated_request(&|v| v["message"]["content"] = serde_json::json!([{"type": 7}])),
        ),
        (
            "a block is not an object",
            mutated_request(&|v| v["message"]["content"] = serde_json::json!(["toolCall"])),
        ),
        (
            "a toolCall's id is a number",
            mutated_request(&|v| {
                v["message"]["content"] = serde_json::json!([{"type": "toolCall", "id": 5}]);
            }),
        ),
        (
            "the model is a number",
            mutated_request(&|v| v["message"]["model"] = serde_json::json!(5)),
        ),
        (
            "the stop reason is a number",
            mutated_request(&|v| v["message"]["stopReason"] = serde_json::json!(5)),
        ),
        (
            "usage is a string",
            mutated_request(&|v| v["message"]["usage"] = serde_json::json!("many")),
        ),
        (
            "usage.input is a string",
            mutated_request(&|v| v["message"]["usage"]["input"] = serde_json::json!("ten")),
        ),
        (
            "usage.cost is a number",
            mutated_request(&|v| v["message"]["usage"]["cost"] = serde_json::json!(5)),
        ),
        (
            "usage.cost.total is a string",
            mutated_request(&|v| v["message"]["usage"]["cost"]["total"] = serde_json::json!("0.5")),
        ),
        (
            "a model_usage record's usage.input is a string",
            format!(
                "{}\n",
                serde_json::json!({"type": "model_usage", "id": "d0000002", "parentId":
                    "d0000001", "timestamp": "2026-02-01T00:00:02.000Z", "usage":
                    {"input": "ten", "output": 1, "cacheRead": 0, "cacheWrite": 0}})
            ),
        ),
        (
            "a model_usage record's usage.cost.total is a string",
            format!(
                "{}\n",
                serde_json::json!({"type": "model_usage", "id": "d0000002", "parentId":
                    "d0000001", "timestamp": "2026-02-01T00:00:02.000Z", "usage":
                    {"input": 1, "output": 1, "cacheRead": 0, "cacheWrite": 0,
                     "cost": {"total": "0.5"}}})
            ),
        ),
        ("a prompt's attribution is a number", {
            let line = constructed_prompt("d0000002", "d0000001", "2026-02-01T00:00:02.000Z", None);
            let mut value: serde_json::Value = serde_json::from_str(line.trim_end()).must();
            value["message"]["attribution"] = serde_json::json!(7);
            format!("{value}\n")
        }),
        (
            "a model change's model is a number",
            format!(
                "{}\n",
                serde_json::json!({"type": "model_change", "id": "d0000002", "parentId":
                    "d0000001", "timestamp": "2026-02-01T00:00:02.000Z", "model": 5})
            ),
        ),
    ]
}

/// Rules Op and St (ADR-0049): a consumed field of the wrong JSON type, or a container of
/// the wrong type, is `Malformed` at its line — never a skipped field and so never an exact zero.
/// The class (round-1 F-2/F-4): a *wrong-shaped* content is not an *empty* one; the same input read
/// by the independent oracle is malformed too, so neither side agrees with a fabricated zero.
#[test]
fn a1_a_wrong_shaped_consumed_field_is_malformed_never_an_exact_zero() {
    let cases = wrong_shaped_cases();
    for (what, record) in cases {
        let agent = Agent::new();
        let mut body = constructed_head(CONSTRUCTED, None);
        body.push_str(&record);
        agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
        match read_through(&mut agent.reader(), CONSTRUCTED, u64::MAX) {
            Err(LedgerReadError::Malformed { line }) => {
                assert_eq!(line, 3, "{what}: the line of the record");
            }
            other => panic!("{what}: a wrong-shaped field is Malformed at line 3, found {other:?}"),
        }
        assert_eq!(
            omp_oracle::expect(&Sources {
                main: body.as_bytes(),
                subagents: Vec::new(),
                ancestor: Ancestor::None,
            })
            .err(),
            Some(omp_oracle::MalformedAt(3)),
            "{what}: the oracle refuses the same shape, independently"
        );
    }
    // The control: the same request with a well-shaped content is a reading both sides agree on.
    let agent = Agent::new();
    let mut body = constructed_head(CONSTRUCTED, None);
    body.push_str(&mutated_request(&|v| {
        v["message"]["content"] = serde_json::json!([{"type": "text", "text": "ok"}]);
    }));
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    assert_oracle(
        &complete(&mut agent.reader(), CONSTRUCTED),
        &oracle(body.as_bytes()),
        "a well-shaped request",
    );
}

// ================================================================================================
// A1 — windows (Rule Mw)
// ================================================================================================

fn window_of(agent: &Agent, session: &str) -> (Fact<Tokens>, FactSource, Option<WindowMiss>) {
    let mut reader = agent.reader();
    let reading = complete(&mut reader, session);
    (
        reading.facts.window.fact,
        reading.facts.window.source,
        reading.facts.window_miss,
    )
}

#[test]
fn a1_window_custom_over_cache_by_full_provider_and_model() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    // The cut: `anthropic/claude-opus-5-5` only in the cache.
    assert_eq!(
        window_of(&agent, O1),
        (
            Fact::Exact(Tokens::new(1_000_000)),
            FactSource::OmpModelCache,
            None
        )
    );
    // Constructed: the custom file gives the same provider/model another window; it wins. A model of
    // the same id under another provider gives nothing.
    fs::write(
        agent.root.join("models.yml"),
        "# constructed\nproviders:\n  other:\n    models:\n      - id: claude-opus-5-5\n        contextWindow: 7\n  anthropic:\n    models:\n      - id: claude-opus-5-5\n        contextWindow: 500000\n",
    )
    .must();
    assert_eq!(
        window_of(&agent, O1),
        (
            Fact::Exact(Tokens::new(500_000)),
            FactSource::OmpModelsFile,
            None
        )
    );
}

#[test]
fn a1_window_unmatched_is_unavailable_never_another_models() {
    let agent = Agent::new();
    // Constructed: a Session on O4's provider/model, which neither file lists.
    let mut body = constructed_head(CONSTRUCTED, None);
    body.push_str(&constructed_request(
        "e0000001",
        "00000000",
        "2026-02-01T00:00:01.000Z",
        "openrouter",
        "z-ai/glm-5.3-flash",
        &usage(1, 1, 0, 0, 0.0),
    ));
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    let (fact, _, miss) = window_of(&agent, CONSTRUCTED);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(miss, Some(WindowMiss::NoEntry));
}

#[test]
fn a1_window_malformed_yaml_is_unavailable_and_blocks_the_cache() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    let models = agent.root.join("models.yml");
    fs::write(&models, "providers: [unclosed\n").must();
    let (fact, _, miss) = window_of(&agent, O1);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(
        miss,
        Some(WindowMiss::ConfigMalformed(
            models.to_string_lossy().into_owned()
        ))
    );
    // A file that is not a regular file is unreadable, never skipped.
    fs::remove_file(&models).must();
    fs::create_dir(&models).must();
    let (fact, _, miss) = window_of(&agent, O1);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(
        miss,
        Some(WindowMiss::ConfigUnreadable(
            models.to_string_lossy().into_owned()
        ))
    );
}

#[test]
fn a1_window_the_newest_cache_row_decides_and_ties_that_disagree_or_no_cache_are_unavailable() {
    let agent = Agent::new();
    agent.write(S59, O3_FILE, &o3());
    // Constructed with a real SQLite writer on this test's own copy: the older versioned
    // openai-codex row gives gpt-5.6-sol another window.
    let db = agent.root.join("models.db");
    let conn = rusqlite::Connection::open(&db).must();
    let models: String = conn
        .query_row(
            "SELECT models FROM model_cache WHERE provider_id = 'openai-codex:0.155.1'",
            [],
            |row| row.get(0),
        )
        .must();
    let mut parsed: serde_json::Value = serde_json::from_str(&models).must();
    let mut changed = false;
    for model in parsed.as_array_mut().must() {
        if model["id"] == "gpt-5.6-sol" {
            model["contextWindow"] = serde_json::json!(272_000);
            changed = true;
        }
    }
    assert!(changed, "the cut's older row lists gpt-5.6-sol");
    conn.execute(
        "UPDATE model_cache SET models = ?1 WHERE provider_id = 'openai-codex:0.155.1'",
        [parsed.to_string()],
    )
    .must();
    // ADR-0049 (amended 2026-12-06): the newest row decides; the older one is only a note.
    let reading = complete(&mut agent.reader(), O3);
    assert_eq!(
        reading.facts.window.fact,
        Fact::Exact(Tokens::new(1_000_000))
    );
    assert_eq!(reading.facts.window_miss, None);
    assert_eq!(
        reading.facts.window_note,
        Some(WindowNote::OlderCacheRowsDiffer { rows: 1 })
    );
    // Two rows stamped alike are neither older: they must agree, and these do not.
    conn.execute(
        "UPDATE model_cache SET updated_at = (SELECT updated_at FROM model_cache \
         WHERE provider_id = 'openai-codex:0.159.0') WHERE provider_id = 'openai-codex:0.155.1'",
        [],
    )
    .must();
    drop(conn);
    let (fact, _, miss) = window_of(&agent, O3);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(
        miss,
        Some(WindowMiss::CatalogDisagrees(
            db.to_string_lossy().into_owned()
        ))
    );

    fs::remove_file(&db).must();
    let (fact, _, miss) = window_of(&agent, O3);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(
        miss,
        Some(WindowMiss::CatalogAbsent(db.to_string_lossy().into_owned()))
    );
}

#[test]
fn a1_reading_writes_nothing_of_omps() {
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &o1());
    agent.write(S59, O2_FILE, &o2());
    let snapshot = |root: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).must() {
                let path = entry.must().path();
                if path.is_dir() {
                    stack.push(path);
                } else if !path.to_string_lossy().ends_with("-shm") {
                    out.push((path.clone(), fs::read(&path).must()));
                }
            }
        }
        out.sort();
        out
    };
    let before = snapshot(&agent.root);
    let mut reader = agent.reader();
    complete(&mut reader, O1);
    complete(&mut reader, O2);
    assert_eq!(
        snapshot(&agent.root),
        before,
        "no session file, models file or cache byte changed"
    );
    assert_eq!(reader.harness(), HarnessKind::Omp);
}

// ================================================================================================
// A1 — the sabotage survivors of the review (Rule Mc, Rule Mo, Rule Mw, the read-only boundary)
// ================================================================================================

/// A constructed Session of one human prompt and one `provider/model` request that ended with
/// `stop_reason`, usage 20 input, 1 output, 3 cache read, 4 cache write (context 27).
fn one_request_body(stop_reason: &str) -> String {
    let mut body = constructed_head(CONSTRUCTED, None);
    body.push_str(&constructed_prompt(
        "a0000001",
        "00000000",
        "2026-02-01T00:00:01.000Z",
        Some("user"),
    ));
    let request = constructed_request(
        "a0000002",
        "a0000001",
        "2026-02-01T00:00:02.000Z",
        "p",
        "m",
        &usage(20, 1, 3, 4, 0.0),
    );
    let ended = request.replace(
        "\"stopReason\":\"stop\"",
        &format!("\"stopReason\":\"{stop_reason}\""),
    );
    assert!(
        stop_reason == "stop" || ended != request,
        "the constructed request names its stop reason"
    );
    body.push_str(&ended);
    body
}

fn model_change(id: &str, parent: &str, to: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type": "model_change", "id": id, "parentId": parent,
            "timestamp": "2026-02-01T00:00:03.000Z", "model": to, "role": "default"})
    )
}

#[test]
fn a1_length_is_a_completed_request() {
    // Rule Mc: a request that ended on the length limit completed; its usage is the context. Any
    // other ending but `stop` and `toolUse` (an error, an abort) is not a completed request.
    let context = |stop_reason: &str| {
        let body = one_request_body(stop_reason);
        let agent = Agent::new();
        agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
        let reading = complete(&mut agent.reader(), CONSTRUCTED);
        assert_oracle(&reading, &oracle(body.as_bytes()), stop_reason);
        reading
    };
    for completed in ["stop", "toolUse", "length"] {
        let reading = context(completed);
        assert_eq!(
            reading.facts.context_used.fact,
            Fact::Exact(Tokens::new(27)),
            "{completed}: input 20 + cache read 3 + cache write 4"
        );
        assert_eq!(
            reading.facts.model.fact,
            Fact::Exact(ModelName {
                provider: Some("p".to_owned()),
                model: "m".to_owned(),
            }),
            "{completed}: the request's model"
        );
    }
    assert_eq!(
        context("error").facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded),
        "an errored request is not a completed one"
    );
}

#[test]
fn a1_a_same_model_change_preserves_context() {
    // Rule Mc: only a change to a model other than the latest completed request's invalidates the
    // context; naming the same `provider/model` changes nothing.
    let body = one_request_body("stop");
    let agent = Agent::new();
    agent.write(S59, CONSTRUCTED_FILE, body.as_bytes());
    let mut reader = agent.reader();
    assert_eq!(
        complete(&mut reader, CONSTRUCTED).facts.context_used.fact,
        Fact::Exact(Tokens::new(27))
    );
    let same = model_change("a0000003", "a0000002", "p/m");
    agent.append(S59, CONSTRUCTED_FILE, same.as_bytes());
    let after_same = complete(&mut reader, CONSTRUCTED);
    assert_eq!(
        after_same.facts.context_used.fact,
        Fact::Exact(Tokens::new(27)),
        "a change to the model already in use keeps the completed context"
    );
    assert_eq!(
        after_same.facts.model.fact,
        Fact::Exact(ModelName {
            provider: Some("p".to_owned()),
            model: "m".to_owned(),
        })
    );
    let mut grown = body.clone();
    grown.push_str(&same);
    assert_oracle(&after_same, &oracle(grown.as_bytes()), "same-model change");

    // omp 19.x names a model pinned to one upstream `provider/id@upstream` in its
    // `model_change`, while the request records only `provider` and `id`: still the same model.
    let pinned = model_change("a0000004", "a0000003", "p/m@cerebras");
    agent.append(S59, CONSTRUCTED_FILE, pinned.as_bytes());
    let after_pinned = complete(&mut reader, CONSTRUCTED);
    assert_eq!(
        after_pinned.facts.context_used.fact,
        Fact::Exact(Tokens::new(27)),
        "an upstream pin on the model already in use keeps the completed context"
    );
    grown.push_str(&pinned);
    assert_oracle(
        &after_pinned,
        &oracle(grown.as_bytes()),
        "pinned same-model change",
    );

    // The control: a change to another model invalidates it until a request on the new one.
    let other = model_change("a0000005", "a0000004", "p/other");
    agent.append(S59, CONSTRUCTED_FILE, other.as_bytes());
    assert_eq!(
        complete(&mut reader, CONSTRUCTED).facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded),
        "a change to another model leaves no current context"
    );
}

/// A fork (naming `PARENT`) holding one prompt `fork_prompt`, beside a parent holding `parent_prompt`;
/// the reading and the oracle's expectation for the same two files.
fn fork_beside_parent(parent_prompt: &str, fork_prompt: &str) -> (LedgerReading, Expected) {
    let mut parent = constructed_head(PARENT, None);
    parent.push_str(parent_prompt);
    let mut fork = constructed_head(CONSTRUCTED, Some(PARENT));
    fork.push_str(fork_prompt);
    let agent = Agent::new();
    agent.write(S59, PARENT_FILE, parent.as_bytes());
    agent.write(S59, CONSTRUCTED_FILE, fork.as_bytes());
    let reading = complete(&mut agent.reader(), CONSTRUCTED);
    let expected = omp_oracle::expect(&Sources {
        main: fork.as_bytes(),
        subagents: Vec::new(),
        ancestor: Ancestor::Files(vec![parent.as_bytes()]),
    })
    .must();
    assert_oracle(&reading, &expected, "a fork beside its constructed parent");
    (reading, expected)
}

#[test]
fn a1_a_record_is_an_ancestor_copy_only_by_its_whole_identity() {
    // Rule Mo: a record is the ancestor's only when its `(id, parentId, timestamp)` is in the
    // ancestor's files. The same id under another parent, or at another time, is the fork's own.
    let at = "2026-02-01T00:00:01.000Z";
    let parent_prompt = constructed_prompt("00000001", "parent-a", at, Some("user"));

    // The control: the full identity is shared, so the fork has no turn of its own.
    let (copy, expected) = fork_beside_parent(&parent_prompt, &parent_prompt);
    assert_eq!(
        copy.facts.turns.fact,
        Fact::Exact(0),
        "a copy is the ancestor's"
    );
    assert_eq!(copy.facts.ownership_miss, None);
    assert_eq!(expected.turns, Count::Known(0));

    // A different parent id: not a copy.
    let (other_parent, expected) = fork_beside_parent(
        &parent_prompt,
        &constructed_prompt("00000001", "parent-b", at, Some("user")),
    );
    assert_eq!(
        other_parent.facts.turns.fact,
        Fact::Exact(1),
        "another parentId"
    );
    assert_eq!(other_parent.facts.ownership_miss, None);
    assert_eq!(expected.turns, Count::Known(1));

    // A different timestamp: not a copy.
    let (other_time, expected) = fork_beside_parent(
        &parent_prompt,
        &constructed_prompt(
            "00000001",
            "parent-a",
            "2026-02-01T00:00:02.000Z",
            Some("user"),
        ),
    );
    assert_eq!(
        other_time.facts.turns.fact,
        Fact::Exact(1),
        "another timestamp"
    );
    assert_eq!(other_time.facts.ownership_miss, None);
    assert_eq!(expected.turns, Count::Known(1));

    // A numeric stamp is a different raw value from the same instant written as a string.
    let numeric = {
        let mut value: serde_json::Value = serde_json::from_str(parent_prompt.trim_end()).must();
        value["timestamp"] = serde_json::json!(1_770_000_001_000_u64);
        format!("{value}\n")
    };
    let (numeric_stamp, expected) = fork_beside_parent(&parent_prompt, &numeric);
    assert_eq!(
        numeric_stamp.facts.turns.fact,
        Fact::Exact(1),
        "a numeric stamp"
    );
    assert_eq!(expected.turns, Count::Known(1));
}

/// The bytes of every file under `root`, in path order.
fn bytes_under(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).must() {
            let path = entry.must().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.push((path.clone(), fs::read(&path).must()));
            }
        }
    }
    out.sort();
    out
}

/// Replaces the agent dir's `models.db` with a cache whose one row `provider_id` holds `models`.
fn write_model_cache(agent: &Agent, provider_id: &str, models: &str) {
    let db = agent.root.join("models.db");
    let _ = fs::remove_file(&db);
    let conn = rusqlite::Connection::open(&db).must();
    conn.execute(
        "CREATE TABLE model_cache (provider_id TEXT PRIMARY KEY, updated_at INTEGER NOT NULL, \
         models TEXT)",
        [],
    )
    .must();
    conn.execute(
        "INSERT INTO model_cache VALUES (?1, 1, ?2)",
        [provider_id, models],
    )
    .must();
}

#[test]
fn a1_a_cached_model_declaring_another_provider_is_not_a_match() {
    // Rule Mw: the cache matches by full provider/model. A row under provider `p` whose entry for
    // `m` names provider `q` is not `p/m`'s.
    let agent = Agent::bare();
    agent.write(S59, CONSTRUCTED_FILE, one_request_body("stop").as_bytes());
    write_model_cache(
        &agent,
        "p",
        r#"[{"id":"m","provider":"q","contextWindow":777}]"#,
    );
    let (fact, _, miss) = window_of(&agent, CONSTRUCTED);
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert_eq!(miss, Some(WindowMiss::NoEntry));

    // The controls: the same entry naming `p`, or naming no provider, is `p/m`'s.
    for entry in [
        r#"[{"id":"m","provider":"p","contextWindow":777}]"#,
        r#"[{"id":"m","contextWindow":777}]"#,
    ] {
        write_model_cache(&agent, "p", entry);
        assert_eq!(
            window_of(&agent, CONSTRUCTED),
            (
                Fact::Exact(Tokens::new(777)),
                FactSource::OmpModelCache,
                None
            ),
            "{entry}"
        );
    }
}

#[test]
fn a1_a_hot_model_cache_journal_is_never_recovered() {
    // The model cache is omp's, opened read-only: a database a crashed omp left with a hot rollback
    // journal is not rolled back by the reader (that would write the database and delete the
    // journal). The window is unavailable, naming the cache unreadable, and no byte changes.
    let scratch = tempfile::tempdir().must();
    let live = scratch.path().join("models.db");
    let conn = rusqlite::Connection::open(&live).must();
    conn.execute_batch(
        "CREATE TABLE model_cache (provider_id TEXT PRIMARY KEY, updated_at INTEGER NOT NULL, \
         models TEXT);
         CREATE TABLE filler (id INTEGER PRIMARY KEY, body BLOB);",
    )
    .must();
    conn.execute(
        "INSERT INTO model_cache VALUES ('p', 1, ?1)",
        [r#"[{"id":"m","contextWindow":777}]"#],
    )
    .must();
    conn.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 400)
         INSERT INTO filler SELECT i, randomblob(4000) FROM n;",
    )
    .must();
    // A writer that never finishes: a tiny page cache makes its dirty pages spill into the
    // database file with the original pages in the rollback journal.
    conn.execute_batch(
        "PRAGMA synchronous = OFF; PRAGMA cache_size = 1; BEGIN; UPDATE filler SET body = randomblob(4000);",
    )
    .must();
    let journal = scratch.path().join("models.db-journal");
    assert!(
        fs::metadata(&journal).must().len() > 0,
        "the unfinished writer has a journal to be hot"
    );
    let agent = Agent::bare();
    agent.write(S59, CONSTRUCTED_FILE, one_request_body("stop").as_bytes());
    fs::copy(&live, agent.root.join("models.db")).must();
    fs::copy(&journal, agent.root.join("models.db-journal")).must();
    // The writer's own rollback happens in the scratch folder, after the crash image was taken.
    drop(conn);

    let before = bytes_under(&agent.root);
    let (fact, _, miss) = window_of(&agent, CONSTRUCTED);
    assert_eq!(
        bytes_under(&agent.root),
        before,
        "neither the database nor its hot journal changed"
    );
    assert_eq!(fact, Fact::Unknown(Reason::WindowUnavailable));
    assert!(
        matches!(miss, Some(WindowMiss::CatalogUnreadable(_))),
        "{miss:?}"
    );
}

// ================================================================================================
// A6 (slice 4, carry-over 2) — omp under the bounded continuity check (Rule Jb)
// ================================================================================================

fn verified(costs: &[ReadCost]) -> u64 {
    costs.iter().map(|c| c.verification_bytes).sum()
}

fn content(costs: &[ReadCost]) -> u64 {
    costs.iter().map(|c| c.content_bytes).sum()
}

#[test]
fn a6_an_unchanged_omp_file_re_reads_at_most_4_kib() {
    // EDITED (Arc 20 slice 4, carry-over 2): was `a4_omp_keeps_the_whole_prefix_proof`, which
    // pinned a whole-prefix re-read; L3.5 proved P2 for omp, so the bound is the last 4 KiB.
    let full = o1();
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &full);
    let mut reader = agent.reader();
    let (cold, costs) = read_through(&mut reader, O1, 256 * 1024).must();
    assert_eq!(
        content(&costs),
        full.len() as u64,
        "a cold read reads every byte once"
    );
    for refresh in 0..3 {
        let (warm, costs) = read_through(&mut reader, O1, 256 * 1024).must();
        assert_eq!(warm, cold, "refresh {refresh} reads the same");
        assert_eq!(content(&costs), 0, "refresh {refresh}");
        assert_eq!(
            verified(&costs),
            4096,
            "refresh {refresh}: an unchanged proved file re-reads its last 4 KiB, never its prefix"
        );
    }
}

#[test]
fn a6_an_append_reads_exactly_its_bytes_after_the_tail_is_proved() {
    let full = o1();
    let head = first_lines(&full, 900);
    assert!(head.len() > 4096 && head.len() < full.len());
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &head);
    let mut reader = agent.reader();
    let before = complete(&mut reader, O1);
    let rest = &full[head.len()..];
    agent.append(S59, O1_FILE, rest);
    let (after, costs) = read_through(&mut reader, O1, u64::MAX).must();
    assert_eq!(
        content(&costs),
        rest.len() as u64,
        "exactly the appended bytes"
    );
    assert_eq!(verified(&costs), 4096, "after the bounded check");
    assert_eq!(
        after.generation, before.generation,
        "an append is no rebuild"
    );
    assert_oracle(&after, &oracle(&full), "O1 after its append");
}

#[test]
fn a6_a_tail_rewrite_a_truncation_a_regrow_and_a_replacement_rebuild() {
    // O1 ends with records that hold no usage, so a constructed request is appended to it first
    // (constructed: output 77 on O1's model), and its value is what the tail rewrite changes.
    let mut full = o1();
    full.extend_from_slice(
        constructed_request(
            "e4a60001",
            "e4a60000",
            "2026-02-01T00:00:01.000Z",
            "anthropic",
            "claude-opus-5-5",
            &usage(10, 77, 0, 0, 0.5),
        )
        .as_bytes(),
    );
    let agent = Agent::new();
    let path = agent.write(S59, O1_FILE, &full);
    let mut reader = agent.reader();
    let first = complete(&mut reader, O1);
    assert_oracle(&first, &oracle(&full), "O1 with the constructed request");

    // A same-length rewrite inside the last 4 KiB: that request's output 77 → 78.
    let at = std::str::from_utf8(&full)
        .must()
        .rfind("\"output\":77,")
        .must();
    assert!(
        at + 4096 >= full.len(),
        "the constructed request lies inside the tail"
    );
    let mut rewritten = full.clone();
    rewritten[at + "\"output\":7".len()] = b'8';
    let mut file = fs::OpenOptions::new().write(true).open(&path).must();
    file.write_all(&rewritten).must();
    drop(file);
    let tail = complete(&mut reader, O1);
    assert!(
        tail.generation > first.generation,
        "a changed tail rebuilds"
    );
    assert_oracle(&tail, &oracle(&rewritten), "O1 with its tail rewritten");
    assert_ne!(tail.facts.output.fact, first.facts.output.fact);

    // A truncation below the consumed end.
    let short = first_lines(&full, 600);
    let file = fs::OpenOptions::new().write(true).open(&path).must();
    file.set_len(short.len() as u64).must();
    drop(file);
    let truncated = complete(&mut reader, O1);
    assert!(truncated.generation > tail.generation, "a shrink rebuilds");
    assert_oracle(&truncated, &oracle(&short), "O1 truncated");

    // The same inode truncated to nothing and regrown past the consumed end with other bytes
    // *under the verified tail* (constructed: O1's first 900 lines with the last `output` value of
    // the 600th line's final 4 KiB changed, 648 → 649). The bounded check looks at exactly that
    // window, so it sees the change; a regrow that leaves it intact is the documented residual,
    // `a6_a_regrow_that_keeps_the_tail_is_the_accepted_residual`.
    let mut regrown = first_lines(&full, 900);
    let window = short.len() - 4096..short.len();
    let changed = std::str::from_utf8(&regrown[..short.len()])
        .must()
        .rfind("\"output\":648,")
        .must()
        + "\"output\":64".len();
    assert!(
        window.contains(&changed),
        "the changed byte lies inside the consumed tail window"
    );
    regrown[changed] = b'9';
    assert!(regrown.len() > short.len());
    let file = fs::OpenOptions::new().write(true).open(&path).must();
    file.set_len(0).must();
    (&file).write_all(&regrown).must();
    drop(file);
    let reread = complete(&mut reader, O1);
    assert!(
        reread.generation > truncated.generation,
        "a regrow that changes the verified tail rebuilds"
    );
    assert_oracle(&reread, &oracle(&regrown), "O1 truncated and regrown");

    // A replacement by rename with the very same bytes: a new inode is a new file.
    let spare = path.with_extension("next");
    fs::write(&spare, &regrown).must();
    fs::rename(&spare, &path).must();
    let replaced = complete(&mut reader, O1);
    assert!(
        replaced.generation > reread.generation,
        "a new inode rebuilds"
    );
    assert_oracle(&replaced, &oracle(&regrown), "O1 replaced");
}

#[test]
fn a6_a_same_length_rewrite_outside_the_tail_is_the_accepted_residual() {
    // Line 8's output 280 → 281 (constructed, same length, far from the end): Rule Jb does not look
    // there by design — omp only appends (P2, L3.5). The reading keeps the old record, adds what
    // is appended next, and stays in its generation (ADR-0050's slice-4 addendum).
    let full = o1();
    let head = first_lines(&full, 900);
    let agent = Agent::new();
    let path = agent.write(S59, O1_FILE, &head);
    let mut reader = agent.reader();
    let (cold, _) = read_through(&mut reader, O1, 256 * 1024).must();
    let rewritten = String::from_utf8(head.clone())
        .must()
        .replacen("\"output\":280,", "\"output\":281,", 1)
        .into_bytes();
    assert_eq!(rewritten.len(), head.len());
    assert_ne!(
        rewritten, head,
        "the fixture holds the value this test rewrites"
    );
    let window = head.len() - 4096..head.len();
    assert_eq!(
        rewritten[window.clone()],
        head[window],
        "the tail is untouched"
    );
    let mut file = fs::OpenOptions::new().write(true).open(&path).must();
    file.write_all(&rewritten).must();
    drop(file);
    let (after, costs) = read_through(&mut reader, O1, 256 * 1024).must();
    assert_eq!(
        after.generation, cold.generation,
        "no rebuild: the residual"
    );
    assert_eq!(after.facts, cold.facts, "the old record is kept");
    assert_eq!(verified(&costs), 4096);
    let rest = &full[head.len()..];
    agent.append(S59, O1_FILE, rest);
    let (appended, costs) = read_through(&mut reader, O1, u64::MAX).must();
    assert_eq!(
        content(&costs),
        rest.len() as u64,
        "the append is read, nothing more"
    );
    assert_eq!(appended.generation, cold.generation);
    assert_oracle(
        &appended,
        &oracle(&full),
        "the residual mix: line 8 as first read",
    );
}

#[test]
fn a6_a_regrow_that_keeps_the_tail_is_the_accepted_residual() {
    // Same inode, truncated to nothing and regrown past the consumed end with a changed byte far
    // outside the last 4 KiB it had consumed (constructed: O1's first 900 lines with the first
    // `output` value's first digit changed). Rule Jb looks only at that window, which is intact, so
    // the regrow is an append: same generation, the old record kept, the new bytes read — P2 says
    // omp never does this (L3.5), and the bound is what the proof is worth (ADR-0050).
    let full = o1();
    let head = first_lines(&full, 600);
    let agent = Agent::new();
    let path = agent.write(S59, O1_FILE, &head);
    let mut reader = agent.reader();
    let (cold, _) = read_through(&mut reader, O1, u64::MAX).must();

    let mut regrown = first_lines(&full, 900);
    let first_output = std::str::from_utf8(&regrown)
        .must()
        .find("\"output\":")
        .must()
        + 9;
    regrown[first_output] = if regrown[first_output] == b'9' {
        b'8'
    } else {
        b'9'
    };
    assert!(
        first_output < head.len() - 4096,
        "the byte is outside the tail"
    );
    let file = fs::OpenOptions::new().write(true).open(&path).must();
    file.set_len(0).must();
    (&file).write_all(&regrown).must();
    drop(file);
    let (after, costs) = read_through(&mut reader, O1, u64::MAX).must();
    assert_eq!(
        after.generation, cold.generation,
        "no rebuild: the residual"
    );
    assert_eq!(
        content(&costs),
        (regrown.len() - head.len()) as u64,
        "only the bytes after the consumed end are read"
    );
    assert_eq!(verified(&costs), 4096);
    assert_oracle(
        &after,
        &oracle(&first_lines(&full, 900)),
        "the residual mix: the first output as first read",
    );
}

// ================================================================================================
// A5 (slice 4, carry-over 1) — the parent a fork proves is ownership, proved once per reader
// ================================================================================================

/// O2 again, as a second fork of O1 (constructed: O2's bytes and file name under another id of the
/// same length).
const O2B: &str = "019bf833-3ed3-77ff-895f-0000000000b2";

fn ownership(costs: &[ReadCost]) -> u64 {
    costs.iter().map(|c| c.ownership_bytes).sum()
}

#[test]
fn a5_a_forks_parent_read_is_ownership_never_its_content_and_is_proved_once() {
    let (parent, fork) = (o1(), o2());
    let agent = Agent::new();
    agent.write(S59, O1_FILE, &parent);
    agent.write(S59, O2_FILE, &fork);
    let mut reader = agent.reader();
    let (reading, costs) = read_through(&mut reader, O2, u64::MAX).must();
    let expected = omp_oracle::expect(&Sources {
        main: &fork,
        subagents: Vec::new(),
        ancestor: Ancestor::Files(vec![&parent]),
    })
    .must();
    assert_oracle(&reading, &expected, "O2, its parent O1 read");
    assert_eq!(
        content(&costs),
        fork.len() as u64,
        "the fork's content is its own file"
    );
    assert_eq!(
        ownership(&costs),
        parent.len() as u64,
        "the parent's file, read to prove the copies, is ownership"
    );
    assert_eq!(verified(&costs), 0, "nothing was re-proved on a cold read");

    // A second fork of the unchanged parent: the parent's proof is held, re-proved by its tail.
    let second = String::from_utf8(fork.clone())
        .must()
        .replace(O2, O2B)
        .into_bytes();
    agent.write(S59, &O2_FILE.replace(O2, O2B), &second);
    let (again, costs) = read_through(&mut reader, O2B, u64::MAX).must();
    assert_eq!(again.facts, reading.facts, "the same own work");
    assert_eq!(content(&costs), second.len() as u64);
    let proved = ownership(&costs);
    assert!(
        proved > 0 && proved <= 4096,
        "an unchanged parent is proved by its tail for the second fork, read {proved} bytes"
    );
    // The parent's own reading is untouched, and its bytes are its own content there.
    let (own, costs) = read_through(&mut reader, O1, u64::MAX).must();
    assert_oracle(&own, &oracle(&parent), "O1 beside its forks");
    assert_eq!(content(&costs), parent.len() as u64);
    assert_eq!(ownership(&costs), 0, "O1 names no parent");
}

// ================================================================================================
// Arc 21 slice 2, saboteur survivor S-8: Rule Mu's coverage of a bash job nobody delivered.
// ================================================================================================

/// A constructed Session whose one `bash` call (started 100 ms after 2026-02-01T00:00:00Z, its
/// result 110 ms after) registers the async job `bg_1`, then `tail`. Constructed: D4's native jobs
/// are all delivered; the shape of an undelivered one is the same records without the delivery.
fn bash_job_session(tail: &str) -> Vec<u8> {
    let start = serde_json::json!({"type": "custom", "customType": "tool_execution_start",
        "data": {"toolCallId": "call_bg", "toolName": "bash",
            "startedAt": "2026-02-01T00:00:00.100Z", "args": {"command": "sleep 9"}},
        "id": "0000000a", "parentId": "00000009", "timestamp": "2026-02-01T00:00:00.100Z"});
    let result = serde_json::json!({"type": "message", "id": "0000000b", "parentId": "0000000a",
        "timestamp": "2026-02-01T00:00:00.110Z",
        "message": {"role": "toolResult", "toolCallId": "call_bg", "toolName": "bash",
            "content": [{"type": "text", "text": "Backgrounded as job bg_1"}],
            "details": {"async": {"state": "running", "jobId": "bg_1", "type": "bash"}},
            "timestamp": 1_769_904_000_110_u64}});
    format!(
        "{}{start}\n{result}\n{tail}",
        constructed_head(CONSTRUCTED, None)
    )
    .into_bytes()
}

fn tool_timing_of(body: &[u8]) -> agentlemancer_core::ledger::BusyTime {
    let agent = Agent::new();
    agent.write(S59, CONSTRUCTED_FILE, body);
    timing(&complete(&mut agent.reader(), CONSTRUCTED)).tool
}

#[test]
fn s8_a_bash_job_registered_and_never_delivered_keeps_its_launch_and_marks_tool_time_partial() {
    // Rule Mu / C2: the undelivered job keeps its 10 ms launch call (stub) and the total is
    // Partial — the job may still be running — with the reason that names it.
    let tool = tool_timing_of(&bash_job_session(""));
    assert_eq!(tool.busy.fact, Fact::Partial(Span::from_millis(10)));
    assert_eq!(tool.wall.fact, Fact::Partial(Span::from_millis(10)));
    assert_eq!(
        tool.busy.reasons,
        vec![TimingReason::NativeIntervalIncomplete]
    );
    assert_eq!(
        tool.wall.reasons,
        vec![TimingReason::NativeIntervalIncomplete]
    );

    // Control: the same job delivered (`async-result`, 500 ms) replaces the stub by the job's own
    // interval and the total is complete.
    let delivery = serde_json::json!({"type": "custom_message", "customType": "async-result",
        "id": "0000000c", "parentId": "0000000b", "timestamp": "2026-02-01T00:00:00.700Z",
        "details": {"jobs": [{"jobId": "bg_1", "status": "completed", "durationMs": 500}]}});
    let tool = tool_timing_of(&bash_job_session(&format!("{delivery}\n")));
    assert_eq!(tool.busy.fact, Fact::Exact(Span::from_millis(500)));
    assert_eq!(tool.busy.reasons, vec![]);
}
