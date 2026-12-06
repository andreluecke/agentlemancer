//! **J35 — `.` hides and shows the Dead agents** (Arc 17 follow-up, `ADR-0035`'s 2026-10-18
//! note).
//!
//! A real agentlemancer whose `config.toml` says `[list] dead = "hidden"`, over two Sessions that ended
//! before it started (Dead) and one that is still at its prompt (Idle):
//!
//! 1. it starts with the Dead agents hidden, as the config says: no Dead quiet row, the Idle one
//!    listed, and the list's header line saying `2 dead hidden`;
//! 2. the Finder still lists a hidden Dead Session — Resurrect stays reachable there;
//! 3. `.` shows them: both Dead quiet rows, and the header line no longer says anything is hidden;
//! 4. `.` again hides them.
//!
//! `#[ignore]`d like every journey.

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, Placement, finder_row, finder_table, quiet_count, quiet_row};
use anyhow::Result;

/// The skip guard every journey opens with.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The two Dead Sessions' titles (their first prompts).
const DEAD: [&str; 2] = ["sort the graveyard", "bury the evidence"];

/// The living Session's title.
const LIVING: &str = "keep the lamp lit";

/// What the header line says while both Dead agents are hidden.
const HIDDEN: &str = "2 dead hidden";

/// Whether `text` lists the Idle agent, no Dead quiet row, and says both Dead agents are hidden.
fn reads_hidden(text: &str) -> bool {
    quiet_row(text, CardState::Idle, LIVING).is_some()
        && quiet_count(text, CardState::Dead) == 0
        && text.contains(HIDDEN)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j35_dot_hides_and_shows_the_dead_agents_starting_from_the_config() -> Result<()> {
    let harness = harness!();

    // Two Sessions that ended before agentlemancer started: a transcript each and the hook events
    // their reporter appended. No pane — they are Dead.
    for (session, prompt) in [("toggle-dead-one", DEAD[0]), ("toggle-dead-two", DEAD[1])] {
        harness.write_transcript(session, prompt)?;
        for kind in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
            harness.hook(session, kind, None)?;
        }
    }
    harness.track(&["toggle-dead-one", "toggle-dead-two", "toggle-live"])?;
    let fixture = harness.start_fixture(Placement::NewTab, "toggle-live")?;
    harness.send_line(fixture, &format!("prompt {LIVING}"))?;
    harness.wait_for_text(fixture, "the live Session to finish its turn", |text| {
        text.contains(&format!("idle after {LIVING}"))
    })?;

    harness.write_config("[list]\ndead = \"hidden\"\n")?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(
        sidebar,
        "the config's `hidden`: no Dead row, the Idle one, and the hidden count",
        reads_hidden,
    )?;

    harness.send(sidebar, "f")?;
    harness.wait_for_text(
        sidebar,
        "the Finder to list a hidden Dead Session",
        |text| finder_row(&finder_table(text), DEAD[0]).is_some(),
    )?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(
        sidebar,
        "the Finder to close onto the hidden list",
        reads_hidden,
    )?;

    harness.send(sidebar, ".")?;
    harness.wait_for_text(
        sidebar,
        "`.` to show both Dead quiet rows and stop saying any are hidden",
        |text| {
            DEAD.iter()
                .all(|title| quiet_row(text, CardState::Dead, title).is_some())
                && quiet_row(text, CardState::Idle, LIVING).is_some()
                && !text.contains(HIDDEN)
        },
    )?;

    harness.send(sidebar, ".")?;
    harness.wait_for_text(sidebar, "`.` again to hide them", reads_hidden)?;
    Ok(())
}
