//! **J51 — real actions animate their own rows** (Arc 20 slice 6, acceptance P6.3, ADR-0054
//! decision 2).
//!
//! A real agentlemancer at 92 columns in a private mux, immersive with `[list] animation = "on"`,
//! over stub agents that report through the real hook reporter:
//!
//! 1. a **Slay**, a **Resurrect** and a **Bury** of one agent and a **Summon** from the cockpit, each
//!    outcome observed in the world (a new pane and a Card in it; the stub's own `SIGTERM` marker
//!    and `Dead`; the resume command line in the new pane; the row gone and `state.json` changed);
//! 2. **Waiting** and **Done** reached after startup, and an agent already Waiting at startup.
//!
//! Styled frames (`wezterm cli get-text --escapes`, recorded as fast as the mux answers) prove the
//! timing: an effect tints **every** cell of the row's title at once — what tells it from the entry
//! sweep, whose head covers a few cells — within the second after the outcome is on screen, and the
//! row is back at rest after it. Nothing is tinted at startup. A recording is a measurement window,
//! never a sleep standing in for a state.

use std::fs;
use std::time::{Duration, Instant};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    Harness, Placement, StyledChar, agent_row, agent_rows, row_state, state_glyph, styled_chars,
    window_cols_lua, worktree_row,
};
use agentlemancer_ui::theme::Rgb;
use anyhow::{Context as _, Result, bail, ensure};

const COLS: u16 = 92;
const CONFIG: &str = "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"on\"\n";

/// How long after an outcome a recording runs: the longest effect (800 ms) and a margin.
const RECORD: Duration = Duration::from_millis(1_800);

macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// One styled capture of the sidebar: when it was taken and its lines.
struct Capture {
    at: Duration,
    lines: Vec<Vec<StyledChar>>,
}

impl Capture {
    fn text(&self, y: usize) -> String {
        self.lines
            .get(y)
            .map(|line| line.iter().map(|c| c.ch).collect())
            .unwrap_or_default()
    }

    /// The foregrounds of `title`'s characters on the first **agent row** holding it (a line with
    /// a state glyph: never a header, a second line or the footer), with that line.
    fn title(&self, title: &str) -> Option<(String, Vec<Option<Rgb>>)> {
        (0..self.lines.len()).find_map(|y| {
            let text = self.text(y);
            row_state(&text)?;
            let at = text.find(title)?;
            let start = text[..at].chars().count();
            let cells = self.lines[y]
                .iter()
                .skip(start)
                .take(title.chars().count())
                .map(|c| c.fg)
                .collect();
            Some((text, cells))
        })
    }
}

/// Captures `pane` for `window`, as fast as the mux answers.
fn record(harness: &Harness, pane: u64, window: Duration) -> Result<Vec<Capture>> {
    let began = Instant::now();
    let mut captures = Vec::new();
    while began.elapsed() < window {
        let escaped = harness.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])?;
        captures.push(Capture {
            at: began.elapsed(),
            lines: styled_chars(&escaped),
        });
    }
    Ok(captures)
}

/// Whether some capture whose row is the outcome — `shown`, in the final capture's state (the same
/// glyph: a row whose state changes in the window changes colour without any effect) — tints
/// **every** cell of `title` away from the final capture's rest, the final capture taken at least
/// one second after the first capture that showed the outcome.
fn animated(captures: &[Capture], title: &str, shown: &dyn Fn(&str) -> bool) -> Result<bool> {
    let glyph = |row: &str| row.trim_start().chars().next();
    let last = captures.last().context("no capture was taken")?;
    let (row, rest) = last
        .title(title)
        .with_context(|| format!("the final capture shows no row titled {title:?}"))?;
    ensure!(
        shown(&row),
        "the final capture's row is not the outcome: {row:?}"
    );
    let state = glyph(&row);
    let outcome = |row: &str| shown(row) && glyph(row) == state;
    let first = captures
        .iter()
        .find(|capture| capture.title(title).is_some_and(|(row, _)| outcome(&row)))
        .context("no capture showed the outcome")?;
    ensure!(
        last.at >= first.at + Duration::from_secs(1),
        "the recording ended {:?} after the outcome first showed: too short to see it at rest",
        last.at.saturating_sub(first.at)
    );
    Ok(captures.iter().any(|capture| {
        capture.at <= first.at + Duration::from_secs(1)
            && capture.title(title).is_some_and(|(row, cells)| {
                outcome(&row) && cells.iter().zip(&rest).all(|(now, still)| now != still)
            })
    }))
}

/// A row's title: its text after the glyph, up to the first run of two blanks.
fn row_title(row: &str) -> String {
    row.trim_start()
        .chars()
        .skip(2)
        .collect::<String>()
        .split("  ")
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn has_glyph(row: &str, state: CardState) -> bool {
    row.contains(state_glyph(state))
}

fn zshrc(harness: &Harness) -> Result<()> {
    let home = harness
        .claude_home()
        .parent()
        .context("Claude Code's home sits in HOME")?
        .to_path_buf();
    fs::write(
        home.join(".zshrc"),
        "# J51: a startup file, so zsh asks nothing\n",
    )?;
    Ok(())
}

/// [`record`], with the terminal's focus-in report sent before every capture. A Summon's or a
/// Resurrect's spawn takes the focus away from the sidebar's tab at the very moment it happens,
/// and the newcomer's row is installed right after: the stream of returns puts the pane back in
/// front of that install, which an effect needs (Q58: none starts while the pane is unfocused).
fn record_refocused(harness: &Harness, pane: u64, window: Duration) -> Result<Vec<Capture>> {
    let began = Instant::now();
    let mut captures = Vec::new();
    while began.elapsed() < window {
        refocus(harness, pane)?;
        let escaped = harness.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])?;
        captures.push(Capture {
            at: began.elapsed(),
            lines: styled_chars(&escaped),
        });
    }
    Ok(captures)
}

/// The terminal's focus-in report, sent to the sidebar pane: `WezTerm`'s mux reports a focus-out to
/// it whenever another tab is spawned after it, and by Q58 no effect starts while the pane is
/// unfocused, so every stimulus below is preceded by the pane's return.
fn refocus(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, "\u{1b}[I")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j51_real_slay_resurrect_and_bury_animate_their_own_rows() -> Result<()> {
    let harness = harness!();
    zshrc(&harness)?;
    harness.write_config_verbatim(CONFIG)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "j51-hero")?;
    harness.send_line(fixture, "prompt hold the line")?;
    harness.wait_for_text(sidebar, "the hero Done", |text| {
        agent_row(text, CardState::Done, "hold the line").is_some()
    })?;

    // Slay: asked, confirmed, and observed — the stub's own SIGTERM marker, then Dead.
    refocus(&harness, sidebar)?;
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "x")?;
    harness.wait_for_text(sidebar, "the Slay confirmation", |text| {
        text.contains("y confirm")
    })?;
    harness.send(sidebar, "y")?;
    let captures = record(&harness, sidebar, RECORD + Duration::from_secs(2))?;
    ensure!(
        harness.terminated("j51-hero"),
        "the stub never saw its SIGTERM"
    );
    ensure!(
        animated(&captures, "hold the line", &|row| has_glyph(
            row,
            CardState::Dead
        ))?,
        "no capture shows the Slay's effect on the Dead row"
    );

    // Resurrect: `c` on the Dead Card; the resume command line runs in a new pane.
    harness.select_only_card(sidebar)?;
    let panes_before: Vec<u64> = harness.panes()?.iter().map(|pane| pane.pane_id).collect();
    // `k` follows `c` in the same send: the Resurrect's accent is `TextSelected`,
    // the very colour of a selected row's title, so its effect is only visible on a row that is not
    // the selection. The agent row is the list's last: `k` moves the selection up to its worktree.
    harness.send(sidebar, "ck")?;
    let captures = record_refocused(&harness, sidebar, RECORD + Duration::from_secs(2))?;
    let risen = harness.wait_for_pane("the resurrected pane", |pane| {
        !panes_before.contains(&pane.pane_id)
    })?;
    let invocation = harness.wait_for("the resume invocation", |h| {
        Ok(h.stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume j51-hero")))
    })?;
    ensure!(
        invocation.contains(&format!("pane={}", risen.pane_id)),
        "the resume ran elsewhere: {invocation}"
    );
    ensure!(
        animated(&captures, "hold the line", &|row| !has_glyph(
            row,
            CardState::Dead
        ))?,
        "no capture shows the Resurrect's effect on the living row"
    );

    // Bury the risen Card (a Bury needs no confirmation and asks nothing of the agent): the row
    // leaves the list, and its empty rectangle wears the departing paint for its 700 ms.
    let state_before = harness.state_bytes()?;
    refocus(&harness, sidebar)?;
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "b")?;
    let captures = record(&harness, sidebar, RECORD)?;
    // The footer names the Buried title (`buried "…" · u to undo`): the rows must not.
    let gone = harness.wait_for_text(sidebar, "the Buried row gone", |text| {
        !agent_rows(text)
            .iter()
            .any(|row| row.contains("hold the line"))
    })?;
    ensure!(
        harness.state_bytes()? != state_before,
        "the Bury is in state.json"
    );
    let painted = captures
        .iter()
        .filter(|capture| (0..capture.lines.len()).any(|y| capture.text(y).contains('▁')))
        .map(|capture| capture.at)
        .collect::<Vec<_>>();
    ensure!(
        !painted.is_empty(),
        "no capture shows the departing paint after the Bury:\n{gone}"
    );
    ensure!(
        !captures
            .last()
            .is_some_and(|capture| (0..capture.lines.len()).any(|y| capture.text(y).contains('▁'))),
        "the departing paint outlived its 700 ms"
    );

    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j51_a_real_summon_animates_the_newcomers_row() -> Result<()> {
    let harness = harness!();
    zshrc(&harness)?;
    harness.write_config_verbatim(CONFIG)?;
    // One agent, so the project has a header to Summon into.
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "j51-host")?;
    harness.send_line(fixture, "prompt keep the door")?;
    harness.wait_for_text(sidebar, "the host Done", |text| {
        agent_row(text, CardState::Done, "keep the door").is_some()
    })?;
    // Summon from the cockpit: a new pane, a Card in it, its row animated.
    let titles_before: Vec<String> = agent_rows(&harness.text(sidebar)?)
        .into_iter()
        .map(row_title)
        .collect();
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "s")?;
    harness.wait_for_text(sidebar, "the Summon picker", |text| {
        text.contains("j/k pick")
    })?;
    let panes_before: Vec<u64> = harness.panes()?.iter().map(|pane| pane.pane_id).collect();
    harness.send(sidebar, "\r")?;
    let captures = record_refocused(&harness, sidebar, RECORD + Duration::from_secs(4))?;
    harness.wait_for_pane("the summoned pane", |pane| {
        !panes_before.contains(&pane.pane_id)
    })?;
    // The newcomer: the agent row whose title was not listed before (another row's age changes).
    let screen = harness.text(sidebar)?;
    let title = agent_rows(&screen)
        .into_iter()
        .map(row_title)
        .find(|title| !title.is_empty() && !titles_before.contains(title))
        .with_context(|| format!("no new agent row after the Summon:\n{screen}"))?;
    if !animated(&captures, &title, &|_| true)? {
        bail!("no capture shows the Summon's effect on {title:?}");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j51_waiting_and_done_animate_after_startup_and_never_at_it() -> Result<()> {
    let harness = harness!();
    harness.write_config_verbatim(CONFIG)?;
    // Waiting before agentlemancer starts: at startup it is listed, and nothing animates it.
    let early = harness.start_fixture(Placement::NewTab, "j51-early")?;
    harness.send_line(early, "busy ask before the start")?;
    harness.send_line(early, "permission")?;
    harness.wait_for_text(early, "the early agent asking", |text| {
        text.contains("permission requested")
    })?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the early agent Waiting", |text| {
        agent_row(text, CardState::Waiting, "ask before the start").is_some()
    })?;
    let captures = record(&harness, sidebar, RECORD)?;
    let still = captures
        .last()
        .and_then(|capture| capture.title("ask before the start"))
        .context("the early row in the last capture")?
        .1;
    for capture in &captures {
        if let Some((_, cells)) = capture.title("ask before the start") {
            ensure!(
                cells.iter().zip(&still).any(|(now, rest)| now == rest),
                "a startup Waiting row was tinted whole at {:?}: no replay",
                capture.at
            );
        }
    }

    // Done after startup.
    let late = harness.start_fixture(Placement::NewTab, "j51-late")?;
    harness.send_line(late, "busy finish the work")?;
    harness.wait_for_text(sidebar, "the late agent Busy", |text| {
        agent_row(text, CardState::Busy, "finish the work").is_some()
    })?;
    // The new tab took the focus from the sidebar: no effect starts while it is away (Q58).
    refocus(&harness, sidebar)?;
    harness.send_line(late, "prompt finish the work")?;
    // The entry sweep runs 3 s (ADR-0041): the rest is read after it.
    let captures = record(&harness, sidebar, RECORD + Duration::from_secs(3))?;
    ensure!(
        animated(&captures, "finish the work", &|row| has_glyph(
            row,
            CardState::Done
        ))?,
        "no capture shows the Done effect"
    );

    // Waiting after startup.
    refocus(&harness, sidebar)?;
    harness.send_line(late, "permission")?;
    let captures = record(&harness, sidebar, RECORD + Duration::from_secs(3))?;
    ensure!(
        animated(&captures, "finish the work", &|row| row.contains('!'))?,
        "no capture shows the Needs you effect"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j51_a_real_worktree_summon_animates_the_newcomers_row() -> Result<()> {
    // D2: a Summon from a worktree row is a `Command::SpawnLanding`, a different path from the
    // picker's plain spawn, and its typed outcome (`Executed::arrived`) must reach the effect too.
    let harness = harness!();
    zshrc(&harness)?;
    harness.write_config_verbatim(CONFIG)?;
    let sandbox = GitSandbox::new(&harness.work_dir().with_file_name("j51-worktree"))?;
    let repo = sandbox.root().join("proj");
    let repo_text = repo.to_string_lossy().into_owned();
    sandbox.git(sandbox.root(), &["init", "--quiet", &repo_text])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    let alpha = sandbox.root().join("proj-alpha");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "alpha",
            &alpha.to_string_lossy(),
            "main",
        ],
    )?;
    harness.run_agentlemancer(&["project", "add", &repo_text])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "alpha's worktree row", |screen| {
        worktree_row(screen, "ψ alpha").is_some()
    })?;
    ensure!(
        agent_rows(&harness.text(sidebar)?).is_empty(),
        "the control: no agent row before the Summon"
    );
    harness.select_worktree_row(sidebar, "ψ alpha")?;
    harness.send(sidebar, "s")?;
    harness.wait_for_text(sidebar, "the Summon picker", |text| {
        text.contains("j/k pick")
    })?;
    let panes_before: Vec<u64> = harness.panes()?.iter().map(|pane| pane.pane_id).collect();
    harness.send(sidebar, "\r")?;
    let captures = record_refocused(&harness, sidebar, RECORD + Duration::from_secs(4))?;
    harness.wait_for_pane("the landed pane", |pane| {
        !panes_before.contains(&pane.pane_id)
    })?;
    let screen = harness.text(sidebar)?;
    let title = agent_rows(&screen)
        .into_iter()
        .map(row_title)
        .find(|title| !title.is_empty())
        .with_context(|| format!("no agent row after the landing:\n{screen}"))?;
    ensure!(
        animated(&captures, &title, &|_| true)?,
        "no capture shows the worktree Summon's effect on {title:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j51_an_effect_that_lands_unfocused_draws_nothing_and_is_not_replayed() -> Result<()> {
    // D4 (Q58): an outcome that lands while the pane is unfocused starts no effect, and the pane's
    // return replays none.
    let harness = harness!();
    harness.write_config_verbatim(CONFIG)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let away = harness.start_fixture(Placement::NewTab, "j51-away")?;
    harness.send_line(away, "busy finish the work")?;
    harness.wait_for_text(sidebar, "the agent Busy", |text| {
        agent_row(text, CardState::Busy, "finish the work").is_some()
    })?;
    // The terminal's focus-out report; then the turn ends: Busy → Done.
    harness.send(sidebar, "\u{1b}[O")?;
    harness.send_line(away, "prompt finish the work")?;
    harness.wait_for_text(sidebar, "the agent Done", |text| {
        agent_row(text, CardState::Done, "finish the work").is_some()
    })?;
    let captures = record(&harness, sidebar, RECORD + Duration::from_secs(3))?;
    ensure!(
        !animated(&captures, "finish the work", &|row| has_glyph(
            row,
            CardState::Done
        ))?,
        "an outcome that landed while unfocused animated its row"
    );
    harness.send(sidebar, "\u{1b}[I")?;
    let captures = record(&harness, sidebar, RECORD + Duration::from_secs(1))?;
    ensure!(
        !animated(&captures, "finish the work", &|row| has_glyph(
            row,
            CardState::Done
        ))?,
        "the pane's return replayed the Done effect"
    );
    Ok(())
}
