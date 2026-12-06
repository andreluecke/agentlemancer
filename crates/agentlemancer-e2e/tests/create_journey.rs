//! **J43 — the cockpit creates a worktree (`n`) and Summon lands with it (`s`)** (Arc 19 slice 3,
//! `ADR-0044`; A1–A9, rulings L2,
//! L7, L12, L15, L17, L20).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide (M at the list's cap), over
//! one repository `proj` whose worktrees go where the default `[worktrees] path` puts them,
//! `{parent}/proj-<slug>` (short name `<slug>`). Through the real sidebar:
//! - `n` on the project's header, a worktree row and an agent row opens the name field naming the
//!   project, and `esc` closes it with nothing written (A1);
//! - a name with no branch creates the worktree on a new branch from the base, a local branch's
//!   name checks it out; each says which, and the row appears (A3);
//! - after a creation the Summon picker opens for the new worktree: `enter` lands a new tab titled
//!   `ψ <short>` running the Harness's configured program, `esc` leaves just the worktree (A6);
//! - `s` on a worktree row lands with it: no place → a new tab `ψ <short>`; one place → a split
//!   beside it; two places → the place picker, the chosen place gets the split; a parked place is
//!   never chosen (A7); beside a place in another window, with the bridge installed, it says the
//!   raise was asked and only two consecutive fresh `list-clients` readings naming the newcomer make
//!   it "raised" (A7; OP-12 retired the focus feed);
//! - an empty name, an invalid one typed with a leading space (kept verbatim, never trimmed) and
//!   an existing target keep the field open with the reason, nothing written (A4), under a
//!   configured `[worktrees] path` the key honours (S-1); a failing `post-checkout` hook's words
//!   are shown inert with what the read-back found (A5); a title git refuses to read and a
//!   `set-tab-title` `WezTerm` refuses are said unknown / not titled, behind PATH shims (S-9, S-16);
//!   and while a hook blocks, the cockpit answers keys (A8) and decides no removal — `d` and
//!   ADR-0020's offer are refused until the creation is settled (round-1 review F-1).
//!
//! The repository is built by `git_fixture::GitSandbox`, whose git children run with a cleared
//! environment bound to the sandbox; agentlemancer's own children run with the harness's sealed one.
//! Each Harness's `[programs]` path is a distinct stand-in that names itself (J41's pattern).
//! `#[ignore]`d like every journey.

#[path = "support/focus_shim.rs"]
mod focus_shim;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::strip_file_url;
use agentlemancer_e2e::{Harness, Placement, window_cols_lua, worktree_row};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// M at the list's cap (A9).
const COLS: u16 = 92;

/// What every stand-in prints once it runs, its Harness token appended: no space, so a narrow
/// pane's character wrap is undone by joining its lines ([`unwrapped`]).
const READY: &str = "J43-UP-";

/// The Harness tokens with a configured stand-in each.
const KINDS: [&str; 3] = ["claude", "opencode", "omp"];

/// The name field's title for `proj`.
fn field() -> String {
    format!(
        "{} proj",
        agentlemancer_core::lexicon::Phrase::NewWorktreeTitle
            .display(agentlemancer_e2e::run_words())
    )
}

/// A `[worktrees] path` that is not the default (S-1), `{parent}` the sandbox root.
const CONFIGURED_TEMPLATE: &str = "{parent}/wt-{repo}-{slug}";

/// The Summon picker's key line (`Phrase::SummonKeys`): the picker is open.
const SUMMON_KEYS: &str = "j/k pick";

/// The workspace a parked pane's window is in (`agentlemancer_core::ports::SHADOWREALM_WORKSPACE`).
const SHADOWREALM: &str = "shadowrealm";

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A screen as one line, every run of whitespace one space: a sentence an overlay wraps reads
/// whole.
fn flat(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One pane as `wezterm cli list --format json` reports it.
#[derive(Debug, Clone)]
struct Listed {
    pane: u64,
    tab: u64,
    window: u64,
    left_col: u64,
    is_active: bool,
    cwd: PathBuf,
    tab_title: String,
    workspace: String,
}

fn listed(harness: &Harness) -> Result<Vec<Listed>> {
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
            Ok(Listed {
                pane: number("pane_id")?,
                tab: number("tab_id")?,
                window: number("window_id")?,
                left_col: number("left_col")?,
                is_active: pane
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                cwd: PathBuf::from(strip_file_url(&string("cwd"))),
                tab_title: string("tab_title"),
                workspace: string("workspace"),
            })
        })
        .collect()
}

fn find(panes: &[Listed], pane: u64) -> Result<Listed> {
    panes
        .iter()
        .find(|found| found.pane == pane)
        .cloned()
        .with_context(|| format!("pane {pane} in {panes:?}"))
}

/// The stand-in for `kind`: says it runs, naming itself, then waits on its tty.
fn write_stand_in(path: &Path, kind: &str) -> Result<()> {
    agentlemancer_testkit::write_executable(
        path,
        &format!("#!/bin/sh\nprintf '%s\\n' '{READY}{kind}'\nexec cat\n"),
    )
    .with_context(|| format!("writing {}", path.display()))
}

/// A zsh startup file in the private home (every Harness spawn runs `/bin/zsh -l -i -c`,
/// `ADR-0010`, and zsh would otherwise stop at `zsh-newuser-install`), and one distinct stand-in
/// per Harness in agentlemancer's config. Before `start_agentlemancer`: the config is read once.
fn configure_stand_ins(harness: &Harness) -> Result<()> {
    let home = harness
        .claude_home()
        .parent()
        .context("Claude Code's home sits in HOME")?
        .to_path_buf();
    std::fs::write(
        home.join(".zshrc"),
        "# J43: a startup file, so zsh asks nothing\n",
    )
    .with_context(|| format!("writing {}", home.join(".zshrc").display()))?;
    let mut programs = String::from("[programs]\n");
    for kind in KINDS {
        let stand_in = harness.work_dir().join(format!("j43-stand-in-{kind}"));
        write_stand_in(&stand_in, kind)?;
        programs += &[kind, " = \"", &text(&stand_in), "\"\n"].concat();
    }
    harness.write_config(&programs)
}

/// The repository `proj` on `main` (one commit), under its own sandbox.
struct Project {
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Project {
    fn new(harness: &Harness, tag: &str) -> Result<Self> {
        let sandbox = GitSandbox::new(&harness.work_dir().with_file_name(tag))?;
        let repo = sandbox.root().join("proj");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self { sandbox, repo })
    }

    /// Where the default template puts the worktree for `slug`: `{parent}/proj-<slug>`.
    fn sibling(&self, slug: &str) -> PathBuf {
        self.sandbox.root().join(format!("proj-{slug}"))
    }

    /// Where [`CONFIGURED_TEMPLATE`] puts the worktree for `slug`: `{parent}/wt-proj-<slug>`.
    fn configured(&self, slug: &str) -> PathBuf {
        self.sandbox.root().join(format!("wt-proj-{slug}"))
    }

    /// Adds `proj-<branch>` on a new branch from `main`.
    fn add(&self, branch: &str) -> Result<PathBuf> {
        let path = self.sibling(branch);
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

    /// `refs/heads/<branch>`'s commit, or `None` when there is no such branch.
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

    /// Every worktree `git worktree list` names.
    fn worktrees(&self) -> Result<Vec<PathBuf>> {
        let porcelain = self
            .sandbox
            .git(&self.repo, &["worktree", "list", "--porcelain"])?;
        Ok(porcelain
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect())
    }

    /// Every local branch with its commit.
    fn heads(&self) -> Result<String> {
        self.sandbox.git(
            &self.repo,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads",
            ],
        )
    }

    /// Every entry of the sandbox's root: where a worktree folder would appear.
    fn entries(&self) -> Result<BTreeSet<PathBuf>> {
        let mut found = BTreeSet::new();
        for entry in std::fs::read_dir(self.sandbox.root())
            .with_context(|| format!("reading {}", self.sandbox.root().display()))?
        {
            found.insert(entry.context("an entry of the sandbox root")?.path());
        }
        Ok(found)
    }

    /// The repository's `post-checkout` hook, executable.
    fn hook(&self, body: &str) -> Result<()> {
        let path = self.repo.join(".git/hooks/post-checkout");
        agentlemancer_testkit::write_executable(&path, body)
            .with_context(|| format!("writing {}", path.display()))
    }

    /// What `n`'s esc must leave untouched: the listing, the branches, the sandbox's folders.
    fn written(&self) -> Result<(Vec<PathBuf>, String, BTreeSet<PathBuf>)> {
        Ok((self.worktrees()?, self.heads()?, self.entries()?))
    }
}

/// Adds the project, starts the sidebar, and waits for its main checkout's row.
fn sidebar_over(harness: &Harness, project: &Project) -> Result<u64> {
    harness.run_agentlemancer(&["project", "add", &text(&project.repo)])?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "the project's main checkout row", |screen| {
        worktree_row(screen, "⌂ main").is_some()
    })?;
    Ok(sidebar)
}

/// From the project's header: `n`, the name, `enter`.
fn create(harness: &Harness, sidebar: u64, name: &str) -> Result<()> {
    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "n")?;
    harness.wait_for_text(sidebar, "the name field", |screen| {
        screen.contains(&field())
    })?;
    harness.send(sidebar, name)?;
    harness.wait_for_text(sidebar, "the typed name in the field", |screen| {
        screen.contains(&format!("> {name}"))
    })?;
    harness.send(sidebar, "\r")
}

/// Waits for the one new pane whose cwd is `folder` and that runs `kind`'s stand-in, and checks
/// no other Harness's stand-in ran there.
fn arrival(harness: &Harness, before: &[Listed], folder: &Path, kind: &str) -> Result<Listed> {
    let known: Vec<u64> = before.iter().map(|found| found.pane).collect();
    let arrived = harness.wait_for(
        &format!("one new pane in {}", folder.display()),
        |harness| {
            Ok(listed(harness)?
                .into_iter()
                .find(|found| !known.contains(&found.pane) && found.cwd == folder))
        },
    )?;
    // A split beside a place is narrow, so the stand-in's line may wrap: it is read with the
    // screen's lines joined (`unwrapped`).
    let screen = harness.wait_for_text(arrived.pane, "a stand-in harness running", |screen| {
        unwrapped(screen).contains(READY)
    })?;
    let joined = unwrapped(&screen);
    let ran: Vec<&str> = KINDS
        .into_iter()
        .filter(|other| joined.contains(&format!("{READY}{other}")))
        .collect();
    ensure!(
        ran == [kind],
        "the Summon runs {kind}'s program and no other: {ran:?}, screen {screen:?}"
    );
    let now = listed(harness)?;
    let fresh: Vec<&Listed> = now
        .iter()
        .filter(|found| !known.contains(&found.pane))
        .collect();
    ensure!(fresh.len() == 1, "exactly one pane arrives: {fresh:?}");
    find(&now, arrived.pane)
}

/// A pane's screen with its lines joined, each line's trailing blanks dropped, no separator: the
/// line a narrow pane wrapped reads whole. The stand-in prints one line and then waits, and no
/// Harness token is a prefix of another (`omp`, `opencode`, `claude`), so a token read off the
/// joined text is the one that ran.
fn unwrapped(screen: &str) -> String {
    screen.lines().map(str::trim_end).collect()
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j43_n_opens_the_name_field_on_every_row_of_a_repository_project_and_esc_writes_nothing()
-> Result<()> {
    // A1 (and A9 at 92 columns): L20 — `n` from any row of a project.
    let harness = harness!();
    let project = Project::new(&harness, "j43-field")?;
    project.add("feat")?;
    harness.write_transcript_in("j43-resting", "the resting agent", &project.repo)?;
    harness.track(&["j43-resting"])?;
    let sidebar = sidebar_over(&harness, &project)?;
    harness.wait_for_text(sidebar, "the worktree row and the agent", |screen| {
        worktree_row(screen, "ψ feat").is_some() && screen.contains("the resting agent")
    })?;
    let before = project.written()?;

    for (row, select) in [
        (
            "the project's header",
            Box::new(|| harness.select_first_crypt_header(sidebar)) as Box<dyn Fn() -> Result<()>>,
        ),
        (
            "a worktree row",
            Box::new(|| harness.select_worktree_row(sidebar, "ψ feat")),
        ),
        (
            "an agent row",
            Box::new(|| harness.select_tree_card(sidebar, 0)),
        ),
    ] {
        select()?;
        harness.send(sidebar, "n")?;
        harness.wait_for_text(sidebar, &format!("the name field from {row}"), |screen| {
            screen.contains(&field())
        })?;
        harness.send(sidebar, "x1")?;
        harness.wait_for_text(sidebar, "the typed name", |screen| screen.contains("> x1"))?;
        harness.send(sidebar, "\x1b")?;
        harness.wait_for_text(
            sidebar,
            &format!("esc to close the field from {row}"),
            |screen| !screen.contains(&field()),
        )?;
    }
    ensure!(
        project.written()? == before,
        "esc writes nothing: no worktree, branch or folder appeared"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "Two creations, the picker after each: one story."
)]
fn j43_n_creates_from_the_base_or_checks_out_a_local_branch_and_the_summon_picker_follows()
-> Result<()> {
    // A3 and A6 (and A9): L12's key, L15 (existing branch wins; else new from the base), L17 (the
    // Summon picker opens for the new worktree), L7 (no place: a new tab `ψ <short>`); and, with
    // two private PATH shims, the outcome rule's unknowns after a clean creation: S-9 (a title read
    // git refuses is said unknown, never "no title") and S-16 (a refused `set-tab-title` is
    // read back against the newcomer's actual title, not merely its existence).
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) =
        Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(COLS), shims.path())?
    else {
        return Ok(());
    };
    write_shims(shims.path())?;
    let project = Project::new(&harness, "j43-create")?;
    project.sandbox.git(&project.repo, &["branch", "ready"])?;
    let main_tip = project.tip("main")?;
    let ready_tip = project.tip("ready")?;
    configure_stand_ins(&harness)?;
    let sidebar = sidebar_over(&harness, &project)?;

    // A name with no branch: a new branch from the base, at the template's path.
    let fix = project.sibling("fix-1");
    create(&harness, sidebar, "fix-1")?;
    let picker = harness.wait_for_text(
        sidebar,
        "the creation's line and the Summon picker for the new worktree",
        |screen| {
            screen.contains("created the branch \"fix-1\" from the base main")
                && screen.contains(SUMMON_KEYS)
                && screen.contains(&text(&fix))
        },
    )?;
    ensure!(
        !picker.contains(&field()),
        "the field closed once git was asked:\n{picker}"
    );
    ensure!(
        fix.is_dir(),
        "the worktree's folder is at the template's path"
    );
    ensure!(
        project.worktrees()?.contains(&fix),
        "git lists the new worktree"
    );
    ensure!(
        project.tip("fix-1")? == main_tip,
        "the new branch starts at the base's tip"
    );

    // `enter`: Claude Code is highlighted; no place → a new tab titled `ψ fix-1`, its program.
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &fix, "claude")?;
    ensure!(
        !before.iter().any(|found| found.tab == landed.tab),
        "no place: the agent lands in a tab of its own: {landed:?} among {before:?}"
    );
    ensure!(
        landed.tab_title == "ψ fix-1",
        "the new tab is titled `ψ <short name>`: {landed:?}"
    );
    ensure!(landed.is_active, "the new pane is active: {landed:?}");
    harness.wait_for_text(sidebar, "the new worktree's row", |screen| {
        worktree_row(screen, "ψ fix-1").is_some() && !screen.contains(SUMMON_KEYS)
    })?;

    // A local branch's name: checked out, not created; `esc` leaves just the worktree.
    let ready = project.sibling("ready");
    create(&harness, sidebar, "ready")?;
    harness.wait_for_text(
        sidebar,
        "the checkout's line and the Summon picker",
        |screen| {
            screen.contains("checked out the existing branch \"ready\"")
                && screen.contains(SUMMON_KEYS)
                && screen.contains(&text(&ready))
        },
    )?;
    ensure!(
        project.worktrees()?.contains(&ready),
        "git lists the checkout"
    );
    ensure!(
        project.tip("ready")? == ready_tip,
        "checking out moves nothing: the branch is the one that existed"
    );
    let before = listed(&harness)?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "esc to close the picker, the row drawn",
        |screen| !screen.contains(SUMMON_KEYS) && worktree_row(screen, "ψ ready").is_some(),
    )?;
    let after = listed(&harness)?;
    let fresh: Vec<&Listed> = after
        .iter()
        .filter(|found| !before.iter().any(|known| known.pane == found.pane))
        .collect();
    ensure!(
        fresh.is_empty(),
        "esc leaves just the worktree — no pane started: {fresh:?}"
    );

    // S-9: git refuses the one read that names the new tab's title (`-C <target> rev-parse`,
    // after a clean creation): the worktree is there, and the outcome says the tab title is
    // unknown — never silently "no title".
    let untitled = project.sibling("untitled");
    create(&harness, sidebar, "untitled")?;
    harness.wait_for_text(
        sidebar,
        "the creation saying its tab title is unknown",
        |screen| screen.contains(SUMMON_KEYS) && flat(screen).contains("tab title unknown"),
    )?;
    ensure!(
        project.worktrees()?.contains(&untitled),
        "git lists the worktree whose title could not be read"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc to close the picker", |screen| {
        !screen.contains(SUMMON_KEYS)
    })?;

    // S-16: `set-tab-title` for `ψ stuck` is refused by WezTerm's own CLI, and the newcomer's tab
    // is listed under another title: the read-back compares the title, so the outcome says
    // WezTerm did not title it instead of claiming the new tab titled.
    let stuck = project.sibling("stuck");
    create(&harness, sidebar, "stuck")?;
    harness.wait_for_text(sidebar, "the Summon picker for stuck", |screen| {
        screen.contains(SUMMON_KEYS) && screen.contains(&text(&stuck))
    })?;
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &stuck, "claude")?;
    ensure!(
        landed.tab_title != "ψ stuck",
        "control: the shim refused the title, so the tab is not titled `ψ stuck`: {landed:?}"
    );
    // EDITED (Arc 20 slice 6): immersive's footer stacks the notice, the creation's
    // report and the landing's flash, each on one line, so the flash is cut to its line and the
    // fault is read whole in `!`, where the notice keeps it; plain's one-slot footer shows it whole.
    let screen = harness.wait_for_text(sidebar, "the landing's title fault", |screen| {
        let flat = flat(screen);
        flat.contains("WezTerm did not title it \"ψ stuck\"") || flat.contains("Summon failed")
    })?;
    if !flat(&screen).contains("WezTerm did not title it \"ψ stuck\"") {
        harness.send(sidebar, "!")?;
        harness.wait_for_text(sidebar, "the title fault in the notices", |screen| {
            flat(screen).contains("WezTerm did not title it \"ψ stuck\"")
        })?;
    }
    Ok(())
}

/// The two PATH shims of the A3 journey (S-9, S-16), each running the real program for every call
/// but one: `git` refuses `-C <folder named proj-untitled> rev-parse` (the read that names the
/// new tab's title), `wezterm` refuses `set-tab-title` for the title `ψ stuck`.
fn write_shims(dir: &Path) -> Result<()> {
    let wezterm = Harness::wezterm_dir()
        .context("the wezterm directory is known once a harness started")?
        .join("wezterm");
    let git = dir.join("git");
    agentlemancer_testkit::write_executable(
        &git,
        "#!/bin/sh\n\
         if [ \"$1\" = -C ] && [ \"$3\" = rev-parse ]; then\n\
         \x20 case \"$2\" in */proj-untitled) echo 'J43 shim: git refuses this read' >&2; exit 2;; esac\n\
         fi\n\
         PATH=/usr/bin:/bin:/usr/sbin:/sbin\n\
         exec git \"$@\"\n",
    )
    .with_context(|| format!("writing {}", git.display()))?;
    let shim = dir.join("wezterm");
    agentlemancer_testkit::write_executable(
        &shim,
        &format!(
            "#!/bin/sh\n\
             for arg in \"$@\"; do\n\
             \x20 if [ \"$arg\" = 'ψ stuck' ]; then echo 'J43 shim: set-tab-title refused' >&2; exit 1; fi\n\
             done\n\
             exec '{}' \"$@\"\n",
            text(&wezterm).replace('\'', r"'\''")
        ),
    )
    .with_context(|| format!("writing {}", shim.display()))?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "Each count of places in turn: one story."
)]
fn j43_s_on_a_worktree_row_lands_with_it_by_its_places_and_never_beside_a_parked_one() -> Result<()>
{
    // A7 (and A9): L2, L7 — no place → a new tab `ψ <short>`; one → a split beside it in its
    // tab; two → the place picker, the chosen one gets the split; a parked place never counts.
    let harness = harness!();
    let project = Project::new(&harness, "j43-land")?;
    let alpha = project.add("alpha")?;
    let beta = project.add("beta")?;
    let gamma = project.add("gamma")?;
    let delta = project.add("delta")?;
    std::fs::create_dir_all(gamma.join("sub")).context("creating gamma's subfolder")?;
    configure_stand_ins(&harness)?;

    // beta: one place, split from an anchor outside every worktree, so its tab is not new.
    let beta_anchor = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let beta_place = harness.spawn_pane(Placement::SplitOf(beta_anchor), &beta, &["/bin/sh"])?;
    // gamma: two places (its folder and a subfolder), and one parked. The second place is its own
    // tab's only pane: WezTerm refuses any split of the last of three top-level panes ("No space
    // for split!", measured on 20261010), and the journey chooses that place for the split. The
    // picker's `(window, tab, pane)` order keeps the first place first.
    let gamma_anchor = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let gamma_first = harness.spawn_pane(Placement::SplitOf(gamma_anchor), &gamma, &["/bin/sh"])?;
    let gamma_second = harness.spawn_pane(Placement::NewTab, &gamma.join("sub"), &["/bin/sh"])?;
    // delta: one place and one parked.
    let delta_anchor = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let delta_place = harness.spawn_pane(Placement::SplitOf(delta_anchor), &delta, &["/bin/sh"])?;
    let park = |folder: &Path| -> Result<u64> {
        harness
            .cli(&[
                "spawn",
                "--new-window",
                "--workspace",
                SHADOWREALM,
                "--cwd",
                &text(folder),
                "--",
                "/bin/sh",
            ])?
            .trim()
            .parse::<u64>()
            .context("the parked pane's id")
    };
    let gamma_parked = park(&gamma)?;
    let delta_parked = park(&delta)?;
    harness.wait_for("every place to report its folder", |harness| {
        let panes = listed(harness)?;
        let at = |pane: u64, folder: &Path| {
            panes
                .iter()
                .any(|found| found.pane == pane && found.cwd.starts_with(folder))
        };
        Ok((at(beta_place, &beta)
            && at(gamma_first, &gamma)
            && at(gamma_second, &gamma)
            && at(gamma_parked, &gamma)
            && at(delta_place, &delta)
            && at(delta_parked, &delta))
        .then_some(()))
    })?;

    let sidebar = sidebar_over(&harness, &project)?;
    harness.wait_for_text(sidebar, "every worktree row", |screen| {
        ["ψ alpha", "ψ beta", "ψ gamma", "ψ delta"]
            .iter()
            .all(|label| worktree_row(screen, label).is_some())
    })?;
    let summon_on = |label: &str| -> Result<()> {
        harness.select_worktree_row(sidebar, label)?;
        harness.send(sidebar, "s")?;
        harness.wait_for_text(
            sidebar,
            &format!("the Summon picker on {label}"),
            |screen| screen.contains(SUMMON_KEYS),
        )?;
        Ok(())
    };

    // No place: a new tab titled `ψ alpha`.
    summon_on("ψ alpha")?;
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &alpha, "claude")?;
    ensure!(
        !before.iter().any(|found| found.tab == landed.tab),
        "no place: a tab of its own: {landed:?} among {before:?}"
    );
    ensure!(
        landed.tab_title == "ψ alpha",
        "titled `ψ alpha`: {landed:?}"
    );
    ensure!(landed.is_active, "the new pane is active: {landed:?}");

    // One place: a split beside it, in its tab; nothing typed into the place.
    summon_on("ψ beta")?;
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &beta, "claude")?;
    let place = find(&listed(&harness)?, beta_place)?;
    ensure!(
        landed.tab == place.tab && landed.left_col > place.left_col,
        "one place: a split beside it in its tab: {landed:?} beside {place:?}"
    );
    ensure!(
        landed.is_active,
        "the new pane is its tab's active one: {landed:?}"
    );
    ensure!(
        !unwrapped(&harness.text(beta_place)?).contains(READY),
        "nothing is typed into or run in the place itself"
    );

    // Two places (and a parked one): the place picker, without the parked pane.
    summon_on("ψ gamma")?;
    harness.send(sidebar, "\r")?;
    let first = format!("pane {gamma_first}  in .");
    let second = format!("pane {gamma_second}  in ./sub");
    let picker =
        harness.wait_for_text(sidebar, "the place picker over gamma's places", |screen| {
            screen.contains(&format!(
                "{} proj-gamma",
                agentlemancer_core::lexicon::Phrase::LandingPickerTitle.display(harness.words())
            )) && screen.contains(&format!("> {first}"))
                && screen.contains(&second)
        })?;
    ensure!(
        !picker.contains(&format!("pane {gamma_parked}  in")),
        "a parked place is never offered:\n{picker}"
    );
    harness.send(sidebar, "j")?;
    harness.wait_for_text(sidebar, "the second place highlighted", |screen| {
        screen.contains(&format!("> {second}"))
    })?;
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &gamma, "claude")?;
    let chosen = find(&listed(&harness)?, gamma_second)?;
    ensure!(
        landed.tab == chosen.tab && landed.left_col > chosen.left_col,
        "the chosen place gets the split: {landed:?} beside {chosen:?}"
    );

    // One place beside a parked one: the place that is not parked, at once.
    summon_on("ψ delta")?;
    let before = listed(&harness)?;
    harness.send(sidebar, "\r")?;
    let landed = arrival(&harness, &before, &delta, "claude")?;
    let now = listed(&harness)?;
    let place = find(&now, delta_place)?;
    let parked = find(&now, delta_parked)?;
    ensure!(
        landed.tab == place.tab && landed.left_col > place.left_col,
        "delta's one visible place gets the split: {landed:?} beside {place:?}"
    );
    ensure!(
        landed.workspace != SHADOWREALM && landed.window != parked.window,
        "never beside the parked place: {landed:?}, parked {parked:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j43_s_beside_a_place_in_another_window_asks_the_bridge_and_two_fresh_readings_report_the_pane_focused()
-> Result<()> {
    // A7's take-along (L7: "across windows as a Jump is", ADR-0036, ADR-0038 C3; D1; OP-12): the
    // split beside a place in a second window asks
    // the installed bridge to raise it and says "asked"; two consecutive fresh `list-clients` readings
    // naming the NEWCOMER — a pane no listing taken before the spawn holds — add what the client
    // reports ("its client reports that pane focused"), never "raised": `focused_pane_id` outlives the
    // OS window's focus (the design critic's D2). A headless mux lists no client, so the reading a GUI
    // client would give is scripted through a recording `wezterm` on the cockpit's `PATH`; the retired
    // focus feed is never read.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) =
        Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(COLS), shims.path())?
    else {
        return Ok(());
    };
    let scripts = tempfile::TempDir::new().context("a temp dir for the scripted readings")?;
    let clients = scripts.path().join("clients");
    focus_shim::timed_wezterm(shims.path(), &scripts.path().join("wezterm.log"), &clients)?;
    let project = Project::new(&harness, "j43-raise")?;
    let epsilon = project.add("epsilon")?;
    configure_stand_ins(&harness)?;
    harness.run_agentlemancer(&["integration", "install", "wezterm", "--yes"])?;
    let place = harness.spawn_pane(Placement::NewWindow, &epsilon, &["/bin/sh"])?;
    let place = harness.wait_for("the place to report epsilon's folder", |harness| {
        Ok(listed(harness)?
            .into_iter()
            .find(|found| found.pane == place && found.cwd == epsilon))
    })?;

    let sidebar = sidebar_over(&harness, &project)?;
    let sidebar_window = find(&listed(&harness)?, sidebar)?.window;
    ensure!(
        place.window != sidebar_window,
        "the place is in a second window: {place:?}, the sidebar's window {sidebar_window}"
    );
    harness.wait_for_text(sidebar, "epsilon's row", |screen| {
        worktree_row(screen, "ψ epsilon").is_some()
    })?;
    harness.select_worktree_row(sidebar, "ψ epsilon")?;
    harness.send(sidebar, "s")?;
    harness.wait_for_text(sidebar, "the Summon picker on epsilon", |screen| {
        screen.contains(SUMMON_KEYS)
    })?;
    let before = listed(&harness)?;
    let known: Vec<u64> = before.iter().map(|found| found.pane).collect();
    harness.send(sidebar, "\r")?;

    // The deadline for a report is four seconds from the request (`RAISE_REPORT_MILLIS`), so
    // the newcomer and the asked words are read first and the reading scripted at once; the
    // stand-in's own READY line is checked after.
    let newcomer = harness.wait_for("the newcomer in epsilon", |harness| {
        Ok(listed(harness)?
            .into_iter()
            .find(|found| !known.contains(&found.pane) && found.cwd == epsilon))
    })?;
    let asked =
        harness.wait_for_text(sidebar, "the footer saying the raise was asked", |screen| {
            flat(screen).contains("asked WezTerm to raise")
        })?;
    ensure!(
        !flat(&asked).contains("client reports") && !flat(&asked).contains("raised"),
        "neither \"raised\" nor a client report before two readings say one:\n{asked}"
    );
    std::fs::write(&clients, focus_shim::client_on(newcomer.pane))
        .context("scripting the reading that names the newcomer")?;
    let reported = harness.wait_for_text(
        sidebar,
        "the footer saying the client reports it focused",
        |screen| flat(screen).contains("client reports"),
    )?;
    ensure!(
        !flat(&reported).contains("WezTerm raised"),
        "a client's report is never said to be a raised window:\n{reported}"
    );

    let landed = arrival(&harness, &before, &epsilon, "claude")?;
    ensure!(
        landed.pane == newcomer.pane && landed.window == place.window && landed.tab == place.tab,
        "the newcomer splits beside the place in its window: {landed:?} vs {place:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j43_an_empty_name_and_an_existing_target_keep_the_field_open_and_write_nothing() -> Result<()> {
    // A4: `CreateRefusal::EmptyName`, `NotABranchName` and `TargetExists`, in the field, before any
    // write; the field stays live, so the corrected name creates. S-1 (A3/L16): the key uses the
    // configured `[worktrees] path`, a template that is not the default — the existing target and
    // the created worktree both sit where it says, and the default sibling folder never appears.
    let harness = harness!();
    harness.write_config(&format!("[worktrees]\npath = \"{CONFIGURED_TEMPLATE}\"\n"))?;
    let project = Project::new(&harness, "j43-refuse")?;
    let taken = project.configured("taken");
    std::fs::create_dir_all(&taken).context("creating the folder at taken's target")?;
    let sidebar = sidebar_over(&harness, &project)?;
    let before = project.written()?;

    harness.select_first_crypt_header(sidebar)?;
    harness.send(sidebar, "n")?;
    harness.wait_for_text(sidebar, "the name field", |screen| {
        screen.contains(&field())
    })?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the empty name's refusal in the field", |screen| {
        let screen = flat(screen);
        screen.contains(&field())
            && screen.contains(
                "the branch name is empty — name the branch the worktree is for; nothing was \
                 created",
            )
    })?;

    harness.send(sidebar, "taken")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the existing target's refusal in the field",
        |screen| {
            let screen = flat(screen);
            screen.contains(&field())
                && screen.contains(&format!(
                    "{} already exists — [worktrees] path puts the branch \"taken\" there; nothing \
                 was created",
                    text(&taken)
                ))
        },
    )?;
    ensure!(
        project.written()? == before,
        "a refusal writes nothing: no worktree, branch or folder appeared"
    );
    ensure!(
        std::fs::read_dir(&taken)
            .context("reading taken's folder")?
            .next()
            .is_none(),
        "the existing folder is untouched"
    );

    // A name typed with a leading space is kept verbatim — never trimmed into `fix-1` — and git's
    // `check-ref-format` refuses it: nothing is written, the field stays open with the reason.
    harness.send(sidebar, "\x7f\x7f\x7f\x7f\x7f")?;
    harness.send(sidebar, " fix-1")?;
    harness.wait_for_text(sidebar, "the name with its leading space", |screen| {
        screen.contains(">  fix-1")
    })?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the invalid name's refusal in the field",
        |screen| {
            let screen = flat(screen);
            screen.contains(&field())
                && screen.contains(
                    "\" fix-1\" is not a valid branch name (git check-ref-format refused it) — \
                 nothing was created",
                )
        },
    )?;
    ensure!(
        project.written()? == before && project.tip("fix-1")?.is_none(),
        "a refused name writes nothing: no trimmed `fix-1` branch or worktree appeared"
    );

    // The field is still live: the name corrected, the worktree is created.
    harness.send(sidebar, "\x7f\x7f\x7f\x7f\x7f\x7f")?;
    harness.send(sidebar, "free")?;
    harness.wait_for_text(sidebar, "the corrected name", |screen| {
        screen.contains("> free")
    })?;
    harness.send(sidebar, "\r")?;
    let free = project.configured("free");
    harness.wait_for_text(
        sidebar,
        "the Summon picker for the corrected name",
        |screen| screen.contains(SUMMON_KEYS) && screen.contains(&text(&free)),
    )?;
    ensure!(
        project.worktrees()?.contains(&free),
        "git lists the worktree at the configured template's path"
    );
    ensure!(
        !project.sibling("free").exists(),
        "S-1: the key never falls back to the default template's folder"
    );
    harness.send(sidebar, "\x1b")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j43_a_failing_post_checkout_hook_is_reported_inert_with_what_the_read_back_found() -> Result<()>
{
    // A5: L11 (the user's hooks run; a failure is reported honestly), the outcome rule (git
    // created the worktree, then exited non-zero), ADR-0026 (a hook's escape
    // bytes are shown as `<U+001B>`); a failed creation opens no picker.
    let harness = harness!();
    let project = Project::new(&harness, "j43-hook")?;
    project.hook("#!/bin/sh\nprintf 'hook says \\033[31mred\\033[0m\\n' >&2\nexit 3\n")?;
    let sidebar = sidebar_over(&harness, &project)?;

    let hooked = project.sibling("hooked");
    create(&harness, sidebar, "hooked")?;
    let after = harness.wait_for_text(sidebar, "the failed creation's footer", |screen| {
        screen.contains(&format!(
            "{}: git created the worktree at",
            agentlemancer_core::lexicon::Phrase::NewWorktreeAction.display(harness.words())
        ))
    })?;
    ensure!(
        !after.contains(SUMMON_KEYS) && !after.contains(&field()),
        "a failed creation opens no picker and closes the field:\n{after}"
    );
    ensure!(
        project.worktrees()?.contains(&hooked),
        "git created the worktree before the hook failed"
    );

    harness.send(sidebar, "!")?;
    let notices = harness.wait_for_text(
        sidebar,
        "the notice with git's and the hook's words",
        |screen| {
            let screen = flat(screen);
            screen.contains("then exited with status 3")
                && screen.contains("the worktree is there and its setup may be incomplete")
                && screen.contains("what git and its hooks wrote:")
                && screen.contains("hook says <U+001B>[31mred<U+001B>[0m")
        },
    )?;
    ensure!(
        !notices.contains('\u{1b}'),
        "no raw escape reaches the screen:\n{notices:?}"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "the worktree's row after the failed hook",
        |screen| worktree_row(screen, "ψ hooked").is_some(),
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j43_the_cockpit_answers_input_while_a_creations_hook_runs() -> Result<()> {
    // A8 (`ADR-0024`: nothing blocks the tick or the input loop): a `post-checkout` hook held on a
    // FIFO; while it waits the field says it is creating, `esc` hides it (git is not stopped),
    // `?` opens the key map naming `n`; released, the worktree is reported and drawn, and no
    // picker opens for a field the operator closed.
    let harness = harness!();
    let project = Project::new(&harness, "j43-slow")?;
    let hold = Hold {
        released: project.sandbox.root().join("hook.released"),
    };
    let started = project.sandbox.root().join("hook.started");
    project.hook(&hold.hook(&started))?;
    let sidebar = sidebar_over(&harness, &project)?;

    create(&harness, sidebar, "slow")?;
    harness.wait_for_text(sidebar, "the field saying it is creating", |screen| {
        screen.contains(&field()) && screen.contains("creating")
    })?;
    harness.wait_for("the hook to be running", |_| {
        Ok(started.exists().then_some(()))
    })?;

    // The hook is blocked: the cockpit answers keys all the same.
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc to hide the field while git runs", |screen| {
        !screen.contains(&field())
    })?;
    harness.send(sidebar, "?")?;
    harness.wait_for_text(sidebar, "the key map naming n while git runs", |screen| {
        screen.contains("this list") && screen.contains("a new worktree from a name")
    })?;
    harness.send(sidebar, "\x1b")?;
    let answered = harness.wait_for_text(sidebar, "the key map closed", |screen| {
        !screen.contains("this list")
    })?;
    ensure!(
        !answered.contains("created the branch \"slow\""),
        "control: every key above was answered while the creation had not finished:\n{answered}"
    );

    // Released: the creation is reported and drawn; the hidden field opens no picker.
    hold.release()?;
    let screen = harness.wait_for_text(sidebar, "the creation reported and drawn", |screen| {
        screen.contains("created the branch \"slow\" from the base main")
            && worktree_row(screen, "ψ slow").is_some()
    })?;
    ensure!(
        !screen.contains(SUMMON_KEYS),
        "no picker opens for a field the operator closed:\n{screen}"
    );
    if project.worktrees()?.contains(&project.sibling("slow")) {
        Ok(())
    } else {
        bail!("git lists proj-slow once the hook returned")
    }
}

/// The removal dialog's question for the worktree folder `folder` (ADR-0043; J42's `question`).
fn question(folder: &str) -> String {
    format!("Delete the worktree \"{folder}\"? Yes / No")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "Both doors held, then both opened: one story."
)]
fn j43_no_removal_is_decided_while_a_creations_hook_runs_and_both_doors_open_after_it() -> Result<()>
{
    // Round-1 review F-1 (ADR-0044; prime directive, L11): git registers the new
    // worktree before `post-checkout` runs, so its row is drawn while the hook still sets the
    // folder up. While the creation runs, `d` on that row is refused naming the creation with no
    // dialog and the folder kept, and a Bury that empties another worktree offers no removal.
    // Released, the hook's setup lands in the folder; then the offer and `d`'s dialog both open —
    // the controls that the creation, and nothing else, held them.
    let harness = harness!();
    let project = Project::new(&harness, "j43-guard")?;
    let old = project.add("old")?;
    let spare = project.add("spare")?;
    harness.write_transcript_in("j43-old", "old dead agent", &old)?;
    harness.write_transcript_in("j43-spare", "spare dead agent", &spare)?;
    harness.track(&["j43-old", "j43-spare"])?;
    // Installed after the two `git worktree add`s above, which would run it too.
    let hold = Hold {
        released: project.sandbox.root().join("hook.released"),
    };
    let started = project.sandbox.root().join("hook.started");
    project.hook(&hold.hook_then_setup(&started))?;
    let sidebar = sidebar_over(&harness, &project)?;
    harness.wait_for_text(
        sidebar,
        "both Dead agents under their worktrees",
        |screen| {
            worktree_row(screen, "ψ old").is_some()
                && worktree_row(screen, "ψ spare").is_some()
                && screen.contains("old dead agent")
                && screen.contains("spare dead agent")
        },
    )?;

    create(&harness, sidebar, "slow")?;
    harness.wait_for("the hook to be running", |_| {
        Ok(started.exists().then_some(()))
    })?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(
        sidebar,
        "the hidden field, and ψ slow drawn while its hook runs",
        |screen| !screen.contains(&field()) && worktree_row(screen, "ψ slow").is_some(),
    )?;
    let slow = project.sibling("slow");

    // `d` on the worktree being created: refused, naming it; no dialog; nothing removed.
    harness.select_worktree_row(sidebar, "ψ slow")?;
    harness.send(sidebar, "d")?;
    let screen = harness.wait_for_text(sidebar, "d refused while the creation runs", |screen| {
        flat(screen).contains("agentlemancer is still creating the worktree slow")
    })?;
    ensure!(
        !screen.contains(&question("proj-slow")),
        "no removal dialog may open while the creation's hook runs:\n{screen}"
    );
    ensure!(
        slow.is_dir() && !hold.released.exists(),
        "proj-slow must still be there, its hook still held"
    );

    // ADR-0020's offer: the Bury empties a worktree of Cards, and no removal may be offered.
    harness.select_tree_card(sidebar, 0)?;
    let first = harness.sidebar(sidebar)?;
    let (buried_title, other_title, buried_folder, other_folder) = match first.selected_line() {
        Some((_, line)) if line.contains("old dead agent") => (
            "old dead agent",
            "spare dead agent",
            "proj-old",
            "proj-spare",
        ),
        Some((_, line)) if line.contains("spare dead agent") => (
            "spare dead agent",
            "old dead agent",
            "proj-spare",
            "proj-old",
        ),
        _ => bail!(
            "the first agent row is neither Dead agent:\n{}",
            first.text()
        ),
    };
    harness.send(sidebar, "b")?;
    let screen = harness.wait_for_text(sidebar, "the Bury's line", |screen| {
        screen.contains("u to undo")
    })?;
    ensure!(
        !screen.contains(&question(buried_folder)),
        "no removal may be offered while the creation's hook runs:\n{screen}"
    );

    // Released: the creation is settled, and the hook's setup is in the folder it set up.
    hold.release()?;
    harness.wait_for_text(sidebar, "the creation reported", |screen| {
        screen.contains("created the branch \"slow\" from the base main")
    })?;
    harness.wait_for("the hook's setup in proj-slow", |_| {
        Ok(slow.join(".setup-done").is_file().then_some(()))
    })?;
    ensure!(
        project.worktrees()?.contains(&slow),
        "git lists proj-slow once the hook returned"
    );
    ensure!(
        old.is_dir() && spare.is_dir(),
        "neither Dead agent's worktree was removed"
    );

    // The controls: with the creation settled, the same two doors open.
    // EDITED (Arc 20 slice 6): immersive's footer keeps the Bury's `buried "<title>"
    // · u to undo` clause beside the creation's report, so the Buried agent's title is judged on the
    // list's agent rows, not on the whole screen.
    harness.wait_for_text(sidebar, "the other Dead agent still listed", |screen| {
        let rows = agentlemancer_e2e::agent_rows(screen);
        rows.iter().any(|row| row.contains(other_title))
            && !rows.iter().any(|row| row.contains(buried_title))
    })?;
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "b")?;
    harness.wait_for_text(
        sidebar,
        "ADR-0020's offer once no creation runs",
        |screen| screen.contains(&question(other_folder)),
    )?;
    harness.send(sidebar, "n")?;
    harness.wait_for_text(sidebar, "the offer answered No", |screen| {
        !screen.contains(&question(other_folder))
    })?;
    harness.select_worktree_row(sidebar, "ψ slow")?;
    harness.send(sidebar, "d")?;
    harness.wait_for_text(sidebar, "d's dialog once no creation runs", |screen| {
        screen.contains(&question("proj-slow"))
    })?;
    harness.send(sidebar, "n")?;
    harness.wait_for_text(sidebar, "the dialog answered No", |screen| {
        !screen.contains(&question("proj-slow"))
    })?;
    ensure!(
        slow.join(".setup-done").is_file() && old.is_dir() && spare.is_dir(),
        "answering No removes nothing"
    );
    Ok(())
}

/// What a held hook waits for: a file it polls for (the hook's own wait, not the test's). The
/// release creates it, so it can neither block the test nor be missed by a hook that has not
/// reached its loop yet; dropping the hold releases it too, so a run that fails early leaves no
/// hook — and no git — waiting.
struct Hold {
    released: PathBuf,
}

impl Hold {
    /// The hook body: mark `started`, then wait for the release.
    fn hook(&self, started: &Path) -> String {
        format!(
            "#!/bin/sh\n: > '{}'\nwhile [ ! -e '{}' ]; do sleep 0.05; done\nexit 0\n",
            text(started),
            text(&self.released)
        )
    }

    /// [`Self::hook`]'s body, then the setup a hook does in the worktree it runs in: one file,
    /// `.setup-done`, written once released — a write that fails (exit 2) when the folder was
    /// removed under it.
    fn hook_then_setup(&self, started: &Path) -> String {
        format!(
            "#!/bin/sh\n: > '{}'\nwhile [ ! -e '{}' ]; do sleep 0.05; done\nprintf 'setup\\n' > .setup-done || exit 2\nexit 0\n",
            text(started),
            text(&self.released)
        )
    }

    fn release(&self) -> Result<()> {
        std::fs::write(&self.released, "go\n")
            .with_context(|| format!("writing {}", self.released.display()))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
