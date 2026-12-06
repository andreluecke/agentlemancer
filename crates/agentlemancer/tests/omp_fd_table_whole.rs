//! Arc 13 rework (sabotage S02), criterion 5's both-probe half: an open-file probe returns the
//! pid's WHOLE table, every entry exactly as the operating system spelled it — filtering is the
//! classifier's job (`agentlemancer_agents::omp::fd_evidence`), done once, so the two probes cannot
//! disagree. A probe that silently drops an entry it read (a link whose target the observer
//! cannot stat: another mount namespace, a file removed after omp opened it, a socket) hands the
//! classifier an incomplete table, and an incomplete table can turn "this pid holds two Session
//! files" into a false single-owner proof.
//!
//! Hermetic: every agent root, procfs tree and fake `lsof` lives in this test's own temp dir;
//! nothing reads `PI_CODING_AGENT_DIR`, `HOME`, `/proc` or a real `lsof`.
#![cfg(unix)]

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::{OmpFdEvidence, fd_evidence};
use agentlemancer_core::ports::{OpenFileProbe, Pid};
use agentlemancer_system::open_files::{Lsof, ProcFd};

const PID: u32 = 5151;
const A: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";
const B: &str = "01a108cb-2222-4ddd-8eee-ffffffffffff";

fn must<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

fn tmp() -> tempfile::TempDir {
    must(tempfile::TempDir::new(), "temp dir")
}

/// A procfs tree `<dir>/proc/<PID>/fd/<n>` whose entries link to `targets`, verbatim.
fn procfs(dir: &Path, targets: &[PathBuf]) -> ProcFd {
    let fd = dir.join(format!("proc/{PID}/fd"));
    must(fs::create_dir_all(&fd), "procfs fd dir");
    for (index, target) in targets.iter().enumerate() {
        must(symlink(target, fd.join(index.to_string())), "fd link");
    }
    ProcFd::new(dir.join("proc"))
}

/// The evidence a fake `lsof` replaying `-Fn` output naming `targets` yields. The script is
/// written by `agentlemancer_testkit`'s one writer, so no sibling test's fork can hold it open for
/// writing and fail its exec with `ETXTBSY`.
fn lsof_evidence(dir: &Path, root: &Path, targets: &[PathBuf]) -> OmpFdEvidence {
    let mut out = format!("p{PID}\nfcwd\nn/w/proj\n");
    for (index, target) in targets.iter().enumerate() {
        let _ = writeln!(out, "f{}\nn{}", 20 + index, target.display());
    }
    let replay = dir.join("lsof-output.txt");
    must(fs::write(&replay, out), "lsof replay");
    let script = dir.join("fake-lsof");
    let body = format!(
        "#!/bin/sh\n[ \"$1 $2 $3 $4 $5 $6\" = \"-n -P -a -p {PID} -Fn\" ] || exit 2\ncat '{}'\n",
        replay.display()
    );
    must(
        agentlemancer_testkit::write_executable(&script, &body),
        "fake lsof",
    );
    fd_evidence(root, &Lsof::new(script), Pid::new(PID))
}

#[test]
fn procfd_reports_every_fd_target_verbatim_whether_or_not_it_can_be_stat() {
    let world = tmp();
    let present = world.path().join("present.txt");
    must(fs::write(&present, ""), "present file");
    let mut targets = vec![
        present,
        world.path().join("never-created/elsewhere.jsonl"),
        PathBuf::from("socket:[48213]"),
        PathBuf::from("pipe:[48214]"),
        world.path().join("removed.jsonl (deleted)"),
    ];
    let mut reported = must(
        procfs(world.path(), &targets).open_files(Pid::new(PID)),
        "a readable fd table",
    );
    targets.sort();
    reported.sort();
    assert_eq!(
        reported, targets,
        "the probe must return every link target it read, exactly as spelled"
    );
}

/// omp holds A's Session file and B's. A is not on disk where agentlemancer can stat it; B is.
/// The table still names both, so the pid is ambiguous — on Linux exactly as on macOS — and
/// never a single-owner proof for B.
#[test]
fn a_session_file_the_observer_cannot_stat_still_makes_the_pid_ambiguous_on_both_probes() {
    let world = tmp();
    let root = world.path().join("agent/sessions");
    let folder = root.join("--w-proj--");
    must(fs::create_dir_all(&folder), "sessions folder");
    let canonical = must(fs::canonicalize(&folder), "canonical folder");
    let a = canonical.join(format!("2026-10-04T10-00-00-000Z_{A}.jsonl"));
    let b = canonical.join(format!("2026-10-04T10-05-00-000Z_{B}.jsonl"));
    must(fs::write(&b, "{\"type\":\"session\"}\n"), "B session file");
    let targets = [a, b];

    let linux = fd_evidence(&root, &procfs(world.path(), &targets), Pid::new(PID));
    let macos = lsof_evidence(world.path(), &root, &targets);
    assert_eq!(
        linux,
        OmpFdEvidence::Ambiguous,
        "procfs: two Session files open is ambiguous, whichever one can be stat"
    );
    assert_eq!(
        linux, macos,
        "the two probe shapes must resolve identically"
    );
}
