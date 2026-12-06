//! **J20 — the Claude-shaped pane, end to end** (Arc 14, criterion 31; `ADR-0030`).
//!
//! A fixture program named `claude` (so `ps` attributes it to Claude Code) writes Claude
//! 2.1.288's exact OSC 0 titles (`◐`/`◑` while working, `✳` at rest) and its screens, and
//! reports hooks through the real `agentlemancer hook claude`. Inside the
//! private headless `WezTerm` a real `gentle` must leave a stale Busy when the title goes `✳` with no
//! hook since, read Waiting while a permission dialog is on an unreported pane's screen, and
//! never show a byte it read off either pane.
//!
//! Extended by bugfix-2 (acceptance 4, `ADR-0040`): the same fixture asks for a permission and
//! then writes Claude Code 2.1.303's own refusal records — its transcript's ending and its status
//! file's `idle` — with no hook, and the Card must read `Idle · refused`, never Done; with the
//! status file left `waiting` (run 9's queued subagent dialog) it must stay Waiting. No model.
//!
//! `#[ignore]`d like every journey: `cargo build --workspace && cargo test -p agentlemancer-e2e --
//! --ignored --test-threads=1`.

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{
    Harness, MUX_COLS, Placement, agent_row, attention_reason, detail_state, info_overlay_open,
    quiet_count,
};
use anyhow::{Result, bail};

/// The skip guard every journey opens with (`AGENTLEMANCER_E2E_REQUIRE=1` makes a missing `wezterm`
/// or `/bin/zsh` a failure).
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// Waits on the sidebar's text for longer than one harness deadline — a state that only a
/// correction window can produce — by re-asking the bounded wait, never by sleeping.
fn wait_long(
    harness: &Harness,
    pane: u64,
    what: &str,
    attempts: u32,
    matches: impl Fn(&str) -> bool,
) -> Result<String> {
    let mut last = None;
    for _ in 0..attempts {
        match harness.wait_for_text(pane, what, &matches) {
            Ok(text) => return Ok(text),
            Err(error) => last = Some(error),
        }
    }
    match last {
        Some(error) => Err(error),
        None => bail!("waited zero times for {what}"),
    }
}

const CANARY: &str = "J20-CANARY-91c4";

/// The word the dialog's Waiting row draws in M's reason column: the screen rule's own cause word
/// (`bash_permission_prompt` in `crates/agentlemancer/src/rules/claude.toml`).
const RULE_WORD: &str = "permission";

/// Whether `screen` draws an agent in `state` anywhere: in its section, or as a quiet row under
/// its worktree — so a negative claim cannot pass on an agent drawn in the wrong place.
fn anywhere(screen: &str, state: CardState) -> bool {
    agent_row(screen, state, "").is_some() || quiet_count(screen, state) > 0
}

const CAPTURE: &str =
    include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

/// The fixture program: a `claude` that obeys `title <text>` (OSC 0), `busy` (`UserPromptSubmit`
/// through the real reporter), `screen <path>` and `wipe` — and, for a refused dialog
/// (bugfix-2 D7, `ADR-0040`), `ask` (`PermissionRequest` and the `permission_prompt`
/// Notification, its status file `waiting`), `refuse` (Claude Code 2.1.303's three refusal
/// records appended to its transcript, then its status file `idle`) and `refuse-queued` (the same
/// records, the status file left `waiting`, as run 9's queued subagent dialog leaves it).
fn claude_program(harness: &Harness, session: &str) -> Result<std::path::PathBuf> {
    let dir = harness.work_dir().join(format!("j20-{session}"));
    std::fs::create_dir_all(&dir)?;
    let transcript = harness
        .claude_home()
        .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
        .join(agentlemancer_agents::claude_code::project_dir_name(
            &harness.work_dir(),
        ))
        .join(format!(
            "{session}.{}",
            agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
        ));
    let script = format!(
        r#"#!/bin/sh
session='{session}'
transcript='{transcript}'
status="$AGENTLEMANCER_E2E_CLAUDE_HOME/sessions/$$.json"
emit() {{
  printf '{{"session_id":"%s","cwd":"%s","hook_event_name":"%s"}}' "$session" "$PWD" "$1" \
    | '{agentlemancer}' hook claude --events-root "$AGENTLEMANCER_E2E_EVENTS_ROOT" >/dev/null 2>&1
}}
notify() {{
  printf '{{"session_id":"%s","cwd":"%s","hook_event_name":"Notification","notification_type":"%s"}}' \
    "$session" "$PWD" "$1" \
    | '{agentlemancer}' hook claude --events-root "$AGENTLEMANCER_E2E_EVENTS_ROOT" >/dev/null 2>&1
}}
status_file() {{
  mkdir -p "$AGENTLEMANCER_E2E_CLAUDE_HOME/sessions"
  printf '{{"sessionId":"%s","status":"%s","statusUpdatedAt":%s%s}}' \
    "$session" "$1" "$(date +%s%3N)" "$2" >"$status.tmp" && mv "$status.tmp" "$status"
}}
refusal_records() {{
  at=$(date -u +%Y-%m-%dT%H:%M:%S.%3NZ)
  printf '{{"type":"user","isSidechain":false,"message":{{"role":"user","content":[{{"type":"tool_result","content":"{CANARY} rejected","is_error":true}}]}},"toolUseResult":"User rejected tool use","toolDenialKind":"user-rejected","timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
  printf '{{"type":"user","isSidechain":false,"message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user for tool use]"}}]}},"timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
  printf '{{"type":"system","isSidechain":false,"subtype":"turn_duration","durationMs":1,"timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
}}
interrupt_records() {{
  at=$(date -u +%Y-%m-%dT%H:%M:%S.%3NZ)
  printf '{{"type":"user","isSidechain":false,"message":{{"role":"user","content":[{{"type":"tool_result","content":"{CANARY} rejected","is_error":true}}]}},"toolUseResult":"User rejected tool use","toolDenialKind":"user-rejected","timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
  printf '{{"type":"user","isSidechain":false,"message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}},"timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
  printf '{{"type":"system","isSidechain":false,"subtype":"turn_duration","durationMs":1,"timestamp":"%s","sessionId":"%s"}}\n' "$at" "$session" >>"$transcript"
}}
emit SessionStart
printf 'j20 ready: %s\n' "$session"
while IFS= read -r line; do
  case "$line" in
    title\ *) printf '\033]0;%s\007' "${{line#title }}" ;;
    busy) emit UserPromptSubmit; printf 'j20: busy\n' ;;
    ask) emit PermissionRequest; notify permission_prompt
      status_file waiting ',"waitingFor":"permission prompt"'; printf 'j20: asked\n' ;;
    refuse) refusal_records; status_file idle ''; printf 'j20: refused\n' ;;
    refuse-queued) refusal_records; printf 'j20: refused, one queued\n' ;;
    interrupt) interrupt_records; status_file idle ''; printf 'j20: interrupted\n' ;;
    interrupt-queued) interrupt_records; printf 'j20: interrupted, one queued\n' ;;
    screen\ *) printf '\033[2J\033[H'; cat "${{line#screen }}" ;;
    wipe) printf '\033[2J\033[Hj20: wiped\n' ;;
  esac
done
"#,
        agentlemancer = harness.agentlemancer_bin().display(),
        transcript = transcript.display(),
    );
    let path = dir.join("claude");
    agentlemancer_testkit::write_executable(&path, &script)?;
    Ok(path)
}

fn screen_file(harness: &Harness, name: &str, text: &str) -> Result<String> {
    let path = harness.work_dir().join(name);
    std::fs::write(&path, text)?;
    Ok(path.display().to_string())
}

/// Claude 2.1.288's screen after a Ctrl+C'd turn, with the canary in its scrollback.
fn interrupted() -> String {
    let rule = "─".repeat(60);
    format!(
        "  {CANARY} Ran 1 shell command\n  ⎿  Interrupted · What should Claude do instead?\n{rule}\n❯ \n{rule}\n  ⏸ manual mode on · ? for shortcuts\n"
    )
}

/// The 2026-08-11 dialog, trailing padding dropped so it fits this harness's pane, canary first.
fn dialog() -> String {
    let body: Vec<&str> = CAPTURE.lines().collect();
    let start = body
        .iter()
        .position(|l| l.trim_start().starts_with('─'))
        .unwrap_or(0);
    let end = body
        .iter()
        .position(|l| l.trim().starts_with("Esc to cancel"))
        .unwrap_or(body.len() - 1);
    let mut cut = vec![format!("{CANARY} quoted")];
    cut.extend(body[start..=end].iter().map(|l| l.trim_end().to_owned()));
    cut.push(String::new());
    cut.join("\n")
}

fn start(harness: &Harness, session: &str) -> Result<u64> {
    let program = claude_program(harness, session)?;
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&program.display().to_string()],
    )?;
    harness.wait_for_text(pane, "the claude-shaped fixture", |text| {
        text.contains(&format!("j20 ready: {session}"))
    })?;
    Ok(pane)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j20_an_idle_title_ends_a_stale_busy_and_a_dialog_reads_waiting() -> Result<()> {
    let harness = harness!();
    let working = start(&harness, "j20-working")?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    // The fixtures' transcripts state no title, so both agents are drawn under their folder's
    // name; each read below matches any title (`""`) and tells them apart by state.
    harness.send_line(working, &format!("title ◐ {CANARY} Claude Code"))?;
    harness.send_line(working, "busy")?;
    harness.wait_for_text(sidebar, "the reported turn to read Busy", |text| {
        agent_row(text, CardState::Busy, "").is_some()
    })?;

    // Ctrl+C: the title goes `✳` within 0.2 s, the prompt box comes back, and no hook fires.
    let screen = screen_file(&harness, "interrupted.txt", &interrupted())?;
    harness.send_line(working, &format!("title ✳ {CANARY} Sleep 8 and echo ok"))?;
    harness.send_line(working, &format!("screen {screen}"))?;
    let idle = wait_long(
        &harness,
        sidebar,
        "the stale Busy to end at Idle once the correction window has passed",
        5,
        // The agent's quiet row, no Busy row in Working or the tree, and the detail pane's own
        // state line when it describes the Card (R20: split, never narrowed). agentlemancer is
        // alone in its tab, `MUX_COLS` wide: M, the list alone (`ADR-0035`).
        |text| {
            agent_row(text, CardState::Idle, "").is_some()
                && !anywhere(text, CardState::Busy)
                && detail_state(text, MUX_COLS).admits(|state| state == "Idle")
        },
    )?;
    if anywhere(&idle, CardState::Done)
        || !detail_state(&idle, MUX_COLS).admits(|state| state != "Done")
    {
        bail!("a title-ended turn is never Done:\n{idle}");
    }
    // A quiet row draws no reason; the agent's facts (`I`) name the title as what ended it.
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    let facts = harness.wait_for_info(sidebar, "the Idle agent's facts", |text| {
        text.contains("state: Idle")
    })?;
    if !facts.contains("reason: title") || facts.contains(CANARY) {
        bail!(
            "the stale Busy is ended by the title, and says so without the pane's text:\n{facts}"
        );
    }
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        !info_overlay_open(text)
    })?;

    // A second Session nobody reported puts a permission dialog on its screen under `✳`.
    let asking = start(&harness, "j20-asking")?;
    let dialog_file = screen_file(&harness, "dialog.txt", &dialog())?;
    harness.send_line(asking, "title ✳ Replace powerlevel10k with starship")?;
    harness.send_line(asking, &format!("screen {dialog_file}"))?;
    let waiting = harness.wait_for_text(sidebar, "the dialog's Card to read Waiting", |text| {
        agent_row(text, CardState::Waiting, "")
            .and_then(attention_reason)
            .is_some_and(|reason| reason == RULE_WORD)
    })?;
    if waiting.contains(CANARY) {
        bail!("text read off a pane reached the sidebar:\n{waiting}");
    }
    // The Waiting's evidence is the screen, as its facts say.
    harness.select_attention_row(sidebar, 0)?;
    harness.send(sidebar, "I")?;
    let facts = harness.wait_for_info(sidebar, "the Waiting agent's facts", |text| {
        text.contains("state: Waiting")
    })?;
    if !facts.contains("reason: screen") || facts.contains(CANARY) {
        bail!("the dialog's Waiting names the screen, without the pane's text:\n{facts}");
    }
    let report = harness.run_agentlemancer(&["doctor", "--full"])?;
    if report.contains(CANARY) {
        bail!("text read off a pane reached gentle doctor:\n{report}");
    }
    Ok(())
}

/// A 2.1.303 capture's screen (`docs/captures/2026-10-20-claude-2.1.303-*`), padding dropped so
/// it fits this harness's pane, the canary first.
fn capture_screen(capture: &str) -> String {
    let body = capture
        .split_once("# -------")
        .and_then(|(_header, rest)| rest.split_once('\n'))
        .map_or(capture, |(_rest, screen)| screen);
    let mut lines = vec![format!("{CANARY} quoted")];
    lines.extend(
        body.lines()
            .map(str::trim_end)
            .filter(|line| !line.is_empty())
            .map(str::to_owned),
    );
    lines.push(String::new());
    lines.join("\n")
}

/// Drives one Session through a turn and its permission dialog, and waits for the Waiting row.
fn ask(harness: &Harness, sidebar: u64, session: &str) -> Result<u64> {
    harness.write_transcript(session, "touch d7-marker.txt")?;
    let pane = start(harness, session)?;
    let dialog = screen_file(
        harness,
        &format!("{session}-dialog.txt"),
        &capture_screen(include_str!(
            "../../../docs/captures/2026-10-20-claude-2.1.303-permission-dialog.txt"
        )),
    )?;
    harness.send_line(pane, "title ✳ Claude Code")?;
    harness.send_line(pane, "busy")?;
    harness.send_line(pane, "ask")?;
    harness.send_line(pane, &format!("screen {dialog}"))?;
    harness.wait_for_text(sidebar, "the dialog's Card to read Waiting", |text| {
        agent_row(text, CardState::Waiting, "").is_some()
    })?;
    Ok(pane)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j20_a_refused_dialog_reads_idle_refused_and_a_queued_one_stays_waiting() -> Result<()> {
    // bugfix-2 acceptance 4 (`ADR-0040`): Esc on a permission dialog fires no hook; Claude Code's
    // transcript and status file record it. The fixture writes both files exactly as 2.1.303 did.
    let harness = harness!();
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let refused = ask(&harness, sidebar, "j20-refused")?;

    let after = screen_file(
        &harness,
        "after-refusal.txt",
        &capture_screen(include_str!(
            "../../../docs/captures/2026-10-20-claude-2.1.303-after-refusal.txt"
        )),
    )?;
    harness.send_line(refused, "refuse")?;
    harness.send_line(refused, &format!("screen {after}"))?;
    let idle = harness.wait_for_text(sidebar, "the refused request to read Idle", |text| {
        !anywhere(text, CardState::Waiting) && agent_row(text, CardState::Idle, "").is_some()
    })?;
    if anywhere(&idle, CardState::Done) {
        bail!("a refused turn is never Done:\n{idle}");
    }
    // A quiet row draws no reason; the agent's facts name the refusal, without any file's text.
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    let facts = harness.wait_for_info(sidebar, "the refused agent's facts", |text| {
        text.contains("state: Idle")
    })?;
    if !facts.contains("reason: refused") || facts.contains(CANARY) {
        bail!("the refusal ends the Waiting and says so without the pane's text:\n{facts}");
    }
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        !info_overlay_open(text)
    })?;

    // Run 9: the same transcript ending, the status file still `waiting` — a subagent's dialog is
    // queued behind the refused one. The doctor's own fresh read shows the refusal was seen, and
    // the Card stays Waiting.
    let queued = ask(&harness, sidebar, "j20-queued")?;
    let queued_screen = screen_file(
        &harness,
        "queued.txt",
        &capture_screen(include_str!(
            "../../../docs/captures/2026-10-20-claude-2.1.303-queued-subagent-dialog.txt"
        )),
    )?;
    harness.send_line(queued, "refuse-queued")?;
    harness.wait_for_text(queued, "the fixture to record the queued refusal", |text| {
        text.contains("j20: refused, one queued")
    })?;
    harness.send_line(queued, &format!("screen {queued_screen}"))?;
    let report = harness.run_agentlemancer(&["doctor", "--explain", "j20-queued"])?;
    if !report.contains("transcript: the turn ended with the user's refusal at")
        || !report.contains("rule Tr: not applied (G4)")
    {
        bail!("the queued refusal is read and declined at G4:\n{report}");
    }
    let still = harness.wait_for_text(
        sidebar,
        "the queued dialog's Card to stay Waiting",
        |text| agent_row(text, CardState::Waiting, "").is_some(),
    )?;
    if still.contains(CANARY) || report.contains(CANARY) {
        bail!(
            "text read off a pane or a transcript reached agentlemancer's surfaces:\n{still}\n{report}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j20_a_dialog_ended_by_the_bare_interrupt_record_reads_idle_refused_like_the_for_tool_use_one()
-> Result<()> {
    // Arc 22 slice 2, C7's F-C (`ADR-0040`'s 2026-11-12 note): Claude Code 2.1.312 recorded an
    // Escape on a permission dialog as the user text `[Request interrupted by user]` — without
    // ` for tool use` — then `turn_duration`, and fired no hook. The Card must leave Waiting by the
    // same rule and the same bounds as the `for tool use` ending, never to Done; with the status
    // file left `waiting` (a queued subagent dialog) it must stay Waiting.
    let harness = harness!();
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let interrupted = ask(&harness, sidebar, "j20-interrupted")?;

    let after = screen_file(
        &harness,
        "after-interrupt.txt",
        &capture_screen(include_str!(
            "../../../docs/captures/2026-10-20-claude-2.1.303-after-refusal.txt"
        )),
    )?;
    harness.send_line(interrupted, "interrupt")?;
    harness.send_line(interrupted, &format!("screen {after}"))?;
    let idle = harness.wait_for_text(sidebar, "the interrupted request to read Idle", |text| {
        !anywhere(text, CardState::Waiting) && agent_row(text, CardState::Idle, "").is_some()
    })?;
    if anywhere(&idle, CardState::Done) {
        bail!("an interrupted dialog is never Done:\n{idle}");
    }
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    let facts = harness.wait_for_info(sidebar, "the interrupted agent's facts", |text| {
        text.contains("state: Idle")
    })?;
    if !facts.contains("reason: refused") || facts.contains(CANARY) {
        bail!(
            "the bare interrupt ends the Waiting as a refusal, without the pane's text:\n{facts}"
        );
    }
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        !info_overlay_open(text)
    })?;

    // The status file still `waiting`: a queued subagent dialog. The refusal is seen and declined.
    let queued = ask(&harness, sidebar, "j20-interrupt-queued")?;
    let queued_screen = screen_file(
        &harness,
        "interrupt-queued.txt",
        &capture_screen(include_str!(
            "../../../docs/captures/2026-10-20-claude-2.1.303-queued-subagent-dialog.txt"
        )),
    )?;
    harness.send_line(queued, "interrupt-queued")?;
    harness.wait_for_text(
        queued,
        "the fixture to record the queued interrupt",
        |text| text.contains("j20: interrupted, one queued"),
    )?;
    harness.send_line(queued, &format!("screen {queued_screen}"))?;
    let report = harness.run_agentlemancer(&["doctor", "--explain", "j20-interrupt-queued"])?;
    if !report.contains("transcript: the turn ended with the user's refusal at")
        || !report.contains("rule Tr: not applied (G4)")
    {
        bail!("the queued interrupt is read and declined at G4:\n{report}");
    }
    let still = harness.wait_for_text(
        sidebar,
        "the queued dialog's Card to stay Waiting",
        |text| agent_row(text, CardState::Waiting, "").is_some(),
    )?;
    if still.contains(CANARY) || report.contains(CANARY) {
        bail!(
            "text read off a pane or a transcript reached agentlemancer's surfaces:\n{still}\n{report}"
        );
    }
    Ok(())
}
