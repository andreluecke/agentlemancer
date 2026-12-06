//! **J61 — a single quote no longer refuses any spawn** (Arc 22 slice 2, S2-A1; ADR-0010 amended
//! 2026-11-12).
//!
//! In a private mux, through the real login-shell wrapper and real zsh children:
//! 1. a `[programs] claude` path inside a folder `o'brien` is accepted, and **Resurrect** of a Dead Card
//!    execs it — the stub records that path as its `argv[0]` and the resume arguments;
//! 2. **Summon** by `s` on a worktree row execs the same kind of path (a recording stand-in);
//! 3. a Spell file's `run` command holding `'`, spaces, `$`, `;`, backticks, a backslash and a newline reaches
//!    zsh literally (the other composer), and an **executable Spell** whose file name holds `'` casts and runs;
//!    a marker a broken quote would create never appears.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, Placement, agent_row, per_words};
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    Project, begin, open_list, select_spell, sidebar_over, spell_file, start, start_sidebar, text,
    transcript_with, wait_footer, witness,
};
use spell_layout::{quiet_zsh, recorder_at, wait_recorded};

/// M at the list's cap.
const COLS: u16 = 92;

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j61_resurrect_execs_a_configured_path_holding_an_apostrophe() -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let folder = harness.work_dir().with_file_name("o'brien");
    std::fs::create_dir_all(&folder).context("the apostrophe folder")?;
    let claude = folder.join("claude");
    std::os::unix::fs::symlink(harness.stub_bin(), &claude).context("linking the stub")?;
    harness.write_config(&format!("[programs]\nclaude = \"{}\"\n", text(&claude)))?;
    let session = "j61-resurrect";

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::SplitOf(sidebar), session)?;
    harness.send_line(fixture, "prompt keep the quote")?;
    harness.wait_for_text(sidebar, "the agent Done", |screen| {
        agent_row(screen, CardState::Done, "keep the quote").is_some()
    })?;
    harness.send_line(fixture, "end")?;
    harness.wait_for_text(sidebar, "the agent Dead", |screen| {
        agent_row(screen, CardState::Dead, "keep the quote").is_some()
    })?;
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;
    let invocation = harness.wait_for("the resume through the quoted path", |h| {
        Ok(h.stub_invocations()?
            .into_iter()
            .find(|line| line.contains(&format!("args=--resume {session}"))))
    })?;
    ensure!(
        invocation.contains(&format!("argv0={} ", text(&claude))),
        "Resurrect exec'd the configured path holding a single quote: {invocation}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j61_summon_from_a_worktree_row_execs_a_configured_path_holding_an_apostrophe() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let quoted = seen.path().join("it's $here; `x`").join("claude");
    recorder_at(&quoted, seen.path(), "claude")?;
    harness.write_config(&format!(
        "[programs]\nclaude = \"{}\"\n",
        text(&quoted).replace('\\', "\\\\")
    ))?;
    let project = Project::new(&harness, "j61-summon")?;
    let alpha = project.add("alpha")?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.select_worktree_row(sidebar, "ψ alpha")?;
    harness.send(sidebar, "s")?;
    harness.wait_for_text(sidebar, "the Summon picker", |screen| {
        screen.contains("j/k pick")
    })?;
    harness.send(sidebar, "\r")?;
    let argv = wait_recorded(&harness, seen.path(), "claude", 1)?;
    ensure!(
        argv[0] == [quoted.as_os_str().as_encoded_bytes().to_vec()],
        "Summon exec'd the quoted path with no argument (no prompt changes nothing): {argv:?}"
    );
    ensure!(
        !seen.path().join("x").exists() && !alpha.join("x").exists(),
        "no backtick in the path ran"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j61_run_commands_and_an_executable_path_holding_apostrophes_reach_zsh_literally() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    let literal = w.join("literal");
    let injected = w.join("injected");
    // The command's own quoting, as an author writes it: the wrapper must hand zsh these bytes unchanged.
    let command = format!(
        "printf '%s\\n' 'it'\"'\"'s' '$HOME;`touch {injected}`' 'back\\slash' > '{literal}'\necho 'second line' >> '{literal}'",
        injected = text(&injected),
        literal = text(&literal),
    );
    spell_file(
        &harness,
        "quotes.toml",
        &format!(
            "version = 1\nname = \"Quotes\"\n\n[[steps]]\nkind = \"run\"\ncommand = '''\n{command}\n'''\n"
        ),
    )?;
    let executable = harness.spells_dir().join("o'brien");
    agentlemancer_testkit::write_executable(
        &executable,
        &format!(
            "#!/bin/sh\nprintf '%s' \"$0\" > '{}'\n",
            text(&w.join("executable-ran"))
        ),
    )
    .context("writing the executable Spell")?;

    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "quotes.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the run finished",
        per_words("Spell 'Quotes' finished", "script 'Quotes' finished"),
    )?;
    transcript_with(&harness, sidebar, &["ran: 1 run"])?;
    let written = std::fs::read_to_string(&literal).context("the command's output")?;
    ensure!(
        written
            == format!(
                "it's\n$HOME;`touch {}`\nback\\slash\nsecond line\n",
                text(&injected)
            ),
        "zsh received the command as written: {written:?}"
    );
    ensure!(!injected.exists(), "no quoted backtick ran");

    open_list(&harness, sidebar)?;
    select_spell(&harness, sidebar, "o'brien")?;
    harness.send(sidebar, "\r")?;
    // The witness is created (empty) by the shell's redirection before `printf` writes: only a non-empty read is the
    // Spell's output; the exact comparison below stays the assertion.
    let ran = harness.wait_for("the executable Spell to run and write its path", |_| {
        Ok(std::fs::read(w.join("executable-ran"))
            .ok()
            .filter(|bytes| !bytes.is_empty()))
    })?;
    ensure!(
        ran == executable.as_os_str().as_encoded_bytes(),
        "the executable Spell ran under its own quoted path: {:?}",
        String::from_utf8_lossy(&ran)
    );
    Ok(())
}
