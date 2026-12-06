//! **J23 — the list** (Arc 15, `ADR-0031` "The list"; Arc 17, `ADR-0035`; Arc 18,
//! `ADR-0037`).
//!
//! A real repository with three linked worktrees, added as a project with `gentle project add`, one of
//! them glob-hidden by `[worktrees] hide`. The real sidebar draws every worktree row with the main
//! checkout first and the rest newest first; the hidden one appears, marked `hidden`, only while
//! an agent lives in it, and leaves once that agent is Buried and gone; every agent is a row under
//! its own worktree; and the Needs you section (Waiting, then Done) and the Working section are
//! drawn above every project, each in oldest change first (R1), each row naming its
//! agent's worktree — a copy: the agent keeps its row under its worktree too (EDITED Arc 18 slice
//! 3, `ADR-0037` C1: was "none of them drawn in the tree too").
//!
//! Every order is made to disagree with the orders a regression would fall back to (slice-7
//! review F-4, F-5): the worktrees' names sort against their creation order (each created in a
//! later millisecond than the last, as the product reads it), every linked path sorts before the
//! main checkout's, and each section's Cards change state against their tree, title, session and
//! first-appearance order, one change seen on screen before the next is made.
//!
//! The repository is built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox. `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use agentlemancer_core::domain::{CardState, Timestamp};
use agentlemancer_core::git_facts::GitAnswer;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    Harness, MUX_COLS, Marked, NEEDS_YOU, PLAIN_LOOK, Placement, WORKING, agent_row, crypt_tree,
    detail_state, is_crypt_header, is_section_header, list_column, quiet_count, quiet_row,
    quiet_rows, row_state, section_rows, worktree_row,
};
use agentlemancer_system::worktree_probe;
use anyhow::{Context as _, Result, bail, ensure};

/// The skip guard every journey opens with (`AGENTLEMANCER_E2E_REQUIRE=1` makes a missing `wezterm`
/// or `/bin/zsh` a failure).
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The oldest linked worktree, the one the hide glob names.
const OLDEST: &str = "kiln";
/// The linked worktree created second.
const MIDDLE: &str = "fern";
/// The newest linked worktree.
const NEWEST: &str = "palm";
/// The linked worktrees in creation order. Newest first (`palm`, `fern`, `kiln`) is neither
/// ascending nor descending by name.
const CREATION_ORDER: [&str; 3] = [OLDEST, MIDDLE, NEWEST];

/// More `j` presses than the tree has rows below the first project header, so they end on the
/// list's last row (at the bottom edge `j` is ignored).
const PRESSES_PAST_THE_TREE: usize = 30;

/// One agent: its session, its folder (a worktree name, or `None` for the main checkout) and the
/// title its turn gives its Card.
struct Agent {
    session: &'static str,
    worktree: Option<&'static str>,
    title: &'static str,
}

/// Waiting, in the main checkout: first in tree, title and session order, Waiting second.
const MAIN_WAITING: Agent = Agent {
    session: "j23-1-main-waiting",
    worktree: None,
    title: "ask about the notes",
};
/// Waiting, in `palm`: after [`MAIN_WAITING`] in every fallback order, Waiting first.
const NEWEST_WAITING: Agent = Agent {
    session: "j23-2-newest-waiting",
    worktree: Some(NEWEST),
    title: "fix the parser",
};
/// Busy, in `palm`: before [`MIDDLE_BUSY`] in tree, title and session order, Busy second.
const NEWEST_BUSY: Agent = Agent {
    session: "j23-3-newest-busy",
    worktree: Some(NEWEST),
    title: "build the lanes",
};
/// Busy, in `fern`: after [`NEWEST_BUSY`] in every fallback order, Busy first.
const MIDDLE_BUSY: Agent = Agent {
    session: "j23-4-middle-busy",
    worktree: Some(MIDDLE),
    title: "run the suite",
};
/// Done, in `fern`: a finished turn nobody looked at.
const MIDDLE_DONE: Agent = Agent {
    session: "j23-5-middle-done",
    worktree: Some(MIDDLE),
    title: "review the notes",
};

/// The repository (`repo`) and its linked worktrees under `linked/`, which sorts before it.
struct Estate {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Estate {
    fn build(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("repo");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "a.txt", "a\n", "a")?;
        let estate = Self { sandbox, repo };
        let mut previous = None;
        for name in CREATION_ORDER {
            if let Some(after) = previous {
                estate.wait_for_a_later_birth(after)?;
            }
            estate.sandbox.git(
                &estate.repo,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    name,
                    &text(&estate.worktree(name)),
                    "main",
                ],
            )?;
            previous = Some(estate.created(name)?);
        }
        let born = CREATION_ORDER
            .iter()
            .map(|name| estate.created(name))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            born.windows(2).all(|pair| pair[0] < pair[1]),
            "each worktree is observably newer than the one before: {CREATION_ORDER:?} {born:?}"
        );
        Ok(estate)
    }

    fn worktree(&self, name: &str) -> PathBuf {
        self.sandbox.root().join("linked").join(name)
    }

    fn folder(&self, agent: &Agent) -> PathBuf {
        agent
            .worktree
            .map_or_else(|| self.repo.clone(), |name| self.worktree(name))
    }

    /// `name`'s creation time as the product reads it (`worktree_probe::created`).
    fn created(&self, name: &str) -> Result<Timestamp> {
        match worktree_probe::created(&self.worktree(name), false, ElapsedMillis::new(0)) {
            GitAnswer::Known { value, .. } => Ok(value),
            other => bail!("{name}'s creation time is known, got {other:?}"),
        }
    }

    /// Returns once a folder made now in the sandbox is born in a later millisecond than `after`,
    /// so the next worktree's admin directory is too. A condition on the filesystem's own clock,
    /// never a sleep.
    fn wait_for_a_later_birth(&self, after: Timestamp) -> Result<()> {
        let probe = self.sandbox.root().join("birth-probe");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            std::fs::create_dir(&probe).with_context(|| format!("creating {}", probe.display()))?;
            let born = std::fs::metadata(&probe)
                .and_then(|metadata| metadata.created())
                .context("the probe folder's birth time")?;
            std::fs::remove_dir(&probe).with_context(|| format!("removing {}", probe.display()))?;
            let millis = i64::try_from(born.duration_since(UNIX_EPOCH)?.as_millis())?;
            if millis > after.as_millis() {
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "the filesystem's clock passed {after:?} within 10 s"
            );
            std::thread::yield_now();
        }
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The index of the first line of `lines` that `matches`, or a failure naming `what` with the
/// whole screen.
fn line_of(lines: &[&str], what: &str, matches: impl Fn(&str) -> bool) -> Result<usize> {
    lines
        .iter()
        .position(|line| matches(line))
        .with_context(|| format!("{what} is on screen:\n{}", lines.join("\n")))
}

/// Fails unless `indexes` are strictly increasing, naming `what`.
fn in_order(indexes: &[usize], what: &str, screen: &str) -> Result<()> {
    if indexes.windows(2).all(|pair| pair[0] < pair[1]) {
        return Ok(());
    }
    bail!("{what}, found the lines at {indexes:?}:\n{screen}")
}

/// The worktree row label of `agent`'s folder (`⌂ main`, `ψ <folder>`): the label its worktree
/// row draws, and its selected attention row's second line names.
fn label(agent: &Agent) -> String {
    agent
        .worktree
        .map_or_else(|| "⌂ main".to_owned(), |name| format!("ψ {name}"))
}

/// Whether `agent` is drawn as an attention row in `state` (Needs you for Waiting and Done,
/// Working for Busy, `ADR-0035`) whose project column names the repository, `repo`. EDITED
/// (2026-10-24, ADR-0035 addendum): the column named the agent's worktree ([`label`]); that is on
/// the selected row's second line now.
fn in_section(screen: &str, agent: &Agent, state: CardState) -> bool {
    agent_row(screen, state, agent.title)
        .is_some_and(|row| row.contains(" repo ") && !row.contains(&format!(" {} ", label(agent))))
}

/// The agent rows (`     g title … age`, R4) drawn directly under the worktree row
/// labelled `label` among `lines` (a [`crypt_tree`]'s), top to bottom: every line after the row
/// up to the next line that is not an agent row.
fn rows_under<'a>(lines: &[&'a str], label: &str) -> Vec<&'a str> {
    lines
        .iter()
        .position(|line| worktree_row(line, label).is_some())
        .map(|at| {
            lines[at + 1..]
                .iter()
                .take_while(|line| is_agent_row(line))
                .copied()
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `line` is an agent row under a worktree: three blanks (the armed mark's cell and the
/// indent), then the Lineage arrow's cells and the state glyph (R4). A worktree row with
/// no arrow opens with three blanks too, but its label is no state glyph.
fn is_agent_row(line: &str) -> bool {
    line.starts_with("   ") && row_state(line).is_some()
}

/// Whether `line` is a quiet row of an agent in `state` titled exactly `title`.
fn is_quiet(line: &str, state: CardState, title: &str) -> bool {
    is_agent_row(line)
        && row_state(line) == Some(state)
        && line
            .trim_start()
            .trim_start_matches(['▾', '▸'])
            .trim_start()
            .split_once(' ')
            .is_some_and(|(_, rest)| {
                rest.trim_start()
                    .strip_prefix(title)
                    .is_some_and(|after| after.is_empty() || after.starts_with(' '))
            })
}

/// Starts `agent`'s fixture in a new tab in its folder.
fn start(harness: &Harness, estate: &Estate, agent: &Agent) -> Result<u64> {
    harness.start_fixture_in(Placement::NewTab, agent.session, &estate.folder(agent))
}

/// Ends a turn of `agent`'s and asks a question, then waits until the sidebar lists it Waiting
/// in Needs you.
fn make_waiting(harness: &Harness, sidebar: u64, pane: u64, agent: &Agent) -> Result<()> {
    harness.send_line(pane, &format!("prompt {}", agent.title))?;
    harness.wait_for_text(pane, &format!("{}'s turn to end", agent.session), |text| {
        text.contains(&format!("idle after {}", agent.title))
    })?;
    harness.send_line(pane, "ask")?;
    harness.wait_for_text(sidebar, &format!("{} Waiting", agent.session), |text| {
        in_section(text, agent, CardState::Waiting)
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "One story, its claims asserted in order."
)]
fn j23_the_list_draws_every_worktree_its_quiet_agents_under_it_and_the_sections_first() -> Result<()>
{
    let harness = harness!();
    let estate = Estate::build(&harness.work_dir().with_file_name("j23"))?;
    let hidden = estate.worktree(OLDEST);
    // The journey reads plain's M row: the project column and the title column's width.
    harness.write_config(&format!(
        "{PLAIN_LOOK}[worktrees]\nhide = ['{}']\n",
        text(&hidden)
    ))?;
    let said = harness.run_agentlemancer(&["project", "add", &text(&estate.repo)])?;
    ensure!(
        said.contains("added the"),
        "`gentle project add` said: {said}"
    );
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let row = |name: &str| format!("ψ {name}");

    // Every worktree row, the main checkout first, then newest first; the glob-hidden one with no
    // agent in it is not drawn.
    let screen = harness.wait_for_text(sidebar, "every unhidden worktree row", |text| {
        ["⌂ main".to_owned(), row(NEWEST), row(MIDDLE)]
            .iter()
            .all(|label| worktree_row(text, label).is_some())
    })?;
    let tree = crypt_tree(&screen);
    let lines: Vec<&str> = tree.lines().collect();
    in_order(
        &[
            line_of(&lines, "the repository's header", |line| {
                is_crypt_header(line) && line.contains("repo❯")
            })?,
            line_of(&lines, "⌂ main", |line| {
                worktree_row(line, "⌂ main").is_some()
            })?,
            line_of(&lines, NEWEST, |line| {
                worktree_row(line, &row(NEWEST)).is_some()
            })?,
            line_of(&lines, MIDDLE, |line| {
                worktree_row(line, &row(MIDDLE)).is_some()
            })?,
        ],
        "the header, then main, then newest first",
        &screen,
    )?;
    ensure!(
        worktree_row(&screen, &row(OLDEST)).is_none(),
        "a glob-hidden worktree with no agent is not drawn:\n{screen}"
    );

    // Five agents, all started (Unknown, so quiet rows) before any changes state, in tree order;
    // the Done one first, so its tab is never the active one. Each is a quiet row under its own
    // worktree row, titled by its folder until a turn titles it.
    let done = start(&harness, &estate, &MIDDLE_DONE)?;
    let main_waiting = start(&harness, &estate, &MAIN_WAITING)?;
    let newest_waiting = start(&harness, &estate, &NEWEST_WAITING)?;
    let newest_busy = start(&harness, &estate, &NEWEST_BUSY)?;
    let middle_busy = start(&harness, &estate, &MIDDLE_BUSY)?;
    let started = [
        ("⌂ main".to_owned(), "repo", 1),
        (row(NEWEST), NEWEST, 2),
        (row(MIDDLE), MIDDLE, 2),
    ];
    harness.wait_for_text(
        sidebar,
        "five Unknown agents, each a quiet row under its own worktree row",
        |text| {
            let tree = crypt_tree(text);
            let lines: Vec<&str> = tree.lines().collect();
            quiet_count(text, CardState::Unknown) == 5
                && started.iter().all(|(label, title, count)| {
                    let under = rows_under(&lines, label);
                    under.len() == *count
                        && under
                            .iter()
                            .all(|line| is_quiet(line, CardState::Unknown, title))
                })
        },
    )?;

    // Each change of state seen on screen before the next is made: Done, then Waiting in the
    // newest worktree before the main checkout, then Busy in the middle worktree before the
    // newest — against the tree, title, session and first-appearance orders.
    harness.send_line(done, &format!("prompt {}", MIDDLE_DONE.title))?;
    harness.wait_for_text(sidebar, "the Done agent in Needs you", |text| {
        in_section(text, &MIDDLE_DONE, CardState::Done)
    })?;
    make_waiting(&harness, sidebar, newest_waiting, &NEWEST_WAITING)?;
    make_waiting(&harness, sidebar, main_waiting, &MAIN_WAITING)?;
    harness.send_line(middle_busy, &format!("busy {}", MIDDLE_BUSY.title))?;
    harness.wait_for_text(
        sidebar,
        "the middle worktree's Busy agent in Working",
        |text| in_section(text, &MIDDLE_BUSY, CardState::Busy),
    )?;
    harness.send_line(newest_busy, &format!("busy {}", NEWEST_BUSY.title))?;
    let agents = [
        &MAIN_WAITING,
        &NEWEST_WAITING,
        &NEWEST_BUSY,
        &MIDDLE_BUSY,
        &MIDDLE_DONE,
    ];
    // Each in its section, its row naming its own worktree, and each also listed by its agent
    // row under that worktree, none of them a quiet row (EDITED Arc 18 slice 3, `ADR-0037` C1:
    // was "none drawn in the tree", when a Waiting, Done or Busy agent was listed in its section
    // alone).
    let screen = harness.wait_for_text(
        sidebar,
        "two Waiting and one Done in Needs you, two Busy in Working, each naming its worktree \
         and each under its worktree too",
        |text| {
            let tree = crypt_tree(text);
            let lines: Vec<&str> = tree.lines().collect();
            section_rows(text, NEEDS_YOU).len() == 3
                && section_rows(text, WORKING).len() == 2
                && in_section(text, &NEWEST_WAITING, CardState::Waiting)
                && in_section(text, &MAIN_WAITING, CardState::Waiting)
                && in_section(text, &MIDDLE_DONE, CardState::Done)
                && in_section(text, &MIDDLE_BUSY, CardState::Busy)
                && in_section(text, &NEWEST_BUSY, CardState::Busy)
                && quiet_rows(text).is_empty()
                && agents.iter().all(|agent| {
                    rows_under(&lines, &label(agent))
                        .iter()
                        .any(|line| line.contains(agent.title))
                })
        },
    )?;

    // The sections first: Needs you (Waiting before Done), then Working, then the projects; within
    // each state the oldest change first.
    let lines: Vec<&str> = screen.lines().collect();
    let card = |agent: &Agent| line_of(&lines, agent.session, |line| line.contains(agent.title));
    let needs_you = format!("{NEEDS_YOU} 3");
    let working = format!("{WORKING} 2");
    in_order(
        &[
            line_of(&lines, &needs_you, |line| {
                is_section_header(line, NEEDS_YOU, 3)
            })?,
            card(&NEWEST_WAITING)?,
            card(&MAIN_WAITING)?,
            card(&MIDDLE_DONE)?,
            line_of(&lines, &working, |line| is_section_header(line, WORKING, 2))?,
            card(&MIDDLE_BUSY)?,
            card(&NEWEST_BUSY)?,
            line_of(&lines, "the first project header", is_crypt_header)?,
        ],
        "Needs you (Waiting oldest change first, then Done), then Working (oldest change \
         first), then the projects",
        &screen,
    )?;

    // An agent lives in the glob-hidden worktree: its row reappears, marked `hidden`, last
    // (oldest), with the agent's quiet row under it — newest first over all three rows.
    let hidden_agent = harness.start_fixture_in(Placement::NewTab, "j23-6-hidden", &hidden)?;
    let screen = harness.wait_for_text(sidebar, "the hidden worktree drawn, marked", |text| {
        worktree_row(text, &row(OLDEST)).is_some_and(|line| line.contains("hidden"))
            && quiet_row(text, CardState::Unknown, OLDEST).is_some()
    })?;
    let tree = crypt_tree(&screen);
    let lines: Vec<&str> = tree.lines().collect();
    in_order(
        &[
            line_of(&lines, "⌂ main", |line| {
                worktree_row(line, "⌂ main").is_some()
            })?,
            line_of(&lines, NEWEST, |line| {
                worktree_row(line, &row(NEWEST)).is_some()
            })?,
            line_of(&lines, MIDDLE, |line| {
                worktree_row(line, &row(MIDDLE)).is_some()
            })?,
            line_of(&lines, OLDEST, |line| {
                worktree_row(line, &row(OLDEST)).is_some()
            })?,
        ],
        "main, then newest first, the hidden worktree last",
        &screen,
    )?;
    let under = rows_under(&lines, &row(OLDEST));
    ensure!(
        under.len() == 1
            && is_quiet(under[0], CardState::Unknown, OLDEST)
            && quiet_rows(&screen).len() == 1,
        "the hidden worktree's agent is the tree's one quiet row, under its worktree row:\n{screen}"
    );

    // Bury that agent while it lives: its row goes, the worktree row stays marked while the agent
    // lives. Its row is the list's last — the hidden worktree is the tree's last row and the agent
    // its one row — so `j` from the first project header, pressed past every row, ends on it
    // (EDITED Arc 18 slice 3, `ADR-0037`: was `Harness::select_tree_card(0)`, the first tree
    // row's agent, when only quiet agents had a tree row; now the Waiting agent under `⌂ main`
    // is). An agent's row wearing the selection confirms an agent row is selected (EDITED Arc 18
    // slice 4, R3: read off the tint); the Bury's own effect — the offer naming kiln, or
    // the Unknown row gone — confirms which.
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, &"j".repeat(PRESSES_PAST_THE_TREE))?;
    harness.wait_for_sidebar(
        sidebar,
        "an agent row selected at the list's end",
        |screen| screen.marked() == Marked::Card,
    )?;
    harness.send(sidebar, "b")?;
    let offer = format!("Delete the worktree \"{OLDEST}\"? Yes / No");
    let screen =
        harness.wait_for_text(sidebar, "the Bury to land or offer the folder", |text| {
            // The agent's row gone from the list column, and the detail pane describing no
            // Unknown agent (R20: split, never narrowed). agentlemancer is alone in its tab,
            // `MUX_COLS` wide: M, the list alone (`ADR-0035`).
            text.contains(&offer)
                || (quiet_row(&list_column(text, MUX_COLS), CardState::Unknown, OLDEST).is_none()
                    && detail_state(text, MUX_COLS).admits(|state| state != "Unknown"))
        })?;
    if screen.contains(&offer) {
        harness.send(sidebar, "n")?;
    }
    let screen = harness.wait_for_text(
        sidebar,
        "the agent's row gone and the hidden row still drawn while its agent lives",
        |text| {
            // The offer is an overlay over the whole content area: its absence stays
            // whole-screen. The agent row's absence is the list column's and the detail pane's;
            // the worktree row is read from the list column, where its `hidden` mark is drawn.
            let list = list_column(text, MUX_COLS);
            !text.contains(&offer)
                && quiet_row(&list, CardState::Unknown, OLDEST).is_none()
                && detail_state(text, MUX_COLS).admits(|state| state != "Unknown")
                && worktree_row(&list, &row(OLDEST)).is_some_and(|line| line.contains("hidden"))
        },
    )?;
    ensure!(
        hidden.is_dir(),
        "declining the offer keeps the worktree:\n{screen}"
    );

    // The agent ends: the hidden worktree leaves the list.
    harness.send_line(hidden_agent, "end")?;
    harness.wait_for_text(sidebar, "the hidden worktree to leave the list", |text| {
        worktree_row(text, &row(OLDEST)).is_none() && worktree_row(text, &row(MIDDLE)).is_some()
    })?;
    Ok(())
}
