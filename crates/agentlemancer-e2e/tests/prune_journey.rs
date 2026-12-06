//! **J55 — `P` prunes a repository's stale worktree registrations** (Arc 21 slice 1, #6:
//! W6.1–W6.3; `ADR-0056`).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide (M, the list alone),
//! over one repository, `j55`, whose linked worktrees are `j55-<branch>`. Folders are moved away
//! outside git, as a temp-dir cleanup would, leaving registrations git lists `prunable`:
//! - repeated gathers prune nothing; `P` on the project's header previews every eligible stale
//!   registration of the repository (never a locked one or one whose folder is there), asks
//!   `Prune stale worktree registrations in "j55"?` defaulting to No; `enter` (No) and `esc` write
//!   nothing; `y` prunes, the listing refreshes, the footer says `Pruned 2 registrations`; no
//!   folder, branch or `state.json` byte is touched, the earlier Bury's `u` still undoes it (W6.1,
//!   W6.3);
//! - a set that changed between the preview and Yes — a folder back, another gone — writes
//!   nothing and refuses visibly; a `prunable` registration whose folder is there refuses the whole
//!   prune before any question (W6.2);
//! - the preview marks its answer (`[No]` on opening): `tab`, `left` and `right` move it and write
//!   nothing, `enter` answers the marked one, a re-opened preview starts on `[No]` (W6.3);
//! - `P` anywhere but a repository's header says why, and `?` names `P prune registrations` (W6.3).
//!
//! The repository is built by `git_fixture::GitSandbox`. `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, window_cols_lua, worktree_row};
use anyhow::{Context as _, Result, bail};

macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// M at the list's cap.
const COLS: u16 = 92;

const QUESTION: &str = "Prune stale worktree registrations in \"j55\"?";
const REFUSED: &str = "Registrations could not be pruned";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn unwrapped(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
    /// Where folders are moved to when they "disappear".
    away: PathBuf,
}

impl Project {
    fn new(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let repo = sandbox.root().join("j55");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        let away = sandbox.root().join("away");
        std::fs::create_dir_all(&away).context("creating the away folder")?;
        Ok(Self {
            sandbox,
            repo,
            away,
        })
    }

    fn worktree(&self, branch: &str) -> PathBuf {
        self.sandbox.root().join(format!("j55-{branch}"))
    }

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

    /// Moves `j55-<branch>`'s folder away, outside git.
    fn vanish(&self, branch: &str) -> Result<()> {
        std::fs::rename(self.worktree(branch), self.away.join(branch)).context("moving away")
    }

    /// Moves it back: a valid checkout again.
    fn restore(&self, branch: &str) -> Result<()> {
        std::fs::rename(self.away.join(branch), self.worktree(branch)).context("moving back")
    }

    /// `git worktree list --porcelain`, whole.
    fn listing(&self) -> Result<String> {
        self.sandbox
            .git(&self.repo, &["worktree", "list", "--porcelain"])
    }

    fn listed(&self, branch: &str) -> Result<bool> {
        let wanted = format!("worktree {}", text(&self.worktree(branch)));
        Ok(self.listing()?.lines().any(|line| line == wanted))
    }

    fn refs(&self) -> Result<String> {
        self.sandbox.git(
            &self.repo,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads",
            ],
        )
    }
}

fn buried(harness: &Harness, session: &str) -> Result<bool> {
    let store =
        agentlemancer_store::Store::open(harness.data_dir()).context("opening the store")?;
    let tracking = store.load().context("loading state.json")?;
    Ok(tracking.is_buried(&CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }))
}

/// `P` on the project's header, and the screen once the preview's question is up.
fn preview(harness: &Harness, sidebar: u64) -> Result<String> {
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "P")?;
    harness.wait_for_text(sidebar, "the prune preview", |screen| {
        unwrapped(screen).contains(QUESTION)
    })
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_p_previews_every_stale_registration_no_writes_nothing_and_yes_prunes_and_refreshes()
-> Result<()> {
    // W6.1, W6.3.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j55"))?;
    project.add("gone-a")?;
    project.add("gone-b")?;
    let locked = project.add("held")?;
    let present = project.add("present")?;
    std::fs::write(present.join("scratch.txt"), "mine\n").context("work in present")?;
    project.sandbox.git(
        &project.repo,
        &["worktree", "lock", "--reason", "keep", &text(&locked)],
    )?;
    project.vanish("gone-a")?;
    project.vanish("gone-b")?;
    project.vanish("held")?;
    // A Dead Card in the main checkout, Buried below: an unrelated undo slot prune must leave.
    harness.write_transcript_in("j55-spare", "the spare dead agent", &project.repo)?;
    harness.track(&["j55-spare"])?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let listing = project.listing()?;
    let refs = project.refs()?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "every worktree row", |screen| {
        ["ψ gone-a", "ψ gone-b", "ψ held", "ψ present"]
            .iter()
            .all(|label| worktree_row(screen, label).is_some())
    })?;
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for_text(sidebar, "the Bury's undo offer", |screen| {
        screen.contains("u to undo")
    })?;
    let state = std::fs::read(harness.data_dir().join("state.json")).context("state.json")?;
    // Observation is read-only: every gather so far pruned nothing.
    if project.listing()? != listing {
        bail!("a gather must never prune");
    }

    // The preview: both gone registrations, neither the locked one nor the present one.
    let screen = unwrapped(&preview(&harness, sidebar)?);
    for shown in ["j55-gone-a", "j55-gone-b"] {
        if !screen.contains(shown) {
            bail!("the preview lists {shown}:\n{screen}");
        }
    }
    let question_at = screen.find(QUESTION).unwrap_or(0);
    let body = &screen[question_at..];
    if body.contains("j55-held") || body.contains("j55-present") {
        bail!("a locked or present registration is never a candidate:\n{screen}");
    }
    // `enter` answers the default, No.
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the preview closed", |screen| {
        !unwrapped(screen).contains(QUESTION)
    })?;
    // `esc` cancels.
    preview(&harness, sidebar)?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the preview closed", |screen| {
        !unwrapped(screen).contains(QUESTION)
    })?;
    if project.listing()? != listing {
        bail!("No and esc write nothing");
    }

    // Yes: pruned, refreshed, counted from the read-back.
    preview(&harness, sidebar)?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the compact result", |screen| {
        unwrapped(screen).contains("Pruned 2 registrations")
    })?;
    if project.listed("gone-a")? || project.listed("gone-b")? {
        bail!("both stale registrations are pruned");
    }
    if !project.listed("held")? || !project.listed("present")? {
        bail!("the locked and the present registrations stay");
    }
    if project.refs()? != refs {
        bail!("no branch is touched");
    }
    if std::fs::read_to_string(present.join("scratch.txt"))
        .ok()
        .as_deref()
        != Some("mine\n")
        || !project.away.join("gone-a").is_dir()
        || !project.away.join("held").is_dir()
    {
        bail!("no folder is touched");
    }
    if std::fs::read(harness.data_dir().join("state.json")).context("state.json")? != state {
        bail!("prune never writes state.json");
    }
    harness.wait_for_text(sidebar, "the listing refreshed", |screen| {
        worktree_row(screen, "ψ gone-b").is_none() && worktree_row(screen, "ψ held").is_some()
    })?;
    // The unrelated undo slot is untouched: `u` still undoes the Bury.
    harness.send(sidebar, "u")?;
    harness.wait_for("the Bury undone", |harness| {
        Ok((!buried(harness, "j55-spare")?).then_some(()))
    })?;
    Ok(())
}

/// The preview's answer line with `answer` bracketed and the other not: `[No]` by default.
fn marked(screen: &str, answer: &str) -> bool {
    let words = unwrapped(screen);
    let other = if answer == "Yes" { "No" } else { "Yes" };
    words.contains(&format!("[{answer}]")) && !words.contains(&format!("[{other}]"))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_the_marked_answer_moves_with_tab_and_the_arrows_and_enter_answers_it() -> Result<()> {
    // W6.3 (human answer Q7, D5): the preview starts on `[No]`; `tab`, `left` and
    // `right` move the marked answer and write nothing; `enter` on `[No]` closes writing nothing,
    // `enter` on `[Yes]` prunes; `esc` cancels whatever is marked.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j55-answer"))?;
    project.add("gone-a")?;
    project.add("gone-b")?;
    project.vanish("gone-a")?;
    project.vanish("gone-b")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree rows", |screen| {
        worktree_row(screen, "ψ gone-a").is_some() && worktree_row(screen, "ψ gone-b").is_some()
    })?;
    let wait_marked = |answer: &'static str| -> Result<String> {
        harness.wait_for_text(sidebar, "the marked answer", move |screen| {
            marked(screen, answer)
        })
    };
    let listing = project.listing()?;

    // Default: No is marked, and the key line names how to move.
    let screen = preview(&harness, sidebar)?;
    if !marked(&screen, "No") || !unwrapped(&screen).contains("tab/left/right choose") {
        bail!("the preview starts on [No] and names its keys:\n{screen}");
    }
    // `tab` moves to Yes and back; the arrows are idempotent; nothing is written meanwhile.
    harness.send(sidebar, "\t")?;
    wait_marked("Yes")?;
    harness.send(sidebar, "\t")?;
    wait_marked("No")?;
    harness.send(sidebar, "\u{1b}[D")?;
    wait_marked("Yes")?;
    harness.send(sidebar, "\u{1b}[D")?;
    wait_marked("Yes")?;
    harness.send(sidebar, "\u{1b}[C")?;
    wait_marked("No")?;
    if project.listing()? != listing {
        bail!("moving the marked answer writes nothing");
    }

    // Enter on [No] closes and writes nothing.
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the preview closed", |screen| {
        !unwrapped(screen).contains(QUESTION)
    })?;
    if project.listing()? != listing {
        bail!("enter on [No] writes nothing");
    }

    // A re-opened preview starts on No again; esc cancels even when Yes is marked.
    let screen = preview(&harness, sidebar)?;
    if !marked(&screen, "No") {
        bail!("a re-opened preview starts on [No]:\n{screen}");
    }
    harness.send(sidebar, "\t")?;
    wait_marked("Yes")?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the preview closed", |screen| {
        !unwrapped(screen).contains(QUESTION)
    })?;
    if project.listing()? != listing {
        bail!("esc with [Yes] marked writes nothing");
    }

    // Enter on [Yes] prunes both.
    preview(&harness, sidebar)?;
    harness.send(sidebar, "\u{1b}[D")?;
    wait_marked("Yes")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the compact result", |screen| {
        unwrapped(screen).contains("Pruned 2 registrations")
    })?;
    if project.listed("gone-a")? || project.listed("gone-b")? {
        bail!("enter on [Yes] prunes both stale registrations");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_a_set_that_changed_before_yes_writes_nothing_and_refuses_visibly() -> Result<()> {
    // W6.2: a folder back (no longer stale) and another gone (a new candidate) between the preview
    // and Yes.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j55-moved"))?;
    project.add("back")?;
    project.add("stays")?;
    project.add("later")?;
    project.vanish("back")?;
    project.vanish("stays")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree rows", |screen| {
        worktree_row(screen, "ψ back").is_some() && worktree_row(screen, "ψ later").is_some()
    })?;

    // A folder comes back before Yes.
    preview(&harness, sidebar)?;
    project.restore("back")?;
    let listing = project.listing()?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the refusal", |screen| {
        unwrapped(screen).contains(REFUSED)
    })?;
    if project.listing()? != listing || !project.listed("stays")? {
        bail!("a changed set writes nothing, not even the unchanged candidate");
    }

    // Another goes before Yes: never silently enlarged.
    preview(&harness, sidebar)?;
    project.vanish("later")?;
    let listing = project.listing()?;
    harness.send(sidebar, "y")?;
    harness.wait_for_text(sidebar, "the refusal", |screen| {
        unwrapped(screen).contains(REFUSED)
    })?;
    if project.listing()? != listing {
        bail!("a grown set writes nothing");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_a_prunable_registration_whose_folder_is_there_refuses_the_whole_prune() -> Result<()> {
    // W6.2: git would prune an entry whose path holds an empty folder (worktree_prune.rs); the
    // survey cannot show it as gone and a repository-wide prune cannot leave it out.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j55-empty"))?;
    project.add("gone")?;
    let emptied = project.add("emptied")?;
    project.vanish("gone")?;
    project.vanish("emptied")?;
    std::fs::create_dir(&emptied).context("an empty folder at the path")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let listing = project.listing()?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree rows", |screen| {
        worktree_row(screen, "ψ gone").is_some() && worktree_row(screen, "ψ emptied").is_some()
    })?;
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "P")?;
    let screen = harness.wait_for_text(sidebar, "the refusal", |screen| {
        unwrapped(screen).contains(REFUSED)
    })?;
    if unwrapped(&screen).contains(QUESTION) {
        bail!("no question is asked over a set agentlemancer cannot show:\n{screen}");
    }
    if project.listing()? != listing || !emptied.is_dir() {
        bail!("nothing is written");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_p_elsewhere_says_why_and_the_key_map_names_it() -> Result<()> {
    // W6.3: R's refusal pattern, the same words in both modes; `?` names the key.
    let harness = harness!();
    let project = Project::new(&harness.work_dir().with_file_name("j55-keys"))?;
    project.add("row")?;
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let listing = project.listing()?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the worktree row", |screen| {
        worktree_row(screen, "ψ row").is_some()
    })?;
    harness.select_worktree_row(sidebar, "ψ row")?;
    harness.send(sidebar, "P")?;
    harness.wait_for_text(sidebar, "why P needs the header", |screen| {
        unwrapped(screen)
            .contains("P prunes a project's stale registrations — select its header first")
    })?;
    harness.send(sidebar, "?")?;
    harness.wait_for_text(sidebar, "the key map's P line", |screen| {
        unwrapped(screen).contains("P prune registrations")
    })?;
    if project.listing()? != listing {
        bail!("nothing is written");
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// W6.3's overflow: a preview longer than the screen (F-4B).
// ---------------------------------------------------------------------------------------

/// How many stale registrations the overflow journeys prune: more than any case's body shows.
const OVERFLOW: usize = 24;

/// The text with every whitespace and the overlay's side border removed: a path or a sentence the
/// overlay hard-wrapped at any column still compares whole.
fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '│')
        .collect()
}

/// Whether `screen` holds `piece`, wrapped however the overlay wrapped it.
fn shows(screen: &str, piece: &str) -> bool {
    squash(screen).contains(&squash(piece))
}

/// The preview's two fixed lines are on screen with `answer` marked: the answer line (`Yes [No]`
/// or `[Yes] No`) and the key line's first words (the rest may be cut at 40 columns).
fn fixed_lines(screen: &str, answer: &str) -> Result<()> {
    let words = squash(screen);
    let line = if answer == "No" { "Yes[No]" } else { "[Yes]No" };
    if !words.contains(line) || !words.contains("yyesn/esccancel") {
        bail!("the answer line `{line}` and the key line stay on screen:\n{screen}");
    }
    Ok(())
}

/// `P` on the first project header and the screen once the preview is drawn whole: its question
/// and both fixed lines, No marked. `get-text` can read a frame the cockpit is still writing, so
/// the wait is for every piece the opening asserts, never the first of them.
fn open_preview(harness: &Harness, sidebar: u64) -> Result<String> {
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "P")?;
    harness.wait_for_text(sidebar, "the prune preview", |screen| {
        shows(screen, QUESTION) && fixed_lines(screen, "No").is_ok()
    })
}

/// Presses `key` until `done` holds of the screen; every press must change the screen (the body
/// moves) and leave both fixed lines drawn with `answer` marked. A changed screen is waited for
/// whole (the fixed lines back on it), so a frame read mid-write is not taken for a lost line; a
/// press that truly drops them never settles and times out.
fn press_until(
    harness: &Harness,
    sidebar: u64,
    key: &str,
    answer: &str,
    done: impl Fn(&str) -> bool,
) -> Result<String> {
    let mut screen = harness.wait_for_text(sidebar, "the preview's fixed lines", |s| {
        fixed_lines(s, answer).is_ok()
    })?;
    for _ in 0..120 {
        if done(&screen) {
            return Ok(screen);
        }
        harness.send(sidebar, key)?;
        screen = harness.wait_for("the body to scroll with the fixed lines kept", |h| {
            let next = h.text(sidebar)?;
            Ok((next != screen && fixed_lines(&next, answer).is_ok()).then_some(next))
        })?;
    }
    bail!("the body never reached what it was scrolled to")
}

/// One presentation, every case of the matrix: a preview of [`OVERFLOW`] long candidates.
fn overflow_journey(config: &str, mode: &str) -> Result<()> {
    const DOWN: &str = "\u{1b}[B";
    const PAGE_DOWN: &str = "\u{1b}[6~";
    const HOME: &str = "\u{1b}[H";
    const END: &str = "\u{1b}[F";
    // 40 columns (S), 92 (M) and 140 (a revealed pane) at a short height; 92 at a taller one.
    for (cols, rows) in [(40_u16, 14_u16), (92, 14), (140, 14), (92, 24)] {
        let case = format!("{mode} {cols}x{rows}");
        let Some(harness) = Harness::start_with_mux_lua(&format!(
            "config.initial_cols = {cols}\nconfig.initial_rows = {rows}"
        ))?
        else {
            return Ok(());
        };
        harness.write_config_verbatim(config)?;
        let project = Project::new(
            &harness
                .work_dir()
                .with_file_name(format!("ovfcase-{mode}-{cols}x{rows}")),
        )?;
        let branches: Vec<String> = (1..=OVERFLOW)
            .map(|n| format!("ovf-{n:02}-a-stale-registration-with-a-long-name"))
            .collect();
        for branch in &branches {
            project.add(branch)?;
        }
        for branch in &branches {
            project.vanish(branch)?;
        }
        harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
        let listing = project.listing()?;
        let first = format!("j55-{}", branches[0]);
        let last = format!("j55-{}", branches[OVERFLOW - 1]);
        let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
        harness.wait_for_text(sidebar, "a worktree row", |screen| screen.contains('ψ'))?;

        // Opening: the first candidate, not the last; No is marked; both fixed lines are there.
        let screen = open_preview(&harness, sidebar)?;
        fixed_lines(&screen, "No").with_context(|| case.clone())?;
        if !shows(&screen, &first) || shows(&screen, &last) {
            bail!("{case}: the preview opens at its top and overflows:\n{screen}");
        }

        // `pagedown` reaches the last candidate; `home` returns to the first.
        press_until(&harness, sidebar, PAGE_DOWN, "No", |s| shows(s, &last))
            .with_context(|| format!("{case}: pagedown"))?;
        harness.send(sidebar, HOME)?;
        harness.wait_for_text(sidebar, "the top again", |s| {
            shows(s, &first) && !shows(s, &last) && fixed_lines(s, "No").is_ok()
        })?;
        // `down`, one line at a time, reaches it too.
        press_until(&harness, sidebar, DOWN, "No", |s| shows(s, &last))
            .with_context(|| format!("{case}: down"))?;
        harness.send(sidebar, HOME)?;
        harness.wait_for_text(sidebar, "the top again", |s| {
            shows(s, &first) && !shows(s, &last) && fixed_lines(s, "No").is_ok()
        })?;
        // `end` goes straight there.
        harness.send(sidebar, END)?;
        harness
            .wait_for_text(sidebar, "the last candidate under both fixed lines", |s| {
                shows(s, &last) && fixed_lines(s, "No").is_ok()
            })
            .with_context(|| case.clone())?;

        // `tab` while scrolled moves only the marked answer: the body stays at its bottom (a body
        // that moved never shows the last candidate beside [Yes], and the wait times out).
        harness.send(sidebar, "\t")?;
        harness
            .wait_for_text(sidebar, "[Yes] marked over the last candidate", |s| {
                squash(s).contains("[Yes]No") && shows(s, &last)
            })
            .with_context(|| format!("{case}: moving the answer never moves the body"))?;
        harness.send(sidebar, "\t")?;
        harness.wait_for_text(sidebar, "[No] marked", |s| squash(s).contains("Yes[No]"))?;
        // `enter` on [No] writes nothing.
        harness.send(sidebar, "\r")?;
        harness.wait_for_text(sidebar, "the preview closed", |s| !shows(s, QUESTION))?;
        if project.listing()? != listing {
            bail!("{case}: enter on [No] writes nothing");
        }

        // Re-opened: back at the top on [No]; scrolled to the end, `y` prunes every candidate.
        let screen = open_preview(&harness, sidebar)?;
        fixed_lines(&screen, "No").with_context(|| case.clone())?;
        if shows(&screen, &last) {
            bail!("{case}: a re-opened preview starts at its top:\n{screen}");
        }
        harness.send(sidebar, END)?;
        harness.wait_for_text(sidebar, "the last candidate", |s| shows(s, &last))?;
        harness.send(sidebar, "y")?;
        harness.wait_for_text(sidebar, "the compact result", |s| {
            shows(s, &format!("Pruned {OVERFLOW} registrations"))
        })?;
        if project.listing()?.contains("/j55-ovf-") {
            bail!("{case}: every previewed registration is pruned");
        }
        for branch in &branches {
            if !project.away.join(branch).is_dir() {
                bail!("{case}: no folder is touched ({branch})");
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_a_long_preview_scrolls_to_its_last_candidate_with_the_answer_fixed_in_the_plain_presentation()
-> Result<()> {
    // W6.3: the plain presentation, spelled in its own config whatever the run's injection says.
    overflow_journey(agentlemancer_e2e::PLAIN_LOOK, "plain")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j55_a_long_preview_scrolls_to_its_last_candidate_with_the_answer_fixed_in_the_immersive_presentation()
-> Result<()> {
    // W6.3: the immersive presentation, spelled in its own config.
    overflow_journey("[theme]\nmode = \"immersive\"\n", "immersive")
}
