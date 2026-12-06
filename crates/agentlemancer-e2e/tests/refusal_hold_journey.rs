//! **J38 — a refused start stays readable** (bugfix-1, E3).
//!
//! A real agentlemancer whose `config.toml` names a relative `[programs]` path, which
//! `config::load` refuses before the terminal is touched:
//!
//! 1. a private `WezTerm` pane that execs agentlemancer **directly** — no shell, as
//!    the declarative `SplitPane` binding's `args = { '/ABSOLUTE/PATH/TO/agentlemancer' }`
//!    (`docs/wezterm-notes.md`) and the sidebar toggle's `exec` (`docs/wezterm.md`) do — shows the refusal and
//!    `press Enter to close`, and the pane is still alive after the process wrote them (the
//!    private mux tears a pane down the instant its process exits, so a listed pane is a living
//!    agentlemancer); one Enter closes it;
//! 2. the same refusal with stdin from a pipe (`/bin/sh -c 'agentlemancer < /dev/null'`) does not
//!    hold: the pane closes at once, as before.
//!
//! `#[ignore]`d like every journey.

use agentlemancer_e2e::{Harness, Placement};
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

/// The relative `[programs]` path the config names — refused by `config::load`, and short
/// enough that the refusal's echo of it never wraps across a line of the pane.
const RELATIVE: &str = "bin/claude";

/// What a held pane says under the error.
const PROMPT: &str = "press Enter to close";

/// Whether the private mux still lists `pane`.
fn listed(harness: &Harness, pane: u64) -> Result<bool> {
    Ok(harness.panes()?.iter().any(|found| found.pane_id == pane))
}

/// Waits until the private mux no longer lists `pane`.
fn wait_closed(harness: &Harness, pane: u64, what: &str) -> Result<()> {
    harness.wait_for(what, |harness| Ok((!listed(harness, pane)?).then_some(())))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j38_a_refused_start_holds_the_pane_until_enter_and_never_with_a_pipe() -> Result<()> {
    let harness = harness!();
    harness.write_config(&format!("[programs]\nclaude = \"{RELATIVE}\"\n"))?;
    let bin = harness.agentlemancer_bin().to_string_lossy().into_owned();

    // 1. Exec'd directly: the refusal and the prompt stay on screen, the pane alive.
    let held = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &[&bin])?;
    let screen = harness.wait_for_text(
        held,
        "the refusal naming the relative path, then the hold's prompt",
        |text| {
            text.contains("agentlemancer: ")
                && text.contains(&format!("\"{RELATIVE}\""))
                && text.contains(PROMPT)
        },
    )?;
    assert!(
        screen.find(RELATIVE) < screen.find(PROMPT),
        "the prompt must come after the refusal, found:\n{screen}"
    );
    assert!(
        listed(&harness, held)?,
        "the pane must still be alive after agentlemancer wrote the refusal and the prompt:\n{}",
        harness.diagnostics()
    );
    assert!(
        harness.text(held)?.contains(PROMPT),
        "the held pane must still show the prompt on a second read"
    );

    harness.send(held, "\r")?;
    wait_closed(&harness, held, "one Enter to close the held pane")?;

    // 2. stdin from a pipe: nobody can press Enter, so no hold — the pane closes at once.
    let piped = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/sh", "-c", &format!("'{bin}' < /dev/null")],
    )?;
    wait_closed(
        &harness,
        piped,
        "the piped refusal's pane to close at once, with no hold",
    )?;
    Ok(())
}
