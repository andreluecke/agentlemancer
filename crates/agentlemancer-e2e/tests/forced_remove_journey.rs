//! **J54 — `d`'s typed, forced deletion of a worktree git refused** (Arc 21 slice 1, #8: W8.1–W8.5;
//! `ADR-0055` as amended 2026-11-06).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide (M, the list alone),
//! over one repository, `j54`, whose linked worktrees are `j54-<branch>`. Through the real sidebar
//! and real git:
//! - a dirty (modified and staged), an untracked-only and a clean worktree holding a populated
//!   submodule with a commit only it holds: `d`, Yes, git refuses, a **second** dialog lists what
//!   goes, `y` and a wrong name and an empty one delete nothing and say `type "<name>" to delete it`,
//!   the exact name deletes it — the folder, the registration and, for the submodule, its private
//!   repository; the unmerged branch is kept; `u` undoes nothing after (W8.1, W8.4, W8.5);
//! - a locked worktree is refused by git and offered nothing; a clean one is removed by the plain
//!   removal with no second dialog; `gentle worktree remove` never forces (W8.2, W8.5);
//! - changed status bytes, or a lock taken, while the field is open write nothing (W8.3);
//! - a same-status content edit while the field is open is **not** detected: the typed name deletes
//!   it — the accepted residual of the 2026-11-06 amendment, tested as such (W8.3);
//! - at 40 columns the second dialog's question, its warnings, the name and the field are all
//!   reachable (W8.4); and at 40 columns **and a 14-row window** a long, hostile dialog — more than
//!   eight paths, a path name with an escape sequence, a populated submodule, the branch, open-pane
//!   and Dead-Card lines — is reachable by scrolling with the field still usable (W8.4);
//! - the branch, open-pane and Dead-Card lines are the first dialog's own as it was answered: a box
//!   flipped with `space` reads `[ ]` in the second dialog and keeps the branch, an unflipped one
//!   reads `[x]` and the branch goes with the worktree (W8.4);
//! - a branch tip that moves after the first dialog — before its Yes, or while the second dialog is
//!   open — keeps the branch through the forced deletion: the carried consent is the first answer
//!   at the tip it showed, never rebuilt or widened (W8.5, Operator ruling O1);
//! - a living agent arriving while the field is open refuses the typed confirmation and writes
//!   nothing, the cockpit having ticked since it arrived (W8.3, D8.9);
//! - a worktree whose basename is not valid text is refused by git and offered no forced deletion,
//!   `its name is not valid text` (ADR-0055, D8.4: the identity is the raw basename).
//! - a `git worktree remove` ended by SIGTERM — empty stderr, or half a refusal — is no completed
//!   refusal: no second dialog, no `--force`, the notices say `was ended by signal 15`, and the
//!   folder, registration and branch are untouched (W8.1, W8.2, D8.13);
//!
//! The repository is built by `git_fixture::GitSandbox`. `#[ignore]`d like every journey.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::live_omp::{
    TraceReading, start_traced_agentlemancer, trace_reading, unix_millis_now,
};
use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, bail};

/// The skip guard, the mux window `$cols` wide.
macro_rules! harness {
    ($cols:expr) => {
        match Harness::start_with_mux_lua(&window_cols_lua($cols))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// M at the list's cap: the dialogs' lines fit unwrapped.
const COLS: u16 = 92;

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The repository `j54` on `main` (one commit), under `root`.
struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Project {
    fn new(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("j54");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self { sandbox, repo })
    }

    fn worktree(&self, branch: &str) -> PathBuf {
        self.sandbox.root().join(format!("j54-{branch}"))
    }

    /// `j54-<branch>` on a new branch with one own commit (`<branch>.txt`), never merged.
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
        self.sandbox
            .commit_file(&path, &format!("{branch}.txt"), "work\n", "the work")?;
        Ok(path)
    }

    /// A worktree with its own file modified (unstaged) and a new file staged.
    fn dirty(&self, branch: &str) -> Result<PathBuf> {
        let path = self.add(branch)?;
        std::fs::write(path.join(format!("{branch}.txt")), "changed\n").context("modifying")?;
        std::fs::write(path.join("staged.txt"), "staged\n").context("writing")?;
        self.sandbox.git(&path, &["add", "staged.txt"])?;
        Ok(path)
    }

    /// A worktree whose only change is one untracked file.
    fn untracked(&self, branch: &str) -> Result<PathBuf> {
        let path = self.add(branch)?;
        // Not `<branch>.txt`: `add` commits that name, so reusing it would be a modified file.
        std::fs::write(path.join("scratch.txt"), "notes\n").context("writing")?;
        Ok(path)
    }

    /// A dirty worktree (as [`Self::dirty`]) whose branch is also squash-landed on `main`, so the
    /// first dialog's branch line is the pre-checked `merged: landed on main`.
    fn landed_dirty(&self, branch: &str) -> Result<PathBuf> {
        let path = self.add(branch)?;
        self.sandbox
            .git(&self.repo, &["merge", "--squash", "--quiet", branch])?;
        self.sandbox
            .git(&self.repo, &["commit", "--quiet", "-m", "squash"])?;
        std::fs::write(path.join(format!("{branch}.txt")), "changed\n").context("modifying")?;
        std::fs::write(path.join("staged.txt"), "staged\n").context("writing")?;
        self.sandbox.git(&path, &["add", "staged.txt"])?;
        Ok(path)
    }

    /// A clean worktree holding the populated submodule `sub`, with one commit only its private
    /// repository holds (committed in the superproject too, so `git status` is empty).
    fn with_submodule(&self, branch: &str) -> Result<(PathBuf, PathBuf)> {
        let source = self.sandbox.root().join("subsource");
        self.sandbox
            .git(self.sandbox.root(), &["init", "--quiet", &text(&source)])?;
        self.sandbox
            .commit_file(&source, "lib.txt", "lib\n", "the library")?;
        let path = self.add(branch)?;
        self.sandbox.git(
            &path,
            &["submodule", "add", "--quiet", &text(&source), "sub"],
        )?;
        self.sandbox
            .git(&path, &["commit", "--quiet", "-m", "add the submodule"])?;
        self.sandbox
            .commit_file(&path.join("sub"), "only-here.txt", "only\n", "only here")?;
        self.sandbox.git(&path, &["add", "sub"])?;
        self.sandbox
            .git(&path, &["commit", "--quiet", "-m", "move the submodule"])?;
        let status = self.sandbox.git(&path, &["status", "--porcelain"])?;
        if !status.trim().is_empty() {
            bail!("test setup: the submodule worktree must be clean, git says {status:?}");
        }
        let admin = self
            .repo
            .join(".git")
            .join("worktrees")
            .join(format!("j54-{branch}"));
        Ok((path, admin))
    }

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

    /// Whether `git worktree list` still names `path`.
    fn listed(&self, path: &Path) -> Result<bool> {
        let listing = self
            .sandbox
            .git(&self.repo, &["worktree", "list", "--porcelain"])?;
        Ok(listing
            .lines()
            .any(|line| line.strip_prefix("worktree ") == Some(text(path).as_str())))
    }
}

/// `d`'s first dialog (ADR-0043).
fn first_question(branch: &str) -> String {
    format!("Delete the worktree \"j54-{branch}\"? Yes / No")
}

/// The second dialog's question (ADR-0055, #8).
fn second_question(branch: &str) -> String {
    format!("Delete the worktree \"j54-{branch}\" and its uncommitted work?")
}

const FIELD: &str = "Type the worktree's name to delete it:";

/// The text all on one line, whatever column the dialog wrapped it at.
fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `d` on `ψ <branch>`, Yes on the first dialog, and the second dialog's screen once git refused.
fn open_second(harness: &Harness, sidebar: u64, branch: &str) -> Result<String> {
    harness.select_worktree_row(sidebar, &format!("ψ {branch}"))?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog", |screen| {
        unwrapped(screen).contains(&first_question(branch))
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        let words = unwrapped(screen);
        words.contains(&second_question(branch)) && words.contains(FIELD)
    })
}

/// Types `typed` into the open field and presses enter.
fn submit(harness: &Harness, sidebar: u64, typed: &str) -> Result<()> {
    harness.send(sidebar, typed)?;
    harness.send(sidebar, "\r")
}

/// Clears the field (more backspaces than any name here).
fn clear(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, &"\u{7f}".repeat(40))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "Three refused worktrees and their typed deletions: one story."
)]
fn j54_dirty_untracked_and_submodule_worktrees_are_refused_then_deleted_by_their_typed_name()
-> Result<()> {
    // W8.1, W8.4, W8.5.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54"))?;
    let dirty = project.dirty("dirty")?;
    let notes = project.untracked("notes")?;
    let (sub, admin) = project.with_submodule("sub")?;
    if !admin.join("modules").join("sub").is_dir() {
        bail!("test setup: the submodule's private repository lives in the worktree's admin dir");
    }
    // An older Bury, so `u` has something it could undo before the deletion.
    harness.write_transcript_in("j54-spare", "the spare dead agent", &project.repo)?;
    harness.track(&["j54-spare"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the three worktree rows", |screen| {
        screen.contains("ψ dirty") && screen.contains("ψ notes") && screen.contains("ψ sub")
    })?;
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for_text(sidebar, "the Bury's undo offer", |screen| {
        screen.contains("u to undo")
    })?;

    // The dirty worktree: the second dialog's words, then every input that must not delete.
    let screen = unwrapped(&open_second(&harness, sidebar, "dirty")?);
    for line in [
        "git refused:",
        "This deletes, with no undo:",
        "1 modified · 1 staged · 0 untracked",
        "dirty.txt",
        "staged.txt",
        "branch dirty is kept (not proven merged)",
        "j54-dirty",
    ] {
        if !screen.contains(line) {
            bail!("the second dialog must say {line:?}:\n{screen}");
        }
    }
    let mismatch = "type \"j54-dirty\" to delete it";
    // `y` is no Yes here: it is a letter in the field.
    submit(&harness, sidebar, "y")?;
    harness.wait_for_text(sidebar, "y refused inline", |screen| {
        unwrapped(screen).contains(mismatch)
    })?;
    clear(&harness, sidebar)?;
    submit(&harness, sidebar, "")?;
    harness.wait_for_text(sidebar, "empty refused inline", |screen| {
        unwrapped(screen).contains(mismatch)
    })?;
    clear(&harness, sidebar)?;
    for wrong in ["j54-dirt", "J54-DIRTY", "dirty"] {
        submit(&harness, sidebar, wrong)?;
        harness.wait_for_text(sidebar, "a wrong name refused inline", |screen| {
            unwrapped(screen).contains(mismatch)
        })?;
        clear(&harness, sidebar)?;
    }
    if !dirty.is_dir() || !project.listed(&dirty)? {
        bail!("no input but the exact name deletes anything");
    }
    // `esc` closes it with nothing written and no outcome claimed. The footer may still carry the
    // plain attempt's own failure (`… was not removed` / `… was not deleted`); what must not
    // appear is the success claim, in the vocabulary of the run.
    harness.send(sidebar, "\u{1b}")?;
    let closed = harness.wait_for_text(sidebar, "the second dialog closed", |screen| {
        !unwrapped(screen).contains(&second_question("dirty"))
    })?;
    let success = agentlemancer_e2e::per_words("j54-dirty removed", "j54-dirty deleted");
    if !dirty.is_dir() || unwrapped(&closed).contains(success) {
        bail!("esc writes nothing and claims nothing:\n{closed}");
    }

    // The exact name deletes it: folder, registration; the unmerged branch stays.
    let tip = project.tip("dirty")?;
    open_second(&harness, sidebar, "dirty")?;
    submit(&harness, sidebar, "j54-dirty")?;
    harness.wait_for("the dirty worktree's folder gone", |_| {
        Ok((!dirty.exists()).then_some(()))
    })?;
    if project.listed(&dirty)? || project.tip("dirty")? != tip || tip.is_none() {
        bail!("the registration goes, the unmerged branch stays at its tip");
    }

    // The untracked-only worktree.
    let screen = unwrapped(&open_second(&harness, sidebar, "notes")?);
    if !screen.contains("0 modified · 0 staged · 1 untracked") || !screen.contains("scratch.txt")
    {
        bail!("the untracked file is listed:\n{screen}");
    }
    submit(&harness, sidebar, "j54-notes")?;
    harness.wait_for("the notes worktree's folder gone", |_| {
        Ok((!notes.exists()).then_some(()))
    })?;
    if project.listed(&notes)? {
        bail!("the notes registration goes too");
    }

    // The clean worktree with a populated submodule: git refuses it; its private repository goes.
    let screen = unwrapped(&open_second(&harness, sidebar, "sub")?);
    if !screen.contains("submodule sub — its repository and every commit only it holds") {
        bail!("the submodule's warning:\n{screen}");
    }
    submit(&harness, sidebar, "j54-sub")?;
    harness.wait_for("the submodule worktree's folder gone", |_| {
        Ok((!sub.exists()).then_some(()))
    })?;
    if project.listed(&sub)? || admin.exists() {
        bail!("the registration and the submodule's private repository are gone");
    }
    if project.tip("sub")?.is_none() {
        bail!("an unmerged branch is never deleted");
    }

    // No undo: the deletions left nothing older for `u`, and the earlier Bury stays.
    harness.send(sidebar, "u")?;
    harness.wait_for_text(sidebar, "u to undo nothing", |screen| {
        screen.contains("nothing to undo")
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_locked_worktree_is_offered_nothing_a_clean_one_needs_no_second_dialog_and_the_cli_never_forces()
-> Result<()> {
    // W8.2, W8.5.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-plain"))?;
    let locked = project.dirty("locked")?;
    project.sandbox.git(
        &project.repo,
        &["worktree", "lock", "--reason", "keep", &text(&locked)],
    )?;
    let clean = project.add("clean")?;
    let cli = project.dirty("cli")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;

    // The CLI: git's refusal, no prompt, nothing forced.
    let output = harness.run_agentlemancer_output(&["worktree", "remove", &text(&cli)])?;
    if output.status.success() || !cli.is_dir() || !project.listed(&cli)? {
        bail!("`gentle worktree remove` never forces: {output:?}");
    }

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree rows", |screen| {
        screen.contains("ψ locked") && screen.contains("ψ clean")
    })?;

    // Locked: git refuses, no second dialog, the notices say why none is offered.
    harness.select_worktree_row(sidebar, "ψ locked")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog", |screen| {
        unwrapped(screen).contains(&first_question("locked"))
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the first dialog closed", |screen| {
        !unwrapped(screen).contains(&first_question("locked"))
    })?;
    harness.send(sidebar, "!")?;
    let notices =
        harness.wait_for_text(sidebar, "the notice saying no forced deletion", |screen| {
            unwrapped(screen).contains("no forced deletion is offered: it is locked")
        })?;
    if unwrapped(&notices).contains(&second_question("locked")) || !locked.is_dir() {
        bail!("a locked worktree is never offered the forced deletion:\n{notices}");
    }
    harness.send(sidebar, "\u{1b}")?;

    // Clean: the plain removal removes it, with no second dialog.
    harness.select_worktree_row(sidebar, "ψ clean")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog", |screen| {
        unwrapped(screen).contains(&first_question("clean"))
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for("the clean worktree's folder gone", |_| {
        Ok((!clean.exists()).then_some(()))
    })?;
    let screen = harness.text(sidebar)?;
    if unwrapped(&screen).contains(FIELD) {
        bail!("a plain removal opens no second dialog:\n{screen}");
    }
    Ok(())
}

/// A `git` PATH shim for the signal journey: it logs every call's arguments to `log`, ends itself
/// with SIGTERM on `worktree remove` after writing the contents of `said` (when non-empty) to its
/// stderr, and runs the real git for every other call.
fn write_signalling_git(dir: &Path, log: &Path, said: &Path) -> Result<()> {
    let quoted = |path: &Path| format!("'{}'", text(path).replace('\'', r"'\''"));
    let git = dir.join("git");
    agentlemancer_testkit::write_executable(
        &git,
        &format!(
            "#!/bin/sh\n\
             echo \"$*\" >> {log}\n\
             case \"$*\" in\n\
             \x20 *'worktree remove'*) [ -s {said} ] && cat {said} >&2; kill -TERM $$;;\n\
             esac\n\
             PATH=/usr/bin:/bin:/usr/sbin:/sbin\n\
             exec git \"$@\"\n",
            log = quoted(log),
            said = quoted(said),
        ),
    )
    .with_context(|| format!("writing {}", git.display()))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_git_ended_by_a_signal_is_not_a_refusal_and_offers_nothing() -> Result<()> {
    // W8.1/W8.2, D8.13 (F-2): `git worktree remove` that is ended by SIGTERM —
    // once writing nothing, once after half a refusal — completed no refusal, so `d` offers no
    // second dialog and `--force` is never run, even though the folder is still there and git
    // would have refused this dirty worktree. The notices say what happened, in agentlemancer's
    // own words; the folder, its registration and its branch are untouched.
    let shims = tempfile::TempDir::new().context("a temp dir for the git shim")?;
    let Some(harness) =
        Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(COLS), shims.path())?
    else {
        return Ok(());
    };
    let log = shims.path().join("git.log");
    let said = shims.path().join("said.txt");
    write_signalling_git(shims.path(), &log, &said)?;
    let project = Project::new(&harness.work_dir().with_file_name("j54-signal"))?;
    let empty = project.dirty("empty")?;
    let half = project.dirty("half")?;
    let tips = [project.tip("empty")?, project.tip("half")?];
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree rows", |screen| {
        screen.contains("ψ empty") && screen.contains("ψ half")
    })?;

    let signalled = "was ended by signal 15";
    for (n, (branch, folder, stderr)) in [
        ("empty", &empty, ""),
        ("half", &half, "error: half a refusal\n"),
    ]
    .into_iter()
    .enumerate()
    {
        std::fs::write(&said, stderr).context("what the shim writes")?;
        harness.select_worktree_row(sidebar, &format!("ψ {branch}"))?;
        harness.send(sidebar, "d")?;
        harness.wait_for_text(sidebar, "the first dialog", |screen| {
            unwrapped(screen).contains(&first_question(branch))
        })?;
        harness.send(sidebar, "y")?;
        let footer = format!(
            "j54-{branch} {}",
            agentlemancer_e2e::per_words("was not removed", "was not deleted")
        );
        harness.wait_for_text(sidebar, "the failed removal's footer", |screen| {
            shows(screen, &footer)
        })?;
        let screen = harness.text(sidebar)?;
        if shows(&screen, FIELD) || shows(&screen, &second_question(branch)) {
            bail!("a signalled git is no refusal: no second dialog for {branch}:\n{screen}");
        }
        harness.send(sidebar, "!")?;
        let notices =
            harness.wait_for_text(sidebar, "the notice saying git was ended", |screen| {
                squash(screen).matches(&squash(signalled)).count() > 0
            })?;
        if shows(&notices, "no forced deletion is offered") || shows(&notices, FIELD) {
            bail!("a signal is no refusal, so no offer and no reason for none:\n{notices}");
        }
        harness.send(sidebar, "\u{1b}")?;
        if !folder.is_dir() || !project.listed(folder)? {
            bail!("{branch}: the folder and its registration are untouched");
        }
        if project.tip(branch)? != tips[n] {
            bail!("{branch}: the branch is untouched");
        }
    }
    let calls = std::fs::read_to_string(&log).context("the shim's log")?;
    if calls.lines().any(|line| line.contains("--force")) {
        bail!("--force is never run after a signalled git:\n{calls}");
    }
    if calls
        .lines()
        .filter(|line| line.contains("worktree remove"))
        .count()
        != 2
    {
        bail!("exactly the two plain removals were asked:\n{calls}");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_changed_status_bytes_or_a_lock_while_the_field_is_open_write_nothing() -> Result<()> {
    // W8.3: every gate and the byte-identical loss set re-checked at the typed confirmation.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-moved"))?;
    let moving = project.untracked("moving")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ moving")
    })?;

    // A path appears while the field is open.
    open_second(&harness, sidebar, "moving")?;
    std::fs::write(moving.join("late.txt"), "late\n").context("a new untracked file")?;
    submit(&harness, sidebar, "j54-moving")?;
    harness.wait_for_text(sidebar, "the changed-work refusal", |screen| {
        unwrapped(screen).contains("its uncommitted work changed since you confirmed")
    })?;
    if !moving.is_dir() || !project.listed(&moving)? {
        bail!("a changed loss set writes nothing");
    }

    // A lock taken while the field is open.
    open_second(&harness, sidebar, "moving")?;
    project
        .sandbox
        .git(&project.repo, &["worktree", "lock", &text(&moving)])?;
    submit(&harness, sidebar, "j54-moving")?;
    harness.wait_for_text(sidebar, "the lock refusal", |screen| {
        unwrapped(screen).contains("it is locked")
    })?;
    if !moving.is_dir() || !project.listed(&moving)? {
        bail!("a lock taken meanwhile writes nothing");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_changed_submodule_bytes_with_unchanged_status_and_paths_write_nothing() -> Result<()> {
    // W8.3: the loss set is re-checked byte for byte at the typed confirmation,
    // and git's `submodule status` bytes are part of it. A tag made in the submodule while the
    // field is open changes only the describe suffix of that line (`(heads/master)` → `(…)`): the
    // porcelain status stays empty and the populated path set stays `sub`, so only the raw
    // submodule bytes differ — and they alone must refuse.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-subbytes"))?;
    let (worktree, admin) = project.with_submodule("subbytes")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ subbytes")
    })?;
    let tip = project.tip("subbytes")?;
    open_second(&harness, sidebar, "subbytes")?;
    let status_before = project.sandbox.git(
        &worktree,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )?;
    let submodules_before = project.sandbox.git(&worktree, &["submodule", "status"])?;
    project
        .sandbox
        .git(&worktree.join("sub"), &["tag", "j54-moved-describe"])?;
    let status_after = project.sandbox.git(
        &worktree,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )?;
    let submodules_after = project.sandbox.git(&worktree, &["submodule", "status"])?;
    if status_before != status_after || !status_before.trim().is_empty() {
        bail!("test setup: git's status bytes must stay empty:\n{status_before}\n{status_after}");
    }
    if submodules_before == submodules_after || !submodules_after.contains(" sub ") {
        bail!(
            "test setup: only the submodule status bytes may change:\n{submodules_before}\n{submodules_after}"
        );
    }
    submit(&harness, sidebar, "j54-subbytes")?;
    harness.wait_for_text(sidebar, "the changed-work refusal", |screen| {
        unwrapped(screen).contains("its uncommitted work changed since you confirmed")
    })?;
    if !worktree.join("sub").join(".git").exists() || !admin.is_dir() {
        bail!("a changed submodule status must leave the folder and its private repository");
    }
    if !project.listed(&worktree)? {
        bail!("a changed submodule status must leave the registration");
    }
    if project.tip("subbytes")? != tip {
        bail!("a changed submodule status must leave the branch where it was");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_same_status_content_edit_is_the_accepted_residual_and_is_deleted() -> Result<()> {
    // W8.3's distinguishing case (M11, ADR-0055's amendment of 2026-11-06): rewriting a dirty
    // file's contents keeps its status line byte for byte, so the re-check does not see it and
    // the typed name deletes it. This is the named residual, not protection.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-same"))?;
    let same = project.dirty("same")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ same")
    })?;
    let before = project.sandbox.git(
        &same,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )?;
    open_second(&harness, sidebar, "same")?;
    std::fs::write(same.join("same.txt"), "different words, same status\n")
        .context("editing the dirty file again")?;
    let after = project.sandbox.git(
        &same,
        &["status", "--porcelain=v2", "--untracked-files=all"],
    )?;
    if before != after {
        bail!("test setup: the edit must keep git's status bytes:\n{before}\n{after}");
    }
    submit(&harness, sidebar, "j54-same")?;
    harness.wait_for("the worktree deleted with the unseen edit", |_| {
        Ok((!same.exists()).then_some(()))
    })?;
    if project.listed(&same)? {
        bail!("its registration goes too");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_at_40_columns_the_warnings_the_name_and_the_field_are_reachable() -> Result<()> {
    // W8.4: the existing wrapped, scrollable confirmation body at 40 columns — the question first,
    // the name directly above the fixed field.
    let harness = harness!(40);
    let project = Project::new(&harness.work_dir().with_file_name("j54-narrow"))?;
    let narrow = project.dirty("narrow")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ narrow")
    })?;
    let screen = open_second(&harness, sidebar, "narrow")?;
    let lines: Vec<&str> = screen.lines().collect();
    let field = lines
        .iter()
        .position(|line| line.contains("Type the worktree"))
        .context("the field's label is on screen")?;
    let above = lines[..field]
        .iter()
        .rev()
        .find(|line| !line.trim().trim_matches('│').trim().is_empty())
        .copied()
        .unwrap_or_default();
    if !above.contains("j54-narrow") {
        bail!("the full name is directly above the field: {above:?}\n{screen}");
    }
    submit(&harness, sidebar, "j54-narrow")?;
    harness.wait_for("the narrow worktree deleted", |_| {
        Ok((!narrow.exists()).then_some(()))
    })?;
    Ok(())
}

/// The text with every whitespace and the overlay's side border removed: a name or a sentence the
/// dialog hard-wrapped at any column still compares whole.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '│')
        .collect()
}

/// Whether `screen` holds `piece`, wrapped however the overlay wrapped it.
fn shows(screen: &str, piece: &str) -> bool {
    squash(screen).contains(&squash(piece))
}

/// Selects the linked worktree row (`ψ …`) by walking down from the first project header: a label
/// cannot name a row whose name is longer than the list is wide.
fn select_linked_row(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.select_first_crypt_header(sidebar)?;
    for _ in 0..8 {
        let screen = harness.sidebar(sidebar)?;
        let at = screen
            .selected_line()
            .map(|(at, line)| (at, line.contains('ψ')));
        if let Some((_, true)) = at {
            return Ok(());
        }
        harness.send(sidebar, "j")?;
        harness.wait_for("the selection to move down", |h| {
            let now = h.sidebar(sidebar)?;
            Ok((now.selected_line().map(|(at, _)| at) != at.map(|(at, _)| at)).then_some(()))
        })?;
    }
    bail!("no linked worktree row within reach of the first header")
}

/// Scrolls the second dialog's body down, one line at a time (`down`: `j` is a letter of the
/// name), until `piece` is on screen; the field's label must stay on screen at every step.
fn scroll_until(harness: &Harness, sidebar: u64, piece: &str) -> Result<String> {
    for _ in 0..80 {
        let screen = harness.text(sidebar)?;
        if !shows(&screen, FIELD) {
            bail!("the field's label left the screen while scrolling to {piece:?}:\n{screen}");
        }
        if shows(&screen, piece) {
            return Ok(screen);
        }
        harness.send(sidebar, "\u{1b}[B")?;
        harness.wait_for("the body to scroll", |h| {
            Ok((h.text(sidebar)? != screen).then_some(()))
        })?;
    }
    bail!("{piece:?} never came into view by scrolling")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_the_long_hostile_dialog_is_reachable_by_scrolling_at_40_columns_and_a_short_height()
-> Result<()> {
    // W8.4's hostile inputs: 40 columns, 14 rows, a 40-character folder name, 14
    // distinct paths (eight shown, `and 6 more`), a path name carrying an escape sequence, a
    // populated submodule, the branch line, the open-pane line and the Dead-Card line. The
    // question is first, the body scrolls with `down`, the field never leaves the screen.
    const BRANCH: &str = "wrapping-name-longer-than-the-dialog";
    let Some(harness) =
        Harness::start_with_mux_lua("config.initial_cols = 40\nconfig.initial_rows = 14")?
    else {
        return Ok(());
    };
    let project = Project::new(&harness.work_dir().with_file_name("j54-wide"))?;
    let (wide, _admin) = project.with_submodule(BRANCH)?;
    std::fs::write(wide.join(format!("{BRANCH}.txt")), "changed\n").context("modifying")?;
    std::fs::write(wide.join("staged.txt"), "staged\n").context("writing")?;
    project.sandbox.git(&wide, &["add", "staged.txt"])?;
    for n in 1..=11 {
        std::fs::write(wide.join(format!("u{n:02}.txt")), "untracked\n").context("writing")?;
    }
    // A path name carrying a clear-screen sequence: foreign text, never written to the terminal raw.
    std::fs::write(wide.join("evil\u{1b}[2Jred.txt"), "hostile\n").context("writing")?;
    // The first dialog's carried lines: an open pane in the worktree and one Dead Card in it.
    let pane = harness.spawn_pane(Placement::NewTab, &wide, &["/bin/sh"])?;
    harness.cli(&["set-tab-title", "--pane-id", &pane.to_string(), "ψ wide"])?;
    harness.write_transcript_in("j54-wide-dead", "the dead agent", &wide)?;
    harness.track(&["j54-wide-dead"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let tip = project.tip(BRANCH)?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the linked worktree row", |screen| {
        screen.contains('ψ')
    })?;
    select_linked_row(&harness, sidebar)?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog", |screen| {
        shows(screen, &first_question(BRANCH))
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        shows(screen, &second_question(BRANCH)) && shows(screen, FIELD)
    })?;

    // The body, top to bottom, one line at a time.
    scroll_until(&harness, sidebar, "1 modified · 1 staged · 12 untracked")?;
    // Pressing `j` or `k` types a letter, it scrolls nothing: the field gets them, the mismatch
    // line proves it below.
    scroll_until(&harness, sidebar, "red.txt")?;
    scroll_until(&harness, sidebar, "and 6 more")?;
    scroll_until(
        &harness,
        sidebar,
        "submodule sub — its repository and every commit only it holds",
    )?;
    scroll_until(
        &harness,
        sidebar,
        &format!("branch {BRANCH} is kept (not proven merged)"),
    )?;
    scroll_until(&harness, sidebar, "1 open pane stays: tab ψ wide")?;
    let bottom = scroll_until(
        &harness,
        sidebar,
        agentlemancer_e2e::per_words(
            "1 Dead Card in it is Buried with it",
            "1 dead row in it is hidden with it",
        ),
    )?;
    // The escape sequence in the path name was drawn as inert text: the dialog is intact.
    if !shows(&bottom, FIELD) {
        bail!("a hostile path name must not disturb the dialog:\n{bottom}");
    }
    // The full name sits directly above the field's label, however it wrapped.
    let name = format!("j54-{BRANCH}");
    let lines: Vec<&str> = bottom.lines().collect();
    let label = lines
        .iter()
        .position(|line| line.contains("Type the worktree"))
        .context("the field's label is on screen")?;
    let above: Vec<&str> = lines[..label]
        .iter()
        .copied()
        .filter(|line| !line.trim().trim_matches('│').trim().is_empty())
        .collect();
    let near = above[above.len().saturating_sub(3)..].join("");
    if !squash(&near).ends_with(&squash(&name)) {
        bail!("the full name is directly above the field: {near:?}\n{bottom}");
    }

    // The field is usable from here: `j` and `k` are letters (mismatch), the exact name deletes.
    submit(&harness, sidebar, "jk")?;
    harness.wait_for_text(sidebar, "a wrong name refused inline", |screen| {
        shows(screen, &format!("type \"{name}\" to delete it"))
    })?;
    clear(&harness, sidebar)?;
    if !wide.is_dir() || !project.listed(&wide)? {
        bail!("nothing is deleted before the exact name");
    }
    submit(&harness, sidebar, &name)?;
    harness.wait_for("the wide worktree's folder gone", |_| {
        Ok((!wide.exists()).then_some(()))
    })?;
    if project.listed(&wide)? || project.tip(BRANCH)? != tip || tip.is_none() {
        bail!("the registration goes, the unmerged branch stays at its tip");
    }
    harness
        .pane(pane)
        .context("the open pane in the deleted worktree stays open")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_the_second_dialog_carries_the_first_dialogs_lines_as_answered() -> Result<()> {
    // W8.4, ADR-0055's carried lines (D6): a squash-landed branch whose box the
    // operator flips with `space` before Yes, an open pane and a Dead Card in the worktree. The
    // second dialog shows exactly what the first showed when it was answered — the flipped box,
    // the pane line and the Dead-Card line — and the deletion honours the answer. A second
    // worktree answered without a flip carries the pre-checked box and its branch goes with it.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-carried"))?;
    let flipped = project.landed_dirty("flipped")?;
    let untouched = project.landed_dirty("untouched")?;
    let pane = harness.spawn_pane(Placement::NewTab, &flipped, &["/bin/sh"])?;
    harness.cli(&["set-tab-title", "--pane-id", &pane.to_string(), "ψ flipped"])?;
    harness.write_transcript_in("j54-flipped-dead", "the dead agent", &flipped)?;
    harness.track(&["j54-flipped-dead"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let flipped_tip = project.tip("flipped")?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ flipped") && screen.contains("ψ untouched")
    })?;

    // The flipped answer: unchecked in the first dialog, unchecked in the second.
    harness.select_worktree_row(sidebar, "ψ flipped")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog, box pre-checked", |screen| {
        shows(screen, &first_question("flipped"))
            && shows(
                screen,
                "[x] also delete branch flipped (merged: landed on main)",
            )
    })?;
    harness.send(sidebar, " ")?;
    harness.wait_for_text(sidebar, "the box flipped", |screen| {
        shows(
            screen,
            "[ ] also delete branch flipped (merged: landed on main)",
        )
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        shows(screen, &second_question("flipped")) && shows(screen, FIELD)
    })?;
    let carried = [
        "[ ] also delete branch flipped (merged: landed on main)",
        "1 open pane stays: tab ψ flipped",
        agentlemancer_e2e::per_words(
            "1 Dead Card in it is Buried with it",
            "1 dead row in it is hidden with it",
        ),
    ];
    // Reach each carried line, scrolling the body as far as the window needs.
    for line in carried {
        scroll_until(&harness, sidebar, line)?;
    }
    let bottom = harness.text(sidebar)?;
    if shows(&bottom, "[x] also delete branch flipped") {
        bail!("the second dialog must carry the answered (unchecked) box:\n{bottom}");
    }
    submit(&harness, sidebar, "j54-flipped")?;
    harness.wait_for("the flipped worktree's folder gone", |_| {
        Ok((!flipped.exists()).then_some(()))
    })?;
    if project.listed(&flipped)? || project.tip("flipped")? != flipped_tip || flipped_tip.is_none()
    {
        bail!("the unchecked branch is kept at its tip while the registration goes");
    }
    harness
        .pane(pane)
        .context("the open pane in the deleted worktree stays open")?;

    // The untouched answer: pre-checked in both dialogs, and the branch goes with the worktree.
    harness.select_worktree_row(sidebar, "ψ untouched")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog, box pre-checked", |screen| {
        shows(screen, &first_question("untouched"))
            && shows(
                screen,
                "[x] also delete branch untouched (merged: landed on main)",
            )
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        shows(screen, &second_question("untouched")) && shows(screen, FIELD)
    })?;
    scroll_until(
        &harness,
        sidebar,
        "[x] also delete branch untouched (merged: landed on main)",
    )?;
    submit(&harness, sidebar, "j54-untouched")?;
    harness.wait_for("the untouched worktree's folder gone", |_| {
        Ok((!untouched.exists()).then_some(()))
    })?;
    harness.wait_for("the checked branch deleted", |_| {
        Ok(project.tip("untouched")?.is_none().then_some(()))
    })?;
    Ok(())
}

impl Project {
    /// Moves `branch` to a new commit with the same tree on top of its tip (so no status byte of
    /// its worktree changes) and returns the new tip.
    fn move_tip(&self, branch: &str) -> Result<String> {
        let new = self
            .sandbox
            .git(
                &self.repo,
                &[
                    "commit-tree",
                    &format!("{branch}^{{tree}}"),
                    "-p",
                    branch,
                    "-m",
                    "moved",
                ],
            )?
            .trim()
            .to_owned();
        self.sandbox.git(
            &self.repo,
            &["update-ref", &format!("refs/heads/{branch}"), &new],
        )?;
        Ok(new)
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_branch_tip_that_moves_after_the_first_dialog_keeps_the_branch_through_the_forced_deletion()
-> Result<()> {
    // W8.5, Operator ruling O1: the first dialog's branch answer (checked at the tip it showed) is
    // the only consent the forced deletion carries — neither rebuilt from later facts nor widened
    // to the tip of the moment. Two squash-landed dirty worktrees, both answered Yes with the
    // pre-checked box: in `early` the branch tip moves between the first dialog's opening and its
    // Yes (the plain attempt's own plan keeps the branch), in `late` it moves while the second
    // dialog is open (the typed re-plan keeps it). In both the second dialog still shows the box
    // as answered, the typed name deletes the worktree, and the branch stays at the tip it has
    // moved to — ADR-0043's "a moved tip keeps the branch".
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-moved"))?;
    let early = project.landed_dirty("early")?;
    let late = project.landed_dirty("late")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ early") && screen.contains("ψ late")
    })?;

    // Moved before Yes.
    harness.select_worktree_row(sidebar, "ψ early")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog, box pre-checked", |screen| {
        shows(screen, &first_question("early"))
            && shows(
                screen,
                "[x] also delete branch early (merged: landed on main)",
            )
    })?;
    let early_tip = project.move_tip("early")?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        shows(screen, &second_question("early")) && shows(screen, FIELD)
    })?;
    scroll_until(
        &harness,
        sidebar,
        "[x] also delete branch early (merged: landed on main)",
    )?;
    submit(&harness, sidebar, "j54-early")?;
    harness.wait_for("the early worktree's folder gone", |_| {
        Ok((!early.exists()).then_some(()))
    })?;
    if project.listed(&early)? || project.tip("early")? != Some(early_tip) {
        bail!("the registration goes; the branch stays at the tip it moved to");
    }

    // Moved while the second dialog is open.
    harness.select_worktree_row(sidebar, "ψ late")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "the first dialog, box pre-checked", |screen| {
        shows(screen, &first_question("late"))
            && shows(
                screen,
                "[x] also delete branch late (merged: landed on main)",
            )
    })?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the second dialog after git's refusal", |screen| {
        shows(screen, &second_question("late")) && shows(screen, FIELD)
    })?;
    let late_tip = project.move_tip("late")?;
    scroll_until(
        &harness,
        sidebar,
        "[x] also delete branch late (merged: landed on main)",
    )?;
    submit(&harness, sidebar, "j54-late")?;
    harness.wait_for("the late worktree's folder gone", |_| {
        Ok((!late.exists()).then_some(()))
    })?;
    if project.listed(&late)? || project.tip("late")? != Some(late_tip) {
        bail!("the registration goes; the branch stays at the tip it moved to");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_living_agent_arriving_while_the_field_is_open_refuses_the_deletion() -> Result<()> {
    // W8.3, D8.9: every gate is re-run at the typed confirmation on the cockpit's latest
    // observation. The agent arrives while the field is open; the journey waits until the cockpit
    // has gathered twice since (a snapshot begun after the second `since` saw the first), so the
    // refusal is the gate working, not a race the test hopes to win.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-arrival"))?;
    let arrival = project.untracked("arrival")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let trace = harness.work_dir().join("j54-arrival-trace.jsonl");
    let sidebar = start_traced_agentlemancer(&harness, &trace)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        screen.contains("ψ arrival")
    })?;
    open_second(&harness, sidebar, "arrival")?;

    let agent = harness.start_fixture_in(Placement::NewTab, "j54-arrival", &arrival)?;
    harness.send_line(agent, "prompt the arriving agent")?;
    for _ in 0..2 {
        let since = unix_millis_now()?;
        harness.wait_for("a snapshot begun after the agent arrived", |_| {
            Ok((trace_reading(&trace, since)? != TraceReading::NoSnapshotAfter).then_some(()))
        })?;
    }

    let tip = project.tip("arrival")?;
    submit(&harness, sidebar, "j54-arrival")?;
    harness.wait_for_text(sidebar, "the living-agent refusal", |screen| {
        unwrapped(screen).contains(agentlemancer_e2e::per_words(
            "Slay it first",
            "Quit it first",
        ))
    })?;
    if !arrival.is_dir()
        || !arrival.join("scratch.txt").is_file()
        || !project.listed(&arrival)?
        || project.tip("arrival")? != tip
    {
        bail!("a living agent arriving meanwhile writes nothing");
    }
    harness
        .pane(agent)
        .context("the arriving agent's pane is untouched")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j54_a_basename_that_is_not_text_is_never_offered_the_forced_deletion() -> Result<()> {
    // ADR-0055 / D8.4: the typed identity is the raw basename; the folder `j54-bytes-\xff`
    // cannot be typed, and a lossy `j54-bytes-\u{fffd}` must never stand in for it. Measured on the
    // built cockpit: such a folder is refused by `d` before git runs at all (the repository probe
    // cannot parse a non-UTF-8 toplevel: `could not tell whether … is a linked worktree`), so no
    // dialog of either kind opens. This guard passes today and must keep passing: whatever a later
    // slice does about that earlier refusal, the folder is never deleted by a typed surrogate. The
    // second line of defence, `offer_force`'s `its name is not valid text`, is an inline case.
    let harness = harness!(COLS);
    let project = Project::new(&harness.work_dir().with_file_name("j54-bytes"))?;
    let ordinary = project.dirty("bytes")?;
    let raw = project
        .sandbox
        .root()
        .join(OsStr::from_bytes(b"j54-bytes-\xff"));
    std::fs::rename(&ordinary, &raw).context("renaming the folder to a non-text name")?;
    // The admin entry's pointer follows the folder, as `git worktree move` would write it.
    let mut pointer = raw.as_os_str().as_bytes().to_vec();
    pointer.extend_from_slice(b"/.git\n");
    std::fs::write(
        project
            .repo
            .join(".git")
            .join("worktrees")
            .join("j54-bytes")
            .join("gitdir"),
        pointer,
    )
    .context("repointing the admin entry")?;
    let listing = project
        .sandbox
        .git_output(&project.repo, &["worktree", "list", "--porcelain", "-z"])?;
    if !listing
        .stdout
        .windows(b"j54-bytes-\xff".len())
        .any(|window| window == b"j54-bytes-\xff")
    {
        bail!("test setup: git must list the folder under its raw name: {listing:?}");
    }
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the linked worktree row", |screen| {
        screen.contains('ψ')
    })?;
    select_linked_row(&harness, sidebar)?;
    harness.send(sidebar, "d")?;
    let screen = harness.wait_for_text(sidebar, "the refusal before any dialog", |screen| {
        unwrapped(screen).contains("linked worktree")
            || unwrapped(screen).contains("its name is not valid text")
    })?;
    let words = unwrapped(&screen);
    if words.contains(FIELD)
        || words.contains("Delete the worktree \"j54-bytes-")
        || words.contains("and its uncommitted work?")
    {
        bail!("no dialog may open for a basename that is not text:\n{screen}");
    }
    if !raw.is_dir() {
        bail!("a basename that is not text is never deleted:\n{screen}");
    }
    Ok(())
}
