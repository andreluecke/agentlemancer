//! The `RepoProbe` contract, against real repositories.
//!
//! Local substitution rather than a mock (ARCHITECTURE.md "Dependency strategy"): every test
//! here builds a real `git init` / `git worktree add` tree in its own temp directory, because
//! worktree semantics are the risk being tested and a mock would only restate what we already
//! believe. The interface is the test surface — nothing reaches past `RepoProbe`'s public API.
//!
//! Isolation (PRINCIPLES.md "Testing"): each test owns a fresh temp directory, `HOME` and both
//! git config scopes are pointed at files inside it that do not exist, and the identity every
//! commit needs is written with `git config --local` into the throwaway repository. No test
//! reads or writes the user's `~/.gitconfig`, and none touches a repository it did not create.
//! Nothing here waits on time.
//!
//! That isolation covers both sides. `Sandbox::git` builds each fixture repository with a cleared
//! environment, and the `resolve` helper hands `RepoProbe::with_env` a private `HOME`,
//! `XDG_CONFIG_HOME` and absent git config files, so the probe under test never sees them either.
//! The tests of the production constructors themselves (`RepoProbe::on_path`, which reads this
//! process's environment) run in a re-executed child whose `HOME`, XDG roots and git config are
//! private (`reexec_in_private_roots`), or with an explicit parent environment whose `HOME` is
//! the sandbox (`RepoProbe::guarded`). Isolation from an ambient `GIT_DIR`, `GIT_WORK_TREE` and
//! the like is the production code's own job (`RepoProbe::run`'s `HOSTILE_GIT_ENV_VARS`
//! sanitization in `src/repo_probe.rs`); its regression test is
//! `resolve_is_immune_to_an_inherited_git_dir_environment_variable`.

use agentlemancer_system::repo_probe::{RepoInfo, RepoProbe, RepoProbeError};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

// ---------------------------------------------------------------------------------------
// Helpers. `unwrap`/`expect` are lint-denied workspace-wide, so results are unpacked here.
// ---------------------------------------------------------------------------------------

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

/// A temp directory that every repository in one test lives under, with git taught to ignore
/// the machine it is running on.
struct Sandbox {
    dir: TempDir,
    /// The sandbox path as git will report it: `TempDir` hands out `/var/folders/…` on macOS
    /// while git answers with the resolved `/private/var/folders/…`, and comparing the two
    /// spellings is the test bug this removes once.
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let dir = ok(TempDir::new(), "creating a temp dir");
        let root = ok(dir.path().canonicalize(), "canonicalizing the temp dir");
        Self { dir, root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    /// Runs git inside the sandbox with a cleared environment: `PATH` to find git, and `HOME`,
    /// every `XDG_*` root and `PI_CODING_AGENT_DIR` bound to the sandbox — nothing the test
    /// process carries (a `GIT_TRACE`, a config) reaches a fixture child (F-20).
    fn git(&self, cwd: &Path, args: &[&str]) {
        let absent = self.dir.path().join("absent-gitconfig");
        let home = self.dir.path();
        let output = ok(
            Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", home)
                .env("XDG_CONFIG_HOME", home.join("xdg-config"))
                .env("XDG_DATA_HOME", home.join("xdg-data"))
                .env("XDG_STATE_HOME", home.join("xdg-state"))
                .env("XDG_CACHE_HOME", home.join("xdg-cache"))
                .env("XDG_RUNTIME_DIR", home.join("xdg-runtime"))
                .env("PI_CODING_AGENT_DIR", home.join("pi-agent"))
                .env("GIT_CONFIG_GLOBAL", &absent)
                .env("GIT_CONFIG_SYSTEM", &absent)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0")
                .output(),
            "running git",
        );
        assert!(
            output.status.success(),
            "`git {args:?}` in {} failed: {}",
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// A repository with one empty commit, so `git worktree add` has something to branch off.
    fn repository(&self, name: &str) -> PathBuf {
        let root = make_dir(&self.root.join(name));
        self.git(&root, &["init", "--quiet", "--initial-branch=main"]);
        self.git(
            &root,
            &["config", "--local", "user.name", "agentlemancer tests"],
        );
        self.git(
            &root,
            &[
                "config",
                "--local",
                "user.email",
                "tests@agentlemancer.invalid",
            ],
        );
        self.git(&root, &["config", "--local", "commit.gpgsign", "false"]);
        self.git(
            &root,
            &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
        );
        root
    }

    fn worktree(&self, repository: &Path, name: &str, branch: &str) -> PathBuf {
        let path = self.root.join(name);
        let printable = path.display().to_string();
        self.git(
            repository,
            &["worktree", "add", "--quiet", "-b", branch, &printable],
        );
        path
    }

    /// A bare repository — no working tree of its own — that `worktree` can still add
    /// worktrees against directly, exactly as `git worktree add` allows even with zero
    /// commits.
    fn bare_repository(&self, name: &str) -> PathBuf {
        let root = make_dir(&self.root.join(name));
        self.git(&root, &["init", "--quiet", "--bare"]);
        root
    }
}

fn make_dir(path: &Path) -> PathBuf {
    ok(std::fs::create_dir_all(path), "creating a folder");
    path.to_path_buf()
}

/// Resolves through the production resolver with an environment of its own: `PATH` to find git,
/// and `HOME`, `XDG_CONFIG_HOME` and both git config scopes pointed into a fresh temp directory,
/// so the user's `~/.gitconfig` and `/etc/gitconfig` never reach the probe.
fn resolve(folder: &Path) -> Result<Option<RepoInfo>, RepoProbeError> {
    let home = ok(TempDir::new(), "a private HOME for the probe");
    let home = home.path();
    RepoProbe::with_env(vec![
        ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ("HOME".into(), home.as_os_str().to_owned()),
        ("XDG_CONFIG_HOME".into(), home.join("xdg-config").into()),
        (
            "GIT_CONFIG_GLOBAL".into(),
            home.join("absent-gitconfig").into(),
        ),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
    ])
    .resolve(folder)
}

fn resolved(folder: &Path) -> RepoInfo {
    match ok(resolve(folder), "resolving a repository folder") {
        Some(info) => info,
        None => panic!("{} must resolve to a repository", folder.display()),
    }
}

// ---------------------------------------------------------------------------------------
// Groups from repositories (docs/acceptance/chambers.feature).
// ---------------------------------------------------------------------------------------

#[test]
fn a_folder_outside_any_repository_is_its_own_group() {
    let sandbox = Sandbox::new();
    let scratch = make_dir(&sandbox.path().join("scratch"));

    assert_eq!(
        ok(resolve(&scratch), "resolving a non-repository folder"),
        None,
        "not a repository is an answer, not a degradation: the Group is the folder"
    );
}

#[test]
fn a_repository_root_resolves_to_itself() {
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");

    let info = resolved(&repository);

    assert_eq!(info.root, repository);
    assert_eq!(
        info.worktree, None,
        "the main working tree carries no badge"
    );
    assert_eq!(
        info.folder, repository,
        "the folder asked about is echoed verbatim — it is the caller's join key"
    );
}

#[test]
fn every_folder_inside_a_repository_resolves_to_the_same_root() {
    // chambers.feature: Sessions in "~/proj/src" and "~/proj/docs" share the "proj" Crypt.
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let src = make_dir(&repository.join("src"));
    let docs = make_dir(&repository.join("docs/deeply/nested"));

    assert_eq!(resolved(&src).root, repository);
    assert_eq!(resolved(&docs).root, repository);
    assert_eq!(resolved(&src).worktree, None);
}

#[test]
fn a_worktree_resolves_to_the_repositorys_root_and_is_badged() {
    // chambers.feature: a worktree Session folds into its repository's Crypt, badged
    // "proj-fix/fix".
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");

    let info = resolved(&worktree);

    assert_eq!(
        info.root, repository,
        "the Group is the repository's, not the worktree's own directory"
    );
    match info.worktree {
        Some(badge) => {
            assert_eq!(badge.worktree, "proj-fix");
            assert_eq!(badge.branch, "fix");
            assert_eq!(badge.label(), "proj-fix/fix");
        }
        None => panic!("a linked worktree must be badged"),
    }
}

#[test]
fn a_folder_inside_a_worktree_resolves_the_same_way_as_its_top_level() {
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");
    let nested = make_dir(&worktree.join("crates/inner"));

    let info = resolved(&nested);

    assert_eq!(info.root, repository);
    assert_eq!(
        info.worktree.map(|badge| badge.label()),
        Some("proj-fix/fix".to_owned())
    );
}

#[test]
fn a_worktree_on_a_branch_with_slashes_keeps_the_whole_name() {
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-feature", "feature/nested");

    assert_eq!(
        resolved(&worktree)
            .worktree
            .map(|badge| badge.branch.as_str().to_owned()),
        Some("feature/nested".to_owned())
    );
}

#[test]
fn a_worktree_with_a_detached_head_is_badged_with_no_branch_rather_than_a_guess() {
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");
    sandbox.git(&worktree, &["checkout", "--quiet", "--detach"]);

    let info = resolved(&worktree);

    assert_eq!(info.root, repository);
    match info.worktree {
        Some(badge) => assert_eq!(
            badge.branch, "",
            "there is no branch; `HEAD` and the commit id are both fabrications"
        ),
        None => panic!("a detached worktree is still a worktree"),
    }
}

#[test]
fn a_bare_repository_has_no_working_tree_to_group_by() {
    let sandbox = Sandbox::new();
    let bare = make_dir(&sandbox.path().join("proj.git"));
    sandbox.git(&bare, &["init", "--quiet", "--bare"]);

    assert_eq!(
        ok(resolve(&bare), "resolving a bare repository"),
        None,
        "no working tree means no repository folder to group by — an answer, not an error"
    );
}

#[test]
fn a_bare_repositorys_worktrees_share_one_group() {
    // A bare repo used as the shared hub for `git worktree add` has no `.git`-named common
    // dir with a parent to take as the root — its own path is the root, so every worktree
    // added against the same hub must resolve to the same Crypt rather than each one
    // becoming its own.
    let sandbox = Sandbox::new();
    let bare = sandbox.bare_repository("proj.git");
    let wt1 = sandbox.worktree(&bare, "wt1", "one");
    let wt2 = sandbox.worktree(&bare, "wt2", "two");

    let info1 = resolved(&wt1);
    let info2 = resolved(&wt2);

    assert_eq!(
        info1.root, bare,
        "the bare hub is the Group, not either worktree's own directory"
    );
    assert_eq!(
        info1.root, info2.root,
        "both worktrees of the same bare hub share one Group"
    );
    match info1.worktree {
        Some(badge) => {
            assert_eq!(badge.worktree, "wt1");
            assert_eq!(badge.branch, "one");
        }
        None => panic!("a worktree of a bare hub is still a worktree, and still badged"),
    }
}

// ---------------------------------------------------------------------------------------
// Honesty at the edges.
// ---------------------------------------------------------------------------------------

#[test]
fn a_folder_that_no_longer_exists_is_reported_rather_than_called_a_non_repository() {
    // A deleted worktree is the everyday case (CONTEXT.md "Resurrect"). Answering `Ok(None)`
    // would silently move the Card into a Crypt of its own at the moment the user needs it
    // filed under its repository.
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");
    ok(std::fs::remove_dir_all(&worktree), "deleting the worktree");

    let error = failure(resolve(&worktree), "resolving a deleted folder");

    match error {
        RepoProbeError::FolderGone { folder } => assert_eq!(folder, worktree),
        other => panic!("expected FolderGone, got {other:?}"),
    }
}

#[test]
fn a_worktree_whose_main_tree_moved_is_reported_rather_than_silently_degrouped() {
    // The worktree folder itself is untouched — only the main working tree that hosted it
    // is gone, exactly as if it had been moved or deleted out from under the worktree. git
    // answers exit 128 with empty stdout here, the same shape it uses for "never a
    // repository" and for a bare repo asked about directly; `Ok(None)` would be a lie for
    // this one, degrouping the Card at exactly the moment Resurrect needs its repository.
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");
    ok(
        std::fs::remove_dir_all(&repository),
        "deleting the main working tree",
    );

    let error = failure(
        resolve(&worktree),
        "resolving a worktree whose main tree moved",
    );

    match error {
        RepoProbeError::WorktreeLinkBroken { folder, gitdir } => {
            assert_eq!(folder, worktree);
            assert!(
                gitdir.starts_with(&repository),
                "the dead gitdir should still name wherever the main tree used to live: {}",
                gitdir.display()
            );
        }
        other => panic!("expected WorktreeLinkBroken, got {other:?}"),
    }
}

#[test]
fn resolving_changes_nothing_in_the_repository() {
    // Prime directive: do no harm to the observed. A probe that wrote — an index refresh, a
    // config entry, a lock file — would be a defect no matter how convenient.
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let worktree = sandbox.worktree(&repository, "proj-fix", "fix");
    let config = repository.join(".git/config");
    let before = ok(std::fs::read(&config), "reading .git/config");

    let _ = resolved(&worktree);

    assert_eq!(
        ok(std::fs::read(&config), "re-reading .git/config"),
        before,
        "the probe only asks git questions"
    );
}

#[test]
fn a_missing_git_binary_is_retriable_rather_than_a_wrong_answer() {
    let sandbox = Sandbox::new();
    let repository = sandbox.repository("proj");
    let probe = RepoProbe::at(sandbox.path().join("no-such-git"));

    let error = failure(probe.resolve(&repository), "resolving without a git binary");

    assert!(
        error.retriable(),
        "git may come back; until then Groups fall back honestly: {error}"
    );
    match error {
        RepoProbeError::Unavailable { bin, source: _ } => {
            assert_eq!(bin, sandbox.path().join("no-such-git"));
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

/// This test binary, re-executed in a cleared environment: `PATH` from the caller, and `HOME`,
/// every XDG root, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR` and `TMPDIR` under `roots`, with
/// the system and global git config neutralised (slice7-r6 F-1). The caller adds only the inputs
/// its experiment is about.
fn reexec_in_private_roots(roots: &Path) -> Command {
    let mut command = Command::new(ok(std::env::current_exe(), "this test binary"));
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", roots.join("absent-gitconfig"));
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "PI_CODING_AGENT_DIR",
        "AGENTLEMANCER_DATA_DIR",
        "TMPDIR",
    ] {
        let root = roots.join(name.to_lowercase());
        ok(std::fs::create_dir_all(&root), "a private root");
        command.env(name, root);
    }
    command
}

/// Inside a [`reexec_in_private_roots`] child: its environment holds nothing but what that
/// helper set and the experiment's own `extra` names — a witness that nothing was inherited.
fn assert_only_private_env(extra: &[&str]) {
    const PRIVATE: [&str; 12] = [
        "PATH",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_GLOBAL",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "PI_CODING_AGENT_DIR",
        "AGENTLEMANCER_DATA_DIR",
        "TMPDIR",
    ];
    for (name, _) in std::env::vars_os() {
        assert!(
            PRIVATE.iter().chain(extra).any(|allowed| name == *allowed),
            "the re-executed child inherited {}",
            name.display()
        );
    }
}

#[test]
fn resolve_is_immune_to_an_inherited_git_dir_environment_variable() {
    // An ambient `GIT_DIR` — exported by whatever shell or CI job launched agentlemancer — must
    // not make `resolve` answer about a *different* repository than the folder it was asked
    // about (the bug `HOSTILE_GIT_ENV_VARS` in `src/lib.rs` exists to prevent).
    //
    // This cannot be exercised by mutating this test's own environment: `std::env::set_var`
    // is `unsafe` (a soundness fix, not an edition choice) and this crate forbids unsafe
    // code even in tests, and mutating it would race every other test in this same process
    // regardless. Instead this re-execs the test binary as a child with `GIT_DIR` and
    // `GIT_WORK_TREE` set only for that one child process, and the real assertion runs
    // there, through the production constructor `RepoProbe::on_path`, which reads the
    // inherited environment (the child's `HOME` and XDG roots are private to it).
    const REEXEC_VAR: &str = "AGENTLEMANCER_REPO_PROBE_GIT_DIR_IMMUNITY_CHILD";

    if std::env::var_os(REEXEC_VAR).is_some() {
        assert_only_private_env(&[REEXEC_VAR, "GIT_DIR", "GIT_WORK_TREE"]);
        let sandbox = Sandbox::new();
        let repository = sandbox.repository("proj");

        let Some(info) = ok(
            RepoProbe::on_path().resolve(&repository),
            "resolving through on_path",
        ) else {
            panic!("{} must resolve to a repository", repository.display());
        };

        assert_eq!(
            info.root, repository,
            "an inherited GIT_DIR must not make resolve() answer about a different repository"
        );
        return;
    }

    let roots = ok(TempDir::new(), "the child's private roots");
    let output = ok(
        reexec_in_private_roots(roots.path())
            .arg("resolve_is_immune_to_an_inherited_git_dir_environment_variable")
            .arg("--exact")
            .env(REEXEC_VAR, "1")
            .env("GIT_DIR", "/nonexistent/.git")
            .env("GIT_WORK_TREE", "/nonexistent")
            .output(),
        "re-running this test with GIT_DIR and GIT_WORK_TREE exported",
    );

    assert!(
        output.status.success(),
        "the child (run with GIT_DIR exported) failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// slice4-r2 F-5: the production constructor itself, `RepoProbe::on_path`, in a re-executed child
/// whose inherited environment carries `GIT_TRACE` (never mutating this process's environment):
/// the resolution answers the repository and writes no trace file.
#[test]
fn on_path_resolves_without_writing_an_inherited_trace() {
    const CHILD: &str = "AGENTLEMANCER_REPO_PROBE_TRACE_CHILD";
    const REPO: &str = "AGENTLEMANCER_REPO_PROBE_TRACE_REPO";
    if std::env::var_os(CHILD).is_some() {
        assert_only_private_env(&[CHILD, REPO, "GIT_TRACE"]);
        let repo = PathBuf::from(std::env::var_os(REPO).unwrap_or_default());
        let info = ok(
            RepoProbe::on_path().resolve(&repo),
            "resolving through on_path",
        );
        assert_eq!(info.map(|info| info.root), Some(repo));
        return;
    }

    let sandbox = Sandbox::new();
    let repo = sandbox.repository("traced-child");
    let marker = repo.join("trace-written-by-the-observer");
    let output = ok(
        reexec_in_private_roots(&sandbox.path().join("child-roots"))
            .args([
                "--exact",
                "on_path_resolves_without_writing_an_inherited_trace",
                "--nocapture",
            ])
            .env("GIT_TRACE", &marker)
            .env(CHILD, "1")
            .env(REPO, &repo)
            .output(),
        "re-executing the test binary",
    );
    assert!(
        output.status.success(),
        "the child failed: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the child ran the test"
    );
    assert!(
        !marker.exists(),
        "on_path wrote a trace file into the repository"
    );
}

/// Slice-4 review F-9: the production resolver runs git with the read-only allowlist, so an
/// inherited `GIT_TRACE` cannot make a resolution write a trace file into the observed repository.
/// The control: the same parent environment passed through unfiltered does write it.
#[test]
fn an_inherited_git_trace_never_makes_a_resolution_write_into_the_repository() {
    use std::ffi::OsString;

    let sandbox = Sandbox::new();
    let repo = sandbox.repository("traced");
    let marker = repo.join("trace-written-by-the-observer");
    let parent: Vec<(OsString, OsString)> = vec![
        (
            OsString::from("PATH"),
            std::env::var_os("PATH").unwrap_or_default(),
        ),
        (
            OsString::from("HOME"),
            sandbox.path().as_os_str().to_owned(),
        ),
        (OsString::from("GIT_TRACE"), marker.as_os_str().to_owned()),
        (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
    ];

    let info = ok(
        RepoProbe::guarded(parent.clone()).resolve(&repo),
        "resolving with the guarded environment",
    );
    assert_eq!(info.map(|info| info.root), Some(repo.clone()));
    assert!(!marker.exists(), "the guarded resolver wrote a trace file");

    let _ = RepoProbe::with_env(parent).resolve(&repo);
    assert!(
        marker.exists(),
        "control: an unfiltered environment does write the trace file"
    );
}
