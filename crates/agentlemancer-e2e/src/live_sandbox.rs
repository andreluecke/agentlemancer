//! The filesystem sandbox every live agent check runs its real agent in (bugfix-2 D8): J18's and
//! J19's real omp ([`crate::live_omp`]) and J40's real opencode, against the LOCAL model.
//!
//! The agent runs under `bwrap` ([`sandbox_argv`]): the whole file system read-only, private
//! `/tmp`, `/dev/shm` and `/run/user`, and only the harness's temp root writable, bound at its own
//! path so `/proc/<agent>/fd` names the paths the host sees. Only the agent goes inside — the test
//! and agentlemancer stay in the ancestor namespaces, from which the agent's fds stay readable. Each
//! live check proves its sandbox first ([`prove_sandbox`]). The accepted residuals (bugfix-2 G9):
//! the host `/dev` is bound (the tty must keep its name), so other ptys are writable; the network
//! namespace is shared (LOCAL is on the LAN), so abstract unix sockets stay reachable; reads are
//! not confined.
//!
//! Opted in (the LOCAL model named) and `bwrap` unusable is a failure naming `bwrap`, never a run
//! outside the sandbox.
//!
//! The preflight ([`usable_bwrap`]) and the canary ([`prove_sandbox`]) are direct children of the
//! test, not panes, so they would inherit the test process's whole environment; both are sealed
//! instead. The canary runs with the harness's sealed environment ([`Harness::seal_env`]) — the
//! one the pane the agent runs in has. The preflight runs before any harness exists, with a
//! cleared environment and only the fixed [`PREFLIGHT_PATH`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};

use crate::Harness;

/// The one variable the `bwrap` preflight runs with: system binaries only.
pub const PREFLIGHT_PATH: &str = "/usr/bin:/bin";

/// `bwrap` on the test process's own `PATH` (the children's `PATH` is sealed), the way the live
/// checks find their agent.
#[must_use]
pub fn bwrap() -> Option<PathBuf> {
    on_path("bwrap")
}

/// [`bwrap`], once its preflight `bwrap --ro-bind / / -- /bin/true` succeeded — which catches
/// unprivileged user namespaces being disabled. The preflight runs in a cleared environment with
/// only `PATH=`[`PREFLIGHT_PATH`] and no stdin.
///
/// # Errors
///
/// No `bwrap` on `PATH`, or a preflight that could not run or failed (its stderr verbatim).
pub fn usable_bwrap() -> Result<PathBuf> {
    let Some(bwrap) = bwrap() else {
        bail!("there is no `bwrap` on PATH");
    };
    let output = Command::new(&bwrap)
        .args(["--ro-bind", "/", "/", "--", "/bin/true"])
        .env_clear()
        .env("PATH", PREFLIGHT_PATH)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running the bwrap preflight {}", bwrap.display()))?;
    if !output.status.success() {
        bail!(
            "the bwrap preflight `{} --ro-bind / / -- /bin/true` failed ({}): {}",
            bwrap.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(bwrap)
}

/// The argv that runs `inner` under `bwrap`: everything read-only, the host `/dev` (so the
/// pane's tty keeps its name), private `/dev/shm`, `/tmp` and `/run/user`, and the harness's
/// temp root writable at its own path. The root lives under `/tmp`, so its bind follows
/// `--tmpfs /tmp`. No `--clearenv` (the pane's environment is already sealed) and no network
/// namespace (LOCAL is on the LAN).
#[must_use]
pub fn sandbox_argv(harness: &Harness, bwrap: &Path, inner: &[&str]) -> Vec<String> {
    let root = harness.layout().root.to_string_lossy().into_owned();
    let mut argv: Vec<String> = vec![bwrap.to_string_lossy().into_owned()];
    argv.extend(
        [
            "--ro-bind",
            "/",
            "/",
            "--dev-bind",
            "/dev",
            "/dev",
            "--tmpfs",
            "/dev/shm",
            "--tmpfs",
            "/tmp",
            "--tmpfs",
            "/run/user",
            "--bind",
            &root,
            &root,
            "--die-with-parent",
            "--",
        ]
        .map(str::to_owned),
    );
    argv.extend(inner.iter().map(|arg| (*arg).to_owned()));
    argv
}

/// The sandbox canary: `touch <canary>` under [`sandbox_argv`], run as a child of the test with
/// the harness's sealed environment ([`Harness::seal_env`]) and no stdin. `canary` must lie
/// outside the harness's root (the journeys pass one under `CARGO_TARGET_TMPDIR`).
///
/// # Errors
///
/// The canary could not be run, the touch succeeded, or the canary exists afterwards (it is
/// removed first): the sandbox does not confine writes.
pub fn prove_sandbox(harness: &Harness, bwrap: &Path, canary: &Path) -> Result<()> {
    let canary_arg = canary.to_string_lossy().into_owned();
    let argv = sandbox_argv(
        harness,
        bwrap,
        &["/bin/sh", "-c", "touch \"$1\"", "sh", &canary_arg],
    );
    let (program, rest) = argv
        .split_first()
        .context("the sandbox argv is never empty")?;
    let mut command = Command::new(program);
    command.args(rest).stdin(Stdio::null());
    harness.seal_env(&mut command);
    let output = command
        .output()
        .with_context(|| format!("running the sandbox canary {argv:?}"))?;
    if canary.exists() {
        let removed = std::fs::remove_file(canary);
        bail!(
            "the sandbox let `touch {}` through (removed: {removed:?})",
            canary.display()
        );
    }
    anyhow::ensure!(
        !output.status.success(),
        "the sandbox's `touch {}` exited 0, yet no file appeared",
        canary.display()
    );
    Ok(())
}

/// The first file named `name` on the test process's own `PATH`.
pub(crate) fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}
