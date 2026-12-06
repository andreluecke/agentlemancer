//! **J44 — sweep a project's worktrees** (Arc 19 slice 4, `ADR-0045`;
//! A1–A4, A6, A10; rulings L5, L8, L19,
//! L20, L21, L22, L24).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide (M at the list's cap), over
//! one repository `j44` whose linked worktrees are `j44-<branch>` (short name `<branch>`, the
//! shared `j44-` prefix removed). Through the real sidebar:
//! - `R` on the project's header puts its worktree rows into sweep in the list itself: a
//!   squash-landed worktree is pre-checked; a closed-unmerged PR's (the stand-in `gh`), a gone
//!   upstream's and a commit-less worktree's are unchecked, each saying why; the main checkout, a
//!   living agent's and a dirty worktree have no box, each saying why (A1);
//! - `space` and a click toggle a box, `space` on a row with no box changes nothing, and `esc`
//!   leaves the sweep with nothing written (A2);
//! - `enter` asks one Yes/No naming the count and the branches that go; `n` writes nothing (A3);
//! - `y` removes every checked worktree one at a time as `d` would — the proven branch deleted,
//!   the unproven kept, the Dead Raised Card Buried, the open pane left open — and a row git refuses
//!   at its turn (dirtied after the Yes) is reported from the re-observation while the rest go (A4);
//!   meanwhile, with git's removal of the first row held by a PATH shim, the cockpit answers keys
//!   (A6).
//!
//! The repository is built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox; agentlemancer's own children run with the harness's sealed one.
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_core::github::GH_CALL_GAP_MILLIS;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, bail, ensure};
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

/// M at the list's cap (A10).
const COLS: u16 = 92;

/// The GitHub repository the PR journey's `origin` names.
const OWNER: &str = "fixture-owner";
const NAME: &str = "j44";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A screen as one line, every run of whitespace one space: a sentence an overlay wraps reads
/// whole.
fn flat(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The repository `j44` on `main` (one commit), under `root`.
struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Project {
    fn new(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("j44");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self { sandbox, repo })
    }

    /// The linked worktree `j44-<branch>`.
    fn worktree(&self, branch: &str) -> PathBuf {
        self.sandbox.root().join(format!("j44-{branch}"))
    }

    /// Adds `j44-<branch>` on a new branch from `main`: no commits of its own.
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

    /// Adds `j44-<branch>` with one own commit that never landed.
    fn unmerged(&self, branch: &str) -> Result<PathBuf> {
        let path = self.add(branch)?;
        self.sandbox
            .commit_file(&path, &format!("{branch}.txt"), "work\n", "the work")?;
        Ok(path)
    }

    /// Adds `j44-<branch>` with one own commit, squash-merged into `main` (landed blobs).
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

    /// `main` pushed to a bare `origin.git`, each of `branches` pushed there with its upstream from
    /// its worktree, then `origin`'s URL pointed at the fixture's GitHub repository — the `gh` lane
    /// resolves it, nothing is contacted (the stand-in `gh` answers).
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

    /// What `esc` and `No` must leave untouched: the listing, the branches and their tips, and the
    /// sandbox's folders.
    fn written(&self) -> Result<(String, String, Vec<PathBuf>)> {
        let listing = self
            .sandbox
            .git(&self.repo, &["worktree", "list", "--porcelain"])?;
        let heads = self.sandbox.git(
            &self.repo,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads",
            ],
        )?;
        let mut entries: Vec<PathBuf> = std::fs::read_dir(self.sandbox.root())
            .context("listing the sandbox")?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .collect();
        entries.sort();
        Ok((listing, heads, entries))
    }
}

/// One closed pull request from `branch` in `{OWNER}/{NAME}`, its head at `head_oid`, never merged.
fn closed_pr(number: u64, branch: &str, head_oid: &str) -> Value {
    let name_with_owner = format!("{OWNER}/{NAME}");
    json!({
        "number": number,
        "state": "CLOSED",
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

/// How long the `gh` lane may take to answer every drawn branch: one resolve step each, at least
/// [`GH_CALL_GAP_MILLIS`] apart, then its call; this waits three times that for eight rows.
fn lane_deadline() -> Duration {
    Duration::from_millis(8_u64.saturating_mul(GH_CALL_GAP_MILLIS).saturating_mul(3))
}

/// What a swept row draws in its box column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Checked,
    Unchecked,
    Reading,
    NoBox,
}

/// The mark of the swept worktree row labelled `label` (`ψ shipped`, `⌂ main`) on `line`: the
/// box in columns 0–2, a blank, then the label from column 4 — `None` for any other line,
/// including a row drawn as outside a sweep (its glyph at column 3).
fn mark_of(line: &str, label: &str) -> Option<Mark> {
    let (mark, rest) = [
        ("[x] ", Mark::Checked),
        ("[ ] ", Mark::Unchecked),
        ("[?] ", Mark::Reading),
        ("    ", Mark::NoBox),
    ]
    .into_iter()
    .find_map(|(prefix, mark)| line.strip_prefix(prefix).map(|rest| (mark, rest)))?;
    let after = rest.strip_prefix(label)?;
    (after.is_empty() || after.starts_with(' ')).then_some(mark)
}

/// The mark of `label`'s row on `screen`, wherever it is drawn.
fn mark(screen: &str, label: &str) -> Option<Mark> {
    screen.lines().find_map(|line| mark_of(line, label))
}

/// Whether any line of `screen` draws a sweep box.
fn any_box(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| ["[x] ", "[ ] ", "[?] "].iter().any(|b| line.starts_with(b)))
}

/// The 0-based screen row of `label`'s swept row.
fn row_index(screen: &str, label: &str) -> Result<u16> {
    let at = screen
        .lines()
        .position(|line| mark_of(line, label).is_some())
        .with_context(|| format!("{label} is drawn as a swept row:\n{screen}"))?;
    u16::try_from(at).context("a screen row fits u16")
}

/// Selects the project's header, then moves the selection down one `j` at a time until `label`'s
/// swept row is selected; answers that row's second line (its note),
/// whitespace-flattened.
fn note(harness: &Harness, sidebar: u64, label: &str) -> Result<String> {
    const MAX_ROWS: usize = 40;
    harness.select_first_crypt_header(sidebar)?;
    for _ in 0..MAX_ROWS {
        let screen = harness.sidebar(sidebar)?;
        if let Some((at, line)) = screen.selected_line()
            && mark_of(line, label).is_some()
        {
            let second = screen
                .text()
                .lines()
                .nth(at + 1)
                .with_context(|| format!("{label}'s row grows a second line"))?;
            return Ok(flat(second));
        }
        let before = screen.selected_line().map(|(at, _)| at);
        harness.send(sidebar, "j")?;
        harness.wait_for(&format!("j to move toward {label}"), |h| {
            let now = h.sidebar(sidebar)?;
            Ok((now.selected_line().map(|(at, _)| at) != before).then_some(()))
        })?;
    }
    bail!("{label}'s swept row was never selected within {MAX_ROWS} rows")
}

/// Selects the project's header and presses `R`, waiting until no row of `labels` still reads.
fn enter_sweep(harness: &Harness, sidebar: u64, labels: &[&str]) -> Result<String> {
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "R")?;
    harness.wait_for_text(sidebar, "every swept row read", |screen| {
        labels
            .iter()
            .all(|label| mark(screen, label).is_some_and(|mark| mark != Mark::Reading))
    })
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

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "Seven rows, each read in turn: one story."
)]
fn j44_r_pre_checks_only_proof_and_gives_no_box_to_what_may_not_go() -> Result<()> {
    // A1 (and A10): L24 (only proof pre-selects; PR closed unmerged and upstream gone shown
    // unchecked; main, a living agent's and a dirty worktree get no box), L5 (no commits of its
    // own is never merged), L8 (landed blobs are proof), N1–N12.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    project.landed("shipped")?;
    let closed = project.unmerged("closed")?;
    project.unmerged("pruned")?;
    project.add("fresh")?;
    let busy = project.add("busy")?;
    let dirty = project.add("dirty")?;
    std::fs::write(dirty.join("scratch.txt"), "uncommitted\n").context("dirtying dirty")?;
    project.github_origin(&["closed", "pruned"])?;
    // A fetch --prune after origin deleted `pruned`: its remote-tracking ref is gone, its
    // configured upstream stays (git reports `[gone]`).
    project.sandbox.git(
        &project.repo,
        &["update-ref", "-d", "refs/remotes/origin/pruned"],
    )?;
    let Some(closed_tip) = project.tip("closed")? else {
        bail!("closed must have a tip");
    };
    harness
        .gh()
        .set_answer(&pr_answer(&[closed_pr(13, "closed", &closed_tip)]), "", 0)?;
    let agent = harness.start_fixture_in(Placement::NewTab, "j44-busy", &busy)?;
    harness.send_line(agent, "prompt the busy agent")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    ensure!(closed.is_dir(), "the fixture holds closed's worktree");

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text_within(
        sidebar,
        "every row drawn, closed's PR read, the busy agent under its worktree",
        lane_deadline(),
        |screen| {
            ["shipped", "closed", "pruned", "fresh", "busy", "dirty"]
                .iter()
                .all(|short| screen.contains(&format!("ψ {short}")))
                && screen.contains("the busy agent")
                && screen
                    .lines()
                    .any(|line| line.contains("ψ dirty") && line.contains('✎'))
                && screen
                    .lines()
                    .any(|line| line.contains("ψ closed") && line.contains("■ □ ■"))
        },
    )?;
    let labels = [
        "⌂ main",
        "ψ shipped",
        "ψ closed",
        "ψ pruned",
        "ψ fresh",
        "ψ busy",
        "ψ dirty",
    ];
    let screen = enter_sweep(&harness, sidebar, &labels)?;
    for (label, expected) in [
        ("ψ shipped", Mark::Checked),
        ("ψ closed", Mark::Unchecked),
        ("ψ pruned", Mark::Unchecked),
        ("ψ fresh", Mark::Unchecked),
        ("⌂ main", Mark::NoBox),
        ("ψ busy", Mark::NoBox),
    ] {
        ensure!(
            mark(&screen, label) == Some(expected),
            "{label} reads {expected:?}:\n{screen}"
        );
    }
    // The dirty row's changes come from the fact lane: no box once they are read.
    harness.wait_for_text(sidebar, "the dirty row without a box", |screen| {
        mark(screen, "ψ dirty") == Some(Mark::NoBox)
    })?;

    for (label, says) in [
        (
            "⌂ main",
            agentlemancer_e2e::per_words(
                "the main checkout is never removed",
                "the main checkout is never deleted",
            ),
        ),
        (
            "ψ shipped",
            "merged: landed on main — branch shipped goes with it",
        ),
        (
            "ψ closed",
            "PR #13 is closed without merging — branch closed is kept",
        ),
        (
            "ψ pruned",
            "its upstream origin/pruned is gone (as of the last fetch) — branch pruned is kept",
        ),
        (
            "ψ fresh",
            "not proven merged: it has no commits of its own — branch fresh is kept",
        ),
        (
            "ψ busy",
            agentlemancer_e2e::per_words(
                "an agent is still working in it — Slay it first",
                "an agent is still working in it — Quit it first",
            ),
        ),
        ("ψ dirty", "it has uncommitted changes"),
    ] {
        let second = note(&harness, sidebar, label)?;
        ensure!(
            second.contains(says),
            "{label}'s second line says {says:?}: {second:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j44_space_and_a_click_toggle_and_esc_leaves_with_nothing_written() -> Result<()> {
    // A2: L24 ("click or space toggles a box; esc cancels").
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    project.unmerged("wip")?;
    let dirty = project.add("dirty")?;
    std::fs::write(dirty.join("scratch.txt"), "uncommitted\n").context("dirtying dirty")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(
        sidebar,
        "both worktree rows, dirty's changes read",
        |screen| {
            screen.contains("ψ wip")
                && screen
                    .lines()
                    .any(|line| line.contains("ψ dirty") && line.contains('✎'))
        },
    )?;
    let before = (project.written()?, harness.state_bytes()?);

    enter_sweep(&harness, sidebar, &["ψ wip"])?;
    harness.wait_for_text(sidebar, "dirty without a box", |screen| {
        mark(screen, "ψ dirty") == Some(Mark::NoBox)
            && mark(screen, "ψ wip") == Some(Mark::Unchecked)
    })?;

    note(&harness, sidebar, "ψ wip")?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "space to check wip", |screen| {
        mark(screen, "ψ wip") == Some(Mark::Checked)
    })?;
    let screen = harness.text(sidebar)?;
    let row = row_index(&screen, "ψ wip")?;
    harness.send(sidebar, &mouse_report(row, 1, ClickButton::Left, false))?;
    harness.wait_for_text(sidebar, "a click to uncheck wip", |screen| {
        mark(screen, "ψ wip") == Some(Mark::Unchecked)
    })?;

    note(&harness, sidebar, "ψ dirty")?;
    harness.send(sidebar, " ")?;
    // Its note, said in full as the key's answer, and no box.
    let screen = harness.wait_for_text(sidebar, "space on dirty answered", |screen| {
        flat(screen).contains("Sweep: it has uncommitted changes")
    })?;
    ensure!(
        mark(&screen, "ψ dirty") == Some(Mark::NoBox),
        "space on a row with no box changes nothing:\n{screen}"
    );

    harness.send(sidebar, "\x1b")?;
    let screen = harness.wait_for_text(sidebar, "esc to leave the sweep", |screen| {
        !any_box(screen) && screen.contains("ψ wip")
    })?;
    ensure!(!any_box(&screen), "no box after esc:\n{screen}");
    ensure!(
        (project.written()?, harness.state_bytes()?) == before,
        "the sweep and its esc wrote nothing: no worktree, branch, folder or state.json changed"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j44_r_on_a_folded_header_sweeps_without_changing_the_fold() -> Result<()> {
    // A2/A3 on a FOLDED header (L20: R on a project
    // header sweeps it): the rows are drawn for the sweep only, no fold is written, `No` and `esc`
    // write nothing and `esc` folds the project again.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    project.landed("shipped")?;
    project.unmerged("wip")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ shipped") && screen.contains("ψ wip")
    })?;

    // Fold the header: its rows go and the fold is persisted — the baseline the sweep must keep.
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "the folded header without its rows", |screen| {
        !screen.contains("ψ shipped") && !screen.contains("ψ wip")
    })?;
    let before = (project.written()?, harness.state_bytes()?);

    harness.send(sidebar, "R")?;
    let screen = harness.wait_for_text(
        sidebar,
        "the folded project's rows, read, for the sweep",
        |screen| {
            mark(screen, "ψ shipped") == Some(Mark::Checked)
                && mark(screen, "ψ wip") == Some(Mark::Unchecked)
        },
    )?;
    ensure!(
        !flat(&screen).contains("folded"),
        "R does not refuse a folded header:\n{screen}"
    );
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the sweep's question", |screen| {
        flat(screen).contains("Delete 1 worktree of \"j44\"? Yes / No")
    })?;
    harness.send(sidebar, "n")?;
    harness.wait_for_text(sidebar, "No back in the sweep", |screen| {
        mark(screen, "ψ shipped") == Some(Mark::Checked)
    })?;
    ensure!(
        (project.written()?, harness.state_bytes()?) == before,
        "No wrote nothing"
    );
    harness.send(sidebar, "\x1b")?;
    let screen = harness.wait_for_text(sidebar, "esc folds the project again", |screen| {
        !any_box(screen) && !screen.contains("ψ shipped") && !screen.contains("ψ wip")
    })?;
    ensure!(
        (project.written()?, harness.state_bytes()?) == before,
        "esc wrote nothing and moved no fold: state.json and the worktrees are as the fold left them:\n{screen}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j44_a_clean_sweep_keeps_its_per_row_report_under_the_notices() -> Result<()> {
    // A4 (the outcome rule, L22): a sweep every row of which is clean
    // raises no notice, yet its per-row report is kept and `!` opens it — each row's own lines.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    let alpha = project.landed("alpha")?;
    let beta = project.landed("beta")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ alpha") && screen.contains("ψ beta")
    })?;
    let screen = enter_sweep(&harness, sidebar, &["ψ alpha", "ψ beta"])?;
    ensure!(
        mark(&screen, "ψ alpha") == Some(Mark::Checked)
            && mark(&screen, "ψ beta") == Some(Mark::Checked),
        "both landed rows are pre-checked:\n{screen}"
    );
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the sweep's question", |screen| {
        flat(screen).contains("Delete 2 worktrees of \"j44\"? Yes / No")
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the clean sweep's footer", |screen| {
        flat(screen).contains(agentlemancer_e2e::per_words(
            "swept j44: 2 of 2 worktrees removed — ! for details",
            "swept j44: 2 of 2 worktrees deleted — ! for details",
        ))
    })?;
    ensure!(
        !alpha.exists()
            && !beta.exists()
            && project.tip("alpha")?.is_none()
            && project.tip("beta")?.is_none(),
        "both worktrees and both proven branches are gone"
    );

    harness.send(sidebar, "!")?;
    let top = harness.wait_for_text(sidebar, "the notices list's last sweep", |screen| {
        flat(screen).contains("last sweep")
    })?;
    // The rows run newest first (beta, alpha); End reaches the last row's branch line even where
    // the list is taller than the pane.
    harness.send(sidebar, "\x1b[F")?;
    let bottom = harness.wait_for_text(sidebar, "the last row's lines", |screen| {
        flat(screen).contains("deleted branch alpha")
    })?;
    let report = format!("{} {}", flat(&top), flat(&bottom));
    for says in [
        "j44-beta",
        "j44-alpha",
        "removed the worktree",
        "deleted branch beta",
        "deleted branch alpha",
    ] {
        ensure!(
            report.contains(says),
            "the clean sweep's report says {says:?}: {report}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j44_enter_asks_once_naming_the_count_and_the_branches_and_no_writes_nothing() -> Result<()> {
    // A3: L24 ("enter asks one Yes/No confirmation"), L19 per row (the branch that would go is
    // named), Q1–Q2.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    project.landed("shipped")?;
    project.unmerged("wip")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ shipped") && screen.contains("ψ wip")
    })?;
    let before = (project.written()?, harness.state_bytes()?);

    let screen = enter_sweep(&harness, sidebar, &["ψ shipped", "ψ wip"])?;
    ensure!(
        mark(&screen, "ψ shipped") == Some(Mark::Checked)
            && mark(&screen, "ψ wip") == Some(Mark::Unchecked),
        "shipped pre-checked, wip not:\n{screen}"
    );
    harness.send(sidebar, "\r")?;
    let dialog = harness.wait_for_text(sidebar, "the sweep's one question", |screen| {
        flat(screen).contains("Delete 1 worktree of \"j44\"? Yes / No")
    })?;
    let dialog = flat(&dialog);
    ensure!(
        dialog.contains("branches that go: shipped") && !dialog.contains("wip"),
        "the question names the branch that goes and nothing unchecked: {dialog}"
    );

    harness.send(sidebar, "n")?;
    let screen = harness.wait_for_text(sidebar, "No to close the question", |screen| {
        !flat(screen).contains("Yes / No")
    })?;
    ensure!(
        mark(&screen, "ψ shipped") == Some(Mark::Checked),
        "No returns to the sweep, its boxes as they were:\n{screen}"
    );
    ensure!(
        (project.written()?, harness.state_bytes()?) == before,
        "No wrote nothing"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc to leave the sweep", |screen| !any_box(screen))?;
    Ok(())
}

/// Writes `state.json` with `tracked` Raised and `buried` Buried (a person's burial, not an
/// adoption), pinned in one group like `Harness::track`. A Session buried here and started
/// afterwards is alive with no Card: an un-Carded agent (`ADR-0043`).
fn track_and_bury(harness: &Harness, tracked: &[&str], buried: &[&str]) -> Result<()> {
    let group = CryptId::new(harness.work_dir());
    let cards: Vec<CardId> = tracked.iter().map(|session| claude(session)).collect();
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: cards.iter().cloned().collect(),
        buried: buried.iter().map(|session| claude(session)).collect(),
        adopted: std::collections::BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: vec![group.clone()],
        collapsed: std::collections::BTreeSet::new(),
        card_order: std::collections::BTreeMap::from([(group, cards)]),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    agentlemancer_store::Store::open(harness.data_dir())
        .context("opening the store")?
        .save(&tracking)
        .context("saving state.json")
}

/// The PATH shim of the A4/A6 journey: real `git` for every call but `git -C <root> worktree
/// remove <…/j44-alpha>`, which first touches `held` and then waits until `release` exists.
fn write_hold_shim(dir: &Path, held: &Path, release: &Path) -> Result<()> {
    let git = dir.join("git");
    agentlemancer_testkit::write_executable(
        &git,
        &format!(
            "#!/bin/sh\n\
             if [ \"$1\" = -C ] && [ \"$3\" = worktree ] && [ \"$4\" = remove ]; then\n\
             \x20 case \"$5\" in */j44-alpha)\n\
             \x20   : > '{}'\n\
             \x20   while [ ! -e '{}' ]; do sleep 0.02; done;;\n\
             \x20 esac\n\
             fi\n\
             PATH=/usr/bin:/bin:/usr/sbin:/sbin\n\
             exec git \"$@\"\n",
            text(held).replace('\'', r"'\''"),
            text(release).replace('\'', r"'\''"),
        ),
    )
    .with_context(|| format!("writing {}", git.display()))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "One sweep, its question, its run and its report: one story."
)]
fn j44_yes_removes_each_checked_row_as_d_would_reports_each_and_answers_keys_meanwhile()
-> Result<()> {
    // A4 and A6 (and A10): L8/L19 per row (only a proven, checked branch is deleted), L21 (the
    // Dead Raised Card Buried with its worktree; no `u`), L22 (the open pane stays open), the
    // outcome rule (a row git refuses is reported as the re-observation found it, and the rest
    // go), ADR-0024 (the cockpit answers keys while git works), Q1–Q5, P1, S1.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shim")?;
    let Some(harness) =
        Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(COLS), shims.path())?
    else {
        return Ok(());
    };
    let witness = tempfile::TempDir::new().context("a temp dir for the shim's files")?;
    let held = witness.path().join("held");
    let release = witness.path().join("release");
    write_hold_shim(shims.path(), &held, &release)?;

    let project = Project::new(&harness.work_dir().with_file_name("j44"))?;
    // Created oldest first, so `alpha` — the newest — is the FIRST row (`chamber_order`). The row
    // git refuses is that first row: a sweep that stopped at its first refusal would leave beta
    // and gamma standing, so their removal proves the sweep goes on (A4). `delta`, a
    // proven row between them, is refused at ITS turn by a living un-Carded agent that appears
    // after the Yes (L21, ADR-0043 gate 6): a Session Buried before it ever ran.
    let gamma = project.landed("gamma")?;
    let delta = project.landed("delta")?;
    let beta = project.unmerged("beta")?;
    let alpha = project.landed("alpha")?;
    let beta_tip = project.tip("beta")?;
    let alpha_tip = project.tip("alpha")?;
    harness.write_transcript_in("j44-dead", "the dead agent in gamma", &gamma)?;
    track_and_bury(&harness, &["j44-dead"], &["j44-late"])?;
    let delta_tip = project.tip("delta")?;
    let pane = harness.spawn_pane(Placement::NewTab, &beta, &["/bin/sh"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "four worktree rows and the Dead Card", |screen| {
        screen.contains("ψ alpha")
            && screen.contains("ψ beta")
            && screen.contains("ψ delta")
            && screen.contains("ψ gamma")
            && screen.contains("the dead agent in gamma")
    })?;
    let screen = enter_sweep(
        &harness,
        sidebar,
        &["ψ alpha", "ψ beta", "ψ delta", "ψ gamma"],
    )?;
    ensure!(
        mark(&screen, "ψ alpha") == Some(Mark::Checked)
            && mark(&screen, "ψ delta") == Some(Mark::Checked)
            && mark(&screen, "ψ gamma") == Some(Mark::Checked)
            && mark(&screen, "ψ beta") == Some(Mark::Unchecked),
        "alpha, delta and gamma pre-checked, beta not:\n{screen}"
    );
    note(&harness, sidebar, "ψ beta")?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "space to check beta", |screen| {
        mark(screen, "ψ beta") == Some(Mark::Checked)
    })?;

    harness.send(sidebar, "\r")?;
    let dialog = harness.wait_for_text(sidebar, "the sweep's one question", |screen| {
        flat(screen).contains("Delete 4 worktrees of \"j44\"? Yes / No")
    })?;
    let dialog = flat(&dialog);
    for says in [
        "branches that go: alpha, delta, gamma",
        "branches kept: beta",
        "1 open pane stays",
        agentlemancer_e2e::per_words(
            "1 Dead Card in them is Buried with them",
            "1 dead row in them is hidden with them",
        ),
    ] {
        ensure!(
            dialog.contains(says),
            "the question says {says:?}: {dialog}"
        );
    }
    harness.send(sidebar, "y")?;

    // A6: git's removal of alpha is held; the cockpit answers keys meanwhile.
    harness.wait_for("git's removal of alpha to be held", |_| {
        Ok(held.exists().then_some(()))
    })?;
    let progress = harness.text(sidebar)?;
    ensure!(
        flat(&progress).contains("sweeping j44"),
        "the footer says the sweep runs:\n{progress}"
    );
    harness.send(sidebar, "?")?;
    harness.wait_for_text_within(
        sidebar,
        "the key map while the sweep's git is held",
        Duration::from_secs(2),
        |screen| {
            screen.contains(agentlemancer_e2e::per_words(
                "open the Spellbook",
                "open Scripts",
            ))
        },
    )?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text_within(
        sidebar,
        "esc to close the key map while the sweep's git is held",
        Duration::from_secs(2),
        |screen| {
            !screen.contains(agentlemancer_e2e::per_words(
                "open the Spellbook",
                "open Scripts",
            ))
        },
    )?;
    ensure!(
        !release.exists(),
        "every key above was answered before the release"
    );
    // A living un-Carded agent appears in delta — a later, pre-checked row — while alpha's git is
    // held. Its Session was Buried before it ran, so no Card is drawn for it. A probe agent
    // started after it, in the main checkout, reads Done on the list only once a tick saw both
    // processes: by then the cockpit's un-Carded list holds the late agent.
    let late = harness.start_fixture_in(Placement::NewTab, "j44-late", &delta)?;
    harness.send_line(late, "prompt the late agent")?;
    harness.wait_for_text(late, "the late agent to finish its turn", |screen| {
        screen.contains("idle after the late agent")
    })?;
    let probe = harness.start_fixture_in(Placement::NewTab, "j44-probe", &project.repo)?;
    harness.send_line(probe, "prompt the probe agent")?;
    harness.wait_for_text(
        sidebar,
        "the probe's Card, drawn after the late agent ran",
        |screen| screen.contains("the probe agent"),
    )?;
    ensure!(
        !harness.text(sidebar)?.contains("the late agent"),
        "the Buried Session has no Card"
    );
    // alpha — the first row, whose removal is held — gains an untracked file before git runs:
    // git's refusal is the gate, and it is reported; beta and gamma come after it and still go,
    // and delta, between them, is refused at its own turn.
    std::fs::write(alpha.join("untracked.txt"), "late work\n").context("dirtying alpha")?;
    std::fs::write(&release, "").context("releasing alpha's removal")?;

    let done = harness.wait_for_text(sidebar, "the sweep's report", |screen| {
        flat(screen).contains(agentlemancer_e2e::per_words(
            "swept j44: 2 of 4 worktrees removed",
            "swept j44: 2 of 4 worktrees deleted",
        ))
    })?;
    ensure!(
        flat(&done).contains("! for details"),
        "a sweep with a refused row points at its report:\n{done}"
    );
    ensure!(
        !beta.exists() && !gamma.exists(),
        "beta and gamma, the rows after the refused alpha, are gone"
    );
    ensure!(
        delta.is_dir() && project.tip("delta")? == delta_tip && delta_tip.is_some(),
        "the living un-Carded agent refused delta at its turn: worktree and branch stay"
    );
    harness
        .pane(late)
        .context("the late agent, still running in delta, survives the sweep")?;
    ensure!(
        alpha.is_dir() && project.tip("alpha")? == alpha_tip,
        "git refused alpha: its worktree and branch stay"
    );
    ensure!(
        project.tip("gamma")?.is_none(),
        "gamma's proven, checked branch is deleted — the row after the refusal ran in full"
    );
    ensure!(
        project.tip("beta")? == beta_tip,
        "beta's unproven branch is kept, unmoved"
    );
    ensure!(
        buried(&harness, "j44-dead")?,
        "gamma's Dead Raised Card is Buried with it"
    );
    harness
        .pane(pane)
        .context("the open pane in beta stays open (L22)")?;

    harness.send(sidebar, "!")?;
    let top = harness.wait_for_text(sidebar, "the sweep's report section", |screen| {
        flat(screen).contains("last sweep")
    })?;
    // Rows run alpha, beta, delta, gamma; End reaches gamma's branch line wherever the list is taller
    // than the pane.
    harness.send(sidebar, "\x1b[F")?;
    let bottom = harness.wait_for_text(sidebar, "gamma's lines", |screen| {
        flat(screen).contains("deleted branch gamma")
    })?;
    let notices = format!("{} {}", flat(&top), flat(&bottom));
    for says in [
        "j44-alpha",
        "j44-delta",
        "an agent is still working in it",
        "git did not remove the worktree",
        "contains modified or untracked files",
        "j44-beta",
        "j44-gamma",
        "removed the worktree",
        "deleted branch gamma",
    ] {
        ensure!(
            notices.contains(says),
            "the report says {says:?} for its row: {notices}"
        );
    }
    Ok(())
}
