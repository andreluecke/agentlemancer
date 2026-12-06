//! Arc 22 slice 2, S2-A1 through the built binary (ADR-0010's 2026-11-12 amendment, ADR-0057's slice 2
//! amendment): the shared login-shell wrapper
//! escapes a single quote for every spawn, so a `[programs]` path holding one is accepted at startup and a
//! `run` or `pane` command holding one checks clean; an empty, relative or NUL-holding path and a NUL in a
//! command are still refused. The spawns themselves are J61's (`spawn_quoting_journey.rs`).
//!
//! Hermetic: every root is a temp dir (`support/spell_desk.rs`); nothing is spawned.

#![cfg(unix)]

#[path = "support/spell_desk.rs"]
mod spell_desk;

use spell_desk::{Desk, line_of, must, stderr, stdout};

/// Q1: what a `[programs]` value must be, after the slice.
const REQUIREMENT: &str = "an absolute path to the harness, with no NUL character in it";

#[test]
fn s2_a1_a_programs_path_holding_an_apostrophe_is_accepted() {
    // S2-A1 "Config accepts apostrophe path" (G14): the configuration loads and doctor names the path
    // verbatim in its `[programs]` row; nothing refuses it.
    let desk = Desk::new();
    let dir = desk.root().join("o'brien");
    must(std::fs::create_dir_all(&dir), "the apostrophe folder");
    let path = dir.join("claude");
    desk.config_toml(&format!("[programs]\nclaude = \"{}\"\n", path.display()));
    let output = desk.run(&["doctor"]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "doctor must load a config whose programs path holds a single quote: {}",
        stderr(&output)
    );
    let printed = stdout(&output);
    assert!(
        printed.lines().any(|line| line.starts_with("programs:")
            && line.contains("claude")
            && line.ends_with(&path.display().to_string())),
        "the programs row names the configured path verbatim: {printed}"
    );
    assert!(
        !stderr(&output).contains("single quote"),
        "nothing refuses the quote: {}",
        stderr(&output)
    );
}

#[test]
fn s2_a1_a_relative_or_nul_programs_path_is_still_refused() {
    // S2-A1 "rejects relative" and "NUL refuses before spawn": both stop startup naming the file; the
    // relative path's refusal says what is accepted in the slice's words (Q1).
    let desk = Desk::new();
    let config = desk.config_toml("[programs]\nopencode = \"./bin/opencode\"\n");
    let output = desk.run(&["doctor"]);
    assert_ne!(output.status.code(), Some(0), "a relative path must refuse");
    let said = stderr(&output);
    assert!(
        said.contains(&config.display().to_string()) && said.contains(REQUIREMENT),
        "the refusal names the file and what is accepted ({REQUIREMENT:?}): {said}"
    );

    let desk = Desk::new();
    let config = desk.config_toml("[programs]\nomp = \"/opt/o\\u0000mp\"\n");
    let output = desk.run(&["doctor"]);
    assert_ne!(output.status.code(), Some(0), "a NUL in a path must refuse");
    assert!(
        stderr(&output).contains(&config.display().to_string()),
        "the refusal names the file: {}",
        stderr(&output)
    );
}

#[test]
fn s2_a1_a_command_holding_an_apostrophe_checks_clean_and_a_nul_does_not() {
    // The check no longer asks the composer about a `'` (F27's apostrophe reading is retired); a
    // NUL in a `run` or a `pane` command is still F27 at its line. Nothing runs either way.
    let desk = Desk::new();
    let mark = desk.mark();
    let quoted = format!(
        "version = 1\nname = \"Quotes\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"printf '%s' \\\"it's\\\" && {mark}\"\n\n\
         [[steps]]\nkind = \"pane\"\ncommand = \"echo 'kept' ; {mark}\"\nat = \"tab\"\n"
    );
    let (output, _) = desk.check("quotes.toml", &quoted);
    assert_eq!(
        (output.status.code(), stdout(&output), stderr(&output)),
        (Some(0), String::new(), String::new()),
        "a command holding ' is a clean Spell file: {quoted}"
    );

    for (name, kind, extra) in [
        ("run-nul.toml", "run", ""),
        ("pane-nul.toml", "pane", "at = \"tab\"\n"),
    ] {
        let body = format!(
            "version = 1\nname = \"Nul\"\n\n[[steps]]\nkind = \"{kind}\"\ncommand = \"a\\u0000b\"\n{extra}"
        );
        let (output, shown) = desk.check(name, &body);
        let printed = stdout(&output);
        let prefix = format!("{shown}:{}: ", line_of(&body, "command ="));
        assert_eq!(output.status.code(), Some(1), "{name}: {printed}");
        assert!(
            printed.lines().any(|line| line.starts_with(&prefix)
                && line.contains("`command` holds a NUL character")),
            "{name}: F27 at the command's line: {printed}"
        );
        assert!(
            !printed.contains("cannot run in this version"),
            "{name}: a {kind} step is runnable: {printed}"
        );
    }
    desk.assert_nothing_ran("check of quoted commands");
}
