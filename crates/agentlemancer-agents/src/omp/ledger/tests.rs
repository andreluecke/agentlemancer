//! The omp reader's inline cases: the number scanner, the multi-source pass, and the ancestor's
//! state through a pass (ADR-0049). Every record here is constructed.

use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_core::ledger::{AncestorMiss, Fact, LedgerReading, OwnershipMiss};
use agentlemancer_core::ports::{LedgerReadError, LedgerRequest, LedgerStep, ReadBudget};

use super::*;
use crate::ledger_jsonl::SourceFile;
use crate::must::Must;

const PARENT: &str = "0a0a0a0a-0000-7000-8000-000000000001";
const CHILD: &str = "0b0b0b0b-0000-7000-8000-000000000002";

fn file_name(id: &str) -> String {
    format!("2026-02-01T00-00-00-000Z_{id}.jsonl")
}

fn head(id: &str, parent: Option<&str>) -> String {
    let parent = parent.map_or_else(String::new, |p| format!(r#","parentSession":"{p}""#));
    format!(
        "{}\n{{\"type\":\"session\",\"version\":3,\"id\":\"{id}\",\"timestamp\":\"2026-02-01T00:00:00.000Z\",\"cwd\":\"/w\"{parent}}}\n",
        r#"{"type":"title","v":1,"title":"","pad":"  "}"#
    )
}

fn prompt(n: usize) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"p{n:07}\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:{:02}.000Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"x\"}}],\"attribution\":\"user\"}}}}\n",
        n % 60
    )
}

fn reply(n: usize, total: &str) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"r{n:07}\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:01:{:02}.000Z\",\"message\":{{\"role\":\"assistant\",\"provider\":\"p\",\"model\":\"m\",\"stopReason\":\"stop\",\"content\":[{{\"type\":\"toolCall\",\"id\":\"t{n}\"}}],\"usage\":{{\"input\":1,\"output\":2,\"cacheRead\":0,\"cacheWrite\":0,\"cost\":{{\"total\":{total}}}}}}}}}\n",
        n % 60
    )
}

struct Estate {
    _dir: tempfile::TempDir,
    root: PathBuf,
    reader: OmpLedgerReader,
}

impl Estate {
    fn new() -> Self {
        let dir = tempfile::tempdir().must();
        let root = dir.path().join("agent");
        fs::create_dir_all(root.join("sessions/-w")).must();
        let reader = OmpLedgerReader::new(OmpLedgerRoots {
            agent_dir: root.clone(),
        });
        Self {
            _dir: dir,
            root,
            reader,
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.root.join("sessions/-w").join(file_name(id))
    }

    fn write(&self, id: &str, body: &str) {
        fs::write(self.path(id), body).must();
    }

    fn request(id: &str, budget: u64) -> LedgerRequest {
        LedgerRequest {
            session: SessionId::new(id.to_owned()),
            folder: Path::new("/w").to_path_buf(),
            budget: ReadBudget::new(budget),
        }
    }

    /// Reads to a settled answer; the number of steps and the reading.
    fn settle(&mut self, id: &str, budget: u64) -> Result<(usize, LedgerReading), LedgerReadError> {
        for steps in 1..10_000 {
            if let LedgerStep::Complete { reading, .. } =
                self.reader.read(&Self::request(id, budget))?
            {
                return Ok((steps, *reading));
            }
        }
        panic!("never completed");
    }
}

#[test]
fn the_number_scanner_reads_raw_text_at_a_path_and_nothing_else() {
    let line = br#"{"a": {"total": 9}, "message": {"text": "\"usage\": {\"cost\": 1}", "usage": {"input": 1, "cost": {"x": [1, {"total": 7}], "total": 0.1000000000000000055}}, "details": {"wallTimeMs":6.4613839983940125}}}"#;
    let cost = ["message", "usage", "cost", "total"];
    assert_eq!(raw_number(line, &cost), Some("0.1000000000000000055"));
    assert_eq!(
        raw_number(line, &["message", "details", "wallTimeMs"]),
        Some("6.4613839983940125")
    );
    assert_eq!(
        raw_number(line, &["message", "usage", "cost", "nope"]),
        None
    );
    assert_eq!(
        raw_number(line, &["message", "text"]),
        None,
        "a string is not a number"
    );
    assert_eq!(raw_number(line, &["total"]), None, "only at the given path");
    assert_eq!(raw_number(b"{}", &cost), None);
    assert_eq!(raw_number(br#"{"a":1e-5}"#, &["a"]), Some("1e-5"));
}

#[test]
fn a_budget_that_ends_inside_an_ancestor_file_reads_on_and_answers_what_a_whole_read_answers() {
    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    for n in 0..400 {
        parent.push_str(&prompt(n));
        parent.push_str(&reply(n, "0.25"));
    }
    estate.write(PARENT, &parent);
    // The fork: its parent's records verbatim, then one of its own.
    let mut child = head(CHILD, Some(PARENT));
    child.push_str(&parent[head(PARENT, None).len()..]);
    child.push_str(&prompt(1000));
    estate.write(CHILD, &child);

    let (_, whole) = estate.settle(CHILD, u64::MAX).must();
    assert_eq!(
        whole.facts.turns.fact,
        Fact::Exact(1),
        "only its own prompt"
    );
    assert_eq!(whole.facts.ownership_miss, None);
    assert_eq!(whole.coverage.files, 2);

    let mut fresh = Estate::new();
    fresh.write(PARENT, &parent);
    fresh.write(CHILD, &child);
    let (steps, chunked) = fresh.settle(CHILD, 4096).must();
    assert!(steps > 10, "a small budget is many steps: {steps}");
    assert_eq!(chunked.facts.turns, whole.facts.turns);
    assert_eq!(chunked.facts.tool_calls, whole.facts.tool_calls);
    assert_eq!(chunked.facts.cost, whole.facts.cost);
    assert_eq!(chunked.facts.ownership_miss, None);
    assert_eq!(chunked.facts.context_used, whole.facts.context_used);
}

#[test]
fn an_ancestor_that_appears_after_a_reading_is_a_new_generation_and_one_that_vanishes_too() {
    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    parent.push_str(&prompt(1));
    let mut child = head(CHILD, Some(PARENT));
    child.push_str(&prompt(1));
    child.push_str(&prompt(2));
    estate.write(CHILD, &child);
    let (_, gone) = estate.settle(CHILD, u64::MAX).must();
    assert_eq!(
        gone.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
    estate.write(PARENT, &parent);
    let (_, decided) = estate.settle(CHILD, u64::MAX).must();
    assert!(decided.generation > gone.generation);
    assert_eq!(decided.facts.turns.fact, Fact::Exact(1));
    assert_eq!(decided.facts.ownership_miss, None);
    // Nothing changed: the same reading.
    let (_, again) = estate.settle(CHILD, u64::MAX).must();
    assert_eq!(again.generation, decided.generation);
    fs::remove_file(estate.path(PARENT)).must();
    let (_, lost) = estate.settle(CHILD, u64::MAX).must();
    assert!(lost.generation > decided.generation);
    assert_eq!(
        lost.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::Gone))
    );
}

/// The parent is replaced between the pass's step over it and the final re-stamp. A settled slot
/// over a proof whose file is gone must be read again, never answered `InProgress` for ever.
#[test]
fn an_ancestor_replaced_before_the_final_restamp_is_read_again_and_the_pass_completes() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Replace {
        parent: PathBuf,
        replacement: PathBuf,
        opened: AtomicBool,
        fired: AtomicBool,
    }
    impl SourceFs for Arc<Replace> {
        fn metadata(&self, path: &Path) -> std::io::Result<SourceMeta> {
            if path == self.parent
                && self.opened.load(Ordering::SeqCst)
                && !self.fired.swap(true, Ordering::SeqCst)
            {
                fs::rename(&self.replacement, &self.parent).must();
            }
            RealFs.metadata(path)
        }
        fn read_dir(&self, dir: &Path) -> std::io::Result<Vec<std::ffi::OsString>> {
            RealFs.read_dir(dir)
        }
        fn open(&self, path: &Path) -> std::io::Result<Box<dyn SourceFile>> {
            if path == self.parent {
                self.opened.store(true, Ordering::SeqCst);
            }
            RealFs.open(path)
        }
    }

    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    parent.push_str(&prompt(1));
    estate.write(PARENT, &parent);
    let mut child = head(CHILD, Some(PARENT));
    child.push_str(&parent[head(PARENT, None).len()..]);
    child.push_str(&prompt(2));
    estate.write(CHILD, &child);
    let replacement = estate.path(PARENT).with_extension("new");
    fs::write(&replacement, &parent).must();
    let hook = Arc::new(Replace {
        parent: estate.path(PARENT),
        replacement,
        opened: AtomicBool::new(false),
        fired: AtomicBool::new(false),
    });
    estate.reader = OmpLedgerReader::with_fs(
        OmpLedgerRoots {
            agent_dir: estate.root.clone(),
        },
        Box::new(Arc::clone(&hook)),
    );
    let (_, reading) = estate.settle(CHILD, u64::MAX).must();
    assert!(
        hook.fired.load(Ordering::SeqCst),
        "the replacement happened"
    );
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
    assert_eq!(reading.facts.ownership_miss, None);
}

#[test]
fn a_header_naming_a_path_outside_the_sessions_root_or_walking_out_of_it_is_outside() {
    for spec in [
        "/elsewhere/x.jsonl".to_owned(),
        "relative/x.jsonl".to_owned(),
        format!("{}/sessions/../secret.jsonl", "ROOT"),
    ] {
        let mut estate = Estate::new();
        let spec = spec.replace("ROOT", &estate.root.to_string_lossy());
        let mut child = head(CHILD, None);
        child = child.replacen(
            "\"cwd\":\"/w\"",
            &format!("\"cwd\":\"/w\",\"parentSession\":\"{spec}\""),
            1,
        );
        child.push_str(&prompt(1));
        estate.write(CHILD, &child);
        let (_, reading) = estate.settle(CHILD, u64::MAX).must();
        assert_eq!(
            reading.facts.ownership_miss,
            Some(OwnershipMiss::Ancestor(AncestorMiss::Outside)),
            "{spec}"
        );
    }
}

#[test]
fn a_path_header_under_the_sessions_root_is_read_as_the_ancestor() {
    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    parent.push_str(&prompt(1));
    estate.write(PARENT, &parent);
    let spec = estate.path(PARENT).to_string_lossy().into_owned();
    let mut child = head(CHILD, None).replacen(
        "\"cwd\":\"/w\"",
        &format!("\"cwd\":\"/w\",\"parentSession\":\"{spec}\""),
        1,
    );
    child.push_str(&prompt(1));
    child.push_str(&prompt(2));
    estate.write(CHILD, &child);
    let (_, reading) = estate.settle(CHILD, u64::MAX).must();
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
}

#[test]
fn a_subagent_file_adds_to_the_totals_without_a_new_generation_and_its_loss_is_one() {
    let mut estate = Estate::new();
    let mut main = head(PARENT, None);
    main.push_str(&prompt(1));
    main.push_str(&reply(1, "0.5"));
    estate.write(PARENT, &main);
    let (_, before) = estate.settle(PARENT, u64::MAX).must();
    let folder = estate.path(PARENT).with_extension("");
    fs::create_dir_all(folder.join("deeper")).must();
    let sub = folder.join("deeper").join("Agent1.jsonl");
    fs::write(&sub, head("sub", None) + &reply(2, "0.25")).must();
    let (_, with_sub) = estate.settle(PARENT, u64::MAX).must();
    assert_eq!(with_sub.generation, before.generation, "an addition");
    assert_eq!(with_sub.coverage.files, 2);
    assert_eq!(with_sub.facts.tool_calls.fact, Fact::Exact(2));
    assert_eq!(
        with_sub.facts.turns.fact,
        Fact::Exact(1),
        "a subagent never counts turns"
    );
    fs::remove_file(&sub).must();
    let (_, without) = estate.settle(PARENT, u64::MAX).must();
    assert!(without.generation > with_sub.generation, "a removal");
    assert_eq!(without.facts.tool_calls.fact, Fact::Exact(1));
}

#[test]
fn a_wrong_typed_container_is_malformed_at_its_line_and_a_missing_session_is_absent() {
    let mut estate = Estate::new();
    let mut body = head(PARENT, None);
    body.push_str(&prompt(1));
    body.push_str(
        "{\"type\":\"message\",\"id\":\"z0000001\",\"parentId\":null,\"timestamp\":\"t\",\"message\":{\"role\":\"assistant\",\"usage\":7}}\n",
    );
    estate.write(PARENT, &body);
    assert_eq!(
        estate.settle(PARENT, u64::MAX).err(),
        Some(LedgerReadError::Malformed { line: 4 })
    );
    assert_eq!(
        estate.settle("not-a-session", u64::MAX).err(),
        Some(LedgerReadError::Absent)
    );
}

#[test]
fn the_watch_plan_names_the_session_its_folders_the_ancestor_and_the_window_files() {
    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    parent.push_str(&prompt(1));
    estate.write(PARENT, &parent);
    let mut child = head(CHILD, Some(PARENT));
    child.push_str(&prompt(1));
    estate.write(CHILD, &child);
    fs::create_dir_all(estate.path(CHILD).with_extension("").join("Agent1")).must();
    estate.settle(CHILD, u64::MAX).must();
    let plan = estate.reader.watch_plan(&Estate::request(CHILD, 0));
    let own = estate.path(CHILD);
    let folder = own.with_extension("");
    for source in [
        own.clone(),
        folder.clone(),
        folder.join("Agent1"),
        estate.path(PARENT),
        estate.root.join("models.yml"),
        estate.root.join("models.db"),
        estate.root.join("models.db-wal"),
        estate.root.join("models.db-journal"),
    ] {
        assert!(plan.sources.contains(&source), "{source:?} in {plan:?}");
    }
    assert!(plan.containers.contains(&folder));
    assert!(plan.containers.contains(&folder.join("Agent1")));
    assert!(plan.dirs.iter().all(|dir| dir.is_dir()), "{plan:?}");
    assert!(plan.dirs.contains(&estate.root));
}

fn keyless(record: &str, id: &str) -> String {
    record.replace(&format!("\"id\":\"{id}\","), "")
}

#[test]
fn an_ancestor_record_with_no_identity_leaves_every_own_scope_fact_unknown() {
    let mut estate = Estate::new();
    let mut parent = head(PARENT, None);
    parent.push_str(&keyless(&prompt(1), "p0000001"));
    estate.write(PARENT, &parent);
    // The fork's own prompt is keyed, but what the parent's unkeyed record became in the fork
    // cannot be told: nothing proves the fork's counts own.
    let mut child = head(CHILD, Some(PARENT));
    child.push_str(&prompt(2));
    estate.write(CHILD, &child);
    let (_, reading) = estate.settle(CHILD, u64::MAX).must();
    assert_eq!(
        reading.facts.ownership_miss,
        Some(OwnershipMiss::Ancestor(AncestorMiss::NoIdentity))
    );
    assert!(matches!(reading.facts.turns.fact, Fact::Unknown(_)));
    assert!(matches!(reading.facts.tool_calls.fact, Fact::Unknown(_)));
    assert!(matches!(reading.facts.cost.fact, Fact::Unknown(_)));
}

#[test]
fn a_message_record_that_names_no_message_or_no_role_is_never_a_recorded_zero() {
    for record in [
        r#"{"type":"message","id":"m0000001","parentId":null,"timestamp":"2026-02-01T00:00:01.000Z"}"#,
        r#"{"type":"message","id":"m0000001","parentId":null,"timestamp":"2026-02-01T00:00:01.000Z","message":{"content":"x"}}"#,
    ] {
        let mut estate = Estate::new();
        estate.write(PARENT, &(head(PARENT, None) + record + "\n"));
        let (_, reading) = estate.settle(PARENT, u64::MAX).must();
        let facts = &reading.facts;
        for unknown in [
            matches!(facts.turns.fact, Fact::Unknown(_)),
            matches!(facts.tool_calls.fact, Fact::Unknown(_)),
            matches!(facts.input.fact, Fact::Unknown(_)),
            matches!(facts.cost.fact, Fact::Unknown(_)),
        ] {
            assert!(unknown, "{record}");
        }
    }
}

#[test]
fn an_assistant_message_with_no_content_leaves_the_tool_calls_unknown_and_the_rest_read() {
    let mut estate = Estate::new();
    let contentless = reply(1, "0.5").replace(r#""content":[{"type":"toolCall","id":"t1"}],"#, "");
    assert_ne!(contentless, reply(1, "0.5"));
    estate.write(PARENT, &(head(PARENT, None) + &prompt(1) + &contentless));
    let (_, reading) = estate.settle(PARENT, u64::MAX).must();
    assert!(matches!(reading.facts.tool_calls.fact, Fact::Unknown(_)));
    assert_eq!(reading.facts.turns.fact, Fact::Exact(1));
    assert!(matches!(reading.facts.cost.fact, Fact::Exact(_)));
    // A recorded empty list is a recorded zero.
    let empty = reply(1, "0.5").replace(r#"[{"type":"toolCall","id":"t1"}]"#, "[]");
    estate.write(PARENT, &(head(PARENT, None) + &prompt(1) + &empty));
    let (_, reading) = estate.settle(PARENT, u64::MAX).must();
    assert_eq!(reading.facts.tool_calls.fact, Fact::Exact(0));
}

// ---- the timing evidence's boundaries (Rules Mm and Mu; F-1, F-4, F-12) ---------------------------

const T0: u64 = 1_769_904_010_000;

fn timed(reading: &LedgerReading) -> agentlemancer_core::ledger::timing::TimingFacts {
    use agentlemancer_core::domain::HarnessKind;
    use agentlemancer_core::ledger::timing::{HistoryGaps, TimingHistory, compose};
    compose(
        &reading.timing,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::Omp,
    )
}

fn request_with(id: &str, duration: &str) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"{id}\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:10.000Z\",\"message\":{{\"role\":\"assistant\",\"provider\":\"p\",\"model\":\"m\",\"stopReason\":\"stop\",\"timestamp\":{T0},\"duration\":{duration},\"content\":[]}}}}\n"
    )
}

fn tool_start(call: &str, name: &str, at_secs: u64) -> String {
    format!(
        "{{\"type\":\"custom\",\"id\":\"s{call}\",\"customType\":\"tool_execution_start\",\"data\":{{\"toolCallId\":\"{call}\",\"toolName\":\"{name}\",\"startedAt\":\"2026-02-01T00:00:{at_secs:02}.000Z\"}}}}\n"
    )
}

fn tool_result(call: &str, name: &str, at_ms: u64) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"r{call}\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:10.100Z\",\"message\":{{\"role\":\"toolResult\",\"toolCallId\":\"{call}\",\"toolName\":\"{name}\",\"timestamp\":{at_ms},\"content\":[]}}}}\n"
    )
}

fn span_text(fact: &Fact<agentlemancer_core::ledger::Span>) -> Option<String> {
    match fact {
        Fact::Exact(span) => Some(format!("exact {}", span.text())),
        Fact::Partial(span) => Some(format!("partial {}", span.text())),
        Fact::Estimated(span) => Some(format!("estimated {}", span.text())),
        _ => None,
    }
}

#[test]
fn a_request_duration_keeps_every_digit_the_file_wrote() {
    let mut estate = Estate::new();
    for (token, want) in [
        ("0.1234567890123456789", "0.1234567890123456789"),
        ("1.0000000000000001", "1.0000000000000001"),
        ("100", "100"),
    ] {
        let body = format!("{}{}", head(PARENT, None), request_with("q1", token));
        estate.write(PARENT, &body);
        let (_, reading) = estate.settle(PARENT, 1 << 20).must();
        let facts = timed(&reading);
        assert_eq!(
            span_text(&facts.model.wall.fact),
            Some(format!("exact {want}")),
            "{token}"
        );
        assert_eq!(
            span_text(&facts.model.busy.fact),
            Some(format!("exact {want}")),
            "{token}"
        );
    }
    // A token the exact decimal cannot hold is unknown, never a rounded neighbour.
    let body = format!(
        "{}{}",
        head(PARENT, None),
        request_with("q1", "0.00000000000000000000000000000000000000001")
    );
    estate.write(PARENT, &body);
    let (_, reading) = estate.settle(PARENT, 1 << 20).must();
    assert!(matches!(timed(&reading).model.wall.fact, Fact::Unknown(_)));
}

#[test]
fn a_nested_job_duration_keeps_every_digit_too() {
    let mut estate = Estate::new();
    // A `wait` result delivering a bash job whose `durationMs` has 19 digits after the point.
    let body = [
        head(PARENT, None),
        tool_start("cb", "bash", 10),
        format!(
            "{{\"type\":\"message\",\"id\":\"rb\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:10.000Z\",\"message\":{{\"role\":\"toolResult\",\"toolCallId\":\"cb\",\"toolName\":\"bash\",\"timestamp\":{T0},\"details\":{{\"async\":{{\"jobId\":\"job1\",\"type\":\"bash\"}}}},\"content\":[]}}}}\n"
        ),
        format!(
            "{{\"type\":\"message\",\"id\":\"rw\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:20.000Z\",\"message\":{{\"role\":\"toolResult\",\"toolCallId\":\"cw\",\"toolName\":\"wait\",\"timestamp\":{},\"details\":{{\"jobs\":[{{\"id\":\"job1\",\"status\":\"completed\",\"durationMs\":0.1234567890123456789}}]}},\"content\":[]}}}}\n",
            T0 + 10_000
        ),
    ]
    .concat();
    estate.write(PARENT, &body);
    let (_, reading) = estate.settle(PARENT, 1 << 20).must();
    let facts = timed(&reading);
    assert_eq!(
        span_text(&facts.tool.busy.fact),
        Some("exact 0.1234567890123456789".to_owned()),
        "{:?}",
        facts.tool
    );
}

#[test]
fn an_unfinished_or_unstarted_ask_is_waiting_coverage_never_tool_coverage() {
    let mut estate = Estate::new();
    let ordinary = format!(
        "{}{}{}",
        head(PARENT, None),
        tool_start("c1", "bash", 10),
        tool_result("c1", "bash", T0 + 100)
    );
    estate.write(PARENT, &ordinary);
    let (_, reading) = estate.settle(PARENT, 1 << 20).must();
    let base = timed(&reading);
    assert_eq!(
        span_text(&base.tool.wall.fact),
        Some("exact 100".to_owned()),
        "{:?}",
        base.tool
    );
    for (what, extra) in [
        ("an ask with no result", tool_start("c2", "ask", 11)),
        (
            "a result with no ask start",
            tool_result("c3", "ask", T0 + 900),
        ),
    ] {
        estate.write(PARENT, &format!("{ordinary}{extra}"));
        let (_, reading) = estate.settle(PARENT, 1 << 20).must();
        let facts = timed(&reading);
        assert_eq!(
            span_text(&facts.tool.wall.fact),
            Some("exact 100".to_owned()),
            "{what}: the ordinary tool keeps its exact time: {:?}",
            facts.tool
        );
        assert_eq!(
            span_text(&facts.tool.busy.fact),
            Some("exact 100".to_owned()),
            "{what}"
        );
        assert!(
            facts
                .waiting
                .wall
                .reasons
                .contains(&agentlemancer_core::ledger::TimingReason::NativeIntervalIncomplete),
            "{what}: the loss is the waiting stat's: {:?}",
            facts.waiting
        );
    }
}

#[test]
fn a_record_that_may_have_been_a_request_makes_every_timing_unowned() {
    let mut estate = Estate::new();
    let good = format!("{}{}", head(PARENT, None), request_with("q1", "250"));
    estate.write(PARENT, &good);
    let (_, reading) = estate.settle(PARENT, 1 << 20).must();
    assert_eq!(
        span_text(&timed(&reading).model.wall.fact),
        Some("exact 250".to_owned())
    );
    // A message record with no `message` object: it may be a request, so nothing is counted as
    // complete.
    let unclassified = format!(
        "{good}{{\"type\":\"message\",\"id\":\"x1\",\"parentId\":null,\"timestamp\":\"2026-02-01T00:00:12.000Z\"}}\n"
    );
    estate.write(PARENT, &unclassified);
    let (_, reading) = estate.settle(PARENT, 1 << 20).must();
    let facts = timed(&reading);
    for (what, stat) in [
        ("turn", &facts.turn.wall),
        ("model wall", &facts.model.wall),
        ("model busy", &facts.model.busy),
        ("tool wall", &facts.tool.wall),
        ("waiting", &facts.waiting.wall),
    ] {
        assert!(matches!(stat.fact, Fact::Unknown(_)), "{what}: {stat:?}");
    }
}

/// omp's upstream routing pin (`splitUpstreamRouting`, omp 19.4.7) names the model it is on; an
/// `@` whose tail is no routing slug is part of another model's id.
#[test]
fn an_upstream_pin_keeps_the_model_and_anything_else_is_another() {
    for (to, current) in [
        (
            "openrouter/z-ai/glm-4.7@cerebras",
            "openrouter/z-ai/glm-4.7",
        ),
        (
            "openrouter/z-ai/glm-4.7@google-ai-studio/priority",
            "openrouter/z-ai/glm-4.7",
        ),
        ("p/m@cerebras:high", "p/m:high"),
        ("p/m@default", "p/m@default"),
    ] {
        assert!(keeps_model(to, current), "{to} keeps {current}");
    }
    for (to, current) in [
        ("p/m@-cerebras", "p/m"),
        ("p/m@cere bras", "p/m"),
        ("p/m@", "p/m"),
        ("@cerebras", ""),
        ("p/m@cerebras", "p/n"),
        ("p/m@cerebras:high", "p/m"),
    ] {
        assert!(!keeps_model(to, current), "{to} is not {current}");
    }
}
