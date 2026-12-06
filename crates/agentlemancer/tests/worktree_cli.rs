//! `gentle worktree add <name> [--new] [--from <ref>]` and `gentle summon <harness> <folder> [--tab]`
//! through the real binary (Arc 19 slice 1, `ADR-0042`).
//!
//! Each test names the acceptance item and the ruling it pins. Every repository is real git in
//! this test's own
//! temp dir; every `gentle` child runs with a cleared environment whose roots (`HOME`, the XDG dirs,
//! the data and config dirs, `PI_CODING_AGENT_DIR`) live there too, with a `PATH` holding only a
//! recording `git`, and with hostile `GIT_*` variables that must never redirect a call. No test
//! reaches the operator's repositories, HOME or a `WezTerm`.

#![cfg(unix)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

/// git's null object id, the first argument `post-checkout` gets from `git worktree add`.
const NULL_OID: &str = "0000000000000000000000000000000000000000";

/// One sandbox: a temp root with `bin/git` (the real git, for the fixture), `gentle-bin/git` (a
/// recording wrapper, the only program on the `PATH` `gentle` sees), and the private roots. The data
/// dir (`<root>/data`) is named in every `gentle` child's environment but never created: neither verb
/// may create it (`ADR-0042`).
struct Sandbox {
    dir: TempDir,
    real_git: PathBuf,
}

/// One `gentle` run.
#[derive(Debug)]
struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn assert_code(&self, code: i32, what: &str) {
        assert_eq!(
            self.code,
            Some(code),
            "{what} must exit {code}: stdout {:?}, stderr {:?}",
            self.stdout,
            self.stderr
        );
    }

    fn assert_stderr_has(&self, needle: &str, what: &str) {
        assert!(
            self.stderr.contains(needle),
            "{what}: stderr must say {needle:?}: stderr {:?}, stdout {:?}",
            self.stderr,
            self.stdout
        );
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        panic!("{} must be creatable: {error}", parent.display());
    }
    if let Err(error) = std::fs::write(path, contents) {
        panic!("{} must be writable: {error}", path.display());
    }
}

/// Writes an executable (creating its folder) through `agentlemancer_testkit`'s one writer: this
/// test process never holds it open for writing, so a sibling test's fork cannot fail its exec
/// with `ETXTBSY`.
fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        panic!("{} must be creatable: {error}", parent.display());
    }
    if let Err(error) = agentlemancer_testkit::write_executable(path, body) {
        panic!("{error}");
    }
}

impl Sandbox {
    fn new() -> Self {
        let dir = match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable: {error}"),
        };
        for sub in ["config", "bin", "gentle-bin", "home"] {
            if let Err(error) = std::fs::create_dir_all(dir.path().join(sub)) {
                panic!("the sandbox must be creatable: {error}");
            }
        }
        let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("the test host must provide git"));
        let sandbox = Self { dir, real_git };
        let root = sandbox.root();
        if let Err(error) = std::os::unix::fs::symlink(&sandbox.real_git, root.join("bin/git")) {
            panic!("the fixture PATH must link git: {error}");
        }
        sandbox.git_wrapper("");
        sandbox
    }

    /// (Re)writes `gentle-bin/git`, the only git on every `gentle` child's `PATH`: it records `"$*"`,
    /// runs `prelude` (`/bin/sh`, which may answer and `exit` as a stand-in), then execs the
    /// real git.
    fn git_wrapper(&self, prelude: &str) {
        let root = self.root();
        let wrapper = root.join("gentle-bin/git");
        write_executable(
            &wrapper,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{prelude}\nexec '{}' \"$@\"\n",
                text(&root.join("git-calls.log")),
                text(&self.real_git)
            ),
        );
    }

    fn root(&self) -> PathBuf {
        match std::fs::canonicalize(self.dir.path()) {
            Ok(root) => root,
            Err(error) => panic!("the sandbox must canonicalize: {error}"),
        }
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    fn write_config(&self, toml: &str) {
        write(&self.root().join("config/config.toml"), toml);
    }

    /// The data dir every `gentle` child is given, which no test creates.
    fn data_dir(&self) -> PathBuf {
        self.root().join("data")
    }

    /// Neither verb writes to the data dir, on any path.
    fn assert_no_data_dir(&self, what: &str) {
        let data = self.data_dir();
        assert!(
            !data.exists(),
            "{what}: the data dir {} must not be created",
            data.display()
        );
    }

    /// The fixture's own git: the real binary, a cleared environment bound to the sandbox.
    fn fixture_git(&self, cwd: &Path) -> Command {
        let root = self.root();
        let mut command = Command::new(&self.real_git);
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", root.join("bin"))
            .env("HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
            ]);
        command
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        match self.fixture_git(cwd).args(args).output() {
            Ok(output) if output.status.success() => {}
            other => panic!("git {args:?} must succeed in the fixture: {other:?}"),
        }
    }

    /// git's trimmed stdout, or `None` when it exited non-zero.
    fn git_answer(&self, cwd: &Path, args: &[&str]) -> Option<String> {
        match self.fixture_git(cwd).args(args).output() {
            Ok(output) if output.status.success() => Some(
                String::from_utf8_lossy(&output.stdout)
                    .trim_end_matches('\n')
                    .to_owned(),
            ),
            Ok(_) => None,
            Err(error) => panic!("git {args:?} must run: {error}"),
        }
    }

    fn git_out(&self, cwd: &Path, args: &[&str]) -> String {
        self.git_answer(cwd, args)
            .unwrap_or_else(|| panic!("git {args:?} must answer in {}", cwd.display()))
    }

    /// A repository with one commit on `main` at `<root>/<name>`, with a `src` subfolder.
    fn repo_named(&self, name: &str) -> PathBuf {
        let repo = self.root().join(name);
        if let Err(error) = std::fs::create_dir_all(repo.join("src")) {
            panic!("the repository folder must be creatable: {error}");
        }
        self.git(&repo, &["init", "-q"]);
        self.git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        repo
    }

    fn repo(&self) -> PathBuf {
        self.repo_named("repo")
    }

    /// Every local branch of `repo`, sorted.
    fn branches(&self, repo: &Path) -> Vec<String> {
        let listed = self.git_out(
            repo,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        );
        let mut branches: Vec<String> = listed.lines().map(str::to_owned).collect();
        branches.sort();
        branches
    }

    /// Every entry directly in the sandbox root.
    fn entries(&self) -> BTreeSet<PathBuf> {
        Self::entries_of(&self.root())
    }

    /// Every entry directly in `dir`, a folder of this sandbox.
    fn entries_of(dir: &Path) -> BTreeSet<PathBuf> {
        match std::fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| !path.ends_with("git-calls.log"))
                .collect(),
            Err(error) => panic!("{} must be listable: {error}", dir.display()),
        }
    }

    /// Every git invocation an `gentle` child made, one `"$*"` line each.
    fn git_calls(&self) -> Vec<String> {
        match std::fs::read_to_string(self.root().join("git-calls.log")) {
            Ok(log) => log.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the git call log must be readable: {error}"),
        }
    }

    /// `gentle` with this sandbox's environment and no `WezTerm` at all.
    fn gentle_command(&self, cwd: &Path) -> Command {
        let root = self.root();
        let nowhere = root.join("nowhere");
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", root.join("gentle-bin"))
            .env("HOME", self.home())
            .env("AGENTLEMANCER_DATA_DIR", self.data_dir())
            .env("AGENTLEMANCER_CONFIG_DIR", root.join("config"))
            .env("XDG_CONFIG_HOME", root.join("home/xdg-config"))
            .env("XDG_DATA_HOME", root.join("home/xdg-data"))
            .env("XDG_STATE_HOME", root.join("home/xdg-state"))
            .env("XDG_CACHE_HOME", root.join("home/xdg-cache"))
            .env("PI_CODING_AGENT_DIR", root.join("home/omp-agent"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            // Hostile: an inherited one of these would aim a git call at another repository.
            .env("GIT_DIR", nowhere.join("git-dir"))
            .env("GIT_WORK_TREE", nowhere.join("work-tree"))
            .env("GIT_INDEX_FILE", nowhere.join("index"))
            .env("GIT_COMMON_DIR", nowhere.join("common"));
        command
    }

    fn run(mut command: Command, args: &[&str]) -> Ran {
        match command.args(args).output() {
            Ok(output) => Ran {
                code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => panic!("the binary must run: {error}"),
        }
    }

    fn gentle_in(&self, cwd: &Path, args: &[&str]) -> Ran {
        Self::run(self.gentle_command(cwd), args)
    }

    /// A second repository at `<root>/up` with `main` and the extra branches, fetched into
    /// `repo` as `origin` once; `origin`'s URL then points nowhere, so a later fetch would fail.
    fn origin_with(&self, repo: &Path, branches: &[&str]) -> PathBuf {
        let up = self.repo_named("up");
        for branch in branches {
            self.git(&up, &["branch", branch]);
        }
        self.git(&up, &["commit", "-q", "--allow-empty", "-m", "two"]);
        self.git(repo, &["remote", "add", "origin", &text(&up)]);
        self.git(repo, &["fetch", "-q", "origin"]);
        self.git(
            repo,
            &[
                "remote",
                "set-url",
                "origin",
                &text(&self.root().join("unreachable/origin.git")),
            ],
        );
        up
    }

    fn hook(repo: &Path, body: &str) {
        let hook = repo.join(".git/hooks/post-checkout");
        write_executable(&hook, &format!("#!/bin/sh\n{body}\n"));
    }
}

fn default_target(sandbox: &Sandbox, slug: &str) -> PathBuf {
    sandbox.root().join(format!("repo-{slug}"))
}

#[test]
fn a1_an_existing_local_branch_is_checked_out_at_the_default_path_and_only_the_path_is_stdout() {
    // A1; L15 (an existing local branch wins), L16 (default `{parent}/{repo}-{slug}`), L23
    // (prints what it did); stdout is the path alone.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["branch", "b"]);

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);

    let target = default_target(&sandbox, "b");
    ran.assert_code(0, "add b");
    assert_eq!(ran.stdout, format!("{}\n", text(&target)), "{ran:?}");
    ran.assert_stderr_has("checked out the existing branch", "the case is named");
    assert_eq!(sandbox.git_out(&target, &["branch", "--show-current"]), "b");
    assert_eq!(
        sandbox.branches(&repo),
        ["b", "main"],
        "no branch was created"
    );
    sandbox.assert_no_data_dir("gentle worktree add b");
}

#[test]
fn a2_a_remote_tracking_branch_becomes_a_local_branch_tracking_it() {
    // A2; L15 (a remote-tracking branch from the last fetch is checked out).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.origin_with(&repo, &["b"]);
    assert_eq!(
        sandbox.branches(&repo),
        ["main"],
        "the fixture has no local b"
    );

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);

    let target = default_target(&sandbox, "b");
    ran.assert_code(0, "add b");
    assert_eq!(ran.stdout, format!("{}\n", text(&target)), "{ran:?}");
    ran.assert_stderr_has("tracking origin/b", "the case is named");
    assert_eq!(sandbox.git_out(&target, &["branch", "--show-current"]), "b");
    assert_eq!(
        sandbox.git_out(&repo, &["rev-parse", "--abbrev-ref", "b@{upstream}"]),
        "origin/b"
    );
    assert_eq!(
        sandbox.git_out(&repo, &["rev-parse", "b"]),
        sandbox.git_out(&repo, &["rev-parse", "origin/b"])
    );
}

#[test]
fn a3_a_new_name_branches_from_the_project_base_and_says_which() {
    // A3; L15 (otherwise a new branch from the project's base, ADR-0032) — the base, never the
    // invoking checkout's HEAD: the main checkout stands on `topic`, one commit past `main`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["checkout", "-q", "-b", "topic"]);
    sandbox.git(
        &repo,
        &["commit", "-q", "--allow-empty", "-m", "topic only"],
    );
    let base = sandbox.git_out(&repo, &["rev-parse", "main"]);
    let head = sandbox.git_out(&repo, &["rev-parse", "HEAD"]);
    assert_ne!(base, head, "the fixture separates the base from HEAD");

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);

    let target = default_target(&sandbox, "b");
    ran.assert_code(0, "add b");
    assert_eq!(ran.stdout, format!("{}\n", text(&target)), "{ran:?}");
    ran.assert_stderr_has("from the base main", "the base is named");
    ran.assert_stderr_has(&base[..7], "the base's sampled tip is named");
    assert_eq!(sandbox.git_out(&target, &["branch", "--show-current"]), "b");
    let created = sandbox.git_out(&repo, &["rev-parse", "b"]);
    assert_eq!(created, base, "b starts at the base");
    assert_ne!(created, head, "b never starts at the invoking HEAD");
    assert_eq!(
        sandbox.git_answer(&repo, &["rev-parse", "--abbrev-ref", "b@{upstream}"]),
        None,
        "a new branch tracks nothing"
    );
}

#[test]
fn a4_new_refuses_an_existing_local_or_remote_tracking_branch_and_writes_nothing() {
    // A4; L15 (`--new` refuses an existing branch).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["branch", "b"]);
    sandbox.origin_with(&repo, &["c"]);
    let entries = sandbox.entries();
    let branches = sandbox.branches(&repo);

    for name in ["b", "c"] {
        let ran = sandbox.gentle_in(&repo, &["worktree", "add", name, "--new"]);
        ran.assert_code(1, &format!("--new {name}"));
        ran.assert_stderr_has("already exists", &format!("--new {name}"));
        assert_eq!(sandbox.entries(), entries, "--new {name} created a folder");
        assert_eq!(
            sandbox.branches(&repo),
            branches,
            "--new {name} made a branch"
        );
    }
}

#[test]
fn a5_from_starts_the_new_branch_at_the_ref_and_an_invalid_ref_writes_nothing() {
    // A5; L15 (`--from <ref>` picks another start).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["commit", "-q", "--allow-empty", "-m", "two"]);

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b", "--from", "HEAD~1"]);
    ran.assert_code(0, "--from HEAD~1");
    ran.assert_stderr_has("from HEAD~1", "the start is named");
    assert_eq!(
        sandbox.git_out(&repo, &["rev-parse", "b"]),
        sandbox.git_out(&repo, &["rev-parse", "main~1"])
    );
    assert!(default_target(&sandbox, "b").is_dir());

    let entries = sandbox.entries();
    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "c", "--from", "no-such-ref"]);
    ran.assert_code(1, "--from no-such-ref");
    ran.assert_stderr_has("does not name a commit", "the bad ref is named");
    assert_eq!(
        sandbox.entries(),
        entries,
        "an invalid ref created a folder"
    );
    assert_eq!(sandbox.branches(&repo), ["b", "main"]);
}

#[test]
fn a6_the_template_places_and_slugs_the_worktree_under_home() {
    // A6; L13 (configurable), L16 (`{repo}`, `{slug}`, a leading `~/`; `fix/1234` → `fix-1234`).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.write_config("[worktrees]\npath = \"~/wt/{repo}/{slug}\"\n");

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "fix/1234"]);

    let target = sandbox.home().join("wt/repo/fix-1234");
    ran.assert_code(0, "add fix/1234");
    assert_eq!(ran.stdout, format!("{}\n", text(&target)), "{ran:?}");
    assert_eq!(
        sandbox.git_out(&target, &["branch", "--show-current"]),
        "fix/1234"
    );
}

#[test]
fn a6_a_template_without_slug_refuses_every_command_that_loads_the_config() {
    // A6; L16 (`{slug}` is mandatory; an invalid template refuses startup like a hide glob).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.write_config("[worktrees]\npath = \"{parent}/{repo}-wt\"\n");
    let entries = sandbox.entries();

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);
    ran.assert_code(1, "add under a template without {slug}");
    ran.assert_stderr_has("[worktrees] path", "the key is named");
    ran.assert_stderr_has("{slug}", "the missing placeholder is named");
    assert_eq!(sandbox.entries(), entries);
    assert_eq!(sandbox.branches(&repo), ["main"]);

    let ran = sandbox.gentle_in(&repo, &["project", "add", &text(&repo)]);
    ran.assert_code(1, "a command that loads the same config");
    ran.assert_stderr_has("[worktrees] path", "the config refuses everywhere");
}

#[test]
fn a6_an_empty_or_escaping_slug_and_an_empty_name_refuse_and_write_nothing() {
    // A6; L16 (a slug or expansion that could leave its folder is refused), L15 (empty input is
    // refused).
    let sandbox = Sandbox::new();
    // Two folders deep, so every folder an escape of up to two `..` from `{parent}` could reach
    // is this test's own (the ruling's R3: never a path outside the sandbox).
    let repo = sandbox.repo_named("outer/inner/repo");
    let inner = sandbox.root().join("outer/inner");
    let outer = sandbox.root().join("outer");
    let watched = [sandbox.root(), outer, inner];
    let before: Vec<BTreeSet<PathBuf>> =
        watched.iter().map(|dir| Sandbox::entries_of(dir)).collect();

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "+"]);
    ran.assert_code(1, "a name whose slug is empty");
    ran.assert_stderr_has("slugged", "the empty slug is the reason");

    for name in ["..", "../x", "a/../../x"] {
        let ran = sandbox.gentle_in(&repo, &["worktree", "add", name]);
        ran.assert_code(1, &format!("the escaping name {name:?}"));
        ran.assert_stderr_has("not a valid branch name", name);
    }

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", ""]);
    ran.assert_code(1, "an empty name");
    ran.assert_stderr_has("branch name is empty", "the empty name is the reason");

    let after: Vec<BTreeSet<PathBuf>> =
        watched.iter().map(|dir| Sandbox::entries_of(dir)).collect();
    assert_eq!(
        after, before,
        "a refusal created a folder in or above the project's parent"
    );
    assert_eq!(sandbox.branches(&repo), ["main"]);
}

#[test]
fn a7_an_existing_target_path_refuses_before_any_write_even_an_empty_folder() {
    // A7 (git itself would take an empty folder; the refusal is agentlemancer's).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let folder = default_target(&sandbox, "b");
    if let Err(error) = std::fs::create_dir(&folder) {
        panic!("the empty folder must be creatable: {error}");
    }
    write(&default_target(&sandbox, "c"), "a file\n");

    for name in ["b", "c"] {
        let ran = sandbox.gentle_in(&repo, &["worktree", "add", name]);
        ran.assert_code(1, &format!("add {name} onto an existing path"));
        ran.assert_stderr_has("already exists", name);
    }
    assert_eq!(sandbox.branches(&repo), ["main"], "no branch was created");
    match std::fs::read_dir(&folder) {
        Ok(mut entries) => assert!(entries.next().is_none(), "the empty folder stayed empty"),
        Err(error) => panic!("the folder must still be there: {error}"),
    }
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("worktree add")),
        "no write ran: {:?}",
        sandbox.git_calls()
    );
}

#[test]
fn a8_outside_a_repository_a_plain_folder_and_a_bare_hub_are_refused() {
    // A8 refusals: not inside a git repository, a plain folder, a bare hub.
    let sandbox = Sandbox::new();
    let notes = sandbox.root().join("notes");
    if let Err(error) = std::fs::create_dir_all(&notes) {
        panic!("the folder must be creatable: {error}");
    }
    sandbox.git(&sandbox.root(), &["init", "-q", "--bare", "hub.git"]);
    let entries = sandbox.entries();

    for (folder, reason) in [
        (sandbox.root(), "not in a git repository"),
        (notes, "not in a git repository"),
        (sandbox.root().join("hub.git"), "bare"),
    ] {
        let ran = sandbox.gentle_in(&folder, &["worktree", "add", "b"]);
        ran.assert_code(1, &format!("add in {}", folder.display()));
        ran.assert_stderr_has(reason, &text(&folder));
    }
    assert_eq!(sandbox.entries(), entries, "a refusal created a folder");
}

#[test]
fn a8_a_linked_worktree_and_a_subfolder_name_the_same_project() {
    // A8; L16 (`{parent}` and `{repo}` name the main checkout, from anywhere in the repository);
    // L15 (a new branch starts at the project's base, never at the invoking worktree's HEAD:
    // `fix` is one commit past `main` when `gentle` runs in it).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(
        &repo,
        &["worktree", "add", "-q", "-b", "fix", "../repo-fix"],
    );
    let linked = sandbox.root().join("repo-fix");
    sandbox.git(
        &linked,
        &["commit", "-q", "--allow-empty", "-m", "fix only"],
    );
    let base = sandbox.git_out(&repo, &["rev-parse", "main"]);
    let head = sandbox.git_out(&linked, &["rev-parse", "HEAD"]);
    assert_ne!(
        base, head,
        "the fixture separates the base from the linked HEAD"
    );

    let ran = sandbox.gentle_in(&linked, &["worktree", "add", "b"]);
    ran.assert_code(0, "add from the linked worktree");
    assert_eq!(
        ran.stdout,
        format!("{}\n", text(&default_target(&sandbox, "b"))),
        "{ran:?}"
    );
    ran.assert_stderr_has("from the base main", "the project's base is named");
    let created = sandbox.git_out(&repo, &["rev-parse", "b"]);
    assert_eq!(created, base, "b starts at the project's base");
    assert_ne!(
        created, head,
        "b never starts at the linked worktree's HEAD"
    );

    let ran = sandbox.gentle_in(&repo.join("src"), &["worktree", "add", "c"]);
    ran.assert_code(0, "add from a subfolder");
    assert_eq!(
        ran.stdout,
        format!("{}\n", text(&default_target(&sandbox, "c"))),
        "{ran:?}"
    );
}

#[test]
fn a9_the_repositorys_post_checkout_hook_runs_in_the_new_worktree() {
    // A9; L11 (setup is git's: the user's hooks are enabled for the write).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    Sandbox::hook(&repo, "printf '%s\\n' \"$1\" \"$3\" > ./.hook-ran");

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);

    ran.assert_code(0, "add b with a hook");
    let marker = default_target(&sandbox, "b").join(".hook-ran");
    match std::fs::read_to_string(&marker) {
        Ok(args) => assert_eq!(args, format!("{NULL_OID}\n1\n"), "{ran:?}"),
        Err(error) => panic!(
            "the hook must have written {}: {error}; {ran:?}",
            marker.display()
        ),
    }
}

#[test]
fn a9_a_failing_hook_is_reported_with_its_stderr_and_never_as_a_clean_success() {
    // A9; L11 (a hook's failure is reported honestly: what git did and what the hook said).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    Sandbox::hook(&repo, "printf 'hook says no\\n' >&2\nexit 7");

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);

    let target = default_target(&sandbox, "b");
    ran.assert_code(1, "a failing hook");
    ran.assert_stderr_has("hook says no", "the hook's own words");
    ran.assert_stderr_has("status 7", "git's exit");
    assert!(
        !ran.stderr.contains("in a new worktree at"),
        "a failed run must not read as a success: {ran:?}"
    );
    assert!(target.is_dir(), "git created the worktree before the hook");
    assert_eq!(
        ran.stdout,
        format!("{}\n", text(&target)),
        "the folder exists, so its path is printed: {ran:?}"
    );
}

#[test]
fn a9_a_failing_hook_under_a_symlinked_parent_still_recognises_the_registered_worktree() {
    // A9: git registers the canonical path; the read-back must match it.
    let (sandbox, real) = (Sandbox::new(), Sandbox::new());
    let repo = sandbox.repo();
    if let Err(error) = std::os::unix::fs::symlink(real.root(), sandbox.home().join("link")) {
        panic!("the template's symlinked parent must be creatable: {error}");
    }
    sandbox.write_config("[worktrees]\npath = \"~/link/{repo}-{slug}\"\n");
    Sandbox::hook(&repo, "exit 7");
    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);
    ran.assert_code(1, "a failing hook under a symlinked parent");
    assert!(!ran.stderr.contains("does not list it"), "{ran:?}");
    assert_eq!(
        ran.stdout,
        format!("{}\n", text(&sandbox.home().join("link/repo-b")))
    );
}

#[test]
fn a10_nothing_is_fetched_even_with_an_unreachable_remote_and_a_spied_one() {
    // A10; L15 and L5 (nothing is fetched).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let up = sandbox.origin_with(&repo, &[]);
    let spied = sandbox.root().join("spied");
    let spy = sandbox.root().join("spy.sh");
    write_executable(
        &spy,
        &format!("#!/bin/sh\n: > '{}'\nexit 1\n", text(&spied)),
    );
    sandbox.git(&repo, &["remote", "add", "spy", &text(&up)]);
    sandbox.git(&repo, &["config", "remote.spy.uploadpack", &text(&spy)]);
    sandbox.git(&repo, &["branch", "b"]);

    sandbox
        .gentle_in(&repo, &["worktree", "add", "b"])
        .assert_code(0, "A1 with an unreachable origin");
    sandbox
        .gentle_in(&repo, &["worktree", "add", "c"])
        .assert_code(0, "A3 with an unreachable origin");

    assert!(!spied.exists(), "a remote was contacted");
    for call in sandbox.git_calls() {
        let words: Vec<&str> = call.split_whitespace().collect();
        for forbidden in ["fetch", "pull", "push", "ls-remote", "remote"] {
            assert!(!words.contains(&forbidden), "{forbidden} was run: {call}");
        }
    }
}

#[test]
fn the_only_write_is_one_worktree_add_never_forced_and_a_refusal_runs_none() {
    // Negative space: `-f`/`--force` is never passed; ADR-0020's gate stays git's. L11:
    // one write, `git worktree add`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["branch", "b"]);

    sandbox
        .gentle_in(&repo, &["worktree", "add", "b", "--new"])
        .assert_code(1, "--new on an existing branch");
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("worktree add")),
        "a refusal ran the write: {:?}",
        sandbox.git_calls()
    );

    sandbox
        .gentle_in(&repo, &["worktree", "add", "c"])
        .assert_code(0, "add c");
    let writes: Vec<String> = sandbox
        .git_calls()
        .into_iter()
        .filter(|call| call.contains("worktree add"))
        .collect();
    assert_eq!(writes.len(), 1, "one write: {writes:?}");
    let words: Vec<&str> = writes[0].split_whitespace().collect();
    for forbidden in ["-f", "--force", "-B", "--detach", "--no-checkout"] {
        assert!(
            !words.contains(&forbidden),
            "{forbidden} in {:?}",
            writes[0]
        );
    }
    for call in sandbox.git_calls() {
        let words: Vec<&str> = call.split_whitespace().collect();
        let deletes = words
            .windows(2)
            .any(|pair| pair[0] == "branch" && ["-d", "-D", "--delete"].contains(&pair[1]));
        assert!(!deletes, "a branch deletion ran: {call}");
        assert!(!words.contains(&"merge"), "a merge ran: {call}");
    }
}

#[test]
fn a10_a_git_older_than_2_44_refuses_before_any_write_naming_its_version() {
    // A10; L15 ("nothing is fetched"), ADR-0032's version rule (`GIT_NO_LAZY_FETCH` needs git ≥
    // 2.44), W19; the ruling's R1. A stand-in answers `git version`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    sandbox.git(&repo, &["branch", "b"]);
    let entries = sandbox.entries();
    let answering = |version: &str| {
        format!(
            "for last; do :; done\nif [ \"$last\" = version ]; then echo 'git version {version}'; exit 0; fi"
        )
    };

    sandbox.git_wrapper(&answering("2.43.0"));
    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);
    ran.assert_code(1, "add on git 2.43");
    ran.assert_stderr_has("git 2.43", "the refusal names the version found");
    ran.assert_stderr_has("2.44", "the refusal names the version needed");
    ran.assert_stderr_has("nothing was created", "it says nothing was written");
    assert!(ran.stdout.is_empty(), "no path on stdout: {:?}", ran.stdout);
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("worktree add")),
        "an old git ran the write: {:?}",
        sandbox.git_calls()
    );
    assert_eq!(
        sandbox.entries(),
        entries,
        "an old git's refusal created a folder"
    );
    assert_eq!(sandbox.branches(&repo), ["b", "main"]);

    sandbox.git_wrapper(&answering("2.44.0"));
    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);
    ran.assert_code(0, "add on git 2.44, the boundary");
    assert!(
        default_target(&sandbox, "b").join(".git").exists(),
        "git 2.44 creates the worktree"
    );
    sandbox.assert_no_data_dir("add under a version stand-in");
}

#[test]
fn a9_a_refused_write_whose_branch_reread_fails_claims_nothing_about_the_branch() {
    // A9; L11 (what git did is reported honestly, never hidden), S6u; the
    // ruling's R2. A stand-in refuses `git worktree add` without creating anything and, from then
    // on, cannot read the refs, so whether the branch `c` (a new branch from the base) exists is
    // not observable: the output must claim neither.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let marker = sandbox.root().join("add-refused");
    sandbox.git_wrapper(&format!(
        "case \" $* \" in\n\
         *\" worktree add \"*) : > '{marker}'; echo 'fatal: the stand-in refuses this worktree' >&2; exit 128;;\n\
         *\" for-each-ref \"*) if [ -e '{marker}' ]; then echo 'fatal: the stand-in cannot read refs now' >&2; exit 128; fi;;\n\
         esac",
        marker = text(&marker)
    ));

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "c"]);
    assert!(
        marker.exists(),
        "the write must have been asked for: {ran:?}"
    );
    ran.assert_code(1, "a refused write");
    assert!(ran.stdout.is_empty(), "no path on stdout: {:?}", ran.stdout);
    ran.assert_stderr_has("is unknown", "whether the branch exists is unknown");
    ran.assert_stderr_has("could not read the branches", "the failed re-read is named");
    ran.assert_stderr_has("\"c\"", "the branch is named");
    ran.assert_stderr_has(
        "the stand-in refuses this worktree",
        "git's own words are shown",
    );
    for claim in ["is kept", "nothing else was created", "created the branch"] {
        assert!(
            !ran.stderr.contains(claim),
            "the output claims {claim:?}: {:?}",
            ran.stderr
        );
    }
    assert!(!default_target(&sandbox, "c").exists());
    assert_eq!(sandbox.branches(&repo), ["main"]);
    sandbox.assert_no_data_dir("a refused write");
}

#[test]
fn a11_summon_outside_wezterm_refuses_and_exits_non_zero() {
    // A11; L23 (`gentle summon` refuses outside WezTerm).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();

    let ran = sandbox.gentle_in(&repo, &["summon", "claude", &text(&repo)]);
    ran.assert_code(1, "summon with no $WEZTERM_PANE");
    ran.assert_stderr_has("WEZTERM_PANE", "the missing pane is the reason");
    ran.assert_stderr_has("nothing was started", "it says nothing ran");

    let mut command = sandbox.gentle_command(&repo);
    command
        .env("WEZTERM_PANE", "0")
        .env("WEZTERM_UNIX_SOCKET", sandbox.root().join("no-mux/sock"));
    let ran = Sandbox::run(command, &["summon", "claude", &text(&repo)]);
    ran.assert_code(1, "summon with no reachable mux");
    ran.assert_stderr_has("nothing was started", "it says nothing ran");
    sandbox.assert_no_data_dir("summon refused outside WezTerm");
}

#[test]
fn summon_writes_nothing_to_the_data_dir_even_when_the_spawn_is_refused() {
    // L7 and L23 (`gentle summon` starts an agent and nothing else; the events root is named,
    // never opened: no `Store::open`, no `EventLog::open`), M10 (a
    // refused spawn says nothing was started). A stand-in `wezterm` on the child's `PATH` lists
    // one pane — the invoking pane 0, outside the folder — and refuses every other call.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let root = sandbox.root();
    let calls = root.join("wezterm-calls.log");
    let listing = format!(
        "[{{\"window_id\":0,\"tab_id\":0,\"pane_id\":0,\"workspace\":\"default\",\
         \"cwd\":\"file://{}\",\"title\":\"sh\",\"is_active\":true,\"is_zoomed\":false}}]",
        text(&root)
    );
    let stand_in = root.join("gentle-bin/wezterm");
    write_executable(
        &stand_in,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n\
             if [ \"$1\" = cli ] && [ \"$3\" = list ]; then printf '%s\\n' '{listing}'; exit 0; fi\n\
             printf 'stand-in wezterm refuses: %s\\n' \"$*\" >&2\nexit 1\n",
            text(&calls)
        ),
    );

    let mut command = sandbox.gentle_command(&repo);
    command
        .env("WEZTERM_PANE", "0")
        .env("WEZTERM_UNIX_SOCKET", root.join("stand-in-mux/sock"));
    let ran = Sandbox::run(command, &["summon", "claude", &text(&repo)]);

    ran.assert_code(1, "summon whose spawn WezTerm refused");
    ran.assert_stderr_has(
        "WezTerm did not start the pane",
        "the refused spawn is named (M10)",
    );
    ran.assert_stderr_has("nothing was started", "it says nothing ran");
    let asked = std::fs::read_to_string(&calls).unwrap_or_default();
    assert!(
        asked
            .lines()
            .any(|line| line.starts_with("cli --no-auto-start list")),
        "the panes were listed through the stand-in: {asked:?}"
    );
    assert!(
        !asked.lines().any(|line| line.contains("send-text")),
        "nothing is typed into a pane (ADR-0004): {asked:?}"
    );
    sandbox.assert_no_data_dir("summon with a refused spawn");
}

/// One `wezterm cli list` entry, as the real `--format json` shapes it (with the geometry a
/// `NewTab` follow reads).
fn listed(pane: u64, tab: u64, cwd: &Path, tab_title: &str) -> String {
    format!(
        "{{\"window_id\":0,\"tab_id\":{tab},\"pane_id\":{pane},\"workspace\":\"default\",\
         \"cwd\":\"file://{}\",\"title\":\"sh\",\"tab_title\":\"{tab_title}\",\"is_active\":true,\
         \"is_zoomed\":false,\"left_col\":0,\"top_row\":0,\"size\":{{\"rows\":24,\"cols\":80}}}}",
        text(cwd)
    )
}

/// A stateful stand-in `wezterm` on the child's `PATH`: `list` answers `before` until `spawn`
/// has been called, `after` from then on; `spawn`, `activate-tab`/`activate-pane` and
/// `set-tab-title` run the given shell bodies; anything else is refused. Returns the env-ready
/// command for `gentle` with `$WEZTERM_PANE` 0.
fn with_stand_in_wezterm(
    sandbox: &Sandbox,
    cwd: &Path,
    before: &[String],
    after: &[String],
    spawn: &str,
    activate: &str,
    title: &str,
) -> Command {
    let root = sandbox.root();
    let spawned = root.join("stand-in-spawned");
    let stand_in = root.join("gentle-bin/wezterm");
    write_executable(
        &stand_in,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{calls}'\ncase \"$3\" in\n\
             list) if [ -e '{marker}' ]; then printf '%s\\n' '[{after}]'; \
             else printf '%s\\n' '[{before}]'; fi; exit 0;;\n\
             spawn) : > '{marker}'; {spawn};;\n\
             activate-tab|activate-pane) {activate};;\n\
             set-tab-title) {title};;\n\
             esac\nprintf 'stand-in wezterm refuses: %s\\n' \"$*\" >&2\nexit 1\n",
            calls = text(&root.join("wezterm-calls.log")),
            marker = text(&spawned),
            after = after.join(","),
            before = before.join(","),
        ),
    );
    let mut command = sandbox.gentle_command(cwd);
    command
        .env("WEZTERM_PANE", "0")
        .env("WEZTERM_UNIX_SOCKET", root.join("stand-in-mux/sock"));
    command
}

#[test]
fn a_failed_title_is_judged_on_the_new_tab_never_on_another_tab_with_that_title() {
    // R4 (the outcome rule): after `set-tab-title` fails, the fresh listing is
    // read for the **newcomer's** tab. An unrelated tab already titled as requested proves
    // nothing about the new one.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let root = sandbox.root();
    let requested = "ψ main";
    let invoker = listed(0, 0, &root, requested);
    let command = with_stand_in_wezterm(
        &sandbox,
        &repo,
        std::slice::from_ref(&invoker),
        &[invoker.clone(), listed(7, 1, &repo, "wrong")],
        "printf '7\\n'; exit 0",
        "exit 0",
        "printf 'no title\\n' >&2; exit 1",
    );
    let ran = Sandbox::run(command, &["summon", "claude", &text(&repo)]);

    ran.assert_code(1, "a summon whose new tab is not titled");
    ran.assert_stderr_has(
        &format!("WezTerm did not title it \"{requested}\""),
        "the title fault is named",
    );
    ran.assert_stderr_has("pane 7", "the newcomer is named");
}

#[test]
fn a_spawn_that_exits_non_zero_after_a_pane_appeared_names_the_pane_from_a_fresh_listing() {
    // R4 (the outcome rule): a failed spawn is read from a listing taken **after**
    // it; the stand-in creates pane 7 in the folder and then exits non-zero.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let root = sandbox.root();
    let invoker = listed(0, 0, &root, "sh");
    let command = with_stand_in_wezterm(
        &sandbox,
        &repo,
        std::slice::from_ref(&invoker),
        &[invoker.clone(), listed(7, 1, &repo, "sh")],
        "printf 'lost the reply\\n' >&2; exit 1",
        "exit 0",
        "exit 0",
    );
    let ran = Sandbox::run(command, &["summon", "claude", &text(&repo)]);

    ran.assert_code(1, "a spawn that exited non-zero");
    ran.assert_stderr_has("pane 7 has appeared", "the arrival is named");
    assert!(
        !ran.stderr.contains("nothing was started"),
        "a pane appeared, so something may have started: {ran:?}"
    );
}

#[test]
fn a7_a_dangling_symlink_at_the_target_refuses_before_any_write() {
    // A7: the path exists (as a link) even when what it names does not.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let link = default_target(&sandbox, "b");
    let absent = sandbox.root().join("absent");
    if let Err(error) = std::os::unix::fs::symlink(&absent, &link) {
        panic!("the dangling link must be creatable: {error}");
    }

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b"]);
    ran.assert_code(1, "add onto a dangling symlink");
    ran.assert_stderr_has("already exists", "the link is the reason");
    assert_eq!(sandbox.branches(&repo), ["main"], "no branch was created");
    match std::fs::read_link(&link) {
        Ok(points_at) => assert_eq!(points_at, absent, "the link is unchanged"),
        Err(error) => panic!("the link must still be there: {error}"),
    }
    assert!(
        !absent.exists(),
        "nothing was created where the link points"
    );
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("worktree add")),
        "no write ran: {:?}",
        sandbox.git_calls()
    );
}

#[test]
fn a13_an_unknown_harness_and_a_missing_folder_refuse_naming_the_reason() {
    // A13; L23 (a refusal exits non-zero); the refusal lists the known harnesses.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();

    let ran = sandbox.gentle_in(&repo, &["summon", "nope", &text(&repo)]);
    ran.assert_code(2, "an unknown harness word is not understood");
    ran.assert_stderr_has("no such Harness: \"nope\"", "the word is named");
    for token in ["`claude`", "`opencode`", "`omp`"] {
        ran.assert_stderr_has(token, "every known harness is listed");
    }

    let gone = sandbox.root().join("gone");
    let ran = sandbox.gentle_in(&repo, &["summon", "claude", &text(&gone)]);
    ran.assert_code(1, "a missing folder");
    ran.assert_stderr_has("does not exist", "the missing folder is the reason");
    ran.assert_stderr_has("nothing was started", "it says nothing ran");
    sandbox.assert_no_data_dir("summon refusals");
}

#[test]
fn a14_foreign_text_reaches_the_terminal_inert() {
    // A14; ADR-0026 (another program's bytes reach a terminal only through the inert boundary).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();

    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "b\u{1b}[31m"]);
    ran.assert_code(1, "a branch name with an escape byte");
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a raw escape reached stderr: {ran:?}"
    );
    ran.assert_stderr_has("<U+001B>", "the escape is shown, encoded");

    let odd = sandbox.repo_named("odd\u{1b}[31mrepo");
    let ran = sandbox.gentle_in(&odd, &["worktree", "add", "b"]);
    ran.assert_code(0, "a repository whose folder name holds an escape");
    assert!(
        !ran.stdout.contains('\u{1b}'),
        "a raw escape reached stdout: {ran:?}"
    );
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a raw escape reached stderr: {ran:?}"
    );
    assert!(
        ran.stdout.contains("<U+001B>"),
        "the path is shown, encoded: {ran:?}"
    );
    assert!(sandbox.root().join("odd\u{1b}[31mrepo-b").is_dir());

    Sandbox::hook(&repo, "printf 'bad \\033[2J news\\n' >&2\nexit 3");
    let ran = sandbox.gentle_in(&repo, &["worktree", "add", "c"]);
    ran.assert_code(1, "a failing hook that prints an escape");
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a hook's escape reached stderr: {ran:?}"
    );
    ran.assert_stderr_has("bad <U+001B>[2J news", "the hook's line, encoded");

    let ran = sandbox.gentle_in(
        &repo,
        &[
            "summon",
            "claude",
            &text(&sandbox.root().join("gone\u{1b}[2J")),
        ],
    );
    ran.assert_code(1, "summon into a missing folder named with an escape");
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a raw escape reached stderr: {ran:?}"
    );
}

#[test]
fn help_names_both_verbs() {
    // L14 (the spellings are public surface), the CLI's own `--help`.
    let sandbox = Sandbox::new();
    let ran = sandbox.gentle_in(&sandbox.root(), &["--help"]);
    ran.assert_code(0, "--help");
    for line in [
        "agentlemancer worktree add <name> [--new] [--from <ref>]",
        "agentlemancer summon <claude|opencode|omp> <folder> [--tab]",
    ] {
        assert!(
            ran.stdout.contains(line),
            "--help must list {line:?}: {}",
            ran.stdout
        );
    }
}
