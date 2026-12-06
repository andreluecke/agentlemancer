//! Arc 13, criterion 10: `gentle doctor`'s harness list includes omp, and a doctor run against a
//! hermetic omp store reports its reach, its Sessions and its skipped entries.
//!
//! Hermetic: `env_clear`, then `HOME`, `PI_CODING_AGENT_DIR`, `AGENTLEMANCER_DATA_DIR` and
//! `AGENTLEMANCER_CONFIG_DIR` all inside this test's temp dir, and a `PATH` holding only `ps` and
//! `git` — no `wezterm`, so no mux is ever asked, and never the operator's omp root.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const A: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";
const B: &str = "01a108cb-2222-4ddd-8eee-ffffffffffff";
const BAD: &str = "01a108cd-4444-4aaa-8bbb-dddddddddddd";
const SUB: &str = "01a108ce-3333-4aaa-8bbb-000000000000";

fn must<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn title_slot(title: &str) -> String {
    let bare = format!(
        r#"{{"type":"title","v":1,"title":"{title}","source":"auto","updatedAt":"2026-09-01T00:00:00Z","pad":""}}"#
    );
    format!(
        "{}{}}}",
        &bare[..bare.len() - 1],
        " ".repeat(256usize.saturating_sub(bare.len()))
    )
}

fn header(id: &str, cwd: &str) -> String {
    format!(
        r#"{{"type":"session","version":3,"id":"{id}","timestamp":"2026-09-01T00:00:00Z","cwd":"{cwd}"}}"#
    )
}

/// `<root>/sessions/-w-alpha-/` with two Sessions, one malformed Session file and one depth-3
/// subagent file under a sibling `<stem>/`.
fn store(root: &Path) {
    let slug = root.join("sessions/-w-alpha-");
    must(fs::create_dir_all(&slug), "slug dir");
    for (id, title) in [(A, "Alpha"), (B, "Beta")] {
        let text = format!(
            "{}\n{}\n{}\n",
            title_slot(title),
            header(id, "/w/alpha"),
            r#"{"type":"message","text":"line\u2028sep\u2029para"}"#
        );
        must(
            fs::write(
                slug.join(format!("2026-09-01T00-00-00-000Z_{id}.jsonl")),
                text,
            ),
            "session file",
        );
    }
    must(
        fs::write(
            slug.join(format!("2026-09-01T00-00-00-000Z_{BAD}.jsonl")),
            "not json at all\n",
        ),
        "malformed file",
    );
    let stem = slug.join(format!("2026-09-01T00-00-00-000Z_{A}"));
    must(fs::create_dir_all(&stem), "subagent dir");
    must(
        fs::write(
            stem.join(format!("OkReply_{SUB}.jsonl")),
            format!("{}\n{}\n", title_slot("Sub"), header(SUB, "/w/alpha")),
        ),
        "subagent file",
    );
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| {
        std::env::split_paths(&path)
            .map(|dir| dir.join(name))
            .find(|candidate| candidate.is_file())
    })
}

/// Runs `agentlemancer doctor --full` with every root injected; returns stdout.
fn doctor(home: &Path, omp_root: &Path) -> String {
    let bin = home.join("bin");
    must(fs::create_dir_all(&bin), "bin dir");
    for tool in ["ps", "git"] {
        if let Some(real) = which(tool) {
            let _ = std::os::unix::fs::symlink(real, bin.join(tool));
        }
    }
    let output = must(
        Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
            .args(["doctor", "--full"])
            .env_clear()
            .env("HOME", home)
            .env("PI_CODING_AGENT_DIR", omp_root)
            .env("AGENTLEMANCER_DATA_DIR", home.join("data"))
            .env("AGENTLEMANCER_CONFIG_DIR", home.join("config"))
            .env("PATH", &bin)
            .output(),
        "doctor must run",
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The lines of the `-- omp --` block of the Programs section.
fn omp_block(report: &str) -> Vec<String> {
    report
        .lines()
        .skip_while(|line| line.trim() != "-- omp --")
        .skip(1)
        .take_while(|line| !line.starts_with("--") && !line.starts_with("=="))
        .map(str::to_owned)
        .collect()
}

#[test]
fn doctor_reports_the_omp_store_its_sessions_and_its_skipped_file() {
    let home = must(tempfile::TempDir::new(), "temp home");
    let omp_root = home.path().join("omp-agent");
    store(&omp_root);
    let report = doctor(home.path(), &omp_root);
    let block = omp_block(&report);
    assert!(!block.is_empty(), "no `-- omp --` block in: {report}");
    assert!(
        block.iter().any(|l| l.trim() == "store: read"),
        "{block:#?}"
    );
    let session_line = |id: &str| {
        block
            .iter()
            .find(|l| l.trim_start().starts_with(&format!("session {id}")))
    };
    let alpha = session_line(A).unwrap_or_else(|| panic!("no session {A}: {block:#?}"));
    assert!(
        alpha.contains("title=Some(\"Alpha\")") || alpha.contains("title=\"Alpha\""),
        "{alpha}"
    );
    assert!(alpha.contains("cwd=/w/alpha"), "{alpha}");
    assert!(session_line(B).is_some(), "no session {B}: {block:#?}");
    assert!(
        session_line(SUB).is_none(),
        "a depth-3 file listed as a Session: {block:#?}"
    );
    assert!(
        session_line(BAD).is_none(),
        "a malformed file listed as a Session: {block:#?}"
    );
    assert!(
        block
            .iter()
            .any(|l| l.trim_start().starts_with("skipped") && l.contains(BAD)),
        "the malformed file must be a skipped entry: {block:#?}"
    );
}

#[test]
fn doctor_reports_a_missing_omp_root_as_absent() {
    let home = must(tempfile::TempDir::new(), "temp home");
    let omp_root = home.path().join("no-omp-here");
    let report = doctor(home.path(), &omp_root);
    let block = omp_block(&report);
    assert!(
        block
            .iter()
            .any(|l| l.trim_start().starts_with("store: absent")
                && l.contains(&*omp_root.to_string_lossy())),
        "{block:#?}"
    );
}

/// Measured: omp uses XDG only after `omp config migrate`, and even then
/// flattens away `agent/` — an un-migrated omp writes `~/.omp/agent` while `$XDG_DATA_HOME` is
/// set. With no `PI_CODING_AGENT_DIR`, the store agentlemancer reads is `~/.omp/agent`, never a
/// guessed `$XDG_DATA_HOME/omp/agent`.
#[test]
fn without_pi_coding_agent_dir_the_store_is_home_dot_omp_agent_even_under_xdg() {
    let home = must(tempfile::TempDir::new(), "temp home");
    store(&home.path().join(".omp/agent"));
    let xdg = home.path().join("xdg-data");
    must(fs::create_dir_all(&xdg), "xdg dir");
    let bin = home.path().join("bin");
    must(fs::create_dir_all(&bin), "bin dir");
    for tool in ["ps", "git"] {
        if let Some(real) = which(tool) {
            let _ = std::os::unix::fs::symlink(real, bin.join(tool));
        }
    }
    let output = must(
        Command::new(env!("CARGO_BIN_EXE_agentlemancer"))
            .args(["doctor", "--full"])
            .env_clear()
            .env("HOME", home.path())
            .env("XDG_DATA_HOME", &xdg)
            .env("AGENTLEMANCER_DATA_DIR", home.path().join("data"))
            .env("AGENTLEMANCER_CONFIG_DIR", home.path().join("config"))
            .env("PATH", &bin)
            .output(),
        "doctor must run",
    );
    let report = String::from_utf8_lossy(&output.stdout).into_owned();
    let block = omp_block(&report);
    assert!(
        block.iter().any(|l| l.trim() == "store: read"),
        "{block:#?}"
    );
    assert!(
        block
            .iter()
            .any(|l| l.trim_start().starts_with(&format!("session {A}"))),
        "{block:#?}"
    );
}
