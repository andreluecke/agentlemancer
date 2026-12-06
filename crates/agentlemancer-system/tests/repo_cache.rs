//! D7's repository cache against real temporary git repositories: answers and terminal
//! refusals are reused inside the TTL and cleared by every invalidation, retriable failures are
//! never cached.
//!
//! Every git child — the fixture's and the probe's — runs with a cleared environment bound to the
//! sandbox, so nothing the test process carries (a global config that signs commits, a
//! `GIT_TRACE`) reaches it.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;

use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_system::repo_cache::RepoCache;
use agentlemancer_system::repo_probe::{RepoProbe, RepoProbeError};
use tempfile::TempDir;

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// A temp directory every repository of one test lives under, with git taught to ignore the
/// machine it runs on.
struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: ok(TempDir::new(), "creating a temp dir"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The whole environment of every git child: `path` to find git, and `HOME`, every `XDG_*`
    /// root and `PI_CODING_AGENT_DIR` bound to the sandbox, with the system and global git
    /// config neutralised.
    fn env(&self, path: OsString) -> Vec<(OsString, OsString)> {
        let home = self.path();
        let mut env = vec![
            (OsString::from("PATH"), path),
            (OsString::from("HOME"), home.as_os_str().to_owned()),
            (
                OsString::from("GIT_CONFIG_GLOBAL"),
                home.join("absent-gitconfig").into_os_string(),
            ),
            (
                OsString::from("GIT_CONFIG_SYSTEM"),
                home.join("absent-gitconfig").into_os_string(),
            ),
            (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
            (OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0")),
        ];
        for (name, dir) in [
            ("XDG_CONFIG_HOME", "xdg-config"),
            ("XDG_DATA_HOME", "xdg-data"),
            ("XDG_STATE_HOME", "xdg-state"),
            ("XDG_CACHE_HOME", "xdg-cache"),
            ("XDG_RUNTIME_DIR", "xdg-runtime"),
            ("PI_CODING_AGENT_DIR", "pi-agent"),
        ] {
            env.push((OsString::from(name), home.join(dir).into_os_string()));
        }
        env
    }

    /// The test process's own `PATH`, the one place git is looked up from.
    fn host_path() -> OsString {
        std::env::var_os("PATH").unwrap_or_default()
    }

    /// A resolver confined to this sandbox.
    fn probe(&self) -> RepoProbe {
        RepoProbe::with_env(self.env(Self::host_path()))
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let output = ok(
            Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .envs(self.env(Self::host_path()))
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

    /// A repository with one empty commit, so a worktree can branch off it.
    fn repository(&self, name: &str) -> PathBuf {
        let root = self.path().join(name);
        ok(
            std::fs::create_dir(&root),
            "creating a repository directory",
        );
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
        self.git(&root, &["commit", "--quiet", "--allow-empty", "-m", "root"]);
        root
    }

    /// A linked worktree whose main tree is gone: the folder is real and still carries its
    /// `.git` link file, and git refuses it — the terminal refusal that motivated caching
    /// refusals (`RepoProbeError::WorktreeLinkBroken`).
    fn broken_worktree(&self, name: &str) -> PathBuf {
        let main = self.repository(&format!("{name}-main"));
        let worktree = self.path().join(name);
        let printable = worktree.display().to_string();
        self.git(
            &main,
            &["worktree", "add", "--quiet", "-b", name, &printable],
        );
        ok(std::fs::remove_dir_all(&main), "deleting the main tree");
        worktree
    }

    /// Turns a broken worktree into a repository of its own, so a fresh probe answers.
    fn repair(&self, worktree: &Path) {
        ok(
            std::fs::remove_file(worktree.join(".git")),
            "removing the dead link file",
        );
        self.git(worktree, &["init", "--quiet"]);
    }
}

fn folders(paths: &[&Path]) -> BTreeSet<PathBuf> {
    paths.iter().map(|path| (*path).to_path_buf()).collect()
}

fn link_broken(
    answer: &Result<Option<agentlemancer_system::repo_probe::RepoInfo>, RepoProbeError>,
) -> bool {
    matches!(answer, Err(RepoProbeError::WorktreeLinkBroken { .. }))
}

#[test]
fn a_success_is_reused_inside_ten_seconds_and_reprobed_at_the_boundary() {
    let sandbox = Sandbox::new();
    let root = sandbox.repository("repo");
    let mut cache = RepoCache::new(sandbox.probe());
    cache.observe_folders(&folders(&[&root]));
    assert!(cache.resolve(&root, ElapsedMillis::new(0)).is_ok());
    ok(std::fs::remove_dir_all(&root), "removing the repository");
    assert!(
        cache.resolve(&root, ElapsedMillis::new(9_999)).is_ok(),
        "the successful answer is reused"
    );
    assert!(matches!(
        cache.resolve(&root, ElapsedMillis::new(10_000)),
        Err(RepoProbeError::FolderGone { .. })
    ));
}

#[test]
fn a_terminal_refusal_is_reused_inside_ten_seconds_and_reprobed_at_the_boundary() {
    let sandbox = Sandbox::new();
    let worktree = sandbox.broken_worktree("fix");
    let mut cache = RepoCache::new(sandbox.probe());
    cache.observe_folders(&folders(&[&worktree]));
    assert!(link_broken(
        &cache.resolve(&worktree, ElapsedMillis::new(0))
    ));
    sandbox.repair(&worktree);
    assert!(
        link_broken(&cache.resolve(&worktree, ElapsedMillis::new(9_999))),
        "git already answered; the refusal is reused inside the TTL"
    );
    assert!(
        cache.resolve(&worktree, ElapsedMillis::new(10_000)).is_ok(),
        "the refusal is reprobed at the boundary"
    );
}

#[test]
fn a_retriable_failure_is_never_cached_even_inside_the_ttl() {
    let sandbox = Sandbox::new();
    let root = sandbox.repository("repo");
    // The probe looks git up on a PATH holding only this directory, empty until git is linked in.
    let bin = sandbox.path().join("bin");
    ok(std::fs::create_dir(&bin), "creating the bin directory");
    let mut cache = RepoCache::new(RepoProbe::with_env(
        sandbox.env(bin.clone().into_os_string()),
    ));
    cache.observe_folders(&folders(&[&root]));
    assert!(matches!(
        cache.resolve(&root, ElapsedMillis::new(0)),
        Err(RepoProbeError::Unavailable { .. })
    ));
    let host_git = std::env::split_paths(&Sandbox::host_path())
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("a git on PATH"));
    ok(
        std::os::unix::fs::symlink(host_git, bin.join("git")),
        "linking git into place",
    );
    assert!(
        cache.resolve(&root, ElapsedMillis::new(1)).is_ok(),
        "a retriable failure is retried immediately"
    );
}

#[test]
fn a_folder_set_change_clears_every_cached_answer_and_refusal() {
    let sandbox = Sandbox::new();
    let answered = sandbox.repository("answered");
    let refused = sandbox.broken_worktree("refused");
    let mut cache = RepoCache::new(sandbox.probe());
    cache.observe_folders(&folders(&[&answered, &refused]));
    assert!(cache.resolve(&answered, ElapsedMillis::new(0)).is_ok());
    assert!(link_broken(&cache.resolve(&refused, ElapsedMillis::new(0))));
    ok(
        std::fs::remove_dir_all(&answered),
        "removing the answered repository",
    );
    sandbox.repair(&refused);
    let third = sandbox.path().join("third");
    cache.observe_folders(&folders(&[&answered, &refused, &third]));
    assert!(
        cache.resolve(&answered, ElapsedMillis::new(1)).is_err(),
        "the cached answer is cleared"
    );
    assert!(
        cache.resolve(&refused, ElapsedMillis::new(1)).is_ok(),
        "the cached refusal is cleared too"
    );
}

#[test]
fn every_worktree_remove_attempt_clears_every_cached_answer_and_refusal() {
    let sandbox = Sandbox::new();
    let answered = sandbox.repository("answered");
    let refused = sandbox.broken_worktree("refused");
    let mut cache = RepoCache::new(sandbox.probe());
    let invalidator = cache.invalidator();
    cache.observe_folders(&folders(&[&answered, &refused]));
    assert!(cache.resolve(&answered, ElapsedMillis::new(0)).is_ok());
    assert!(link_broken(&cache.resolve(&refused, ElapsedMillis::new(0))));
    ok(
        std::fs::remove_dir_all(&answered),
        "removing the answered repository",
    );
    sandbox.repair(&refused);
    invalidator.invalidate_after_worktree_remove_attempt();
    assert!(
        cache.resolve(&answered, ElapsedMillis::new(1)).is_err(),
        "the cached answer is cleared"
    );
    assert!(
        cache.resolve(&refused, ElapsedMillis::new(1)).is_ok(),
        "the cached refusal is cleared too"
    );
}

#[test]
fn detached_head_safety_facts_stay_outside_the_cache() {
    let sandbox = Sandbox::new();
    let root = sandbox.repository("repo");
    let probe = sandbox.probe();
    let before = ok(probe.detached_head_facts(&root), "initial safety probe");
    assert_eq!(before.unreferenced_commits, 0);
    sandbox.git(&root, &["checkout", "--quiet", "--detach"]);
    sandbox.git(
        &root,
        &["commit", "--quiet", "--allow-empty", "-m", "detached"],
    );
    let after = ok(probe.detached_head_facts(&root), "changed safety probe");
    assert_eq!(
        after.unreferenced_commits, 1,
        "the second call reaches changed HEAD rather than a cached answer"
    );
}
