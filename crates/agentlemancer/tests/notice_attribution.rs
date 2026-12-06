//! `NOTICE` and the rule file copied from herdr carry herdr's attribution (Apache-2.0, commit
//! `a124eed7`; ADR-0030): copying from herdr is done with its attribution kept.
//!
//! Reads only files of this repository, never the process environment.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(relative: &str) -> String {
    ok(std::fs::read_to_string(repo().join(relative)), relative)
}

/// `text` with every run of whitespace (line wraps included) folded to one space.
fn folded(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn notice_and_the_copied_rule_file_carry_herdrs_attribution() {
    let notice = folded(&read("NOTICE"));
    for needle in ["herdr", "Apache-2.0", "a124eed7"] {
        assert!(notice.contains(needle), "NOTICE names {needle}");
    }
    let rules = read("crates/agentlemancer/src/rules/claude.toml");
    let header: String = rules
        .lines()
        .take_while(|line| line.starts_with('#') || line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    for needle in ["herdr", "Apache-2.0", "a124eed7"] {
        assert!(
            header.contains(needle),
            "the rule file's own header names {needle}"
        );
    }
}
