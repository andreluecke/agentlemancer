//! **J32 — the same list at 40, 92 and 187 columns** (Arc 17, `ADR-0035` Y1, Y11; Arc 18,
//! `ADR-0037` "No L", C3).
//!
//! One project — a repository, `layouts`, with its main checkout and one linked worktree,
//! `layouts-feat` (short name `feat`, Q10) — and three live fixture agents: a Waiting one and an
//! Idle one in the worktree, a Busy one in the main checkout. One private mux window
//! [`WINDOW_COLS`] wide, and three agentlemancers in it, each with its own selection, each width read
//! off `cli list`:
//!
//! - **S at 40** (a plain sidebar split): one line per agent and no harness column; nothing is
//!   selected at start (the pane's first selection is made only where the pane is drawn), so no
//!   row has grown; after the first `j` the top
//!   Needs you row — the Waiting agent — grows its second line, `ψ feat · cc · <reason>`.
//! - **M at 92** (a sidebar split resized by hand): the attention rows draw the project
//!   (`layouts`; EDITED 2026-10-24: was the worktree's short name), the harness `cc`, the reason
//!   and the age in columns, the quiet row its harness; no detail pane anywhere.
//! - **187** (alone in a tab of the window): M's list at its cap, then the boxed detail pane, 94
//!   columns — and, on the pane's first draw, before any key, the first Needs you agent selected
//!   (C3): the box's top border carries the Waiting agent's title and its `state` line reads
//!   Waiting.
//!
//! The same agent titles and the same worktree rows are drawn in all three.
//!
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    DetailState, Harness, Marked, PLAIN_LOOK, Placement, agent_row, attention_reason,
    detail_column, detail_state, list_column, window_cols_lua, worktree_row,
};
use anyhow::{Context as _, Result, bail, ensure};

/// The skip guard every journey opens with, the mux window [`WINDOW_COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The mux window's width: the pane's width for the agentlemancer alone in its tab.
const WINDOW_COLS: u16 = 187;

/// The operator's three widths: the sidebar, M, and M beside the revealed pane.
const S_COLS: u16 = 40;
const M_COLS: u16 = 92;
const PANE_COLS: u16 = WINDOW_COLS;

/// The three agents: their session ids, the state each is driven into, and their titles (short
/// enough to be drawn whole at 40 columns, so every width draws the same title).
const WAITING: (&str, CardState, &str) = ("j32-waiting", CardState::Waiting, "answer layouts");
const BUSY: (&str, CardState, &str) = ("j32-busy", CardState::Busy, "build layouts");
const IDLE: (&str, CardState, &str) = ("j32-idle", CardState::Idle, "tidy layouts");

/// The worktree rows the project draws: the main checkout and the linked worktree, by its short
/// name (the project's shared `layouts-` prefix removed, Q10).
const MAIN: &str = "⌂ main";
const FEAT: &str = "ψ feat";
/// The project's title, which an attention row names in M (ADR-0035's 2026-10-24 addendum).
const PROJECT: &str = "layouts";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository under `root`: `layouts` on `main` and its linked worktree `layouts-feat` on
/// branch `feat`. Answers both folders.
fn project(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("layouts");
    let feat = sandbox.root().join("layouts-feat");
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

/// Whether `list` (a list column) draws each agent in its state's one place (Waiting in Needs
/// you, Busy in Working, Idle under its worktree) and both worktree rows.
fn draws_everything(list: &str) -> bool {
    [WAITING, BUSY, IDLE]
        .iter()
        .all(|(_, state, title)| agent_row(list, *state, title).is_some())
        && worktree_row(list, MAIN).is_some()
        && worktree_row(list, FEAT).is_some()
}

/// The line under `title`'s attention row in `list`, when it is that row's grown second line:
/// three blanks, then text. Attention rows sit above the first project header, where
/// no other line opens with exactly three blanks.
fn second_line<'a>(list: &'a str, state: CardState, title: &str) -> Option<&'a str> {
    let row = agent_row(list, state, title)?;
    let lines: Vec<&str> = list.lines().collect();
    let at = lines.iter().position(|line| std::ptr::eq(*line, row))?;
    lines.get(at + 1).copied().filter(|line| {
        agentlemancer_e2e::after_first_cell(line)
            .is_some_and(|rest| rest.starts_with("  ") && !rest.trim().is_empty())
    })
}

/// Whether any attention row of `list` has grown a second line.
fn any_row_grown(list: &str) -> bool {
    [WAITING, BUSY]
        .iter()
        .any(|(_, state, title)| second_line(list, *state, title).is_some())
}

/// Whether anything of the boxed detail pane is drawn on `screen`.
fn boxed(screen: &str) -> bool {
    screen.contains('╭') || screen.contains('╰')
}

/// Whether `list` (a list column) is a frame drawn at `cols`: its divider spans exactly `cols`.
/// Both split widths are at or under the list's 92-column cap, so the divider spans the pane.
/// Until agentlemancer redraws after the resize, the screen still holds the narrower frame, whose
/// rows alone would pass [`draws_everything`].
fn drawn_at(list: &str, cols: u16) -> bool {
    list.lines().any(|line| {
        !line.is_empty()
            && line.chars().all(|c| c == '─')
            && line.chars().count() == usize::from(cols)
    })
}

/// Starts agentlemancer as a plain sidebar split of a fresh shell tab, resizes it to exactly `cols`
/// (confirmed on `cli list`), and waits until its list draws everything at that width.
fn start_split(harness: &Harness, cols: u16) -> Result<u64> {
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    // EDITED (Arc 20 slice 5, ADR-0052): the journey reads M's project and harness
    // columns and the curated agent pane, which only plain draws; it pins plain (J50 reads the
    // immersive layouts).
    harness.write_config(PLAIN_LOOK)?;
    let pane = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    harness.resize_to(pane, u64::from(cols))?;
    harness.wait_for_text(pane, &format!("everything drawn at {cols}"), |screen| {
        let list = list_column(screen, cols);
        drawn_at(&list, cols) && draws_everything(&list)
    })?;
    ensure!(
        harness.shape(pane)?.cols == u64::from(cols),
        "agentlemancer was read at {:?}, not {cols} columns",
        harness.shape(pane)?
    );
    Ok(pane)
}

/// S at 40: one line per agent, no harness column, nothing grown until the first `j`, which
/// selects the top Needs you row and grows it. Answers the Waiting agent's second line.
fn reads_s(harness: &Harness) -> Result<String> {
    let pane = start_split(harness, S_COLS)?;
    let screen = harness.text(pane)?;
    let list = list_column(&screen, S_COLS);
    if boxed(&screen) || detail_state(&screen, S_COLS) != DetailState::NoAgentPane {
        bail!("S draws no detail pane:\n{screen}");
    }
    if harness.sidebar(pane)?.marked() != Marked::Nothing || any_row_grown(&list) {
        bail!(
            "S selects nothing at start (no pane, no first selection), so no row has grown:\n{screen}"
        );
    }
    for (_, state, title) in [WAITING, BUSY, IDLE] {
        let row = agent_row(&list, state, title).context("drawn")?;
        if row.contains(" cc ") {
            bail!("S's {state:?} row draws no harness column: {row:?}\n{screen}");
        }
    }
    harness.send(pane, "j")?;
    let screen = harness.wait_for_text(pane, "the top Needs you row grown at 40", |screen| {
        second_line(&list_column(screen, S_COLS), WAITING.1, WAITING.2).is_some()
    })?;
    let list = list_column(&screen, S_COLS);
    let second = second_line(&list, WAITING.1, WAITING.2)
        .context("grown")?
        .to_owned();
    if !second
        .trim_start_matches([' ', '▌'])
        .starts_with(&format!("{FEAT} · cc · "))
    {
        bail!("the grown row reads its worktree, harness and reason: {second:?}\n{screen}");
    }
    if second_line(&list, BUSY.1, BUSY.2).is_some() {
        bail!("only the selected row grows:\n{screen}");
    }
    Ok(second)
}

/// M at 92: the columns on the attention rows and the quiet row's harness, no detail pane.
/// Answers the Waiting row's reason.
fn reads_m(harness: &Harness) -> Result<String> {
    let pane = start_split(harness, M_COLS)?;
    let screen = harness.text(pane)?;
    let list = list_column(&screen, M_COLS);
    if boxed(&screen) || detail_state(&screen, M_COLS) != DetailState::NoAgentPane {
        bail!("M draws no detail pane:\n{screen}");
    }
    // EDITED (2026-10-24, ADR-0035 addendum): the attention row names its project, not its
    // worktree; the worktree is on the selected row's second line (read in S above).
    for (_, state, title) in [WAITING, BUSY] {
        let row = agent_row(&list, state, title).context("drawn")?;
        let reason = attention_reason(row).unwrap_or_default();
        if !row.contains(&format!(" {PROJECT} "))
            || row.contains(FEAT)
            || row.contains(MAIN)
            || !row.contains(" cc ")
            || reason.is_empty()
        {
            bail!(
                "M's {state:?} row draws its project {PROJECT:?}, harness, reason and age: \
                 {row:?}\n{screen}"
            );
        }
    }
    let idle = agent_row(&list, IDLE.1, IDLE.2).context("drawn")?;
    if !idle.contains(" cc ") {
        bail!("M's quiet row draws its harness: {idle:?}\n{screen}");
    }
    let waiting = agent_row(&list, WAITING.1, WAITING.2).context("drawn")?;
    Ok(attention_reason(waiting).unwrap_or_default().to_owned())
}

/// 187: M's list at its cap and the boxed detail pane, the first Needs you agent selected on the
/// pane's first draw, before any key (C3).
fn reads_the_pane(harness: &Harness) -> Result<()> {
    harness.write_config(PLAIN_LOOK)?;
    let pane = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the width the window was opened with",
        |h| Ok((h.shape(pane)?.cols == u64::from(PANE_COLS)).then_some(())),
    )?;
    // No key is sent to this agentlemancer: the selection is the pane's first draw's.
    let screen = harness.wait_for_text(pane, "the list and the Waiting agent's box", |screen| {
        draws_everything(&list_column(screen, PANE_COLS))
            && detail_column(screen, PANE_COLS)
                .lines()
                .any(|line| line == WAITING.2)
    })?;
    let detail = detail_column(&screen, PANE_COLS);
    let title_on_border = screen.lines().any(|line| {
        line.split_once('╭')
            .is_some_and(|(_, border)| border.contains(&format!(" {} ", WAITING.2)))
    });
    if !title_on_border || !screen.contains('╰') {
        bail!(
            "the detail pane is drawn boxed, the selected agent's title on its border:\n{screen}"
        );
    }
    if detail_state(&screen, PANE_COLS) != DetailState::Reads("Waiting".to_owned()) {
        bail!("the pane's first draw selects the top Needs you agent (C3):\n{detail}\n\n{screen}");
    }
    let list = list_column(&screen, PANE_COLS);
    let waiting = agent_row(&list, WAITING.1, WAITING.2).context("drawn")?;
    if !waiting.contains(&format!(" {PROJECT} ")) || !waiting.contains(" cc ") {
        bail!("the list beside the pane is M's, its columns included: {waiting:?}\n{screen}");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j32_the_same_project_reads_at_40_92_and_187_and_the_panes_first_draw_selects_its_first_row()
-> Result<()> {
    // RENAMED (Arc 18 slice 2, ADR-0037 "No L"; was `j32_the_same_project_reads_s_m_and_l_and_l_
    // selects_its_first_row_at_start`): no behaviour change.
    let harness = harness!();
    let (repo, feat) = project(&harness.work_dir().with_file_name("j32"))?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // The three agents, settled before any agentlemancer starts: each turn ended on its own screen.
    let waiting = harness.start_fixture_in(Placement::NewTab, WAITING.0, &feat)?;
    let idle = harness.start_fixture_in(Placement::NewTab, IDLE.0, &feat)?;
    let busy = harness.start_fixture_in(Placement::NewTab, BUSY.0, &repo)?;
    for (pane, title) in [(waiting, WAITING.2), (idle, IDLE.2)] {
        harness.send_line(pane, &format!("prompt {title}"))?;
        harness.wait_for_text(pane, &format!("{title}'s turn to end"), |screen| {
            screen.contains(&format!("idle after {title}"))
        })?;
    }
    harness.send_line(waiting, "ask")?;
    harness.send_line(busy, &format!("busy {}", BUSY.2))?;

    // S first: it waits for every agent in its state's place, so the wider ones start settled.
    let s_second = reads_s(&harness)?;
    let m_reason = reads_m(&harness)?;
    // The reason is today's last piece; the vitals (ADR-0051) follow it on the grown line.
    if !s_second.contains(&format!(" · {m_reason} · "))
        && !s_second.ends_with(&format!(" · {m_reason}"))
    {
        bail!(
            "S's grown row and M's reason column say the same reason: {s_second:?} / {m_reason:?}"
        );
    }
    reads_the_pane(&harness)
}
