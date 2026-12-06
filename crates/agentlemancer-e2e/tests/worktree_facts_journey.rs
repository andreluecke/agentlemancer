//! **J25 — facts** (Arc 15, `ADR-0032`; the row rewritten for `ADR-0035`).
//!
//! `ADR-0032`'s fixture estate (`git_fixture::WorktreeEstate`: a bare remote, a repository with
//! one linked worktree per scenario, built by git children with a cleared environment bound to
//! the sandbox), added as a project, through the real sidebar: each worktree row (its development
//! cell, `✎`, `↑a ↓b` and `+x −y`, Arc 17) and its info overlay (`i`) say what the
//! estate's branches are — local-only, ahead of the remote, both ahead of and behind a remote that
//! moved on, dirty, their lines; squash-merged, partly landed `1/2` and empty in the overlay — a
//! branch that only tracks `origin/main` is not called pushed.
//!
//! The hermetic `worktree_facts.rs` proves each fact against the same estate at the probe; this
//! journey proves the running sidebar shows them. `#[ignore]`d like every journey.

use std::path::Path;

use agentlemancer_e2e::git_fixture::{WorktreeEstate, estate};
use agentlemancer_e2e::{Harness, MUX_COLS, Placement, list_column, worktree_row};
use anyhow::{Context as _, Result};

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

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn label(branch: &str) -> String {
    format!("ψ {branch}")
}

/// The fact columns of `branch`'s worktree row (Arc 18): agentlemancer is alone in its tab,
/// [`MUX_COLS`] wide — M, the list alone (`ADR-0035`), capped at
/// [`agentlemancer_ui::render::LIST_CAP`] (`ADR-0037`; EDITED Arc 18 s2-reveal: the edge was
/// `MUX_COLS`, which the cap moved) — and every block is measured from the list's right edge: the
/// agent glyphs (5), `✎` (one cell between blanks), the cells (5), and to their left `+x −y` (16)
/// and `↑a ↓b` (10); the name takes what is left.
#[derive(Debug, PartialEq, Eq)]
struct RowFacts {
    cells: String,
    dirty: String,
    track: String,
    lines: String,
}

/// `branch`'s [`RowFacts`] read off the list column, or `None` while its row is not drawn.
fn row_facts(screen: &str, branch: &str) -> Option<RowFacts> {
    let list = list_column(screen, MUX_COLS);
    let row = worktree_row(&list, &label(branch))?;
    let edge = usize::from(MUX_COLS.min(agentlemancer_ui::render::LIST_CAP));
    let mut chars: Vec<char> = row.chars().collect();
    chars.resize(chars.len().max(edge), ' ');
    // `distance` cells before the edge, `len` cells long.
    let take = |distance: usize, len: usize| {
        chars[edge - distance..edge - distance + len]
            .iter()
            .collect::<String>()
    };
    Some(RowFacts {
        cells: take(13, 5),
        dirty: take(7, 1),
        track: take(39, 10).trim_end().to_owned(),
        lines: take(29, 16).trim_end().to_owned(),
    })
}

/// Whether `branch`'s row reads `cells`, `dirty`, `track` and `lines` exactly.
fn row_reads(
    screen: &str,
    branch: &str,
    cells: &str,
    dirty: &str,
    track: &str,
    lines: &str,
) -> bool {
    row_facts(screen, branch).is_some_and(|facts| {
        facts
            == RowFacts {
                cells: cells.to_owned(),
                dirty: dirty.to_owned(),
                track: track.to_owned(),
                lines: lines.to_owned(),
            }
    })
}

/// Opens the info overlay on `branch`'s row, waits until it shows every line start in `lines`,
/// and closes it again.
fn overlay_reads(harness: &Harness, sidebar: u64, branch: &str, lines: &[&str]) -> Result<()> {
    harness.select_worktree_row(sidebar, &label(branch))?;
    harness.send(sidebar, "i")?;
    harness
        .wait_for_text(
            sidebar,
            &format!("the info overlay of {branch} to show its facts"),
            |text| {
                text.contains(&format!("worktree {branch}"))
                    && lines.iter().all(|line| text.contains(line))
            },
        )
        .with_context(|| format!("the overlay of {branch}"))?;
    harness.send(sidebar, "\u{1b}")?;
    // Closed: the list column draws the row again (the overlay covered it) and lacks the
    // overlay's title; a detail pane (revealed from 105, `ADR-0037`) may name the selected
    // worktree in its own heading, so the absence is the list column's (R20) — here M,
    // the list alone (`ADR-0035`).
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        let list = list_column(text, MUX_COLS);
        worktree_row(&list, &label(branch)).is_some()
            && !list.contains(&format!("worktree {branch}"))
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j25_the_row_and_the_overlay_say_what_each_branch_is() -> Result<()> {
    let harness = harness!();
    let estate = WorktreeEstate::build(&harness.work_dir().with_file_name("j25"))?;
    harness.run_agentlemancer(&["project", "add", &text(&estate.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    // The rows, once the fact lane has reached every one: local only is an empty development
    // cell, pushed a half one (no PR: review and merge empty); merged-against-base words are the
    // overlay's alone (ADR-0035: the merge cell is the PR's).
    let local = "□ □ □";
    let pushed = "⬓ □ □";
    harness.wait_for_text(sidebar, "every estate row's facts", |screen| {
        row_reads(screen, estate::EMPTY, local, " ", "", "")
            // A squash-merge's branch keeps its own commit, but it is landed: W7 reads `merged`.
            && row_reads(screen, estate::SQUASHED, local, " ", "", "merged")
            && row_reads(screen, estate::MERGED, local, " ", "", "merged")
            && row_reads(screen, estate::PARTLY, local, " ", "", "+2 \u{2212}0")
            && row_reads(screen, estate::UNMERGED, local, " ", "", "+1 \u{2212}0")
            && row_facts(screen, estate::DIRTY).is_some_and(|facts| facts.dirty == "✎")
            && row_facts(screen, estate::TRACKER)
                .is_some_and(|facts| facts.cells == local && facts.track.is_empty())
            && row_facts(screen, estate::PUSHED)
                .is_some_and(|facts| facts.cells == pushed && facts.track == "↑1")
            && row_facts(screen, estate::PUBLISHED)
                .is_some_and(|facts| facts.cells == pushed && facts.track == "↑1")
            && row_facts(screen, estate::DIVERGED)
                .is_some_and(|facts| facts.cells == pushed && facts.track == "↑1 ↓1")
    })?;

    // The overlay names each fact in words.
    overlay_reads(
        &harness,
        sidebar,
        estate::PARTLY,
        &[
            "merged: partly landed: 1 of 2 files ·",
            "lines: +2 \u{2212}0 ·",
        ],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::SQUASHED,
        &[
            "merged: merged (squash: 1 files landed) ·",
            "location: local only ·",
        ],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::EMPTY,
        &["merged: empty: no work of its own ·"],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::TRACKER,
        &["location: local only, tracks refs/remotes/origin/main ·"],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::PUSHED,
        // The counts carry their own age (slice-5 review F-7), then the location's.
        &[
            "location: pushed to origin ahead 1, behind 0 · counted ",
            ", as of the last fetch ·",
        ],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::DIVERGED,
        // Behind the remote that moved on, ahead by its own commit (slice-7 review F-3).
        &[
            "location: pushed to origin ahead 1, behind 1 · counted ",
            ", as of the last fetch ·",
        ],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::DIRTY,
        &["changed: 1 ·", "untracked: 2 ·"],
    )?;
    overlay_reads(
        &harness,
        sidebar,
        estate::UNMERGED,
        &["merged: not merged ·", "lines: +1 \u{2212}0 ·"],
    )?;
    Ok(())
}
