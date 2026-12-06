//! Arc 22 slice 1 acceptance through the built binary (ADR-0057; S1-A1 and the slice's
//! deliverable 5):
//! `gentle spell check` finds every fixed problem of a Spell file at its actual source line without
//! running anything, prints only problems and exits non-zero on one; doctor shows a Spell file's row
//! from the same checker and leaves executable rows unchanged; `gentle spell new` writes a passive,
//! commented reference exclusively and never overwrites.
//!
//! Hermetic: every root (`HOME`, `XDG_*`, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR`,
//! `AGENTLEMANCER_CONFIG_DIR`) is a temp dir; `PATH` holds only this test's `bin`: a recording `git`
//! that runs the real one, and a recording `wezterm` and `gh` that answer nothing. Every command a
//! Spell file names would touch a marker the tests assert stays absent. No test sleeps.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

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

/// A temp desk: its own roots, a spells folder, a recording `git`, `wezterm` and `gh`.
struct Desk {
    home: TempDir,
}

impl Desk {
    fn new() -> Self {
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
        desk
    }

    fn root(&self) -> &Path {
        self.home.path()
    }

    fn config(&self) -> PathBuf {
        self.root().join("config")
    }

    fn spells(&self) -> PathBuf {
        self.config().join("spells")
    }

    fn log(&self, name: &str) -> PathBuf {
        self.root().join(format!("{name}.log"))
    }

    /// Where a Spell's command would leave its mark, and the command that leaves it.
    fn marker(&self) -> PathBuf {
        self.root().join("ran")
    }

    fn mark(&self) -> String {
        format!("touch {}", self.marker().display())
    }

    /// The built binary under the desk's own roots, in `cwd`.
    fn run_in(&self, cwd: &Path, args: &[&str]) -> Output {
        must(
            Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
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
                .output(),
            "the binary runs",
        )
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_in(self.root(), args)
    }

    /// A non-executable file `name` holding `body`, in `dir` — always inside the desk.
    fn file(&self, dir: &Path, name: &str, body: &str) -> PathBuf {
        assert!(dir.starts_with(self.root()), "a fixture outside the desk");
        let path = dir.join(name);
        must(fs::create_dir_all(dir), "the file's folder");
        must(fs::write(&path, body), "writing a Spell file");
        path
    }

    /// A fixture repository with one commit, by the real git, outside the recording log.
    fn repository(&self, name: &str) -> PathBuf {
        let repo = self.root().join(name);
        let real = which("git").unwrap_or_else(|| panic!("a real git on PATH"));
        for args in [
            vec!["init", "--quiet", "-b", "main", &*repo.to_string_lossy()],
            vec![
                "-C",
                &*repo.to_string_lossy(),
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "base",
            ],
        ] {
            let status = must(
                Command::new(&real)
                    .args(&args)
                    .env_clear()
                    .env("HOME", self.root())
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("PATH", "/usr/bin:/bin")
                    .status(),
                "fixture git",
            );
            assert!(status.success(), "fixture git {args:?}");
        }
        repo
    }

    /// Nothing ran: no marker, no `wezterm` or `gh` call, no git write.
    fn assert_nothing_ran(&self, what: &str) {
        assert!(
            !self.log("wezterm").exists(),
            "{what}: WezTerm was asked: {:?}",
            fs::read_to_string(self.log("wezterm"))
        );
        assert!(!self.log("gh").exists(), "{what}: gh was asked");
        self.assert_nothing_executed(what);
    }

    /// No Spell was executed and git wrote nothing (doctor reads the mux itself, so its `wezterm`
    /// calls are its own).
    fn assert_nothing_executed(&self, what: &str) {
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

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A clean Spell file whose `run` would leave the desk's marker.
fn clean(desk: &Desk, repo: &Path) -> String {
    format!(
        "version = 1\n\
         name = \"Clean\"\n\
         \n\
         [[inputs]]\n\
         id = \"branch\"\n\
         label = \"Branch name\"\n\
         \n\
         [[inputs]]\n\
         id = \"agent\"\n\
         label = \"Agent\"\n\
         choices = [\"claude\", \"opencode\", \"omp\"]\n\
         \n\
         [[steps]]\n\
         kind = \"worktree.add\"\n\
         id = \"wt\"\n\
         repo = \"{repo}\"\n\
         name = \"{{input.branch}}\"\n\
         \n\
         [[steps]]\n\
         kind = \"run\"\n\
         command = \"{mark}\"\n\
         cwd = \"{{steps.wt.path}}\"\n\
         outputs = [\"note\"]\n\
         \n\
         [[steps]]\n\
         kind = \"summon\"\n\
         harness = \"{{input.agent}}\"\n\
         cwd = \"{{steps.wt.path}}\"\n",
        repo = repo.display(),
        mark = desk.mark(),
    )
}

#[test]
fn s1_a1_a_clean_spell_file_checks_silently_and_runs_nothing() {
    // S1-A1's valid control; G22 "prints only problems"; Q30 "silent on success".
    let desk = Desk::new();
    let repo = desk.repository("repo");
    let path = desk.file(
        &desk.root().join("drafts"),
        "clean.toml",
        &clean(&desk, &repo),
    );
    let output = desk.run(&["spell", "check", &path.to_string_lossy()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(stdout(&output), "", "silent on success");
    assert_eq!(stderr(&output), "", "nothing on stderr either");
    desk.assert_nothing_ran("check of a clean file");
}

#[test]
fn s1_a1_a_literal_branch_name_is_checked_with_git_and_an_input_derived_one_is_not() {
    // D17 (the ruling on the fixed gate): a fixed `worktree.add` name goes through
    // `git check-ref-format --branch` at check time — the rule the answered gate uses for a name an
    // Input derives — so `check` is silent for a valid literal name and reports an invalid one (the
    // two broken cases above). A name made of an Input is only known after the Answers: `check` asks git
    // nothing about it.
    let desk = Desk::new();
    let repo = desk.repository("repo");
    let valid = format!(
        "version = 1\nname = \"Valid\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"feat/ok\"\n",
        repo.display()
    );
    let path = desk.file(&desk.root().join("drafts"), "valid.toml", &valid);
    let output = desk.run(&["spell", "check", &path.to_string_lossy()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(stdout(&output), "", "silent on success");
    let asked = fs::read_to_string(desk.log("git")).unwrap_or_default();
    assert!(
        asked
            .lines()
            .any(|line| line.contains("check-ref-format --branch feat/ok")),
        "git was asked about the literal name: {asked:?}"
    );

    let derived = desk.file(
        &desk.root().join("drafts"),
        "derived.toml",
        &clean(&desk, &repo),
    );
    let before = fs::read_to_string(desk.log("git")).unwrap_or_default();
    let output = desk.run(&["spell", "check", &derived.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    let after = fs::read_to_string(desk.log("git")).unwrap_or_default();
    assert!(
        !after[before.len()..].contains("check-ref-format"),
        "no branch-name check for a name an Input makes: {:?}",
        &after[before.len()..]
    );
    desk.assert_nothing_ran("check of valid files");
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one file per way a value becomes known, and the valid control"
)]
fn s1_a1_intrinsic_value_rules_hold_for_every_filling_decidable_before_any_input() {
    // S1-A1 / S1-A5 (D17, round 4; the one value rule): a value known before any input is
    // judged by the consumer's whole intrinsic rule — branch syntax, an empty slug, Harness, `~` —
    // whether it is a literal or built from choices in any embedding; each finding is at the field's
    // line, names the choice, and nothing runs. `git check-ref-format --branch +` exits 0, yet
    // `Slug::of("+")` leaves nothing, so `+` must be found here and not at the creation.
    let desk = Desk::new();
    let repo = desk.repository("repo");
    let drafts = desk.root().join("drafts");
    let mark = desk.mark();
    let kind_input = |choices: &str| {
        format!(
            "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"kind\"\nlabel = \"Kind\"\nchoices = {choices}\n\n"
        )
    };
    let cases: Vec<(&str, String, usize, Vec<&str>)> = vec![
        (
            "fixed-empty-slug",
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"worktree.add\"\nname = \"+\"\n"
                .to_owned(),
            6,
            vec![
                "the name \"+\" leaves no folder name once slugged",
                "use a name with a letter, digit",
            ],
        ),
        (
            "choice-empty-slug",
            format!(
                "{}[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"{{input.kind}}\"\n",
                kind_input("[\"fix\", \"+\"]"),
                repo.display()
            ),
            12,
            vec![
                "the name \"+\" leaves no folder name once slugged",
                "choice 2 of input kind",
            ],
        ),
        (
            "choice-bad-syntax",
            format!(
                "{}[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"{{input.kind}}\"\n",
                kind_input("[\"fix\", \"a..b\"]"),
                repo.display()
            ),
            12,
            vec![
                "the name \"a..b\" is not a valid branch name",
                "choice 2 of input kind",
            ],
        ),
        (
            "embedded-harness",
            "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"h\"\nlabel = \"Tool\"\nchoices = [\"om\", \"vi\"]\n\n[[steps]]\nkind = \"summon\"\nharness = \"{input.h}p\"\ncwd = \"/tmp\"\n"
                .to_owned(),
            11,
            vec!["\"vip\" is not a Harness", "choice 2 of input h"],
        ),
        (
            "two-input-harness",
            "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"a\"\nlabel = \"A\"\nchoices = [\"om\", \"claude\"]\n\n[[inputs]]\nid = \"b\"\nlabel = \"B\"\nchoices = [\"p\", \"x\"]\n\n[[steps]]\nkind = \"summon\"\nharness = \"{input.a}{input.b}\"\ncwd = \"/tmp\"\n"
                .to_owned(),
            16,
            vec![
                "\"omx\" is not a Harness",
                "choice 1 of input a and choice 2 of input b",
                "2 other combinations",
            ],
        ),
        (
            "choice-tilde-cwd",
            format!(
                "{}[[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\ncwd = \"{{input.kind}}\"\n",
                kind_input("[\"/tmp\", \"~/x\"]")
            ),
            12,
            vec!["`cwd` begins with ~", "choice 2 of input kind"],
        ),
    ];
    let mut failures = Vec::new();
    for (name, body, line, words) in cases {
        let path = desk.file(&drafts, &format!("{name}.toml"), &body);
        let shown = path.to_string_lossy().into_owned();
        let output = desk.run(&["spell", "check", &shown]);
        let printed = stdout(&output);
        let prefix = format!("{shown}:{line}: ");
        let found = printed
            .lines()
            .any(|row| row.starts_with(&prefix) && words.iter().all(|w| row.contains(w)));
        if output.status.code() != Some(1) || !found || !stderr(&output).is_empty() {
            failures.push(format!(
                "{name}: exit {:?}, expected a line starting {prefix:?} holding {words:?}; stdout {printed:?}; stderr {:?}",
                output.status.code(),
                stderr(&output)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    desk.assert_nothing_ran("check of intrinsically invalid files");
    let asked = fs::read_to_string(desk.log("git")).unwrap_or_default();
    for name in ["fix", "a..b"] {
        assert!(
            asked
                .lines()
                .any(|line| line.contains(&format!("check-ref-format --branch {name}"))),
            "git was asked about the distinct choice {name:?}: {asked:?}"
        );
    }

    // The valid control: every filling passes; choices that feed a name are asked of git, nothing runs.
    let valid = desk.file(
        &drafts,
        "valid-choices.toml",
        &format!(
            "{}[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"{{input.kind}}\"\n",
            kind_input("[\"fix\", \"feat/ok\"]"),
            repo.display()
        ),
    );
    let output = desk.run(&["spell", "check", &valid.to_string_lossy()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(stdout(&output), "", "silent on success");
    desk.assert_nothing_ran("check of a valid choices file");
}

/// One broken file: its body, the line the finding must name, and a fragment of its words.
struct Case {
    name: &'static str,
    body: String,
    line: Option<usize>,
    words: &'static str,
}

/// Every fixed problem S1-A1 names, each a whole file around one defect.
#[expect(clippy::too_many_lines, reason = "one case per finding class")]
fn cases(desk: &Desk, plain_folder: &Path) -> Vec<Case> {
    let mark = desk.mark();
    let run = |extra: &str| {
        format!(
            "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\n{extra}"
        )
    };
    vec![
        Case {
            name: "syntax",
            body: "version = 1\nname = \"X\"\nsteps = [\n".to_owned(),
            line: Some(4),
            words: "is not valid TOML",
        },
        Case {
            name: "duplicate-key",
            body: format!("version = 1\nname = \"X\"\nname = \"Y\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\n"),
            line: Some(3),
            words: "duplicate key",
        },
        Case {
            name: "unknown-top",
            body: run("").replace("name = \"X\"\n", "name = \"X\"\nbogus = 3\n"),
            line: Some(3),
            words: "unknown field `bogus` in the Spell",
        },
        Case {
            name: "unknown-step-field",
            body: run("comand = \"x\"\n"),
            line: Some(7),
            words: "unknown field `comand` in step 1 (run)",
        },
        Case {
            name: "unknown-kind",
            body: run("").replace("kind = \"run\"", "kind = \"deploy\""),
            line: Some(5),
            words: "unknown step kind \"deploy\"",
        },
        Case {
            name: "version",
            body: run("").replace("version = 1", "version = 2"),
            line: Some(1),
            words: "version 2 is not supported",
        },
        Case {
            name: "missing-version",
            body: run("").replace("version = 1\n", ""),
            line: None,
            words: "version is missing",
        },
        Case {
            name: "bad-id",
            body: run("id = \"Build\"\n"),
            line: Some(7),
            words: "`Build` is not a valid id",
        },
        Case {
            name: "duplicate-id",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\nid = \"a\"\ncommand = \"{mark}\"\n\n\
                 [[steps]]\nkind = \"run\"\nid = \"a\"\ncommand = \"{mark}\"\n"
            ),
            line: Some(11),
            words: "the id `a` is used twice (first at line 6)",
        },
        Case {
            name: "forward",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\ncwd = \"{{steps.later.path}}\"\n\n\
                 [[steps]]\nkind = \"worktree.add\"\nid = \"later\"\nrepo = \"{repo}\"\nname = \"b\"\n",
                repo = plain_folder.display(),
            ),
            line: Some(7),
            words: "refers to step later, which runs later",
        },
        Case {
            name: "self",
            body: run("id = \"me\"\ncwd = \"{steps.me.note}\"\noutputs = [\"note\"]\n"),
            line: Some(8),
            words: "refers to step me, which is this step",
        },
        Case {
            name: "absent-input",
            body: run("cwd = \"{input.nope}\"\n"),
            line: Some(7),
            words: "`{input.nope}` names no input",
        },
        Case {
            name: "absent-result",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\nid = \"b\"\ncommand = \"{mark}\"\n\n\
                 [[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\ncwd = \"{{steps.b.path}}\"\n"
            ),
            line: Some(12),
            words: "a run step has no result `path`",
        },
        Case {
            name: "pane-as-text",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"summon\"\nid = \"a\"\nharness = \"claude\"\ncwd = \"/tmp\"\n\n\
                 [[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\ncwd = \"{{steps.a.pane}}\"\n"
            ),
            line: Some(13),
            words: "is a pane, not text",
        },
        Case {
            name: "lone-brace",
            body: run("cwd = \"{input.branch\"\n"),
            line: Some(7),
            words: "a lone `{`",
        },
        Case {
            name: "fixed-choice",
            body: "version = 1\nname = \"X\"\n\n[[inputs]]\nid = \"agent\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"emacs\"]\n\n\
                 [[steps]]\nkind = \"summon\"\nharness = \"{input.agent}\"\ncwd = \"/tmp\"\n"
                .to_owned(),
            line: Some(7),
            words: "\"emacs\" is not a Harness",
        },
        Case {
            name: "fixed-harness",
            body: "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"summon\"\nharness = \"vim\"\ncwd = \"/tmp\"\n"
                .to_owned(),
            line: Some(6),
            words: "\"vim\" is not a Harness",
        },
        Case {
            name: "not-a-repository",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"b\"\n",
                plain_folder.display()
            ),
            line: Some(6),
            words: "is not a git repository",
        },
        Case {
            name: "literal-branch-name-with-repo",
            body: format!(
                "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"bad..name\"\n",
                desk.repository("name-repo").display()
            ),
            line: Some(7),
            words: "the name \"bad..name\" is not a valid branch name",
        },
        Case {
            name: "literal-branch-name-without-repo",
            body: "version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"worktree.add\"\nname = \"bad name\"\n"
                .to_owned(),
            line: Some(6),
            words: "the name \"bad name\" is not a valid branch name",
        },
        // EDITED (Arc 22 slice 2): the pane-step, summon-prompt and apostrophe cases
        // are gone with F31, F32 and F27's quote reading; their successors are in `spell_layout_check.rs`
        // and `spawn_quoting.rs`.
        Case {
            name: "tilde",
            body: run("cwd = \"~/src\"\n"),
            line: Some(7),
            words: "begins with ~",
        },
        Case {
            name: "wrong-type",
            body: run("").replace("version = 1", "version = \"1\""),
            line: Some(1),
            words: "`version` must be an integer",
        },
        Case {
            name: "no-steps",
            body: "version = 1\nname = \"X\"\n".to_owned(),
            line: None,
            words: "has no steps",
        },
    ]
}

#[test]
fn s1_a1_every_fixed_finding_names_its_file_and_actual_line_and_nothing_runs() {
    // S1-A1 (G6, Q12, Q13, Q49): each defect is one finding at its actual line, check exits 1,
    // and no command, git write or WezTerm call happens.
    let desk = Desk::new();
    let plain_folder = desk.root().join("plain-folder");
    must(fs::create_dir_all(&plain_folder), "a plain folder");
    let drafts = desk.root().join("drafts");
    let mut failures = Vec::new();
    for case in cases(&desk, &plain_folder) {
        let path = desk.file(&drafts, &format!("{}.toml", case.name), &case.body);
        let shown = path.to_string_lossy().into_owned();
        let output = desk.run(&["spell", "check", &shown]);
        let printed = stdout(&output);
        let prefix = case
            .line
            .map_or_else(|| format!("{shown}: "), |line| format!("{shown}:{line}: "));
        let found = printed
            .lines()
            .any(|line| line.starts_with(&prefix) && line.contains(case.words));
        if output.status.code() != Some(1) || !found || !stderr(&output).is_empty() {
            failures.push(format!(
                "{}: exit {:?}, expected a line starting {prefix:?} with {:?}; stdout {printed:?}; stderr {:?}",
                case.name,
                output.status.code(),
                case.words,
                stderr(&output)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    desk.assert_nothing_ran("check of broken files");
}

#[test]
fn s9_a_run_command_is_bounded_in_bytes_not_characters() {
    // ADR-0057: a `run` command may hold 8192 bytes. Two-byte characters tell bytes from
    // characters: 4096 of them sit exactly on the bound, 4097 (8194 bytes, 4097 characters) are over.
    let desk = Desk::new();
    let drafts = desk.root().join("drafts");
    let spell = |command: &str| {
        format!("version = 1\nname = \"X\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"{command}\"\n")
    };
    let at_bound = desk.file(&drafts, "at-bound.toml", &spell(&"é".repeat(4096)));
    let output = desk.run(&["spell", "check", &at_bound.to_string_lossy()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}{}",
        stdout(&output),
        stderr(&output)
    );
    assert_eq!(stdout(&output), "", "8192 bytes is silent");

    let over = desk.file(&drafts, "over.toml", &spell(&"é".repeat(4097)));
    let shown = over.to_string_lossy().into_owned();
    let output = desk.run(&["spell", "check", &shown]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let prefix = format!("{shown}:6: ");
    assert!(
        stdout(&output).lines().any(|line| line.starts_with(&prefix)
            && line.contains("`command` is longer than 8192 bytes")),
        "{}",
        stdout(&output)
    );
    desk.assert_nothing_ran("check of the command bound");
}

#[test]
fn s1_a1_every_finding_of_a_file_is_listed_in_line_order() {
    // Q13, Q30: after a successful parse every finding is reported, in line order.
    let desk = Desk::new();
    let mark = desk.mark();
    let body = format!(
        "version = 1\nname = \"X\"\nbogus = 1\n\n[[steps]]\nkind = \"run\"\ncommand = \"{mark}\"\ncwd = \"{{input.nope}}\"\n\n\
         [[steps]]\nkind = \"pain\"\ncommand = \"{mark}\"\n"
    );
    let path = desk.file(&desk.root().join("drafts"), "three.toml", &body);
    let shown = path.to_string_lossy().into_owned();
    let output = desk.run(&["spell", "check", &shown]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let lines: Vec<String> = stdout(&output).lines().map(str::to_owned).collect();
    let located: Vec<&str> = lines
        .iter()
        .map(|line| {
            line.strip_prefix(&format!("{shown}:"))
                .and_then(|rest| rest.split(':').next())
                .unwrap_or("")
        })
        .collect();
    assert_eq!(located, ["3", "8", "11"], "{lines:#?}");
    desk.assert_nothing_ran("check of a file with three findings");
}

#[test]
fn s1_check_without_a_file_scans_the_spells_folder_in_path_order() {
    // Q30: no argument checks the flat spells folder, path order then line order; an executable
    // with a good header and a clean Spell file are silent; an absent folder is silent and 0.
    let desk = Desk::new();
    let repo = desk.repository("repo");
    let spells = desk.spells();
    desk.file(
        &spells,
        "a.toml",
        "version = 1\nname = \"A\"\n\n[[steps]]\nkind = \"pain\"\ncommand = \"x\"\n",
    );
    desk.file(&spells, "b.toml", &clean(&desk, &repo));
    write_executable(
        &spells.join("c"),
        &format!("#!/bin/sh\n# agentlemancer: input \"\"\n{}\n", desk.mark()),
    );
    write_executable(&spells.join("d"), &format!("#!/bin/sh\n{}\n", desk.mark()));
    desk.file(&spells, "e.txt", "not a Spell\n");
    let output = desk.run(&["spell", "check"]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let printed = stdout(&output);
    let order: Vec<&str> = printed
        .lines()
        .filter_map(|line| {
            ["a.toml", "b.toml", "/c:", "/d:", "e.txt"]
                .into_iter()
                .find(|name| line.contains(name))
        })
        .collect();
    assert_eq!(order, ["a.toml", "/c:", "e.txt"], "{printed}");
    assert!(
        printed.lines().any(|line| line.contains("a.toml:5:")),
        "the unknown kind is located: {printed}"
    );
    desk.assert_nothing_ran("check of the spells folder");

    let empty = Desk::new();
    must(
        fs::remove_dir_all(empty.spells()),
        "removing the spells folder",
    );
    let output = empty.run(&["spell", "check"]);
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));
    assert_eq!(
        (stdout(&output), stderr(&output)),
        (String::new(), String::new())
    );
}

#[test]
fn s1_check_scan_skips_a_directory_and_refuses_other_non_regular_toml_names() {
    // Q3: discovery is today's — a real directory named `x.toml` is not listed at all
    // (`FilesystemSpellDirectory` skips directories); a symlink to a directory and a FIFO named `x.toml`
    // follow to something that is not a regular file and are today's refused row, said by the scan
    // without a line. An explicit FIFO argument is said at once and never read (no hang).
    let desk = Desk::new();
    let spells = desk.spells();
    must(fs::create_dir_all(spells.join("adir.toml")), "a directory");
    let target = desk.root().join("a-folder");
    must(fs::create_dir_all(&target), "a link target");
    must(
        std::os::unix::fs::symlink(&target, spells.join("blink.toml")),
        "a link to a directory",
    );
    let fifo = spells.join("cpipe.toml");
    let made = must(
        Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .status(),
        "mkfifo",
    );
    assert!(made.success(), "mkfifo");
    let output = desk.run(&["spell", "check"]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let printed = stdout(&output);
    assert!(
        !printed.contains("adir.toml"),
        "a directory is not listed: {printed}"
    );
    for name in ["blink.toml", "cpipe.toml"] {
        assert!(
            printed
                .lines()
                .any(|line| line.contains(name) && line.contains("is not a regular file")),
            "{name} is a refused row: {printed}"
        );
    }
    let output = desk.run(&["spell", "check", &fifo.to_string_lossy()]);
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    assert!(
        stdout(&output).contains("is not a regular file — a Spell is a file"),
        "{}",
        stdout(&output)
    );
    desk.assert_nothing_ran("check of non-regular names");
}

#[test]
fn s1_spell_takes_no_flags_and_a_missing_verb_is_a_usage_error() {
    // G22, Q29, Q30: no flags; usage errors exit 2 with the usage text.
    let desk = Desk::new();
    for args in [
        vec!["spell"],
        vec!["spell", "frobnicate"],
        vec!["spell", "check", "--verbose"],
        vec!["spell", "new"],
        vec!["spell", "new", "--force", "x"],
        vec!["spell", "new", "a", "b"],
    ] {
        let output = desk.run(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("agentlemancer spell check [<file>]"),
            "{args:?}: the usage names the verbs: {}",
            stderr(&output)
        );
    }
    assert!(
        fs::read_dir(desk.spells()).map_or(0, Iterator::count) == 0,
        "nothing was written"
    );
}

#[test]
fn s1_new_writes_a_passive_reference_exclusively_and_never_overwrites() {
    // S1 deliverable 5 (G22, Q29, Q31): the path on stdout, the folder created, every line a
    // comment, exclusive create; a second `new` refuses and changes no byte.
    let desk = Desk::new();
    must(
        fs::remove_dir_all(desk.spells()),
        "start without a spells folder",
    );
    let output = desk.run(&["spell", "new", "deploy"]);
    let path = desk.spells().join("deploy.toml");
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output), format!("{}\n", path.display()));
    let bytes = must(fs::read_to_string(&path), "the new file");
    assert!(
        bytes
            .lines()
            .all(|line| line.is_empty() || line.starts_with('#')),
        "no active line: {bytes}"
    );
    assert!(bytes.ends_with('\n'), "one final newline");
    let mode = must(fs::metadata(&path), "metadata").permissions();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&mode) & 0o111,
        0,
        "a Spell file is never executable"
    );

    let again = desk.run(&["spell", "new", "deploy"]);
    assert_eq!(again.status.code(), Some(1), "{}", stderr(&again));
    assert!(
        stderr(&again).contains("already exists — nothing was written"),
        "{}",
        stderr(&again)
    );
    assert_eq!(must(fs::read_to_string(&path), "unchanged"), bytes);

    let checked = desk.run(&["spell", "check", &path.to_string_lossy()]);
    assert_eq!(checked.status.code(), Some(1));
    assert!(
        stdout(&checked).contains("version is missing"),
        "the untouched reference is not yet a Spell: {}",
        stdout(&checked)
    );
    desk.assert_nothing_ran("spell new");
}

#[test]
fn s1_new_reference_example_is_a_spell_file_that_checks_clean() {
    // Q31: the reference's example, uncommented, is a Spell file the checker passes.
    let desk = Desk::new();
    let output = desk.run(&["spell", "new", "example"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let bytes = must(
        fs::read_to_string(desk.spells().join("example.toml")),
        "the reference",
    );
    // EDITED (Arc 22 slice 2): the reference holds two examples now; the first is read
    // from its `# version = 1` to the next `# ──` heading.
    let example: String = bytes
        .lines()
        .skip_while(|line| !line.starts_with("# ── Example"))
        .skip(1)
        .skip_while(|line| *line != "# version = 1")
        .take_while(|line| !line.starts_with("# ──"))
        .flat_map(|line| {
            [
                line.strip_prefix("# ")
                    .or_else(|| line.strip_prefix('#'))
                    .unwrap_or(line),
                "\n",
            ]
        })
        .collect();
    assert!(
        example.contains("version = 1"),
        "an example exists: {bytes}"
    );
    let path = desk.file(&desk.root().join("drafts"), "example.toml", &example);
    let checked = desk.run(&["spell", "check", &path.to_string_lossy()]);
    assert_eq!(
        (checked.status.code(), stdout(&checked)),
        (Some(0), String::new()),
        "{example}"
    );
}

#[test]
fn s1_new_refuses_an_unsafe_name_and_writes_nothing() {
    // Q29: a safe literal basename only.
    let desk = Desk::new();
    for name in [
        "../escape",
        "a/b",
        "x.toml",
        ".hidden",
        "",
        "x y",
        &"n".repeat(65),
    ] {
        let output = desk.run(&["spell", "new", name]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{name:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains("is not a")
                && (stderr(&output).contains("Spell name")
                    || stderr(&output).contains("script name")),
            "{name:?}: {}",
            stderr(&output)
        );
    }
    assert_eq!(fs::read_dir(desk.spells()).map_or(0, Iterator::count), 0);
    assert!(!desk.root().join("escape.toml").exists());
}

/// `agentlemancer doctor`'s `== Spellbook ==` lines.
fn spellbook_section(desk: &Desk) -> Vec<String> {
    let output = desk.run(&["doctor"]);
    stdout(&output)
        .lines()
        .skip_while(|line| line.trim() != "== Spellbook ==" && line.trim() != "== Scripts ==")
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

#[test]
fn s1_a1_doctor_shows_spell_files_from_the_shared_checker_and_executables_unchanged() {
    // Q32, S1-A1 (doctor), S1-A7 (executable rows byte for byte), "never executing a subject".
    let desk = Desk::new();
    let repo = desk.repository("repo");
    let spells = desk.spells();
    desk.file(&spells, "ok.toml", &clean(&desk, &repo));
    desk.file(
        &spells,
        "bad.toml",
        &format!(
            "version = 1\nname = \"Bad\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"{}\"\ncomand = \"x\"\n",
            desk.mark()
        ),
    );
    write_executable(
        &spells.join("plain"),
        &format!("#!/bin/sh\n{}\n", desk.mark()),
    );
    let lines = spellbook_section(&desk);
    let row = |prefix: &str| {
        lines
            .iter()
            .position(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("a row {prefix:?}: {lines:#?}"))
    };
    assert_eq!(
        lines[row("Spell: ok.toml ")],
        "Spell: ok.toml (Clean) — castable, no key, glyph ✧ (none set), 3 steps, takes 2 inputs"
    );
    let bad = row("Spell: bad.toml ");
    assert_eq!(
        lines[bad],
        "Spell: bad.toml (Bad) — not castable: 1 problem; no key, glyph ✧ (none set)"
    );
    assert!(
        lines[bad + 1].starts_with("  bad.toml:7: unknown field `comand` in step 1 (run)"),
        "{lines:#?}"
    );
    assert_eq!(
        lines[row("Spell: plain ")],
        "Spell: plain (plain) — castable"
    );
    desk.assert_nothing_executed("doctor");
}

#[test]
fn s1_a1_doctor_speaks_the_plain_presentation() {
    // Q32 in both presentations: plain says script / ready to send / can't be sent.
    let desk = Desk::new();
    let repo = desk.repository("repo");
    must(
        fs::write(
            desk.config().join("config.toml"),
            "[theme]\nmode = \"plain\"\n",
        ),
        "config",
    );
    desk.file(&desk.spells(), "ok.toml", &clean(&desk, &repo));
    desk.file(
        &desk.spells(),
        "bad.toml",
        "version = 1\nname = \"Bad\"\n\n[[steps]]\nkind = \"pain\"\ncommand = \"x\"\n",
    );
    let lines = spellbook_section(&desk);
    assert!(
        lines.contains(
            &"script: ok.toml (Clean) — ready to send, no key, glyph ✧ (none set), 3 steps, asks for 2 inputs".to_owned()
        ),
        "{lines:#?}"
    );
    assert!(
        lines.contains(
            &"script: bad.toml (Bad) — can't be sent: 1 problem; no key, glyph ✧ (none set)"
                .to_owned()
        ),
        "{lines:#?}"
    );
    desk.assert_nothing_executed("doctor, plain");
}
