//! The reader's multi-source progress and its held errors, over generated transcripts (every
//! record is `{}`: a record of no known type, counted as nothing, parsed as JSON).

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test's failed `unwrap` or `expect` is its failure"
)]

use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::SessionId;
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader as _, LedgerRequest, LedgerStep, ReadBudget,
};

use super::ClaudeLedgerReader;

struct Estate {
    root_dir: tempfile::TempDir,
    main: PathBuf,
    subagents: PathBuf,
    reader: ClaudeLedgerReader,
}

fn estate() -> Estate {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("projects").join("-w");
    fs::create_dir_all(&project).unwrap();
    let subagents = project.join("s1").join("subagents");
    fs::create_dir_all(&subagents).unwrap();
    Estate {
        main: project.join("s1.jsonl"),
        subagents,
        reader: ClaudeLedgerReader::new(root.path().to_path_buf()),
        root_dir: root,
    }
}

fn read(reader: &mut ClaudeLedgerReader, budget: u64) -> Result<LedgerStep, LedgerReadError> {
    reader.read(&LedgerRequest {
        session: SessionId::new("s1".to_owned()),
        folder: Path::new("/w").to_path_buf(),
        budget: ReadBudget::new(budget),
    })
}

fn bytes_of(step: &LedgerStep) -> u64 {
    let (LedgerStep::Complete { cost, .. } | LedgerStep::InProgress { cost, .. }) = step;
    cost.content_bytes + cost.verification_bytes
}

/// Reads until the step settles; `Err` is returned as the answer. At most `limit` reads, each
/// within its budget.
fn settle(
    reader: &mut ClaudeLedgerReader,
    budget: u64,
    limit: usize,
) -> Result<usize, LedgerReadError> {
    for reads in 1..=limit {
        let step = read(reader, budget)?;
        assert!(
            bytes_of(&step) <= budget,
            "a step spent more than its budget"
        );
        if matches!(step, LedgerStep::Complete { .. }) {
            return Ok(reads);
        }
    }
    panic!("still in progress after {limit} reads at budget {budget}");
}

const MAIN_LINES: usize = 1000;
const SUB_LINES: usize = 500;

#[test]
fn a_budget_that_ends_exactly_at_a_source_boundary_still_completes_cold_and_warm() {
    for extra in [0_u64, 1, 2, 3, 1500] {
        let mut e = estate();
        fs::write(&e.main, "{}\n".repeat(MAIN_LINES)).unwrap();
        fs::write(e.subagents.join("a.jsonl"), "{}\n".repeat(SUB_LINES)).unwrap();
        let budget = (MAIN_LINES as u64) * 3 + extra;
        settle(&mut e.reader, budget, 6).unwrap_or_else(|error| panic!("cold {budget}: {error}"));
        // A refresh proves both prefixes again, within the same boundary.
        settle(&mut e.reader, budget, 6).unwrap_or_else(|error| panic!("warm {budget}: {error}"));
    }
}

#[test]
fn a_budget_inside_the_subagent_prefix_completes_a_refresh() {
    let mut e = estate();
    fs::write(&e.main, "{}\n".repeat(MAIN_LINES)).unwrap();
    fs::write(e.subagents.join("a.jsonl"), "{}\n".repeat(SUB_LINES)).unwrap();
    settle(&mut e.reader, 1 << 20, 3).unwrap();
    for budget in [MAIN_LINES as u64 * 3 + 7, MAIN_LINES as u64 * 3 + 600, 97] {
        settle(&mut e.reader, budget, 200).unwrap_or_else(|error| panic!("{budget}: {error}"));
    }
}

const PREFIX_LINES: usize = 4000;

/// A file of `PREFIX_LINES` empty records and a last line `last`.
fn with_last(last: &str) -> String {
    let mut text = "{}\n".repeat(PREFIX_LINES);
    text.push_str(last);
    text.push('\n');
    text
}

#[test]
fn a_repaired_main_transcript_is_not_answered_with_its_old_error_before_its_prefix_is_proved() {
    let mut e = estate();
    fs::write(&e.main, with_last("xx")).unwrap();
    assert!(matches!(
        read(&mut e.reader, 1 << 20),
        Err(LedgerReadError::Malformed { .. })
    ));
    fs::write(&e.main, with_last("{}")).unwrap();
    // Every step of the re-proof is progress, never the error of bytes that are gone.
    settle(&mut e.reader, 1024, 200).expect("repaired");
}

#[test]
fn a_repaired_subagent_transcript_is_not_answered_with_its_old_error_before_its_prefix_is_proved() {
    let mut e = estate();
    fs::write(&e.main, "{}\n").unwrap();
    let sub = e.subagents.join("a.jsonl");
    fs::write(&sub, with_last("xx")).unwrap();
    assert!(matches!(
        read(&mut e.reader, 1 << 20),
        Err(LedgerReadError::Malformed { .. })
    ));
    fs::write(&sub, with_last("{}")).unwrap();
    settle(&mut e.reader, 1024, 200).expect("repaired");
}

#[test]
fn an_unrepaired_error_is_still_answered_once_its_prefix_is_proved() {
    let mut e = estate();
    fs::write(&e.main, with_last("xx")).unwrap();
    assert!(read(&mut e.reader, 1 << 20).is_err());
    let mut last = Ok(0);
    for _ in 0..200 {
        last = read(&mut e.reader, 1024).map(|_| 0);
        if last.is_err() {
            break;
        }
    }
    assert!(matches!(last, Err(LedgerReadError::Malformed { .. })));
}

#[test]
fn a_fifo_in_place_of_a_transcript_is_refused_without_blocking() {
    for main in [true, false] {
        let mut e = estate();
        fs::write(&e.main, "{}\n").unwrap();
        let fifo = if main {
            fs::remove_file(&e.main).unwrap();
            e.main.clone()
        } else {
            e.subagents.join("a.jsonl")
        };
        let root = fifo.parent().unwrap().to_path_buf();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &root)
                .env("XDG_CONFIG_HOME", &root)
                .env("XDG_DATA_HOME", &root)
                .env("XDG_CACHE_HOME", &root)
                .env("XDG_STATE_HOME", &root)
                .env("PI_CODING_AGENT_DIR", &root)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let answer = read(&mut e.reader, 1 << 20);
            let _ = tx.send(answer);
        });
        let answer = rx.recv_timeout(std::time::Duration::from_secs(10));
        if answer.is_err() {
            // Release the parked open so the test process can end, then fail.
            let _ = fs::OpenOptions::new().read(true).write(true).open(&fifo);
        }
        worker.join().unwrap();
        assert!(
            matches!(
                answer,
                Ok(Err(LedgerReadError::Unreadable {
                    retry: agentlemancer_core::ports::Retry::Terminal
                }))
            ),
            "main={main}: {answer:?}"
        );
    }
}

// ---- Rule Fk: the Sessions a transcript names, read for their record uuids ---------------------

use agentlemancer_core::ledger::{AncestorMiss, Fact, LedgerReading, OwnershipMiss, Reason};

/// A constructed typed prompt of Session `stem` (uuid `uuid`) that names `named` as its
/// predecessor when given.
fn prompt(stem: &str, uuid: &str, named: Option<&str>) -> String {
    let mut record = serde_json::json!({
        "type": "user", "sessionId": stem, "uuid": uuid, "isSidechain": false,
        "timestamp": "2026-02-01T00:00:00.000Z", "origin": {"kind": "human"},
        "promptSource": "typed", "message": {"role": "user", "content": "ask"},
    });
    if let Some(named) = named {
        record["session_id"] = serde_json::Value::String(named.to_owned());
    }
    format!("{record}\n")
}

/// Reads Session `s1` to a settled reading.
fn reading_of(reader: &mut ClaudeLedgerReader, budget: u64) -> LedgerReading {
    for _ in 0..100_000 {
        if let LedgerStep::Complete { reading, .. } = read(reader, budget).unwrap() {
            return *reading;
        }
    }
    panic!("never completed");
}

/// A fork `s1` of `p1`: the parent's `count` prompts copied under the fork's own `sessionId`, then
/// one of its own.
fn fork_of_parent(e: &Estate, count: usize) -> (String, String) {
    let mut parent = String::new();
    let mut fork = String::new();
    for n in 0..count {
        parent.push_str(&prompt("p1", &format!("u{n}"), None));
        fork.push_str(&prompt("s1", &format!("u{n}"), Some("p1")));
    }
    fork.push_str(&prompt("s1", "own", None));
    fs::write(&e.main, &fork).unwrap();
    (parent, fork)
}

#[test]
fn a_named_session_that_appears_or_vanishes_between_readings_changes_the_facts_and_the_generation()
{
    let mut e = estate();
    fork_of_parent(&e, 3);
    let gone = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(
        gone.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    assert_eq!(gone.facts.turns.fact, Fact::Unknown(Reason::NotRecorded));

    // The named Session's transcript appears: the copies are its.
    let (parent, _) = fork_of_parent(&e, 3);
    let parent_path = e.main.with_file_name("p1.jsonl");
    fs::write(&parent_path, parent).unwrap();
    let decided = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(decided.facts.turns.fact, Fact::Exact(1));
    assert_eq!(decided.facts.ownership_miss, None);
    assert_eq!(decided.coverage.files, 2);
    assert!(
        decided.generation > gone.generation,
        "the facts moved non-monotonically"
    );
    let steady = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(steady.generation, decided.generation, "nothing changed");

    // It vanishes again.
    fs::remove_file(&parent_path).unwrap();
    let lost = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(
        lost.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    assert!(lost.generation > decided.generation);
}

#[test]
fn a_budget_that_ends_inside_a_candidate_ancestor_reads_on_and_answers_the_whole_reading() {
    let mut e = estate();
    let (parent, _) = fork_of_parent(&e, 600);
    fs::write(e.main.with_file_name("p1.jsonl"), parent).unwrap();
    let whole = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(whole.facts.turns.fact, Fact::Exact(1));
    let mut fresh = estate();
    let (parent, _) = fork_of_parent(&fresh, 600);
    fs::write(fresh.main.with_file_name("p1.jsonl"), parent).unwrap();
    let chunked = reading_of(&mut fresh.reader, 8 * 1024);
    assert_eq!(chunked.facts.turns, whole.facts.turns);
    assert_eq!(chunked.facts.ownership_miss, None);
}

/// A candidate ancestor replaced after its slot settled, while a subagent file still has the pass
/// in progress: the shared proof is dropped at the final re-stamp and the pass must read the
/// transcript again, not stay `InProgress` over a settled slot with no proof.
#[test]
fn an_ancestor_replaced_mid_pass_is_read_again_and_the_pass_completes() {
    let mut e = estate();
    let (parent, _) = fork_of_parent(&e, 3);
    let parent_path = e.main.with_file_name("p1.jsonl");
    fs::write(&parent_path, &parent).unwrap();
    fs::write(e.subagents.join("a.jsonl"), "{}\n".repeat(20_000)).unwrap();
    let first = read(&mut e.reader, 4096).unwrap();
    assert!(
        matches!(first, LedgerStep::InProgress { .. }),
        "the subagent file keeps the pass open"
    );
    let replacement = e.main.with_file_name("p1.new");
    fs::write(&replacement, &parent).unwrap();
    fs::rename(&replacement, &parent_path).unwrap();
    let reads = settle(&mut e.reader, 4096, 100).unwrap();
    assert!(reads < 100);
    let after = reading_of(&mut e.reader, 4096);
    assert_eq!(after.facts.turns.fact, Fact::Exact(1));
    assert_eq!(after.facts.ownership_miss, None);
}

#[test]
fn a_named_id_that_walks_out_of_the_projects_folder_is_gone_and_never_opened() {
    let mut e = estate();
    // `<home>/secret.jsonl` is where `projects/<dir>/../../secret.jsonl` would land.
    let home = e
        .main
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .unwrap();
    fs::write(home.join("secret.jsonl"), prompt("secret", "u0", None)).unwrap();
    let mut text = prompt("s1", "u0", Some("../../secret"));
    text.push_str(&prompt("s1", "own", None));
    fs::write(&e.main, text).unwrap();
    let reading = reading_of(&mut e.reader, u64::MAX);
    assert_eq!(
        reading.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    assert_eq!(reading.coverage.files, 1);
}

// ---- Rule Ta: what each `turn_duration` record is --------------------------------------------

use agentlemancer_core::ledger::timing::{HistoryGaps, TimingHistory, compose};
use agentlemancer_core::ledger::{Span, TimingReason};
use serde_json::{Value, json};

/// A record of Session `s1` at `at` ms after `2026-02-01T00:00:00Z`.
fn rec(kind: &str, at: u64, extra: &Value) -> String {
    let mut record = json!({
        "type": kind, "sessionId": "s1", "isSidechain": false,
        "uuid": format!("{kind}-{at}"),
        "timestamp": format!("2026-02-01T00:00:{:02}.{:03}Z", at / 1000, at % 1000),
    });
    for (key, value) in extra.as_object().unwrap() {
        record[key] = value.clone();
    }
    format!("{record}\n")
}

fn human(at: u64) -> String {
    rec(
        "user",
        at,
        &json!({"origin": {"kind": "human"}, "promptSource": "typed", "turnOrigin": "human",
            "promptId": format!("p{at}"), "message": {"role": "user", "content": "ask"}}),
    )
}

fn wake(at: u64) -> String {
    rec(
        "user",
        at,
        &json!({"turnOrigin": "task_notification", "promptId": format!("p{at}"), "isMeta": true,
            "message": {"role": "user", "content": "<task-notification>x</task-notification>"}}),
    )
}

fn answer(at: u64) -> String {
    rec(
        "assistant",
        at,
        &json!({"message": {"id": format!("m{at}"), "role": "assistant", "content": [{"type": "text", "text": "ok"}]}}),
    )
}

fn summary(at: u64) -> String {
    rec("system", at, &json!({"subtype": "stop_hook_summary"}))
}

fn closer(at: u64, ms: u64) -> String {
    rec(
        "system",
        at,
        &json!({"subtype": "turn_duration", "durationMs": ms}),
    )
}

/// The composed turn wall and waiting of a transcript made of `records`.
fn walls(records: &[String]) -> (Fact<Span>, Vec<TimingReason>, Fact<Span>) {
    let mut e = estate();
    fs::write(&e.main, records.concat()).unwrap();
    let reading = reading_of(&mut e.reader, u64::MAX);
    let facts = compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        agentlemancer_core::domain::HarnessKind::ClaudeCode,
    );
    (
        facts.turn.wall.fact,
        facts.turn.wall.reasons,
        facts.waiting.wall.fact,
    )
}

#[test]
fn an_ordinary_turn_ends_at_its_record_and_its_wait_is_what_the_timer_left_out() {
    // The prompt at 0; the timer started 400 ms later (a dialog held the turn) and ran 600 ms.
    let (turn, reasons, wait) = walls(&[human(0), answer(900), summary(1000), closer(1000, 600)]);
    assert_eq!(turn, Fact::Exact(Span::from_millis(1000)));
    assert_eq!(reasons, Vec::<TimingReason>::new());
    assert_eq!(wait, Fact::Exact(Span::from_millis(400)));
}

#[test]
fn a_record_that_reaches_back_to_an_earlier_turn_is_an_aggregate_and_is_left_out() {
    // T1 [0, 1000]; a wake at 2000 starts a segment; its record at 3000 carries a timer started at
    // 20 ms (T1's own start): an aggregate, never added — the wake segment ends at the record.
    let (turn, reasons, wait) = walls(&[
        human(0),
        summary(999),
        closer(1000, 1000),
        wake(2000),
        answer(2500),
        summary(2999),
        closer(3000, 2980),
    ]);
    assert_eq!(
        turn,
        Fact::Exact(Span::from_millis(2000)),
        "T1 1000 + wake 1000"
    );
    assert_eq!(reasons, Vec::<TimingReason>::new());
    assert!(
        matches!(wait, Fact::Partial(_)),
        "the aggregate-closed turn's wait is unknown: {wait:?}"
    );
}

#[test]
fn a_record_that_reaches_back_to_no_turn_or_to_several_is_unclassified_and_partial() {
    // The implied start (2000 - 1500 = 500) is near no turn's start.
    let (turn, reasons, _) = walls(&[human(0), closer(1000, 1000), wake(2000), closer(2000, 1500)]);
    assert!(matches!(turn, Fact::Partial(_)), "{turn:?}");
    assert_eq!(reasons, vec![TimingReason::NativeIntervalIncomplete]);
}

#[test]
fn a_turn_with_no_record_ends_at_its_last_activity_estimated_and_its_wait_is_unknown() {
    let (turn, reasons, wait) = walls(&[human(0), answer(700)]);
    assert_eq!(turn, Fact::Estimated(Span::from_millis(700)));
    assert_eq!(reasons, Vec::<TimingReason>::new());
    assert_eq!(
        wait,
        Fact::Unknown(agentlemancer_core::ledger::Reason::NotRecorded)
    );
}

// ---- a tree that was not read is never a smaller complete tree (F-1) --------------------------

/// The real file system but for one folder's listing, which fails with `kind`.
struct Denying {
    inner: super::RealFs,
    denied: PathBuf,
    kind: std::io::ErrorKind,
}

impl super::SourceFs for Denying {
    fn metadata(&self, path: &Path) -> std::io::Result<super::SourceMeta> {
        self.inner.metadata(path)
    }

    fn read_dir(&self, dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
        if dir == self.denied {
            return Err(std::io::Error::from(self.kind));
        }
        self.inner.read_dir(dir)
    }

    fn open(&self, path: &Path) -> std::io::Result<Box<dyn crate::ledger_jsonl::SourceFile>> {
        self.inner.open(path)
    }
}

#[test]
fn a_nested_subagent_folder_that_cannot_be_listed_is_an_error_and_one_that_vanished_is_skipped() {
    let e = estate();
    fs::write(&e.main, "{}\n").unwrap();
    let nested = e.subagents.join("workflows");
    fs::create_dir_all(nested.join("run1")).unwrap();
    fs::write(nested.join("run1").join("agent-a.jsonl"), "{}\n").unwrap();
    let home = e.root_dir.path().to_path_buf();
    let reader_over = |kind| {
        ClaudeLedgerReader::with_fs(
            home.clone(),
            Box::new(Denying {
                inner: super::RealFs,
                denied: nested.clone(),
                kind,
            }),
        )
    };
    let mut denied = reader_over(std::io::ErrorKind::PermissionDenied);
    assert!(
        matches!(
            read(&mut denied, 1 << 20),
            Err(LedgerReadError::Unreadable { .. })
        ),
        "an unreadable subtree is not a smaller tree"
    );
    let mut vanished = reader_over(std::io::ErrorKind::NotFound);
    assert!(matches!(
        read(&mut vanished, 1 << 20),
        Ok(LedgerStep::Complete { .. })
    ));
}

#[test]
fn an_assistant_record_whose_ownership_is_not_recorded_leaves_every_timing_unowned() {
    use agentlemancer_core::domain::HarnessKind;
    use agentlemancer_core::ledger::timing::{HistoryGaps, TimingHistory, compose};
    let mut e = estate();
    // No `sessionId`: whose request this is cannot be told.
    let record = serde_json::json!({
        "type": "assistant", "uuid": "a1", "timestamp": "2026-02-01T00:00:01.000Z",
        "message": {"id": "m1", "role": "assistant", "content": []},
    });
    fs::write(&e.main, format!("{record}\n")).unwrap();
    let reading = reading_of(&mut e.reader, 1 << 20);
    let facts = compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::ClaudeCode,
    );
    for (what, component) in [
        ("turn", &facts.turn.wall),
        ("model wall", &facts.model.wall),
        ("model busy", &facts.model.busy),
        ("tool wall", &facts.tool.wall),
        ("tool busy", &facts.tool.busy),
        ("waiting", &facts.waiting.wall),
    ] {
        assert!(
            matches!(component.fact, Fact::Unknown(_)),
            "{what}: {component:?}"
        );
    }
}
