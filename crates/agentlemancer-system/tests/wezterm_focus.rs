//! Arc 14, criterion 15 — `wezterm cli list-clients` is parsed honestly (`ADR-0029`, Q6 seq 2).
//!
//! Driven through the real `WeztermCli` adapter against a stand-in `wezterm` executable in a temp
//! dir that answers `list-clients` with a recorded listing shape — never the running `WezTerm`. A
//! headless mux lists no client (measured `[]`). The call bound's own test, which needs a
//! short-bounded adapter, is `a_call_that_outlives_its_bound_is_a_timeout_error` in
//! `src/wezterm.rs`.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::PaneId;
use agentlemancer_core::ports::{FocusReading, Mux, MuxError};
use agentlemancer_system::wezterm::WeztermCli;
use tempfile::TempDir;

/// A `wezterm` that records its argv to `argv.txt` and prints `stdout`, written by
/// `agentlemancer_testkit`'s one writer, so no fork can make its exec fail with `ETXTBSY`.
fn stand_in(dir: &Path, stdout: &str) -> PathBuf {
    let listing = dir.join("listing.json");
    if let Err(error) = std::fs::write(&listing, stdout) {
        panic!("writing the listing: {error}");
    }
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{argv}'\ncat '{listing}'\n",
        argv = dir.join("argv.txt").display(),
        listing = listing.display(),
    );
    let bin = dir.join("wezterm");
    if let Err(error) = agentlemancer_testkit::write_executable(&bin, &script) {
        panic!("writing the stand-in: {error}");
    }
    bin
}

fn focus_of(stdout: &str) -> (Result<FocusReading, MuxError>, Vec<String>) {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("temp dir: {error}"),
    };
    let reading = WeztermCli::at(stand_in(dir.path(), stdout)).focus();
    let argv = std::fs::read_to_string(dir.path().join("argv.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    (reading, argv)
}

/// One GUI client as `list-clients --format json` serializes it, in the measured field shape.
fn client(focused: &str, idle_secs: u64) -> String {
    format!(
        r#"{{"username":"u","hostname":"h","pid":4242,"connection_elapsed":{{"secs":120,"nanos":0}},"idle_time":{{"secs":{idle_secs},"nanos":0}},"workspace":"default","focused_pane_id":{focused}}}"#
    )
}

#[test]
fn one_gui_client_naming_a_focused_pane_is_known() {
    let (reading, argv) = focus_of(&format!("[{}]", client("12", 3)));
    assert_eq!(reading.ok(), Some(FocusReading::Known(PaneId::new(12))));
    assert_eq!(
        argv,
        ["cli", "--no-auto-start", "list-clients", "--format", "json"],
        "one list-clients call, through the shared argv constructor"
    );
}

#[test]
fn a_headless_mux_listing_no_client_is_no_clients() {
    let (reading, _) = focus_of("[]\n");
    assert_eq!(reading.ok(), Some(FocusReading::NoClients));
}

#[test]
fn clients_with_no_non_null_focused_pane_are_no_focus_field() {
    let no_key = r#"[{"username":"u","hostname":"h","pid":1,"workspace":"default"}]"#;
    let (reading, _) = focus_of(no_key);
    assert_eq!(reading.ok(), Some(FocusReading::NoFocusField));
    let (reading, _) = focus_of(&format!("[{}]", client("null", 0)));
    assert_eq!(reading.ok(), Some(FocusReading::NoFocusField));
}

#[test]
fn several_clients_naming_distinct_panes_are_ambiguous_and_none_is_picked() {
    let (reading, _) = focus_of(&format!("[{},{}]", client("3", 0), client("9", 500)));
    assert_eq!(reading.ok(), Some(FocusReading::Ambiguous));
}

#[test]
fn several_clients_naming_the_same_pane_are_that_pane() {
    let (reading, _) = focus_of(&format!("[{},{}]", client("3", 0), client("3", 9)));
    assert_eq!(reading.ok(), Some(FocusReading::Known(PaneId::new(3))));
}

#[test]
fn idle_time_never_decides_anything() {
    // A client idle for a day still names its pane; idle_time is not a discriminator (A-Q21).
    let (reading, _) = focus_of(&format!("[{}]", client("5", 86_400)));
    assert_eq!(reading.ok(), Some(FocusReading::Known(PaneId::new(5))));
}

#[test]
fn unparsable_output_is_a_typed_mux_error() {
    for garbage in [
        "not json",
        "{}",
        r#"[{"focused_pane_id":"twelve"}]"#,
        "[1, 2]",
    ] {
        let (reading, _) = focus_of(garbage);
        assert!(
            matches!(reading, Err(MuxError::Unparseable { .. })),
            "{garbage}: {reading:?}"
        );
    }
}

#[test]
fn the_pane_listing_reads_which_pane_its_tab_is_zoomed_on() {
    // A3's zoom clause reads `PaneObservation::is_zoomed` from the same `cli list` JSON.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("temp dir: {error}"),
    };
    let listing = r#"[
  {"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default", "title": "zsh", "is_active": false, "is_zoomed": false, "tty_name": "/dev/pts/1", "cwd": "file:///w/proj"},
  {"pane_id": 2, "tab_id": 1, "window_id": 0, "workspace": "default", "title": "zsh", "is_active": true, "is_zoomed": true, "tty_name": "/dev/pts/2", "cwd": "file:///w/proj"}
]"#;
    let panes = match WeztermCli::at(stand_in(dir.path(), listing)).list_panes() {
        Ok(panes) => panes,
        Err(error) => panic!("the listing parses: {error}"),
    };
    let zoomed: Vec<(u64, bool)> = panes
        .iter()
        .map(|pane| (pane.pane.as_u64(), pane.is_zoomed))
        .collect();
    assert_eq!(zoomed, [(1, false), (2, true)]);
}
