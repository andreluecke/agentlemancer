//! **J40 — every new opencode Session reads Busy during its first turn** (bugfix-2 slice 2,
//! ADR-0039's addendum), live.
//!
//! The end-to-end check on the real thing behind issue #4: in a real opencode TUI with the LOCAL
//! model, six `/new` Sessions each submit a prompt at once. Each new Session's Card must read
//! Busy before its `session.idle` lands, and never Unknown after its first Busy. The TUI plugin's
//! two attach reporters race, so in some Sessions the level-less identity lands after the
//! levelled attach (measured 1 in 6); the report line counts the physically inverted attach
//! pairs it saw, and zero is labelled "inversion not exercised" — J39 is the deterministic oracle.
//! Every keystroke waits on the screen state it needs and on the state it caused, never on time
//! (`new_session_turn`), and each turn asks for a reply long enough to outlast the plugin's route
//! poll (`PROMPT`).
//!
//! Gated exactly like J21's real path: an `opencode` binary on `PATH` and
//! `$AGENTLEMANCER_E2E_LOCAL_MODEL` (`host:port`) answering `GET /v1/models` with a `LOCAL` model;
//! otherwise it skips loudly, or fails under `AGENTLEMANCER_E2E_REQUIRE=1`. The harness, its
//! `XDG_CONFIG_HOME` and `opencode.json` are private, as J21's.
//!
//! The real opencode runs in the live checks' filesystem sandbox
//! (`agentlemancer_e2e::live_sandbox`, bugfix-2 D8, as J18's and J19's omp): only opencode goes inside
//! `bwrap`, the test and agentlemancer stay on the host, and the sandbox's canary runs first. Opted in
//! with `bwrap` unusable is a failure naming `bwrap`, never a run outside the sandbox.
//!
//! `#[ignore]`d like every journey, and compiled only with the `desk-checks` feature: it is a
//! manual check that needs a LOCAL model, which the e2e image (where
//! `AGENTLEMANCER_E2E_REQUIRE=1` turns the skip into a failure) never has.

#![cfg(feature = "desk-checks")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_e2e::live_sandbox;
use agentlemancer_e2e::{Harness, Placement, REQUIRE_VAR};
use anyhow::{Context, Result, bail};
use serde_json::Value;

const LOCAL_MODEL_VAR: &str = "AGENTLEMANCER_E2E_LOCAL_MODEL";
const TURNS: usize = 6;

fn on_path(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Whether the LOCAL model's endpoint at `host` answers `GET /v1/models` naming `LOCAL`.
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
    eprintln!("agentlemancer-e2e J40: SKIPPED — {reason}");
    Ok(())
}

/// The opencode Sessions with an event file, by id.
fn opencode_sessions(harness: &Harness) -> Result<BTreeSet<String>> {
    let root = harness.events_root();
    let entries = match std::fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(BTreeSet::new());
        }
        Err(error) => return Err(error).with_context(|| format!("listing {}", root.display())),
    };
    Ok(entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix("opencode-")
                .and_then(|rest| rest.strip_suffix(".jsonl"))
                .map(str::to_owned)
        })
        .collect())
}

/// The Session's records, in physical order.
fn records(harness: &Harness, session: &str) -> Result<Vec<Value>> {
    let file = harness
        .events_root()
        .join(format!("opencode-{session}.jsonl"));
    let text =
        std::fs::read_to_string(&file).with_context(|| format!("reading {}", file.display()))?;
    Ok(text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect())
}

/// Whether the Session's first two attach lines are physically inverted: levelled first, the
/// level-less one second with a lower pid.
fn inverted(records: &[Value]) -> bool {
    let attaches: Vec<&Value> = records
        .iter()
        .filter(|record| record["kind"] == "agentlemancer.session.attached")
        .take(2)
        .collect();
    match attaches.as_slice() {
        [first, second] => {
            first.get("level").is_some()
                && second.get("level").is_none()
                && matches!(
                    (first["pid"].as_u64(), second["pid"].as_u64()),
                    (Some(levelled), Some(identity)) if identity < levelled
                )
        }
        _ => false,
    }
}

/// The Card's state as `gentle doctor --explain` reports it on the Card's own line
/// (`opencode / <session>: state=Busy reason=…`), if it reports one.
fn doctor_state(harness: &Harness, session: &str) -> Result<Option<String>> {
    let report = harness.run_agentlemancer(&["doctor", "--explain", session])?;
    let card = format!("{session}: state=");
    Ok(report.lines().find_map(|line| {
        let (_, rest) = line.split_once(&card)?;
        rest.split_whitespace().next().map(str::to_owned)
    }))
}

#[test]
#[ignore = "needs a real wezterm and a LOCAL model; run with --ignored"]
fn j40_every_new_opencode_session_reads_busy_during_its_first_turn() -> Result<()> {
    let host = std::env::var(LOCAL_MODEL_VAR)
        .ok()
        .filter(|value| !value.is_empty());
    match (on_path("opencode"), host) {
        (Some(opencode), Some(host)) if local_model_answers(&host) => {
            let bwrap = live_sandbox::usable_bwrap().with_context(|| {
                format!("${LOCAL_MODEL_VAR} is set, but the live opencode's sandbox")
            })?;
            live(&opencode, &bwrap, &host)
        }
        (None, _) => skip_or_fail("no opencode binary on PATH"),
        (Some(_), None) => skip_or_fail(&format!("${LOCAL_MODEL_VAR} is unset")),
        (Some(_), Some(host)) => skip_or_fail(&format!(
            "the LOCAL model's endpoint at {host} did not answer"
        )),
    }
}

fn live(opencode: &Path, bwrap: &Path, host: &str) -> Result<()> {
    eprintln!(
        "agentlemancer-e2e J40: REAL OPENCODE ({}) under {}, LOCAL model at {host}",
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
    let _sidebar = harness.start_agentlemancer(Placement::NewTab)?;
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

    let mut seen = opencode_sessions(&harness)?;
    let mut inversions = 0_usize;
    for turn in 1..=TURNS {
        inversions += usize::from(new_session_turn(&harness, pane, turn, &mut seen)?);
    }
    if inversions == 0 {
        eprintln!(
            "agentlemancer-e2e J40: {TURNS} new Sessions, 0 inverted attach pairs — inversion not \
             exercised"
        );
    } else {
        eprintln!(
            "agentlemancer-e2e J40: {TURNS} new Sessions, {inversions} inverted attach pair(s)"
        );
    }
    Ok(())
}

/// The prompt every turn submits: a reply long enough that the turn outlasts both the TUI
/// plugin's route poll (`ROUTE_POLL_MILLIS`, 2 s — a Session started from the home view is
/// first seen at its next tick, since opencode publishes no event for the switch) and this
/// journey's own sampling of the Card through `gentle doctor`. A one-word reply from the LOCAL model
/// took 1.7–2.3 s, inside both windows: the plugin then first attached the Session after its
/// turn had ended, so no Busy existed to read (measured 2026-10-21, 3 runs in 5).
const PROMPT: &str = "Write the numbers from one to eighty in words, one per line.";

/// How one turn's wait for its end came out.
enum TurnEnd {
    /// The Session's `session.idle` is on disk.
    Idle,
    /// The plugin first attached the Session with the level `idle` and no `session.status`
    /// edge: the turn ended before the route poll saw the Session, so the journey's precondition
    /// (a turn the plugin can watch) was not met.
    EndedBeforeAttach,
}

/// Whether `records` hold a levelled attach reading `idle` and no `session.status` edge.
fn ended_before_attach(records: &[Value]) -> bool {
    records.iter().any(|record| {
        record["kind"] == "agentlemancer.session.attached" && record["level"] == "idle"
    }) && !records
        .iter()
        .any(|record| record["kind"] == "session.status")
}

/// The Session's records, one JSON line each, for a failure's message.
fn records_text(harness: &Harness, session: &str) -> String {
    match records(harness, session) {
        Ok(records) => records
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
        Err(error) => format!("(unreadable: {error:#})"),
    }
}

/// The turn's length by its records' `at`, first record to `session.idle`, in ms — reported
/// only, never asserted on.
fn turn_millis(records: &[Value]) -> Option<i64> {
    let first = records.first()?["at"].as_i64()?;
    let idle = records
        .iter()
        .find(|record| record["kind"] == "session.idle")?["at"]
        .as_i64()?;
    Some(idle - first)
}

/// opencode's TUI screen right now, for a timeout's message.
fn opencode_screen(harness: &Harness, pane: u64) -> String {
    match harness.text(pane) {
        Ok(text) => format!("--- opencode's screen ---\n{text}"),
        Err(error) => format!("--- opencode's screen could not be read: {error:#} ---"),
    }
}

/// Whether opencode is drawing its home view with an empty prompt: the prompt's placeholder,
/// no slash-command popup, and no Session transcript (the previous turn's prompt is gone).
fn home_with_empty_prompt(screen: &str) -> bool {
    screen.contains("Ask anything") && !screen.contains("New session") && !screen.contains(PROMPT)
}

/// Whether the slash-command popup offers `/new` (`/new        New session`) as typed.
fn new_offered(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| line.contains("/new") && line.contains("New session"))
}

/// One `/new` Session with an immediate submit: its Card must read Busy before its
/// `session.idle` lands and never Unknown after its first Busy. Answers whether its attach pair
/// was physically inverted.
///
/// Every keystroke waits on the screen state it needs and the next waits on the state it
/// caused, never on time: the previous turn's TUI has stopped working (no `esc interrupt`);
/// `/new` is shown in the slash-command popup before Enter selects it; the home view with an
/// empty prompt is drawn before the prompt is typed; the typed prompt is shown in the input
/// before Enter submits it; and the new Session's event file is on disk after.
fn new_session_turn(
    harness: &Harness,
    pane: u64,
    turn: usize,
    seen: &mut BTreeSet<String>,
) -> Result<bool> {
    let long = Duration::from_secs(300);
    harness.wait_for_text(
        pane,
        &format!("turn {turn}: opencode to stop working (no `esc interrupt`) before `/new`"),
        |screen| screen.contains("Build · LOCAL") && !screen.contains("esc interrupt"),
    )?;
    harness.send(pane, "/new")?;
    harness.wait_for_text(
        pane,
        &format!("turn {turn}: the slash-command popup to offer `/new`"),
        new_offered,
    )?;
    harness.send(pane, "\r")?;
    harness.wait_for_text(
        pane,
        &format!("turn {turn}: `/new` to draw the home view with an empty prompt"),
        home_with_empty_prompt,
    )?;
    harness.send(pane, PROMPT)?;
    harness.wait_for_text(
        pane,
        &format!("turn {turn}: the typed prompt to show in the home view's input"),
        |screen| screen.contains(PROMPT) && !screen.contains("Ask anything"),
    )?;
    harness.send(pane, "\r")?;
    let session = harness
        .wait_for_within(
            &format!("turn {turn}'s new Session to reach the event log"),
            long,
            |harness| {
                let now = opencode_sessions(harness)?;
                Ok(now.difference(seen).next().cloned())
            },
        )
        .map_err(|error| error.context(opencode_screen(harness, pane)))?;
    seen.insert(session.clone());

    // Every reading of the Card until the Session's `session.idle` is on disk.
    let mut states: Vec<String> = Vec::new();
    let ended = harness.wait_for_within(
        &format!("turn {turn}'s Session {session} to end its turn"),
        long,
        |harness| {
            let records = records(harness, &session)?;
            if records
                .iter()
                .any(|record| record["kind"] == "session.idle")
            {
                return Ok(Some(TurnEnd::Idle));
            }
            if ended_before_attach(&records) {
                return Ok(Some(TurnEnd::EndedBeforeAttach));
            }
            if let Some(state) = doctor_state(harness, &session)?
                && states.last() != Some(&state)
            {
                states.push(state);
            }
            Ok(None)
        },
    );
    let failure = |what: &str| {
        format!(
            "{what}\nstates read: {states:?}\nthe Session's records:\n{}\n{}",
            records_text(harness, &session),
            opencode_screen(harness, pane)
        )
    };
    match ended {
        Ok(TurnEnd::Idle) => {}
        Ok(TurnEnd::EndedBeforeAttach) => bail!(failure(&format!(
            "turn {turn}'s Session {session} ended before the TUI plugin's route poll first saw \
             it (its attach reads `idle`, no `session.status` edge): the turn was too short for \
             this journey's precondition — a failure, not a pass"
        ))),
        Err(error) => bail!(failure(&format!("{error:#}"))),
    }
    let records = records(harness, &session)?;
    let pair_inverted = inverted(&records);
    eprintln!(
        "agentlemancer-e2e J40: turn {turn} {session}: states before idle {states:?}, turn {} ms, \
         attach pair {}",
        turn_millis(&records).map_or_else(|| "?".to_owned(), |ms| ms.to_string()),
        if pair_inverted {
            "INVERTED"
        } else {
            "in order"
        }
    );
    let Some(first_busy) = states.iter().position(|state| state == "Busy") else {
        bail!(failure(&format!(
            "turn {turn}'s Session {session} never read Busy before its idle"
        )));
    };
    if states[first_busy..].iter().any(|state| state == "Unknown") {
        bail!(failure(&format!(
            "turn {turn}'s Session {session} read Unknown after its first Busy"
        )));
    }
    Ok(pair_inverted)
}
