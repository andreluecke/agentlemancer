//! **J37 — one fold** (Arc 18, `ADR-0037` "One fold"; R7).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide — **M**, the list alone
//! — over one project: a repository, `folds`, with its main checkout and one linked worktree,
//! `folds-feat` (short name `feat`). Three live fixture agents: a Waiting and an Idle one in the
//! worktree, an Idle one in the main checkout. Once they have settled:
//!
//! 1. `ψ feat` wears the open arrow `▾`, its two agents' rows directly under it, its glyph block
//!    blank;
//! 2. a plain left click on that arrow folds it: the row selects (and never arms), its arrow
//!    reads `▸`, its glyph block draws both agents' glyphs, the most urgent first, and their agent
//!    rows are gone — while the Waiting agent keeps its row in Needs you and the main checkout
//!    stays open; `state.json` lists the worktree in `folded_chambers`;
//! 3. agentlemancer quits and starts again: `ψ feat` is drawn folded, from `state.json` alone;
//! 4. `space` on the selected `ψ feat` opens it: `▾`, the agent rows back under it, the block
//!    blank, and `folded_chambers` gone from `state.json` (omitted when empty, R7).
//!
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{
    Harness, NEEDS_YOU, Placement, list_column, row_state, section_row, window_cols_lua,
    worktree_arrow, worktree_row,
};
use agentlemancer_ui::{Design, GlyphTier, Glyphs, PerState};
use anyhow::{Context as _, Result, bail};

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The width agentlemancer runs at, alone in a tab of the window: M at the list's cap.
const COLS: u16 = 92;

/// The three agents: their session ids and titles (their first prompts).
const WAITING: (&str, &str) = ("j37-waiting", "answer the folded worktree");
const IDLE: (&str, &str) = ("j37-idle", "tidy the folded worktree");
const MAIN_IDLE: (&str, &str) = ("j37-main", "sweep the main checkout");

/// The worktree rows the project draws: the main checkout and the linked worktree, by its short
/// name (the shared `folds-` prefix removed).
const MAIN: &str = "⌂ main";
const FEAT: &str = "ψ feat";

/// The fold arrows at the default glyph tier.
const OPEN: &str = "▾";
const CLOSED: &str = "▸";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository under `root`: `folds` on `main` and its linked worktree `folds-feat` on branch
/// `feat`. Answers both folders.
fn project(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("folds");
    let feat = sandbox.root().join("folds-feat");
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
    Ok((repo, feat))
}

/// The agent rows drawn directly under the worktree row labelled `label` in `list`, top to
/// bottom: three blanks (the armed mark's cell and the indent), the Lineage arrow's cells, then
/// the state glyph in column 5 (R4) — up to the first line that is not one.
fn rows_under<'a>(list: &'a str, label: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = list.lines().collect();
    lines
        .iter()
        .position(|line| worktree_row(line, label).is_some())
        .map(|at| {
            lines[at + 1..]
                .iter()
                .take_while(|line| line.starts_with("   ") && row_state(line).is_some())
                .copied()
                .collect()
        })
        .unwrap_or_default()
}

/// The glyph block a folded `ψ feat` draws: its Waiting and its Idle agent, the most urgent
/// first, as the renderer spells it at the default tier (`agentlemancer_ui::agent_glyph_spans`).
fn feat_glyphs() -> String {
    let design = Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(GlyphTier::Unicode, PerState::default()),
    );
    agentlemancer_ui::agent_glyph_spans(&[CardState::Waiting, CardState::Idle], &design)
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Whether `list` draws `ψ feat` open: its open arrow, both its agents' rows under it, and no
/// glyph block (its row ends with its name).
fn feat_open(list: &str) -> bool {
    let titles: Vec<&str> = rows_under(list, FEAT)
        .into_iter()
        .filter_map(|row| [WAITING.1, IDLE.1].into_iter().find(|t| row.contains(t)))
        .collect();
    worktree_row(list, FEAT).is_some_and(|row| {
        worktree_arrow(row) == Some(OPEN) && !row.contains(feat_glyphs().as_str())
    }) && titles.len() == 2
}

/// Whether `list` draws `ψ feat` folded: its closed arrow, its glyph block at the row's end, and
/// no agent row under it.
fn feat_folded(list: &str) -> bool {
    worktree_row(list, FEAT).is_some_and(|row| {
        worktree_arrow(row) == Some(CLOSED) && row.trim_end().ends_with(feat_glyphs().as_str())
    }) && rows_under(list, FEAT).is_empty()
}

/// Whether the rest of `list` is as the fold leaves it: the Waiting agent's row in Needs you, and
/// the main checkout open over its own agent.
fn rest_unchanged(list: &str) -> bool {
    section_row(list, NEEDS_YOU, CardState::Waiting, WAITING.1).is_some()
        && worktree_row(list, MAIN).is_some_and(|row| worktree_arrow(row) == Some(OPEN))
        && rows_under(list, MAIN)
            .iter()
            .any(|row| row.contains(MAIN_IDLE.1))
}

/// The worktree folder `state.json` lists in `folded_chambers`, or an empty list when the key is
/// absent.
fn folded_chambers(harness: &Harness) -> Result<Vec<String>> {
    let Some(bytes) = harness.state_bytes()? else {
        return Ok(Vec::new());
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).context("state.json is JSON")?;
    Ok(value
        .get("folded_chambers")
        .and_then(serde_json::Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(|path| path.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default())
}

/// Starts agentlemancer alone in a new tab, at the window's M width.
fn start(harness: &Harness) -> Result<u64> {
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the M width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    Ok(sidebar)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j37_a_click_on_a_worktrees_arrow_folds_it_a_restart_keeps_it_and_space_opens_it() -> Result<()> {
    let harness = harness!();
    let (repo, feat) = project(&harness.work_dir().with_file_name("j37"))?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // Every agent settled before agentlemancer starts: each turn ended on its own screen, then the
    // worktree's first one asks.
    let waiting = harness.start_fixture_in(Placement::NewTab, WAITING.0, &feat)?;
    let idle = harness.start_fixture_in(Placement::NewTab, IDLE.0, &feat)?;
    let main_idle = harness.start_fixture_in(Placement::NewTab, MAIN_IDLE.0, &repo)?;
    for (pane, title) in [
        (waiting, WAITING.1),
        (idle, IDLE.1),
        (main_idle, MAIN_IDLE.1),
    ] {
        harness.send_line(pane, &format!("prompt {title}"))?;
        harness.wait_for_text(pane, &format!("{title}'s turn to end"), |screen| {
            screen.contains(&format!("idle after {title}"))
        })?;
    }
    harness.send_line(waiting, "ask")?;

    // (1) Open: the arrow, both agent rows under the worktree, no glyphs.
    let sidebar = start(&harness)?;
    let screen = harness.wait_for_text(sidebar, "ψ feat open over its two agents", |screen| {
        let list = list_column(screen, COLS);
        feat_open(&list) && rest_unchanged(&list)
    })?;

    // (2) A plain click on the arrow (column 1) folds it and selects the row.
    let row = list_column(&screen, COLS)
        .lines()
        .position(|line| worktree_row(line, FEAT).is_some())
        .context("ψ feat is drawn")?;
    let row = u16::try_from(row).context("a screen row fits u16")?;
    harness.send(sidebar, &mouse_report(row, 1, ClickButton::Left, false))?;
    let folded = harness.wait_for_sidebar(sidebar, "the click to fold ψ feat", |screen| {
        let list = list_column(screen.text(), COLS);
        feat_folded(&list) && rest_unchanged(&list) && screen.worktree_selected(FEAT)
    })?;
    if folded.text().contains("armed") {
        bail!(
            "a click on the arrow folds and selects, never arms:\n{}",
            folded.text()
        );
    }
    // The worktree's path as git lists it, which may resolve the temp dir's symlinks.
    harness.wait_for("state.json to list ψ feat as folded", |h| {
        let folded = folded_chambers(h)?;
        Ok((folded.len() == 1 && folded[0].ends_with("/folds-feat")).then_some(()))
    })?;

    // (3) A restart reads it folded from state.json.
    harness.send(sidebar, "q")?;
    harness.wait_for("the first agentlemancer to quit", |h| {
        Ok(h.panes()?
            .iter()
            .all(|pane| pane.pane_id != sidebar)
            .then_some(()))
    })?;
    let sidebar = start(&harness)?;
    harness.wait_for_text(sidebar, "ψ feat folded after the restart", |screen| {
        let list = list_column(screen, COLS);
        feat_folded(&list) && rest_unchanged(&list)
    })?;

    // (4) `space` on the selected worktree row opens it.
    harness.select_worktree_row(sidebar, FEAT)?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "space to open ψ feat", |screen| {
        let list = list_column(screen, COLS);
        feat_open(&list) && rest_unchanged(&list)
    })?;
    harness.wait_for("state.json to fold nothing", |h| {
        Ok(folded_chambers(h)?.is_empty().then_some(()))
    })?;
    Ok(())
}
