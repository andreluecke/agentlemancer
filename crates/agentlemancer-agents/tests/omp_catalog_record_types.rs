//! ADR-0028: each of a Session file's two records is held to
//! its own type **independently**. `omp_catalog_records.rs::records_of_the_wrong_type_are_skipped`
//! gives both lines the wrong type at once, so line 1's rejection masks whether line 2's type is
//! checked at all. Here one line is always a valid measured record (M10: the 256-byte
//! title slot, the `{"type":"session","version":3,…,"cwd"}` header with an absolute `cwd`) and only
//! the other line's top-level `"type"` is wrong — absent, another record's type, or not a string.
//! Such a file is one `skipped` entry naming its path, expectation and finding, never a Session.
//!
//! A positive control proves the fixture builder writes an admissible Session when both types are
//! right, so each skip below is the type's doing.
//!
//! Every fixture lives in its own temp agent root; nothing reads the process environment.
//!
//! Regression-only: green on the tree it was written against.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::Omp;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::ports::{HarnessAdapter, HarnessObservation, HarnessReach};
use tempfile::TempDir;

const NOW: Timestamp = Timestamp::new(1_754_400_000_000);
const TS: &str = "2026-09-01T12:00:00.000Z";
const UUID: &str = "12345678-1234-4234-8234-123456789abc";

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// A temp agent root holding exactly one depth-2 session file with the two given lines (plus a
/// message line, so line 2 is never the file's last line).
struct OneFile {
    _dir: TempDir,
    root: PathBuf,
    file: PathBuf,
}

fn one_file(line1: &str, line2: &str) -> OneFile {
    let dir = ok(TempDir::new(), "temp dir");
    let root = dir.path().join("agent");
    let slug = root.join("sessions").join("-work-probe");
    ok(std::fs::create_dir_all(&slug), "slug dir");
    let file = slug.join(format!("{TS}_{UUID}.jsonl"));
    let message = r#"{"type":"message","id":"m1","message":{"role":"user","content":"hi"}}"#;
    ok(
        std::fs::write(&file, format!("{line1}\n{line2}\n{message}\n")),
        "session file",
    );
    OneFile {
        _dir: dir,
        root,
        file,
    }
}

fn observe(root: &Path) -> HarnessObservation {
    Omp::new(
        root,
        root.join("no-such-agentlemancer"),
        root.join("agentlemancer-events"),
    )
    .observe(NOW)
}

/// Line 1 as omp writes it, with `type_field` as its top-level type member (already JSON-encoded,
/// or empty for none), padded with spaces inside the object to the fixed 256 bytes.
fn slot(type_field: &str) -> String {
    let body = format!(
        r#"{{{type_field}"v":1,"title":"probe","source":"user","updatedAt":"2026-09-01T00:00:00Z","pad":""}}"#
    );
    let pad = 256usize.saturating_sub(body.len());
    format!("{}{}}}", &body[..body.len() - 1], " ".repeat(pad))
}

/// Line 2 as omp writes it, with `type_field` as its top-level type member (already JSON-encoded,
/// or empty for none) and an absolute `cwd`.
fn header(type_field: &str) -> String {
    format!(
        r#"{{{type_field}"version":3,"id":"{UUID}","timestamp":"2026-09-01T00:00:00Z","cwd":"/work/probe"}}"#
    )
}

const TITLE_TYPE: &str = r#""type":"title","#;
const SESSION_TYPE: &str = r#""type":"session","#;

/// Wrong top-level types: absent, other records' types, not a string.
const WRONG_TYPES: [(&str, &str); 4] = [
    ("", "no type"),
    (r#""type":"message","#, "type message"),
    (r#""type":"model_change","#, "type model_change"),
    (r#""type":3,"#, "a numeric type"),
];

/// The file is not in the Catalog, the store still reads, and exactly one `skipped` entry names
/// this file with a stated expectation and finding.
fn assert_skipped(case: &OneFile, what: &str) {
    let observation = observe(&case.root);
    assert!(
        matches!(observation.reach, HarnessReach::Read),
        "{what}: one bad file never makes the store unreadable: {:?}",
        observation.reach
    );
    assert!(
        observation.sessions.is_empty(),
        "{what}: must not be admitted to the Catalog, got {:#?}",
        observation.sessions
    );
    let named: Vec<_> = observation
        .skipped
        .iter()
        .filter(|skipped| skipped.path == case.file)
        .collect();
    assert_eq!(
        named.len(),
        1,
        "{what}: exactly one skipped entry must name {}: {:#?}",
        case.file.display(),
        observation.skipped
    );
    assert!(
        !named[0].expected.trim().is_empty() && !named[0].found.trim().is_empty(),
        "{what}: the skipped entry states what was expected and what was found: {:#?}",
        named[0]
    );
}

/// Control: both records of the right type make one Session with the slot's title and the
/// header's folder, and nothing skipped.
#[test]
fn both_records_of_the_right_type_are_a_session() {
    let case = one_file(&slot(TITLE_TYPE), &header(SESSION_TYPE));
    let observation = observe(&case.root);
    assert!(
        observation.skipped.is_empty(),
        "nothing to skip: {:#?}",
        observation.skipped
    );
    assert_eq!(
        observation.sessions.len(),
        1,
        "one Session: {:#?}",
        observation.sessions
    );
    assert_eq!(observation.sessions[0].id.session.as_str(), UUID);
    assert_eq!(observation.sessions[0].title, "probe");
    assert_eq!(observation.sessions[0].folder, PathBuf::from("/work/probe"));
}

/// A valid title slot on line 1 cannot vouch for line 2: a line 2 that is not the `session`
/// header — even one carrying an absolute top-level `cwd` — is not a Session.
#[test]
fn a_valid_title_slot_over_a_header_of_the_wrong_type_is_skipped() {
    for (type_field, what) in WRONG_TYPES {
        let case = one_file(&slot(TITLE_TYPE), &header(type_field));
        assert_skipped(&case, &format!("valid line 1, line 2 with {what}"));
    }
}

/// A valid header on line 2 cannot vouch for line 1: a line 1 that is not the `title` record is
/// not a Session's title slot, so the file is not a Session.
#[test]
fn a_valid_header_under_a_slot_of_the_wrong_type_is_skipped() {
    for (type_field, what) in WRONG_TYPES {
        let case = one_file(&slot(type_field), &header(SESSION_TYPE));
        assert_skipped(&case, &format!("valid line 2, line 1 with {what}"));
    }
}
