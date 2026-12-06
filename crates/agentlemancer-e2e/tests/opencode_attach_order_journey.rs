//! **J39 — an opencode attach pair inverted on disk reads Busy** (bugfix-2 slice 2, ADR-0039's
//! addendum).
//!
//! The deterministic oracle for issue #4 as re-diagnosed: the TUI plugin spawns two reporters for
//! one attach — the identity, then the level it read — and when the identity lands last the Card
//! read `Unknown · no signal ever` for the whole turn. Here the inversion is FORCED: a node TUI
//! host loads the INSTALLED `tui.js` (as J21's replay does) with the route naming the Session and
//! `state.session.status` answering `busy`, and its private `.mjs` copy spawns a gating wrapper
//! in place of agentlemancer. The wrapper holds the level-less attach on a gate — a FIFO it blocks on
//! — until the test has seen the levelled attach line on disk and released it, then `exec`s the
//! real `agentlemancer hook opencode`: `exec` keeps the pid and the start stamp. No fixed delay: the
//! hold lasts exactly as long as the levelled reporter takes to land, so the identity's reporter
//! normally stays well inside ADR-0039's 1 s prompt-start bound and its record carries `pid`.
//!
//! The journey fails, never passes, when the file's two attach lines are not physically inverted
//! (levelled first, the level-less line's pid lower): a pass then would prove nothing. A record
//! without `pid` — the hold outlasted the 1 s bound under load — fails naming that cause. Requires
//! `node`; without it the journey skips loudly, or fails under `AGENTLEMANCER_E2E_REQUIRE=1`.
//!
//! `#[ignore]`d like every journey.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::live_omp::{
    Control, start_traced_agentlemancer, unix_millis_now, wait_fresh_frame,
};
use agentlemancer_e2e::{Harness, PLAIN_LOOK, Placement, REQUIRE_VAR, agent_row};
use anyhow::{Context, Result, bail};
use serde_json::Value;

const SESSION: &str = "ses_j39root";

/// The stand-in opencode TUI process: argv `[tui.js, wrapper, session]`. It copies the INSTALLED
/// TUI plugin with `ARGV[0]` replaced by the wrapper, and loads it with the route on the Session
/// and opencode's store holding it `busy` — so `tui()` attaches it at once, the identity first
/// and the level `busy` on the same macrotask.
const HOST: &str = r#""use strict";
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const [tuiFile, wrapper, root] = process.argv.slice(2);
const work = path.dirname(wrapper);
const api = {
  event: { on() { return () => {}; } },
  route: { current: { name: "session", params: { sessionID: root } } },
  state: {
    path: { directory: process.cwd() },
    session: {
      get(id) { return id === root ? {} : undefined; },
      status(id) { return id === root ? { type: "busy" } : undefined; },
      permission() { return []; },
      question() { return []; },
    },
  },
  lifecycle: { onDispose() {} },
};
(async () => {
  const source = fs.readFileSync(tuiFile, "utf8");
  const match = source.match(/const ARGV = (\[[^\n]*\]);/);
  if (!match) throw new Error("no ARGV literal in the installed tui.js");
  const argv = JSON.parse(match[1]);
  argv[0] = wrapper;
  const mjs = path.join(work, "j39-tui.mjs");
  fs.writeFileSync(mjs, source.replace(match[0], "const ARGV = " + JSON.stringify(argv) + ";"));
  await (await import(url.pathToFileURL(mjs).href)).default.tui(api);
  console.log("j39 host ready");
  setInterval(() => {}, 1 << 30);
})().catch((error) => { console.log("j39 host failed: " + error); });
"#;

/// Holds the level-less attach's reporter on `gate` until it is released, then becomes the real
/// agentlemancer: same pid, same start stamp. A here-document, not a pipe: `exec` inside a pipeline
/// runs in a subshell, another pid. The FIFO is opened read-write, which on Linux never blocks;
/// the `released` mark is checked after it is open, so a release before or after the open both
/// let it through ([`Gate::release`]).
fn wrapper(agentlemancer: &Path, gate: &Gate) -> String {
    format!(
        r#"#!/bin/sh
payload=$(cat)
case "$payload" in
  *'"level"'*) ;;
  *'agentlemancer.session.attached'*)
    exec 3<>'{fifo}'
    [ -e '{released}' ] || read -r go <&3
    exec 3<&-
    ;;
esac
exec '{agentlemancer}' "$@" <<EOF
$payload
EOF
"#,
        fifo = gate.fifo.display(),
        released = gate.released.display(),
        agentlemancer = agentlemancer.display()
    )
}

/// The wrapper's gate: a FIFO and a `released` mark beside it. Dropping it releases, so a failed
/// journey leaves no wrapper blocked.
struct Gate {
    fifo: PathBuf,
    released: PathBuf,
}

impl Gate {
    /// The FIFO is made by the absolute system `mkfifo` in a cleared environment with only a
    /// system `PATH` and no stdin: a direct child of the test must not inherit its caller's
    /// executable search path, roots or credentials (s-built review F-1).
    fn new(work: &Path) -> Result<Self> {
        let fifo = work.join("gate.fifo");
        let made = Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(std::process::Stdio::null())
            .status()
            .context("running mkfifo")?;
        if !made.success() {
            bail!("mkfifo {} failed: {made}", fifo.display());
        }
        Ok(Self {
            fifo,
            released: work.join("gate.released"),
        })
    }

    /// Marks the gate released, then wakes a wrapper already blocked on it: the FIFO opened
    /// read-write (never blocking on Linux) takes one line. A wrapper that opens it later sees
    /// the mark and never reads.
    fn release(&self) -> Result<()> {
        std::fs::write(&self.released, "")
            .with_context(|| format!("marking {} released", self.released.display()))?;
        let mut fifo = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.fifo)
            .with_context(|| format!("opening {}", self.fifo.display()))?;
        fifo.write_all(b"go\n")
            .with_context(|| format!("releasing {}", self.fifo.display()))
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

fn skip_or_fail(reason: &str) -> Result<()> {
    if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
        bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
    }
    eprintln!("agentlemancer-e2e J39: SKIPPED — {reason}");
    Ok(())
}

fn on_path(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Whether `sidebar` draws the opencode agent as Busy (its harness column reads `oc`).
fn reads_busy(sidebar: &str) -> bool {
    agent_row(sidebar, CardState::Busy, "")
        .is_some_and(|row| row.split_whitespace().any(|word| word == "oc"))
}

/// The Session's attach lines, in physical order: `(has a level, pid)`.
fn attach_lines(harness: &Harness) -> Result<Vec<(bool, Option<u64>)>> {
    let file = harness
        .events_root()
        .join(format!("opencode-{SESSION}.jsonl"));
    let text = match std::fs::read_to_string(&file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", file.display())),
    };
    Ok(text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|record| record["kind"] == "agentlemancer.session.attached")
        .map(|record| (record.get("level").is_some(), record["pid"].as_u64()))
        .collect())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j39_an_attach_pair_inverted_on_disk_reads_busy() -> Result<()> {
    let Some(node) = on_path("node") else {
        return skip_or_fail("no node for the TUI host");
    };
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    harness.run_agentlemancer(&["integration", "install", "opencode", "--yes"])?;
    let tui = harness.data_dir().join("integrations/opencode-tui/tui.js");
    if !tui.is_file() {
        bail!("the install wrote no {}", tui.display());
    }
    let work = harness.data_dir().join("j39");
    std::fs::create_dir_all(&work)?;
    let host = work.join("host.cjs");
    std::fs::write(&host, HOST)?;
    // Declared after the harness, so it drops — and releases — before the harness tears down.
    let gate = Gate::new(&work)?;
    let gating = work.join("gating-agentlemancer");
    agentlemancer_testkit::write_executable(&gating, &wrapper(harness.agentlemancer_bin(), &gate))?;
    // A process whose `ucomm` is `opencode`: node, reached through a link of that name.
    let twin = work.join("opencode");
    std::os::unix::fs::symlink(&node, &twin).context("linking node as opencode")?;
    let trace = work.join("trace.jsonl");
    // EDITED (Arc 20 slice 5, ADR-0052): `reads_busy` reads the harness off M's
    // harness column (`oc`), which only plain draws since I24; the journey pins plain.
    harness.write_config(PLAIN_LOOK)?;
    let sidebar = start_traced_agentlemancer(&harness, &trace)?;

    let (twin, host, tui, gating) = (
        twin.to_string_lossy().into_owned(),
        host.to_string_lossy().into_owned(),
        tui.to_string_lossy().into_owned(),
        gating.to_string_lossy().into_owned(),
    );
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&twin, &host, &tui, &gating, SESSION],
    )?;
    harness.wait_for_text(pane, "the opencode TUI host to load the plugin", |text| {
        text.contains("j39 host ready")
    })?;

    // 1. The inversion is forced on state: the levelled attach lands while the identity's
    //    reporter is held, and only then is it released.
    let held_back = harness.wait_for("the levelled attach line on disk", |harness| {
        let lines = attach_lines(harness)?;
        Ok(lines.iter().any(|(levelled, _)| *levelled).then_some(lines))
    })?;
    if held_back.iter().any(|(levelled, _)| !levelled) {
        bail!("the gate did not hold the level-less attach back: {held_back:?}");
    }
    gate.release()?;

    // 2. The inversion was forced: both attach lines on disk, levelled first, the level-less
    //    line's pid lower. Anything else fails — a pass would prove nothing.
    let lines = harness.wait_for("both attach lines on disk", |harness| {
        let lines = attach_lines(harness)?;
        Ok((lines.len() >= 2).then_some(lines))
    })?;
    match lines.as_slice() {
        [(true, Some(levelled)), (false, Some(identity))] if identity < levelled => {
            eprintln!(
                "agentlemancer-e2e J39: inverted on disk — levelled pid {levelled} first, \
                 identity pid {identity} second"
            );
        }
        [(true, levelled), (false, identity)] if levelled.is_none() || identity.is_none() => bail!(
            "the inversion was forced but a reporter's record carries no `pid` (levelled \
             {levelled:?}, identity {identity:?}): its start stamp lay more than ADR-0039's 1 s \
             before its `at` — this machine was too loaded for the gate's hold to stay inside the \
             prompt-start bound, so this run proves nothing; rerun it on a quieter machine"
        ),
        other => bail!(
            "the inversion was not forced (want the levelled attach first and the level-less \
             one second with a lower pid, both stamped): {other:?}"
        ),
    }

    // 3. The sidebar reads the Card Busy, and still Busy after two more reconciles drawn.
    harness.wait_for_text(sidebar, "the inverted attach pair to read Busy", reads_busy)?;
    let held = |_: &Harness| -> Result<Control> { Ok(Control::Held) };
    for _ in 0..2 {
        let since = unix_millis_now()?;
        wait_fresh_frame(
            &harness,
            sidebar,
            &trace,
            since,
            Duration::from_secs(30),
            held,
        )?;
    }
    let after = harness.text(sidebar)?;
    if !reads_busy(&after) {
        bail!("the Card did not stay Busy over two more drawn reconciles:\n{after}");
    }

    // 4. `gentle doctor --explain` shows both pids.
    let report = harness.run_agentlemancer(&["doctor", "--explain", SESSION])?;
    for (_, pid) in &lines {
        let Some(pid) = pid else { continue };
        if !report.contains(&format!("pid {pid}")) {
            bail!("doctor --explain does not show pid {pid}:\n{report}");
        }
    }
    Ok(())
}
