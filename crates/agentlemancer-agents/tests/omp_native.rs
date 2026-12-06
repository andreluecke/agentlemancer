//! Arc 13, criteria 16b and 16d — the NATIVE fixtures: a real omp 18.6.0 run under a mktemp
//! agent root by `tests/fixtures/omp-native/capture.py` (never the operator's store; the files
//! hold only that script's prompts and a local model's replies).
//!
//! - 16d: the catalog the adapter reads from omp's own files — a renamed Session (title slot
//!   rewritten in place), a `new_session` Session, a `branch` and a `fork` (new depth-2 files,
//!   the original untouched), and a task subagent's depth-3 file that is never a Session.
//! - 16b: every payload the generated extension handed its recording reporter during that run
//!   — main Session only, the NEW id on `session_switch`/`session_branch`, the pane, the folder —
//!   folded the way the payload contract says.
//!
//! Hermetic: the fixture tree is copied into a temp dir before the adapter reads it.

use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::Omp;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::events_fold::{EventDetail, HookEventKind, TransitionKind};
use agentlemancer_core::ports::{HarnessAdapter, HarnessReach};
use tempfile::TempDir;

const RENAMED: &str = "01a10ac7-4d82-7555-9b46-49fdec801360";
const NEW: &str = "01a10ac7-5077-7481-904e-6c6df69fc987";
const BRANCH: &str = "01a10ac7-51e6-73fc-8555-175201aa2691";
const FORK: &str = "01a10ac7-5489-76dc-867e-c9c216513fce";
const SUBAGENT: &str = "01a10ac7-5e3b-7526-adb1-6f5c95cbe86e";
const FOLDER: &str = "/tmp/omp-native-nii9ou1k/proj";

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/omp-native")
}

fn copy_tree(from: &Path, to: &Path) {
    ok(fs::create_dir_all(to), "copy dir");
    for entry in ok(fs::read_dir(from), "read fixture dir") {
        let entry = ok(entry, "fixture entry");
        let target = to.join(entry.file_name());
        if ok(entry.file_type(), "file type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            ok(fs::copy(entry.path(), &target), "copy file");
        }
    }
}

#[test]
fn the_native_store_lists_its_four_sessions_with_their_slot_titles_and_true_folder() {
    let root = ok(TempDir::new(), "temp root");
    copy_tree(&fixtures().join("agent"), root.path());
    let adapter = Omp::new(
        root.path(),
        root.path().join("no-agentlemancer"),
        root.path().join("ev"),
    );
    let observation = adapter.observe(Timestamp::new(1_791_200_000_000));
    assert_eq!(observation.reach, HarnessReach::Read);
    assert!(observation.skipped.is_empty(), "{:?}", observation.skipped);
    let mut ids: Vec<&str> = observation
        .sessions
        .iter()
        .map(|listing| listing.id.session.as_str())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![RENAMED, NEW, BRANCH, FORK]);
    assert!(
        !ids.contains(&SUBAGENT),
        "a depth-3 subagent file became a Session"
    );
    for listing in &observation.sessions {
        assert_eq!(listing.folder, PathBuf::from(FOLDER), "{listing:?}");
    }
    let title = |id: &str| {
        observation
            .sessions
            .iter()
            .find(|listing| listing.id.session.as_str() == id)
            .map(|listing| listing.title.clone())
    };
    assert_eq!(title(RENAMED).as_deref(), Some("Native Rename"));
    assert_eq!(title(BRANCH).as_deref(), Some("Native Rename"));
    assert_eq!(title(FORK).as_deref(), Some("Native Rename"));
}

fn records() -> Vec<serde_json::Value> {
    let text = ok(
        fs::read_to_string(fixtures().join("extension-records.json")),
        "records",
    );
    let capture: serde_json::Value = ok(serde_json::from_str(&text), "records json");
    capture["records"].as_array().cloned().unwrap_or_default()
}

#[test]
fn the_native_extension_records_are_main_session_only_with_pane_and_folder() {
    let records = records();
    assert!(records.len() >= 20, "{records:?}");
    for record in &records {
        let session = record["session"].as_str().unwrap_or_default();
        assert!(
            [RENAMED, NEW, BRANCH, FORK].contains(&session),
            "a record for a non-Catalog (subagent?) id: {record}"
        );
        assert_ne!(session, SUBAGENT, "{record}");
        assert_eq!(record["pane"], "4242", "{record}");
        assert_eq!(record["directory"], "<capture-root>/proj", "{record}");
    }
    let kinds: Vec<(&str, &str)> = records
        .iter()
        .map(|r| {
            (
                r["type"].as_str().unwrap_or_default(),
                r["session"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert!(kinds.contains(&("session_start", RENAMED)));
    assert!(
        kinds.contains(&("session_switch", NEW)),
        "new_session carries the NEW id"
    );
    assert!(
        kinds.contains(&("session_switch", RENAMED)),
        "switch_session carries the target id"
    );
    assert!(
        kinds.contains(&("session_branch", BRANCH)),
        "branch carries the NEW id"
    );
    assert!(
        kinds.contains(&("session_switch", FORK)),
        "fork carries the NEW id"
    );
    assert!(kinds.contains(&("session_shutdown", FORK)));
    assert!(
        records
            .iter()
            .any(|r| r["type"] == "tool_execution_start" && r["toolName"] == "task")
    );
    assert!(records.iter().any(|r| r["type"] == "tool_execution_end"));
}

/// Every natively recorded payload folds as the payload contract says (`session_branch` is
/// `Started` like `session_switch`; a non-ask tool start is no attention claim).
#[test]
fn the_native_extension_records_fold_as_the_wire_table_says() {
    for record in records() {
        let kind = HookEventKind::from_wire(record["type"].as_str().unwrap_or_default());
        let folded = kind.transition_with_detail(EventDetail {
            note: None,
            tool: record["toolName"].as_str(),
            aborted: false,
            level: None,
        });
        let expected = match record["type"].as_str() {
            Some("session_start" | "session_switch" | "session_branch") => {
                Some(TransitionKind::Started)
            }
            Some("agent_start") => Some(TransitionKind::PromptSubmitted),
            Some("tool_execution_start") => None,
            Some("tool_execution_end") => Some(TransitionKind::ToolUsed),
            Some("agent_end") => Some(TransitionKind::Finished),
            Some("session_shutdown") => Some(TransitionKind::Ended),
            other => panic!("unexpected native record kind {other:?}"),
        };
        assert_eq!(folded, expected, "{record}");
    }
}
