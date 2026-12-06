//! Arc 21 slice 1, #6 (W6.1, W6.2; `ADR-0056`):
//! the native-eligibility proof the prune backend is accepted on. `P` previews the registrations
//! its own survey finds eligible — listed `prunable`, not `locked`, folder known gone — and then
//! runs `git worktree prune --expire now --verbose`, which prunes by git's own rule. These checks run
//! the real `git` against real repositories and pin the agreement `ADR-0056` rests on:
//!
//! - git prunes exactly the entries `git worktree list --porcelain` marks `prunable` — never a
//!   locked one, never a listed entry whose folder holds a checkout — and touches no folder and no
//!   branch;
//! - a `prunable` entry is **not** proof of a gone folder: an empty folder at a gone worktree's
//!   path, and a present checkout whose admin `gitdir` file is gone, are both `prunable` and both
//!   pruned by git. That is why the survey's eligibility needs the folder known gone and refuses the
//!   whole prune while any `prunable` entry is not (ADR-0056) — a repository-wide prune cannot
//!   leave one out.
//!
//! No agentlemancer API is called: the adapter (`agentlemancer_system::worktree_prune`) is the
//! slice's to build, and its own cases are its inline tests. Hermetic: every repository is a temp
//! dir of this test, git runs with no global or system config.

use std::fmt::Debug;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what} must succeed, got Err({error:?})"),
    }
}

/// A temp dir and git with a private, rebuilt environment: nothing of the parent's (HOME, the XDG
/// roots, `PI_CODING_AGENT_DIR`, any `GIT_*` variable, ambient configuration) reaches git.
struct Sandbox {
    dir: TempDir,
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let dir = ok(TempDir::new(), "creating a temp dir");
        let root = ok(dir.path().canonicalize(), "canonicalizing the temp dir");
        Self { dir, root }
    }

    /// The one private home every root of the child points into (outside the repositories).
    fn home(&self) -> PathBuf {
        let home = self.dir.path().join("private-home");
        ok(std::fs::create_dir_all(&home), "creating the private home");
        home
    }

    fn run(&self, cwd: &Path, args: &[&str]) -> Output {
        let home = self.home();
        let absent = self.dir.path().join("absent-gitconfig");
        let path = std::env::var_os("PATH").unwrap_or_default();
        ok(
            Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env_clear()
                .env("PATH", path)
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", home.join("config"))
                .env("XDG_DATA_HOME", home.join("data"))
                .env("XDG_CACHE_HOME", home.join("cache"))
                .env("XDG_STATE_HOME", home.join("state"))
                .env("PI_CODING_AGENT_DIR", home.join("omp"))
                .env("GIT_CONFIG_GLOBAL", &absent)
                .env("GIT_CONFIG_SYSTEM", &absent)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env("LC_ALL", "C")
                .output(),
            "running git",
        )
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.run(cwd, args);
        assert!(
            output.status.success(),
            "`git {args:?}` in {} failed: {}",
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// The repository `repo` on `main` with one commit.
    fn repository(&self) -> PathBuf {
        let repo = self.root.join("repo");
        ok(std::fs::create_dir_all(&repo), "creating the repository");
        self.git(&repo, &["init", "--quiet", "--initial-branch=main"]);
        self.git(&repo, &["config", "user.name", "agentlemancer tests"]);
        self.git(
            &repo,
            &["config", "user.email", "tests@agentlemancer.invalid"],
        );
        ok(std::fs::write(repo.join("base.txt"), "base\n"), "writing");
        self.git(&repo, &["add", "base.txt"]);
        self.git(&repo, &["commit", "--quiet", "-m", "base"]);
        repo
    }

    /// The linked worktree `repo-<name>` on a new branch `<name>`.
    fn worktree(&self, repo: &Path, name: &str) -> PathBuf {
        let path = self.root.join(format!("repo-{name}"));
        let shown = path.to_string_lossy().into_owned();
        self.git(repo, &["worktree", "add", "--quiet", "-b", name, &shown]);
        path
    }
}

/// One `git worktree list --porcelain` entry: its path and whether git marked it `locked` and
/// `prunable` (the listing the survey reads).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    path: PathBuf,
    locked: bool,
    prunable: bool,
}

fn listing(sandbox: &Sandbox, repo: &Path) -> Vec<Entry> {
    let text = sandbox.git(repo, &["worktree", "list", "--porcelain", "-z"]);
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    for field in text.split('\0') {
        if field.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        if let Some(path) = field.strip_prefix("worktree ") {
            current = Some(Entry {
                path: PathBuf::from(path),
                locked: false,
                prunable: false,
            });
        } else if let Some(entry) = current.as_mut() {
            if field == "locked" || field.starts_with("locked ") {
                entry.locked = true;
            }
            if field == "prunable" || field.starts_with("prunable ") {
                entry.prunable = true;
            }
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries.sort();
    entries
}

fn refs(sandbox: &Sandbox, repo: &Path) -> String {
    sandbox.git(
        repo,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads",
        ],
    )
}

fn prune(sandbox: &Sandbox, repo: &Path) -> Output {
    sandbox.run(repo, &["worktree", "prune", "--expire", "now", "--verbose"])
}

#[test]
fn w6_1_native_prune_removes_exactly_the_prunable_entries_and_no_folder_or_branch() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let gone_a = sandbox.worktree(&repo, "gone-a");
    let gone_b = sandbox.worktree(&repo, "gone-b");
    let locked = sandbox.worktree(&repo, "locked");
    let present = sandbox.worktree(&repo, "present");
    let shown = locked.to_string_lossy().into_owned();
    sandbox.git(&repo, &["worktree", "lock", "--reason", "keep", &shown]);
    for folder in [&gone_a, &gone_b, &locked] {
        ok(
            std::fs::remove_dir_all(folder),
            "removing a worktree's folder outside git",
        );
    }
    ok(
        std::fs::write(present.join("work.txt"), "uncommitted\n"),
        "dirtying the present worktree",
    );

    // Repeated reads of the listing change nothing: observation never prunes.
    let before = listing(&sandbox, &repo);
    assert_eq!(listing(&sandbox, &repo), before);
    let prunable: Vec<&PathBuf> = before
        .iter()
        .filter(|entry| entry.prunable)
        .map(|entry| &entry.path)
        .collect();
    assert_eq!(
        prunable,
        vec![&gone_a, &gone_b],
        "the listing's prunable set"
    );
    let locked_entry = before.iter().find(|entry| entry.path == locked);
    assert!(
        locked_entry.is_some_and(|entry| entry.locked && !entry.prunable),
        "a locked gone worktree is listed locked, never prunable: {before:?}"
    );
    let branches = refs(&sandbox, &repo);

    let output = prune(&sandbox, &repo);
    assert!(output.status.success(), "{output:?}");
    let after = listing(&sandbox, &repo);
    let removed: Vec<PathBuf> = before
        .iter()
        .filter(|entry| !after.iter().any(|kept| kept.path == entry.path))
        .map(|entry| entry.path.clone())
        .collect();
    assert_eq!(
        removed,
        vec![gone_a, gone_b],
        "git pruned exactly the prunable set"
    );
    assert!(
        after
            .iter()
            .any(|entry| entry.path == locked && entry.locked)
    );
    assert!(after.iter().any(|entry| entry.path == present));
    assert_eq!(refs(&sandbox, &repo), branches, "no branch is touched");
    assert_eq!(
        ok(std::fs::read_to_string(present.join("work.txt")), "reading"),
        "uncommitted\n",
        "no folder is touched"
    );
    assert!(!locked.exists(), "nothing is created either");

    // A second prune with nothing stale writes nothing.
    let output = prune(&sandbox, &repo);
    assert!(output.status.success());
    assert_eq!(listing(&sandbox, &repo), after);
}

/// What `git worktree prune --dry-run --expire now --verbose` wrote, per stream. Measured (git
/// 2.47): the registration lines are on **stderr**, stdout is empty; agentlemancer counts stderr's
/// non-empty lines and refuses a non-empty stdout as an unknown output form (ADR-0056).
fn dry_run_streams(sandbox: &Sandbox, repo: &Path) -> (Vec<u8>, Vec<u8>) {
    let output = sandbox.run(
        repo,
        &[
            "worktree",
            "prune",
            "--dry-run",
            "--expire",
            "now",
            "--verbose",
        ],
    );
    assert!(output.status.success(), "{output:?}");
    (output.stdout, output.stderr)
}

/// The count agentlemancer compares: stderr's non-empty lines, with stdout asserted empty so a
/// future git that moves the lines to stdout fails here rather than counting zero.
fn dry_run_lines(sandbox: &Sandbox, repo: &Path) -> usize {
    let (stdout, stderr) = dry_run_streams(sandbox, repo);
    assert!(
        stdout.is_empty(),
        "git wrote on stdout: {}",
        String::from_utf8_lossy(&stdout)
    );
    String::from_utf8_lossy(&stderr)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .count()
}

#[test]
fn w6_1_git_writes_the_verbose_registration_lines_on_stderr_and_nothing_on_stdout() {
    // The adapter's counting contract (ADR-0056): a dry run and the real prune both write
    // one `Removing worktrees/<id>: <reason>` line per registration on stderr and leave stdout
    // empty. A contract that counted stdout would read 0 here and refuse every valid prune.
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let gone = sandbox.worktree(&repo, "gone");
    ok(std::fs::remove_dir_all(&gone), "removing the folder");
    let (stdout, stderr) = dry_run_streams(&sandbox, &repo);
    assert!(
        stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&stdout)
    );
    let text = String::from_utf8_lossy(&stderr).into_owned();
    assert_eq!(text.lines().count(), 1, "{text:?}");
    assert!(text.starts_with("Removing worktrees/"), "{text:?}");
    assert_eq!(
        listing(&sandbox, &repo).len(),
        2,
        "a dry run writes nothing"
    );
    let real = prune(&sandbox, &repo);
    assert!(real.status.success(), "{real:?}");
    assert!(
        real.stdout.is_empty(),
        "stdout: {}",
        String::from_utf8_lossy(&real.stdout)
    );
    assert_eq!(String::from_utf8_lossy(&real.stderr).lines().count(), 1);
}

#[test]
fn w6_1_the_sandbox_hands_git_no_configuration_from_outside_it() {
    // Hermeticity of this file: every config origin git reads lies inside the sandbox's temp dir.
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let origins = sandbox.git(&repo, &["config", "--list", "--show-origin"]);
    let inside = sandbox.root.to_string_lossy().into_owned();
    for line in origins.lines() {
        let origin = line.split('\t').next().unwrap_or_default();
        assert!(
            origin.starts_with("file:.git/")
                || (origin.starts_with("file:") && origin.contains(&inside)),
            "a configuration origin outside the sandbox: {line}"
        );
    }
}

#[test]
fn w6_2_an_empty_folder_at_a_gone_worktrees_path_is_prunable_and_git_prunes_it() {
    // The shape the survey must refuse rather than preview: git marks it `prunable` and prunes it,
    // though a folder is at the path. A repository-wide prune cannot leave it out, so a prunable
    // entry whose folder is not known gone refuses the whole prune (ADR-0056).
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let emptied = sandbox.worktree(&repo, "emptied");
    ok(std::fs::remove_dir_all(&emptied), "removing the folder");
    ok(
        std::fs::create_dir(&emptied),
        "an empty folder at the same path",
    );
    let before = listing(&sandbox, &repo);
    assert!(
        before
            .iter()
            .any(|entry| entry.path == emptied && entry.prunable),
        "listed prunable with a folder at its path: {before:?}"
    );
    assert_eq!(dry_run_lines(&sandbox, &repo), 1, "git would prune it");
    let output = prune(&sandbox, &repo);
    assert!(output.status.success(), "{output:?}");
    assert!(
        !listing(&sandbox, &repo)
            .iter()
            .any(|entry| entry.path == emptied)
    );
    assert!(emptied.is_dir(), "the folder itself stays");
}

#[test]
fn w6_2_git_prunes_a_registration_its_listing_does_not_show_so_the_dry_run_count_must_agree() {
    // Measured (git 2.47): a present checkout whose admin `gitdir` file is gone is **not listed**
    // by `git worktree list`, yet `git worktree prune` removes its admin entry, leaving the
    // checkout's `.git` pointing nowhere. No listing-based preview can show it, so native
    // eligibility is proved by git's own dry run: one line per registration it would prune, and the
    // count must equal the preview's (ADR-0056). Here the listing shows one prunable entry
    // and the dry run two: the prune is refused.
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let gone = sandbox.worktree(&repo, "gone");
    let orphan = sandbox.worktree(&repo, "orphan");
    ok(std::fs::remove_dir_all(&gone), "removing a folder");
    let admin = PathBuf::from(
        sandbox
            .git(&orphan, &["rev-parse", "--absolute-git-dir"])
            .trim(),
    );
    ok(
        std::fs::remove_file(admin.join("gitdir")),
        "removing the gitdir file",
    );
    ok(
        std::fs::write(orphan.join("mine.txt"), "mine\n"),
        "work in it",
    );

    let before = listing(&sandbox, &repo);
    let prunable = before.iter().filter(|entry| entry.prunable).count();
    assert_eq!(
        prunable, 1,
        "only the gone one is listed prunable: {before:?}"
    );
    assert!(
        !before.iter().any(|entry| entry.path == orphan),
        "the orphan is not listed at all: {before:?}"
    );
    assert_eq!(
        dry_run_lines(&sandbox, &repo),
        2,
        "git's own eligibility holds one registration more than the listing shows"
    );
    // What the refusal protects: the real prune takes the orphan's admin entry too.
    let output = prune(&sandbox, &repo);
    assert!(output.status.success(), "{output:?}");
    assert!(!admin.exists(), "git removed the unlisted registration");
    assert!(orphan.is_dir());
    assert_eq!(
        ok(std::fs::read_to_string(orphan.join("mine.txt")), "reading"),
        "mine\n"
    );
}

#[test]
fn w6_2_a_gone_folder_restored_before_the_prune_is_no_longer_prunable() {
    // The reappearance case: the preview saw it gone; the folder came back (moved away and back,
    // a valid checkout) before Yes. git no longer marks it prunable and keeps it — the re-survey at
    // Yes sees the set changed and writes nothing (ADR-0056).
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let away = sandbox.worktree(&repo, "away");
    let parked = sandbox.root.join("parked");
    ok(std::fs::rename(&away, &parked), "moving the folder away");
    assert!(
        listing(&sandbox, &repo)
            .iter()
            .any(|entry| entry.path == away && entry.prunable)
    );
    ok(std::fs::rename(&parked, &away), "moving it back");
    let back = listing(&sandbox, &repo);
    assert!(
        back.iter()
            .any(|entry| entry.path == away && !entry.prunable),
        "{back:?}"
    );
    let output = prune(&sandbox, &repo);
    assert!(output.status.success());
    assert_eq!(listing(&sandbox, &repo), back, "nothing pruned");
}

#[test]
fn w6_2_git_reads_a_folder_it_cannot_search_as_prunable_where_the_survey_reads_unknown() {
    // Measured (git 2.47, uid ≠ 0): a worktree under a folder this user cannot search is listed
    // `prunable` ("gitdir file points to non-existent location") and the dry run would prune it,
    // while `stat` fails with a permission error — which the survey reads as unknown (ADR-0032
    // "folder exists"), never gone. So it is not eligible and refuses the prune (ADR-0056).
    // Nothing to observe when running as root (the bits do not bind).
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let outer = sandbox.root.join("outer");
    ok(std::fs::create_dir(&outer), "creating the outer folder");
    let inner = outer.join("hidden");
    let shown = inner.to_string_lossy().into_owned();
    sandbox.git(
        &repo,
        &["worktree", "add", "--quiet", "-b", "hidden", &shown],
    );
    ok(
        std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o000)),
        "closing the outer folder",
    );
    let unreadable = std::fs::metadata(&inner);
    let observed = unreadable.as_ref().err().map(|error| {
        (
            listing(&sandbox, &repo),
            dry_run_lines(&sandbox, &repo),
            error.kind(),
        )
    });
    ok(
        std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o755)),
        "reopening the outer folder",
    );
    if let Some((entries, would_prune, kind)) = observed {
        assert_eq!(
            kind,
            std::io::ErrorKind::PermissionDenied,
            "an error, not not-found"
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.path == inner && entry.prunable),
            "{entries:?}"
        );
        assert_eq!(would_prune, 1, "git would prune it");
    }
    assert!(inner.is_dir(), "nothing was pruned or removed by looking");
}

#[test]
fn w6_1_the_default_listing_matches_the_porcelain_flags_the_probe_reads() {
    // The probe reads `--porcelain` (ADR-0032); this pins the two flags' spelling for a locked
    // gone entry and a gone one with git 2.4x: `locked <reason>` and `prunable <reason>`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repository();
    let gone = sandbox.worktree(&repo, "gone");
    let held = sandbox.worktree(&repo, "held");
    let shown = held.to_string_lossy().into_owned();
    sandbox.git(&repo, &["worktree", "lock", &shown]);
    ok(std::fs::remove_dir_all(&gone), "removing");
    ok(std::fs::remove_dir_all(&held), "removing");
    let text = sandbox.git(&repo, &["worktree", "list", "--porcelain"]);
    let block = |path: &Path| -> String {
        text.split("\n\n")
            .find(|block| block.starts_with(&format!("worktree {}", path.display())))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(
        block(&gone)
            .lines()
            .any(|line| line.starts_with("prunable"))
    );
    assert!(block(&held).lines().any(|line| line.starts_with("locked")));
    assert!(
        !block(&held)
            .lines()
            .any(|line| line.starts_with("prunable"))
    );
}
