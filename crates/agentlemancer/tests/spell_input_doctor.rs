//! Arc 19 slice 4 acceptance, the Spell header through the built `agentlemancer doctor` (`ADR-0045`;
//! H0–H6; A7, A9): doctor's
//! Spellbook rows say which Spells take input and with what label; a malformed, over-long, empty,
//! repeated or unknown header is a diagnostic, never a castable row; a hostile label is printed
//! inert; a header past line 16 or past the first 4096 bytes is not read; and no Spell is executed
//! to read its header.
//!
//! Hermetic: every root (`HOME`, `XDG_*`, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR`,
//! `AGENTLEMANCER_CONFIG_DIR`) is a temp dir; `PATH` holds only this test's own `bin`: a `wezterm`
//! stand-in listing no pane and the real `git` linked in. Every Spell, if it ever ran, would touch a
//! marker file the tests assert stays absent. No test sleeps.

#![cfg(unix)]

use std::fmt::Debug;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A temp desk with a spells folder under its own config dir.
struct Desk {
    home: TempDir,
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
        must(
            fs::create_dir_all(home.path().join("config").join("spells")),
            "spells",
        );
        let desk = Self { home };
        desk.prove_the_marker_witness();
        desk
    }

    /// The command a Spell body runs to leave its mark: a shell redirection, since the doctor's
    /// `PATH` holds only `git` and `wezterm` and no external `touch` can run under it.
    fn mark(&self, name: &str) -> String {
        format!(": > '{}'", self.marker(name).display())
    }

    /// Proves, in the environment `agentlemancer doctor` runs in (an empty environment but the same
    /// `PATH`), that a body made of `mark` does leave its marker, so a marker's absence in the
    /// tests below can only mean the Spell was never executed.
    fn prove_the_marker_witness(&self) {
        let witness = self.root().join("witness.sh");
        write_executable(&witness, &format!("#!/bin/sh\n{}\n", self.mark("witness")));
        let status = must(
            Command::new("/bin/sh")
                .arg(&witness)
                .env_clear()
                .env("PATH", self.root().join("bin"))
                .status(),
            "running the witness",
        );
        assert!(status.success(), "the marker witness must run: {status:?}");
        assert!(
            self.marker("witness").exists(),
            "the marker witness left no marker under the doctor's PATH"
        );
    }

    fn root(&self) -> &Path {
        self.home.path()
    }

    /// Writes the Spell `name`: `#!/bin/sh`, then `head` (each line as given, joined by `\n`),
    /// then a body that touches its marker if it is ever executed.
    fn spell(&self, name: &str, head: &[&str]) {
        let body = format!("#!/bin/sh\n{}\n{}\n", head.join("\n"), self.mark(name));
        write_executable(&self.root().join("config").join("spells").join(name), &body);
    }

    /// Writes the Spell `name` with exactly `body` (which opens with its own `#!`).
    fn raw_spell(&self, name: &str, body: &str) {
        write_executable(&self.root().join("config").join("spells").join(name), body);
    }

    /// Where a Spell that ran would leave its mark.
    fn marker(&self, name: &str) -> PathBuf {
        self.root().join(format!("ran-{name}"))
    }

    /// `agentlemancer doctor`'s `== Spellbook ==` lines, and its whole stdout.
    fn spellbook_section(&self) -> (Vec<String>, String) {
        let output = must(
            Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
                .arg("doctor")
                .current_dir(self.root())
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
        let report = String::from_utf8_lossy(&output.stdout).into_owned();
        let lines = report
            .lines()
            .skip_while(|line| line.trim() != "== Spellbook ==")
            .skip(1)
            .take_while(|line| !line.starts_with("=="))
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
        (lines, report)
    }
}

/// The doctor row of the Spell `name`: `Spell: <name> …`.
fn row<'a>(lines: &'a [String], name: &str) -> &'a str {
    let prefix = format!("Spell: {name} ");
    lines
        .iter()
        .map(String::as_str)
        .find(|line| line.starts_with(&prefix))
        .unwrap_or_else(|| panic!("a doctor row for {name}: {lines:#?}"))
}

#[test]
fn doctor_says_which_spells_take_input() {
    // A7: "the Spellbook's entry and `gentle doctor`'s Spell rows say which Spells take input".
    let desk = Desk::new();
    desk.spell("ticket", &["# agentlemancer: input \"Ticket or URL\""]);
    desk.spell("plain", &["# an ordinary comment"]);

    let (lines, report) = desk.spellbook_section();
    assert_eq!(
        row(&lines, "ticket"),
        "Spell: ticket (ticket) — castable, takes input \"Ticket or URL\"",
        "{report}"
    );
    assert_eq!(
        row(&lines, "plain"),
        "Spell: plain (plain) — castable",
        "a Spell without the header is unchanged: {report}"
    );
    for name in ["ticket", "plain"] {
        assert!(
            !desk.marker(name).exists(),
            "{name} was executed to read its header"
        );
    }
}

#[test]
fn a_malformed_or_over_long_header_is_a_diagnostic_and_a_hostile_label_is_inert() {
    // A9: an unreadable, malformed or over-long header is a visible diagnostic, never a guess and
    // never a cast; the label is foreign text, printed only through the inert boundary.
    let desk = Desk::new();
    desk.spell("bad", &["# agentlemancer: input Ticket"]);
    desk.spell("future", &["# agentlemancer: inputs \"Ticket\""]);
    desk.spell("empty", &["# agentlemancer: input \"\""]);
    let long = "x".repeat(65);
    let longest = "y".repeat(64);
    desk.spell("long", &[&format!("# agentlemancer: input \"{long}\"")]);
    desk.spell(
        "longest",
        &[&format!("# agentlemancer: input \"{longest}\"")],
    );
    desk.spell(
        "twice",
        &[
            "# agentlemancer: input \"Ticket\"",
            "# agentlemancer: input \"Again\"",
        ],
    );
    desk.spell("crlf", &["# agentlemancer: input \"Ticket\"\r"]);
    desk.spell(
        "hostile",
        &["# agentlemancer: input \"x\u{1b}[31my\u{202e}z\""],
    );

    let (lines, report) = desk.spellbook_section();
    for (name, says) in [
        (
            "bad",
            "cannot start: line 2 is not `# agentlemancer: input \"<label>\"`",
        ),
        (
            "future",
            "cannot start: line 2 is not `# agentlemancer: input \"<label>\"`",
        ),
        ("empty", "cannot start: line 2's input label is empty"),
        (
            "long",
            "cannot start: line 2's input label is 65 characters long, more than 64",
        ),
        (
            "twice",
            "cannot start: lines 2 and 3 are both agentlemancer headers",
        ),
    ] {
        let found = row(&lines, name);
        assert!(
            found.contains(says) && !found.contains("castable"),
            "{name}'s header is a diagnostic saying {says:?}, never a castable row: {found:?}\n\
             {report}"
        );
    }
    assert_eq!(
        row(&lines, "longest"),
        format!("Spell: longest (longest) — castable, takes input \"{longest}\""),
        "64 characters is the bound, inclusive: {report}"
    );
    assert_eq!(
        row(&lines, "crlf"),
        "Spell: crlf (crlf) — castable, takes input \"Ticket\"",
        "one trailing CR is stripped: {report}"
    );
    assert_eq!(
        row(&lines, "hostile"),
        "Spell: hostile (hostile) — castable, takes input \"x<U+001B>[31my<U+202E>z\"",
        "{report}"
    );
    assert!(
        !report.contains('\u{1b}') && !report.contains('\u{202e}'),
        "no raw control or bidi character reaches the terminal: {report:?}"
    );
    for name in [
        "bad", "future", "empty", "long", "longest", "twice", "crlf", "hostile",
    ] {
        assert!(
            !desk.marker(name).exists(),
            "{name} was executed to read its header"
        );
    }
}

#[test]
fn a_header_line_past_line_sixteen_is_not_read_and_no_spell_is_executed_to_read_it() {
    // Lines 1–16 of the first 4096 bytes, at column 0; anything else is not a header.
    let desk = Desk::new();
    let fourteen: Vec<String> = (2..=15).map(|n| format!("# comment {n}")).collect();
    let mut early: Vec<&str> = fourteen.iter().map(String::as_str).collect();
    early.push("# agentlemancer: input \"On sixteen\"");
    desk.spell("early", &early);
    let mut late: Vec<&str> = fourteen.iter().map(String::as_str).collect();
    late.push("# comment 16");
    late.push("# agentlemancer: input \"On seventeen\"");
    desk.spell("late", &late);
    desk.spell("indented", &["  # agentlemancer: input \"Indented\""]);
    let filler = format!("#{}", "=".repeat(4200));
    desk.spell(
        "far",
        &[&filler, "# agentlemancer: input \"Past 4096 bytes\""],
    );

    let (lines, report) = desk.spellbook_section();
    assert_eq!(
        row(&lines, "early"),
        "Spell: early (early) — castable, takes input \"On sixteen\"",
        "line 16 is read: {report}"
    );
    for name in ["late", "indented", "far"] {
        assert_eq!(
            row(&lines, name),
            format!("Spell: {name} ({name}) — castable"),
            "{name}'s line is not a header: {report}"
        );
    }
    for name in ["early", "late", "indented", "far"] {
        assert!(
            !desk.marker(name).exists(),
            "{name} was executed to read its header"
        );
    }
}

/// `#!/bin/sh\n`, a comment line of `filler` bytes (its `\n` is byte `10 + filler`), then `header`
/// beginning at byte `11 + filler`, then `tail`.
fn padded(filler: usize, header: &str, tail: &str) -> String {
    let body = format!("#!/bin/sh\n#{}\n{header}{tail}", "=".repeat(filler - 1));
    assert_eq!(
        body.find(header),
        Some(11 + filler),
        "the header begins where the test says"
    );
    body
}

#[test]
fn a_header_cut_by_the_read_limit_is_a_diagnostic_never_a_cast_without_input() {
    // A9 (D1): a line the 4096-byte window ends inside, beginning `# agentlemancer:` or a
    // prefix of it, is a header whose text is unknown — a diagnostic, never "no header" (which
    // would cast the Spell in one key without its input). A cut line that is no header candidate
    // stays an ordinary line.
    let desk = Desk::new();
    let touch = |name: &str| format!("\n{}\n", desk.mark(name));
    let cut = |line: usize| {
        format!(
            "cannot start: line {line}, an agentlemancer header, is cut off by the 4096-byte read limit"
        )
    };
    desk.raw_spell(
        "cutlabel",
        &format!(
            "#!/bin/sh\n# agentlemancer: input \"{}\"{}",
            "z".repeat(5000),
            touch("cutlabel")
        ),
    );
    desk.raw_spell(
        "cutsecond",
        &format!(
            "#!/bin/sh\n# agentlemancer: input \"First\"\n# agentlemancer: input \"{}\"{}",
            "y".repeat(5000),
            touch("cutsecond")
        ),
    );
    // Eight bytes of the third line fit the window: `# agentl`, a proper prefix of the header.
    desk.raw_spell(
        "cutprefix",
        &padded(4077, "# agentlemancer: input \"Late\"", &touch("cutprefix")),
    );
    // A cut line that could never be a header (`echo …`, `#=…`) is not read as one.
    desk.raw_spell(
        "cutcode",
        &format!("#!/bin/sh\necho {}{}", "a".repeat(5000), touch("cutcode")),
    );

    let (lines, report) = desk.spellbook_section();
    for (name, line) in [("cutlabel", 2), ("cutsecond", 3), ("cutprefix", 3)] {
        let found = row(&lines, name);
        assert!(
            found.contains(&cut(line)) && !found.contains("castable"),
            "{name}'s cut header is a diagnostic saying {:?}, never a castable row: {found:?}\n\
             {report}",
            cut(line)
        );
    }
    assert_eq!(
        row(&lines, "cutcode"),
        "Spell: cutcode (cutcode) — castable",
        "{report}"
    );
    for name in ["cutlabel", "cutsecond", "cutprefix", "cutcode"] {
        assert!(
            !desk.marker(name).exists(),
            "{name} was executed to read its header"
        );
    }
}

#[test]
fn a_header_on_the_edge_of_the_read_window_is_read_or_cut_exactly_as_its_bytes_say() {
    // The byte boundaries: the header is complete when its `\n` is the window's last byte
    // (4095), cut when its `\n` is byte 4096, read when it is the last line of a file of exactly
    // 4096 bytes, and not read at all when it begins at byte 4096. `padded` puts the header at
    // byte `11 + filler`, so its `\n` is byte `11 + filler + header.len()`.
    let header = "# agentlemancer: input \"Edge\"";
    let desk = Desk::new();
    let touch = |name: &str| format!("\n{}\n", desk.mark(name));
    let ok = padded(4084 - header.len(), header, &touch("edgeok"));
    assert_eq!(
        ok.as_bytes()[4095],
        b'\n',
        "the header's newline is byte 4095"
    );
    desk.raw_spell("edgeok", &ok);
    let cut = padded(4085 - header.len(), header, &touch("edgecut"));
    assert_eq!(
        cut.as_bytes()[4096],
        b'\n',
        "the header's newline is byte 4096"
    );
    desk.raw_spell("edgecut", &cut);
    desk.raw_spell("outside", &padded(4085, header, &touch("outside")));
    let exact = padded(4085 - header.len(), header, "");
    assert_eq!(exact.len(), 4096, "the whole file is exactly the window");
    desk.raw_spell("exact", &exact);

    let (lines, report) = desk.spellbook_section();
    assert_eq!(
        row(&lines, "edgeok"),
        "Spell: edgeok (edgeok) — castable, takes input \"Edge\"",
        "a header whose newline is byte 4095 is complete: {report}"
    );
    let found = row(&lines, "edgecut");
    assert!(
        found.contains(
            "cannot start: line 3, an agentlemancer header, is cut off by the 4096-byte read limit"
        ) && !found.contains("castable"),
        "a header whose newline is byte 4096 is cut, though its quotes close: {found:?}\n{report}"
    );
    assert_eq!(
        row(&lines, "outside"),
        "Spell: outside (outside) — castable",
        "a header beginning at byte 4096 is not read: {report}"
    );
    assert_eq!(
        row(&lines, "exact"),
        "Spell: exact (exact) — castable, takes input \"Edge\"",
        "the last line of a whole 4096-byte file needs no newline: {report}"
    );
    for name in ["edgeok", "edgecut", "outside"] {
        assert!(
            !desk.marker(name).exists(),
            "{name} was executed to read its header"
        );
    }
}
