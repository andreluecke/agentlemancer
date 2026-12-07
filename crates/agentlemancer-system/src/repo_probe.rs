//! Concrete `git` shell-out: a Session's folder → the repository and worktree that define
//! its Crypt.
//!
//! Not a port, deliberately (ARCHITECTURE.md "Dependency strategy"): a real `git init` in a
//! temp directory is cheaper *and* higher fidelity than any mock, because worktree semantics
//! are the whole risk here and a mock would only encode what we already believe.
//!
//! # What "the repository's root" means
//!
//! A linked worktree resolves to the **repository's** root — the main working tree — not to
//! the worktree's own directory. That is what folds a worktree's Cards into their
//! repository's Crypt and badges them `worktree/branch`
//! (`docs/acceptance/chambers.feature`). It is derived from `git rev-parse`'s
//! `--git-common-dir`, which points at the *shared* `.git` directory from anywhere in the
//! repository, worktrees included; `--show-toplevel` names the working tree the folder is
//! actually in. Equal ⇒ the main working tree; different ⇒ a linked worktree.
//!
//! Both come from one invocation:
//! `git -C <folder> rev-parse --path-format=absolute --show-toplevel --git-common-dir`
//! (`--path-format` needs git ≥ 2.31; an older git refuses the flag, which surfaces as
//! `RepoProbeError::CommandFailed` carrying git's own message, never as a wrong Crypt). The
//! branch for the badge is a second invocation, `git branch --show-current`, made only for a
//! worktree.
//!
//! # Two paths, two jobs
//!
//! `RepoInfo::folder` is the folder that was asked about, echoed **verbatim** — it is the key
//! the caller joins on, so rewriting it would break the join. `RepoInfo::root` is git's own
//! absolute, symlink-resolved answer, so two spellings of one repository can never become two
//! Groups; that is the canonicalization `CryptId` documents as this edge's job (Parse, Don't
//! Validate).

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;

use agentlemancer_core::domain::WorktreeBadge;

use crate::{GIT_BIN, HOSTILE_GIT_ENV_VARS, briefly, reported_argv, run_with_timeout};

/// The bound on every `git` call, in milliseconds — the value reported in
/// `RepoProbeError::Timeout`.
pub const CALL_TIMEOUT_MILLIS: u64 = 2_000;

/// The name of a repository's git directory, whose parent is the repository root.
const GIT_DIR_NAME: &str = ".git";

/// The exit status git uses for "this is not a repository / not a working tree".
///
/// Paired with an empty stdout it is an *answer*, not a failure — see `RepoProbe::git`.
const NOT_A_WORKING_TREE_EXIT: i32 = 128;

/// Where one folder sits in git terms: the Crypt it belongs to, and the badge if it is a
/// worktree.
///
/// Defined here rather than in `agentlemancer-core` because this is where the probe lives and
/// nothing in the pure core produces one. `reconcile` imports it from here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoInfo {
    /// The folder that was asked about, exactly as it was passed in — the join key, never
    /// rewritten, never canonicalized.
    pub folder: PathBuf,
    /// The **repository's** root: the main working tree, even when `folder` is inside a
    /// linked worktree. Absolute and symlink-resolved, so one repository has one spelling and
    /// therefore one Crypt.
    pub root: PathBuf,
    /// The working tree `folder` actually sits in: `git rev-parse --show-toplevel`, absolute
    /// and symlink-resolved, equal to [`Self::root`] for the main working tree and distinct for
    /// a linked worktree.
    ///
    /// This is the **chamber identity** (`docs/adr/0019-chambers.md`, ruling R7): the toplevel
    /// path git already reports here and, before this field existed, this probe discarded —
    /// carried through so `reconcile` can group a worktree's Cards into one contiguous block
    /// without inventing a second probe. `WorktreeBadge` stays display data (a name a user
    /// recognizes); `toplevel` is identity (two worktrees may share a badge's text and still be
    /// two chambers).
    pub toplevel: PathBuf,
    /// Set iff `folder` is inside a linked worktree rather than the main working tree. The
    /// Card is badged `worktree/branch` and still filed under `root`'s Crypt.
    pub worktree: Option<WorktreeBadge>,
}

/// Boundary error for `RepoProbe`.
///
/// Note what is deliberately *not* an error: a folder that is not in a repository, and a
/// repository with no working tree (a bare one). Both are `Ok(None)` — a positive answer that
/// this folder is its own Crypt. `WorktreeLinkBroken` below is the one case that shares git's
/// "not a working tree" exit code with those two but is neither: it *is* an error, not an
/// answer, because unlike them the folder was — and by every filesystem sign still claims to
/// be — a working tree. Retriable-vs-terminal is structural.
#[derive(Debug, Clone, thiserror::Error)]
pub enum RepoProbeError {
    /// `git` could not be run at all. Retriable next tick, and the honest consequence is that
    /// Groups fall back to plain folders until it can.
    #[error("git unavailable at {}: {source}; expected a runnable git binary", bin.display())]
    Unavailable {
        /// The binary that could not be run.
        bin: PathBuf,
        /// The underlying OS failure, shared so the error is `Clone` like its answers.
        #[source]
        source: Arc<io::Error>,
    },
    /// The call did not finish inside its bound. Retriable; a slow repository must not wedge
    /// the poll loop.
    #[error("`{argv:?}` in {} timed out after {after_millis}ms", folder.display())]
    Timeout {
        /// The folder the call was made in.
        folder: PathBuf,
        /// The arguments passed to git.
        argv: Vec<String>,
        /// The bound that was exceeded, in milliseconds.
        after_millis: u64,
    },
    /// The folder itself is gone — a deleted worktree, most often. Terminal, and expected
    /// rather than exceptional.
    ///
    /// Deliberately **not** `Ok(None)`: "this folder is not in a repository" and "this folder
    /// no longer exists" are different claims, and conflating them would silently move a Card
    /// out of its repository's Crypt into a Crypt of its own at the exact moment the user
    /// needs to Resurrect it in the repository root (CONTEXT.md "Resurrect").
    #[error(
        "{} no longer exists: expected the Session's folder, found nothing; \
         its repository must be found another way before Resurrect can run there",
        folder.display()
    )]
    FolderGone {
        /// The folder that is gone.
        folder: PathBuf,
    },
    /// git ran and refused for a reason this probe does not treat as an answer. Terminal:
    /// git spoke, and a retry gets the same reply.
    #[error("`{argv:?}` in {} failed: {stderr}", folder.display())]
    CommandFailed {
        /// The folder the call was made in — the position.
        folder: PathBuf,
        /// The arguments passed to git.
        argv: Vec<String>,
        /// git's own error output, verbatim.
        stderr: String,
    },
    /// git answered in a shape this probe does not recognize. Terminal, and reported with
    /// position, expectation, and finding so the parser can be taught.
    #[error(
        "unparseable output of `{argv:?}` in {}: expected {expected}, found {found}",
        folder.display()
    )]
    Unparseable {
        /// The folder the call was made in — the position.
        folder: PathBuf,
        /// The arguments whose output could not be parsed.
        argv: Vec<String>,
        /// What was expected, in prose an agent can act on.
        expected: String,
        /// What was found instead.
        found: String,
    },
    /// The folder is a linked worktree whose `.git` pointer no longer resolves — most often
    /// because the main working tree that hosts it was moved or deleted. Terminal: git
    /// already answered "not a working tree", and that will not change until someone
    /// repairs or re-adds the worktree.
    ///
    /// Structurally distinct from `Ok(None)` (never a repository, not this or any other way)
    /// and from `FolderGone` (the folder itself is missing): here the folder is real and
    /// still carries a worktree's own link file, so answering `Ok(None)` would silently
    /// degroup the Card at exactly the moment Resurrect would need to find its repository.
    /// Detected structurally — a `.git` file present and readable, naming a `gitdir` git
    /// itself just refused to recognize — never by matching on git's wording.
    #[error(
        "{} is a worktree whose main tree has moved: its `.git` file names {}, which git no \
         longer recognizes as a working tree",
        folder.display(),
        gitdir.display()
    )]
    WorktreeLinkBroken {
        /// The worktree folder — still present.
        folder: PathBuf,
        /// The gitdir path recorded in the worktree's `.git` file — gone, moved, or
        /// otherwise unusable.
        gitdir: PathBuf,
    },
}

impl RepoProbeError {
    /// Whether making the same call again could plausibly succeed.
    ///
    /// A terminal failure means Groups degrade to plain folders for this Session and the
    /// reason is surfaced — never that a repository is invented for it.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. } | Self::Timeout { .. } => true,
            Self::FolderGone { .. }
            | Self::CommandFailed { .. }
            | Self::Unparseable { .. }
            | Self::WorktreeLinkBroken { .. } => false,
        }
    }
}

/// Resolves folders to repositories by shelling out to `git` (never linking — Boring Tech
/// First).
///
/// Stateless apart from which binary to run; every call is a fresh subprocess. The tick worker's
/// bounded repository-layout cache — answers and terminal refusals, never a retriable failure —
/// lives in [`crate::repo_cache::RepoCache`], where folder-set and agentlemancer-owned git-write
/// invalidation can be enforced. The archive safety
/// call [`Self::detached_head_facts`] always reaches this stateless probe directly and stays fresh.
#[derive(Debug, Clone)]
pub struct RepoProbe {
    git: PathBuf,
    /// The child's whole environment when set; `None` inherits this process's, less
    /// [`HOSTILE_GIT_ENV_VARS`].
    env: Option<Vec<(OsString, OsString)>>,
}

impl Default for RepoProbe {
    fn default() -> Self {
        Self::on_path()
    }
}

impl RepoProbe {
    /// Uses `git` as found on `PATH` at call time, with this process's environment cut down to
    /// the read-only allowlist and guards every worktree probe uses (`ADR-0032`): an inherited
    /// `GIT_TRACE`, `GIT_DIR` or `GIT_CONFIG_*` never reaches the resolver, so a resolution can
    /// never write a trace file into an observed repository (slice-4 review F-9).
    #[must_use]
    pub fn on_path() -> Self {
        Self::guarded(std::env::vars_os())
    }

    /// [`Self::on_path`] with `parent` standing for this process's environment.
    #[must_use]
    pub fn guarded(parent: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        Self::with_env(
            crate::worktree_probe::ChildEnv::from_parent(parent)
                .vars()
                .to_vec(),
        )
    }

    /// Uses exactly this binary, with no search — the injection point for tests and for an
    /// unusual installation.
    #[must_use]
    pub fn at(git: PathBuf) -> Self {
        Self { git, env: None }
    }

    /// Runs `git` (found on `env`'s own `PATH`) with exactly `env` and nothing inherited — the
    /// injection point for a test fixture whose every git child must stay inside its sandbox
    /// (`HOME`, `XDG_*` bound to it), whatever the test process itself carries.
    /// `HOSTILE_GIT_ENV_VARS` are still removed.
    #[must_use]
    pub fn with_env(env: Vec<(OsString, OsString)>) -> Self {
        Self {
            git: PathBuf::from(GIT_BIN),
            env: Some(env),
        }
    }

    /// Resolves one folder to its repository and, if it is a linked worktree, its badge.
    ///
    /// `Ok(None)` means the folder is not inside a git working tree — including inside a bare
    /// repository asked about directly, which has no working tree of its own to group by. The
    /// Crypt then falls back to the plain folder, which is a real answer and not a
    /// degradation (`docs/acceptance/chambers.feature`).
    ///
    /// `Ok(Some(info))` carries the repository root even for a worktree; see the module
    /// documentation for how that is derived and why `folder` is echoed verbatim. When the
    /// worktree's shared git directory is itself a bare repository — `git worktree add` run
    /// against a hub with no working tree of its own — `root` is that bare repository's own
    /// path rather than any one worktree's directory, so every worktree of the same hub still
    /// shares one Crypt.
    ///
    /// A detached HEAD in a worktree yields a badge whose branch is empty: there is no branch,
    /// and the commit id is not one. What to render for it is the UI's decision; inventing
    /// `HEAD` here would be a fabricated fact.
    ///
    /// # Errors
    ///
    /// `RepoProbeError::FolderGone` when the folder no longer exists — distinct from
    /// `Ok(None)` on purpose. `WorktreeLinkBroken` when the folder is a worktree whose link to
    /// its main tree no longer resolves — also distinct from `Ok(None)`, for the same reason.
    /// `Unavailable` or `Timeout` when git could not be run — retriable. `CommandFailed` when
    /// git refused for any other reason, and `Unparseable` when its output was not the shape
    /// this probe knows; both carry the folder as position.
    pub fn resolve(&self, folder: &Path) -> Result<Option<RepoInfo>, RepoProbeError> {
        let argv = rev_parse_argv(folder);
        let stdout = match self.git(folder, &argv)? {
            GitOutcome::NotAWorkingTree => {
                return match worktree_link_target(folder) {
                    Some(gitdir) => Err(RepoProbeError::WorktreeLinkBroken {
                        folder: folder.to_path_buf(),
                        gitdir,
                    }),
                    None => Ok(None),
                };
            }
            GitOutcome::Output(stdout) => stdout,
        };
        let parsed = parse_rev_parse(&stdout, folder, &reported_argv(&argv))?;
        let root = if parsed.common_dir.file_name() == Some(std::ffi::OsStr::new(GIT_DIR_NAME)) {
            repo_root(&parsed.toplevel, &parsed.common_dir)
        } else if is_bare_git_dir(&parsed.common_dir) {
            // The shared git directory is not named `.git` because there is no `.git`: it is
            // itself a bare repository acting as the hub every worktree shares. Its own path
            // *is* the root — there is no parent directory to take instead — so every
            // worktree added against this same hub resolves to the same Crypt.
            parsed.common_dir.clone()
        } else {
            repo_root(&parsed.toplevel, &parsed.common_dir)
        };

        // The branch is only ever shown on a worktree badge, so the main working tree costs
        // one subprocess, not two.
        let branch = if parsed.toplevel == root {
            String::new()
        } else {
            let argv = branch_argv(folder);
            match self.git(folder, &argv)? {
                GitOutcome::NotAWorkingTree => String::new(),
                GitOutcome::Output(stdout) => parse_branch(&stdout),
            }
        };

        let worktree = worktree_badge(&parsed.toplevel, &root, &branch);
        Ok(Some(RepoInfo {
            folder: folder.to_path_buf(),
            root,
            toplevel: parsed.toplevel,
            worktree,
        }))
    }

    /// D10's own gate (`ADR-0020`): is `folder`'s `HEAD` detached, and if so, how many commits
    /// does it carry that no branch, tag, or remote holds — the single case git *permits* a
    /// `worktree remove` and work is genuinely lost, because the branch is never deleted
    /// (D11) but a detached `HEAD` holds nothing back.
    ///
    /// **One** plain read, never two (`F8-I4`'s own fix; an earlier draft of this doc still
    /// described a since-removed second read and is corrected here, `F16-I4`):
    /// `git rev-list --count HEAD --not --branches --tags --remotes` counts commits reachable
    /// from `HEAD` and from no other ref. This never fails merely for being detached, and a
    /// second `git rev-parse --abbrev-ref HEAD` read to check *whether* `HEAD` is detached is
    /// unnecessary and was deliberately removed: a `HEAD` sitting on a branch has every one of
    /// its own commits reachable via that branch, so the count is structurally `0` there
    /// regardless of whether `HEAD` happens to be detached — the single count already answers
    /// D10's whole question, and a second, separate read would only reopen the race between the
    /// two reads that `HEAD` moving in between them could cause.
    ///
    /// # Errors
    ///
    /// Whatever `Self::run` reports (unavailable, timeout, folder gone), plus
    /// [`RepoProbeError::Unparseable`] when the count is not a plain decimal — this probe never
    /// guesses a count from unparseable output.
    pub fn detached_head_facts(
        &self,
        folder: &Path,
    ) -> Result<agentlemancer_core::domain::DetachedHeadFacts, RepoProbeError> {
        // Builder's contract (`ADR-0020`, F8-I4's own fix): **one** `git rev-list --count HEAD
        // --not --branches --tags --remotes` through `Self::run`/`Self::git`, exactly like
        // `Self::resolve` runs `rev_parse_argv`/`branch_argv` above — **including their same
        // `["-C", folder, ...]` prefix**: `Self::run` never calls `Command::current_dir`, so an
        // argv missing `-C` silently runs against this *process's* cwd instead of `folder` (a
        // gotcha this doc names because it is exactly the mistake a first attempt at this
        // function makes — the git commands are correct, the paths are silently wrong). A single
        // call is sufficient and deliberate — a `HEAD` sitting on a branch has every one of its
        // own commits reachable via that branch, so this count is structurally `0` there
        // regardless of whether `HEAD` happens to be detached; a *separate* `rev-parse
        // --abbrev-ref HEAD` read (an earlier shape of this function ran two calls) would reopen
        // the exact race F8-I4 closed — `HEAD` moving between the two reads. Map a non-zero exit
        // to `CommandFailed`, non-UTF-8 or a non-decimal count (after trimming) to `Unparseable`;
        // `folder`'s own existence is already checked by `Self::run`.
        let argv = detached_head_argv(folder);
        let output = self.run(folder, &argv)?;

        if !output.status.success() {
            return Err(RepoProbeError::CommandFailed {
                folder: folder.to_path_buf(),
                argv: reported_argv(&argv),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }

        let stdout =
            String::from_utf8(output.stdout).map_err(|error| RepoProbeError::Unparseable {
                folder: folder.to_path_buf(),
                argv: reported_argv(&argv),
                expected: "UTF-8 output".to_owned(),
                found: format!("{error}"),
            })?;

        let unreferenced_commits =
            stdout
                .trim()
                .parse::<u64>()
                .map_err(|_| RepoProbeError::Unparseable {
                    folder: folder.to_path_buf(),
                    argv: reported_argv(&argv),
                    expected: "a decimal commit count".to_owned(),
                    found: briefly(&stdout),
                })?;

        Ok(agentlemancer_core::domain::DetachedHeadFacts {
            unreferenced_commits,
        })
    }

    /// Whether git takes `name` as a branch name (`ADR-0042`): `git -C <root>
    /// <LEADING_OPTIONS> check-ref-format --branch <name>`. `true` only when git exits 0 and
    /// prints `name` back unchanged (an `@{-N}` expansion would name another branch); exit 1 or
    /// 128 is git's refusal, `false`.
    ///
    /// One of this probe's guarded reads: the environment [`Self::on_path`] builds, plus the
    /// worktree probe's `LEADING_OPTIONS`.
    ///
    /// # Errors
    ///
    /// Any other exit (`CommandFailed`), and whatever `run` reports.
    pub fn check_branch_name(&self, root: &Path, name: &str) -> Result<bool, RepoProbeError> {
        let argv = name_read_argv(root, &["check-ref-format", "--branch", name]);
        let output = self.run(root, &argv)?;
        match output.status.code() {
            Some(0) => Ok(output.stdout == format!("{name}\n").as_bytes()),
            Some(1 | 128) => Ok(false),
            Some(_) | None => Err(refused(root, &argv, &output)),
        }
    }

    /// The commit `rev` names in `root` (`ADR-0042`, `--from`): `git -C <root>
    /// <LEADING_OPTIONS> rev-parse --verify --quiet --end-of-options <rev>^{commit}`. Exit 1 or
    /// 128 is "names none", `None`.
    ///
    /// # Errors
    ///
    /// Any other exit (`CommandFailed`), an answer that is not one full id (`Unparseable`), and
    /// whatever `run` reports.
    pub fn resolve_commit(
        &self,
        root: &Path,
        rev: &str,
    ) -> Result<Option<agentlemancer_core::git_facts::Oid>, RepoProbeError> {
        let peeled = format!("{rev}^{{commit}}");
        let argv = name_read_argv(
            root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &peeled,
            ],
        );
        let output = self.run(root, &argv)?;
        match output.status.code() {
            Some(0) => {
                let text = String::from_utf8_lossy(&output.stdout);
                agentlemancer_core::git_facts::Oid::parse(text.trim_end_matches('\n'))
                    .map(Some)
                    .ok_or_else(|| RepoProbeError::Unparseable {
                        folder: root.to_path_buf(),
                        argv: reported_argv(&argv),
                        expected: "one full commit id".to_owned(),
                        found: briefly(&text),
                    })
            }
            Some(1 | 128) => Ok(None),
            Some(_) | None => Err(refused(root, &argv, &output)),
        }
    }

    /// The project's configured remotes (`ADR-0042`, L15), read from its config keys alone —
    /// nothing is contacted: `git -C <root> <LEADING_OPTIONS> config --null --name-only
    /// --get-regexp ^remote\..*\.(url|pushurl|fetch)$`, each key's middle a remote's name,
    /// sorted and deduplicated. Exit 1 is git's "no such key": no remote. A remote's name may
    /// hold a `/` (`team/origin`), so which `refs/remotes/…` ref is `<remote>/<name>` can only
    /// be told from these names, never from the ref's spelling alone.
    ///
    /// # Errors
    ///
    /// Any other exit (`CommandFailed`), an answer that is not NUL-terminated UTF-8 keys of that
    /// shape (`Unparseable`), and whatever `run` reports.
    pub fn remote_names(
        &self,
        root: &Path,
    ) -> Result<Vec<agentlemancer_core::git_facts::RemoteName>, RepoProbeError> {
        let argv = name_read_argv(
            root,
            &[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                REMOTE_KEYS,
            ],
        );
        let output = self.run(root, &argv)?;
        match output.status.code() {
            Some(0) => remote_names_from_keys(&output.stdout).map_err(|found| {
                RepoProbeError::Unparseable {
                    folder: root.to_path_buf(),
                    argv: reported_argv(&argv),
                    expected: "NUL-terminated `remote.<name>.<key>` config keys".to_owned(),
                    found,
                }
            }),
            Some(1) => Ok(Vec::new()),
            Some(_) | None => Err(refused(root, &argv, &output)),
        }
    }

    /// Runs `git <argv>` and classifies the result: an answer, a refusal that *is* an answer,
    /// or a failure.
    ///
    /// The classification is here, in ordinary code, rather than inside `run`, because it is
    /// the judgement call of this module: git signals "not a working tree" with exit 128 and
    /// an empty stdout, and that must be told from a genuine failure without ever matching on
    /// git's wording, which is localized and changes between versions.
    ///
    /// # Errors
    ///
    /// `RepoProbeError::CommandFailed` for any other non-zero exit, carrying git's stderr
    /// verbatim; `Unparseable` when stdout is not UTF-8, which for a repository path means
    /// this probe cannot honestly name the folder; plus whatever `run` reports.
    fn git(&self, folder: &Path, argv: &[OsString]) -> Result<GitOutcome, RepoProbeError> {
        let output = self.run(folder, argv)?;
        let stdout =
            String::from_utf8(output.stdout).map_err(|error| RepoProbeError::Unparseable {
                folder: folder.to_path_buf(),
                argv: reported_argv(argv),
                expected: "UTF-8 output".to_owned(),
                found: format!("{error}"),
            })?;

        if output.status.success() {
            return Ok(GitOutcome::Output(stdout));
        }
        if output.status.code() == Some(NOT_A_WORKING_TREE_EXIT) && stdout.trim().is_empty() {
            return Ok(GitOutcome::NotAWorkingTree);
        }
        Err(RepoProbeError::CommandFailed {
            folder: folder.to_path_buf(),
            argv: reported_argv(argv),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    /// Runs `git <argv>` in `folder` under `CALL_TIMEOUT_MILLIS` and hands back the raw
    /// completion — exit status, stdout, stderr — without judging any of it.
    ///
    /// The one impure function in this module. Every invocation has `HOSTILE_GIT_ENV_VARS`
    /// removed first — see that constant for why an inherited `GIT_DIR` is a correctness bug,
    /// not a convenience — so this probe's answer depends only on `folder` and `argv`, never
    /// on what agentlemancer's own environment happened to carry in from whatever launched it.
    ///
    /// # Errors
    ///
    /// `RepoProbeError::FolderGone` when the folder does not exist — decided structurally, by
    /// asking the filesystem, never by matching on git's wording. `Unavailable` when git could
    /// not be executed, `Timeout` when the bound was exceeded.
    fn run(&self, folder: &Path, argv: &[OsString]) -> Result<Output, RepoProbeError> {
        let folder_gone = || RepoProbeError::FolderGone {
            folder: folder.to_path_buf(),
        };

        // Checked up front as well as at each failure below: the common case (a deleted
        // worktree) is caught here without even trying to spawn `git`, and the checks after
        // `run_with_timeout` catch the folder disappearing in the gap between the two.
        if !folder.exists() {
            return Err(folder_gone());
        }

        let mut command = Command::new(&self.git);
        command.args(argv);
        if let Some(env) = &self.env {
            command.env_clear();
            command.envs(env.iter().map(|(name, value)| (name, value)));
        }
        for var in HOSTILE_GIT_ENV_VARS {
            command.env_remove(var);
        }

        let outcome = run_with_timeout(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS))
            .map_err(|source| {
                if folder.exists() {
                    RepoProbeError::Unavailable {
                        bin: self.git.clone(),
                        source: Arc::new(source),
                    }
                } else {
                    folder_gone()
                }
            })?;

        match outcome {
            Some(output) => Ok(output),
            None if folder.exists() => Err(RepoProbeError::Timeout {
                folder: folder.to_path_buf(),
                argv: reported_argv(argv),
                after_millis: CALL_TIMEOUT_MILLIS,
            }),
            None => Err(folder_gone()),
        }
    }
}

/// What one `git` invocation produced.
///
/// The second variant is the whole reason this is not just a `String`: git's "this is not a
/// repository" and "this is not a working tree" are *answers*, and treating them as errors
/// would turn every ordinary folder into a surfaced failure. They are told apart from real
/// failures structurally — exit 128 with nothing on stdout, on a folder that exists — never
/// by matching on git's wording, which is localized and changes between versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GitOutcome {
    /// git exited 0; this is its stdout.
    Output(String),
    /// git refused because the folder is not inside a working tree.
    NotAWorkingTree,
}

/// The config keys that make a remote (`git config --get-regexp`'s extended regex over
/// `section.subsection.key`, section and key lowercased by git, the subsection as written).
const REMOTE_KEYS: &str = r"^remote\..*\.(url|pushurl|fetch)$";

/// The remote names in `git config --null --name-only` output: each NUL-terminated
/// `remote.<name>.<url|pushurl|fetch>` key's `<name>`, sorted and deduplicated. `Err` carries
/// the first entry not of that shape, briefly.
fn remote_names_from_keys(
    stdout: &[u8],
) -> Result<Vec<agentlemancer_core::git_facts::RemoteName>, String> {
    if stdout.is_empty() {
        return Ok(Vec::new());
    }
    let Some(body) = stdout.strip_suffix(b"\0") else {
        return Err(briefly(&String::from_utf8_lossy(stdout)));
    };
    let mut names = std::collections::BTreeSet::new();
    for entry in body.split(|byte| *byte == 0) {
        let name = std::str::from_utf8(entry).ok().and_then(|key| {
            let rest = key.strip_prefix("remote.")?;
            ["url", "pushurl", "fetch"]
                .iter()
                .find_map(|leaf| rest.strip_suffix(leaf)?.strip_suffix('.'))
                .filter(|name| !name.is_empty())
        });
        let Some(name) = name else {
            return Err(briefly(&String::from_utf8_lossy(entry)));
        };
        names.insert(name.to_owned());
    }
    Ok(names
        .into_iter()
        .map(agentlemancer_core::git_facts::RemoteName::new)
        .collect())
}

/// `git -C <root> <LEADING_OPTIONS> <rest…>` — the three name reads `gentle worktree add` makes
/// (`ADR-0042`), carrying the worktree probe's leading options: no optional locks, no pager, no
/// replace refs, no fsmonitor.
pub(crate) fn name_read_argv(root: &Path, rest: &[&str]) -> Vec<OsString> {
    let mut argv = vec![OsString::from("-C"), root.as_os_str().to_os_string()];
    argv.extend(
        crate::worktree_probe::LEADING_OPTIONS
            .iter()
            .chain(rest)
            .map(OsString::from),
    );
    argv
}

/// A completion a name read does not take as an answer: its status and git's stderr.
fn refused(folder: &Path, argv: &[OsString], output: &Output) -> RepoProbeError {
    let status = output
        .status
        .code()
        .map_or_else(|| "a signal".to_owned(), |code| format!("exit {code}"));
    RepoProbeError::CommandFailed {
        folder: folder.to_path_buf(),
        argv: reported_argv(argv),
        stderr: format!(
            "{status}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    }
}

/// `git -C <folder> rev-parse --path-format=absolute --show-toplevel --git-common-dir`.
///
/// One invocation for both paths, so they cannot describe two different moments — a
/// `git worktree add` between two calls would otherwise be invisible. `--path-format=absolute`
/// is what makes `--git-common-dir` absolute; without it git prints a bare `.git` from the
/// main working tree, which no amount of parsing could turn into a root.
///
/// `OsString` because `folder` is a `PathBuf` and `Path::display` is lossy: probing a
/// *nearly* right folder would file a Card under the wrong Crypt.
pub(crate) fn rev_parse_argv(folder: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-C"),
        folder.as_os_str().to_os_string(),
        OsString::from("rev-parse"),
        OsString::from("--path-format=absolute"),
        OsString::from("--show-toplevel"),
        OsString::from("--git-common-dir"),
    ]
}

/// `git -C <folder> branch --show-current` — the branch for a worktree badge.
///
/// `--show-current` prints nothing on a detached HEAD, which is exactly the honest answer;
/// `rev-parse --abbrev-ref HEAD` would print the string `HEAD` there, which is a lie shaped
/// like a branch name.
pub(crate) fn branch_argv(folder: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-C"),
        folder.as_os_str().to_os_string(),
        OsString::from("branch"),
        OsString::from("--show-current"),
    ]
}

/// `git -C <folder> rev-list --count HEAD --not --branches --tags --remotes` — D10's own read
/// (`RepoProbe::detached_head_facts`): the count of commits reachable from `HEAD` and from no
/// branch, tag, or remote, in one invocation.
pub(crate) fn detached_head_argv(folder: &Path) -> Vec<OsString> {
    vec![
        OsString::from("-C"),
        folder.as_os_str().to_os_string(),
        OsString::from("rev-list"),
        OsString::from("--count"),
        OsString::from("HEAD"),
        OsString::from("--not"),
        OsString::from("--branches"),
        OsString::from("--tags"),
        OsString::from("--remotes"),
    ]
}

/// The two paths `rev_parse_argv` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevParse {
    /// The working tree the folder is in — the *worktree's* directory when it is a linked
    /// worktree.
    pub(crate) toplevel: PathBuf,
    /// The shared git directory, the same from every worktree of one repository.
    pub(crate) common_dir: PathBuf,
}

/// Parses the two absolute paths `git rev-parse` prints, one per line, in the order asked.
///
/// Lines are taken verbatim rather than trimmed: a directory name may legitimately end in a
/// space, and trimming one off would resolve a real repository to a path that does not exist.
///
/// # Errors
///
/// `RepoProbeError::Unparseable` when there are not exactly two non-empty lines, or when
/// either is not absolute — the latter meaning `--path-format=absolute` did not take effect,
/// which must be surfaced rather than turned into a relative, meaningless root.
pub(crate) fn parse_rev_parse(
    stdout: &str,
    folder: &Path,
    argv: &[String],
) -> Result<RevParse, RepoProbeError> {
    let mut lines = stdout.lines().filter(|line| !line.is_empty());
    let unparseable = |expected: &str, found: String| RepoProbeError::Unparseable {
        folder: folder.to_path_buf(),
        argv: argv.to_vec(),
        expected: expected.to_owned(),
        found,
    };

    let expected = "two absolute paths, the working tree's top level and the common git dir";
    let (Some(toplevel), Some(common_dir)) = (lines.next(), lines.next()) else {
        return Err(unparseable(expected, briefly(stdout)));
    };
    if lines.next().is_some() {
        return Err(unparseable(expected, briefly(stdout)));
    }

    let toplevel = PathBuf::from(toplevel);
    let common_dir = PathBuf::from(common_dir);
    if !toplevel.is_absolute() || !common_dir.is_absolute() {
        return Err(unparseable(expected, briefly(stdout)));
    }

    Ok(RevParse {
        toplevel,
        common_dir,
    })
}

/// The repository root: the parent of the shared `.git` directory.
///
/// Falls back to the working tree's own top level for any layout where the common directory
/// is neither called `.git` nor itself a bare repository (`resolve` checks the latter with
/// `is_bare_git_dir` before ever calling this) — most often `$GIT_DIR` pointed somewhere
/// else. That fallback can put a worktree in its own Crypt, which is visible and
/// wrong-looking to the user rather than silently mis-filed under another repository, and it
/// never invents a path that does not exist.
pub(crate) fn repo_root(toplevel: &Path, common_dir: &Path) -> PathBuf {
    match (common_dir.file_name(), common_dir.parent()) {
        (Some(name), Some(parent)) if name == GIT_DIR_NAME => parent.to_path_buf(),
        _ => toplevel.to_path_buf(),
    }
}

/// Whether `path` is itself a bare repository's git directory — the layout `git worktree add`
/// produces when a bare repo (`git init --bare`) is used as the shared hub for several
/// worktrees, none of which has a `.git`-named common dir to take the parent of. `resolve`
/// uses this to give every worktree of the same bare hub the same `root`: the hub's own path,
/// since it has no parent working tree to fall back to.
///
/// Checked on the filesystem rather than inferred from the path's spelling — many bare repos
/// are conventionally named `*.git`, but a directory merely being *named* that proves
/// nothing. A bare git directory always has these three entries directly inside it (and so
/// does an ordinary working tree's `.git` subdirectory, which is exactly why this is only
/// consulted once the `.git`-named case has already been ruled out): this is the same shape
/// git itself treats as a git directory, checked structurally rather than by name.
fn is_bare_git_dir(path: &Path) -> bool {
    path.is_dir()
        && path.join("HEAD").is_file()
        && path.join("objects").is_dir()
        && path.join("refs").is_dir()
}

/// Reads a worktree's own `.git` file — `gitdir: <path>` — and returns the path it names, or
/// `None` when `folder/.git` is not that shape at all (missing, not a plain file, past the bound
/// of [`crate::read_dot_git_file`], or not a `gitdir:` pointer): the ordinary "this folder was
/// never a worktree" case, which `resolve` takes as `Ok(None)` rather than
/// `RepoProbeError::WorktreeLinkBroken`.
///
/// Whether the named path still resolves to anything is deliberately *not* checked here —
/// that is exactly what git's own "not a working tree" refusal already established. This only
/// recovers what the worktree itself still claims, so the error can name it.
fn worktree_link_target(folder: &Path) -> Option<PathBuf> {
    let bytes = crate::read_dot_git_file(&folder.join(".git")).ok()?;
    let contents = String::from_utf8(bytes).ok()?;
    let target = contents.trim().strip_prefix("gitdir:")?.trim();
    if target.is_empty() {
        return None;
    }
    Some(PathBuf::from(target))
}

/// The badge for a Card whose folder is a linked worktree, or `None` for the main working
/// tree.
///
/// The worktree part is the directory's own name, which is what the user typed at
/// `git worktree add` and what they will recognize — not the branch, which may be checked out
/// under several names, and not the full path, which would not fit a sidebar.
pub(crate) fn worktree_badge(toplevel: &Path, root: &Path, branch: &str) -> Option<WorktreeBadge> {
    if toplevel == root {
        return None;
    }
    let worktree = toplevel.file_name().map_or_else(
        || toplevel.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    Some(WorktreeBadge::from_untrusted(&worktree, branch))
}

/// The branch name `git branch --show-current` printed, or an empty string for a detached
/// HEAD.
///
/// The first line verbatim: a branch name cannot contain a newline or surrounding whitespace,
/// so there is nothing to trim and trimming could only corrupt.
pub(crate) fn parse_branch(stdout: &str) -> String {
    stdout.lines().next().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        GitOutcome, REMOTE_KEYS, RepoProbe, RepoProbeError, branch_argv, parse_branch,
        parse_rev_parse, remote_names_from_keys, repo_root, rev_parse_argv, worktree_badge,
    };
    use agentlemancer_core::domain::WorktreeBadge;
    use std::ffi::OsString;
    use std::fmt::Debug;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what} must succeed, got Err({error:?})"),
        }
    }

    fn failure<T: Debug, E>(result: Result<T, E>, what: &str) -> E {
        match result {
            Ok(value) => panic!("{what} must fail, got Ok({value:?})"),
            Err(error) => error,
        }
    }

    fn strings(argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn argv() -> Vec<String> {
        vec!["rev-parse".to_owned()]
    }

    #[test]
    fn the_rev_parse_invocation_asks_for_both_paths_at_once() {
        assert_eq!(
            strings(&rev_parse_argv(Path::new(
                "/Users/necromancer/prøjekt alpha"
            ))),
            [
                "-C",
                "/Users/necromancer/prøjekt alpha",
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
            ],
            "one call, so the two paths describe one moment"
        );
    }

    #[test]
    fn the_branch_invocation_asks_for_the_current_branch_only() {
        assert_eq!(
            strings(&branch_argv(Path::new("/tmp/proj-fix"))),
            ["-C", "/tmp/proj-fix", "branch", "--show-current"]
        );
    }

    #[test]
    fn the_two_paths_are_read_in_the_order_they_were_asked_for() {
        let parsed = ok(
            parse_rev_parse(
                "/Users/n/proj\n/Users/n/proj/.git\n",
                Path::new("/Users/n/proj"),
                &argv(),
            ),
            "parsing rev-parse output",
        );

        assert_eq!(parsed.toplevel, PathBuf::from("/Users/n/proj"));
        assert_eq!(parsed.common_dir, PathBuf::from("/Users/n/proj/.git"));
    }

    #[test]
    fn a_path_that_ends_in_a_space_survives_parsing() {
        // Trimming here would resolve a real repository to a path that does not exist.
        let parsed = ok(
            parse_rev_parse(
                "/Users/n/proj \n/Users/n/proj /.git\n",
                Path::new("/Users/n/proj "),
                &argv(),
            ),
            "parsing a repository whose name ends in a space",
        );

        assert_eq!(parsed.toplevel, PathBuf::from("/Users/n/proj "));
    }

    #[test]
    fn output_that_is_not_two_absolute_paths_is_reported_with_position() {
        for stdout in [
            "",
            "/Users/n/proj\n",
            "/Users/n/proj\n/Users/n/proj/.git\n/extra\n",
            ".git\n.git\n",
            "proj\nproj/.git\n",
        ] {
            let error = failure(
                parse_rev_parse(stdout, Path::new("/Users/n/proj"), &argv()),
                &format!("parsing {stdout:?}"),
            );

            match error {
                RepoProbeError::Unparseable {
                    folder,
                    expected,
                    found: _,
                    argv: reported,
                } => {
                    assert_eq!(folder, PathBuf::from("/Users/n/proj"));
                    assert_eq!(reported, argv());
                    assert!(expected.contains("absolute"), "{expected}");
                }
                other => panic!("expected Unparseable, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_repository_root_is_the_parent_of_the_shared_git_dir() {
        assert_eq!(
            repo_root(Path::new("/u/proj"), Path::new("/u/proj/.git")),
            PathBuf::from("/u/proj")
        );
        assert_eq!(
            repo_root(
                Path::new("/u/worktrees/proj-fix"),
                Path::new("/u/proj/.git")
            ),
            PathBuf::from("/u/proj"),
            "a worktree belongs to its repository, not to itself"
        );
    }

    #[test]
    fn an_unrecognized_git_dir_layout_falls_back_to_the_working_tree() {
        assert_eq!(
            repo_root(Path::new("/u/proj"), Path::new("/u/elsewhere.git")),
            PathBuf::from("/u/proj"),
            "a visible own Group beats a silently wrong one"
        );
    }

    #[test]
    fn the_main_working_tree_carries_no_badge() {
        assert_eq!(
            worktree_badge(Path::new("/u/proj"), Path::new("/u/proj"), "main"),
            None
        );
    }

    #[test]
    fn a_worktree_is_badged_with_its_own_name_and_branch() {
        assert_eq!(
            worktree_badge(
                Path::new("/u/worktrees/proj-fix"),
                Path::new("/u/proj"),
                "fix"
            ),
            Some(WorktreeBadge::from_untrusted("proj-fix", "fix"))
        );
    }

    #[test]
    fn a_detached_worktree_is_badged_with_an_empty_branch_not_an_invented_one() {
        let badge = worktree_badge(Path::new("/u/worktrees/proj-fix"), Path::new("/u/proj"), "");

        assert_eq!(
            badge,
            Some(WorktreeBadge::from_untrusted("proj-fix", "")),
            "no branch is no branch; `HEAD` and the commit id are both fabrications"
        );
    }

    #[test]
    fn a_branch_name_is_taken_verbatim() {
        assert_eq!(parse_branch("feature/nested\n"), "feature/nested");
        assert_eq!(parse_branch(""), "", "a detached HEAD prints nothing");
        assert_eq!(parse_branch("\n"), "");
    }

    #[test]
    fn a_git_outcome_distinguishes_an_answer_from_a_failure() {
        // Exhaustive, no `_` arm: a new outcome must be decided at every call site.
        for outcome in [
            GitOutcome::Output("/u/proj\n".to_owned()),
            GitOutcome::NotAWorkingTree,
        ] {
            let is_answer = match &outcome {
                GitOutcome::Output(stdout) => !stdout.is_empty(),
                GitOutcome::NotAWorkingTree => false,
            };
            assert_eq!(is_answer, matches!(outcome, GitOutcome::Output(_)));
        }
    }

    #[test]
    fn error_retriability_is_structural() {
        let errors = [
            RepoProbeError::Unavailable {
                bin: PathBuf::from("/usr/bin/git"),
                source: Arc::new(io::Error::new(
                    io::ErrorKind::NotFound,
                    "no such file or directory",
                )),
            },
            RepoProbeError::Timeout {
                folder: PathBuf::from("/u/proj"),
                argv: argv(),
                after_millis: 2_000,
            },
            RepoProbeError::FolderGone {
                folder: PathBuf::from("/u/worktrees/proj-fix"),
            },
            RepoProbeError::CommandFailed {
                folder: PathBuf::from("/u/proj"),
                argv: argv(),
                stderr: "fatal: detected dubious ownership".to_owned(),
            },
            RepoProbeError::Unparseable {
                folder: PathBuf::from("/u/proj"),
                argv: argv(),
                expected: "two absolute paths".to_owned(),
                found: "nothing".to_owned(),
            },
            RepoProbeError::WorktreeLinkBroken {
                folder: PathBuf::from("/u/worktrees/proj-fix"),
                gitdir: PathBuf::from("/u/proj/.git/worktrees/proj-fix"),
            },
        ];

        for error in errors {
            let expected = match &error {
                RepoProbeError::Unavailable { .. } | RepoProbeError::Timeout { .. } => true,
                RepoProbeError::FolderGone { .. }
                | RepoProbeError::CommandFailed { .. }
                | RepoProbeError::Unparseable { .. }
                | RepoProbeError::WorktreeLinkBroken { .. } => false,
            };
            assert_eq!(error.retriable(), expected, "{error}");
        }
    }

    #[test]
    fn a_gone_folder_reports_the_folder_and_what_it_costs() {
        let error = RepoProbeError::FolderGone {
            folder: PathBuf::from("/u/worktrees/proj-fix"),
        };

        let message = error.to_string();
        assert!(message.contains("/u/worktrees/proj-fix"), "{message}");
        assert!(message.contains("Resurrect"), "the consequence: {message}");
    }

    #[test]
    fn a_broken_worktree_link_names_the_folder_and_the_dead_gitdir() {
        let error = RepoProbeError::WorktreeLinkBroken {
            folder: PathBuf::from("/u/worktrees/proj-fix"),
            gitdir: PathBuf::from("/u/proj/.git/worktrees/proj-fix"),
        };

        let message = error.to_string();
        assert!(message.contains("/u/worktrees/proj-fix"), "{message}");
        assert!(
            message.contains("/u/proj/.git/worktrees/proj-fix"),
            "{message}"
        );
        assert!(
            !error.retriable(),
            "git already answered; a retry answers the same"
        );
    }

    #[test]
    fn a_failed_call_carries_gits_own_words() {
        let error = RepoProbeError::CommandFailed {
            folder: PathBuf::from("/u/proj"),
            argv: argv(),
            stderr: "fatal: detected dubious ownership in repository".to_owned(),
        };

        let message = error.to_string();
        assert!(message.contains("/u/proj"), "position: {message}");
        assert!(message.contains("dubious ownership"), "{message}");
    }

    #[test]
    fn a_configured_binary_is_used_verbatim() {
        assert_eq!(
            RepoProbe::at(PathBuf::from("/opt/git/bin/git")).git,
            Path::new("/opt/git/bin/git")
        );
        assert_eq!(RepoProbe::on_path().git, Path::new("git"));
        assert_eq!(RepoProbe::default().git, RepoProbe::on_path().git);
    }

    /// A stand-in `git` in `dir` that records its argv and its environment and answers `stdout`
    /// with exit `code`, written by `agentlemancer_testkit`'s one writer (never a descriptor of
    /// this test binary: "text file busy").
    fn stand_in(dir: &Path, name: &str, stdout: &str, code: i32) -> PathBuf {
        let program = dir.join(name);
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}.argv'\nenv > '{0}.env'\n\
             printf '%s' '{stdout}'\nprintf 'stand-in says no\\n' >&2\nexit {code}\n",
            program.display()
        );
        agentlemancer_testkit::write_executable(&program, &script)
            .unwrap_or_else(|error| panic!("{error}"));
        program
    }

    /// A probe running exactly `git` with an environment rooted in `dir` and nothing inherited
    /// from this test process: `HOME`, every `XDG_*` root and `PI_CODING_AGENT_DIR` are the
    /// fixture's own.
    fn sealed(dir: &Path, git: PathBuf) -> RepoProbe {
        let at = |leaf: &str| dir.join("roots").join(leaf).into_os_string();
        RepoProbe {
            git,
            env: Some(vec![
                (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
                (OsString::from("HOME"), at("home")),
                (OsString::from("XDG_CONFIG_HOME"), at("config")),
                (OsString::from("XDG_DATA_HOME"), at("data")),
                (OsString::from("XDG_STATE_HOME"), at("state")),
                (OsString::from("XDG_CACHE_HOME"), at("cache")),
                (OsString::from("XDG_RUNTIME_DIR"), at("runtime")),
                (OsString::from("PI_CODING_AGENT_DIR"), at("omp")),
            ]),
        }
    }

    /// The stand-in's recorded environment holds the fixture's roots and no other.
    fn assert_sealed(dir: &Path, git: &Path) {
        let env = ok(
            std::fs::read_to_string(format!("{}.env", git.display())),
            "the recorded environment",
        );
        let roots = dir.join("roots");
        for var in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
            "PI_CODING_AGENT_DIR",
        ] {
            let value = env
                .lines()
                .find_map(|line| line.strip_prefix(var)?.strip_prefix('='));
            assert!(
                value.is_some_and(|value| Path::new(value).starts_with(&roots)),
                "{var} is not the fixture's own: {value:?}\n{env}"
            );
        }
    }

    #[test]
    fn a_branch_name_is_one_git_takes_back_unchanged() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let root = dir.path();
        for (name, stdout, code, expected) in [
            ("echoes", "fix/1\n", 0, Some(true)),
            ("expands", "other\n", 0, Some(false)),
            ("refuses", "", 1, Some(false)),
            ("fatal", "", 128, Some(false)),
            ("breaks", "", 2, None),
        ] {
            let git = stand_in(root, name, stdout, code);
            let answer = sealed(root, git.clone()).check_branch_name(root, "fix/1");
            assert_sealed(root, &git);
            match expected {
                Some(expected) => assert_eq!(ok(answer, name), expected, "{name}"),
                None => assert!(
                    matches!(&answer, Err(RepoProbeError::CommandFailed { stderr, .. })
                        if stderr.contains("exit 2") && stderr.contains("stand-in says no")),
                    "{name}: {answer:?}"
                ),
            }
            let argv = ok(
                std::fs::read_to_string(format!("{}.argv", git.display())),
                "the recorded argv",
            );
            let argv: Vec<&str> = argv.lines().collect();
            assert_eq!(argv.first(), Some(&"-C"));
            assert!(argv.contains(&"--no-optional-locks"), "{argv:?}");
            assert_eq!(
                argv.get(argv.len() - 3..),
                Some(&["check-ref-format", "--branch", "fix/1"][..])
            );
        }
    }

    #[test]
    fn a_commit_is_one_full_id_and_a_refusal_names_none() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let root = dir.path();
        let full = "0123456789abcdef0123456789abcdef01234567";
        let git = stand_in(root, "names", &format!("{full}\n"), 0);
        let answer = ok(
            sealed(root, git.clone()).resolve_commit(root, "HEAD~1"),
            "names",
        );
        assert_sealed(root, &git);
        assert_eq!(
            answer
                .as_ref()
                .map(agentlemancer_core::git_facts::Oid::as_str),
            Some(full)
        );
        let argv = ok(
            std::fs::read_to_string(format!("{}.argv", git.display())),
            "the recorded argv",
        );
        assert!(
            argv.ends_with("rev-parse\n--verify\n--quiet\n--end-of-options\nHEAD~1^{commit}\n"),
            "{argv:?}"
        );
        for (name, code) in [("none", 1), ("fatal", 128)] {
            let git = stand_in(root, name, "", code);
            assert_eq!(
                ok(sealed(root, git.clone()).resolve_commit(root, "x"), name),
                None
            );
            assert_sealed(root, &git);
        }
        let git = stand_in(root, "short", "0123\n", 0);
        assert!(matches!(
            sealed(root, git.clone()).resolve_commit(root, "x"),
            Err(RepoProbeError::Unparseable { .. })
        ));
        assert_sealed(root, &git);
        let git = stand_in(root, "broken", "", 3);
        assert!(matches!(
            sealed(root, git.clone()).resolve_commit(root, "x"),
            Err(RepoProbeError::CommandFailed { .. })
        ));
        assert_sealed(root, &git);
    }

    #[test]
    fn remote_names_are_each_keys_middle_whole_sorted_once() {
        assert_eq!(
            remote_names_from_keys(
                b"remote.team/origin.url\0remote.team/origin.fetch\0remote.Up.Dot.url\0\
                  remote.x.fetch.pushurl\0remote.fo.fetch\0"
            ),
            Ok(["Up.Dot", "fo", "team/origin", "x.fetch"]
                .map(|name| agentlemancer_core::git_facts::RemoteName::new(name.to_owned()))
                .to_vec())
        );
        assert_eq!(remote_names_from_keys(b""), Ok(Vec::new()));
        for garbage in [
            &b"remote.origin.url"[..],
            b"remote.origin.url\0branch.main.remote\0",
            b"remote..url\0",
            b"remote.\xff.url\0",
        ] {
            assert!(
                remote_names_from_keys(garbage).is_err(),
                "{:?}",
                String::from_utf8_lossy(garbage)
            );
        }
    }

    #[test]
    fn the_remote_names_are_read_from_the_config_and_none_is_no_remote() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let root = dir.path().join("repo");
        let probe = sealed(dir.path(), PathBuf::from("git"));
        let Some(env) = probe.env.clone() else {
            panic!("the sealed probe has its own environment");
        };
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(args)
                .env_clear()
                .envs(env.iter().cloned())
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status();
            assert!(
                status.as_ref().is_ok_and(std::process::ExitStatus::success),
                "git {args:?}: {status:?}"
            );
        };
        let at = root.to_string_lossy().into_owned();
        git(&["init", "-q", &at]);
        assert_eq!(ok(probe.remote_names(&root), "no remote"), Vec::new());
        git(&["-C", &at, "remote", "add", "team/origin", "/nowhere/a"]);
        git(&["-C", &at, "remote", "add", "origin", "/nowhere/b"]);
        git(&[
            "-C",
            &at,
            "config",
            "remote.fo.fetch",
            "+refs/heads/*:refs/remotes/fo/*",
        ]);
        assert_eq!(
            ok(probe.remote_names(&root), "three remotes"),
            ["fo", "origin", "team/origin"]
                .map(|name| agentlemancer_core::git_facts::RemoteName::new(name.to_owned()))
                .to_vec()
        );
    }

    #[test]
    fn the_remote_names_read_is_one_guarded_config_read() {
        let dir = ok(tempfile::TempDir::new(), "a temp dir");
        let root = dir.path();
        let git = stand_in(root, "none", "", 1);
        assert_eq!(
            ok(sealed(root, git.clone()).remote_names(root), "none"),
            Vec::new()
        );
        assert_sealed(root, &git);
        let argv = ok(
            std::fs::read_to_string(format!("{}.argv", git.display())),
            "the recorded argv",
        );
        assert_eq!(argv.lines().next(), Some("-C"));
        assert!(argv.contains("--no-optional-locks\n"), "{argv:?}");
        assert!(
            argv.ends_with(&format!(
                "\nconfig\n--null\n--name-only\n--get-regexp\n{REMOTE_KEYS}\n"
            )),
            "{argv:?}"
        );
        let git = stand_in(root, "fatal", "", 128);
        assert!(matches!(
            sealed(root, git).remote_names(root),
            Err(RepoProbeError::CommandFailed { stderr, .. }) if stderr.contains("stand-in says no")
        ));
        let git = stand_in(root, "unterminated", "remote.origin.url", 0);
        assert!(matches!(
            sealed(root, git).remote_names(root),
            Err(RepoProbeError::Unparseable { .. })
        ));
    }
}
