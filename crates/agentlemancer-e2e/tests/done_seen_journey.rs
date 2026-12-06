//! **J22 — Done appears and is cleared by Jump** (Arc 14, criterion 33; `ADR-0029`).
//!
//! A turn ends in an unfocused pane of the private headless mux (`list-clients` lists no client,
//! so only a completed Jump is attendance): the real sidebar shows Done, Enter (Jump) clears it to
//! Idle and writes the seen mark, and a second agentlemancer instance reloads the mark from
//! `state.json` rather than re-showing the Done.
//!
//! `#[ignore]`d like every journey.

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, MUX_COLS, Placement, agent_row, detail_state, quiet_count};
use anyhow::{Result, bail};

/// Whether `screen` draws an agent in Done anywhere: a Done row in Needs you, or (never, by the
/// grammar — checked so a misplaced one cannot pass) a Done quiet row under its worktree.
fn any_done(screen: &str) -> bool {
    agent_row(screen, CardState::Done, "").is_some() || quiet_count(screen, CardState::Done) > 0
}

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

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j22_done_appears_jump_clears_it_and_a_second_instance_reloads_the_mark() -> Result<()> {
    let harness = harness!();
    let agent = harness.start_fixture(Placement::NewTab, "j22-turn")?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    // The journey's only agent; the stub's transcript names no title, so it is drawn under its
    // folder's name and every read below matches any title (`""`).
    harness.wait_for_text(sidebar, "the Session's Card", |text| {
        agent_row(text, CardState::Unknown, "").is_some()
    })?;

    // A turn that ran and ended after this instance started: a live turn-end edge.
    harness.send_line(agent, "prompt finish the parser")?;
    harness.wait_for_text(sidebar, "the unseen turn end to read Done", |text| {
        agent_row(text, CardState::Done, "").is_some()
    })?;

    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the Jump to clear Done to Idle", |text| {
        // The agent's quiet row under its worktree, no Done row in Needs you or the tree, and
        // the detail pane's own state line when it describes the Card (R20: split, never
        // narrowed). agentlemancer is alone in its tab, `MUX_COLS` wide: M, the list alone
        // (`ADR-0035`).
        agent_row(text, CardState::Idle, "").is_some()
            && !any_done(text)
            && detail_state(text, MUX_COLS).admits(|state| state == "Idle")
    })?;
    let saved = harness.state_bytes()?.unwrap_or_default();
    if !String::from_utf8_lossy(&saved).contains("\"seen\"") {
        bail!("the clear writes the seen mark into state.json");
    }

    let second = harness.start_agentlemancer(Placement::NewTab)?;
    let reloaded = harness.wait_for_text(second, "the second instance's Card", |text| {
        agent_row(text, CardState::Idle, "").is_some() || any_done(text)
    })?;
    if any_done(&reloaded) {
        bail!("a second instance re-showed a Done the first one cleared:\n{reloaded}");
    }
    Ok(())
}
