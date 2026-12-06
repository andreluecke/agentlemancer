//! `ADR-0045`'s pure sweep rules: the mark and note of a swept row in the order the ADR
//! decides them, every note's words with foreign text inert, the survey's verdict from Rule Rw's
//! answer, and the question's lines.

use std::path::PathBuf;

use super::{
    ChangesUnread, SweepCandidate, SweepHold, SweepMark, SweepNote, SweepVerdict, changes,
    progress_words, question, summary_words, survey_verdict, sweep_hold, sweep_row,
};
use crate::domain::{Chamber, ChamberId, ListingProvenance, TreeKind};
use crate::git_facts::{
    BranchName, ChamberFacts, GitAnswer, GitFailure, Inapplicable, Oid, RefName, Upstream,
};
use crate::github::PrNumber;
use crate::lexicon::Words;
use crate::plan::{
    Confirmation, ConfirmationDefault, ConfirmationReason, Intent, Planned, Refusal, RefusalReason,
    SweepPick,
};
use crate::tick_schedule::ElapsedMillis;
use crate::worktree_remove::{
    BranchChoice, BranchVerdict, MergeEvidence, NotProvenWhy, PrNote, RemovalFacts, RemovalRefusal,
    RemoveAnswer,
};

const AT: ElapsedMillis = ElapsedMillis::new(0);

fn oid() -> Oid {
    Oid::parse(&"a".repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

fn branch(name: &str) -> BranchName {
    BranchName::new(name.to_owned())
}

fn row(main: bool) -> Chamber {
    Chamber {
        id: ChamberId::new(PathBuf::from("/w/repo-feat")),
        title: "repo-feat".to_owned(),
        short: "feat".to_owned(),
        branch: None,
        main,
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
    }
}

fn clean(mut chamber: Chamber) -> Chamber {
    chamber.facts.changed = GitAnswer::known(0, AT);
    chamber.facts.untracked = GitAnswer::known(0, AT);
    chamber.facts.conflicted = GitAnswer::known(0, AT);
    chamber
}

fn proven() -> SweepVerdict {
    SweepVerdict::Candidate(SweepCandidate {
        choice: BranchChoice::Checked {
            branch: branch("feat"),
            tip: oid(),
        },
        verdict: Some(BranchVerdict::Proven {
            branch: branch("feat"),
            tip: oid(),
            evidence: MergeEvidence::Landed {
                base: branch("main"),
            },
            base: None,
        }),
        open_panes: (0, Vec::new()),
        buried: 0,
    })
}

fn not_proven(pr: Option<PrNote>) -> SweepVerdict {
    SweepVerdict::Candidate(SweepCandidate {
        choice: BranchChoice::NotProven {
            branch: branch("feat"),
        },
        verdict: Some(BranchVerdict::NotProven {
            branch: branch("feat"),
            tip: Some(oid()),
            why: NotProvenWhy::NoOwnCommits,
            pr,
        }),
        open_panes: (0, Vec::new()),
        buried: 0,
    })
}

#[test]
fn only_proof_is_pre_checked() {
    assert!(matches!(&proven(), SweepVerdict::Candidate(c) if c.proven()));
    assert!(matches!(&not_proven(None), SweepVerdict::Candidate(c) if !c.proven()));
    let detached = SweepCandidate {
        choice: BranchChoice::NoBranch,
        verdict: None,
        open_panes: (0, Vec::new()),
        buried: 0,
    };
    assert!(!detached.proven());
}

#[test]
fn holds_come_first_and_the_main_checkout_is_never_a_box() {
    assert_eq!(sweep_hold(&row(true)), Some(SweepHold::MainCheckout));
    assert_eq!(sweep_hold(&row(false)), None);
    let mut bare = row(false);
    bare.tree = TreeKind::Bare;
    assert_eq!(sweep_hold(&bare), Some(SweepHold::NoWorkingTree));
    // The hold outranks a survey that says Candidate and a checked box.
    let (mark, note) = sweep_row(&clean(row(true)), true, Some(&proven()), true);
    assert_eq!((mark, note), (SweepMark::NoBox, SweepNote::MainCheckout));
    let (mark, note) = sweep_row(&bare, true, Some(&proven()), true);
    assert_eq!((mark, note), (SweepMark::NoBox, SweepNote::NoWorkingTree));
}

#[test]
fn a_row_r_did_not_list_and_a_row_still_read_have_no_selectable_box() {
    let chamber = clean(row(false));
    assert_eq!(
        sweep_row(&chamber, false, Some(&proven()), true),
        (SweepMark::NoBox, SweepNote::NotInSweep)
    );
    assert_eq!(
        sweep_row(&chamber, true, None, false),
        (SweepMark::Reading, SweepNote::Reading)
    );
}

#[test]
fn a_rule_rw_refusal_outranks_the_changes_hold() {
    let mut dirty = row(false);
    dirty.facts.changed = GitAnswer::known(2, AT);
    dirty.facts.untracked = GitAnswer::known(0, AT);
    dirty.facts.conflicted = GitAnswer::known(0, AT);
    let refused = SweepVerdict::Refused(RemovalRefusal::FolderGone {
        folder: PathBuf::from("/w/repo-feat"),
    });
    let (mark, note) = sweep_row(&dirty, true, Some(&refused), true);
    assert_eq!(mark, SweepMark::NoBox);
    assert!(matches!(note, SweepNote::Refused(_)), "{note:?}");
    let (mark, note) = sweep_row(&dirty, true, Some(&proven()), true);
    assert_eq!(mark, SweepMark::NoBox);
    assert_eq!(
        note,
        SweepNote::Changes {
            changed: 2,
            untracked: 0,
            conflicted: 0
        }
    );
    assert_eq!(
        note.words(Words::Necromancer),
        "it has uncommitted changes (2 changed)"
    );
}

#[test]
fn changes_unknown_is_a_hold_but_known_clean_is_not() {
    assert_eq!(changes(&clean(row(false))), None);
    // Not asked yet waits (`[?]`); an Unknown is no box; neither is "clean".
    assert_eq!(changes(&row(false)), Some(Err(ChangesUnread::NotYet)));
    let (mark, note) = sweep_row(&row(false), true, Some(&proven()), true);
    assert_eq!((mark, note), (SweepMark::Reading, SweepNote::Reading));
    let mut unknown = clean(row(false));
    unknown.facts.untracked = GitAnswer::Unknown(GitFailure {
        expected: "status".to_owned(),
        found: "timed out".to_owned(),
        at: AT,
    });
    assert_eq!(changes(&unknown), Some(Err(ChangesUnread::Failed)));
    let (mark, note) = sweep_row(&unknown, true, Some(&proven()), true);
    assert_eq!((mark, note), (SweepMark::NoBox, SweepNote::ChangesUnknown));
    // Not applicable counts as nothing to say.
    let mut inapplicable = clean(row(false));
    inapplicable.facts.lines = GitAnswer::NotApplicable(Inapplicable::PlainFolder);
    assert_eq!(changes(&inapplicable), None);
    // A known non-zero count outranks an unknown one.
    let mut both = unknown;
    both.facts.changed = GitAnswer::known(1, AT);
    assert_eq!(changes(&both), Some(Ok((1, 0, 0))));
}

#[test]
fn a_conflicted_worktree_has_no_selectable_box() {
    let mut conflicted = clean(row(false));
    conflicted.facts.conflicted = GitAnswer::known(1, AT);
    assert_eq!(changes(&conflicted), Some(Ok((0, 0, 1))));
    let (mark, note) = sweep_row(&conflicted, true, Some(&proven()), true);
    assert_eq!(mark, SweepMark::NoBox);
    assert_eq!(
        note,
        SweepNote::Changes {
            changed: 0,
            untracked: 0,
            conflicted: 1
        }
    );
}

#[test]
fn a_candidate_is_checked_or_unchecked_and_says_why() {
    let chamber = clean(row(false));
    let (mark, note) = sweep_row(&chamber, true, Some(&proven()), true);
    assert_eq!(mark, SweepMark::Checked);
    assert_eq!(
        note.words(Words::Necromancer),
        "merged: landed on main — branch feat goes with it"
    );
    let (mark, _) = sweep_row(&chamber, true, Some(&proven()), false);
    assert_eq!(mark, SweepMark::Unchecked);

    // A closed PR names itself and keeps the branch; it is never pre-checked by the survey.
    let closed = not_proven(Some(PrNote::Closed {
        number: PrNumber::new(7),
    }));
    let (mark, note) = sweep_row(&chamber, true, Some(&closed), false);
    assert_eq!(mark, SweepMark::Unchecked);
    assert_eq!(
        note.words(Words::Plain),
        "PR #7 is closed without merging — branch feat is kept"
    );

    // A gone upstream says it is as of the last fetch.
    let mut gone = clean(row(false));
    gone.upstream = GitAnswer::known(
        Some(Upstream {
            name: RefName::new("refs/remotes/origin/feat".to_owned()),
            gone: true,
        }),
        AT,
    );
    let (_, note) = sweep_row(&gone, true, Some(&not_proven(None)), false);
    assert_eq!(
        note.words(Words::Necromancer),
        "its upstream origin/feat is gone (as of the last fetch) — branch feat is kept"
    );
    // Proof outranks a gone upstream.
    let (_, note) = sweep_row(&gone, true, Some(&proven()), true);
    assert!(matches!(note, SweepNote::Proven { .. }));

    let (_, note) = sweep_row(&chamber, true, Some(&not_proven(None)), false);
    assert_eq!(
        note.words(Words::Necromancer),
        "not proven merged: it has no commits of its own — branch feat is kept"
    );
    let detached = SweepVerdict::Candidate(SweepCandidate {
        choice: BranchChoice::NoBranch,
        verdict: None,
        open_panes: (0, Vec::new()),
        buried: 0,
    });
    let (mark, note) = sweep_row(&chamber, true, Some(&detached), false);
    assert_eq!(mark, SweepMark::Unchecked);
    assert_eq!(
        note.words(Words::Necromancer),
        "a detached HEAD — no branch goes"
    );
}

#[test]
fn foreign_text_in_a_note_is_inert() {
    let note = SweepNote::Proven {
        branch: branch("fe\u{1b}]0;x\u{202e}at"),
        evidence: MergeEvidence::InBase {
            base: branch("ma\u{1b}in"),
        },
    };
    let words = note.words(Words::Plain);
    assert!(
        !words.contains('\u{1b}') && !words.contains('\u{202e}'),
        "{words:?}"
    );
    assert!(
        words.contains("<U+001B>") && words.contains("<U+202E>"),
        "{words}"
    );
    let gone = SweepNote::UpstreamGone {
        branch: branch("feat"),
        upstream: RefName::new("refs/remotes/or\u{7}igin/feat".to_owned()),
    };
    assert!(gone.words(Words::Plain).contains("or<U+0007>igin/feat"));
}

#[test]
fn the_survey_reads_rule_rws_ask_and_fails_closed_on_any_other_shape() {
    let facts = RemovalFacts::unobserved();
    let folder = PathBuf::from("/w/repo-feat");
    let dialog = Planned::NeedsConfirm(Confirmation {
        on_confirm: Intent::RemoveWorktree {
            folder: folder.clone(),
            facts: None,
            answer: RemoveAnswer::Dialog(BranchChoice::NoBranch),
        },
        reason: ConfirmationReason::RemoveWorktree {
            worktree: "repo-feat".to_owned(),
            branch: None,
            open_panes: (1, vec!["tab 4".to_owned()]),
            buried: 2,
        },
        default: ConfirmationDefault::No,
    });
    let SweepVerdict::Candidate(candidate) = survey_verdict(dialog, &facts) else {
        panic!("a dialog is a candidate");
    };
    assert_eq!(candidate.choice, BranchChoice::NoBranch);
    assert_eq!(candidate.open_panes, (1, vec!["tab 4".to_owned()]));
    assert_eq!(candidate.buried, 2);
    assert_eq!(candidate.verdict, None);

    let refused = Planned::Refuse(Refusal {
        refused: Intent::Zoom,
        reason: RefusalReason::RemovalRefused(RemovalRefusal::DetachedNoBranch),
    });
    assert_eq!(
        survey_verdict(refused, &facts),
        SweepVerdict::Refused(RemovalRefusal::DetachedNoBranch)
    );
    // Another refusal, or a confirmation of another kind, is never a box.
    let other = Planned::Refuse(Refusal {
        refused: Intent::Zoom,
        reason: RefusalReason::NothingToUndo,
    });
    assert_eq!(
        survey_verdict(other, &facts),
        SweepVerdict::Refused(RemovalRefusal::NotObserved)
    );
}

fn pick(folder: &str, choice: BranchChoice, panes: (usize, Vec<&str>), buried: usize) -> SweepPick {
    SweepPick {
        folder: PathBuf::from(folder),
        choice,
        open_panes: (panes.0, panes.1.into_iter().map(str::to_owned).collect()),
        buried,
    }
}

#[test]
fn the_question_names_the_count_the_branches_the_panes_and_the_buried() {
    let picks = vec![
        pick(
            "/w/a",
            BranchChoice::Checked {
                branch: branch("a"),
                tip: oid(),
            },
            (1, vec!["tab 2"]),
            1,
        ),
        pick(
            "/w/b",
            BranchChoice::NotProven {
                branch: branch("b"),
            },
            (2, vec!["tab 3", "tab 4 (parked)"]),
            2,
        ),
        pick("/w/c", BranchChoice::NoBranch, (0, Vec::new()), 0),
    ];
    assert_eq!(
        question("repo", &picks, Words::Necromancer, true),
        "Delete 3 worktrees of \"repo\"? Yes / No\n\
         branches that go: a\n\
         branches kept: b\n\
         3 open panes stay: tab 2, tab 3, tab 4 (parked)\n\
         3 Dead Cards in them are Buried with them"
    );
    assert_eq!(
        question("repo", &picks, Words::Plain, true).lines().last(),
        Some("3 dead rows in them are hidden with them")
    );
    assert_eq!(
        question("repo", &picks, Words::Necromancer, false),
        "Delete 3 worktrees of \"repo\"? Yes / No"
    );
    let one = vec![pick("/w/c", BranchChoice::NoBranch, (0, Vec::new()), 0)];
    assert_eq!(
        question("re\u{1b}po", &one, Words::Necromancer, true),
        "Delete 1 worktree of \"re<U+001B>po\"? Yes / No\nno branch goes"
    );
}

#[test]
fn progress_and_summary_words_per_vocabulary() {
    let (full, compact) = progress_words("repo", 2, 5);
    assert_eq!(full, "sweeping repo: 2 of 5");
    assert_eq!(compact, "sweeping: 2 of 5");
    let (full, compact) = summary_words("repo", 4, 0, 5, Words::Necromancer);
    assert_eq!(full, "swept repo: 4 of 5 worktrees removed — ! for details");
    assert_eq!(compact, "swept: 4 of 5 removed — !");
    let (full, compact) = summary_words("repo", 4, 0, 5, Words::Plain);
    assert_eq!(full, "swept repo: 4 of 5 worktrees deleted — ! for details");
    assert_eq!(compact, "swept: 4 of 5 deleted — !");
    let (full, compact) = summary_words("repo", 3, 1, 5, Words::Necromancer);
    assert_eq!(
        full,
        "swept repo: 3 of 5 worktrees removed, 1 not known to be removed — ! for details"
    );
    assert_eq!(compact, "swept: 3 of 5 removed, 1 not known — !");
}
