//! Arc 13, criterion 12 — adversarial acceptance of THE generated omp extension.
//!
//! The bytes under test are exactly `plan_integration_install`'s `after` content, applied to a
//! temp agent root and loaded by a real `node` with a stubbed `pi` object. Nothing in the
//! extension's own reach is mocked: `child_process.spawn` is the real one (wrapped only to
//! COUNT calls), so a missing reporter yields a real asynchronous `ENOENT`, a reporter that
//! closes its stdin yields a real asynchronous `EPIPE` (measured: an unhandled one exits node
//! 1), and a reporter that never reads keeps a real pipe open. The reporter is a shell script
//! in the temp dir; the recording one writes each payload it receives to its own file.
//!
//! Hermetic: temp agent root, temp reporter, `env_clear` on node with only `PATH`, `HOME`
//! (the temp dir) and `WEZTERM_PANE` set — never `PI_CODING_AGENT_DIR`, never the real omp.
#![cfg(unix)]

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_agents::omp::Omp;
use agentlemancer_core::events_fold::{EventDetail, HookEventKind, TransitionKind};
use agentlemancer_core::ports::HarnessAdapter;
use tempfile::TempDir;

mod support;
use support::SYSTEM_KILL;

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

const PANE: &str = "4242";
const A: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";
const B: &str = "01a108cb-2222-4ddd-8eee-ffffffffffff";
const C: &str = "01a108ce-3333-4aaa-8bbb-000000000000";
const CWD: &str = "/w/proj";

/// The stubbed-`pi` driver. Argv: `<extension> <steps.json> <result.json> <linger|exit>`.
///
/// Wraps the real `spawn` to count calls, wraps the timer globals to count any the extension
/// arms, loads the extension the way omp does — as an ES module whose default export is the
/// factory (measured: omp 18.6.0 refuses a `CommonJS` factory) — calls every handler for
/// each step with `(event, ctx)` built from the step, and records: spawns per step, timers,
/// subscribed event names, and any synchronous throw or returned thenable. With `linger` it
/// keeps its own loop alive 1.5 s so an asynchronous `error` the extension failed to contain
/// crashes node (exit 1) instead of being lost at exit.
///
/// It also times what the extension owns, on node's own monotonic clock (`performance.now()`),
/// so no observer's scheduling enters a verdict: `own` in the result holds the import's wall time
/// and every synchronous call's own time (the factory, each handler): wall time less the thread's
/// waits for a CPU (`run_delay` in `/proc/thread-self/schedstat`, where Linux has it) and less the
/// reporter's fork/exec inside `spawn`; and `exit.json`, written by an `exit` listener registered at `finish` (after every
/// listener the extension registered before it), holds `finishedAt` and `exitAt`, so
/// `exitAt - finishedAt` is how long node lived on after the extension's last callback returned.
const DRIVER: &str = r#""use strict";
const cp = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const mod = require("node:module");
const [ext, stepsFile, resultFile, linger] = process.argv.slice(2);
const exitFile = path.join(path.dirname(resultFile), "exit.json");
const steps = JSON.parse(fs.readFileSync(stepsFile, "utf8"));
// How long this thread has waited for a CPU it was ready to use — preempted, or its cgroup
// throttled — in ms: run_delay, the second field of /proc/thread-self/schedstat. Load stretches
// it at will and none of it is the extension's. 0 where it cannot be read (not Linux).
function queuedMillis() {
  try {
    const delay = Number(fs.readFileSync("/proc/thread-self/schedstat", "utf8").split(" ")[1]);
    return Number.isFinite(delay) ? delay / 1e6 : 0;
  } catch (_) { return 0; }
}
const realSpawn = cp.spawn;
let spawns = 0;
// The reporter's fork/exec inside `spawn`, its own waits for a CPU taken out.
let spawnMillis = 0;
cp.spawn = function () {
  spawns += 1;
  const queuedBefore = queuedMillis();
  const started = performance.now();
  try { return realSpawn.apply(this, arguments); }
  finally { spawnMillis += performance.now() - started - (queuedMillis() - queuedBefore); }
};
mod.syncBuiltinESMExports();
const own = { importMillis: 0, callMillis: 0, slowestCall: null, slowestCallMillis: 0 };
function timed(label, fn) {
  const queuedBefore = queuedMillis();
  const spawnedBefore = spawnMillis;
  const started = performance.now();
  try { return fn(); }
  finally {
    const wall = performance.now() - started;
    const ms = wall - (queuedMillis() - queuedBefore) - (spawnMillis - spawnedBefore);
    own.callMillis += ms;
    if (ms > own.slowestCallMillis) { own.slowestCallMillis = ms; own.slowestCall = label; }
  }
}
let timers = 0;
const realTimers = { setTimeout, setInterval, setImmediate };
for (const name of Object.keys(realTimers)) {
  globalThis[name] = function () { timers += 1; return realTimers[name].apply(this, arguments); };
}
const handlers = {};
const pi = new Proxy({ on(name, fn) { (handlers[name] = handlers[name] || []).push(fn); } }, {
  get(target, key) { return key in target ? target[key] : function () {}; },
});
function ctxFrom(s) {
  const ctx = {};
  const sm = {};
  if (s.sessionThrows) sm.getSessionId = function () { throw new Error("hostile getSessionId"); };
  else if (s.sessionUndefined) sm.getSessionId = function () { return undefined; };
  else sm.getSessionId = function () { return s.session; };
  ctx.sessionManager = sm;
  if (s.cwdThrows) Object.defineProperty(ctx, "cwd", { get() { throw new Error("hostile cwd"); } });
  else if (!s.cwdUndefined) ctx.cwd = s.cwd;
  ctx.agent = { kind: s.kind || "main", id: s.kind === "sub" ? "FlexibleWhippet" : "main" };
  return ctx;
}
function eventFrom(s) {
  const e = { type: s.event };
  if (s.toolName !== undefined) e.toolName = s.toolName;
  if (s.willContinue !== undefined) e.willContinue = s.willContinue;
  if (s.toolNameThrows) Object.defineProperty(e, "toolName", { get() { throw new Error("hostile toolName"); } });
  if (s.toolNameUnserializable) e.toolName = { toJSON() { throw new Error("hostile toJSON"); } };
  if (s.toolNameBigInt) e.toolName = BigInt(7);
  return e;
}
function finish(result, code) {
  result.own = own;
  fs.writeFileSync(resultFile, JSON.stringify(result));
  const finishedAt = performance.now();
  process.on("exit", function () {
    try { fs.writeFileSync(exitFile, JSON.stringify({ finishedAt, exitAt: performance.now() })); } catch (_) {}
  });
  if (code !== 0) process.exit(code);
}
async function load() {
  // omp loads an extension as an ES module and takes its DEFAULT export as the factory
  // (measured, omp 18.6.0: a CommonJS `module.exports = function` file is refused with
  // "Extension does not export a valid factory function"). So does this driver.
  const mjs = path.join(path.dirname(resultFile), "agentlemancer-extension.mjs");
  fs.copyFileSync(ext, mjs);
  const started = performance.now();
  try { return await import(url.pathToFileURL(mjs).href); }
  finally { own.importMillis = performance.now() - started; }
}
(async () => {
  const ns = await load();
  if (typeof ns.default !== "function") return finish({ loadFailed: "no default-export factory" }, 5);
  timed("factory", function () { return ns.default(pi); });
  const perStep = [];
  for (const s of steps) {
    const before = spawns;
    for (const h of handlers[s.event] || []) {
      let r;
      try {
        const e = eventFrom(s);
        const ctx = ctxFrom(s);
        r = timed(s.event, function () { return h(e, ctx); });
      }
      catch (error) { return finish({ threw: String(error), event: s.event }, 3); }
      if (r && typeof r.then === "function") return finish({ thenable: s.event }, 4);
    }
    perStep.push(spawns - before);
  }
  finish({ spawns, perStep, timers, subscribed: Object.keys(handlers) }, 0);
  if (linger === "linger") realTimers.setTimeout(function () {}, 1500);
})().catch(function (error) { finish({ loadFailed: String(error) }, 5); });
"#;

/// How long node may run before the test sees `finish` (a prompt observer), or in all (a late
/// one), before it is killed: a hang guard over node's start, the import and the steps — the
/// driver's time, which load stretches at will; no verdict on the extension.
///
/// Measured spawn-to-exit (bugfix-1 slice 4, review round 1; 32 cores; every non-sensitivity run
/// of this file, the 1.5 s lingers included): at most 1.54 s idle (129 runs), 1.68 s under 128
/// CPU-bound processes, four times the cores (260 runs), 4.7 s inside a 4-CPU quota with 16
/// CPU-bound processes beside it (130 runs). 60 s is 13 times that worst.
const HANG_GUARD_SECS: u64 = 60;

/// How long node may run after the test sees `finish` (the result file) before it is killed: the
/// 1.5 s linger plus room. A kill guard only, sound because the test sees the file after it was
/// written; the hold itself is read off node's clock (`HELD_AFTER_FINISH_MILLIS`).
const AFTER_FINISH_SECS: u64 = 20;

/// The most synchronous time the extension may own in one run, on node's clock: the import's
/// wall time (its top-level code) plus every call's own time (the factory, each handler): wall
/// time less the thread's waits for a CPU and less the reporter's fork/exec. Before bugfix-1
/// slice 4's review, only `a_reporter_that_never_reads_does_not_hold_omp_open`'s 10 s from spawn
/// to exit bounded it; now every run is held to it.
///
/// Measured (same runs as `HANG_GUARD_SECS`): at most 3 ms idle, 20 ms under four times the
/// cores, 0.40 s in the quota (the import's wall time 0.40 s, its waits for a CPU kept; the calls
/// 99 ms). 5 s is 12 times that worst, and half the old bound.
/// `an_extension_whose_session_start_handler_blocks_is_caught` proves it red.
const OWN_SYNC_MILLIS: f64 = 5_000.0;

/// The bound a sensitivity test judges its mutated bytes by, for the hold after `finish` or the
/// extension's own synchronous time. What those tests prove is that a hold longer than the bound
/// is caught, which does not depend on the bound's size; the real bytes keep the production-sized
/// bounds ([`HELD_AFTER_FINISH_MILLIS`], [`OWN_SYNC_MILLIS`]).
const SENSITIVITY_BOUND_MILLIS: u64 = 1_000;

/// How long a sensitivity test's mutation holds node or blocks its thread: past
/// [`SENSITIVITY_BOUND_MILLIS`], and load only lengthens it.
const SENSITIVITY_HOLD_MILLIS: u64 = 1_500;

/// How long an observer sleeps between two looks at node's progress.
const POLL: Duration = Duration::from_millis(5);

/// The most of omp's thread one call into the extension — the factory, one handler — may take
/// *of its own*, on node's clock: wall time less the thread's waits for a CPU (`run_delay` in
/// `/proc/thread-self/schedstat`; where it cannot be read, nothing is subtracted and the bound is
/// wall-clock) and less the reporter's fork/exec inside `spawn`. What is left is the extension's
/// CPU and every wait it chose. The same measure and bound as `opencode_plugin_v2.rs`'s
/// `BLOCKED_HANDLER_MILLIS`; separate from `OWN_SYNC_MILLIS`, the run's whole budget, so one
/// slow call cannot hide under it (bugfix-1 saboteur S-14: a `report()` blocking 200 ms per event
/// passed the 5 s budget).
///
/// Measured, the slowest call of every `assert_survived` (bugfix-1 slice 4; 32 cores): at most
/// 0.82 ms idle (310 checks in 10 runs of this file), 9.8 ms under 128 CPU-bound processes, four
/// times the cores (620 checks in 20 runs); 50 ms is five times that worst. The 200 ms blocks of
/// `an_extension_whose_report_blocks_200_ms_is_caught` measured at least 200.6 ms idle and
/// 195.8 ms under that load. Inside a CPU quota a call can still lose whole 100 ms throttle
/// periods that `run_delay` does not count (the same residual `BLOCKED_HANDLER_MILLIS` records:
/// one call measured 98.7 ms there), so under a quota a red here can be throttling.
const BLOCKED_CALL_MILLIS: f64 = 50.0;

/// When the test looks at node's progress while it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Observer {
    /// Polls throughout: it starts `AFTER_FINISH_SECS` when it sees the result file.
    Prompt,
    /// Never looks at the result file while node runs, so only the hang guard applies: an
    /// observer as late as one can be, which no verdict may depend on.
    Late,
}

/// What the driver reported, plus node's exit code.
#[derive(Debug)]
struct Run {
    code: Option<i32>,
    result: serde_json::Value,
    stderr: String,
    /// `exitAt - finishedAt` from the driver's `exit.json`, both on node's clock; `None` when
    /// node was killed or never finished.
    held_after_finish: Option<Duration>,
    /// The world's bound on the hold after `finish`, which `exited_promptly_after_finish` judges
    /// `held_after_finish` by.
    held_after_finish_bound: Duration,
    /// The world's bound on the extension's own synchronous time, in milliseconds.
    own_sync_bound_millis: f64,
}

impl Run {
    fn per_step(&self) -> Vec<u64> {
        self.result["perStep"]
            .as_array()
            .map(|steps| steps.iter().filter_map(serde_json::Value::as_u64).collect())
            .unwrap_or_default()
    }

    /// The extension's own synchronous time in this run (the world's `own_sync_bound_millis`), in
    /// milliseconds.
    fn own_sync_millis(&self) -> f64 {
        let own = &self.result["own"];
        own["importMillis"].as_f64().unwrap_or(f64::INFINITY)
            + own["callMillis"].as_f64().unwrap_or(f64::INFINITY)
    }

    /// Node exited 0 and the driver finished every step: no synchronous throw, no returned
    /// promise, no load failure, and (when lingering) no uncontained asynchronous error; the
    /// extension's own synchronous time stayed under the world's bound, and no one call took
    /// `BLOCKED_CALL_MILLIS` of its own.
    fn assert_survived(&self, what: &str) {
        assert_eq!(
            self.code,
            Some(0),
            "{what}: node did not survive the extension: result {} stderr {}",
            self.result,
            self.stderr
        );
        assert!(
            self.result.get("perStep").is_some(),
            "{what}: the driver did not finish: {}",
            self.result
        );
        assert_eq!(
            self.result["timers"].as_u64(),
            Some(0),
            "{what}: the extension armed a timer"
        );
        assert!(
            self.own_sync_millis() < self.own_sync_bound_millis,
            "{what}: the extension blocked omp for {:.1} ms of its own: {}",
            self.own_sync_millis(),
            self.result["own"]
        );
        let slowest = self.result["own"]["slowestCallMillis"]
            .as_f64()
            .unwrap_or(f64::INFINITY);
        assert!(
            slowest < BLOCKED_CALL_MILLIS,
            "{what}: one call blocked omp's thread: {} took {slowest:.1} ms of its own (spawn and \
             waits for a CPU excluded)",
            self.result["own"]["slowestCall"]
        );
    }
}

/// `exitAt - <from>` in the `exit.json` node's `exit` listener wrote, both read off node's own
/// monotonic clock, so neither the test's scheduling nor its clock enters the difference; `None`
/// when there is no such record (node was killed, or never got as far as writing it).
fn held_between(exit_file: &Path, from: &str) -> Option<Duration> {
    let text = fs::read_to_string(exit_file).ok()?;
    let record: serde_json::Value = serde_json::from_str(&text).ok()?;
    let millis = record["exitAt"].as_f64()? - record[from].as_f64()?;
    Duration::try_from_secs_f64(millis / 1000.0).ok()
}

/// One hermetic world: a temp dir holding the agent root (with the generated extension
/// applied), the reporter script, the records directory and the driver.
struct World {
    dir: TempDir,
    /// The bound on node's life after the driver's `finish`: [`HELD_AFTER_FINISH_MILLIS`] for the
    /// real bytes.
    held_after_finish: Duration,
    /// The bound on the extension's own synchronous time: [`OWN_SYNC_MILLIS`] for the real bytes.
    own_sync_millis: f64,
}

/// Which reporter the extension's pinned argv names.
#[derive(Clone, Copy)]
enum Reporter {
    /// Writes each payload it receives to `records/<pid>.json` (atomically: `.part` then mv).
    Recording,
    /// A path that does not exist: the spawn fails with an asynchronous `ENOENT`.
    Missing,
    /// Closes its stdin at once and exits: the write fails with an asynchronous `EPIPE`.
    ClosesStdin,
    /// Records its pid, never reads stdin, exits after `millis` (a `sleep`).
    NeverReads { millis: u64 },
}

impl World {
    fn new(reporter: Reporter) -> (Self, PathBuf) {
        let dir = ok(TempDir::new(), "temp dir");
        let world = Self {
            dir,
            held_after_finish: Duration::from_millis(HELD_AFTER_FINISH_MILLIS),
            own_sync_millis: OWN_SYNC_MILLIS,
        };
        ok(fs::create_dir_all(world.records()), "records dir");
        let bin = world.dir.path().join("reporter");
        let script = match reporter {
            Reporter::Recording => Some(format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{records}/'$$.argv\ncat > '{records}/'$$.part && mv '{records}/'$$.part '{records}/'$$.json\n",
                records = world.records().display()
            )),
            Reporter::Missing => None,
            Reporter::ClosesStdin => Some("#!/bin/sh\nexec 0<&-\nexit 0\n".to_owned()),
            Reporter::NeverReads { millis } => Some(format!(
                "#!/bin/sh\necho $$ > '{records}/'$$.pid\nexec sleep {}.{:03}\n",
                millis / 1000,
                millis % 1000,
                records = world.records().display()
            )),
        };
        if let Some(script) = script {
            // node execs the reporter while sibling tests fork: never a descriptor of this
            // process holding it open for writing ("text file busy").
            ok(
                agentlemancer_testkit::write_executable(&bin, &script),
                "reporter script",
            );
        }
        let extension = world.install(&bin);
        (world, extension)
    }

    fn agent_root(&self) -> PathBuf {
        self.dir.path().join("agent")
    }

    fn records(&self) -> PathBuf {
        self.dir.path().join("records")
    }

    fn events_root(&self) -> PathBuf {
        self.dir.path().join("events")
    }

    /// Plans and applies the real install; returns the extension file it wrote. The bytes
    /// node loads are exactly the plan's `after`.
    fn install(&self, bin: &Path) -> PathBuf {
        let adapter = Omp::new(self.agent_root(), bin.to_path_buf(), self.events_root());
        let plan = ok(adapter.plan_integration_install(), "planning the install");
        ok(adapter.apply_integration(&plan), "applying the install");
        let path = self.agent_root().join("extensions/agentlemancer.js");
        let written = ok(fs::read_to_string(&path), "reading the extension");
        let after = plan
            .writes
            .iter()
            .find(|write| write.path == path)
            .map(|write| write.after.clone());
        assert_eq!(after.as_deref(), Some(written.as_str()));
        path
    }

    /// Runs the driver over `steps` with a prompt observer ([`Self::run_observed`]).
    fn run(&self, extension: &Path, steps: &serde_json::Value, linger: bool) -> Run {
        self.run_observed(extension, steps, linger, Observer::Prompt)
    }

    /// Runs the driver over `steps` and waits for node, bounded: a node that has not exited within
    /// `HANG_GUARD_SECS`, or (to a prompt observer) still runs `AFTER_FINISH_SECS` after it was
    /// seen to finish, is killed and reported as `code: None`.
    fn run_observed(
        &self,
        extension: &Path,
        steps: &serde_json::Value,
        linger: bool,
        observer: Observer,
    ) -> Run {
        let driver = self.dir.path().join("driver.cjs");
        ok(fs::write(&driver, DRIVER), "driver");
        let steps_file = self.dir.path().join("steps.json");
        ok(fs::write(&steps_file, steps.to_string()), "steps");
        let result_file = self.dir.path().join("result.json");
        let exit_file = self.dir.path().join("exit.json");
        for stale in [&result_file, &exit_file] {
            match fs::remove_file(stale) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("removing an earlier run's {}: {error:?}", stale.display()),
            }
        }
        let mut child = ok(
            Command::new("node")
                .arg(&driver)
                .arg(extension)
                .arg(&steps_file)
                .arg(&result_file)
                .arg(if linger { "linger" } else { "exit" })
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", self.dir.path())
                .env("WEZTERM_PANE", PANE)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn(),
            "node must be on PATH for criterion 12",
        );
        let mut seen_finished = false;
        let mut deadline = Instant::now() + Duration::from_secs(HANG_GUARD_SECS);
        let status = loop {
            if let Some(status) = ok(child.try_wait(), "waiting for node") {
                break Some(status);
            }
            if observer == Observer::Prompt && !seen_finished && result_file.exists() {
                seen_finished = true;
                deadline = Instant::now() + Duration::from_secs(AFTER_FINISH_SECS);
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(POLL);
        };
        let held_after_finish = status.and(held_between(&exit_file, "finishedAt"));
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut pipe, &mut stderr);
        }
        let result = fs::read_to_string(&result_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(serde_json::Value::Null);
        Run {
            code: status.and_then(|status| status.code()),
            result,
            stderr,
            held_after_finish,
            held_after_finish_bound: self.held_after_finish,
            own_sync_bound_millis: self.own_sync_millis,
        }
    }

    /// Waits (bounded, on state) until `count` complete payload records exist; returns them.
    fn records_json(&self, count: usize) -> Vec<serde_json::Value> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let records: Vec<serde_json::Value> = ok(fs::read_dir(self.records()), "records")
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
                .filter_map(|path| fs::read_to_string(path).ok())
                .map(|text| {
                    ok(
                        serde_json::from_str(&text),
                        "a payload must be one JSON object",
                    )
                })
                .collect();
            if records.len() >= count || Instant::now() > deadline {
                return records;
            }
            std::thread::sleep(POLL);
        }
    }

    fn argv_records(&self) -> Vec<Vec<String>> {
        ok(fs::read_dir(self.records()), "records")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "argv"))
            .filter_map(|path| fs::read_to_string(path).ok())
            .map(|text| text.lines().map(str::to_owned).collect())
            .collect()
    }
}

/// A main-context step: `event` for Session `session` in [`CWD`].
fn step(event: &str, session: &str) -> serde_json::Value {
    serde_json::json!({ "event": event, "session": session, "cwd": CWD })
}

fn with(mut base: serde_json::Value, extra: &serde_json::Value) -> serde_json::Value {
    if let (Some(base), Some(extra)) = (base.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            base.insert(key.clone(), value.clone());
        }
    }
    base
}

/// What the fold makes of one recorded payload: its wire `type` through
/// `HookEventKind::from_wire`, its `toolName` as the detail.
fn folded(record: &serde_json::Value) -> Option<TransitionKind> {
    let kind = HookEventKind::from_wire(record["type"].as_str().unwrap_or_default());
    kind.transition_with_detail(EventDetail {
        note: None,
        tool: record["toolName"].as_str(),
        aborted: false,
        level: None,
    })
}

/// The main Session's whole lifecycle, through the real reporter spawn: every reported event
/// arrives as one payload carrying identity, folder, pane and kind (and `toolName` on
/// `tool_execution_start`, ask or not); `agent_end` with `willContinue: true` is not
/// reported; `session_switch`/`session_branch` carry the NEW id; and the fold reads each
/// payload as the payload contract says.
#[test]
fn the_main_lifecycle_reaches_the_reporter_as_the_payload_contract_says() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([
        step("session_start", A),
        step("agent_start", A),
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolName": "read"})
        ),
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolName": "ask"})
        ),
        with(
            step("tool_execution_end", A),
            &serde_json::json!({"toolName": "read"})
        ),
        step("tool_approval_requested", A),
        with(
            step("agent_end", A),
            &serde_json::json!({"willContinue": true})
        ),
        with(
            step("agent_end", A),
            &serde_json::json!({"willContinue": false})
        ),
        step("session_switch", B),
        step("session_branch", C),
        step("session_shutdown", C),
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("main lifecycle");
    assert_eq!(run.per_step(), vec![1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1]);
    let records = world.records_json(10);
    assert_eq!(records.len(), 10, "{records:?}");
    for record in &records {
        assert_eq!(record["directory"], CWD, "{record}");
        assert_eq!(record["pane"], PANE, "{record}");
    }
    let seen: BTreeSet<(String, String, Option<String>)> = records
        .iter()
        .map(|record| {
            (
                record["type"].as_str().unwrap_or_default().to_owned(),
                record["session"].as_str().unwrap_or_default().to_owned(),
                record["toolName"].as_str().map(str::to_owned),
            )
        })
        .collect();
    let expected: BTreeSet<(String, String, Option<String>)> = [
        ("session_start", A, None),
        ("agent_start", A, None),
        ("tool_execution_start", A, Some("read")),
        ("tool_execution_start", A, Some("ask")),
        ("tool_execution_end", A, None),
        ("tool_approval_requested", A, None),
        ("agent_end", A, None),
        ("session_switch", B, None),
        ("session_branch", C, None),
        ("session_shutdown", C, None),
    ]
    .into_iter()
    .map(|(kind, session, tool)| (kind.to_owned(), session.to_owned(), tool.map(str::to_owned)))
    .collect();
    assert_eq!(seen, expected);
    for record in &records {
        let expected = match (record["type"].as_str(), record["toolName"].as_str()) {
            (Some("session_start" | "session_switch" | "session_branch"), _) => {
                Some(TransitionKind::Started)
            }
            (Some("agent_start"), _) => Some(TransitionKind::PromptSubmitted),
            (Some("tool_execution_start"), Some("ask")) | (Some("tool_approval_requested"), _) => {
                Some(TransitionKind::AttentionRequested)
            }
            (Some("tool_execution_start"), _) => None,
            (Some("tool_execution_end"), _) => Some(TransitionKind::ToolUsed),
            (Some("agent_end"), _) => Some(TransitionKind::Finished),
            (Some("session_shutdown"), _) => Some(TransitionKind::Ended),
            other => panic!("unexpected record kind {other:?}"),
        };
        assert_eq!(folded(record), expected, "{record}");
    }
}

/// Every spawn runs the pinned reporter argv — the one-way-door command line every Harness
/// shares — and nothing else: `<bin> hook omp --events-root <root>`.
#[test]
fn every_spawn_runs_the_pinned_reporter_argv() {
    let (world, extension) = World::new(Reporter::Recording);
    let run = world.run(
        &extension,
        &serde_json::json!([step("session_start", A)]),
        true,
    );
    run.assert_survived("argv");
    let _ = world.records_json(1);
    let expected = vec![
        "hook".to_owned(),
        "omp".to_owned(),
        "--events-root".to_owned(),
        world.events_root().display().to_string(),
    ];
    assert_eq!(world.argv_records(), vec![expected]);
}

/// Never subscribe `tool_call` (fails closed, blocks the user's tool 30 s) nor any other
/// veto-capable or content-carrying stream.
#[test]
fn the_extension_never_subscribes_a_blocking_or_content_event() {
    let (world, extension) = World::new(Reporter::Recording);
    let run = world.run(&extension, &serde_json::json!([]), false);
    run.assert_survived("subscriptions");
    let subscribed: Vec<&str> = run.result["subscribed"]
        .as_array()
        .map(|names| names.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    for forbidden in [
        "tool_call",
        "tool_result",
        "message_start",
        "message_update",
        "message_end",
        "input",
    ] {
        assert!(
            !subscribed.contains(&forbidden),
            "subscribed {forbidden}: {subscribed:?}"
        );
    }
    for required in [
        "session_start",
        "session_switch",
        "session_branch",
        "agent_start",
        "tool_execution_start",
        "tool_execution_end",
        "tool_approval_requested",
        "agent_end",
        "session_shutdown",
    ] {
        assert!(
            subscribed.contains(&required),
            "missing {required}: {subscribed:?}"
        );
    }
}

/// A `kind: "sub"` context never spawns anything, for any event; the main Session in the
/// same process still reports.
#[test]
fn a_subagent_context_never_reaches_the_reporter() {
    let (world, extension) = World::new(Reporter::Recording);
    let sub = serde_json::json!({"kind": "sub"});
    let steps = serde_json::json!([
        with(step("session_start", C), &sub),
        with(step("agent_start", C), &sub),
        with(
            with(step("tool_execution_start", C), &sub),
            &serde_json::json!({"toolName": "ask"})
        ),
        with(step("tool_execution_end", C), &sub),
        with(step("tool_approval_requested", C), &sub),
        with(step("agent_end", C), &sub),
        with(step("session_shutdown", C), &sub),
        step("session_start", A),
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("subagent");
    assert_eq!(run.per_step(), vec![0, 0, 0, 0, 0, 0, 0, 1]);
    let records = world.records_json(1);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["session"], A);
}

/// Malformed and hostile contexts: an undefined, non-string, empty or throwing session id,
/// an undefined or throwing `cwd` — no event, no throw, no crash.
#[test]
fn a_malformed_or_hostile_context_writes_nothing_and_never_throws() {
    let (world, extension) = World::new(Reporter::Recording);
    let base = step("session_start", A);
    let steps = serde_json::json!([
        with(base.clone(), &serde_json::json!({"sessionUndefined": true})),
        with(base.clone(), &serde_json::json!({"session": 42})),
        with(base.clone(), &serde_json::json!({"session": null})),
        with(base.clone(), &serde_json::json!({"session": ""})),
        with(base.clone(), &serde_json::json!({"sessionThrows": true})),
        with(base.clone(), &serde_json::json!({"cwdUndefined": true})),
        with(base.clone(), &serde_json::json!({"cwd": 7})),
        with(base, &serde_json::json!({"cwdThrows": true})),
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("malformed context");
    assert_eq!(run.per_step(), vec![0; 8]);
}

/// Hostile event payloads: a throwing `toolName` getter, a `toolName` whose serialisation
/// throws, a `BigInt` one — contained, and never a payload with a non-string tool name.
#[test]
fn a_hostile_event_payload_is_contained() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolNameThrows": true})
        ),
        with(
            step("tool_execution_end", A),
            &serde_json::json!({"toolNameThrows": true})
        ),
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolNameUnserializable": true})
        ),
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolNameBigInt": true})
        ),
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("hostile event");
    let per_step = run.per_step();
    assert_eq!(
        per_step[2], 0,
        "an unserialisable field must not be written"
    );
    let written: u64 = per_step.iter().sum();
    let records = world.records_json(usize::try_from(written).unwrap_or(usize::MAX));
    for record in records {
        assert!(
            record
                .get("toolName")
                .is_none_or(serde_json::Value::is_string),
            "{record}"
        );
    }
}

/// Three `session_start`s in a row are three spawns and three payloads: no state kept.
#[test]
fn repeated_events_are_separate_spawns() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([
        step("session_start", A),
        step("session_start", A),
        step("session_start", A)
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("repeated");
    assert_eq!(run.per_step(), vec![1, 1, 1]);
    assert_eq!(world.records_json(3).len(), 3);
}

/// The reporter executable is missing: the spawn's asynchronous `ENOENT` (and the stdin
/// error that follows) are contained — node lives on through the linger window.
#[test]
fn a_missing_reporter_never_crashes_omp() {
    let (world, extension) = World::new(Reporter::Missing);
    let steps = serde_json::json!([
        step("session_start", A),
        step("agent_start", A),
        step("session_shutdown", A)
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("missing reporter");
    assert_eq!(run.per_step(), vec![1, 1, 1]);
}

/// The reporter closes its stdin at once: the write's asynchronous `EPIPE` is contained.
/// (Measured on this image: the same spawn without a stdin `error` listener exits node 1.)
#[test]
fn a_reporter_that_closes_stdin_never_crashes_omp() {
    let (world, extension) = World::new(Reporter::ClosesStdin);
    let steps = serde_json::json!([
        step("session_start", A),
        with(
            step("tool_execution_start", A),
            &serde_json::json!({"toolName": "ask"})
        ),
        step("session_shutdown", A)
    ]);
    let run = world.run(&extension, &steps, true);
    run.assert_survived("EPIPE");
    assert_eq!(run.per_step(), vec![1, 1, 1]);
}

/// The longest node may live after the driver's `finish` (the extension's last callback returned)
/// while the reporter it spawned lives on, read off node's clock: the property
/// `a_reporter_that_never_reads_does_not_hold_omp_open` proves.
///
/// It was 10 s from before node started, as the test saw it, which charged the extension with
/// node's start, its import and the step — the driver's time, which load stretches (a loaded
/// review container measured 10.45 s there) — and let the verdict depend on when the test looked.
/// Measured finish-to-exit of that test (bugfix-1 slice 4, review round 1; 32 cores): at most
/// 0.45 ms idle (5 runs), 9.9 ms under four times the cores (10 runs), 0.45 ms in the 4-CPU quota
/// (5 runs); 5 s is 500 times that worst and half the old bound. The extension's synchronous share
/// is `OWN_SYNC_MILLIS`'s. `an_extension_that_waits_for_its_reporter_is_caught` and its
/// late-observer twin prove it red.
const HELD_AFTER_FINISH_MILLIS: u64 = 5_000;

impl Run {
    /// Node exited by itself within the world's bound (`HELD_AFTER_FINISH_MILLIS` for the real
    /// bytes) of the driver's `finish`: false when it was held longer, killed, or never finished.
    fn exited_promptly_after_finish(&self) -> bool {
        self.held_after_finish
            .is_some_and(|held| held < self.held_after_finish_bound)
    }
}

/// Signals every reporter that recorded its pid in `world`, through the system `kill`, and waits,
/// bounded, until none can still run (a zombie left by a non-reaping PID 1 counts as gone,
/// `agentlemancer_testkit::can_still_run`). A survivor fails the test.
fn kill_reporters(world: &World) {
    let killed = kill_reporters_with(world, Path::new(SYSTEM_KILL));
    support::wait_until_gone(&killed, Duration::from_secs(HANG_GUARD_SECS));
}

/// [`kill_reporters`]' signal through `kill_bin` (the boundary test: a recording stand-in); the
/// shared [`support::kill_recorded_reporters`]. Returns the pids signalled.
fn kill_reporters_with(world: &World, kill_bin: &Path) -> Vec<u32> {
    support::kill_recorded_reporters(&world.records(), kill_bin)
}

#[test]
fn the_reporter_cleanup_signals_through_the_system_kill_with_nothing_of_ours() {
    assert!(
        Path::new(SYSTEM_KILL).is_absolute(),
        "nothing planted on a PATH may receive a reporter's pid: {SYSTEM_KILL}"
    );
    let (world, _extension) = World::new(Reporter::Recording);
    ok(
        fs::write(world.records().join("1.pid"), "4194999\n"),
        "a reporter's pid record",
    );
    let root = world.dir.path();
    let stand_in = root.join("stand-in-kill");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\0' \"$@\" > '{root}/kill.argv'\n/usr/bin/env > '{root}/kill.env'\n",
        root = root.display()
    );
    // Never a descriptor of this test process holding the script open while a sibling test forks
    // ("text file busy").
    ok(
        agentlemancer_testkit::write_executable(&stand_in, &script),
        "writing the stand-in kill",
    );

    kill_reporters_with(&world, &stand_in);

    let argv = ok(
        fs::read_to_string(root.join("kill.argv")),
        "the stand-in's argv",
    );
    let argv: Vec<&str> = argv.split('\0').filter(|arg| !arg.is_empty()).collect();
    assert_eq!(argv, ["--", "4194999"]);
    // `sh` itself adds `PWD` and `SHLVL`, and `/usr/bin/env` is started with `_` naming it.
    let env = ok(
        fs::read_to_string(root.join("kill.env")),
        "the stand-in's env",
    );
    for line in env.lines() {
        let name = line.split_once('=').map_or(line, |(name, _)| name);
        assert!(
            ["PWD", "SHLVL", "_", "OLDPWD"].contains(&name),
            "{name} reached the cleanup's kill:\n{env}"
        );
    }
}

/// A reporter that never reads and never exits does not hold omp: with no linger, node
/// exits 0 on its own, promptly after the driver's `finish`, while the reporter lives.
#[test]
fn a_reporter_that_never_reads_does_not_hold_omp_open() {
    let (world, extension) = World::new(Reporter::NeverReads { millis: 600_000 });
    let run = world.run(
        &extension,
        &serde_json::json!([step("session_start", A)]),
        false,
    );
    kill_reporters(&world);
    run.assert_survived("never-reading reporter");
    assert_eq!(run.per_step(), vec![1]);
    assert!(
        run.exited_promptly_after_finish(),
        "node was held after finish: {:?} (killed or never finished when None)",
        run.held_after_finish
    );
}

/// The installed bytes without `child.unref()`, run against a never-reading reporter that exits
/// after [`SENSITIVITY_HOLD_MILLIS`], judged by a [`SENSITIVITY_BOUND_MILLIS`] bound on the hold
/// after `finish`: node is held until the reporter exits. Returns the hold's length in
/// milliseconds.
fn referenced_reporter_run(observer: Observer) -> (Run, u64) {
    let millis = SENSITIVITY_HOLD_MILLIS;
    let (mut world, extension) = World::new(Reporter::NeverReads { millis });
    world.held_after_finish = Duration::from_millis(SENSITIVITY_BOUND_MILLIS);
    let source = ok(fs::read_to_string(&extension), "installed extension");
    assert!(
        source.contains("      child.unref();\n"),
        "the mutation point moved"
    );
    ok(
        fs::write(&extension, source.replace("      child.unref();\n", "")),
        "the referenced-child extension",
    );
    let run = world.run_observed(
        &extension,
        &serde_json::json!([step("session_start", A)]),
        false,
        observer,
    );
    kill_reporters(&world);
    (run, millis)
}

/// The bound's own sensitivity: a copy of the installed bytes that leaves its reporter child
/// referenced (no `child.unref()`) holds node until the reporter exits, and is caught.
#[test]
fn an_extension_that_waits_for_its_reporter_is_caught() {
    let (run, millis) = referenced_reporter_run(Observer::Prompt);
    run.assert_survived("referenced child");
    assert!(
        !run.exited_promptly_after_finish(),
        "a reporter holding node for {millis} ms went unnoticed: held {:?} after finish",
        run.held_after_finish
    );
}

/// The same finite over-bound hold, seen by an observer that never looks until node has exited:
/// the hold is read off node's clock, so the verdict cannot depend on when the test looked.
#[test]
fn an_extension_that_waits_for_its_reporter_is_caught_by_a_late_observer() {
    let (run, millis) = referenced_reporter_run(Observer::Late);
    run.assert_survived("referenced child, late observer");
    assert!(
        !run.exited_promptly_after_finish(),
        "a reporter holding node for {millis} ms went unnoticed by a late observer: held {:?}",
        run.held_after_finish
    );
}

/// The extension's own synchronous time is bounded too: a copy whose `session_start` handler
/// blocks the thread past the world's bound is caught, though node exits at once after it.
#[test]
fn an_extension_whose_session_start_handler_blocks_is_caught() {
    const HANDLER: &str = "pi.on(\"session_start\", function (_e, ctx) { ";
    let (mut world, extension) = World::new(Reporter::Recording);
    world.own_sync_millis = Duration::from_millis(SENSITIVITY_BOUND_MILLIS).as_secs_f64() * 1_000.0;
    let source = ok(fs::read_to_string(&extension), "installed extension");
    assert!(source.contains(HANDLER), "the mutation point moved");
    let block = format!(
        "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, {SENSITIVITY_HOLD_MILLIS}); "
    );
    ok(
        fs::write(
            &extension,
            source.replace(HANDLER, &format!("{HANDLER}{block}")),
        ),
        "the blocking extension",
    );
    let run = world.run_observed(
        &extension,
        &serde_json::json!([step("session_start", A)]),
        false,
        Observer::Late,
    );
    let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run.assert_survived("blocking session_start");
    }));
    let message = verdict.err().map(|payload| {
        payload
            .downcast_ref::<String>()
            .cloned()
            .unwrap_or_default()
    });
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("the extension blocked omp")),
        "a session_start handler blocking past the bound went unnoticed: {message:?} {}",
        run.result["own"]
    );
}

/// The per-call bound's own sensitivity: a copy of the installed bytes whose `report()` blocks
/// 200 ms at its start — once asleep, once spinning on CPU time — is caught by
/// `BLOCKED_CALL_MILLIS`, though the run's whole own time stays far under `OWN_SYNC_MILLIS`.
#[test]
fn an_extension_whose_report_blocks_200_ms_is_caught() {
    const REPORT: &str = "  function report(kind, ctx, tool, aborted) {\n    try {\n";
    // The spin counts CPU time, not wall time (a wall-clock spin does less work the more it is
    // preempted): the thread's where node has `process.threadCpuUsage`, else the process's.
    for (how, block) in [
        (
            "synchronous sleep",
            "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 200);",
        ),
        (
            "busy-wait",
            "var usage = typeof process.threadCpuUsage === 'function' \
             ? function () { return process.threadCpuUsage(); } \
             : function () { return process.cpuUsage(); }; \
             var cpu = function () { var u = usage(); return (u.user + u.system) / 1000; }; \
             var until = cpu() + 200; while (cpu() < until) {}",
        ),
    ] {
        let (world, extension) = World::new(Reporter::Recording);
        let source = ok(fs::read_to_string(&extension), "installed extension");
        assert_eq!(
            source.matches(REPORT).count(),
            1,
            "the mutation point moved"
        );
        ok(
            fs::write(
                &extension,
                source.replace(REPORT, &format!("{REPORT}      {block}\n")),
            ),
            "the blocking extension",
        );
        let run = world.run(
            &extension,
            &serde_json::json!([step("session_start", A)]),
            false,
        );
        let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run.assert_survived(how);
        }));
        let message = verdict.err().map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        });
        assert!(
            message
                .as_deref()
                .is_some_and(|m| m.contains("one call blocked omp's thread")),
            "{how}: a report() blocking 200 ms went unnoticed: {message:?} {}",
            run.result["own"]
        );
    }
}

/// The extension's session-id guard at its edge: an id of 255 or 256 characters is reported with
/// exactly that id, one of 257 is not reported at all.
#[test]
fn a_session_id_of_up_to_256_characters_is_reported_and_257_is_not() {
    for (length, reported) in [(255, true), (256, true), (257, false)] {
        let session = format!("{A}{}", "x".repeat(length - A.len()));
        assert_eq!(session.chars().count(), length);
        let (world, extension) = World::new(Reporter::Recording);
        let run = world.run(
            &extension,
            &serde_json::json!([step("session_start", &session)]),
            false,
        );
        run.assert_survived(&format!("a {length}-character session id"));
        if reported {
            assert_eq!(run.per_step(), vec![1], "{length}: one spawn");
            let records = world.records_json(1);
            assert_eq!(records.len(), 1, "{length}: {records:?}");
            assert_eq!(
                records[0]["session"].as_str(),
                Some(session.as_str()),
                "{length}: the reporter got exactly the id"
            );
        } else {
            assert_eq!(run.per_step(), vec![0], "{length}: no spawn");
            assert_eq!(
                ok(fs::read_dir(world.records()), "records").count(),
                0,
                "{length}: nothing reached a reporter"
            );
        }
    }
}

// ---- Arc 14, criterion 42: the omp extension stamps a proved abort, and only one ---------------------

/// The exact Arc 13 payload bytes of an `agent_end` for `A`: the shipped four fields.
fn plain_agent_end_bytes() -> String {
    format!(r#"{{"session":"{A}","type":"agent_end","directory":"{CWD}","pane":"{PANE}"}}"#)
}

/// The raw stdin bytes of every recorded payload.
fn raw_records(world: &World, count: usize) -> Vec<String> {
    let _ = world.records_json(count);
    let mut raw: Vec<String> = ok(fs::read_dir(world.records()), "records")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .filter_map(|path| fs::read_to_string(path).ok())
        .collect();
    raw.sort();
    raw
}

/// Runs the REAL installed extension through the unchanged [`DRIVER`], behind a one-file ES
/// module shim that hands every `agent_end` handler the `messages` array omp 18.8.6 puts on the
/// event (6b987081/M29/M30) — or, with `{"messagesThrows": true}`, a hostile getter. The shim
/// wraps `pi.on` only; every other call, the timers count and the subscription list are the
/// extension's own.
fn stamped_run(
    world: &World,
    extension: &Path,
    steps: &serde_json::Value,
    inject: &serde_json::Value,
) -> Run {
    let real = world.dir.path().join("real-agentlemancer-extension.mjs");
    ok(fs::copy(extension, &real), "copying the real extension");
    let inject_file = world.dir.path().join("inject.json");
    ok(fs::write(&inject_file, inject.to_string()), "inject");
    let shim = world.dir.path().join("messages-shim.js");
    let real_url = format!("file://{}", real.display());
    let shim_source = format!(
        r#"import real from {real_url:?};
import fs from "node:fs";
const inject = JSON.parse(fs.readFileSync({inject:?}, "utf8"));
export default function (pi) {{
  const shimmed = new Proxy(pi, {{
    get(target, key) {{
      if (key !== "on") return target[key];
      return (name, fn) => target.on(name, (event, ctx) => {{
        if (name === "agent_end") {{
          if (inject.messagesThrows) Object.defineProperty(event, "messages", {{ get() {{ throw new Error("hostile messages"); }} }});
          else if ("messages" in inject) event.messages = inject.messages;
        }}
        return fn(event, ctx);
      }});
    }},
  }});
  return real(shimmed);
}}
"#,
        inject = inject_file.display().to_string(),
    );
    ok(fs::write(&shim, shim_source), "messages shim");
    world.run(&shim, steps, false)
}

fn agent_end_messages(messages: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "messages": messages })
}

#[test]
fn the_installed_extension_carries_the_omp_v3_marker_under_the_shared_prefix() {
    let (_world, extension) = World::new(Reporter::Recording);
    let text = ok(fs::read_to_string(&extension), "extension");
    assert_eq!(
        text.lines().next(),
        Some("// agentlemancer-integration omp-v3")
    );
}

#[test]
fn a_proved_abort_adds_exactly_one_aborted_true_to_the_agent_end_payload() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([step("agent_end", A)]);
    let run = stamped_run(
        &world,
        &extension,
        &steps,
        &agent_end_messages(&serde_json::json!([
            { "role": "user", "content": "go" },
            { "role": "assistant", "stopReason": "aborted" }
        ])),
    );
    run.assert_survived("proved abort");
    assert_eq!(
        raw_records(&world, 1),
        [format!(
            r#"{{"session":"{A}","type":"agent_end","directory":"{CWD}","pane":"{PANE}","aborted":true}}"#
        )]
    );
}

#[test]
fn every_other_shape_leaves_the_agent_end_payload_byte_identical() {
    for messages in [
        serde_json::Value::Null,
        serde_json::json!("aborted"),
        serde_json::json!({ "role": "assistant", "stopReason": "aborted" }),
        serde_json::json!([]),
        serde_json::json!([{ "role": "user", "stopReason": "aborted" }]),
        serde_json::json!([{ "role": "assistant", "stopReason": "stop" }]),
        serde_json::json!([{ "role": "assistant", "stopReason": "error" }]),
        serde_json::json!([{ "role": "assistant", "stopReason": "Aborted" }]),
        serde_json::json!([{ "role": "assistant", "stopReason": true }]),
        serde_json::json!([{ "role": "assistant" }]),
        serde_json::json!([
            { "role": "assistant", "stopReason": "aborted" },
            { "role": "assistant", "stopReason": "stop" }
        ]),
    ] {
        let (world, extension) = World::new(Reporter::Recording);
        let run = stamped_run(
            &world,
            &extension,
            &serde_json::json!([step("agent_end", A)]),
            &agent_end_messages(&messages),
        );
        run.assert_survived("no stamp");
        assert_eq!(
            raw_records(&world, 1),
            [plain_agent_end_bytes()],
            "{messages}"
        );
    }
    let (world, extension) = World::new(Reporter::Recording);
    let run = world.run(
        &extension,
        &serde_json::json!([step("agent_end", A)]),
        false,
    );
    run.assert_survived("no messages key");
    assert_eq!(raw_records(&world, 1), [plain_agent_end_bytes()]);
}

#[test]
fn a_hostile_messages_getter_is_contained_and_stamps_nothing() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([step("agent_end", A)]);
    let run = stamped_run(
        &world,
        &extension,
        &steps,
        &serde_json::json!({ "messagesThrows": true }),
    );
    run.assert_survived("hostile messages");
    for record in raw_records(&world, 0) {
        assert!(!record.contains("aborted"), "{record}");
    }
}

#[test]
fn a_will_continue_agent_end_is_never_stamped_because_it_is_never_reported() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([with(
        step("agent_end", A),
        &serde_json::json!({ "willContinue": true })
    )]);
    let run = stamped_run(
        &world,
        &extension,
        &steps,
        &agent_end_messages(&serde_json::json!([
            { "role": "assistant", "stopReason": "aborted" }
        ])),
    );
    run.assert_survived("willContinue");
    assert_eq!(run.per_step(), vec![0]);
}

#[test]
fn the_stamp_adds_no_subscription_and_no_timer() {
    let (world, extension) = World::new(Reporter::Recording);
    let steps = serde_json::json!([step("agent_end", A)]);
    let run = stamped_run(
        &world,
        &extension,
        &steps,
        &agent_end_messages(&serde_json::json!([
            { "role": "assistant", "stopReason": "aborted" }
        ])),
    );
    run.assert_survived("subscriptions");
    assert_eq!(run.result["timers"], serde_json::json!(0));
    let mut subscribed: Vec<String> = run.result["subscribed"]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    subscribed.sort();
    assert_eq!(
        subscribed,
        [
            "agent_end",
            "agent_start",
            "session_branch",
            "session_shutdown",
            "session_start",
            "session_switch",
            "tool_approval_requested",
            "tool_execution_end",
            "tool_execution_start",
        ]
    );
}
