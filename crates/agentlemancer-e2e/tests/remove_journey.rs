//! **J42 — remove a worktree** (Arc 19 slice 2, `ADR-0043`).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide (**M**, the list alone),
//! over one repository, `j42`, whose linked worktrees are `j42-<branch>` (short name `<branch>`,
//! the shared `j42-` prefix removed). Through the real sidebar and the real CLI:
//! - `d` on a squash-landed worktree's row shows the dialog with the pre-checked branch line and
//!   the open-pane line; `space` unchecks it; `y` removes the worktree and keeps the branch and the
//!   pane; `d` on an unmerged one says the branch is kept, and `enter` (default No) does nothing;
//!   `u` afterwards undoes nothing older (A8, A9);
//! - a living agent refuses `d` and `gentle worktree remove` alike (A5), and so does one whose Card was
//!   Buried while it still runs (L21: Raised or not);
//! - Dead Raised Cards are Buried by both, and the Finder still lists them (A6);
//! - a tip that moves while the dialog is open keeps the branch, and the notices say why (A7);
//! - `d` on a worktree whose branch never landed but whose pull request the stand-in `gh` reports
//!   merged at the branch's own tip pre-checks the branch (`merged: PR #12`) and Yes deletes the
//!   local branch, never the remote one; a pull request merged at another head keeps it (A4, A8 —
//!   review round 2, F-6);
//! - a Bury whose save reports an error after its rename is reported as `state.json` shows it
//!   (A10, the outcome rule);
//! - ADR-0020's offer after a Bury is a removal too: git's refusal of it is read back, and `u`
//!   undoes nothing after it (L21, review round 2, D6/D7);
//! - a worktree with another linked worktree inside it (under an ignored folder) is refused by
//!   `d` before any dialog, and a Bury that empties it of Cards offers no removal (review round 1,
//!   F-1/F-4: the deletion's scope is physical and recursive).
//!
//! The repository is built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox. `#[ignore]`d like every journey.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::github::GH_CALL_GAP_MILLIS;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, window_cols_lua, worktree_row};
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

/// M at the list's cap: the dialog's lines fit unwrapped.
const COLS: u16 = 92;

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository `j42` on `main` (one commit), under `root`.
struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Project {
    fn new(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("j42");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self { sandbox, repo })
    }

    /// The linked worktree `j42-<branch>`.
    fn worktree(&self, branch: &str) -> PathBuf {
        self.sandbox.root().join(format!("j42-{branch}"))
    }

    /// Adds `j42-<branch>` on a new branch from `main`.
    fn add(&self, branch: &str) -> Result<PathBuf> {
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
        Ok(path)
    }

    /// Adds `j42-<branch>` with one own commit that never landed.
    fn unmerged(&self, branch: &str) -> Result<PathBuf> {
        let path = self.add(branch)?;
        self.sandbox
            .commit_file(&path, &format!("{branch}.txt"), "work\n", "the work")?;
        Ok(path)
    }

    /// Adds `j42-<branch>` with one own commit, squash-merged into `main` (landed).
    fn landed(&self, branch: &str) -> Result<PathBuf> {
        let path = self.unmerged(branch)?;
        self.sandbox
            .git(&self.repo, &["merge", "--squash", "--quiet", branch])?;
        self.sandbox
            .git(&self.repo, &["commit", "--quiet", "-m", "squash"])?;
        Ok(path)
    }

    /// `refs/heads/<branch>`'s commit, or `None` when the branch is gone.
    fn tip(&self, branch: &str) -> Result<Option<String>> {
        let output = self.sandbox.git_output(
            &self.repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )?;
        Ok(output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
    }

    /// `main` pushed to a bare `origin.git`, each of `branches` pushed there with its upstream
    /// from its worktree, then `origin`'s URL pointed at the fixture's GitHub repository — the
    /// `gh` lane resolves it, nothing is contacted (the stand-in `gh` answers).
    fn github_origin(&self, branches: &[&str]) -> Result<PathBuf> {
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
        Ok(bare)
    }

    /// Whether `refs/heads/<branch>` is in the bare `origin` at `bare`.
    fn on_remote(&self, bare: &Path, branch: &str) -> Result<bool> {
        let output = self.sandbox.git_output(
            bare,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )?;
        Ok(output.status.success())
    }
}

/// The GitHub repository the PR journey's `origin` names.
const OWNER: &str = "fixture-owner";
const NAME: &str = "j42";

/// A commit id GitHub might name that is no commit of the sandbox.
const OTHER_OID: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

/// How long the `gh` lane may take to answer every drawn branch (the main checkout and two
/// linked worktrees): one resolve step each, at least [`GH_CALL_GAP_MILLIS`] apart, then its call;
/// this waits three times that, on the screen's state.
fn lane_deadline() -> Duration {
    Duration::from_millis(5_u64.saturating_mul(GH_CALL_GAP_MILLIS).saturating_mul(3))
}

/// One merged pull request from `branch` in `{OWNER}/{NAME}`, its head at `head_oid`.
fn merged_pr(number: u64, branch: &str, head_oid: &str) -> Value {
    let name_with_owner = format!("{OWNER}/{NAME}");
    json!({
        "number": number,
        "state": "MERGED",
        "isDraft": false,
        "url": format!("https://github.com/{name_with_owner}/pull/{number}"),
        "createdAt": "2026-10-01T10:00:00Z",
        "mergedAt": "2026-10-02T10:00:00Z",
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
            "oid": head_oid,
            "statusCheckRollup": {
                "state": "SUCCESS",
                "contexts": {
                    "totalCount": 1,
                    "checkRunCount": 1,
                    "checkRunCountsByState": [{"state": "SUCCESS", "count": 1}],
                    "statusContextCount": 0,
                    "statusContextCountsByState": [],
                }
            }
        }}]},
    })
}

/// gh's answer for any `{OWNER}/{NAME}` call: every alias `b0`…`b7` the same connection holding
/// `prs` — the lane matches each branch's PR by its `headRefName` and head repository.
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

/// Whether the worktree row `ψ <short>` draws its three cells full — a merged pull request, in
/// M's spaced form.
fn merged_cells(screen: &str, short: &str) -> bool {
    worktree_row(screen, &format!("ψ {short}")).is_some_and(|row| row.contains("■ ■ ■"))
}

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// Whether `state.json` records `session` Buried, read through the real store.
fn buried(harness: &Harness, session: &str) -> Result<bool> {
    let store =
        agentlemancer_store::Store::open(harness.data_dir()).context("opening the store")?;
    let tracking = store.load().context("loading state.json")?;
    Ok(tracking.is_buried(&claude(session)))
}

/// The `d` dialog's question for the worktree `j42-<branch>` (D1).
fn question(branch: &str) -> String {
    format!("Delete the worktree \"j42-{branch}\"? Yes / No")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_d_offers_a_merged_branch_pre_checked_keeps_an_unmerged_one_and_u_undoes_nothing_after()
-> Result<()> {
    // A8 (the dialog, its branch line, its open-pane line, `space`, Yes, default No) and A9 (after
    // a removal `u` undoes nothing older); L19, L20, L21, L22.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42"))?;
    let shipped = project.landed("shipped")?;
    let wip = project.unmerged("wip")?;
    let shipped_tip = project.tip("shipped")?;

    // A Dead Card in the main checkout, Buried below so the undo slot holds something older.
    harness.write_transcript_in("j42-spare", "the spare dead agent", &project.repo)?;
    harness.track(&["j42-spare"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    // An open pane in `shipped`, its tab titled as `gentle summon` would title it.
    let pane = harness.spawn_pane(Placement::NewTab, &shipped, &["/bin/sh"])?;
    harness.cli(&["set-tab-title", "--pane-id", &pane.to_string(), "ψ shipped"])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows and the spare Card", |screen| {
        screen.contains("ψ shipped")
            && screen.contains("ψ wip")
            && screen.contains("the spare dead agent")
    })?;

    // A9's older Bury.
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for_text(sidebar, "the Bury's undo offer", |screen| {
        screen.contains("u to undo")
    })?;

    // An unmerged branch: kept, no checkbox; `enter` answers the default, No.
    harness.select_worktree_row(sidebar, "ψ wip")?;
    harness.send(sidebar, "d")?;
    let dialog = harness.wait_for_text(sidebar, "the dialog for wip", |screen| {
        screen.contains(&question("wip"))
    })?;
    if !dialog.contains("branch wip is kept (not proven merged)") || dialog.contains("[x]") {
        bail!(
            "an unmerged branch must read `branch wip is kept (not proven merged)`, unboxed:\n{dialog}"
        );
    }
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the wip dialog to close", |screen| {
        !screen.contains(&question("wip"))
    })?;
    if !wip.is_dir() || project.tip("wip")?.is_none() {
        bail!("the default answer must remove nothing");
    }

    // A landed branch: pre-checked, named with its evidence; the open pane named by its tab.
    harness.select_worktree_row(sidebar, "ψ shipped")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the dialog for shipped", |screen| {
        screen.contains(&question("shipped"))
            && screen.contains("[x] also delete branch shipped (merged: landed on main)")
            && screen.contains("1 open pane stays: tab ψ shipped")
    })?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "space to uncheck the branch", |screen| {
        screen.contains("[ ] also delete branch shipped (merged: landed on main)")
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for("the shipped worktree's folder to be gone", |_| {
        Ok((!shipped.exists()).then_some(()))
    })?;
    if project.tip("shipped")? != shipped_tip {
        bail!("an unchecked branch must be kept, unmoved");
    }
    harness
        .pane(pane)
        .context("the open pane in the removed worktree stays open (L22)")?;

    // A9: the removal left nothing older for `u`.
    harness.send(sidebar, "u")?;
    harness.wait_for_text(sidebar, "u to undo nothing", |screen| {
        screen.contains("nothing to undo")
    })?;
    if !buried(&harness, "j42-spare")? {
        bail!("the Bury made before the removal must stay");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_d_deletes_a_branch_its_pr_merged_at_its_tip_and_keeps_one_merged_at_another_head()
-> Result<()> {
    // A4 and A8 through the cockpit (review round 2, F-6): L8 (`gh` reporting the PR merged at
    // the branch's own head proves it; at another head it proves nothing), L9/L10 (only the local
    // branch is deleted), L19 (the evidence named, pre-checked; the lane's
    // answer is `d`'s PR fact). Neither branch landed on `main`: the PR is the only proof.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-pr"))?;
    let proven = project.unmerged("proven")?;
    let elsewhere = project.unmerged("elsewhere")?;
    let bare = project.github_origin(&["proven", "elsewhere"])?;
    let Some(proven_tip) = project.tip("proven")? else {
        bail!("proven must have a tip");
    };
    let elsewhere_tip = project.tip("elsewhere")?;
    harness.gh().set_answer(
        &pr_answer(&[
            merged_pr(12, "proven", &proven_tip),
            merged_pr(13, "elsewhere", OTHER_OID),
        ]),
        "",
        0,
    )?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text_within(
        sidebar,
        "both worktree rows drawing the stand-in's merged PRs",
        lane_deadline(),
        |screen| merged_cells(screen, "proven") && merged_cells(screen, "elsewhere"),
    )?;

    // Merged at the branch's own tip: pre-checked, the PR named; Yes deletes the local branch.
    harness.select_worktree_row(sidebar, "ψ proven")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(
        sidebar,
        "the dialog for proven, the PR as evidence",
        |screen| {
            screen.contains(&question("proven"))
                && screen.contains("[x] also delete branch proven (merged: PR #12)")
        },
    )?;
    harness.send(sidebar, "y")?;
    harness.wait_for("the proven worktree and its local branch gone", |_| {
        Ok((!proven.exists() && project.tip("proven")?.is_none()).then_some(()))
    })?;
    if !project.on_remote(&bare, "proven")? {
        bail!("only the local branch is ever deleted: origin's proven must stay (L9, L10)");
    }

    // Merged at another head: not proven, no checkbox; Yes removes the worktree, keeps the branch.
    harness.select_worktree_row(sidebar, "ψ elsewhere")?;
    harness.send(sidebar, "d")?;
    let dialog = harness.wait_for_text(sidebar, "the dialog for elsewhere", |screen| {
        screen.contains(&question("elsewhere"))
    })?;
    if !dialog.contains("branch elsewhere is kept (not proven merged)") || dialog.contains("[x]") {
        bail!(
            "a PR merged at another head proves nothing: `branch elsewhere is kept (not proven merged)`, unboxed:\n{dialog}"
        );
    }
    harness.send(sidebar, "y")?;
    harness.wait_for("the elsewhere worktree's folder to be gone", |_| {
        Ok((!elsewhere.exists()).then_some(()))
    })?;
    if project.tip("elsewhere")? != elsewhere_tip {
        bail!("a branch not proven merged must be kept, unmoved");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_a_living_agent_refuses_d_and_ag_worktree_remove() -> Result<()> {
    // A5; L21 ("an agent is still working in it — Slay it first", naming it), L23 (the CLI runs
    // the same refusal).
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-busy"))?;
    let busy = project.add("busy")?;
    let agent = harness.start_fixture_in(Placement::NewTab, "j42-busy", &busy)?;
    harness.send_line(agent, "prompt the busy agent")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the live agent under its worktree", |screen| {
        screen.contains("ψ busy") && screen.contains("the busy agent")
    })?;
    harness.select_worktree_row(sidebar, "ψ busy")?;
    harness.send(sidebar, "d")?;
    let screen = harness.wait_for_text(sidebar, "the refusal", |screen| {
        screen.contains(agentlemancer_e2e::per_words(
            "Slay it first",
            "Quit it first",
        ))
    })?;
    if screen.contains(&question("busy")) {
        bail!("a living agent must refuse before any dialog:\n{screen}");
    }

    let output = harness.run_agentlemancer_output(&["worktree", "remove", &text(&busy)])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(1)
        || !stderr.contains(agentlemancer_e2e::per_words(
            "an agent is still working in it — Slay it first",
            "an agent is still working in it — Quit it first",
        ))
        || !stderr.contains("the busy agent")
    {
        bail!("`gentle worktree remove` must refuse naming the agent: {output:?}");
    }
    if !busy.is_dir() || project.tip("busy")?.is_none() {
        bail!("a refusal must write nothing");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_dead_cards_are_buried_by_the_cli_and_by_d_and_stay_in_the_finder() -> Result<()> {
    // A6; L21 (Dead Raised Cards in it are Buried with it; they stay in the Finder).
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-dead"))?;
    let alpha = project.add("alpha")?;
    let beta = project.add("beta")?;
    harness.write_transcript_in("j42-alpha", "alpha dead agent", &alpha)?;
    harness.write_transcript_in("j42-beta", "beta dead agent", &beta)?;
    harness.track(&["j42-alpha", "j42-beta"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both Dead Cards", |screen| {
        screen.contains("alpha dead agent") && screen.contains("beta dead agent")
    })?;

    // The CLI.
    let output = harness.run_agentlemancer_output(&["worktree", "remove", &text(&alpha)])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(0)
        || !stderr.contains(agentlemancer_e2e::per_words(
            "Buried 1 Dead Card",
            "hid 1 dead row",
        ))
    {
        bail!(
            "`gentle worktree remove` must remove the worktree and Bury its Dead Card: {output:?}"
        );
    }
    if alpha.exists() || !buried(&harness, "j42-alpha")? {
        bail!("the worktree must be gone and its Card Buried");
    }

    // The key.
    harness.wait_for_text(sidebar, "the CLI's Bury reloaded", |screen| {
        !screen.contains("alpha dead agent") && screen.contains("ψ beta")
    })?;
    harness.select_worktree_row(sidebar, "ψ beta")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the dialog naming the Dead Card", |screen| {
        screen.contains(&question("beta"))
            && screen.contains(agentlemancer_e2e::per_words(
                "1 Dead Card in it is Buried with it",
                "1 dead row in it is hidden with it",
            ))
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for("the beta worktree gone and its Card Buried", |h| {
        Ok((!beta.exists() && buried(h, "j42-beta")?).then_some(()))
    })?;

    // Both stay findable.
    harness.send(sidebar, "f")?;
    harness.send(sidebar, "dead agent")?;
    harness.wait_for_text(sidebar, "the Finder listing both Buried Cards", |screen| {
        screen.contains("alpha dead agent") && screen.contains("beta dead agent")
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_a_tip_moved_after_the_dialog_opened_keeps_the_branch_and_says_why() -> Result<()> {
    // A7; L8 (the proof is about the tip; the facts are fresh at Yes), B4.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-moved"))?;
    let moved = project.landed("moved")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ moved")
    })?;
    harness.select_worktree_row(sidebar, "ψ moved")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the pre-checked dialog", |screen| {
        screen.contains("[x] also delete branch moved (merged: landed on main)")
    })?;

    // The tip moves while the operator reads: an empty commit, the worktree still clean.
    project.sandbox.git(
        &moved,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "after the dialog",
        ],
    )?;
    let new_tip = project.tip("moved")?;

    harness.send(sidebar, "y")?;
    harness.wait_for("the worktree's folder to be gone", |_| {
        Ok((!moved.exists()).then_some(()))
    })?;
    if project.tip("moved")? != new_tip || new_tip.is_none() {
        bail!("a branch whose tip moved after the dialog opened must be kept at its new tip");
    }
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "the notice saying why", |screen| {
        screen.contains("its tip moved from")
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_a_buried_running_agent_refuses_d_and_ag_worktree_remove() -> Result<()> {
    // A5; L21 ("a living agent refuses the removal" — a Buried one too), ADR-0043 gate 6's
    // second arm, R2u. ADR-0011's Bury stands: the refusal Raises nothing. The Bury
    // of a running agent's Card empties the worktree of Cards, and ADR-0020's offer must not be
    // made over the running agent either.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-ghost"))?;
    let ghost = project.add("ghost")?;
    let agent = harness.start_fixture_in(Placement::NewTab, "j42-ghost", &ghost)?;
    harness.send_line(agent, "prompt the ghost agent")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the live agent under its worktree", |screen| {
        screen.contains("ψ ghost") && screen.contains("the ghost agent")
    })?;
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for("the live agent's Card Buried", |h| {
        Ok(buried(h, "j42-ghost")?.then_some(()))
    })?;
    let screen = harness.wait_for_text(sidebar, "the Bury's line", |screen| {
        screen.contains("u to undo")
    })?;
    if screen.contains(&question("ghost")) {
        bail!("no removal may be offered while the Buried agent still runs in it:\n{screen}");
    }
    // The Bury's own flash (`buried "the ghost agent" · u to undo`, ADR-0020 D17e) names the
    // title until the next key, so the Card's absence is read off every other line.
    harness.wait_for_text(sidebar, "its Card gone, its worktree row kept", |screen| {
        screen
            .lines()
            .filter(|line| !line.contains("buried") && !line.contains("u to undo"))
            .all(|line| !line.contains("the ghost agent"))
            && screen.contains("ψ ghost")
    })?;
    harness
        .pane(agent)
        .context("the Buried agent's pane is still open")?;
    let tip = project.tip("ghost")?;

    harness.select_worktree_row(sidebar, "ψ ghost")?;
    harness.send(sidebar, "d")?;
    let screen = harness.wait_for_text(sidebar, "the refusal", |screen| {
        screen.contains(agentlemancer_e2e::per_words(
            "Slay it first",
            "Quit it first",
        ))
    })?;
    if screen.contains(&question("ghost")) {
        bail!("a Buried living agent must refuse before any dialog:\n{screen}");
    }

    let output = harness.run_agentlemancer_output(&["worktree", "remove", &text(&ghost)])?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(1)
        || !stderr.contains(agentlemancer_e2e::per_words(
            "an agent is still working in it — Slay it first",
            "an agent is still working in it — Quit it first",
        ))
        || !stderr.contains("the ghost agent")
        || !stderr.contains(agentlemancer_e2e::per_words("Buried", "hidden"))
        || !stderr.contains("still running")
    {
        bail!("`gentle worktree remove` must refuse naming the Buried running agent: {output:?}");
    }
    if !ghost.is_dir() || project.tip("ghost")? != tip || tip.is_none() {
        bail!("a refusal must write nothing to the repository");
    }
    if !buried(&harness, "j42-ghost")? {
        bail!("the refusal must leave the Bury as the operator made it");
    }
    Ok(())
}

/// Collapses every run of whitespace — newlines included — so a notice's words are matched
/// whatever column the overlay wrapped them at (`git_archive.rs`'s own `unwrapped`).
fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_the_offers_removal_reads_git_back_and_leaves_nothing_for_u() -> Result<()> {
    // ADR-0020's offer is a removal (review round 2, D6/D7): L21 — no `u` undo for
    // the removal, on every attempt that reached the write — and the outcome rule — an error is
    // read back and reported as the world shows it. A Dead Card in a dirty worktree is Buried;
    // the offer's Yes meets git's refusal.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-offer"))?;
    let messy = project.add("messy")?;
    std::fs::write(messy.join("scratch.txt"), "untracked\n").context("dirtying the worktree")?;
    harness.write_transcript_in("j42-messy", "messy dead agent", &messy)?;
    harness.track(&["j42-messy"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the Dead Card under its worktree", |screen| {
        screen.contains("ψ messy") && screen.contains("messy dead agent")
    })?;
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for_text(sidebar, "ADR-0020's offer after the Bury", |screen| {
        screen.contains(&question("messy"))
    })?;
    if !buried(&harness, "j42-messy")? {
        bail!("the Bury must be saved before the offer is answered");
    }

    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the offer to close", |screen| {
        !screen.contains(&question("messy"))
    })?;
    harness.send(sidebar, "!")?;
    harness.wait_for_text(sidebar, "the read-back in the notices", |screen| {
        let words = unwrapped(screen);
        words.contains("git did not remove the worktree") && words.contains("it is still there")
    })?;
    harness.send(sidebar, "\x1b")?;

    harness.send(sidebar, "u")?;
    harness.wait_for_text(
        sidebar,
        "u to undo nothing after the offer's removal",
        |screen| screen.contains("nothing to undo"),
    )?;
    if !buried(&harness, "j42-messy")? {
        bail!("the Bury before the offer must stay: no undo across a removal (L21)");
    }
    if !messy.join("scratch.txt").is_file() || project.tip("messy")?.is_none() {
        bail!("git's refusal must leave the worktree and its branch as they were");
    }
    Ok(())
}

/// Restores the data dir's mode when the save-error journey ends, however it ends, so the
/// harness's temp root can be cleaned up.
struct ModeGuard(PathBuf);

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_a_bury_whose_save_reports_an_error_says_what_state_json_shows() -> Result<()> {
    // A10 (the outcome rule for the `state.json` write), Y3: with the
    // data dir at mode 0300 the save's temp file and rename succeed, but opening the directory to
    // fsync it fails — `Store::save` returns an error with the Bury already in `state.json`. The
    // report must say what the file shows, not what the error suggests.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-save"))?;
    let gamma = project.add("gamma")?;
    harness.write_transcript_in("j42-gamma", "gamma dead agent", &gamma)?;
    harness.track(&["j42-gamma"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    // A pane with a tty, so the headless tick's process table answers and the Card reads Dead.
    harness.spawn_pane(Placement::NewTab, &project.repo, &["/bin/sh"])?;
    if buried(&harness, "j42-gamma")? {
        bail!("the fixture's Card must start Raised");
    }

    let data_dir = harness.data_dir().clone();
    std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o300))
        .context("making the data dir write-and-search only")?;
    let guard = ModeGuard(data_dir.clone());
    if std::fs::File::open(&data_dir).is_ok() {
        bail!(
            "the data dir must refuse to be opened at mode 0300 (is the journey running as root?)"
        );
    }
    let output = harness.run_agentlemancer_output(&["worktree", "remove", &text(&gamma)])?;
    drop(guard);

    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.code() != Some(1)
        || !stderr.contains("removed the worktree")
        || !stderr.contains("is in state.json, but saving it reported an error")
    {
        bail!("the save error must be reported as what state.json shows: {output:?}");
    }
    if stderr.contains("state.json is unchanged") || stderr.contains("still shows them Raised") {
        bail!("a Bury that is in state.json must never be reported as unsaved: {output:?}");
    }
    if gamma.exists() || !buried(&harness, "j42-gamma")? {
        bail!("the worktree must be gone and its Card Buried in state.json");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j42_a_worktree_with_another_inside_it_is_refused_by_d_and_makes_no_offer() -> Result<()> {
    // A5, A6; review round 1 F-1/F-4, ADR-0043's scope gates, R13: `git worktree remove`
    // deletes ignored content, and a linked worktree under an ignored folder of the parent is
    // ignored content to the parent's git. `d` and ADR-0020's offer run the one scope function:
    // `d` refuses before any dialog, and a Bury that empties the parent of Cards offers nothing.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j42-nest"))?;
    let parent = project.add("parent")?;
    project
        .sandbox
        .commit_file(&parent, ".gitignore", "j42-child/\n", "ignore the child")?;
    // `j42-child`, so both rows share the `j42-` prefix and read `ψ parent` and `ψ child`.
    let child = parent.join("j42-child");
    project.sandbox.git(
        &project.repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "child",
            &text(&child),
            "main",
        ],
    )?;
    let work = child.join("uncommitted-agent-work");
    std::fs::write(&work, "precious\n").context("writing the child's uncommitted work")?;
    harness.write_transcript_in("j42-parent", "parent dead agent", &parent)?;
    harness.track(&["j42-parent"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let parent_tip = project.tip("parent")?;
    let child_tip = project.tip("child")?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the parent's row and its Dead Card", |screen| {
        screen.contains("ψ parent") && screen.contains("parent dead agent")
    })?;

    // The key.
    harness.select_worktree_row(sidebar, "ψ parent")?;
    harness.send(sidebar, "d")?;
    // TW-1 (operator, 2026-10-22): R13 shows its full form whenever it fits the footer
    // (ADR-0007), its compact form only where the path does not fit; either is the refusal.
    let screen = harness.wait_for_text(sidebar, "the scope refusal", |screen| {
        let text = unwrapped(screen);
        text.contains("another worktree is inside it")
            || (text.contains("j42-child is inside it") && text.contains("nothing was removed"))
    })?;
    if screen.contains(&question("parent")) {
        bail!("a worktree with another inside it must refuse before any dialog:\n{screen}");
    }

    // ADR-0020's offer: the Bury empties the parent of Cards, and no removal may be offered.
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for("the Dead Card Buried", |h| {
        Ok(buried(h, "j42-parent")?.then_some(()))
    })?;
    let screen = harness.wait_for_text(sidebar, "the Bury's line", |screen| {
        screen.contains("u to undo")
    })?;
    if screen.contains(&question("parent")) {
        bail!("no removal may be offered over a worktree with another inside it:\n{screen}");
    }

    if !parent.is_dir() || std::fs::read_to_string(&work).ok().as_deref() != Some("precious\n") {
        bail!("both worktrees and the child's uncommitted work must be as they were");
    }
    if project.tip("parent")? != parent_tip
        || project.tip("child")? != child_tip
        || parent_tip.is_none()
        || child_tip.is_none()
    {
        bail!("a refusal must write nothing to either branch");
    }
    Ok(())
}
