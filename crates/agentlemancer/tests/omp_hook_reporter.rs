//! Arc 13, criteria 9 and 12 ("the fold maps it to `AttentionRequested`"): the reporter the
//! generated omp extension spawns — the built `agentlemancer hook omp` — turns the extension's payload
//! into one event-log line whose `tool` is the payload's `toolName` on `tool_execution_start`,
//! so `HookEventKind::OmpToolExecutionStart` folds an `ask` to `AttentionRequested` from the
//! file, not only from a test's hand-made detail.
//!
//! Hermetic: a temp events root, and the reporter started with a cleared environment whose
//! `HOME`, XDG dirs and `PI_CODING_AGENT_DIR` sit inside a temp dir of its own — no `WEZTERM_PANE`,
//! no omp, no agent root.
//!
//! bugfix-1 slice 2 (ADR-0039 decision 2): a real run stamps `at` between the moments the test
//! spawned the reporter and read its line, and `pid`, when present, is the spawned child's own; a
//! reporter whose start is delayed past 1 s writes no `pid`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agentlemancer_core::events_fold::{EventDetail, HookEventKind, TransitionKind};
use tempfile::TempDir;

fn temp() -> TempDir {
    match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    }
}

/// What one real reporter run observed around it.
struct Observed {
    /// The child's exit code.
    code: Option<i32>,
    /// The child's process id, as the kernel gave it at spawn.
    child: u32,
    /// The wall clock just before the spawn, in milliseconds since the epoch.
    spawned_at: i64,
}

/// The wall clock in milliseconds since the epoch, as the reporter's `at` is.
fn wall_millis() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(since) => i64::try_from(since.as_millis()).unwrap_or(i64::MAX),
        Err(error) => panic!("the test clock must be after the epoch: {error:?}"),
    }
}

/// `program args…` with `payload` on stdin, in a cleared environment whose `HOME`, XDG dirs and
/// `PI_CODING_AGENT_DIR` all sit inside a temp dir of its own (the reporter must never see the
/// real ones), waited to its exit.
fn run_reporter(program: &Path, args: &[&std::ffi::OsStr], payload: &[u8]) -> Observed {
    let environment = temp();
    let home = environment.path();
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_RUNTIME_DIR", home.join("run"))
        .env("PI_CODING_AGENT_DIR", home.join(".omp/agent"))
        // Only for `/bin/sh`'s own `sleep` in the delayed-start oracle; the reporter reads none.
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let spawned_at = wall_millis();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => panic!("the reporter must be spawnable, got {error:?}"),
    };
    let id = child.id();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload);
    }
    match child.wait() {
        Ok(status) => Observed {
            code: status.code(),
            child: id,
            spawned_at,
        },
        Err(error) => panic!("waiting for the reporter must succeed, got {error:?}"),
    }
}

fn agentlemancer() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_agentlemancer"))
}

fn run_hook(events_root: &Path, payload: &[u8]) -> Option<i32> {
    run_reporter(
        agentlemancer(),
        &[
            "hook".as_ref(),
            "omp".as_ref(),
            "--events-root".as_ref(),
            events_root.as_os_str(),
        ],
        payload,
    )
    .code
}

const TOOL_START: &[u8] = br#"{"type":"tool_execution_start","session":"01a108c8-1111-4aaa-8bbb-cccccccccccc","directory":"/w","toolName":"read"}"#;

#[test]
fn a_real_run_stamps_at_between_spawn_and_read_and_its_own_pid_when_present() {
    let root = temp();
    let observed = run_reporter(
        agentlemancer(),
        &[
            "hook".as_ref(),
            "omp".as_ref(),
            "--events-root".as_ref(),
            root.path().as_os_str(),
        ],
        TOOL_START,
    );
    assert_eq!(observed.code, Some(0));
    let line = only_line(root.path());
    let read_at = wall_millis();
    let at = line["at"].as_i64().unwrap_or(i64::MIN);
    assert!(
        (observed.spawned_at..=read_at).contains(&at),
        "at {at} must lie between the spawn {} and the read {read_at}",
        observed.spawned_at
    );
    // A slow start legitimately omits it (the reporter's pure tests make a permanent omission
    // fail); when present it is the child's own pid, never another process's.
    if let Some(pid) = line.get("pid") {
        assert_eq!(pid, &serde_json::json!(observed.child), "{line}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_reporter_started_more_than_a_second_before_it_runs_writes_no_pid() {
    // `exec` keeps the process — and its kernel start stamp — so the reporter's own bound sees
    // the 1.5 s the shell slept before it.
    let root = temp();
    let observed = run_reporter(
        Path::new("/bin/sh"),
        &[
            "-c".as_ref(),
            r#"sleep 1.5; exec "$0" hook omp --events-root "$1""#.as_ref(),
            agentlemancer().as_os_str(),
            root.path().as_os_str(),
        ],
        TOOL_START,
    );
    assert_eq!(observed.code, Some(0));
    let line = only_line(root.path());
    assert_eq!(
        line["kind"], "tool_execution_start",
        "the record is still written"
    );
    assert!(
        line.get("pid").is_none(),
        "a delayed start earns no pid: {line}"
    );
}

fn only_line(root: &Path) -> serde_json::Value {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(root) {
        Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(error) => panic!("the events root must exist after a report: {error:?}"),
    };
    files.sort();
    let lines: Vec<String> = files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    match lines.as_slice() {
        [line] => match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => panic!("the line must be JSON: {error} in {line:?}"),
        },
        other => panic!("exactly one line must be appended, got {other:?}"),
    }
}

fn folded(line: &serde_json::Value) -> Option<TransitionKind> {
    HookEventKind::from_wire(line["kind"].as_str().unwrap_or_default()).transition_with_detail(
        EventDetail {
            note: None,
            tool: line["tool"].as_str(),
            aborted: false,
            level: None,
        },
    )
}

#[test]
fn an_omp_ask_payload_is_recorded_with_its_tool_and_folds_to_attention() {
    let root = temp();
    let code = run_hook(
        root.path(),
        br#"{"type":"tool_execution_start","session":"01a108c8-1111-4aaa-8bbb-cccccccccccc","directory":"/w","pane":"12","toolName":"ask"}"#,
    );
    assert_eq!(code, Some(0));
    let line = only_line(root.path());
    assert_eq!(line["program"], "omp");
    assert_eq!(line["session"], "01a108c8-1111-4aaa-8bbb-cccccccccccc");
    assert_eq!(line["kind"], "tool_execution_start");
    assert_eq!(line["cwd"], "/w");
    assert_eq!(line["pane"], 12);
    assert_eq!(line["tool"], "ask");
    assert_eq!(folded(&line), Some(TransitionKind::AttentionRequested));
}

#[test]
fn an_omp_non_ask_tool_start_is_recorded_and_folds_to_no_attention() {
    let root = temp();
    let code = run_hook(
        root.path(),
        br#"{"type":"tool_execution_start","session":"01a108c8-1111-4aaa-8bbb-cccccccccccc","directory":"/w","toolName":"read"}"#,
    );
    assert_eq!(code, Some(0));
    let line = only_line(root.path());
    assert_eq!(line["kind"], "tool_execution_start");
    assert_ne!(folded(&line), Some(TransitionKind::AttentionRequested));
}

#[test]
fn an_omp_branch_payload_folds_to_started() {
    let root = temp();
    let code = run_hook(
        root.path(),
        br#"{"type":"session_branch","session":"01a108ce-3333-4aaa-8bbb-000000000000","directory":"/w"}"#,
    );
    assert_eq!(code, Some(0));
    let line = only_line(root.path());
    assert_eq!(line["session"], "01a108ce-3333-4aaa-8bbb-000000000000");
    assert_eq!(folded(&line), Some(TransitionKind::Started));
}

// ---- Arc 14, criterion 43: the abort field honours the door ------------------------------------------

fn agent_end(extra: &str) -> Vec<u8> {
    format!(
        r#"{{"type":"agent_end","session":"01a108c8-1111-4aaa-8bbb-cccccccccccc","directory":"/w","pane":"12"{extra}}}"#
    )
    .into_bytes()
}

/// Reads the events root back through the real event-log reader and folds it with the core.
fn reloaded_fold(root: &Path) -> Option<TransitionKind> {
    let log = match agentlemancer_event_log::EventLog::open(root.to_path_buf()) {
        Ok(log) => log,
        Err(error) => panic!("the events root must open: {error:?}"),
    };
    let read = match log.read_all() {
        Ok(read) => read,
        Err(error) => panic!("the events root must be readable: {error:?}"),
    };
    assert_eq!(
        read.skipped,
        vec![],
        "a stamped line is never a skipped line"
    );
    let mut fold = agentlemancer_core::events_fold::FoldedEvents::new();
    for (line, delivered) in read.events.into_iter().enumerate() {
        let event = delivered.event;
        fold.absorb(agentlemancer_core::events_fold::HookEvent {
            harness: agentlemancer_core::events_fold::HookHarness::Known(
                agentlemancer_core::domain::HarnessKind::Omp,
            ),
            session: event.session,
            kind: HookEventKind::from_wire(&event.kind),
            cwd: event.cwd,
            pane: event.pane,
            at: event.at,
            position: agentlemancer_core::events_fold::DeliveryIndex::new(
                u64::try_from(line).unwrap_or(0) + 1,
            ),
            note: event.note,
            tool: event.tool,
            aborted: event.aborted == Some(true),
            level: event.level,
        });
    }
    fold.sessions()
        .next()
        .and_then(|(_, session)| session.last_transition().map(|transition| transition.kind))
}

#[test]
fn a_literal_true_aborted_is_persisted_add_only_and_reloads_to_turn_errored() {
    let root = temp();
    assert_eq!(
        run_hook(root.path(), &agent_end(r#","aborted":true"#)),
        Some(0)
    );
    let line = only_line(root.path());
    assert_eq!(line["kind"], "agent_end");
    assert_eq!(line["aborted"], serde_json::json!(true));
    assert_eq!(
        reloaded_fold(root.path()),
        Some(TransitionKind::TurnErrored)
    );
}

#[test]
fn absent_false_or_garbage_aborted_reads_as_not_aborted() {
    for extra in [
        "",
        r#","aborted":false"#,
        r#","aborted":"true""#,
        r#","aborted":1"#,
        r#","aborted":{}"#,
    ] {
        let root = temp();
        assert_eq!(run_hook(root.path(), &agent_end(extra)), Some(0), "{extra}");
        let line = only_line(root.path());
        assert!(line.get("aborted").is_none(), "{extra}: {line}");
        assert_eq!(
            reloaded_fold(root.path()),
            Some(TransitionKind::Finished),
            "{extra}"
        );
    }
}

#[test]
fn aborted_is_read_only_on_an_omp_agent_end() {
    let root = temp();
    let payload = br#"{"type":"agent_start","session":"01a108c8-1111-4aaa-8bbb-cccccccccccc","directory":"/w","aborted":true}"#;
    assert_eq!(run_hook(root.path(), payload), Some(0));
    let line = only_line(root.path());
    assert!(line.get("aborted").is_none(), "{line}");
}
