//! The hermetic desk the Arc 22 slice 2 binary tests share:
//! the built binary under temp roots only — `HOME`, `XDG_*`, `PI_CODING_AGENT_DIR`,
//! `AGENTLEMANCER_DATA_DIR`, `AGENTLEMANCER_CONFIG_DIR` — with a `PATH` holding only this desk's `bin`: a
//! recording `git` that runs the real one, and a recording `wezterm` and `gh` that answer nothing. Included
//! with `#[path]`; not every test uses every helper. No helper sleeps.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

/// `result`'s value, or a panic naming `what`.
pub fn must<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// The first `name` on this test's own `PATH`.
pub fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Writes an executable through `agentlemancer_testkit`'s one writer: this process never holds it
/// open for writing, so a sibling test's fork cannot fail its exec with `ETXTBSY`.
pub fn write_executable(path: &Path, body: &str) {
    must(
        agentlemancer_testkit::write_executable(path, body),
        "writing an executable",
    );
}

/// A temp desk: its own roots, a spells folder, a recording `git`, `wezterm` and `gh`.
pub struct Desk {
    home: TempDir,
}

impl Desk {
    pub fn new() -> Self {
        let home = must(TempDir::new(), "temp home");
        let desk = Self { home };
        let bin = desk.root().join("bin");
        must(fs::create_dir_all(&bin), "bin");
        let real = which("git").unwrap_or_else(|| panic!("a real git on PATH"));
        write_executable(
            &bin.join("git"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
                desk.log("git").display(),
                real.display()
            ),
        );
        for name in ["wezterm", "gh"] {
            write_executable(
                &bin.join(name),
                &format!(
                    "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 1\n",
                    desk.log(name).display()
                ),
            );
        }
        must(fs::create_dir_all(desk.spells()), "spells");
        must(fs::create_dir_all(desk.config()), "config");
        desk
    }

    pub fn root(&self) -> &Path {
        self.home.path()
    }

    pub fn config(&self) -> PathBuf {
        self.root().join("config")
    }

    pub fn spells(&self) -> PathBuf {
        self.config().join("spells")
    }

    pub fn log(&self, name: &str) -> PathBuf {
        self.root().join(format!("{name}.log"))
    }

    /// Where a Spell's command would leave its mark, and the command that leaves it.
    pub fn marker(&self) -> PathBuf {
        self.root().join("ran")
    }

    pub fn mark(&self) -> String {
        format!("touch {}", self.marker().display())
    }

    /// Writes `config.toml` verbatim.
    pub fn config_toml(&self, body: &str) -> PathBuf {
        let path = self.config().join("config.toml");
        must(fs::write(&path, body), "writing config.toml");
        path
    }

    /// The built binary under the desk's own roots, in `cwd`.
    pub fn run_in(&self, cwd: &Path, args: &[&str]) -> Output {
        must(self.command(cwd, args).output(), "the binary runs")
    }

    /// The built binary's command under the desk's roots, not yet started.
    pub fn command(&self, cwd: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("HOME", self.root())
            .env("XDG_CONFIG_HOME", self.root().join("xdg"))
            .env("XDG_DATA_HOME", self.root().join("xdg-data"))
            .env("XDG_STATE_HOME", self.root().join("xdg-state"))
            .env("XDG_CACHE_HOME", self.root().join("xdg-cache"))
            .env("PI_CODING_AGENT_DIR", self.root().join("omp-agent"))
            .env("AGENTLEMANCER_DATA_DIR", self.root().join("data"))
            .env("AGENTLEMANCER_CONFIG_DIR", self.config())
            .env("PATH", self.root().join("bin"))
            .stdin(Stdio::null());
        command
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.run_in(self.root(), args)
    }

    /// A non-executable file `name` holding `body`, in `dir` — always inside the desk.
    pub fn file(&self, dir: &Path, name: &str, body: &str) -> PathBuf {
        assert!(dir.starts_with(self.root()), "a fixture outside the desk");
        let path = dir.join(name);
        must(fs::create_dir_all(dir), "the file's folder");
        must(fs::write(&path, body), "writing a Spell file");
        path
    }

    /// `gentle spell check <path>` on a file in the desk's `drafts` folder.
    pub fn check(&self, name: &str, body: &str) -> (Output, String) {
        let path = self.file(&self.root().join("drafts"), name, body);
        let shown = path.to_string_lossy().into_owned();
        (self.run(&["spell", "check", &shown]), shown)
    }

    /// Nothing ran: no marker, no `wezterm` or `gh` call, no git write.
    pub fn assert_nothing_ran(&self, what: &str) {
        assert!(
            !self.log("wezterm").exists(),
            "{what}: WezTerm was asked: {:?}",
            fs::read_to_string(self.log("wezterm"))
        );
        assert!(!self.log("gh").exists(), "{what}: gh was asked");
        assert!(!self.marker().exists(), "{what}: a command was executed");
        let git = fs::read_to_string(self.log("git")).unwrap_or_default();
        for line in git.lines() {
            assert!(
                !["worktree add", "fetch", "branch -D", "commit", "push"]
                    .iter()
                    .any(|write| line.contains(write)),
                "{what}: git wrote: {line}"
            );
        }
    }
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The 1-based line of the first line of `body` that contains `needle`.
pub fn line_of(body: &str, needle: &str) -> usize {
    body.lines()
        .position(|line| line.contains(needle))
        .map_or_else(|| panic!("no line holds {needle:?} in {body}"), |at| at + 1)
}

/// The 1-based line of the `n`th (1-based) `[[steps]]` header of `body`.
pub fn steps_line(body: &str, n: usize) -> usize {
    body.lines()
        .enumerate()
        .filter(|(_, line)| line.trim() == "[[steps]]")
        .nth(n - 1)
        .map_or_else(|| panic!("no step {n} in {body}"), |(at, _)| at + 1)
}

/// The worked examples of a generated reference: from the first `# version = 1`
/// after the heading that starts with `heading` to the line before the next `# ──` heading, each line
/// with its leading `# ` or `#` removed.
pub fn example(reference: &str, heading: &str) -> String {
    let mut lines = reference
        .lines()
        .skip_while(|line| !line.starts_with(heading))
        .skip(1)
        .skip_while(|line| *line != "# version = 1");
    let mut out = String::new();
    for line in lines.by_ref() {
        if line.starts_with("# ──") {
            break;
        }
        out.push_str(
            line.strip_prefix("# ")
                .or_else(|| line.strip_prefix('#'))
                .unwrap_or(line),
        );
        out.push('\n');
    }
    out
}
