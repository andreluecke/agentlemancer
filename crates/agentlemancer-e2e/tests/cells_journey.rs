//! **J33 — the cells** (Arc 17, `ADR-0035`; R9).
//!
//! A small fixture repository — a bare remote, `main` pushed, and five linked worktrees, each on
//! its own branch with one commit pushed to `origin` with its upstream set, then `origin` pointed
//! at `git@github.com:fixture-owner/cells.git` (configured, never contacted) — added as a project,
//! and the harness's recording stand-in `gh` (R27) answering one pull request per branch:
//!
//! | worktree  | the stand-in's PR                                     | cells (S, packed) |
//! |-----------|-------------------------------------------------------|-------------------|
//! | `draft`   | #1, a draft, CI pending                               | `⬓□□`             |
//! | `changes` | #2, ready, CI green, changes requested                | `■⬓□`             |
//! | `queued`  | #3, ready, CI green, approved, in the merge queue     | `■■⬓`             |
//! | `merged`  | #4, merged                                            | `■■■`             |
//! | `closed`  | #5, closed without merging                            | `■□■`             |
//!
//! agentlemancer runs alone in a tab of a 40-column window — **S**, the sidebar — with **no overlay
//! open**: the lane asks for the worktree rows the list draws (R9, `ADR-0035`: the sidebar is
//! asked too), and each row draws its cells, the main checkout on the base none (R2).
//!
//! Its second journey (`ADR-0048`) is the same sidebar over a repository whose `origin` is on a
//! GitHub Enterprise host, `git@ghe.example.com:fixture-owner/cells.git`, listed in `config.toml`'s
//! `[github] hosts`: the stand-in `gh` is asked with `--hostname ghe.example.com`, and a ready
//! pull request with passing checks draws a full development cell in the green role
//! (`state.idle`), one with a failing check in the red (`role.danger`).
//!
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::github::GH_CALL_GAP_MILLIS;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, styled_chars, window_cols_lua, worktree_row};
use agentlemancer_ui::RoleName;
use agentlemancer_ui::theme::Rgb;
use anyhow::{Result, bail};
use serde_json::{Value, json};

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The width agentlemancer runs at, alone in a tab of the window: S, the sidebar.
const COLS: u16 = 40;

/// The GitHub repository the fixture's `origin` names.
const OWNER: &str = "fixture-owner";
const NAME: &str = "cells";

/// The GitHub Enterprise host the second journey's `origin` is on.
const GHE: &str = "ghe.example.com";

/// The five worktrees, their branch names, and the cells each row must draw (S: packed, the
/// unicode tier).
const ROWS: [(&str, &str); 5] = [
    ("draft", "⬓□□"),
    ("changes", "■⬓□"),
    ("queued", "■■⬓"),
    ("merged", "■■■"),
    ("closed", "■□■"),
];

/// How long the `gh` lane may take to answer every drawn branch: it resolves each branch's push
/// destination one step at a time, at least [`GH_CALL_GAP_MILLIS`] apart, then makes its call
/// (R44); this waits three times that.
fn lane_deadline() -> Duration {
    let steps = u64::try_from(ROWS.len() + 3).unwrap_or(u64::MAX);
    Duration::from_millis(steps.saturating_mul(GH_CALL_GAP_MILLIS).saturating_mul(3))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The fixture repository under `root`: `repo` (on `main`, pushed) and its linked worktrees
/// `repo-<branch>` for each of `branches`, each branch one commit ahead of `main`, pushed with
/// its upstream set; then `origin` renamed to `origin_url` so the lane resolves
/// `fixture-owner/cells` on that URL's host.
fn fixture(root: &Path, branches: &[&str], origin_url: &str) -> Result<PathBuf> {
    let sandbox = GitSandbox::new(root)?;
    let root = sandbox.root().to_path_buf();
    let remote = root.join("remote.git");
    let repo = root.join("repo");
    sandbox.git(&root, &["init", "--quiet", "--bare", &text(&remote)])?;
    sandbox.git(&root, &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    sandbox.git(&repo, &["remote", "add", "origin", &text(&remote)])?;
    sandbox.git(&repo, &["push", "--quiet", "-u", "origin", "main"])?;
    sandbox.git(&repo, &["remote", "set-head", "origin", "main"])?;
    for branch in branches {
        let path = root.join(format!("repo-{branch}"));
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &text(&path),
                "main",
            ],
        )?;
        sandbox.commit_file(&path, &format!("{branch}.txt"), "work\n", branch)?;
        sandbox.git(&path, &["push", "--quiet", "-u", "origin", branch])?;
    }
    sandbox.git(&repo, &["remote", "set-url", "origin", origin_url])?;
    Ok(repo)
}

/// A rollup of `total` checks in `state`, all of them counted in it.
fn rollup(state: &str, total: u32) -> Value {
    json!({
        "state": state,
        "contexts": {
            "totalCount": total,
            "checkRunCount": total,
            "checkRunCountsByState": [{"state": state, "count": total}],
            "statusContextCount": 0,
            "statusContextCountsByState": [],
        }
    })
}

/// One pull request node from `branch` in the fixture's repository; `edit` sets what differs.
fn node(number: u64, branch: &str, edit: impl FnOnce(&mut Value)) -> Value {
    let name_with_owner = format!("{OWNER}/{NAME}");
    let mut node = json!({
        "number": number,
        "state": "OPEN",
        "isDraft": false,
        "url": format!("https://github.com/{name_with_owner}/pull/{number}"),
        "createdAt": "2026-10-01T10:00:00Z",
        "mergedAt": null,
        "headRefName": branch,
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
            "statusCheckRollup": rollup("SUCCESS", 2),
        }}]},
    });
    edit(&mut node);
    node
}

/// gh's answer for one `{owner}/{name}` call: every alias `b0`…`b31` the same complete connection
/// holding all five pull requests, so each branch matches its own (`main` matches none: no PR).
fn answer() -> String {
    answer_of(&[
        node(1, "draft", |pr| {
            pr["isDraft"] = json!(true);
            pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"] = rollup("PENDING", 3);
        }),
        node(2, "changes", |pr| {
            pr["reviewDecision"] = json!("CHANGES_REQUESTED");
            pr["latestReviews"] =
                json!({"totalCount": 1, "nodes": [{"state": "CHANGES_REQUESTED"}]});
        }),
        node(3, "queued", |pr| {
            pr["reviewDecision"] = json!("APPROVED");
            pr["latestReviews"] = json!({"totalCount": 1, "nodes": [{"state": "APPROVED"}]});
            pr["isInMergeQueue"] = json!(true);
            pr["mergeQueueEntry"] = json!({"state": "QUEUED"});
        }),
        node(4, "merged", |pr| {
            pr["state"] = json!("MERGED");
            pr["mergedAt"] = json!("2026-10-02T10:00:00Z");
        }),
        node(5, "closed", |pr| pr["state"] = json!("CLOSED")),
    ])
}

/// gh's answer for one `{owner}/{name}` call whose every alias `b0`…`b31` holds `nodes`.
fn answer_of(nodes: &[Value]) -> String {
    let connection = json!({"totalCount": nodes.len(), "nodes": nodes});
    let mut repository = json!({
        "nameWithOwner": format!("{OWNER}/{NAME}"),
        "isFork": false,
        "parent": null,
    });
    for index in 0..32 {
        repository[format!("b{index}")] = connection.clone();
    }
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4900, "limit": 5000, "resetAt": "2026-10-16T09:00:00Z"},
        "repository": repository,
    }})
    .to_string()
}

/// The three cells right of `label`'s 26-cell name column, after the 3-cell lead (at 40
/// columns: `40 − 3 − 3 − 3 − 5`), the row padded back to the window's width (the mux's text
/// trims trailing blanks).
fn cells_after(screen: &str, label: &str) -> Option<String> {
    let row = worktree_row(screen, label)?;
    let padded = format!("{row:<width$}", width = usize::from(COLS));
    Some(padded.chars().skip(29).take(3).collect())
}

/// The cells `short`'s linked worktree row draws.
fn cells_of(screen: &str, short: &str) -> Option<String> {
    cells_after(screen, &format!("ψ {short}"))
}

/// The foreground the development cell of `short`'s linked worktree row is drawn in, read from a
/// `get-text --escapes` capture (the first of the three cells [`cells_after`] reads).
fn development_colour(escaped: &str, short: &str) -> Option<Rgb> {
    let label = format!("ψ {short}");
    styled_chars(escaped)
        .into_iter()
        .find(|line| {
            let text: String = line.iter().map(|styled| styled.ch).collect();
            worktree_row(&text, &label).is_some()
        })
        .and_then(|line| line.get(29).and_then(|styled| styled.fg))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j33_the_sidebar_draws_each_worktrees_cells_from_the_stand_in_gh() -> Result<()> {
    let harness = harness!();
    let repo = fixture(
        &harness.work_dir().with_file_name("j33"),
        &ROWS.map(|(branch, _)| branch),
        &format!("git@github.com:{OWNER}/{NAME}.git"),
    )?;
    harness.gh().set_answer(&answer(), "", 0)?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the S width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;

    harness.wait_for_text_within(
        sidebar,
        "every worktree row's cells from the stand-in's answers",
        lane_deadline(),
        |screen| {
            ROWS.iter()
                .all(|(short, cells)| cells_of(screen, short).as_deref() == Some(*cells))
        },
    )?;

    // Asked with no overlay open: the list is what is on screen, and the lane asked the
    // fixture's GitHub repository.
    let screen = harness.text(sidebar)?;
    if screen.contains("worktree ") || screen.contains("esc close") {
        bail!("an overlay was open while the cells were drawn:\n{screen}");
    }
    let main = cells_after(&screen, "⌂ main");
    if main.as_deref() != Some("   ") {
        bail!("the main checkout on the base draws no cells (R2): {main:?}\n{screen}");
    }
    let calls = harness.gh().calls()?;
    let asked = calls.iter().any(|argv| {
        argv.iter().any(|arg| arg == &format!("owner={OWNER}"))
            && argv.iter().any(|arg| arg == &format!("name={NAME}"))
    });
    if !asked {
        bail!("the lane never asked {OWNER}/{NAME}: {calls:?}");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j33_an_enterprise_hosts_rows_draw_their_cells_from_the_stand_in_asked_on_that_host() -> Result<()>
{
    let harness = harness!();
    let repo = fixture(
        &harness.work_dir().with_file_name("j33-ghe"),
        &["green", "red"],
        &format!("git@{GHE}:{OWNER}/{NAME}.git"),
    )?;
    harness.write_config(&format!("[github]\nhosts = [\"{GHE}\"]\n"))?;
    let answer = answer_of(&[
        node(1, "green", |_| {}),
        node(2, "red", |pr| {
            pr["commits"]["nodes"][0]["commit"]["statusCheckRollup"] = rollup("FAILURE", 2);
        }),
    ]);
    harness.gh().set_answer(&answer, "", 0)?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the S width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;

    // A ready pull request: the development cell full, the review and merge cells empty.
    harness.wait_for_text_within(
        sidebar,
        "both Enterprise worktree rows' cells from the stand-in's answer",
        lane_deadline(),
        |screen| {
            ["green", "red"]
                .iter()
                .all(|short| cells_of(screen, short).as_deref() == Some("■□□"))
        },
    )?;
    let escaped = harness.cli(&["get-text", "--pane-id", &sidebar.to_string(), "--escapes"])?;
    let theme = agentlemancer_ui::theme::load::built_in();
    for (short, role) in [
        ("green", RoleName::StateIdle),
        ("red", RoleName::RoleDanger),
    ] {
        let drawn = development_colour(&escaped, short);
        if drawn != Some(theme.rgb(role)) {
            bail!(
                "{short}'s development cell is drawn in {drawn:?}, not {role:?} ({:?}):\n{escaped}",
                theme.rgb(role)
            );
        }
    }

    let calls = harness.gh().calls()?;
    let api: Vec<&Vec<String>> = calls
        .iter()
        .filter(|argv| argv.first().is_some_and(|first| first == "api"))
        .collect();
    if api.is_empty()
        || !api.iter().all(|argv| {
            argv.get(2..4)
                .is_some_and(|routed| routed == ["--hostname", GHE])
        })
    {
        bail!("every call goes to {GHE}: {calls:?}");
    }
    Ok(())
}
