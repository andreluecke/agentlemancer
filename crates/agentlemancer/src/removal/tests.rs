//! `ADR-0043`'s one sequence through scripted ports: the outcome rule at every step, the Bury
//! read back from a real `Store`, the proof's inputs re-read before `-D`, and every line.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId, TrackingState, WorktreeTarget};
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchName, GitAnswer, GitFailure, Oid,
};
use agentlemancer_core::github::PrNumber;
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::{
    BranchDeleteError, BranchDeleter, WorktreeRemoveError, WorktreeRemover,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_create::GitRun;
use agentlemancer_core::worktree_remove::{
    BranchDeletion, BranchStep, ConfirmedForce, KeepReason, LockReading, LossReading,
    MergeEvidence, WorktreeRemoval,
};
use agentlemancer_store::Store;

use super::{
    Attempt, Branch, Bury, Line, OnDisk, ProofInputs, RemovalPorts, RemovalReader, RemovalReport,
    Worktree, WorktreeWorld, carry_out, read_back,
};

fn oid(digit: char) -> Oid {
    Oid::parse(&digit.to_string().repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

fn name(branch: &str) -> BranchName {
    BranchName::new(branch.to_owned())
}

fn base(tip: char) -> BaseBranch {
    BaseBranch {
        name: name("main"),
        tip: oid(tip),
        source: BaseSource::Main,
    }
}

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "a read".to_owned(),
        found: found.to_owned(),
        at: ElapsedMillis::new(0),
    }
}

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// A temp root, its repository folder, and the worktree folder (present unless removed).
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    toplevel: PathBuf,
}

fn world() -> World {
    let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
    let root = dir.path().join("repo");
    let toplevel = dir.path().join("repo-feat");
    for folder in [&root, &toplevel] {
        std::fs::create_dir_all(folder).unwrap_or_else(|error| panic!("{error}"));
    }
    World {
        _dir: dir,
        root,
        toplevel,
    }
}

impl World {
    fn target(&self) -> WorktreeTarget {
        WorktreeTarget::for_test(self.root.clone(), self.toplevel.clone())
            .unwrap_or_else(|| panic!("distinct paths mint"))
    }

    fn deletion(&self, tip: char, base: Option<BaseBranch>) -> BranchDeletion {
        BranchDeletion::for_test(
            self.root.clone(),
            name("feat"),
            oid(tip),
            MergeEvidence::Landed { base: name("main") },
            base,
        )
    }
}

/// The remover's answer, after optionally deleting the folder ("removes, then fails").
struct Remover {
    removes: bool,
    answer: fn() -> Result<(), WorktreeRemoveError>,
}

impl WorktreeRemover for Remover {
    fn remove(&self, target: &WorktreeTarget) -> Result<(), WorktreeRemoveError> {
        if self.removes {
            let _ = std::fs::remove_dir_all(target.toplevel());
        }
        (self.answer)()
    }

    fn read_loss(&self, _target: &WorktreeTarget) -> LossReading {
        LossReading::Unread {
            found: "this double reads nothing".to_owned(),
        }
    }

    fn force_remove(&self, force: &ConfirmedForce) -> Result<(), WorktreeRemoveError> {
        self.remove(force.removal().target())
    }
}

fn remover(removes: bool, answer: fn() -> Result<(), WorktreeRemoveError>) -> Remover {
    Remover { removes, answer }
}

fn refused() -> Result<(), WorktreeRemoveError> {
    Err(WorktreeRemoveError::CommandFailed {
        argv: vec!["git".to_owned()],
        stderr: "fatal: 'repo-feat' contains modified or untracked files, use --force".to_owned(),
    })
}

/// A deleter answering `answer` and counting its calls.
struct Deleter {
    answer: fn() -> Result<GitRun, BranchDeleteError>,
    calls: std::sync::atomic::AtomicUsize,
}

impl BranchDeleter for Deleter {
    fn delete(&self, _deletion: &BranchDeletion) -> Result<GitRun, BranchDeleteError> {
        self.calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        (self.answer)()
    }
}

fn deleter(answer: fn() -> Result<GitRun, BranchDeleteError>) -> Deleter {
    Deleter {
        answer,
        calls: std::sync::atomic::AtomicUsize::new(0),
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the deleter's answer, as its port spells it"
)]
fn exits(code: i32) -> Result<GitRun, BranchDeleteError> {
    Ok(GitRun {
        status: Some(code),
        stdout: Vec::new(),
        stderr: if code == 0 {
            Vec::new()
        } else {
            b"error: branch 'feat' is \x1b[31mchecked out".to_vec()
        },
    })
}

/// A reader scripted per read.
struct Reader {
    listed: Result<bool, &'static str>,
    toplevel: PathBuf,
    tip: Result<Option<char>, &'static str>,
    inputs: Result<(Option<char>, GitAnswer<BaseBranch>), &'static str>,
}

impl RemovalReader for Reader {
    fn listed(&self, root: &Path) -> Result<Vec<PathBuf>, GitFailure> {
        match self.listed {
            Ok(true) => Ok(vec![root.to_path_buf(), self.toplevel.clone()]),
            Ok(false) => Ok(vec![root.to_path_buf()]),
            Err(found) => Err(failure(found)),
        }
    }

    fn branch_tip(&self, _root: &Path, _branch: &BranchName) -> Result<Option<Oid>, GitFailure> {
        self.tip.map(|tip| tip.map(oid)).map_err(failure)
    }

    fn proof_inputs(&self, _root: &Path, _branch: &BranchName) -> Result<ProofInputs, GitFailure> {
        match &self.inputs {
            Ok((tip, base)) => Ok(ProofInputs {
                tip: tip.map(oid),
                base: base.clone(),
            }),
            Err(found) => Err(failure(found)),
        }
    }

    fn lock(&self, _root: &Path, _toplevel: &Path) -> LockReading {
        LockReading::Unlocked
    }
}

fn reader(world: &World, listed: Result<bool, &'static str>) -> Reader {
    Reader {
        listed,
        toplevel: world.toplevel.clone(),
        tip: Ok(Some('a')),
        inputs: Ok((
            Some('a'),
            GitAnswer::known(base('b'), ElapsedMillis::new(0)),
        )),
    }
}

fn texts(report: &RemovalReport, words: Words) -> Vec<String> {
    report.lines(words).iter().map(Line::detail).collect()
}

fn run(
    removal: &WorktreeRemoval,
    remover: &dyn WorktreeRemover,
    deleter: &dyn BranchDeleter,
    reader: &dyn RemovalReader,
    store: Option<&Store>,
) -> RemovalReport {
    carry_out(
        removal,
        &RemovalPorts {
            remover,
            deleter,
            reader,
            store,
        },
    )
}

fn store_in(dir: &Path) -> Store {
    Store::open(dir.to_path_buf()).unwrap_or_else(|error| panic!("a store: {error}"))
}

fn raised(ids: &[&CardId]) -> TrackingState {
    let mut tracking = TrackingState::default();
    for id in ids {
        tracking = agentlemancer_core::domain::TrackingState::from_parts(
            agentlemancer_core::domain::TrackingStateParts {
                tracked: tracking
                    .tracked()
                    .into_iter()
                    .chain(std::iter::once((*id).clone()))
                    .collect(),
                ..parts_of(&tracking)
            },
        );
    }
    tracking
}

fn parts_of(tracking: &TrackingState) -> agentlemancer_core::domain::TrackingStateParts {
    agentlemancer_core::domain::TrackingStateParts {
        tracked: tracking.tracked(),
        buried: tracking.buried(),
        adopted: std::collections::BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    }
}

fn buried(tracking: &TrackingState, ids: &[&CardId]) -> TrackingState {
    let mut parts = parts_of(tracking);
    for id in ids {
        parts.tracked.remove(*id);
        parts.buried.insert((*id).clone());
    }
    TrackingState::from_parts(parts)
}

#[test]
fn the_read_back_is_gone_only_when_unlisted_and_the_folder_is_gone() {
    enum Folder {
        Present,
        Gone,
        Unreadable,
    }
    for folder in [Folder::Present, Folder::Gone, Folder::Unreadable] {
        for listed in [Ok(true), Ok(false), Err("exit 128")] {
            let world = world();
            match folder {
                Folder::Present => {}
                Folder::Gone => {
                    std::fs::remove_dir_all(&world.toplevel).unwrap_or_else(|e| panic!("{e}"));
                }
                Folder::Unreadable => {
                    std::fs::remove_dir_all(&world.toplevel).unwrap_or_else(|e| panic!("{e}"));
                    std::fs::write(&world.toplevel, b"x").unwrap_or_else(|e| panic!("{e}"));
                }
            }
            let back: WorktreeWorld = read_back(&reader(&world, listed), &world.target());
            let expected_gone = matches!(folder, Folder::Gone) && listed == Ok(false);
            assert_eq!(back.gone(), expected_gone, "{back:?}");
            let report = RemovalReport {
                name: "repo-feat".to_owned(),
                path: world.toplevel.clone(),
                buried: Vec::new(),
                worktree: Worktree::AfterError {
                    said: super::RemoverSaid::GitWroteNothing,
                    world: back,
                },
                bury: Bury::None,
                branch: Branch::None,
            };
            let line = texts(&report, Words::Necromancer).remove(0);
            let says = match (&folder, listed) {
                (Folder::Present, Ok(true)) => "it is still there",
                (Folder::Gone, Ok(false)) => "is gone, though git reported an error",
                (Folder::Present, Ok(false)) => "but its folder is still there",
                (Folder::Gone, Ok(true)) => "is gone, but git still lists the worktree",
                (Folder::Unreadable, Ok(true)) => "git still lists the worktree",
                (Folder::Unreadable, Ok(false)) => "git no longer lists the worktree",
                (Folder::Present, Err(_)) => "its folder is there",
                (Folder::Gone, Err(_)) => "its folder is gone",
                (Folder::Unreadable, Err(_)) => "its folder is unknown (not a directory)",
            };
            assert!(line.contains(says), "{says}: {line}");
            let (compact, plain) = match (&folder, listed) {
                (Folder::Present, Ok(true)) => (
                    "repo-feat was not removed",
                    "repo-feat was not deleted".to_owned(),
                ),
                (Folder::Gone, Ok(true)) => (
                    "repo-feat: folder gone, git still lists it",
                    "repo-feat: folder gone, git still lists it".to_owned(),
                ),
                (Folder::Present, Ok(false)) => (
                    "repo-feat: folder still there, git no longer lists it",
                    "repo-feat: folder still there, git no longer lists it".to_owned(),
                ),
                (Folder::Gone, Ok(false)) => continue,
                (Folder::Present | Folder::Gone | Folder::Unreadable, Err(_))
                | (Folder::Unreadable, Ok(true | false)) => (
                    "whether repo-feat was removed is unknown",
                    "whether repo-feat was deleted is unknown".to_owned(),
                ),
            };
            assert_eq!(report.summary(Words::Necromancer).1, compact);
            assert_eq!(report.summary(Words::Plain).1, plain);
        }
    }
}

#[test]
fn a_clean_removal_buries_then_deletes_a_branch_whose_inputs_still_hold() {
    let world = world();
    let data = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let store = store_in(data.path());
    let dead = card("s-dead");
    let before = raised(&[&dead]);
    store
        .save(&before)
        .unwrap_or_else(|error| panic!("{error}"));
    let after = buried(&before, &[&dead]);
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Delete(world.deletion('a', Some(base('b')))),
        Some(after),
        vec![(dead.clone(), "fix the parser".to_owned())],
    );
    let remover = remover(true, || Ok(()));
    let deleter = deleter(|| exits(0));
    let report = run(
        &removal,
        &remover,
        &deleter,
        &reader(&world, Ok(false)),
        Some(&store),
    );
    assert_eq!(report.worktree, Worktree::Removed);
    assert_eq!(report.bury, Bury::Saved);
    assert_eq!(
        report.branch,
        Branch::Deleted {
            branch: name("feat"),
            tip: oid('a'),
            evidence: MergeEvidence::Landed { base: name("main") },
        }
    );
    assert!(report.clean());
    let loaded = store.load().unwrap_or_else(|error| panic!("{error}"));
    assert!(loaded.is_buried(&dead));
    let lines = texts(&report, Words::Necromancer);
    assert!(lines[0].starts_with("removed the worktree "), "{lines:?}");
    assert_eq!(
        lines[1..],
        [
            "Buried 1 Dead Card in it: \"fix the parser\" — the Finder still lists it".to_owned(),
            "deleted branch feat (it was at aaaaaaa; merged: landed on main)".to_owned(),
        ]
    );
    assert_eq!(
        texts(&report, Words::Plain)[1],
        "hid 1 dead row in it: \"fix the parser\" — search still lists it"
    );
    assert_eq!(
        report.summary(Words::Necromancer),
        (
            "repo-feat removed · branch feat deleted · 1 Buried".to_owned(),
            "repo-feat removed · branch deleted".to_owned()
        )
    );
}

#[test]
fn a_removal_that_removed_and_then_failed_reads_gone_and_runs_the_later_steps() {
    // Operator ruling O1: the report states the world from the read-back alone; the error is
    // named as what git or the runner said, never as "could not be removed".
    for answer in [
        refused as fn() -> Result<(), WorktreeRemoveError>,
        || {
            Err(WorktreeRemoveError::Unavailable {
                bin: PathBuf::from("git"),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "no such file"),
            })
        },
        || {
            Err(WorktreeRemoveError::Timeout {
                argv: vec!["git".to_owned()],
                after_millis: 5_000,
            })
        },
    ] {
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::Delete(world.deletion('a', None)),
            None,
            Vec::new(),
        );
        let remover = remover(true, answer);
        let deleter = deleter(|| exits(0));
        let report = run(
            &removal,
            &remover,
            &deleter,
            &reader(&world, Ok(false)),
            None,
        );
        assert!(report.worktree.gone(), "{report:?}");
        assert!(
            matches!(report.branch, Branch::Deleted { .. }),
            "{report:?}"
        );
        assert_eq!(deleter.calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        let lines = texts(&report, Words::Necromancer).join("\n");
        assert!(
            lines.contains("is gone, though git reported an error"),
            "{lines}"
        );
        for claim in ["could not be removed", "was not removed", "already gone"] {
            assert!(!lines.contains(claim), "{claim}: {lines}");
        }
    }
}

#[test]
fn a_removal_git_refused_writes_nothing_else_and_reads_each_planned_step_back() {
    let dead = card("s-dead");
    for (tip, says) in [
        (Ok(Some('a')), "branch feat is still there at aaaaaaa"),
        (
            Ok(None),
            "branch feat is no longer there, though agentlemancer did not delete it",
        ),
        (
            Err("refused"),
            "whether branch feat is still there is unknown: it could not be read (refused)",
        ),
    ] {
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::Delete(world.deletion('a', None)),
            Some(buried(&raised(&[&dead]), &[&dead])),
            vec![(dead.clone(), String::new())],
        );
        let remover = remover(false, refused);
        let deleter = deleter(|| panic!("no branch write after a refused removal"));
        let mut scripted = reader(&world, Ok(true));
        scripted.tip = tip;
        let report = run(&removal, &remover, &deleter, &scripted, None);
        assert_eq!(report.bury, Bury::NotReached);
        assert!(!report.clean());
        let lines = texts(&report, Words::Necromancer);
        assert!(lines[0].ends_with("; it is still there"), "{lines:?}");
        assert_eq!(lines[1], "what git wrote:");
        assert_eq!(
            lines[2],
            "  fatal: 'repo-feat' contains modified or untracked files, use --force"
        );
        assert_eq!(
            lines[3..],
            [
                "nothing else was done".to_owned(),
                says.to_owned(),
                "no Card was Buried".to_owned()
            ]
        );
        assert_eq!(texts(&report, Words::Plain)[5], "no row was hidden");
        assert_eq!(
            report.summary(Words::Necromancer).1,
            "repo-feat was not removed"
        );
        assert!(
            !lines.iter().any(|line| line.contains("is kept")),
            "{lines:?}"
        );
    }
}

/// Re-read proof inputs: the tip and the base, or why they could not be read.
type Inputs = Result<(Option<char>, GitAnswer<BaseBranch>), &'static str>;

/// A deleter's scripted answer.
type DeleteAnswer = fn() -> Result<GitRun, BranchDeleteError>;

/// A scripted branch read: the tip (`None`: gone), or why it could not be read.
type TipRead = Result<Option<char>, &'static str>;

#[test]
#[expect(clippy::too_many_lines, reason = "one case per changed input")]
fn the_proofs_inputs_are_re_read_before_capital_d_and_any_change_keeps_the_branch() {
    let keep = |why| Branch::Kept {
        branch: name("feat"),
        why,
    };
    let known = |base| GitAnswer::known(base, ElapsedMillis::new(0));
    let renamed = BaseBranch {
        name: name("trunk"),
        ..base('b')
    };
    let cases: Vec<(Inputs, Branch, &str)> = vec![
        (
            Ok((Some('c'), known(base('b')))),
            keep(KeepReason::Moved {
                from: oid('a'),
                to: oid('c'),
            }),
            "branch feat is kept: its tip moved from aaaaaaa to ccccccc after it was proven merged",
        ),
        (
            Ok((Some('a'), known(base('d')))),
            keep(KeepReason::BaseMoved {
                base: name("main"),
                from: oid('b'),
                to: oid('d'),
            }),
            "branch feat is kept: the base main moved from bbbbbbb to ddddddd after it was proven \
             merged",
        ),
        (
            Ok((Some('a'), known(renamed))),
            keep(KeepReason::BaseChanged {
                from: name("main"),
                to: name("trunk"),
            }),
            "branch feat is kept: the base is now trunk, not main, which it was proven against",
        ),
        (
            Ok((
                Some('a'),
                GitAnswer::Unknown(failure("none of them exists")),
            )),
            keep(KeepReason::BaseUnread {
                found: "none of them exists".to_owned(),
            }),
            "branch feat is kept: the base it was proven against could not be re-read (none of \
             them exists)",
        ),
        (
            Ok((Some('a'), GitAnswer::NotAsked)),
            keep(KeepReason::BaseUnread {
                found: "no base branch".to_owned(),
            }),
            "branch feat is kept: the base it was proven against could not be re-read (no base \
             branch)",
        ),
        (
            Ok((None, known(base('b')))),
            Branch::AlreadyGone {
                branch: name("feat"),
            },
            "branch feat was already gone",
        ),
        (
            Err("exit 128"),
            Branch::KeptUnread {
                branch: name("feat"),
                found: "exit 128".to_owned(),
            },
            "agentlemancer did not delete branch feat: its tip could not be re-read (exit 128), so \
             whether it is still there is unknown",
        ),
    ];
    for (inputs, expected, line) in cases {
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::Delete(world.deletion('a', Some(base('b')))),
            None,
            Vec::new(),
        );
        let remover = remover(true, || Ok(()));
        let deleter = deleter(|| panic!("no write when an input changed"));
        let mut scripted = reader(&world, Ok(false));
        scripted.inputs = inputs;
        let report = run(&removal, &remover, &deleter, &scripted, None);
        assert_eq!(report.branch, expected);
        assert_eq!(texts(&report, Words::Necromancer)[1], line);
        let clean = matches!(report.branch, Branch::AlreadyGone { .. });
        assert_eq!(report.clean(), clean, "{report:?}");
    }
    // A pull request's proof has no base: only the tip is compared.
    let world = world();
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Delete(BranchDeletion::for_test(
            world.root.clone(),
            name("feat"),
            oid('a'),
            MergeEvidence::PullRequest {
                number: PrNumber::new(12),
            },
            None,
        )),
        None,
        Vec::new(),
    );
    let mut scripted = reader(&world, Ok(false));
    scripted.inputs = Ok((Some('a'), GitAnswer::NotAsked));
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter(|| exits(0)),
        &scripted,
        None,
    );
    assert!(
        matches!(report.branch, Branch::Deleted { .. }),
        "{report:?}"
    );
}

#[test]
fn a_branch_write_that_does_not_exit_zero_is_read_back_and_said_with_gits_words() {
    let cases: [(DeleteAnswer, TipRead, &str); 5] = [
        (
            || exits(1),
            Ok(Some('a')),
            "git branch -D feat exited with status 1; branch feat is still there at aaaaaaa",
        ),
        (
            || {
                Ok(GitRun {
                    status: None,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                })
            },
            Ok(None),
            "git branch -D feat was ended by a signal; branch feat is gone",
        ),
        (
            || {
                Err(BranchDeleteError::NotStarted {
                    bin: PathBuf::from("git"),
                    source: std::io::Error::new(std::io::ErrorKind::NotFound, "no git"),
                })
            },
            Ok(Some('a')),
            "git could not be started to delete branch feat (no git); branch feat is still there \
             at aaaaaaa",
        ),
        (
            || {
                Err(BranchDeleteError::Timeout {
                    argv: Vec::new(),
                    after_millis: 5_000,
                })
            },
            Err("refused"),
            "git branch -D feat did not finish within 5000 ms and was stopped; whether branch \
             feat still exists is unknown (refused)",
        ),
        (
            || {
                Err(BranchDeleteError::Lost {
                    argv: Vec::new(),
                    source: std::io::Error::other("ECHILD"),
                })
            },
            Ok(None),
            "lost track of git branch -D feat after starting it (ECHILD); branch feat is gone",
        ),
    ];
    for (answer, tip, line) in cases {
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::Delete(world.deletion('a', Some(base('b')))),
            None,
            Vec::new(),
        );
        let mut scripted = reader(&world, Ok(false));
        scripted.tip = tip;
        let report = run(
            &removal,
            &remover(true, || Ok(())),
            &deleter(answer),
            &scripted,
            None,
        );
        assert!(
            matches!(report.branch, Branch::AfterWrite { .. }),
            "{report:?}"
        );
        assert!(!report.clean());
        let lines = texts(&report, Words::Necromancer);
        assert_eq!(lines[1], line);
        if let Branch::AfterWrite {
            attempt: Attempt::Exit {
                status: Some(1), ..
            },
            ..
        } = report.branch
        {
            assert_eq!(lines[2], "what git wrote:");
            assert_eq!(
                lines[3],
                "  error: branch 'feat' is <U+001B>[31mchecked out"
            );
        }
    }
}

#[test]
fn a_failed_branch_write_keeps_gits_stderr_then_stdout_both_inert() {
    let world = world();
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Delete(world.deletion('a', Some(base('b')))),
        None,
        Vec::new(),
    );
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter(|| {
            Ok(GitRun {
                status: Some(1),
                stdout: b"stdout explanation\x1b[31m".to_vec(),
                stderr: b"error: \x1b[31mrefused\n".to_vec(),
            })
        }),
        &reader(&world, Ok(false)),
        None,
    );
    let lines = texts(&report, Words::Necromancer);
    assert_eq!(
        lines[1],
        "git branch -D feat exited with status 1; branch feat is still there at aaaaaaa"
    );
    assert_eq!(
        lines[2..],
        [
            "what git wrote:",
            "  error: <U+001B>[31mrefused",
            "  stdout explanation<U+001B>[31m",
        ]
    );
}

#[test]
fn a_pull_request_proven_tip_that_moved_before_capital_d_keeps_the_branch() {
    let world = world();
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Delete(BranchDeletion::for_test(
            world.root.clone(),
            name("feat"),
            oid('a'),
            MergeEvidence::PullRequest {
                number: PrNumber::new(12),
            },
            None,
        )),
        None,
        Vec::new(),
    );
    let mut scripted = reader(&world, Ok(false));
    scripted.inputs = Ok((Some('c'), GitAnswer::NotAsked));
    let deleter = deleter(|| exits(0));
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter,
        &scripted,
        None,
    );
    assert_eq!(deleter.calls.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(
        report.branch,
        Branch::Kept {
            branch: name("feat"),
            why: KeepReason::Moved {
                from: oid('a'),
                to: oid('c'),
            },
        }
    );
    assert_eq!(
        texts(&report, Words::Necromancer)[1],
        "branch feat is kept: its tip moved from aaaaaaa to ccccccc after it was proven merged"
    );
}

#[test]
fn a_bury_whose_save_errs_is_read_back_from_state_json() {
    use std::os::unix::fs::PermissionsExt as _;
    let dead = card("s-dead");
    let before = raised(&[&dead]);
    let after = buried(&before, &[&dead]);
    // The rename lands and the directory fsync is refused (a mode-0300 data dir): `state.json`
    // holds the Bury, durability unconfirmed.
    let data = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let store = store_in(data.path());
    store
        .save(&before)
        .unwrap_or_else(|error| panic!("{error}"));
    std::fs::set_permissions(data.path(), std::fs::Permissions::from_mode(0o300))
        .unwrap_or_else(|error| panic!("{error}"));
    let world = world();
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::NoBranch,
        Some(after.clone()),
        vec![(dead.clone(), String::new())],
    );
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter(|| panic!("no branch")),
        &reader(&world, Ok(false)),
        Some(&store),
    );
    std::fs::set_permissions(data.path(), std::fs::Permissions::from_mode(0o700))
        .unwrap_or_else(|error| panic!("{error}"));
    match &report.bury {
        Bury::AfterError {
            on_disk: OnDisk::All,
            ..
        } => {}
        other => panic!("the rename landed: {other:?}"),
    }
    assert!(!report.clean(), "durability is unconfirmed");
    let lines = texts(&report, Words::Necromancer);
    assert!(
        lines[1].starts_with(
            "the Bury of 1 Dead Card(s) is in state.json, but saving it reported an error"
        ),
        "{lines:?}"
    );
    assert_eq!(
        report.summary(Words::Necromancer).0,
        "repo-feat removed · Bury not confirmed"
    );

    // A save that fails before the rename (the data dir gone): `state.json` holds none of it.
    let gone = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let missing = Store::existing(gone.path().join("absent"));
    let world = self::world();
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::NoBranch,
        Some(after),
        vec![(dead, String::new())],
    );
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter(|| panic!("no branch")),
        &reader(&world, Ok(false)),
        Some(&missing),
    );
    assert!(
        matches!(
            report.bury,
            Bury::AfterError {
                on_disk: OnDisk::NoneOf,
                ..
            }
        ),
        "{report:?}"
    );
    // A missing `state.json` loads as the default and holds no standing at all: the line says
    // what was counted (none Buried), never that the Cards are still Raised.
    let line = &texts(&report, Words::Necromancer)[1];
    assert!(
        line.ends_with("state.json shows none of them Buried"),
        "{line}"
    );
    assert!(!line.contains("Raised"), "{line}");
    let plain = &texts(&report, Words::Plain)[1];
    assert!(
        plain.ends_with("state.json shows none of them hidden"),
        "{plain}"
    );
}

#[test]
fn clean_is_gone_and_every_asked_step_done() {
    let world = world();
    let base_report = RemovalReport {
        name: "repo-feat".to_owned(),
        path: world.toplevel.clone(),
        buried: Vec::new(),
        worktree: Worktree::Removed,
        bury: Bury::None,
        branch: Branch::None,
    };
    let keep = |why| Branch::Kept {
        branch: name("feat"),
        why,
    };
    for (branch, clean) in [
        (keep(KeepReason::NotAsked), true),
        (keep(KeepReason::Unchecked), true),
        (keep(KeepReason::NotProven), true),
        (keep(KeepReason::NoLongerProven), false),
        (keep(KeepReason::NoLongerOnBranch), false),
        (
            Branch::AlreadyGone {
                branch: name("feat"),
            },
            true,
        ),
    ] {
        let report = RemovalReport {
            branch,
            ..base_report.clone()
        };
        assert_eq!(report.clean(), clean, "{report:?}");
    }
    for (bury, clean) in [
        (Bury::Saved, true),
        (Bury::NoStore, false),
        (Bury::NotReached, false),
    ] {
        let report = RemovalReport {
            bury,
            ..base_report.clone()
        };
        assert_eq!(report.clean(), clean, "{report:?}");
    }
    let not_gone = RemovalReport {
        worktree: Worktree::AfterError {
            said: super::RemoverSaid::FolderMissing,
            world: WorktreeWorld {
                listed: Ok(true),
                folder: GitAnswer::NotAsked,
            },
        },
        ..base_report
    };
    assert!(!not_gone.clean());
}

#[test]
#[expect(clippy::too_many_lines, reason = "one case per branch step")]
fn the_footer_says_what_each_branch_step_read_and_never_more() {
    let base_report = RemovalReport {
        name: "repo-feat".to_owned(),
        path: PathBuf::from("/w/repo-feat"),
        buried: Vec::new(),
        worktree: Worktree::Removed,
        bury: Bury::None,
        branch: Branch::None,
    };
    let keep = |why| Branch::Kept {
        branch: name("feat"),
        why,
    };
    let after = |now| Branch::AfterWrite {
        branch: name("feat"),
        attempt: Attempt::Exit {
            status: Some(1),
            wrote: String::new(),
        },
        now,
    };
    let cases: Vec<(Branch, &str, &str)> = vec![
        (Branch::None, "", ""),
        (
            Branch::Deleted {
                branch: name("feat"),
                tip: oid('a'),
                evidence: MergeEvidence::Landed { base: name("main") },
            },
            " · branch feat deleted",
            " · branch deleted",
        ),
        (
            keep(KeepReason::Unchecked),
            " · branch feat kept",
            " · branch kept",
        ),
        (
            keep(KeepReason::Moved {
                from: oid('a'),
                to: oid('c'),
            }),
            " · branch feat kept: its tip moved",
            " · branch kept",
        ),
        (
            keep(KeepReason::BaseMoved {
                base: name("main"),
                from: oid('b'),
                to: oid('d'),
            }),
            " · branch feat kept: the base moved",
            " · branch kept",
        ),
        (
            keep(KeepReason::BaseChanged {
                from: name("main"),
                to: name("trunk"),
            }),
            " · branch feat kept: the base changed",
            " · branch kept",
        ),
        (
            keep(KeepReason::BaseUnread {
                found: "exit 128".to_owned(),
            }),
            " · branch feat kept: the base could not be re-read",
            " · branch kept",
        ),
        (
            Branch::KeptUnread {
                branch: name("feat"),
                found: "exit 128".to_owned(),
            },
            " · branch feat not deleted, whether it is there is unknown",
            " · branch unknown",
        ),
        (after(Ok(None)), " · branch feat gone", " · branch gone"),
        (
            after(Ok(Some(oid('a')))),
            " · branch feat not deleted",
            " · branch not deleted",
        ),
        (
            after(Err("exit 128".to_owned())),
            " · branch feat unknown",
            " · branch unknown",
        ),
    ];
    for (branch, full, compact) in cases {
        let report = RemovalReport {
            branch,
            ..base_report.clone()
        };
        let (said_full, said_compact) = report.summary(Words::Necromancer);
        assert_eq!(said_full, format!("repo-feat removed{full}"), "{report:?}");
        assert_eq!(
            said_compact,
            format!("repo-feat removed{compact}"),
            "{report:?}"
        );
        assert_eq!(
            report.summary(Words::Plain).1,
            format!("repo-feat deleted{compact}"),
            "{report:?}"
        );
    }
}

#[test]
fn a_refused_removal_leaves_state_json_byte_identical_and_the_card_raised() {
    let world = world();
    let data = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let store = store_in(data.path());
    let dead = card("s-dead");
    let before = raised(&[&dead]);
    store
        .save(&before)
        .unwrap_or_else(|error| panic!("{error}"));
    let on_disk = std::fs::read(data.path().join("state.json"))
        .unwrap_or_else(|error| panic!("state.json: {error}"));
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Keep {
            branch: name("feat"),
            why: KeepReason::NotAsked,
        },
        Some(buried(&before, &[&dead])),
        vec![(dead.clone(), String::new())],
    );
    let remover = remover(false, refused);
    let deleter = deleter(|| panic!("no branch write after a refused removal"));
    let report = run(
        &removal,
        &remover,
        &deleter,
        &reader(&world, Ok(true)),
        Some(&store),
    );
    assert_eq!(report.bury, Bury::NotReached);
    assert_eq!(
        std::fs::read(data.path().join("state.json")).unwrap_or_default(),
        on_disk,
        "no Bury was written"
    );
    let loaded = store.load().unwrap_or_else(|error| panic!("{error}"));
    assert!(!loaded.is_buried(&dead));
    assert!(loaded.tracked().contains(&dead), "the Card is still Raised");
}

#[test]
fn a_branch_kept_by_decision_is_said_kept_only_where_the_read_found_it() {
    for (tip, expected, clean_words) in [
        (
            Ok(Some('a')),
            Branch::Kept {
                branch: name("feat"),
                why: KeepReason::NotAsked,
            },
            "branch feat is kept",
        ),
        (
            Ok(None),
            Branch::AlreadyGone {
                branch: name("feat"),
            },
            "branch feat was already gone",
        ),
        (
            Err("exit 128"),
            Branch::KeptUnread {
                branch: name("feat"),
                found: "exit 128".to_owned(),
            },
            "whether it is still there is unknown",
        ),
    ] {
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::Keep {
                branch: name("feat"),
                why: KeepReason::NotAsked,
            },
            None,
            Vec::new(),
        );
        let mut reading = reader(&world, Ok(false));
        reading.tip = tip;
        let report = run(
            &removal,
            &remover(true, || Ok(())),
            &deleter(|| panic!("no branch write")),
            &reading,
            None,
        );
        assert_eq!(report.branch, expected);
        let lines = texts(&report, Words::Necromancer);
        assert!(
            lines.iter().any(|line| line.contains(clean_words)),
            "{lines:?}"
        );
        if matches!(expected, Branch::KeptUnread { .. }) {
            assert!(
                !lines.iter().any(|line| line.contains("is kept")),
                "an unread branch is never said kept: {lines:?}"
            );
        }
    }
}

/// A branch deleter that, when called, reads the real `state.json` and records whether the
/// planned Cards were already Buried on disk: the Bury is durable before the branch is touched.
struct OrderedDeleter {
    data: PathBuf,
    ids: Vec<CardId>,
    saw_buried: std::sync::Mutex<Option<bool>>,
}

impl BranchDeleter for OrderedDeleter {
    fn delete(&self, _deletion: &BranchDeletion) -> Result<GitRun, BranchDeleteError> {
        let state = store_in(&self.data)
            .load()
            .unwrap_or_else(|error| panic!("state.json at the branch write: {error}"));
        let all = self.ids.iter().all(|id| state.is_buried(id));
        if let Ok(mut seen) = self.saw_buried.lock() {
            *seen = Some(all);
        }
        exits(0)
    }
}

#[test]
fn the_bury_is_on_disk_before_the_branch_write_runs() {
    let world = world();
    let data = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let store = store_in(data.path());
    let (a, b) = (card("s-a"), card("s-b"));
    let before = raised(&[&a, &b]);
    store
        .save(&before)
        .unwrap_or_else(|error| panic!("{error}"));
    let removal = WorktreeRemoval::for_test(
        world.target(),
        BranchStep::Delete(world.deletion('a', Some(base('b')))),
        Some(buried(&before, &[&a, &b])),
        vec![(a.clone(), String::new()), (b.clone(), String::new())],
    );
    let deleter = OrderedDeleter {
        data: data.path().to_path_buf(),
        ids: vec![a, b],
        saw_buried: std::sync::Mutex::new(None),
    };
    let report = run(
        &removal,
        &remover(true, || Ok(())),
        &deleter,
        &reader(&world, Ok(false)),
        Some(&store),
    );
    assert!(report.clean(), "{report:?}");
    assert_eq!(
        *deleter
            .saw_buried
            .lock()
            .unwrap_or_else(|error| panic!("{error}")),
        Some(true),
        "the branch was written before state.json held the Bury, or never"
    );
}

#[test]
fn a_save_that_fails_reports_the_count_state_json_shows_and_an_unreadable_one_unknown() {
    use std::os::unix::fs::PermissionsExt as _;
    let (a, b) = (card("s-a"), card("s-b"));
    // `state.json` already holds `a` Buried and `b` Raised; the data dir refuses a new file, so
    // the save fails before its rename and the disk keeps exactly one of the two planned Buries.
    let both = raised(&[&a, &b]);
    let on_disk = buried(&both, &[&a]);
    let after = buried(&on_disk, &[&b]);
    let data = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
    let store = store_in(data.path());
    store
        .save(&on_disk)
        .unwrap_or_else(|error| panic!("{error}"));
    let planned = vec![(a.clone(), String::new()), (b.clone(), String::new())];
    let attempt = |data: &Path, store: &Store| {
        std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o500))
            .unwrap_or_else(|error| panic!("{error}"));
        let world = world();
        let removal = WorktreeRemoval::for_test(
            world.target(),
            BranchStep::NoBranch,
            Some(after.clone()),
            planned.clone(),
        );
        let report = run(
            &removal,
            &remover(true, || Ok(())),
            &deleter(|| panic!("no branch")),
            &reader(&world, Ok(false)),
            Some(store),
        );
        std::fs::set_permissions(data, std::fs::Permissions::from_mode(0o700))
            .unwrap_or_else(|error| panic!("{error}"));
        report
    };
    let report = attempt(data.path(), &store);
    match &report.bury {
        Bury::AfterError {
            on_disk: OnDisk::Some { k: 1 },
            ..
        } => {}
        other => panic!("one of two Buries on disk: {other:?}"),
    }
    assert!(!report.clean());
    let lines = texts(&report, Words::Necromancer);
    assert!(
        lines[1].starts_with("saving the Bury of 2 Dead Card(s) reported an error")
            && lines[1].ends_with("state.json shows 1 of them Buried"),
        "{lines:?}"
    );

    // The same failed save beside a `state.json` that cannot be read back says unknown.
    std::fs::write(data.path().join("state.json"), b"{ not json")
        .unwrap_or_else(|error| panic!("{error}"));
    let report = attempt(data.path(), &store);
    match &report.bury {
        Bury::AfterError {
            on_disk: OnDisk::Unknown { .. },
            ..
        } => {}
        other => panic!("an unreadable state.json is unknown: {other:?}"),
    }
}

// ---- `carry_out_forced` (ADR-0055): the same steps, the one `--force` as step 1 ---------------

/// A remover that refuses the plain call outright and answers the forced one, so a test proves
/// which of the two a carry-out reached.
struct ForceOnly {
    removes: bool,
    answer: fn() -> Result<(), WorktreeRemoveError>,
}

impl WorktreeRemover for ForceOnly {
    fn remove(&self, _target: &WorktreeTarget) -> Result<(), WorktreeRemoveError> {
        panic!("the forced carry-out never calls the plain remove")
    }

    fn read_loss(&self, _target: &WorktreeTarget) -> LossReading {
        panic!("a carry-out reads no loss set")
    }

    fn force_remove(&self, force: &ConfirmedForce) -> Result<(), WorktreeRemoveError> {
        if self.removes {
            let _ = std::fs::remove_dir_all(force.removal().target().toplevel());
        }
        (self.answer)()
    }
}

fn forced(world: &World, step: BranchStep) -> ConfirmedForce {
    ConfirmedForce::for_test(WorktreeRemoval::for_test(
        world.target(),
        step,
        None,
        Vec::new(),
    ))
}

fn run_forced(
    force: &ConfirmedForce,
    remover: &dyn WorktreeRemover,
    deleter: &dyn BranchDeleter,
    reader: &dyn RemovalReader,
) -> RemovalReport {
    super::carry_out_forced(
        force,
        &RemovalPorts {
            remover,
            deleter,
            reader,
            store: None,
        },
    )
}

#[test]
fn a_forced_removal_reaches_only_the_forced_call_and_reports_the_removed_worktree() {
    let world = world();
    let force = forced(&world, BranchStep::NoBranch);
    let remover = ForceOnly {
        removes: true,
        answer: || Ok(()),
    };
    let deleter = deleter(|| panic!("no branch step runs"));
    let report = run_forced(&force, &remover, &deleter, &reader(&world, Ok(false)));
    assert_eq!(report.worktree, Worktree::Removed);
    assert!(report.worktree.gone());
    assert_eq!(report.branch, Branch::None);
}

#[test]
fn a_forced_removal_that_git_refuses_is_read_back_and_nothing_after_it_runs() {
    let world = world();
    let step = BranchStep::Delete(world.deletion('a', None));
    let force = forced(&world, step);
    let remover = ForceOnly {
        removes: false,
        answer: refused,
    };
    let deleter = deleter(|| panic!("a worktree that is not gone never reaches `-D`"));
    let report = run_forced(&force, &remover, &deleter, &reader(&world, Ok(true)));
    assert!(!report.worktree.gone());
    assert!(matches!(
        report.worktree,
        Worktree::AfterError {
            said: super::RemoverSaid::GitWrote { .. },
            ..
        }
    ));
    assert!(
        matches!(report.branch, Branch::NotReached { .. }),
        "{:?}",
        report.branch
    );
    assert_eq!(report.bury, Bury::None);
}

#[test]
fn a_forced_removal_that_removed_then_failed_is_told_from_the_world_not_the_error() {
    let world = world();
    let force = forced(&world, BranchStep::NoBranch);
    let remover = ForceOnly {
        removes: true,
        answer: refused,
    };
    let deleter = deleter(|| panic!("no branch step runs"));
    let report = run_forced(&force, &remover, &deleter, &reader(&world, Ok(false)));
    assert!(
        report.worktree.gone(),
        "the listing and the folder show it gone"
    );
    assert!(matches!(report.worktree, Worktree::AfterError { .. }));
}

#[test]
fn a_signalled_remover_is_said_as_such_and_never_as_git_refusing() {
    use super::RemoverSaid;
    let error = WorktreeRemoveError::Signaled {
        argv: Vec::new(),
        signal: Some(15),
    };
    let said = RemoverSaid::of(&error);
    assert_eq!(said, RemoverSaid::Signaled { signal: Some(15) });
    let lines = said.lines();
    assert_eq!(
        lines,
        vec![Line::Ours(
            "git worktree remove was ended by signal 15 before it finished".to_owned()
        )]
    );
    assert_eq!(
        RemoverSaid::Signaled { signal: None }.lines(),
        vec![Line::Ours(
            "git worktree remove was ended by a signal before it finished".to_owned()
        )]
    );
}
