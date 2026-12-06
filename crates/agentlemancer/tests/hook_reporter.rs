//! The hook reporter, end to end: the real binary, a real stdin payload, a real event root.
//!
//! `docs/acceptance/hook-reporter.feature` is the specification, and it is about a *process*:
//! "the reporter exits 0 quickly", "the reporter always exits 0" for a malformed payload, a
//! missing data directory, an unwritable one, and an agentlemancer that has never run. None of that
//! can be checked by calling a function — the exit code is the contract, and only spawning the
//! built binary exercises it. So these tests spawn `CARGO_BIN_EXE_agentlemancer` exactly the way an
//! installed Integration does.
//!
//! Every test owns a temp directory and passes it with `--events-root`, so nothing here can
//! reach agentlemancer's real data dir, the developer's `~/.claude`, or a running `WezTerm`. Nothing
//! waits on time: a spawned process is waited *on*, which is waiting on state.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

/// The reporter's exit status and stderr, after it has fully finished.
struct Ran {
    /// The exit code, or `None` if it was killed by a signal (which would itself be a failure
    /// of the contract).
    code: Option<i32>,
    /// Everything it wrote to stderr — allowed, and often the honest report of what went wrong.
    stderr: String,
}

fn temp() -> TempDir {
    match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    }
}

/// The built binary as an installed hook runs it, with a **cleared** environment: `HOME`, every
/// `XDG_*`, `PI_CODING_AGENT_DIR`, the data and config dirs all name folders inside `sandbox`, so
/// nothing the operator's session exports — Claude Code's home, omp's agent root, agentlemancer's
/// data dir, `WEZTERM_PANE` — can reach a reporter these tests spawn. `PATH` names an empty folder.
fn binary(sandbox: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
    let bin = sandbox.join("bin");
    let _ = std::fs::create_dir_all(&bin);
    command
        .env_clear()
        .env("HOME", sandbox.join("home"))
        .env("XDG_CONFIG_HOME", sandbox.join("xdg-config"))
        .env("XDG_DATA_HOME", sandbox.join("xdg-data"))
        .env("XDG_CACHE_HOME", sandbox.join("xdg-cache"))
        .env("XDG_STATE_HOME", sandbox.join("xdg-state"))
        .env("PI_CODING_AGENT_DIR", sandbox.join("omp"))
        .env("AGENTLEMANCER_DATA_DIR", sandbox.join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", sandbox.join("config"))
        .env("PATH", bin);
    command
}

/// Spawns the built binary as an installed hook does, writes `payload` to its stdin, and waits.
fn run_hook(harness: &str, events_root: &Path, payload: &[u8]) -> Ran {
    let sandbox = temp();
    let mut child = match binary(sandbox.path())
        .arg("hook")
        .arg(harness)
        .arg("--events-root")
        .arg(events_root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => panic!("the reporter binary must be spawnable, got {error:?}"),
    };

    match child.stdin.take() {
        Some(mut stdin) => {
            // A closed pipe is one of the failures the reporter must survive, so a write error
            // here is not a test failure — the wait below is what this asserts on.
            let _ = stdin.write_all(payload);
        }
        None => panic!("a piped stdin must be available"),
    }

    match child.wait_with_output() {
        Ok(output) => Ran {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => panic!("waiting for the reporter must succeed, got {error:?}"),
    }
}

/// Spawns the built binary with `$WEZTERM_PANE` set, exactly as a pane's own agent would have it
/// in its environment, and waits.
fn run_hook_claiming_pane(events_root: &Path, pane: &str, payload: &[u8]) -> Ran {
    let sandbox = temp();
    let mut child = match binary(sandbox.path())
        .arg("hook")
        .arg("claude")
        .arg("--events-root")
        .arg(events_root)
        .env("WEZTERM_PANE", pane)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => panic!("the reporter binary must be spawnable, got {error:?}"),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload);
    }
    match child.wait_with_output() {
        Ok(output) => Ran {
            code: output.status.code(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => panic!("waiting for the reporter must succeed, got {error:?}"),
    }
}

/// Every line of every event file under `root`, in file order.
fn lines(root: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(root) {
        Ok(entries) => entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect(),
        // A root that was never created holds no lines — the honest answer for the failure
        // cases below, not a panic.
        Err(_) => return Vec::new(),
    };
    files.sort();
    files
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .flat_map(|content| content.lines().map(str::to_owned).collect::<Vec<String>>())
        .collect()
}

fn parsed(line: &str) -> serde_json::Value {
    match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => panic!("every appended line must be JSON, got {error} for {line:?}"),
    }
}

#[test]
fn a_claude_hook_appends_one_parseable_line_and_exits_zero() {
    let root = temp();
    let ran = run_hook(
        "claude",
        root.path(),
        br#"{"session_id":"abc-123","cwd":"/home/u/proj","hook_event_name":"Stop"}"#,
    );

    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    match lines(root.path()).as_slice() {
        [line] => {
            let event = parsed(line);
            assert_eq!(event["v"], 1);
            assert_eq!(event["program"], "claude-code");
            assert_eq!(event["session"], "abc-123");
            assert_eq!(event["kind"], "Stop", "the kind travels verbatim");
            assert_eq!(event["cwd"], "/home/u/proj");
            assert_eq!(event["pane"], serde_json::Value::Null);
            assert!(event["at"].is_i64(), "a wall-clock stamp: {event}");
        }
        other => panic!("exactly one line must be appended, got {other:?}"),
    }
}

#[test]
fn an_opencode_plugin_payload_appends_its_own_four_fields() {
    let root = temp();
    let ran = run_hook(
        "opencode",
        root.path(),
        br#"{"type":"permission.asked","session":"ses_9","directory":"/w","pane":"12"}"#,
    );

    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    match lines(root.path()).as_slice() {
        [line] => {
            let event = parsed(line);
            assert_eq!(event["program"], "opencode");
            assert_eq!(event["session"], "ses_9");
            assert_eq!(event["kind"], "permission.asked");
            assert_eq!(event["cwd"], "/w");
            // Corrected wave 24 (ADR-0002, 2026-08-10 addendum, "the controlling-terminal guard
            // inspected the wrong process"): the plugin's own `pane` field is
            // `process.env.WEZTERM_PANE` read *inside opencode itself* and forwarded by hand — a
            // different process's reading than this reporter's own environment, which is all the
            // controlling-terminal guard ever measures. It is trusted regardless of whether *this*
            // reporter process happens to have a controlling terminal, unlike `$WEZTERM_PANE` read
            // out of the reporter's own environment
            // (`a_pane_is_claimed_only_by_a_reporter_that_has_a_controlling_terminal`, below,
            // which is unchanged by this correction).
            assert_eq!(
                event["pane"], 12,
                "the payload's own pane claim survives whether or not this reporter process \
                 itself has a controlling terminal"
            );
        }
        other => panic!("exactly one line must be appended, got {other:?}"),
    }
}

/// Whether *this* process — and therefore the reporter it spawns, which inherits it — has a
/// controlling terminal.
///
/// The test's own, independent spelling of the question the reporter asks: a plain open of
/// `/dev/tty`, with no knowledge of how the reporter decided. Which answer comes back depends on
/// how the harness was launched (a developer's terminal: yes; a pipe-driven CI runner or an agent
/// session: no), so the assertion below is written against *this* answer rather than against a
/// hard-coded one.
fn harness_has_controlling_terminal() -> bool {
    std::fs::File::open("/dev/tty").is_ok()
}

#[test]
fn a_pane_is_claimed_only_by_a_reporter_that_has_a_controlling_terminal() {
    // FIX A end to end: `$WEZTERM_PANE` is inherited by every descendant of a pane's process,
    // including detached ones that occupy no pane at all, so the variable alone may not become a
    // claim. The wire format is unchanged either way — `pane` has been optional since v1.
    let root = temp();
    let ran = run_hook_claiming_pane(
        root.path(),
        "7",
        br#"{"session_id":"abc-123","cwd":"/home/u/proj","hook_event_name":"Stop"}"#,
    );

    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    match lines(root.path()).as_slice() {
        [line] => {
            let event = parsed(line);
            if harness_has_controlling_terminal() {
                assert_eq!(
                    event["pane"], 7,
                    "an attached reporter claims the pane exactly as it always did"
                );
            } else {
                assert_eq!(
                    event["pane"],
                    serde_json::Value::Null,
                    "a detached reporter's inherited $WEZTERM_PANE is not a claim it may make"
                );
            }
        }
        other => panic!("exactly one line must be appended, got {other:?}"),
    }
}

#[test]
fn a_malformed_payload_still_exits_zero_and_writes_no_line() {
    // hook-reporter.feature: "the stdin payload is malformed" → "it exits 0" → "the hosting
    // agent session is unaffected". Writing a partial or invented event would be worse than
    // writing none: the absence derives Unknown, a fabrication derives a lie.
    for payload in [
        &b""[..],
        b"not json at all",
        b"{",
        b"[1,2,3]",
        br#"{"cwd":"/p"}"#,
        b"\xff\xfe not utf-8",
    ] {
        let root = temp();
        let ran = run_hook("claude", root.path(), payload);

        assert_eq!(
            ran.code,
            Some(0),
            "payload {payload:?}, stderr: {}",
            ran.stderr
        );
        assert!(
            lines(root.path()).is_empty(),
            "nothing may be appended for {payload:?}"
        );
    }
}

#[test]
fn an_events_root_that_does_not_exist_yet_is_created() {
    // "agentlemancer has never been run": the reporter fires before any agentlemancer has made its data
    // dir, and must still record the event rather than wait for one.
    let parent = temp();
    let root = parent.path().join("never").join("created").join("events");
    let ran = run_hook(
        "claude",
        &root,
        br#"{"session_id":"s1","cwd":"/p","hook_event_name":"SessionStart"}"#,
    );

    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    assert_eq!(lines(&root).len(), 1, "the event must still be recorded");
}

#[test]
fn an_unwritable_events_root_still_exits_zero() {
    // "the data directory is unwritable". A file where the directory should be cannot be
    // created *or* written, and the reporter must notice, say so on stderr, and leave 0.
    let parent = temp();
    let blocked = parent.path().join("events");
    if let Err(error) = std::fs::write(&blocked, b"not a directory") {
        panic!("planting the blocking file must succeed, got {error:?}");
    }

    let ran = run_hook(
        "claude",
        &blocked,
        br#"{"session_id":"s1","cwd":"/p","hook_event_name":"Stop"}"#,
    );

    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    assert!(
        ran.stderr.contains("agentlemancer hook"),
        "a failure must be visible on stderr, got {:?}",
        ran.stderr
    );
}

#[test]
fn an_unparseable_command_line_still_exits_zero() {
    // The one-way door's harshest case: a hand-edited or far-future hook command line this
    // binary cannot parse at all. The contract is about the exit code, not about whether the
    // reporter managed to do anything.
    for arguments in [
        vec!["hook"],
        vec!["hook", "not-a-program"],
        vec!["hook", "claude", "--events-root"],
    ] {
        let sandbox = temp();
        let output = match binary(sandbox.path())
            .args(&arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(output) => output,
            Err(error) => panic!("the binary must be spawnable, got {error:?}"),
        };

        assert_eq!(
            output.status.code(),
            Some(0),
            "{arguments:?} must still exit 0, stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn concurrent_reporters_leave_every_line_intact() {
    // hook-reporter.feature: "several hooks fire at effectively the same time" → "every event
    // line in the file is intact and parseable". This is what the single O_APPEND write per
    // event buys, and it is only observable with real processes.
    const REPORTERS: usize = 8;

    let root = temp();
    let sandbox = temp();

    let running: Vec<_> = (0..REPORTERS)
        .map(|index| {
            let payload = format!(
                r#"{{"session_id":"shared","cwd":"/home/u/proj","hook_event_name":"Event{index}"}}"#
            );
            let mut child = match binary(sandbox.path())
                .arg("hook")
                .arg("claude")
                .arg("--events-root")
                .arg(root.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(child) => child,
                Err(error) => panic!("the reporter must be spawnable, got {error:?}"),
            };
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(payload.as_bytes());
            }
            child
        })
        .collect();

    // Waiting on the processes is waiting on state: every reporter has exited before anything
    // is asserted, so there is no sleep and no timeout anywhere.
    for mut child in running {
        match child.wait() {
            Ok(status) => assert_eq!(status.code(), Some(0)),
            Err(error) => panic!("waiting for a reporter must succeed, got {error:?}"),
        }
    }

    let written = lines(root.path());
    assert_eq!(
        written.len(),
        REPORTERS,
        "one line per reporter: {written:?}"
    );
    for line in &written {
        let event = parsed(line);
        assert_eq!(event["session"], "shared");
        assert!(
            event["kind"]
                .as_str()
                .is_some_and(|kind| kind.starts_with("Event")),
            "every line must be whole: {line:?}"
        );
    }
}

#[test]
fn the_usage_message_names_every_subcommand() {
    let sandbox = temp();
    let output = match binary(sandbox.path()).arg("--help").output() {
        Ok(output) => output,
        Err(error) => panic!("the binary must be spawnable, got {error:?}"),
    };

    assert_eq!(output.status.code(), Some(0));
    let usage = String::from_utf8_lossy(&output.stdout);
    for expected in [
        "agentlemancer [run]",
        "integration install",
        "hook",
        "--events-root",
    ] {
        assert!(
            usage.contains(expected),
            "{expected:?} missing from: {usage}"
        );
    }
}

#[test]
fn an_unknown_subcommand_is_a_usage_error_not_a_crash() {
    let sandbox = temp();
    let output = match binary(sandbox.path()).arg("summon").output() {
        Ok(output) => output,
        Err(error) => panic!("the binary must be spawnable, got {error:?}"),
    };

    assert_eq!(
        output.status.code(),
        Some(2),
        "a command line that could not be understood exits 2, never 0 and never a panic"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("summon"), "{stderr}");
    assert!(stderr.contains("USAGE"), "{stderr}");
}

/// The argv that used to panic before `main` ever reached the reporter's `catch_unwind`.
///
/// `std::env::args` panics on an argument that is not valid UTF-8, and it does so during the
/// very first statement of `main` — outside every guard the reporter installs. That was a live
/// counterexample to the one promise this binary cannot break, reproducible as exit 101, which
/// is why `main` reads `args_os` and converts lossily instead.
#[cfg(unix)]
fn invalid_utf8_argument() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt as _;

    std::ffi::OsString::from_vec(vec![b'-', b'-', 0xff, 0xfe, b'x'])
}

#[cfg(unix)]
#[test]
fn a_hook_invocation_with_a_non_utf8_argument_still_exits_zero() {
    let root = temp();
    let sandbox = temp();
    let output = match binary(sandbox.path())
        .arg("hook")
        .arg("claude")
        .arg("--events-root")
        .arg(root.path())
        .arg(invalid_utf8_argument())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(mut child) => {
            if let Some(mut stdin) = child.stdin.take() {
                let _ =
                    stdin.write_all(br#"{"session_id":"s1","cwd":"/p","hook_event_name":"Stop"}"#);
            }
            match child.wait_with_output() {
                Ok(output) => output,
                Err(error) => panic!("waiting for the reporter must succeed, got {error:?}"),
            }
        }
        Err(error) => panic!("the binary must be spawnable, got {error:?}"),
    };

    assert_eq!(
        output.status.code(),
        Some(0),
        "a byte string in argv must never move the exit code, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        lines(root.path()).len(),
        1,
        "an unrecognized extra argument is ignored, so the event is still recorded"
    );
}

#[cfg(unix)]
#[test]
fn a_non_hook_command_line_with_a_non_utf8_argument_is_a_usage_error_not_a_panic() {
    let sandbox = temp();
    let output = match binary(sandbox.path()).arg(invalid_utf8_argument()).output() {
        Ok(output) => output,
        Err(error) => panic!("the binary must be spawnable, got {error:?}"),
    };

    assert_eq!(
        output.status.code(),
        Some(2),
        "exit 2 is the usage answer; 101 would be the panic this test exists to forbid"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("USAGE"),
        "the lossy rendering must still reach a usage message: {stderr}"
    );
}

// ---- Arc 21 slice 2, T9.5: the T4 wire contract (ADR-0049's T4 exact-wire addendum) -------------

/// A Claude Code `PostToolUse` payload shaped as D1 O1 recorded 2.1.312's, with `extra` merged in
/// (constructed: the keys are D1's, the values this test's).
fn post_tool_use(extra: &str) -> Vec<u8> {
    format!(
        r#"{{"session_id":"t4-session","cwd":"/w/t4","hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{{"command":"sleep 5"}},"tool_response":{{"stdout":"secret output"}}{extra}}}"#
    )
    .into_bytes()
}

/// The one line a run appended, parsed.
fn the_line(root: &Path) -> serde_json::Value {
    match lines(root).as_slice() {
        [line] => parsed(line),
        other => panic!("exactly one line must be appended, got {other:?}"),
    }
}

#[test]
fn t9_5_the_three_t4_fields_travel_whole_as_received() {
    // D1 O2: every `duration_ms` token 2.1.312 sent is a non-negative JSON integer (Q19 → the
    // integer form). The identities are preserved whole: no cap, no re-spelling.
    let long_id = format!("toolu_{}", "x".repeat(600));
    let root = temp();
    let ran = run_hook(
        "claude",
        root.path(),
        &post_tool_use(&format!(
            r#","tool_use_id":"{long_id}","duration_ms":5013,"agent_id":"a392da5ef54eec36a","agent_type":"general-purpose""#
        )),
    );
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    let event = the_line(root.path());
    assert_eq!(event["tool_use_id"], serde_json::json!(long_id));
    assert_eq!(event["agent_id"], "a392da5ef54eec36a");
    let raw = lines(root.path()).remove(0);
    assert!(
        raw.contains(r#""duration_ms":5013"#),
        "the integer's own digits, never a float spelling: {raw}"
    );
    for forbidden in ["secret output", "sleep 5", "agent_type", "general-purpose"] {
        assert!(
            !raw.contains(forbidden),
            "no prompt, tool input, response or other payload key is forwarded: {raw}"
        );
    }
}

#[test]
fn t9_5_a_failure_payload_carries_its_identity_and_duration() {
    // D1 O1: `PostToolUseFailure` carries `tool_use_id` and `duration_ms` (no `agent_id` observed).
    let root = temp();
    let ran = run_hook(
        "claude",
        root.path(),
        br#"{"session_id":"t4-session","cwd":"/w/t4","hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_use_id":"toolu_fail","duration_ms":7,"error":"Exit code 1","is_interrupt":false}"#,
    );
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    let event = the_line(root.path());
    assert_eq!(event["kind"], "PostToolUseFailure");
    assert_eq!(event["tool_use_id"], "toolu_fail");
    assert_eq!(event["duration_ms"], 7);
    assert!(event.get("agent_id").is_none(), "{event}");
}

#[test]
fn t9_5_a_valid_zero_is_kept_and_absent_or_null_is_omitted() {
    // D1 O2: AskUserQuestion's `duration_ms` was 0 — a valid zero differs from a missing one.
    let zero = temp();
    let ran = run_hook(
        "claude",
        zero.path(),
        &post_tool_use(r#","tool_use_id":"toolu_0","duration_ms":0"#),
    );
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    assert_eq!(the_line(zero.path())["duration_ms"], 0);

    for extra in [
        "",
        r#","tool_use_id":null,"duration_ms":null,"agent_id":null"#,
    ] {
        let root = temp();
        let ran = run_hook("claude", root.path(), &post_tool_use(extra));
        assert_eq!(ran.code, Some(0), "{extra}: stderr: {}", ran.stderr);
        let raw = lines(root.path()).remove(0);
        for key in ["tool_use_id", "duration_ms", "agent_id"] {
            assert!(
                !raw.contains(key),
                "absent and null are absence, omitted on write ({extra:?}): {raw}"
            );
        }
    }
}

#[test]
fn t9_5_a_malformed_t4_field_refuses_the_payload_and_still_exits_zero() {
    // The integer form (Q19, D1 O2): a non-number, a fraction, a negative, an exponent or an
    // overflow is a malformed payload — refused whole, never truncated, clamped or zeroed — and a
    // wrong-typed identity likewise. The reporter stays exit-0 with nothing appended.
    for extra in [
        r#","duration_ms":"5013""#,
        r#","duration_ms":5013.5"#,
        r#","duration_ms":-1"#,
        r#","duration_ms":1e3"#,
        r#","duration_ms":true"#,
        r#","duration_ms":{}"#,
        r#","duration_ms":[]"#,
        // 2^64: one past the integer form's `u64` bound.
        r#","duration_ms":18446744073709551616"#,
        r#","tool_use_id":17"#,
        r#","tool_use_id":{"id":"x"}"#,
        r#","agent_id":false"#,
        r#","agent_id":["a"]"#,
    ] {
        let root = temp();
        let ran = run_hook("claude", root.path(), &post_tool_use(extra));
        assert_eq!(ran.code, Some(0), "{extra}: stderr: {}", ran.stderr);
        assert!(
            lines(root.path()).is_empty(),
            "a malformed T4 field refuses the payload: {extra}"
        );
    }
}

#[test]
fn t9_5_the_t4_fields_are_claude_codes_only() {
    // An opencode plugin payload carries none of them: the door is Claude Code's reporter's.
    let root = temp();
    let ran = run_hook(
        "opencode",
        root.path(),
        br#"{"type":"session.idle","session":"ses_9","directory":"/w","pane":"12","tool_use_id":"x","duration_ms":3,"agent_id":"y"}"#,
    );
    assert_eq!(ran.code, Some(0), "stderr: {}", ran.stderr);
    let raw = lines(root.path()).remove(0);
    for key in ["tool_use_id", "duration_ms", "agent_id"] {
        assert!(!raw.contains(key), "{raw}");
    }
}
