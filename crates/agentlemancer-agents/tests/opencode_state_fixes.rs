//! Arc 21 slice 2, amendment D: the two opencode state-reading fixes, failing first
//! over D3's native evidence. The INSTALLED TUI plugin — the bytes `agentlemancer integration install
//! opencode` writes, through the real adapter's plan and apply into a temp config — runs under node
//! inside a stub TUI host that replays D3's own Bus events (`fixtures/opencode-d3/bus.jsonl`, in the
//! order opencode delivered them) and records every edge the plugin sends, **in send order**, with the
//! replayed step it was sent while handling.
//!
//! - **D1, no false Busy after an abandoned ask** (D3 O6, the event log's lines 56–58): an ask left
//!   pending by an abort and answered after the family went idle writes no edge, and the next turn's
//!   own busy edge is written, never suppressed as a repeat.
//! - **D2, a background child keeps the family Busy** (D3 O8, the event log's lines 48–50): the root's
//!   idle while its background `task` child still works writes no idle edge; the idle edge is written
//!   when the child goes idle.
//!
//! The stub host is this file's own (no shared test module beyond `support` is admitted); its
//! store and event delivery are `opencode_plugin_v3.rs`'s, with one addition: the order of sends.
//! `node` is required: its absence fails, never skips. Temp dirs only — never a real opencode config.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::ports::HarnessAdapter;
use serde_json::{Value, json};
use tempfile::TempDir;

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// D3's driven root and its seven descendants (`session.parent_id`, the fixture README).
const ROOT: &str = "ses_e44b67af1ffeEFt7vK11pfocuU";
const CHILDREN: [&str; 7] = [
    "ses_e44b37760ffeSyHWWHkfRq8gx5",
    "ses_e44b2f192ffetv27fqujqk40ez",
    "ses_e44b2721dffeK2SkCZl1jTLStn",
    "ses_e44b26757ffe62uIm908YxZOqN",
    "ses_e44b0dd96ffelEwYAkAgDJSjag",
    "ses_e44aba2b5ffeGfsHKsMk4zsdQs",
    "ses_e44aac5cbffeNXtB215dMJfYmL",
];
/// The background child of s15 (D3 O4, O8).
const BACKGROUND: &str = "ses_e44aac5cbffeNXtB215dMJfYmL";
/// The ask s16b left pending by its abort (D3 O6).
const ABANDONED: &str = "per_1bb56804f001snjVGaFbXmDfDb";

/// The Bus event types the plugin subscribes to.
const SUBSCRIBED: [&str; 8] = [
    "session.status",
    "session.idle",
    "session.error",
    "permission.asked",
    "permission.replied",
    "question.asked",
    "question.replied",
    "question.rejected",
];

/// The stub TUI host: `opencode_plugin_v3.rs`'s store and delivery, recording every body the
/// plugin hands its reporter in send order, with the index of the step being delivered.
const HOST: &str = r#""use strict";
const cp = require("node:child_process");
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const mod = require("node:module");
const [plugin, scenarioFile, resultFile] = process.argv.slice(2);
const dir = path.dirname(resultFile);
const scenario = JSON.parse(fs.readFileSync(scenarioFile, "utf8"));
const result = { escaped: [], sent: [], loaded: false };
let step = -1;
process.on("uncaughtException", (e) => { result.escaped.push(String(e && e.message || e)); });
process.on("unhandledRejection", (e) => { result.escaped.push(String(e && e.message || e)); });
const realSpawn = cp.spawn;
// Every reporter spawn is acknowledged by the child's own `spawn` or `error` event: the moment the
// plugin's baseline commits (`tui.js`'s `send`), so waiting on these is waiting on state.
let spawned = 0;
const acks = [];
cp.spawn = function (command, args, options) {
  const child = realSpawn.apply(this, arguments);
  spawned += 1;
  acks.push(new Promise((resolve) => { child.once("spawn", resolve); child.once("error", resolve); }));
  const at = step;
  const end = child.stdin.end.bind(child.stdin);
  child.stdin.end = (data, ...rest) => {
    try { result.sent.push({ step: at, body: JSON.parse(String(data)) }); } catch (e) { result.escaped.push("unparsed body"); }
    return end(data, ...rest);
  };
  return child;
};
mod.syncBuiltinESMExports();
const sessions = scenario.sessions || {};
let route = scenario.route;
const handlers = {};
const store = { status: Object.assign({}, scenario.hydrate || {}), permission: {}, question: {} };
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
const disposers = [];
const api = {
  event: { on(type, fn) { (handlers[type] = handlers[type] || []).push(fn); return () => { handlers[type] = (handlers[type] || []).filter((h) => h !== fn); }; } },
  route: { get current() { return route; } },
  state: {
    path: { get directory() { return "/work/arc21-capture/scratch"; } },
    session: {
      get(id) { return sessions[id]; },
      status(id) { return store.status[id]; },
      permission(id) { return [...(store.permission[id] || [])]; },
      question(id) { return [...(store.question[id] || [])]; },
    },
  },
  lifecycle: { onDispose(fn) { disposers.push(fn); } },
};
// Quiescence: a macrotask turn drains every promise continuation (the attach hydration and each
// handler's follow-up), then every spawn it started is awaited; repeated until a turn starts none.
// No clock is read: `setImmediate` is a turn of the event loop, not an interval.
const quiesce = async () => {
  for (;;) {
    const seen = spawned;
    await new Promise((resolve) => setImmediate(resolve));
    await Promise.all(acks.splice(0));
    if (spawned === seen && acks.length === 0) return;
  }
};
(async () => {
  const mjs = path.join(dir, "tui.mjs");
  fs.copyFileSync(plugin, mjs);
  try {
    const ns = await import(url.pathToFileURL(mjs).href);
    await ns.default.tui(api);
    result.loaded = true;
  } catch (error) {
    result.escaped.push("load: " + String(error && error.message || error));
  }
  await quiesce();
  for (const [index, e] of (scenario.steps || []).entries()) {
    step = index;
    feed(e.event, e.properties || {});
    for (const h of handlers[e.event] || []) {
      try { h({ type: e.event, properties: e.properties || {} }); }
      catch (error) { result.escaped.push("handler " + e.event + ": " + String(error)); }
    }
    // Each event's reporters have started before the next event, so an edge's baseline is
    // committed as opencode's own scheduling would let it be between two Bus events.
    await quiesce();
  }
  step = -2;
  await quiesce();
  for (const d of disposers) { try { d(); } catch {} }
  fs.writeFileSync(resultFile, JSON.stringify(result));
  process.exit(0);
})();
"#;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode-d3")
}

/// The installed plugin, in a temp config, with a reporter that only drains its stdin.
struct Installed {
    dir: TempDir,
    tui: PathBuf,
}

fn install() -> Installed {
    let dir = ok(TempDir::new(), "temp dir");
    let bin = dir.path().join("reporter");
    ok(
        agentlemancer_testkit::write_executable(&bin, "#!/bin/sh\ncat > /dev/null\n"),
        "reporter",
    );
    let root = dir.path();
    let opencode = Opencode::new(
        root.join("data"),
        root.join("config/plugin"),
        root.join("config"),
        root.join("config/agentlemancer-opencode-tui"),
        bin,
        root.join("events"),
    );
    let plan = ok(opencode.plan_integration_install(), "plan");
    ok(opencode.apply_integration(&plan), "apply");
    let tui = opencode.tui_entry_path();
    Installed { dir, tui }
}

/// D3's Bus events between `first` and `last` (1-based `bus.jsonl` lines, inclusive) that the
/// plugin subscribes to and that belong to the root family, as host steps.
fn window(first: usize, last: usize) -> Vec<Value> {
    let text = ok(
        fs::read_to_string(fixtures().join("bus.jsonl")),
        "bus.jsonl",
    );
    let family: Vec<&str> = std::iter::once(ROOT).chain(CHILDREN).collect();
    text.lines()
        .enumerate()
        .filter(|(index, _)| (first..=last).contains(&(index + 1)))
        .filter_map(|(_, line)| {
            let event: Value = ok(serde_json::from_str(line), "a bus line");
            let kind = event["type"].as_str()?.to_owned();
            let session = event["properties"]["sessionID"].as_str()?.to_owned();
            (SUBSCRIBED.contains(&kind.as_str()) && family.contains(&session.as_str()))
                .then(|| json!({ "event": kind, "properties": event["properties"] }))
        })
        .collect()
}

/// Runs the installed plugin over `steps` and returns `(step, body)` for every send, in order.
fn replay(installed: &Installed, steps: &[Value]) -> Vec<(i64, Value)> {
    let mut sessions = serde_json::Map::new();
    sessions.insert(ROOT.to_owned(), json!({}));
    for child in CHILDREN {
        sessions.insert(child.to_owned(), json!({ "parentID": ROOT }));
    }
    let scenario = json!({
        "sessions": sessions,
        "route": { "name": "session", "params": { "sessionID": ROOT } },
        "hydrate": { ROOT: { "type": "idle" } },
        "steps": steps,
    });
    let dir = installed.dir.path();
    let host = dir.join("host.cjs");
    ok(fs::write(&host, HOST), "host");
    let scenario_file = dir.join("scenario.json");
    ok(fs::write(&scenario_file, scenario.to_string()), "scenario");
    let result_file = dir.join("result.json");
    let mut child = ok(
        Command::new("node")
            .arg(&host)
            .arg(&installed.tui)
            .arg(&scenario_file)
            .arg(&result_file)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir)
            .env("WEZTERM_PANE", "7")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn(),
        "node must be on PATH",
    );
    // A hang guard over node's own run, never a verdict: the host exits by itself.
    let deadline = Instant::now() + Duration::from_secs(120);
    while ok(child.try_wait(), "waiting for node").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the stub host did not exit within its hang guard");
        }
        std::thread::yield_now();
    }
    let result: Value = ok(
        serde_json::from_str(&ok(fs::read_to_string(&result_file), "result.json")),
        "result JSON",
    );
    assert_eq!(result["loaded"], json!(true), "the plugin loads: {result}");
    assert_eq!(result["escaped"], json!([]), "nothing escapes: {result}");
    result["sent"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|sent| (sent["step"].as_i64().unwrap_or(-3), sent["body"].clone()))
        .collect()
}

fn index_of(steps: &[Value], what: &str, pred: impl Fn(&Value) -> bool) -> usize {
    steps
        .iter()
        .position(pred)
        .unwrap_or_else(|| panic!("the replayed window holds {what}"))
}

fn kinds_sent_during(sent: &[(i64, Value)], from: usize, to: usize) -> Vec<String> {
    sent.iter()
        .filter(|(step, _)| usize::try_from(*step).is_ok_and(|s| (from..=to).contains(&s)))
        .map(|(_, body)| body["type"].as_str().unwrap_or("?").to_owned())
        .collect()
}

#[test]
fn the_installed_tui_package_is_the_fourth_generation() {
    let installed = install();
    let text = ok(fs::read_to_string(&installed.tui), "installed tui.js");
    assert!(
        text.starts_with("// agentlemancer-integration tui-v4 "),
        "amendment D's fix ships as a new TUI generation, upgraded in place:\n{}",
        text.lines().next().unwrap_or_default()
    );
}

/// D3 O6 (s16b, s16c, s17; bus lines 2987–3065): the abort leaves `per_…XmDfDb` pending, the turn
/// ends (`session.error`, two idles), the late answer arrives, then the next turn (s17) starts.
#[test]
fn d1_a_late_reply_to_an_abandoned_ask_writes_no_edge_and_the_next_turn_reads_busy() {
    let steps = window(2987, 3065);
    let late = index_of(&steps, "the late reply to the abandoned ask", |step| {
        step["event"] == "permission.replied" && step["properties"]["requestID"] == ABANDONED
    });
    let next_busy = late
        + 1
        + index_of(&steps[late + 1..], "the next turn's busy status", |step| {
            step["event"] == "session.status"
                && step["properties"]["sessionID"] == ROOT
                && step["properties"]["status"]["type"] == "busy"
        });
    let sent = replay(&install(), &steps);
    let at_late = kinds_sent_during(&sent, late, late);
    assert!(
        at_late.is_empty(),
        "an ask the abort cleared is no edge when answered after the family went idle (D3 O6), \
         sent {at_late:?}"
    );
    let at_next = kinds_sent_during(&sent, next_busy, next_busy);
    assert_eq!(
        at_next,
        ["session.status"],
        "the next turn's own busy edge is written, never suppressed as a repeat (D3 O6)"
    );
}

/// D3 O8 (s15a, s15b; bus lines 2689–2955): the launch turn ends with the background child still
/// busy; the child's idle, the wake and the root's final idle follow.
#[test]
fn d2_a_background_child_keeps_the_family_busy_until_it_goes_idle() {
    let steps = window(2689, 2955);
    let root_idle = index_of(&steps, "the launch turn's root idle", |step| {
        step["event"] == "session.idle" && step["properties"]["sessionID"] == ROOT
    });
    let child_idle = index_of(&steps, "the background child's idle", |step| {
        step["event"] == "session.idle" && step["properties"]["sessionID"] == BACKGROUND
    });
    assert!(root_idle < child_idle, "D3 O8's order");
    let sent = replay(&install(), &steps);
    let before = kinds_sent_during(&sent, root_idle, child_idle - 1);
    assert!(
        !before.iter().any(|kind| kind == "session.idle"),
        "no idle edge while a family member is busy (D3 O8: the event log said idle from E 776886 \
         to 807798), sent {before:?}"
    );
    let at_child = kinds_sent_during(&sent, child_idle, child_idle);
    assert_eq!(
        at_child,
        ["session.idle"],
        "the family's idle edge is written when its last busy member goes idle"
    );
    // The wake and its turn then read as before: one busy edge, one idle edge.
    let after = kinds_sent_during(&sent, child_idle + 1, steps.len() - 1);
    assert_eq!(after, ["session.status", "session.idle"], "the wake's turn");
}

/// The fixes change nothing else: D3's ordinary turns s02–s04 (bus lines 160–452, after s01's idle)
/// send the same edges in the same order as the event log the shipped `tui-v3` wrote for them (its
/// lines 4–21).
#[test]
fn the_ordinary_turns_of_d3_send_the_edges_the_event_log_recorded() {
    let steps = window(160, 452);
    let sent = replay(&install(), &steps);
    let kinds: Vec<String> = sent
        .iter()
        .filter(|(step, _)| *step >= 0)
        .map(|(_, body)| body["type"].as_str().unwrap_or("?").to_owned())
        .collect();
    let log = ok(
        fs::read_to_string(fixtures().join("events/opencode-ses_e44b67af1ffeEFt7vK11pfocuU.jsonl")),
        "the event log",
    );
    let recorded: Vec<String> = log
        .lines()
        .skip(3)
        .take(18)
        .map(|line| {
            let event: Value = ok(serde_json::from_str(line), "an event-log line");
            event["kind"].as_str().unwrap_or("?").to_owned()
        })
        .filter(|kind| kind != "agentlemancer.session.attached")
        .collect();
    assert_eq!(kinds, recorded);
}
