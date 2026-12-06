//! ADR-0006 end-to-end: the three hooks the `Notification` hook alone could never observe, and
//! event-file rotation under real volume.
//!
//! Same harness, same discipline as `tests/journeys.rs` (a private headless `WezTerm`, nothing
//! faked but the Harness) — kept in its own file because it exercises a wave-18 addition
//! rather than one of the six numbered journeys. `#[ignore]`d for the same reason:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, PLAIN_LOOK, POLL_INTERVAL, Placement, agent_row, agent_rows};
use anyhow::{Result, bail};
use std::time::{Duration, Instant};

/// The skip guard every journey opens with — see `tests/journeys.rs`.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// How long [`rotation_under_volume_preserves_state_across_the_archive`] gives its own two
/// slow steps — writing (and then rotating) a real, oversized event file. Well past
/// [`Harness::start`]'s own default deadline, and kept local to this file rather than set
/// through `$AGENTLEMANCER_E2E_TIMEOUT_MILLIS` (which [`Harness::start`] would need set *before* it
/// runs, and which `std::env::set_var` cannot do here — this workspace forbids `unsafe` outright,
/// with no carve-out for a test setting one variable).
const BURST_BUDGET: Duration = Duration::from_mins(3);

/// Polls `probe` every [`POLL_INTERVAL`] until it is `true`, for up to `budget` — the same shape
/// as [`Harness::wait_for`], for the two steps in this file that need a longer deadline than the
/// harness's own.
fn wait_up_to(budget: Duration, what: &str, mut probe: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + budget;
    loop {
        if probe()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("timed out after {budget:?} waiting for {what}");
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// Whether `screen` draws the Session titled `title` as a Claude Code (`cc`) agent row in
/// `state`'s place (`ADR-0035`): Busy in the Working section, Waiting in Needs you —
/// one line ` g title  ⌂ worktree  cc  reason  age`, the harness its own column.
fn reads(screen: &str, state: CardState, title: &str) -> bool {
    agent_row(screen, state, title)
        .is_some_and(|row| row.split_whitespace().any(|word| word == "cc"))
}

/// How many agents `screen` draws for the Session titled `title`, in any state and place:
/// [`agent_rows`] counts each agent once — by its attention row while it has one, else by its row
/// under its worktree (`ADR-0035`, `ADR-0037`).
fn rows_titled(screen: &str, title: &str) -> usize {
    agent_rows(screen)
        .into_iter()
        .filter(|row| {
            row.trim_start()
                .split_once(' ')
                .is_some_and(|(_, rest)| rest.trim_start().starts_with(title))
        })
        .count()
}

/// **Heartbeat, questionnaire, and permission prompt** (ADR-0006, "Context") — the three ways a
/// Claude Code Session needs a human that the five hooks installed since ADR-0002 could not see
/// at all: `AskUserQuestion` and plan/permission approval both fire no `Notification`, and
/// `Busy`'s only edge used to be a turn's start.
///
/// A live Session goes `Busy` on a prompt, **stays** `Busy` across a `PostToolUse` heartbeat (the
/// wiring under test — the heartbeat is a younger edge, not a new state), reads `Waiting` the
/// instant `PreToolUse` names `AskUserQuestion`, returns to `Busy` the moment a further tool call
/// answers it (`reconcile`'s own
/// `a_questionnaire_is_waiting_and_the_tool_call_that_answers_it_is_busy_again` pins this at the
/// unit level; here it is the real fold, fed by the real reporter, read off a real screen), and
/// reads `Waiting` again for `PermissionRequest`.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn heartbeat_questionnaire_and_permission_prompt_are_all_observable() -> Result<()> {
    let harness = harness!();
    // `reads` finds a row by its harness word, which only plain's M row draws on its first line.
    harness.write_config(PLAIN_LOOK)?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "hooks-live")?;

    harness.send_line(fixture, "busy raise the parser")?;
    harness.wait_for_text(sidebar, "the Card to go Busy on the prompt", |text| {
        reads(text, CardState::Busy, "raise the parser")
    })?;

    // The heartbeat itself: a tool call with no bearing on attention must not move the Card off
    // Busy — there is no new state to reach, only a younger edge behind the one already there.
    harness.send_line(fixture, "tool Bash")?;
    harness.wait_for_text(
        sidebar,
        "the Card to still read Busy after an ordinary tool call",
        |text| reads(text, CardState::Busy, "raise the parser"),
    )?;

    harness.send_line(fixture, "ask")?;
    harness.wait_for_text(
        sidebar,
        "the questionnaire to read Waiting — AskUserQuestion fires no Notification at all",
        |text| reads(text, CardState::Waiting, "raise the parser"),
    )?;

    harness.send_line(fixture, "tool Write")?;
    harness.wait_for_text(
        sidebar,
        "the answered questionnaire to read Busy again",
        |text| reads(text, CardState::Busy, "raise the parser"),
    )?;

    harness.send_line(fixture, "permission")?;
    harness.wait_for_text(
        sidebar,
        "a permission prompt to read Waiting — PermissionRequest fires no Notification either",
        |text| reads(text, CardState::Waiting, "raise the parser"),
    )?;

    Ok(())
}

/// **Rotation under volume, positions preserved** (ADR-0006, "Rotation"). A Session's own live
/// event file crosses `EVENT_FILE_MAX_BYTES` while a real agentlemancer is running against it; the
/// sidebar's own tick rotates the oversized file to a generation-`0` archive, and a fresh line
/// written *after* the rotation, into a fresh live file, is folded exactly as if the rotation had
/// never happened.
///
/// The volume is written by the stub fixture's own `burst` command — thousands of real
/// `PostToolUse` heartbeats, one real `agentlemancer hook claude` subprocess per line, from *inside*
/// the fixture's own pane, so the pane attribution and liveness the later `Waiting` assertion
/// depends on are the genuine article, never asserted from a synthetic, pane-less event. This is
/// deliberately the slowest test in the suite — crossing a real one-mebibyte cap the honest way,
/// one line at a time through the real reporter, rather than by faking the file's size — so it
/// gives itself a much longer deadline than [`Harness::start`]'s default.
///
/// If a rotation ever lost, duplicated, or mis-ordered a line, this is where it would show: the
/// `Busy` claim the archived heartbeats carry would not survive to be vetoed by the fresh
/// `PreToolUse` written after the rotation, and the questionnaire would read `Unknown` or stay
/// `Busy` instead of the corroborated `Waiting` this test asserts.
#[test]
#[ignore = "needs a real wezterm; run with --ignored, and budget a couple of minutes for it"]
fn rotation_under_volume_preserves_state_across_the_archive() -> Result<()> {
    let harness = harness!();
    // `reads` finds a row by its harness word, which only plain's M row draws on its first line.
    harness.write_config(PLAIN_LOOK)?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "rotation-volume")?;

    harness.send_line(fixture, "busy get to work")?;
    harness.wait_for_text(sidebar, "the Card to go Busy on the prompt", |text| {
        reads(text, CardState::Busy, "get to work")
    })?;

    // Comfortably past `EVENT_FILE_MAX_BYTES` (1 MiB) however short or long this run's temp
    // paths happen to make each line: `journeys.rs`'s own fixtures show a line is on the order
    // of 150-250 bytes, so 12 000 of them clears the cap several times over. This alone can take
    // well past `Harness::start`'s default deadline, so it is awaited with this file's own
    // longer budget ([`wait_up_to`]) rather than `Harness::wait_for_text`.
    harness.send_line(fixture, "burst 12000 Bash")?;
    wait_up_to(
        BURST_BUDGET,
        "the fixture to finish writing the burst",
        || Ok(harness.text(fixture)?.contains("burst 12000 Bash done")),
    )?;

    let archive = harness
        .events_root()
        .join("claude-code-rotation-volume.jsonl.0");
    wait_up_to(
        BURST_BUDGET,
        "the oversized live file to be rotated to a generation-0 archive",
        || Ok(archive.is_file()),
    )?;

    // Still Busy: the archived heartbeats' claim must have survived being renamed out from
    // under the fold exactly as it was before the rotation.
    let screen = harness.wait_for_text(
        sidebar,
        "the Card to still read Busy once the archive exists",
        |text| reads(text, CardState::Busy, "get to work"),
    )?;
    if rows_titled(&screen, "get to work") != 1 {
        bail!("rotation must never mint a second Card for the same Session: {screen}");
    }

    // The line that proves positions survived: written after the rotation, into a fresh live
    // file, attributed to the very same Session the archive holds the history of.
    harness.send_line(fixture, "ask")?;
    harness.wait_for_text(
        sidebar,
        "the post-rotation questionnaire to read Waiting, corroborated by the still-live pane",
        |text| reads(text, CardState::Waiting, "get to work"),
    )?;

    Ok(())
}
