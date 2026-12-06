//! `ADR-0044`: the shell around the `n` key — a creation run on its own
//! thread by a scripted runner (no git), settled into the name field, the footer, the notices, the
//! Summon picker and the action generation.
//!
//! Every case reaches `settle_creation` the way production does: the field's own keys emit
//! `KeyOutcome::CreateWorktree`, the shell starts the thread, and the thread's `Wake::Created` is
//! what is settled. Inline under `run` because it drives `Shell`'s private fields and methods.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentlemancer_core::domain::{
    Chamber, ChamberId, Crypt, CryptId, CryptKind, HarnessKind, InertText, ListingProvenance,
    ListingState, TickId, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    FlashTone, KeyCode, KeyEvent, KeyModifiers, NoticeSeverity, Overlay, Selection, SummonLanding,
};
use tempfile::TempDir;

use super::Shell;
use super::go_to_worktree_tests::shell;
use crate::creation::{CreationJob, CreationReport, CreationRunner, Finished};
use crate::poll::Wake;

const REPO: &str = "/w/repo";

/// A runner that answers `report`, after `gate` is released when there is one.
struct Scripted {
    report: CreationReport,
    gate: Option<Mutex<Receiver<()>>>,
}

impl CreationRunner for Scripted {
    fn run(&self, _job: &CreationJob) -> CreationReport {
        if let Some(gate) = &self.gate
            && let Ok(gate) = gate.lock()
        {
            let _ = gate.recv();
        }
        self.report.clone()
    }
}

pub(super) fn crypt_id() -> CryptId {
    CryptId::new(PathBuf::from(REPO))
}

/// A repository with its main checkout, drawn.
pub(super) fn repository() -> Derived {
    let row = Chamber {
        id: ChamberId::new(PathBuf::from(REPO)),
        short: "main".to_owned(),
        title: "repo".to_owned(),
        branch: None,
        main: true,
        tree: TreeKind::Working,
        folder: GitAnswer::NotAsked,
        hidden: false,
        created: GitAnswer::NotAsked,
        head: GitAnswer::NotAsked,
        locked: GitAnswer::NotAsked,
        prunable: GitAnswer::NotAsked,
        listing: ListingProvenance::Resolved,
        location: GitAnswer::NotAsked,
        upstream: GitAnswer::NotAsked,
        facts: ChamberFacts::not_asked(),
        cards: Vec::new(),
        places: Vec::new(),
    };
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: crypt_id(),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers: vec![row],
            cards: Vec::new(),
        }],
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    }
}

struct Rig {
    _dir: TempDir,
    shell: Shell,
    wakes: Receiver<Wake>,
    _sender: Sender<Wake>,
}

impl Rig {
    fn new(report: CreationReport, gate: Option<Receiver<()>>) -> Self {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let (mut shell, _mux) = shell(&dir);
        let (sender, wakes) = mpsc::channel();
        shell.wake = Some(sender.clone());
        shell.derived = repository();
        shell.ui.set_frame_size(92, 40);
        shell.ui.select(Selection::Crypt(crypt_id()));
        shell.creation.runner = Arc::new(Scripted {
            report,
            gate: gate.map(Mutex::new),
        });
        Self {
            _dir: dir,
            shell,
            wakes,
            _sender: sender,
        }
    }

    fn press(&mut self, code: KeyCode) {
        let _ = self.shell.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// `n`, the name, `enter`: the field's own keys start the creation.
    fn submit(&mut self, name: &str) {
        self.press(KeyCode::Char('n'));
        for ch in name.chars() {
            self.press(KeyCode::Char(ch));
        }
        self.press(KeyCode::Enter);
    }

    /// The creation's own `Wake::Created`, as the loop would deliver it.
    fn finished(&self) -> Finished {
        match self.wakes.recv_timeout(Duration::from_secs(30)) {
            Ok(Wake::Created(finished)) => *finished,
            other => panic!("a Wake::Created arrives: {other:?}"),
        }
    }

    fn generation(&self) -> u64 {
        self.shell
            .runtime
            .as_ref()
            .map_or(0, |runtime| runtime.schedule.generation().as_u64())
    }

    fn flash(&self) -> Option<(String, String, FlashTone)> {
        // A creation's outcome ranks as progress in the immersive footer (`ADR-0054`), in the
        // second slot; in plain it is the flash itself.
        let ui = &self.shell.ui;
        ui.progress_flash().or_else(|| ui.flash()).map(|flash| {
            (
                flash.text.full.clone(),
                flash.text.compact.clone(),
                flash.tone,
            )
        })
    }
}

fn created(title: Result<Option<InertText>, String>) -> CreationReport {
    CreationReport::Created {
        target: PathBuf::from("/w/repo-fix-1"),
        line: "created the branch \"fix-1\" from the base main (abc1234) in a new worktree at \
               /w/repo-fix-1"
            .to_owned(),
        compact: "created the branch \"fix-1\" from the base main".to_owned(),
        title,
    }
}

#[test]
fn a_clean_creation_flashes_its_outcome_advances_the_generation_and_opens_the_picker() {
    let title = InertText::from_untrusted("ψ fix-1");
    let mut rig = Rig::new(created(Ok(Some(title.clone()))), None);
    let before = rig.generation();
    rig.submit("fix-1");
    assert!(
        matches!(rig.shell.ui.overlay(), Overlay::NewWorktree { .. }),
        "the field waits while git runs"
    );
    assert!(rig.shell.creation.creations.running());

    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    assert!(!rig.shell.creation.creations.running());
    assert_eq!(
        rig.generation(),
        before + 1,
        "git was asked: the world may have changed"
    );
    let Some((full, compact, tone)) = rig.flash() else {
        panic!("the outcome is flashed");
    };
    assert_eq!(tone, FlashTone::Done);
    assert!(
        full.starts_with("new worktree: created the branch \"fix-1\" from the base main"),
        "{full}"
    );
    assert_eq!(
        compact,
        "new worktree: created the branch \"fix-1\" from the base main"
    );
    assert_eq!(
        rig.shell.ui.overlay(),
        &Overlay::Summon {
            folder: PathBuf::from("/w/repo-fix-1"),
            harness: HarnessKind::ClaudeCode,
            landing: Some(SummonLanding {
                chamber: ChamberId::new(PathBuf::from("/w/repo-fix-1")),
                title: Some(title),
            }),
        },
        "L17: the Summon picker follows a clean creation"
    );
    assert_eq!(rig.shell.action_failures, Vec::new());
}

#[test]
fn a_refusal_keeps_the_field_open_with_its_sentence_and_changes_neither_generation_nor_footer() {
    let sentence = "\"x y\" is not a valid branch name — nothing was created".to_owned();
    let mut rig = Rig::new(
        CreationReport::Refused {
            sentence: sentence.clone(),
        },
        None,
    );
    let before = rig.generation();
    rig.submit("x y");
    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            Overlay::NewWorktree { input, stage: agentlemancer_ui::NewWorktreeStage::Refused(reason), .. }
                if input == "x y" && *reason == sentence
        ),
        "{:?}",
        rig.shell.ui.overlay()
    );
    assert_eq!(rig.generation(), before, "nothing was written");
    assert!(
        rig.flash().is_none(),
        "the reason is in the field, not the footer"
    );
    assert_eq!(rig.shell.action_failures, Vec::new());
}

#[test]
fn a_failure_after_git_was_asked_closes_the_field_flashes_failed_and_opens_no_picker() {
    let mut rig = Rig::new(
        CreationReport::Failed {
            line: "git created the worktree at /w/repo-fix-1, then exited with status 1 — a \
                   post-checkout hook that fails ends this way"
                .to_owned(),
            said: vec!["hook says: no".to_owned(), "and then: no more".to_owned()],
        },
        None,
    );
    let before = rig.generation();
    rig.submit("fix-1");
    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    assert_eq!(
        rig.shell.ui.overlay(),
        &Overlay::None,
        "no picker, no field"
    );
    assert_eq!(rig.generation(), before + 1);
    let Some((full, _, tone)) = rig.flash() else {
        panic!("the failure is flashed");
    };
    assert_eq!(tone, FlashTone::Failed);
    assert!(full.contains("then exited with status 1"), "{full}");
    let [notice] = rig.shell.action_failures.as_slice() else {
        panic!("exactly one notice: {:?}", rig.shell.action_failures);
    };
    assert_eq!(notice.severity, NoticeSeverity::Degraded);
    assert_eq!(
        notice.detail,
        "what git and its hooks wrote:\n  hook says: no\n  and then: no more"
    );
}

#[test]
fn a_creation_the_operator_walked_away_from_reports_in_the_footer_and_opens_no_picker() {
    let mut rig = Rig::new(created(Ok(None)), None);
    rig.submit("fix-1");
    rig.press(KeyCode::Esc);
    assert_eq!(
        rig.shell.ui.overlay(),
        &Overlay::None,
        "esc hides the field; git runs on"
    );
    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    assert_eq!(rig.shell.ui.overlay(), &Overlay::None);
    assert!(
        rig.flash()
            .is_some_and(|(full, ..)| full.starts_with("new worktree: created"))
    );
}

#[test]
fn a_second_creation_while_one_runs_is_refused_in_the_field() {
    let (release, gate) = mpsc::channel();
    let mut rig = Rig::new(created(Ok(None)), Some(gate));
    rig.submit("first");
    rig.press(KeyCode::Esc);
    rig.submit("second");
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            Overlay::NewWorktree { input, stage: agentlemancer_ui::NewWorktreeStage::Refused(reason), .. }
                if input == "second" && reason.starts_with("a worktree is being created already")
        ),
        "{:?}",
        rig.shell.ui.overlay()
    );
    let _ = release.send(());
    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    assert!(!rig.shell.creation.creations.running());
}

/// D5: an unknown tab title is said in every width and form, the compact one ahead of the case
/// words — a 60-character branch name cuts the case words, never the clause — and one `Degraded`
/// notice carries the error.
#[test]
fn settle_creation_says_the_tab_title_is_unknown_at_every_width() {
    let branch = "a-very-long-branch-name-that-fills-the-footer-line-to-the-edge";
    assert_eq!(branch.chars().count(), 62);
    let line = format!(
        "created the branch \"{branch}\" from the base main (abc1234) in a new worktree at /w/repo-x"
    );
    let compact = format!("created the branch \"{branch}\" from the base main");
    let mut rig = Rig::new(
        CreationReport::Created {
            target: PathBuf::from("/w/repo-x"),
            line,
            compact,
            title: Err("could not list the worktrees of /w/repo: git is gone".to_owned()),
        },
        None,
    );
    rig.submit(branch);
    let finished = rig.finished();
    rig.shell.settle_creation(finished);
    let Some(flash) = rig
        .shell
        .ui
        .progress_flash()
        .or_else(|| rig.shell.ui.flash())
        .cloned()
    else {
        panic!("the outcome is flashed");
    };
    for width in [40_u16, 92, 187] {
        let lines = agentlemancer_ui::render::wrap_footer_message(&flash.text, width);
        let joined = lines.join(" ");
        assert!(joined.contains("tab title unknown"), "{width}: {lines:?}");
        assert!(
            lines.len() <= usize::from(agentlemancer_ui::render::FOOTER_MAX_LINES),
            "{width}: {lines:?}"
        );
    }
    assert!(
        flash
            .text
            .compact
            .starts_with("new worktree (tab title unknown): created the branch"),
        "the clause is ahead of the case words: {}",
        flash.text.compact
    );
    let [notice] = rig.shell.action_failures.as_slice() else {
        panic!("exactly one notice: {:?}", rig.shell.action_failures);
    };
    assert_eq!(notice.severity, NoticeSeverity::Degraded);
    assert_eq!(
        notice.detail,
        "could not list the worktrees of /w/repo: git is gone"
    );
}
