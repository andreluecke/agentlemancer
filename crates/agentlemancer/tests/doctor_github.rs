//! Arc 16 slice 6 r1 (F-4, F-5's doctor half): the built `agentlemancer doctor` from inside a git
//! repository agentlemancer has **not** catalogued, and with `config.toml`'s `[github] pull_requests =
//! false`.
//!
//! Hermetic: every root (`HOME`, `XDG_*`, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR`,
//! `AGENTLEMANCER_CONFIG_DIR`) is a temp dir; `PATH` holds only this test's own `bin`: a `wezterm`
//! stand-in listing no pane, a recording stand-in `gh` (it logs every argv and answers only
//! `--version`), and the real `git` linked in. Remotes are configured, never contacted. No test
//! sleeps.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use agentlemancer_e2e::git_fixture::GitSandbox;
use tempfile::TempDir;

fn must<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Writes an executable through `agentlemancer_testkit`'s one writer: this process never holds it
/// open for writing, so a sibling test's fork cannot fail its exec with `ETXTBSY`.
fn write_executable(path: &Path, body: &str) {
    must(
        agentlemancer_testkit::write_executable(path, body),
        "writing an executable",
    );
}

/// A temp desk and, inside its sandbox, a committed `main` repository whose branch tracks
/// `origin/main` on `github.com/fixture-owner/estate`, which no Session, project or tracking
/// entry names.
struct Desk {
    home: TempDir,
    sandbox: GitSandbox,
    repo: PathBuf,
}

impl Desk {
    fn new() -> Self {
        let home = must(TempDir::new(), "temp home");
        let bin = home.path().join("bin");
        must(fs::create_dir_all(&bin), "bin");
        if let Some(real) = which("git") {
            must(std::os::unix::fs::symlink(real, bin.join("git")), "git");
        }
        write_executable(
            &bin.join("wezterm"),
            "#!/bin/sh\ncase \"$3\" in\n  list|list-clients) echo '[]' ;;\n  *) exit 1 ;;\nesac\n",
        );
        write_executable(
            &bin.join("gh"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n\
                 [ \"$1\" = --version ] && echo 'gh version 2.99.0 (stand-in)' && exit 0\n\
                 exit 4\n",
                home.path().join("gh-calls").display()
            ),
        );
        let sandbox = must(GitSandbox::new(&home.path().join("sandbox")), "sandbox");
        let git = |cwd: &Path, args: &[&str]| must(sandbox.git(cwd, args), "git");
        git(sandbox.root(), &["init", "--quiet", "estate"]);
        let repo = sandbox.root().join("estate");
        must(sandbox.commit_file(&repo, "a", "a\n", "first"), "commit");
        git(
            &repo,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/fixture-owner/estate.git",
            ],
        );
        git(&repo, &["config", "branch.main.remote", "origin"]);
        git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        Self {
            home,
            sandbox,
            repo,
        }
    }

    fn root(&self) -> &Path {
        self.home.path()
    }

    fn config(&self, text: &str) {
        let dir = self.root().join("config");
        must(fs::create_dir_all(&dir), "config dir");
        must(fs::write(dir.join("config.toml"), text), "config.toml");
    }

    /// `git` inside the desk's sandbox.
    fn git(&self, cwd: &Path, args: &[&str]) {
        must(self.sandbox.git(cwd, args), "git");
    }

    /// `agentlemancer doctor --full` run from `cwd`: its whole report.
    fn report(&self, cwd: &Path) -> String {
        let output = must(
            Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
                .args(["doctor", "--full"])
                .current_dir(cwd)
                .env_clear()
                .env("HOME", self.root())
                .env("XDG_CONFIG_HOME", self.root().join("xdg"))
                .env("XDG_DATA_HOME", self.root().join("xdg-data"))
                .env("PI_CODING_AGENT_DIR", self.root().join("omp-agent"))
                .env("AGENTLEMANCER_DATA_DIR", self.root().join("data"))
                .env("AGENTLEMANCER_CONFIG_DIR", self.root().join("config"))
                .env("PATH", self.root().join("bin"))
                .output(),
            "doctor runs",
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// `agentlemancer doctor --full` run from `cwd`: its `== GitHub ==` lines.
    fn github_section(&self, cwd: &Path) -> Vec<String> {
        let report = self.report(cwd);
        report
            .lines()
            .skip_while(|line| line.trim() != "== GitHub ==")
            .skip(1)
            .take_while(|line| !line.starts_with("=="))
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn gh_calls(&self) -> String {
        fs::read_to_string(self.root().join("gh-calls")).unwrap_or_default()
    }
}

#[test]
fn doctor_in_an_uncatalogued_repository_names_it_and_the_push_destination_git_names() {
    let desk = Desk::new();
    let section = desk.github_section(&desk.repo);
    assert!(
        section.iter().any(|line| line
            == "this folder: a repository agentlemancer has not catalogued — main → asks \
                fixture-owner/estate for main"),
        "{section:#?}"
    );
    assert!(
        !section
            .iter()
            .any(|line| line.contains("not in a repository")),
        "{section:#?}"
    );
    assert_eq!(
        desk.gh_calls(),
        "--version\n",
        "doctor never queries GitHub"
    );

    // The control: a folder git says is in no repository.
    let plain = desk.root().join("plain");
    must(fs::create_dir_all(&plain), "plain folder");
    let section = desk.github_section(&plain);
    assert!(
        section
            .iter()
            .any(|line| line == "this folder: not in a repository"),
        "{section:#?}"
    );
}

#[test]
fn doctor_with_the_key_off_in_config_toml_starts_no_gh_and_asks_git_nothing_for_the_folder() {
    let desk = Desk::new();
    desk.config("[github]\npull_requests = false\n");
    let section = desk.github_section(&desk.repo);
    assert_eq!(
        section.first().map(String::as_str),
        Some("lane: off — config.toml [github] pull_requests = false; no gh process is started"),
        "{section:#?}"
    );
    assert!(
        section
            .iter()
            .any(|line| line == "this folder: not asked (off)"),
        "{section:#?}"
    );
    assert!(
        !section.iter().any(|line| line.starts_with("gh:")),
        "{section:#?}"
    );
    assert_eq!(desk.gh_calls(), "", "no gh process at all");
}

/// `ADR-0048`: a push remote on a GitHub Enterprise host is named with its host once `[github]
/// hosts` lists it, and said to be on no GitHub host — the way to make it one named — while it
/// does not. Doctor never queries GitHub for either.
#[test]
fn doctor_names_a_listed_enterprise_host_and_says_an_unlisted_one_is_no_github_host() {
    let desk = Desk::new();
    desk.git(
        &desk.repo,
        &[
            "remote",
            "set-url",
            "origin",
            "git@ghe.example.com:fixture-owner/estate.git",
        ],
    );
    let unlisted = "this folder: a repository agentlemancer has not catalogued — Unknown — push \
                    remote `origin` is on ghe.example.com (not github.com or a `[github] hosts` \
                    entry)";
    let section = desk.github_section(&desk.repo);
    assert!(section.iter().any(|line| line == unlisted), "{section:#?}");

    desk.config("[github]\nhosts = [\"GHE.example.com\"]\n");
    let report = desk.report(&desk.repo);
    assert!(
        report.lines().any(|line| line
            == "this folder: a repository agentlemancer has not catalogued — main → asks \
                ghe.example.com fixture-owner/estate for main"),
        "{report}"
    );
    assert!(
        report.lines().any(|line| line.starts_with("github:")
            && line.contains("hosts: github.com, ghe.example.com")),
        "{report}"
    );
    assert_eq!(
        desk.gh_calls(),
        "--version\n--version\n",
        "doctor never queries GitHub"
    );
}
