//! Arc 20 slice 1, acceptance A1 (L1.1) and A2 (L1.2), and slice 3's A3 and A4: the Claude Code
//! ledger reader (`agentlemancer_agents::claude_code::ClaudeLedgerReader`, ADR-0049) against the
//! native redacted fixtures of `tests/fixtures/claude-ledger/` and
//! `tests/fixtures/claude-ledger-live/` (the live L1.5 capture: a Session and its `--fork-session`
//! fork, byte copies of the native capture), and an independent
//! complete-file oracle (`tests/support/claude_oracle.rs`, which shares no code with the reader).
//!
//! - **A3** (the 2026-10-29 ruling, Rule Fk): a fork's records whose `uuid` its ancestor's transcript
//!   holds are the ancestor's work; its `cost-state` is inherited, never its own spend.
//! - **A4** (the 2026-10-29 ruling, Rule Jb): Claude Code's append-only behaviour is proved (P2), so
//!   a refresh proves at most the last 4 KiB before the consumed end; a replacement, a truncation and
//!   a changed tail rebuild, and a rewrite outside the tail is the accepted residual (ADR-0050).
//! - **A5 of slice 4** (carry-over 1, Rule Fp, ADR-0050): the
//!   parent's transcript a fork reads to prove its copies is `ownership_bytes`, never the fork's
//!   content, and a parent unchanged since its last proof is re-proved by its tail for another fork.
//!
//! Hermetic: every Claude home is a temp dir of this test; nothing reads the operator's
//! `~/.claude`. Records this file writes itself are **constructed** and each says so: the native
//! cut (README of the fixtures) lists the features it does not hold, and none is synthesized as
//! native evidence.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    reason = "a test's failed `unwrap` or `expect` is its failure; each test walks one fixture whole"
)]

#[path = "support/claude_oracle.rs"]
mod claude_oracle;

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_agents::claude_code::ClaudeLedgerReader;
use agentlemancer_core::domain::{HarnessKind, SessionId};
use agentlemancer_core::ledger::timing::{HistoryGaps, TimingFacts, TimingHistory, compose};
use agentlemancer_core::ledger::{
    AncestorMiss, CLAUDE_ASSUMED_WINDOW, CheckpointScope, Fact, FactSource, LedgerReading,
    ModelName, OwnershipMiss, Reason, Span, Tokens, Usd,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, ReadBudget, ReadCost, Retry,
};
use claude_oracle::{Amount, Cost, Count, Dec, Expected, Named, Subagent, WallQuality};

/// The project folder every fixture session of `-work-project-59cf08a9` records as its `cwd`.
const P59: &str = "/work/project-59cf08a9";
/// C1: the interactive transcript prefix with the M2 anchor, the compaction, the exit checkpoint
/// and the resume.
const C1: &str = "1bd7366f-8a8a-466e-976b-02da5b629fe0";
/// C2: command-only records and two zero checkpoints.
const C2: &str = "9f1190df-ce9a-4f6f-a3e0-7d9c988c0ced";
const P4B: &str = "/work/project-4b5fa6ab";
/// C3: `/clear`, `/skills`, a zero checkpoint.
const C3: &str = "0f246516-4c8d-4dea-a3ad-489ed641aeff";
/// C5: one human prompt, an API error, two checkpoints.
const C5: &str = "01eff6b7-5f31-478f-8fce-9de3d422e6ae";
/// C6: a headless run whose only assistant record is a synthetic API error.
const C6: &str = "5f86a8b0-1b37-4a75-a0db-abb3c5641626";
const P35: &str = "/work/project-35ca76fa";
/// C7: a headless 2.1.303 run with a forked subagent (C7a) and a checkpoint on its last line.
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const P91: &str = "/work/project-91d248fb";
/// C8: a headless 2.1.311 run on `claude-sonnet-5-5` (not in the price table).
const C8: &str = "2ed6036b-bdb2-40f5-b785-6b272d25e7f6";
const P78: &str = "/work/project-78eee4ed";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-ledger/projects")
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

/// The first `n` complete lines of `bytes`, newline-terminated.
fn first_lines(bytes: &[u8], n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for line in bytes.split_inclusive(|b| *b == b'\n').take(n) {
        out.extend_from_slice(line);
    }
    out
}

/// A private Claude home holding transcripts at Claude Code's own layout.
struct Home {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(".claude");
        fs::create_dir_all(root.join("projects")).unwrap();
        Self { _dir: dir, root }
    }

    fn transcript(&self, folder: &str, stem: &str) -> PathBuf {
        self.root
            .join("projects")
            .join(dir_name(folder))
            .join(format!("{stem}.jsonl"))
    }

    /// Writes a transcript and, for every Session its first 32 records name that has no file in
    /// this home, a [`claude_oracle::survivor`]: the named Session is present and shares no record,
    /// so the Session reads as the slice-1 rule reads it (Rule Fk, ADR-0049). A test that wants the
    /// named Session gone uses [`Home::write_alone`].
    fn write(&self, folder: &str, stem: &str, bytes: &[u8]) -> PathBuf {
        let path = self.write_alone(folder, stem, bytes);
        self.lay_survivors(folder, stem, bytes);
        path
    }

    /// Lays a [`claude_oracle::survivor`] for every Session `bytes` (Session `stem`'s transcript,
    /// already on disk by other means) names in its first 32 records that has no file here.
    fn lay_survivors(&self, folder: &str, stem: &str, bytes: &[u8]) {
        for id in claude_oracle::named_ids(bytes, stem).unwrap_or_default() {
            if self.exists(&id) {
                continue;
            }
            self.write_alone(folder, &id, &claude_oracle::survivor(&id));
        }
    }

    /// Writes a transcript and nothing else: a Session it names stays a Session with no file.
    fn write_alone(&self, folder: &str, stem: &str, bytes: &[u8]) -> PathBuf {
        let path = self.transcript(folder, stem);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    /// Whether any project folder of this home holds a transcript of Session `stem`.
    fn exists(&self, stem: &str) -> bool {
        fs::read_dir(self.root.join("projects"))
            .unwrap()
            .any(|d| d.unwrap().path().join(format!("{stem}.jsonl")).exists())
    }

    fn append(&self, folder: &str, stem: &str, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(self.transcript(folder, stem))
            .unwrap();
        file.write_all(bytes).unwrap();
    }

    /// Replaces the transcript by a rename over it: a new inode, Claude Code's own path.
    fn replace(&self, folder: &str, stem: &str, bytes: &[u8]) {
        let path = self.transcript(folder, stem);
        let staged = path.with_extension("staged");
        fs::write(&staged, bytes).unwrap();
        fs::rename(&staged, &path).unwrap();
    }

    /// Copies C7's forked subagent transcript (and its meta, which the reader ignores) beside C7.
    fn with_c7_subagent(&self) {
        let from = fixtures().join(dir_name(P91)).join(C7).join("subagents");
        let to = self
            .root
            .join("projects")
            .join(dir_name(P91))
            .join(C7)
            .join("subagents");
        fs::create_dir_all(&to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }

    fn c7_subagent() -> Vec<u8> {
        let dir = fixtures().join(dir_name(P91)).join(C7).join("subagents");
        fs::read(dir.join("agent-83e82020927e543d7.jsonl")).unwrap()
    }

    fn c7_subagent_path(&self) -> PathBuf {
        self.root
            .join("projects")
            .join(dir_name(P91))
            .join(C7)
            .join("subagents")
            .join("agent-83e82020927e543d7.jsonl")
    }

    fn reader(&self) -> ClaudeLedgerReader {
        ClaudeLedgerReader::new(self.root.clone())
    }
}

fn request(stem: &str, folder: &str, budget: u64) -> LedgerRequest {
    LedgerRequest {
        session: SessionId::new(stem.to_owned()),
        folder: PathBuf::from(folder),
        budget: ReadBudget::new(budget),
    }
}

/// Reads until the reader answers `Complete`, returning the reading and every step's cost.
fn read_through(
    reader: &mut ClaudeLedgerReader,
    stem: &str,
    folder: &str,
    budget: u64,
) -> Result<(LedgerReading, Vec<ReadCost>), LedgerReadError> {
    let mut costs = Vec::new();
    for _ in 0..10_000_000_u64 {
        match reader.read(&request(stem, folder, budget))? {
            LedgerStep::Complete { reading, cost } => {
                costs.push(cost);
                return Ok((*reading, costs));
            }
            LedgerStep::InProgress { cost, .. } => costs.push(cost),
        }
    }
    panic!("the reader never completed {stem} at budget {budget}");
}

fn complete(reader: &mut ClaudeLedgerReader, stem: &str, folder: &str) -> LedgerReading {
    read_through(reader, stem, folder, u64::MAX).unwrap().0
}

/// Like `read_through`, but gives up after `max_steps` answers: `None` is a reader that did not
/// finish within the finite number of steps its byte total allows (a loop at a budget boundary).
fn read_within(
    reader: &mut ClaudeLedgerReader,
    stem: &str,
    folder: &str,
    budget: u64,
    max_steps: u64,
) -> Option<(LedgerReading, Vec<ReadCost>)> {
    let mut costs = Vec::new();
    for _ in 0..max_steps {
        match reader.read(&request(stem, folder, budget)).unwrap() {
            LedgerStep::Complete { reading, cost } => {
                costs.push(cost);
                return Some((*reading, costs));
            }
            LedgerStep::InProgress { cost, .. } => costs.push(cost),
        }
    }
    None
}

fn tokens(n: u64) -> Tokens {
    Tokens::new(n)
}

/// The design's reason for the oracle's reason words.
fn reason(words: &str) -> Reason {
    match words {
        claude_oracle::NOT_RECORDED => Reason::NotRecorded,
        claude_oracle::MALFORMED => Reason::MalformedRecord,
        claude_oracle::PRICE_UNAVAILABLE => Reason::PriceUnavailable,
        claude_oracle::UNSUPPORTED => Reason::UnsupportedFormat,
        claude_oracle::UNREADABLE => Reason::UnreadableSource,
        other => panic!("the oracle names a reason the design does not have: {other}"),
    }
}

/// A counted fact as the oracle derived it, built into a reader fact by `make`.
fn fact_of<T>(count: Count, make: impl Fn(u64) -> Fact<T>) -> Fact<T> {
    match count {
        Count::Known(n) => make(n),
        Count::Unknown(words) => Fact::Unknown(reason(words)),
    }
}

/// The four stats composed from a reading's native evidence with no event history (the
/// composition the lane runs, `timing_doctor.rs` runs through the binary).
fn timing(reading: &LedgerReading) -> TimingFacts {
    compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::ClaudeCode,
    )
}

/// The turn wall of a reading as `(quality, decimal milliseconds)`.
fn wall_of(reading: &LedgerReading) -> (&'static str, String) {
    match &timing(reading).turn.wall.fact {
        Fact::Exact(span) => ("exact", span.text()),
        Fact::Estimated(span) => ("estimated", span.text()),
        Fact::Partial(span) => ("partial", span.text()),
        other => ("no value", format!("{other:?}")),
    }
}

/// Asserts that `reading` says exactly what the oracle derived from the same bytes.
fn assert_oracle(reading: &LedgerReading, expected: &Expected, what: &str) {
    let facts = &reading.facts;
    assert_eq!(
        reading.coverage.lines, expected.lines,
        "{what}: lines covered"
    );
    assert_eq!(
        reading.coverage.bytes, expected.bytes,
        "{what}: bytes covered"
    );
    assert_eq!(
        facts.turns.fact,
        fact_of(expected.turns, Fact::Exact),
        "{what}: turns"
    );
    assert_eq!(
        facts.tool_calls.fact,
        fact_of(expected.tool_calls, Fact::Exact),
        "{what}: tool calls"
    );
    let quality = |n: u64| {
        if expected.tokens_estimated {
            Fact::Estimated(tokens(n))
        } else {
            Fact::Exact(tokens(n))
        }
    };
    for (fact, count, name) in [
        (&facts.input.fact, expected.tokens.input, "input"),
        (&facts.output.fact, expected.tokens.output, "output"),
        (
            &facts.cache_read.fact,
            expected.tokens.cache_read,
            "cache read",
        ),
        (
            &facts.cache_write.fact,
            expected.tokens.cache_write,
            "cache write",
        ),
        (&facts.reasoning.fact, expected.reasoning, "reasoning"),
    ] {
        assert_eq!(*fact, fact_of(count, quality), "{what}: {name}");
    }
    // D19: money and time are compared by their exact decimal text, so a rounded value can never
    // pass for the native one.
    let cost = match &expected.cost {
        Cost::Exact { raw } => format!("exact {}", raw.text()),
        Cost::Estimated { usd } => format!("estimated {}", usd.text()),
        Cost::Unknown(words) => format!("{:?}", Fact::<Usd>::Unknown(reason(words))),
    };
    assert_eq!(money(&facts.cost.fact), cost, "{what}: cost");
    match (&facts.checkpoint, &expected.checkpoint) {
        (Some(read), Some(want)) => {
            assert_eq!(read.line, want.line, "{what}: checkpoint line");
            assert_eq!(
                read.scope,
                if want.inherited {
                    CheckpointScope::Inherited
                } else {
                    CheckpointScope::Own
                },
                "{what}: whose checkpoint"
            );
            assert_eq!(
                money(&read.cost),
                want.cost.map_or_else(
                    || format!("{:?}", Fact::<Usd>::Unknown(Reason::MalformedRecord)),
                    |d| format!("exact {}", d.text())
                ),
                "{what}: checkpoint cost, raw"
            );
            assert_eq!(
                span(&read.model_time),
                recorded_span(want.api),
                "{what}: checkpoint model time, raw"
            );
            assert_eq!(
                span(&read.tool_time),
                recorded_span(want.tool),
                "{what}: checkpoint tool time, raw"
            );
        }
        (None, None) => {}
        (read, want) => panic!("{what}: checkpoint {read:?} where the oracle has {want:?}"),
    }
    assert_eq!(
        facts.context_used.fact,
        fact_of(expected.context_used, |n| Fact::Exact(tokens(n))),
        "{what}: context used"
    );
    assert_eq!(
        facts.window.fact,
        Fact::Assumed(CLAUDE_ASSUMED_WINDOW),
        "{what}: Claude's window is the assumed 1,000,000 for every model"
    );
    let model = expected
        .model
        .as_ref()
        .map_or(Fact::Unknown(Reason::NotRecorded), |m| {
            Fact::Exact(ModelName {
                provider: None,
                model: m.clone(),
            })
        });
    assert_eq!(facts.model.fact, model, "{what}: model");
    // The four stats are composed from the reading's evidence (no event history: the reader's
    // own evidence, as `timing_doctor.rs` composes it with the lane's history).
    let timed = timing(reading);
    // Model busy is exact only as the checkpoint, and only where the oracle's gate holds (the
    // clock's proof, own, nothing after it, nothing unattributed or unrecorded): never a false
    // exact. That every request also has an interval (without which Rule Cm falls back to the
    // stamps' sum) is pinned by the named anchors and `timing_doctor.rs` over native bytes.
    match (expected.model_time, &timed.model.busy.fact) {
        // A transcript with a checkpoint and no request at all reads the stamps' empty sum, 0.
        (Amount::Known(d), Fact::Exact(busy)) if *busy != Span::from_millis(0) => assert_eq!(
            span(&timed.model.busy.fact),
            format!("exact {}", d.text()),
            "{what}: model busy is the checkpoint"
        ),
        (Amount::Unknown(_), Fact::Exact(span)) if *span != Span::from_millis(0) => {
            panic!("{what}: an exact model busy without the checkpoint's proof")
        }
        _ => {}
    }
    // The checkpoint's `totalToolDuration` is no longer the tool time: no hook, no exact busy.
    assert!(
        !matches!(&timed.tool.busy.fact, Fact::Exact(span) if *span != Span::from_millis(0)),
        "{what}: tool busy is stamps, never exact without a hook"
    );
    match (expected.turn_wall, expected.ownership) {
        (_, Some(_)) => assert!(
            matches!(timed.turn.wall.fact, Fact::Unknown(_)),
            "{what}: a fork whose ownership is unproved has no turn wall"
        ),
        (Some(wall), None) => assert_eq!(
            wall_of(reading),
            (
                match wall.quality {
                    WallQuality::Exact => "exact",
                    WallQuality::Estimated => "estimated",
                    WallQuality::Partial => "partial",
                },
                wall.millis_text()
            ),
            "{what}: turn wall (Rules Cs and Ta)"
        ),
        (None, None) => assert!(
            !matches!(
                timed.turn.wall.fact,
                Fact::Exact(_) | Fact::Estimated(_) | Fact::Partial(_)
            ),
            "{what}: the design leaves the turn wall undefined: {:?}",
            timed.turn.wall.fact
        ),
    }
    assert_eq!(
        facts.ownership_miss.is_some(),
        expected.ownership.is_some(),
        "{what}: ownership {:?}",
        facts.ownership_miss
    );
}

/// A cost fact as `quality text`, for comparison against the oracle's decimal text.
fn money(fact: &Fact<Usd>) -> String {
    match fact {
        Fact::Exact(usd) => format!("exact {}", usd.text()),
        Fact::Estimated(usd) => format!("estimated {}", usd.text()),
        other => format!("{other:?}"),
    }
}

/// A time fact as `quality text` (milliseconds).
fn span(fact: &Fact<Span>) -> String {
    match fact {
        Fact::Exact(span) => format!("exact {}", span.text()),
        Fact::Estimated(span) => format!("estimated {}", span.text()),
        other => format!("{other:?}"),
    }
}

/// What the oracle's recorded checkpoint number reads as, in `span`'s spelling.
fn recorded_span(value: Option<Dec>) -> String {
    value.map_or_else(
        || format!("{:?}", Fact::<Span>::Unknown(Reason::MalformedRecord)),
        |d| format!("exact {}", d.text()),
    )
}

/// C7's native checkpoint cost, verbatim from the fixture: `0.37903409999999993` — never the
/// rounded `0.3790341` (D19).
fn c7_cost() -> Usd {
    Usd::from_native(0.379_034_099_999_999_93).unwrap()
}

fn oracle(main: &[u8], stem: &str) -> Expected {
    claude_oracle::expect(main, stem, &[]).unwrap()
}

// -- constructed records (not native evidence; each caller says why it needs one) ----------------

/// A constructed 2.1.303-shaped human prompt.
fn constructed_prompt(stem: &str, uuid: &str, text: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "user", "sessionId": stem, "uuid": uuid, "isSidechain": false,
            "timestamp": "2026-02-01T00:00:00.000Z", "origin": {"kind": "human"},
            "promptSource": "typed", "message": {"role": "user", "content": text},
        })
    )
}

/// A constructed 2.1.303-shaped assistant record with one `tool_use` and the given usage.
fn constructed_assistant(
    stem: &str,
    id: &str,
    model: &str,
    usage: &serde_json::Value,
    tool: &str,
) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "assistant", "sessionId": stem, "uuid": format!("{id}-uuid"),
            "isSidechain": false, "timestamp": "2026-02-01T00:00:01.000Z",
            "message": {
                "id": id, "model": model, "role": "assistant", "type": "message",
                "content": [{"type": "tool_use", "id": tool, "name": "Read", "input": {}}],
                "usage": usage,
            },
        })
    )
}

/// Sonnet 5 usage at the standard tier with a 1-hour cache write: 3 · 100 · 40 000 · 1 000,
/// priced by the price table at 6 000 + 1 000 000 + 8 000 000 + 4 000 000 = 13 006 000 nano-USD.
fn sonnet_usage() -> serde_json::Value {
    serde_json::json!({
        "input_tokens": 3, "output_tokens": 100, "cache_read_input_tokens": 40000,
        "cache_creation_input_tokens": 1000,
        "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 1000},
        "output_tokens_details": {"thinking_tokens": 0},
        "server_tool_use": {"web_search_requests": 0, "web_fetch_requests": 0},
        "service_tier": "standard", "speed": "standard",
    })
}

const SONNET_USAGE_NANOS: u64 = 13_006_000;

// ================================================================================================
// A1 (L1.1) — arithmetic and ownership
// ================================================================================================

#[test]
fn a1_the_m2_anchor_reads_52437_context_and_443_output_once() {
    // C1's first request is recorded on lines 26 (thinking) and 27 (tool_use), one message id.
    let home = Home::new();
    let bytes = first_lines(&native(P59, C1), 27);
    home.write(P59, C1, &bytes);
    let reading = complete(&mut home.reader(), C1, P59);
    assert_eq!(reading.facts.context_used.fact, Fact::Exact(tokens(52_437)));
    assert_eq!(reading.facts.output.fact, Fact::Exact(tokens(443)));
    assert_eq!(reading.facts.context_used.source, FactSource::LatestRequest);
    assert_oracle(&reading, &oracle(&bytes, C1), "C1 lines 1-27");
}

#[test]
fn a1_turns_and_tool_calls_match_an_independent_expectation() {
    // Independent of both the reader and the oracle: the fixtures' README lists C1's human
    // prompts at lines 10, 461, 510, 1129, 1148, 2053, 2751, 2783 and 2953, and 429 matched
    // tool_use/tool_result pairs; C2 and C3 hold command-only records and no prompt; C5, C6, C7
    // and C8 one prompt each; C7's tool_use blocks are 5 in its own transcript and 17 more in its
    // forked subagent's.
    let home = Home::new();
    home.write(P59, C1, &native(P59, C1));
    home.write(P4B, C2, &native(P4B, C2));
    home.write(P59, C3, &native(P59, C3));
    home.write(P59, C5, &native(P59, C5));
    home.write(P35, C6, &native(P35, C6));
    home.write(P91, C7, &native(P91, C7));
    home.with_c7_subagent();
    home.write(P78, C8, &native(P78, C8));
    let mut reader = home.reader();
    for (stem, folder, turns, tools) in [
        (C1, P59, 9, 429),
        (C2, P4B, 0, 0),
        (C3, P59, 0, 0),
        (C5, P59, 1, 0),
        (C6, P35, 1, 0),
        (C7, P91, 1, 22),
        (C8, P78, 1, 1),
    ] {
        let reading = complete(&mut reader, stem, folder);
        assert_eq!(
            reading.facts.turns.fact,
            Fact::Exact(turns),
            "{stem}: turns"
        );
        assert_eq!(
            reading.facts.tool_calls.fact,
            Fact::Exact(tools),
            "{stem}: tool calls"
        );
    }
    // C1 before its resume prompt (line 2953) has had eight.
    let home = Home::new();
    home.write(P59, C1, &first_lines(&native(P59, C1), 2952));
    assert_eq!(
        complete(&mut home.reader(), C1, P59).facts.turns.fact,
        Fact::Exact(8)
    );
}

#[test]
fn a1_a_tool_result_is_not_a_turn() {
    // Line 28 of C1 is the user record carrying the first tool's result.
    let home = Home::new();
    let c1 = native(P59, C1);
    home.write(P59, C1, &first_lines(&c1, 27));
    let mut reader = home.reader();
    let before = complete(&mut reader, C1, P59);
    home.replace(P59, C1, &first_lines(&c1, 28));
    let after = complete(&mut reader, C1, P59);
    assert_eq!(before.facts.turns.fact, Fact::Exact(1));
    assert_eq!(
        after.facts.turns.fact,
        Fact::Exact(1),
        "a tool result added no turn"
    );
    assert_oracle(&after, &oracle(&first_lines(&c1, 28), C1), "C1 lines 1-28");
}

#[test]
fn a1_a_duplicated_usage_fragment_is_not_extra_spend() {
    // Native: C1 line 27 repeats line 26's message id and usage (M2: one request, two records).
    let home = Home::new();
    let c1 = native(P59, C1);
    home.write(P59, C1, &first_lines(&c1, 26));
    let mut reader = home.reader();
    let one = complete(&mut reader, C1, P59);
    home.append(P59, C1, &first_lines(&c1, 27)[first_lines(&c1, 26).len()..]);
    let two = complete(&mut reader, C1, P59);
    for (a, b, name) in [
        (&one.facts.input.fact, &two.facts.input.fact, "input"),
        (&one.facts.output.fact, &two.facts.output.fact, "output"),
        (
            &one.facts.cache_read.fact,
            &two.facts.cache_read.fact,
            "cache read",
        ),
        (
            &one.facts.cache_write.fact,
            &two.facts.cache_write.fact,
            "cache write",
        ),
    ] {
        assert_eq!(
            a, b,
            "{name}: the second fragment of one message is not more spend"
        );
    }
    // Native across files: C7's forked subagent repeats one of C7's own message ids; the
    // estimate before C7's checkpoint counts it once.
    let home = Home::new();
    let c7 = first_lines(&native(P91, C7), 61);
    home.write(P91, C7, &c7);
    home.with_c7_subagent();
    let sub = Home::c7_subagent();
    let expected = claude_oracle::expect(&c7, C7, &[Subagent { jsonl: &sub }]).unwrap();
    assert_oracle(
        &complete(&mut home.reader(), C7, P91),
        &expected,
        "C7 1-61 with C7a",
    );
    // Constructed: the same priced message appended twice is priced once.
    let home = Home::new();
    let mut bytes = native(P91, C7);
    bytes.extend_from_slice(
        constructed_prompt(C7, "c0000000-0000-4000-8000-000000000001", "more").as_bytes(),
    );
    let record = constructed_assistant(
        C7,
        "msg_constructed_1",
        "claude-sonnet-5",
        &sonnet_usage(),
        "toolu_constructed_1",
    );
    bytes.extend_from_slice(record.as_bytes());
    home.write(P91, C7, &bytes);
    home.with_c7_subagent();
    let mut reader = home.reader();
    let first_read = complete(&mut reader, C7, P91);
    home.append(P91, C7, record.as_bytes());
    let second_read = complete(&mut reader, C7, P91);
    assert_eq!(first_read.facts.cost.fact, second_read.facts.cost.fact);
    assert_eq!(first_read.facts.output.fact, second_read.facts.output.fact);
}

#[test]
fn a1_a_checkpoint_followed_by_more_usage_is_neither_lost_nor_doubled() {
    let home = Home::new();
    home.write(P91, C7, &native(P91, C7));
    home.with_c7_subagent();
    let mut reader = home.reader();
    // Native: C7's cost-state on its last line, nothing after it: Claude Code's own number.
    let at_exit = complete(&mut reader, C7, P91);
    assert_eq!(at_exit.facts.cost.fact, Fact::Exact(c7_cost()));
    assert_eq!(at_exit.facts.cost.source, FactSource::Checkpoint);
    // Constructed (a resume after a checkpoint in 2.1.303 is ABSENT from the cut): one more
    // priced request after the checkpoint — the checkpoint plus that request, estimated.
    home.append(
        P91,
        C7,
        constructed_prompt(C7, "c0000000-0000-4000-8000-000000000002", "again").as_bytes(),
    );
    home.append(
        P91,
        C7,
        constructed_assistant(
            C7,
            "msg_constructed_2",
            "claude-sonnet-5",
            &sonnet_usage(),
            "toolu_constructed_2",
        )
        .as_bytes(),
    );
    let resumed = complete(&mut reader, C7, P91);
    assert_eq!(
        resumed.facts.cost.fact,
        Fact::Estimated(
            c7_cost()
                .checked_add(Usd::from_nanos(SONNET_USAGE_NANOS))
                .unwrap()
        ),
        "neither the checkpoint nor the request after it is lost, and the request before the \
         checkpoint is not counted again"
    );
    assert_eq!(
        resumed.facts.cost.source,
        FactSource::CheckpointAndPriceTable
    );
    assert_eq!(resumed.facts.turns.fact, Fact::Exact(2));
    assert_eq!(resumed.facts.tool_calls.fact, Fact::Exact(23));
    // Constructed: the next exit's cumulative checkpoint (same startTime) replaces the sum.
    let mut next = serde_json::from_slice::<serde_json::Value>(
        native(P91, C7).split(|b| *b == b'\n').nth(61).unwrap(),
    )
    .unwrap();
    next["totalCostUSD"] = serde_json::json!(0.392_040_1);
    home.append(P91, C7, format!("{next}\n").as_bytes());
    let exited = complete(&mut reader, C7, P91);
    assert_eq!(
        exited.facts.cost.fact,
        Fact::Exact(Usd::from_nanos(392_040_100))
    );
}

#[test]
fn a1_an_unpriced_model_is_unknown_never_zero() {
    let home = Home::new();
    home.write(P59, C1, &native(P59, C1));
    home.write(P78, C8, &first_lines(&native(P78, C8), 37));
    let mut reader = home.reader();
    // Native: C1's requests after its exit checkpoint are claude-opus-5-5, which the table
    // does not price. The checkpoint stays inspectable.
    let c1 = complete(&mut reader, C1, P59);
    assert_eq!(c1.facts.cost.fact, Fact::Unknown(Reason::PriceUnavailable));
    let checkpoint = c1
        .facts
        .checkpoint
        .as_ref()
        .expect("C1's checkpoint is kept");
    assert_eq!(
        checkpoint.cost,
        Fact::Exact(Usd::from_native(67.776_016_399_999_95).unwrap())
    );
    assert_eq!(
        match &checkpoint.cost {
            Fact::Exact(usd) => usd.text(),
            other => panic!("C1's checkpoint cost is exact: {other:?}"),
        },
        "67.77601639999995",
        "the recorded digits, whole"
    );
    assert_eq!(checkpoint.line, 2951);
    // Native: C8 before its checkpoint is claude-sonnet-5-5 usage, unpriced — never $0.00.
    let c8 = complete(&mut reader, C8, P78);
    assert_eq!(c8.facts.cost.fact, Fact::Unknown(Reason::PriceUnavailable));
    assert_ne!(c8.facts.cost.fact, Fact::Estimated(Usd::ZERO));
}

#[test]
fn a1_every_native_fixture_matches_the_oracle() {
    let home = Home::new();
    let cases: [(&str, &str); 7] = [
        (P59, C1),
        (P4B, C2),
        (P59, C3),
        (P59, C5),
        (P35, C6),
        (P78, C8),
        (P59, "adf4baa2-c976-49a5-a015-1cc2b092178d"),
    ];
    let mut reader = home.reader();
    for (folder, stem) in cases {
        let bytes = native(folder, stem);
        home.write(folder, stem, &bytes);
        assert_oracle(
            &complete(&mut reader, stem, folder),
            &oracle(&bytes, stem),
            stem,
        );
    }
    home.write(P91, C7, &native(P91, C7));
    home.with_c7_subagent();
    let sub = Home::c7_subagent();
    let expected =
        claude_oracle::expect(&native(P91, C7), C7, &[Subagent { jsonl: &sub }]).unwrap();
    assert_oracle(&complete(&mut reader, C7, P91), &expected, "C7 with C7a");
}

// ================================================================================================
// A2 (L1.2) — incremental correctness and the reader's errors
// ================================================================================================

#[test]
fn a2_every_chunk_boundary_matches_the_oracle() {
    let c5 = native(P59, C5);
    let expected = oracle(&c5, C5);
    for budget in [
        1,
        2,
        3,
        5,
        7,
        64,
        1_000,
        4_095,
        4_096,
        4_097,
        65_536,
        u64::MAX,
    ] {
        let home = Home::new();
        home.write(P59, C5, &c5);
        let (reading, costs) = read_through(&mut home.reader(), C5, P59, budget).unwrap();
        assert_oracle(&reading, &expected, &format!("C5 at budget {budget}"));
        assert!(
            costs.iter().all(|cost| cost.content_bytes <= budget),
            "no step read more than its budget ({budget})"
        );
        let content: u64 = costs.iter().map(|cost| cost.content_bytes).sum();
        assert_eq!(
            content,
            c5.len() as u64,
            "a cold read reads every byte exactly once"
        );
    }
}

/// A2, finite progress: a Session with a main transcript and a subagent's reads to completion in a
/// number of steps its bytes bound, at budgets on and beside the main transcript's length and the
/// two sources' cumulative length — cold and refreshed — and no step costs more than its budget.
#[test]
fn a2_a_multi_source_read_finishes_at_every_source_boundary_budget() {
    let main = native(P91, C7);
    let sub = Home::c7_subagent();
    let (main_len, total) = (main.len() as u64, (main.len() + sub.len()) as u64);
    let appended = constructed_prompt(C7, "c0000000-0000-4000-8000-000000000007", "after");
    let mut grown = main.clone();
    grown.extend_from_slice(appended.as_bytes());
    let expected_cold = claude_oracle::expect(&main, C7, &[Subagent { jsonl: &sub }]).unwrap();
    let expected_grown = claude_oracle::expect(&grown, C7, &[Subagent { jsonl: &sub }]).unwrap();
    let budgets = [
        50_000,
        main_len - 1,
        main_len,
        main_len + 1,
        total - 1,
        total,
        total + 1,
    ];
    for budget in budgets {
        // Every byte is read once cold and once more to verify; an append adds its own.
        let steps = 4 * (2 * (total + grown.len() as u64) / budget + 2) + 8;
        let home = Home::new();
        home.write(P91, C7, &main);
        home.with_c7_subagent();
        let mut reader = home.reader();
        let at = format!("C7 with C7a at budget {budget}");
        let (reading, costs) = read_within(&mut reader, C7, P91, budget, steps)
            .unwrap_or_else(|| panic!("{at}: not complete in {steps} steps"));
        assert_oracle(&reading, &expected_cold, &at);
        let content: u64 = costs.iter().map(|c| c.content_bytes).sum();
        assert_eq!(content, total, "{at}: a cold read reads every byte once");

        // Refresh: the unchanged prefix is re-proved, then the append is read.
        let (warm, costs) = read_within(&mut reader, C7, P91, budget, steps)
            .unwrap_or_else(|| panic!("{at}, warm: not complete in {steps} steps"));
        assert_oracle(&warm, &expected_cold, &format!("{at}, warm"));
        assert_eq!(costs.iter().map(|c| c.content_bytes).sum::<u64>(), 0);
        home.append(P91, C7, appended.as_bytes());
        let (refreshed, costs) = read_within(&mut reader, C7, P91, budget, steps)
            .unwrap_or_else(|| panic!("{at}, refreshed: not complete in {steps} steps"));
        assert_oracle(&refreshed, &expected_grown, &format!("{at}, refreshed"));
        assert_eq!(
            costs.iter().map(|c| c.content_bytes).sum::<u64>(),
            appended.len() as u64,
            "{at}: a refresh reads exactly the appended bytes"
        );
        assert!(
            costs
                .iter()
                .all(|c| c.content_bytes + c.verification_bytes <= budget),
            "{at}: no refresh step cost more than its budget"
        );
    }
}

#[test]
fn a2_every_utf8_boundary_matches_the_oracle() {
    // Constructed: multi-byte text (2-, 3- and 4-byte UTF-8) in a prompt and a model name, so
    // that small budgets cut inside characters.
    let mut bytes = constructed_prompt(
        C5,
        "c0000000-0000-4000-8000-000000000003",
        "ü✓😀 grün ✓✓ 😀😀",
    );
    bytes.push_str(&constructed_assistant(
        C5,
        "msg_utf8",
        "claude-ü✓😀",
        &sonnet_usage(),
        "toolu_utf8",
    ));
    bytes.push_str(&constructed_prompt(
        C5,
        "c0000000-0000-4000-8000-000000000004",
        "😀",
    ));
    let expected = oracle(bytes.as_bytes(), C5);
    for budget in 1..=48 {
        let home = Home::new();
        home.write(P59, C5, bytes.as_bytes());
        let (reading, _) = read_through(&mut home.reader(), C5, P59, budget).unwrap();
        assert_oracle(&reading, &expected, &format!("UTF-8 at budget {budget}"));
    }
}

#[test]
fn a2_a_partial_line_is_not_read_until_its_newline_arrives() {
    let c5 = native(P59, C5);
    let whole_28 = first_lines(&c5, 28);
    let head = first_lines(&c5, 27);
    let half = &whole_28[..head.len() + (whole_28.len() - head.len()) / 2];
    let home = Home::new();
    home.write(P59, C5, half);
    let mut reader = home.reader();
    let partial = complete(&mut reader, C5, P59);
    assert_oracle(&partial, &oracle(&head, C5), "C5 with half of line 28");
    home.append(P59, C5, &whole_28[half.len()..]);
    let finished = complete(&mut reader, C5, P59);
    assert_oracle(
        &finished,
        &oracle(&whole_28, C5),
        "C5 with line 28 finished",
    );
    assert_eq!(
        partial.generation, finished.generation,
        "an append is not a new generation"
    );
}

#[test]
fn a2_a_malformed_line_is_malformed_until_a_new_generation_recovers() {
    let c5 = native(P59, C5);
    let home = Home::new();
    home.write(P59, C5, &c5);
    let mut reader = home.reader();
    let good = complete(&mut reader, C5, P59);
    home.append(P59, C5, b"{\"type\":\"assistant\",\n");
    let line = c5.split_inclusive(|b| *b == b'\n').count() as u64 + 1;
    for _ in 0..2 {
        match read_through(&mut reader, C5, P59, u64::MAX) {
            Err(LedgerReadError::Malformed { line: at }) => assert_eq!(at, line),
            other => panic!("a malformed complete line is Malformed, found {other:?}"),
        }
    }
    home.replace(P59, C5, &c5);
    let recovered = complete(&mut reader, C5, P59);
    assert_oracle(&recovered, &oracle(&c5, C5), "C5 after the replacement");
    assert!(
        recovered.generation > good.generation,
        "a recovery is a new generation"
    );
}

#[test]
fn a2_an_overlong_line_is_malformed_never_a_guess() {
    // Constructed: a tool result longer than the cursor's line bound (16 MiB).
    let c5 = native(P59, C5);
    let home = Home::new();
    let mut bytes = c5.clone();
    let huge = "x".repeat(16 * 1024 * 1024 + 1);
    bytes.extend_from_slice(
        format!(
            "{}\n",
            serde_json::json!({"type": "user", "sessionId": C5, "uuid": "c0000000-0000-4000-8000-000000000005",
                "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": huge}]}})
        )
        .as_bytes(),
    );
    home.write(P59, C5, &bytes);
    let line = c5.split_inclusive(|b| *b == b'\n').count() as u64 + 1;
    match read_through(&mut home.reader(), C5, P59, 1 << 20) {
        Err(LedgerReadError::Malformed { line: at }) => assert_eq!(at, line),
        other => panic!("an overlong line is Malformed, found {other:?}"),
    }
}

#[test]
fn a2_truncation_rebuilds_from_the_start() {
    let c5 = native(P59, C5);
    let home = Home::new();
    home.write(P59, C5, &c5);
    let mut reader = home.reader();
    let before = complete(&mut reader, C5, P59);
    let short = first_lines(&c5, 20);
    let file = fs::OpenOptions::new()
        .write(true)
        .open(home.transcript(P59, C5))
        .unwrap();
    file.set_len(short.len() as u64).unwrap();
    drop(file);
    let after = complete(&mut reader, C5, P59);
    assert_oracle(&after, &oracle(&short, C5), "C5 truncated to 20 lines");
    assert!(after.generation > before.generation);
}

#[test]
fn a2_replacement_rebuilds_and_never_mixes_generations() {
    let c1 = native(P59, C1);
    let home = Home::new();
    home.write(P59, C1, &first_lines(&c1, 1147));
    let mut reader = home.reader();
    // Begin a cold read, then replace the file mid-way: the reading that completes is the new
    // file's, whole, and never a mix of the two.
    let first = reader.read(&request(C1, P59, 64 * 1024)).unwrap();
    assert!(
        matches!(first, LedgerStep::InProgress { .. }),
        "64 KiB of 1147 lines is not all of it"
    );
    let replacement = first_lines(&c1, 509);
    home.replace(P59, C1, &replacement);
    let (after, _) = read_through(&mut reader, C1, P59, 64 * 1024).unwrap();
    assert_oracle(
        &after,
        &oracle(&replacement, C1),
        "C1 replaced by its first 509 lines",
    );
}

#[test]
fn a2_an_equal_size_rewrite_rebuilds() {
    let c5 = native(P59, C5);
    let home = Home::new();
    let path = home.write(P59, C5, &c5);
    let mut reader = home.reader();
    let before = complete(&mut reader, C5, P59);
    // Rule Jb: the last checkpoint's totalCostUSD 0.1507448 → 0.1507449 (line 37, inside
    // the last 4 KiB): same size, same inode, a different checkpoint.
    let text = String::from_utf8(c5.clone()).unwrap();
    let at = text.rfind("\"totalCostUSD\":0.1507448").unwrap();
    assert!(
        at as u64 >= text.len() as u64 - 4096,
        "the rewrite is in the tail window"
    );
    let rewritten = format!(
        "{}\"totalCostUSD\":0.1507449{}",
        &text[..at],
        &text[at + "\"totalCostUSD\":0.1507448".len()..]
    );
    assert_eq!(rewritten.len(), text.len());
    assert_ne!(
        rewritten, text,
        "the fixture holds the value this test rewrites"
    );
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    (&file).write_all(rewritten.as_bytes()).unwrap();
    file.set_modified(modified + std::time::Duration::from_secs(2))
        .unwrap();
    drop(file);
    let after = complete(&mut reader, C5, P59);
    assert_oracle(
        &after,
        &oracle(rewritten.as_bytes(), C5),
        "C5 rewritten in place",
    );
    assert!(after.generation > before.generation);
}

#[test]
fn a2_a_read_error_is_unreadable_and_a_readable_file_recovers() {
    let c5 = native(P59, C5);
    let home = Home::new();
    let path = home.write(P59, C5, &c5);
    let mut reader = home.reader();
    let before = complete(&mut reader, C5, P59);
    // A directory where the transcript was: unreadable as a transcript, whatever the uid.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    match reader.read(&request(C5, P59, u64::MAX)) {
        Err(error @ LedgerReadError::Unreadable { .. }) => {
            assert_eq!(error.reason(), Reason::UnreadableSource);
        }
        other => panic!("a directory at the transcript's path is Unreadable, found {other:?}"),
    }
    fs::remove_dir(&path).unwrap();
    fs::write(&path, &c5).unwrap();
    let after = complete(&mut reader, C5, P59);
    assert_oracle(&after, &oracle(&c5, C5), "C5 readable again");
    assert!(after.generation > before.generation);
}

#[test]
fn a2_errors_are_told_apart_by_variant_and_retry() {
    let home = Home::new();
    let mut reader = home.reader();
    match reader.read(&request(C5, P59, u64::MAX)) {
        Err(error @ LedgerReadError::Absent) => {
            assert_eq!(
                error.retry(),
                Retry::Retriable,
                "a transcript may yet appear"
            );
            assert_eq!(error.reason(), Reason::NotRecorded);
        }
        other => panic!("no transcript is Absent, found {other:?}"),
    }
    home.write(P59, C5, b"not json\n");
    match reader.read(&request(C5, P59, u64::MAX)) {
        Err(error @ LedgerReadError::Malformed { line: 1 }) => {
            assert_eq!(
                error.retry(),
                Retry::Terminal,
                "the same bytes stay malformed"
            );
            assert_eq!(error.reason(), Reason::MalformedRecord);
        }
        other => panic!("a malformed first line is Malformed at 1, found {other:?}"),
    }
    assert_eq!(reader.harness(), HarnessKind::ClaudeCode);
}

#[test]
fn a2_warm_and_appended_bytes_are_counted_with_their_verification() {
    let c5 = native(P59, C5);
    let home = Home::new();
    let head = first_lines(&c5, 30);
    home.write(P59, C5, &head);
    let mut reader = home.reader();
    let cold = read_through(&mut reader, C5, P59, u64::MAX).unwrap();
    assert_eq!(
        cold.1.iter().map(|c| c.content_bytes).sum::<u64>(),
        head.len() as u64
    );
    // Warm, unchanged: no content byte; the last 4 KiB before the consumed end re-proved
    // (Rule Jb: P2 is proved for Claude Code, the operator's ruling of 2026-10-29).
    let (warm, costs) = read_through(&mut reader, C5, P59, u64::MAX).unwrap();
    assert_eq!(warm, cold.0, "an unchanged source reads the same");
    assert_eq!(costs.iter().map(|c| c.content_bytes).sum::<u64>(), 0);
    assert_eq!(
        costs.iter().map(|c| c.verification_bytes).sum::<u64>(),
        4096,
        "an unchanged proved source re-reads its last 4 KiB, never its whole prefix"
    );
    // Appended: exactly the appended bytes, after the tail is proved again.
    let rest = &c5[head.len()..];
    home.append(P59, C5, rest);
    let (appended, costs) = read_through(&mut reader, C5, P59, u64::MAX).unwrap();
    assert_eq!(
        costs.iter().map(|c| c.content_bytes).sum::<u64>(),
        rest.len() as u64
    );
    assert_eq!(
        costs.iter().map(|c| c.verification_bytes).sum::<u64>(),
        4096
    );
    assert_oracle(&appended, &oracle(&c5, C5), "C5 after its append");
}

// ================================================================================================
// D5 — uncertain continuity; D2 — operands; D3 — subagent coverage
// ================================================================================================

#[test]
fn a4_a_mid_file_rewrite_outside_the_tail_is_the_accepted_residual_of_a_proved_harness() {
    // Native C5 lines 1-30 (30 153 bytes). Line 28 (offset 14 050) records output_tokens 76; it
    // is rewritten as 77 (same length) and line 31 appended — the last 4 096 bytes before the old
    // end are byte-identical. Claude Code only appends (P2), so the bounded check
    // (Rule Jb) does not look there by design: the rewrite is not seen, the reading keeps
    // the old record and adds the append. ADR-0050 records this as the accepted residual.
    let c5 = native(P59, C5);
    let head = first_lines(&c5, 30);
    let home = Home::new();
    let path = home.write(P59, C5, &head);
    let mut reader = home.reader();
    let before = complete(&mut reader, C5, P59);
    let mut lines: Vec<Vec<u8>> = head
        .split_inclusive(|b| *b == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
    lines[27] = String::from_utf8(lines[27].clone())
        .unwrap()
        .replace("\"output_tokens\":76", "\"output_tokens\":77")
        .into_bytes();
    let mut rewritten = lines.concat();
    assert_eq!(rewritten.len(), head.len());
    assert_ne!(
        rewritten, head,
        "the fixture holds the value this test rewrites"
    );
    let window = head.len() - 4096..head.len();
    assert_eq!(
        rewritten[window.clone()],
        head[window],
        "the last 4 096 bytes before the old end are untouched"
    );
    let line31 = first_lines(&c5[head.len()..], 1);
    rewritten.extend_from_slice(&line31);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    (&file).write_all(&rewritten).unwrap();
    drop(file);
    let (after, costs) = read_through(&mut reader, C5, P59, u64::MAX).unwrap();
    let mut unseen = head.clone();
    unseen.extend_from_slice(&line31);
    assert_oracle(
        &after,
        &oracle(&unseen, C5),
        "the residual: the old line 28 kept, line 31 added",
    );
    assert_eq!(after.generation, before.generation, "no rebuild: an append");
    assert_eq!(
        costs.iter().map(|c| c.verification_bytes).sum::<u64>(),
        4096
    );
}

#[test]
fn a4_a_rewrite_during_a_chunked_backfill_outside_the_tail_is_the_residual_too() {
    // C1's first 1 147 lines (1.2 MB) read in 64 KiB chunks; after the first chunk the file is
    // rewritten in place: line 26-27's output_tokens 443 → 444 (offset 20 869, already read,
    // same length) and a prompt appended. Rule Jc 6: a chunk of a build continues without proving
    // the bytes it already consumed (Rule Lc keeps that cycle's answer out of the book); the next
    // refresh proves only the tail (Rule Jb), which is unchanged: the residual, by design.
    let c1 = native(P59, C1);
    let head = first_lines(&c1, 1147);
    let home = Home::new();
    let path = home.write(P59, C1, &head);
    let mut reader = home.reader();
    let LedgerStep::InProgress { generation, .. } =
        reader.read(&request(C1, P59, 64 * 1024)).unwrap()
    else {
        panic!("64 KiB of 1 147 lines is not all of it");
    };
    let prompt = constructed_prompt(C1, "c0000000-0000-4000-8000-0000000000c1", "more");
    let mut rewritten = String::from_utf8(head.clone())
        .unwrap()
        .replace("\"output_tokens\":443", "\"output_tokens\":444")
        .into_bytes();
    assert_eq!(rewritten.len(), head.len());
    assert_ne!(rewritten, head);
    rewritten.extend_from_slice(prompt.as_bytes());
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    (&file).write_all(&rewritten).unwrap();
    drop(file);
    let (unproved, unproved_costs) = read_through(&mut reader, C1, P59, 64 * 1024).unwrap();
    assert_eq!(
        unproved_costs
            .iter()
            .map(|c| c.verification_bytes)
            .sum::<u64>(),
        0,
        "the cycle that continued a build proved nothing"
    );
    let mut mixed = head.clone();
    mixed.extend_from_slice(prompt.as_bytes());
    let (refreshed, costs) = read_through(&mut reader, C1, P59, 64 * 1024).unwrap();
    assert_eq!(
        refreshed, unproved,
        "the bounded refresh sees nothing to rebuild"
    );
    assert_oracle(&refreshed, &oracle(&mixed, C1), "C1: the residual mix");
    assert_eq!(refreshed.generation, generation);
    // C1's tail is verification (Rule Jb); each survivor laid for a Session C1's records name is an
    // ownership proof (Rule Fp, carry-over 1) and is booked as ownership, every byte stepped through.
    let survivors: u64 = claude_oracle::named_ids(&c1, C1)
        .unwrap()
        .iter()
        .map(|id| claude_oracle::survivor(id).len() as u64)
        .sum();
    assert_eq!(
        costs.iter().map(|c| c.verification_bytes).sum::<u64>(),
        4096
    );
    assert_eq!(
        costs.iter().map(|c| c.ownership_bytes).sum::<u64>(),
        survivors
    );
}

#[test]
fn a4_a_refresh_with_nothing_appended_reads_at_most_4_kib_per_transcript() {
    // C1 (1.2 MB) alone, and C7 with its subagent transcript: every transcript of the Session is
    // proved by its own tail.
    let c1 = native(P59, C1);
    let home = Home::new();
    home.write(P59, C1, &c1);
    home.write(P91, C7, &native(P91, C7));
    home.with_c7_subagent();
    let mut reader = home.reader();
    for (stem, folder, own) in [(C1, P59, 1_u64), (C7, P91, 2)] {
        // Transcripts of the Session: its own (and C7's subagent) and one survivor per Session
        // its first 32 records name (Home::write lays them).
        let bytes = native(folder, stem);
        let transcripts = own + claude_oracle::named_ids(&bytes, stem).unwrap().len() as u64;
        let (cold, _) = read_through(&mut reader, stem, folder, 256 * 1024).unwrap();
        for refresh in 0..3 {
            let (warm, costs) = read_through(&mut reader, stem, folder, 256 * 1024).unwrap();
            assert_eq!(warm, cold, "{stem}: refresh {refresh} reads the same");
            assert_eq!(costs.iter().map(|c| c.content_bytes).sum::<u64>(), 0);
            let verified: u64 = costs.iter().map(|c| c.verification_bytes).sum();
            assert!(
                verified <= 4096 * transcripts,
                "{stem}: refresh {refresh} verified {verified} bytes over {transcripts} transcript(s)"
            );
            assert!(verified > 0, "{stem}: the tail is still proved");
        }
    }
}

#[test]
fn a4_a_replacement_a_truncation_and_a_regrown_file_rebuild() {
    let c5 = native(P59, C5);
    let home = Home::new();
    let path = home.write(P59, C5, &c5);
    let mut reader = home.reader();
    let first = complete(&mut reader, C5, P59);
    // Replacement by rename with the very same bytes: a new inode is a new file.
    home.replace(P59, C5, &c5);
    let replaced = complete(&mut reader, C5, P59);
    assert!(
        replaced.generation > first.generation,
        "a new inode rebuilds"
    );
    assert_oracle(&replaced, &oracle(&c5, C5), "C5 replaced");
    // Truncation below the consumed end.
    let short = first_lines(&c5, 20);
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(short.len() as u64).unwrap();
    drop(file);
    let truncated = complete(&mut reader, C5, P59);
    assert!(
        truncated.generation > replaced.generation,
        "a shrink rebuilds"
    );
    assert_oracle(&truncated, &oracle(&short, C5), "C5 truncated");
    // Same inode, truncated to nothing and regrown past the consumed end with other bytes (C1's
    // first 40 lines under C5's id — constructed): the bytes under the consumed tail differ.
    let regrown = String::from_utf8(first_lines(&native(P59, C1), 40))
        .unwrap()
        .replace(C1, C5)
        .into_bytes();
    assert!(regrown.len() > short.len(), "regrown past the consumed end");
    let window = short.len() - short.len().min(4096)..short.len();
    assert_ne!(
        regrown[window.clone()],
        short[window],
        "other bytes inside the consumed tail window"
    );
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(0).unwrap();
    (&file).write_all(&regrown).unwrap();
    drop(file);
    home.lay_survivors(P59, C5, &regrown);
    let reread = complete(&mut reader, C5, P59);
    assert!(
        reread.generation > truncated.generation,
        "a changed tail rebuilds"
    );
    assert_oracle(&reread, &oracle(&regrown, C5), "C5 truncated and regrown");
}

/// One constructed transcript: a prompt and one Sonnet request whose usage `edit` has changed.
fn with_usage(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut usage = sonnet_usage();
    edit(&mut usage);
    let mut bytes =
        constructed_prompt(C5, "c0000000-0000-4000-8000-0000000000b1", "ask").into_bytes();
    bytes.extend_from_slice(
        constructed_assistant(
            C5,
            "msg_constructed_op",
            "claude-sonnet-5",
            &usage,
            "toolu_constructed_op",
        )
        .as_bytes(),
    );
    bytes
}

fn read_constructed(bytes: &[u8]) -> Result<LedgerReading, LedgerReadError> {
    let home = Home::new();
    home.write(P59, C5, bytes);
    read_through(&mut home.reader(), C5, P59, u64::MAX).map(|(reading, _)| reading)
}

#[test]
fn a2_a_counted_operand_that_is_absent_or_refused_is_never_zero_or_exact() {
    // Constructed (the native cut has no such record): Rule Op, per counted field.
    type Edit = fn(&mut serde_json::Value, &str);
    let variants: [(&str, Edit, Reason); 5] = [
        (
            "absent",
            |u, k| drop(u.as_object_mut().unwrap().remove(k)),
            Reason::NotRecorded,
        ),
        (
            "null",
            |u, k| u[k] = serde_json::Value::Null,
            Reason::NotRecorded,
        ),
        (
            "negative",
            |u, k| u[k] = serde_json::json!(-1),
            Reason::MalformedRecord,
        ),
        (
            "fractional",
            |u, k| u[k] = serde_json::json!(1.5),
            Reason::MalformedRecord,
        ),
        (
            "beyond u64",
            |u, k| u[k] = serde_json::from_str("18446744073709551616").unwrap(),
            Reason::MalformedRecord,
        ),
    ];
    let fields = [
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ];
    for key in fields {
        for (what, edit, reason) in variants {
            let bytes = with_usage(|u| edit(u, key));
            let reading = read_constructed(&bytes).unwrap();
            let facts = &reading.facts;
            let held = match key {
                "input_tokens" => &facts.input.fact,
                "output_tokens" => &facts.output.fact,
                "cache_read_input_tokens" => &facts.cache_read.fact,
                _ => &facts.cache_write.fact,
            };
            assert_eq!(*held, Fact::Unknown(reason), "{key} {what}: the fact");
            assert_eq!(
                facts.cost.fact,
                Fact::Unknown(reason),
                "{key} {what}: a cost with a missing or refused part is unknown, never priced"
            );
            assert_oracle(&reading, &oracle(&bytes, C5), &format!("{key} {what}"));
        }
    }
    // A wrong JSON type is the line's own malformation, not a number to refuse.
    let bytes = with_usage(|u| u["input_tokens"] = serde_json::json!("7"));
    assert!(matches!(
        read_constructed(&bytes),
        Err(LedgerReadError::Malformed { line: 2 })
    ));
    // A recorded zero stays a zero — and exact.
    let bytes = with_usage(|u| u["input_tokens"] = serde_json::json!(0));
    let reading = read_constructed(&bytes).unwrap();
    assert_eq!(reading.facts.input.fact, Fact::Exact(tokens(0)));
    assert_oracle(&reading, &oracle(&bytes, C5), "a recorded zero");
}

#[test]
fn a2_a_missing_identity_is_not_recorded_never_a_dropped_record() {
    // Constructed: each identity the facts are deduplicated or attributed by, absent in turn.
    let prompt = |uuid: Option<&str>| {
        let mut record: serde_json::Value = serde_json::from_str(
            constructed_prompt(C5, "c0000000-0000-4000-8000-0000000000b1", "ask").trim_end(),
        )
        .unwrap();
        match uuid {
            Some(uuid) => record["uuid"] = serde_json::json!(uuid),
            None => drop(record.as_object_mut().unwrap().remove("uuid")),
        }
        format!("{record}\n")
    };
    let request = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut record: serde_json::Value = serde_json::from_str(
            constructed_assistant(
                C5,
                "msg_constructed_op",
                "claude-sonnet-5",
                &sonnet_usage(),
                "toolu_constructed_op",
            )
            .trim_end(),
        )
        .unwrap();
        edit(&mut record);
        format!("{record}\n")
    };
    let plain = |_: &mut serde_json::Value| {};
    // An accepted prompt with no uuid cannot be deduplicated: turns unknown, not 0.
    let bytes = format!("{}{}", prompt(None), request(&plain)).into_bytes();
    let reading = read_constructed(&bytes).unwrap();
    assert_eq!(reading.facts.turns.fact, Fact::Unknown(Reason::NotRecorded));
    assert_oracle(&reading, &oracle(&bytes, C5), "a prompt without uuid");
    // A request with no message id cannot be deduplicated: its usage counts for no total, so
    // every token fact and the cost are unknown — not a total that silently leaves it out.
    let bytes = format!(
        "{}{}",
        prompt(Some("c0000000-0000-4000-8000-0000000000b1")),
        request(&|r| drop(r["message"].as_object_mut().unwrap().remove("id")))
    )
    .into_bytes();
    let reading = read_constructed(&bytes).unwrap();
    assert_eq!(reading.facts.input.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(reading.facts.cost.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
    assert_oracle(
        &reading,
        &oracle(&bytes, C5),
        "a request without message id",
    );
    // A tool_use with no id cannot be counted once: tool calls unknown.
    let bytes = format!(
        "{}{}",
        prompt(Some("c0000000-0000-4000-8000-0000000000b1")),
        request(&|r| drop(
            r["message"]["content"][0]
                .as_object_mut()
                .unwrap()
                .remove("id")
        ))
    )
    .into_bytes();
    let reading = read_constructed(&bytes).unwrap();
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_oracle(&reading, &oracle(&bytes, C5), "a tool_use without id");
    // A request that names no Session cannot be attributed to this one.
    let bytes = format!(
        "{}{}",
        prompt(Some("c0000000-0000-4000-8000-0000000000b1")),
        request(&|r| drop(r.as_object_mut().unwrap().remove("sessionId")))
    )
    .into_bytes();
    let reading = read_constructed(&bytes).unwrap();
    for fact in [&reading.facts.input.fact, &reading.facts.output.fact] {
        assert_eq!(*fact, Fact::Unknown(Reason::NotRecorded));
    }
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_oracle(&reading, &oracle(&bytes, C5), "a request without sessionId");
    // An identity of the wrong type is the line's own malformation.
    let bytes = format!(
        "{}{}",
        prompt(None).replace("\"origin\"", "\"uuid\":7,\"origin\""),
        request(&plain)
    )
    .into_bytes();
    assert!(matches!(
        read_constructed(&bytes),
        Err(LedgerReadError::Malformed { line: 1 })
    ));
}

#[test]
fn a2_a_checkpoint_that_names_no_usage_proves_nothing_and_a_refused_count_is_unknown() {
    // Native C7 lines 1-61, then its line 62 (the exit checkpoint) edited.
    let main = native(P91, C7);
    let line62: serde_json::Value =
        serde_json::from_slice(main.split(|b| *b == b'\n').nth(61).unwrap()).unwrap();
    let with = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut record = line62.clone();
        edit(&mut record);
        let mut bytes = first_lines(&main, 61);
        bytes.extend_from_slice(format!("{record}\n").as_bytes());
        bytes
    };
    // No `modelUsage`: the checkpoint is not a proved boundary — tokens and cost unknown (never
    // the zero totals an absent sum would give), the checkpoint itself kept inspectable.
    let bytes = with(&|r| drop(r.as_object_mut().unwrap().remove("modelUsage")));
    let home = Home::new();
    home.write(P91, C7, &bytes);
    home.with_c7_subagent();
    let reading = complete(&mut home.reader(), C7, P91);
    assert_eq!(reading.facts.input.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(
        reading.facts.reasoning.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(reading.facts.cost.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(reading.facts.checkpoint.as_ref().map(|c| c.line), Some(62));
    let sub = Home::c7_subagent();
    assert_oracle(
        &reading,
        &claude_oracle::expect(&bytes, C7, &[Subagent { jsonl: &sub }]).unwrap(),
        "C7 with a checkpoint that has no modelUsage",
    );
    // A negative count inside `modelUsage`: the checkpoint's cost is still its own exact
    // number, but the token total it feeds is unknown — malformed, not 0.
    let bytes = with(&|r| {
        let usage = r["modelUsage"].as_object_mut().unwrap();
        let first = usage.keys().next().unwrap().clone();
        usage.get_mut(&first).unwrap()["inputTokens"] = serde_json::json!(-5);
    });
    let home = Home::new();
    home.write(P91, C7, &bytes);
    home.with_c7_subagent();
    let reading = complete(&mut home.reader(), C7, P91);
    assert_eq!(
        reading.facts.input.fact,
        Fact::Unknown(Reason::MalformedRecord)
    );
    assert_eq!(reading.facts.cost.fact, Fact::Exact(c7_cost()));
    assert_oracle(
        &reading,
        &claude_oracle::expect(&bytes, C7, &[Subagent { jsonl: &sub }]).unwrap(),
        "C7 with a negative modelUsage count",
    );
    // A recorded cost near the old u64 nano-USD bound is representable: money is an exact
    // 128-bit decimal (D19), so it reads Exact, never refused or clamped.
    let bytes = with(&|r| r["totalCostUSD"] = serde_json::json!(18_446_744_073.709_553));
    let home = Home::new();
    home.write(P91, C7, &bytes);
    home.with_c7_subagent();
    let reading = complete(&mut home.reader(), C7, P91);
    assert!(
        matches!(reading.facts.cost.fact, Fact::Exact(_)),
        "a cost of 18446744073.709553 is representable: {:?}",
        reading.facts.cost.fact
    );
    assert_oracle(
        &reading,
        &claude_oracle::expect(&bytes, C7, &[Subagent { jsonl: &sub }]).unwrap(),
        "C7 with a checkpoint cost beyond u64 nano-USD",
    );
}

#[test]
fn a1_a_subagent_message_after_the_checkpoint_is_unknown_until_the_main_transcript_resumes() {
    // C7 (native): the forked subagent was launched, and wrote everything, before the exit
    // checkpoint; its cost is inside Claude Code's number.
    let home = Home::new();
    let main = native(P91, C7);
    home.write(P91, C7, &main);
    home.with_c7_subagent();
    let mut reader = home.reader();
    let at_exit = complete(&mut reader, C7, P91);
    assert_eq!(at_exit.facts.cost.fact, Fact::Exact(c7_cost()));
    // Constructed (the native cut has no subagent that writes after its parent's checkpoint): the
    // already-launched subagent appends one priced request stamped after the checkpoint, and
    // the main transcript has not resumed — whether the checkpoint holds it is not provable.
    let sub_path = home.c7_subagent_path();
    let record = constructed_assistant(
        C7,
        "msg_constructed_sub_1",
        "claude-sonnet-5",
        &sonnet_usage(),
        "toolu_constructed_sub_1",
    );
    let mut sub = Home::c7_subagent();
    sub.extend_from_slice(record.as_bytes());
    let mut file = fs::OpenOptions::new().append(true).open(&sub_path).unwrap();
    file.write_all(record.as_bytes()).unwrap();
    drop(file);
    let ambiguous = complete(&mut reader, C7, P91);
    for fact in [
        &ambiguous.facts.input.fact,
        &ambiguous.facts.output.fact,
        &ambiguous.facts.cache_read.fact,
        &ambiguous.facts.cache_write.fact,
        &ambiguous.facts.reasoning.fact,
    ] {
        assert_eq!(
            *fact,
            Fact::Unknown(Reason::NotRecorded),
            "ambiguous coverage: neither the old exact total nor a silently smaller one"
        );
    }
    assert_eq!(
        ambiguous.facts.cost.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    let timed = timing(&ambiguous);
    for busy in [&timed.model.busy.fact, &timed.tool.busy.fact] {
        assert!(
            !matches!(busy, Fact::Exact(_)),
            "ambiguous coverage: the checkpoint is not the busy"
        );
    }
    assert_eq!(
        ambiguous.facts.checkpoint.as_ref().map(|c| c.line),
        Some(62),
        "the checkpoint stays inspectable"
    );
    assert_eq!(ambiguous.facts.tool_calls.fact, Fact::Exact(23));
    assert_oracle(
        &ambiguous,
        &claude_oracle::expect(&main, C7, &[Subagent { jsonl: &sub }]).unwrap(),
        "C7 with a subagent request after the checkpoint",
    );
    // The main transcript resumes (constructed prompt stamped before the subagent's request):
    // the request is now provably after the checkpoint — checkpoint plus it, estimated.
    let prompt = constructed_prompt(C7, "c0000000-0000-4000-8000-0000000000e1", "again");
    home.append(P91, C7, prompt.as_bytes());
    let resumed = complete(&mut reader, C7, P91);
    assert_eq!(
        resumed.facts.cost.fact,
        Fact::Estimated(
            c7_cost()
                .checked_add(Usd::from_nanos(SONNET_USAGE_NANOS))
                .unwrap()
        )
    );
    assert_eq!(
        resumed.facts.cost.source,
        FactSource::CheckpointAndPriceTable
    );
    let mut resumed_main = main.clone();
    resumed_main.extend_from_slice(prompt.as_bytes());
    assert_oracle(
        &resumed,
        &claude_oracle::expect(&resumed_main, C7, &[Subagent { jsonl: &sub }]).unwrap(),
        "C7 resumed after a subagent request",
    );
}

/// Edits one constructed record (a JSON line) and returns it as a line again.
fn edited(line: &str, edit: impl FnOnce(&mut serde_json::Value)) -> String {
    let mut record: serde_json::Value = serde_json::from_str(line.trim_end()).unwrap();
    edit(&mut record);
    format!("{record}\n")
}

fn stamped(line: &str, at: &str) -> String {
    edited(line, |r| r["timestamp"] = serde_json::json!(at))
}

/// A constructed own-Session main request: one tool call, `sonnet_usage()`, stamped `at`.
fn main_request(id: &str, at: &str) -> String {
    stamped(
        &constructed_assistant(
            C5,
            id,
            "claude-sonnet-5",
            &sonnet_usage(),
            &format!("toolu_{id}"),
        ),
        at,
    )
}

/// A constructed subagent request fragment (`isSidechain`), `sonnet_usage()`, stamped `at`.
fn subagent_request(id: &str, at: &str) -> String {
    edited(&main_request(id, at), |r| {
        r["isSidechain"] = serde_json::json!(true);
    })
}

/// A constructed `cost-state` of `requests` Sonnet requests (`sonnet_usage()` each), the same
/// `startTime` every time (cumulative: ADR-0049 decision 3).
fn checkpoint_of(requests: u64, total_cost: f64) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "cost-state", "sessionId": C5, "totalCostUSD": total_cost,
            "totalAPIDuration": 1000, "totalToolDuration": 500, "startTime": 1_769_816_148_805_u64,
            "modelUsage": {"claude-sonnet-5": {
                "inputTokens": 3 * requests, "outputTokens": 100 * requests, "thinkingTokens": 0,
                "cacheReadInputTokens": 40_000 * requests,
                "cacheCreationInputTokens": 1_000 * requests, "webSearchRequests": 0,
                "costUSD": total_cost,
            }},
            "hasUnknownModelCost": false,
        })
    )
}

fn timed_prompt(uuid: &str, at: &str) -> String {
    stamped(&constructed_prompt(C5, uuid, "ask"), at)
}

fn write_subagent(home: &Home, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = home
        .transcript(P59, C5)
        .with_extension("")
        .join("subagents");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn append_to(path: &Path, bytes: &str) {
    let mut file = fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes.as_bytes()).unwrap();
}

#[test]
fn a1_a_repeated_subagent_message_is_not_charged_again_across_the_checkpoint() {
    // Constructed (the native cut has no subagent that appends to a message after the main
    // transcript resumed past a checkpoint): ADR-0049's subagent coverage — a message is
    // owned by *every fragment* of its id. Timeline: the main request is stamped 00:00:02, the
    // checkpoint follows, the main transcript resumes at 00:00:10.
    let before = format!(
        "{}{}{}",
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b1",
            "2026-02-01T00:00:00.000Z"
        ),
        main_request("msg_main_1", "2026-02-01T00:00:02.000Z"),
        checkpoint_of(2, 0.026_012),
    );
    let resume = timed_prompt(
        "c0000000-0000-4000-8000-0000000000b2",
        "2026-02-01T00:00:10.000Z",
    );
    // X was written at 00:00:01, before the checkpoint: it is inside Claude Code's number.
    let x_early = subagent_request("msg_sub_x", "2026-02-01T00:00:01.000Z");
    let home = Home::new();
    home.write(P59, C5, before.as_bytes());
    let sub_path = write_subagent(&home, "agent-a.jsonl", x_early.as_bytes());
    let mut reader = home.reader();
    let covered = complete(&mut reader, C5, P59);
    assert_eq!(
        covered.facts.cost.fact,
        Fact::Exact(Usd::from_nanos(26_012_000))
    );
    assert_eq!(covered.facts.cost.source, FactSource::Checkpoint);
    assert_eq!(covered.facts.input.fact, Fact::Exact(tokens(6)));
    assert_oracle(
        &covered,
        &claude_oracle::expect(
            before.as_bytes(),
            C5,
            &[Subagent {
                jsonl: x_early.as_bytes(),
            }],
        )
        .unwrap(),
        "a covered subagent message, nothing after the checkpoint",
    );
    // The main transcript resumes and the subagent appends **the same message** again (same
    // id, unchanged usage — a duplicated fragment, not a new request), stamped after the
    // resumption. Its first fragment is inside the checkpoint and its last is after it: the
    // message straddles, so whether the checkpoint holds the later fragment's delta is not
    // provable — unknown, never the whole usage charged a second time.
    home.append(P59, C5, resume.as_bytes());
    let x_late = subagent_request("msg_sub_x", "2026-02-01T00:00:11.000Z");
    append_to(&sub_path, &x_late);
    let ambiguous = complete(&mut reader, C5, P59);
    let main = format!("{before}{resume}");
    let sub = format!("{x_early}{x_late}");
    for fact in [
        &ambiguous.facts.input.fact,
        &ambiguous.facts.output.fact,
        &ambiguous.facts.cache_read.fact,
        &ambiguous.facts.cache_write.fact,
        &ambiguous.facts.reasoning.fact,
    ] {
        assert_eq!(*fact, Fact::Unknown(Reason::NotRecorded));
    }
    assert_eq!(
        ambiguous.facts.cost.fact,
        Fact::Unknown(Reason::NotRecorded),
        "never the checkpoint's 26 012 000 plus the whole message again"
    );
    assert_oracle(
        &ambiguous,
        &claude_oracle::expect(
            main.as_bytes(),
            C5,
            &[Subagent {
                jsonl: sub.as_bytes(),
            }],
        )
        .unwrap(),
        "a subagent message with a fragment on each side of the checkpoint",
    );
    // The control: a **new** id stamped after the resumption is provably the tail.
    let home = Home::new();
    home.write(P59, C5, format!("{before}{resume}").as_bytes());
    let y = subagent_request("msg_sub_y", "2026-02-01T00:00:12.000Z");
    write_subagent(&home, "agent-a.jsonl", format!("{x_early}{y}").as_bytes());
    let tail = complete(&mut home.reader(), C5, P59);
    assert_eq!(
        tail.facts.cost.fact,
        Fact::Estimated(Usd::from_nanos(26_012_000 + SONNET_USAGE_NANOS))
    );
    assert_eq!(tail.facts.input.fact, Fact::Estimated(tokens(9)));
    assert_oracle(
        &tail,
        &claude_oracle::expect(
            main.as_bytes(),
            C5,
            &[Subagent {
                jsonl: format!("{x_early}{y}").as_bytes(),
            }],
        )
        .unwrap(),
        "a new subagent message after the resumption",
    );
}

#[test]
fn a1_a_repeated_subagent_message_across_several_checkpoints_is_unknown_not_doubled() {
    // Constructed: two checkpoints (cumulative, one startTime). X is written at 00:00:01 (inside
    // the first), Z at 00:00:11 (between the two, so inside the last), the main transcript
    // resumes at 00:00:20.
    let main = format!(
        "{}{}{}{}{}{}{}",
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b1",
            "2026-02-01T00:00:00.000Z"
        ),
        main_request("msg_main_1", "2026-02-01T00:00:02.000Z"),
        checkpoint_of(2, 0.026_012),
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b2",
            "2026-02-01T00:00:05.000Z"
        ),
        main_request("msg_main_2", "2026-02-01T00:00:12.000Z"),
        checkpoint_of(4, 0.052_024),
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b3",
            "2026-02-01T00:00:20.000Z"
        ),
    );
    let x = subagent_request("msg_sub_x", "2026-02-01T00:00:01.000Z");
    let z = subagent_request("msg_sub_z", "2026-02-01T00:00:11.000Z");
    let sub = format!("{x}{z}");
    let home = Home::new();
    home.write(P59, C5, main.as_bytes());
    let sub_path = write_subagent(&home, "agent-a.jsonl", sub.as_bytes());
    let mut reader = home.reader();
    let exact = complete(&mut reader, C5, P59);
    assert_eq!(
        exact.facts.cost.fact,
        Fact::Exact(Usd::from_nanos(52_024_000)),
        "both messages are inside the last checkpoint and nothing was re-written"
    );
    assert_eq!(exact.facts.input.fact, Fact::Exact(tokens(12)));
    assert_oracle(
        &exact,
        &claude_oracle::expect(
            main.as_bytes(),
            C5,
            &[Subagent {
                jsonl: sub.as_bytes(),
            }],
        )
        .unwrap(),
        "two covered subagent messages under two checkpoints",
    );
    // Each message is repeated after the resumption, unchanged.
    let again = format!(
        "{}{}",
        subagent_request("msg_sub_x", "2026-02-01T00:00:21.000Z"),
        subagent_request("msg_sub_z", "2026-02-01T00:00:22.000Z")
    );
    append_to(&sub_path, &again);
    let ambiguous = complete(&mut reader, C5, P59);
    assert_eq!(
        ambiguous.facts.cost.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(
        ambiguous.facts.input.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    let sub = format!("{sub}{again}");
    assert_oracle(
        &ambiguous,
        &claude_oracle::expect(
            main.as_bytes(),
            C5,
            &[Subagent {
                jsonl: sub.as_bytes(),
            }],
        )
        .unwrap(),
        "repeated subagent messages under two checkpoints",
    );
}

/// A constructed own-Session request fragment of message `id`, `sonnet_usage()` with its output
/// tokens set to `output`, stamped `at`.
fn fragment(id: &str, output: u64, at: &str) -> String {
    edited(&main_request(id, at), |r| {
        r["message"]["usage"]["output_tokens"] = serde_json::json!(output);
    })
}

/// A constructed own-Session `system/compact_boundary` record stamped `at`.
fn compact_boundary(uuid: &str, at: &str) -> String {
    format!(
        "{}\n",
        serde_json::json!({
            "type": "system", "subtype": "compact_boundary", "sessionId": C5, "uuid": uuid,
            "isSidechain": false, "timestamp": at, "content": "Conversation compacted",
            "compactMetadata": {"trigger": "manual", "preTokens": 41_103, "postTokens": 100},
        })
    )
}

#[test]
fn a1_a_human_prompt_of_another_session_is_not_this_sessions_turn() {
    // Constructed (the native cut has no fork that copied an ancestor's records): two accepted
    // human prompts with distinct uuids, one recorded under this Session's id and one under an
    // ancestor's. Only the own prompt is a turn of this Session's level (Q10, ADR-0049).
    let foreign = edited(
        &constructed_prompt(
            C5,
            "c0000000-0000-4000-8000-0000000000f2",
            "copied from the ancestor",
        ),
        |r| r["sessionId"] = serde_json::json!("ancestor-session"),
    );
    let own = constructed_prompt(C5, "c0000000-0000-4000-8000-0000000000f1", "ask");
    for (what, bytes) in [
        ("foreign prompt last", format!("{own}{foreign}")),
        ("foreign prompt first", format!("{foreign}{own}")),
    ] {
        let reading = read_constructed(bytes.as_bytes()).unwrap();
        assert_eq!(reading.facts.turns.fact, Fact::Exact(1), "{what}");
        assert_oracle(&reading, &oracle(bytes.as_bytes(), C5), what);
    }
}

#[test]
fn a1_a_later_fragment_of_one_message_replaces_the_earlier_counters_once() {
    // Constructed: Claude Code streams one message as several records of one `message.id`, the
    // usage growing (output 3, then 7). The message is charged once, at its last counters —
    // neither 3, nor 7 + 3 — in a whole file and across an append (ADR-0049).
    let prompt = timed_prompt(
        "c0000000-0000-4000-8000-0000000000a1",
        "2026-02-01T00:00:00.000Z",
    );
    let first = fragment("msg_stream", 3, "2026-02-01T00:00:01.000Z");
    let second = fragment("msg_stream", 7, "2026-02-01T00:00:01.500Z");
    // 3 · 2 000 + 7 · 10 000 + 40 000 · 200 + 1 000 · 4 000 nano-USD.
    let final_cost = 6_000 + 70_000 + 8_000_000 + 4_000_000;

    let whole = format!("{prompt}{first}{second}");
    let reading = read_constructed(whole.as_bytes()).unwrap();
    assert_eq!(reading.facts.output.fact, Fact::Exact(tokens(7)));
    assert_eq!(reading.facts.input.fact, Fact::Exact(tokens(3)));
    assert_eq!(
        reading.facts.cost.fact,
        Fact::Estimated(Usd::from_nanos(final_cost)),
        "the estimate prices the final counters once"
    );
    assert_oracle(&reading, &oracle(whole.as_bytes(), C5), "two fragments");

    let home = Home::new();
    let path = home.write(P59, C5, format!("{prompt}{first}").as_bytes());
    let mut reader = home.reader();
    assert_eq!(
        complete(&mut reader, C5, P59).facts.output.fact,
        Fact::Exact(tokens(3))
    );
    append_to(&path, &second);
    let appended = complete(&mut reader, C5, P59);
    assert_eq!(appended.facts.output.fact, Fact::Exact(tokens(7)));
    assert_eq!(
        appended.facts.cost.fact,
        Fact::Estimated(Usd::from_nanos(final_cost))
    );
    assert_oracle(
        &appended,
        &oracle(whole.as_bytes(), C5),
        "appended fragment",
    );
}

#[test]
fn a1_checkpoints_of_different_start_times_prove_no_cumulative_total() {
    // Constructed: `cost-state` totals are cumulative only while every checkpoint of the Session
    // shares one `startTime` (ADR-0049 decision 3). A changed
    // `startTime` is an accounting reset: the current total is unknown, the latest checkpoint
    // stays inspectable.
    let bytes = |second_start: u64| {
        format!(
            "{}{}{}{}{}{}",
            timed_prompt(
                "c0000000-0000-4000-8000-0000000000b1",
                "2026-02-01T00:00:00.000Z"
            ),
            main_request("msg_one", "2026-02-01T00:00:01.000Z"),
            checkpoint_of(1, 0.013_006),
            timed_prompt(
                "c0000000-0000-4000-8000-0000000000b2",
                "2026-02-01T00:00:05.000Z"
            ),
            main_request("msg_two", "2026-02-01T00:00:06.000Z"),
            edited(&checkpoint_of(2, 0.026_012), |r| r["startTime"] =
                serde_json::json!(second_start)),
        )
        .into_bytes()
    };
    let same = bytes(1_769_816_148_805);
    let control = read_constructed(&same).unwrap();
    assert_eq!(money(&control.facts.cost.fact), "exact 0.026012", "control");
    assert_oracle(&control, &oracle(&same, C5), "one startTime");

    let reset = bytes(1_769_816_999_999);
    let reading = read_constructed(&reset).unwrap();
    assert_eq!(
        reading.facts.cost.fact,
        Fact::Unknown(Reason::NotRecorded),
        "a total across a changed startTime is not proved"
    );
    let checkpoint = reading
        .facts
        .checkpoint
        .as_ref()
        .expect("latest checkpoint");
    assert_eq!(money(&checkpoint.cost), "exact 0.026012");
    assert_oracle(&reading, &oracle(&reset, C5), "changed startTime");
}

#[test]
fn a1_a_compaction_after_the_latest_request_leaves_no_current_context_or_model() {
    // Constructed (interval right after `/compact`; the native fixture's compaction is followed
    // by later requests): the last request's size is no longer the context, and its model is not
    // known to be current, until a fresh request is recorded (ADR-0049).
    let before = format!(
        "{}{}",
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000c1",
            "2026-02-01T00:00:00.000Z"
        ),
        main_request("msg_before", "2026-02-01T00:00:01.000Z"),
    );
    let boundary = compact_boundary(
        "c0000000-0000-4000-8000-0000000000c2",
        "2026-02-01T00:00:02.000Z",
    );
    let home = Home::new();
    let path = home.write(P59, C5, before.as_bytes());
    let mut reader = home.reader();
    let read = complete(&mut reader, C5, P59);
    assert_eq!(read.facts.context_used.fact, Fact::Exact(tokens(41_003)));
    assert!(matches!(read.facts.model.fact, Fact::Exact(_)));

    append_to(&path, &boundary);
    let compacted = complete(&mut reader, C5, P59);
    assert_eq!(
        compacted.facts.context_used.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(
        compacted.facts.model.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(
        compacted.facts.input.fact,
        Fact::Exact(tokens(3)),
        "cumulative usage survives the compaction"
    );
    let so_far = format!("{before}{boundary}");
    assert_oracle(
        &compacted,
        &oracle(so_far.as_bytes(), C5),
        "after the boundary",
    );

    let fresh = main_request("msg_after", "2026-02-01T00:00:03.000Z");
    append_to(&path, &fresh);
    let recovered = complete(&mut reader, C5, P59);
    assert_eq!(
        recovered.facts.context_used.fact,
        Fact::Exact(tokens(41_003))
    );
    assert_eq!(
        recovered.facts.model.fact,
        Fact::Exact(ModelName {
            provider: None,
            model: "claude-sonnet-5".to_owned(),
        })
    );
    let all = format!("{so_far}{fresh}");
    assert_oracle(&recovered, &oracle(all.as_bytes(), C5), "fresh request");
}

#[test]
fn a2_a_missing_or_malformed_record_structure_is_never_a_silent_zero() {
    // Constructed (Rule St): each container a fact is read through, absent or of
    // the wrong JSON type in turn. Expected values are literal, not only the oracle's: the first
    // oracle read all of these as zero totals.
    let ask = constructed_prompt(C5, "c0000000-0000-4000-8000-0000000000b1", "ask");
    let request = |edit: &dyn Fn(&mut serde_json::Value)| {
        edited(
            &constructed_assistant(
                C5,
                "msg_constructed_op",
                "claude-sonnet-5",
                &sonnet_usage(),
                "toolu_constructed_op",
            ),
            |r| edit(r),
        )
    };
    let prompt = |edit: &dyn Fn(&mut serde_json::Value)| edited(&ask, |r| edit(r));
    let drop_key = |path: &'static [&'static str]| {
        move |r: &mut serde_json::Value| {
            let mut at = r;
            for key in &path[..path.len() - 1] {
                at = &mut at[*key];
            }
            drop(at.as_object_mut().unwrap().remove(path[path.len() - 1]));
        }
    };
    let usage_unknown = |reading: &LedgerReading| {
        for fact in [
            &reading.facts.input.fact,
            &reading.facts.output.fact,
            &reading.facts.cache_read.fact,
            &reading.facts.cache_write.fact,
            &reading.facts.reasoning.fact,
        ] {
            assert_eq!(*fact, Fact::Unknown(Reason::NotRecorded));
        }
        assert_eq!(reading.facts.cost.fact, Fact::Unknown(Reason::NotRecorded));
    };
    let check = |what: &str, prompt: &str, request: String| {
        let bytes = format!("{prompt}{request}").into_bytes();
        let reading = read_constructed(&bytes).unwrap();
        assert_oracle(&reading, &oracle(&bytes, C5), what);
        reading
    };
    let malformed = |what: &str, prompt: &str, request: String, line: u64| {
        let bytes = format!("{prompt}{request}").into_bytes();
        assert!(
            matches!(read_constructed(&bytes), Err(LedgerReadError::Malformed { line: l }) if l == line),
            "{what}: a wrong-typed container is the line's own malformation"
        );
    };
    let plain_request = request(&|_| {});
    let plain_prompt = ask.clone();

    // An assistant record with no `message`: nothing says whether it was a request, so every
    // usage-derived fact and the tool calls are not recorded — never zero.
    let reading = check(
        "no message",
        &plain_prompt,
        request(&|r| drop(r.as_object_mut().unwrap().remove("message"))),
    );
    usage_unknown(&reading);
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
    malformed(
        "message a string",
        &plain_prompt,
        request(&|r| r["message"] = serde_json::json!("x")),
        2,
    );
    // No model: the usage is attributed by its message id and stays recorded; only the cost and
    // the model are not recorded.
    for edit in [
        Box::new(drop_key(&["message", "model"])) as Box<dyn Fn(&mut serde_json::Value)>,
        Box::new(|r: &mut serde_json::Value| r["message"]["model"] = serde_json::Value::Null),
    ] {
        let reading = check("no model", &plain_prompt, request(&*edit));
        assert_eq!(reading.facts.input.fact, Fact::Exact(tokens(3)));
        assert_eq!(reading.facts.output.fact, Fact::Exact(tokens(100)));
        assert_eq!(reading.facts.cache_read.fact, Fact::Exact(tokens(40_000)));
        assert_eq!(reading.facts.cache_write.fact, Fact::Exact(tokens(1_000)));
        assert_eq!(reading.facts.reasoning.fact, Fact::Exact(tokens(0)));
        assert_eq!(reading.facts.cost.fact, Fact::Unknown(Reason::NotRecorded));
        assert_eq!(reading.facts.model.fact, Fact::Unknown(Reason::NotRecorded));
        assert_eq!(reading.facts.context_used.fact, Fact::Exact(tokens(41_003)));
        assert_eq!(reading.facts.tool_calls.fact, Fact::Exact(1));
    }
    malformed(
        "model a number",
        &plain_prompt,
        request(&|r| r["message"]["model"] = serde_json::json!(7)),
        2,
    );
    // The tool-use container: no `content` or a block with no `type` leaves the tool calls not
    // recorded (the usage beside them is recorded and stays); another JSON type is malformed.
    let reading = check(
        "no content",
        &plain_prompt,
        request(&drop_key(&["message", "content"])),
    );
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(reading.facts.input.fact, Fact::Exact(tokens(3)));
    let reading = check(
        "a block with no type",
        &plain_prompt,
        request(&|r| {
            drop(
                r["message"]["content"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("type"),
            );
        }),
    );
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(reading.facts.input.fact, Fact::Exact(tokens(3)));
    malformed(
        "content a number",
        &plain_prompt,
        request(&|r| r["message"]["content"] = serde_json::json!(5)),
        2,
    );
    malformed(
        "a block that is not an object",
        &plain_prompt,
        request(&|r| r["message"]["content"] = serde_json::json!([7])),
        2,
    );
    malformed(
        "a block type that is a number",
        &plain_prompt,
        request(&|r| r["message"]["content"][0]["type"] = serde_json::json!(3)),
        2,
    );
    // A user record: the markers a turn is decided by.
    malformed(
        "origin a string",
        &prompt(&|r| r["origin"] = serde_json::json!("x")),
        plain_request.clone(),
        1,
    );
    malformed(
        "origin.kind a number",
        &prompt(&|r| r["origin"] = serde_json::json!({"kind": 7})),
        plain_request.clone(),
        1,
    );
    malformed(
        "promptSource a number",
        &prompt(&|r| {
            drop(r.as_object_mut().unwrap().remove("origin"));
            r["promptSource"] = serde_json::json!(3);
        }),
        plain_request.clone(),
        1,
    );
    malformed(
        "type a number",
        &prompt(&|r| r["type"] = serde_json::json!(7)),
        plain_request.clone(),
        1,
    );
    malformed(
        "an unmarked content that is a number",
        &prompt(&|r| {
            let record = r.as_object_mut().unwrap();
            drop((record.remove("origin"), record.remove("promptSource")));
            r["message"]["content"] = serde_json::json!(5);
        }),
        plain_request.clone(),
        1,
    );
    for (what, edit) in [
        (
            "origin with no kind",
            Box::new(|r: &mut serde_json::Value| r["origin"] = serde_json::json!({}))
                as Box<dyn Fn(&mut serde_json::Value)>,
        ),
        (
            "unmarked, no message",
            Box::new(|r: &mut serde_json::Value| {
                let record = r.as_object_mut().unwrap();
                drop((
                    record.remove("origin"),
                    record.remove("promptSource"),
                    record.remove("message"),
                ));
            }),
        ),
        (
            "unmarked, no content",
            Box::new(|r: &mut serde_json::Value| {
                let record = r.as_object_mut().unwrap();
                drop((record.remove("origin"), record.remove("promptSource")));
                drop(r["message"].as_object_mut().unwrap().remove("content"));
            }),
        ),
    ] {
        let reading = check(what, &prompt(&*edit), plain_request.clone());
        assert_eq!(
            reading.facts.turns.fact,
            Fact::Unknown(Reason::NotRecorded),
            "{what}: a turn that cannot be classified is not recorded, never 0"
        );
    }
    // The same holds in a subagent transcript: a record with no `message` is not recorded; one
    // with a wrong-typed `message` is the file's malformation (reported as line 0).
    let sub_read = |sub: &str| {
        let home = Home::new();
        home.write(P59, C5, format!("{ask}{plain_request}").as_bytes());
        write_subagent(&home, "agent-a.jsonl", sub.as_bytes());
        read_through(&mut home.reader(), C5, P59, u64::MAX).map(|(reading, _)| reading)
    };
    let sub = edited(
        &subagent_request("msg_sub_x", "2026-02-01T00:00:03.000Z"),
        |r| {
            drop(r.as_object_mut().unwrap().remove("message"));
        },
    );
    let reading = sub_read(&sub).unwrap();
    usage_unknown(&reading);
    assert_eq!(
        reading.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    let sub = edited(
        &subagent_request("msg_sub_x", "2026-02-01T00:00:03.000Z"),
        |r| {
            r["message"] = serde_json::json!(5);
        },
    );
    assert!(matches!(
        sub_read(&sub),
        Err(LedgerReadError::Malformed { line: 0 })
    ));
}

#[test]
fn a2_a_marker_of_the_wrong_type_is_malformed_on_every_record_whatever_its_class() {
    // Constructed (Rule Mk, D18). The complete marker set — `isSidechain`, `isMeta`,
    // `isCompactSummary`, `isApiErrorMessage` — with `type` and `sessionId`, is read on EVERY record
    // before any shortcut: an API error, a synthetic request, a sidechain request, an ownerless or
    // foreign-owned record, a tool result, `system`, `cost-state` and an unknown type are all
    // records a lazy `a || b` or an early `return` would have skipped. The first oracle counted an
    // `isMeta: 7` assistant as a request (input 100) and an API-error assistant with
    // `isSidechain: 7` as a clean zero. Expected values are literal, in the main transcript and in
    // a subagent's.
    let ask = constructed_prompt(C5, "c0000000-0000-4000-8000-0000000000b1", "ask");
    let request = constructed_assistant(
        C5,
        "msg_constructed_mk",
        "claude-sonnet-5",
        &sonnet_usage(),
        "toolu_constructed_mk",
    );
    let classes: Vec<(&str, String)> = vec![
        ("own request", request.clone()),
        (
            "API error",
            edited(&request, |r| {
                r["isApiErrorMessage"] = serde_json::json!(true);
            }),
        ),
        (
            "synthetic",
            edited(&request, |r| {
                r["message"]["model"] = serde_json::json!("<synthetic>");
            }),
        ),
        (
            "sidechain",
            edited(&request, |r| r["isSidechain"] = serde_json::json!(true)),
        ),
        (
            "ownerless",
            edited(&request, |r| {
                drop(r.as_object_mut().unwrap().remove("sessionId"));
            }),
        ),
        (
            "foreign-owned",
            edited(&request, |r| {
                r["sessionId"] = serde_json::json!("another-session");
            }),
        ),
        (
            "own tool result",
            edited(&ask, |r| {
                r["message"]["content"] = serde_json::json!([
                    {"type": "tool_result", "tool_use_id": "toolu_constructed_mk", "content": "x"}
                ]);
            }),
        ),
        (
            "system",
            format!(
                "{}\n",
                serde_json::json!({
                    "type": "system", "subtype": "turn_duration", "sessionId": C5,
                    "durationMs": 5, "timestamp": "2026-02-01T00:00:00.000Z",
                })
            ),
        ),
        ("cost-state", checkpoint_of(1, 0.01)),
        (
            "unknown type",
            format!(
                "{}\n",
                serde_json::json!({"type": "progress", "sessionId": C5})
            ),
        ),
    ];
    let wrong = serde_json::json!(7);
    for (class, line) in &classes {
        // Control: the unmodified record reads, and the oracle agrees with the reader on it.
        let clean = format!("{ask}{line}").into_bytes();
        let reading = read_constructed(&clean)
            .unwrap_or_else(|e| panic!("{class}: the unmodified record reads: {e:?}"));
        assert_oracle(&reading, &oracle(&clean, C5), class);
        for field in [
            "isSidechain",
            "isMeta",
            "isCompactSummary",
            "isApiErrorMessage",
            "sessionId",
            "type",
        ] {
            let broken = edited(line, |r| r[field] = wrong.clone());
            // The main transcript: line 2 (the prompt is line 1).
            let main = format!("{ask}{broken}").into_bytes();
            assert!(
                matches!(
                    read_constructed(&main),
                    Err(LedgerReadError::Malformed { line: 2 })
                ),
                "{class} · {field}: a wrong-typed marker is the line's own malformation"
            );
            assert_eq!(
                claude_oracle::expect(&main, C5, &[]),
                Err(claude_oracle::MalformedAt(2)),
                "{class} · {field}: the oracle states the same contract"
            );
            // A subagent's transcript: line 0, whatever the line's place in the file.
            let home = Home::new();
            home.write(P59, C5, ask.as_bytes());
            write_subagent(&home, "agent-a.jsonl", broken.as_bytes());
            assert!(
                matches!(
                    read_through(&mut home.reader(), C5, P59, u64::MAX),
                    Err(LedgerReadError::Malformed { line: 0 })
                ),
                "{class} · {field}: a subagent file's wrong-typed marker is `line: 0`"
            );
            assert_eq!(
                claude_oracle::expect(
                    ask.as_bytes(),
                    C5,
                    &[Subagent {
                        jsonl: broken.as_bytes()
                    }]
                ),
                Err(claude_oracle::MalformedAt(0)),
                "{class} · {field}: the oracle, subagent file"
            );
        }
    }
}

#[test]
fn a1_native_money_and_time_keep_their_raw_precision() {
    // Native (D19): C7's checkpoint cost and C8's model time, to their recorded digits.
    let home = Home::new();
    let main = native(P91, C7);
    home.write(P91, C7, &main);
    home.with_c7_subagent();
    let c7 = complete(&mut home.reader(), C7, P91);
    assert_eq!(money(&c7.facts.cost.fact), "exact 0.37903409999999993");
    assert_eq!(
        c7.facts.checkpoint.as_ref().map(|c| money(&c.cost)),
        Some("exact 0.37903409999999993".to_owned()),
        "the checkpoint keeps the recorded digits too"
    );
    let home = Home::new();
    home.write(P78, C8, &native(P78, C8));
    let c8 = complete(&mut home.reader(), C8, P78);
    assert_eq!(
        span(&timing(&c8).model.busy.fact),
        "exact 3435",
        "a whole recorded number stays whole: 3435 ms, not the 3.4 s it is displayed as"
    );

    // Constructed (the native cut has no sub-unit value): a checkpoint recording 1e-10 USD, 0.1 ms
    // of API time and 0.25 ms of tool time. A positive value is never zero, never rounded.
    let sub_unit = |cost: f64, api: f64, tool: f64| {
        let bytes = format!(
            "{}{}{}",
            timed_prompt(
                "c0000000-0000-4000-8000-0000000000b1",
                "2026-02-01T00:00:00.000Z"
            ),
            main_request("msg_constructed_raw", "2026-02-01T00:00:01.000Z"),
            edited(&checkpoint_of(1, cost), |r| {
                r["totalAPIDuration"] = serde_json::json!(api);
                r["totalToolDuration"] = serde_json::json!(tool);
            }),
        )
        .into_bytes();
        let reading = read_constructed(&bytes).unwrap();
        assert_oracle(
            &reading,
            &oracle(&bytes, C5),
            "constructed sub-unit checkpoint",
        );
        reading
    };
    let tiny = sub_unit(1e-10, 0.1, 0.25);
    assert_eq!(money(&tiny.facts.cost.fact), "exact 0.0000000001");
    assert_eq!(span(&timing(&tiny).model.busy.fact), "exact 0.1");
    assert_eq!(
        tiny.facts.checkpoint.as_ref().map(|c| span(&c.tool_time)),
        Some("exact 0.25".to_owned()),
        "the checkpoint's recorded tool time stays inspectable (it is no longer the tool time)"
    );
    assert!(
        !matches!(&tiny.facts.cost.fact, Fact::Exact(usd) if *usd == Usd::ZERO),
        "a positive native cost is never exact zero"
    );
    // A recorded zero stays zero, a whole amount stays whole.
    let zero = sub_unit(0.0, 0.0, 0.0);
    assert_eq!(money(&zero.facts.cost.fact), "exact 0");
    assert_eq!(span(&timing(&zero).model.busy.fact), "exact 0");
    let whole = sub_unit(2.0, 1000.0, 5.0);
    assert_eq!(money(&whole.facts.cost.fact), "exact 2");
    assert_eq!(span(&timing(&whole).model.busy.fact), "exact 1000");
    // A number the decimal type cannot hold is a refused number, never a rounded one.
    let refused = sub_unit(1e-300, 1e39, 5.0);
    assert_eq!(
        refused.facts.cost.fact,
        Fact::Unknown(Reason::MalformedRecord)
    );
    assert_eq!(
        refused
            .facts
            .checkpoint
            .as_ref()
            .map(|c| span(&c.model_time)),
        Some(format!(
            "{:?}",
            Fact::<Span>::Unknown(Reason::MalformedRecord)
        )),
        "a refused checkpoint number is never a rounded one"
    );
    assert!(
        !matches!(timing(&refused).model.busy.fact, Fact::Exact(_)),
        "and the unproved checkpoint is not the busy"
    );
}

#[test]
fn a1_the_estimate_is_the_exact_decimal_sum() {
    // Constructed: the native cost of C7 (0.37903409999999993) in a checkpoint, then one priced
    // Sonnet request after it (13 006 000 nano-USD). The estimate is their exact sum, labelled
    // estimated — not a rounded 0.392040100.
    let bytes = format!(
        "{}{}{}{}{}",
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b1",
            "2026-02-01T00:00:00.000Z"
        ),
        main_request("msg_before", "2026-02-01T00:00:01.000Z"),
        checkpoint_of(1, 0.379_034_099_999_999_93),
        timed_prompt(
            "c0000000-0000-4000-8000-0000000000b2",
            "2026-02-01T00:00:05.000Z"
        ),
        main_request("msg_after", "2026-02-01T00:00:06.000Z"),
    )
    .into_bytes();
    let reading = read_constructed(&bytes).unwrap();
    assert_eq!(
        money(&reading.facts.cost.fact),
        "estimated 0.39204009999999993"
    );
    assert_oracle(
        &reading,
        &oracle(&bytes, C5),
        "checkpoint plus tail, exact decimal sum",
    );
}

#[test]
fn a2_the_watch_plan_names_the_nearest_existing_ancestor_of_every_place_a_source_can_appear() {
    // The watch plan (ADR-0050): one owned description of where a source is or can appear —
    // the transcript's folder, the Session's own folder and its `subagents/` folder, each as the
    // nearest directory that exists — and `projects/` itself while no transcript exists.
    let home = Home::new();
    let reader = home.reader();
    let projects = home.root.join("projects");
    let project = projects.join(dir_name(P59));
    let session = project.join(C5);
    let subagents = session.join("subagents");
    let plan = |reader: &ClaudeLedgerReader| reader.watch_plan(&request(C5, P59, u64::MAX)).dirs;
    assert_eq!(
        plan(&reader),
        vec![projects.clone()],
        "nothing below projects/ yet"
    );
    home.write(P59, C5, b"");
    assert_eq!(
        plan(&reader),
        vec![project.clone()],
        "the Session's folder and subagents/ resolve to the transcript's folder"
    );
    fs::create_dir(&session).unwrap();
    assert_eq!(plan(&reader), vec![project.clone(), session.clone()]);
    fs::create_dir(&subagents).unwrap();
    assert_eq!(
        plan(&reader),
        vec![project.clone(), session.clone(), subagents.clone()]
    );
    fs::remove_dir(&subagents).unwrap();
    fs::remove_dir(&session).unwrap();
    assert_eq!(
        plan(&reader),
        vec![project.clone()],
        "deleted: watched from above again"
    );
    fs::remove_file(home.transcript(P59, C5)).unwrap();
    assert_eq!(
        plan(&reader),
        vec![projects.clone(), project.clone()],
        "no transcript: its folder, and projects/ for one that appears elsewhere"
    );
}

// ================================================================================================
// A3 — a Claude fork never adds its ancestor's work (the operator's ruling of 2026-10-29, Rule Fk)
// ================================================================================================

/// The live capture's project folder (`-work-project-c570b666`).
const PLIVE: &str = "/work/project-c570b666";
/// L1: the live Session (steps 1–9, Claude Code 2.1.303 then 2.1.312).
const L1: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
/// L2: its `--fork-session` fork (steps 1–2, 2.1.312): 40 of its 47 uuid-bearing records are
/// copies of L1's.
const L2: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";

fn live(stem: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude-ledger-live/projects")
            .join(dir_name(PLIVE))
            .join(format!("{stem}.jsonl")),
    )
    .unwrap()
}

/// The corrected oracle over the fork with its named Session's transcript (`None`: no file).
fn fork_oracle(fork: &[u8], parent: Option<&[u8]>) -> Expected {
    claude_oracle::expect_with_candidates(
        fork,
        L2,
        &[],
        &[Named {
            id: L1,
            jsonl: parent,
        }],
    )
    .unwrap()
}

#[test]
fn a3_the_live_fork_reads_only_its_own_work() {
    let (parent, fork) = (live(L1), live(L2));
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    home.write(PLIVE, L2, &fork);
    let mut reader = home.reader();
    let reading = complete(&mut reader, L2, PLIVE);
    let expected = fork_oracle(&fork, Some(&parent));
    assert_oracle(&reading, &expected, "L2 with L1 beside it");
    let f = &reading.facts;
    assert_eq!(
        f.turns.fact,
        Fact::Exact(1),
        "one own typed prompt (line 51), not 3"
    );
    assert_eq!(f.tool_calls.fact, Fact::Exact(0), "no own tool_use, not 1");
    assert_eq!(f.input.fact, Fact::Exact(tokens(2)));
    assert_eq!(f.output.fact, Fact::Exact(tokens(4)));
    assert_eq!(f.cache_read.fact, Fact::Exact(tokens(49_698)));
    assert_eq!(f.cache_write.fact, Fact::Exact(tokens(543)));
    // The fork's own one turn: its wall is the oracle's (`assert_oracle` above), from the fork's
    // own `turn_duration` record and never the copies'.
    assert_ne!(wall_of(&reading).0, "partial");
    // The fork's cost-state carries L1's whole cost plus its own turn: inherited, shown, never its
    // own spend. Its own spend is the price table's estimate of its own records — here unknown, the
    // live model having no reviewed rate (R5).
    let checkpoint = f
        .checkpoint
        .as_ref()
        .expect("the fork's cost-state is shown");
    assert_eq!(checkpoint.scope, CheckpointScope::Inherited);
    assert_eq!(checkpoint.line, 77);
    assert_eq!(money(&checkpoint.cost), "exact 0.11883569000000002");
    assert_eq!(f.cost.source, FactSource::PriceTable);
    assert_eq!(f.cost.fact, Fact::Unknown(Reason::PriceUnavailable));
    // The fork's checkpoint is inherited: it is never the busy (Rule Cm); the fork's own request
    // stamps give an estimate, never an exact figure.
    let timed = timing(&reading);
    assert!(!matches!(timed.model.busy.fact, Fact::Exact(_)));
    assert!(!matches!(&timed.tool.busy.fact, Fact::Exact(span) if *span != Span::from_millis(0)));
    assert_eq!(f.ownership_miss, None);
    // The active conversation: the fork's latest request (line 71).
    assert_eq!(f.context_used.fact, Fact::Exact(tokens(2 + 49_698 + 543)));
    assert_eq!(
        reading.coverage.files, 2,
        "the fork's transcript and its ancestor's"
    );

    // Negative control: the slice-1 rule (`sessionId` is ownership) counts the copies.
    let old = claude_oracle::expect(&fork, L2, &[]).unwrap();
    assert_eq!(
        (old.turns, old.tool_calls),
        (Count::Known(3), Count::Known(1))
    );
    assert_ne!(f.turns.fact, fact_of(old.turns, Fact::Exact));
    assert_ne!(f.tool_calls.fact, fact_of(old.tool_calls, Fact::Exact));
}

#[test]
fn a3_the_main_session_is_unchanged_by_its_fork() {
    let parent = live(L1);
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    let mut reader = home.reader();
    let alone = complete(&mut reader, L1, PLIVE);
    home.write(PLIVE, L2, &live(L2));
    let mut fresh = home.reader();
    let beside = complete(&mut fresh, L1, PLIVE);
    assert_eq!(
        beside.facts, alone.facts,
        "a fork changes nothing of its parent"
    );
    assert_oracle(&beside, &oracle(&parent, L1), "L1");
    assert_eq!(
        beside.facts.checkpoint.as_ref().map(|c| c.scope),
        Some(CheckpointScope::Own)
    );
    assert_eq!(beside.facts.ownership_miss, None);
}

#[test]
fn a3_a_forks_priced_own_record_is_an_estimate_never_the_inherited_total() {
    // Constructed: the fork's own request (line 71) on a model the reviewed table prices.
    let parent = live(L1);
    let fork = String::from_utf8(live(L2)).unwrap();
    let lines: Vec<&str> = fork.split_inclusive('\n').collect();
    let own = lines[70].replacen(
        "\"model\":\"claude-haiku-5-5\"",
        "\"model\":\"claude-sonnet-5\"",
        1,
    );
    assert_ne!(own, lines[70], "line 71 is the fork's own haiku request");
    let mut edited: Vec<String> = lines.iter().map(|l| (*l).to_owned()).collect();
    edited[70] = own;
    let edited = edited.concat().into_bytes();
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    home.write(PLIVE, L2, &edited);
    let mut reader = home.reader();
    let reading = complete(&mut reader, L2, PLIVE);
    assert_oracle(
        &reading,
        &fork_oracle(&edited, Some(&parent)),
        "L2, own request priced",
    );
    assert!(
        matches!(reading.facts.cost.fact, Fact::Estimated(_)),
        "its own spend is an estimate: {:?}",
        reading.facts.cost
    );
    assert_eq!(reading.facts.cost.source, FactSource::PriceTable);
    assert_ne!(
        money(&reading.facts.cost.fact),
        "estimated 0.11883569000000002"
    );
}

#[test]
fn a3_replaying_the_live_steps_matches_the_corrected_oracle_at_every_step() {
    let steps: serde_json::Value = serde_json::from_slice(
        &fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/claude-ledger-live/steps.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let captures = steps["captures"].as_array().unwrap();
    let (parent, fork) = (live(L1), live(L2));
    let home = Home::new();
    let mut reader = home.reader();
    let mut previous: Option<LedgerReading> = None;
    // L1 grows step by step by appends only (P2), read by one reader throughout.
    for step in captures[0]["steps"].as_array().unwrap() {
        let lines = usize::try_from(step["lines"].as_u64().unwrap()).unwrap();
        let prefix = first_lines(&parent, lines);
        if previous.is_none() {
            home.write(PLIVE, L1, &prefix);
        } else {
            let held = fs::read(home.transcript(PLIVE, L1)).unwrap();
            home.append(PLIVE, L1, &prefix[held.len()..]);
        }
        let (reading, costs) = read_through(&mut reader, L1, PLIVE, u64::MAX).unwrap();
        let label = format!("L1 step {} ({})", step["step"], step["label"]);
        assert_oracle(&reading, &oracle(&prefix, L1), &label);
        if let Some(previous) = &previous {
            assert_eq!(
                reading.generation, previous.generation,
                "{label}: an append"
            );
            assert!(
                costs.iter().map(|c| c.verification_bytes).sum::<u64>() <= 4096,
                "{label}: the bounded check"
            );
        }
        previous = Some(reading);
    }
    // The fork's two steps, its parent complete beside it.
    for step in captures[1]["steps"].as_array().unwrap() {
        let lines = usize::try_from(step["lines"].as_u64().unwrap()).unwrap();
        let prefix = first_lines(&fork, lines);
        home.write(PLIVE, L2, &prefix);
        let reading = complete(&mut reader, L2, PLIVE);
        let label = format!("L2 step {} ({})", step["step"], step["label"]);
        assert_oracle(&reading, &fork_oracle(&prefix, Some(&parent)), &label);
        assert_eq!(reading.facts.turns.fact, Fact::Exact(1), "{label}");
    }
}

#[test]
fn a3_an_undecidable_ancestry_leaves_the_forks_own_facts_unknown() {
    let (parent, fork) = (live(L1), live(L2));
    // Unreadable: a line of L1 that is not a record (constructed).
    let home = Home::new();
    let mut broken = parent.clone();
    broken.extend_from_slice(b"not a record\n");
    home.write(PLIVE, L1, &broken);
    home.write(PLIVE, L2, &fork);
    let mut reader = home.reader();
    let unreadable = complete(&mut reader, L2, PLIVE);
    assert_oracle(
        &unreadable,
        &fork_oracle(&fork, Some(&broken)),
        "L1 unreadable",
    );
    let f = &unreadable.facts;
    assert_eq!(
        f.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Unreadable))
    );
    assert_eq!(f.turns.fact, Fact::Unknown(Reason::UnreadableSource));
    assert_eq!(f.tool_calls.fact, Fact::Unknown(Reason::UnreadableSource));
    assert_eq!(f.cost.fact, Fact::Unknown(Reason::UnreadableSource));
    assert_eq!(
        f.checkpoint.as_ref().map(|c| c.scope),
        Some(CheckpointScope::Inherited)
    );
    assert!(
        matches!(f.context_used.fact, Fact::Exact(_)),
        "the conversation reads"
    );

    // Ambiguous: a second Session (constructed: L1's records under another id) that L2's first 32
    // records also name, sharing L2's first record.
    let twin = "0d0d0d0d-0000-4000-8000-000000000002";
    let twin_bytes = String::from_utf8(parent.clone()).unwrap().replace(L1, twin);
    let named = String::from_utf8(fork.clone()).unwrap();
    let first_named = named.find(&format!("\"session_id\":\"{L1}\"")).unwrap();
    let named = format!(
        "{}\"session_id\":\"{twin}\"{}",
        &named[..first_named],
        &named[first_named + format!("\"session_id\":\"{L1}\"").len()..]
    );
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    home.write(PLIVE, twin, twin_bytes.as_bytes());
    home.write(PLIVE, L2, named.as_bytes());
    let mut reader = home.reader();
    let ambiguous = complete(&mut reader, L2, PLIVE);
    assert_eq!(
        ambiguous.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Ambiguous))
    );
    assert_eq!(
        ambiguous.facts.turns.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    let expected = claude_oracle::expect_with_candidates(
        named.as_bytes(),
        L2,
        &[],
        &[
            Named {
                id: L1,
                jsonl: Some(&parent),
            },
            Named {
                id: twin,
                jsonl: Some(twin_bytes.as_bytes()),
            },
        ],
    )
    .unwrap();
    assert_oracle(&ambiguous, &expected, "two ancestors");

    // Gone: the named Session has no file — nothing proves the records that name it are not its
    // copies (Claude Code names resumed processes' ids too, and a fork whose parent was reaped is
    // indistinguishable from one), so every own-scope fact is unknown, as omp's gone parent reads.
    let home = Home::new();
    home.write_alone(PLIVE, L2, &fork);
    let mut reader = home.reader();
    let gone = complete(&mut reader, L2, PLIVE);
    assert_oracle(&gone, &fork_oracle(&fork, None), "L1 gone");
    assert_eq!(
        gone.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    assert_eq!(gone.facts.turns.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(
        gone.facts.tool_calls.fact,
        Fact::Unknown(Reason::NotRecorded)
    );
    assert!(
        matches!(&gone.facts.checkpoint, Some(c) if c.scope == CheckpointScope::Inherited),
        "an inherited checkpoint is never the Session's own spend"
    );

    // Present and unrelated (a resumed process whose named Session survives): the slice-1 rule.
    let home = Home::new();
    home.write(PLIVE, L2, &fork);
    let mut reader = home.reader();
    let unrelated = complete(&mut reader, L2, PLIVE);
    assert_eq!(unrelated.facts.ownership_miss, None);
    assert_oracle(
        &unrelated,
        &claude_oracle::expect(&fork, L2, &[]).unwrap(),
        "L1 present but unrelated",
    );
}

// ================================================================================================
// A5 (slice 4, carry-over 1) — a fork's ownership proof is not its content, and is read once
// ================================================================================================

/// L2 again, as a second fork of L1 (constructed: L2's bytes under another Session id of the same
/// length, so its copies are L1's records and its own records its own).
const L2B: &str = "9dea9fe7-cebc-4cdc-9639-00000000a5b2";

fn sum(costs: &[ReadCost], field: fn(&ReadCost) -> u64) -> u64 {
    costs.iter().map(field).sum()
}

#[test]
fn a5_the_parent_a_fork_reads_is_ownership_never_the_forks_content() {
    // Slice 3's desk run (L3.4): the reader booked the parent's 880,180 bytes as the fork's
    // content. Reproduced on the hermetic estate before this change.
    let (parent, fork) = (live(L1), live(L2));
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    home.write(PLIVE, L2, &fork);
    let mut reader = home.reader();
    let (reading, costs) = read_through(&mut reader, L2, PLIVE, u64::MAX).unwrap();
    assert_oracle(
        &reading,
        &fork_oracle(&fork, Some(&parent)),
        "L2 with L1 beside it",
    );
    assert_eq!(
        sum(&costs, |c| c.content_bytes),
        fork.len() as u64,
        "the fork's content is its own transcript"
    );
    assert_eq!(
        sum(&costs, |c| c.ownership_bytes),
        parent.len() as u64,
        "the parent's transcript, read to prove the copies, is ownership"
    );
    assert_eq!(
        sum(&costs, |c| c.verification_bytes),
        0,
        "a cold read re-proves nothing"
    );
    // A renewed read of the unchanged pair: each proved by its own tail, nothing read whole.
    let (warm, costs) = read_through(&mut reader, L2, PLIVE, u64::MAX).unwrap();
    assert_eq!(warm, reading);
    assert_eq!(sum(&costs, |c| c.content_bytes), 0);
    let proved = sum(&costs, |c| c.ownership_bytes);
    assert!(
        proved > 0 && proved <= 4096,
        "the parent's tail only: {proved}"
    );
    // The parent read as its own Session: its bytes are its content there, and no proof.
    let (own, costs) = read_through(&mut reader, L1, PLIVE, u64::MAX).unwrap();
    assert_oracle(&own, &oracle(&parent, L1), "L1 beside its fork");
    assert_eq!(sum(&costs, |c| c.content_bytes), parent.len() as u64);
    assert_eq!(sum(&costs, |c| c.ownership_bytes), 0);
}

#[test]
fn a5_an_unchanged_parent_is_not_read_whole_again_for_another_fork() {
    let (parent, fork) = (live(L1), live(L2));
    let second = String::from_utf8(fork.clone())
        .unwrap()
        .replace(L2, L2B)
        .into_bytes();
    assert_eq!(second.len(), fork.len());
    let home = Home::new();
    home.write(PLIVE, L1, &parent);
    home.write(PLIVE, L2, &fork);
    home.write(PLIVE, L2B, &second);
    let mut reader = home.reader();
    let (first, costs) = read_through(&mut reader, L2, PLIVE, u64::MAX).unwrap();
    assert_eq!(sum(&costs, |c| c.ownership_bytes), parent.len() as u64);
    let (again, costs) = read_through(&mut reader, L2B, PLIVE, u64::MAX).unwrap();
    assert_eq!(
        again.facts, first.facts,
        "the second fork's own work is the same"
    );
    assert_eq!(sum(&costs, |c| c.content_bytes), second.len() as u64);
    let proved = sum(&costs, |c| c.ownership_bytes);
    assert!(
        proved > 0 && proved <= 4096,
        "a parent unchanged since its last proof is proved by its tail, not read whole: {proved}"
    );
    // A parent changed after its proof is proved again, and every fork's next read hears it.
    let appended = constructed_prompt(L1, "c0000000-0000-4000-8000-0000000000a5", "more");
    home.append(PLIVE, L1, appended.as_bytes());
    let (after, costs) = read_through(&mut reader, L2, PLIVE, u64::MAX).unwrap();
    let mut grown = parent.clone();
    grown.extend_from_slice(appended.as_bytes());
    assert_oracle(
        &after,
        &fork_oracle(&fork, Some(&grown)),
        "L2 after L1 grew",
    );
    let proved = sum(&costs, |c| c.ownership_bytes);
    assert!(
        proved >= appended.len() as u64 && proved <= appended.len() as u64 + 4096,
        "the parent's tail and its appended bytes: {proved}"
    );
    let (after_b, _) = read_through(&mut reader, L2B, PLIVE, u64::MAX).unwrap();
    assert_eq!(
        after_b.facts, after.facts,
        "the shared proof reaches the other fork too"
    );
}

// ================================================================================================
// Arc 21 slice 1, #10 (T10.1, T10.2): Rule Tb — a background agent's aggregate `turn_duration`
// record is left out of turn time (ADR-0049's Arc 21 slice-1 addendum). Native evidence:
// desk capture D1 (`tests/fixtures/claude-ledger-d1/`, its README) and Arc 20's C1. Every expected
// total below is a literal from the capture's record table, not a number the reader or the oracle
// computed; the oracle is consulted as well, and never calls the reader's classifier.
// ================================================================================================

/// D1's project folder (its records' `cwd`).
const PD1: &str = "/work/arc21-capture/scratch";
/// D1: Claude Code 2.1.312, the desk capture's interactive Session.
const D1: &str = "58b6b221-d9b7-406c-ba3c-27b156b94c28";
/// D1's two background agents' transcripts.
const D1_AGENTS: [&str; 2] = ["agent-a392da5ef54eec36a", "agent-af0d81e66219047c6"];

fn d1_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude-ledger-d1/projects")
        .join(dir_name(PD1))
}

fn d1() -> Vec<u8> {
    fs::read(d1_dir().join(format!("{D1}.jsonl"))).unwrap()
}

fn d1_agent(name: &str) -> Vec<u8> {
    fs::read(
        d1_dir()
            .join(D1)
            .join("subagents")
            .join(format!("{name}.jsonl")),
    )
    .unwrap()
}

/// Copies D1's subagent transcripts beside the Session `stem` in `home`.
fn with_d1_agents(home: &Home, stem: &str) {
    let to = home
        .root
        .join("projects")
        .join(dir_name(PD1))
        .join(stem)
        .join("subagents");
    fs::create_dir_all(&to).unwrap();
    for name in D1_AGENTS {
        fs::write(to.join(format!("{name}.jsonl")), d1_agent(name)).unwrap();
    }
}

/// The oracle over D1-shaped bytes with D1's two subagent transcripts.
fn d1_oracle(main: &[u8]) -> Expected {
    let (a, b) = (d1_agent(D1_AGENTS[0]), d1_agent(D1_AGENTS[1]));
    claude_oracle::expect(main, D1, &[Subagent { jsonl: &a }, Subagent { jsonl: &b }]).unwrap()
}

/// Reads `bytes` as Session D1 (with its subagents) in a fresh home.
fn read_d1(bytes: &[u8]) -> LedgerReading {
    let home = Home::new();
    home.write(PD1, D1, bytes);
    with_d1_agents(&home, D1);
    complete(&mut home.reader(), D1, PD1)
}

/// D1's lines, each with its newline.
fn d1_lines() -> Vec<String> {
    String::from_utf8(d1())
        .unwrap()
        .split_inclusive('\n')
        .map(str::to_owned)
        .collect()
}

#[test]
fn t10_1_the_d1_fixture_holds_the_records_its_readme_lists() {
    // The capture's own table (D1 O4–O7, the fixture's README), checked against the bytes so every
    // literal below rests on it: 18 records, Σ 216 210 ms; the four pending ones; no other
    // `pending…Count` key.
    let mut found = Vec::new();
    for (index, line) in d1_lines().iter().enumerate() {
        let record: serde_json::Value = serde_json::from_str(line).unwrap();
        if record["subtype"] == "turn_duration" {
            found.push((
                index + 1,
                record["durationMs"].as_u64().unwrap(),
                record.get("pendingBackgroundAgentCount").is_some(),
            ));
        }
        if let Some(object) = record.as_object() {
            for key in object.keys() {
                assert!(
                    key == "pendingBackgroundAgentCount"
                        || !(key.starts_with("pending") && key.ends_with("Count")),
                    "line {}: an unobserved pending key {key}",
                    index + 1
                );
            }
        }
    }
    assert_eq!(
        found,
        vec![
            (36, 16_105, false),
            (51, 15_033, false),
            (63, 7_906, false),
            (80, 6_414, false),
            (96, 28_765, false),
            (106, 21_936, false),
            (118, 2_153, false),
            (130, 19_955, true),
            (141, 28_346, false),
            (148, 3_042, false),
            (164, 10_967, true),
            (171, 1_687, true),
            (179, 1_413, true),
            (188, 42_205, false),
            (203, 2_175, false),
            (215, 5_218, false),
            (223, 1_121, false),
            (236, 1_769, false),
        ]
    );
    assert_eq!(found.iter().map(|(_, ms, _)| ms).sum::<u64>(), 216_210);
}

/// D1's whole turn wall (ADR-0049: 19 segments, the two aggregates left out, the interrupted
/// turn ending at its last record): 199,395 ms, estimated — the figure `timing_doctor.rs` and J56 pin.
const D1_WALL: (&str, &str) = ("estimated", "199395");

fn assert_wall(reading: &LedgerReading, expected: (&str, &str), what: &str) {
    let (quality, text) = wall_of(reading);
    assert_eq!((quality, text.as_str()), expected, "{what}");
}

#[test]
fn t10_1_d1_turn_wall_leaves_out_the_two_aggregates() {
    // REWRITTEN (Rule Ta replaces Rule Tb, amendment A): not Σ 145,659 ms over 16 records but
    // the union of the 19 turns' intervals. The aggregates are lines 141 (28,346) and 188
    // (42,205); counting either would add its 28 s or 42 s to the wall.
    let bytes = d1();
    let reading = read_d1(&bytes);
    assert_wall(&reading, D1_WALL, "D1 whole");
    let oracle = d1_oracle(&bytes);
    assert_eq!(
        oracle.turn_wall.map(claude_oracle::TurnWall::millis_text),
        Some(D1_WALL.1.to_owned()),
        "the independent oracle reaches the same figure"
    );
    assert_oracle(&reading, &oracle, "D1 whole");
    // O8: 36 requests over 19 turns; the own covering checkpoint is the exact busy (the clock's
    // proof needs no model price: D1's LOCAL model has none) and the stamps' union the estimated
    // wall.
    let timed = timing(&reading);
    assert_eq!(span(&timed.model.busy.fact), "exact 178445");
    assert_eq!(span(&timed.model.wall.fact), "estimated 159452");
}

#[test]
fn t10_1_every_d1_step_reads_the_oracles_wall() {
    // REWRITTEN: each step's transcript is a byte prefix of the final file (capture D1).
    // The oracle derives each step's wall from the bytes; a longer session never has a shorter
    // wall, and the last step is the whole session's.
    let lines = d1_lines();
    let mut walls: Vec<f64> = Vec::new();
    for count in [
        36, 51, 67, 80, 96, 118, 130, 141, 148, 152, 179, 188, 203, 236, 243, 247,
    ] {
        let prefix: Vec<u8> = lines[..count].concat().into_bytes();
        let reading = read_d1(&prefix);
        assert_oracle(
            &reading,
            &d1_oracle(&prefix),
            &format!("D1's first {count} lines"),
        );
        walls.push(wall_of(&reading).1.parse().unwrap());
    }
    assert!(
        walls.windows(2).all(|pair| pair[0] <= pair[1]),
        "a longer session never has a shorter wall: {walls:?}"
    );
    assert_eq!(walls.last().copied(), Some(199_395.0));
}

#[test]
fn t10_1_the_c1_wall_is_the_oracles_and_never_the_two_aggregates_added() {
    // REWRITTEN: Arc 20's C1 has 61 turn records, the aggregates on lines 680 (720 093) and 2947
    // (1 272 744). Rule Ta names exactly those two and no other record; the wall is estimated
    // (held turns end at their last record).
    let home = Home::new();
    let c1 = native(P59, C1);
    home.write(P59, C1, &c1);
    let reading = complete(&mut home.reader(), C1, P59);
    let expected = oracle(&c1, C1);
    assert_eq!(
        expected.turn_wall.map(|w| w.quality),
        Some(WallQuality::Estimated),
        "C1's held turns end at their last record"
    );
    assert_oracle(&reading, &expected, "C1");
}

#[test]
fn t10_1_a_closer_that_does_not_overlap_its_run_is_an_ordinary_turn_never_a_pending_count_drop() {
    // Native counterexample to a pending-count filter: C1's line 551 (76 121 ms) is the first
    // record after the pending run of lines 460 and 471, begins 26 minutes after that run ended,
    // and is an ordinary turn. C1's first 551 lines read as the oracle's wall.
    let c1 = native(P59, C1);
    let prefix = first_lines(&c1, 551);
    let home = Home::new();
    home.write(P59, C1, &prefix);
    let reading = complete(&mut home.reader(), C1, P59);
    assert_oracle(&reading, &oracle(&prefix, C1), "C1 through line 551");

    // Constructed: D1 through line 141 with the closer's duration cut to 5 000 ms — its implied
    // start now follows its run's end, so it is no aggregate: an ordinary record of its turn.
    let lines = d1_lines();
    let mut bytes = lines[..140].concat();
    bytes.push_str(&edited(&lines[140], |r| {
        r["durationMs"] = serde_json::json!(5_000);
    }));
    let reading = read_d1(bytes.as_bytes());
    assert_oracle(&reading, &d1_oracle(bytes.as_bytes()), "D1 141, 5 000 ms");
}

#[test]
fn t10_1_a_closer_that_cannot_be_placed_is_partial_never_a_smaller_exact_wall() {
    // Constructed from D1 through line 141: a closer with no timestamp, one with no `durationMs`
    // and one whose implied start precedes every turn by far (it reaches back to none) are each
    // left out and the wall reads partial (`native interval incomplete`), never exact.
    type Edit = fn(&mut serde_json::Value);
    let lines = d1_lines();
    let cases: [(&str, Edit); 3] = [
        ("a closer with no timestamp", |r| {
            r.as_object_mut().unwrap().remove("timestamp");
        }),
        ("a closer with no duration", |r| {
            r.as_object_mut().unwrap().remove("durationMs");
        }),
        ("a closer reaching back to no turn", |r| {
            r["durationMs"] = serde_json::json!(100_000_000);
        }),
    ];
    for (what, edit) in cases {
        let mut bytes = lines[..140].concat();
        bytes.push_str(&edited(&lines[140], edit));
        let reading = read_d1(bytes.as_bytes());
        assert_eq!(wall_of(&reading).0, "partial", "{what}");
        assert_oracle(&reading, &d1_oracle(bytes.as_bytes()), what);
    }
}

#[test]
fn t10_1_a_pending_workflow_marker_decides_nothing() {
    // CONSTRUCTED: Rule Ta does not consult pending counts or markers (they corroborate only;
    // swarm and detached deferrals carry none), so `pendingWorkflowCount` of any type on any
    // record changes no figure: D1's wall stays 199,395 ms estimated.
    let lines = d1_lines();
    let cases: [(&str, usize, serde_json::Value); 7] = [
        (
            "an ordinary turn (line 36) with a count of 1",
            35,
            serde_json::json!(1),
        ),
        (
            "an ordinary turn with a count of 0",
            35,
            serde_json::json!(0),
        ),
        (
            "a pending background record (line 130)",
            129,
            serde_json::json!(2),
        ),
        (
            "the background aggregate itself (line 141)",
            140,
            serde_json::json!(1),
        ),
        (
            "a value of another JSON type",
            35,
            serde_json::json!("many"),
        ),
        ("the last record (line 236)", 235, serde_json::json!(1)),
        ("a null marker", 35, serde_json::Value::Null),
    ];
    for (what, index, value) in cases {
        let mut bytes = String::new();
        for (at, line) in lines.iter().enumerate() {
            if at == index {
                bytes.push_str(&edited(line, |r| r["pendingWorkflowCount"] = value.clone()));
            } else {
                bytes.push_str(line);
            }
        }
        let reading = read_d1(bytes.as_bytes());
        assert_wall(&reading, D1_WALL, what);
        assert_oracle(&reading, &d1_oracle(bytes.as_bytes()), what);
    }
}

#[test]
fn t10_1_an_absent_duration_reads_partial_whatever_a_marker_says() {
    // CONSTRUCTED: D1's first step with its record's `durationMs` removed — its turn then ends at
    // its last record (estimated) and the lost record makes the wall partial; a workflow marker
    // on it changes nothing.
    let lines = d1_lines();
    let mut marked = String::new();
    for (at, line) in lines[..36].iter().enumerate() {
        if at == 35 {
            marked.push_str(&edited(line, |r| {
                r.as_object_mut().unwrap().remove("durationMs");
                r["pendingWorkflowCount"] = serde_json::json!(1);
            }));
        } else {
            marked.push_str(line);
        }
    }
    let reading = read_d1(marked.as_bytes());
    assert_eq!(wall_of(&reading).0, "partial");
    assert_oracle(
        &reading,
        &d1_oracle(marked.as_bytes()),
        "an absent duration",
    );
}

#[test]
fn t10_2_a_workflow_marker_agrees_with_the_oracle_at_every_chunk_boundary_and_across_the_append() {
    // CONSTRUCTED: the marker on D1's line 36. Every budget reads D1's wall; and a marker that
    // arrives by append (the last line, 236) leaves the wall the unmarked 236 lines read.
    let lines = d1_lines();
    let mark = |line: &str| edited(line, |r| r["pendingWorkflowCount"] = serde_json::json!(1));
    let mut bytes = String::new();
    for (at, line) in lines.iter().enumerate() {
        if at == 35 {
            bytes.push_str(&mark(line));
        } else {
            bytes.push_str(line);
        }
    }
    let expected = d1_oracle(bytes.as_bytes());
    for budget in [1, 4_095, 4_096, 65_536, u64::MAX] {
        let home = Home::new();
        home.write(PD1, D1, bytes.as_bytes());
        with_d1_agents(&home, D1);
        let (reading, _) = read_through(&mut home.reader(), D1, PD1, budget).unwrap();
        assert_wall(&reading, D1_WALL, &format!("budget {budget}"));
        assert_oracle(&reading, &expected, &format!("budget {budget}"));
    }
    let home = Home::new();
    home.write(PD1, D1, lines[..235].concat().as_bytes());
    with_d1_agents(&home, D1);
    let mut reader = home.reader();
    let before = complete(&mut reader, D1, PD1);
    assert_oracle(
        &before,
        &d1_oracle(lines[..235].concat().as_bytes()),
        "235 lines",
    );
    home.append(PD1, D1, mark(&lines[235]).as_bytes());
    let reading = complete(&mut reader, D1, PD1);
    let unmarked = read_d1(lines[..236].concat().as_bytes());
    assert_eq!(
        wall_of(&reading),
        wall_of(&unmarked),
        "the marker arrived by append and changed nothing"
    );
    let appended = format!("{}{}", lines[..235].concat(), mark(&lines[235]));
    assert_oracle(
        &reading,
        &d1_oracle(appended.as_bytes()),
        "the marker arrived by append",
    );
}

#[test]
fn t10_1_the_classifier_reads_records_not_line_numbers() {
    // Constructed: D1 with three records the reader ignores inserted before line 121, moving every
    // later record three lines down. The wall is D1's.
    let lines = d1_lines();
    let mut bytes = lines[..120].concat();
    for n in 0..3 {
        let record = serde_json::json!({"type": "summary", "summary": format!("inserted {n}"),
            "leafUuid": format!("c0000000-0000-4000-8000-00000000010{n}")});
        bytes.push_str(&record.to_string());
        bytes.push('\n');
    }
    bytes.push_str(&lines[120..].concat());
    let reading = read_d1(bytes.as_bytes());
    assert_wall(&reading, D1_WALL, "D1, lines moved");
    assert_oracle(&reading, &d1_oracle(bytes.as_bytes()), "D1, lines moved");
}

#[test]
fn t10_1_a_session_with_no_background_agent_reads_the_oracles_wall() {
    // Every native file holding no `pendingBackgroundAgentCount`: C5, the live L1, and C1 before
    // its first pending record (line 460). Rule Ta reads them as it reads every other.
    let cases: [(&str, &str, Vec<u8>); 3] = [
        (P59, C5, native(P59, C5)),
        (PLIVE, L1, live(L1)),
        (P59, C1, first_lines(&native(P59, C1), 459)),
    ];
    for (folder, stem, bytes) in cases {
        assert!(
            !String::from_utf8_lossy(&bytes).contains("pendingBackgroundAgentCount"),
            "test setup: {stem} holds no pending count"
        );
        let home = Home::new();
        home.write(folder, stem, &bytes);
        let reading = complete(&mut home.reader(), stem, folder);
        assert_oracle(&reading, &oracle(&bytes, stem), stem);
    }
}

#[test]
fn t10_1_the_oracle_reads_d5s_nine_walls_to_the_millisecond() {
    // The independent oracle (Rules Cs and Ta from the design's text) against D5's native table —
    // the same nine walls J56 pins through the real lane: a counted aggregate or a dropped ordinary
    // record moves a figure by at least D5's 17 s.
    const SESSIONS: [(&str, u64, WallQuality); 9] = [
        (
            "874c6345-2afe-481a-8412-c9cbfc412216",
            165_044,
            WallQuality::Exact,
        ),
        (
            "d08a7da3-c037-48b5-b853-691cd13ec9eb",
            61_587,
            WallQuality::Estimated,
        ),
        (
            "3f7dbd35-3215-4513-ba38-32fce580b3c3",
            49_482,
            WallQuality::Estimated,
        ),
        (
            "f9dfb13e-1bd7-4838-9dc9-9351cfad314d",
            24_898,
            WallQuality::Estimated,
        ),
        (
            "04b5a9fc-faf1-49b5-8f4d-670f448467a6",
            15_504,
            WallQuality::Estimated,
        ),
        (
            "311596fa-fcba-4f12-b0fc-ea66957dc012",
            19_529,
            WallQuality::Estimated,
        ),
        (
            "9698b5a4-7169-42f3-aa9b-b9ba2a2fa9b4",
            39_051,
            WallQuality::Estimated,
        ),
        (
            "168d6ba2-b1bd-4e63-a4ce-986b6d988ec8",
            36_704,
            WallQuality::Exact,
        ),
        (
            "452e1204-f0e6-462b-8627-4d30c8de5c76",
            32_518,
            WallQuality::Estimated,
        ),
    ];
    let projects = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/claude-ledger-d5/projects");
    for (stem, wall, quality) in SESSIONS {
        let main = std::fs::read_dir(&projects)
            .unwrap()
            .map(|folder| folder.unwrap().path().join(format!("{stem}.jsonl")))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("D5 session {stem} is committed"));
        let records: Vec<serde_json::Value> = std::fs::read_to_string(main)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let found = claude_oracle::rule_ta(&records, stem, &std::collections::BTreeSet::new())
            .unwrap_or_else(|| panic!("{stem}: the design defines a wall"));
        assert_eq!(
            (found.millis_text(), found.quality),
            (wall.to_string(), quality),
            "{stem}"
        );
    }
}

#[test]
fn t10_2_d1_agrees_at_every_chunk_boundary_and_across_the_append_that_brings_its_aggregate() {
    let bytes = d1();
    let expected = d1_oracle(&bytes);
    for budget in [1, 4_095, 4_096, 65_536, u64::MAX] {
        let home = Home::new();
        home.write(PD1, D1, &bytes);
        with_d1_agents(&home, D1);
        let (reading, _) = read_through(&mut home.reader(), D1, PD1, budget).unwrap();
        assert_wall(&reading, D1_WALL, &format!("budget {budget}"));
        assert_oracle(&reading, &expected, &format!("D1 at budget {budget}"));
    }
    // The pending run on disk first (through line 179), then the rest appended — the aggregate on
    // line 188 among it — and refreshed by the same reader.
    let lines = d1_lines();
    let home = Home::new();
    home.write(PD1, D1, lines[..179].concat().as_bytes());
    with_d1_agents(&home, D1);
    let mut reader = home.reader();
    let before = complete(&mut reader, D1, PD1);
    assert_oracle(
        &before,
        &d1_oracle(lines[..179].concat().as_bytes()),
        "D1 through 179",
    );
    home.append(PD1, D1, lines[179..].concat().as_bytes());
    let reading = complete(&mut reader, D1, PD1);
    assert_wall(&reading, D1_WALL, "D1 after the append");
    assert_oracle(&reading, &expected, "D1 after the append");
}

/// Constructed: a `--fork-session` of D1 as Claude Code writes one (the live L2's shape): D1's first
/// `copied` lines with the fork's `sessionId` and `session_id` naming D1, then `own` lines.
fn d1_fork(fork: &str, copied: usize, own: &[String]) -> Vec<u8> {
    let lines = d1_lines();
    let mut bytes = String::new();
    for line in &lines[..copied] {
        bytes.push_str(&edited(line, |r| {
            if r.get("sessionId").is_some() {
                r["sessionId"] = serde_json::json!(fork);
                r["session_id"] = serde_json::json!(D1);
            }
        }));
    }
    for line in own {
        bytes.push_str(line);
    }
    bytes.into_bytes()
}

/// A constructed own `turn_duration` record of Session `stem`.
fn own_turn(stem: &str, uuid: &str, at: &str, ms: u64) -> String {
    format!(
        "{}\n",
        serde_json::json!({"type": "system", "subtype": "turn_duration", "sessionId": stem,
            "uuid": uuid, "parentUuid": null, "isSidechain": false, "isMeta": false,
            "cwd": PD1, "timestamp": at, "durationMs": ms})
    )
}

#[test]
fn t10_2_a_fork_a_duplicated_uuid_and_an_unknown_ancestor_agree_with_the_oracle() {
    const FORK: &str = "58b6b221-d9b7-406c-ba3c-00000000f0c1";
    // A fork copying D1 through its pending launch turn (line 130), then one own turn that begins
    // after that copied run ended: the copies add nothing, the own turn is kept.
    let own = [own_turn(
        FORK,
        "c0000000-0000-4000-8000-0000000f0c11",
        "2026-11-07T23:55:00.000Z",
        1_500,
    )];
    let fork = d1_fork(FORK, 130, &own);
    let parent = d1();
    let home = Home::new();
    home.write(PD1, D1, &parent);
    home.write(PD1, FORK, &fork);
    let reading = complete(&mut home.reader(), FORK, PD1);
    let expected = claude_oracle::expect_with_candidates(
        &fork,
        FORK,
        &[],
        &[Named {
            id: D1,
            jsonl: Some(&parent),
        }],
    )
    .unwrap();
    // The copies are the ancestor's turns: no wall of the fork's own comes from them (the one own
    // record has no own start record to close — the oracle and the reader agree it is no turn).
    assert_oracle(&reading, &expected, "D1's fork");

    // The same fork with its parent gone: ownership unproved, every own fact unknown.
    let home = Home::new();
    home.write_alone(PD1, FORK, &fork);
    let reading = complete(&mut home.reader(), FORK, PD1);
    let expected = claude_oracle::expect_with_candidates(
        &fork,
        FORK,
        &[],
        &[Named {
            id: D1,
            jsonl: None,
        }],
    )
    .unwrap();
    assert!(matches!(timing(&reading).turn.wall.fact, Fact::Unknown(_)));
    assert_oracle(&reading, &expected, "D1's fork, parent gone");

    // D1 with a pending record (line 179) written twice, the same uuid: the run grows by one
    // record, its closer (line 188) still contains every record of it, and reader and oracle agree
    // (Rule Tb adds no deduplication of its own: a record is a record, as before this slice).
    let lines = d1_lines();
    let mut doubled = lines[..179].concat();
    doubled.push_str(&lines[178]);
    doubled.push_str(&lines[179..].concat());
    let reading = read_d1(doubled.as_bytes());
    assert_oracle(
        &reading,
        &d1_oracle(doubled.as_bytes()),
        "D1, line 179 twice",
    );
}

// ================================================================================================
// Arc 21 slice 2, saboteur survivors S-11, S-12, S-13: three constructed boundaries of the Claude
// Code timing recipes (Rule Ta's reach-back, Rule Cu's first notification, Rule Cm's request
// identity). Constructed — no native record sits exactly on these edges — and each says so.
// ================================================================================================

/// The ISO stamp `ms` milliseconds after 2026-02-01T00:00:00.000Z (under an hour).
fn at_ms(ms: u64) -> String {
    format!(
        "2026-02-01T00:{:02}:{:02}.{:03}Z",
        ms / 60_000,
        ms / 1_000 % 60,
        ms % 1_000
    )
}

/// A constructed human prompt of Session `C5` stamped `ms` after the base.
fn prompt_at(uuid: &str, ms: u64) -> String {
    stamped(&constructed_prompt(C5, uuid, "ask"), &at_ms(ms))
}

fn wall_and_busy(facts: &agentlemancer_core::ledger::BusyTime) -> (Fact<Span>, Fact<Span>) {
    (facts.wall.fact.clone(), facts.busy.fact.clone())
}

#[test]
fn s11_the_reach_back_bound_accepts_a_candidate_at_100_ms_and_refuses_one_past_it() {
    // Rule Ta (amendment A1, D5 O10): an aggregate whose implied start (stamp − duration) lies within
    // 100 ms of exactly one earlier turn's start closes the turn it was written in. Turn A starts at
    // 1000 and ends by its own record at 2000 (duration 1000); turn B starts at 5000 and has no
    // ordinary record, only the aggregate stamped 6000. The aggregate's duration is chosen so its
    // implied start is `gap` ms before A's start; B's own start is 4000 ms from it.
    for (gap, closed) in [(99_u64, true), (100, true), (101, false)] {
        let aggregate_ms = 6_000 - (1_000 - gap); // implied start = 1000 - gap
        let bytes = format!(
            "{}{}{}{}",
            prompt_at("c0000000-0000-4000-8000-0000000000a1", 1_000),
            own_turn(
                C5,
                "c0000000-0000-4000-8000-0000000000a2",
                &at_ms(2_000),
                1_000
            ),
            prompt_at("c0000000-0000-4000-8000-0000000000a3", 5_000),
            own_turn(
                C5,
                "c0000000-0000-4000-8000-0000000000a4",
                &at_ms(6_000),
                aggregate_ms
            ),
        );
        let turn = timing(&read_constructed(bytes.as_bytes()).unwrap()).turn;
        let expected = if closed {
            // A [1000, 2000] and B [5000, 6000], every end a native record's.
            Fact::Exact(Span::from_millis(2_000))
        } else {
            // Past the bound the aggregate names no turn: B has no end and the wall is A's alone.
            Fact::Partial(Span::from_millis(1_000))
        };
        assert_eq!(turn.wall.fact, expected, "implied start {gap} ms before A");
    }
}

#[test]
fn s12_a_launch_ends_at_its_first_task_notification_and_a_later_one_adds_nothing() {
    // Rule Cu: a background tool is timed from its tool use (1 ms) to the first notification that
    // names it (11 ms); a second notification (21 ms) for the same id is a repeat, not an end.
    let launch = edited(&main_request("msg_bg", &at_ms(1)), |r| {
        r["message"]["content"][0]["name"] = serde_json::json!("Bash");
        r["message"]["content"][0]["input"] = serde_json::json!({"run_in_background": true});
    });
    let notification = |uuid: &str, ms: u64| {
        let text = "<task-notification><tool-use-id>toolu_msg_bg</tool-use-id></task-notification>";
        edited(&prompt_at(uuid, ms), |r| {
            r["message"]["content"] = serde_json::json!(text);
            r["origin"] = serde_json::json!({"kind": "task-notification"});
        })
    };
    let bytes = format!(
        "{}{launch}{}{}",
        prompt_at("c0000000-0000-4000-8000-0000000000c1", 0),
        notification("c0000000-0000-4000-8000-0000000000c2", 11),
        notification("c0000000-0000-4000-8000-0000000000c3", 21),
    );
    let tool = timing(&read_constructed(bytes.as_bytes()).unwrap()).tool;
    assert_eq!(
        wall_and_busy(&tool),
        (
            Fact::Estimated(Span::from_millis(10)),
            Fact::Estimated(Span::from_millis(10))
        ),
        "the second notification does not move the end to 21 ms"
    );
}

#[test]
fn s13_one_request_id_written_in_the_main_and_a_subagent_file_adds_its_busy_once() {
    // Rule Cm: a request is an `api-request` id, not a (file, id) pair. The same request, spanning
    // [1, 11] ms, is written in the main transcript and in a subagent's file (no checkpoint, so busy
    // is the sum of the requests): wall and busy are both 10 ms, not 20.
    let request = |id: &str| {
        format!(
            "{}\n",
            serde_json::json!({"type": "api-request", "sessionId": C5, "id": id,
                "timestamp": at_ms(1)})
        )
    };
    let answer = |request_id: &str, message: &str, sidechain: bool| {
        edited(&main_request(message, &at_ms(11)), |r| {
            r["requestRef"] = serde_json::json!(request_id);
            r["isSidechain"] = serde_json::json!(sidechain);
        })
    };
    let main = format!(
        "{}{}{}",
        prompt_at("c0000000-0000-4000-8000-0000000000d1", 0),
        request("req_shared"),
        answer("req_shared", "msg_main", false),
    );
    let sub = format!(
        "{}{}",
        request("req_shared"),
        answer("req_shared", "msg_sub", true)
    );
    let home = Home::new();
    home.write(P59, C5, main.as_bytes());
    write_subagent(&home, "agent-a.jsonl", sub.as_bytes());
    let reading = complete(&mut home.reader(), C5, P59);
    assert_eq!(
        wall_and_busy(&timing(&reading).model),
        (
            Fact::Estimated(Span::from_millis(10)),
            Fact::Estimated(Span::from_millis(10))
        ),
    );
}
