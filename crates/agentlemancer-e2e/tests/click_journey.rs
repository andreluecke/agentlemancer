//! **J34 — the click** (Arc 17, `ADR-0035` Y4; extended by Arc 18, `ADR-0037`).
//!
//! A real agentlemancer, alone in a tab of a private mux window [`COLS`] wide — **M**, the list alone —
//! and one live agent whose turn ended while agentlemancer watched, so it is a Done row in Needs you.
//! Three left clicks on the line that row is first drawn on, each sent as the SGR report a
//! terminal writes, with a traced pass between the first and the second — the read of a Done is
//! held while it is selected, so the row stays under the cursor (ADR-0041's 2026-10-23 addendum):
//!
//! 1. the row is not the selection: the click **selects** it — the first Crypt header, selected
//!    beforehand, loses its marker — and arms nothing; the agent's pane stays where it was;
//! 2. the row is the selection, not armed: the click **arms** it — the footer's armed clause —
//!    and still moves no pane;
//! 3. the row is the armed agent: the click **Jumps** — the agent's pane becomes the active one
//!    of its tab — and disarms.
//!
//! The agent shares its tab with a shell that is made active first, because `wezterm cli list`
//! reports activity per tab (`is_active` is "the active pane of its own tab"; `journeys.rs`' J3):
//! within one tab the flip Jump performs is exact.
//!
//! Then a worktree row, `ψ feat` — the linked worktree of a project added before agentlemancer starts,
//! with no pane open in it — clicks the same way: a click **selects** it and arms nothing; a
//! second **arms** it — the mark `⇨` opens its row and the footer reads `armed ψ feat`; a right
//! click **disarms** it; armed again, a third click **goes there** — with no place open in the
//! worktree, a new pane in its folder — and disarms.
//!
//! `#[ignore]`d like every journey.

use std::path::Path;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::live_omp::{
    TraceReading, start_traced_agentlemancer, trace_reading, unix_millis_now,
};
use agentlemancer_e2e::playground::{ClickButton, mouse_report, strip_file_url};
use agentlemancer_e2e::{
    Harness, Placement, agent_row, window_cols_lua, worktree_armed, worktree_row,
};
use anyhow::{Context as _, Result, bail};
use serde_json::Value;

/// The word the footer's armed clause starts with in this run's words (`armed`; `picked` plain).
fn armed() -> &'static str {
    agentlemancer_core::lexicon::Term::Armed.display(agentlemancer_e2e::run_words())
}

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The width agentlemancer runs at, alone in a tab of the window: M. Confirmed on
/// `cli list` before the first click.
const COLS: u16 = 92;

/// The agent's title (its first prompt).
const TITLE: &str = "open the click gate";

/// The 0-based screen row of the agent's Done row in Needs you, as `screen` draws it.
fn done_row(screen: &str) -> Result<u16> {
    let line = agent_row(screen, CardState::Done, TITLE)
        .with_context(|| format!("no Done row titled {TITLE:?}:\n{screen}"))?;
    let row = screen
        .lines()
        .position(|candidate| std::ptr::eq(candidate, line))
        .context("the Done row is a line of the screen")?;
    u16::try_from(row).context("a screen row fits u16")
}

/// One plain left click on screen row `row` of the sidebar — the line the first click hit, so a
/// row that moved away under the cursor fails the journey (ADR-0041's 2026-10-23 addendum).
fn click_at(harness: &Harness, sidebar: u64, row: u16) -> Result<()> {
    harness.send(sidebar, &mouse_report(row, 5, ClickButton::Left, false))
}

/// Fails when `pane` is no longer the active pane of its tab: a click that only selects or arms
/// moved nothing.
fn still_active(harness: &Harness, pane: u64, after: &str) -> Result<()> {
    let found = harness.pane(pane)?;
    if !found.is_active {
        bail!("{after} moved the focus off the shell: {found:?}");
    }
    Ok(())
}

/// The linked worktree's row: its short name, the shared `clicks-` prefix removed.
const FEAT: &str = "ψ feat";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository under `root`: `clicks` on `main` and its linked worktree `clicks-feat` on
/// branch `feat`. Answers the repository's folder.
fn project(root: &Path) -> Result<std::path::PathBuf> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("clicks");
    let feat = sandbox.root().join("clicks-feat");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feat",
            &text(&feat),
            "main",
        ],
    )?;
    Ok(repo)
}

/// One plain or right click on `ψ feat`'s name, wherever the sidebar draws it now.
fn click_feat(harness: &Harness, sidebar: u64, button: ClickButton) -> Result<()> {
    let screen = harness.text(sidebar)?;
    let row = screen
        .lines()
        .position(|line| worktree_row(line, FEAT).is_some())
        .with_context(|| format!("{FEAT} is drawn:\n{screen}"))?;
    let row = u16::try_from(row).context("a screen row fits u16")?;
    harness.send(sidebar, &mouse_report(row, 5, button, false))
}

/// Whether `screen` draws `ψ feat` armed — its mark — and says so in the footer.
fn feat_armed(screen: &str) -> bool {
    worktree_row(screen, FEAT).is_some_and(worktree_armed)
        && screen.contains(&format!("{} {FEAT}", armed()))
}

/// Whether `screen` draws `ψ feat` with nothing armed: no mark on its row, no armed clause.
fn feat_unarmed(screen: &str) -> bool {
    worktree_row(screen, FEAT).is_some_and(|row| !worktree_armed(row)) && !screen.contains(armed())
}

/// Every pane's id with its folder (the `file://` URL stripped), as `wezterm cli list` reports.
fn folders(harness: &Harness) -> Result<Vec<(u64, String)>> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    value
        .as_array()
        .context("the pane list is an array")?
        .iter()
        .map(|pane| {
            let id = pane
                .get("pane_id")
                .and_then(Value::as_u64)
                .context("a pane's id")?;
            let cwd = pane.get("cwd").and_then(Value::as_str).unwrap_or_default();
            Ok((id, strip_file_url(cwd)))
        })
        .collect()
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j34_a_click_selects_a_second_arms_and_a_third_jumps() -> Result<()> {
    let harness = harness!();
    let repo = project(&harness.work_dir().with_file_name("j34"))?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // Traced, so the journey can wait for a pass that carried the first click's read.
    let trace = harness.work_dir().join("j34-trace.jsonl");
    let sidebar = start_traced_agentlemancer(&harness, &trace)?;
    harness.wait_for(
        "agentlemancer at the M width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let agent = harness.start_fixture(Placement::SplitOf(shell), "click-target")?;
    harness.send_line(agent, &format!("prompt {TITLE}"))?;
    harness.wait_for_text(sidebar, "the agent to settle Done in Needs you", |text| {
        agent_row(text, CardState::Done, TITLE).is_some()
    })?;

    // `split-pane` leaves the *new* pane active, so start from the opposite of what Jump does.
    harness.cli(&["activate-pane", "--pane-id", &shell.to_string()])?;
    harness.wait_for_pane("the shell to be the active pane of its tab", |pane| {
        pane.pane_id == shell && pane.is_active
    })?;

    // A selection the screen shows: the first Crypt header wears the selection, so the tint
    // moving onto the agent's attention row is what proves the first click selected it
    // (EDITED Arc 18 slice 4, R3: a header's selection is its tint, no `> ` marker).
    harness.select_first_crypt_header(sidebar)?;

    // Every click lands on the line the first one hit: the read of a Done is held while it is
    // selected, so the row stays put under the cursor (ADR-0041's 2026-10-23 addendum).
    let row = done_row(&harness.text(sidebar)?)?;
    click_at(&harness, sidebar, row)?;
    let screen = harness.wait_for_sidebar(sidebar, "the first click to select the agent", |s| {
        s.attention_selected()
    })?;
    if screen.text().contains(armed()) {
        bail!(
            "the first click armed the agent it only had to select:\n{}",
            screen.text()
        );
    }
    still_active(&harness, shell, "the first click")?;
    // A user's second click comes after a pass, not within one: wait until a snapshot gathered
    // after the first click is installed — the pass a delivered read would have cleared the Done
    // in, pulling the row out from under the next click.
    let clicked_at = unix_millis_now()?;
    harness.wait_for("a pass gathered after the first click", |_| {
        Ok((trace_reading(&trace, clicked_at)? != TraceReading::NoSnapshotAfter).then_some(()))
    })?;

    click_at(&harness, sidebar, row)?;
    let screen = harness.wait_for_text(sidebar, "the second click to arm the agent", |text| {
        text.contains(armed())
    })?;
    if done_row(&screen)? != row {
        bail!("the Done row moved away from the line clicked:\n{screen}");
    }
    still_active(&harness, shell, "the second click")?;

    click_at(&harness, sidebar, row)?;
    harness.wait_for_pane("the third click to Jump to the agent's pane", |pane| {
        pane.pane_id == agent && pane.is_active
    })?;
    harness.wait_for_text(sidebar, "the Jump to disarm", |text| {
        !text.contains(armed())
    })?;

    // The worktree row: select, arm, a right click disarms, arm, go.
    harness.wait_for_text(sidebar, "ψ feat drawn with nothing armed", feat_unarmed)?;
    click_feat(&harness, sidebar, ClickButton::Left)?;
    let screen = harness.wait_for_sidebar(sidebar, "the first click to select ψ feat", |s| {
        s.worktree_selected(FEAT)
    })?;
    if !feat_unarmed(screen.text()) {
        bail!(
            "the first click armed the worktree it only had to select:\n{}",
            screen.text()
        );
    }

    click_feat(&harness, sidebar, ClickButton::Left)?;
    harness.wait_for_text(sidebar, "the second click to arm ψ feat", feat_armed)?;

    click_feat(&harness, sidebar, ClickButton::Right)?;
    harness.wait_for_sidebar(sidebar, "the right click to disarm ψ feat", |s| {
        feat_unarmed(s.text()) && s.worktree_selected(FEAT)
    })?;

    click_feat(&harness, sidebar, ClickButton::Left)?;
    harness.wait_for_text(
        sidebar,
        "a click on the selected ψ feat to arm it",
        feat_armed,
    )?;

    let before: Vec<u64> = folders(&harness)?.into_iter().map(|(id, _)| id).collect();
    click_feat(&harness, sidebar, ClickButton::Left)?;
    // `wezterm cli list` spells a folder's URL with a trailing `/`.
    harness.wait_for("the third click to open a pane in ψ feat's folder", |h| {
        Ok(folders(h)?.into_iter().find(|(id, cwd)| {
            !before.contains(id) && cwd.trim_end_matches('/').ends_with("/clicks-feat")
        }))
    })?;
    harness.wait_for_text(sidebar, "going there to disarm ψ feat", feat_unarmed)?;
    Ok(())
}
