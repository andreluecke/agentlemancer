//! J12/J13 — the debt Arc 2 (`ADR-0020`) parked, closed: agentlemancer's one destructive git write,
//! driven through a **real** git repository and linked worktree, through a **running** agentlemancer,
//! rather than only at the adapter level (`agentlemancer-system/tests/worktree_remove_adapter.rs`).
//!
//! `ADR-0021` records why these two journeys are built on
//! [`agentlemancer_e2e::playground::Playground`] rather than [`agentlemancer_e2e::Harness`] (every other
//! journey in this crate's own choice): `Playground::spawn_agent` is the one seam this arc's own
//! acceptance criteria (A2) name by exact method and call site, and driving the archive dialog
//! through it is what actually exercises the folder parameter this arc adds — a Harness-based
//! journey would prove nothing about it.
//!
//! `Playground` is deliberately **not** `Drop`-cleaned (`playground.rs`'s own module doc: it is
//! built to outlive the process that made it, for `gentle-qa`), so [`AutoDown`] supplies the
//! guarantee every other journey's `Harness` gets for free — teardown runs even when an assertion
//! panics mid-journey.
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```

use std::ops::{Deref, DerefMut};
use std::path::Path;

use agentlemancer_e2e::git_fixture::GitFixture;
use agentlemancer_e2e::playground::{Playground, StubHarness, UpOptions, decode_keyspec};
use agentlemancer_e2e::{
    SidebarScreen, attention_rows, crypt_tree, is_crypt_header, keys_to_first_crypt_header,
    quiet_rows,
};
use anyhow::{Context as _, Result, bail};

/// Runs `Playground::down` even when the journey panics mid-assertion — see this module's own
/// doc for why `Playground` itself does not.
struct AutoDown(Option<Playground>);

impl AutoDown {
    fn new(playground: Playground) -> Self {
        Self(Some(playground))
    }
}

impl Deref for AutoDown {
    type Target = Playground;

    fn deref(&self) -> &Playground {
        match &self.0 {
            Some(playground) => playground,
            None => unreachable!("AutoDown's Playground is only ever taken in Drop"),
        }
    }
}

impl DerefMut for AutoDown {
    fn deref_mut(&mut self) -> &mut Playground {
        match &mut self.0 {
            Some(playground) => playground,
            None => unreachable!("AutoDown's Playground is only ever taken in Drop"),
        }
    }
}

impl Drop for AutoDown {
    fn drop(&mut self) {
        if let Some(playground) = self.0.take() {
            let _ = playground.down();
        }
    }
}

/// The skip guard every journey in this crate opens with — `Playground::up_or_skip`'s own
/// `Ok(None)` means "no `WezTerm` here", already reported on stderr;
/// [`agentlemancer_e2e::REQUIRE_VAR`] turns that into a failure instead (checked by
/// `Playground::up_or_skip` itself).
macro_rules! playground {
    ($options:expr) => {
        match Playground::up_or_skip($options)? {
            Some(playground) => AutoDown::new(playground),
            None => return Ok(()),
        }
    };
}

/// `git`'s own answer to whether `refs/heads/<branch>` still exists in `fixture.repo` — the
/// D4/D11 survival check C3 names, run through [`GitFixture::git_succeeds`] so it shares this
/// fixture's own hermetic isolation rather than trusting whatever git config the test process
/// inherited.
fn branch_survives(fixture: &GitFixture, branch: &str) -> Result<bool> {
    fixture.git_succeeds(
        &fixture.repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
}

/// `git`'s own answer to whether `fixture.repo` is still an operational repository — the D4
/// survival check C3 names.
fn repo_survives(fixture: &GitFixture) -> Result<bool> {
    fixture.git_succeeds(&fixture.repo, &["rev-parse", "--git-dir"])
}

/// The selected line of the sidebar and its index, read off the selection tint
/// ([`SidebarScreen`]), or `None` while nothing wears it.
fn selection(playground: &Playground, sidebar: u64) -> Result<Option<(usize, String)>> {
    let text = playground.screen(sidebar)?;
    let escaped = playground.screen_escaped(sidebar)?;
    Ok(SidebarScreen::read(text, &escaped).and_then(|screen| {
        screen
            .selected_line()
            .map(|(at, line)| (at, line.to_owned()))
    }))
}

/// Moves the sidebar's selection onto the only Card, a **Dead** one: its quiet agent row under
/// its worktree (`ADR-0037`). ADR-0043 makes the offer only over a Card that is
/// Dead — a living agent still works in the worktree — so these journeys Bury a Dead Session
/// (EDITED Arc 19 slice 2). The first project header is reached by keys
/// ([`keys_to_first_crypt_header`]) and confirmed, then `j` moves down one confirmed row at a
/// time until the selected line is the Card's.
fn select_dead_card(playground: &Playground, sidebar: u64) -> Result<()> {
    let screen = playground.wait_for_text(sidebar, "the Dead Session's agent row", |text| {
        quiet_rows(text)
            .iter()
            .any(|row| row.contains("qa session"))
    })?;
    playground.send_to_sidebar(&keys_to_first_crypt_header(&screen))?;
    let (mut at, _) = playground.wait_for("the first project header selected", || {
        Ok(selection(playground, sidebar)?.filter(|(_, line)| is_crypt_header(line)))
    })?;
    for _ in 0..screen.lines().count() {
        playground.send_to_sidebar("j")?;
        let (next, line) = playground.wait_for("the selection to move down one row", || {
            Ok(selection(playground, sidebar)?.filter(|(row, _)| *row > at))
        })?;
        if line.contains("qa session") {
            return Ok(());
        }
        at = next;
    }
    bail!("no row below the first project header was the Dead Session's:\n{screen}")
}

/// Whether the sidebar shows the Session Buried, independently of any dialog (R12): the
/// repository's project stays drawn — projects and worktrees are observed from git, not derived
/// from Cards (`ADR-0031`) — with no attention count on its header, and no agent row (a section's
/// or the tree's) carries the Card's own title (the playground's `qa session <id>`). The footer's
/// news may still name it.
fn card_left_the_sidebar(text: &str) -> bool {
    crypt_tree(text)
        .lines()
        .any(|line| is_crypt_header(line) && line.trim_end().ends_with("repo❯"))
        && !attention_rows(text)
            .into_iter()
            .chain(quiet_rows(text))
            .any(|line| line.contains("qa session"))
}

/// A6's own basename rule: the dialog and the survival checks below both name the worktree by
/// its last path component, never the full path.
fn basename(path: &Path) -> Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .with_context(|| format!("{} has no file name", path.display()))
}

// ---------------------------------------------------------------------------------------
// J12 — the destructive path (A3)
// ---------------------------------------------------------------------------------------

/// Bury the last Card in a real linked worktree, answer the archive offer `y`, and prove the
/// worktree is gone while the repository and its branch are not (`ADR-0020`'s D4/D11, proven end
/// to end for the first time — `ADR-0021`).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j12_the_destructive_path() -> Result<()> {
    let mut playground = playground!(&UpOptions::default());

    let git_root = playground.work_dir().join("j12-git");
    let fixture = GitFixture::build(&git_root)
        .with_context(|| format!("building the git fixture under {}", git_root.display()))?;
    let worktree_name = basename(&fixture.worktree)?;

    playground
        .spawn_agent_in(StubHarness::Claude, true, &fixture.worktree)
        .context("seeding a Dead claude stub Session inside the fixture's linked worktree")?;

    let sidebar = playground.sidebar()?;
    select_dead_card(&playground, sidebar)?;

    playground.send_to_sidebar("b")?;

    let dialog_text = format!("Delete the worktree \"{worktree_name}\"? Yes / No");
    playground.wait_for_text(
        sidebar,
        "the archive offer, naming the worktree's own basename",
        |text| text.contains(&dialog_text),
    )?;

    playground.send_to_sidebar("y")?;

    playground.wait_for_text(sidebar, "the archive dialog to close", |text| {
        !text.contains(&dialog_text)
    })?;

    // R12: the sidebar must independently report the Session Buried — never inferred from the
    // dialog having appeared and closed, which would pass even if `y` removed the worktree
    // without ever persisting the Bury itself.
    playground.wait_for_text(
        sidebar,
        "the Session to be Buried (its Card leaves the sidebar)",
        card_left_the_sidebar,
    )?;

    playground.wait_for("the worktree directory to be gone from disk", || {
        Ok((!fixture.worktree.exists()).then_some(()))
    })?;

    if !repo_survives(&fixture)? {
        bail!(
            "the main checkout {} must still be an operational repository after the archive",
            fixture.repo.display()
        );
    }
    if !branch_survives(&fixture, &fixture.branch)? {
        bail!(
            "the branch {:?} must survive an archive — `ADR-0020`'s D11 promises the branch \
             itself is never deleted",
            fixture.branch
        );
    }

    // ADR-0043 (L21) supersedes ADR-0020 D12: the offer's removal is a removal, and leaves
    // nothing for `u` to undo — the Card stays Buried (EDITED Arc 19 slice 2).
    playground.send_to_sidebar("u")?;
    playground.wait_for_text(sidebar, "u to undo nothing after the removal", |text| {
        text.contains("nothing to undo")
    })?;
    let after_undo = playground.screen(sidebar)?;
    if !card_left_the_sidebar(&after_undo) {
        bail!("`u` after the offer's removal must leave the Card Buried:\n{after_undo}");
    }

    Ok(())
}

// ---------------------------------------------------------------------------------------
// J13 — the refusal path (A4)
// ---------------------------------------------------------------------------------------

/// Bury the last Card in a worktree whose `HEAD` is detached and carries a commit no ref holds:
/// no dialog opens, the worktree survives, and the reason is reachable in the notices overlay
/// (`ADR-0020`'s D10, proven end to end for the first time — `ADR-0021`).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j13_the_refusal_path() -> Result<()> {
    let mut playground = playground!(&UpOptions::default());

    let git_root = playground.work_dir().join("j13-git");
    let fixture = GitFixture::build(&git_root)
        .with_context(|| format!("building the git fixture under {}", git_root.display()))?;
    fixture
        .detach_worktree_head_with_unreferenced_commit()
        .context("detaching the fixture worktree's own HEAD with one unreferenced commit")?;

    playground
        .spawn_agent_in(StubHarness::Claude, true, &fixture.worktree)
        .context("seeding a Dead claude stub Session inside the fixture's linked worktree")?;

    let sidebar = playground.sidebar()?;
    select_dead_card(&playground, sidebar)?;

    playground.send_to_sidebar("b")?;

    // Buried first, provably: the Card leaves the sidebar. No dialog ever gets the chance to
    // appear, so this is also the one screen capture C2 asks the "dialog absent" assertion to be
    // taken from — a later, separate read would leave a window in which a dialog could have opened
    // and closed between the two reads.
    let after_bury = playground.wait_for_text(
        sidebar,
        "the Session to be Buried (its Card leaves the sidebar)",
        card_left_the_sidebar,
    )?;

    if after_bury.contains("Delete the worktree \"") {
        bail!(
            "the archive dialog must never open when D10's gate is unsafe, but the screen at the \
             moment the Bury settled read:\n{after_bury}"
        );
    }

    if !fixture.worktree.exists() {
        bail!(
            "the worktree {} must survive a refused archive",
            fixture.worktree.display()
        );
    }

    let bang = decode_keyspec(&["!".to_owned()])?;
    playground.send_to_sidebar(&bang)?;
    playground.wait_for_text(
        sidebar,
        "the notices overlay naming the detached-HEAD refusal",
        |text| {
            unwrapped(text).contains(
                "HEAD is detached and carries 1 commit(s) no branch, tag, or remote holds",
            )
        },
    )?;

    Ok(())
}

/// Collapses every run of whitespace — **newlines included** — to a single space, so a screen
/// assertion tests *what agentlemancer said* rather than *where the terminal broke it*.
///
/// The private mux is fixed at 100 columns (`initial_cols`, `agentlemancer_e2e`'s own config) and both
/// journeys take `UpOptions::default()`, so a notice body longer than that soft-wraps. The
/// detached-HEAD refusal's body is 159 characters and the phrase this journey asserts occupies
/// columns 48..120 of it, which means a plain `str::contains` against `wezterm cli get-text` is
/// **structurally false at every width this playground can produce** — the observed split falls
/// between `no branch,` and `tag,`.
///
/// A soft wrap is a property of the viewport, not of the program under test, so normalizing it
/// away is what makes the assertion honest — it is deliberately NOT a weakening: the full
/// 72-character phrase must still appear, contiguously, in the collapsed text, and the journey
/// keeps the same 100-column geometry every other journey runs at (operator ruling R18; the
/// original wrap-blind predicate was the operator's own R2, and both the coder and the critic
/// independently measured it unsatisfiable before it was corrected).
fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
