//! **J24 — go to worktree** (Arc 15, `ADR-0031` "Go to worktree").
//!
//! `enter` on a worktree row, through the real sidebar and the private mux, for each count of
//! places (panes whose folder lies in the worktree):
//! - none: a new tab opens there, running `WezTerm`'s own default program, and its pane reports the
//!   worktree's folder as its cwd;
//! - one: that pane is activated;
//! - two or more: the picker opens, and choosing a place activates the chosen pane;
//! - one parked in the Shadowrealm: it is Called — moved next to the sidebar, out of the
//!   Shadowrealm workspace.
//!
//! The repository is built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox. `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::strip_file_url;
use agentlemancer_e2e::{Harness, Placement};
use anyhow::{Context as _, Result};
use serde_json::Value;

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

/// The workspace a parked pane's window is in (`agentlemancer_core::ports::SHADOWREALM_WORKSPACE`).
const SHADOWREALM_WORKSPACE: &str = "shadowrealm";

/// One pane's id, folder and workspace, as `wezterm cli list --format json` reports them.
#[derive(Debug, Clone)]
struct Located {
    pane: u64,
    tab: u64,
    cwd: PathBuf,
    workspace: String,
}

/// Every pane with its folder (the `file://` URL stripped) and workspace.
fn located(harness: &Harness) -> Result<Vec<Located>> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    let panes = value.as_array().context("the pane list is an array")?;
    panes
        .iter()
        .map(|pane| {
            let number = |key: &str| {
                pane.get(key)
                    .and_then(Value::as_u64)
                    .with_context(|| format!("a pane's {key}"))
            };
            let string = |key: &str| {
                pane.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };
            Ok(Located {
                pane: number("pane_id")?,
                tab: number("tab_id")?,
                cwd: PathBuf::from(strip_file_url(&string("cwd"))),
                workspace: string("workspace"),
            })
        })
        .collect()
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A repository with four linked worktrees beside it, one per count of places.
fn build_repository(root: &Path) -> Result<(GitSandbox, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("repo");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "a.txt", "a\n", "a")?;
    for name in ["alpha", "beta", "gamma", "delta"] {
        let path = sandbox.root().join("wt").join(name);
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                name,
                &text(&path),
                "main",
            ],
        )?;
    }
    std::fs::create_dir_all(sandbox.root().join("wt/gamma/sub"))
        .context("creating gamma's subfolder")?;
    Ok((sandbox, repo))
}

/// Starts a shell in a new tab outside every worktree, then a shell beside it in `folder` (a
/// place), and activates the first, so an activation of the place is observable: `is_active` is
/// per tab, so the place must share a tab with a pane that is active before.
fn place_beside_an_anchor(harness: &Harness, folder: &Path) -> Result<(u64, u64)> {
    let anchor = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let place = harness.spawn_pane(Placement::SplitOf(anchor), folder, &["/bin/sh"])?;
    Ok((anchor, place))
}

/// Activates `pane` and waits until its tab reports it active.
fn activate(harness: &Harness, pane: u64) -> Result<()> {
    harness.cli(&["activate-pane", "--pane-id", &pane.to_string()])?;
    harness.wait_for_pane(&format!("pane {pane} to be the active one"), |found| {
        found.pane_id == pane && found.is_active
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(clippy::too_many_lines, reason = "Four counts of places, one story.")]
fn j24_enter_on_a_worktree_opens_activates_picks_or_calls_by_its_places() -> Result<()> {
    let harness = harness!();
    let (sandbox, repo) = build_repository(&harness.work_dir().with_file_name("j24"))?;
    let worktree = |name: &str| sandbox.root().join("wt").join(name);
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    // One place in beta, two in gamma (its folder and a subfolder), one parked place in delta.
    let (beta_anchor, beta_place) = place_beside_an_anchor(&harness, &worktree("beta"))?;
    let (gamma_anchor, gamma_first) = place_beside_an_anchor(&harness, &worktree("gamma"))?;
    let gamma_second = harness.spawn_pane(
        Placement::SplitOf(gamma_anchor),
        &worktree("gamma").join("sub"),
        &["/bin/sh"],
    )?;
    let parked = harness
        .cli(&[
            "spawn",
            "--new-window",
            "--workspace",
            SHADOWREALM_WORKSPACE,
            "--cwd",
            &text(&worktree("delta")),
            "--",
            "/bin/sh",
        ])?
        .trim()
        .parse::<u64>()
        .context("the parked pane's id")?;
    harness.wait_for("every place to report its folder", |harness| {
        let panes = located(harness)?;
        let at = |pane: u64, folder: &Path| {
            panes
                .iter()
                .any(|found| found.pane == pane && found.cwd.starts_with(folder))
        };
        Ok((at(beta_place, &worktree("beta"))
            && at(gamma_first, &worktree("gamma"))
            && at(gamma_second, &worktree("gamma"))
            && at(parked, &worktree("delta")))
        .then_some(()))
    })?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    harness.wait_for_text(sidebar, "every worktree row", |text| {
        ["ψ alpha", "ψ beta", "ψ gamma", "ψ delta"]
            .iter()
            .all(|label| agentlemancer_e2e::worktree_row(text, label).is_some())
    })?;

    // None: a new tab, its pane in alpha's folder — no pane and no tab that existed before,
    // the parked workspace's included.
    let before = located(&harness)?;
    let panes_before: Vec<u64> = before.iter().map(|found| found.pane).collect();
    let tabs_before: Vec<u64> = before.iter().map(|found| found.tab).collect();
    anyhow::ensure!(
        [sidebar, beta_anchor, gamma_anchor, parked]
            .iter()
            .all(|pane| panes_before.contains(pane)),
        "the listing before holds the sidebar's, beta's, gamma's and the parked tab: {before:?}"
    );
    harness.select_worktree_row(sidebar, "ψ alpha")?;
    harness.send(sidebar, "\r")?;
    let opened = harness.wait_for("a new pane in alpha's folder", |harness| {
        Ok(located(harness)?
            .into_iter()
            .find(|found| !panes_before.contains(&found.pane) && found.cwd == worktree("alpha")))
    })?;
    anyhow::ensure!(
        !tabs_before.contains(&opened.tab),
        "the new pane is in a tab of its own, none of the tabs before ({tabs_before:?}): {opened:?}"
    );

    // One: that pane is activated.
    activate(&harness, beta_anchor)?;
    harness.select_worktree_row(sidebar, "ψ beta")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_pane("beta's one place to be activated", |found| {
        found.pane_id == beta_place && found.is_active
    })?;

    // Two: the picker opens on them; choosing the second activates it.
    activate(&harness, gamma_anchor)?;
    harness.select_worktree_row(sidebar, "ψ gamma")?;
    harness.send(sidebar, "\r")?;
    // No focus source has seen either place (the headless mux has no client, and no bridge is
    // installed), so the picker preselects the first place in tab order and says so.
    let first = format!("pane {gamma_first}  in .");
    let second = format!("pane {gamma_second}  in ./sub");
    harness.wait_for_text(sidebar, "the picker listing gamma's two places", |text| {
        text.contains("go to gamma")
            && text.contains(&format!("> {first}"))
            && text.contains(&second)
            && text.contains("new tab here")
            && text.contains("tab order — no focus seen yet")
    })?;
    harness.send(sidebar, "j")?;
    harness.wait_for_text(sidebar, "the second place highlighted", |text| {
        text.contains(&format!("> {second}"))
    })?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_pane("the chosen place to be activated", |found| {
        found.pane_id == gamma_second && found.is_active
    })?;
    harness.wait_for_text(sidebar, "the picker to close", |text| {
        !text.contains("go to gamma")
    })?;

    // One parked: it is Called — next to the sidebar, out of the Shadowrealm.
    harness.select_worktree_row(sidebar, "ψ delta")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for(
        "the parked place to be Called next to the sidebar",
        |harness| {
            Ok(located(harness)?
                .into_iter()
                .find(|found| {
                    found.pane == parked
                        && found.tab == sidebar_tab
                        && found.workspace != SHADOWREALM_WORKSPACE
                })
                .map(|_| ()))
        },
    )?;
    Ok(())
}
