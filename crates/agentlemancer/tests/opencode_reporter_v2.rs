//! Arc 14, criterion 23 — the reporter honours the hook door for the v2 opencode plugin's
//! payloads (`ADR-0002`, `ADR-0006` addendum; Q12 seq 2).
//!
//! Drives the built `agentlemancer hook opencode` with stdin payloads into a temp events root and reads
//! the persisted line back through the real `agentlemancer-event-log` reader, then folds it with the
//! core's own `transition_with_detail`. Hermetic: `WEZTERM_PANE` removed, nothing outside a temp
//! dir.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agentlemancer_core::events_fold::{EventDetail, HookEventKind, HydratedLevel, TransitionKind};
use tempfile::TempDir;

fn temp() -> TempDir {
    match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    }
}

fn run_hook(events_root: &Path, payload: &[u8]) -> Option<i32> {
    let mut child = match Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
        .args(["hook", "opencode", "--events-root"])
        .arg(events_root)
        .env_remove("WEZTERM_PANE")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => panic!("the reporter binary must be spawnable, got {error:?}"),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload);
    }
    match child.wait() {
        Ok(status) => status.code(),
        Err(error) => panic!("waiting for the reporter must succeed, got {error:?}"),
    }
}

fn lines(root: &Path) -> Vec<serde_json::Value> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(root) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>())
        .map(|line| match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => panic!("every line must be JSON: {error} in {line:?}"),
        })
        .collect()
}

/// Reports one payload and returns the one persisted line.
fn reported(payload: &str) -> serde_json::Value {
    let root = temp();
    let events = root.path().join("events");
    assert_eq!(run_hook(&events, payload.as_bytes()), Some(0), "{payload}");
    match lines(&events).as_slice() {
        [line] => line.clone(),
        other => panic!("exactly one line for {payload}, got {other:?}"),
    }
}

/// What the fold makes of one persisted line, its details included.
fn folded(line: &serde_json::Value) -> Option<TransitionKind> {
    HookEventKind::from_wire(line["kind"].as_str().unwrap_or_default()).transition_with_detail(
        EventDetail {
            note: line["note"].as_str(),
            tool: line["tool"].as_str(),
            aborted: line["aborted"] == serde_json::json!(true),
            level: line["level"].as_str(),
        },
    )
}

fn payload(kind: &str, extra: &str) -> String {
    format!(r#"{{"type":"{kind}","session":"ses_9","directory":"/w","pane":"7"{extra}}}"#)
}

#[test]
fn every_new_spelling_persists_verbatim_and_folds_to_its_meaning() {
    for (kind, expected) in [
        ("session.status", TransitionKind::TurnWorking),
        ("permission.replied", TransitionKind::TurnWorking),
        ("question.asked", TransitionKind::AttentionRequested),
        ("question.replied", TransitionKind::TurnWorking),
        ("question.rejected", TransitionKind::TurnWorking),
        ("session.error", TransitionKind::TurnErrored),
    ] {
        let line = reported(&payload(kind, ""));
        assert_eq!(line["kind"], kind);
        assert_eq!(line["program"], "opencode");
        assert_eq!(folded(&line), Some(expected), "{kind}");
    }
}

#[test]
fn the_v1_spellings_keep_their_meanings() {
    for (kind, expected) in [
        ("permission.asked", Some(TransitionKind::AttentionRequested)),
        ("session.idle", Some(TransitionKind::Finished)),
        (
            "agentlemancer.session.attached",
            Some(TransitionKind::Started),
        ),
    ] {
        let line = reported(&payload(kind, ""));
        assert_eq!(folded(&line), expected, "{kind}");
        assert!(
            line.get("aborted").is_none() && line.get("level").is_none(),
            "{line}"
        );
    }
}

#[test]
fn an_abort_is_recorded_as_event_detail_only_for_a_literal_true() {
    let line = reported(&payload("session.error", r#","aborted":true"#));
    assert_eq!(line["aborted"], serde_json::json!(true));
    assert_eq!(folded(&line), Some(TransitionKind::TurnErrored));
    for garbage in [
        r#","aborted":false"#,
        r#","aborted":"true""#,
        r#","aborted":1"#,
        r#","aborted":null"#,
    ] {
        let line = reported(&payload("session.error", garbage));
        assert!(line.get("aborted").is_none(), "{garbage}: {line}");
        assert_eq!(
            folded(&line),
            Some(TransitionKind::TurnErrored),
            "{garbage}"
        );
    }
}

#[test]
fn an_exact_attach_level_adds_the_hydrated_claim_and_any_other_keeps_the_v1_meaning() {
    for (level, expected) in [
        ("busy", HydratedLevel::Busy),
        ("waiting", HydratedLevel::Waiting),
        ("idle", HydratedLevel::Idle),
    ] {
        let line = reported(&payload(
            "agentlemancer.session.attached",
            &format!(r#","level":"{level}""#),
        ));
        assert_eq!(line["level"], level);
        assert_eq!(
            folded(&line),
            Some(TransitionKind::LevelHydrated(expected)),
            "{level}"
        );
    }
    for other in ["streaming", "BUSY", ""] {
        let line = reported(&payload(
            "agentlemancer.session.attached",
            &format!(r#","level":"{other}""#),
        ));
        assert_eq!(folded(&line), Some(TransitionKind::Started), "{other:?}");
    }
}

#[test]
fn an_unknown_field_is_processed_normally_ignored_and_not_persisted() {
    let line = reported(&payload(
        "session.status",
        r#","mood":"cheerful","nested":{"x":1}"#,
    ));
    assert_eq!(line["kind"], "session.status");
    assert!(
        line.get("mood").is_none() && line.get("nested").is_none(),
        "{line}"
    );
}

#[test]
fn an_unknown_kind_spelling_is_persisted_and_bears_no_transition() {
    let line = reported(&payload("session.compacted", ""));
    assert_eq!(line["kind"], "session.compacted");
    assert_eq!(folded(&line), None);
}

#[test]
fn a_missing_session_garbage_or_an_oversized_id_is_dropped_and_still_exits_zero() {
    let long = "s".repeat(300);
    for bad in [
        r#"{"type":"session.status","directory":"/w"}"#.to_owned(),
        "not json at all".to_owned(),
        format!(r#"{{"type":"session.status","session":"{long}","directory":"/w"}}"#),
        String::new(),
    ] {
        let root = temp();
        let events = root.path().join("events");
        assert_eq!(run_hook(&events, bad.as_bytes()), Some(0), "{bad}");
        assert!(lines(&events).is_empty(), "{bad}");
    }
}

#[test]
fn nothing_is_ever_written_outside_the_events_root() {
    let root = temp();
    let events = root.path().join("events");
    assert_eq!(
        run_hook(
            &events,
            payload("session.error", r#","aborted":true,"level":"busy""#).as_bytes()
        ),
        Some(0)
    );
    let top: Vec<PathBuf> = match std::fs::read_dir(root.path()) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(error) => panic!("temp root: {error}"),
    };
    assert_eq!(top, [events]);
}
