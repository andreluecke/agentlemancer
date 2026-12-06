//! Arc 18 slice 0 (`ADR-0038` C4, R14): `gentle doctor`'s niri probe against a stand-in `niri`.
//!
//! Hermetic, as `github_cli.rs` is: every `NiriCli` here runs a stand-in executable written into
//! the test's own `TempDir`, in an exact environment — `NIRI_SOCKET` naming a path inside that
//! `TempDir` and `PATH` naming the stand-in's directory and `/usr/bin:/bin`. Never the real niri,
//! never the real socket. The stand-in appends its argv to a log, dumps its environment, and
//! answers from files the scenario wrote. The one timeout case blocks it on a FIFO nobody writes,
//! with the bound at 100 ms; no test sleeps.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_system::niri::{NiriCli, NiriWindowsError, WindowMarks};
use tempfile::TempDir;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// A stand-in `niri` in its own temp dir.
struct StandIn {
    dir: TempDir,
}

impl StandIn {
    fn new() -> Self {
        let dir = ok(TempDir::new(), "a temp dir");
        let root = dir.path();
        ok(std::fs::create_dir_all(root.join("bin")), "bin");
        let script = format!(
            "#!/bin/sh\n\
             dir='{root}'\n\
             printf '%s\\0' \"$@\" >> \"$dir/argv.log\"\n\
             printf '\\036' >> \"$dir/argv.log\"\n\
             env > \"$dir/env.txt\"\n\
             if [ -p \"$dir/fifo\" ]; then read -r _ < \"$dir/fifo\"; fi\n\
             cat \"$dir/stdout\"\n\
             cat \"$dir/stderr\" >&2\n\
             exit \"$(cat \"$dir/exit\")\"\n",
            root = root.display()
        );
        // Written by `agentlemancer_testkit`'s one writer, so no fork can make its exec fail
        // with `ETXTBSY`.
        let program = root.join("bin/niri");
        ok(
            agentlemancer_testkit::write_executable(&program, &script),
            "the stand-in",
        );
        let stand_in = Self { dir };
        stand_in.answers("[]", "", 0);
        stand_in
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn answers(&self, stdout: &str, stderr: &str, exit: i32) {
        ok(std::fs::write(self.root().join("stdout"), stdout), "stdout");
        ok(std::fs::write(self.root().join("stderr"), stderr), "stderr");
        ok(
            std::fs::write(self.root().join("exit"), exit.to_string()),
            "exit",
        );
    }

    fn socket(&self) -> PathBuf {
        self.root().join("niri.sock")
    }

    fn env(&self) -> Vec<(OsString, OsString)> {
        vec![
            (
                OsString::from("NIRI_SOCKET"),
                self.socket().into_os_string(),
            ),
            (
                OsString::from("PATH"),
                OsString::from(format!(
                    "{}:/usr/bin:/bin",
                    self.root().join("bin").display()
                )),
            ),
        ]
    }

    /// The bare name, resolved through the exact environment's `PATH` — production's spelling.
    fn cli_with(&self, timeout: Duration) -> NiriCli {
        NiriCli::new(PathBuf::from("niri"), timeout, self.env())
    }

    fn ask(&self) -> Result<WindowMarks, NiriWindowsError> {
        self.cli_with(Duration::from_secs(10)).window_marks()
    }

    fn calls(&self) -> Vec<Vec<String>> {
        let log = std::fs::read(self.root().join("argv.log")).unwrap_or_default();
        log.split(|byte| *byte == 0x1e)
            .filter(|record| !record.is_empty())
            .map(|record| {
                record
                    .split(|byte| *byte == 0)
                    .filter(|arg| !arg.is_empty())
                    .map(|arg| String::from_utf8_lossy(arg).into_owned())
                    .collect()
            })
            .collect()
    }

    fn child_env(&self) -> String {
        ok(
            std::fs::read_to_string(self.root().join("env.txt")),
            "the stand-in's environment dump",
        )
    }
}

const MARKED_AND_UNMARKED: &str = r#"[
  {"id": 5, "title": "zsh ·w1", "pid": 4242, "app_id": "org.wezfurlong.wezterm", "workspace_id": 1},
  {"id": 7, "title": "SECRET-TITLE ·w13", "pid": 4242, "app_id": "org.wezfurlong.wezterm", "workspace_id": 1},
  {"id": 8, "title": "~", "pid": 4242, "app_id": "org.wezfurlong.wezterm", "workspace_id": 2},
  {"id": 9, "title": "Mozilla Firefox ·w2", "pid": 77, "app_id": "firefox", "workspace_id": 2}
]"#;

const NONE_MARKED: &str = r#"[
  {"id": 5, "title": "~", "pid": 4242, "app_id": "org.wezfurlong.wezterm"},
  {"id": 8, "title": "~", "pid": 4242, "app_id": "org.wezfurlong.wezterm"}
]"#;

#[test]
fn marked_and_unmarked_wezterm_windows_are_counted_from_one_read_only_call() {
    let stand_in = StandIn::new();
    stand_in.answers(MARKED_AND_UNMARKED, "", 0);

    assert_eq!(
        stand_in.ask(),
        Ok(WindowMarks {
            wezterm_windows: 3,
            marked: 2
        })
    );
    assert_eq!(
        stand_in.calls(),
        vec![vec![
            "msg".to_owned(),
            "--json".to_owned(),
            "windows".to_owned()
        ]],
        "exactly one call, the window list, nothing that acts"
    );
}

#[test]
fn the_child_sees_the_socket_and_path_and_nothing_else_of_ours() {
    let stand_in = StandIn::new();
    let _ = stand_in.ask();

    let env = stand_in.child_env();
    let names: Vec<&str> = env
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .collect();
    assert!(
        env.contains(&format!("NIRI_SOCKET={}", stand_in.socket().display())),
        "{env}"
    );
    assert!(names.contains(&"PATH"), "{env}");
    // `sh` itself adds `PWD`, and some shells `SHLVL` and `_`; nothing else may be there.
    for name in names {
        assert!(
            ["NIRI_SOCKET", "PATH", "PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
            "{name} leaked into niri's environment:\n{env}"
        );
    }
}

#[test]
fn none_marked_is_zero_of_the_wezterm_windows() {
    let stand_in = StandIn::new();
    stand_in.answers(NONE_MARKED, "", 0);

    assert_eq!(
        stand_in.ask(),
        Ok(WindowMarks {
            wezterm_windows: 2,
            marked: 0
        })
    );
}

#[test]
fn garbage_is_not_understood_and_never_echoed() {
    let stand_in = StandIn::new();
    stand_in.answers("SECRET-TITLE \u{1b}]0;pwned\u{7}", "", 0);

    let error = match stand_in.ask() {
        Ok(marks) => panic!("garbage must not count windows, got {marks:?}"),
        Err(error) => error,
    };
    assert_eq!(
        error,
        NiriWindowsError::NotUnderstood {
            found: "no JSON (a syntax error)".to_owned()
        }
    );
    assert!(!error.to_string().contains("SECRET"), "{error}");
}

/// The answers that once read as "none of 0" and "none of 1" `WezTerm` windows: a present field of
/// the wrong type is a malformed answer, never a count.
#[test]
fn a_wrong_typed_app_id_or_title_is_not_understood_and_never_echoed() {
    for (stdout, found) in [
        (
            r#"[{"app_id":17,"title":"SECRET-TITLE ·w3"}]"#,
            "a number where a window's app_id belongs",
        ),
        (
            r#"[{"app_id":"org.wezfurlong.wezterm","title":17}]"#,
            "a number where a window's title belongs",
        ),
    ] {
        let stand_in = StandIn::new();
        stand_in.answers(stdout, "", 0);

        let error = match stand_in.ask() {
            Ok(marks) => {
                panic!("{stdout}: a malformed answer must not count windows, got {marks:?}")
            }
            Err(error) => error,
        };
        assert_eq!(
            error,
            NiriWindowsError::NotUnderstood {
                found: found.to_owned()
            },
            "{stdout}"
        );
        assert!(!error.to_string().contains("SECRET"), "{error}");
    }
}

#[test]
fn a_nonzero_exit_keeps_only_its_first_stderr_line_minted_inert() {
    let stand_in = StandIn::new();
    stand_in.answers(
        MARKED_AND_UNMARKED,
        "\nError: error connecting to \u{1b}[31mthe socket\nsecond line\n",
        1,
    );

    let error = match stand_in.ask() {
        Ok(marks) => panic!("a failed call must not count windows, got {marks:?}"),
        Err(error) => error,
    };
    let words = error.to_string();
    assert!(
        words.starts_with("niri exited 1: Error: error connecting to "),
        "{words}"
    );
    assert!(
        !words.contains('\u{1b}'),
        "an active ESC survived: {words:?}"
    );
    assert!(words.contains("<U+001B>"), "{words:?}");
    assert!(!words.contains("second line"), "{words}");
    assert!(!words.contains("SECRET"), "stdout is never kept: {words}");
}

#[test]
fn a_missing_binary_is_not_installed() {
    let dir = ok(TempDir::new(), "a temp dir");
    let empty = dir.path().join("empty-bin");
    ok(std::fs::create_dir_all(&empty), "an empty PATH entry");
    let cli = NiriCli::new(
        PathBuf::from("niri"),
        Duration::from_secs(10),
        vec![
            (
                OsString::from("NIRI_SOCKET"),
                dir.path().join("niri.sock").into_os_string(),
            ),
            (OsString::from("PATH"), empty.into_os_string()),
        ],
    );

    let answer = cli.window_marks();
    assert_eq!(answer, Err(NiriWindowsError::NotInstalled));
    assert_eq!(
        NiriWindowsError::NotInstalled.to_string(),
        "niri was not found on PATH"
    );
}

#[test]
fn a_hung_niri_is_killed_at_the_bound() {
    let stand_in = StandIn::new();
    let fifo = stand_in.root().join("fifo");
    let made = ok(
        Command::new("mkfifo")
            .arg(&fifo)
            .env_clear()
            .envs(stand_in.env())
            .status(),
        "running mkfifo",
    );
    assert!(made.success(), "mkfifo");

    let answer = stand_in.cli_with(Duration::from_millis(100)).window_marks();
    assert_eq!(
        answer,
        Err(NiriWindowsError::TimedOut { after_millis: 100 })
    );
}
