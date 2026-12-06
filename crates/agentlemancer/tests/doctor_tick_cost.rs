//! A21.2: the real binary wires the production doctor's tick-cost section.
//!
//! This crosses the real read-only `ps` adapter and, when installed, real `wezterm`; it must also
//! degrade successfully when `wezterm` is absent. No assertion is made about any measured number.

use std::path::Path;
use std::process::Command;

#[cfg(unix)]
fn link_command(bin: &std::path::Path, command: &str) {
    let source = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|entry| entry.join(command))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("the test host must provide {command}"));
    if let Err(error) = std::os::unix::fs::symlink(source, bin.join(command)) {
        panic!("the controlled PATH must link {command}: {error}");
    }
}

#[cfg(unix)]
fn executable(command: &str) -> std::path::PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|entry| entry.join(command))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("the test host must provide {command}"))
}

#[cfg(unix)]
fn counting_ps(bin: &Path) {
    let script = "#!/bin/sh\nprintf x >> \"$AGENTLEMANCER_DOCTOR_PS_MARKER\"\nexec \"$AGENTLEMANCER_DOCTOR_REAL_PS\" \"$@\"\n";
    let path = bin.join("ps");
    if let Err(error) = agentlemancer_testkit::write_executable(&path, script) {
        panic!("the controlled ps shim must be writable: {error}");
    }
}

/// The data root, plus (Arc 13, DR10) an injected `HOME` and omp agent root inside this test's
/// own temp dir — never the operator's real Harness stores the test process inherited — and
/// (Arc 14, task 10) every XDG root the binary resolves anything from, so a child run with a
/// cleared environment opens nothing outside `data`.
fn isolated_roots(data: &std::path::Path) -> [(&'static str, std::path::PathBuf); 7] {
    [
        ("AGENTLEMANCER_DATA_DIR", data.to_path_buf()),
        ("HOME", data.to_path_buf()),
        ("PI_CODING_AGENT_DIR", data.join("omp-agent")),
        ("XDG_CONFIG_HOME", data.join("xdg-config")),
        ("XDG_DATA_HOME", data.join("xdg-data")),
        ("XDG_STATE_HOME", data.join("xdg-state")),
        ("XDG_CACHE_HOME", data.join("xdg-cache")),
    ]
}

/// Every root this test process inherited that a hermetic child must never be handed: the
/// operator's own XDG, omp and agentlemancer roots, when set. A report that names one of them read it.
fn inherited_roots() -> Vec<String> {
    [
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "PI_CODING_AGENT_DIR",
        "AGENTLEMANCER_DATA_DIR",
        "AGENTLEMANCER_CONFIG_DIR",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .map(|root| root.to_string_lossy().into_owned())
    .filter(|root| root.len() > 1)
    .collect()
}

/// `agentlemancer doctor` with a cleared environment and every root injected (task 10's hermeticity):
/// nothing the test process inherited — its XDG roots above all — reaches the child.
fn hermetic_doctor(data: &Path, config: &Path, bin: &Path, ps_marker: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
    command
        .arg("doctor")
        .env_clear()
        .envs(isolated_roots(data))
        .env("AGENTLEMANCER_CONFIG_DIR", config)
        .env("PATH", bin)
        .env("AGENTLEMANCER_DOCTOR_PS_MARKER", ps_marker)
        .env("AGENTLEMANCER_DOCTOR_REAL_PS", executable("ps"));
    command
}

#[test]
fn doctor_prints_one_fixed_row_for_every_probe_class_and_a_total() {
    let data = match tempfile::TempDir::new() {
        Ok(data) => data,
        Err(error) => panic!("temporary data root must be creatable: {error}"),
    };
    let config = match tempfile::TempDir::new() {
        Ok(config) => config,
        Err(error) => panic!("temporary config root must be creatable: {error}"),
    };
    let bin = match tempfile::TempDir::new() {
        Ok(bin) => bin,
        Err(error) => panic!("temporary PATH must be creatable: {error}"),
    };
    let wezterm_marker = data.path().join("wezterm-invoked");
    let ps_marker = data.path().join("ps-invoked");
    #[cfg(unix)]
    {
        let wezterm = bin.path().join("wezterm");
        if let Err(error) = agentlemancer_testkit::write_executable(
            &wezterm,
            &format!(
                "#!/bin/sh\nprintf x >> '{}'\nexit 1\n",
                wezterm_marker.display()
            ),
        ) {
            panic!("the controlled wezterm shim must be writable: {error}");
        }
        counting_ps(bin.path());
        link_command(bin.path(), "git");
    }
    let output = match hermetic_doctor(data.path(), config.path(), bin.path(), &ps_marker).output()
    {
        Ok(output) => output,
        Err(error) => panic!("doctor binary must run: {error}"),
    };
    assert!(
        output.status.success(),
        "doctor failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = String::from_utf8_lossy(&output.stdout);
    for root in inherited_roots() {
        assert!(
            !report.contains(&root),
            "the child read the inherited root {root}: {report}"
        );
    }
    for label in [
        "== Tick cost ==",
        "wezterm cli list:",
        "per-pane ps:",
        "tty-less listing:",
        "per-folder git:",
        "screen probes:",
        "total:",
    ] {
        assert!(report.contains(label), "missing {label}: {report}");
    }
    #[cfg(unix)]
    {
        assert!(
            wezterm_marker.is_file(),
            "doctor printed fixed labels without running the production mux probe"
        );
        assert!(
            ps_marker.is_file(),
            "doctor printed fixed labels without running the production process probe"
        );

        if let Err(error) = std::fs::remove_file(bin.path().join("wezterm")) {
            panic!("the controlled PATH must be able to remove wezterm: {error}");
        }
        let absent =
            match hermetic_doctor(data.path(), config.path(), bin.path(), &ps_marker).output() {
                Ok(output) => output,
                Err(error) => panic!("doctor must run without wezterm: {error}"),
            };
        assert!(
            absent.status.success(),
            "doctor must degrade when wezterm is absent: {}",
            String::from_utf8_lossy(&absent.stderr)
        );
        assert!(
            String::from_utf8_lossy(&absent.stdout).contains("== Tick cost =="),
            "the measured section must survive an unavailable mux"
        );
    }
}

/// Arc 14, criterion 26: one `list-clients` per tick, shown by name in the tick trace's rows.
#[cfg(unix)]
#[test]
fn a_tick_calls_list_clients_exactly_once_and_names_it() {
    let data = match tempfile::TempDir::new() {
        Ok(data) => data,
        Err(error) => panic!("temporary data root must be creatable: {error}"),
    };
    let bin = data.path().join("bin");
    if let Err(error) = std::fs::create_dir_all(&bin) {
        panic!("bin: {error}");
    }
    let calls = data.path().join("wezterm-calls");
    let wezterm = bin.join("wezterm");
    if let Err(error) = agentlemancer_testkit::write_executable(
        &wezterm,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$3\" >> '{}'\ncase \"$3\" in list|list-clients) echo '[]' ;; *) exit 1 ;; esac\n",
            calls.display()
        ),
    ) {
        panic!("the controlled wezterm shim must be writable: {error}");
    }
    link_command(&bin, "ps");
    link_command(&bin, "git");
    // F37: a cleared environment with every root injected — HOME, both XDG roots, the omp agent
    // root and agentlemancer's own dirs — so nothing the test process inherited is ever opened.
    let output = match Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
        .arg("doctor")
        .env_clear()
        .env("HOME", data.path())
        .env("XDG_CONFIG_HOME", data.path().join("xdg"))
        .env("XDG_DATA_HOME", data.path().join("xdg-data"))
        .env("PI_CODING_AGENT_DIR", data.path().join("omp-agent"))
        .env("AGENTLEMANCER_DATA_DIR", data.path().join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", data.path().join("config"))
        .env("PATH", &bin)
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("doctor binary must run: {error}"),
    };
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(report.contains("wezterm cli list-clients:"), "{report}");
    let made = std::fs::read_to_string(&calls).unwrap_or_default();
    assert_eq!(
        made.lines().filter(|sub| *sub == "list-clients").count(),
        1,
        "exactly one list-clients per tick: {made}"
    );
}

// ---- Arc 14, criterion 26 (Q18 seq 2): a declined Busy Claude probe is recorded --------------

/// A hermetic desk of `live` Busy Claude Cards, one per pane (`/dev/pts/9n`): Catalog
/// transcripts, a fresh `SessionStart` + `UserPromptSubmit` per Session naming its pane (the v1
/// event-file wire shape), a `ps` stand-in answering the production adapter's `ps -t <tty> -o …`
/// shapes with a `claude` on every pane, and a `wezterm` stand-in whose `get-text` takes
/// `get_text_millis` to answer (a slow pane, by construction — the test itself waits on nothing).
#[cfg(unix)]
fn busy_claude_desk(root: &Path, live: usize, get_text_millis: u64) -> std::path::PathBuf {
    let bin = root.join("bin");
    let fixtures = root.join("fixtures");
    let projects = root.join("home/.claude/projects/-w-proj");
    let events = root.join("data/events");
    for dir in [&bin, &fixtures, &projects, &events] {
        if let Err(error) = std::fs::create_dir_all(dir) {
            panic!("{}: {error}", dir.display());
        }
    }
    let write = |path: std::path::PathBuf, text: String| {
        if let Err(error) = std::fs::write(&path, text) {
            panic!("{}: {error}", path.display());
        }
    };
    // The stand-ins the doctor execs, written by `agentlemancer_testkit`'s one writer (`ETXTBSY`).
    let write_executable = |path: std::path::PathBuf, text: &str| {
        if let Err(error) = agentlemancer_testkit::write_executable(&path, text) {
            panic!("{error}");
        }
    };
    let now = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_millis(),
        Err(error) => panic!("clock: {error}"),
    };
    let mut panes = Vec::new();
    for n in 1..=live {
        let session = format!("0000000{n}-1111-4aaa-8bbb-cccccccccccc");
        write(
            projects.join(format!("{session}.jsonl")),
            format!(
                "{{\"type\":\"user\",\"cwd\":\"/w/proj\",\"message\":{{\"content\":\"go {n}\"}}}}\n"
            ),
        );
        let event_line = |kind: &str| {
            format!(
                "{{\"v\":1,\"program\":\"claude-code\",\"session\":\"{session}\",\"kind\":\"{kind}\",\"cwd\":\"/w/proj\",\"pane\":{n},\"at\":{now}}}\n"
            )
        };
        write(
            events.join(format!("claude-code-{session}.jsonl")),
            format!(
                "{}{}",
                event_line("SessionStart"),
                event_line("UserPromptSubmit")
            ),
        );
        panes.push(format!(
            r#"{{"window_id":0,"tab_id":1,"pane_id":{n},"workspace":"default","size":{{"rows":24,"cols":80}},"title":"✳ go","cwd":"file:///w/proj","is_active":false,"is_zoomed":false,"tty_name":"/dev/pts/9{n}","tab_title":""}}"#
        ));
    }
    write(fixtures.join("list"), format!("[{}]", panes.join(",")));
    write(fixtures.join("list-clients"), "[]".to_owned());
    write(fixtures.join("get-text"), "\n❯ \n".to_owned());
    let pause = if get_text_millis == 0 {
        String::new()
    } else {
        format!(
            "/bin/sleep {}.{:03}\n",
            get_text_millis / 1000,
            get_text_millis % 1000
        )
    };
    write_executable(
        bin.join("wezterm"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$3\" >> '{log}'\ncase \"$3\" in\n  get-text) {pause}/bin/cat '{dir}/get-text' ;;\n  list|list-clients) /bin/cat '{dir}/'\"$3\" ;;\n  *) exit 1 ;;\nesac\n",
            log = root.join("wezterm-calls").display(),
            dir = fixtures.display(),
        ),
    );
    write_executable(
        bin.join("ps"),
        "#!/bin/sh\nif [ \"$1\" = \"-A\" ]; then exit 0; fi\ntty=\"$2\"\nn=${tty##*/pts/}\ncase \"$4\" in\n  pid=,ucomm=,args=) printf '%s claude claude\\n' $((40000 + n)) ;;\n  pid=,ucomm=) printf '%s claude\\n' $((40000 + n)) ;;\nesac\n",
    );
    link_command(&bin, "git");
    bin
}

/// `agentlemancer doctor --full` on [`busy_claude_desk`]'s roots, every one injected.
#[cfg(unix)]
fn doctor_on_desk(root: &Path, bin: &Path) -> String {
    let output = match Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
        .args(["doctor", "--full"])
        .env_clear()
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("xdg"))
        .env("XDG_DATA_HOME", root.join("xdg-data"))
        .env("PI_CODING_AGENT_DIR", root.join("omp-agent"))
        .env("AGENTLEMANCER_DATA_DIR", root.join("data"))
        .env("AGENTLEMANCER_CONFIG_DIR", root.join("config"))
        .env("PATH", bin)
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("doctor binary must run: {error}"),
    };
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The lines of one `== … ==` section, heading excluded.
fn doctor_section(report: &str, heading: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| line.trim() != heading)
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .map(str::to_owned)
        .collect()
}

/// The sessions whose Engine-section row says `marker`, and the Derived state of each.
fn declined_with(report: &str, marker: &str) -> Vec<(String, bool)> {
    let derived: Vec<String> = report
        .lines()
        .skip_while(|line| !line.starts_with("== Derived"))
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .map(str::to_owned)
        .collect();
    doctor_section(report, "== Engine ==")
        .iter()
        .filter(|row| row.contains("not probed") && row.contains(marker))
        .filter_map(|row| {
            row.split_whitespace()
                .find(|word| word.contains("-1111-4aaa-8bbb-cccccccccccc"))
                .map(|word| word.trim_end_matches(':').to_owned())
        })
        .map(|session| {
            let busy = derived
                .iter()
                .any(|line| line.contains(&format!("{session}:")) && line.contains("state=Busy"));
            (session, busy)
        })
        .collect()
}

/// Q18 seq 2: five Busy Claude Cards, every one probe-eligible, against a cap of four: four
/// panes are planned, the fifth is recorded with the cap as its reason, and that Card keeps its
/// first-pass Busy (criterion 8 pins the state itself; this pins that Doctor shows the decline).
///
/// The binary runs with the production screen budget (`gather::SCREEN_BUDGET_MILLIS`), which a
/// loaded machine can spend before the fourth fork returns. A planned read the budget declines is
/// recorded as such, so the planned reads are those read plus those the budget declined, and
/// that sum is exactly the cap whatever the machine's load.
#[cfg(unix)]
#[test]
fn a_busy_claude_card_declined_by_the_cap_is_recorded_and_keeps_its_first_pass_state() {
    let root = match tempfile::TempDir::new() {
        Ok(root) => root,
        Err(error) => panic!("temp root: {error}"),
    };
    let cap = agentlemancer_core::screen::SCREEN_PROBES_PER_TICK;
    let bin = busy_claude_desk(root.path(), cap + 1, 0);
    let report = doctor_on_desk(root.path(), &bin);
    let calls = std::fs::read_to_string(root.path().join("wezterm-calls")).unwrap_or_default();
    let read = calls.lines().filter(|sub| *sub == "get-text").count();
    let declined_by_budget = declined_with(&report, "budget").len();
    assert_eq!(
        read + declined_by_budget,
        cap,
        "every eligible Busy Claude pane up to the cap is read or declined by the budget, and \
         no more ({read} read, {declined_by_budget} declined by the budget): {calls}\n{report}"
    );
    let declined = declined_with(&report, "cap");
    assert_eq!(
        declined.len(),
        1,
        "exactly one decline names the cap: {report}"
    );
    assert!(
        declined.iter().all(|(_session, busy)| *busy),
        "the declined Card keeps its first-pass Busy: {report}"
    );
}

/// Q18 seq 2, the budget arm: two Busy Claude Cards whose first `get-text` alone outlasts the
/// tick's screen budget — the second is recorded with the budget as its reason, keeping Busy.
#[cfg(unix)]
#[test]
fn a_busy_claude_card_declined_by_the_budget_is_recorded_and_keeps_its_first_pass_state() {
    let root = match tempfile::TempDir::new() {
        Ok(root) => root,
        Err(error) => panic!("temp root: {error}"),
    };
    let bin = busy_claude_desk(root.path(), 2, 450);
    let report = doctor_on_desk(root.path(), &bin);
    let declined = declined_with(&report, "budget");
    assert_eq!(
        declined.len(),
        1,
        "exactly one decline names the budget: {report}"
    );
    assert!(
        declined.iter().all(|(_session, busy)| *busy),
        "the declined Card keeps its first-pass Busy: {report}"
    );
}
