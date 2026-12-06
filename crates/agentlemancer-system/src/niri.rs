//! The read-only niri window-list probe `gentle doctor` runs (`ADR-0038` C4, Arc 18, R14).
//!
//! One call, `niri msg --json windows`, only when agentlemancer's own environment names a niri socket
//! ([`NIRI_SOCKET_VAR`]). Read-only: it asks the compositor for its window list and changes
//! nothing. Time-bounded through this crate's `run_with_timeout`, which kills the process group at the
//! bound. The child runs in an explicit environment — the socket and `PATH`, nothing else — so
//! nothing else of agentlemancer's environment can change what niri does.
//!
//! The answer is reduced to two counts and never kept whole: how many windows are `WezTerm`'s and
//! how many of those carry agentlemancer's title marker ([`TITLE_MARK`] followed by a window id). No
//! title leaves this module, and no count says a raise works — the request handler runs in
//! `WezTerm`'s environment, which this probe cannot see (step0-r3 F-3).

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::InertText;
use serde_json::Value;

use crate::bridge::TITLE_MARK;
use crate::run_with_timeout;

/// The program [`NiriCli::for_socket`] runs, found through the child's `PATH`.
pub const NIRI_BIN: &str = "niri";

/// The variable naming niri's IPC socket: set by niri in every session it starts, and the one
/// condition under which `gentle doctor` asks niri anything and install mentions the niri form.
pub const NIRI_SOCKET_VAR: &str = "NIRI_SOCKET";

/// The argv after the program: the window list, as JSON. Read-only.
pub const WINDOWS_ARGV: [&str; 3] = ["msg", "--json", "windows"];

/// The bound on one call, in milliseconds: niri answers in a few milliseconds when it answers at
/// all, so a few seconds is only ever reached by a hung compositor.
pub const NIRI_CALL_TIMEOUT_MILLIS: u64 = 3_000;

/// The app id substring, compared case-insensitively, that makes a window `WezTerm`'s
/// (`org.wezfurlong.wezterm`).
const WEZTERM_APP_ID: &str = "wezterm";

/// [`NIRI_SOCKET_VAR`] in this process's environment, when it is set and non-empty — the gate
/// install's niri instructions and doctor's `raise:` row share. Production only: a test passes
/// the value it means instead of reading the real one.
#[must_use]
pub fn niri_socket_from_environment() -> Option<OsString> {
    std::env::var_os(NIRI_SOCKET_VAR).filter(|socket| !socket.is_empty())
}

/// What niri's window list said about `WezTerm`'s windows: two counts, never a title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowMarks {
    /// Windows whose app id contains `wezterm`, compared case-insensitively.
    pub wezterm_windows: usize,
    /// Those of them whose title ends with [`TITLE_MARK`] followed by one or more ASCII digits.
    pub marked: usize,
}

/// Why the window list could not be read. Every foreign byte in it was minted inert where the
/// value was made (`ADR-0026`), so its `Display` is safe to interpolate into prose as it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NiriWindowsError {
    /// The spawn found no such program.
    #[error("niri was not found on PATH")]
    NotInstalled,
    /// The spawn failed for another reason, or polling the child failed.
    #[error("niri could not be run: {}", reason.as_str())]
    Spawn {
        /// The operating system's own words, minted inert.
        reason: InertText,
    },
    /// It did not finish within the bound; its process group was killed.
    #[error("niri did not answer within {after_millis} ms")]
    TimedOut {
        /// The bound, in milliseconds.
        after_millis: u64,
    },
    /// It exited non-zero, or was ended by a signal.
    #[error("niri {}{}", exit_words(*exit), stderr_words(stderr))]
    Exited {
        /// Its exit code; `None` when a signal ended it.
        exit: Option<i32>,
        /// The first non-empty line of its stderr, minted inert; empty when it printed none.
        stderr: InertText,
    },
    /// It exited 0, but its stdout was not a JSON array of window objects.
    #[error("expected a JSON array of windows, found {found}")]
    NotUnderstood {
        /// What was found, in this module's words — never the bytes themselves.
        found: String,
    },
}

/// The exit half of [`NiriWindowsError::Exited`]'s words.
fn exit_words(exit: Option<i32>) -> String {
    match exit {
        Some(code) => format!("exited {code}"),
        None => "was ended by a signal".to_owned(),
    }
}

/// The stderr half of [`NiriWindowsError::Exited`]'s words: nothing when it printed nothing.
fn stderr_words(stderr: &InertText) -> String {
    if stderr.as_str().is_empty() {
        String::new()
    } else {
        format!(": {}", stderr.as_str())
    }
}

/// The user's `niri`, asked for its window list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NiriCli {
    program: PathBuf,
    timeout: Duration,
    env: Vec<(OsString, OsString)>,
}

impl NiriCli {
    /// Production: `niri` resolved through `PATH`, in an environment of exactly `socket` as
    /// [`NIRI_SOCKET_VAR`] and this process's `PATH` (when it has one), bounded by
    /// [`NIRI_CALL_TIMEOUT_MILLIS`].
    #[must_use]
    pub fn for_socket(socket: OsString) -> Self {
        Self::new(
            PathBuf::from(NIRI_BIN),
            Duration::from_millis(NIRI_CALL_TIMEOUT_MILLIS),
            child_env(socket, std::env::var_os("PATH")),
        )
    }

    /// Exactly this program, bound and environment — nothing inherited (tests: a stand-in on a
    /// temporary `PATH`).
    #[must_use]
    pub fn new(program: PathBuf, timeout: Duration, env: Vec<(OsString, OsString)>) -> Self {
        Self {
            program,
            timeout,
            env,
        }
    }

    /// One `<program> msg --json windows`, reduced to [`WindowMarks`].
    ///
    /// # Errors
    ///
    /// Spawn "not found" → [`NiriWindowsError::NotInstalled`]; another spawn or poll failure →
    /// [`NiriWindowsError::Spawn`]; the bound → [`NiriWindowsError::TimedOut`] (the process
    /// group is killed); a non-zero exit or a signal → [`NiriWindowsError::Exited`]; stdout that
    /// is not a JSON array of objects → [`NiriWindowsError::NotUnderstood`].
    pub fn window_marks(&self) -> Result<WindowMarks, NiriWindowsError> {
        let mut command = Command::new(&self.program);
        command.env_clear();
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        command.args(WINDOWS_ARGV);
        match run_with_timeout(&mut command, self.timeout) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                Err(NiriWindowsError::NotInstalled)
            }
            Err(error) => Err(NiriWindowsError::Spawn {
                reason: InertText::from_untrusted(&error.to_string()),
            }),
            Ok(None) => Err(NiriWindowsError::TimedOut {
                after_millis: u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX),
            }),
            Ok(Some(output)) if output.status.success() => parse_window_marks(&output.stdout),
            Ok(Some(output)) => Err(NiriWindowsError::Exited {
                exit: output.status.code(),
                stderr: InertText::from_untrusted(
                    String::from_utf8_lossy(&output.stderr)
                        .lines()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                        .unwrap_or_default(),
                ),
            }),
        }
    }
}

/// The child environment [`NiriCli::for_socket`] runs with: the socket, then `path` when there is
/// one. Nothing else of agentlemancer's environment reaches niri.
#[must_use]
pub fn child_env(socket: OsString, path: Option<OsString>) -> Vec<(OsString, OsString)> {
    let mut env = vec![(OsString::from(NIRI_SOCKET_VAR), socket)];
    if let Some(path) = path {
        env.push((OsString::from("PATH"), path));
    }
    env
}

/// `niri msg --json windows`'s stdout, reduced to [`WindowMarks`].
///
/// A window is `WezTerm`'s when its `app_id` is a string containing `wezterm` in any case; it is
/// marked when its `title` is a string ending with [`TITLE_MARK`] and one or more ASCII digits.
/// A missing or `null` `app_id` or `title` is simply not `WezTerm`'s or not marked — niri omits
/// neither, but a window without one is a window, not a malformed answer.
///
/// # Errors
///
/// [`NiriWindowsError::NotUnderstood`] when the bytes are not JSON, not an array, or hold an
/// entry that is not an object, or a window whose `app_id` or `title` is present but neither a
/// string nor `null`. The error names the shape found, never a byte of it.
pub fn parse_window_marks(stdout: &[u8]) -> Result<WindowMarks, NiriWindowsError> {
    let value: Value =
        serde_json::from_slice(stdout).map_err(|error| NiriWindowsError::NotUnderstood {
            found: format!("no JSON ({})", json_failure_words(&error)),
        })?;
    let Value::Array(windows) = value else {
        return Err(NiriWindowsError::NotUnderstood {
            found: format!("{} at the top level", kind(&value)),
        });
    };
    let mut marks = WindowMarks {
        wezterm_windows: 0,
        marked: 0,
    };
    for window in &windows {
        let Value::Object(fields) = window else {
            return Err(NiriWindowsError::NotUnderstood {
                found: format!("{} where a window belongs", kind(window)),
            });
        };
        let app_id = string_field(fields, "app_id")?;
        let title = string_field(fields, "title")?;
        let is_wezterm =
            app_id.is_some_and(|app_id| app_id.to_ascii_lowercase().contains(WEZTERM_APP_ID));
        if !is_wezterm {
            continue;
        }
        marks.wezterm_windows += 1;
        if title.is_some_and(is_marked) {
            marks.marked += 1;
        }
    }
    Ok(marks)
}

/// A window's `name` field: `None` when missing or `null`.
///
/// # Errors
///
/// [`NiriWindowsError::NotUnderstood`] naming the kind of a value that is neither a string nor
/// `null`, never the value.
fn string_field<'a>(
    fields: &'a serde_json::Map<String, Value>,
    name: &str,
) -> Result<Option<&'a str>, NiriWindowsError> {
    match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(NiriWindowsError::NotUnderstood {
            found: format!("{} where a window's {name} belongs", kind(other)),
        }),
    }
}

/// Whether `title` ends with [`TITLE_MARK`] followed by one or more ASCII digits.
fn is_marked(title: &str) -> bool {
    title
        .rsplit_once(TITLE_MARK)
        .is_some_and(|(_, id)| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// A JSON value's kind, in words.
fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// A `serde_json` failure's class, in words that hold none of the input.
fn json_failure_words(error: &serde_json::Error) -> &'static str {
    match error.classify() {
        serde_json::error::Category::Io => "an I/O failure",
        serde_json::error::Category::Syntax => "a syntax error",
        serde_json::error::Category::Data => "a data error",
        serde_json::error::Category::Eof => "the input ended early",
    }
}

#[cfg(test)]
mod tests {
    use super::{NiriWindowsError, WindowMarks, child_env, is_marked, parse_window_marks};
    use std::ffi::OsString;

    fn marks(wezterm_windows: usize, marked: usize) -> WindowMarks {
        WindowMarks {
            wezterm_windows,
            marked,
        }
    }

    #[test]
    fn wezterm_windows_are_counted_by_app_id_and_marked_ones_by_title_suffix() {
        let stdout = br#"[
          {"id": 5, "title": "zsh \u00b7w1", "pid": 9, "app_id": "org.wezfurlong.wezterm"},
          {"id": 7, "title": "[2/2] vim \u00b7w13", "pid": 9, "app_id": "org.WezFurlong.WezTerm"},
          {"id": 8, "title": "~", "pid": 9, "app_id": "org.wezfurlong.wezterm"},
          {"id": 9, "title": "zsh \u00b7w", "pid": 9, "app_id": "org.wezfurlong.wezterm"},
          {"id": 10, "title": "zsh \u00b7w3a", "pid": 9, "app_id": "org.wezfurlong.wezterm"},
          {"id": 11, "title": null, "pid": 9, "app_id": "org.wezfurlong.wezterm"},
          {"id": 12, "title": "firefox \u00b7w4", "pid": 3, "app_id": "firefox"},
          {"id": 13, "title": "no app id \u00b7w4", "pid": 3, "app_id": null},
          {"id": 14, "title": "missing fields"}
        ]"#;
        assert_eq!(parse_window_marks(stdout), Ok(marks(6, 2)));
    }

    #[test]
    fn an_empty_list_is_zero_of_zero() {
        assert_eq!(parse_window_marks(b"[]"), Ok(marks(0, 0)));
    }

    #[test]
    fn a_marker_needs_one_or_more_ascii_digits_at_the_very_end() {
        assert!(is_marked("zsh ·w1"));
        assert!(is_marked("a ·w2 ·w30"));
        assert!(!is_marked("zsh ·w"));
        assert!(!is_marked("zsh ·w1 "));
        assert!(!is_marked("zsh ·w١"));
        assert!(!is_marked("zsh w1"));
    }

    #[test]
    fn shapes_other_than_an_array_of_objects_are_named_never_echoed() {
        for (stdout, found) in [
            (
                &b"not json at all SECRET-TITLE"[..],
                "no JSON (a syntax error)",
            ),
            (
                &b"[{\"title\": \"SECRET-TITLE\""[..],
                "no JSON (the input ended early)",
            ),
            (
                &b"{\"title\": \"SECRET-TITLE\"}"[..],
                "an object at the top level",
            ),
            (
                &b"[\"SECRET-TITLE\"]"[..],
                "a string where a window belongs",
            ),
        ] {
            let error = parse_window_marks(stdout);
            assert_eq!(
                error,
                Err(NiriWindowsError::NotUnderstood {
                    found: found.to_owned()
                }),
                "{stdout:?}"
            );
            if let Err(error) = error {
                assert!(!error.to_string().contains("SECRET"), "{error}");
            }
        }
    }

    #[test]
    fn a_wrong_typed_app_id_or_title_is_not_understood_never_echoed() {
        for (stdout, found) in [
            (
                &br#"[{"app_id": 17, "title": "SECRET-TITLE \u00b7w3"}]"#[..],
                "a number where a window's app_id belongs",
            ),
            (
                &br#"[{"app_id": "org.wezfurlong.wezterm", "title": 17}]"#[..],
                "a number where a window's title belongs",
            ),
            (
                &br#"[{"app_id": ["SECRET-APP"], "title": "zsh \u00b7w3"}]"#[..],
                "an array where a window's app_id belongs",
            ),
            (
                &br#"[{"app_id": "firefox", "title": {"SECRET": true}}]"#[..],
                "an object where a window's title belongs",
            ),
            (
                &br#"[{"app_id": "org.wezfurlong.wezterm", "title": "zsh \u00b7w3"},
                      {"app_id": false}]"#[..],
                "a boolean where a window's app_id belongs",
            ),
        ] {
            let error = parse_window_marks(stdout);
            assert_eq!(
                error,
                Err(NiriWindowsError::NotUnderstood {
                    found: found.to_owned()
                }),
                "{stdout:?}"
            );
            if let Err(error) = error {
                assert!(!error.to_string().contains("SECRET"), "{error}");
            }
        }
    }

    #[test]
    fn the_child_environment_is_the_socket_and_path_only() {
        assert_eq!(
            child_env(
                OsString::from("/run/niri.sock"),
                Some(OsString::from("/bin"))
            ),
            vec![
                (
                    OsString::from("NIRI_SOCKET"),
                    OsString::from("/run/niri.sock")
                ),
                (OsString::from("PATH"), OsString::from("/bin")),
            ]
        );
        assert_eq!(
            child_env(OsString::from("/run/niri.sock"), None),
            vec![(
                OsString::from("NIRI_SOCKET"),
                OsString::from("/run/niri.sock")
            )]
        );
    }
}
