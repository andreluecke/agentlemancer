//! A18-A19: the real binary's `WezTerm` Integration and doctor surface.
#![expect(
    clippy::expect_used,
    reason = "acceptance fixtures fail immediately when their private process or files cannot be prepared"
)]

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use agentlemancer_e2e::GhStandIn;
use tempfile::TempDir;

/// One private agentlemancer: its own home, config, data dir, and a recording stand-in `gh` first on
/// a fixed `PATH` ([`Self::path`]), so no run reaches a `gh` of the developer's.
struct World {
    home: TempDir,
    config: TempDir,
    data: TempDir,
    /// Holds the stand-in's directory for the world's lifetime.
    _gh_dir: TempDir,
    gh: GhStandIn,
}

impl World {
    fn new() -> Self {
        let gh_dir = TempDir::new().expect("private stand-in gh");
        let gh = GhStandIn::install(gh_dir.path()).expect("the stand-in gh is written");
        Self {
            home: TempDir::new().expect("private home"),
            config: TempDir::new().expect("private config"),
            data: TempDir::new().expect("private data"),
            _gh_dir: gh_dir,
            gh,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .env_clear()
            .env("HOME", self.home.path())
            .env("XDG_CONFIG_HOME", self.config.path())
            .env("AGENTLEMANCER_DATA_DIR", self.data.path())
            .env("PATH", self.path());
        command
    }

    /// The fixed `PATH` every run gets: the stand-in `gh` first, then `/usr/bin:/bin`, never the
    /// developer's own (as `github_cli.rs` and the e2e harness's `build_env` do), so doctor's
    /// `gh --version` reaches the stand-in whatever `gh` the developer has installed.
    fn path(&self) -> std::ffi::OsString {
        std::env::join_paths([
            self.gh.bin_dir(),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ])
        .expect("a PATH of colon-free directories")
    }

    fn module(&self) -> PathBuf {
        self.config
            .path()
            .join("agentlemancer/wezterm/agentlemancer-bridge.lua")
    }

    fn bridge_dir(&self) -> PathBuf {
        self.data.path().join("bridge")
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .output()
            .expect("agentlemancer runs")
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "status {:?}; stdout {}; stderr {}",
        output.status.code(),
        stdout(output),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn files_below(root: &Path) -> Vec<PathBuf> {
    let mut pending = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(directory) else {
            continue;
        };
        for entry in entries {
            let entry = entry.expect("directory entry");
            let kind = entry.file_type().expect("file type");
            if kind.is_dir() {
                pending.push(entry.path());
            } else {
                files.push(entry.path());
            }
        }
    }
    files.sort();
    files
}

fn row<'a>(report: &'a str, prefix: &str) -> &'a str {
    report
        .lines()
        .find(|line| line.trim_start().starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} row in:\n{report}"))
}

#[test]
fn a18_install_is_one_visible_confirmed_file_and_is_idempotent() {
    let world = World::new();
    let installed = world.run(&["integration", "install", "wezterm", "--yes"]);
    assert_success(&installed);
    let text = stdout(&installed);
    assert!(
        text.contains("local agentlemancer_bridge = dofile("),
        "{text}"
    );
    assert!(
        text.contains("agentlemancer_bridge.apply_to_config(config)"),
        "{text}"
    );
    assert!(text.contains("status_update_interval"), "{text}");
    let module = std::fs::read_to_string(world.module()).expect("one module was written");
    assert!(
        !module.contains("focus.jsonl")
            && !module.contains(&world.bridge_dir().display().to_string()),
        "the module writes no focus feed, so no feed path is rendered into the module"
    );
    assert!(
        agentlemancer_system::bridge::installed_focus_token(&world.module()).is_some(),
        "the module carries this install's focus token"
    );
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(world.module())
                .expect("metadata")
                .permissions()
        ) & 0o777,
        0o600,
        "only its owner can read the token"
    );
    assert!(
        !world.bridge_dir().exists(),
        "install creates no bridge directory in the data dir"
    );
    assert_eq!(files_below(world.config.path()), vec![world.module()]);

    let before = std::fs::metadata(world.module())
        .expect("metadata")
        .modified()
        .expect("mtime");
    let again = world.run(&["integration", "install", "wezterm", "--yes"]);
    assert_success(&again);
    assert!(stdout(&again).contains("already installed"));
    assert_eq!(
        std::fs::metadata(world.module())
            .expect("metadata")
            .modified()
            .expect("mtime"),
        before
    );
}

#[test]
fn a18_closed_input_declines_and_uninstall_is_exact_and_idempotent() {
    let world = World::new();
    let declined = world
        .command()
        .args(["integration", "install", "wezterm"])
        .stdin(Stdio::null())
        .output()
        .expect("closed-input install");
    assert_success(&declined);
    assert!(!world.module().exists());

    assert_success(&world.run(&["integration", "install", "wezterm", "--yes"]));
    let witness = world.config.path().join("mine");
    std::fs::write(&witness, "untouched").expect("bystander");
    assert_success(&world.run(&["integration", "uninstall", "wezterm", "--yes"]));
    assert!(!world.module().exists());
    assert_eq!(
        std::fs::read_to_string(&witness).expect("bystander kept"),
        "untouched"
    );
    assert_success(&world.run(&["integration", "uninstall", "wezterm", "--yes"]));
}

#[test]
fn a18_foreign_files_are_refused_by_install_and_uninstall_and_unknown_targets_list_wezterm() {
    let world = World::new();
    std::fs::create_dir_all(world.module().parent().expect("parent")).expect("module parent");
    std::fs::write(world.module(), "foreign\n").expect("foreign file");
    for action in ["install", "uninstall"] {
        let refused = world.run(&["integration", action, "wezterm", "--yes"]);
        assert!(!refused.status.success());
        assert!(
            String::from_utf8_lossy(&refused.stderr).contains("not an agentlemancer regular file")
        );
        assert_eq!(
            std::fs::read_to_string(world.module()).expect("kept"),
            "foreign\n"
        );
    }
    let unknown = world.run(&["integration", "install", "unknown", "--yes"]);
    assert!(!unknown.status.success());
    let error = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        error.contains("wezterm") && error.contains("claude") && error.contains("opencode"),
        "{error}"
    );

    let missing = world.run(&["integration", "install"]);
    assert!(!missing.status.success());
    let missing = String::from_utf8_lossy(&missing.stderr);
    for target in ["claude", "opencode", "omp", "wezterm"] {
        assert!(
            missing.contains(target),
            "missing-target refusal omits {target}: {missing}"
        );
    }

    let help = world.run(&["--help"]);
    assert_success(&help);
    let help = stdout(&help);
    assert!(
        help.contains("integration install <claude|opencode|omp|wezterm>")
            && help.contains("integration uninstall <claude|opencode|omp|wezterm>")
            && help.contains("hook <claude|opencode|omp>"),
        "usage must advertise all Integration targets and hook tokens: {help}"
    );
}

#[test]
fn a18_hostile_utf8_paths_are_lua_exact_but_terminal_safe() {
    let world = World::new();
    let hostile = world.config.path().join("escape\u{001b}-bidi\u{202e}");
    let mut command = world.command();
    let output = command
        .env("AGENTLEMANCER_CONFIG_DIR", &hostile)
        .args(["integration", "install", "wezterm", "--yes"])
        .output()
        .expect("hostile-path install");
    assert_success(&output);
    let terminal = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !terminal.contains('\u{001b}') && !terminal.contains('\u{202e}'),
        "{terminal:?}"
    );
    let module_path = hostile.join("wezterm/agentlemancer-bridge.lua");
    let _module = std::fs::read_to_string(&module_path).expect("module at exact hostile path");
    assert!(
        terminal.contains("\\027") && terminal.contains("\\226\\128\\174"),
        "{terminal}"
    );

    let doctor = world
        .command()
        .env("AGENTLEMANCER_CONFIG_DIR", &hostile)
        .args(["doctor"])
        .output()
        .expect("hostile-path doctor");
    let terminal = format!(
        "{}{}",
        String::from_utf8_lossy(&doctor.stdout),
        String::from_utf8_lossy(&doctor.stderr)
    );
    assert!(
        !terminal.contains('\u{001b}') && !terminal.contains('\u{202e}'),
        "{terminal:?}"
    );

    std::fs::write(&module_path, "foreign\n").expect("foreign replacement");
    let refused = world
        .command()
        .env("AGENTLEMANCER_CONFIG_DIR", &hostile)
        .args(["integration", "uninstall", "wezterm", "--yes"])
        .output()
        .expect("hostile-path refusal");
    assert!(!refused.status.success());
    let terminal = format!(
        "{}{}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(
        !terminal.contains('\u{001b}') && !terminal.contains('\u{202e}'),
        "refusal path must cross the prose scrub: {terminal:?}"
    );
}

#[test]
fn a18_drift_after_the_prompt_refuses_without_overwriting_the_new_bytes() {
    let world = World::new();
    let mut child = world
        .command()
        .args(["integration", "install", "wezterm"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("interactive install");
    let mut stdout_pipe = child.stdout.take().expect("stdout pipe");
    let mut shown = Vec::new();
    let mut byte = [0_u8; 1];
    while !String::from_utf8_lossy(&shown).contains("[y/N]") {
        if stdout_pipe.read(&mut byte).expect("read prompt") == 0 {
            break;
        }
        shown.push(byte[0]);
    }
    assert!(
        String::from_utf8_lossy(&shown).contains("[y/N]"),
        "prompt was not shown"
    );
    std::fs::create_dir_all(world.module().parent().expect("parent")).expect("parent");
    std::fs::write(world.module(), "raced bytes\n").expect("race the plan");
    child
        .stdin
        .take()
        .expect("stdin pipe")
        .write_all(b"y\n")
        .expect("answer yes");
    let output = child.wait_with_output().expect("install exits");
    assert!(!output.status.success());
    assert_eq!(
        std::fs::read_to_string(world.module()).expect("race survives"),
        "raced bytes\n"
    );
}

/// Doctor's `== Integration (wezterm) ==` section (`ADR-0038`, A23/A29) has a `module:` row and **no `feed:` row** —
/// the focus feed is retired — leaves a stale feed an older module wrote exactly where it is without mentioning it,
/// and calls a v4 or v5 module outdated, naming what v6 raises.
#[test]
fn a19_doctor_names_the_module_and_has_no_feed_row() {
    let world = World::new();
    let absent = stdout(&world.run(&["doctor"]));
    assert!(absent.contains("== Integration (wezterm) =="), "{absent}");
    assert!(row(&absent, "module:").contains("absent"), "{absent}");
    assert!(absent.contains("polling: available"), "{absent}");
    let section = wezterm_section(&absent);
    assert!(
        !section
            .lines()
            .any(|line| line.trim_start().starts_with("feed:")),
        "no feed row: {section}"
    );

    // What an older module wrote stays; doctor does not read it and does not name it.
    std::fs::create_dir_all(world.bridge_dir()).expect("bridge dir");
    let stale = "{\"v\":1,\"kind\":\"focus\",\"pane\":6,\"tab\":16,\"window\":26,\"at\":1}\n";
    std::fs::write(world.bridge_dir().join("focus.jsonl"), stale).expect("a stale feed");
    let after = stdout(&world.run(&["doctor"]));
    let section = wezterm_section(&after);
    assert!(
        !section.contains("pane 6")
            && !section.contains("focus.jsonl")
            && !section
                .lines()
                .any(|line| line.trim_start().starts_with("feed:")),
        "a stale feed is not mentioned: {section}"
    );
    assert_eq!(
        std::fs::read_to_string(world.bridge_dir().join("focus.jsonl")).expect("kept"),
        stale,
        "agentlemancer never deletes or rewrites what an older module wrote"
    );

    assert_success(&world.run(&["integration", "install", "wezterm", "--yes"]));
    let installed = stdout(&world.run(&["doctor"]));
    assert!(
        row(&installed, "module:").contains("matches this build"),
        "{installed}"
    );
    assert!(
        !wezterm_section(&installed)
            .lines()
            .any(|line| line.trim_start().starts_with("feed:")),
        "{installed}"
    );

    // A v4 or v5 module is ours, outdated, and acts on a request any printed bytes could carry.
    for version in [4, 5] {
        std::fs::write(
            world.module(),
            format!("-- agentlemancer bridge v{version}\n"),
        )
        .expect("an older module");
        let older = stdout(&world.run(&["doctor"]));
        let module = row(&older, "module:");
        assert!(
            module.contains(&format!("bridge v{version}"))
                && module.contains("outdated")
                && module.contains("v6")
                && module.contains("only on a request carrying this install's token")
                && module.contains("gentle integration install wezterm"),
            "{older}"
        );
    }

    // Operator edit (Arc 7 run 3, coder f31-a1's test-wrong): scoped to the wezterm section —
    // `== Processes ==` prints every process's argv, and under topocraft that includes the task
    // text with these very words in it.
    let section = wezterm_section(&stdout(&world.run(&["doctor"])));
    assert!(
        !section.lines().any(|line| line.contains(" live")
            || line.contains(" active")
            || line.contains("loaded")),
        "{section}"
    );
}

/// The `== Integration (wezterm) ==` section of a doctor report, heading included, up to the next
/// heading (operator edit, Arc 7 run 3).
fn wezterm_section(report: &str) -> String {
    let mut lines = report.lines();
    let mut section = Vec::new();
    for line in lines.by_ref() {
        if line.starts_with("== Integration (wezterm) ==") {
            section.push(line);
            break;
        }
    }
    for line in lines {
        if line.starts_with("== ") {
            break;
        }
        section.push(line);
    }
    section.join("\n")
}

/// A19's false-evidence half: a path that is **occupied** is never reported as one that is free.
///
/// `absent` is also a remedy — "install the module" — and handing that remedy to a user whose path holds a directory
/// is a lie the user cannot act on. The row must instead name the path and the operating system's own reason.
#[test]
fn a19_doctor_names_an_occupied_module_path_rather_than_calling_it_absent() {
    let world = World::new();
    // The privilege-independent fault: a directory where a file goes.
    std::fs::create_dir_all(world.module().parent().expect("module parent")).expect("module dir");
    std::fs::create_dir(world.module()).expect("module fault");

    let report = world.run(&["doctor"]);
    assert_success(&report);
    let report = stdout(&report);
    let module = row(&report, "module:");
    assert!(
        module.contains("could not be read")
            && module.contains("agentlemancer-bridge.lua")
            && module.contains("os error")
            && !module.contains("absent"),
        "{report}"
    );
    // The section's standing rule survives (D9).
    let section = wezterm_section(&report);
    assert!(
        !section.lines().any(|line| line.contains(" live")
            || line.contains(" active")
            || line.contains("loaded")),
        "{section}"
    );

    // And `absent` is still exactly what a genuinely absent path reads as (ENOENT, and only that).
    std::fs::remove_dir(world.module()).expect("remove module fault");
    let healed = stdout(&world.run(&["doctor"]));
    assert!(row(&healed, "module:").contains("absent"), "{healed}");
}

/// `ADR-0038` C4 through the real binary: `NIRI_SOCKET` in agentlemancer's environment adds the niri
/// form to install's printed instructions (the written module unchanged) and a `raise:` row to
/// doctor from exactly one `niri msg --json windows` of a stand-in `niri` first on `PATH`;
/// without it, install prints no niri words and doctor runs no niri and prints no row.
#[test]
fn a18_niri_socket_adds_the_niri_form_to_install_and_a_raise_row_to_doctor() {
    let plain = World::new();
    let niri = World::new();
    let stand_in = TempDir::new().expect("stand-in dir");
    let bin = stand_in.path().join("bin");
    std::fs::create_dir_all(&bin).expect("stand-in bin");
    let log = stand_in.path().join("argv.log");
    let script = format!(
        "#!/bin/sh\nprintf '%s ' \"$@\" >> '{log}'\nprintf '\\n' >> '{log}'\n\
         printf '%s' '[{{\"id\":5,\"title\":\"zsh \u{b7}w1\",\"pid\":9,\"app_id\":\"org.wezfurlong.wezterm\"}},\
         {{\"id\":8,\"title\":\"~\",\"pid\":9,\"app_id\":\"org.wezfurlong.wezterm\"}}]'\n",
        log = log.display()
    );
    // `agentlemancer_testkit`'s one writer: no descriptor of this test process holds the script
    // open while a sibling test forks ("text file busy"), and the writer runs in a cleared
    // environment, so nothing of the caller's state roots or credentials reaches it.
    agentlemancer_testkit::write_executable(&bin.join("niri"), &script)
        .expect("writing the stand-in");
    let with_niri = |command: &mut Command| {
        let mut path = std::ffi::OsString::from(bin.as_os_str());
        path.push(":");
        path.push(niri.path());
        command
            .env("PATH", path)
            .env("NIRI_SOCKET", stand_in.path().join("niri.sock"));
    };

    let installed = plain.run(&["integration", "install", "wezterm", "--yes"]);
    assert_success(&installed);
    // The shown module itself speaks of niri; the instructions after it do not, without the socket.
    let text = stdout(&installed);
    let instructions = &text[text.find("Add these two lines").expect("the instructions")..];
    assert!(!instructions.contains("niri"), "{instructions}");
    let mut command = niri.command();
    with_niri(&mut command);
    let installed = command
        .args(["integration", "install", "wezterm", "--yes"])
        .output()
        .expect("agentlemancer runs");
    assert_success(&installed);
    let text = stdout(&installed);
    assert!(
        text.contains("  agentlemancer_bridge.apply_to_config(config)\n"),
        "{text}"
    );
    assert!(
        text.contains("agentlemancer_bridge.apply_to_config(config, { niri_titles = true })"),
        "{text}"
    );
    assert!(
        text.contains(
            "return agentlemancer_bridge.window_title(tab, pane, tabs, panes, config, title)"
        ),
        "{text}"
    );
    // The two installs drew two tokens; past them the module is the same file either way.
    let module_of = |world: &World| {
        let token = agentlemancer_system::bridge::installed_focus_token(&world.module())
            .expect("a module with a token was written");
        std::fs::read_to_string(world.module())
            .expect("a module was written")
            .replace(token.as_str(), "<token>")
            .replace(&world.data.path().display().to_string(), "<data>")
    };
    assert_eq!(
        module_of(&plain),
        module_of(&niri),
        "the module is the same file either way, but for its own feed path"
    );
    assert!(!log.exists(), "install never runs niri");

    let report = stdout(&plain.run(&["doctor"]));
    assert!(!wezterm_section(&report).contains("raise:"), "{report}");
    let mut command = niri.command();
    with_niri(&mut command);
    let report = command.arg("doctor").output().expect("agentlemancer runs");
    assert_success(&report);
    let report = stdout(&report);
    assert_eq!(
        row(&report, "raise:"),
        "  raise: niri — 1 of 2 WezTerm windows carry agentlemancer's title marker; a Jump uses it \
         when a bridge v6 or later handler runs with NIRI_SOCKET in WezTerm's environment"
    );
    assert!(!report.contains("zsh \u{b7}w1"), "never a title: {report}");
    assert_eq!(
        std::fs::read_to_string(&log).expect("the stand-in ran"),
        "msg --json windows \n",
        "exactly one read-only call"
    );
}

/// Doctor's `gh --version` (the GitHub lane is on by default) reaches the recording stand-in, and
/// nothing else: the stand-in is first on the fixed `PATH`, and the report's `gh:` row names it.
#[test]
fn doctor_runs_the_stand_in_gh_and_never_the_developers() {
    let world = World::new();
    world
        .gh
        .set_answer("gh version 0.0.0 (stand-in)\n", "", 0)
        .expect("the stand-in's answer");

    let report = world.run(&["doctor"]);
    assert_success(&report);
    let report = stdout(&report);

    assert_eq!(
        world.gh.calls().expect("the stand-in's log"),
        vec![vec!["--version".to_owned()]],
        "exactly the one local call, to the stand-in"
    );
    let gh_row = row(&report, "gh:");
    assert!(
        gh_row.contains(&world.gh.program().display().to_string())
            && gh_row.contains("gh version 0.0.0 (stand-in)"),
        "{gh_row}"
    );
}
