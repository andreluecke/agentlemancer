//! **J53 — merged reads merged** (Arc 21 slice 1, #7: W7.1–W7.3).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide — M's list at its cap
//! with the curated detail beside it — over one repository, `j53`, whose linked worktrees are
//! `j53-<branch>` (short name `<branch>`). Over real git:
//! - a squash-merged branch (`Landed`) and a truly merged one (`Merged`) read `merged` in the
//!   row's lines slot and in the worktree detail, while an unmerged one keeps `+1 −0`; `i` keeps
//!   the raw `lines: +x −y` for each (W7.1);
//! - with the stand-in `gh`, a pull request merged with its head at the branch's tip reads `merged`
//!   while local git still reads the branch unmerged; a commit moving the tip brings the count back
//!   at once — the PR-only proof is about the old tip (W7.2);
//! - an agent in the squash-merged worktree: the immersive full sheet's Quest says `merged` (W7.1;
//!   Arc 20's "full diff counts remain" amended for a proven-merged branch).
//!
//! No new git call is asked: the journey reads only what the row, the pane and `i` draw. The
//! repository is built by `git_fixture::GitSandbox`. `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::github::GH_CALL_GAP_MILLIS;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{
    Harness, Placement, detail_column, list_column, window_cols_lua, worktree_row,
};
use anyhow::{Context as _, Result, bail};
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

/// The list at its cap and the curated detail beside it (from 125).
const COLS: u16 = 187;

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository `j53` on `main` (one commit), under `root`.
struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Project {
    fn new(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("j53");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self { sandbox, repo })
    }

    fn worktree(&self, branch: &str) -> PathBuf {
        self.sandbox.root().join(format!("j53-{branch}"))
    }

    /// `j53-<branch>` on a new branch from `main` with one own commit adding one line.
    fn unmerged(&self, branch: &str) -> Result<PathBuf> {
        let path = self.worktree(branch);
        self.sandbox.git(
            &self.repo,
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
        self.sandbox
            .commit_file(&path, &format!("{branch}.txt"), "work\n", "the work")?;
        Ok(path)
    }

    /// Squash-merged into `main`: `Landed`, its three-dot count still `+1 −0`.
    fn squashed(&self, branch: &str) -> Result<PathBuf> {
        let path = self.unmerged(branch)?;
        self.sandbox
            .git(&self.repo, &["merge", "--squash", "--quiet", branch])?;
        self.sandbox
            .git(&self.repo, &["commit", "--quiet", "-m", "squash"])?;
        Ok(path)
    }

    /// Truly merged into `main` with a merge commit: `Merged`.
    fn truly_merged(&self, branch: &str) -> Result<PathBuf> {
        let path = self.unmerged(branch)?;
        self.sandbox.git(
            &self.repo,
            &["merge", "--no-ff", "--quiet", "-m", "merge", branch],
        )?;
        Ok(path)
    }

    fn tip(&self, branch: &str) -> Result<String> {
        self.sandbox
            .rev(&self.repo, &format!("refs/heads/{branch}"))
    }

    /// `main` and `branches` pushed to a bare `origin.git` with upstreams, then `origin` pointed at
    /// the fixture's GitHub repository (the stand-in `gh` answers; nothing is contacted).
    fn github_origin(&self, branches: &[&str]) -> Result<()> {
        let bare = self.sandbox.root().join("origin.git");
        self.sandbox.git(
            self.sandbox.root(),
            &["init", "--quiet", "--bare", &text(&bare)],
        )?;
        self.sandbox
            .git(&self.repo, &["remote", "add", "origin", &text(&bare)])?;
        self.sandbox
            .git(&self.repo, &["push", "--quiet", "-u", "origin", "main"])?;
        self.sandbox
            .git(&self.repo, &["remote", "set-head", "origin", "main"])?;
        for branch in branches {
            self.sandbox.git(
                &self.worktree(branch),
                &["push", "--quiet", "-u", "origin", branch],
            )?;
        }
        self.sandbox.git(
            &self.repo,
            &[
                "remote",
                "set-url",
                "origin",
                &format!("git@github.com:{OWNER}/{NAME}.git"),
            ],
        )?;
        Ok(())
    }
}

const OWNER: &str = "fixture-owner";
const NAME: &str = "j53";

/// One merged pull request from `branch`, its head at `head_oid` (J42's shape).
fn merged_pr(number: u64, branch: &str, head_oid: &str) -> Value {
    let name_with_owner = format!("{OWNER}/{NAME}");
    json!({
        "number": number, "state": "MERGED", "isDraft": false,
        "url": format!("https://github.com/{name_with_owner}/pull/{number}"),
        "createdAt": "2026-10-01T10:00:00Z", "mergedAt": "2026-10-02T10:00:00Z",
        "headRefName": branch, "headRepository": {"nameWithOwner": name_with_owner},
        "reviewDecision": null, "isInMergeQueue": false, "mergeable": "MERGEABLE",
        "mergeQueueEntry": null, "autoMergeRequest": null,
        "latestReviews": {"totalCount": 0, "nodes": []},
        "reviewThreads": {"totalCount": 0, "nodes": []},
        "commits": {"nodes": [{"commit": {"oid": head_oid, "statusCheckRollup": {
            "state": "SUCCESS", "contexts": {"totalCount": 1, "checkRunCount": 1,
                "checkRunCountsByState": [{"state": "SUCCESS", "count": 1}],
                "statusContextCount": 0, "statusContextCountsByState": []}}}}]},
    })
}

/// gh's answer for any `{OWNER}/{NAME}` call: every alias the same connection holding `prs`.
fn pr_answer(prs: &[Value]) -> String {
    let name_with_owner = format!("{OWNER}/{NAME}");
    let connection = json!({"totalCount": prs.len(), "nodes": prs});
    let mut repository = json!({"nameWithOwner": name_with_owner, "isFork": false, "parent": null});
    for index in 0..8 {
        repository[format!("b{index}")] = connection.clone();
    }
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4900, "limit": 5000, "resetAt": "2026-10-23T09:00:00Z"},
        "repository": repository,
    }})
    .to_string()
}

/// How long the `gh` lane may take to answer every drawn branch, waited on the screen's state.
fn lane_deadline() -> Duration {
    Duration::from_millis(5_u64.saturating_mul(GH_CALL_GAP_MILLIS).saturating_mul(3))
}

/// The list's own row `ψ <short>` (the detail pane beside it cut off).
fn list_row(screen: &str, short: &str) -> Option<String> {
    let list = list_column(screen, COLS);
    worktree_row(&list, &format!("ψ {short}")).map(str::to_owned)
}

/// The detail pane's `lines` line, if drawn.
fn detail_lines(screen: &str) -> Option<String> {
    detail_column(screen, COLS)
        .lines()
        .find(|line| line.starts_with("lines"))
        .map(str::to_owned)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j53_squash_and_true_merges_read_merged_on_the_row_and_in_the_detail_and_i_keeps_the_count()
-> Result<()> {
    // W7.1 over real git; W7.3's M row at 187 (the list at its cap).
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j53"))?;
    project.squashed("squashed")?;
    project.truly_merged("truly")?;
    project.unmerged("wip")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let screen = harness.wait_for_text(sidebar, "the three worktree rows", |screen| {
        ["squashed", "truly", "wip"]
            .iter()
            .all(|short| list_row(screen, short).is_some())
    })?;
    let _ = screen;
    let screen = harness.wait_for_text(
        sidebar,
        "squashed and truly reading merged, wip its count",
        |screen| {
            let reads = |short: &str, word: &str| {
                list_row(screen, short).is_some_and(|row| row.contains(word))
            };
            reads("squashed", "merged")
                && reads("truly", "merged")
                && reads("wip", "+1")
                && !reads("wip", "merged")
        },
    )?;
    if list_row(&screen, "squashed").is_some_and(|row| row.contains("+1")) {
        bail!("a proven-merged row draws no count beside merged:\n{screen}");
    }

    // A true merge leaves no three-dot difference: `i` keeps its raw `+0 −0`.
    for (short, raw) in [
        ("squashed", "lines: +1 −0"),
        ("truly", "lines: +0 −0"),
        ("wip", "lines: +1 −0"),
    ] {
        harness.select_worktree_row(sidebar, &format!("ψ {short}"))?;
        let screen = harness.wait_for_text(sidebar, "the worktree's detail lines", |screen| {
            detail_lines(screen).is_some()
        })?;
        let lines = detail_lines(&screen).unwrap_or_default();
        let proven = short != "wip";
        if proven != lines.contains("merged") || (proven && lines.contains("+1")) {
            bail!(
                "{short}'s detail lines must read {}: {lines:?}",
                if proven { "merged" } else { "+1 −0" }
            );
        }
        harness.send(sidebar, "i")?;
        let info =
            harness.wait_for_info(sidebar, "the info overlay", |info| info.contains("lines:"))?;
        let line = info
            .lines()
            .find(|line| line.trim_start().starts_with("lines:"))
            .unwrap_or_default();
        if !line.contains(raw) || line.contains("merged") {
            bail!("`i` keeps the raw count for {short} ({raw:?}): {line:?}");
        }
        harness.send(sidebar, "\u{1b}")?;
        harness.wait_for_text(sidebar, "the overlay closed", |screen| {
            !agentlemancer_e2e::info_overlay_open(screen)
        })?;
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j53_a_pr_merged_at_the_tip_reads_merged_until_the_tip_moves() -> Result<()> {
    // W7.2: GitHub's proof alone, local git `Unmerged` (nothing pulled); a commit after the merge
    // moves the tip and the PR proves nothing about it.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j53-pr"))?;
    let reviewed = project.unmerged("reviewed")?;
    project.github_origin(&["reviewed"])?;
    let tip = project.tip("reviewed")?;
    harness
        .gh()
        .set_answer(&pr_answer(&[merged_pr(21, "reviewed", &tip)]), "", 0)?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text_within(
        sidebar,
        "reviewed reading merged from its PR",
        lane_deadline(),
        |screen| {
            list_row(screen, "reviewed")
                .is_some_and(|row| row.contains("merged") && !row.contains("+1"))
        },
    )?;

    // Work added after the merge: the tip moves past the PR's head.
    project
        .sandbox
        .commit_file(&reviewed, "after.txt", "after\n", "after the merge")
        .context("committing after the merge")?;
    let screen = harness.wait_for_text(sidebar, "reviewed's count back", |screen| {
        list_row(screen, "reviewed")
            .is_some_and(|row| row.contains("+2") && !row.contains("merged"))
    })?;
    let _ = screen;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j53_the_immersive_quest_of_an_agent_in_a_squash_merged_worktree_says_merged() -> Result<()> {
    // W7.1's Quest: the full sheet beside the list at 187, immersive by config (the presentation
    // under test; G2 runs the rest of the battery in both).
    let harness = harness!();
    harness.write_config_verbatim("[theme]\nmode = \"immersive\"\n")?;
    let project = Project::new(&harness.work_dir().with_file_name("j53-quest"))?;
    let squashed = project.squashed("quest")?;
    harness.write_transcript_in("j53-agent", "the quest agent", &squashed)?;
    harness.track(&["j53-agent"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the agent's row", |screen| {
        screen.contains("the quest agent")
    })?;
    harness.select_tree_card(sidebar, 0)?;
    let screen = harness.wait_for_text(sidebar, "the full sheet's Quest", |screen| {
        detail_column(screen, COLS).contains("Quest")
    })?;
    let _ = screen;
    let screen =
        harness.wait_for_text(sidebar, "the Quest's git line saying merged", |screen| {
            detail_column(screen, COLS)
                .lines()
                .any(|line| line.starts_with("git") && line.contains("merged"))
        })?;
    if detail_column(&screen, COLS)
        .lines()
        .any(|line| line.starts_with("git") && line.contains("+1"))
    {
        bail!("the Quest's git line draws no count beside merged:\n{screen}");
    }
    Ok(())
}
