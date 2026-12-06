//! A real, hermetically-isolated git repository plus one linked worktree, built fresh under a
//! caller-given temp root — the scaffolding [`crate::Harness`]/[`crate::playground::Playground`]
//! based journeys need to drive agentlemancer's archive path (`ADR-0020`) end to end, rather than only
//! at the adapter level (`agentlemancer-system/tests/worktree_remove_adapter.rs`).
//!
//! # Why this exists, and why it is not a port
//!
//! `ADR-0021`'s D1: this is test scaffolding, spelled the way
//! `agentlemancer-system/tests/repo_probe.rs` and `.../worktree_remove_adapter.rs`'s own `Sandbox`
//! already shell real `git` from a temp directory — never through `agentlemancer-system`, and never
//! taught to agentlemancer's own production code. Every `git` invocation here is isolated exactly the
//! way `Sandbox::git` isolates its own: an explicit `HOME` inside the fixture's own tree, global
//! and system git config pointed at a file that does not exist, and `GIT_TERMINAL_PROMPT`/
//! `GIT_DIR`/`GIT_WORK_TREE` neutralised — so this module can never read or write the real
//! developer's `~/.gitconfig`, whatever environment the test process itself inherited (D2).
//!
//! # Failure is loud, not partial
//!
//! [`GitFixture::build`] runs several `git` calls in sequence, each through `require_git_success`,
//! and returns on the first failure (`?`), so there is no path back out of this function carrying
//! a `GitFixture` built from only some of them — a caller either gets every path this module
//! promises, or an [`anyhow::Error`] naming the exact `git` invocation that failed and its stderr
//! verbatim. This is an ordinary consequence of early-return, not a rollback mechanism: nothing
//! here undoes a partially built directory tree on failure, because a caller that gets `Err`
//! never receives a [`GitFixture`] to act on in the first place, and the temp root it failed
//! inside is the journey's own — cleaned up (or left for a human to inspect) exactly like every
//! other failure in this crate.
//!
//! # The failure seam is a public path, not a private assumption (operator ruling R9)
//!
//! [`repo_path`] and [`worktree_path`] are `pub`, documented, and are the *same* functions
//! [`GitFixture::build`] itself uses to decide where to put the repository and the worktree — so a
//! test that needs to force `build` to fail does not have to assume, guess, or pin any internal
//! layout: it computes the same path `build` will use, occupies it before calling `build`, and
//! `build` fails against that occupied path however it chooses to order its own `git` calls
//! internally. `a_regular_file_at_the_repo_path_makes_build_fail_naming_the_command_and_stderr`
//! (below) is that test, and it drives a real, non-zero `git` result through [`GitFixture::build`]
//! itself — not through some other method — so `build` cannot stay green by returning a
//! half-built fixture: with a regular file already at `repo_path(root)`, no spelling of `git init`
//! this module might choose can succeed, because every one of them needs that path to be an
//! absent path or an empty/absent directory, and a regular file is neither (confirmed empirically
//! against the `git` installed on the design machine: `git -C <file> init` fails `exit 128`,
//! `fatal: cannot change to '…': Not a directory`; `git init <file>` fails `exit 128`, `fatal:
//! cannot mkdir …: File exists`— ENOTDIR/EEXIST either way, never a permission check, so the seam
//! holds under any privilege level and needs no assumption about which spelling `build` runs
//! first).
//!
//! # A pre-git filesystem error must not be mistakable for git's own refusal (design review round 2, DR8)
//!
//! A regular file at `repo_path(root)` can, in a plausible-but-wrong implementation, be tripped
//! over *before* any `git` process is even started — e.g. a `create_dir_all(repo_path)` call made
//! ahead of `git init`, wrapped in an `anyhow::Context` string that happens to mention `"git
//! init"` in its own prose, surfacing a plain [`std::io::Error`] (`File exists (os error 17)`)
//! rather than anything `git` itself printed. That failure is real, but it does **not** prove A1's
//! own contract — "the error names the failing invocation and carries git's own stderr" — because
//! no `git` invocation actually ran to produce that stderr. `require_git_success`'s message
//! format is therefore pinned, not left to whichever wording is convenient (see its own doc): the
//! literal, git-prefixed invocation (`"git "` immediately followed by the joined `args`, whatever
//! `build` chose to pass — `["init"]`, `["-C", "…", "init"]`, `["worktree", "add", …]`, all
//! equally valid; **the subcommand's position within `args` is deliberately not fixed**, design
//! review round 2, DR9, since `build` is free to spell a call as `git -C <path> init` or `git
//! init <path>` and this seam must hold for either) together with `git`'s own stderr **embedded
//! verbatim, unmodified** — which, for every real `git` failure this module's own `git` produces,
//! begins with git's own `fatal:` diagnostic marker. This module's own `#[cfg(test)]` proof test
//! checks for `"fatal:"` explicitly, not only for the ENOTDIR/EEXIST wording: an
//! [`std::io::Error`]'s own [`Display`](std::fmt::Display) never renders that marker, so its
//! presence is exactly what distinguishes "git ran and refused" from "git was never invoked",
//! wherever in `build`'s own choreography the failure actually happened.
//!
//! # One shared invocation, two interpretations
//!
//! `run_git` is the single place a `git` child process is ever started, and it answers with the
//! raw [`std::process::Output`] whatever the exit status was — a non-zero exit is a *successfully
//! obtained answer*, not a failure of `run_git` itself. `require_git_success` (used by
//! [`GitFixture::build`] and [`GitFixture::detach_worktree_head_with_unreferenced_commit`]) and
//! [`GitFixture::git_succeeds`] are the two ways of *interpreting* that one result — "it must have
//! succeeded, name the command and stderr if not" versus "did it succeed?" — so the strict and the
//! probing callers never have to duplicate the command setup or fight over what a non-zero exit
//! means at the shared call site (design review round 1, DR3).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail};

/// The branch every [`GitFixture::build`] creates its linked worktree on.
pub const FIXTURE_BRANCH: &str = "agentlemancer-fixture-branch";

/// The repository's own initial branch — never itself the worktree's branch, so a survival check
/// on one can never be satisfied by accident from the other.
pub const MAIN_BRANCH: &str = "main";

/// Where [`GitFixture::build`] puts the main repository under `root` — `pub` and documented
/// (operator ruling R9) so a test that must force `build` to fail can occupy this exact path
/// without assuming anything about `build`'s own internal call order. `build` itself calls this,
/// so the test and the implementation cannot drift apart.
#[must_use]
pub fn repo_path(root: &Path) -> PathBuf {
    root.join("repo")
}

/// Where [`GitFixture::build`] puts the linked worktree under `root` — see [`repo_path`]'s own
/// doc; the same public-seam reasoning applies.
#[must_use]
pub fn worktree_path(root: &Path) -> PathBuf {
    root.join("worktree")
}

/// A real repository with one initial commit, plus one linked worktree checked out on
/// [`FIXTURE_BRANCH`] — everything [`GitFixture::build`] made, and every path it made it at.
#[derive(Debug, Clone)]
pub struct GitFixture {
    /// The main checkout's own toplevel ([`repo_path`]). Never a path this module's own methods
    /// delete; D11/D4 (`ADR-0020`) promise a Bury-driven archive never touches the repository
    /// itself, and J12 (`ADR-0021`) proves exactly that from outside.
    pub repo: PathBuf,
    /// The linked worktree's own toplevel ([`worktree_path`]) — the directory agentlemancer's archive
    /// path is expected to remove, and the directory a refused archive is expected to leave
    /// standing.
    pub worktree: PathBuf,
    /// The branch `worktree` was created on ([`FIXTURE_BRANCH`]) — `ADR-0020`'s D11 promises the
    /// branch itself is never deleted, whatever happens to the worktree.
    pub branch: String,
    /// Where this fixture's own isolated `git` calls point `$HOME` — never the real one, and
    /// never a directory any caller of this module has to know about (D2).
    home: PathBuf,
}

impl GitFixture {
    /// Builds a real repository (one initial commit, on [`MAIN_BRANCH`]) and one linked worktree
    /// (on [`FIXTURE_BRANCH`]), both under `root`, and reports every path it made.
    ///
    /// `root` is created if it does not already exist. Every `git` call this makes is isolated
    /// per this module's own doc — nothing here can read or write the real developer's git
    /// configuration, whatever the calling process's own environment holds. Uses [`repo_path`]
    /// and [`worktree_path`] itself, so those functions are always where this method actually
    /// puts things.
    ///
    /// # Errors
    ///
    /// `root` cannot be created, or any `git` invocation this needs exits non-zero or cannot be
    /// run at all — via `require_git_success`, whose error names the exact command and carries
    /// its stderr verbatim, in the pinned shape its own doc describes (A1; DR8). If `root` itself
    /// cannot be created (e.g. `repo_path(root)`'s own parent is unwritable) that failure is
    /// reported as-is, without pretending to be a `git` invocation. No partially built fixture is
    /// ever returned: see this module's own doc for why that is a property of early-return, not a
    /// rollback this function performs.
    pub fn build(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
        let repo = repo_path(root);
        let worktree = worktree_path(root);
        // The fixture's own isolated $HOME — never the real developer's, and never a directory
        // any caller has to know about (D2). Created up front so every `git` invocation below
        // runs against a HOME that really exists.
        let home = root.join("home");
        std::fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;

        let repo_str = repo.to_string_lossy().into_owned();
        let worktree_str = worktree.to_string_lossy().into_owned();
        let initial_branch = format!("--initial-branch={MAIN_BRANCH}");

        // git itself creates the repository directory: a pre-emptive `create_dir_all(&repo)`
        // here would surface a filesystem error (`File exists (os error 17)`) where the failure
        // seam (A1/DR8) — a regular file at `repo_path(root)` — instead needs *git's own* stderr
        // (`fatal: cannot mkdir …: File exists`) to prove the invocation really ran.
        require_git_success(
            &home,
            root,
            &["init", "--quiet", &initial_branch, &repo_str],
        )?;
        for (key, value) in [
            ("user.name", "agentlemancer tests"),
            ("user.email", "tests@agentlemancer.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            require_git_success(&home, &repo, &["config", "--local", key, value])?;
        }
        require_git_success(
            &home,
            &repo,
            &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
        )?;
        require_git_success(
            &home,
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                FIXTURE_BRANCH,
                &worktree_str,
                MAIN_BRANCH,
            ],
        )?;

        Ok(Self {
            repo,
            worktree,
            branch: FIXTURE_BRANCH.to_owned(),
            home,
        })
    }

    /// Checks the worktree's own `HEAD` out detached, then adds one empty commit on it — the
    /// shape `ADR-0020`'s D10 gate refuses to offer archiving for: a detached `HEAD` reachable
    /// from no branch, tag, or remote (mirroring
    /// `worktree_remove_adapter.rs`'s own
    /// `a_detached_head_with_an_extra_commit_has_a_positive_count`).
    ///
    /// Affects only [`Self::worktree`] — [`Self::repo`]'s own `HEAD` is untouched, so a
    /// [`Self::git_succeeds`] probe against `repo` after calling this still reads the ordinary,
    /// safe shape.
    ///
    /// # Errors
    ///
    /// Any `git` invocation this needs exits non-zero or cannot be run at all — same discipline
    /// as [`Self::build`].
    pub fn detach_worktree_head_with_unreferenced_commit(&self) -> Result<()> {
        require_git_success(
            &self.home,
            &self.worktree,
            &["checkout", "--quiet", "--detach", "HEAD"],
        )?;
        require_git_success(
            &self.home,
            &self.worktree,
            &[
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "detached commit",
            ],
        )?;
        Ok(())
    }

    /// Runs one `git` command against `cwd`, under this fixture's own isolation, and reports
    /// whether it exited successfully — **never** an error for a non-zero exit, which is the
    /// whole point: a caller proving survival (`git rev-parse --verify --quiet refs/heads/…`) or
    /// absence needs the boolean answer, not a `bail!` on the very outcome it may be checking for.
    ///
    /// Built on `run_git`'s own `Result<Output>` — this is the "probing" interpretation of that
    /// shared result; `require_git_success` is the "strict" one, and the two exist precisely so
    /// neither has to convert the other's meaning after the fact (design review round 1, DR3).
    ///
    /// # Errors
    ///
    /// `git` itself could not be started at all (missing binary, an unreadable `cwd`) — a failure
    /// to *ask* the question, never the answer to it.
    pub fn git_succeeds(&self, cwd: &Path, args: &[&str]) -> Result<bool> {
        run_git(&self.home, cwd, args).map(|output| output.status.success())
    }
}

/// One isolated `git` invocation, shared by every [`GitFixture`] method (and by
/// [`require_git_success`]) — see this module's own doc for the isolation it applies.
///
/// Returns the raw [`std::process::Output`] whatever `git`'s exit status was: a non-zero exit is
/// an ordinary, successfully-obtained answer, not a failure of this function. That is what lets
/// [`GitFixture::git_succeeds`] (probing: "did it succeed?") and [`require_git_success`] (strict:
/// "it must have succeeded") share this one call site with two different, non-conflicting
/// interpretations of the same result (design review round 1, DR3 — the single-helper
/// requirement stands, but the helper stops being the layer that decides success/failure).
///
/// # Errors
///
/// `git` could not be started at all — a missing binary, or `cwd` not existing/not readable.
/// Never for a non-zero exit status; that is carried in the returned `Output` for the caller to
/// interpret.
fn run_git(home: &Path, cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
    // Global config pointed at a file that does not exist, on top of `isolated_git`'s cleared
    // environment, so no invocation here can read or write the real developer's `~/.gitconfig`
    // whatever the test process inherited (D1/D2).
    let absent_gitconfig = home.join("absent-gitconfig");
    isolated_git(home, cwd)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", &absent_gitconfig)
        .output()
        .with_context(|| format!("running `git {}` in {}", args.join(" "), cwd.display()))
}

/// A `git` command whose environment is **cleared** and rebuilt from the fixture alone
/// (`ADR-0032` "Testing the prime directive"): `PATH` from the test process, and `HOME`, every
/// `XDG_*` directory and `PI_CODING_AGENT_DIR` bound inside `home`, system config off, no
/// terminal prompt. No inherited `GIT_*` variable reaches it, by construction.
fn isolated_git(home: &Path, cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env_clear()
        .envs(fixture_env(home))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// The environment a fixture's children see: `PATH` from the test process, everything else bound
/// inside `home`.
fn fixture_env(home: &Path) -> Vec<(OsString, OsString)> {
    let mut vars = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        vars.push((OsString::from("PATH"), path));
    }
    vars.push((OsString::from("HOME"), home.as_os_str().to_owned()));
    for (name, dir) in [
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_STATE_HOME", ".local/state"),
        ("XDG_CACHE_HOME", ".cache"),
        ("PI_CODING_AGENT_DIR", ".omp/agent"),
    ] {
        vars.push((OsString::from(name), home.join(dir).into_os_string()));
    }
    vars.push((OsString::from("LANG"), OsString::from("C")));
    vars
}

/// [`run_git`], strict: bails with the failing invocation and `git`'s own stderr verbatim when
/// the exit is not successful — the interpretation [`GitFixture::build`] and
/// [`GitFixture::detach_worktree_head_with_unreferenced_commit`] both need (A1; design review
/// round 1, DR1/DR3).
///
/// # Errors
///
/// `git` could not be started at all (see [`run_git`]), or exited non-zero. The error message is
/// a **pinned shape**, not a free-form choice (design review round 2, DR8/DR9 — see this module's
/// own doc for why): it must contain the literal, git-prefixed invocation — `"git "` immediately
/// followed by `args` joined with spaces, verbatim, whatever `args` this particular call actually
/// received (e.g. `"git init"` for `args = ["init"]`, but equally `"git -C … init"` for `args =
/// ["-C", "…", "init"]` — **the subcommand's position within `args` is this function's caller's
/// choice, never assumed here**, DR9) — and `git`'s own stderr
/// (`String::from_utf8_lossy(&output.stderr)`) embedded **unmodified**, so a real `fatal: …` line
/// git printed reaches the caller intact rather than being paraphrased, summarized, or trimmed
/// away. A message built instead from a *description* of what this function was trying to do
/// (rather than the actual `args`/`stderr` this specific call received) does not satisfy this
/// contract, even if its wording happens to mention "init" or "worktree" in passing.
fn require_git_success(home: &Path, cwd: &Path, args: &[&str]) -> Result<()> {
    let output = run_git(home, cwd, args)?;
    if !output.status.success() {
        // The pinned shape (DR8/DR9): the literal `"git "` prefix immediately followed by the
        // caller's own argument order verbatim, then git's own stderr embedded *unmodified* —
        // never trimmed, truncated, or paraphrased (DR10), so a real `fatal: …` line git printed
        // reaches the caller exactly as `git` produced it.
        bail!(
            "git {} (in {}) failed: {}",
            args.join(" "),
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(())
}

/// A hermetic directory for real git repositories, for the worktree-fact tests (`ADR-0032`
/// "Testing the prime directive").
///
/// Every `git` child the sandbox starts runs with a cleared environment rebuilt from the sandbox
/// alone (`isolated_git`): `HOME`, every `XDG_*` directory and `PI_CODING_AGENT_DIR` bound inside
/// [`Self::home`], and system config off. The global config is the sandbox's own
/// `home/.gitconfig`, which holds an identity and nothing else that changes behaviour. Commit
/// dates are fixed, so the same commit made twice has the same id.
#[derive(Debug)]
pub struct GitSandbox {
    root: PathBuf,
    home: PathBuf,
}

/// The author and committer date of every sandbox commit.
const SANDBOX_DATE: &str = "2026-01-01T00:00:00Z";

impl GitSandbox {
    /// Creates `root` and its private home with the sandbox's global config.
    ///
    /// # Errors
    ///
    /// A directory or the config file cannot be written.
    pub fn new(root: &Path) -> Result<Self> {
        std::fs::create_dir_all(root).with_context(|| format!("creating {}", root.display()))?;
        // git reports real paths; a symlinked temp dir (macOS `/var`) must not make two
        // spellings of one worktree.
        let root = root
            .canonicalize()
            .with_context(|| format!("resolving {}", root.display()))?;
        let home = root.join("home");
        std::fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;
        std::fs::write(
            home.join(".gitconfig"),
            "[user]\n\tname = agentlemancer tests\n\temail = tests@agentlemancer.invalid\n\
             [init]\n\tdefaultBranch = main\n\
             [commit]\n\tgpgsign = false\n\
             [protocol \"file\"]\n\tallow = always\n\
             [advice]\n\tdetachedHead = false\n\
             [gc]\n\tauto = 0\n\
             [maintenance]\n\tauto = false\n",
        )
        .context("writing the sandbox's global git config")?;
        Ok(Self { root, home })
    }

    /// The sandbox's root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The private `HOME` every child gets.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The parent environment a probe under test is given: the same cleared, sandbox-bound
    /// variables the sandbox's own children see (`PATH` from the test process).
    #[must_use]
    pub fn parent_env(&self) -> Vec<(OsString, OsString)> {
        fixture_env(&self.home)
    }

    /// The fixture-only guards a probe's git children add to [`Self::parent_env`]: no system
    /// config, and the global config this sandbox owns (`ADR-0032` "Testing the prime directive":
    /// global and system config are neutralised). The production allowlist would drop both, so a
    /// probe takes them through `ChildEnv::with_fixture_vars`. The sandbox's own `.gitconfig`
    /// stays the global one: the lazy-fetch control needs its `protocol.file.allow`, and nothing in
    /// it changes what a read does.
    #[must_use]
    pub fn config_guards(&self) -> [(OsString, OsString); 2] {
        [
            (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
            (
                OsString::from("GIT_CONFIG_GLOBAL"),
                self.home.join(".gitconfig").into_os_string(),
            ),
        ]
    }

    /// Runs `git <args>` in `cwd` and returns its whole output, whatever the exit status.
    ///
    /// # Errors
    ///
    /// `git` could not be started.
    pub fn git_output(&self, cwd: &Path, args: &[&str]) -> Result<std::process::Output> {
        isolated_git(&self.home, cwd)
            .args(args)
            .env("GIT_AUTHOR_DATE", SANDBOX_DATE)
            .env("GIT_COMMITTER_DATE", SANDBOX_DATE)
            .output()
            .with_context(|| format!("running `git {}` in {}", args.join(" "), cwd.display()))
    }

    /// Runs `git <args>` in `cwd`, requires success, and returns stdout without its final newline.
    ///
    /// # Errors
    ///
    /// `git` could not be started or exited non-zero; the error carries the invocation and git's
    /// stderr verbatim.
    pub fn git(&self, cwd: &Path, args: &[&str]) -> Result<String> {
        let output = self.git_output(cwd, args)?;
        if !output.status.success() {
            bail!(
                "git {} (in {}) failed: {}",
                args.join(" "),
                cwd.display(),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout.strip_suffix('\n').unwrap_or(&stdout).to_owned())
    }

    /// Writes `contents` to `path`, creating its parent directories.
    ///
    /// # Errors
    ///
    /// The file or a parent cannot be written.
    pub fn write(&self, path: &Path, contents: &str) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
    }

    /// Writes `file` (relative to `worktree`), commits it with `message`, and returns the new
    /// `HEAD`.
    ///
    /// # Errors
    ///
    /// The write or a `git` call failed.
    pub fn commit_file(
        &self,
        worktree: &Path,
        file: &str,
        contents: &str,
        message: &str,
    ) -> Result<String> {
        self.write(&worktree.join(file), contents)?;
        self.git(worktree, &["add", "--", file])?;
        self.git(worktree, &["commit", "--quiet", "-m", message])?;
        self.rev(worktree, "HEAD")
    }

    /// The full id `rev` names in `cwd`.
    ///
    /// # Errors
    ///
    /// `rev` does not name a commit.
    pub fn rev(&self, cwd: &Path, rev: &str) -> Result<String> {
        self.git(cwd, &["rev-parse", "--verify", "--quiet", rev])
    }

    /// Writes an executable `sh` script that creates `marker` and then runs `rest` (for the
    /// marker-writing programs the guard tests configure).
    ///
    /// # Errors
    ///
    /// The script cannot be written or made executable.
    pub fn marker_script(&self, path: &Path, marker: &Path, rest: &str) -> Result<()> {
        let body = format!("#!/bin/sh\ntouch '{}'\n{rest}\n", marker.display());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        Ok(agentlemancer_testkit::write_executable(path, &body)?)
    }
}

/// The branch names of [`WorktreeEstate`], one per scenario of `ADR-0032`'s fixture.
pub mod estate {
    /// Created from `main` and never moved: empty.
    pub const EMPTY: &str = "empty";
    /// One file, squash-merged into `main`: landed.
    pub const SQUASHED: &str = "squashed";
    /// Two files, one of them landed on `main` with the same content: `1/2`.
    pub const PARTLY: &str = "partly";
    /// One own commit, merged into `main` with `--no-ff`: merged.
    pub const MERGED: &str = "merged";
    /// One own commit, never landed: unmerged.
    pub const UNMERGED: &str = "unmerged";
    /// Merged, but its creation record was deleted from the reflog: unprovable.
    pub const EXPIRED: &str = "expired";
    /// Fast-forwarded to a moved `main`, no own work: unprovable.
    pub const BASE_ONLY: &str = "base-only";
    /// Own work discarded by `branch -f` to a moved `main`: unprovable.
    pub const FORCED: &str = "forced";
    /// One tracked file modified and two untracked files.
    pub const DIRTY: &str = "dirty";
    /// Tracks `origin/main`; never pushed under its own name.
    pub const TRACKER: &str = "tracker";
    /// Pushed with an upstream, then one commit ahead.
    pub const PUSHED: &str = "pushed";
    /// Pushed without an upstream, then one commit ahead.
    pub const PUBLISHED: &str = "published";
    /// Pushed with an upstream that then moved on, and one commit of its own since: one ahead
    /// and one behind its same-name remote.
    pub const DIVERGED: &str = "diverged";
    /// A worktree nested inside the main checkout's folder.
    pub const NESTED: &str = "nested";
    /// A locked worktree whose folder was deleted.
    pub const LOCKED: &str = "locked";
    /// Every linked worktree of the estate's repository, in creation order.
    pub const LINKED: [&str; 15] = [
        EMPTY, SQUASHED, PARTLY, MERGED, UNMERGED, EXPIRED, BASE_ONLY, FORCED, DIRTY, TRACKER,
        PUSHED, PUBLISHED, DIVERGED, NESTED, LOCKED,
    ];
}

/// The repository estate `ADR-0032`'s prime-directive test observes: a bare remote, a repository
/// with one linked worktree per [`estate`] branch, a repository with a marker-writing clean
/// filter, and a `blob:none` partial clone.
#[derive(Debug)]
pub struct WorktreeEstate {
    /// The sandbox every path lives in.
    pub sandbox: GitSandbox,
    /// The bare remote (`origin`), with `uploadpack.allowFilter`.
    pub remote: PathBuf,
    /// The main checkout. Local `main` is ahead of `origin/main`; `origin/HEAD` names `main`.
    pub repo: PathBuf,
    /// A tracked file in [`Self::repo`] whose cached stat is stale (content unchanged, mtime
    /// moved after the index was written).
    pub stale_stat_file: PathBuf,
    /// A repository with two marker-writing filters configured after their files were committed:
    /// a clean filter on `*.dat` and a process-only filter on `*.proc`. Each tracked file was
    /// changed at the same size after its stat was cached.
    pub filtered: PathBuf,
    /// The file the clean filter creates if it ever runs.
    pub filter_marker: PathBuf,
    /// The file the process-only filter (`*.proc`, `filter.procmarker.process` and nothing
    /// else) creates if git ever starts it.
    pub process_filter_marker: PathBuf,
    /// A `blob:none` partial clone of the remote, with a local `published` branch whose blobs
    /// were never fetched.
    pub partial: PathBuf,
}

impl WorktreeEstate {
    /// Builds the estate under `root`.
    ///
    /// # Errors
    ///
    /// Any write or `git` call failed; the error names it.
    pub fn build(root: &Path) -> Result<Self> {
        let sandbox = GitSandbox::new(root)?;
        let root = sandbox.root().to_path_buf();
        let remote = root.join("remote.git");
        let repo = root.join("repo");
        Self::build_repository(&sandbox, &remote, &repo)?;
        Self::advance_main(&sandbox, &repo)?;
        let stale_stat_file = repo.join("stale.txt");
        set_mtime_ahead(&stale_stat_file)?;
        let filtered = root.join("filtered");
        let filter_marker = root.join("markers/filter-ran");
        let process_filter_marker = root.join("markers/process-filter-ran");
        Self::build_filtered(&sandbox, &filtered, &filter_marker)?;
        let partial = root.join("partial");
        sandbox.git(
            &root,
            &[
                "clone",
                "--quiet",
                "--filter=blob:none",
                &format!("file://{}", remote.display()),
                &lossy(&partial),
            ],
        )?;
        sandbox.git(
            &partial,
            &[
                "branch",
                estate::PUBLISHED,
                &format!("origin/{}", estate::PUBLISHED),
            ],
        )?;
        Ok(Self {
            sandbox,
            remote,
            repo,
            stale_stat_file,
            filtered,
            filter_marker,
            process_filter_marker,
            partial,
        })
    }

    /// The remote, the repository, and every linked worktree with its own work.
    fn build_repository(sandbox: &GitSandbox, remote: &Path, repo: &Path) -> Result<()> {
        use estate::{
            BASE_ONLY, DIRTY, DIVERGED, EMPTY, EXPIRED, FORCED, LOCKED, MERGED, NESTED, PARTLY,
            PUBLISHED, PUSHED, SQUASHED, TRACKER, UNMERGED,
        };
        let root = sandbox.root();
        sandbox.git(root, &["init", "--quiet", "--bare", &lossy(remote)])?;
        sandbox.git(remote, &["config", "uploadpack.allowFilter", "true"])?;
        sandbox.git(remote, &["config", "uploadpack.allowAnySHA1InWant", "true"])?;
        sandbox.git(root, &["init", "--quiet", &lossy(repo)])?;
        sandbox.commit_file(repo, "base.txt", "base\n", "base")?;
        sandbox.commit_file(repo, "stale.txt", "stale\n", "stale")?;
        sandbox.git(repo, &["remote", "add", "origin", &lossy(remote)])?;
        sandbox.git(repo, &["push", "--quiet", "-u", "origin", "main"])?;
        sandbox.git(repo, &["remote", "set-head", "origin", "main"])?;
        sandbox.write(&repo.join(".git/info/exclude"), "nested/\n")?;

        let add = |name: &str| -> Result<PathBuf> {
            let path = Self::worktree_path(root, name);
            sandbox.git(
                repo,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    name,
                    &lossy(&path),
                    "main",
                ],
            )?;
            Ok(path)
        };
        add(EMPTY)?;
        sandbox.commit_file(&add(SQUASHED)?, "s.txt", "s\n", "squashed work")?;
        let partly = add(PARTLY)?;
        sandbox.commit_file(&partly, "p1.txt", "p1\n", "partly one")?;
        sandbox.commit_file(&partly, "p2.txt", "p2\n", "partly two")?;
        sandbox.commit_file(&add(MERGED)?, "m.txt", "m\n", "merged work")?;
        sandbox.commit_file(&add(UNMERGED)?, "u.txt", "u\n", "unmerged work")?;
        sandbox.commit_file(&add(EXPIRED)?, "e.txt", "e\n", "expired work")?;
        add(BASE_ONLY)?;
        sandbox.git(repo, &["branch", FORCED, "main"])?;
        let forced = Self::worktree_path(root, FORCED);
        sandbox.git(
            repo,
            &["worktree", "add", "--quiet", &lossy(&forced), FORCED],
        )?;
        sandbox.commit_file(&forced, "f.txt", "f\n", "forced work")?;
        sandbox.git(&forced, &["checkout", "--quiet", "--detach"])?;
        let dirty = add(DIRTY)?;
        sandbox.write(&dirty.join("base.txt"), "base changed\n")?;
        sandbox.write(&dirty.join("a.tmp"), "a\n")?;
        sandbox.write(&dirty.join("b.tmp"), "b\n")?;
        let tracker = Self::worktree_path(root, TRACKER);
        sandbox.git(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "--track",
                "-b",
                TRACKER,
                &lossy(&tracker),
                "origin/main",
            ],
        )?;
        let pushed = add(PUSHED)?;
        sandbox.commit_file(&pushed, "pu.txt", "pu\n", "pushed work")?;
        sandbox.git(&pushed, &["push", "--quiet", "-u", "origin", PUSHED])?;
        sandbox.commit_file(&pushed, "pu2.txt", "pu2\n", "pushed ahead")?;
        let published = add(PUBLISHED)?;
        sandbox.commit_file(&published, "pb.txt", "pb\n", "published work")?;
        sandbox.git(&published, &["push", "--quiet", "origin", PUBLISHED])?;
        sandbox.commit_file(&published, "pb2.txt", "pb2\n", "published ahead")?;
        Self::diverge(sandbox, &add(DIVERGED)?)?;
        let nested = repo.join(NESTED);
        sandbox.git(
            repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                NESTED,
                &lossy(&nested),
                "main",
            ],
        )?;
        let locked = add(LOCKED)?;
        sandbox.git(
            repo,
            &["worktree", "lock", "--reason", "fixture", &lossy(&locked)],
        )?;
        std::fs::remove_dir_all(&locked).with_context(|| format!("removing {}", locked.display()))
    }

    /// The branch checked out at `worktree` is pushed with an upstream that then moves on (the
    /// push carries two commits and moves the remote-tracking ref), and the branch drops the
    /// second and commits its own: ahead 1, behind 1.
    fn diverge(sandbox: &GitSandbox, worktree: &Path) -> Result<()> {
        sandbox.commit_file(worktree, "dv.txt", "dv\n", "diverged work")?;
        sandbox.commit_file(
            worktree,
            "dv-remote.txt",
            "remote\n",
            "diverged remote work",
        )?;
        sandbox.git(
            worktree,
            &["push", "--quiet", "-u", "origin", estate::DIVERGED],
        )?;
        sandbox.git(worktree, &["reset", "--quiet", "--hard", "HEAD~1"])?;
        sandbox.commit_file(worktree, "dv-local.txt", "local\n", "diverged local work")?;
        Ok(())
    }

    /// `main` moves on: a squash, one of `partly`'s two files, two true merges, and a commit of
    /// its own; then `base-only` fast-forwards and `forced` is reset to it. `origin/main` stays.
    fn advance_main(sandbox: &GitSandbox, repo: &Path) -> Result<()> {
        use estate::{BASE_ONLY, EXPIRED, FORCED, MERGED, SQUASHED};
        let root = sandbox.root();
        sandbox.git(repo, &["merge", "--quiet", "--squash", SQUASHED])?;
        sandbox.git(repo, &["commit", "--quiet", "-m", "squash squashed"])?;
        sandbox.commit_file(repo, "p1.txt", "p1\n", "land p1")?;
        sandbox.git(
            repo,
            &["merge", "--quiet", "--no-ff", "-m", "merge merged", MERGED],
        )?;
        sandbox.git(
            repo,
            &[
                "merge",
                "--quiet",
                "--no-ff",
                "-m",
                "merge expired",
                EXPIRED,
            ],
        )?;
        sandbox.git(
            repo,
            &["reflog", "delete", &format!("refs/heads/{EXPIRED}@{{1}}")],
        )?;
        sandbox.commit_file(repo, "advance.txt", "advance\n", "advance main")?;
        sandbox.git(
            &Self::worktree_path(root, BASE_ONLY),
            &["merge", "--quiet", "--ff-only", "main"],
        )?;
        sandbox.git(repo, &["branch", "-f", FORCED, "main"])?;
        sandbox.git(
            &Self::worktree_path(root, FORCED),
            &["checkout", "--quiet", FORCED],
        )?;
        Ok(())
    }

    /// A repository whose clean filter writes `marker`, configured after its file was committed,
    /// with that file then changed at the same size and its cached stat made stale.
    fn build_filtered(sandbox: &GitSandbox, filtered: &Path, marker: &Path) -> Result<()> {
        sandbox.git(sandbox.root(), &["init", "--quiet", &lossy(filtered)])?;
        sandbox.write(
            &filtered.join(".gitattributes"),
            "*.dat filter=marker\n*.proc filter=procmarker\n",
        )?;
        sandbox.write(&filtered.join("data.dat"), "aaaa\n")?;
        sandbox.write(&filtered.join("data.proc"), "pppp\n")?;
        sandbox.git(
            filtered,
            &["add", "--", ".gitattributes", "data.dat", "data.proc"],
        )?;
        sandbox.git(filtered, &["commit", "--quiet", "-m", "data"])?;
        // Relative to the worktree git runs the filter in, so a copy of the estate runs its own
        // copy of the script and marks its own copy of the marker.
        if let Some(markers) = marker.parent() {
            std::fs::create_dir_all(markers)
                .with_context(|| format!("creating {}", markers.display()))?;
        }
        sandbox.marker_script(
            &sandbox.root().join("bin/filter"),
            Path::new("../markers/filter-ran"),
            "cat",
        )?;
        // A process filter that only marks and exits: git starting it at all is the harm.
        sandbox.marker_script(
            &sandbox.root().join("bin/process-filter"),
            Path::new("../markers/process-filter-ran"),
            "exit 1",
        )?;
        sandbox.git(
            filtered,
            &["config", "filter.marker.clean", "../bin/filter"],
        )?;
        sandbox.git(
            filtered,
            &[
                "config",
                "filter.procmarker.process",
                "../bin/process-filter",
            ],
        )?;
        for (file, contents) in [("data.dat", "bbbb\n"), ("data.proc", "qqqq\n")] {
            sandbox.write(&filtered.join(file), contents)?;
            set_mtime_ahead(&filtered.join(file))?;
        }
        Ok(())
    }

    /// Where the estate puts the linked worktree of `branch` (the nested one is inside
    /// [`Self::repo`]).
    #[must_use]
    pub fn worktree(&self, branch: &str) -> PathBuf {
        if branch == estate::NESTED {
            self.repo.join(estate::NESTED)
        } else {
            Self::worktree_path(self.sandbox.root(), branch)
        }
    }

    fn worktree_path(root: &Path, branch: &str) -> PathBuf {
        root.join("wt").join(branch)
    }
}

/// A path as one argv word (sandbox paths are UTF-8 temp paths).
fn lossy(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Moves `path`'s mtime a minute past now, so git's cached stat of it is stale.
fn set_mtime_ahead(path: &Path) -> Result<()> {
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        .with_context(|| format!("moving the mtime of {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{GitFixture, repo_path};

    /// A1 (operator ruling R6/R9, closing DR7 and the DR1/DR5 oscillation; tightened per design
    /// review round 2, DR8): a real, non-zero `git` failure driven through [`GitFixture::build`]
    /// **itself** must be reported with no fixture value produced at all, and the error must name
    /// the failing invocation and carry `git`'s own stderr — provably `git`'s own, not merely a
    /// message that happens to use similar words.
    ///
    /// Uses only [`repo_path`], the function `build` itself uses to decide where the repository
    /// goes (R9) — never an assumption about `build`'s own internal call order, and never a
    /// second method's failure standing in for `build`'s own (R6, correcting design round 3's
    /// mistake of testing `detach_worktree_head_with_unreferenced_commit`'s failure instead,
    /// which left `build` itself unproven and could pass even if `build` returned a half-built
    /// fixture).
    ///
    /// Places a **regular file** at `repo_path(root)` before calling `build` at all. Measured on
    /// the design machine: with a regular file already occupying that path, every spelling of
    /// `git init` `build` might choose fails — `git -C <file> init` → exit 128, `fatal: cannot
    /// change to '…': Not a directory`; `git init <file>` → exit 128, `fatal: cannot mkdir …:
    /// File exists` — ENOTDIR/EEXIST, never a permission check, so no privilege level bypasses
    /// it and the assertion holds regardless of which `git` invocation `build` runs first
    /// (closing the read-only-root mistake an earlier ruling attempt made, which measured as a
    /// bypassable EACCES instead).
    ///
    /// **The assertions below check three things (design review round 2, DR8 then DR9, each
    /// correcting the previous round's over- or under-specification).** Round 1's version
    /// accepted any message containing the bare word `"init"` or `"worktree"` plus any of a
    /// handful of generic substrings — which a plausible-but-wrong `build` could satisfy
    /// *without ever invoking `git`* (e.g. a `create_dir_all` failure wrapped in prose that
    /// happens to say "git init", surfacing `File exists (os error 17)`, an
    /// [`std::io::Error`], not `git`'s own stderr) — closed by DR8's `"fatal:"` requirement.
    /// DR8's own fix then over-specified in the other direction, requiring the literal adjacent
    /// substring `"git init"`/`"git worktree"`; that rejects a `build` that legitimately spells
    /// a call `git -C <path> init` (`args = ["-C", "…", "init"]`), since `"init"` is no longer
    /// adjacent to `"git "` in the rendered message. DR9 corrected this: the invocation check
    /// below verifies the message was actually built from `require_git_success`'s own pinned
    /// shape (the literal `"git "` prefix) and that the subcommand ran (`"init"` or
    /// `"worktree"` present *somewhere* in the message), without assuming where in `args` the
    /// subcommand sits. Combined with (2) git's own `"fatal:"` diagnostic marker — the
    /// load-bearing check, since no incidental filesystem-error `Display` renders it, so a
    /// pre-`git` failure structurally cannot produce it — and (3) the specific ENOTDIR/EEXIST
    /// wording git prints for exactly this occupied-path failure, all three together still rule
    /// out both DR8's original loophole and any single one of them being coincidental.
    ///
    /// This test is fast (no `WezTerm`) and runs unconditionally, not `#[ignore]`d — real `git`
    /// on `PATH` is a baseline assumption of this whole crate (`agentlemancer-system`'s own real-`git`
    /// tests, e.g. `worktree_remove_adapter.rs`, already make it outside any `#[ignore]`). See
    /// `ADR-0021`'s "Resolving A5 against A1" for why one new, passing fast test — raising the
    /// workspace total above the pre-arc baseline — is the correct reading of A5
    /// rather than a violation of it.
    #[test]
    fn a_regular_file_at_the_repo_path_makes_build_fail_naming_the_command_and_stderr() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error}"),
        };

        let root = dir.path();
        let occupied = repo_path(root);
        if let Some(parent) = occupied.parent()
            && let Err(error) = std::fs::create_dir_all(parent)
        {
            panic!(
                "creating the parent of the occupied repo path {}: {error}",
                occupied.display()
            );
        }
        if let Err(error) = std::fs::write(&occupied, b"not a directory") {
            panic!(
                "placing a regular file at the repo path {} before calling build: {error}",
                occupied.display()
            );
        }

        match GitFixture::build(root) {
            Ok(_fixture) => panic!(
                "build must fail when a regular file already occupies repo_path(root) at {} — \
                 no `git init` spelling can succeed against it, and a caller must never receive \
                 a fixture built from only some of its steps",
                occupied.display()
            ),
            Err(error) => {
                let message = format!("{error:#}");
                assert!(
                    message.contains("git ")
                        && (message.contains("init") || message.contains("worktree")),
                    "the error must render the actual git invocation via \
                     `require_git_success`'s own pinned message shape (a literal `\"git \"` \
                     prefix) and name which subcommand ran (`init` or `worktree`) — `build` \
                     may legitimately spell this `git -C <path> init` or `git init <path>`, so \
                     the subcommand's position relative to `git` is deliberately not fixed here \
                     (design review round 2, DR9), got: {message}"
                );
                assert!(
                    message.contains("fatal:"),
                    "the error must carry git's own stderr *verbatim*, which for a real git \
                     failure always begins with git's own `fatal:` diagnostic marker; its \
                     absence means this message was never git's own output — e.g. a filesystem \
                     error raised before `git` was ever invoked, which does not prove A1's \
                     contract however plausible the wording sounds — got: {message}"
                );
                let lower = message.to_lowercase();
                assert!(
                    lower.contains("not a directory")
                        || lower.contains("file exists")
                        || lower.contains("mkdir")
                        || lower.contains("cannot change to"),
                    "the error must carry the specific ENOTDIR/EEXIST stderr git prints for a \
                     regular file occupying the repository path, got: {message}"
                );
            }
        }
    }
}
