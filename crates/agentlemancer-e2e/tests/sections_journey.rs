//! **J36 — the sections hidden** (Arc 18, `ADR-0037` "Every agent under its worktree", C1).
//!
//! A real agentlemancer whose `config.toml` says `[list] sections = "hidden"`, alone in a tab of a
//! private mux window [`COLS`] wide — **M**, the list alone — over one project: a repository,
//! `sections`, with its main checkout and one linked worktree, `sections-feat` (short name
//! `feat`). Two live fixture agents: a Waiting one in the worktree and an Idle one in the main
//! checkout. Once both have settled, the list reads:
//!
//! 1. no `NEEDS YOU` or `WORKING` section header, no attention row, and no divider;
//! 2. the list's top line still counts who needs you (`◆1`), and so does the project header;
//! 3. the Waiting agent listed by its agent row, directly under `ψ feat` — glyph, title, harness,
//!    its reason and its age, as M draws an agent row — and the Idle agent's quiet row under
//!    `⌂ main`.
//!
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    Harness, PLAIN_LOOK, Placement, attention_reason, attention_rows, list_column, quiet_row,
    tree_row, window_cols_lua, worktree_row,
};
use anyhow::{Result, bail};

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

/// The two agents: their session ids and titles (their first prompts).
const WAITING: (&str, &str) = ("j36-waiting", "answer the hidden sections");
const IDLE: (&str, &str) = ("j36-idle", "tidy the hidden sections");

/// The worktree rows the project draws: the main checkout and the linked worktree, by its short
/// name (the shared `sections-` prefix removed).
const MAIN: &str = "⌂ main";
const FEAT: &str = "ψ feat";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository under `root`: `sections` on `main` and its linked worktree `sections-feat` on
/// branch `feat`. Answers both folders.
fn project(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("sections");
    let feat = sandbox.root().join("sections-feat");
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

/// The index of `wanted` among `list`'s lines, by identity.
fn line_index(list: &str, wanted: &str) -> Option<usize> {
    list.lines().position(|line| std::ptr::eq(line, wanted))
}

/// Whether `list` reads the sections hidden with both agents settled: the Waiting agent's row
/// directly under `ψ feat`, the Idle agent's quiet row, and no attention row.
fn settled(list: &str) -> bool {
    let feat = worktree_row(list, FEAT).and_then(|row| line_index(list, row));
    let waiting =
        tree_row(list, CardState::Waiting, WAITING.1).and_then(|row| line_index(list, row));
    matches!((feat, waiting), (Some(feat), Some(waiting)) if waiting == feat + 1)
        && quiet_row(list, CardState::Idle, IDLE.1).is_some()
        && attention_rows(list).is_empty()
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j36_with_the_sections_hidden_the_waiting_agent_is_listed_under_its_worktree() -> Result<()> {
    let harness = harness!();
    let (repo, feat) = project(&harness.work_dir().with_file_name("j36"))?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // Both agents settled before agentlemancer starts: each turn ended on its own screen, then the
    // worktree's one asks.
    let waiting = harness.start_fixture_in(Placement::NewTab, WAITING.0, &feat)?;
    let idle = harness.start_fixture_in(Placement::NewTab, IDLE.0, &repo)?;
    for (pane, title) in [(waiting, WAITING.1), (idle, IDLE.1)] {
        harness.send_line(pane, &format!("prompt {title}"))?;
        harness.wait_for_text(pane, &format!("{title}'s turn to end"), |screen| {
            screen.contains(&format!("idle after {title}"))
        })?;
    }
    harness.send_line(waiting, "ask")?;

    // EDITED (Arc 20 slice 5, ADR-0052): the journey reads M's harness column
    // (` cc `), which only plain draws since I24; it pins plain.
    harness.write_config(&format!("{PLAIN_LOOK}[list]\nsections = \"hidden\"\n"))?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the M width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    let screen = harness.wait_for_text(
        sidebar,
        "the Waiting agent under its worktree, the sections hidden",
        |screen| settled(&list_column(screen, COLS)),
    )?;
    let list = list_column(&screen, COLS);

    if list
        .lines()
        .any(|line| line.starts_with("NEEDS YOU") || line.starts_with("WORKING"))
    {
        bail!("no section header while the sections are hidden:\n{screen}");
    }
    if list
        .lines()
        .any(|line| !line.is_empty() && line.chars().all(|cell| cell == '─'))
    {
        bail!("no divider: it follows a section, and there is none:\n{screen}");
    }
    if !list.lines().next().is_some_and(|top| top.starts_with("◆1")) {
        bail!("the top line still counts the Waiting agent:\n{screen}");
    }
    if !list
        .lines()
        .any(|line| line.contains("sections") && line.trim_end().ends_with("◆1"))
    {
        bail!("the project header still counts the Waiting agent:\n{screen}");
    }
    let Some(row) = tree_row(&list, CardState::Waiting, WAITING.1) else {
        bail!("the Waiting agent has its agent row:\n{screen}");
    };
    let reason = attention_reason(row).unwrap_or_default();
    // The age: the row's last token, a number then its unit (`45s`, `3m`), never the unknown `?`.
    let age = row.split_whitespace().last().unwrap_or_default();
    let numeric_age = age
        .strip_suffix(['s', 'm', 'h', 'd', 'w'])
        .is_some_and(|count| !count.is_empty() && count.chars().all(|c| c.is_ascii_digit()));
    if !row.contains(" cc ") || reason.is_empty() || !numeric_age || row.contains(FEAT) {
        bail!(
            "M's agent row draws the harness, the reason and the age, and no worktree column — its \
             worktree is the row above: {row:?}\n{screen}"
        );
    }
    if worktree_row(&list, MAIN).is_none() {
        bail!("the main checkout's row is drawn:\n{screen}");
    }
    Ok(())
}
