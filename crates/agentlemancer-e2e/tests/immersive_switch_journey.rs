//! **J49 — one world, only the mode changed** (Arc 20 slice 4, acceptance A3, P4.3; ADR-0051).
//!
//! A real agentlemancer at [`COLS`] columns (M, the list alone) over one fixture world: a
//! repository `j49` with its main checkout and the linked worktree `j49-feat` (short name `feat`),
//! a Waiting agent in the worktree (split off a shell, so a Jump has somewhere to come from), a Busy
//! and an Idle agent in the main checkout, and a Dead Session. agentlemancer is started three times
//! over that same world, the config differing **only** in its mode — every config also says
//! `[list] animation = "off"`, so a Busy glyph is the still one the row readers look for:
//!
//! 1. no `[theme] mode` → immersive: the headers on bars (` NEEDS YOU · 1`), `!` in the Waiting
//!    agent's glyph cell on both copies (ADR-0052, I23; was beside the glyph), the selected
//!    Waiting row's second line ending in `Lv …`;
//! 2. `mode = "plain"` → today's headers (`NEEDS YOU 1`), no marker, the second line ending in the
//!    plain vitals (`turns …`);
//! 3. `mode = "loud"` → immersive, and the notices say `invalid theme mode; using immersive`.
//!
//! In every run: the same rows; one blank line between the sections and one before the divider;
//! `.` hides and shows the Dead agent; `space` folds and opens the worktree; a click selects the
//! Waiting row, a second arms it, a third Jumps to its pane.
//!
//! Each config is written verbatim ([`Harness::write_config_verbatim`]): the journey's subject is
//! the mode itself, so `AGENTLEMANCER_E2E_PRESENTATION` does not choose it. `#[ignore]`d like every
//! journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::CardState;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{
    Harness, NEEDS_YOU, Placement, WORKING, attention_rows, list_column, quiet_row, quiet_rows,
    section_row, state_glyph, tree_row, tree_rows, window_cols_lua, worktree_row,
};
use anyhow::{Context as _, Result, bail, ensure};

macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// M at the list's cap, no detail pane.
const COLS: u16 = 92;

/// The agents: session ids and titles (their first prompts).
const WAITING: (&str, &str) = ("j49-waiting", "answer the switch");
const BUSY: (&str, &str) = ("j49-busy", "refactor the switch");
const IDLE: (&str, &str) = ("j49-idle", "tidy the switch");
const DEAD: (&str, &str) = ("j49-dead", "bury the old switch");

/// The linked worktree's row.
const FEAT: &str = "ψ feat";

/// What every run's config holds besides the mode.
const BASE: &str = "[list]\nanimation = \"off\"\n";

/// The mode notice.
const INVALID_MODE: &str = "invalid theme mode; using immersive";

/// What one run expects of the look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Immersive,
    Plain,
}

impl Look {
    /// The words this look speaks: the arming clause is `armed` in the necromancer's, `picked` in
    /// the plain ones (`lexicon.rs`, `Term::Armed`) — derived from the look, never spelled twice.
    const fn words(self) -> Words {
        match self {
            Self::Immersive => Words::Necromancer,
            Self::Plain => Words::Plain,
        }
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository under `root`: `j49` on `main` and `j49-feat` on `feat`. Answers both folders.
fn project(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("j49");
    let feat = sandbox.root().join("j49-feat");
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

/// The line index of `section`'s header in `list`, in either look.
fn header_line(list: &str, section: &str) -> Option<usize> {
    list.lines().position(|line| {
        line.strip_prefix(section)
            .and_then(|rest| rest.strip_prefix(' '))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
            || line
                .strip_prefix(' ')
                .and_then(|rest| rest.strip_prefix(section))
                .is_some_and(|rest| rest.starts_with(" · "))
    })
}

/// The divider's line index.
fn divider_line(list: &str) -> Option<usize> {
    list.lines()
        .position(|line| !line.is_empty() && line.chars().all(|cell| cell == '─'))
}

/// Whether every agent of the world reads as it settled, the Dead one shown.
fn settled(list: &str) -> bool {
    section_row(list, NEEDS_YOU, CardState::Waiting, WAITING.1).is_some()
        && section_row(list, WORKING, CardState::Busy, BUSY.1).is_some()
        && quiet_row(list, CardState::Idle, IDLE.1).is_some()
        && quiet_row(list, CardState::Dead, DEAD.1).is_some()
        && tree_row(list, CardState::Waiting, WAITING.1).is_some()
}

/// How many rows of each kind the list draws: attention, agent rows under worktrees, quiet rows.
fn shape(list: &str) -> (usize, usize, usize) {
    (
        attention_rows(list).len(),
        tree_rows(list).len(),
        quiet_rows(list).len(),
    )
}

fn line_of(list: &str, wanted: &str) -> Result<u16> {
    let at = list
        .lines()
        .position(|line| std::ptr::eq(line, wanted))
        .context("the row is a line of the list")?;
    u16::try_from(at).context("a screen row fits u16")
}

fn click(harness: &Harness, sidebar: u64, row: u16) -> Result<()> {
    harness.send(sidebar, &mouse_report(row, 5, ClickButton::Left, false))
}

/// One run: agentlemancer started over the world with `config`, read as `look`, its first frame
/// showing `footer` (the key hint, or the notice the config makes); answers the shape of its list.
fn run(
    harness: &Harness,
    config: &str,
    look: Look,
    footer: &str,
    shell: u64,
    waiting: u64,
) -> Result<(usize, usize, usize)> {
    harness.write_config_verbatim(config)?;
    harness.cli(&["activate-pane", "--pane-id", &shell.to_string()])?;
    harness.wait_for_pane("the shell to be the active pane of its tab", |pane| {
        pane.pane_id == shell && pane.is_active
    })?;
    let sidebar = harness.start_agentlemancer_expecting_footer(Placement::NewTab, footer)?;
    harness.wait_for(
        "agentlemancer at the M width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    let screen = harness.wait_for_text(sidebar, "the world to settle", |screen| {
        settled(&list_column(screen, COLS))
    })?;
    let list = list_column(&screen, COLS);
    let lines: Vec<&str> = list.lines().collect();

    // The gaps, in both looks: a blank line before WORKING and before the divider, each after a row.
    let working = header_line(&list, WORKING).context("WORKING is drawn")?;
    let divider = divider_line(&list).context("the divider is drawn")?;
    for (gap, what) in [
        (working - 1, "before WORKING"),
        (divider - 1, "before the divider"),
    ] {
        ensure!(
            lines[gap].trim().is_empty() && !lines[gap - 1].trim().is_empty(),
            "{look:?}: one blank line {what}:\n{screen}"
        );
    }

    // The headers and the marker: immersive alone draws the bars and `!`.
    let needs = section_row(&list, NEEDS_YOU, CardState::Waiting, WAITING.1)
        .context("the Waiting attention row")?;
    let tree = tree_row(&list, CardState::Waiting, WAITING.1).context("its agent row")?;
    let glyph = state_glyph(CardState::Waiting);
    match look {
        Look::Immersive => {
            ensure!(
                lines.contains(&" NEEDS YOU · 1") && lines.contains(&" WORKING · 1"),
                "immersive headers are bars with their count:\n{screen}"
            );
            // EDITED (Arc 20 slice 5, I23): the marker takes the glyph's cell.
            ensure!(
                needs.starts_with(&format!(" ! {}", WAITING.1))
                    && tree.contains(&format!("! {}", WAITING.1))
                    && !list.contains(&format!("{glyph}!"))
                    && !list.contains(&format!("{glyph} {}", WAITING.1)),
                "the `!` in the glyph's cell on both copies:\n{screen}"
            );
        }
        Look::Plain => {
            ensure!(
                lines.contains(&"NEEDS YOU 1") && lines.contains(&"WORKING 1"),
                "plain headers are today's:\n{screen}"
            );
            ensure!(
                needs.starts_with(&format!(" {glyph} {}", WAITING.1))
                    && tree.contains(&format!("{glyph} {}", WAITING.1))
                    && !list.contains(&format!("{glyph}!"))
                    && !list.contains(&format!("! {}", WAITING.1)),
                "no marker in plain:\n{screen}"
            );
        }
    }
    let rows = shape(&list);
    hide_dead_and_fold(harness, sidebar)?;
    click_arm_and_jump(harness, sidebar, look, waiting)?;

    // The same world read again for the next run.
    harness.cli(&["kill-pane", "--pane-id", &sidebar.to_string()])?;
    Ok(rows)
}

/// `.` hides the Dead agent and says so, `.` shows it again; a click selects `ψ feat`, `space` folds
/// it (its agent rows go), `space` opens it.
fn hide_dead_and_fold(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, ".")?;
    harness.wait_for_text(sidebar, "`.` to hide the Dead agent", |screen| {
        let list = list_column(screen, COLS);
        quiet_row(&list, CardState::Dead, DEAD.1).is_none() && list.contains("1 dead hidden")
    })?;
    harness.send(sidebar, ".")?;
    harness.wait_for_text(sidebar, "`.` again to show it", |screen| {
        settled(&list_column(screen, COLS))
    })?;

    let screen = harness.text(sidebar)?;
    let list = list_column(&screen, COLS);
    let feat = worktree_row(&list, FEAT).context("ψ feat is drawn")?;
    click(harness, sidebar, line_of(&list, feat)?)?;
    harness.wait_for_sidebar(sidebar, "the click to select ψ feat", |s| {
        s.worktree_selected(FEAT)
    })?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "`space` to fold ψ feat", |screen| {
        let list = list_column(screen, COLS);
        tree_row(&list, CardState::Waiting, WAITING.1).is_none()
            && worktree_row(&list, FEAT).is_some()
            && section_row(&list, NEEDS_YOU, CardState::Waiting, WAITING.1).is_some()
    })?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "`space` again to open it", |screen| {
        settled(&list_column(screen, COLS))
    })?;
    Ok(())
}

/// A click selects the Waiting attention row (its second line ends with `look`'s vitals), a second
/// arms it, a third Jumps to its pane, `waiting`.
fn click_arm_and_jump(harness: &Harness, sidebar: u64, look: Look, waiting: u64) -> Result<()> {
    let screen = harness.text(sidebar)?;
    let list = list_column(&screen, COLS);
    let row = line_of(
        &list,
        section_row(&list, NEEDS_YOU, CardState::Waiting, WAITING.1)
            .context("the Waiting attention row")?,
    )?;
    click(harness, sidebar, row)?;
    let selected =
        harness.wait_for_sidebar(sidebar, "the click to select the Waiting row", |s| {
            s.attention_selected()
        })?;
    let second = selected
        .text()
        .lines()
        .nth(usize::from(row) + 1)
        .unwrap_or_default()
        .to_owned();
    let vitals = match look {
        Look::Immersive => " · Lv ",
        Look::Plain => " · turns ",
    };
    if !second.contains(vitals) {
        bail!(
            "{look:?}: the grown second line carries the vitals ({vitals:?}): {second:?}\n{}",
            selected.text()
        );
    }
    click(harness, sidebar, row)?;
    let armed = Term::Armed.display(look.words());
    harness.wait_for_text(sidebar, "the second click to arm the agent", |screen| {
        screen.contains(armed)
    })?;
    click(harness, sidebar, row)?;
    harness.wait_for_pane("the third click to Jump to the agent's pane", |pane| {
        pane.pane_id == waiting && pane.is_active
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j49_one_world_reads_the_same_in_both_modes_and_only_the_look_changes() -> Result<()> {
    let harness = harness!();
    let (repo, feat) = project(&harness.work_dir().with_file_name("j49"))?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // The Dead Session: a transcript and the events its reporter appended, no pane.
    harness.write_transcript_in(DEAD.0, DEAD.1, &repo)?;
    for kind in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
        harness.hook(DEAD.0, kind, None)?;
    }
    harness.track(&[DEAD.0])?;

    // The Waiting agent split off a shell in the worktree; the Busy and Idle agents in the main
    // checkout.
    let shell = harness.spawn_pane(Placement::NewTab, &feat, &["/bin/sh"])?;
    let waiting = harness.start_fixture_in(Placement::SplitOf(shell), WAITING.0, &feat)?;
    let idle = harness.start_fixture_in(Placement::NewTab, IDLE.0, &repo)?;
    let busy = harness.start_fixture_in(Placement::NewTab, BUSY.0, &repo)?;
    for (pane, title) in [(waiting, WAITING.1), (idle, IDLE.1)] {
        harness.send_line(pane, &format!("prompt {title}"))?;
        harness.wait_for_text(pane, &format!("{title}'s turn to end"), |screen| {
            screen.contains(&format!("idle after {title}"))
        })?;
    }
    harness.send_line(waiting, "ask")?;
    harness.send_line(busy, &format!("busy {}", BUSY.1))?;

    let absent = run(&harness, BASE, Look::Immersive, "q quit", shell, waiting)?;
    let plain = run(
        &harness,
        &format!("{BASE}[theme]\nmode = \"plain\"\n"),
        Look::Plain,
        "q quit",
        shell,
        waiting,
    )?;
    ensure!(
        absent == plain,
        "the same rows in both modes: immersive {absent:?}, plain {plain:?}"
    );

    // An invalid mode: immersive, and the notice says so.
    let loud = format!("{BASE}[theme]\nmode = \"loud\"\n");
    harness.write_config_verbatim(&loud)?;
    let sidebar = harness.start_agentlemancer_expecting_footer(Placement::NewTab, INVALID_MODE)?;
    harness.wait_for_text(sidebar, "the world to settle under `loud`", |screen| {
        settled(&list_column(screen, COLS))
    })?;
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "the notices to name the invalid mode", |screen| {
        screen.contains(INVALID_MODE)
    })?;
    harness.send(sidebar, "\u{1b}")?;
    harness.cli(&["kill-pane", "--pane-id", &sidebar.to_string()])?;
    let again = run(
        &harness,
        &loud,
        Look::Immersive,
        INVALID_MODE,
        shell,
        waiting,
    )?;
    ensure!(again == absent, "`loud` reads as immersive: {again:?}");
    Ok(())
}
