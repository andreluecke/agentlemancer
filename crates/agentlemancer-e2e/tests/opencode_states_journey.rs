//! **J21 — opencode, end to end** (Arc 14, criterion 32).
//!
//! A real `gentle` reads an opencode Session Busy during a turn, Waiting during a question, Done after
//! it, and never gives a task subagent a Card of its own. Both producers this arc ships run, as
//! INSTALLED by `gentle integration install opencode` into this harness's own temp `XDG_CONFIG_HOME`:
//! the v2 TUI plugin (`tui.js`) and the server plugin (`agentlemancer.js`).
//!
//! **Two paths, the first attempted first, each labelled in this test's own report line:**
//!
//! - **REAL OPENCODE** — when an `opencode` binary is on the test's `PATH`,
//!   `$AGENTLEMANCER_E2E_LOCAL_MODEL` names an OpenAI-compatible endpoint as `host:port` serving a
//!   model whose id is `LOCAL`, and that endpoint answers `GET /v1/models` (a provider config
//!   written fresh into the harness's temp `XDG_CONFIG_HOME`; `HOME`,
//!   `XDG_DATA_HOME`, the omp root and agentlemancer's dirs are the harness's own temp dirs). One
//!   prompt makes the model run a `task` subagent and then ask a question; Enter answers it. The
//!   subagent's existence is proved from opencode's own temp database (a `session` row with a
//!   `parent_id`), so "no subagent Card" is never vacuous. The real opencode runs in the live
//!   checks' filesystem sandbox (`agentlemancer_e2e::live_sandbox`, bugfix-2 D8, as J18's and J19's
//!   omp and J40's opencode): only opencode goes inside `bwrap`, the test and agentlemancer stay on
//!   the host, and the sandbox's canary runs first. Opted in with `bwrap` unusable is a failure
//!   naming `bwrap`, never a run outside the sandbox.
//! - **PLUGIN REPLAY** — when any of those three is missing: a node TUI host loads the two
//!   INSTALLED plugin files exactly as opencode 1.18.29 does (the TUI plugin's `api`, the server
//!   plugin's `event` hook under the TUI worker's `process.argv`) and
//!   replays the measured shapes — P9's subagent (`session.created` with `parentID`, its own busy
//!   and idle) and P3's question — to them, root and child, from a real process in a real pane
//!   whose `ucomm` is `opencode`. Every payload reaches the real detached `agentlemancer hook opencode`
//!   the plugins spawn. Requires `node`; without it (and without the real path) the journey skips
//!   loudly, or fails under `AGENTLEMANCER_E2E_REQUIRE=1`.
//!
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::live_sandbox;
use agentlemancer_e2e::{
    Harness, MUX_COLS, PLAIN_LOOK, Placement, REQUIRE_VAR, agent_row, agent_rows, attention_reason,
    detail_state, quiet_count,
};
use anyhow::{Context, Result, bail};

/// Names the LOCAL model's endpoint as `host:port`; unset or empty, the real path is not tried.
const LOCAL_MODEL_VAR: &str = "AGENTLEMANCER_E2E_LOCAL_MODEL";
const ROOT: &str = "ses_j21root";
const CHILD: &str = "ses_j21child";

/// The first executable named `name` on the test process's own `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Whether the LOCAL model's OpenAI-compatible endpoint at `host` (`host:port`) answers
/// `GET /v1/models` with a body naming the `LOCAL` model, within a short bound.
fn local_model_answers(host: &str) -> bool {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let Some(address) = host.to_socket_addrs().ok().and_then(|mut all| all.next()) else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_secs(3)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let request = format!("GET /v1/models HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let mut body = String::new();
    let _ = stream.read_to_string(&mut body);
    body.contains("\"LOCAL\"")
}

fn skip_or_fail(reason: &str) -> Result<()> {
    if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
        bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
    }
    eprintln!("agentlemancer-e2e J21: SKIPPED — {reason}");
    Ok(())
}

/// The sidebar's opencode Sessions — attention and quiet rows alike, whose harness column reads
/// `oc` (M draws it on both). [`agent_rows`] counts each agent once: by its attention row while it
/// has one, else by its row under its worktree (`ADR-0035`, `ADR-0037`).
fn opencode_cards(sidebar: &str) -> usize {
    agent_rows(sidebar)
        .into_iter()
        .filter(|row| row.split_whitespace().any(|word| word == "oc"))
        .count()
}

/// Whether `sidebar` draws an opencode agent in `state`'s place (`ADR-0035`): Busy in
/// Working, Waiting and Done in Needs you. The journey's root Session is its only agent (the
/// subagent must never get one), so any title matches (`""`).
fn reads(sidebar: &str, state: CardState) -> bool {
    agent_row(sidebar, state, "").is_some_and(|row| row.split_whitespace().any(|word| word == "oc"))
}

/// Whether `sidebar` draws an agent in `state` anywhere: in its section, or as a quiet row under
/// its worktree — so a negative claim cannot pass on an agent drawn in the wrong place.
fn anywhere(sidebar: &str, state: CardState) -> bool {
    agent_row(sidebar, state, "").is_some() || quiet_count(sidebar, state) > 0
}

/// Whether `sidebar` draws the open question as the opencode agent's Waiting row in Needs you
/// with the `question` cause (`question.asked`) in its reason column.
fn reads_question(sidebar: &str) -> bool {
    reads(sidebar, CardState::Waiting)
        && agent_row(sidebar, CardState::Waiting, "")
            .and_then(attention_reason)
            .is_some_and(|reason| reason == "question")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j21_an_opencode_turn_reads_busy_waiting_and_done_and_a_subagent_gets_no_card() -> Result<()> {
    let host = std::env::var(LOCAL_MODEL_VAR)
        .ok()
        .filter(|value| !value.is_empty());
    match (on_path("opencode"), host) {
        (Some(opencode), Some(host)) if local_model_answers(&host) => {
            let bwrap = live_sandbox::usable_bwrap().with_context(|| {
                format!("${LOCAL_MODEL_VAR} is set, but the live opencode's sandbox")
            })?;
            real_opencode(&opencode, &bwrap, &host)
        }
        (opencode, host) => {
            let why = match (opencode, host) {
                (None, _) => "no opencode binary on PATH".to_owned(),
                (Some(_), None) => format!("${LOCAL_MODEL_VAR} is unset"),
                (Some(_), Some(host)) => {
                    format!("the LOCAL model's endpoint at {host} did not answer")
                }
            };
            let Some(node) = on_path("node") else {
                return skip_or_fail(&format!("{why}, and no node for the plugin replay either"));
            };
            eprintln!("agentlemancer-e2e J21: path = PLUGIN REPLAY ({why})");
            plugin_replay(&node)
        }
    }
}

// ---- the real path ---------------------------------------------------------------------------

fn real_opencode(opencode: &Path, bwrap: &Path, host: &str) -> Result<()> {
    eprintln!(
        "agentlemancer-e2e J21: path = REAL OPENCODE ({}) under {}, LOCAL model at {host}",
        opencode.display(),
        bwrap.display()
    );
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    let canary = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "live-opencode-sandbox-canary-{}",
        std::process::id()
    ));
    live_sandbox::prove_sandbox(&harness, bwrap, &canary)?;
    let config = harness.xdg_config_dir().join("opencode");
    std::fs::create_dir_all(&config)?;
    std::fs::write(
        config.join("opencode.json"),
        format!(
            r#"{{ "$schema": "https://opencode.ai/config.json", "autoupdate": false, "share": "disabled",
  "provider": {{ "local": {{ "npm": "@ai-sdk/openai-compatible", "name": "LOCAL",
    "options": {{ "baseURL": "http://{host}/v1", "apiKey": "none" }},
    "models": {{ "LOCAL": {{ "name": "LOCAL", "tool_call": true }} }} }} }},
  "model": "local/LOCAL", "small_model": "local/LOCAL",
  "permission": {{ "bash": "deny", "edit": "deny", "webfetch": "deny" }} }}
"#
        ),
    )?;
    harness.run_agentlemancer(&["integration", "install", "opencode", "--yes"])?;
    // EDITED (Arc 20 slice 5, ADR-0052): the journey reads an agent's harness off
    // M's harness column (`oc`), which only plain draws since I24; it pins plain.
    harness.write_config(PLAIN_LOOK)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    // By absolute path: the sandbox's private `/tmp` hides any PATH prefix the test could make.
    let opencode = opencode.to_string_lossy().into_owned();
    let argv = live_sandbox::sandbox_argv(&harness, bwrap, &[&opencode]);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &argv)?;
    harness.wait_for_text_within(
        pane,
        "the opencode TUI to draw (its model name)",
        Duration::from_secs(60),
        |text| text.contains("LOCAL"),
    )?;
    harness.send(
        pane,
        "First use the task tool to start a general subagent whose only job is to reply with the \
         single word pong. When it has answered, use the question tool to ask me which colour I \
         prefer, offering exactly the options Red and Blue. After I answer, reply with the single \
         word done.",
    )?;
    harness.send(pane, "\r")?;

    let long = Duration::from_secs(300);
    harness.wait_for_text_within(sidebar, "the running turn to read Busy", long, |text| {
        reads(text, CardState::Busy)
    })?;
    harness.wait_for_text_within(sidebar, "the open question to read Waiting", long, |text| {
        reads_question(text)
    })?;
    harness.send(pane, "\r")?;
    let done =
        harness.wait_for_text_within(sidebar, "the turn end to read Done", long, |text| {
            // The agent's row in Needs you, no Waiting row anywhere, and the detail pane's own
            // state line when it describes the Card (R20: split, never narrowed).
            // agentlemancer is alone in its tab, `MUX_COLS` wide: M, the list alone (`ADR-0035`).
            reads(text, CardState::Done)
                && !anywhere(text, CardState::Waiting)
                && detail_state(text, MUX_COLS).admits(|state| state == "Done")
        })?;

    let children = count_subagents(&harness.xdg_data_dir().join("opencode/opencode.db"))?;
    if children == 0 {
        bail!(
            "the model never ran a task subagent, so the no-subagent-Card clause was not \
             exercised — a failure, not a pass:\n{done}"
        );
    }
    if opencode_cards(&done) != 1 {
        bail!(
            "exactly one opencode Card — the root's — and none for {children} subagent(s):\n{done}"
        );
    }
    Ok(())
}

/// opencode's own `session` rows that name a parent — the subagents this run created.
fn count_subagents(db: &Path) -> Result<i64> {
    let connection =
        rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("opening {}", db.display()))?;
    connection
        .query_row(
            "SELECT count(*) FROM session WHERE parent_id IS NOT NULL",
            [],
            |row| row.get(0),
        )
        .context("counting subagent sessions")
}

// ---- the replay path -------------------------------------------------------------------------

/// The stand-in opencode TUI process: argv `[tui.js, agentlemancer.js, --session, ROOT]`, steps from
/// stdin (the pane's own keyboard), one per line. It loads both INSTALLED plugins the way
/// opencode 1.18.29 does and hands each step's events to every subscriber.
const HOST: &str = r#""use strict";
const fs = require("node:fs");
const path = require("node:path");
const url = require("node:url");
const readline = require("node:readline");
const [tuiFile, serverFile, , root] = process.argv.slice(2);
const CHILD = "ses_j21child";
const work = path.dirname(tuiFile);
const sessions = { [root]: {} };
const handlers = {};
const api = {
  event: { on(type, fn) { (handlers[type] = handlers[type] || []).push(fn); return () => {}; } },
  route: { current: { name: "session", params: { sessionID: root } } },
  state: {
    path: { directory: process.cwd() },
    session: {
      get(id) { return sessions[id]; },
      status() { return { type: "idle" }; },
      permission() { return []; },
      question() { return []; },
    },
  },
  lifecycle: { onDispose() {} },
};
let serverHooks = null;
const deliver = (type, properties) => {
  for (const h of handlers[type] || []) { try { h({ type, properties }); } catch {} }
  if (serverHooks && typeof serverHooks.event === "function") {
    try { serverHooks.event({ event: { type, properties } }); } catch {}
  }
};
const steps = {
  busy: () => { deliver("session.status", { sessionID: root, status: { type: "busy" } }); },
  child: () => {
    sessions[CHILD] = { parentID: root };
    deliver("session.created", { sessionID: CHILD, info: { id: CHILD, parentID: root } });
    deliver("session.status", { sessionID: CHILD, status: { type: "busy" } });
    deliver("session.status", { sessionID: CHILD, status: { type: "idle" } });
    deliver("session.idle", { sessionID: CHILD });
  },
  question: () => { deliver("question.asked", { sessionID: root, id: "que_j21" }); },
  reply: () => { deliver("question.replied", { sessionID: root, requestID: "que_j21" }); },
  idle: () => {
    deliver("session.status", { sessionID: root, status: { type: "idle" } });
    deliver("session.idle", { sessionID: root });
  },
};
(async () => {
  const tuiMjs = path.join(work, "j21-tui.mjs");
  fs.copyFileSync(tuiFile, tuiMjs);
  await (await import(url.pathToFileURL(tuiMjs).href)).default.tui(api);
  // The TUI worker's own argv, which is what the server plugin sees.
  const argv = process.argv;
  process.argv = [argv[0], "/$bunfs/root/src/cli/tui/worker.js"];
  const serverMjs = path.join(work, "j21-server.mjs");
  fs.copyFileSync(serverFile, serverMjs);
  serverHooks = await (await import(url.pathToFileURL(serverMjs).href)).agentlemancer({ directory: process.cwd() });
  process.argv = argv;
  deliver("session.created", { sessionID: root, info: { id: root } });
  console.log("j21 host ready");
  readline.createInterface({ input: process.stdin }).on("line", (line) => {
    const step = steps[line.trim()];
    if (step) { step(); console.log("j21 step " + line.trim()); }
  });
})().catch((error) => { console.log("j21 host failed: " + error); });
"#;

fn plugin_replay(node: &Path) -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    harness.run_agentlemancer(&["integration", "install", "opencode", "--yes"])?;
    let tui = harness.data_dir().join("integrations/opencode-tui/tui.js");
    let server = harness
        .xdg_config_dir()
        .join("opencode/plugins/agentlemancer.js");
    for installed in [&tui, &server] {
        if !installed.is_file() {
            bail!("the install wrote no {}", installed.display());
        }
    }
    let work = harness.data_dir().join("j21");
    std::fs::create_dir_all(&work)?;
    let host = work.join("host.cjs");
    std::fs::write(&host, HOST)?;
    // A process whose `ucomm` is `opencode`: node, reached through a link of that name.
    let twin = work.join("opencode");
    std::os::unix::fs::symlink(node, &twin).context("linking node as opencode")?;
    let (twin, host, tui, server) = (
        twin.to_string_lossy().into_owned(),
        host.to_string_lossy().into_owned(),
        tui.to_string_lossy().into_owned(),
        server.to_string_lossy().into_owned(),
    );
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&twin, &host, &tui, &server, "--session", ROOT],
    )?;
    harness.wait_for_text(pane, "the opencode TUI host to load both plugins", |text| {
        text.contains("j21 host ready")
    })?;
    // EDITED (Arc 20 slice 5): plain pinned, as above.
    harness.write_config(PLAIN_LOOK)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    harness.send_line(pane, "busy")?;
    harness.wait_for_text(sidebar, "the busy turn to read Busy", |text| {
        reads(text, CardState::Busy)
    })?;
    harness.send_line(pane, "child")?;
    harness.send_line(pane, "question")?;
    harness.wait_for_text(sidebar, "the open question to read Waiting", |text| {
        reads_question(text)
    })?;
    harness.send_line(pane, "reply")?;
    harness.wait_for_text(
        sidebar,
        "the answered question to read Busy again",
        // The agent's row in Working, no Waiting row anywhere, and the detail pane's own state
        // line when it describes the Card (R20: split, never narrowed). agentlemancer is alone
        // in its tab, `MUX_COLS` wide: M, the list alone (`ADR-0035`).
        |text| {
            reads(text, CardState::Busy)
                && !anywhere(text, CardState::Waiting)
                && detail_state(text, MUX_COLS).admits(|state| state == "Busy")
        },
    )?;
    harness.send_line(pane, "idle")?;
    let done = harness.wait_for_text(sidebar, "the turn end to read Done", |text| {
        reads(text, CardState::Done)
    })?;
    if opencode_cards(&done) != 1 {
        bail!("exactly one opencode Card — the root's — and none for {CHILD}:\n{done}");
    }
    let leaked = std::fs::read_dir(harness.events_root())?
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().contains(CHILD));
    if leaked {
        bail!("the subagent {CHILD} reached the event log under its own id");
    }
    Ok(())
}
