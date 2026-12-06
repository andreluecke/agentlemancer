//! **J26 — projects** (Arc 15, `ADR-0031` "Hide", "unhide from the Finder").
//!
//! Hiding and unhiding projects through every door, against the running sidebar:
//! - `gentle project hide` and `gentle project unhide` on an added repository, each saying what it did;
//! - the header key `h` on the project's header;
//! - `ctrl-u` in the Finder, on the hidden project's row — including an added-then-hidden
//!   repository and an added-then-hidden plain folder that never held a Session, which the
//!   Finder lists from the persisted hidden set alone.
//!
//! Every hide and unhide is checked in the sidebar and in `state.json`'s `projects_hidden`. The
//! repositories are built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox. `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, finder_row, finder_table, is_crypt_header};
use anyhow::{Context as _, Result, ensure};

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

/// `ctrl-u`, the Finder's unhide key.
const CTRL_U: &str = "\u{15}";
/// `ctrl-o`, the Finder's every-fact key (R31, Q4 (a)).
const CTRL_O: &str = "\u{f}";
/// `esc`.
const ESC: &str = "\u{1b}";
/// `backspace`, as a terminal delivers it.
const BACKSPACE: &str = "\u{7f}";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether a project header titled `title` is drawn.
fn header_drawn(screen: &str, title: &str) -> bool {
    screen
        .lines()
        .any(|line| is_crypt_header(line) && line.contains(&format!("{title}❯")))
}

/// Whether the Finder's table draws a row titled `title` carrying the `hidden` mark on that same
/// line — the hidden project's own row, never the detail pane to its right.
fn hidden_row(screen: &str, title: &str) -> bool {
    let table = finder_table(screen);
    finder_row(&table, title).is_some_and(|(_, line)| line.contains("hidden"))
}

/// The paths `state.json` persists as hidden projects (`projects_hidden`; absent when none).
fn hidden_in_state(harness: &Harness) -> Result<Vec<PathBuf>> {
    let Some(bytes) = harness.state_bytes()? else {
        return Ok(Vec::new());
    };
    let state: serde_json::Value = serde_json::from_slice(&bytes).context("state.json is JSON")?;
    Ok(state
        .get("projects_hidden")
        .and_then(serde_json::Value::as_array)
        .map(|paths| {
            paths
                .iter()
                .filter_map(serde_json::Value::as_str)
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default())
}

/// Waits until `state.json` persists exactly `expected` as hidden.
fn wait_hidden_in_state(harness: &Harness, expected: &[&Path]) -> Result<()> {
    harness.wait_for("state.json's hidden projects", |harness| {
        let mut found = hidden_in_state(harness)?;
        found.sort();
        let mut wanted: Vec<PathBuf> = expected.iter().map(|path| path.to_path_buf()).collect();
        wanted.sort();
        Ok((found == wanted).then_some(()))
    })
}

/// A repository with one commit at `path`.
fn repository(sandbox: &GitSandbox, path: &Path) -> Result<()> {
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(path)])?;
    sandbox.commit_file(path, "a.txt", "a\n", "a")?;
    Ok(())
}

/// Opens the Finder, narrows it to `title`'s hidden-project row, reads every fact of the row
/// (`ctrl-o`) — its whole `path`, displayed, and that it is hidden — returns to the same Finder
/// with `esc`, unhides it with `ctrl-u`, and clears the query again.
fn unhide_from_finder(harness: &Harness, sidebar: u64, title: &str, path: &Path) -> Result<()> {
    harness.send(sidebar, title)?;
    harness.wait_for_text(
        sidebar,
        &format!("the Finder narrowed to {title}'s hidden row"),
        |screen| hidden_row(screen, title),
    )?;
    harness.send(sidebar, CTRL_O)?;
    harness.wait_for_text(
        sidebar,
        &format!("every fact of {title}'s row: its whole path, and hidden"),
        |screen| {
            !finder_open(screen)
                && screen.contains(&format!("project {title}"))
                && screen.contains(&text(path))
                && screen.contains("hidden: yes")
        },
    )?;
    harness.send(sidebar, ESC)?;
    harness.wait_for_text(
        sidebar,
        &format!("the same Finder back on {title}'s hidden row"),
        |screen| finder_open(screen) && hidden_row(screen, title),
    )?;
    harness.send(sidebar, CTRL_U)?;
    harness.wait_for_text(sidebar, &format!("{title}'s hidden row to go"), |screen| {
        !hidden_row(screen, title)
    })?;
    harness.send(sidebar, &BACKSPACE.repeat(title.chars().count()))?;
    Ok(())
}

/// Whether the Finder is on screen: its title line is the only line that starts with `find`
/// (`journeys.rs`'s own predicate); the info overlay over it draws `project <title>` there.
fn finder_open(screen: &str) -> bool {
    screen.lines().any(|line| line.starts_with("find"))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j26_projects_hide_and_unhide_through_the_cli_the_header_key_and_the_finder() -> Result<()> {
    let harness = harness!();
    let sandbox = GitSandbox::new(&harness.work_dir().with_file_name("j26"))?;
    let kept = sandbox.root().join("kept");
    let stowed = sandbox.root().join("stowed");
    let notes = sandbox.root().join("notes");
    repository(&sandbox, &kept)?;
    repository(&sandbox, &stowed)?;
    std::fs::create_dir_all(&notes).context("creating the plain folder")?;

    let noun = agentlemancer_core::lexicon::Term::Crypt.display(harness.words());
    let said = harness.run_agentlemancer(&["project", "add", &text(&kept)])?;
    ensure!(
        said.contains(&format!("added the {noun} at {}", text(&kept))),
        "`gentle project add` said: {said}"
    );
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the added repository's header", |text| {
        header_drawn(text, "kept")
    })?;

    // The CLI: hide, then unhide.
    let said = harness.run_agentlemancer(&["project", "hide", &text(&kept)])?;
    ensure!(
        said.contains(&format!("hid the {noun} at {}", text(&kept))),
        "`gentle project hide` said: {said}"
    );
    harness.wait_for_text(sidebar, "the hidden project to leave the sidebar", |text| {
        !header_drawn(text, "kept")
    })?;
    wait_hidden_in_state(&harness, &[&kept])?;
    let said = harness.run_agentlemancer(&["project", "unhide", &text(&kept)])?;
    ensure!(
        said.contains(&format!("unhid the {noun} at {}", text(&kept))),
        "`gentle project unhide` said: {said}"
    );
    harness.wait_for_text(sidebar, "the unhidden project to return", |text| {
        header_drawn(text, "kept")
    })?;
    wait_hidden_in_state(&harness, &[])?;

    // The header key.
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "h")?;
    harness.wait_for_text(sidebar, "`h` to hide the project", |text| {
        !header_drawn(text, "kept")
    })?;
    wait_hidden_in_state(&harness, &[&kept])?;

    // The Finder lists the hidden project; `ctrl-u` on its row unhides it.
    harness.send(sidebar, "f")?;
    harness.wait_for_text(sidebar, "the Finder listing the hidden project", |screen| {
        hidden_row(screen, "kept")
    })?;
    unhide_from_finder(&harness, sidebar, "kept", &kept)?;
    harness.send(sidebar, ESC)?;
    harness.wait_for_text(
        sidebar,
        "the project back after the Finder's unhide",
        |text| header_drawn(text, "kept"),
    )?;
    wait_hidden_in_state(&harness, &[])?;

    // An added-then-hidden repository and plain folder that never held a Session: never drawn,
    // yet the Finder lists both, and unhides each.
    for path in [&stowed, &notes] {
        harness.run_agentlemancer(&["project", "add", &text(path)])?;
        harness.run_agentlemancer(&["project", "hide", &text(path)])?;
    }
    wait_hidden_in_state(&harness, &[&stowed, &notes])?;
    let screen = harness.text(sidebar)?;
    ensure!(
        !header_drawn(&screen, "stowed") && !header_drawn(&screen, "notes"),
        "a hidden project with no agent is not drawn:\n{screen}"
    );
    harness.send(sidebar, "f")?;
    harness.wait_for_text(
        sidebar,
        "the Finder listing both hidden projects",
        |screen| hidden_row(screen, "stowed") && hidden_row(screen, "notes"),
    )?;
    unhide_from_finder(&harness, sidebar, "stowed", &stowed)?;
    unhide_from_finder(&harness, sidebar, "notes", &notes)?;
    harness.send(sidebar, ESC)?;
    harness.wait_for_text(sidebar, "both unhidden projects drawn", |text| {
        header_drawn(text, "stowed") && header_drawn(text, "notes") && header_drawn(text, "kept")
    })?;
    wait_hidden_in_state(&harness, &[])?;
    Ok(())
}
