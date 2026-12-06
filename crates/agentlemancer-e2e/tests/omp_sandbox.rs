//! The live omp's sandbox, mechanics only (bugfix-2 D8): the argv `live_sandbox::sandbox_argv` builds,
//! run in a private headless `WezTerm` pane exactly as J18's and J19's live arms run omp, with a
//! shell standing in for omp. It proves:
//!
//! - a host path outside the harness root is refused, and no file appears on the host;
//! - a write inside the root is visible on the host;
//! - `/tmp` is private (a file written there is absent from the host's `/tmp`);
//! - `tty` inside names the pane's own `tty_name` (omp's per-tty breadcrumb rests on it);
//! - `/proc/<sandboxed pid>/fd/<n>`, read from this test process across the user-namespace
//!   boundary, names the host path of a file the sandboxed shell holds open.
//!
//! Two sealing checks (s-built review F-4) re-run this test binary with poisoned parent roots
//! and credentials, and hand the real preflight and canary a recording `bwrap` stand-in: the
//! preflight's sees only its fixed `PATH` (hermetic, not ignored); the canary's sees the
//! harness's private roots and none of the sentinels (ignored: its harness needs the mux). The
//! re-run itself is sealed too (final review F-2): a cleared environment with only the sentinels,
//! the probe variable, a `PATH` and the harness's own discovery variables ([`rerun_command`]),
//! and the re-run checks that it received nothing else.
//!
//! Without `bwrap` (or with a failing preflight) the mechanics check skips loudly — unless
//! `AGENTLEMANCER_E2E_LOCAL_MODEL` is set, when the live arms would need it, and it fails.
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test omp_sandbox -- --ignored
//! ```

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agentlemancer_e2e::{Harness, Placement, REQUIRE_VAR, TIMEOUT_VAR, WEZTERM_DIR_VAR};
use agentlemancer_e2e::{live_omp, live_sandbox};
use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;

/// The sandboxed shell: tries each write, records what happened inside the root, then holds
/// `$held` open on fd 3 and blocks on the FIFO until the test has read its fd table.
const SCRIPT: &str = r#"
outside=$1; inside=$2; report=$3; held=$4; gate=$5; private=$6
if touch "$outside" 2>/dev/null; then echo outside=written; else echo outside=refused; fi >"$report.tmp"
echo visible >"$inside"
if touch "$private" 2>/dev/null; then echo private=written; else echo private=refused; fi >>"$report.tmp"
if [ -e "$private" ]; then echo private_seen_inside=yes; else echo private_seen_inside=no; fi >>"$report.tmp"
echo "tty=$(tty)" >>"$report.tmp"
exec 3<"$held"
echo "pid=$$" >>"$report.tmp"
mv "$report.tmp" "$report"
read -r _ <"$gate"
"#;

#[test]
#[ignore = "the sandbox check needs bwrap and a real private WezTerm mux"]
fn the_live_omp_sandbox_confines_writes_and_keeps_tty_and_fds() -> Result<()> {
    let bwrap = match live_sandbox::usable_bwrap() {
        Ok(bwrap) => bwrap,
        Err(error) if std::env::var_os(live_omp::LOCAL_MODEL_VAR).is_some() => {
            return Err(error.context(format!(
                "${} is set, so the live arms need bwrap",
                live_omp::LOCAL_MODEL_VAR
            )));
        }
        Err(error) => {
            eprintln!("agentlemancer-e2e omp_sandbox: SKIPPED — {error:#}");
            return Ok(());
        }
    };
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    let work = harness.work_dir();
    let outside = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("omp-sandbox-outside-{}", std::process::id()));
    let private = PathBuf::from(format!("/tmp/omp-sandbox-private-{}", std::process::id()));
    let inside = work.join("inside.txt");
    let report = work.join("report.txt");
    let held = work.join("held.txt");
    fs::write(&held, "held\n")?;
    let gate = live_omp::make_fifo(&work)?;
    let paths: Vec<String> = [&outside, &inside, &report, &held, &gate, &private]
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let mut inner = vec!["/bin/sh", "-c", SCRIPT, "sh"];
    inner.extend(paths.iter().map(String::as_str));
    let argv = live_sandbox::sandbox_argv(&harness, &bwrap, &inner);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, &work, &argv)?;

    let report = harness.wait_for("the sandboxed shell's report", |_| {
        Ok(fs::read_to_string(&report).ok())
    })?;
    let field = |key: &str| -> Result<&str> {
        report
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .ok_or_else(|| anyhow!("no {key} in the report:\n{report}"))
    };

    let outside_exists = outside.exists();
    if outside_exists {
        fs::remove_file(&outside)?;
    }
    anyhow::ensure!(
        field("outside")? == "refused" && !outside_exists,
        "a write outside the root must be refused and absent on the host: {} (exists on the \
         host: {outside_exists})",
        field("outside")?
    );
    anyhow::ensure!(
        fs::read_to_string(&inside).ok().as_deref() == Some("visible\n"),
        "a write inside the root is visible on the host at {}",
        inside.display()
    );
    let private_on_host = private.exists();
    if private_on_host {
        fs::remove_file(&private)?;
    }
    anyhow::ensure!(
        field("private")? == "written"
            && field("private_seen_inside")? == "yes"
            && !private_on_host,
        "/tmp inside is writable and private: {report} (on the host: {private_on_host})"
    );
    let tty = pane_tty(&harness, pane)?;
    anyhow::ensure!(
        field("tty")? == tty,
        "`tty` inside names the pane's tty {tty:?}, found {:?}",
        field("tty")?
    );
    let pid = field("pid")?;
    let fd = PathBuf::from(format!("/proc/{pid}/fd/3"));
    let target = fs::read_link(&fd).with_context(|| format!("reading {}", fd.display()))?;
    anyhow::ensure!(
        target == held,
        "{} names the host path {}, found {}",
        fd.display(),
        held.display(),
        target.display()
    );
    live_omp::release_fifo(&gate, live_omp::MODEL_WAIT)
}

/// The pane's `tty_name` from a fresh `wezterm cli list`.
fn pane_tty(harness: &Harness, pane: u64) -> Result<String> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    value
        .as_array()
        .into_iter()
        .flatten()
        .find(|entry| entry.get("pane_id").and_then(Value::as_u64) == Some(pane))
        .and_then(|entry| entry.get("tty_name")?.as_str())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("pane {pane} has no tty_name in {stdout}"))
}

/// Set (to a scratch directory) only in the re-executed copy of this test binary that the two
/// sealing checks below spawn: there the check runs its entry point instead of spawning.
const PROBE_VAR: &str = "AGENTLEMANCER_E2E_SEAL_PROBE";

/// Poisoned parent roots and credentials: each child-environment check spawns this test binary
/// with them set, and none may reach the preflight or the canary. Every XDG root, omp's root,
/// and `gh`'s host, config dir and tokens.
const SENTINELS: [(&str, &str); 12] = [
    ("HOME", "/parent-sentinel-home"),
    ("XDG_CONFIG_HOME", "/parent-sentinel-xdg-config"),
    ("XDG_DATA_HOME", "/parent-sentinel-xdg-data"),
    ("XDG_STATE_HOME", "/parent-sentinel-xdg-state"),
    ("XDG_CACHE_HOME", "/parent-sentinel-xdg-cache"),
    ("XDG_RUNTIME_DIR", "/parent-sentinel-xdg-runtime"),
    ("PI_CODING_AGENT_DIR", "/parent-sentinel-agent-dir"),
    ("GH_TOKEN", "parent-sentinel-token"),
    ("GITHUB_TOKEN", "parent-sentinel-github-token"),
    ("GH_ENTERPRISE_TOKEN", "parent-sentinel-enterprise-token"),
    ("GH_HOST", "parent-sentinel-gh-host"),
    ("GH_CONFIG_DIR", "/parent-sentinel-gh-config"),
];

/// The ambient variables the re-run is given when the test process has them: the harness's own
/// discovery and requirement switches, and the three it carries to its children itself
/// (`USER`, `LOGNAME`, `TMPDIR`). Nothing else of the test process's environment.
const RERUN_FORWARDED: [&str; 6] = [
    REQUIRE_VAR,
    WEZTERM_DIR_VAR,
    TIMEOUT_VAR,
    "USER",
    "LOGNAME",
    "TMPDIR",
];

/// The variables `/bin/sh` itself exports into the recording stand-in, not the caller's.
const SHELL_OWN: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];

/// Writes the recording `bwrap` stand-in at `dir/bwrap`: it writes its own environment to
/// `record` and exits `status`.
fn recording_bwrap(dir: &Path, record: &Path, status: u8) -> Result<PathBuf> {
    let bwrap = dir.join("bwrap");
    agentlemancer_testkit::write_executable(
        &bwrap,
        &format!(
            "#!/bin/sh\n/usr/bin/env > '{}'\nexit {status}\n",
            record.display()
        ),
    )?;
    Ok(bwrap)
}

/// The environment the stand-in recorded, less [`SHELL_OWN`].
fn recorded_env(record: &Path) -> Result<Vec<(String, String)>> {
    let text = fs::read_to_string(record)
        .with_context(|| format!("the recording bwrap never ran: {}", record.display()))?;
    Ok(text
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(key, _)| !SHELL_OWN.contains(key))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect())
}

/// This test binary, to be re-run in a cleared environment holding only `path` as `PATH`, the
/// [`RERUN_FORWARDED`] variables the test process has, and the [`SENTINELS`].
fn rerun_command(path: OsString) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.env_clear().env("PATH", path).envs(SENTINELS);
    for key in RERUN_FORWARDED {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    Ok(command)
}

/// Inside the re-run: fails unless its environment is exactly what [`rerun_command`] and
/// [`rerun_self`] gave it — no ambient root or credential of the outer test process.
fn assert_rerun_sealed() -> Result<()> {
    let unexpected: Vec<(String, String)> = std::env::vars_os()
        .map(|(key, value)| {
            (
                key.to_string_lossy().into_owned(),
                value.to_string_lossy().into_owned(),
            )
        })
        .filter(|(key, _)| {
            key != "PATH"
                && key != PROBE_VAR
                && !RERUN_FORWARDED.contains(&key.as_str())
                && !SENTINELS.iter().any(|(sentinel, _)| sentinel == key)
        })
        .collect();
    anyhow::ensure!(
        unexpected.is_empty(),
        "the re-run inherited the test process's environment: {unexpected:?}"
    );
    for (key, sentinel) in SENTINELS {
        anyhow::ensure!(
            std::env::var(key).as_deref() == Ok(sentinel),
            "the re-run's {key} is not its sentinel {sentinel}"
        );
    }
    Ok(())
}

/// Re-runs this test binary's `test` (with `--ignored` when it is ignored) as `command` (from
/// [`rerun_command`]), with [`PROBE_VAR`] naming `dir`, and fails unless that copy passed.
fn rerun_self(test: &str, ignored: bool, dir: &Path, mut command: Command) -> Result<String> {
    command
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(PROBE_VAR, dir)
        .stdin(Stdio::null());
    if ignored {
        command.arg("--ignored");
    }
    let output = command.output().context("re-running this test binary")?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    anyhow::ensure!(
        output.status.success() && stdout.contains("1 passed"),
        "the re-run {test} failed ({}):\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(stdout)
}

/// The `bwrap` preflight, a direct child of the test, runs with only its fixed `PATH`: the real
/// `live_sandbox::usable_bwrap` finds a recording stand-in first on the (re-run) test's `PATH`,
/// whose parent environment carries poisoned roots and a token, and the stand-in sees none of
/// them (bugfix-2 acceptance: the sealed preflight; s-built review F-4). Hermetic: no real
/// `bwrap`, no mux.
#[test]
fn the_bwrap_preflight_runs_with_only_its_fixed_path() -> Result<()> {
    if std::env::var_os(PROBE_VAR).is_some() {
        assert_rerun_sealed()?;
        return live_sandbox::usable_bwrap().map(drop);
    }
    let scratch = tempfile::tempdir()?;
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin)?;
    let record = scratch.path().join("preflight.env");
    recording_bwrap(&bin, &record, 0)?;
    let command = rerun_command(format!("{}:/usr/bin:/bin", bin.display()).into())?;
    rerun_self(
        "the_bwrap_preflight_runs_with_only_its_fixed_path",
        false,
        scratch.path(),
        command,
    )?;
    let env = recorded_env(&record)?;
    anyhow::ensure!(
        env == [("PATH".to_owned(), live_sandbox::PREFLIGHT_PATH.to_owned())],
        "the preflight's environment is only PATH={}, found {env:?}",
        live_sandbox::PREFLIGHT_PATH
    );
    Ok(())
}

/// The sandbox canary, a direct child of the test, runs with the harness's sealed environment:
/// the real `live_sandbox::prove_sandbox`, handed a recording `bwrap` stand-in that refuses the
/// write, from a (re-run) test whose parent environment carries poisoned roots and a token; the
/// stand-in sees the harness's private roots and none of the sentinels (bugfix-2 acceptance: the
/// sealed canary; s-built review F-4). Needs a private mux for the harness; no real `bwrap`.
#[test]
#[ignore = "the canary's sealing check needs a real private WezTerm mux for its harness"]
fn the_sandbox_canary_runs_with_the_harness_environment() -> Result<()> {
    if let Some(dir) = std::env::var_os(PROBE_VAR) {
        assert_rerun_sealed()?;
        return canary_probe(Path::new(&dir));
    }
    let scratch = tempfile::tempdir()?;
    // The test process's own `PATH`, which the re-run's harness searches for `WezTerm`.
    let command = rerun_command(std::env::var_os("PATH").unwrap_or_default())?;
    let stdout = rerun_self(
        "the_sandbox_canary_runs_with_the_harness_environment",
        true,
        scratch.path(),
        command,
    )?;
    if stdout.contains(CANARY_SKIPPED) {
        eprintln!("agentlemancer-e2e omp_sandbox: {CANARY_SKIPPED}");
    }
    Ok(())
}

/// What the re-run canary probe prints when no harness could start (a loud skip, as
/// `Harness::start`'s own).
const CANARY_SKIPPED: &str = "SKIPPED — the canary sealing check had no harness";

/// The re-run half of [`the_sandbox_canary_runs_with_the_harness_environment`].
fn canary_probe(dir: &Path) -> Result<()> {
    let Some(harness) = Harness::start()? else {
        println!("{CANARY_SKIPPED}");
        return Ok(());
    };
    let record = dir.join("canary.env");
    let bwrap = recording_bwrap(dir, &record, 1)?;
    let canary = dir.join("canary");
    live_sandbox::prove_sandbox(&harness, &bwrap, &canary)?;
    let env = recorded_env(&record)?;
    let value = |key: &str| {
        env.iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| PathBuf::from(value))
    };
    for (key, private) in [
        ("XDG_CONFIG_HOME", harness.xdg_config_dir()),
        ("XDG_DATA_HOME", harness.xdg_data_dir()),
        ("PI_CODING_AGENT_DIR", harness.omp_agent_dir()),
    ] {
        anyhow::ensure!(
            value(key).as_ref() == Some(&private),
            "the canary's {key} is the harness's {}, found {:?}",
            private.display(),
            value(key)
        );
    }
    anyhow::ensure!(
        value("HOME").is_some(),
        "the canary carries the harness's HOME: {env:?}"
    );
    let leaked: Vec<&(String, String)> = env
        .iter()
        .filter(|(key, value)| {
            SENTINELS
                .iter()
                .any(|(sentinel_key, sentinel)| key == sentinel_key && value == sentinel)
                || value.contains("parent-sentinel")
        })
        .collect();
    anyhow::ensure!(
        leaked.is_empty() && value("GH_TOKEN").is_none(),
        "the canary inherited the parent's sentinels: {leaked:?} (all: {env:?})"
    );
    Ok(())
}
