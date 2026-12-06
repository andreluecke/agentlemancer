//! **J63 — worked (a) from the reference: a branch, its agent on the left, its build on the right, the agent
//! focused** (Arc 22 slice 2, S2-A3 and S2-A7's casting half; ADR-0057's slice 2 amendment;
//! the S2 smoke's scripted form).
//!
//! Worked example (a) is extracted from what the built `gentle spell new` writes and cast unchanged from `S` in
//! a private mux 92 columns wide over the repository `repo`, the branch name typed into the real field.
//! `claude` is a recording stand-in; `make` is a stand-in on `PATH` that records where it ran and is held on a
//! FIFO. The Spell finishes while the build is held (the pane is not a captured run); the worktree, the
//! `ψ <short>` tab, the agent left and the build right in the worktree, and the agent as its tab's active pane
//! are read from git and `wezterm cli list`; released, the build's pane stays and answers a typed command.
//! C4 (the operator's desk) proves the kept shell natively.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    Project, answer_text, begin, release, select_row_containing, sidebar_over, start_with_shims,
    text, transcript_with, wait_footer, witness,
};
use spell_layout::{
    UP, geo, geometry, held_make, recorders, reference_example, shell_answers, wait_recorded,
};

/// M at the list's cap.
const COLS: u16 = 92;

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "the whole worked cast, observed end to end"
)]
fn j63_worked_a_from_the_reference_branch_agent_left_build_right_agent_focused() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let argv = w.join("argv");
    recorders(&harness, &argv, "")?;
    held_make(shims.path(), w)?;
    let example = reference_example(&harness, "# ── Example (a)", "worked-a.toml")?;
    let name = "Branch with agent and build";
    ensure!(
        example.contains(&format!("name = \"{name}\"")),
        "the reference's (a): {example}"
    );
    let project = Project::new(&harness, "j63-worked-a")?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;

    begin(&harness, sidebar, "worked-a.toml")?;
    answer_text(&harness, sidebar, ("Branch name", 1, 1), "fix-login")?;
    harness.wait_for("the build to be held", |_| {
        Ok(w.join("make-held").exists().then_some(()))
    })?;
    wait_footer(
        &harness,
        sidebar,
        "the Spell finished while the build is held",
        per_words(
            &format!("Spell '{name}' finished"),
            &format!("script '{name}' finished"),
        ),
    )?;

    let worktree = project.sibling("fix-login");
    ensure!(
        project.worktrees()?.contains(&worktree) && project.has_branch("fix-login")?,
        "the worktree exists on its branch"
    );
    let calls = wait_recorded(&harness, &argv, "claude", 1)?;
    ensure!(
        calls.len() == 1 && calls[0].len() == 1,
        "one agent, no prompt: {calls:?}"
    );
    let made = std::fs::read_to_string(w.join("make-called")).context("make's record")?;
    ensure!(
        made == format!("{}\nbuild\n", text(&worktree)),
        "`make build` ran in the worktree: {made:?}"
    );

    let panes = geometry(&harness)?;
    let in_tree: Vec<_> = panes.iter().filter(|found| found.cwd == worktree).collect();
    ensure!(
        in_tree.len() == 2,
        "an agent and a build pane in the worktree: {panes:?}"
    );
    let agent = harness.wait_for("the agent's pane", |h| {
        for found in &in_tree {
            if h.text(found.pane)?.contains(&format!("{UP}claude")) {
                return Ok(Some((*found).clone()));
            }
        }
        Ok(None)
    })?;
    let build = in_tree
        .iter()
        .find(|found| found.pane != agent.pane)
        .map(|found| (*found).clone())
        .context("the build's pane")?;
    ensure!(
        agent.tab == build.tab && agent.tab_title == "ψ fix-login",
        "one new tab titled ψ fix-login: {agent:?} {build:?}"
    );
    ensure!(
        !panes
            .iter()
            .any(|found| found.tab == agent.tab && found.cwd != worktree),
        "the tab is the Spell's own: {panes:?}"
    );
    ensure!(
        build.left > agent.left && build.top == agent.top,
        "the agent on the left, the build on the right: {agent:?} {build:?}"
    );
    ensure!(
        agent.active && !build.active,
        "the Final focus: the agent is its tab's active pane: {agent:?} {build:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 worktree.add wt",
            "ran: 2 summon agent",
            "ran: 3 pane",
            &format!(
                "focus: pane {} (step 2, the last agent) is its tab's active pane",
                agent.pane
            ),
        ],
    )?;

    // Released, the build ends; its pane stays an interactive shell.
    release(&w.join("make-gate"))?;
    harness.wait_for_text(build.pane, "the build to finish", |screen| {
        screen.contains("built")
    })?;
    shell_answers(&harness, build.pane, "echo kept-$((40+2))", "kept-42")?;
    ensure!(
        geo(&harness, build.pane)?.cwd == worktree,
        "still the worktree's shell"
    );
    Ok(())
}
