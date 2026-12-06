//! **J50 — the character sheet over real facts, its Journal following a changing pane** (Arc 20
//! slice 5, acceptance A3, P5.3; ADR-0052).
//!
//! A real agentlemancer at [`COLS`] columns (the capped list and the detail pane's facts form) in a
//! private mux whose `wezterm` records every crossing. The world: Claude Code's native fixture
//! transcript C7 (2.1.303, with its forked subagent; the same bytes J46 reads) laid in the work
//! folder and tracked — a Dead Session with real ledger facts — and a living fixture agent whose
//! screen the journey changes. agentlemancer is started twice over that world, the config differing
//! only in its mode (`[list] animation = "off"` in both):
//!
//! 1. **immersive** — C7 selected: the full sheet — its portrait, `Lv` equal to `I`'s turns, `HP`,
//!    `GOLD` with `I`'s cost, `Stats` with `I`'s tool calls, `Quest` — and its Journal says `no
//!    verified pane`; the living agent selected: the Journal's header `Journal · pane <id> · read
//!    <age> ago` over the agent's screen, following two changes of it; `I` over it (the complete
//!    info at this width) reads nothing for three ticks, and `esc` brings the Journal and its reads
//!    back;
//! 2. **plain** — the same selections: today's pane (`turns`, `cost`, `tool calls`) and today's
//!    preview (`Preview · pane <id> · read <age> ago`) following a third change.
//!
//! Both runs list the same rows and offer the same actions on each subject. Each config is written
//! verbatim: the journey's subject is the mode itself. `#[ignore]`d like every journey.

#![expect(
    clippy::too_many_lines,
    reason = "each journey is one story told end to end"
)]

#[path = "../../agentlemancer-agents/tests/support/claude_oracle.rs"]
mod claude_oracle;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_e2e::{
    Harness, Placement, WeztermCrossings, attention_rows, detail_column, list_column, quiet_rows,
    tree_rows, window_cols_lua,
};
use anyhow::{Context as _, Result, anyhow, bail, ensure};

/// The skip guard, with the recording `wezterm` installed and the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_counting_wezterm_crossings_with_mux_lua(&window_cols_lua(COLS))? {
            Some(found) => found,
            None => return Ok(()),
        }
    };
}

/// The capped list and a 94-column pane: the full sheet.
const COLS: u16 = 187;

/// What every run's config holds besides the mode.
const BASE: &str = "[list]\nanimation = \"off\"\n";

/// The native fixture J46 reads: C7, its project folder and its forked subagent.
const P91: &str = "/work/project-91d248fb";
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const C7A: &str = "agent-83e82020927e543d7";

/// The living fixture agent.
const LIVE: &str = "j50-live";
const LIVE_TITLE: &str = "j50 journal";

/// How many `cli list` crossings close a "no read" window (J30's rule).
const TICKS_TO_OBSERVE: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Immersive,
    Plain,
}

impl Look {
    const fn words(self) -> Words {
        match self {
            Self::Immersive => Words::Necromancer,
            Self::Plain => Words::Plain,
        }
    }

    const fn mode(self) -> &'static str {
        match self {
            Self::Immersive => "immersive",
            Self::Plain => "plain",
        }
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger/projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(
            Path::new(P91),
        ))
}

/// `bytes` with the fixture's project path replaced by `folder` (the recorded `cwd` only).
fn relocated(bytes: &[u8], folder: &Path) -> Result<Vec<u8>> {
    Ok(String::from_utf8(bytes.to_vec())?
        .replace(P91, &folder.to_string_lossy())
        .into_bytes())
}

/// Lays C7, its subagent and a survivor for every Session it names, as J46's `fixture_journey`
/// does, and tracks C7.
fn lay_c7(harness: &Harness) -> Result<()> {
    let work = harness.work_dir();
    let dir = harness
        .claude_home()
        .join("projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(&work));
    fs::create_dir_all(&dir)?;
    let main = relocated(&fs::read(fixtures().join(format!("{C7}.jsonl")))?, &work)?;
    let path = dir.join(format!("{C7}.jsonl"));
    fs::write(&path, &main)?;
    for id in claude_oracle::named_ids(&main, C7)
        .map_err(|at| anyhow!("line {} of C7 is not a record", at.0))?
    {
        let survivor = dir.join(format!("{id}.jsonl"));
        if !survivor.exists() {
            fs::write(&survivor, claude_oracle::survivor(&id))?;
        }
    }
    let subagents = path.with_extension("").join("subagents");
    fs::create_dir_all(&subagents)?;
    for name in [format!("{C7A}.jsonl"), format!("{C7A}.meta.json")] {
        let bytes = fs::read(fixtures().join(C7).join("subagents").join(&name))?;
        fs::write(subagents.join(&name), relocated(&bytes, &work)?)?;
    }
    harness.track(&[C7])
}

/// The number after `label` on the first line of `text` that holds `label` (`turns: 1 · exact`).
fn number_after(text: &str, label: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let at = line.find(label)? + label.len();
        let value: String = line[at..]
            .trim_start()
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == '$' || *ch == ',')
            .collect();
        (!value.is_empty()).then_some(value)
    })
}

/// `I`'s facts of `session`: selects each agent row under its worktree in turn until `I` names
/// `session`, answers the overlay's text and closes it, leaving `session` selected.
fn select_by_info(harness: &Harness, sidebar: u64, session: &str) -> Result<String> {
    let rows = tree_rows(&harness.text(sidebar)?).len();
    for index in 0..rows.max(1) {
        harness.select_tree_card(sidebar, index)?;
        harness.send(sidebar, "I")?;
        let info = harness.wait_for_within("the info overlay", Duration::from_secs(8), |h| {
            let text = h.text(sidebar)?;
            Ok(text.contains("harness: ").then_some(text))
        })?;
        harness.send(sidebar, "\u{1b}")?;
        harness.wait_for_text(sidebar, "the overlay to close", |text| {
            !text.contains("harness: ")
        })?;
        if info.contains(&format!("session {session}")) {
            return Ok(info);
        }
    }
    bail!("no agent row whose `I` names session {session}")
}

fn count(
    crossings: &WeztermCrossings,
    from: usize,
    class: &str,
    pane: Option<u64>,
) -> Result<usize> {
    Ok(crossings
        .all()?
        .iter()
        .skip(from)
        .filter(|crossing| crossing.class == class && pane.is_none_or(|p| crossing.pane == Some(p)))
        .count())
}

/// Writes `lines` onto the living agent's own screen through the stub's `screen` command.
fn show_on(harness: &Harness, pane: u64, name: &str, lines: &str) -> Result<()> {
    let file = harness.work_dir().with_file_name(format!("j50-{name}.txt"));
    fs::write(&file, lines)?;
    harness.send_line(pane, &format!("screen {}", file.display()))?;
    harness.wait_for_text(pane, &format!("{name} on the agent's screen"), |text| {
        lines.lines().all(|line| text.contains(line))
    })?;
    Ok(())
}

/// One run over the world in `look`; answers the list's shape (attention, tree, quiet rows).
fn run(
    harness: &Harness,
    crossings: &WeztermCrossings,
    look: Look,
    live: u64,
) -> Result<(usize, usize, usize)> {
    harness.write_config_verbatim(&format!("{BASE}[theme]\nmode = \"{}\"\n", look.mode()))?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    let screen = harness.wait_for_text(sidebar, "both agents listed", |screen| {
        let list = list_column(screen, COLS);
        list.contains(LIVE_TITLE) && tree_rows(&list).len() >= 2
    })?;
    let list = list_column(&screen, COLS);
    let shape = (
        attention_rows(&list).len(),
        tree_rows(&list).len(),
        quiet_rows(&list).len(),
    );
    let words = look.words();

    // C7: the sheet (immersive) or today's pane (plain) agrees with `I`.
    let info = select_by_info(harness, sidebar, C7)?;
    let turns = number_after(&info, "turns:").context("`I` names the turns")?;
    let tools = number_after(&info, "tool calls:").context("`I` names the tool calls")?;
    let cost = number_after(&info, "cost:").context("`I` names the cost")?;
    let wanted: Vec<String> = match look {
        Look::Immersive => vec![
            format!("Lv {turns}"),
            "GOLD".to_owned(),
            cost.clone(),
            "── Stats".to_owned(),
            "── Quest".to_owned(),
            "no verified pane".to_owned(),
        ],
        Look::Plain => vec!["turns".to_owned(), "cost".to_owned(), cost.clone()],
    };
    let detail = harness.wait_for_text(sidebar, "C7's pane", |screen| {
        let detail = detail_column(screen, COLS);
        wanted.iter().all(|piece| detail.contains(piece.as_str()))
            && detail.lines().any(|line| {
                line.contains("tool calls")
                    && number_after(line, "tool calls") == Some(tools.clone())
            })
    })?;
    let detail = detail_column(&detail, COLS);
    match look {
        Look::Immersive => ensure!(
            detail.contains('▀') || detail.contains('▄') || detail.contains('█'),
            "the portrait is drawn:\n{detail}"
        ),
        Look::Plain => ensure!(
            !detail.contains("Lv ") && !detail.contains('♥') && !detail.contains("Journal"),
            "plain draws no sheet:\n{detail}"
        ),
    }
    for action in [
        Phrase::ActionResurrect.display(words),
        "t new tab",
        "w new window",
        "r rename",
    ] {
        ensure!(
            detail.contains(action),
            "{look:?}: C7 offers {action:?}:\n{detail}"
        );
    }

    // The living agent: the Journal (immersive) or the preview (plain) over its screen.
    select_by_info(harness, sidebar, LIVE)?;
    let header = match look {
        Look::Immersive => format!("── Journal · pane {live} · read "),
        Look::Plain => format!("── Preview · pane {live} · read "),
    };
    let follows = |name: &str, line: &str| -> Result<()> {
        show_on(harness, live, name, &format!("{line}\n"))?;
        harness.wait_for_text(
            sidebar,
            &format!("the pane's text to follow {name}"),
            |screen| {
                let detail = detail_column(screen, COLS);
                detail.contains(&header) && detail.contains(line)
            },
        )?;
        Ok(())
    };
    match look {
        Look::Immersive => {
            follows("first", "j50 journal line one")?;
            follows("second", "j50 journal line two")?;
        }
        Look::Plain => follows("third", "j50 preview line three")?,
    }
    let detail = detail_column(&harness.text(sidebar)?, COLS);
    for action in [Phrase::ActionJump.display(words), "t new tab", "r rename"] {
        ensure!(
            detail.contains(action),
            "{look:?}: the agent offers {action:?}:\n{detail}"
        );
    }

    // `I` over the Journal: no read for three ticks; `esc` brings the reads back.
    if look == Look::Immersive {
        harness.send(sidebar, "I")?;
        harness.wait_for_text(sidebar, "the info overlay over the agent", |screen| {
            screen.contains("harness: ") && !screen.contains("── Journal")
        })?;
        let from = crossings.all()?.len();
        harness.wait_for("agentlemancer's ticks to list the mux again", |_| {
            Ok((count(crossings, from, "wezterm_list", None)? >= TICKS_TO_OBSERVE).then_some(()))
        })?;
        let reads = count(crossings, from, "preview", None)?;
        ensure!(
            reads <= 1,
            "{reads} reads started under `I`; at most the one in flight may"
        );
        harness.send(sidebar, "\u{1b}")?;
        let back = crossings.all()?.len();
        harness.wait_for_text(sidebar, "the Journal after `I`", |screen| {
            detail_column(screen, COLS).contains(&header)
        })?;
        harness.wait_for("a new read of the agent's pane", |_| {
            Ok((count(crossings, back, "preview", Some(live))? > 0).then_some(()))
        })?;
    }

    harness.cli(&["kill-pane", "--pane-id", &sidebar.to_string()])?;
    Ok(shape)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j50_the_sheet_reads_real_facts_and_its_journal_follows_a_changing_pane_only_while_drawn()
-> Result<()> {
    let (harness, crossings) = harness!();
    lay_c7(&harness)?;
    let live = harness.start_fixture(Placement::NewTab, LIVE)?;
    harness.send_line(live, &format!("prompt {LIVE_TITLE}"))?;
    harness.wait_for_text(live, "the living agent's turn to end", |screen| {
        screen.contains(&format!("idle after {LIVE_TITLE}"))
    })?;

    let immersive = run(&harness, &crossings, Look::Immersive, live)?;
    let plain = run(&harness, &crossings, Look::Plain, live)?;
    ensure!(
        immersive == plain,
        "the same rows in both modes: immersive {immersive:?}, plain {plain:?}"
    );
    Ok(())
}
