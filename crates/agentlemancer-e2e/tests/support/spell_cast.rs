//! Shared helpers of the Arc 22 slice 1 Spell journeys (J57–J60):
//! a Spell file in the sandbox's spells folder, the
//! Spellbook driven through its real keys, the answer form's words in both presentations, the
//! stand-in Harnesses, a recording `git` shim, the repository `proj`, and the witnesses a Step leaves
//! outside the spells folder. Included with `#[path]` by each journey; not every journey uses every
//! helper.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::fmt::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::strip_file_url;
use agentlemancer_e2e::{Harness, Placement, per_words, window_cols_lua, worktree_row};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;

/// The Spellbook list's key row (today's words).
pub const LIST_KEYS: &str = "enter choose  esc close";

/// What each stand-in Harness prints once it runs, its token appended (J43's pattern).
pub const READY: &str = "S1-UP-";

/// The Harness tokens, each with a distinct configured stand-in.
pub const KINDS: [&str; 3] = ["claude", "opencode", "omp"];

/// K1: the text field's key row; `last` for the last Input.
#[must_use]
pub fn text_keys(last: bool) -> &'static str {
    if last {
        per_words(
            "type the answer  enter cast  esc cancel",
            "type the answer  enter send  esc cancel",
        )
    } else {
        "type the answer  enter next  esc cancel"
    }
}

/// K2: the picker's key row; `last` for the last Input.
#[must_use]
pub fn picker_keys(last: bool) -> &'static str {
    if last {
        per_words(
            "j/k pick  enter cast  esc cancel",
            "j/k pick  enter send  esc cancel",
        )
    } else {
        "j/k pick  enter choose  esc cancel"
    }
}

/// C1: the context line's opening word.
#[must_use]
pub fn context_word() -> &'static str {
    per_words("Crypt: ", "project: ")
}

/// L1: the label line of Input `n` of `of`.
#[must_use]
pub fn label_line(label: &str, n: usize, of: usize) -> String {
    format!("{label} ({n} of {of})")
}

/// R6: the flash of a cast cancelled before its first Step.
#[must_use]
pub fn not_cast(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' was not cast"),
        &format!("script '{name}' was not sent"),
    )
    .to_owned()
}

/// R2/R4's opening words.
#[must_use]
pub fn cannot_cast() -> &'static str {
    per_words("cannot be cast", "can't be sent")
}

/// FT3: the running footer's Step clause.
#[must_use]
pub fn step_clause(k: usize, of: usize, kind: &str) -> String {
    format!("· step {k}/{of}: {kind}")
}

/// A screen as one line, every run of whitespace one space.
#[must_use]
pub fn flat(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A pane's lines joined with their trailing blanks dropped: a wrapped line reads whole.
#[must_use]
pub fn unwrapped(screen: &str) -> String {
    screen.lines().map(str::trim_end).collect()
}

#[must_use]
pub fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Starts a private mux `cols` wide; `None` when the journey must skip.
///
/// # Errors
///
/// A mux that could not start.
pub fn start(cols: u16) -> Result<Option<Harness>> {
    Harness::start_with_mux_lua(&window_cols_lua(cols))
}

/// [`start`] with `shims` first on every child's `PATH`.
///
/// # Errors
///
/// A mux that could not start.
pub fn start_with_shims(cols: u16, shims: &Path) -> Result<Option<Harness>> {
    Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(cols), shims)
}

/// The real `git` on this test's `PATH`.
///
/// # Errors
///
/// No `git` on `PATH`.
pub fn real_git() -> Result<PathBuf> {
    std::env::var_os("PATH")
        .and_then(|path| {
            std::env::split_paths(&path)
                .map(|dir| dir.join("git"))
                .find(|candidate| candidate.is_file())
        })
        .context("a real git on PATH")
}

/// Writes an executable `/bin/sh` script through `agentlemancer_testkit`'s one writer, so no fork
/// of this test process can hold it open for writing when it is executed (`ETXTBSY`).
///
/// # Errors
///
/// The writer fails.
pub fn script(path: &Path, body: &str) -> Result<()> {
    Ok(agentlemancer_testkit::write_executable(
        path,
        &format!("#!/bin/sh\n{body}\n"),
    )?)
}

/// A `git` shim in `dir` that appends each argv (one line, words joined by a tab) to `log`, then
/// runs the real `git`.
///
/// # Errors
///
/// Any filesystem failure, or no real git.
pub fn recording_git(dir: &Path, log: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let real = real_git()?;
    script(
        &dir.join("git"),
        &format!(
            "(IFS='\t'; printf '%s\\n' \"$*\") >> '{}'\nexec '{}' \"$@\"",
            text(log),
            text(&real)
        ),
    )
}

/// Every argv the recording `git` saw, split into words.
///
/// # Errors
///
/// A log that exists and cannot be read.
pub fn git_calls(log: &Path) -> Result<Vec<Vec<String>>> {
    match std::fs::read_to_string(log) {
        Ok(lines) => Ok(lines
            .lines()
            .map(|line| line.split('\t').map(str::to_owned).collect())
            .collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error).with_context(|| format!("reading {}", log.display())),
    }
}

/// A `git` shim in `dir` that, for a call whose working folder or arguments name `held`, creates `started`
/// and blocks reading `gate` while `flag` exists, then runs the real `git`; every other call, and every call
/// once `flag` is gone, passes straight through. It holds one repository's calls (the Spell's own check)
/// and never the cockpit's gather, which never names that repository.
///
/// # Errors
///
/// Any filesystem failure, or no real git.
pub fn holding_git(
    dir: &Path,
    held: &Path,
    flag: &Path,
    gate: &Path,
    started: &Path,
) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let real = real_git()?;
    script(
        &dir.join("git"),
        &format!(
            "case \"$PWD $*\" in *'{held}'*) if [ -e '{flag}' ]; then touch '{started}'; \
             read line < '{gate}'; fi;; esac\nexec '{real}' \"$@\"",
            held = text(held),
            flag = text(flag),
            started = text(started),
            gate = text(gate),
            real = text(&real),
        ),
    )
}

/// A `git` shim in `dir` that stands in for the **write** of `git worktree add`: for each rule
/// `(needle, on_write, status)`, a `worktree add` whose arguments contain `needle` runs the shell
/// fragment `on_write` and exits `status` instead of the real git; every other call runs the real `git`.
///
/// # Errors
///
/// Any filesystem failure, or no real git.
pub fn writing_git(dir: &Path, rules: &[(&str, &str, u8)]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let real = real_git()?;
    let mut arms = String::new();
    for (needle, on_write, status) in rules {
        // Writing to a `String` cannot fail.
        let _ = write!(
            arms,
            "*'worktree add'*'{needle}'*) {on_write}\nexit {status};;\n"
        );
    }
    let body = format!("case \"$*\" in\n{arms}esac\nexec '{}' \"$@\"", text(&real));
    script(&dir.join("git"), &body)
}

/// G8: no recorded argv holds the word `fetch` (nor `pull`, `clone`, `push`).
///
/// # Errors
///
/// A built-in network call, or an unreadable log.
pub fn ensure_no_network_git(log: &Path) -> Result<()> {
    for call in git_calls(log)? {
        ensure!(
            !call
                .iter()
                .any(|word| matches!(word.as_str(), "fetch" | "pull" | "clone" | "push")),
            "agentlemancer ran a network git command: {call:?}"
        );
    }
    Ok(())
}

/// A startup file in the private home (every spawn runs `/bin/zsh -l …`) and one stand-in per
/// Harness in `[programs]`. Before the sidebar starts: the config is read once.
///
/// # Errors
///
/// Any filesystem failure.
pub fn configure_stand_ins(harness: &Harness) -> Result<()> {
    let home = harness
        .claude_home()
        .parent()
        .context("Claude Code's home sits in HOME")?
        .to_path_buf();
    std::fs::write(home.join(".zshrc"), "# S1: zsh asks nothing\n")
        .with_context(|| format!("writing {}", home.join(".zshrc").display()))?;
    let mut programs = String::from("[programs]\n");
    for kind in KINDS {
        let stand_in = harness.work_dir().join(format!("s1-stand-in-{kind}"));
        script(
            &stand_in,
            &format!("printf '%s\\n' '{READY}{kind}'\nexec cat"),
        )?;
        programs += &[kind, " = \"", &text(&stand_in), "\"\n"].concat();
    }
    harness.write_config(&programs)
}

/// Writes the Spell file `file` (non-executable, mode 0644) into the spells folder.
///
/// # Errors
///
/// Any filesystem failure.
pub fn spell_file(harness: &Harness, file: &str, body: &str) -> Result<PathBuf> {
    let dir = harness.spells_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(file);
    std::fs::write(&path, body).with_context(|| format!("writing {}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))
        .with_context(|| format!("mode 0644 on {}", path.display()))?;
    Ok(path)
}

/// A folder for what Steps record, outside the spells folder.
///
/// # Errors
///
/// No temp dir.
pub fn witness() -> Result<tempfile::TempDir> {
    tempfile::TempDir::new().context("a temp dir for the witnesses")
}

/// The system `mkfifo`, by absolute path: a direct child of the test must not search its caller's `PATH`.
pub const MKFIFO: &str = "/usr/bin/mkfifo";

/// A FIFO at `path`, made by [`MKFIFO`] in a **sealed** environment: cleared, a system `PATH` only, no
/// stdin — the child inherits none of the caller's roots (`HOME`, `XDG_*`, `PI_CODING_AGENT_DIR`) or
/// credentials (the s-built review F-1 pattern, `opencode_attach_order_journey.rs`).
///
/// # Errors
///
/// `mkfifo` failed.
pub fn fifo(path: &Path) -> Result<()> {
    fifo_with(Path::new(MKFIFO), path)
}

/// [`fifo`] through `program` (a recording stand-in in the helper's own test).
///
/// # Errors
///
/// `program` could not run or failed.
pub fn fifo_with(program: &Path, path: &Path) -> Result<()> {
    let status = Command::new(program)
        .arg(path)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(std::process::Stdio::null())
        .status()
        .with_context(|| format!("running {}", program.display()))?;
    ensure!(status.success(), "mkfifo {} failed", path.display());
    Ok(())
}

/// How long [`release`] waits for a reader to be at the FIFO before it fails (D19).
pub const RELEASE_WITHIN: Duration = Duration::from_secs(10);

/// `O_NONBLOCK`: opening a FIFO write-only then returns at once — `ENXIO` while nobody reads it —
/// instead of waiting for a reader forever; opened read-only it returns at once without a writer.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(any(target_os = "macos", target_os = "freebsd")))]
pub const O_NONBLOCK: i32 = 0o4000;

/// `ENXIO`: a non-blocking write-only open of a FIFO that no process has open for reading.
const ENXIO: i32 = 6;

/// The write end of the FIFO at `path`, opened without ever blocking: it retries only while no reader
/// has the FIFO open (`ENXIO`), at most until `within` has passed (D19, standing clause 8). It never
/// opens the read end itself — a reader that is not there is a failure, not something to manufacture.
///
/// # Errors
///
/// No reader appeared within `within` (the held command never started, or already ended — a held git
/// call is killed at its 2 000 ms bound), or the FIFO could not be opened for another reason.
pub fn open_gate(path: &Path, within: Duration) -> Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let deadline = Instant::now() + within;
    loop {
        match std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(path)
        {
            Ok(writer) => return Ok(writer),
            Err(error) if error.raw_os_error() == Some(ENXIO) => {
                ensure!(
                    Instant::now() < deadline,
                    "no reader opened {} within {within:?}: the held command never started or had \
                     already ended before its release",
                    path.display()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("opening {} to release it", path.display()));
            }
        }
    }
}

/// Writes the one line that releases a reader through `writer`, the end [`open_gate`] returned.
///
/// # Errors
///
/// The reader departed between the open and the write, or the write failed.
pub fn hand_over(mut writer: std::fs::File, path: &Path) -> Result<()> {
    use std::io::Write as _;
    match writer.write_all(b"go\n") {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {
            Err(error).with_context(|| {
                format!(
                    "the reader of {} departed before its release was written",
                    path.display()
                )
            })
        }
        Err(error) => Err(error).with_context(|| format!("releasing {}", path.display())),
    }
}

/// [`release`] with its own deadline.
///
/// # Errors
///
/// See [`open_gate`] and [`hand_over`].
pub fn release_within(path: &Path, within: Duration) -> Result<()> {
    hand_over(open_gate(path, within)?, path)
}

/// Releases one reader blocked on `path` with one line, waiting at most [`RELEASE_WITHIN`] for the
/// reader to be there and failing loudly — with the path and which way it went wrong — when it never
/// arrives or has departed.
///
/// # Errors
///
/// See [`release_within`].
pub fn release(path: &Path) -> Result<()> {
    release_within(path, RELEASE_WITHIN)
}

/// The repository `repo` on `main` (one commit) in its own sandbox — named apart from the harness's
/// own plain work folder, whose project is titled `proj` (`agentlemancer_e2e::PROJECT_NAME`).
pub struct Project {
    pub sandbox: GitSandbox,
    pub repo: PathBuf,
    /// The repository folder's name (`repo` for [`Project::new`]); worktrees sit beside it as `<name>-<slug>`.
    pub name: String,
}

impl Project {
    /// # Errors
    ///
    /// A git failure.
    pub fn new(harness: &Harness, tag: &str) -> Result<Self> {
        Self::named(harness, tag, "repo")
    }

    /// [`Project::new`] with the repository folder called `name` (two projects in one cockpit need two names).
    ///
    /// # Errors
    ///
    /// A git failure.
    pub fn named(harness: &Harness, tag: &str, name: &str) -> Result<Self> {
        let sandbox = GitSandbox::new(&harness.work_dir().with_file_name(tag))?;
        let repo = sandbox.root().join(name);
        sandbox.git(
            sandbox.root(),
            &["init", "--quiet", "-b", "main", &text(&repo)],
        )?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        Ok(Self {
            sandbox,
            repo,
            name: name.to_owned(),
        })
    }

    /// Where the default template puts the worktree for `slug`.
    #[must_use]
    pub fn sibling(&self, slug: &str) -> PathBuf {
        self.sandbox.root().join(format!("{}-{slug}", self.name))
    }

    /// Adds `repo-<branch>` on a new branch from `main`.
    ///
    /// # Errors
    ///
    /// A git failure.
    pub fn add(&self, branch: &str) -> Result<PathBuf> {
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

    /// Every worktree `git worktree list` names.
    ///
    /// # Errors
    ///
    /// A git failure.
    pub fn worktrees(&self) -> Result<Vec<PathBuf>> {
        let porcelain = self
            .sandbox
            .git(&self.repo, &["worktree", "list", "--porcelain"])?;
        Ok(porcelain
            .lines()
            .filter_map(|line| line.strip_prefix("worktree "))
            .map(PathBuf::from)
            .collect())
    }

    /// Whether `refs/heads/<branch>` exists.
    ///
    /// # Errors
    ///
    /// A git that could not run.
    pub fn has_branch(&self, branch: &str) -> Result<bool> {
        Ok(self
            .sandbox
            .git_output(
                &self.repo,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
            )?
            .status
            .success())
    }

    /// The repository's `post-checkout` hook, executable.
    ///
    /// # Errors
    ///
    /// Any filesystem failure.
    pub fn hook(&self, body: &str) -> Result<()> {
        let path = self.repo.join(".git/hooks/post-checkout");
        agentlemancer_testkit::write_executable(&path, &format!("#!/bin/sh\n{body}\n"))
            .with_context(|| format!("writing {}", path.display()))
    }
}

/// Adds `repo` as a project, starts the sidebar in a new tab, waits for the main checkout's row.
///
/// # Errors
///
/// A failed start, or a row that never appeared.
pub fn sidebar_over(harness: &Harness, repo: &Path) -> Result<u64> {
    harness.run_agentlemancer(&["project", "add", &text(repo)])?;
    let sidebar = start_sidebar(harness)?;
    harness.wait_for_text(sidebar, "the project's main checkout row", |screen| {
        worktree_row(screen, "⌂ main").is_some()
    })?;
    Ok(sidebar)
}

/// The words the cockpit draws until its first accepted snapshot: the immersive title screen's line
/// and plain's empty-list line (`render/title.rs`, `render.rs` `list.empty`).
const FIRST_GATHER_HELD: [&str; 2] = [
    "Waiting for the first observation",
    "observing the first tick...",
];

/// Starts the sidebar in a new tab and waits until **its first snapshot is accepted**: the footer
/// `start_agentlemancer` waits for is also drawn over the title screen, where every world key
/// (`S` among them) is refused with `Still reading Sessions`, so a caller that sends `S` right
/// after the footer races the first gather (D12). The witness is a frame that carries neither
/// held-state line — state, never time — and it serves a world with no project row too.
///
/// # Errors
///
/// A failed start, or a first gather that never ended inside the deadline.
pub fn start_sidebar(harness: &Harness) -> Result<u64> {
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    wait_accepted_world(harness, sidebar)?;
    Ok(sidebar)
}

/// Waits until `sidebar` has drawn a frame after its first accepted snapshot (see [`start_sidebar`]).
///
/// # Errors
///
/// The first gather never ended inside the deadline.
pub fn wait_accepted_world(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.wait_for_text(sidebar, "the first accepted snapshot", |screen| {
        FIRST_GATHER_HELD.iter().all(|held| !screen.contains(held))
    })?;
    Ok(())
}

/// From the first project's header, moves the sidebar's selection down one `j` at a time until the
/// selected line contains `needle` (an agent's title, a worktree label).
///
/// # Errors
///
/// The row was never selected within 40 moves.
pub fn select_row_containing(harness: &Harness, sidebar: u64, needle: &str) -> Result<()> {
    harness.select_first_crypt_header(sidebar)?;
    for _ in 0..40 {
        let screen = harness.sidebar(sidebar)?;
        if screen
            .selected_line()
            .is_some_and(|(_, line)| line.contains(needle))
        {
            return Ok(());
        }
        let before = screen.selected_line().map(|(at, _)| at);
        harness.send(sidebar, "j")?;
        harness.wait_for(&format!("j to move toward {needle}"), |h| {
            let now = h.sidebar(sidebar)?;
            Ok((now.selected_line().map(|(at, _)| at) != before).then_some(()))
        })?;
    }
    bail!("no row containing {needle:?} was selected within 40 moves")
}

/// Opens the Spellbook on its list, peeling a retained transcript back.
///
/// # Errors
///
/// A Spellbook that never opened.
pub fn open_list(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, "S")?;
    let screen = harness.wait_for_text(sidebar, "the Spellbook to open", |screen| {
        screen.contains(LIST_KEYS) || screen.contains("esc back")
    })?;
    if !screen.contains(LIST_KEYS) {
        harness.send(sidebar, "\x1b")?;
        harness.wait_for_text(sidebar, "the Spellbook's list", |screen| {
            screen.contains(LIST_KEYS)
        })?;
    }
    Ok(())
}

/// Closes every Spellbook view back to the bare sidebar.
///
/// # Errors
///
/// A Spellbook that never closed.
pub fn close_spellbook(harness: &Harness, sidebar: u64) -> Result<()> {
    for _ in 0..3 {
        let screen = harness.text(sidebar)?;
        if !screen.contains(LIST_KEYS) && !screen.contains("esc back") {
            return Ok(());
        }
        harness.send(sidebar, "\x1b")?;
        harness.wait_for_text(sidebar, "esc to peel one Spellbook view", |now| {
            now != screen
        })?;
    }
    bail!("the Spellbook did not close within three esc")
}

/// A Spell file's authored `name = "…"` (its first such line).
fn authored_name(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().and_then(|body| {
        body.lines().find_map(|line| {
            line.strip_prefix("name = \"")
                .and_then(|rest| rest.strip_suffix('"'))
                .map(str::to_owned)
        })
    })
}

/// Whether a Spellbook row's `line` is the row of `name` in `spells`: the file name, or its authored
/// name; and when another Spell file of the folder shares that authored name, only the row that carries this file's
/// disambiguation `(<file>)` — `Same (a.toml)` is never `b.toml`'s.
fn row_is(spells: &Path, name: &str) -> impl Fn(&str) -> bool + use<> {
    let authored = authored_name(&spells.join(name));
    let twins = authored.as_ref().is_some_and(|wanted| {
        std::fs::read_dir(spells)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                let file = entry.file_name().to_string_lossy().into_owned();
                file != name
                    && entry.path().extension().is_some_and(|ext| ext == "toml")
                    && authored_name(&entry.path()).as_ref() == Some(wanted)
            })
    });
    let names: Vec<String> = std::iter::once(name.to_owned()).chain(authored).collect();
    let marked = format!("({name})");
    move |line: &str| {
        let words = format!(" {} ", flat(line));
        if twins {
            words.contains(&marked)
        } else {
            names
                .iter()
                .any(|wanted| words.contains(&format!(" {} ", flat(wanted))))
        }
    }
}

/// Moves the Spellbook's selection, one `j` at a time, until the row naming `name` is selected — after waiting
/// until that row is **listed**: a Spellbook opened before its catalog answered shows Summon alone,
/// so a `j` sent first would walk a list that does not hold the target yet.
///
/// `name` is an executable Spell's file name or a Spell file's; since Arc 22 slice 3 a Spell file's row shows its
/// authored `name = "…"`, so a `<file>.toml` also matches the authored name read from the file —
/// and, where two files share it, only its own `(<file>)` row.
///
/// # Errors
///
/// The row was never listed or never selected.
pub fn select_spell(harness: &Harness, sidebar: u64, name: &str) -> Result<String> {
    const MAX_ROWS: usize = 16;
    let is_row = row_is(&harness.spells_dir(), name);
    harness.wait_for_text(
        sidebar,
        &format!("the row of {name} to be listed"),
        |screen| screen.lines().any(&is_row),
    )?;
    for _ in 0..MAX_ROWS {
        let screen = harness.sidebar(sidebar)?;
        if let Some((_, line)) = screen.selected_line()
            && is_row(line)
        {
            return Ok(line.to_owned());
        }
        let before = screen.selected_line().map(|(at, _)| at);
        harness.send(sidebar, "j")?;
        harness.wait_for(&format!("j to move toward {name}"), |h| {
            let now = h.sidebar(sidebar)?;
            Ok((now.selected_line().map(|(at, _)| at) != before).then_some(()))
        })?;
    }
    bail!("the Spellbook row {name} was never selected within {MAX_ROWS} rows")
}

/// `S`, the row `file`, `enter`: the cast's initiation.
///
/// # Errors
///
/// See [`open_list`] and [`select_spell`].
pub fn begin(harness: &Harness, sidebar: u64, file: &str) -> Result<()> {
    open_list(harness, sidebar)?;
    select_spell(harness, sidebar, file)?;
    harness.send(sidebar, "\r")
}

/// Waits for the text field of Input `n` of `of` labelled `label`, types `answer`, and presses
/// `enter`.
///
/// # Errors
///
/// A field that never appeared.
pub fn answer_text(
    harness: &Harness,
    sidebar: u64,
    (label, n, of): (&str, usize, usize),
    answer: &str,
) -> Result<String> {
    let field = harness.wait_for_text(sidebar, &format!("the field {label}"), |screen| {
        screen.contains(&label_line(label, n, of)) && screen.contains(text_keys(n == of))
    })?;
    harness.send(sidebar, answer)?;
    harness.send(sidebar, "\r")?;
    Ok(field)
}

/// Waits for the picker of Input `n` of `of` labelled `label`, presses `j` `downs` times, and
/// `enter`.
///
/// # Errors
///
/// A picker that never appeared.
pub fn answer_choice(
    harness: &Harness,
    sidebar: u64,
    (label, n, of): (&str, usize, usize),
    downs: usize,
) -> Result<String> {
    let picker = harness.wait_for_text(sidebar, &format!("the picker {label}"), |screen| {
        screen.contains(&label_line(label, n, of)) && screen.contains(picker_keys(n == of))
    })?;
    for _ in 0..downs {
        harness.send(sidebar, "j")?;
    }
    harness.send(sidebar, "\r")?;
    Ok(picker)
}

/// Waits until the sidebar's screen (footer included) contains `needle`.
///
/// # Errors
///
/// It never did.
pub fn wait_footer(harness: &Harness, sidebar: u64, what: &str, needle: &str) -> Result<String> {
    harness.wait_for_text(sidebar, what, |screen| flat(screen).contains(needle))
}

/// Opens the Spellbook onto the retained transcript and waits until every one of `lines` is on
/// screen (the summary block is drawn last).
///
/// # Errors
///
/// A transcript that never showed them.
pub fn transcript_with(harness: &Harness, sidebar: u64, lines: &[&str]) -> Result<String> {
    close_spellbook(harness, sidebar)?;
    harness.send(sidebar, "S")?;
    harness.wait_for_text(sidebar, "the transcript's summary", |screen| {
        let joined = flat(screen);
        lines.iter().all(|line| joined.contains(&flat(line)))
    })
}

/// One pane as `wezterm cli list --format json` reports it.
#[derive(Debug, Clone)]
pub struct Listed {
    pub pane: u64,
    pub tab: u64,
    pub window: u64,
    pub cwd: PathBuf,
    pub tab_title: String,
    pub title: String,
}

/// Every pane of the private mux.
///
/// # Errors
///
/// A listing that failed or did not parse.
pub fn listed(harness: &Harness) -> Result<Vec<Listed>> {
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
                cwd: PathBuf::from(strip_file_url(&string("cwd"))),
                tab_title: string("tab_title"),
                title: string("title"),
            })
        })
        .collect()
}

/// Waits for the one new pane in `folder` running `kind`'s stand-in, and checks no other Harness's
/// stand-in ran there.
///
/// # Errors
///
/// No such pane, another Harness, or more than one new pane.
pub fn arrival(harness: &Harness, before: &[Listed], folder: &Path, kind: &str) -> Result<Listed> {
    let known: Vec<u64> = before.iter().map(|found| found.pane).collect();
    let arrived = harness.wait_for(&format!("one new pane in {}", folder.display()), |h| {
        Ok(listed(h)?
            .into_iter()
            .find(|found| !known.contains(&found.pane) && found.cwd == folder))
    })?;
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
        "the summon runs {kind}'s program and no other: {ran:?}, screen {screen:?}"
    );
    let now = listed(harness)?;
    let fresh: Vec<&Listed> = now
        .iter()
        .filter(|found| !known.contains(&found.pane))
        .collect();
    ensure!(fresh.len() == 1, "exactly one pane arrives: {fresh:?}");
    Ok(arrived)
}

/// Reads a witness file, or `None` when the Step never wrote it.
///
/// # Errors
///
/// A file that exists and cannot be read.
pub fn read_witness(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}
