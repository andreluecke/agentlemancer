//! `ADR-0056`'s pure rules: Rule Pe (what the preview offers), Rule Pr (what a Yes may write) and
//! what a prune came to.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{
    ConfirmedPrune, PruneRan, PruneRefusal, PruneSurvey, prune_report, recheck, survey_verdict,
};
use crate::git_facts::{ChamberEntry, FolderPresence, GitAnswer, GitFailure, Inapplicable};
use crate::ports::{PruneOutput, WorktreePruneError};
use crate::tick_schedule::ElapsedMillis;

const AT: ElapsedMillis = ElapsedMillis::new(0);

fn entry(path: &str, prunable: bool, locked: bool) -> ChamberEntry {
    ChamberEntry {
        path: PathBuf::from(path),
        head: None,
        branch: None,
        bare: false,
        locked,
        prunable,
    }
}

fn gone() -> GitAnswer<FolderPresence> {
    GitAnswer::known(FolderPresence::Gone, AT)
}

fn present() -> GitAnswer<FolderPresence> {
    GitAnswer::known(FolderPresence::Present, AT)
}

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "a fact".to_owned(),
        found: found.to_owned(),
        at: AT,
    }
}

fn survey(
    entries: Vec<ChamberEntry>,
    presence: Vec<(&str, GitAnswer<FolderPresence>)>,
) -> PruneSurvey {
    PruneSurvey {
        root: PathBuf::from("/w/repo"),
        project: "repo".to_owned(),
        entries: Ok(entries),
        presence: presence
            .into_iter()
            .map(|(path, answer)| (PathBuf::from(path), answer))
            .collect::<BTreeMap<_, _>>(),
        creating: None,
        sweeping: None,
        pruning: false,
    }
}

fn stale_two() -> PruneSurvey {
    survey(
        vec![
            entry("/w/repo", false, false),
            entry("/w/b", true, false),
            entry("/w/a", true, false),
            entry("/w/ok", false, false),
        ],
        vec![("/w/b", gone()), ("/w/a", gone())],
    )
}

fn paths(preview: &super::PrunePreview) -> Vec<&str> {
    preview
        .candidates()
        .iter()
        .filter_map(|p| p.to_str())
        .collect()
}

#[test]
fn only_prunable_entries_with_a_folder_known_gone_are_candidates_in_raw_byte_order() {
    let preview = survey_verdict(&stale_two());
    let Ok(preview) = preview else {
        panic!("a preview: {preview:?}");
    };
    assert_eq!(paths(&preview), ["/w/a", "/w/b"]);
    assert_eq!(preview.project(), "repo");
}

#[test]
fn the_main_checkout_a_bare_entry_and_a_locked_one_are_never_candidates() {
    let mut bare = entry("/w/hub.git", true, false);
    bare.bare = true;
    let survey = survey(
        vec![
            entry("/w/repo", true, false),
            bare,
            entry("/w/held", true, true),
            entry("/w/gone", true, false),
        ],
        vec![
            ("/w/repo", gone()),
            ("/w/held", gone()),
            ("/w/gone", gone()),
        ],
    );
    let Ok(preview) = survey_verdict(&survey) else {
        panic!("a preview");
    };
    assert_eq!(paths(&preview), ["/w/gone"]);
}

#[test]
fn a_prunable_entry_whose_folder_is_there_or_unread_refuses_the_whole_prune() {
    let there = survey(
        vec![
            entry("/w/repo", false, false),
            entry("/w/gone", true, false),
            entry("/w/there", true, false),
        ],
        vec![("/w/gone", gone()), ("/w/there", present())],
    );
    assert_eq!(
        survey_verdict(&there),
        Err(PruneRefusal::FolderThere {
            path: PathBuf::from("/w/there")
        })
    );
    let unread = survey(
        vec![entry("/w/repo", false, false), entry("/w/x", true, false)],
        vec![("/w/x", GitAnswer::Unknown(failure("permission denied")))],
    );
    assert_eq!(
        survey_verdict(&unread),
        Err(PruneRefusal::FolderUnread {
            path: PathBuf::from("/w/x"),
            found: "permission denied".to_owned()
        })
    );
    // A presence never asked, or not applicable, is not absence either.
    for answer in [
        GitAnswer::NotAsked,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase),
    ] {
        let survey = survey(
            vec![entry("/w/repo", false, false), entry("/w/x", true, false)],
            vec![("/w/x", answer)],
        );
        assert!(matches!(
            survey_verdict(&survey),
            Err(PruneRefusal::FolderUnread { .. })
        ));
    }
    let unmapped = survey(
        vec![entry("/w/repo", false, false), entry("/w/x", true, false)],
        Vec::new(),
    );
    assert!(matches!(
        survey_verdict(&unmapped),
        Err(PruneRefusal::FolderUnread { .. })
    ));
}

#[test]
fn nothing_stale_and_each_gate_refuse_before_a_question() {
    let nothing = survey(vec![entry("/w/repo", false, false)], Vec::new());
    assert_eq!(survey_verdict(&nothing), Err(PruneRefusal::NothingStale));
    let mut unlisted = stale_two();
    unlisted.entries = Err(failure("not a repository"));
    assert_eq!(
        survey_verdict(&unlisted),
        Err(PruneRefusal::ListingUnread {
            found: "not a repository".to_owned()
        })
    );
    let mut creating = stale_two();
    creating.creating = Some("new".to_owned());
    creating.sweeping = Some("repo".to_owned());
    creating.pruning = true;
    assert_eq!(
        survey_verdict(&creating),
        Err(PruneRefusal::CreationRunning("new".to_owned())),
        "creation first"
    );
    creating.creating = None;
    assert_eq!(
        survey_verdict(&creating),
        Err(PruneRefusal::SweepRunning("repo".to_owned()))
    );
    creating.sweeping = None;
    assert_eq!(survey_verdict(&creating), Err(PruneRefusal::PruneRunning));
}

fn previewed() -> super::PrunePreview {
    survey_verdict(&stale_two()).unwrap_or_else(|why| panic!("a preview: {why:?}"))
}

#[test]
fn a_yes_over_the_same_set_and_a_dry_run_that_agrees_is_confirmed() {
    let confirmed = recheck(&previewed(), &stale_two(), &Ok(2));
    let Ok(confirmed) = confirmed else {
        panic!("confirmed: {confirmed:?}");
    };
    assert_eq!(confirmed.candidates().len(), 2);
    assert_eq!(confirmed.root(), std::path::Path::new("/w/repo"));
}

#[test]
fn a_set_that_moved_writes_nothing_and_names_each_path() {
    let preview = previewed();
    // `/w/b`'s folder came back; `/w/c` went.
    let moved = survey(
        vec![
            entry("/w/repo", false, false),
            entry("/w/c", true, false),
            entry("/w/a", true, false),
            entry("/w/b", false, false),
        ],
        vec![("/w/c", gone()), ("/w/a", gone())],
    );
    assert_eq!(
        recheck(&preview, &moved, &Ok(2)),
        Err(PruneRefusal::SetChanged {
            now_stale: vec![PathBuf::from("/w/c")],
            no_longer: vec![PathBuf::from("/w/b")],
        })
    );
    // The fresh survey's own refusal comes through as it is.
    let mut creating = stale_two();
    creating.creating = Some("n".to_owned());
    assert_eq!(
        recheck(&preview, &creating, &Ok(2)),
        Err(PruneRefusal::CreationRunning("n".to_owned()))
    );
}

#[test]
fn git_must_agree_with_the_preview_and_an_unread_dry_run_proves_nothing() {
    let preview = previewed();
    assert_eq!(
        recheck(&preview, &stale_two(), &Ok(3)),
        Err(PruneRefusal::GitWouldPruneMore {
            previewed: 2,
            git: 3
        })
    );
    assert_eq!(
        recheck(&preview, &stale_two(), &Ok(0)),
        Err(PruneRefusal::GitWouldPruneMore {
            previewed: 2,
            git: 0
        })
    );
    assert_eq!(
        recheck(&preview, &stale_two(), &Err("timed out".to_owned())),
        Err(PruneRefusal::NativeUnread {
            found: "timed out".to_owned()
        })
    );
}

fn confirmed() -> ConfirmedPrune {
    recheck(&previewed(), &stale_two(), &Ok(2)).unwrap_or_else(|why| panic!("{why:?}"))
}

#[expect(clippy::unnecessary_wraps, reason = "`after` as the report takes it")]
fn listing(paths: &[&str]) -> Result<Vec<ChamberEntry>, GitFailure> {
    Ok(paths.iter().map(|path| entry(path, false, false)).collect())
}

#[expect(clippy::unnecessary_wraps, reason = "the port's own return shape")]
fn clean_output() -> Result<PruneOutput, WorktreePruneError> {
    Ok(PruneOutput {
        stdout: Vec::new(),
        stderr: b"Removing worktrees/a: gitdir file points to non-existent location\n".to_vec(),
    })
}

#[test]
fn the_count_is_what_the_read_back_no_longer_lists() {
    let report = prune_report(
        "repo",
        &confirmed(),
        clean_output(),
        listing(&["/w/repo", "/w/ok"]),
    );
    assert_eq!(report.count(), Some(2));
    assert_eq!(report.footer(), "Pruned 2 registrations");
    assert!(report.clean());
    // One stayed: counted by observation, never by exit or prose.
    let partial = prune_report(
        "repo",
        &confirmed(),
        clean_output(),
        listing(&["/w/repo", "/w/ok", "/w/b"]),
    );
    assert_eq!(partial.count(), Some(1));
    assert_eq!(partial.footer(), "Pruned 1 registrations");
    assert!(!partial.clean());
    assert!(
        partial
            .lines()
            .contains(&"still registered /w/b".to_owned())
    );
    assert!(partial.lines().contains(&"pruned /w/a".to_owned()));
}

#[test]
fn nothing_observed_pruned_or_no_read_back_is_never_a_count() {
    let none = prune_report(
        "repo",
        &confirmed(),
        clean_output(),
        listing(&["/w/repo", "/w/a", "/w/b"]),
    );
    assert_eq!(none.footer(), "Registrations could not be pruned");
    let unread = prune_report(
        "repo",
        &confirmed(),
        clean_output(),
        Err(failure("git exited 128")),
    );
    assert_eq!(unread.count(), None);
    assert_eq!(unread.footer(), "Registrations could not be pruned");
    assert!(!unread.clean());
    assert!(
        unread
            .lines()
            .iter()
            .any(|line| line.starts_with("whether they were pruned is unknown"))
    );
}

#[test]
fn a_non_zero_lost_or_timed_out_run_is_told_from_the_listing_not_the_exit() {
    let exited = prune_report(
        "repo",
        &confirmed(),
        Err(WorktreePruneError::Exited {
            argv: vec!["git".to_owned()],
            status: Some(1),
            stderr: b"error: \x1b[31mbad\n".to_vec(),
            stdout: Vec::new(),
        }),
        listing(&["/w/repo", "/w/ok"]),
    );
    assert_eq!(
        exited.count(),
        Some(2),
        "both are gone whatever the exit said"
    );
    assert!(!exited.clean());
    let lines = exited.lines();
    assert!(lines.contains(&"git worktree prune exited 1".to_owned()));
    assert!(lines.iter().all(|line| !line.contains('\u{1b}')));
    assert!(matches!(exited.ran, PruneRan::Exited { .. }));
    let timed = prune_report(
        "repo",
        &confirmed(),
        Err(WorktreePruneError::Timeout {
            argv: Vec::new(),
            after_millis: 5000,
        }),
        listing(&["/w/repo", "/w/ok", "/w/a", "/w/b"]),
    );
    assert!(
        timed.lines().contains(
            &"git worktree prune did not finish within 5000 ms and was stopped".to_owned()
        )
    );
    let lost = prune_report(
        "repo",
        &confirmed(),
        Err(WorktreePruneError::Lost {
            argv: Vec::new(),
            source: std::io::Error::other("gone"),
        }),
        listing(&["/w/repo"]),
    );
    assert!(
        lost.lines()
            .contains(&"lost track of git worktree prune after starting it (gone)".to_owned())
    );
    let not_started = prune_report(
        "repo",
        &confirmed(),
        Err(WorktreePruneError::NotStarted {
            bin: PathBuf::from("git"),
            source: std::io::Error::other("no git"),
        }),
        listing(&["/w/repo", "/w/a", "/w/b"]),
    );
    assert!(
        not_started
            .lines()
            .contains(&"git could not be run: git (no git)".to_owned())
    );
}

#[test]
fn a_registration_that_vanished_unpreviewed_is_said_and_never_counted() {
    // `/w/ok` was listed before and is gone after, but was never previewed.
    let report = prune_report("repo", &confirmed(), clean_output(), listing(&["/w/repo"]));
    assert_eq!(report.count(), Some(2));
    assert_eq!(report.also_gone, vec![PathBuf::from("/w/ok")]);
    assert!(
        report
            .lines()
            .contains(&"also no longer registered /w/ok".to_owned())
    );
    assert!(!report.clean());
}

#[test]
fn git_writing_on_stdout_is_kept_and_quoted_never_discarded() {
    let report = prune_report(
        "repo",
        &confirmed(),
        Ok(PruneOutput {
            stdout: b"surprise\n".to_vec(),
            stderr: b"Removing worktrees/a: x\n".to_vec(),
        }),
        listing(&["/w/repo", "/w/ok"]),
    );
    assert!(!report.clean());
    let lines = report.lines();
    assert!(lines.contains(&"  Removing worktrees/a: x".to_owned()));
    assert!(lines.contains(&"  surprise".to_owned()));
}

#[test]
fn every_refusal_has_the_designs_words_with_foreign_text_inert() {
    let cases = [
        (
            PruneRefusal::ListingUnread {
                found: "x\u{1b}[2J".to_owned(),
            },
            "the worktree listing could not be read: x<U+001B>[2J",
        ),
        (
            PruneRefusal::NothingStale,
            "no registration of \"repo\" is stale",
        ),
        (
            PruneRefusal::FolderThere {
                path: PathBuf::from("/w/t"),
            },
            "/w/t: git would prune it, but its folder is there",
        ),
        (
            PruneRefusal::FolderUnread {
                path: PathBuf::from("/w/t"),
                found: "denied".to_owned(),
            },
            "/w/t: git would prune it, but whether its folder is there could not be read (denied)",
        ),
        (PruneRefusal::PruneRunning, "a prune is already running"),
        (
            PruneRefusal::GitWouldPruneMore {
                previewed: 2,
                git: 3,
            },
            "git would prune 3 registrations; the preview showed 2",
        ),
        (
            PruneRefusal::NativeUnread {
                found: "boom".to_owned(),
            },
            "git could not say what it would prune: boom",
        ),
    ];
    for (refusal, words) in cases {
        let lines = refusal.lines("repo");
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains(words) || lines[0] == words,
            "{:?} vs {words:?}",
            lines[0]
        );
        assert!(!lines[0].contains('\u{1b}'));
    }
    let moved = PruneRefusal::SetChanged {
        now_stale: vec![PathBuf::from("/w/c")],
        no_longer: vec![PathBuf::from("/w/b")],
    };
    assert_eq!(
        moved.lines("repo"),
        [
            "the stale registrations changed since the preview: /w/c is stale now",
            "the stale registrations changed since the preview: /w/b is no longer stale"
        ]
    );
}
