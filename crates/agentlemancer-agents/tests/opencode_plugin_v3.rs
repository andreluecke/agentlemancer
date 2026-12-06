//! Arc 14, criteria 22 and 40 — the opencode TUI plugin is the reviewed bytes, and it survives a
//! hostile host (`ADR-0011` addendum; Q12, Q13, Q20). `tui-v4` since Arc 21 slice 2 (amendment D;
//! `tui-v3` since the rename, `ADR-0046`): the shipped `tui-v1` to `tui-v3` bytes
//! are `opencode_install_upgrade.rs`'s "installed old" now. The file keeps its name.
//!
//! Criterion 22 pins `tui.js` and `package.json` byte-for-byte against the committed expectation
//! in `tests/fixtures/opencode-tui-v4/`, so the prime-directive shape of every handler is a reviewed
//! artifact. Criterion 40 executes the *generated installed bytes* under node inside a stub TUI
//! host embedded here (temp dirs only, never a real config): every edge assertion reads the
//! complete JSON payloads a fake reporter captured from its stdin — the argv is static and is
//! recorded separately. `node` is required: its absence fails, never skips.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_agents::hook;
use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::ports::HarnessAdapter;
use serde_json::{Value, json};
use tempfile::TempDir;

mod support;

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

const EXPECTED_TUI: &str = include_str!("fixtures/opencode-tui-v4/tui.js");
const EXPECTED_PACKAGE: &str = include_str!("fixtures/opencode-tui-v4/package.json");
const PANE: &str = "4242";

fn adapter(root: &Path, bin: &Path) -> Opencode {
    Opencode::new(
        root.join("data"),
        root.join("config/plugin"),
        root.join("config"),
        root.join("config/agentlemancer-opencode-tui"),
        bin.to_path_buf(),
        root.join("events"),
    )
}

/// The expectation for one install: the committed bytes with this install's reporter argv.
fn expected_tui(bin: &Path, events_root: &Path) -> String {
    let argv = hook::argv(bin, HarnessKind::Opencode, events_root);
    let argv = ok(serde_json::to_string(&argv), "argv json");
    EXPECTED_TUI.replace("@ARGV@", &argv)
}

// ---- criterion 22 -------------------------------------------------------------------------------

#[test]
fn the_generated_tui_js_is_the_reviewed_bytes() {
    let dir = ok(TempDir::new(), "temp dir");
    let bin = PathBuf::from("/opt/agentlemancer/bin/agentlemancer");
    let opencode = adapter(dir.path(), &bin);
    assert_eq!(
        opencode.tui_entry_source().as_deref(),
        Some(expected_tui(&bin, &dir.path().join("events")).as_str())
    );
}

#[test]
fn the_generated_package_json_is_the_reviewed_bytes() {
    let dir = ok(TempDir::new(), "temp dir");
    let opencode = adapter(
        dir.path(),
        Path::new("/opt/agentlemancer/bin/agentlemancer"),
    );
    assert_eq!(opencode.tui_manifest_source(), EXPECTED_PACKAGE);
}

#[test]
fn the_install_plan_writes_exactly_the_reviewed_bytes() {
    let dir = ok(TempDir::new(), "temp dir");
    let bin = PathBuf::from("/opt/agentlemancer/bin/agentlemancer");
    let opencode = adapter(dir.path(), &bin);
    let plan = ok(opencode.plan_integration_install(), "plan");
    let after = |path: PathBuf| {
        plan.writes
            .iter()
            .find(|write| write.path == path)
            .map(|write| write.after.clone())
    };
    assert_eq!(
        after(opencode.tui_entry_path()).as_deref(),
        Some(expected_tui(&bin, &dir.path().join("events")).as_str())
    );
    assert_eq!(
        after(opencode.tui_manifest_path()).as_deref(),
        Some(EXPECTED_PACKAGE)
    );
}

// ---- criterion 40: the hostile host ----------------------------------------------------------------

/// The stub TUI host: loads the plugin as an ES module, scripts the TUI API from `scenario`,
/// injects faults, and records anything that escapes.
///
/// It times what the plugin owns on node's own monotonic clock (`performance.now()`), so no
/// observer's scheduling enters a verdict: the plugin's setup — `importMillis` (the module's
/// import, wall time) and `tuiMillis` (the synchronous `tui()` call) — and, per later synchronous
/// call into the plugin — every handler, every disposer — its own time (`slowestHandler*`); both
/// with the reporter's fork/exec inside `spawn` taken out. Just before the
/// disposers run it writes the `disposing` marker (for the observer's kill guard only) and takes
/// `disposeStartedAt`; an `exit` listener registered after them (so after every listener the
/// plugin registered up to then) writes `exit.json` with it and `exitAt`.
const HOST: &str = r#""use strict";
const cp = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const mod = require("node:module");
const [plugin, scenarioFile, resultFile] = process.argv.slice(2);
const dir = path.dirname(resultFile);
const scenario = JSON.parse(fs.readFileSync(scenarioFile, "utf8"));
const faults = new Set(scenario.faults || []);
const result = { escaped: [], rejections: [], hostTicks: 0, spawnCalls: 0, spawnMillis: 0, spawnQueuedMillis: 0, loaded: false };
process.on("uncaughtException", (e) => { result.escaped.push(String(e && e.message || e)); });
process.on("unhandledRejection", (e) => { result.rejections.push(String(e && e.message || e)); });
// How long this, the render thread, has waited for a CPU it was ready to use — preempted, or its
// cgroup throttled — in ms: run_delay, the second field of /proc/thread-self/schedstat. Load
// stretches it at will and none of it is the plugin's. 0 where it cannot be read (not Linux).
function queuedMillis() {
  try {
    const delay = Number(fs.readFileSync("/proc/thread-self/schedstat", "utf8").split(" ")[1]);
    return Number.isFinite(delay) ? delay / 1e6 : 0;
  } catch { return 0; }
}
const realSpawn = cp.spawn;
cp.spawn = function (command, args, options) {
  result.spawnCalls += 1;
  const n = result.spawnCalls;
  // Time inside spawn is the reporter's fork/exec, which the host's load stretches at will; a
  // handler's own time is measured with it taken out.
  const queuedBefore = queuedMillis();
  const started = performance.now();
  try {
    if ((scenario.throwAt || []).includes(n)) throw new Error("hostile synchronous spawn failure");
    if ((scenario.missingAt || []).includes(n)) return realSpawn.call(this, "/nonexistent/agentlemancer-reporter", args, options);
    return realSpawn.apply(this, arguments);
  } finally {
    result.spawnMillis += performance.now() - started;
    result.spawnQueuedMillis += queuedMillis() - queuedBefore;
  }
};
mod.syncBuiltinESMExports();
// Runs `fn` and hands `done` its own time and its wall time: wall time less the render thread's
// waits for a CPU and less the reporter's fork/exec inside `spawn` (whose own waits for a CPU are
// already in the first). What is left is the plugin's: its CPU time and any wait it chose.
function ownTime(fn, done) {
  const queuedBefore = queuedMillis();
  const spawnedBefore = result.spawnMillis - result.spawnQueuedMillis;
  const started = performance.now();
  try { return fn(); }
  finally {
    const wall = performance.now() - started;
    const queued = queuedMillis() - queuedBefore;
    const spawned = result.spawnMillis - result.spawnQueuedMillis - spawnedBefore;
    done(wall - queued - spawned, wall);
  }
}
function timed(label, fn) {
  return ownTime(fn, (own, wall) => {
    if (own > (result.slowestHandlerMillis || 0)) {
      result.slowestHandlerMillis = own;
      result.slowestHandlerWallMillis = wall;
      result.slowestHandlerEvent = label;
    }
  });
}
const sessions = scenario.sessions || {};
let route = scenario.route || { name: "home" };
const handlers = {};
const disposers = [];
const never = new Promise(() => {});
// opencode's sync store, as the plugin's `state.session.*` getters read it: seeded from
// `hydrate` / `pendingPermissions` / `pendingQuestions`, then fed by every scripted bus event
// BEFORE the plugin's handlers run — opencode's order, its store's subscriber runs first
// (`packages/tui/src/context/sync.tsx`). An absent status reads `undefined`.
const store = {
  status: Object.assign({}, scenario.hydrate || {}),
  permission: JSON.parse(JSON.stringify(scenario.pendingPermissions || {})),
  question: JSON.parse(JSON.stringify(scenario.pendingQuestions || {})),
};
// A hostile payload's throwing getter is the plugin's to survive, not the store's: the store
// skips what it cannot read.
function feed(type, p) {
  try {
    const session = p.sessionID;
    if (typeof session !== "string") return;
    const without = (kind) => {
      const id = p.requestID ?? p.permissionID ?? p.id;
      store[kind][session] = (store[kind][session] || []).filter((request) => request?.id !== id);
    };
    if (type === "session.status") store.status[session] = p.status;
    else if (type === "permission.asked") store.permission[session] = [...(store.permission[session] || []), { ...p }];
    else if (type === "question.asked") store.question[session] = [...(store.question[session] || []), { ...p }];
    else if (type === "permission.replied") without("permission");
    else if (type === "question.replied" || type === "question.rejected") without("question");
  } catch {}
}
const api = {
  event: {
    on(type, fn) {
      if (faults.has("register")) throw new Error("hostile register");
      (handlers[type] = handlers[type] || []).push(fn);
      return () => {
        if (faults.has("unsubscribe")) throw new Error("hostile unsubscribe");
        handlers[type] = (handlers[type] || []).filter((h) => h !== fn);
      };
    },
  },
  route: { get current() { if (faults.has("route")) throw new Error("hostile route"); return route; } },
  state: {
    path: { get directory() { if (faults.has("directory")) throw new Error("hostile directory"); return "/w/proj"; } },
    session: {
      get(id) {
        const s = sessions[id];
        if (s === "throw" || faults.has("get")) throw new Error("hostile get " + id);
        return s;
      },
      status(id) {
        if (faults.has("hydrate-reject")) return Promise.reject(new Error("hostile hydration"));
        if (faults.has("hydrate-never")) return never;
        const value = store.status[id];
        const delay = (scenario.hydrateDelay || {})[id];
        if (delay) return new Promise((resolve) => setTimeout(() => resolve(value), delay));
        return value;
      },
      permission(id) { return [...(store.permission[id] || [])]; },
      question(id) { return [...(store.question[id] || [])]; },
    },
  },
  lifecycle: {
    onDispose(fn) {
      if (faults.has("ondispose")) throw new Error("hostile onDispose");
      disposers.push(fn);
    },
  },
};
const host = setInterval(() => { result.hostTicks += 1; }, 5);
const settle = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
(async () => {
  const mjs = path.join(dir, "tui.mjs");
  fs.copyFileSync(plugin, mjs);
  try {
    const importStarted = performance.now();
    let ns;
    try { ns = await import(url.pathToFileURL(mjs).href); }
    finally { result.importMillis = performance.now() - importStarted; }
    await ownTime(() => ns.default.tui(api), (own) => { result.tuiMillis = own; });
    result.loaded = true;
  } catch (error) {
    result.escaped.push("load: " + String(error && error.message || error));
  }
  await settle(30);
  const ticksBefore = result.hostTicks;
  for (const step of scenario.steps || []) {
    if (step.settle) { await settle(step.settle); continue; }
    if (step.route) {
      route = step.route;
      for (const h of handlers["tui.session.select"] || []) {
        try { timed("tui.session.select", () => h({ type: "tui.session.select", properties: { sessionID: step.route.params && step.route.params.sessionID } })); }
        catch (error) { result.escaped.push("handler: " + String(error)); }
      }
      await settle(30);
      continue;
    }
    if (step.set) { Object.assign(sessions, step.set); continue; }
    if (step.burst) {
      // Several bus events handed over in ONE synchronous run, as opencode's bus can deliver
      // them: no reporter callback can fire between them.
      for (const e of step.burst) {
        feed(e.event, e.properties || {});
        for (const h of handlers[e.event] || []) {
          try { timed(e.event, () => h({ type: e.event, properties: e.properties || {} })); }
          catch (error) { result.escaped.push("handler " + e.event + ": " + String(error)); }
        }
      }
      await settle(5);
      continue;
    }
    // A hostile payload: `throwing` names properties whose getter throws on read.
    const properties = Object.assign({}, step.properties || {});
    for (const key of step.throwing || []) {
      Object.defineProperty(properties, key, { enumerable: true, get() { throw new Error("hostile property " + key); } });
    }
    feed(step.event, properties);
    for (const h of handlers[step.event] || []) {
      try {
        const r = timed(step.event, () => h({ type: step.event, properties }));
        if (r && typeof r.then === "function") result.escaped.push("thenable from " + step.event);
      } catch (error) { result.escaped.push("handler " + step.event + ": " + String(error)); }
    }
    await settle(step.gap === undefined ? 5 : step.gap);
  }
  await settle(200);
  result.hostTicksDuringSteps = result.hostTicks - ticksBefore;
  result.subscribed = Object.keys(handlers).sort();
  fs.writeFileSync(path.join(dir, "disposing"), "");
  const disposeStartedAt = performance.now();
  for (const d of disposers) {
    try { timed("dispose", d); } catch (error) { result.escaped.push("dispose: " + String(error)); }
  }
  result.afterDispose = Object.values(handlers).reduce((n, list) => n + list.length, 0);
  clearInterval(host);
  process.on("exit", () => {
    try { fs.writeFileSync(path.join(dir, "exit.json"), JSON.stringify({ disposeStartedAt, exitAt: performance.now() })); } catch {}
  });
  fs.writeFileSync(resultFile, JSON.stringify(result));
})();
"#;

/// How the fake reporter behaves.
#[derive(Clone, Copy)]
enum Reporter {
    /// Records argv and the complete stdin payload, one file each per invocation.
    Recording,
    /// Closes stdin at once and exits: the plugin's write fails with an asynchronous EPIPE.
    ClosesStdin,
    /// Never reads stdin and never exits.
    NeverReads,
}

struct Host {
    dir: TempDir,
    tui: PathBuf,
    /// The dispose bound this host's runs are judged by: [`EXIT_AFTER_DISPOSE_SECS`] for the
    /// real bytes, [`SENSITIVITY_BOUND`] for a sensitivity test's mutated ones.
    exit_after_dispose: Duration,
    /// The setup bound this host's runs are judged by: [`SETUP_MILLIS`] for the real bytes.
    setup_millis: f64,
}

/// How long node may run in all before it is killed: a hang guard over the host's own script —
/// node's start, the scripted settles — which load stretches at will; no verdict on the plugin.
///
/// Measured spawn-to-exit (bugfix-1 slice 4, review round 1; 32 cores; every non-sensitivity run
/// of this file): at most 0.59 s idle (140 runs), 0.72 s under 128 CPU-bound processes, four
/// times the cores (280 runs), 6.0 s inside a 4-CPU quota with 16 CPU-bound processes beside it
/// (139 runs). 60 s is ten times that worst.
const HANG_GUARD_SECS: u64 = 60;

/// How long node may live from the start of dispose — before the plugin's disposers run, so they
/// count — to its exit, both read off node's clock: the plugin blocks nothing at dispose and
/// leaves nothing behind that keeps the host's process alive.
///
/// Measured (same runs as `HANG_GUARD_SECS`): at most 3.8 ms idle, 5.1 ms under four times the
/// cores, 0.40 s in the quota. 10 s is 25 times that worst. The old single 15 s deadline ran from
/// spawn, as the test saw it, so it charged the plugin with the host's script and its verdict
/// depended on when the test looked; this one does neither.
const EXIT_AFTER_DISPOSE_SECS: u64 = 10;

/// The longest the plugin's setup may take on the render thread: the module's import (its
/// top-level code; wall time) plus the synchronous `tui()` call (its own time, as
/// `BLOCKED_HANDLER_MILLIS` measures a handler's), on node's clock.
///
/// Measured (same runs): at most 2.4 ms idle, 20 ms under four times the cores, 0.38 s in the
/// quota (import 0.38 s, `tui()` 0.30 s; the import's wall time keeps its waits for a CPU, and in
/// the quota `tui()` once waited 0.3 s off the run queue, on a lock or a fault). 5 s is 13 times
/// that worst, and a third of what the old 15 s deadline allowed for everything.
const SETUP_MILLIS: f64 = 5_000.0;

/// The dispose or setup bound a sensitivity test judges its mutated bytes by. What those tests
/// prove is that a hold longer than the bound is caught, which does not depend on the bound's
/// size; the real bytes keep the production-sized bounds above.
const SENSITIVITY_BOUND: Duration = Duration::from_secs(1);

/// How long a sensitivity test's mutation holds node or blocks its thread: past
/// [`SENSITIVITY_BOUND`], and load only lengthens it.
const SENSITIVITY_HOLD_MILLIS: u64 = 1_500;

/// How long an observer sleeps between two looks at node's progress.
const POLL: Duration = Duration::from_millis(5);

/// When the test looks at node's progress while it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Observer {
    /// Polls throughout: when it sees the `disposing` marker it kills node once the host's
    /// dispose bound has passed since, which is sound, as the marker was written before the
    /// moment it was seen.
    Prompt,
    /// Never looks at the marker while node runs, so only the hang guard applies: an observer as
    /// late as one can be, which no verdict may depend on.
    Late,
}

/// How one host run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Exit {
    /// Node exited by itself; how long after dispose began is `Ran::held_after_dispose`.
    Exited,
    /// Node was still running `HANG_GUARD_SECS` after it started and was killed.
    HangGuard,
    /// Node was still running the host's dispose bound after the `disposing` marker was seen
    /// and was killed.
    OutlivedDispose,
}

/// What one host run produced.
struct Ran {
    exit: Exit,
    result: Value,
    stderr: String,
    /// `exitAt - disposeStartedAt` from the host's `exit.json`, both on node's clock; `None` when
    /// node was killed or never wrote it.
    held_after_dispose: Option<Duration>,
    /// The host's dispose bound, which `assert_harmless` judges `held_after_dispose` by.
    exit_after_dispose: Duration,
    /// The host's setup bound, which `assert_harmless` judges the import and `tui()` by.
    setup_millis: f64,
}

/// `exitAt - <from>` in the `exit.json` node's `exit` listener wrote, both read off node's own
/// monotonic clock, so neither the test's scheduling nor its clock enters the difference; `None`
/// when there is no such record (node never got as far as writing it).
fn held_between(exit_file: &Path, from: &str) -> Option<Duration> {
    let text = fs::read_to_string(exit_file).ok()?;
    let record: Value = serde_json::from_str(&text).ok()?;
    let millis = record["exitAt"].as_f64()? - record[from].as_f64()?;
    Duration::try_from_secs_f64(millis / 1000.0).ok()
}

impl Host {
    /// Installs the real v2 package into a temp config (plan + apply), pointing it at a fake
    /// reporter, and returns the host over the bytes it wrote.
    fn install(reporter: Reporter) -> Self {
        let dir = ok(TempDir::new(), "temp dir");
        let records = dir.path().join("records");
        ok(fs::create_dir_all(&records), "records dir");
        let bin = dir.path().join("reporter");
        let script = match reporter {
            Reporter::Recording => format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{r}/'$$.argv\ncat > '{r}/'$$.part && mv '{r}/'$$.part '{r}/'$$.json\n",
                r = records.display()
            ),
            Reporter::ClosesStdin => "#!/bin/sh\nexec 0<&-\nexit 0\n".to_owned(),
            Reporter::NeverReads => format!(
                "#!/bin/sh\necho $$ > '{r}/'$$.pid\nexec sleep 600\n",
                r = records.display()
            ),
        };
        // node execs the reporter while sibling tests fork: never a descriptor of this process
        // holding it open for writing ("text file busy").
        ok(
            agentlemancer_testkit::write_executable(&bin, &script),
            "reporter",
        );
        let opencode = adapter(dir.path(), &bin);
        let plan = ok(opencode.plan_integration_install(), "plan");
        ok(opencode.apply_integration(&plan), "apply");
        let tui = opencode.tui_entry_path();
        Self {
            dir,
            tui,
            exit_after_dispose: Duration::from_secs(EXIT_AFTER_DISPOSE_SECS),
            setup_millis: SETUP_MILLIS,
        }
    }

    fn records(&self) -> PathBuf {
        self.dir.path().join("records")
    }

    /// Runs the host over `scenario` with a prompt observer ([`Self::run_observed`]).
    fn run(&self, scenario: &Value) -> Ran {
        self.run_observed(scenario, Observer::Prompt)
    }

    /// Runs the host over `scenario`: node is killed at the hang guard (`HANG_GUARD_SECS`
    /// after it started) or, to a prompt observer, the host's dispose bound after the
    /// `disposing` marker was seen.
    fn run_observed(&self, scenario: &Value, observer: Observer) -> Ran {
        let host = self.dir.path().join("host.cjs");
        ok(fs::write(&host, HOST), "host");
        let scenario_file = self.dir.path().join("scenario.json");
        ok(fs::write(&scenario_file, scenario.to_string()), "scenario");
        let result_file = self.dir.path().join("result.json");
        let disposing = self.dir.path().join("disposing");
        let exit_file = self.dir.path().join("exit.json");
        for stale in [&result_file, &disposing, &exit_file] {
            match fs::remove_file(stale) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("removing an earlier run's {}: {error:?}", stale.display()),
            }
        }
        let mut child = ok(
            Command::new("node")
                .arg(&host)
                .arg(&self.tui)
                .arg(&scenario_file)
                .arg(&result_file)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", self.dir.path())
                .env("XDG_CONFIG_HOME", self.dir.path().join("xdg"))
                .env("WEZTERM_PANE", PANE)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn(),
            "node must be on PATH for criterion 40",
        );
        let mut seen_disposing = false;
        let mut deadline = Instant::now() + Duration::from_secs(HANG_GUARD_SECS);
        let exit = loop {
            if ok(child.try_wait(), "waiting for node").is_some() {
                break Exit::Exited;
            }
            if observer == Observer::Prompt && !seen_disposing && disposing.exists() {
                seen_disposing = true;
                deadline = Instant::now() + self.exit_after_dispose;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break if seen_disposing {
                    Exit::OutlivedDispose
                } else {
                    Exit::HangGuard
                };
            }
            std::thread::sleep(POLL);
        };
        let held_after_dispose = match exit {
            Exit::Exited => held_between(&exit_file, "disposeStartedAt"),
            Exit::HangGuard | Exit::OutlivedDispose => None,
        };
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            let _ = std::io::Read::read_to_string(&mut pipe, &mut stderr);
        }
        let result = fs::read_to_string(&result_file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null);
        Ran {
            exit,
            result,
            stderr,
            held_after_dispose,
            exit_after_dispose: self.exit_after_dispose,
            setup_millis: self.setup_millis,
        }
    }

    /// Waits, bounded and on state, until `count` complete payloads exist; then returns every
    /// payload, sorted for comparison.
    fn payloads(&self, count: usize) -> Vec<Value> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let found = self.read_payloads();
            if found.len() >= count || Instant::now() > deadline {
                return found;
            }
            std::thread::sleep(POLL);
        }
    }

    fn read_payloads(&self) -> Vec<Value> {
        let mut found: Vec<Value> = ok(fs::read_dir(self.records()), "records")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| fs::read_to_string(path).ok())
            .map(|text| {
                ok(
                    serde_json::from_str::<Value>(&text),
                    "a complete JSON payload",
                )
            })
            .collect();
        found.sort_by_key(Value::to_string);
        found
    }

    fn argvs(&self) -> Vec<String> {
        ok(fs::read_dir(self.records()), "records")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "argv"))
            .filter_map(|path| fs::read_to_string(path).ok())
            .collect()
    }
}

/// The most render-thread time one synchronous call into the plugin after its setup — a handler,
/// a disposer — may take *of its own*: wall time inside the call, less the time the thread spent
/// waiting for a CPU it was ready to use (`run_delay`, read from `/proc/thread-self/schedstat`
/// before and after the call), less the reporter's fork/exec inside `spawn`, which the stub wraps
/// and measures. What is left is the plugin's: the CPU it used, and every wait it chose — a
/// sleep, a synchronous read, `Atomics.wait`. (Until bugfix-1 slice 4's review only the scripted
/// steps' handlers were timed; route-select and burst handlers and the disposers now are too, by
/// the same bound. `tui()` is setup, under `SETUP_MILLIS`.)
///
/// Why the waits for a CPU come out (bugfix-1 slice 4): with the stub's `spawn` already out, the
/// sliver the plugin's few map lookups and one `JSON.stringify` left was otherwise that waiting —
/// preemption under load, and in whole 100 ms periods under a CPU quota's throttling (measured up
/// to 500 ms; one loaded review container measured 79.3 ms, and inside a 4-CPU quota with 16
/// CPU-bound processes 12 of 131 runs failed at 50 ms). None of it is work the plugin did or a
/// wait it chose. Where `/proc` has no schedstat (not Linux) nothing is subtracted and the bound
/// is the wall-clock one it was.
///
/// Measured with this subtraction (bugfix-1 slice 4, review round 1; 32 cores; the slowest call
/// of every non-sensitivity run): at most 0.4 ms idle (140 runs), 0.5 ms under 128 CPU-bound
/// processes, four times the cores (280 runs), 3.5 ms in the quota (139 runs) — 50 ms is 14 times
/// that worst. `a_handler_that_blocks_the_render_thread_is_caught`'s 200 ms blocks measured at
/// least 200.3 ms of their own in every run of all three (40): a sleep is a wait the plugin chose,
/// and its spin runs on the thread's own CPU time, so neither shrinks with load. (A spin until a
/// wall-clock instant does: it does less work the more it is preempted, and the same subtraction
/// left 37 ms of one under four times the cores.)
///
/// What it does not remove: inside a CPU quota a call can still lose whole 100 ms periods that
/// `run_delay` does not count — one later quota run measured a `session.error` handler at exactly
/// 100.0 ms of its own in 894 ms of wall time, and the final code passed 9 of 11 quota runs of
/// this file, 20 of 20 under four times the cores. The exact multiples of the 100 ms period
/// suggest throttled time spent off the run queue, which `run_delay` cannot see; it is not
/// counted out, because a wait off the run queue is also what a plugin's sleep looks like. So
/// under a CPU quota a red here can still be throttling, and the message names the wall time.
const BLOCKED_HANDLER_MILLIS: f64 = 50.0;

impl Ran {
    /// The slowest handler call's own time, when it is over `BLOCKED_HANDLER_MILLIS`.
    fn blocked_handler(&self) -> Option<String> {
        let own = self.result["slowestHandlerMillis"].as_f64().unwrap_or(0.0);
        (own >= BLOCKED_HANDLER_MILLIS).then(|| {
            format!(
                "{} took {own:.1} ms of its own ({:.1} ms wall; spawn and waits for a CPU excluded)",
                self.result["slowestHandlerEvent"],
                self.result["slowestHandlerWallMillis"]
                    .as_f64()
                    .unwrap_or(0.0)
            )
        })
    }

    /// The prime directive, every run: nothing escaped, the host's own timers kept firing, the
    /// import and every call into the plugin returned at once, and the process exited by itself
    /// within the host's dispose bound of the start of dispose — all read off node's clock.
    fn assert_harmless(&self, what: &str) {
        let bound = self.exit_after_dispose;
        match (self.exit, self.held_after_dispose) {
            (Exit::Exited, Some(held)) if held < bound => {}
            (Exit::Exited, Some(held)) => panic!(
                "{what}: node did not exit after dispose (it lived {held:?} past the start of \
                 dispose); {}",
                self.stderr
            ),
            (Exit::Exited, None) => panic!(
                "{what}: node exited without its exit record (it never reached dispose); {}",
                self.stderr
            ),
            (Exit::HangGuard, _) => panic!(
                "{what}: node was still running {HANG_GUARD_SECS} s after it started; {}",
                self.stderr
            ),
            (Exit::OutlivedDispose, _) => panic!(
                "{what}: node did not exit after dispose (still running {bound:?} after it); {}",
                self.stderr
            ),
        }
        assert_ne!(
            self.result,
            Value::Null,
            "{what}: the host wrote no result; {}",
            self.stderr
        );
        // No `tuiMillis` when the import failed and `tui()` was never called.
        let setup = self.result["importMillis"]
            .as_f64()
            .unwrap_or(f64::INFINITY)
            + self.result["tuiMillis"].as_f64().unwrap_or(0.0);
        assert!(
            setup < self.setup_millis,
            "{what}: the plugin's setup blocked the render thread for {setup:.1} ms (import {}, \
             tui() {})",
            self.result["importMillis"],
            self.result["tuiMillis"]
        );
        assert_eq!(self.result["escaped"], json!([]), "{what}");
        assert_eq!(self.result["rejections"], json!([]), "{what}");
        assert!(
            self.result["hostTicks"].as_u64().unwrap_or(0) > 0,
            "{what}: the host's timers stopped"
        );
        if let Some(blocked) = self.blocked_handler() {
            panic!("{what}: a handler blocked the render thread: {blocked}");
        }
    }
}

fn status(session: &str, kind: &str) -> Value {
    json!({ "event": "session.status", "properties": { "sessionID": session, "status": { "type": kind } } })
}

fn idle(session: &str) -> Value {
    json!({ "event": "session.idle", "properties": { "sessionID": session } })
}

fn ask(event: &str, session: &str, id: &str) -> Value {
    json!({ "event": event, "properties": { "sessionID": session, "id": id } })
}

fn reply(event: &str, session: &str, id: &str) -> Value {
    json!({ "event": event, "properties": { "sessionID": session, "requestID": id } })
}

fn error(session: &str, name: &str) -> Value {
    json!({ "event": "session.error", "properties": { "sessionID": session, "error": { "name": name } } })
}

fn route(session: &str) -> Value {
    json!({ "route": { "name": "session", "params": { "sessionID": session } } })
}

/// `(type, session)` of every payload, sorted, plus the other keys where they matter.
fn edges(payloads: &[Value]) -> Vec<(String, String)> {
    let mut edges: Vec<(String, String)> = payloads
        .iter()
        .map(|payload| {
            (
                payload["type"].as_str().unwrap_or("?").to_owned(),
                payload["session"].as_str().unwrap_or("?").to_owned(),
            )
        })
        .collect();
    edges.sort();
    edges
}

fn pair(kind: &str, session: &str) -> (String, String) {
    (kind.to_owned(), session.to_owned())
}

const R: &str = "ses_root";
const C: &str = "ses_child";

#[test]
fn a_permission_turn_with_a_subagent_reaches_the_reporter_as_its_justified_edges() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {}, C: { "parentID": R } },
        "route": { "name": "session", "params": { "sessionID": R } },
        "hydrate": { R: { "type": "idle" } },
        "steps": [
            status(R, "busy"), status(C, "busy"),
            ask("permission.asked", C, "per_1"),
            reply("permission.replied", C, "per_1"),
            status(R, "busy"), idle(C), status(R, "idle"), idle(R),
            { "settle": 20 }, idle(R)
        ]
    }));
    ran.assert_harmless("permission turn");
    let payloads = host.payloads(6);
    assert_eq!(
        edges(&payloads),
        [
            pair("agentlemancer.session.attached", R),
            pair("agentlemancer.session.attached", R),
            pair("permission.asked", R),
            pair("permission.replied", R),
            pair("session.idle", R),
            pair("session.status", R),
        ]
    );
    for payload in &payloads {
        assert_eq!(payload["pane"], json!(PANE), "{payload}");
        assert_eq!(payload["directory"], json!("/w/proj"), "{payload}");
    }
    let levelled: Vec<&Value> = payloads
        .iter()
        .filter(|p| p.get("level").is_some())
        .collect();
    assert_eq!(levelled.len(), 1, "one levelled attach");
    assert_eq!(levelled[0]["level"], json!("idle"));
    // The argv is static, recorded apart, and proves nothing about edges.
    assert!(host.argvs().iter().all(|argv| argv.contains("hook")));
}

#[test]
fn replies_write_turn_working_only_when_the_familys_pending_asks_reach_zero() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [
            status(R, "busy"),
            ask("permission.asked", R, "per_1"), ask("question.asked", R, "que_1"),
            reply("permission.replied", R, "per_1"),
            reply("question.replied", R, "que_1"),
            idle(R)
        ]
    }));
    ran.assert_harmless("two asks");
    assert_eq!(
        edges(&host.payloads(5)),
        [
            pair("agentlemancer.session.attached", R),
            pair("permission.asked", R),
            pair("question.replied", R),
            pair("session.idle", R),
            pair("session.status", R),
        ]
    );
}

/// F37: two permissions pending at attach — the level is waiting, and a reply to ONE of them
/// leaves the family waiting (no `permission.replied`, so no `TurnWorking`/Busy lie); the
/// reply to the second brings the pending asks to zero and only then writes the reply edge.
/// An ask whose id cannot be read is still an ask: no reply clears it, only the turn's end.
#[test]
fn asks_pending_at_attach_are_hydrated_by_identity_not_by_count() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "hydrate": { R: { "type": "busy" } },
        "pendingPermissions": { R: [ { "id": "per_a" }, { "id": "per_b" } ] },
        "steps": [
            { "settle": 50 },
            reply("permission.replied", R, "per_a"),
            { "settle": 50 }
        ]
    }));
    ran.assert_harmless("one of two replied");
    let mut seen: Vec<(String, String)> = host
        .payloads(2)
        .iter()
        .map(|p| {
            (
                p["type"].as_str().unwrap_or("?").to_owned(),
                p["level"].as_str().unwrap_or("").to_owned(),
            )
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            pair("agentlemancer.session.attached", ""),
            pair("agentlemancer.session.attached", "waiting")
        ],
        "attach reports waiting, and a reply to one of two pending asks writes nothing"
    );

    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "hydrate": { R: { "type": "busy" } },
        "pendingPermissions": { R: [ { "id": "per_a" } ] },
        "pendingQuestions": { R: [ { "id": "que_b" } ] },
        "steps": [
            { "settle": 50 },
            reply("permission.replied", R, "per_a"),
            reply("question.replied", R, "que_b"),
            { "settle": 50 }
        ]
    }));
    ran.assert_harmless("both replied");
    assert_eq!(
        edges(&host.payloads(3)),
        [
            pair("agentlemancer.session.attached", R),
            pair("agentlemancer.session.attached", R),
            pair("question.replied", R),
        ],
        "only the reply that brings the hydrated asks to zero is an edge"
    );

    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "hydrate": { R: { "type": "busy" } },
        "pendingPermissions": { R: [ { "id": "per_a" }, { "no": "id" } ] },
        "steps": [
            { "settle": 50 },
            reply("permission.replied", R, "per_a"),
            { "settle": 50 },
            idle(R)
        ]
    }));
    ran.assert_harmless("unidentified ask");
    assert_eq!(
        edges(&host.payloads(3)),
        [
            pair("agentlemancer.session.attached", R),
            pair("agentlemancer.session.attached", R),
            pair("session.idle", R),
        ],
        "an ask with no readable id holds the family waiting until the turn ends"
    );
}

#[test]
fn an_abort_is_session_error_with_aborted_and_the_idle_pair_after_it_is_dropped() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [
            status(R, "busy"), error(R, "MessageAbortedError"),
            status(R, "idle"), idle(R), { "settle": 20 }, status(R, "idle"), idle(R)
        ]
    }));
    ran.assert_harmless("abort");
    let payloads = host.payloads(3);
    assert_eq!(
        edges(&payloads),
        [
            pair("agentlemancer.session.attached", R),
            pair("session.error", R),
            pair("session.status", R),
        ]
    );
    let errored = payloads
        .iter()
        .find(|p| p["type"] == json!("session.error"));
    assert_eq!(errored.map(|p| p["aborted"].clone()), Some(json!(true)));
}

#[test]
fn a_non_abort_error_carries_no_aborted_detail() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [status(R, "busy"), error(R, "APIError"), idle(R)]
    }));
    ran.assert_harmless("error");
    let payloads = host.payloads(3);
    let errored = payloads
        .iter()
        .find(|p| p["type"] == json!("session.error"));
    assert!(
        errored.is_some_and(|p| p.get("aborted").is_none()),
        "{payloads:?}"
    );
    assert_eq!(payloads.len(), 3);
}

#[test]
fn only_the_selected_root_reaches_the_wire_and_switching_back_reuses_nothing() {
    let (a, b) = ("ses_a", "ses_b");
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { a: {}, b: {} },
        "route": { "name": "session", "params": { "sessionID": a } },
        "steps": [
            status(a, "busy"),
            route(b),
            status(a, "busy"), ask("permission.asked", a, "per_a"),
            status(b, "busy"), ask("permission.asked", b, "per_b"),
            route(a),
            idle(a)
        ]
    }));
    ran.assert_harmless("route switch");
    // The switch back to A re-attaches it with the level opencode's store holds for it: A's own
    // pending `per_a`, asked while B was shown (bugfix-2 slice 2: a faithful host's store follows
    // every scripted event). The level comes from opencode's store, not a remembered family.
    let payloads = host.payloads(8);
    assert_eq!(
        edges(&payloads),
        [
            pair("agentlemancer.session.attached", a),
            pair("agentlemancer.session.attached", a),
            pair("agentlemancer.session.attached", a),
            pair("agentlemancer.session.attached", b),
            pair("permission.asked", b),
            pair("session.idle", a),
            pair("session.status", a),
            pair("session.status", b),
        ],
        "a resolved, cached A event after B is selected writes zero bytes; B's pending ask does not hold A at waiting"
    );
    let levelled: Vec<&Value> = payloads
        .iter()
        .filter(|p| {
            p["type"] == json!("agentlemancer.session.attached") && p.get("level").is_some()
        })
        .collect();
    assert_eq!(levelled.len(), 1, "{payloads:?}");
    assert_eq!(levelled[0]["session"], json!(a));
    assert_eq!(levelled[0]["level"], json!("waiting"));
}

#[test]
fn a_new_sessions_busy_while_another_is_shown_hydrates_busy_on_the_switch() {
    // The issue's scenario: a new Session B goes busy while A is shown, then the route names B.
    // opencode's store already holds B's busy, so the plugin needs no change (ruling H2).
    let (a, b) = ("ses_a", "ses_b");
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { a: {}, b: {} },
        "route": { "name": "session", "params": { "sessionID": a } },
        "steps": [
            { "route": { "name": "home" } },
            status(b, "busy"),
            route(b),
        ]
    }));
    ran.assert_harmless("new session switch");
    let payloads = host.payloads(3);
    let b_levels: Vec<Option<&str>> = payloads
        .iter()
        .filter(|p| {
            p["type"] == json!("agentlemancer.session.attached") && p["session"] == json!(b)
        })
        .map(|p| p.get("level").and_then(Value::as_str))
        .collect();
    assert!(b_levels.contains(&Some("busy")), "{payloads:?}");
}

#[test]
fn an_absent_status_at_attach_writes_no_level() {
    // A fresh resume: opencode's store holds no status for the Session, so the attach is the
    // identity alone — the plugin never fabricates a level.
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [{ "settle": 50 }]
    }));
    ran.assert_harmless("absent status");
    let payloads = host.payloads(1);
    assert_eq!(
        edges(&payloads),
        [pair("agentlemancer.session.attached", R)]
    );
    assert!(payloads[0].get("level").is_none(), "{payloads:?}");
}

#[test]
fn unresolved_parentage_is_silent_and_the_silence_self_heals() {
    let mut deep = serde_json::Map::new();
    deep.insert("k0".to_owned(), json!({ "parentID": R }));
    for hop in 1..=17 {
        deep.insert(
            format!("k{hop}"),
            json!({ "parentID": format!("k{}", hop - 1) }),
        );
    }
    let mut sessions = serde_json::Map::new();
    sessions.insert(R.to_owned(), json!({}));
    sessions.insert("ses_throws".to_owned(), json!("throw"));
    sessions.insert(
        "ses_under_thrower".to_owned(),
        json!({ "parentID": "ses_middle" }),
    );
    sessions.insert("ses_middle".to_owned(), json!("throw"));
    sessions.insert("ses_x".to_owned(), json!({ "parentID": "ses_y" }));
    sessions.insert("ses_y".to_owned(), json!({ "parentID": "ses_x" }));
    sessions.insert("ses_late".to_owned(), json!("throw"));
    sessions.extend(deep);
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": sessions,
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [
            status(R, "busy"),
            ask("permission.asked", "ses_throws", "p1"),
            ask("permission.asked", "ses_under_thrower", "p2"),
            ask("permission.asked", "ses_x", "p3"),
            ask("permission.asked", "k17", "p4"),
            ask("permission.asked", "ses_late", "p5"),
            { "set": { "ses_late": { "parentID": R } } },
            ask("question.asked", "ses_late", "q1")
        ]
    }));
    ran.assert_harmless("parentage");
    assert_eq!(
        edges(&host.payloads(3)),
        [
            pair("agentlemancer.session.attached", R),
            pair("question.asked", R),
            pair("session.status", R),
        ],
        "a thrower, a thrower in the chain, a cycle and a chain past 16 hops write zero bytes; \
         the late-resolving child reports under the root once it resolves"
    );
}

#[test]
fn a_resolved_session_with_no_parent_reports_under_its_own_id() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { "ses_fresh": {} },
        "route": { "name": "session", "params": { "sessionID": "ses_fresh" } },
        "steps": [status("ses_fresh", "busy")]
    }));
    ran.assert_harmless("fresh root");
    assert_eq!(
        edges(&host.payloads(2)),
        [
            pair("agentlemancer.session.attached", "ses_fresh"),
            pair("session.status", "ses_fresh"),
        ]
    );
}

#[test]
fn a_failed_terminal_emission_never_commits_its_baseline_and_is_retried_once() {
    // Spawns: 1 attach, 2 busy, 3 the turn end (fails synchronously), 4 its measured duplicate.
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "throwAt": [3],
        "steps": [status(R, "busy"), idle(R), { "settle": 20 }, idle(R), { "settle": 20 }, idle(R)]
    }));
    ran.assert_harmless("sync spawn failure");
    assert_eq!(
        edges(&host.payloads(3)),
        [
            pair("agentlemancer.session.attached", R),
            pair("session.idle", R),
            pair("session.status", R),
        ]
    );
}

#[test]
fn an_enoent_abort_retry_stays_session_error_never_finished() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "missingAt": [3],
        "steps": [
            status(R, "busy"), error(R, "MessageAbortedError"), { "settle": 50 },
            idle(R), { "settle": 50 }, idle(R)
        ]
    }));
    ran.assert_harmless("async spawn failure");
    let payloads = host.payloads(3);
    assert_eq!(
        edges(&payloads),
        [
            pair("agentlemancer.session.attached", R),
            pair("session.error", R),
            pair("session.status", R),
        ]
    );
}

#[test]
fn a_failed_abort_emission_then_status_idle_still_retries_as_aborted_session_error() {
    // Spawns: 1 attach, 2 busy, 3 the abort (fails), 4 its retry on the turn's end. The
    // `status: idle` that opencode publishes between the abort and the idle is not a new turn,
    // so it must not wipe the abort: the retry is the abort, never a Finished.
    for (failure, at) in [("missingAt", "ENOENT"), ("throwAt", "sync throw")] {
        let host = Host::install(Reporter::Recording);
        let ran = host.run(&json!({
            "sessions": { R: {} },
            "route": { "name": "session", "params": { "sessionID": R } },
            failure: [3],
            "steps": [
                status(R, "busy"), error(R, "MessageAbortedError"), { "settle": 50 },
                status(R, "idle"), idle(R), { "settle": 50 },
                status(R, "idle"), idle(R)
            ]
        }));
        ran.assert_harmless(at);
        let payloads = host.payloads(3);
        assert_eq!(
            edges(&payloads),
            [
                pair("agentlemancer.session.attached", R),
                pair("session.error", R),
                pair("session.status", R),
            ],
            "{at}: {payloads:?}"
        );
        let errored = payloads
            .iter()
            .find(|p| p["type"] == json!("session.error"));
        assert_eq!(
            errored.map(|p| p["aborted"].clone()),
            Some(json!(true)),
            "{at}: the retried abort still says aborted"
        );
    }
}

#[test]
fn a_handler_thrown_out_of_by_a_hostile_payload_never_escapes_and_later_events_still_report() {
    // `{"toString":1}` cannot be converted to a string, so building an ask's key throws a
    // TypeError inside the handler body; a property whose getter throws fails on read.
    let unconvertible = json!({ "toString": 1 });
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": [
            status(R, "busy"),
            { "event": "permission.asked", "properties": { "sessionID": R, "id": unconvertible } },
            { "event": "question.asked", "properties": { "sessionID": R }, "throwing": ["id"] },
            { "event": "session.status", "properties": { "sessionID": R }, "throwing": ["status"] },
            ask("permission.asked", R, "per_1"),
            { "event": "permission.replied", "properties": { "sessionID": R, "requestID": unconvertible } },
            { "event": "question.replied", "properties": { "sessionID": R }, "throwing": ["requestID"] },
            { "event": "session.error", "properties": { "sessionID": R }, "throwing": ["error"] },
            reply("permission.replied", R, "per_1"),
            idle(R)
        ]
    }));
    ran.assert_harmless("throwing handler");
    assert!(
        ran.result["hostTicksDuringSteps"].as_u64().unwrap_or(0) > 0,
        "the host kept ticking through the throwing handlers"
    );
    assert_eq!(
        edges(&host.payloads(5)),
        [
            pair("agentlemancer.session.attached", R),
            pair("permission.asked", R),
            pair("permission.replied", R),
            pair("session.idle", R),
            pair("session.status", R),
        ],
        "a payload a handler throws on changes nothing; the well-formed turn around it reports \
         every justified edge"
    );
}

#[test]
fn a_handler_that_blocks_the_render_thread_is_caught() {
    // The oracle's own sensitivity: a copy of the installed bytes with every event made to
    // block for 200 ms — once spinning, once asleep — must fail `assert_harmless`. The spin runs
    // until 200 ms of CPU time have been spent, not until 200 ms of wall time pass: a wall-clock
    // spin does less work the more the thread is preempted, and its waits for a CPU are not the
    // plugin's time (`BLOCKED_HANDLER_MILLIS`). The thread's own CPU time where node has
    // `process.threadCpuUsage` (node 26 here; node 20.19.2 lacks it), else the process's
    // (`process.cpuUsage`, every node since 6), which counts the spinning thread's CPU and any
    // other thread's beside it, so it can end early by what node's helper threads used meanwhile.
    // Measured, 20 spins each (bugfix-1 slice 4; wall time less `run_delay`): node 20.19.2's
    // fallback 198.0-200.5 ms idle and 195.5-200.6 ms under 128 CPU-bound processes; node 26's
    // thread clock 200.9-203.2 and 197.4-201.5 ms — each about four times the bound.
    const PROPS_OF: &str = "const propsOf = (event) => event?.properties ?? event ?? {};";
    for (how, block) in [
        (
            "busy-wait",
            "const usage = typeof process.threadCpuUsage === 'function' \
             ? () => process.threadCpuUsage() : () => process.cpuUsage(); \
             const cpu = () => { const u = usage(); return (u.user + u.system) / 1000; }; \
             const until = cpu() + 200; while (cpu() < until);",
        ),
        (
            "synchronous sleep",
            "Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 200);",
        ),
    ] {
        let host = Host::install(Reporter::Recording);
        let source = ok(fs::read_to_string(&host.tui), "installed tui.js");
        assert!(source.contains(PROPS_OF), "the injection point moved");
        let blocking = source.replace(
            PROPS_OF,
            &format!(
                "const propsOf = (event) => {{ {block} return event?.properties ?? event ?? {{}}; }};"
            ),
        );
        ok(fs::write(&host.tui, blocking), "blocking tui.js");
        let ran = host.run(&json!({
            "sessions": { R: {} },
            "route": { "name": "session", "params": { "sessionID": R } },
            "steps": [status(R, "busy"), idle(R)]
        }));
        let verdict = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ran.assert_harmless(how);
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
                .is_some_and(|m| m.contains("a handler blocked the render thread")),
            "{how}: a 200 ms block went unnoticed: {message:?} {}",
            ran.result
        );
    }
}

#[test]
fn a_hostile_api_never_escapes_into_the_host() {
    for faults in [
        json!(["register"]),
        json!(["route"]),
        json!(["directory"]),
        json!(["get"]),
        json!(["ondispose"]),
        json!(["unsubscribe"]),
        json!(["hydrate-reject"]),
        json!(["hydrate-never"]),
    ] {
        let host = Host::install(Reporter::Recording);
        let ran = host.run(&json!({
            "sessions": { R: {} },
            "route": { "name": "session", "params": { "sessionID": R } },
            "faults": faults,
            "steps": [status(R, "busy"), ask("question.asked", R, "q"), idle(R)]
        }));
        ran.assert_harmless(&faults.to_string());
        assert!(
            ran.result["loaded"].as_bool().unwrap_or(false),
            "{faults}: tui() threw"
        );
        let payloads = host.read_payloads();
        assert!(
            payloads
                .iter()
                .all(|p| p.get("level") != Some(&json!("idle"))),
            "{faults}: no idle level fabricated while the level is unknown"
        );
    }
}

#[test]
fn a_hydration_for_a_superseded_root_is_discarded() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { "ses_a": {}, "ses_b": {} },
        "route": { "name": "session", "params": { "sessionID": "ses_a" } },
        "hydrate": { "ses_a": { "type": "busy" }, "ses_b": { "type": "idle" } },
        "hydrateDelay": { "ses_a": 150 },
        "steps": [route("ses_b"), { "settle": 300 }]
    }));
    ran.assert_harmless("superseded hydration");
    let payloads = host.payloads(3);
    assert_eq!(
        edges(&payloads),
        [
            pair("agentlemancer.session.attached", "ses_a"),
            pair("agentlemancer.session.attached", "ses_b"),
            pair("agentlemancer.session.attached", "ses_b"),
        ]
    );
    for payload in &payloads {
        if payload["session"] == json!("ses_a") {
            assert!(
                payload.get("level").is_none(),
                "A's late level is discarded: {payload}"
            );
        }
    }
}

#[test]
fn a_reporter_that_closes_stdin_or_never_reads_harms_nothing() {
    for reporter in [Reporter::ClosesStdin, Reporter::NeverReads] {
        let host = Host::install(reporter);
        let ran = host.run(&json!({
            "sessions": { R: {} },
            "route": { "name": "session", "params": { "sessionID": R } },
            "steps": [status(R, "busy"), idle(R)]
        }));
        if matches!(reporter, Reporter::NeverReads) {
            kill_every_spawned_reporter(&host, &ran);
        }
        ran.assert_harmless("reporter fault");
    }
}

/// The never-reading reporters outlive node (`tui.js` spawns them `detached` and `unref`s them):
/// waits, bounded, until every one the host spawned recorded its pid — closing the race of a
/// reporter forked but not yet at its `echo` when node exits — then kills them all and waits,
/// bounded, until none can still run (a zombie left by a non-reaping PID 1 counts as gone,
/// `agentlemancer_testkit::can_still_run`). A missing record or a survivor fails the test.
fn kill_every_spawned_reporter(host: &Host, ran: &Ran) {
    let spawned = ran.result["spawnCalls"].as_u64();
    assert!(
        spawned.is_some_and(|n| n > 0),
        "the host counts the reporters it spawned: {}",
        ran.result
    );
    let spawned = usize::try_from(spawned.unwrap_or_default()).unwrap_or(usize::MAX);
    let deadline = Instant::now() + Duration::from_secs(HANG_GUARD_SECS);
    while support::recorded_reporter_pids(&host.records()).len() < spawned {
        assert!(
            Instant::now() < deadline,
            "only {} of {spawned} spawned reporters recorded a pid",
            support::recorded_reporter_pids(&host.records()).len()
        );
        std::thread::sleep(POLL);
    }
    let killed = support::kill_recorded_reporters(&host.records(), Path::new(support::SYSTEM_KILL));
    assert_eq!(killed.len(), spawned, "every spawned reporter is signalled");
    support::wait_until_gone(&killed, Duration::from_secs(HANG_GUARD_SECS));
}

/// The cleanup's wait counts a corpse as gone: without an init reaper (the Docker e2e gate) a
/// killed orphan stays a zombie with a process entry, and a wait for that entry to vanish would
/// fail a test whose reporters all died. A live child can still run; an exited, unreaped one —
/// `Child` does not reap on drop — cannot, and the wait returns for it; a reaped one is absent
/// and gone. Asserted through the platform's probe and through the `ps` probe every non-Linux
/// platform uses, so the macOS path is exercised here too.
#[test]
fn the_reporter_cleanup_counts_an_unreaped_corpse_as_gone() {
    // The live child blocks on a pipe this test holds, so it ends when the pipe closes, even if
    // an assertion below fails first.
    let mut alive = ok(
        Command::new("/bin/sh")
            .args(["-c", "exec cat"])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn(),
        "a live child",
    );
    assert!(
        agentlemancer_testkit::can_still_run(alive.id()),
        "a child blocked on its stdin can still run"
    );
    assert!(
        agentlemancer_testkit::can_still_run_by_ps(alive.id()),
        "`ps` reads a child blocked on its stdin as one that can still run"
    );
    let mut exited = ok(
        Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .env_clear()
            .spawn(),
        "a child that exits at once",
    );
    let zombie = exited.id();
    support::wait_until_gone(&[zombie], Duration::from_secs(HANG_GUARD_SECS));
    assert!(
        !agentlemancer_testkit::can_still_run_by_ps(zombie),
        "`ps` reads the unreaped corpse (state Z) as gone"
    );
    #[cfg(target_os = "linux")]
    assert!(
        Path::new(&format!("/proc/{zombie}")).exists(),
        "the corpse keeps its /proc entry until reaped, so an entry is not a process that can run"
    );
    drop(alive.stdin.take());
    ok(alive.wait(), "reaping the live child");
    ok(exited.wait(), "reaping the corpse");
    assert!(
        !agentlemancer_testkit::can_still_run(zombie)
            && !agentlemancer_testkit::can_still_run_by_ps(zombie),
        "a reaped child is absent, so gone"
    );
}

#[test]
fn after_dispose_nothing_is_subscribed() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": []
    }));
    ran.assert_harmless("dispose");
    assert_eq!(ran.result["afterDispose"], json!(0));
}

/// What `assert_harmless` says about `ran`: `None` when it passes.
fn harmless_failure(ran: &Ran, what: &str) -> Option<String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ran.assert_harmless(what)))
        .err()
        .map(|payload| {
            payload
                .downcast_ref::<String>()
                .cloned()
                .unwrap_or_default()
        })
}

/// The scenario every sensitivity case runs: attach, no steps, dispose.
fn attach_and_dispose() -> Value {
    json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "steps": []
    })
}

/// Installs the real bytes with `from` (which must occur exactly once) rewritten to `to`.
fn mutated(from: &str, to: &str) -> Host {
    let host = Host::install(Reporter::Recording);
    let source = ok(fs::read_to_string(&host.tui), "installed tui.js");
    assert_eq!(source.matches(from).count(), 1, "the mutation point moved");
    ok(
        fs::write(&host.tui, source.replace(from, to)),
        "mutated tui.js",
    );
    host
}

/// `Atomics.wait` for `millis`: a synchronous block of the thread, asleep.
fn block_for(millis: impl std::fmt::Display) -> String {
    format!("Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, {millis});")
}

/// The plugin's disposer, the one mutation point for what it does at dispose.
const DISPOSER: &str = "        disposed = true;\n";

#[test]
fn a_plugin_that_keeps_node_alive_after_dispose_is_caught() {
    // The dispose bound's own sensitivity: a copy of the installed bytes that leaves an interval
    // running past dispose must fail `assert_harmless`, as an exit the bound waited out.
    let host = Host {
        exit_after_dispose: SENSITIVITY_BOUND,
        ..Host::install(Reporter::Recording)
    };
    let source = ok(fs::read_to_string(&host.tui), "installed tui.js");
    ok(
        fs::write(
            &host.tui,
            format!("{source}\nsetInterval(() => {{}}, 1000);\n"),
        ),
        "leaking tui.js",
    );
    let ran = host.run(&attach_and_dispose());
    assert_eq!(ran.exit, Exit::OutlivedDispose, "{}", ran.result);
    let message = harmless_failure(&ran, "leaked interval");
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("node did not exit after dispose")),
        "a leaked interval went unnoticed: {message:?}"
    );
}

/// A disposer that arms a referenced timer past the host's dispose bound
/// ([`SENSITIVITY_HOLD_MILLIS`] against [`SENSITIVITY_BOUND`]): a finite hold, caught whenever the
/// test looks.
fn retained_timer_is_caught(observer: Observer) {
    let millis = SENSITIVITY_HOLD_MILLIS;
    let host = Host {
        exit_after_dispose: SENSITIVITY_BOUND,
        ..mutated(
            DISPOSER,
            &format!("        disposed = true; setTimeout(() => {{}}, {millis});\n"),
        )
    };
    let ran = host.run_observed(&attach_and_dispose(), observer);
    let message = harmless_failure(&ran, "retained timer");
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("node did not exit after dispose")),
        "a {millis} ms timer armed at dispose went unnoticed: {message:?} {:?}",
        ran.held_after_dispose
    );
}

#[test]
fn a_timer_retained_past_the_dispose_bound_is_caught() {
    retained_timer_is_caught(Observer::Prompt);
}

/// The hold is read off node's clock, so an observer that never looks until node has exited
/// reaches the same verdict.
#[test]
fn a_timer_retained_past_the_dispose_bound_is_caught_by_a_late_observer() {
    retained_timer_is_caught(Observer::Late);
}

/// The plugin's own disposer is inside the dispose bound (the interval starts before the
/// disposers run) and under the per-call bound: one that blocks the thread past the host's
/// dispose bound is caught by both, though node exits at once after it.
#[test]
fn a_disposer_that_blocks_is_caught() {
    let millis = SENSITIVITY_HOLD_MILLIS;
    let host = Host {
        exit_after_dispose: SENSITIVITY_BOUND,
        ..mutated(
            DISPOSER,
            &format!("        disposed = true; {}\n", block_for(millis)),
        )
    };
    let ran = host.run_observed(&attach_and_dispose(), Observer::Late);
    assert_eq!(ran.exit, Exit::Exited, "{}", ran.result);
    let message = harmless_failure(&ran, "blocking disposer");
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("node did not exit after dispose")),
        "a disposer blocking {millis} ms went unnoticed by the dispose bound: {message:?} {:?}",
        ran.held_after_dispose
    );
    assert!(
        ran.blocked_handler()
            .is_some_and(|blocked| blocked.starts_with("\"dispose\"")),
        "a disposer blocking {millis} ms went unnoticed by the per-call bound: {}",
        ran.result
    );
}

/// The plugin's setup is bounded too: a module whose top-level code blocks the thread past the
/// host's setup bound is caught.
#[test]
fn a_plugin_whose_import_blocks_is_caught() {
    let host = Host {
        setup_millis: SENSITIVITY_BOUND.as_secs_f64() * 1_000.0,
        ..Host::install(Reporter::Recording)
    };
    let source = ok(fs::read_to_string(&host.tui), "installed tui.js");
    ok(
        fs::write(
            &host.tui,
            format!("{}\n{source}", block_for(SENSITIVITY_HOLD_MILLIS)),
        ),
        "blocking tui.js",
    );
    let ran = host.run(&attach_and_dispose());
    let message = harmless_failure(&ran, "blocking import");
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("the plugin's setup blocked the render thread")),
        "a setup blocking past the bound went unnoticed: {message:?} {}",
        ran.result
    );
}

// ---- F37 / A7: the server plugin yields state to the TUI plugin ---------------------------------

/// Loads the installed SERVER plugin (`agentlemancer.js`) as opencode does — an ES module whose
/// `agentlemancer` export is called with the plugin input — under an emulated `process.argv`, then
/// hands its `event` hook (if it returned one) every scripted event and counts reporter spawns.
const SERVER_HOST: &str = r#""use strict";
const cp = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const mod = require("node:module");
const [plugin, scenarioFile, resultFile] = process.argv.slice(2);
const scenario = JSON.parse(fs.readFileSync(scenarioFile, "utf8"));
const result = { escaped: [], spawnCalls: 0, hooked: false };
process.on("uncaughtException", (e) => { result.escaped.push(String(e && e.message || e)); });
process.on("unhandledRejection", (e) => { result.escaped.push(String(e && e.message || e)); });
const realSpawn = cp.spawn;
cp.spawn = function () { result.spawnCalls += 1; return realSpawn.apply(this, arguments); };
mod.syncBuiltinESMExports();
// What opencode's own process looks like to the plugin (as measured: the TUI worker
// is `[bun, "/$bunfs/root/src/cli/tui/worker.js"]`; `opencode run` carries its subcommand).
process.argv = [process.execPath].concat(scenario.argv);
(async () => {
  const mjs = path.join(path.dirname(resultFile), "server.mjs");
  fs.copyFileSync(plugin, mjs);
  try {
    const ns = await import(url.pathToFileURL(mjs).href);
    const hooks = await ns.agentlemancer({ directory: "/w/proj" });
    if (hooks && typeof hooks.event === "function") {
      result.hooked = true;
      for (const event of scenario.events) await hooks.event({ event });
    }
  } catch (error) {
    result.escaped.push("load: " + String(error && error.message || error));
  }
  await new Promise((resolve) => setTimeout(resolve, 100));
  fs.writeFileSync(resultFile, JSON.stringify(result));
})();
"#;

fn run_server_plugin(host: &Host, argv: &[&str], events: &Value) -> Value {
    let plugin = host.dir.path().join("config/plugin/agentlemancer.js");
    let script = host.dir.path().join("server-host.cjs");
    ok(fs::write(&script, SERVER_HOST), "server host");
    let scenario_file = host.dir.path().join("server-scenario.json");
    ok(
        fs::write(
            &scenario_file,
            json!({ "argv": argv, "events": events }).to_string(),
        ),
        "server scenario",
    );
    let result_file = host.dir.path().join("server-result.json");
    let status = ok(
        Command::new("node")
            .arg(&script)
            .arg(&plugin)
            .arg(&scenario_file)
            .arg(&result_file)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", host.dir.path())
            .env("XDG_CONFIG_HOME", host.dir.path().join("xdg"))
            .env("WEZTERM_PANE", PANE)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
        "node must be on PATH",
    );
    assert!(status.success(), "the server host exited {status}");
    fs::read_to_string(&result_file)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

/// Intent A7 ("state reporting MOVES into opencode's TUI plugin"), as measured:
/// under the full TUI the server plugin's own `session.created`/`session.idle` for a task
/// subagent minted the subagent its own Card (P9), and its `session.idle` after an abort would
/// speak after the TUI plugin's `session.error` (P4). So in the TUI worker the server plugin
/// returns no hooks at all and the TUI plugin owns the Session; in a process that owns its own
/// lifecycle — `opencode run`, herdr's `ownsLocalLifecycle` rule at a124eed7 — it keeps the
/// shipped behaviour, so a headless run is observed exactly as before.
#[test]
fn the_server_plugin_stays_silent_under_the_tui_worker_and_keeps_reporting_for_opencode_run() {
    let events = json!([
        { "type": "session.created", "properties": { "info": { "id": R } } },
        { "type": "session.created", "properties": { "info": { "id": C, "parentID": R } } },
        { "type": "permission.asked", "properties": { "sessionID": R, "id": "per_1" } },
        { "type": "session.idle", "properties": { "sessionID": C } },
        { "type": "session.idle", "properties": { "sessionID": R } }
    ]);

    let host = Host::install(Reporter::Recording);
    let tui = run_server_plugin(&host, &["/$bunfs/root/src/cli/tui/worker.js"], &events);
    assert_eq!(tui["escaped"], json!([]), "{tui}");
    assert_eq!(
        tui["hooked"],
        json!(false),
        "no event hook in the TUI worker: {tui}"
    );
    assert_eq!(tui["spawnCalls"], json!(0), "{tui}");
    assert_eq!(host.read_payloads(), Vec::<Value>::new());

    for argv in [
        vec!["/$bunfs/root/src/index.js", "run", "hello"],
        vec!["/$bunfs/root/src/index.js", "--print-logs", "run", "hello"],
        vec!["/$bunfs/root/src/index.js", "--mini"],
    ] {
        let host = Host::install(Reporter::Recording);
        let run = run_server_plugin(&host, &argv, &events);
        assert_eq!(run["escaped"], json!([]), "{argv:?}: {run}");
        assert_eq!(run["hooked"], json!(true), "{argv:?}: {run}");
        assert_eq!(
            run["spawnCalls"],
            json!(5),
            "a process that owns its own lifecycle reports exactly as v3 shipped: {argv:?}"
        );
    }

    for argv in [
        vec!["/$bunfs/root/src/index.js", "serve"],
        vec![
            "/$bunfs/root/src/index.js",
            "attach",
            "http://127.0.0.1:4096",
        ],
        vec![
            "/$bunfs/root/src/index.js",
            "run",
            "--attach",
            "http://127.0.0.1:4096",
            "hi",
        ],
    ] {
        let host = Host::install(Reporter::Recording);
        let shared = run_server_plugin(&host, &argv, &events);
        assert_eq!(shared["escaped"], json!([]), "{argv:?}: {shared}");
        assert_eq!(
            shared["spawnCalls"],
            json!(0),
            "a shared server or attached client owns no pane: {argv:?}"
        );
    }
}

/// A whole turn delivered faster than any reporter can start — busy, a question, its reply and
/// the turn end with no gap between them — still reaches the wire as every edge it justifies:
/// a level that changes back while an earlier emission is still starting (idle → busy → … →
/// idle) is never mistaken for a repeat of a stale committed baseline.
#[test]
fn a_turn_faster_than_the_reporter_still_reports_every_edge() {
    let host = Host::install(Reporter::Recording);
    let ran = host.run(&json!({
        "sessions": { R: {} },
        "route": { "name": "session", "params": { "sessionID": R } },
        "hydrate": { R: { "type": "idle" } },
        "steps": [
            { "settle": 100 },
            { "burst": [
                { "event": "session.status", "properties": { "sessionID": R, "status": { "type": "busy" } } },
                { "event": "question.asked", "properties": { "sessionID": R, "id": "que_1" } },
                { "event": "question.replied", "properties": { "sessionID": R, "requestID": "que_1" } },
                { "event": "session.idle", "properties": { "sessionID": R } }
            ] }
        ]
    }));
    ran.assert_harmless("a turn in one tick");
    assert_eq!(
        edges(&host.payloads(6)),
        [
            pair("agentlemancer.session.attached", R),
            pair("agentlemancer.session.attached", R),
            pair("question.asked", R),
            pair("question.replied", R),
            pair("session.idle", R),
            pair("session.status", R),
        ]
    );
}
