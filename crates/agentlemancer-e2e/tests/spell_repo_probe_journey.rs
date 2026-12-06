//! **J71 — `S` reads the selected Card's repository off the input path** (Arc 22 slice 3; ADR-0058; N7,
//! review finding D10).
//!
//! The built cockpit in a private headless mux, a Card tracked in a linked worktree whose `git` calls a shim holds:
//! `S` opens the Spellbook at once and the keys answer while the probe is held (a probe on the input path would hold
//! the UI thread for at least one 2 s call bound); an executable's `enter` while the repository is still being read
//! runs nothing and says so (N7); once the call is released the same `enter` casts the executable with
//! `AGENTLEMANCER_REPO_ROOT` set to the repository's root, exactly the environment `S` gave it before the probe
//! moved.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    LIST_KEYS, Project, close_spellbook, fifo, holding_git, not_cast, real_git, release,
    release_within, script, select_row_containing, select_spell, sidebar_over, spell_file,
    start_with_shims, text, wait_footer, witness,
};

const COLS: u16 = 92;

/// N7's words, the same in both vocabularies.
const STILL_READING: &str = "still reading the repository of the selection";

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j71_a_held_repository_probe_leaves_s_and_the_keys_answering_and_holds_only_the_executable()
-> Result<()> {
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j71")?;
    let feat = project.add("feat")?;
    harness.write_transcript_in("j71-card", "the repository card", &feat)?;
    harness.track(&["j71-card"])?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let flag = w.join("flag");
    let started = w.join("started");
    holding_git(shims.path(), &feat, &flag, &gate, &started)?;
    let environment = w.join("environment");
    harness.write_spell(
        "exe",
        &format!(
            "#!/bin/sh\n/usr/bin/env > '{0}.partial' && mv '{0}.partial' '{0}'\necho exe-done\n",
            text(&environment)
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the Card under its worktree", |screen| {
        screen.contains("the repository card")
    })?;
    select_row_containing(&harness, sidebar, "the repository card")?;

    // Arm the hold only now: every `git` call that names the Card's worktree blocks from here on.
    std::fs::write(&flag, "").context("arming the hold")?;
    let opened = Instant::now();
    harness.send(sidebar, "S")?;
    harness.wait_for_text(sidebar, "the Spellbook, opened from memory", |screen| {
        screen.contains(LIST_KEYS)
    })?;
    ensure!(
        opened.elapsed() < Duration::from_millis(1500),
        "`S` took {:?}: the selected Card's repository was probed on the input path",
        opened.elapsed()
    );
    // The key answers too: the executable's row is selected while the probe is still held.
    select_spell(&harness, sidebar, "exe")?;
    harness.wait_for("the repository probe's git call to be held", |_| {
        Ok(started.exists().then_some(()))
    })?;

    // N7: the executable's `enter` waits for nothing and guesses nothing — it runs nothing and says why.
    harness.send(sidebar, "\r")?;
    wait_footer(&harness, sidebar, "N7", STILL_READING)?;
    ensure!(
        !environment.exists(),
        "an executable ran before its repository was known"
    );

    // The call is released (the hold lifted first, so every later call passes through; a second held call, if the
    // cockpit's own gather made one, is released best-effort): the same `enter` casts with the repository's root.
    std::fs::remove_file(&flag).context("disarming the hold")?;
    release(&gate).context("the held probe's git call had already ended at its own bound")?;
    let _ = release_within(&gate, Duration::from_millis(300));
    harness.wait_for("the executable to cast once the repository is read", |h| {
        h.send(sidebar, "\r")?;
        Ok(environment.exists().then_some(()))
    })?;
    let seen_env = std::fs::read_to_string(&environment).context("reading the environment")?;
    let root = seen_env
        .lines()
        .find_map(|line| line.strip_prefix("AGENTLEMANCER_REPO_ROOT="))
        .with_context(|| format!("AGENTLEMANCER_REPO_ROOT is set:\n{seen_env}"))?;
    ensure!(
        std::fs::canonicalize(root).context("the root exists")?
            == std::fs::canonicalize(&project.repo).context("the repository exists")?,
        "the repository root is the main checkout, not the worktree: {root}"
    );
    Ok(())
}

/// A `git` shim in `dir` that, while `flag` exists, appends its own pid to `pids` and blocks on `gate` for every
/// call that names `held` (as `holding_git`), then runs the real git. The log is the oracle of how many probes the
/// cockpit holds at once and whether any outlives it.
fn counting_git(
    dir: &std::path::Path,
    held: &std::path::Path,
    flag: &std::path::Path,
    gate: &std::path::Path,
    pids: &std::path::Path,
) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let real = real_git()?;
    script(
        &dir.join("git"),
        &format!(
            "case \"$PWD $*\" in *'{held}'*) if [ -e '{flag}' ]; then echo $$ >> '{pids}'; \
             read line < '{gate}'; fi;; esac\nexec '{real}' \"$@\"",
            held = text(held),
            flag = text(flag),
            pids = text(pids),
            gate = text(gate),
            real = text(&real),
        ),
    )
}

/// The pids the shim logged that are still running (a zombie is not).
fn live(pids: &std::path::Path) -> Vec<u32> {
    std::fs::read_to_string(pids)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.trim().parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|stat| {
                    stat.rsplit_once(')')
                        .and_then(|(_, rest)| rest.trim_start().chars().next())
                })
                .is_some_and(|state| state != 'Z' && state != 'X')
        })
        .collect()
}

/// Kills whatever the shim still holds when the test ends, so a failing run leaves no blocked fixture behind.
struct ReapHeld(std::path::PathBuf);

impl Drop for ReapHeld {
    fn drop(&mut self) {
        for pid in live(&self.0) {
            let _ = std::process::Command::new("/bin/kill")
                .args(["-KILL", &pid.to_string()])
                .env_clear()
                .stdin(std::process::Stdio::null())
                .status();
        }
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j71_reopening_holds_one_repository_probe_at_a_time_and_quit_leaves_none() -> Result<()> {
    // Round-1 synthesis F-2: one repository ask at a time — a reopening is held back
    // (coalesced), never started beside a live one — and every child it started is gone when the cockpit has
    // exited, whatever was held.
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j71-once")?;
    let feat = project.add("feat")?;
    harness.write_transcript_in("j71-once-card", "the repository card", &feat)?;
    harness.track(&["j71-once-card"])?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let flag = w.join("flag");
    let pids = w.join("pids");
    let _reap = ReapHeld(pids.clone());
    counting_git(shims.path(), &feat, &flag, &gate, &pids)?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the Card under its worktree", |screen| {
        screen.contains("the repository card")
    })?;
    select_row_containing(&harness, sidebar, "the repository card")?;

    std::fs::write(&flag, "").context("arming the hold")?;
    for opening in 0..4 {
        harness.send(sidebar, "S")?;
        harness.wait_for_text(sidebar, "the Spellbook, opened from memory", |screen| {
            screen.contains(LIST_KEYS)
        })?;
        if opening == 0 {
            harness.wait_for("the first repository probe to be held", |_| {
                Ok((!live(&pids).is_empty()).then_some(()))
            })?;
        }
        if opening < 3 {
            close_spellbook(&harness, sidebar)?;
        }
    }
    let held = live(&pids);
    ensure!(
        held.len() <= 1,
        "four `S` openings left {} repository probes held at once ({held:?}): one ask at a time",
        held.len()
    );

    harness.send(sidebar, "\x1b")?;
    harness.send(sidebar, "q")?;
    harness.wait_for("the cockpit to quit", |h| {
        Ok(h.panes()?
            .iter()
            .all(|pane| pane.pane_id != sidebar)
            .then_some(()))
    })?;
    let left = live(&pids);
    ensure!(
        left.is_empty(),
        "the cockpit exited with repository probes still running: {left:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j71_a_spellbook_a_digit_opened_to_ask_still_gives_the_executable_its_repository() -> Result<()> {
    // Round-1 synthesis F-3: a Spellbook a digit opened only to ask an Input is
    // still a Spellbook an executable can be cast from once the form is cancelled; its repository is asked exactly as
    // `S` asks it, so the executable's environment is the same.
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j71-digit")?;
    let feat = project.add("feat")?;
    harness.write_transcript_in("j71-digit-card", "the repository card", &feat)?;
    harness.track(&["j71-digit-card"])?;
    let seen = witness()?;
    let environment = seen.path().join("environment");
    harness.write_spell(
        "exe",
        &format!(
            "#!/bin/sh\n/usr/bin/env > '{0}.partial' && mv '{0}.partial' '{0}'\necho exe-done\n",
            text(&environment)
        ),
    )?;
    let name = "Asks";
    spell_file(
        &harness,
        "asks.toml",
        &format!(
            "version = 1\nname = \"{name}\"\nkey = 3\n\n[[inputs]]\nid = \"a\"\nlabel = \"Zebra\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \'\'\'true\'\'\'\n"
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the Card under its worktree", |screen| {
        screen.contains("the repository card")
    })?;
    select_row_containing(&harness, sidebar, "the repository card")?;

    harness.send(sidebar, "3")?;
    harness.wait_for_text(sidebar, "the digit's input form", |screen| {
        screen.contains("Zebra")
    })?;
    harness.send(sidebar, "\x1b")?;
    wait_footer(&harness, sidebar, "the cast cancelled", &not_cast(name))?;

    // The Spellbook the digit opened is still open: the executable is cast from it, never after an `S`.
    select_spell(&harness, sidebar, "exe")?;
    harness.wait_for("the executable to cast once its repository is known", |h| {
        h.send(sidebar, "\r")?;
        Ok(environment.exists().then_some(()))
    })?;
    let seen_env = std::fs::read_to_string(&environment).context("reading the environment")?;
    let root = seen_env
        .lines()
        .find_map(|line| line.strip_prefix("AGENTLEMANCER_REPO_ROOT="))
        .with_context(|| {
            format!("AGENTLEMANCER_REPO_ROOT is set for a digit-opened Spellbook:\n{seen_env}")
        })?;
    ensure!(
        std::fs::canonicalize(root).context("the root exists")?
            == std::fs::canonicalize(&project.repo).context("the repository exists")?,
        "the repository root is the main checkout, not the worktree: {root}"
    );
    Ok(())
}
