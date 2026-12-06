//! Arc 14, criteria 14, 17 and 25 — `gentle doctor` on the attention arc: the engine and focus
//! sections, the installed-Integration currency rows, and never a byte read off a pane.
//!
//! Hermetic: every root (`HOME`, `XDG_CONFIG_HOME`, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR`,
//! `AGENTLEMANCER_CONFIG_DIR`) is a temp dir, and `wezterm` on `PATH` is a stand-in that answers
//! `list`, `list-clients` and `get-text` from fixtures seeded with a canary.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use agentlemancer_core::rules::PaneSurface;
use tempfile::TempDir;

fn must<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

const CANARY: &str = "CANARY-a14-7f3a";

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

struct Desk {
    home: TempDir,
}

/// A live Claude Session's pane title on this desk: Claude 2.1.288's resting `✳ ` prefix
/// (as measured live) around the canary.
fn claude_title() -> String {
    format!("✳ {CANARY} title")
}

/// The session id of live Claude Card `n` (1-based); it lives in pane `n` on `/dev/pts/9n`.
fn claude_session(n: usize) -> String {
    format!("0000000{n}-1111-4aaa-8bbb-cccccccccccc")
}

fn wall_millis() -> i64 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
        Err(error) => panic!("the clock is before the epoch: {error}"),
    }
}

impl Desk {
    /// A temp desk whose `wezterm` lists one pane titled and showing the canary, and whose
    /// `list-clients` prints `clients`. No agent runs on it.
    fn new(clients: &str) -> Self {
        Self::build(
            clients,
            0,
            &format!("{CANARY} on screen\n──────\n❯ \n──────\n"),
        )
    }

    /// [`Self::new`] with `live` Busy Claude Cards, one per pane: each has a Catalog transcript,
    /// a fresh `SessionStart` + `UserPromptSubmit` naming its pane in the event log (the v1 wire
    /// shape, written as the reporter writes it), and a `claude` process on its pane's tty —
    /// answered by a `ps` stand-in in the `ps -t <tty> -o …` shapes the production adapter asks
    /// for. Every pane shows `screen` under [`claude_title`].
    fn with_live_claude(clients: &str, live: usize, screen: &str) -> Self {
        Self::build(clients, live, screen)
    }

    fn build(clients: &str, live: usize, screen: &str) -> Self {
        let home = must(TempDir::new(), "temp home");
        let desk = Self { home };
        let bin = desk.bin();
        must(fs::create_dir_all(&bin), "bin");
        if let Some(real) = which("git") {
            let _ = std::os::unix::fs::symlink(real, bin.join("git"));
        }
        if live == 0 {
            if let Some(real) = which("ps") {
                let _ = std::os::unix::fs::symlink(real, bin.join("ps"));
            }
        } else {
            let ps = "#!/bin/sh\nif [ \"$1\" = \"-A\" ]; then exit 0; fi\ntty=\"$2\"\nn=${tty##*/pts/}\ncase \"$4\" in\n  pid=,ucomm=,args=) printf '%s claude claude\\n' $((40000 + n)) ;;\n  pid=,ucomm=) printf '%s claude\\n' $((40000 + n)) ;;\nesac\n";
            must(
                agentlemancer_testkit::write_executable(&bin.join("ps"), ps),
                "ps stand-in",
            );
        }
        let fixtures = desk.root().join("wezterm-fixtures");
        must(fs::create_dir_all(&fixtures), "fixtures");
        let panes = live.max(1);
        let title = claude_title();
        let list: Vec<String> = (1..=panes)
            .map(|n| {
                format!(
                    r#"{{"window_id":0,"tab_id":1,"pane_id":{n},"workspace":"default","size":{{"rows":24,"cols":80}},"title":{title:?},"cwd":"file:///w/proj","is_active":{active},"is_zoomed":false,"tty_name":"/dev/pts/9{n}","tab_title":""}}"#,
                    active = n == 1,
                )
            })
            .collect();
        must(
            fs::write(fixtures.join("list"), format!("[{}]", list.join(","))),
            "list fixture",
        );
        must(
            fs::write(fixtures.join("list-clients"), clients),
            "clients fixture",
        );
        must(
            fs::write(fixtures.join("get-text"), screen),
            "screen fixture",
        );
        // `/bin/cat` by absolute path: this `PATH` holds only the stand-ins.
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{log}'\nsub=\"$3\"\ncase \"$sub\" in\n  list|list-clients|get-text) /bin/cat '{dir}/'\"$sub\" ;;\n  *) exit 1 ;;\nesac\n",
            log = desk.root().join("wezterm-calls").display(),
            dir = fixtures.display(),
        );
        must(
            agentlemancer_testkit::write_executable(&bin.join("wezterm"), &script),
            "wezterm stand-in",
        );
        let projects = desk.root().join(".claude/projects/-w-proj");
        let events = desk.root().join("data/events");
        if live > 0 {
            must(fs::create_dir_all(&projects), "claude projects");
            must(fs::create_dir_all(&events), "events root");
        }
        let now = wall_millis();
        for n in 1..=live {
            let session = claude_session(n);
            must(
                fs::write(
                    projects.join(format!("{session}.jsonl")),
                    format!(
                        "{{\"type\":\"user\",\"cwd\":\"/w/proj\",\"message\":{{\"content\":\"go {n}\"}}}}\n"
                    ),
                ),
                "transcript",
            );
            let event_line = |kind: &str| {
                format!(
                    "{{\"v\":1,\"program\":\"claude-code\",\"session\":\"{session}\",\"kind\":\"{kind}\",\"cwd\":\"/w/proj\",\"pane\":{n},\"at\":{now}}}\n"
                )
            };
            must(
                fs::write(
                    events.join(format!("claude-code-{session}.jsonl")),
                    format!(
                        "{}{}",
                        event_line("SessionStart"),
                        event_line("UserPromptSubmit")
                    ),
                ),
                "event file",
            );
        }
        desk
    }

    fn root(&self) -> &Path {
        self.home.path()
    }

    fn bin(&self) -> PathBuf {
        self.root().join("bin")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .args(args)
            .env_clear()
            .env("HOME", self.root())
            .env("XDG_CONFIG_HOME", self.root().join("xdg"))
            .env("XDG_DATA_HOME", self.root().join("xdg-data"))
            .env("PI_CODING_AGENT_DIR", self.root().join("omp-agent"))
            .env("AGENTLEMANCER_DATA_DIR", self.root().join("data"))
            .env("AGENTLEMANCER_CONFIG_DIR", self.root().join("config"))
            .env("PATH", self.bin());
        command
    }

    /// `agentlemancer doctor --full`: stdout and stderr together, so the canary check covers both.
    fn doctor(&self) -> String {
        let output = must(self.command(&["doctor", "--full"]).output(), "doctor runs");
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    fn install(&self, harness: &str) {
        let output = must(
            self.command(&["integration", "install", harness, "--yes"])
                .output(),
            "install runs",
        );
        assert!(
            output.status.success(),
            "install {harness} into the temp desk: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.root().join("wezterm-calls")).unwrap_or_default()
    }
}

/// The lines of one `== … ==` section, heading excluded.
fn section(report: &str, heading: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| line.trim() != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .map(str::to_owned)
        .collect()
}

// ---- criterion 14: nothing read off a pane is rendered -------------------------------------------

#[test]
fn no_byte_read_off_a_pane_appears_anywhere_in_doctor() {
    let desk = Desk::new(
        r#"[{"username":"u","hostname":"h","pid":1,"workspace":"default","focused_pane_id":1}]"#,
    );
    let report = desk.doctor();
    assert!(
        desk.calls().contains("list"),
        "the stand-in was asked: {}",
        desk.calls()
    );
    assert!(!report.contains(CANARY), "{report}");
    let engine = section(&report, "== Engine ==");
    assert!(
        !engine.is_empty(),
        "the Screen section became the engine section: {report}"
    );
    assert!(engine.iter().all(|line| !line.contains(CANARY)));
}

const CAPTURE: &str =
    include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

/// ADR-0013's 2026-08-11 permission dialog, its prose header dropped.
fn dialog() -> &'static str {
    match CAPTURE.split_once("# -------") {
        Some((_header, body)) => body.split_once('\n').map_or(body, |(_rest, screen)| screen),
        None => CAPTURE,
    }
}

/// Criterion 14's other half, over a real probe: a live Busy Claude Card (probe-eligible under
/// Q18) whose pane title and screen both carry the canary. Doctor's own tick reads that screen
/// with `get-text`, the shipped manifest selects a rule, and the Engine section names the rule
/// by its manifest id (Q3 seq 2) — while not one byte read off the pane appears anywhere.
#[test]
fn a_rule_that_fired_is_named_by_its_manifest_id_and_nothing_read_off_the_pane_is() {
    let screen = format!("{CANARY} printed above the dialog\n{}", dialog());
    let title = claude_title();
    let manifest = agentlemancer::compiled_in();
    let Some(fired) = manifest.rules.evaluate(&PaneSurface {
        title: Some(&title),
        screen: Some(&screen),
    }) else {
        panic!("the shipped manifest selects a rule for the photographed dialog")
    };
    let Some(id) = manifest.rules.rule(fired.rule).map(|rule| rule.id.clone()) else {
        panic!("a selected index names a rule")
    };
    assert!(
        !id.contains(CANARY),
        "a rule id is agentlemancer's own text"
    );

    let desk = Desk::with_live_claude("[]", 1, &screen);
    let report = desk.doctor();
    assert!(
        desk.calls().lines().any(|call| call.contains("get-text")),
        "doctor's tick probed the live Busy Claude Card's pane: {}",
        desk.calls()
    );
    let engine = section(&report, "== Engine ==").join("\n");
    assert!(
        engine.contains(&id),
        "the rule that fired is named by its manifest id `{id}`: {engine}"
    );
    assert!(!report.contains(CANARY), "{report}");
}

// ---- criterion 25: doctor says what is installed and what the engine is -------------------------------

#[test]
fn the_engine_section_names_the_manifest_source_and_version() {
    let desk = Desk::new("[]");
    let report = desk.doctor();
    let engine = section(&report, "== Engine ==").join("\n");
    let manifest = agentlemancer::compiled_in();
    assert!(engine.contains(manifest.source), "{engine}");
    let version = manifest.version.unwrap_or_default();
    assert!(
        !version.is_empty(),
        "the compiled-in manifest states a version"
    );
    assert!(engine.contains(&version), "{engine}");
    assert!(
        manifest.rules.refusal().is_none(),
        "the shipped manifest is never refused"
    );
}

#[test]
fn the_focus_section_names_the_reading_or_its_honest_absence() {
    for (clients, reading) in [
        ("[]", "NoClients"),
        (
            r#"[{"username":"u","hostname":"h","pid":1,"workspace":"default","focused_pane_id":1}]"#,
            "Known",
        ),
        (
            r#"[{"username":"u","hostname":"h","pid":1,"workspace":"default"}]"#,
            "NoFocusField",
        ),
        ("garbage", "Unreachable"),
    ] {
        let desk = Desk::new(clients);
        let report = desk.doctor();
        let focus = section(&report, "== Focus (list-clients) ==").join("\n");
        assert!(focus.contains(reading), "{clients}: {focus}");
    }
}

#[test]
fn a_current_opencode_tui_package_reads_current() {
    let desk = Desk::new("[]");
    desk.install("opencode");
    let integration = section(&desk.doctor(), "== Integration (opencode) ==").join("\n");
    assert!(
        integration.contains("tui package: current"),
        "{integration}"
    );
}

#[test]
fn a_v1_or_v3_opencode_tui_package_reads_outdated_with_the_exact_command() {
    // Arc 21 slice 2 (amendment D): this build writes `tui-v4`; `tui-v3` is now an older one.
    for old in ["tui-v1", "tui-v3"] {
        let desk = Desk::new("[]");
        desk.install("opencode");
        let dir = desk.root().join("data/integrations/opencode-tui");
        for file in ["package.json", "tui.js"] {
            let path = dir.join(file);
            let text = must(fs::read_to_string(&path), "installed file");
            assert!(text.contains("tui-v4"), "this build writes tui-v4: {file}");
            must(
                fs::write(&path, text.replace("tui-v4", old)),
                "plant an older marker",
            );
        }
        let integration = section(&desk.doctor(), "== Integration (opencode) ==").join("\n");
        assert!(
            integration.contains("tui package: outdated"),
            "{old}: {integration}"
        );
        assert!(
            integration.contains("gentle integration install opencode"),
            "{old}: {integration}"
        );
    }
}

#[test]
fn a_v3_opencode_tui_package_with_different_bytes_reads_differs_never_current() {
    let desk = Desk::new("[]");
    desk.install("opencode");
    let path = desk.root().join("data/integrations/opencode-tui/tui.js");
    let text = must(fs::read_to_string(&path), "installed tui.js");
    must(fs::write(&path, format!("{text}// a hand edit\n")), "edit");
    let integration = section(&desk.doctor(), "== Integration (opencode) ==").join("\n");
    assert!(
        integration.contains("tui package: differs"),
        "{integration}"
    );
    assert!(
        !integration.contains("tui package: current"),
        "{integration}"
    );
}

#[test]
fn the_omp_extension_row_reads_matches_outdated_differs_or_absent() {
    let desk = Desk::new("[]");
    let omp = |desk: &Desk| section(&desk.doctor(), "== Integration (omp) ==").join("\n");
    assert!(omp(&desk).contains("extension: absent"), "{}", omp(&desk));
    desk.install("omp");
    assert!(omp(&desk).contains("extension: matches"), "{}", omp(&desk));
    let path = desk.root().join("omp-agent/extensions/agentlemancer.js");
    let text = must(fs::read_to_string(&path), "installed extension");
    must(fs::write(&path, format!("{text}// a hand edit\n")), "edit");
    assert!(omp(&desk).contains("extension: differs"), "{}", omp(&desk));
    must(
        fs::write(&path, text.replace("omp-v3", "omp-v1")),
        "plant v1 marker",
    );
    let row = omp(&desk);
    assert!(row.contains("extension: outdated"), "{row}");
    assert!(row.contains("gentle integration install omp"), "{row}");
}

// ---- criterion 17: the focus-loss limit is recorded, not hidden ----------------------------------

#[test]
fn the_focus_section_names_the_os_focus_limit() {
    let desk = Desk::new(
        r#"[{"username":"u","hostname":"h","pid":1,"workspace":"default","focused_pane_id":1}]"#,
    );
    let focus = section(&desk.doctor(), "== Focus (list-clients) ==").join("\n");
    assert!(focus.contains("OS focus"), "the limit is named: {focus}");
    assert!(
        !focus.contains("idle_time"),
        "no idle_time heuristic is offered: {focus}"
    );
}

// ---- criterion 25: `current` needs the registration too -------------------------------------------

/// Both generated files byte-for-byte this build's, but nothing registers the package: opencode
/// never loads it, so the package is not `current` — for a missing config file and for a config
/// whose `plugin` value is not a list alike.
#[test]
fn a_package_no_tui_config_registers_never_reads_current() {
    let desk = Desk::new("[]");
    desk.install("opencode");
    let config = desk.root().join("xdg/opencode");
    for name in ["tui.json", "tui.jsonc"] {
        let _ = fs::remove_file(config.join(name));
    }
    let integration = section(&desk.doctor(), "== Integration (opencode) ==").join("\n");
    assert!(
        integration.contains("tui.json entry:           MISSING"),
        "the fixture removed the registration: {integration}"
    );
    assert!(
        !integration.contains("tui package: current"),
        "{integration}"
    );

    must(
        fs::write(config.join("tui.json"), r#"{"plugin": 5}"#),
        "wrong-shaped registration",
    );
    let integration = section(&desk.doctor(), "== Integration (opencode) ==").join("\n");
    assert!(
        !integration.contains("tui package: current"),
        "{integration}"
    );
}

// ---- task 10: a failed focus call is recorded, not only mapped -----------------------------------

/// `list-clients` fails with the mux's own words: the reading is `Unreachable` (never `NoClients`),
/// and those words reach both the Focus section and the Notices — inert, so a newline inside them
/// cannot start a report line of its own (`ADR-0026`).
#[test]
fn a_failed_list_clients_is_recorded_in_the_muxs_own_words() {
    let desk = Desk::new("[]");
    let fixtures = desk.root().join("wezterm-fixtures");
    let script = format!(
        "#!/bin/sh\ncase \"$3\" in\n  list) /bin/cat '{dir}/list' ;;\n  list-clients) printf 'FOCUS-ERROR-DETAIL\\nFORGED-FOCUS-ROW\\n' >&2; exit 7 ;;\n  *) exit 1 ;;\nesac\n",
        dir = fixtures.display(),
    );
    must(
        fs::write(desk.bin().join("wezterm"), script),
        "failing stand-in",
    );
    let report = desk.doctor();
    let focus = section(&report, "== Focus (list-clients) ==").join("\n");
    assert!(focus.contains("reading: Unreachable"), "{focus}");
    assert!(
        focus.contains("FOCUS-ERROR-DETAIL"),
        "the MuxError is recorded: {focus}"
    );
    let notices = section(&report, "== Notices ==").join("\n");
    assert!(
        notices.contains("FOCUS-ERROR-DETAIL"),
        "the failure reaches the notices: {notices}"
    );
    assert!(
        !report
            .lines()
            .any(|line| line.trim_start().starts_with("FORGED-FOCUS-ROW")),
        "{report}"
    );
}
