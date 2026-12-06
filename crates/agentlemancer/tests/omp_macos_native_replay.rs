//! Arc 13, criterion 15 (R-Q8) — the build-side instrument for the pre-landing macOS native
//! check: the operator's Mac scene replayed from the shapes measured natively on macOS
//! (M1 process shape, M2 open-file identity per
//! scenario, M4 title transport, M5 other harnesses) through the arc's OWN seams, end to end:
//! `agentlemancer_system::ps` parses the recorded per-tty listings, `recognize_agent_process` and
//! `omp_session_in_argv` classify them exactly as `agentlemancer::gather` does, a replayed
//! `lsof -n -P -a -p <pid> -Fn` (macOS) and an injected procfs tree (Linux) feed
//! `agentlemancer_agents::omp::fd_evidence`, and `agentlemancer_core::reconcile` decides the Card.
//!
//! This is NOT the operator's native Mac check and does not claim to prove it: a recorded shape is
//! not a live Mac. The operator's native pre-landing gate (criterion 15) stands as the
//! landing condition. This file is what the tree can prove of the same steps — and that the
//! macOS and Linux probe shapes yield the identical Card, which is the operator's rule
//! ("we do it right for both operating systems or we don't do it").
//!
//! Hermetic: every agent root, procfs tree and fake `lsof` lives in this test's own temp dir;
//! nothing reads `PI_CODING_AGENT_DIR`, `HOME`, `/proc`, a real `ps` or a real `lsof`. Session
//! ids are synthetic; no real Session's content is used.
#![cfg(unix)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use agentlemancer_agents::omp::{OmpFdEvidence, fd_evidence, omp_session_in_argv};
use agentlemancer_agents::recognition::recognize_agent_process;
use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId, Timestamp,
    TrackingState, TrackingStateParts, WindowId,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, OpenFileProbe, PaneObservation,
    Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
use agentlemancer_core::tick_schedule::SampleReach;
use agentlemancer_system::open_files::{Lsof, ProcFd};
use agentlemancer_system::ps::{
    forwards_sessions, parse_process_list, parse_process_list_exact, parse_ucomm_list,
};

const NOW: i64 = 1_700_000_000_000;

/// The interactive omp's pid and pane tty (M1, s1).
const OMP_PID: u32 = 27_316;
const OMP_TTY: &str = "ttys005";
const OMP_PANE: u64 = 6;

/// A synthetic Session id in omp's canonical uuid shape.
const A: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";

/// The project folder every pane and Session in the scene shares.
const REPO: &str = "/Users/u/repo";

/// M4: the titles omp set over OSC 0 on macOS — idle, a braille-spinner busy frame.
const TITLE_IDLE: &str = "π > Run sleep and ls command";
const TITLE_BUSY: &str = "π ⠹ repo";

/// The Mac scene's per-tty `ps -t <tty> -o pid=,ucomm=,args=` listings (M1, M5), each with
/// its `ps -t <tty> -o pid=,ucomm=` side listing. macOS pads `ucomm` to 16 columns; on macOS
/// no omp process has a spaced `ucomm` (M1 table), so only the Claude desktop helper's
/// `Claude Helper (R` is spaced here.
const LISTINGS: &[(&str, &str, &str)] = &[
    (
        OMP_TTY,
        "30254 zsh              -zsh\n27316 omp              omp --model local/LOCAL --thinking off\n",
        "30254 zsh\n27316 omp\n",
    ),
    (
        "ttys007",
        "30301 zsh              -zsh\n30377 omp              omp -p --model local/LOCAL --thinking off Reply with just OK\n",
        "30301 zsh\n30377 omp\n",
    ),
    (
        "ttys002",
        "11680 zsh              -zsh\n48373 2.1.267          claude\n",
        "11680 zsh\n48373 2.1.267\n",
    ),
    (
        "ttys004",
        "11702 zsh              -zsh\n77186 opencode         opencode\n",
        "11702 zsh\n77186 opencode\n",
    ),
    (
        "ttys009",
        "   22 zsh              -zsh\n 4242 Claude Helper (R /Applications/Claude.app/Contents/Frameworks/Claude Helper (Renderer).app/Contents/MacOS/Claude Helper (Renderer) --type=renderer\n",
        "   22 zsh\n 4242 Claude Helper (R\n",
    ),
];

fn must<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// Classifies one parsed row the way `agentlemancer::gather`'s single attribution funnel does.
fn classified(mut process: ProcessObservation) -> ProcessObservation {
    process.harness = recognize_agent_process(&process);
    process.forwards_sessions = forwards_sessions(&process.args, &process.command);
    process.names_session = match process.harness {
        Some(HarnessKind::Omp) => omp_session_in_argv(&process.args).map(|session| CardId {
            harness: HarnessKind::Omp,
            session,
        }),
        Some(HarnessKind::ClaudeCode | HarnessKind::Opencode) | None => None,
    };
    process
}

/// One recorded listing, parsed on the production (exact-`ucomm`) path and classified.
fn parsed(tty: &str, listing: &str, side: &str) -> Vec<ProcessObservation> {
    let tty = TtyName::new(tty.to_owned());
    let exact = must(parse_ucomm_list(side), "macOS ucomm side listing");
    must(
        parse_process_list_exact(listing, &exact, &tty),
        "macOS per-tty listing",
    )
    .into_iter()
    .map(classified)
    .collect()
}

/// The tty-less omp helpers of M1 (`??`, own session): argv0 the realpath, selector at argv1.
fn helpers() -> Vec<ProcessObservation> {
    [
        (27_375, "__omp_worker_daemon_broker"),
        (27_376, "__omp_worker_text_predict"),
    ]
    .into_iter()
    .map(|(pid, selector)| {
        classified(ProcessObservation {
            pid: Pid::new(pid),
            tty: None,
            command: "omp".to_owned(),
            args: format!("/Users/u/.local/bin/omp {selector}"),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        })
    })
    .collect()
}

/// What one omp pid holds open at a step of M2 — the scenario rows the operator's check walks.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// b: after the first reply — the lease only; the `.jsonl` is written and closed.
    FirstReply,
    /// b′: after the second reply — lease plus the append fd on the Session file.
    SecondReply,
    /// f: a new `omp --resume <id>` before its first prompt — nothing open.
    FreshResume,
    /// f2: that resumed process after its first reply — lease plus the same Session file.
    ResumeReplied,
}

/// One hermetic Mac: `<tmp>/home/.omp/agent` is the agent root (a real Mac's `/Users/<u>`
/// has no symlink, M2), the lease lives in `<tmp>/home/.omp/run/session-owners/`.
struct Mac {
    dir: tempfile::TempDir,
}

impl Mac {
    fn new() -> Self {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("temp dir must be creatable: {error}"),
        };
        must(
            fs::create_dir_all(dir.path().join("home/.omp/agent/sessions/--Users-u-repo--")),
            "agent root",
        );
        must(
            fs::create_dir_all(dir.path().join("home/.omp/run/session-owners")),
            "lease dir",
        );
        Self { dir }
    }

    fn sessions_root(&self) -> PathBuf {
        self.dir.path().join("home/.omp/agent/sessions")
    }

    /// The paths `pid` holds open at `step`, each created on disk.
    fn open_at(&self, step: Step, id: &str) -> Vec<PathBuf> {
        let lease = self
            .dir
            .path()
            .join(format!("home/.omp/run/session-owners/{id}.lock"));
        let session = self.sessions_root().join(format!(
            "--Users-u-repo--/2026-10-04T21-00-00-000Z_{id}.jsonl"
        ));
        must(fs::write(&lease, ""), "lease file");
        must(
            fs::write(&session, "{\"type\":\"session\",\"version\":3}\n"),
            "session file",
        );
        match step {
            Step::FirstReply => vec![lease],
            Step::SecondReply | Step::ResumeReplied => vec![lease, session],
            Step::FreshResume => Vec::new(),
        }
    }

    /// The Linux probe shape: `<tmp>/proc/<pid>/fd/<n>` links to `targets`.
    fn procfs(&self, pid: u32, targets: &[PathBuf]) -> ProcFd {
        let fd = self.dir.path().join(format!("proc/{pid}/fd"));
        let _ = fs::remove_dir_all(&fd);
        must(fs::create_dir_all(&fd), "procfs fd dir");
        for (index, target) in targets.iter().enumerate() {
            must(symlink(target, fd.join(index.to_string())), "fd link");
        }
        ProcFd::new(self.dir.path().join("proc"))
    }

    /// The macOS probe shape: a fake `lsof` replaying M2's `-Fn` output for `targets`, with
    /// lsof's own `p`/`f` lines, the cwd and a socket entry as noise.
    fn lsof(&self, pid: u32, targets: &[PathBuf]) -> Lsof {
        let mut out = format!("p{pid}\nfcwd\nn{REPO}\nf3\nn->0x1234abcd\n");
        for (index, target) in targets.iter().enumerate() {
            let _ = writeln!(out, "f{}\nn{}", 27 + index, target.display());
        }
        let replay = self.dir.path().join("lsof-output.txt");
        must(fs::write(&replay, out), "lsof replay");
        let script = self.dir.path().join("fake-lsof");
        let body = format!(
            "#!/bin/sh\n[ \"$1 $2 $3 $4 $5 $6\" = \"-n -P -a -p {pid} -Fn\" ] || exit 2\ncat '{}'\n",
            replay.display()
        );
        // `agentlemancer_testkit`'s one writer: no sibling test's fork can hold the script open
        // for writing and fail its exec with `ETXTBSY`.
        must(
            agentlemancer_testkit::write_executable(&script, &body),
            "fake lsof",
        );
        Lsof::new(script)
    }

    /// The evidence both probe shapes yield for `pid` at `step`, asserted identical.
    fn evidence(&self, pid: u32, step: Step, id: &str) -> OmpFdEvidence {
        let targets = self.open_at(step, id);
        let root = self.sessions_root();
        let linux = fd_evidence(&root, &self.procfs(pid, &targets), Pid::new(pid));
        let probe: Lsof = self.lsof(pid, &targets);
        let macos = fd_evidence(&root, &probe as &dyn OpenFileProbe, Pid::new(pid));
        assert_eq!(
            macos, linux,
            "{step:?}: lsof (macOS) and procfs (Linux) must resolve identically"
        );
        macos
    }
}

fn omp_card(id: &str) -> CardId {
    CardId {
        harness: HarnessKind::Omp,
        session: SessionId::new(id.to_owned()),
    }
}

/// What `agentlemancer::gather` turns one omp pid's evidence into: `Owns` is the `OmpFd` signal
/// naming that pid; every other evidence pushes nothing.
fn fd_signals(evidence: &OmpFdEvidence, pid: u32) -> Vec<SessionSignal> {
    match evidence {
        OmpFdEvidence::Owns(session) => vec![SessionSignal {
            session: session.clone(),
            source: SignalSource::OmpFd,
            observed_at: Some(Timestamp::new(NOW)),
            evidence: Evidence::Process { pid: Pid::new(pid) },
        }],
        OmpFdEvidence::NoSessionFile | OmpFdEvidence::Ambiguous | OmpFdEvidence::Unreadable => {
            Vec::new()
        }
    }
}

/// One tick of the omp pane: its recorded listing (zsh plus the omp whose argv is `omp_args`),
/// classified; its pane titled `title`; Session A catalogued in `REPO` and tracked; the fd
/// channel's signals from `evidence`. Returns Card A's state.
fn card_state(omp_args: &str, title: &str, evidence: &OmpFdEvidence) -> CardState {
    let listing = format!("30254 zsh              -zsh\n{OMP_PID} omp              {omp_args}\n");
    let side = format!("30254 zsh\n{OMP_PID} omp\n");
    let a = omp_card(A);
    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: vec![PaneObservation {
            is_active: false,
            pane: PaneId::new(OMP_PANE),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(REPO)),
            tty: Some(TtyName::new(OMP_TTY.to_owned())),
            tab_title: None,
            pane_title: Some(title.to_owned()),
            is_zoomed: false,
        }],
        panes_reach: PortReach::Read,
        processes: parsed(OMP_TTY, &listing, &side),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::Omp,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: a.clone(),
                title: "omp session".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(REPO),
                last_active: Some(Timestamp::new(NOW)),
            }],
            signals: fd_signals(evidence, OMP_PID),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: Vec::new(),
        spawns: Vec::new(),
        home: None,
        lineage: LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([a.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let outcome = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    match outcome.derived.cards.iter().find(|card| card.id == a) {
        Some(card) => card.state,
        None => panic!("tracked Session A must have a Card"),
    }
}

/// The Mac scene's process half: of the interactive omp, the `omp -p` run, the two omp
/// helpers, Claude Code, opencode and the spaced-`ucomm` Claude desktop helper, exactly the
/// interactive omp is an omp Session process, and every other row is attributed as before.
/// Regression pin: green on the design tree (recognition is already in place).
#[test]
fn the_macbook_scene_recognizes_exactly_the_interactive_omp_and_moves_no_other_row() {
    let mut harness_of: BTreeMap<Pid, Option<HarnessKind>> = BTreeMap::new();
    for (tty, listing, side) in LISTINGS {
        let exact = parsed(tty, listing, side);
        // The pre-arc parse (inferred `ucomm` width, no side listing) splits every macOS row
        // at the same place: the recognition fix moves nothing here.
        let inferred: Vec<ProcessObservation> = must(
            parse_process_list(listing, &TtyName::new((*tty).to_owned())),
            "pre-arc parse",
        )
        .into_iter()
        .map(classified)
        .collect();
        assert_eq!(
            exact, inferred,
            "{tty}: no macOS row may split differently than the pre-arc parser split it"
        );
        for process in exact {
            harness_of.insert(process.pid, process.harness);
        }
    }
    for process in helpers() {
        harness_of.insert(process.pid, process.harness);
    }
    let expected: BTreeMap<Pid, Option<HarnessKind>> = [
        (22, None),
        (4_242, None),
        (11_680, None),
        (11_702, None),
        (27_316, Some(HarnessKind::Omp)),
        (27_375, None),
        (27_376, None),
        (30_254, None),
        (30_301, None),
        (30_377, None),
        (48_373, Some(HarnessKind::ClaudeCode)),
        (77_186, Some(HarnessKind::Opencode)),
    ]
    .into_iter()
    .map(|(pid, harness)| (Pid::new(pid), harness))
    .collect();
    assert_eq!(
        harness_of, expected,
        "only the interactive omp (27316) is an omp Session process; `omp -p` (30377) and the \
         helpers (27375, 27376) are not; Claude Code and opencode keep their attribution"
    );
}

/// The identity half on the Mac (M2): the session file proves identity only from the second
/// exchange; one exchange (lease only) and a fresh `--resume` prove nothing; after the resumed
/// process's first reply it proves the resumed id — identically over lsof and procfs.
#[test]
fn the_open_session_file_proves_identity_from_the_second_exchange_on_both_probes() {
    let mac = Mac::new();
    let owns_a = OmpFdEvidence::Owns(SessionId::new(A.to_owned()));
    assert_eq!(
        mac.evidence(OMP_PID, Step::FirstReply, A),
        OmpFdEvidence::NoSessionFile,
        "b: the lease alone is not a Session file"
    );
    assert_eq!(mac.evidence(OMP_PID, Step::SecondReply, A), owns_a, "b′");
    assert_eq!(
        mac.evidence(OMP_PID, Step::FreshResume, A),
        OmpFdEvidence::NoSessionFile,
        "f: a fresh --resume holds nothing open"
    );
    assert_eq!(mac.evidence(OMP_PID, Step::ResumeReplied, A), owns_a, "f2");
}

/// An omp Session that has had two exchanges follows its pane title: Busy on a spinner frame,
/// Idle at `π >` — the same Card whichever probe proved its identity.
#[test]
fn an_identity_proven_omp_card_follows_its_pane_title_on_both_probes() {
    let mac = Mac::new();
    let evidence = mac.evidence(OMP_PID, Step::SecondReply, A);
    let interactive = "omp --model local/LOCAL --thinking off";
    assert_eq!(
        card_state(interactive, TITLE_BUSY, &evidence),
        CardState::Busy,
        "a spinner title on an identity-proven pane reads Busy"
    );
    assert_eq!(
        card_state(interactive, TITLE_IDLE, &evidence),
        CardState::Idle,
        "`π >` on an identity-proven pane reads Idle"
    );
}

/// A freshly `--resume`d omp reads Unknown under an idle `π >` title — its argv names A but
/// nothing proves it — and follows the title once its first reply opens the file.
#[test]
fn a_freshly_resumed_omp_reads_unknown_until_its_next_reply_on_both_probes() {
    let mac = Mac::new();
    let resumed = format!("omp --resume {A}");
    let before = mac.evidence(OMP_PID, Step::FreshResume, A);
    assert_eq!(
        card_state(&resumed, TITLE_IDLE, &before),
        CardState::Unknown,
        "an argv hint without the open file never lets the title decide"
    );
    let after = mac.evidence(OMP_PID, Step::ResumeReplied, A);
    assert_eq!(
        card_state(&resumed, TITLE_IDLE, &after),
        CardState::Idle,
        "after its first reply the resumed Session's file proves it, and `π >` decides"
    );
}
