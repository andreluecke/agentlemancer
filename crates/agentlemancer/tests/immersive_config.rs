//! Arc 20 slice 4, acceptance A1 (P4.1): `[theme] mode` and the `[theme.harnesses.cc|oc|om]`
//! class/avatar customization, through the **built binary** (ADR-0051).
//!
//! Two consumers of the one resolved config are read: `agentlemancer doctor` (its `== Config ==` rows
//! and its own Words-routed prose — `(no Cards)` in the necromancer words, `(no rows)` in the plain
//! ones) and the cockpit's startup, which writes every config notice to stderr before it asks for a
//! terminal (`run.rs`: `Shell::open` before `TerminalSession::init`): started with no tty it prints them
//! and exits, which is the "notices" half of "notices and doctor agree".
//!
//! Hermetic: `env_clear`, then `HOME`, the XDG dirs, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR`
//! and (unless a test is about the location) `AGENTLEMANCER_CONFIG_DIR` inside this test's temp dir,
//! and a `PATH` holding only `ps` and `git`: no mux is asked, no root of the operator's is read.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a test's failed `unwrap` or setup `panic!` is its failure"
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use agentlemancer_e2e::bounded::run_bounded;

/// The invalid-mode notice's words (ADR-0051).
const INVALID_MODE: &str = "invalid theme mode; using immersive";

/// The doctor prose of an empty estate in each vocabulary (`doctor.rs`'s Derived section).
const NECROMANCER_EMPTY: &str = "(no Cards)";
const PLAIN_EMPTY: &str = "(no rows)";

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// One private home: every root the binary may read is inside it.
struct Home {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

/// Where the binary is told its config dir is.
enum ConfigDir {
    /// `AGENTLEMANCER_CONFIG_DIR` = this home's `config` (absolute).
    Override,
    /// `AGENTLEMANCER_CONFIG_DIR` unset: `$XDG_CONFIG_HOME/agentlemancer`.
    Xdg,
    /// `AGENTLEMANCER_CONFIG_DIR` set to a relative path (ignored by the rule): XDG's.
    Relative,
}

/// What one cockpit start said on stderr, and how it ended.
struct Startup {
    stderr: String,
    success: bool,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in ["ps", "git"] {
            if let Some(real) = which(tool) {
                std::os::unix::fs::symlink(real, bin.join(tool)).unwrap();
            }
        }
        for sub in [
            "config",
            "xdg-config/agentlemancer",
            "xdg-data",
            "data",
            "omp",
        ] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        Self { _dir: dir, root }
    }

    /// The override config file (`AGENTLEMANCER_CONFIG_DIR`).
    fn config_path(&self) -> PathBuf {
        self.root.join("config/config.toml")
    }

    /// The XDG config file.
    fn xdg_config_path(&self) -> PathBuf {
        self.root.join("xdg-config/agentlemancer/config.toml")
    }

    fn write_config(&self, toml: &str) {
        fs::write(self.config_path(), toml).unwrap();
    }

    fn command(&self, dir: &ConfigDir) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .env_clear()
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", self.root.join("xdg-config"))
            .env("XDG_DATA_HOME", self.root.join("xdg-data"))
            .env("PI_CODING_AGENT_DIR", self.root.join("omp"))
            .env("AGENTLEMANCER_DATA_DIR", self.root.join("data"))
            .env("PATH", self.root.join("bin"))
            .current_dir(&self.root)
            .stdin(Stdio::null());
        match dir {
            ConfigDir::Override => {
                command.env("AGENTLEMANCER_CONFIG_DIR", self.root.join("config"));
            }
            ConfigDir::Xdg => {}
            ConfigDir::Relative => {
                command.env("AGENTLEMANCER_CONFIG_DIR", "config");
            }
        }
        command
    }

    /// `agentlemancer doctor`'s report (stdout), with stderr appended after a marker line.
    fn doctor_in(&self, dir: &ConfigDir) -> (String, String) {
        let mut command = self.command(dir);
        command.arg("doctor");
        let output = run(command, "agentlemancer doctor");
        (
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    fn doctor(&self) -> String {
        self.doctor_in(&ConfigDir::Override).0
    }

    /// The cockpit started with no terminal: its startup notices on stderr, then its refusal to draw.
    fn startup(&self) -> Startup {
        let output = run(self.command(&ConfigDir::Override), "the cockpit's startup");
        Startup {
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            success: output.status.success(),
        }
    }
}

/// How long a child of this file may take; far past any observed run, so only a hang reaches it.
const CHILD_DEADLINE: Duration = Duration::from_secs(120);

/// Runs `command` to completion under [`CHILD_DEADLINE`] (`agentlemancer_e2e::bounded::run_bounded`:
/// its own process group, output drained while it runs, the group killed and reaped on expiry and
/// on every path), keeping the cleared environment, private roots and null stdin `command` has.
fn run(command: Command, what: &str) -> Output {
    run_bounded(command, what, CHILD_DEADLINE).unwrap()
}

/// The values of every row of `report` labelled `label` (`<label>:` then the value, padding free).
fn rows(report: &str, label: &str) -> Vec<String> {
    let head = format!("{label}:");
    report
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix(&head))
        .map(|value| value.trim().to_owned())
        .collect()
}

/// The one row labelled `label`.
fn row(report: &str, label: &str) -> String {
    let found = rows(report, label);
    assert_eq!(
        found.len(),
        1,
        "exactly one `{label}:` row expected, found {found:?} in:\n{report}"
    );
    found.into_iter().next().unwrap()
}

/// The theme notices the cockpit wrote to stderr for `config`: the text after
/// `agentlemancer: <config path>: `, for every notice of the three kinds.
fn stderr_notices(stderr: &str, config: &Path) -> Vec<String> {
    let prefix = format!("agentlemancer: {}: ", config.display());
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix(&prefix))
        .filter(|text| {
            text.starts_with("invalid theme mode")
                || text.starts_with("invalid theme customization")
                || text.starts_with("unknown theme customization")
        })
        .map(str::to_owned)
        .collect()
}

/// Asserts the cockpit's startup notices and doctor's `theme notice:` rows say the same, in order,
/// and returns them.
fn notices_agree(home: &Home) -> Vec<String> {
    let startup = home.startup();
    assert!(
        !startup.success,
        "the cockpit has no terminal here and must not report success:\n{}",
        startup.stderr
    );
    let said = stderr_notices(&startup.stderr, &home.config_path());
    let report = home.doctor();
    let rowed = rows(&report, "theme notice");
    assert_eq!(
        said, rowed,
        "the startup notices and doctor's rows disagree\nstderr:\n{}\ndoctor:\n{report}",
        startup.stderr
    );
    said
}

/// The mode, words and the doctor's own prose agree on `mode` (`"plain"` or `"immersive"`).
fn assert_presentation(report: &str, mode: &str) {
    assert_eq!(row(report, "theme mode"), mode, "{report}");
    let (words, empty, other) = match mode {
        "plain" => ("plain", PLAIN_EMPTY, NECROMANCER_EMPTY),
        "immersive" => ("necromancer", NECROMANCER_EMPTY, PLAIN_EMPTY),
        other => panic!("test setup: no mode {other}"),
    };
    assert_eq!(row(report, "theme words"), words, "{report}");
    assert!(
        report.contains(empty) && !report.contains(other),
        "doctor's own prose speaks the {words} words ({empty}):\n{report}"
    );
}

// ---- the mode -------------------------------------------------------------------------------

#[test]
fn p4_1_an_absent_mode_is_immersive_with_no_notice() {
    // No file at all, then a file without `[theme]`, then a `[theme]` without `mode`.
    for config in [
        None,
        Some("hints = \"never\"\n"),
        Some("[theme]\nname = \"votive\"\n"),
    ] {
        let home = Home::new();
        if let Some(text) = config {
            home.write_config(text);
        }
        let report = home.doctor();
        assert_presentation(&report, "immersive");
        assert!(
            rows(&report, "theme refusal").is_empty(),
            "an absent mode is no refusal:\n{report}"
        );
        assert_eq!(notices_agree(&home), Vec::<String>::new(), "{config:?}");
    }
}

#[test]
fn p4_1_plain_and_immersive_are_taken_as_written() {
    for mode in ["plain", "immersive"] {
        let home = Home::new();
        home.write_config(&format!("[theme]\nmode = \"{mode}\"\n"));
        let report = home.doctor();
        assert_presentation(&report, mode);
        assert!(rows(&report, "theme refusal").is_empty(), "{report}");
        assert_eq!(notices_agree(&home), Vec::<String>::new(), "{mode}");
    }
}

#[test]
fn p4_1_an_invalid_mode_is_immersive_with_its_notice_and_refusal_row() {
    // Unknown strings (case-sensitive), and every wrong TOML type.
    for value in [
        "\"Plain\"",
        "\"loud\"",
        "\"\"",
        "true",
        "3",
        "1.5",
        "[\"plain\"]",
        "{ kind = \"plain\" }",
        "1979-05-27",
    ] {
        let home = Home::new();
        home.write_config(&format!("[theme]\nmode = {value}\n"));
        let report = home.doctor();
        assert_presentation(&report, "immersive");
        let refusal = row(&report, "theme refusal");
        assert!(
            refusal.contains("theme.mode") && refusal.contains("plain, immersive"),
            "the refusal names the key and the accepted values ({value}): {refusal}"
        );
        assert!(
            rows(&report, "theme.setting").is_empty(),
            "the mode's refusal is said once, as its own row, not also as theme.setting:\n{report}"
        );
        assert_eq!(
            notices_agree(&home),
            vec![INVALID_MODE.to_owned()],
            "{value}"
        );
    }
}

// ---- the former lexicon table -----------------------------------------------------------------

#[test]
fn a_lexicon_table_is_reported_as_an_unknown_key_and_chooses_nothing() {
    // `[lexicon]` is no longer read (ADR-0051, amendment 2026-12-03): the theme controls the
    // words, no theme notice is said, and the table is listed like any other unknown key.
    for (config, mode) in [
        (
            "[theme]\nmode = \"plain\"\n[lexicon]\nwords = \"necromancer\"\n",
            "plain",
        ),
        ("[lexicon]\nwords = \"plain\"\n", "immersive"),
    ] {
        let home = Home::new();
        home.write_config(config);
        let report = home.doctor();
        assert_presentation(&report, mode);
        assert!(
            report.contains("unknown keys:\n  lexicon\n"),
            "{config:?}:\n{report}"
        );
        assert!(rows(&report, "lexicon.words").is_empty(), "{report}");
        assert_eq!(notices_agree(&home), Vec::<String>::new(), "{config:?}");
    }
}

// ---- location, precedence and the orthogonal keys ---------------------------------------------

#[test]
fn p4_1_the_config_is_found_where_it_always_was() {
    let home = Home::new();
    home.write_config("[theme]\nmode = \"plain\"\n");
    fs::write(home.xdg_config_path(), "[theme]\nmode = \"immersive\"\n").unwrap();
    // An absolute override wins over XDG.
    assert_presentation(&home.doctor_in(&ConfigDir::Override).0, "plain");
    // Unset: XDG's.
    assert_presentation(&home.doctor_in(&ConfigDir::Xdg).0, "immersive");
    // A relative override is not used: XDG's again.
    assert_presentation(&home.doctor_in(&ConfigDir::Relative).0, "immersive");
}

#[test]
fn p4_1_palette_tier_and_per_state_read_the_same_in_both_modes() {
    let mut seen = Vec::new();
    for mode in ["plain", "immersive"] {
        let home = Home::new();
        home.write_config(&format!(
            "[theme]\nmode = \"{mode}\"\nname = \"votive\"\ntier = \"ascii\"\nper_state = false\n"
        ));
        let report = home.doctor();
        assert_presentation(&report, mode);
        let keys = [
            "theme.name",
            "theme.tier",
            "theme.per_state",
            "theme.loaded",
        ]
        .map(|label| row(&report, label));
        assert!(keys[0].starts_with("votive"), "{report}");
        assert!(keys[1].starts_with("ascii"), "{report}");
        assert!(keys[2].starts_with("false"), "{report}");
        assert!(keys[3].starts_with("ok"), "{report}");
        seen.push(keys);
    }
    assert_eq!(seen[0], seen[1], "the mode changes none of them");
}

#[test]
fn p4_1_a_restart_that_changes_only_the_mode_changes_the_presentation() {
    let home = Home::new();
    let config = |mode: &str| {
        format!(
            "hints = \"never\"\n[theme]\nname = \"seance\"\nmode = \"{mode}\"\n\
             [list]\ndead = \"hidden\"\n[theme.harnesses.oc]\nclass = \"the Tinker\"\n"
        )
    };
    home.write_config(&config("immersive"));
    let first = home.doctor();
    assert_presentation(&first, "immersive");
    home.write_config(&config("plain"));
    let second = home.doctor();
    assert_presentation(&second, "plain");
    // Everything else the config section reports is the same, but for the mode, the words and the
    // decoration's activity.
    let config_rows = |report: &str| -> Vec<String> {
        report
            .lines()
            .skip_while(|line| line.trim() != "== Config ==")
            .skip(1)
            .take_while(|line| !line.starts_with("=="))
            .filter(|line| {
                let line = line.trim_start();
                !line.starts_with("theme mode:")
                    && !line.starts_with("theme words:")
                    && !line.starts_with("class ")
                    && !line.starts_with("avatar ")
            })
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(config_rows(&first), config_rows(&second));
    assert_eq!(row(&first, "class oc"), "the Tinker");
    assert_eq!(row(&second, "class oc"), "the Tinker (inactive in plain)");
    assert_eq!(notices_agree(&home), Vec::<String>::new());
}

// ---- class and avatar -----------------------------------------------------------------------

/// The shipped decoration of each harness.
const SHIPPED: [(&str, &str, &str); 3] = [
    ("cc", "the Scribe", "scribe"),
    ("oc", "the Bone Artificer", "bone-artificer"),
    ("om", "the Wisp", "wisp"),
];

#[test]
fn p4_1_an_omitted_customization_reads_the_shipped_defaults_in_both_modes() {
    for mode in ["plain", "immersive"] {
        let home = Home::new();
        home.write_config(&format!("[theme]\nmode = \"{mode}\"\n"));
        let report = home.doctor();
        let suffix = if mode == "plain" {
            " (inactive in plain)"
        } else {
            ""
        };
        for (harness, class, avatar) in SHIPPED {
            assert_eq!(
                row(&report, &format!("class {harness}")),
                format!("{class}{suffix}")
            );
            assert_eq!(
                row(&report, &format!("avatar {harness}")),
                format!("{avatar}{suffix}")
            );
            let none: Vec<String> = Vec::new();
            assert_eq!(rows(&report, &format!("class {harness} refusal")), none);
            assert_eq!(rows(&report, &format!("avatar {harness} refusal")), none);
        }
    }
}

#[test]
fn p4_1_valid_classes_and_avatars_are_taken_trimmed_and_whole() {
    let sixty_four = "é".repeat(64);
    let home = Home::new();
    home.write_config(&format!(
        "[theme.harnesses.cc]\nclass = \"  Keeper of Scrolls \\t\"\navatar = \"tomb\"\n\
         [theme.harnesses.oc]\nclass = \"{sixty_four}\"\navatar = \"necromancer\"\n\
         [theme.harnesses.om]\nclass = \"Ghost ☾ of the Shell\"\n"
    ));
    let report = home.doctor();
    assert_eq!(row(&report, "class cc"), "Keeper of Scrolls");
    assert_eq!(row(&report, "avatar cc"), "tomb");
    assert_eq!(
        row(&report, "class oc"),
        sixty_four,
        "64 multibyte scalars are a class"
    );
    assert_eq!(row(&report, "avatar oc"), "necromancer");
    assert_eq!(row(&report, "class om"), "Ghost ☾ of the Shell");
    assert_eq!(
        row(&report, "avatar om"),
        "wisp",
        "an omitted sibling is shipped"
    );
    assert_eq!(notices_agree(&home), Vec::<String>::new());
}

/// The invalid fields: (the field written, the reason's words, the valid sibling written beside
/// it).
fn invalid_fields() -> Vec<(String, &'static str, String)> {
    let sixty_five = "é".repeat(65);
    let class = |field: String, reason| (field, reason, "avatar = \"tomb\"".to_owned());
    let avatar = |field: &str, reason| (field.to_owned(), reason, "class = \"Keeper\"".to_owned());
    vec![
        class("class = \"\"".into(), "empty"),
        class("class = \"  \\t \"".into(), "empty"),
        class(
            format!("class = \"{sixty_five}\""),
            "65 characters; at most 64",
        ),
        class("class = \"bell\\u0007ringer\"".into(), "control character"),
        class("class = \"two\\nlines\"".into(), "control character"),
        class("class = \"a\\u0085b\"".into(), "control character"),
        class("class = 7".into(), "not a string"),
        class("class = [\"x\"]".into(), "not a string"),
        avatar("avatar = \"Scribe\"", "is not one of"),
        avatar("avatar = \"scribe \"", "is not one of"),
        avatar("avatar = \"dragon\"", "is not one of"),
        avatar("avatar = \"/home/u/art.png\"", "is not one of"),
        avatar("avatar = 1", "not a string"),
    ]
}

#[test]
fn p4_1_an_invalid_field_falls_back_alone_and_says_so() {
    let cases = invalid_fields();
    for (harness, class, avatar) in SHIPPED {
        for (field, reason, sibling) in &cases {
            let home = Home::new();
            home.write_config(&format!(
                "[theme.harnesses.{harness}]\n{field}\n{sibling}\n"
            ));
            let report = home.doctor();
            let (bad, good) = if field.starts_with("class") {
                ("class", "avatar")
            } else {
                ("avatar", "class")
            };
            let shipped = if bad == "class" { class } else { avatar };
            assert_eq!(
                row(&report, &format!("{bad} {harness}")),
                shipped,
                "{harness} {field}: the field falls back to its own default"
            );
            let refusal = row(&report, &format!("{bad} {harness} refusal"));
            assert!(
                refusal.contains(reason),
                "{harness} {field}: the refusal says {reason:?}: {refusal}"
            );
            let kept = if good == "avatar" { "tomb" } else { "Keeper" };
            assert_eq!(
                row(&report, &format!("{good} {harness}")),
                kept,
                "{harness} {field}: the valid sibling survives"
            );
            assert_eq!(
                rows(&report, &format!("{good} {harness} refusal")),
                Vec::<String>::new()
            );
            for (other, other_class, other_avatar) in SHIPPED {
                if other != harness {
                    assert_eq!(row(&report, &format!("class {other}")), other_class);
                    assert_eq!(row(&report, &format!("avatar {other}")), other_avatar);
                }
            }
            assert_eq!(
                notices_agree(&home),
                vec![format!(
                    "invalid theme customization theme.harnesses.{harness}.{bad}; using default"
                )],
                "{harness} {field}"
            );
        }
    }
}

#[test]
fn p4_1_an_unknown_harness_or_field_is_ignored_with_a_diagnostic() {
    let home = Home::new();
    home.write_config(
        "[theme.harnesses.cc]\ncolour = \"red\"\nclass = \"Keeper\"\n\
         [theme.harnesses.xx]\nclass = \"the Stranger\"\n",
    );
    let report = home.doctor();
    assert_eq!(
        row(&report, "class cc"),
        "Keeper",
        "a known field beside an unknown one"
    );
    assert_eq!(row(&report, "avatar cc"), "scribe");
    assert!(
        rows(&report, "class xx").is_empty(),
        "no harness `xx`:\n{report}"
    );
    assert_eq!(
        row(&report, "unknown keys"),
        "(none)",
        "the customization's unknowns are its own notices, said once:\n{report}"
    );
    assert_eq!(
        notices_agree(&home),
        vec![
            "unknown theme customization theme.harnesses.cc.colour; ignored".to_owned(),
            "unknown theme customization theme.harnesses.xx; ignored".to_owned(),
        ]
    );
}

#[test]
fn p4_1_a_customization_table_of_the_wrong_shape_falls_back_whole() {
    for (config, path) in [
        ("[theme]\nharnesses = \"cc\"\n", "theme.harnesses"),
        (
            "[theme.harnesses]\ncc = 3\noc = { class = \"the Tinker\" }\n",
            "theme.harnesses.cc",
        ),
    ] {
        let home = Home::new();
        home.write_config(config);
        let report = home.doctor();
        assert_eq!(row(&report, "class cc"), "the Scribe", "{config:?}");
        assert_eq!(row(&report, "avatar cc"), "scribe", "{config:?}");
        if path == "theme.harnesses.cc" {
            assert_eq!(
                row(&report, "class oc"),
                "the Tinker",
                "a sibling harness survives"
            );
        }
        assert_eq!(
            notices_agree(&home),
            vec![format!("invalid theme customization {path}; using default")],
            "{config:?}"
        );
    }
}

// ---- hostile values -------------------------------------------------------------------------

#[test]
fn p4_1_hostile_keys_values_and_classes_reach_stderr_and_doctor_inert() {
    let home = Home::new();
    // A valid class holding a bidi override (a format character, not a control): taken, drawn inert.
    // A mode and an avatar holding escape sequences, and an unknown harness key spelling one.
    home.write_config(
        "[theme]\nmode = \"\\u001b]0;pwned\\u0007\"\n\
         [theme.harnesses.cc]\nclass = \"\\u202eevil\"\navatar = \"\\u001b[31mtomb\"\n\
         [theme.harnesses.\"x\\u001b[2Jy\"]\nclass = \"z\"\n",
    );
    let (report, doctor_stderr) = home.doctor_in(&ConfigDir::Override);
    let startup = home.startup();
    for (what, text) in [
        ("doctor's report", report.as_str()),
        ("doctor's stderr", doctor_stderr.as_str()),
        ("the cockpit's stderr", startup.stderr.as_str()),
    ] {
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{7}') && !text.contains('\u{202e}'),
            "{what} holds a raw control or bidi character:\n{text:?}"
        );
    }
    assert_presentation(&report, "immersive");
    assert_eq!(
        row(&report, "class cc"),
        "<U+202E>evil",
        "a format character is valid, inert"
    );
    assert_eq!(row(&report, "avatar cc"), "scribe");
    let notices = notices_agree(&home);
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(notices[0], INVALID_MODE);
    assert_eq!(
        notices[1],
        "invalid theme customization theme.harnesses.cc.avatar; using default"
    );
    assert!(
        notices[2].starts_with("unknown theme customization theme.harnesses.x<U+001B>"),
        "the unknown key is named inert: {:?}",
        notices[2]
    );
}

/// Round-2 F-1: the playground (`gentle-qa up`) gates on a first frame whose footer is the hint or a
/// standing notice. Every theme notice the **built binary** really says — an invalid
/// mode, an invalid and an unknown customization at every depth the config
/// can name — must read ready, at the pane's one-line width and wrapped to 22 characters, or a
/// `gentle-qa up` that raises it times out although the sidebar is up.
#[test]
fn the_playground_reads_every_notice_the_binary_says_as_a_ready_first_frame() {
    use agentlemancer_e2e::playground::footer_is_ready;
    let configs = [
        "[theme]\nmode = \"loud\"\n",
        "[theme.harnesses.cc]\navatar = \"nope\"\nclass = 3\n",
        "[theme.harnesses.xx]\nclass = \"a\"\n[theme.harnesses.om]\ncolour = \"red\"\n",
        "[theme]\nharnesses = \"cc\"\n",
    ];
    let mut kinds = std::collections::BTreeSet::new();
    for config in configs {
        let home = Home::new();
        home.write_config(config);
        let notices = stderr_notices(&home.startup().stderr, &home.config_path());
        assert!(!notices.is_empty(), "{config:?} says nothing");
        for notice in notices {
            let kind: Vec<&str> = notice.split_whitespace().take(3).collect();
            kinds.insert(kind.join(" "));
            let one_line = format!("some card rows\n\n  ! {notice}\n");
            assert!(footer_is_ready(&one_line), "{one_line}");
            let letters: Vec<char> = format!("! {notice}").chars().collect();
            let mut wrapped = String::new();
            for row in letters.chunks(22) {
                wrapped.push_str("  ");
                wrapped.extend(row);
                wrapped.push('\n');
            }
            assert!(footer_is_ready(&wrapped), "{wrapped}");
        }
    }
    assert_eq!(
        kinds.len(),
        3,
        "each of the three kinds was exercised: {kinds:?}"
    );
}
