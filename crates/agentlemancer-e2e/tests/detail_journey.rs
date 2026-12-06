//! **J29 — the detail pane** (Arc 16, `ADR-0033`, `ADR-0034`; Arc 17 `ADR-0035`).
//!
//! `ADR-0032`'s fixture estate (`git_fixture::WorktreeEstate`), its `origin` pointed at
//! `git@github.com:fixture-owner/estate.git` — configured, never contacted — and the harness's
//! recording stand-in `gh` (R27) answering from this journey's fixture data, through the running
//! agentlemancer at 160 columns — the list capped at 92 and the detail pane's curated detail beside it,
//! 67 columns wide (`ADR-0035`, `ADR-0037`; Q7 (a): the mux window is opened 160 wide
//! and agentlemancer runs alone in a tab of it; Arc 18 slice 2 — was 140, L, which now leaves a
//! 45-cell pane that cuts the `cells` line). The pane
//! is a box titled with its subject, its curated sections inside:
//!
//! - a project shows its `project` section (path, worktrees, attention) and its actions;
//! - a worktree shows its `changes` (ahead/behind of `origin`) and, on its `cells` line, the
//!   stand-in's PR #7 with `CI passing: 2 of 2 checks`, asked for the push repository git names
//!   (`fixture-owner/estate`);
//! - an agent shows its `status` section and its actions;
//! - the stand-in switched to gh's "not logged in" (exit 4) and the branch's remote-tracking ref
//!   moved by the test — the drawn branches unchanged, so only the tips' fingerprint can ask again
//!   (R23) — reads `no PR known — gh is not logged in` on the `cells` line, and the `i` overlay
//!   shows `PR: Unknown — gh is not logged in`;
//! - a second run with `[github] pull_requests = false` reads `PR lookups off` on the `cells`
//!   line and `PR: off` in `i`, and the stand-in's argv log stays empty: no `gh` process is ever
//!   started.
//!
//! `#[ignore]`d like every journey.

use std::path::Path;
use std::time::Duration;

use agentlemancer_core::github::GH_CALL_GAP_MILLIS;

use agentlemancer_e2e::git_fixture::{WorktreeEstate, estate};
use agentlemancer_e2e::{
    Harness, PLAIN_LOOK, Placement, detail_column, list_column, window_cols_lua, worktree_row,
};
use anyhow::{Result, bail};
use serde_json::json;

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The width agentlemancer runs at, alone in a tab of the window: the capped list and a 67-column pane
/// whose `cells` line fits whole (`ADR-0037`; Q7 (a); Arc 18 slice 2 — was 140).
/// Confirmed on `cli list` by [`start_with_the_facts_pane`].
const COLS: u16 = 160;

/// The GitHub repository the estate's `origin` names.
const OWNER: &str = "fixture-owner";
const NAME: &str = "estate";

/// The agent's title (its first prompt).
const AGENT_TITLE: &str = "detail agent";

/// How long the `gh` lane may take to answer the drawn worktree: it resolves each drawn branch of
/// the project — every linked worktree of the estate and its main checkout — one step at a time,
/// at least [`GH_CALL_GAP_MILLIS`] apart, then makes its call (R44), so its answer
/// comes at the lane's own cadence; this waits three times that, still on the screen's state.
fn lane_deadline() -> Duration {
    let steps = u64::try_from(estate::LINKED.len() + 2).unwrap_or(u64::MAX);
    Duration::from_millis(steps.saturating_mul(GH_CALL_GAP_MILLIS).saturating_mul(3))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The detail pane's heading: the title on its box's top border, the first line right of the
/// list column.
fn heading(screen: &str) -> String {
    detail_column(screen, COLS)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Whether the detail pane holds a line starting with each of `lines`.
fn detail_reads(screen: &str, lines: &[&str]) -> bool {
    let detail = detail_column(screen, COLS);
    lines
        .iter()
        .all(|wanted| detail.lines().any(|line| line.starts_with(wanted)))
}

/// Whether the detail pane's line labelled `label` (its aligned label column) holds
/// `words`.
fn detail_says(screen: &str, label: &str, words: &str) -> bool {
    detail_column(screen, COLS)
        .lines()
        .any(|line| line.starts_with(&format!("{label} ")) && line.contains(words))
}

/// Moves the selection onto the row whose detail heading `matches`, from the first Crypt header,
/// every `j` confirmed by the heading changing.
fn select_by_heading(
    harness: &Harness,
    pane: u64,
    what: &str,
    matches: impl Fn(&str) -> bool,
) -> Result<()> {
    const MAX_ROWS: usize = 48;
    harness.select_first_crypt_header(pane)?;
    for _ in 0..MAX_ROWS {
        let screen = harness.text(pane)?;
        if matches(&heading(&screen)) {
            return Ok(());
        }
        let before = heading(&screen);
        harness.send(pane, "j")?;
        harness.wait_for_text(pane, "the detail pane to follow the selection", |screen| {
            heading(screen) != before
        })?;
    }
    bail!("no row whose detail heading is {what} within {MAX_ROWS} rows")
}

/// gh's answer for one `{owner}/{name}` call: every alias `b0`…`b7` the same connection holding
/// PR #7, open, from `pushed` in the same repository, its checks two successes.
fn pr_answer() -> String {
    let name_with_owner = format!("{OWNER}/{NAME}");
    let connection = json!({"totalCount": 1, "nodes": [{
        "number": 7,
        "state": "OPEN",
        "isDraft": false,
        "url": format!("https://github.com/{name_with_owner}/pull/7"),
        "createdAt": "2026-10-01T10:00:00Z",
        "mergedAt": null,
        "headRefName": estate::PUSHED,
        "headRepository": {"nameWithOwner": name_with_owner},
        "reviewDecision": null,
        "isInMergeQueue": false,
        "mergeable": "MERGEABLE",
        "mergeQueueEntry": null,
        "autoMergeRequest": null,
        "latestReviews": {"totalCount": 0, "nodes": []},
        "reviewThreads": {"totalCount": 0, "nodes": []},
        "commits": {"nodes": [{"commit": {
            "oid": "a2cc1a300f01072e9157b4ca13ba3bc785c58565",
            "statusCheckRollup": {
                "state": "SUCCESS",
                "contexts": {
                    "totalCount": 2,
                    "checkRunCount": 2,
                    "checkRunCountsByState": [{"state": "SUCCESS", "count": 2}],
                    "statusContextCount": 0,
                    "statusContextCountsByState": [],
                }
            }
        }}]},
    }]});
    let mut repository = json!({"nameWithOwner": name_with_owner, "isFork": false, "parent": null});
    for index in 0..8 {
        repository[format!("b{index}")] = connection.clone();
    }
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4900, "limit": 5000, "resetAt": "2026-10-16T09:00:00Z"},
        "repository": repository,
    }})
    .to_string()
}

/// The estate, its `origin` naming the fixture's GitHub repository, added as a project.
fn estate_project(harness: &Harness, name: &str) -> Result<WorktreeEstate> {
    let estate = WorktreeEstate::build(&harness.work_dir().with_file_name(name))?;
    estate.sandbox.git(
        &estate.repo,
        &[
            "remote",
            "set-url",
            "origin",
            &format!("git@github.com:{OWNER}/{NAME}.git"),
        ],
    )?;
    harness.run_agentlemancer(&["project", "add", &text(&estate.repo)])?;
    Ok(estate)
}

/// Starts agentlemancer in a tab of its own and waits until the mux reports it [`COLS`] wide.
fn start_with_the_facts_pane(harness: &Harness) -> Result<u64> {
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    Ok(sidebar)
}

/// The detail heading of the linked worktree checked out on `branch` (its folder has the
/// branch's name): the worktree glyph and its full name.
fn worktree_heading(branch: &str) -> String {
    format!("ψ {branch}")
}

/// A project selected: its section and its actions, and no `gh` asked — a project's pane draws
/// no pull-request facts.
///
/// The pane's first draw selects the first worktree row before any key (`ADR-0037` C3), and
/// that worktree's drawn `cells` line asks `gh` (R9) — so, unlike Arc 16's 100-column
/// cockpit, which started
/// with nothing selected, the stand-in's log is not empty when the project is reached. The
/// journey waits for that first ask, and the project's selection must add none to it.
fn project_shows_its_facts_and_actions(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(
        sidebar,
        "the pane's first selection on a worktree row",
        |screen| {
            let heading = heading(screen);
            heading.starts_with("ψ ") || heading.starts_with("⌂ ")
        },
    )?;
    // The lane's own cadence, as for any PR answer: the stand-in's log read on every poll.
    harness.wait_for_text_within(
        sidebar,
        "the first selection's cells line to ask gh",
        lane_deadline(),
        |_| harness.gh().calls().is_ok_and(|calls| !calls.is_empty()),
    )?;
    let asked = harness.gh().calls()?.len();
    select_by_heading(harness, sidebar, "the project repo", |heading| {
        heading == "repo"
    })?;
    harness.wait_for_text(sidebar, "the project's section and actions", |screen| {
        detail_reads(
            screen,
            &[
                "project",
                "path ",
                "worktrees ",
                "attention ",
                "enter collapse",
            ],
        ) && detail_column(screen, COLS).contains(
            // EDITED (Arc 20 slice 5): the journey pins plain, so the plain words.
            agentlemancer_core::lexicon::Phrase::ActionSummonHere
                .display(agentlemancer_core::lexicon::Words::Plain),
        )
    })?;
    let calls = harness.gh().calls()?;
    if calls.len() != asked {
        bail!(
            "a project selection draws no PR facts and asks gh nothing: {:?}",
            calls.get(asked..)
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j29_each_selection_shows_its_facts_and_actions_and_a_worktree_its_pr() -> Result<()> {
    let harness = harness!();
    let estate = estate_project(&harness, "j29")?;
    harness.gh().set_answer(&pr_answer(), "", 0)?;
    let agent = harness.start_fixture(Placement::NewTab, "j29-agent")?;
    harness.send_line(agent, &format!("prompt {AGENT_TITLE}"))?;
    // EDITED (Arc 20 slice 5, ADR-0052): the journey reads the curated agent pane,
    // which the immersive sheet replaces; it pins plain (J50 reads the sheet).
    harness.write_config(PLAIN_LOOK)?;
    let sidebar = start_with_the_facts_pane(&harness)?;
    harness.wait_for_text(
        sidebar,
        "the estate's rows and the agent's Card",
        |screen| {
            let list = list_column(screen, COLS);
            worktree_row(&list, &format!("ψ {}", estate::PUSHED)).is_some()
                && list.contains(AGENT_TITLE)
        },
    )?;

    project_shows_its_facts_and_actions(&harness, sidebar)?;

    // A worktree: its local facts, then the stand-in's PR and checks on its cells line.
    let pushed = worktree_heading(estate::PUSHED);
    select_by_heading(&harness, sidebar, &pushed, |heading| heading == pushed)?;
    harness.wait_for_text_within(
        sidebar,
        "the worktree's local facts, PR and checks",
        lane_deadline(),
        |screen| {
            detail_says(screen, "lines", "origin 1 ahead, 0 behind")
                && detail_says(screen, "cells", "PR #7 · CI passing: 2 of 2 checks")
                && detail_reads(screen, &["enter new tab here"])
        },
    )?;
    let calls = harness.gh().calls()?;
    let asked_the_push_repository = calls.iter().any(|argv| {
        argv.iter().any(|arg| arg == &format!("owner={OWNER}"))
            && argv.iter().any(|arg| arg == &format!("name={NAME}"))
    });
    if !asked_the_push_repository {
        bail!("gh is asked for the repository git names as the push destination: {calls:?}");
    }

    // An agent: its status section and its actions.
    select_by_heading(&harness, sidebar, AGENT_TITLE, |heading| {
        heading == AGENT_TITLE
    })?;
    harness.wait_for_text(sidebar, "the agent's section and actions", |screen| {
        detail_reads(
            screen,
            &[
                "status",
                "state ",
                "since ",
                agentlemancer_core::lexicon::Phrase::ActionJump
                    .display(agentlemancer_core::lexicon::Words::Plain),
            ],
        ) && detail_says(screen, "harness", "claude-code")
    })?;

    // gh not logged in, and the branch's remote-tracking tip moved: only the fingerprint can ask.
    select_by_heading(&harness, sidebar, &pushed, |heading| heading == pushed)?;
    harness.wait_for_text(sidebar, "the worktree's PR again", |screen| {
        detail_says(screen, "cells", "PR #7")
    })?;
    harness.gh().clear_answer()?;
    let main = estate.sandbox.rev(&estate.repo, "main")?;
    estate.sandbox.git(
        &estate.repo,
        &[
            "update-ref",
            &format!("refs/remotes/origin/{}", estate::PUSHED),
            &main,
        ],
    )?;
    // The cells line is cut at the pane's 57 cells inside the box; `i` below shows it whole.
    let screen = harness.wait_for_text_within(
        sidebar,
        "no PR known, with gh's reason",
        lane_deadline(),
        |screen| detail_says(screen, "cells", "no PR known — gh is"),
    )?;
    if screen.contains("gh auth login") || detail_says(&screen, "cells", "CI ") {
        bail!("gh's own words and CI words are never drawn for an Unknown PR:\n{screen}");
    }

    // The `i` overlay shows the same line.
    harness.send(sidebar, "i")?;
    let overlay = harness.wait_for_text(sidebar, "the info overlay's PR line", |screen| {
        screen.contains(&format!("worktree {}", estate::PUSHED))
            && screen.contains("PR: Unknown — gh is not logged in")
            && screen.contains("GitHub: last call")
    })?;
    if overlay.contains("gh auth login") {
        bail!("the overlay never shows gh's stderr:\n{overlay}");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j29_pull_requests_off_reads_off_and_starts_no_gh() -> Result<()> {
    let harness = harness!();
    let _estate = estate_project(&harness, "j29-off")?;
    harness.gh().set_answer(&pr_answer(), "", 0)?;
    harness.write_config(&format!("{PLAIN_LOOK}[github]\npull_requests = false\n"))?;
    let sidebar = start_with_the_facts_pane(&harness)?;
    harness.wait_for_text(sidebar, "the estate's rows", |screen| {
        worktree_row(&list_column(screen, COLS), &format!("ψ {}", estate::PUSHED)).is_some()
    })?;
    let pushed = worktree_heading(estate::PUSHED);
    select_by_heading(&harness, sidebar, &pushed, |heading| heading == pushed)?;
    harness.wait_for_text(sidebar, "PR lookups off in the detail pane", |screen| {
        detail_says(screen, "cells", "PR lookups off")
    })?;
    harness.send(sidebar, "i")?;
    harness.wait_for_text(sidebar, "PR: off in the info overlay", |screen| {
        screen.contains(&format!("worktree {}", estate::PUSHED)) && screen.contains("PR: off")
    })?;
    // Every other worktree row drawn too: still nothing asked.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the overlay closed", |screen| {
        heading(screen) == pushed
    })?;
    let calls = harness.gh().calls()?;
    if !calls.is_empty() {
        bail!("with pull_requests = false no gh process is ever started: {calls:?}");
    }
    Ok(())
}
