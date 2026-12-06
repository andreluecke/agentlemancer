//! Arc 13, criteria 5 and 16a (hermetic half): the omp open-fd channel over BOTH probe shapes
//! behind the one seam — an injectable procfs tree (Linux, [`ProcFd`]) and a replayed
//! `lsof -n -P -a -p <pid> -Fn` output (macOS, [`Lsof`], measured on Linux and macOS) —
//! classified by `agentlemancer_agents::omp::fd_evidence`. Every case asserts the expected
//! evidence AND that the two shapes agree, so `reconcile` (whose resolution of each evidence
//! is pinned in `agentlemancer-core`'s `reconcile` tests) cannot tell the operating systems apart.
//!
//! Hermetic: every agent root, procfs tree and fake `lsof` lives in this test's own temp dir;
//! nothing reads `PI_CODING_AGENT_DIR`, `HOME`, `/proc` or a real `lsof`.
#![cfg(unix)]

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use agentlemancer_agents::omp::{OmpFdEvidence, fd_evidence};
use agentlemancer_core::domain::SessionId;
use agentlemancer_core::ports::{OpenFileProbe, Pid};
use agentlemancer_system::open_files::{Lsof, ProcFd, parse_lsof_names};

const PID: u32 = 4242;
const A: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";
const B: &str = "01a108cb-2222-4ddd-8eee-ffffffffffff";
const SUB: &str = "01a108ce-3333-4aaa-8bbb-000000000000";

fn tmp() -> tempfile::TempDir {
    match tempfile::TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("temp dir must be creatable: {error}"),
    }
}

fn must<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// One hermetic world: `<tmp>/real/agent` is the physical agent root, `<tmp>/alias` a
/// symlink to `<tmp>/real` — the `/tmp` → `/private/tmp` shape. omp's own records (and so
/// the sessions root agentlemancer is told) use the alias; both probes report physical paths.
struct World {
    dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let dir = tmp();
        must(
            fs::create_dir_all(dir.path().join("real/agent/sessions/--w-proj--")),
            "agent root",
        );
        must(
            symlink(dir.path().join("real"), dir.path().join("alias")),
            "alias link",
        );
        Self { dir }
    }

    /// The sessions root as omp's own records spell it (through the alias).
    fn sessions_root(&self) -> PathBuf {
        self.dir.path().join("alias/agent/sessions")
    }

    /// The physical path of a depth-2 Session file for `id`, created on disk.
    fn session(&self, id: &str) -> PathBuf {
        let path = self.dir.path().join(format!(
            "real/agent/sessions/--w-proj--/2026-10-04T10-00-00-000Z_{id}.jsonl"
        ));
        must(fs::write(&path, "{\"type\":\"session\"}\n"), "session file");
        path
    }

    /// The physical path of a depth-3 subagent file under `<stem>/`, created on disk.
    fn subagent(&self, parent: &str) -> PathBuf {
        let stem = self.dir.path().join(format!(
            "real/agent/sessions/--w-proj--/2026-10-04T10-00-00-000Z_{parent}"
        ));
        must(fs::create_dir_all(&stem), "subagent dir");
        let path = stem.join(format!("OkReply_{SUB}.jsonl"));
        must(fs::write(&path, "{}\n"), "subagent file");
        path
    }

    /// A file outside the sessions root that is named exactly like a Session.
    fn foreign(&self, id: &str) -> PathBuf {
        let other = self.dir.path().join("other-agent/sessions/--w-proj--");
        must(fs::create_dir_all(&other), "foreign root");
        let path = other.join(format!("2026-10-04T10-00-00-000Z_{id}.jsonl"));
        must(fs::write(&path, "{}\n"), "foreign file");
        path
    }

    /// A procfs tree `<tmp>/proc/<PID>/fd/<n>` whose entries link to `targets`; `broken`
    /// adds one entry that is a plain file, so `readlink` fails on it.
    fn procfs(&self, targets: &[PathBuf], broken: bool) -> ProcFd {
        let fd = self.dir.path().join(format!("proc/{PID}/fd"));
        let _ = fs::remove_dir_all(&fd);
        must(fs::create_dir_all(&fd), "procfs fd dir");
        for (index, target) in targets.iter().enumerate() {
            must(symlink(target, fd.join(index.to_string())), "fd link");
        }
        if broken {
            must(fs::write(fd.join("99"), ""), "unreadable fd entry");
        }
        ProcFd::new(self.dir.path().join("proc"))
    }

    /// What [`Lsof`] yields for `targets` from a fake `lsof` replaying `-Fn` output naming
    /// them (with lsof's own `p`/`f` lines and a cwd and a socket entry as noise); `refused`
    /// makes it exit 1 having printed nothing, lsof's answer for a pid it cannot see.
    ///
    /// The script is written by `agentlemancer_testkit`'s one writer, so no sibling test's fork
    /// can hold it open for writing and fail its exec with `ETXTBSY`.
    fn lsof_evidence(
        &self,
        root: &std::path::Path,
        targets: &[PathBuf],
        refused: bool,
    ) -> OmpFdEvidence {
        fd_evidence(root, &self.lsof(targets, refused), Pid::new(PID))
    }

    fn lsof(&self, targets: &[PathBuf], refused: bool) -> Lsof {
        let mut out = format!("p{PID}\nfcwd\nn/Users/u/proj\nf3\nn->0x1234abcd\n");
        for (index, target) in targets.iter().enumerate() {
            let _ = writeln!(out, "f{}\nn{}", 20 + index, target.display());
        }
        let replay = self.dir.path().join("lsof-output.txt");
        must(fs::write(&replay, out), "lsof replay");
        let script = self.dir.path().join("fake-lsof");
        let body = if refused {
            "#!/bin/sh\nexit 1\n".to_owned()
        } else {
            format!(
                "#!/bin/sh\n[ \"$1 $2 $3 $4 $5 $6\" = \"-n -P -a -p {PID} -Fn\" ] || exit 2\ncat '{}'\n",
                replay.display()
            )
        };
        must(
            agentlemancer_testkit::write_executable(&script, &body),
            "fake lsof",
        );
        Lsof::new(script)
    }

    /// The evidence both shapes yield for `targets`, asserted identical, returned once.
    fn both(&self, targets: &[PathBuf]) -> OmpFdEvidence {
        let root = self.sessions_root();
        let linux = fd_evidence(&root, &self.procfs(targets, false), Pid::new(PID));
        let macos = self.lsof_evidence(&root, targets, false);
        assert_eq!(
            linux, macos,
            "the two probe shapes must resolve identically"
        );
        linux
    }
}

fn owns(id: &str) -> OmpFdEvidence {
    OmpFdEvidence::Owns(SessionId::new(id.to_owned()))
}

#[test]
fn exactly_one_open_session_file_proves_ownership_on_both_probes() {
    let world = World::new();
    let a = world.session(A);
    let noise = world.dir.path().join("real/agent/logs.txt");
    must(fs::write(&noise, ""), "noise file");
    assert_eq!(world.both(&[noise, a]), owns(A));
}

#[test]
fn the_same_session_open_on_two_fds_counts_once() {
    let world = World::new();
    let a = world.session(A);
    assert_eq!(world.both(&[a.clone(), a]), owns(A));
}

#[test]
fn no_open_session_file_is_no_session_file_on_both_probes() {
    let world = World::new();
    let _on_disk_but_closed = world.session(A);
    assert_eq!(world.both(&[]), OmpFdEvidence::NoSessionFile);
}

#[test]
fn two_distinct_open_sessions_are_ambiguous_on_both_probes() {
    let world = World::new();
    let a = world.session(A);
    let b = world.session(B);
    assert_eq!(world.both(&[a, b]), OmpFdEvidence::Ambiguous);
}

#[test]
fn a_depth_three_subagent_file_is_ignored_on_both_probes() {
    let world = World::new();
    let sub = world.subagent(A);
    assert_eq!(
        world.both(std::slice::from_ref(&sub)),
        OmpFdEvidence::NoSessionFile
    );
    let a = world.session(A);
    assert_eq!(world.both(&[a, sub]), owns(A));
}

#[test]
fn a_session_named_file_outside_the_sessions_root_does_not_count() {
    let world = World::new();
    let foreign = world.foreign(A);
    assert_eq!(world.both(&[foreign]), OmpFdEvidence::NoSessionFile);
}

#[test]
fn a_depth_two_file_without_the_ts_uuid_name_does_not_count() {
    let world = World::new();
    let odd = world
        .dir
        .path()
        .join("real/agent/sessions/--w-proj--/notes.jsonl");
    must(fs::write(&odd, "{}\n"), "odd file");
    let not_uuid = world
        .dir
        .path()
        .join("real/agent/sessions/--w-proj--/2026-10-04T10-00-00-000Z_not-a-uuid.jsonl");
    must(fs::write(&not_uuid, "{}\n"), "odd file");
    assert_eq!(world.both(&[odd, not_uuid]), OmpFdEvidence::NoSessionFile);
}

/// The `/private/tmp` vs `/tmp` pair: the probes report the physical path, the root is
/// spelled through the alias; canonicalisation makes them one Session — and a root spelled
/// physically while the probe reports the alias resolves the same way.
#[test]
fn physical_and_aliased_spellings_canonicalise_to_one_session() {
    let world = World::new();
    let physical = world.session(A);
    assert_eq!(world.both(&[physical]), owns(A));
    let aliased = world.dir.path().join(format!(
        "alias/agent/sessions/--w-proj--/2026-10-04T10-00-00-000Z_{A}.jsonl"
    ));
    let physical_root = world.dir.path().join("real/agent/sessions");
    let linux = fd_evidence(
        &physical_root,
        &world.procfs(std::slice::from_ref(&aliased), false),
        Pid::new(PID),
    );
    let macos = world.lsof_evidence(&physical_root, &[aliased], false);
    assert_eq!(linux, owns(A));
    assert_eq!(macos, owns(A));
}

/// An unreadable fd entry (procfs) or a refused pid (lsof) degrades to no fd claim — even
/// when a readable entry names a Session, because the unreadable one might be a second.
#[test]
fn an_unreadable_table_is_unreadable_never_a_guess_on_both_probes() {
    let world = World::new();
    let a = world.session(A);
    let root = world.sessions_root();
    let linux = fd_evidence(
        &root,
        &world.procfs(std::slice::from_ref(&a), true),
        Pid::new(PID),
    );
    let macos = world.lsof_evidence(&root, &[a], true);
    assert_eq!(linux, OmpFdEvidence::Unreadable);
    assert_eq!(macos, OmpFdEvidence::Unreadable);
}

#[test]
fn a_pid_with_no_fd_directory_is_unreadable_not_empty() {
    let world = World::new();
    let probe = ProcFd::new(world.dir.path().join("proc"));
    assert!(probe.open_files(Pid::new(PID + 1)).is_err());
    assert_eq!(
        fd_evidence(&world.sessions_root(), &probe, Pid::new(PID + 1)),
        OmpFdEvidence::Unreadable
    );
}

#[test]
fn an_lsof_that_cannot_run_is_unreadable() {
    let world = World::new();
    let probe = Lsof::new(world.dir.path().join("no-such-lsof"));
    assert!(probe.open_files(Pid::new(PID)).is_err());
    assert_eq!(
        fd_evidence(&world.sessions_root(), &probe, Pid::new(PID)),
        OmpFdEvidence::Unreadable
    );
}

/// The recorded macOS `-Fn` shape (measured on Linux and macOS; step b′): `p`, `f` and `n`
/// lines; only the `n` lines are paths, in order.
#[test]
fn lsof_field_output_yields_only_its_name_lines() {
    let recorded = "p41237\nfcwd\nn/private/tmp/omp-mac-spike\nf27\nn/private/tmp/omp-mac-spike/agent/sessions/-tmp-omp-mac-spike/2026-10-04T09-12-00-000Z_01a108cb-0000-4000-8000-000000000000.jsonl\nf47\nn/Users/u/.omp/run/session-owners/01a108cb-0000-4000-8000-000000000000.lock\n";
    assert_eq!(
        parse_lsof_names(recorded),
        vec![
            PathBuf::from("/private/tmp/omp-mac-spike"),
            PathBuf::from(
                "/private/tmp/omp-mac-spike/agent/sessions/-tmp-omp-mac-spike/2026-10-04T09-12-00-000Z_01a108cb-0000-4000-8000-000000000000.jsonl"
            ),
            PathBuf::from(
                "/Users/u/.omp/run/session-owners/01a108cb-0000-4000-8000-000000000000.lock"
            ),
        ]
    );
}

/// The scenarios criterion 16a enumerates, as `fd_capture.py` names their decisive moments:
/// fresh start, `--resume`, `/new`, `branch`, `fork`, a task subagent, and the move-off (a second
/// process resumes a Session the first still holds; its first write moves it to a new file; the
/// first then closes its own with `/exit`).
const NATIVE_SCENARIOS: [&str; 16] = [
    "fresh-before-prompt",
    "fresh-after-first-reply",
    "fresh-after-second-reply",
    "move-off-second-before-reply",
    "move-off-first-holds",
    "move-off-second-after-reply",
    "move-off-first-still-holds",
    "move-off-after-first-closes",
    "new-switch",
    "resume-before-reply",
    "resume-after-reply",
    "branch-before-reply",
    "branch-after-reply",
    "fork-before-reply",
    "fork-after-reply",
    "task-subagent",
];

/// One committed native capture's steps.
fn native_steps(file: &str) -> Vec<serde_json::Value> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/omp-native")
        .join(file);
    let capture: serde_json::Value = must(
        serde_json::from_str(&must(fs::read_to_string(&path), "capture")),
        "capture json",
    );
    capture["steps"].as_array().cloned().unwrap_or_default()
}

/// What a captured step's recorded fd set (paths relative to the agent root) yields through
/// both probe shapes, rebuilt in a fresh hermetic world.
fn replay(step: &serde_json::Value) -> OmpFdEvidence {
    let world = World::new();
    let open: Vec<PathBuf> = step["open"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .map(|relative| {
            let file = world.dir.path().join("real/agent").join(relative);
            if let Some(parent) = file.parent() {
                must(fs::create_dir_all(parent), "capture dir");
            }
            must(fs::write(&file, "{}\n"), "capture file");
            file
        })
        .collect();
    world.both(&open)
}

/// The evidence a step's own expectation (derived by the capture from the files on disk, never
/// from the fds) demands.
fn expected(step: &serde_json::Value) -> OmpFdEvidence {
    match step["expect"].as_str() {
        Some("owns" | "owns-current") => owns(step["session"].as_str().unwrap_or_default()),
        Some("none") => OmpFdEvidence::NoSessionFile,
        other => panic!("unknown expectation {other:?} in {step}"),
    }
}

fn step<'a>(steps: &'a [serde_json::Value], scenario: &str) -> &'a serde_json::Value {
    match steps.iter().find(|step| step["scenario"] == scenario) {
        Some(found) => found,
        None => panic!("the native capture has no {scenario:?} step"),
    }
}

/// Criterion 16a, native half: `fd_capture.py` launched every scenario as its OWN omp process
/// on its OWN private PTY under a mktemp agent root (omp 18.6.0) and recorded each pid's fds at
/// the decisive moment. Every enumerated scenario must be present, and every recorded fd set,
/// replayed through BOTH probe shapes, must yield exactly the Session the capture expected —
/// `none` steps no claim, the task subagent's depth-3 file ignored.
#[test]
fn the_native_capture_resolves_every_scenario_on_both_probes() {
    let steps = native_steps("fd-capture.json");
    for scenario in NATIVE_SCENARIOS {
        let _ = step(&steps, scenario);
    }
    let processes: std::collections::BTreeSet<&str> = steps
        .iter()
        .filter_map(|step| step["process"].as_str())
        .collect();
    assert!(
        processes.len() >= 4,
        "one process per scenario: {processes:?}"
    );
    let subagent = step(&steps, "task-subagent");
    assert!(
        subagent["open"]
            .as_array()
            .is_some_and(|open| open.iter().any(|path| {
                path.as_str()
                    .is_some_and(|path| path.split('/').count() == 4)
            })),
        "the subagent step must actually hold a depth-3 file: {subagent}"
    );
    for step in &steps {
        assert_eq!(replay(step), expected(step), "{step}");
    }
}

/// Criterion 16a's move-off, natively: the second process's argv still says `--resume <A>`, but
/// after its first write it holds a NEW file — the fd proves the moved-off Session, never the
/// argv's; the first process meanwhile still proves A; after the first closes A with `/exit`,
/// the second still proves its own new Session.
#[test]
fn the_native_move_off_proves_the_new_file_not_the_resumed_argv() {
    let steps = native_steps("fd-capture.json");
    let resumed = step(&steps, "move-off-second-after-reply")["argv_session"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(!resumed.is_empty(), "the second process resumed by id");
    assert_eq!(
        replay(step(&steps, "move-off-second-before-reply")),
        OmpFdEvidence::NoSessionFile
    );
    assert_eq!(replay(step(&steps, "move-off-first-holds")), owns(&resumed));
    for scenario in ["move-off-second-after-reply", "move-off-after-first-closes"] {
        let moved = step(&steps, scenario);
        let evidence = replay(moved);
        assert_ne!(evidence, owns(&resumed), "{moved}");
        assert_eq!(evidence, expected(moved), "{moved}");
        assert!(
            matches!(evidence, OmpFdEvidence::Owns(_)),
            "the moved-off Session is proven: {moved}"
        );
    }
    assert_eq!(
        replay(step(&steps, "move-off-first-still-holds")),
        owns(&resumed)
    );
}

/// The supplementary one-process RPC capture (`capture.py`, the same run as the 16b/16d
/// fixtures) replays the same way: `none` reads `NoSessionFile`, `owns-current` reads `Owns` of
/// the Session omp itself reported current.
#[test]
fn the_supplementary_rpc_capture_resolves_on_both_probes() {
    let steps = native_steps("rpc-fd-capture.json");
    assert!(steps.len() >= 10, "{steps:?}");
    for step in &steps {
        assert_eq!(replay(step), expected(step), "{step}");
    }
}
