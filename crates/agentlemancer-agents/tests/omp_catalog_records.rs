//! ADR-0028: an omp session file's line 1 and line 2 are **parsed as JSON records**, not searched
//! for substrings (Parse, Don't Validate).
//!
//! Measured shapes (M10): line 1 is the title slot `{"type":"title","v":1,"title",
//! "source","updatedAt","pad"}` (`source` absent on an empty slot), line 2 the header
//! `{"type":"session","version":3,"id","timestamp","cwd"}` whose `cwd` is an absolute physical
//! path. A file whose two records do not have those shapes is a `skipped` entry naming the path,
//! the expectation and the finding — never a Session built from text that merely contains a key —
//! and a valid record's JSON string escapes decode to the text omp wrote.
//!
//! Every fixture lives in its own temp agent root, built from the measured shapes; nothing reads
//! the process environment.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::Omp;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::ports::{HarnessAdapter, HarnessObservation, HarnessReach};
use tempfile::TempDir;

const NOW: Timestamp = Timestamp::new(1_754_400_000_000);
const TS: &str = "2026-09-01T12:00:00.000Z";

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

fn one_file(uuid: &str, line1: &str, line2: &str) -> OneFile {
    let dir = ok(TempDir::new(), "temp dir");
    let root = dir.path().join("agent");
    let slug = root.join("sessions").join("-work-proj");
    ok(std::fs::create_dir_all(&slug), "slug dir");
    let file = slug.join(format!("{TS}_{uuid}.jsonl"));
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

/// The title slot as omp writes it, `title_json` already JSON-encoded (quotes included), padded
/// with spaces inside the object to the fixed 256 bytes.
fn slot(title_json: &str) -> String {
    let body = format!(
        r#"{{"type":"title","v":1,"title":{title_json},"source":"auto","updatedAt":"2026-09-01T00:00:00Z","pad":""}}"#
    );
    let pad = 256usize.saturating_sub(body.len());
    format!("{}{}}}", &body[..body.len() - 1], " ".repeat(pad))
}

/// The header as omp writes it, `cwd_json` already JSON-encoded (quotes included).
fn header(uuid: &str, cwd_json: &str) -> String {
    format!(
        r#"{{"type":"session","version":3,"id":"{uuid}","timestamp":"2026-09-01T00:00:00Z","cwd":{cwd_json}}}"#
    )
}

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

// ---- criterion 19: F05-CATALOG-MALFORMED ------------------------------------------------------

/// QA's first smoke: two non-JSON lines that merely contain `"title":"…"` and `"cwd":"…"`.
#[test]
fn non_json_lines_carrying_title_and_cwd_keys_are_skipped() {
    let case = one_file(
        "22222222-2222-4222-8222-222222222222",
        r#"not-json "title":"fabricated""#,
        r#"not-json "cwd":"/tmp/fabricated""#,
    );
    assert_skipped(&case, "non-JSON records");
}

/// QA's second smoke: valid records whose `cwd` is not absolute. omp records an absolute physical
/// path; a relative one is not a folder agentlemancer can place a Crypt at.
#[test]
fn a_relative_header_cwd_is_skipped() {
    let uuid = "33333333-3333-4333-8333-333333333333";
    let case = one_file(uuid, &slot(r#""ok""#), &header(uuid, r#""relative""#));
    assert_skipped(&case, "relative cwd");
}

/// The record shapes are enforced: a `cwd` nested inside some other value is not the header's
/// `cwd`, and a header with no top-level `cwd` is malformed.
#[test]
fn a_cwd_nested_below_the_header_is_not_the_folder() {
    let uuid = "55555555-5555-4555-8555-555555555555";
    let line2 = format!(
        r#"{{"type":"session","version":3,"id":"{uuid}","timestamp":"2026-09-01T00:00:00Z","meta":{{"cwd":"/tmp/fabricated"}}}}"#
    );
    let case = one_file(uuid, &slot(r#""ok""#), &line2);
    assert_skipped(&case, "nested cwd, no header cwd");
}

/// The record shapes are enforced: line 1 must be the `title` record and line 2 the `session`
/// header. A header on line 1 (which carries omp's stale header `title`) and some other record
/// carrying a top-level `cwd` on line 2 is not a Session.
#[test]
fn records_of_the_wrong_type_are_skipped() {
    let uuid = "66666666-6666-4666-8666-666666666666";
    let line1 = format!(
        r#"{{"type":"session","version":3,"id":"{uuid}","timestamp":"2026-09-01T00:00:00Z","title":"fabricated","cwd":"/tmp/fabricated"}}"#
    );
    let line2 = r#"{"type":"message","id":"m0","cwd":"/tmp/fabricated"}"#;
    let case = one_file(uuid, &line1, line2);
    assert_skipped(&case, "a header on line 1, a message on line 2");
}

/// A `title` nested inside another value of the title record is not the title.
#[test]
fn a_title_nested_inside_the_slot_is_not_the_title() {
    let uuid = "77777777-7777-4777-8777-777777777777";
    let line1 =
        r#"{"type":"title","v":1,"note":{"title":"fabricated"},"title":"real","source":"user"}"#;
    let case = one_file(uuid, line1, &header(uuid, r#""/work/proj""#));
    let observation = observe(&case.root);
    let titles: Vec<&str> = observation
        .sessions
        .iter()
        .map(|listing| listing.title.as_str())
        .collect();
    assert_eq!(titles, vec!["real"], "{observation:#?}");
}

/// Regression pin (M10): an empty title slot with no `source` key is an untitled Session, not a
/// malformed one.
#[test]
fn an_empty_slot_without_source_is_an_untitled_session() {
    let uuid = "88888888-8888-4888-8888-888888888888";
    let line1 = r#"{"type":"title","v":1,"title":"","updatedAt":"2026-09-01T00:00:00Z","pad":"                                  "}"#;
    let case = one_file(uuid, line1, &header(uuid, r#""/work/proj""#));
    let observation = observe(&case.root);
    assert!(observation.skipped.is_empty(), "{observation:#?}");
    let listed: Vec<(&str, &Path)> = observation
        .sessions
        .iter()
        .map(|listing| (listing.title.as_str(), listing.folder.as_path()))
        .collect();
    assert_eq!(listed, vec![("", Path::new("/work/proj"))]);
}

// ---- criterion 20: F06-CATALOG-ESCAPES --------------------------------------------------------

/// QA's smoke: `\u03c0` in the title and `\u00e9` in the cwd decode to the characters omp
/// wrote, and so do a surrogate pair and the two-character escapes.
#[test]
fn json_escapes_in_title_and_cwd_decode_to_the_written_text() {
    let uuid = "44444444-4444-4444-8444-444444444444";
    let case = one_file(
        uuid,
        &slot(r#""good\u03c0 \ud83d\ude00 say \"hi\" a\\b""#),
        &header(uuid, r#""/tmp/repo\u00e9\/sub""#),
    );
    let observation = observe(&case.root);
    assert!(observation.skipped.is_empty(), "{observation:#?}");
    let listed: Vec<(&str, &Path)> = observation
        .sessions
        .iter()
        .map(|listing| (listing.title.as_str(), listing.folder.as_path()))
        .collect();
    assert_eq!(
        listed,
        vec![(
            "goodπ \u{1f600} say \"hi\" a\\b",
            Path::new("/tmp/repoé/sub")
        )]
    );
}

/// Arc 13 QA-OMP-TITLE-RECORD-SHAPE: the title slot's `title` is a string (empty for an untitled
/// Session, pinned above) or the record is malformed. A number, `null`, an object or an array is
/// not a title to be read as `""` — the file is skipped with its path, expectation and finding.
#[test]
fn a_non_string_title_is_skipped() {
    for (n, title_json) in ["42", "null", "{}", "[]"].into_iter().enumerate() {
        let uuid = format!("8888888{n}-8888-4888-8888-888888888888");
        let case = one_file(&uuid, &slot(title_json), &header(&uuid, r#""/work/proj""#));
        assert_skipped(&case, &format!("title {title_json}"));
    }
}
