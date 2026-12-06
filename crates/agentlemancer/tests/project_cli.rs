//! `gentle project add|hide|unhide <path>` through the real binary (`ADR-0031`): what is resolved,
//! what reaches the state file, idempotence, and the refusals — in a cleared environment whose
//! every root lives in this test's own temp dir.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let dir = match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable: {error}"),
        };
        for sub in ["data", "config", "bin", "home"] {
            if let Err(error) = std::fs::create_dir_all(dir.path().join(sub)) {
                panic!("the sandbox must be creatable: {error}");
            }
        }
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("the test host must provide git"));
        if let Err(error) = std::os::unix::fs::symlink(git, dir.path().join("bin/git")) {
            panic!("the controlled PATH must link git: {error}");
        }
        Self { dir }
    }

    fn root(&self) -> PathBuf {
        match std::fs::canonicalize(self.dir.path()) {
            Ok(root) => root,
            Err(error) => panic!("the sandbox must canonicalize: {error}"),
        }
    }

    fn command(&self, program: &Path) -> Command {
        let root = self.root();
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", root.join("bin"))
            .env("HOME", root.join("home"))
            .env("AGENTLEMANCER_DATA_DIR", root.join("data"))
            .env("AGENTLEMANCER_CONFIG_DIR", root.join("config"))
            .env("XDG_CONFIG_HOME", root.join("home/xdg-config"))
            .env("XDG_DATA_HOME", root.join("home/xdg-data"))
            .env("XDG_STATE_HOME", root.join("home/xdg-state"))
            .env("XDG_CACHE_HOME", root.join("home/xdg-cache"))
            .env("PI_CODING_AGENT_DIR", root.join("home/omp-agent"))
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let output = self
            .command(&self.root().join("bin/git"))
            .current_dir(cwd)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output();
        match output {
            Ok(output) if output.status.success() => {}
            other => panic!("git {args:?} must succeed in the fixture: {other:?}"),
        }
    }

    fn ag(&self, args: &[&str]) -> Output {
        match self
            .command(Path::new(env!("CARGO_BIN_EXE_agentlemancer")))
            .current_dir(self.root())
            .args(args)
            .output()
        {
            Ok(output) => output,
            Err(error) => panic!("the binary must run: {error}"),
        }
    }

    fn state_bytes(&self) -> Option<Vec<u8>> {
        std::fs::read(self.root().join("data/state.json")).ok()
    }

    fn state(&self) -> Value {
        let bytes = self
            .state_bytes()
            .unwrap_or_else(|| panic!("the state file must exist"));
        match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(error) => panic!("the state file must be JSON: {error}"),
        }
    }

    /// A repository with one commit at `<root>/repo`, plus a linked worktree at `<root>/repo-fix`.
    fn repo_with_worktree(&self) -> (PathBuf, PathBuf) {
        let repo = self.root().join("repo");
        if let Err(error) = std::fs::create_dir_all(repo.join("src")) {
            panic!("the repository folder must be creatable: {error}");
        }
        self.git(&repo, &["init", "-q"]);
        self.git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        self.git(
            &repo,
            &["worktree", "add", "-q", "-b", "fix", "../repo-fix"],
        );
        (repo, self.root().join("repo-fix"))
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn assert_ok(output: &Output, what: &str) -> String {
    assert!(
        output.status.success(),
        "{what} must exit 0: stdout {:?}, stderr {:?}",
        text(&output.stdout),
        text(&output.stderr)
    );
    text(&output.stdout)
}

#[test]
fn add_resolves_a_subfolder_and_a_linked_worktree_to_the_repository_root() {
    let sandbox = Sandbox::new();
    let (repo, linked) = sandbox.repo_with_worktree();
    let repo_text = repo.to_string_lossy().into_owned();

    let said = assert_ok(
        &sandbox.ag(&["project", "add", &repo.join("src").to_string_lossy()]),
        "add",
    );
    assert!(said.contains(&repo_text), "{said}");
    assert_eq!(
        sandbox.state()["projects_added"],
        serde_json::json!([repo_text])
    );

    // The same project named through its linked worktree: already added, nothing written.
    let before = sandbox.state_bytes();
    let said = assert_ok(
        &sandbox.ag(&["project", "add", &linked.to_string_lossy()]),
        "the second add",
    );
    assert!(said.contains("already added"), "{said}");
    assert_eq!(
        sandbox.state_bytes(),
        before,
        "an idempotent add writes nothing"
    );
}

#[test]
fn a_plain_folder_is_its_own_project() {
    let sandbox = Sandbox::new();
    let notes = sandbox.root().join("notes");
    if let Err(error) = std::fs::create_dir_all(&notes) {
        panic!("the folder must be creatable: {error}");
    }
    assert_ok(
        &sandbox.ag(&["project", "add", &notes.to_string_lossy()]),
        "add",
    );
    assert_eq!(
        sandbox.state()["projects_added"],
        serde_json::json!([notes.to_string_lossy()])
    );
}

#[test]
fn hide_and_unhide_are_idempotent_and_reverse_each_other() {
    let sandbox = Sandbox::new();
    let (repo, _) = sandbox.repo_with_worktree();
    let path = repo.to_string_lossy().into_owned();

    let said = assert_ok(&sandbox.ag(&["project", "unhide", &path]), "unhide first");
    assert!(said.contains("is not hidden"), "{said}");
    assert_eq!(sandbox.state_bytes(), None, "a no-op creates no state file");

    assert_ok(&sandbox.ag(&["project", "hide", &path]), "hide");
    assert_eq!(
        sandbox.state()["projects_hidden"],
        serde_json::json!([path])
    );
    let before = sandbox.state_bytes();
    let said = assert_ok(&sandbox.ag(&["project", "hide", &path]), "hide again");
    assert!(said.contains("already hidden"), "{said}");
    assert_eq!(sandbox.state_bytes(), before);

    assert_ok(&sandbox.ag(&["project", "unhide", &path]), "unhide");
    assert!(
        sandbox.state().get("projects_hidden").is_none(),
        "{}",
        sandbox.state()
    );
}

#[test]
fn a_missing_path_or_a_file_is_refused_and_nothing_is_written() {
    let sandbox = Sandbox::new();
    let file = sandbox.root().join("a-file");
    if let Err(error) = std::fs::write(&file, "x") {
        panic!("the file must be writable: {error}");
    }
    for path in [sandbox.root().join("no-such-folder"), file] {
        let output = sandbox.ag(&["project", "add", &path.to_string_lossy()]);
        assert!(!output.status.success(), "{path:?} must be refused");
        assert!(
            text(&output.stderr).contains("nothing was written"),
            "{}",
            text(&output.stderr)
        );
        assert_eq!(sandbox.state_bytes(), None);
    }
}

#[test]
fn a_repository_git_cannot_read_is_refused_and_the_state_file_is_untouched() {
    // Slice-4 review F-1: git exits as for "not a working tree" on a malformed config too; that
    // must never become a plain-folder identity for a subfolder of the repository.
    let sandbox = Sandbox::new();
    let (repo, _) = sandbox.repo_with_worktree();
    let notes = sandbox.root().join("notes");
    if let Err(error) = std::fs::create_dir_all(&notes) {
        panic!("the folder must be creatable: {error}");
    }
    assert_ok(
        &sandbox.ag(&["project", "add", &notes.to_string_lossy()]),
        "the plain-folder control",
    );
    let before = sandbox.state_bytes();

    if let Err(error) = std::fs::write(repo.join(".git/config"), "[broken\n") {
        panic!("the config must be writable: {error}");
    }
    let empty = sandbox.root().join("empty-git");
    for dir in [empty.join(".git"), empty.join("src")] {
        if let Err(error) = std::fs::create_dir_all(&dir) {
            panic!("the broken repository must be creatable: {error}");
        }
    }
    for path in [repo.join("src"), empty.join("src")] {
        for verb in ["add", "hide"] {
            let output = sandbox.ag(&["project", verb, &path.to_string_lossy()]);
            assert!(
                !output.status.success(),
                "{verb} {path:?} must be refused: {}",
                text(&output.stdout)
            );
            assert!(
                text(&output.stderr).contains("which git could not read"),
                "{}",
                text(&output.stderr)
            );
            assert_eq!(sandbox.state_bytes(), before, "{verb} {path:?} wrote");
        }
    }
}

#[test]
fn doctor_keeps_an_added_hidden_repositorys_diagnostics() {
    // Slice-4 review F-4/F-5, through the real binary: no Session, added then hidden.
    let sandbox = Sandbox::new();
    let (repo, _) = sandbox.repo_with_worktree();
    let path = repo.to_string_lossy().into_owned();
    assert_ok(&sandbox.ag(&["project", "add", &path]), "add");
    assert_ok(&sandbox.ag(&["project", "hide", &path]), "hide");

    let said = assert_ok(&sandbox.ag(&["doctor"]), "doctor");
    let section = said
        .split("== Worktrees ==")
        .nth(1)
        .and_then(|rest| rest.split("\n\n").next())
        .unwrap_or_else(|| panic!("doctor prints a Worktrees section: {said}"));
    assert!(
        section.contains(&format!(
            "  {path}: base main; listing fresh (sampled at 0 ms): 2 worktrees listed, 0 hidden \
             by pattern; hidden, not drawn"
        )),
        "{section}"
    );
    assert!(!section.contains("no repository asked"), "{section}");
    assert!(
        section.contains(&format!("hidden projects:\n  {path}")),
        "{section}"
    );
}

#[test]
fn a_bare_hub_nested_in_a_checkout_is_its_own_project() {
    // slice4-r2 F-4: the checkout's `.git` above it is no evidence of a failed read.
    let sandbox = Sandbox::new();
    let (repo, _) = sandbox.repo_with_worktree();
    let hub = repo.join("hub.git");
    sandbox.git(&repo, &["init", "-q", "--bare", "hub.git"]);
    let said = assert_ok(
        &sandbox.ag(&["project", "add", &hub.to_string_lossy()]),
        "add the nested hub",
    );
    assert!(said.contains(&*hub.to_string_lossy()), "{said}");
    assert_eq!(
        sandbox.state()["projects_added"],
        serde_json::json!([hub.to_string_lossy()])
    );
}

#[test]
fn doctor_keeps_a_row_for_added_hidden_projects_it_cannot_observe() {
    // slice4-r2 F-3: an added-then-hidden plain folder, and an added-then-hidden repository git
    // can no longer read, are neither observed nor drawn; each keeps a row with what is known.
    let sandbox = Sandbox::new();
    let (repo, _) = sandbox.repo_with_worktree();
    let notes = sandbox.root().join("notes");
    if let Err(error) = std::fs::create_dir_all(&notes) {
        panic!("the folder must be creatable: {error}");
    }
    // slice4-r4 F-1: a bare hub whose config later breaks has no `.git` to give it away.
    let hub = sandbox.root().join("hub.git");
    sandbox.git(&sandbox.root(), &["init", "-q", "--bare", "hub.git"]);
    for path in [&repo, &notes, &hub] {
        let path = path.to_string_lossy();
        assert_ok(&sandbox.ag(&["project", "add", &path]), "add");
        assert_ok(&sandbox.ag(&["project", "hide", &path]), "hide");
    }
    for config in [repo.join(".git/config"), hub.join("config")] {
        if let Err(error) = std::fs::write(&config, "[broken\n") {
            panic!("the config must be writable: {error}");
        }
    }

    let said = assert_ok(&sandbox.ag(&["doctor"]), "doctor");
    let section = said
        .split("== Worktrees ==")
        .nth(1)
        .and_then(|rest| rest.split("\n\n").next())
        .unwrap_or_else(|| panic!("doctor prints a Worktrees section: {said}"));
    let unobserved = section
        .split("other known projects, not drawn:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("{section}"));
    assert!(
        unobserved.contains(&format!("  {}: folder; hidden", notes.to_string_lossy())),
        "{section}"
    );
    assert!(
        unobserved.contains(&format!(
            "  {}: kind unknown this tick (git data is there, but git could not read it); hidden",
            repo.to_string_lossy()
        )),
        "{section}"
    );
    assert!(
        unobserved.contains(&format!(
            "  {}: kind unknown this tick (git data is there, but git could not read it); hidden",
            hub.to_string_lossy()
        )),
        "{section}"
    );
    assert!(!unobserved.contains("(none)"), "{section}");
}

#[test]
fn a_path_carrying_a_terminal_escape_reaches_the_terminal_inert() {
    let sandbox = Sandbox::new();
    let odd = sandbox.root().join("odd\u{1b}[31mname");
    if let Err(error) = std::fs::create_dir_all(&odd) {
        panic!("the folder must be creatable: {error}");
    }
    let output = sandbox.ag(&["project", "add", &odd.to_string_lossy()]);
    let said = assert_ok(&output, "add");
    assert!(
        !said.contains('\u{1b}'),
        "a raw escape reached stdout: {said:?}"
    );
    let missing = sandbox.ag(&[
        "project",
        "hide",
        &sandbox.root().join("gone\u{1b}[2J").to_string_lossy(),
    ]);
    assert!(
        !text(&missing.stderr).contains('\u{1b}'),
        "a raw escape reached stderr: {:?}",
        text(&missing.stderr)
    );
}
