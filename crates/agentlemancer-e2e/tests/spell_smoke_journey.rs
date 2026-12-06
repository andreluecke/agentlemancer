//! **J60 — the slice's smoke: `S`, answers, a real worktree, a held run, a live agent** (Arc 22
//! slice 1, ADR-0057; the S1 smoke).
//!
//! A real agentlemancer in a private mux window 92 columns wide over the repository `repo`: from the
//! project's header, `S` casts a Spell file that asks a branch name (text) and an agent (choices),
//! creates the worktree from the frozen project, runs a command that is held on a FIFO while the
//! cockpit's selection moves, then — released — summons the chosen stand-in in a new tab titled
//! `ψ <short>`; the transcript, git and the mux are inspected afterwards.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;

use agentlemancer_e2e::per_words;
use anyhow::{Result, ensure};
use spell_cast::{
    Project, answer_choice, answer_text, arrival, begin, close_spellbook, configure_stand_ins,
    fifo, listed, release, script, select_row_containing, sidebar_over, spell_file, start,
    step_clause, text, transcript_with, wait_footer, witness,
};

/// M at the list's cap.
const COLS: u16 = 92;

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j60_s_answers_a_worktree_a_held_run_and_a_live_agent() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j60-smoke")?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let build = w.join("build.sh");
    script(
        &build,
        &format!(
            "echo building in \"$PWD\"\ntouch '{held}'\nread line < '{gate}'\necho built",
            held = text(&w.join("held")),
            gate = text(&gate),
        ),
    )?;
    spell_file(
        &harness,
        "start-work.toml",
        &format!(
            "version = 1\nname = \"Start work\"\n\n\
             [[inputs]]\nid = \"branch\"\nlabel = \"Branch name\"\n\n\
             [[inputs]]\nid = \"agent\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"opencode\", \"omp\"]\n\n\
             [[steps]]\nkind = \"worktree.add\"\nid = \"wt\"\nname = \"{{input.branch}}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{build}\"\ncwd = \"{{steps.wt.path}}\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.agent}}\"\ncwd = \"{{steps.wt.path}}\"\n",
            build = text(&build),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;
    let before = listed(&harness)?;

    begin(&harness, sidebar, "start-work.toml")?;
    answer_text(&harness, sidebar, ("Branch name", 1, 2), "smoke")?;
    answer_choice(&harness, sidebar, ("Agent", 2, 2), 1)?;
    harness.wait_for("the build to be held", |_| {
        Ok(w.join("held").exists().then_some(()))
    })?;
    wait_footer(
        &harness,
        sidebar,
        "the running footer",
        &step_clause(2, 3, "run"),
    )?;
    let path = project.sibling("smoke");
    ensure!(
        project.worktrees()?.contains(&path) && project.has_branch("smoke")?,
        "the worktree exists while the build is held"
    );

    // Navigation while the captured command is held.
    // Peel the Spellbook view by view, each by its witness: a blind extra `esc` on the bare sidebar
    // would be CancelRunning and stop the held build.
    close_spellbook(&harness, sidebar)?;
    let moved = harness.sidebar(sidebar)?;
    let at = moved.selected_line().map(|(row, _)| row);
    harness.send(sidebar, "j")?;
    harness.wait_for("the selection to move while the build is held", |h| {
        let now = h.sidebar(sidebar)?;
        Ok((now.selected_line().map(|(row, _)| row) != at).then_some(()))
    })?;
    ensure!(
        listed(&harness)?.len() == before.len(),
        "no agent before its Step"
    );

    release(&gate)?;
    let agent = arrival(&harness, &before, &path, "opencode")?;
    ensure!(
        agent.tab_title == "ψ smoke",
        "the new tab is titled with the worktree's short name: {:?}",
        agent.tab_title
    );
    wait_footer(
        &harness,
        sidebar,
        "the finished cast",
        per_words(
            "Spell 'Start work' finished",
            "script 'Start work' finished",
        ),
    )?;
    transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 worktree.add wt",
            "ran: 2 run",
            "ran: 3 summon",
            "stdout: built",
        ],
    )?;
    Ok(())
}
