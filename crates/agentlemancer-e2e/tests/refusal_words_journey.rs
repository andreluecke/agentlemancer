//! **J79 — a refusal that shakes nothing always says why** (bugfix-3 slice 1, S1-A2; issue #12 (a), ruling H2;
//! ADR-0005's 2026-11-15 amendment).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide, `hints = "once"`, its `hints.json` already
//! holding `ArchiveRefused` — the kind every worktree-removal refusal shares — over one repository whose linked worktree
//! holds a living stand-in agent. `d` on that worktree's row is refused by the removal's scope gate (`ADR-0043`, L21):
//! nothing shakes, so its words show **every time** (`d`, `esc` clears the flash, `d` again), and `!` keeps its full
//! sentence once. A different removal refusal (`d` on the main checkout) and then the first again, with nothing
//! successful between them, leave each sentence in the notices exactly once. The seen-set is left as it was.
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, per_words, window_cols_lua};
use anyhow::{Context as _, Result, bail};

/// M at the list's cap: the refusal's flash and the notices fit unwrapped enough to read.
const COLS: u16 = 92;

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A screen's words with every run of blanks and line ends made one blank: a sentence the notices overlay wraps reads
/// whole.
fn unwrapped(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The scope refusal's compact sentence (`RemovalRefusal::LivingAgent`, both vocabularies) — the flash's words at
/// either tier.
fn refusal_words() -> &'static str {
    per_words(
        "an agent is still working in it — Slay it first",
        "an agent is still working in it — Quit it first",
    )
}

/// The full sentence's tail after the agent's description (`worktree_remove.rs`' `NOTHING`).
const NOTHING: &str = "; nothing was removed";

/// The main checkout's refusal, as both its sentences carry it (`RemovalRefusal::MainCheckout`).
const MAIN_WORDS: &str = "never removed";

/// The main checkout's full sentence in the notices (`RemovalRefusal::MainCheckout`, then the removal's tail).
const MAIN_FULL: &str =
    "is the main checkout of its project, which is never removed — nothing was removed";

/// The repository `j79` on `main` with the linked worktree `j79-busy`, under `root`.
fn project(root: &Path) -> Result<(GitSandbox, PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("j79");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    let busy = sandbox.root().join("j79-busy");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "busy",
            &text(&busy),
            "main",
        ],
    )?;
    Ok((sandbox, repo, busy))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j79_d_refused_by_scope_says_why_every_time_and_keeps_its_sentence_in_the_notices() -> Result<()>
{
    // S1-A2.
    let harness = harness!();
    let (_sandbox, repo, busy) = project(&harness.work_dir().with_file_name("j79-busy"))?;
    let agent = harness.start_fixture_in(Placement::NewTab, "j79-busy", &busy)?;
    harness.send_line(agent, "prompt the busy agent")?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    harness.write_config("hints = \"once\"\n")?;
    let data_dir = harness.data_dir();
    std::fs::create_dir_all(&data_dir)
        .with_context(|| format!("creating {}", data_dir.display()))?;
    let hints = data_dir.join("hints.json");
    let seen = "{\n  \"seen\": [\n    \"ArchiveRefused\"\n  ]\n}";
    std::fs::write(&hints, seen).with_context(|| format!("writing {}", hints.display()))?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the live agent under its worktree", |screen| {
        screen.contains("ψ busy") && screen.contains("the busy agent")
    })?;
    harness.select_worktree_row(sidebar, "ψ busy")?;

    for press in ["first", "second"] {
        harness.send(sidebar, "d")?;
        let screen = harness
            .wait_for_text(
                sidebar,
                &format!("the refusal's words after the {press} `d`"),
                |screen| unwrapped(screen).contains(refusal_words()),
            )
            .with_context(|| {
                format!(
                    "the {press} `d`: a refusal that shakes nothing must say why under `hints = \"once\"` with its kind seen"
                )
            })?;
        if screen.contains("Delete the worktree") {
            bail!("a living agent must refuse before any dialog:\n{screen}");
        }
        // `esc` with no overlay open clears the flash, so the next press's words are its own.
        harness.send(sidebar, "\u{1b}")?;
        harness.wait_for_text(sidebar, "the flash cleared", |screen| {
            !unwrapped(screen).contains(refusal_words())
        })?;
    }

    // A different refusal, then the first again with nothing successful between them: the Notices keep each distinct
    // sentence once, however they interleave (S-3: membership, never "the last one").
    harness.select_worktree_row(sidebar, "⌂ main")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the main checkout's refusal words", |screen| {
        unwrapped(screen).contains(MAIN_WORDS)
    })?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the flash cleared", |screen| {
        !unwrapped(screen).contains(MAIN_WORDS)
    })?;
    harness.select_worktree_row(sidebar, "ψ busy")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the scope refusal's words once more", |screen| {
        unwrapped(screen).contains(refusal_words())
    })?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the flash cleared", |screen| {
        !unwrapped(screen).contains(refusal_words())
    })?;

    harness.send(sidebar, "!")?;
    let notices =
        harness.wait_for_text(sidebar, "the refusal's full sentence under `!`", |screen| {
            let flat = unwrapped(screen);
            flat.contains(&format!("{}: ", refusal_words())) && flat.contains(NOTHING)
        })?;
    let flat = unwrapped(&notices);
    if flat.matches(NOTHING).count() != 1 || !flat.contains("the busy agent") {
        bail!("the scope refusal is kept once, naming the agent:\n{notices}");
    }
    if flat.matches(MAIN_FULL).count() != 1 {
        bail!("the main checkout's refusal is kept once:\n{notices}");
    }
    harness.send(sidebar, "\u{1b}")?;

    if !busy.is_dir() {
        bail!("a refusal writes nothing");
    }
    let after =
        std::fs::read_to_string(&hints).with_context(|| format!("reading {}", hints.display()))?;
    if !after.contains("\"ArchiveRefused\"") {
        bail!("the seen-set keeps the kind it held:\n{after}");
    }
    Ok(())
}
