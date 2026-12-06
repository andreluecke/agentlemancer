//! The specification of the hook event log, written at its interface.
//!
//! These tests *are* the contract for the implementer: the on-disk format is a one-way door
//! (ADR-0002), so the shape of a v1 line is pinned here field by field — a rename, a retype,
//! or a removed key must fail a test, not ship. Everything else pins the behaviour the prime
//! directive demands: appends do no harm to a file another process is writing, bad lines are
//! recorded honestly instead of crashing or being guessed at, and a hostile session id from
//! another program can never make the reporter write outside its own root.
//!
//! Every test owns a temp directory and never sleeps: concurrency is synchronised by joining
//! the writers, not by waiting on time (PRINCIPLES.md "Testing").

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{HarnessKind, PaneId, SessionId, Timestamp};
use agentlemancer_event_log::{
    Cursor, DeliveredEvent, EVENT_FILE_EXTENSION, EVENT_FILE_MAX_BYTES, EventLog, EventLogError,
    EventLogRead, HookEventV1, MAX_ARCHIVED_GENERATIONS, SpawnRunPlace,
};

// ---------------------------------------------------------------------------------------------
// Fixtures and helpers. No `unwrap`/`expect` (the workspace lints deny them everywhere), so
// unwrapping in a test is an explicit panic with the value that surprised us.
// ---------------------------------------------------------------------------------------------

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("expected success, got error: {error:?}"),
    }
}

fn error_of<T: std::fmt::Debug, E>(result: Result<T, E>) -> E {
    match result {
        Ok(value) => panic!("expected an error, got success: {value:?}"),
        Err(error) => error,
    }
}

fn some<T>(value: Option<T>) -> T {
    match value {
        Some(value) => value,
        None => panic!("expected Some, got None"),
    }
}

/// An event root inside a private temp dir, deleted when the test ends.
struct Fixture {
    /// Kept alive for the test's lifetime: dropping it removes the tree.
    _dir: tempfile::TempDir,
    log: EventLog,
}

impl Fixture {
    fn new() -> Self {
        let dir = ok(tempfile::TempDir::new());
        // Deliberately a *missing* subdirectory: `open` is responsible for creating the root,
        // because the reporter runs on machines where agentlemancer never has (ADR-0002).
        let log = ok(EventLog::open(dir.path().join("events")));
        Self { _dir: dir, log }
    }

    fn log(&self) -> &EventLog {
        &self.log
    }

    fn root(&self) -> PathBuf {
        self.log.root().to_path_buf()
    }

    /// Writes a fixture event file directly, the way a hook from another agentlemancer version
    /// would have left it. Any stem is legal — reads are defined by the extension.
    fn write_file(&self, stem: &str, contents: &[u8]) -> PathBuf {
        let path = self.root().join(format!("{stem}.{EVENT_FILE_EXTENSION}"));
        ok(std::fs::write(&path, contents));
        path
    }
}

/// Appends raw bytes the way a hook process would — used to complete a half-written line.
fn append_raw(path: &Path, contents: &[u8]) {
    let mut file = ok(std::fs::OpenOptions::new().append(true).open(path));
    ok(file.write_all(contents));
}

fn text_of(path: &Path) -> String {
    ok(String::from_utf8(ok(std::fs::read(path))))
}

fn claude_code() -> String {
    HarnessKind::ClaudeCode.wire_name().to_owned()
}

/// The canonical event used wherever the specific values do not matter.
fn event(session: &str, kind: &str) -> HookEventV1 {
    HookEventV1 {
        v: HookEventV1::VERSION,
        program: claude_code(),
        session: SessionId::new(session.to_owned()),
        kind: kind.to_owned(),
        cwd: PathBuf::from("/home/u/proj"),
        pane: Some(PaneId::new(7)),
        at: Timestamp::new(1_700_000_000_000),
        // No note: the shape of every line written before the key existed, and of every event
        // whose kind has no detail to carry.
        note: None,
        tool: None,
        aborted: None,
        level: None,
        pid: None,
        tool_use_id: None,
        duration_ms: None,
        agent_id: None,
    }
}

/// A v1 line exactly as the format defines it, with every key present.
const GOOD_LINE: &str = r#"{"v":1,"program":"claude-code","session":"s-1","kind":"SessionStart","cwd":"/home/u/proj","pane":7,"at":1700000000000}"#;

/// A second one, so tests can pin *which* lines survived a skip.
const GOOD_LINE_2: &str = r#"{"v":1,"program":"claude-code","session":"s-1","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":1700000009000}"#;

fn good_line_event() -> HookEventV1 {
    event("s-1", "SessionStart")
}

fn good_line_2_event() -> HookEventV1 {
    HookEventV1 {
        at: Timestamp::new(1_700_000_009_000),
        ..event("s-1", "Stop")
    }
}

fn kinds(read: &EventLogRead) -> Vec<&str> {
    read.events
        .iter()
        .map(|delivered| delivered.event.kind.as_str())
        .collect()
}

/// The delivered events with their line numbers stripped, for tests that only care about the
/// event content (line numbers are pinned separately, see
/// `events_and_skipped_lines_share_one_monotonic_line_counter_per_file`).
fn events_of(read: &EventLogRead) -> Vec<HookEventV1> {
    read.events
        .iter()
        .map(|delivered| delivered.event.clone())
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The one-way door: the exact shape of a v1 line.
// ---------------------------------------------------------------------------------------------

#[test]
fn the_appended_line_pins_the_v1_wire_shape() {
    // ONE-WAY DOOR (ADR-0002). Hooks installed by this agentlemancer keep emitting this exact
    // object into every future agentlemancer's data dir, so a key may be added and nothing else.
    // Compared as JSON values, so field *order* stays free while names, types, and values
    // are nailed down.
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("abc-123".to_owned()));
    ok(fx.log().append(&event("abc-123", "Stop")));

    let text = text_of(&path);
    assert!(
        text.ends_with('\n'),
        "every line is newline-terminated: {text:?}"
    );
    assert_eq!(text.lines().count(), 1, "one append is exactly one line");

    let value: serde_json::Value = ok(serde_json::from_str(text.trim_end_matches('\n')));
    assert_eq!(
        value,
        serde_json::json!({
            "v": 1,
            "program": "claude-code",
            "session": "abc-123",
            "kind": "Stop",
            "cwd": "/home/u/proj",
            "pane": 7,
            "at": 1_700_000_000_000_i64,
        }),
        "the v1 line is exactly these seven keys with these types"
    );

    let object = some(value.as_object());
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        ["at", "cwd", "kind", "pane", "program", "session", "v"],
        "no key added, renamed, or removed (serde_json orders keys, so this is order-free)"
    );
}

#[test]
fn an_event_with_no_note_writes_no_note_key_at_all() {
    // The optional key is what keeps `v` at 1: a line for an event that carries no note is
    // byte-identical to one written by an agentlemancer that had never heard of notes, so no
    // already-installed hook and no already-written file is affected by the addition.
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    ok(fx.log().append(&event("s-1", "Stop")));

    let text = text_of(&path);
    assert!(!text.contains("note"), "no null, no empty string: {text:?}");
    assert_eq!(
        text.trim_end_matches('\n'),
        r#"{"v":1,"program":"claude-code","session":"s-1","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":1700000000000}"#,
        "byte for byte the line the format has always written"
    );
}

#[test]
fn a_note_is_written_as_a_string_under_the_note_key_and_read_back_verbatim() {
    // ONE-WAY DOOR: `note` is a string forever. Retyping it to an object would make every
    // reader that predates the change skip the whole line.
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    let noted = HookEventV1 {
        note: Some("idle_prompt".to_owned()),
        tool: None,
        ..event("s-1", "Notification")
    };
    ok(fx.log().append(&noted));

    let value: serde_json::Value = ok(serde_json::from_str(text_of(&path).trim_end_matches('\n')));
    assert_eq!(value["note"], serde_json::json!("idle_prompt"));
    let object = some(value.as_object());
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "at", "cwd", "kind", "note", "pane", "program", "session", "v"
        ],
        "exactly one key more than v1 has always had, and only when there is one to write"
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    assert_eq!(
        events_of(&read),
        vec![noted],
        "the note round-trips exactly"
    );
}

#[test]
fn a_line_written_before_the_note_existed_still_reads_as_an_event_with_none() {
    // The compatibility that matters most: hooks installed by an older agentlemancer keep appending
    // note-less lines into this agentlemancer's event root forever (ADR-0002).
    let fx = Fixture::new();
    fx.write_file(
        "claude-code-s-1",
        format!("{GOOD_LINE}\n{GOOD_LINE_2}\n").as_bytes(),
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![], "an absent note is not a broken line");
    assert_eq!(
        events_of(&read),
        vec![good_line_event(), good_line_2_event()]
    );
    assert!(
        read.events
            .iter()
            .all(|delivered| delivered.event.note.is_none()),
        "absence is `None`, never an invented note"
    );
}

#[test]
fn a_note_that_is_not_a_string_makes_the_line_skipped_rather_than_partially_read() {
    // Strict everywhere but the two documented leniencies: a `note` of the wrong type is a
    // line this reader cannot honour, and half an event is never delivered.
    let fx = Fixture::new();
    fx.write_file(
        "wrong-type",
        br#"{"v":1,"program":"claude-code","session":"s-1","kind":"Notification","cwd":"/home/u/proj","pane":7,"at":1700000000000,"note":{"type":"idle_prompt"}}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.events, vec![]);
    match read.skipped.as_slice() {
        [skipped] => assert!(skipped.expected.contains("note"), "{skipped:?}"),
        other => panic!("exactly one skipped line, got {other:?}"),
    }
}

#[test]
fn an_over_long_note_is_truncated_at_the_cap_rather_than_costing_the_event() {
    // The note is a hint about one event, never an identity: losing its tail must not lose the
    // event, and the cap is what keeps another program's payload from growing an append-only
    // file without bound. Truncation counts characters, so a multi-byte one is never split.
    let fx = Fixture::new();
    let long = "é".repeat(HookEventV1::MAX_NOTE_CHARS + 50);
    ok(fx.log().append(&HookEventV1 {
        note: Some(long.clone()),
        tool: None,
        ..event("s-1", "Notification")
    }));

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    match read.events.as_slice() {
        [delivered] => {
            let note = some(delivered.event.note.clone());
            assert_eq!(note.chars().count(), HookEventV1::MAX_NOTE_CHARS);
            assert!(long.starts_with(&note), "the head is kept verbatim: {note}");
        }
        other => panic!("exactly one event, got {other:?}"),
    }
}

#[test]
fn a_note_exactly_at_the_cap_is_written_whole() {
    let fx = Fixture::new();
    let exact = "n".repeat(HookEventV1::MAX_NOTE_CHARS);
    ok(fx.log().append(&HookEventV1 {
        note: Some(exact.clone()),
        tool: None,
        ..event("s-1", "Notification")
    }));

    let read = ok(fx.log().read_all());
    match read.events.as_slice() {
        [delivered] => assert_eq!(delivered.event.note, Some(exact)),
        other => panic!("exactly one event, got {other:?}"),
    }
}

#[test]
fn an_absent_pane_is_written_as_null_and_read_back_as_none() {
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    ok(fx.log().append(&HookEventV1 {
        pane: None,
        ..event("s-1", "Stop")
    }));

    let value: serde_json::Value = ok(serde_json::from_str(text_of(&path).trim_end_matches('\n')));
    assert_eq!(
        value["pane"],
        serde_json::Value::Null,
        "absence is written as null, never as a placeholder pane id"
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].event.pane, None);
    assert!(
        read.skipped.is_empty(),
        "expected `read.skipped` to be empty, got {:?}",
        read.skipped
    );
}

#[test]
fn a_line_without_a_pane_key_reads_as_none() {
    // The one leniency besides unknown keys: a hook that never saw $WEZTERM_PANE may omit it.
    let fx = Fixture::new();
    fx.write_file(
        "claude-code-s-1",
        br#"{"v":1,"program":"claude-code","session":"s-1","kind":"Stop","cwd":"/home/u/proj","at":1700000000000}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![], "a missing pane is not a broken line");
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].event.pane, None);
}

#[test]
fn appended_events_round_trip_through_the_file() {
    let fx = Fixture::new();
    let first = event("s-1", "SessionStart");
    let second = HookEventV1 {
        pane: None,
        cwd: PathBuf::from("/home/u/proj/wt"),
        at: Timestamp::new(-42),
        ..event("s-1", "Stop")
    };
    ok(fx.log().append(&first));
    ok(fx.log().append(&second));

    let read = ok(fx.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![first, second],
        "same file, append order preserved, every field verbatim (including a pre-epoch stamp)"
    );
    assert_eq!(read.skipped, vec![]);
}

#[test]
fn keys_added_by_a_newer_agentlemancer_are_ignored_at_v1() {
    // Add-only means an *added* key keeps v:1 and older readers ignore it. If this test ever
    // fails, the door has been closed on every already-installed hook.
    let fx = Fixture::new();
    fx.write_file(
        "future",
        br#"{"v":1,"program":"claude-code","session":"s-1","kind":"SessionStart","cwd":"/home/u/proj","pane":7,"at":1700000000000,"aKeyANewerAgentlemancerAdded":"x","nested":{"a":[1,2]}}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(
        read.skipped,
        vec![],
        "unknown keys are ignored, not skipped"
    );
    assert_eq!(events_of(&read), vec![good_line_event()]);
}

#[test]
fn key_order_on_disk_does_not_matter() {
    let fx = Fixture::new();
    fx.write_file(
        "shuffled",
        br#"{"at":1700000000000,"cwd":"/home/u/proj","session":"s-1","pane":7,"kind":"SessionStart","program":"claude-code","v":1}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(events_of(&read), vec![good_line_event()]);
    assert_eq!(read.skipped, vec![]);
}

#[test]
fn append_refuses_an_event_whose_version_is_not_v1() {
    // The door's only writer must never emit a line its own reader would refuse: silently
    // writing a caller's non-1 `v` would put a line on disk that every v1 reader — including
    // this crate's own — treats as unreadable. Refused up front, with nothing written, rather
    // than produced and immediately orphaned.
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));

    let error = error_of(fx.log().append(&HookEventV1 {
        v: 2,
        ..event("s-1", "Stop")
    }));
    assert!(
        matches!(error, EventLogError::Unrepresentable { .. }),
        "expected Unrepresentable, got {error:?}"
    );
    assert!(
        !error.retriable(),
        "the caller's own bug, not an environment condition"
    );
    assert!(
        !path.exists(),
        "nothing, not even a partial line, was written"
    );
}

#[test]
fn an_unknown_event_kind_is_carried_verbatim() {
    // Kinds are add-only too: a kind this agentlemancer has never heard of is a *valid* event that
    // the fold ignores. Skipping it would make adding a kind break every older reader.
    let fx = Fixture::new();
    fx.write_file(
        "kinds",
        br#"{"v":1,"program":"claude-code","session":"s-1","kind":"SomeFutureHook","cwd":"/home/u/proj","pane":7,"at":1700000000000}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    assert_eq!(kinds(&read), ["SomeFutureHook"]);
}

#[test]
fn an_unknown_program_is_carried_verbatim_for_the_core_to_judge() {
    // `program` stays an open string here: parsing it in the reader would turn "a program I
    // do not know" into "a corrupt file". The core parses it and records honest absence.
    let fx = Fixture::new();
    fx.write_file(
        "programs",
        br#"{"v":1,"program":"future-agent","session":"s-1","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":1700000000000}
"#,
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].event.program, "future-agent");
}

// ---------------------------------------------------------------------------------------------
// Honest degradation: bad lines are data, never an error for the whole read.
// ---------------------------------------------------------------------------------------------

#[test]
fn a_newer_format_version_is_skipped_honestly_and_the_rest_still_parses() {
    // docs/acceptance/hook-reporter.feature: "An event line from a newer format version is
    // skipped honestly" — recorded with file and line number, every other line still used.
    let fx = Fixture::new();
    let newer = r#"{"v":2,"program":"claude-code","session":"s-1","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":1700000000000,"phase":"partial","tokens":{"in":12}}"#;
    let path = fx.write_file(
        "claude-code-s-1",
        format!("{GOOD_LINE}\n{newer}\n{GOOD_LINE_2}\n").as_bytes(),
    );

    let read = ok(fx.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![good_line_event(), good_line_2_event()],
        "a version this reader was not written for must not cost us the readable lines"
    );
    assert_eq!(read.skipped.len(), 1, "exactly one line was skipped");
    let skipped = &read.skipped[0];
    assert_eq!(skipped.path, path);
    assert_eq!(
        skipped.line, 2,
        "1-based line number, as an editor shows it"
    );
    assert_eq!(skipped.found, newer, "the line verbatim, nothing elided");
    assert!(
        !skipped.expected.is_empty(),
        "an error carries what was expected (Errors Are Written for Agents)"
    );
}

#[test]
fn unparseable_lines_are_skipped_with_position_while_good_lines_still_parse() {
    let fx = Fixture::new();
    let not_json = "not json at all";
    let missing_keys = r#"{"v":1,"program":"claude-code","session":"s-1"}"#;
    let wrong_type = r#"{"v":1,"program":"claude-code","session":"s-1","kind":"Stop","cwd":"/home/u/proj","pane":7,"at":"soon"}"#;
    let not_an_object = "[1,2,3]";
    let path = fx.write_file(
        "claude-code-s-1",
        format!(
            "{GOOD_LINE}\n{not_json}\n{missing_keys}\n{wrong_type}\n{not_an_object}\n{GOOD_LINE_2}\n"
        )
        .as_bytes(),
    );

    let read = ok(fx.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![good_line_event(), good_line_2_event()],
        "the readable lines survive the unreadable ones"
    );

    let positions: Vec<(PathBuf, u64, String)> = read
        .skipped
        .iter()
        .map(|skip| (skip.path.clone(), skip.line, skip.found.clone()))
        .collect();
    assert_eq!(
        positions,
        vec![
            (path.clone(), 2, not_json.to_owned()),
            (path.clone(), 3, missing_keys.to_owned()),
            (path.clone(), 4, wrong_type.to_owned()),
            (path, 5, not_an_object.to_owned()),
        ],
        "every bad line is recorded once, in order, with file + line + what was found"
    );
    assert!(read.skipped.iter().all(|skip| !skip.expected.is_empty()));
}

#[test]
fn a_line_with_invalid_utf8_inside_a_value_is_skipped_not_parsed() {
    // Every required key is present here — only one byte inside `session` is invalid. Lossily
    // substituting U+FFFD *before* parsing would leave a syntactically valid v1 object that
    // parses straight into an event whose `session` silently carries U+FFFD instead of whatever
    // the hook actually wrote: a fabricated event standing in for a corrupted one. Invalid UTF-8
    // must therefore be judged before parsing, not after, so this line is skipped, never turned
    // into an event. (Bytes stay the truth for the *report*: `found` is still the lossy text.)
    let fx = Fixture::new();
    let mut contents = Vec::new();
    contents.extend_from_slice(GOOD_LINE.as_bytes());
    contents.push(b'\n');
    contents.extend_from_slice(b"{\"v\":1,\"program\":\"claude-code\",\"session\":\"s-\xff\xfe\",\"kind\":\"Stop\",\"cwd\":\"/home/u/proj\",\"pane\":7,\"at\":1700000000000}");
    contents.push(b'\n');
    contents.extend_from_slice(GOOD_LINE_2.as_bytes());
    contents.push(b'\n');
    let path = fx.write_file("claude-code-s-1", &contents);

    let read = ok(fx.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![good_line_event(), good_line_2_event()],
        "the readable lines survive the one with invalid UTF-8, and it is not one of them"
    );
    assert_eq!(read.skipped.len(), 1);
    assert_eq!(read.skipped[0].path, path);
    assert_eq!(read.skipped[0].line, 2);
    assert!(
        read.skipped[0].expected.to_lowercase().contains("utf-8"),
        "the reason names the actual problem: {:?}",
        read.skipped[0].expected
    );
    assert!(
        read.skipped[0].found.contains('\u{FFFD}'),
        "invalid bytes are reported as U+FFFD: {:?}",
        read.skipped[0].found
    );
}

#[test]
fn truly_empty_lines_are_dropped_but_whitespace_only_lines_are_skipped() {
    // A zero-length line (back-to-back newlines, or a leading one) carries no event and no
    // information, so nothing was lost and there is nothing to report. A line of only
    // whitespace is different: it is content that failed to parse, exactly like any other bad
    // line, and must be recorded rather than swallowed alongside the genuinely empty ones.
    let fx = Fixture::new();
    let path = fx.write_file(
        "claude-code-s-1",
        format!("\n   \n{GOOD_LINE}\n\n").as_bytes(),
    );

    let read = ok(fx.log().read_all());
    assert_eq!(events_of(&read), vec![good_line_event()]);
    assert_eq!(read.skipped.len(), 1, "the whitespace-only line is skipped");
    assert_eq!(read.skipped[0].path, path);
    assert_eq!(
        read.skipped[0].line, 2,
        "the two truly empty lines are not counted as skips"
    );
    assert_eq!(read.skipped[0].found, "   ");
}

#[test]
fn a_skipped_line_is_consumed_and_reported_only_once() {
    let fx = Fixture::new();
    fx.write_file("claude-code-s-1", b"garbage\n");

    let first = ok(fx.log().read_all());
    assert_eq!(first.skipped.len(), 1);

    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(
        second.skipped,
        vec![],
        "a bad line is reported once, not on every tick"
    );
    assert_eq!(second.events, vec![]);
}

#[test]
fn events_and_skipped_lines_share_one_monotonic_line_counter_per_file() {
    // The fold (core::events_fold) needs a stable per-session delivery position; the physical
    // line number is that position, and it is the same counter SkippedLine already uses. A
    // skipped line still consumes a number, so a good line right after a bad one does not
    // repeat the bad line's number — both count up together within one file.
    let fx = Fixture::new();
    let path = fx.write_file(
        "claude-code-s-1",
        format!("{GOOD_LINE}\ngarbage\n{GOOD_LINE_2}\n").as_bytes(),
    );

    let read = ok(fx.log().read_all());
    assert_eq!(read.events.len(), 2);
    assert_eq!(read.events[0].line, 1, "the first good line is line 1");
    assert_eq!(read.events[0].event, good_line_event());
    assert_eq!(
        read.events[1].line, 3,
        "line 2 was consumed by the skip, not reused"
    );
    assert_eq!(read.events[1].event, good_line_2_event());

    assert_eq!(read.skipped.len(), 1);
    assert_eq!(read.skipped[0].path, path);
    assert_eq!(
        read.skipped[0].line, 2,
        "the bad line sits between the two good ones"
    );
}

// ---------------------------------------------------------------------------------------------
// Backfill and incremental reads.
// ---------------------------------------------------------------------------------------------

#[test]
fn backfill_reads_every_file_in_the_root() {
    // docs/acceptance/hook-reporter.feature: events written while agentlemancer was off are picked
    // up when it starts.
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));
    ok(fx.log().append(&event("s-2", "UserPromptSubmit")));
    ok(fx.log().append(&event("s-1", "Stop")));

    let read = ok(fx.log().read_all());
    assert_eq!(read.events.len(), 3);
    assert_eq!(read.skipped, vec![]);
    let sessions: BTreeSet<&str> = read
        .events
        .iter()
        .map(|ev| ev.event.session.as_str())
        .collect();
    assert_eq!(sessions, BTreeSet::from(["s-1", "s-2"]));
}

#[test]
fn read_all_is_exactly_read_since_the_default_cursor() {
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));
    fx.write_file("claude-code-s-2", format!("junk\n{GOOD_LINE}\n").as_bytes());

    let all = ok(fx.log().read_all());
    let since_start = ok(fx.log().read_since(&Cursor::default()));
    assert_eq!(
        all, since_start,
        "the default cursor is the start: same events, same skips, same resume point"
    );
}

#[test]
fn read_since_returns_only_what_was_appended_after_the_cursor() {
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));

    let first = ok(fx.log().read_all());
    assert_eq!(kinds(&first), ["SessionStart"]);

    ok(fx.log().append(&event("s-1", "Stop")));
    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(kinds(&second), ["Stop"]);
    assert_ne!(second.cursor, first.cursor, "the cursor advanced");

    let third = ok(fx.log().read_since(&second.cursor));
    assert_eq!(third.events, vec![], "nothing new, nothing invented");
    assert_eq!(third.skipped, vec![]);
    assert_eq!(third.cursor, second.cursor);
}

#[test]
fn line_numbers_continue_across_append_then_read_since() {
    // The load-bearing cross-module assumption `DeliveryIndex` documents: a line number is a
    // stable per-session delivery position across separate append/read_since calls, not just
    // within one read. Only the shrink/re-read case pinned identical numbers before this; here
    // the file only ever grows, so the second event's number must continue from the first's,
    // never restart at 1.
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));

    let first = ok(fx.log().read_all());
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.events[0].line, 1);

    ok(fx.log().append(&event("s-1", "Stop")));
    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(second.events.len(), 1);
    assert_eq!(
        second.events[0].line, 2,
        "the second event continues the count; it does not restart at 1"
    );
}

#[test]
fn read_since_with_a_stale_cursor_redelivers_at_least_once() {
    // Idempotency & Replay: delivery is at-least-once and `FoldedEvents` absorbs duplicates,
    // so re-reading with the same cursor must be exactly repeatable — and a read must never
    // mutate the log.
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));
    let first = ok(fx.log().read_all());
    ok(fx.log().append(&event("s-1", "Stop")));

    let again = ok(fx.log().read_since(&first.cursor));
    let once_more = ok(fx.log().read_since(&first.cursor));
    assert_eq!(again, once_more, "same cursor, same answer");
    assert_eq!(kinds(&again), ["Stop"]);

    let from_start = ok(fx.log().read_since(&Cursor::default()));
    assert_eq!(
        kinds(&from_start),
        ["SessionStart", "Stop"],
        "an older cursor simply re-delivers; nothing was consumed destructively"
    );
}

#[test]
fn read_since_picks_up_a_file_that_appeared_after_the_cursor() {
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "SessionStart")));
    let first = ok(fx.log().read_all());

    ok(fx.log().append(&event("s-2", "SessionStart")));
    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(
        second.events.len(),
        1,
        "a brand-new Session's file is read whole"
    );
    assert_eq!(
        second.events[0].event.session,
        SessionId::new("s-2".to_owned())
    );
}

#[test]
fn a_file_that_shrank_is_reread_from_the_start() {
    // A truncated or replaced file (a name reused, a manual edit) must re-deliver rather than
    // silently skip content: duplicates are absorbed, missed events are a lie about state.
    let fx = Fixture::new();
    let path = fx.write_file(
        "claude-code-s-1",
        format!("{GOOD_LINE}\n{GOOD_LINE_2}\n").as_bytes(),
    );
    let first = ok(fx.log().read_all());
    assert_eq!(first.events.len(), 2);
    assert_eq!(first.events[0].line, 1, "GOOD_LINE started out as line 1");

    ok(std::fs::write(&path, format!("{GOOD_LINE}\n").as_bytes()));
    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(
        events_of(&second),
        vec![good_line_event()],
        "shorter than the cursor means a different file: read it from byte zero"
    );
    assert_eq!(
        second.events[0].line, 1,
        "re-read from the start re-mints the same line number for the same line"
    );
}

#[test]
fn content_after_the_last_newline_waits_until_it_is_terminated() {
    // A write in flight is not data. The named trade-off (Idempotency & Replay over No Silent
    // Failures): never publish or guess at half a line, at the cost of a crashed writer's
    // tail never being delivered.
    let fx = Fixture::new();
    let (head, tail) = GOOD_LINE_2.split_at(20);
    let path = fx.write_file("claude-code-s-1", format!("{GOOD_LINE}\n{head}").as_bytes());

    let first = ok(fx.log().read_all());
    assert_eq!(events_of(&first), vec![good_line_event()]);
    assert_eq!(
        first.skipped,
        vec![],
        "an unterminated tail is a write in flight, not a corrupt line"
    );

    append_raw(&path, format!("{tail}\n").as_bytes());
    let second = ok(fx.log().read_since(&first.cursor));
    assert_eq!(
        events_of(&second),
        vec![good_line_2_event()],
        "the cursor stopped before the partial line, so it is delivered once it completes"
    );
}

#[test]
fn events_are_ordered_per_file_in_append_order_and_files_by_name() {
    // Determinism, not chronology — but determinism the implementer may not skip: two runs
    // over the same directory must produce the same sequence.
    let fx = Fixture::new();
    fx.write_file("bbb", format!("{GOOD_LINE_2}\n{GOOD_LINE}\n").as_bytes());
    fx.write_file("aaa", format!("{GOOD_LINE}\n{GOOD_LINE_2}\n").as_bytes());

    let read = ok(fx.log().read_all());
    assert_eq!(
        kinds(&read),
        ["SessionStart", "Stop", "Stop", "SessionStart"],
        "ascending file name, then append order within each file"
    );
    assert_eq!(read, ok(fx.log().read_all()), "reads are repeatable");
}

#[test]
fn only_event_files_directly_in_the_root_are_read() {
    let fx = Fixture::new();
    fx.write_file("claude-code-s-1", format!("{GOOD_LINE}\n").as_bytes());
    ok(std::fs::write(fx.root().join("notes.txt"), b"garbage\n"));
    ok(std::fs::write(fx.root().join("state.json"), b"{}\n"));
    let nested = fx.root().join("sub");
    ok(std::fs::create_dir(&nested));
    ok(std::fs::write(
        nested.join(format!("nested.{EVENT_FILE_EXTENSION}")),
        format!("{GOOD_LINE_2}\n").as_bytes(),
    ));

    let read = ok(fx.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![good_line_event()],
        "the root is flat: neighbours and subdirectories are not event files"
    );
    assert_eq!(read.skipped, vec![], "a stray file is not a skipped line");
}

#[test]
fn an_empty_root_reads_as_no_events() {
    let fx = Fixture::new();
    let read = ok(fx.log().read_all());
    assert_eq!(read.events, vec![]);
    assert_eq!(read.skipped, vec![]);
    assert_eq!(read.cursor, Cursor::default());
}

#[test]
fn a_root_that_vanished_reads_as_no_events_rather_than_failing() {
    // No directory means no hook has ever fired here — an honest absence, not an error.
    let fx = Fixture::new();
    ok(std::fs::remove_dir_all(fx.root()));

    let read = ok(fx.log().read_all());
    assert_eq!(read.events, vec![]);
    assert_eq!(read.skipped, vec![]);
}

// ---------------------------------------------------------------------------------------------
// Appending: one write, no locks, no harm.
// ---------------------------------------------------------------------------------------------

#[test]
fn append_writes_one_line_and_never_rewrites_what_is_already_there() {
    // The observable consequence of "a single O_APPEND write, no locks, no read-modify-write":
    // the file grows by exactly one line and earlier bytes are untouched.
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));

    ok(fx.log().append(&event("s-1", "SessionStart")));
    let after_first = text_of(&path);
    assert_eq!(after_first.lines().count(), 1);

    ok(fx.log().append(&event("s-1", "Stop")));
    let after_second = text_of(&path);
    assert!(
        after_second.starts_with(&after_first),
        "the first line is byte-identical after the second append"
    );
    assert_eq!(after_second.lines().count(), 2);
    let added = &after_second[after_first.len()..];
    assert!(
        added.ends_with('\n') && added.matches('\n').count() == 1,
        "exactly one newline-terminated line was added, nothing else: {added:?}"
    );

    // A second `EventLog` over the same root appends, never truncates: the reporter opens the
    // log fresh on every hook invocation.
    let reopened = ok(EventLog::open(fx.root()));
    ok(reopened.append(&event("s-1", "SessionEnd")));
    let after_third = text_of(&path);
    assert!(after_third.starts_with(&after_second));
    assert_eq!(
        kinds(&ok(fx.log().read_all())),
        ["SessionStart", "Stop", "SessionEnd"]
    );
}

#[test]
fn concurrent_appends_leave_every_line_intact() {
    // docs/acceptance/hook-reporter.feature: "Concurrent hook invocations do not corrupt the
    // file". All writers target one Session, so they contend on one file — the real O_APPEND
    // question. Synchronisation is joining the threads, never a sleep.
    const WRITERS: i64 = 8;
    const PER_WRITER: i64 = 32;

    let fx = Fixture::new();
    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            let log = fx.log();
            scope.spawn(move || {
                for index in 0..PER_WRITER {
                    ok(log.append(&HookEventV1 {
                        at: Timestamp::new(writer * 1_000 + index),
                        ..event("s-1", "Stop")
                    }));
                }
            });
        }
    });

    let read = ok(fx.log().read_all());
    assert_eq!(
        read.skipped,
        vec![],
        "not one interleaved or half-written line"
    );

    let stamps: BTreeSet<i64> = read
        .events
        .iter()
        .map(|ev| ev.event.at.as_millis())
        .collect();
    let expected: BTreeSet<i64> = (0..WRITERS)
        .flat_map(|writer| (0..PER_WRITER).map(move |index| writer * 1_000 + index))
        .collect();
    assert_eq!(stamps, expected, "every event survived exactly once");
    assert_eq!(
        read.events.len(),
        expected.len(),
        "no duplicates, no losses under contention"
    );
}

#[test]
fn a_newline_inside_a_session_id_cannot_break_line_framing() {
    // Session ids are opaque strings another program minted; JSON escaping is what keeps one
    // event on one line.
    let fx = Fixture::new();
    let hostile = "s\n{\"v\":1}";
    ok(fx.log().append(&event(hostile, "Stop")));

    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![], "no injected second line to misparse");
    assert_eq!(read.events.len(), 1);
    assert_eq!(
        read.events[0].event.session,
        SessionId::new(hostile.to_owned())
    );
}

#[test]
fn append_recreates_a_vanished_root() {
    // The reporter has no second chance: the user may have wiped the data dir since agentlemancer
    // last ran (docs/acceptance/hook-reporter.feature, "the data directory is missing").
    let fx = Fixture::new();
    ok(std::fs::remove_dir_all(fx.root()));

    ok(fx.log().append(&event("s-1", "Stop")));
    assert_eq!(kinds(&ok(fx.log().read_all())), ["Stop"]);
}

#[cfg(unix)]
#[test]
fn a_cwd_that_is_not_utf8_is_refused_as_terminal_with_nothing_written() {
    // The format carries paths as JSON strings. A lossy transliteration would be a
    // plausible-looking wrong folder, i.e. exactly the quiet lie the prime directive forbids —
    // so the event is refused, terminally, and the file is left untouched.
    use std::os::unix::ffi::OsStrExt as _;

    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    let unrepresentable = HookEventV1 {
        cwd: PathBuf::from(std::ffi::OsStr::from_bytes(b"/home/u/pro\xffj")),
        ..event("s-1", "Stop")
    };

    let error = error_of(fx.log().append(&unrepresentable));
    assert!(
        matches!(error, EventLogError::Unrepresentable { .. }),
        "expected Unrepresentable, got {error:?}"
    );
    assert!(
        !error.retriable(),
        "retrying the same event can never succeed: the split is structural"
    );
    assert!(
        !path.exists(),
        "nothing, not even a partial line, was written"
    );
}

// ---------------------------------------------------------------------------------------------
// Opening, and the file naming that keeps the reporter inside its own root.
// ---------------------------------------------------------------------------------------------

#[test]
fn open_creates_the_root_and_is_idempotent() {
    let dir = ok(tempfile::TempDir::new());
    let root = dir.path().join("nested").join("events");

    let log = ok(EventLog::open(root.clone()));
    assert_eq!(log.root(), root.as_path());
    assert!(root.is_dir(), "the root and its parents were created");

    ok(log.append(&event("s-1", "Stop")));
    let reopened = ok(EventLog::open(root));
    assert_eq!(
        kinds(&ok(reopened.read_all())),
        ["Stop"],
        "re-opening changes nothing on disk"
    );
}

#[test]
fn open_fails_retriably_when_the_root_is_not_a_directory() {
    let dir = ok(tempfile::TempDir::new());
    let occupied = dir.path().join("events");
    ok(std::fs::write(&occupied, b"not a directory\n"));

    let error = error_of(EventLog::open(occupied.clone()));
    match &error {
        EventLogError::Unavailable { path, .. } => assert_eq!(
            path, &occupied,
            "the error names the position (Errors Are Written for Agents)"
        ),
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert!(
        error.retriable(),
        "an environment condition may clear; the poll loop simply tries again"
    );
}

#[test]
fn the_event_file_is_named_after_the_program_and_session() {
    let fx = Fixture::new();
    assert_eq!(
        fx.log()
            .event_file("claude-code", &SessionId::new("abc123".to_owned())),
        fx.root().join("claude-code-abc123.jsonl"),
        "the naming scheme is part of the data-dir contract"
    );
}

#[test]
fn each_program_gets_its_own_file_for_the_same_session_id() {
    // Session ids are unique only per program (CONTEXT.md), so the file name must be
    // program-qualified or two Sessions would merge.
    let fx = Fixture::new();
    let session = SessionId::new("shared-id".to_owned());
    let claude = fx
        .log()
        .event_file(HarnessKind::ClaudeCode.wire_name(), &session);
    let opencode = fx
        .log()
        .event_file(HarnessKind::Opencode.wire_name(), &session);
    assert_ne!(claude, opencode);

    ok(fx.log().append(&event("shared-id", "Stop")));
    ok(fx.log().append(&HookEventV1 {
        program: HarnessKind::Opencode.wire_name().to_owned(),
        ..event("shared-id", "Stop")
    }));
    assert!(claude.is_file(), "{claude:?} should exist");
    assert!(opencode.is_file(), "{opencode:?} should exist");
    assert_eq!(ok(fx.log().read_all()).events.len(), 2);
}

#[test]
fn a_hostile_session_id_can_never_escape_the_root() {
    // Prime directive, first clause: do no harm. `program` and `session` are strings other
    // programs chose; a `/` or `..` in one must not make the reporter write outside its root.
    let fx = Fixture::new();
    let root = fx.root();
    for hostile in [
        "../../etc/passwd",
        "..",
        ".",
        "",
        "a/b/c",
        "/absolute",
        "sp ace",
        "sess\nid",
        "sess\0id",
        "héllo",
    ] {
        let path = fx
            .log()
            .event_file("../evil", &SessionId::new(hostile.to_owned()));
        assert_eq!(
            path.parent(),
            Some(root.as_path()),
            "{hostile:?} must stay directly inside the root, got {path:?}"
        );
        let name = some(path.file_name().and_then(std::ffi::OsStr::to_str)).to_owned();
        assert!(
            !name.contains('/') && !name.contains(std::path::MAIN_SEPARATOR),
            "{hostile:?} produced a separator in {name:?}"
        );
        assert!(
            name != "." && name != "..",
            "{hostile:?} produced the degenerate name {name:?}"
        );
        assert!(
            name.ends_with(&format!(".{EVENT_FILE_EXTENSION}")),
            "{hostile:?} produced {name:?}, which is not an event file"
        );
    }

    // And the event itself still round-trips, with the id exactly as the program minted it.
    ok(fx.log().append(&event("../../etc/passwd", "Stop")));
    let read = ok(fx.log().read_all());
    assert_eq!(read.events.len(), 1);
    assert_eq!(
        read.events[0].event.session,
        SessionId::new("../../etc/passwd".to_owned())
    );
    let mut strays: Vec<PathBuf> = Vec::new();
    for entry in ok(std::fs::read_dir(some(root.parent()))) {
        let path = ok(entry).path();
        if path != root {
            strays.push(path);
        }
    }
    assert!(
        strays.is_empty(),
        "nothing may be written outside the root, found {strays:?}"
    );
}

#[test]
fn an_absurdly_long_session_id_still_appends_and_round_trips() {
    // File names are capped, so two extreme ids may share a file. Harmless by design: every
    // line carries its own program and session, and readers never trust the file name.
    let fx = Fixture::new();
    let long = "a".repeat(400);
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new(long.clone()));
    let name = some(path.file_name().and_then(std::ffi::OsStr::to_str));
    assert!(
        name.len() <= 200,
        "the name must stay well inside the 255-byte filesystem limit: {} bytes",
        name.len()
    );

    ok(fx.log().append(&event(&long, "Stop")));
    let read = ok(fx.log().read_all());
    assert_eq!(read.events.len(), 1);
    assert_eq!(
        read.events[0].event.session,
        SessionId::new(long),
        "the id on the wire is verbatim, however the file was named"
    );
}

// ---------------------------------------------------------------------------------------------
// ADR-0006: the `tool` field, and rotation.
// ---------------------------------------------------------------------------------------------

#[test]
fn a_tool_name_round_trips_and_is_absent_from_the_line_when_there_is_none() {
    // Add-only at v = 1, exactly like `note`: a line carrying no tool must be byte-identical to
    // one written before the key existed, or every older reader's idea of "unchanged" moves.
    let fixture = Fixture::new();
    let with_tool = HookEventV1 {
        tool: Some("AskUserQuestion".to_owned()),
        ..event("s-1", "PreToolUse")
    };
    ok(fixture.log().append(&with_tool));
    ok(fixture.log().append(&event("s-1", "Stop")));

    let path = fixture
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    let text = text_of(&path);
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].contains(r#""tool":"AskUserQuestion""#),
        "the tool travels verbatim: {}",
        lines[0]
    );
    assert!(
        !lines[1].contains("tool"),
        "no key at all when there is nothing to say: {}",
        lines[1]
    );

    let read = ok(fixture.log().read_all());
    assert_eq!(
        events_of(&read),
        vec![with_tool, event("s-1", "Stop")],
        "and both round-trip"
    );
}

#[test]
fn a_line_written_before_the_tool_key_existed_still_reads_as_an_event() {
    // The whole reason `v` does not move: hooks installed by an older agentlemancer keep writing
    // exactly these bytes forever.
    let fixture = Fixture::new();
    fixture.write_file("claude-code-s-1", format!("{GOOD_LINE}\n").as_bytes());

    let read = ok(fixture.log().read_all());

    assert!(read.skipped.is_empty(), "{:?}", read.skipped);
    assert_eq!(
        some(read.events.first()).event.tool,
        None,
        "an absent key is an honest absence, never a refused line"
    );
}

#[test]
fn an_absurdly_long_tool_is_truncated_rather_than_costing_the_event() {
    let fixture = Fixture::new();
    let long = "T".repeat(HookEventV1::MAX_TOOL_CHARS * 3);
    ok(fixture.log().append(&HookEventV1 {
        tool: Some(long),
        ..event("s-1", "PostToolUse")
    }));

    let read = ok(fixture.log().read_all());

    assert!(read.skipped.is_empty(), "{:?}", read.skipped);
    assert_eq!(
        some(read.events.first())
            .event
            .tool
            .as_ref()
            .map(|tool| tool.chars().count()),
        Some(HookEventV1::MAX_TOOL_CHARS),
        "the event survives; only the tail of a value that is no longer a tool name is lost"
    );
}

/// Fills one Session's live file past [`EVENT_FILE_MAX_BYTES`], returning how many events it took.
fn fill_past_the_cap(fixture: &Fixture, session: &str) -> usize {
    let mut appended = 0;
    let path = fixture
        .log()
        .event_file(&claude_code(), &SessionId::new(session.to_owned()));
    while std::fs::metadata(&path).map_or(0, |metadata| metadata.len()) <= EVENT_FILE_MAX_BYTES {
        ok(fixture.log().append(&event(session, "PostToolUse")));
        appended += 1;
    }
    appended
}

#[test]
fn rotation_renames_an_oversized_file_and_leaves_a_smaller_one_alone() {
    let fixture = Fixture::new();
    fill_past_the_cap(&fixture, "big");
    ok(fixture.log().append(&event("small", "Stop")));

    let rotations = ok(fixture.log().rotate());

    match rotations.as_slice() {
        [rotated] => {
            assert_eq!(rotated.generation, 0, "the first archive is generation 0");
            assert_eq!(
                rotated
                    .archive
                    .extension()
                    .and_then(std::ffi::OsStr::to_str),
                Some("0"),
                "the archive's extension is its index, never `jsonl` — which is what makes it \
                 invisible to every agentlemancer's own event-file rule"
            );
            assert!(rotated.removed.is_empty(), "nothing to prune yet");
            assert!(rotated.archive.is_file(), "the bytes are still on disk");
            assert!(
                !rotated.live.exists(),
                "the live file is gone until the next append recreates it"
            );
        }
        other => panic!("exactly the oversized Session rotates, got {other:?}"),
    }
}

#[test]
fn rotation_is_a_no_op_on_a_root_that_is_within_the_cap() {
    // Called every tick by the sidebar, so doing nothing must cost nothing and change nothing.
    let fixture = Fixture::new();
    ok(fixture.log().append(&event("s-1", "Stop")));
    let before = ok(fixture.log().read_all());

    assert_eq!(ok(fixture.log().rotate()), Vec::new());
    assert_eq!(ok(fixture.log().rotate()), Vec::new());

    assert_eq!(ok(fixture.log().read_all()).events, before.events);
}

#[test]
fn an_archived_line_keeps_the_position_it_had_while_it_was_live() {
    // The property the whole scheme rests on (ADR-0006): the fold absorbs duplicates by
    // position, so a rotation that changed an event's position would make every archived event
    // arrive a second time as a *different* event — and could make a stale transition outrank a
    // fresh one.
    let fixture = Fixture::new();
    fill_past_the_cap(&fixture, "s-1");
    let before = ok(fixture.log().read_all());

    ok(fixture.log().rotate());
    let after = ok(fixture.log().read_all());

    let positions = |read: &EventLogRead| -> Vec<(u64, u64)> {
        read.events
            .iter()
            .map(|delivered| (delivered.generation, delivered.line))
            .collect()
    };
    assert_eq!(
        positions(&before),
        positions(&after),
        "same events, same (generation, line) — before and after the rename"
    );
}

#[test]
fn an_event_appended_after_a_rotation_outranks_every_archived_one() {
    // Line numbers restart in the new live file, so ordering *must* be generation-first: a
    // fresh line 1 has to beat line 7 000 in the archive.
    let fixture = Fixture::new();
    let filled = fill_past_the_cap(&fixture, "s-1");
    ok(fixture.log().rotate());
    ok(fixture.log().append(&event("s-1", "Stop")));

    let read = ok(fixture.log().read_all());
    let newest = some(read.events.last());

    assert_eq!(newest.event.kind, "Stop");
    assert_eq!(newest.line, 1, "the live file starts counting again");
    assert_eq!(newest.generation, 1, "in the generation after the archive");
    assert!(
        read.events
            .iter()
            .filter(|delivered| delivered.generation == 0)
            .count()
            >= filled,
        "and nothing that was in the file before the rename was lost"
    );
    assert!(
        (newest.generation, newest.line)
            > read
                .events
                .iter()
                .filter(|delivered| delivered.generation == 0)
                .map(|delivered| (delivered.generation, delivered.line))
                .max()
                .unwrap_or((0, 0)),
        "the composite position orders the new line above every archived one"
    );
}

#[test]
fn rotation_prunes_the_oldest_archives_and_never_the_highest_index() {
    // The cap is what makes growth bounded; keeping the highest index is what keeps generations
    // monotonic, so a later rotation can never reuse a number older events already carry.
    let fixture = Fixture::new();
    let mut generations = Vec::new();
    for _ in 0..=MAX_ARCHIVED_GENERATIONS {
        fill_past_the_cap(&fixture, "s-1");
        for rotated in ok(fixture.log().rotate()) {
            generations.push(rotated.generation);
        }
    }

    assert_eq!(
        generations,
        (0..=MAX_ARCHIVED_GENERATIONS as u64).collect::<Vec<u64>>(),
        "each rotation takes the next index, never a reused one"
    );
    let archives: BTreeSet<String> = ok(std::fs::read_dir(fixture.root()))
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(EVENT_FILE_EXTENSION))
        .collect();
    assert_eq!(
        archives.len(),
        MAX_ARCHIVED_GENERATIONS,
        "growth is bounded: {archives:?}"
    );
    assert!(
        archives
            .iter()
            .any(|name| name.ends_with(&format!(".{MAX_ARCHIVED_GENERATIONS}"))),
        "the highest index survives every prune: {archives:?}"
    );
}

#[test]
fn a_file_that_is_neither_a_live_event_file_nor_an_archive_is_never_touched() {
    // The recognizer is strict on purpose: a file agentlemancer does not recognize is never read and
    // never removed, because this is the one place agentlemancer deletes anything.
    let fixture = Fixture::new();
    for name in [
        "notes.txt",
        "claude-code-s.jsonl.bak",
        "claude-code-s.jsonl.-1",
        "claude-code-s.jsonl.007",
    ] {
        ok(std::fs::write(fixture.root().join(name), b"not ours\n"));
    }
    ok(fixture.log().append(&event("s-1", "Stop")));

    let read = ok(fixture.log().read_all());
    ok(fixture.log().rotate());

    assert_eq!(kinds(&read), vec!["Stop"], "{:?}", read.skipped);
    for name in [
        "notes.txt",
        "claude-code-s.jsonl.bak",
        "claude-code-s.jsonl.-1",
        "claude-code-s.jsonl.007",
    ] {
        assert!(
            fixture.root().join(name).is_file(),
            "{name} must be left exactly where it is"
        );
    }
}

// ---- Arc 14: the two add-only detail keys `aborted` and `level` (Q19 seq 3) -------------------------

#[test]
fn both_new_keys_round_trip_through_append_and_read_all() {
    let fx = Fixture::new();
    let written = HookEventV1 {
        aborted: Some(true),
        level: Some("busy".to_owned()),
        ..event("s-1", "agent_end")
    };
    ok(fx.log().append(&written));
    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    match read.events.as_slice() {
        [delivered] => {
            assert_eq!(delivered.event.aborted, Some(true));
            assert_eq!(delivered.event.level.as_deref(), Some("busy"));
        }
        other => panic!("exactly one event, got {other:?}"),
    }
}

#[test]
fn a_line_carrying_neither_new_key_is_byte_identical_to_the_v1_line() {
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    ok(fx.log().append(&good_line_event()));
    assert_eq!(text_of(&path), format!("{GOOD_LINE}\n"));
}

#[test]
fn the_new_keys_are_written_only_when_present() {
    let fx = Fixture::new();
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    ok(fx.log().append(&HookEventV1 {
        aborted: Some(true),
        ..event("s-1", "agent_end")
    }));
    let value: serde_json::Value = ok(serde_json::from_str(text_of(&path).trim_end()));
    assert_eq!(value["aborted"], serde_json::json!(true));
    assert!(value.get("level").is_none(), "{value}");
}

#[test]
fn an_absent_new_key_reads_none() {
    let fx = Fixture::new();
    fx.write_file("old", format!("{GOOD_LINE}\n").as_bytes());
    let read = ok(fx.log().read_all());
    match read.events.as_slice() {
        [delivered] => {
            assert_eq!(delivered.event.aborted, None);
            assert_eq!(delivered.event.level, None);
        }
        other => panic!("exactly one event, got {other:?}"),
    }
}

#[test]
fn a_wrong_typed_new_key_skips_the_line_exactly_as_a_wrong_typed_note_does() {
    for (key, line) in [
        (
            "aborted",
            r#"{"v":1,"program":"omp","session":"s-1","kind":"agent_end","cwd":"/home/u/proj","pane":7,"at":1700000000000,"aborted":"yes"}"#,
        ),
        (
            "level",
            r#"{"v":1,"program":"opencode","session":"s-1","kind":"agentlemancer.session.attached","cwd":"/home/u/proj","pane":7,"at":1700000000000,"level":3}"#,
        ),
    ] {
        let fx = Fixture::new();
        fx.write_file("wrong-type", format!("{line}\n").as_bytes());
        let read = ok(fx.log().read_all());
        assert_eq!(read.events, vec![], "{key}");
        match read.skipped.as_slice() {
            [skipped] => assert!(skipped.expected.contains(key), "{skipped:?}"),
            other => panic!("exactly one skipped line for {key}, got {other:?}"),
        }
    }
}

#[test]
fn an_over_long_level_is_truncated_at_its_cap() {
    let fx = Fixture::new();
    ok(fx.log().append(&HookEventV1 {
        level: Some("x".repeat(HookEventV1::MAX_LEVEL_CHARS + 9)),
        ..event("s-1", "agentlemancer.session.attached")
    }));
    let read = ok(fx.log().read_all());
    match read.events.as_slice() {
        [delivered] => assert_eq!(
            delivered
                .event
                .level
                .as_deref()
                .map(|level| level.chars().count()),
            Some(HookEventV1::MAX_LEVEL_CHARS)
        ),
        other => panic!("exactly one event, got {other:?}"),
    }
}

#[test]
fn an_unknown_key_beside_the_new_ones_is_still_ignored() {
    let fx = Fixture::new();
    fx.write_file(
        "future",
        br#"{"v":1,"program":"omp","session":"s-1","kind":"agent_end","cwd":"/home/u/proj","pane":7,"at":1700000000000,"aborted":true,"from_the_future":[1,2]}
"#,
    );
    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].event.aborted, Some(true));
}

// ---------------------------------------------------------------------------------------------
// bugfix-1 slice 2 (ADR-0039): the `pid` key and the order of an omp spawn run.
// ---------------------------------------------------------------------------------------------

/// One omp line as the reporter writes it, with `pid` when given.
fn omp_line(pid: Option<u32>, at: i64) -> String {
    let pid = pid.map_or_else(String::new, |pid| format!(r#","pid":{pid}"#));
    format!(
        r#"{{"v":1,"program":"omp","session":"s-1","kind":"tool_execution_end","cwd":"/w","pane":null,"at":{at}{pid}}}"#
    )
}

/// One opencode line carrying `pid`, so it heads or continues an opencode spawn run (ADR-0039's
/// bugfix-2 addendum), never an omp one.
fn opencode_line(pid: u32, at: i64) -> String {
    format!(
        r#"{{"v":1,"program":"opencode","session":"s-1","kind":"session.idle","cwd":"/w","pane":null,"at":{at},"pid":{pid}}}"#
    )
}

/// `lines` written as one omp file, read in full.
fn read_lines(lines: &[String]) -> EventLogRead {
    let fx = Fixture::new();
    fx.write_file("omp-s-1", format!("{}\n", lines.join("\n")).as_bytes());
    ok(fx.log().read_all())
}

/// Each delivered line's spawn-run place, in physical line order.
fn places(read: &EventLogRead) -> Vec<SpawnRunPlace> {
    read.events.iter().map(|delivered| delivered.run).collect()
}

/// The physical lines in the order their order keys sort them.
fn sorted_lines(read: &EventLogRead) -> Vec<u64> {
    let mut keyed: Vec<(u64, u64, i64, u64)> =
        read.events.iter().map(DeliveredEvent::order_key).collect();
    keyed.sort_unstable();
    keyed.into_iter().map(|key| key.3).collect()
}

const fn place(head_line: u64, pid_offset: i64) -> SpawnRunPlace {
    SpawnRunPlace {
        head_line,
        pid_offset,
    }
}

#[test]
fn a_pid_is_written_only_when_present_and_read_back() {
    let fx = Fixture::new();
    let stamped = HookEventV1 {
        program: HarnessKind::Omp.wire_name().to_owned(),
        pid: Some(3_496_141),
        ..event("s-1", "tool_execution_start")
    };
    ok(fx.log().append(&stamped));
    let path = fx.log().event_file(
        HarnessKind::Omp.wire_name(),
        &SessionId::new("s-1".to_owned()),
    );
    let value: serde_json::Value = ok(serde_json::from_str(text_of(&path).trim_end()));
    assert_eq!(value["pid"], serde_json::json!(3_496_141));
    assert_eq!(events_of(&ok(fx.log().read_all())), vec![stamped]);

    // Without one, the key is absent: the line is byte-identical to one written before it.
    let fx = Fixture::new();
    ok(fx.log().append(&event("s-1", "Stop")));
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    assert!(!text_of(&path).contains("pid"), "{}", text_of(&path));
}

#[test]
fn a_line_without_a_pid_reads_none_and_a_wrong_typed_pid_skips_the_line() {
    let fx = Fixture::new();
    fx.write_file(
        "mixed",
        format!(
            "{GOOD_LINE}\n{}\n",
            r#"{"v":1,"program":"omp","session":"s-1","kind":"agent_end","cwd":"/w","pane":null,"at":1,"pid":"4242"}"#
        )
        .as_bytes(),
    );
    let read = ok(fx.log().read_all());
    assert_eq!(events_of(&read), vec![good_line_event()]);
    assert_eq!(read.events[0].event.pid, None);
    assert_eq!(read.skipped.len(), 1, "{:?}", read.skipped);
    assert_eq!(read.skipped[0].line, 2);
}

#[test]
fn consecutive_omp_lines_with_close_pids_form_one_run_ordered_by_pid() {
    let read = read_lines(&[
        omp_line(Some(100), 0),
        omp_line(Some(102), 0),
        omp_line(Some(101), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(1, 2), place(1, 1)]);
    assert_eq!(sorted_lines(&read), [1, 3, 2]);
}

#[test]
fn another_harness_between_two_omp_lines_breaks_the_run() {
    // Rule 1, failing alone: the opencode line carries a pid in range and the same `at`; it is
    // eligible but of another Harness, so it heads an opencode run, and the omp line after it
    // heads its own (a run never mixes Harnesses).
    let read = read_lines(&[
        omp_line(Some(100), 0),
        opencode_line(101, 0),
        omp_line(Some(99), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(3, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2, 3]);
}

#[test]
fn a_keyless_omp_line_between_two_stamped_ones_breaks_the_run() {
    // Rule 1, failing alone: an older reporter's line, or one whose start was slow.
    let read = read_lines(&[
        omp_line(Some(100), 0),
        omp_line(None, 0),
        omp_line(Some(99), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(3, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2, 3]);
}

#[test]
fn a_pid_step_of_1025_heads_a_new_run_and_1024_does_not() {
    // Rule 2, failing alone, both directions.
    for (first, second, continues) in [
        (100, 1_125, false),
        (1_125, 100, false),
        (100, 1_124, true),
        (1_124, 100, true),
        (100, 100, false),
    ] {
        let read = read_lines(&[omp_line(Some(first), 0), omp_line(Some(second), 0)]);
        let expected = if continues {
            place(1, i64::from(second) - i64::from(first))
        } else {
            place(2, 0)
        };
        assert_eq!(places(&read)[1], expected, "{first} then {second}");
    }
}

#[test]
fn a_line_1001_ms_from_the_runs_earliest_at_heads_a_new_run() {
    // Rule 3, failing alone.
    let read = read_lines(&[omp_line(Some(101), 0), omp_line(Some(100), 1_001)]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);
    let read = read_lines(&[omp_line(Some(101), 0), omp_line(Some(100), 1_000)]);
    assert_eq!(places(&read), [place(1, 0), place(1, -1)]);
}

#[test]
fn a_runs_span_counts_both_sides_of_its_first_at() {
    // 500, 0 and 1000 span exactly 1000 ms; a fourth at −1 ms would span 1001.
    let read = read_lines(&[
        omp_line(Some(100), 500),
        omp_line(Some(101), 0),
        omp_line(Some(102), 1_000),
        omp_line(Some(103), -1),
    ]);
    assert_eq!(
        places(&read),
        [place(1, 0), place(1, 1), place(1, 2), place(4, 0)]
    );
}

#[test]
fn an_ordinary_pid_wrap_is_a_new_run_never_a_reorder() {
    let read = read_lines(&[omp_line(Some(4_194_300), 0), omp_line(Some(310), 0)]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2]);
}

#[test]
fn a_pid_repeated_inside_a_run_is_ordered_by_its_line() {
    let read = read_lines(&[
        omp_line(Some(100), 0),
        omp_line(Some(101), 0),
        omp_line(Some(100), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(1, 1), place(1, 0)]);
    assert_eq!(sorted_lines(&read), [1, 3, 2]);
}

#[test]
fn two_omp_processes_of_one_session_interleaved_within_a_second_are_ordered_by_pid() {
    // Process A's reporters are 200 and 203, process B's 201 and 202: the kernel's fork order
    // is the order of all four, whoever spawned them.
    let read = read_lines(&[
        omp_line(Some(203), 900),
        omp_line(Some(201), 300),
        omp_line(Some(200), 0),
        omp_line(Some(202), 600),
    ]);
    assert_eq!(sorted_lines(&read), [3, 2, 4, 1]);
}

#[test]
fn a_run_split_across_incremental_reads_gets_the_same_keys_as_one_read_all() {
    // Splits everywhere, including right after an opencode line (it heads its own run, so the
    // tail is `Some`), right after a keyless omp line and right after a Claude line (the tail is
    // `None`), so the cursor's run tail must be exactly what a full read's is.
    let lines = [
        omp_line(Some(100), 0),
        omp_line(Some(103), 0),
        omp_line(Some(101), 0),
        opencode_line(102, 0),
        omp_line(Some(105), 0),
        omp_line(Some(104), 0),
        omp_line(None, 0),
        omp_line(Some(107), 0),
        omp_line(Some(106), 0),
        opencode_line(201, 0),
        opencode_line(200, 0),
        line("claude-code", Some(199), 0),
        omp_line(Some(300), 0),
        omp_line(Some(299), 0),
    ];
    let whole = read_lines(&lines);
    let whole_keys: Vec<_> = whole.events.iter().map(DeliveredEvent::order_key).collect();
    assert!(
        whole_keys.iter().any(|key| key.2 != 0),
        "the fixture holds a reorder: {whole_keys:?}"
    );

    for split in 0..=lines.len() {
        let fx = Fixture::new();
        let (head, tail) = lines.split_at(split);
        let path = fx.write_file("omp-s-1", terminated(head).as_bytes());
        let first = ok(fx.log().read_all());
        append_raw(&path, terminated(tail).as_bytes());
        let second = ok(fx.log().read_since(&first.cursor));
        let keys: Vec<_> = first
            .events
            .iter()
            .chain(&second.events)
            .map(DeliveredEvent::order_key)
            .collect();
        assert_eq!(keys, whole_keys, "split after line {split}");
    }
}

/// `lines`, each newline-terminated, as one file's bytes.
fn terminated(lines: &[String]) -> String {
    lines
        .iter()
        .flat_map(|line| [line.as_str(), "\n"])
        .collect()
}

#[test]
fn a_rotation_starts_a_new_run() {
    // The archive's last line and the live file's first are close in pid and `at`, but the tail
    // is per file: the live line heads its own run in its own generation.
    let fx = Fixture::new();
    ok(std::fs::write(
        fx.root().join("omp-s-1.jsonl.0"),
        format!("{}\n{}\n", omp_line(Some(100), 0), omp_line(Some(102), 0)),
    ));
    fx.write_file(
        "omp-s-1",
        format!("{}\n", omp_line(Some(101), 0)).as_bytes(),
    );
    let read = ok(fx.log().read_all());
    let keys: Vec<_> = read.events.iter().map(DeliveredEvent::order_key).collect();
    assert_eq!(keys, [(0, 1, 0, 1), (0, 1, 2, 2), (1, 1, 0, 1)]);
}

/// A file of `first`, then `separator` (a line that is no event — empty, unparseable, or not
/// UTF-8), then `last`, each newline-terminated.
fn with_separator(first: &str, separator: &[u8], last: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(first.as_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(separator);
    bytes.push(b'\n');
    bytes.extend_from_slice(last.as_bytes());
    bytes.push(b'\n');
    bytes
}

/// The lines a run may not span: they carry no event, so the omp or opencode line after one heads
/// its own run however close its pid and `at` are to the line before it (rule 1).
fn separators() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("an empty line", Vec::new()),
        ("an unparseable line", b"not json at all".to_vec()),
        (
            "a newer-version line",
            br#"{"v":2,"program":"omp","session":"s-1","kind":"agent_end","cwd":"/w","pane":null,"at":0,"pid":100}"#
                .to_vec(),
        ),
        ("a line that is not UTF-8", vec![0xff, 0xfe, b'{']),
    ]
}

#[test]
fn an_empty_or_skipped_line_between_two_omp_lines_breaks_the_run() {
    // Descending, close pids and one `at`: without the barrier line 3 would continue line 1's
    // run at offset −1 and sort before it.
    for (what, separator) in separators() {
        let bytes = with_separator(&omp_line(Some(101), 0), &separator, &omp_line(Some(100), 0));

        let fx = Fixture::new();
        fx.write_file("omp-s-1", &bytes);
        let whole = ok(fx.log().read_all());
        assert_eq!(places(&whole), [place(1, 0), place(3, 0)], "{what}");
        assert_eq!(sorted_lines(&whole), [1, 3], "{what}: physical order");

        // Split right after the separator: the cursor's tail must be cleared by it too.
        let fx = Fixture::new();
        let head_len = bytes.len() - omp_line(Some(100), 0).len() - 1;
        let path = fx.write_file("omp-s-1", &bytes[..head_len]);
        let first = ok(fx.log().read_all());
        append_raw(&path, &bytes[head_len..]);
        let second = ok(fx.log().read_since(&first.cursor));
        assert_eq!(places(&first), [place(1, 0)], "{what}");
        assert_eq!(
            places(&second),
            [place(3, 0)],
            "{what}: an incremental read split right after it"
        );
    }
}

#[test]
fn a_spawn_runs_keys_are_unchanged_by_the_rotation_that_archives_it() {
    // The rotation scenario's four components: one long omp run (pids alternating 1001, 1000,
    // one `at`) past the cap, read before and after the rename.
    let fx = Fixture::new();
    let mut text = String::new();
    let mut pid = 1_001;
    while text.len() as u64 <= EVENT_FILE_MAX_BYTES {
        text.push_str(&omp_line(Some(pid), 0));
        text.push('\n');
        pid = if pid == 1_001 { 1_000 } else { 1_001 };
    }
    fx.write_file("omp-s-1", text.as_bytes());
    let keys = |read: &EventLogRead| -> Vec<(u64, u64, i64, u64)> {
        read.events.iter().map(DeliveredEvent::order_key).collect()
    };
    let before = ok(fx.log().read_all());
    assert!(
        keys(&before).iter().any(|key| key.2 != 0),
        "the fixture holds a run"
    );

    assert_eq!(ok(fx.log().rotate()).len(), 1);
    let after = ok(fx.log().read_all());
    assert_eq!(keys(&before), keys(&after));
}

// ---------------------------------------------------------------------------------------------
// bugfix-2 slice 2 (ADR-0039's addendum): an opencode spawn run, and a run never mixes Harnesses.
// ---------------------------------------------------------------------------------------------

/// One line of `program` with `pid` when given.
fn line(program: &str, pid: Option<u32>, at: i64) -> String {
    let pid = pid.map_or_else(String::new, |pid| format!(r#","pid":{pid}"#));
    format!(
        r#"{{"v":1,"program":"{program}","session":"s-1","kind":"x","cwd":"/w","pane":null,"at":{at}{pid}}}"#
    )
}

fn keys(read: &EventLogRead) -> Vec<(u64, u64, i64, u64)> {
    read.events.iter().map(DeliveredEvent::order_key).collect()
}

#[test]
fn consecutive_opencode_lines_with_close_pids_form_one_run_ordered_by_pid() {
    let read = read_lines(&[
        opencode_line(100, 0),
        opencode_line(102, 0),
        opencode_line(101, 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(1, 2), place(1, 1)]);
    assert_eq!(sorted_lines(&read), [1, 3, 2]);
}

#[test]
fn the_live_inverted_attach_pair_is_ordered_by_pid() {
    // The live file (opencode 1.18.29, sessions anonymized): the levelled attach landed first
    // with the higher pid, the level-less identity second with the lower, at the same `at`; the
    // turn's idle 19.4 s later. Line order read the identity as newest; the pid order does not.
    let at = 1_792_480_000_000_i64;
    let read = read_lines(&[
        format!(
            r#"{{"v":1,"program":"opencode","session":"ses_a","kind":"agentlemancer.session.attached","cwd":"/w","pane":7,"at":{at},"level":"busy","pid":2754815}}"#
        ),
        format!(
            r#"{{"v":1,"program":"opencode","session":"ses_a","kind":"agentlemancer.session.attached","cwd":"/w","pane":7,"at":{at},"pid":2754814}}"#
        ),
        format!(
            r#"{{"v":1,"program":"opencode","session":"ses_a","kind":"session.idle","cwd":"/w","pane":7,"at":{},"pid":2770583}}"#,
            at + 19_400
        ),
    ]);
    assert_eq!(read.skipped, vec![]);
    assert_eq!(keys(&read), [(0, 1, 0, 1), (0, 1, -1, 2), (0, 3, 0, 3)]);
    assert_eq!(sorted_lines(&read), [2, 1, 3]);
}

#[test]
fn an_omp_and_an_opencode_line_never_share_a_run() {
    // Pids one apart, one `at`, both orders: each heads its own run.
    for (first, second) in [("omp", "opencode"), ("opencode", "omp")] {
        let read = read_lines(&[line(first, Some(101), 0), line(second, Some(100), 0)]);
        assert_eq!(
            places(&read),
            [place(1, 0), place(2, 0)],
            "{first} then {second}"
        );
    }
    // The following same-Harness line continues the right run: opencode's is reordered,
    // omp's untouched.
    let read = read_lines(&[
        line("omp", Some(100), 0),
        line("opencode", Some(201), 0),
        line("opencode", Some(200), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(2, -1)]);
    assert_eq!(sorted_lines(&read), [1, 3, 2]);
}

#[test]
fn a_claude_code_line_with_a_pid_never_heads_or_joins_a_run() {
    let read = read_lines(&[
        opencode_line(100, 0),
        line("claude-code", Some(101), 0),
        opencode_line(99, 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(3, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2, 3]);
    let read = read_lines(&[
        line("claude-code", Some(101), 0),
        line("claude-code", Some(100), 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2]);
}

#[test]
fn a_line_of_a_program_this_build_does_not_know_never_joins_a_run() {
    let read = read_lines(&[line("pi", Some(101), 0), line("pi", Some(100), 0)]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);
    let read = read_lines(&[
        opencode_line(101, 0),
        line("pi", Some(100), 0),
        opencode_line(99, 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(3, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2, 3]);
}

#[test]
fn opencode_runs_keep_the_same_three_guards() {
    // Rule 2: the pid step, both directions, a repeat and an ordinary wrap.
    for (first, second, continues) in [
        (100, 1_125, false),
        (1_125, 100, false),
        (100, 1_124, true),
        (1_124, 100, true),
        (100, 100, false),
        (4_194_300, 310, false),
    ] {
        let read = read_lines(&[opencode_line(first, 0), opencode_line(second, 0)]);
        let expected = if continues {
            place(1, i64::from(second) - i64::from(first))
        } else {
            place(2, 0)
        };
        assert_eq!(places(&read)[1], expected, "{first} then {second}");
    }
    // Rule 3: 1001 ms refuses, 1000 ms continues, and the span counts both sides of the first.
    let read = read_lines(&[opencode_line(101, 0), opencode_line(100, 1_001)]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);
    let read = read_lines(&[opencode_line(101, 0), opencode_line(100, 1_000)]);
    assert_eq!(places(&read), [place(1, 0), place(1, -1)]);
    let read = read_lines(&[
        opencode_line(100, 500),
        opencode_line(101, 0),
        opencode_line(102, 1_000),
        opencode_line(103, -1),
    ]);
    assert_eq!(
        places(&read),
        [place(1, 0), place(1, 1), place(1, 2), place(4, 0)]
    );
}

#[test]
fn a_keyless_opencode_line_between_two_stamped_ones_breaks_the_run() {
    let read = read_lines(&[
        opencode_line(100, 0),
        line("opencode", None, 0),
        opencode_line(99, 0),
    ]);
    assert_eq!(places(&read), [place(1, 0), place(2, 0), place(3, 0)]);
    assert_eq!(sorted_lines(&read), [1, 2, 3]);
}

#[test]
fn a_rotation_starts_a_new_opencode_run() {
    let fx = Fixture::new();
    ok(std::fs::write(
        fx.root().join("opencode-s-1.jsonl.0"),
        format!("{}\n{}\n", opencode_line(100, 0), opencode_line(102, 0)),
    ));
    fx.write_file(
        "opencode-s-1",
        format!("{}\n", opencode_line(101, 0)).as_bytes(),
    );
    let read = ok(fx.log().read_all());
    assert_eq!(keys(&read), [(0, 1, 0, 1), (0, 1, 2, 2), (1, 1, 0, 1)]);
}

#[test]
fn an_explicit_null_pid_reads_as_absent_and_a_written_pid_is_an_integer() {
    // The leniency `pane` has: `null` is honest absence, not a wrong type. Every other
    // non-integer still skips the line (`a_line_without_a_pid_reads_none_and_a_wrong_typed_pid_…`).
    let fx = Fixture::new();
    fx.write_file(
        "omp-s-1",
        format!(
            "{}\n{}\n",
            r#"{"v":1,"program":"omp","session":"s-1","kind":"agent_end","cwd":"/w","pane":null,"at":0,"pid":null}"#,
            omp_line(Some(100), 0),
        )
        .as_bytes(),
    );
    let read = ok(fx.log().read_all());
    assert_eq!(read.skipped, vec![]);
    let pids: Vec<Option<u32>> = read.events.iter().map(|d| d.event.pid).collect();
    assert_eq!(pids, [None, Some(100)]);
    // A null-pid line is no run member: the stamped line after it heads its own run.
    assert_eq!(places(&read), [place(1, 0), place(2, 0)]);

    let fx = Fixture::new();
    ok(fx.log().append(&HookEventV1 {
        pid: Some(7),
        ..event("s-1", "Stop")
    }));
    let path = fx
        .log()
        .event_file(&claude_code(), &SessionId::new("s-1".to_owned()));
    let value: serde_json::Value = ok(serde_json::from_str(text_of(&path).trim_end()));
    assert!(value["pid"].is_u64(), "written as an integer: {value}");
}

/// The three stamped omp lines the two re-read regressions start from: a run head (pid 101),
/// an opencode line that breaks the run, and a stamped omp line heading a new run (pid 102).
/// After reading them the cursor's run tail is line 3's run.
fn stamped_run_lines() -> [String; 3] {
    [
        omp_line(Some(101), 0),
        opencode_line(500, 0),
        omp_line(Some(102), 0),
    ]
}

fn order_keys(read: &EventLogRead) -> Vec<(u64, u64, i64, u64)> {
    read.events.iter().map(DeliveredEvent::order_key).collect()
}

#[test]
fn a_truncated_stamped_file_reread_from_the_start_keeps_its_first_lines_keys() {
    // A re-read from byte zero begins with no run: the cursor's tail belongs to the content the
    // offset was recorded against, not to whatever the file holds now. Line 1 (pid 101) is close
    // to the old tail's pid 102, so a retained tail would place it at (head 3, offset −1).
    let fx = Fixture::new();
    let lines = stamped_run_lines();
    let path = fx.write_file("omp-s-1", terminated(&lines).as_bytes());
    let first = ok(fx.log().read_all());
    let original = order_keys(&first);
    assert_eq!(original[0], (0, 1, 0, 1));

    ok(std::fs::write(&path, terminated(&lines[..1]).as_bytes()));
    let since = ok(fx.log().read_since(&first.cursor));
    let all = ok(fx.log().read_all());
    assert_eq!(
        order_keys(&since),
        [(0, 1, 0, 1)],
        "the shrunk file, re-read"
    );
    assert_eq!(order_keys(&since), order_keys(&all));
    assert_eq!(order_keys(&since), original[..1]);
}

#[test]
fn a_replaced_stamped_file_reread_from_the_start_keeps_its_lines_keys() {
    // The same name reused by a different inode, at the same length: identity, not size, forces
    // the re-read, and it must begin with no run either.
    let fx = Fixture::new();
    let lines = stamped_run_lines();
    let path = fx.write_file("omp-s-1", terminated(&lines).as_bytes());
    let first = ok(fx.log().read_all());
    let original = order_keys(&first);

    let replacement = path.with_extension("tmp");
    ok(std::fs::write(&replacement, terminated(&lines).as_bytes()));
    ok(std::fs::rename(&replacement, &path));
    let since = ok(fx.log().read_since(&first.cursor));
    let all = ok(fx.log().read_all());
    assert_eq!(
        order_keys(&since),
        original,
        "every line re-delivered at its own key"
    );
    assert_eq!(order_keys(&since), order_keys(&all));
}

/// Makes `path` unreadable (or readable again) for this process.
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    ok(std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(mode),
    ));
}

#[test]
fn an_unchanged_file_is_not_opened_again_and_a_file_with_an_unterminated_tail_is() {
    // Arc 21 G4: every gather reads the whole log, and opening each unchanged file every time
    // flooded a watcher of the event root with open/close events. A file at its consumed length
    // under its recorded identity is answered from the cursor without opening it: made unreadable
    // after the first read, it still reads — while a fresh read of it fails, the control that
    // proves the file really is unreadable to this process.
    let fx = Fixture::new();
    let path = fx.write_file("claude-code-s-1", format!("{GOOD_LINE}\n").as_bytes());
    let first = ok(fx.log().read_all());
    assert_eq!(kinds(&first), ["SessionStart"]);

    set_mode(&path, 0o000);
    let control = fx.log().read_all();
    let since = fx.log().read_since(&first.cursor);
    set_mode(&path, 0o600);
    assert!(
        matches!(control, Err(EventLogError::ReadFailed { .. })),
        "control: the file is unreadable to this process: {control:?}"
    );
    let since = ok(since);
    assert!(
        since.events.is_empty() && since.skipped.is_empty(),
        "nothing new: {since:?}"
    );
    assert_eq!(since.cursor, first.cursor, "the progress is kept as it was");

    // Growth after the skip is still read, from where the cursor stopped.
    append_raw(&path, format!("{GOOD_LINE_2}\n").as_bytes());
    let grown = ok(fx.log().read_since(&since.cursor));
    assert_eq!(kinds(&grown), ["Stop"]);

    // A write in flight leaves the file longer than its offset: it is opened every time, so the
    // line is delivered once it is terminated.
    append_raw(&path, br#"{"v":1,"#);
    let partial = ok(fx.log().read_since(&grown.cursor));
    assert!(partial.events.is_empty(), "a half line is not data");
    set_mode(&path, 0o000);
    let in_flight = fx.log().read_since(&partial.cursor);
    set_mode(&path, 0o600);
    assert!(
        matches!(in_flight, Err(EventLogError::ReadFailed { .. })),
        "a file with an unterminated tail is opened: {in_flight:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// Arc 21 slice 2, T9.5: the three optional T4 keys (ADR-0049's T4 exact-wire
// addendum). Lines are written raw — the way the reporter of this build writes them — and read
// through the public read path; the round trip is read, then append to a second root, then the
// bytes compared. Nothing here builds a `HookEventV1` by hand.
// ---------------------------------------------------------------------------------------------

/// A v1 `PostToolUse` line of Claude Code's with `extra` appended inside the object.
fn t4_line(extra: &str) -> String {
    format!(
        r#"{{"v":1,"program":"claude-code","session":"t4-session","kind":"PostToolUse","cwd":"/w/t4","pane":null,"at":1794095033002,"tool":"Bash"{extra}}}"#
    )
}

#[test]
fn t9_5_a_line_with_the_three_t4_keys_reads_and_appends_back_byte_identical() {
    let fx = Fixture::new();
    let long_id = format!("toolu_{}", "y".repeat(700));
    let line = t4_line(&format!(
        r#","tool_use_id":"{long_id}","duration_ms":20015,"agent_id":"af0d81e66219047c6""#
    ));
    fx.write_file("claude-code-t4-session", format!("{line}\n").as_bytes());
    let read = ok(fx.log().read_all());
    assert!(read.skipped.is_empty(), "a valid T4 line is read: {read:?}");
    let [delivered] = read.events.as_slice() else {
        panic!("one event: {read:?}");
    };
    let again = Fixture::new();
    ok(again.log().append(&delivered.event));
    let written = text_of(
        &again
            .log()
            .event_file("claude-code", &SessionId::new("t4-session".to_owned())),
    );
    assert_eq!(
        written.trim_end(),
        line,
        "the identities whole and the integer's digits exact, in the reviewed key order"
    );
}

#[test]
fn t9_5_a_valid_zero_round_trips_and_differs_from_an_absent_duration() {
    let fx = Fixture::new();
    let zero = t4_line(r#","tool_use_id":"toolu_0","duration_ms":0"#);
    let absent = t4_line(r#","tool_use_id":"toolu_1""#);
    fx.write_file(
        "claude-code-t4-session",
        format!("{zero}\n{absent}\n").as_bytes(),
    );
    let read = ok(fx.log().read_all());
    assert!(read.skipped.is_empty(), "{read:?}");
    let again = Fixture::new();
    for delivered in &read.events {
        ok(again.log().append(&delivered.event));
    }
    let written = text_of(
        &again
            .log()
            .event_file("claude-code", &SessionId::new("t4-session".to_owned())),
    );
    assert_eq!(written, format!("{zero}\n{absent}\n"));
}

#[test]
fn t9_5_null_t4_keys_are_absence_and_are_omitted_on_write() {
    let fx = Fixture::new();
    let line = t4_line(r#","tool_use_id":null,"duration_ms":null,"agent_id":null"#);
    fx.write_file("claude-code-t4-session", format!("{line}\n").as_bytes());
    let read = ok(fx.log().read_all());
    assert!(
        read.skipped.is_empty(),
        "null is absence, not malformed: {read:?}"
    );
    let again = Fixture::new();
    ok(again.log().append(&read.events[0].event));
    let written = text_of(
        &again
            .log()
            .event_file("claude-code", &SessionId::new("t4-session".to_owned())),
    );
    assert_eq!(written.trim_end(), t4_line(""));
}

#[test]
fn t9_5_a_wrong_typed_or_out_of_bounds_t4_key_is_a_skipped_line_never_a_guess() {
    // Strict typing of the known keys (the reviewed T4 wire contract): unknown-key tolerance
    // for older decoders does not relax it. Each case is its own file, so each is one skip.
    let cases = [
        r#","duration_ms":"20015""#,
        r#","duration_ms":20015.5"#,
        r#","duration_ms":-1"#,
        r#","duration_ms":2e4"#,
        r#","duration_ms":true"#,
        r#","duration_ms":{}"#,
        r#","duration_ms":18446744073709551616"#,
        r#","tool_use_id":42"#,
        r#","tool_use_id":["toolu"]"#,
        r#","agent_id":{"id":"a"}"#,
        r#","agent_id":7"#,
    ];
    for extra in cases {
        let fx = Fixture::new();
        fx.write_file(
            "claude-code-t4-session",
            format!("{}\n{}\n", t4_line(extra), t4_line("")).as_bytes(),
        );
        let read = ok(fx.log().read_all());
        assert_eq!(
            read.skipped.len(),
            1,
            "{extra}: the malformed line is skipped: {read:?}"
        );
        assert_eq!(read.skipped[0].line, 1, "{extra}");
        assert_eq!(
            read.events.len(),
            1,
            "{extra}: the good line beside it still reads"
        );
    }
}

#[test]
fn t9_5_an_old_line_without_the_t4_keys_reads_and_writes_as_before() {
    let fx = Fixture::new();
    let old = t4_line("");
    fx.write_file("claude-code-t4-session", format!("{old}\n").as_bytes());
    let read = ok(fx.log().read_all());
    assert!(read.skipped.is_empty(), "{read:?}");
    let again = Fixture::new();
    ok(again.log().append(&read.events[0].event));
    let written = text_of(
        &again
            .log()
            .event_file("claude-code", &SessionId::new("t4-session".to_owned())),
    );
    assert_eq!(
        written.trim_end(),
        old,
        "byte-identical to a line written before T4"
    );
}
