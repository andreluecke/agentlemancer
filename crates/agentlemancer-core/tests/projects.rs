//! Rule Pj (`ADR-0031`): adding, hiding and unhiding a project, and `u` reversing a header-key
//! hide. Each write is one `SaveTracking` of exactly the asked-for change; a write that would
//! change nothing is refused with its own reason, and `(no folder)` cannot be hidden.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{CryptId, TickId, TrackingState, TrackingStateParts};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{
    Command, Intent, PlanFacts, Planned, ProjectVerb, RefusalReason, RepoRoot, UndoCandidate, plan,
    plan_project,
};
use agentlemancer_core::reconcile::Derived;

fn crypt(path: &str) -> CryptId {
    CryptId::new(PathBuf::from(path))
}

fn tracking(added: &[&str], hidden: &[&str]) -> TrackingState {
    TrackingState::from_parts(parts(added, hidden))
}

fn parts(added: &[&str], hidden: &[&str]) -> TrackingStateParts {
    TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![crypt("/w/zeta")],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: added.iter().map(|path| crypt(path)).collect(),
        crypts_hidden: hidden.iter().map(|path| crypt(path)).collect(),
        folded_chambers: std::collections::BTreeSet::new(),
    }
}

fn saved(planned: Planned) -> TrackingState {
    match planned {
        Planned::Do(Command::SaveTracking(next), rest) => {
            assert!(rest.is_empty(), "one Command only");
            next
        }
        other => panic!("expected one SaveTracking, got {other:?}"),
    }
}

fn refused(planned: Planned) -> RefusalReason {
    match planned {
        Planned::Refuse(refusal) => refusal.reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn no_derived() -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    }
}

fn no_facts() -> PlanFacts {
    PlanFacts {
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        target: None,
        chamber_of: BTreeMap::new(),
        own_pane: agentlemancer_core::plan::OwnPaneFact::NotInWezterm,
    }
}

#[test]
fn each_verb_changes_exactly_its_own_set() {
    let before = tracking(&["/w/a"], &["/w/h"]);

    let added = saved(plan_project(ProjectVerb::Add, crypt("/w/b"), &before));
    assert_eq!(added, tracking(&["/w/a", "/w/b"], &["/w/h"]));

    let hidden = saved(plan_project(ProjectVerb::Hide, crypt("/w/b"), &before));
    assert_eq!(hidden, tracking(&["/w/a"], &["/w/b", "/w/h"]));

    let unhidden = saved(plan_project(ProjectVerb::Unhide, crypt("/w/h"), &before));
    assert_eq!(unhidden, tracking(&["/w/a"], &[]));
}

#[test]
fn a_write_that_would_change_nothing_is_refused_with_its_own_reason() {
    let before = tracking(&["/w/a"], &["/w/h"]);
    assert_eq!(
        refused(plan_project(ProjectVerb::Add, crypt("/w/a"), &before)),
        RefusalReason::AlreadyAdded {
            crypt: crypt("/w/a")
        }
    );
    assert_eq!(
        refused(plan_project(ProjectVerb::Hide, crypt("/w/h"), &before)),
        RefusalReason::AlreadyHidden {
            crypt: crypt("/w/h")
        }
    );
    assert_eq!(
        refused(plan_project(ProjectVerb::Unhide, crypt("/w/a"), &before)),
        RefusalReason::NotHidden {
            crypt: crypt("/w/a")
        }
    );
}

#[test]
fn hiding_and_adding_are_independent_records() {
    // An added project can be hidden and stays added: unhiding it brings it straight back.
    let before = tracking(&["/w/a"], &[]);
    let hidden = saved(plan_project(ProjectVerb::Hide, crypt("/w/a"), &before));
    assert_eq!(hidden, tracking(&["/w/a"], &["/w/a"]));
    let back = saved(plan_project(ProjectVerb::Unhide, crypt("/w/a"), &hidden));
    assert_eq!(back, before);
}

#[test]
fn no_folder_cannot_be_hidden_and_nothing_is_written() {
    let before = tracking(&[], &[]);
    let reason = refused(plan_project(
        ProjectVerb::Hide,
        CryptId::new(PathBuf::new()),
        &before,
    ));
    assert_eq!(reason, RefusalReason::CannotHideNoFolder);
    assert_eq!(
        reason.full_in(Words::Necromancer),
        "(no folder) holds Sessions whose folder was never recorded; it has no path to hide. \
         Bury them instead"
    );
}

#[test]
fn the_project_intents_through_plan_change_only_their_own_record() {
    // Every other choice in the record survives each write.
    let before = TrackingState::from_parts(TrackingStateParts {
        collapsed: BTreeSet::from([crypt("/w/zeta")]),
        ..parts(&["/w/a"], &["/w/h"])
    });
    let after = |intent| saved(plan(intent, &no_derived(), &before, &no_facts()));
    assert_eq!(
        after(Intent::AddCrypt {
            crypt: crypt("/w/b")
        }),
        TrackingState::from_parts(TrackingStateParts {
            collapsed: BTreeSet::from([crypt("/w/zeta")]),
            ..parts(&["/w/a", "/w/b"], &["/w/h"])
        })
    );
    assert_eq!(
        after(Intent::HideCrypt {
            crypt: crypt("/w/b")
        }),
        TrackingState::from_parts(TrackingStateParts {
            collapsed: BTreeSet::from([crypt("/w/zeta")]),
            ..parts(&["/w/a"], &["/w/b", "/w/h"])
        })
    );
    assert_eq!(
        after(Intent::UnhideCrypt {
            crypt: crypt("/w/h")
        }),
        TrackingState::from_parts(TrackingStateParts {
            collapsed: BTreeSet::from([crypt("/w/zeta")]),
            ..parts(&["/w/a"], &[])
        })
    );
    assert_eq!(
        refused(plan(
            Intent::UnhideCrypt {
                crypt: crypt("/w/a")
            },
            &no_derived(),
            &before,
            &no_facts()
        )),
        RefusalReason::NotHidden {
            crypt: crypt("/w/a")
        }
    );
}

#[test]
fn undo_of_a_hide_unhides_only_while_the_project_is_still_hidden() {
    let candidate = UndoCandidate::HideCrypt {
        crypt: crypt("/w/h"),
    };
    let undo = || Intent::Undo {
        candidate: Some(candidate.clone()),
    };

    let still_hidden = tracking(&["/w/a"], &["/w/h"]);
    assert_eq!(
        saved(plan(undo(), &no_derived(), &still_hidden, &no_facts())),
        tracking(&["/w/a"], &[])
    );

    // Unhidden since (the Finder, or `gentle project unhide`): restoring would undo a newer choice.
    let unhidden_since = tracking(&["/w/a"], &[]);
    assert_eq!(
        refused(plan(undo(), &no_derived(), &unhidden_since, &no_facts())),
        RefusalReason::NothingToUndo
    );
}

#[test]
fn the_unchanged_refusals_name_the_path_in_both_vocabularies() {
    let reason = RefusalReason::AlreadyHidden {
        crypt: crypt("/w/old"),
    };
    assert_eq!(
        reason.full_in(Words::Necromancer),
        "the Crypt at /w/old is already hidden; nothing to change"
    );
    assert_eq!(
        reason.full_in(Words::Plain),
        "the project at /w/old is already hidden; nothing to change"
    );
}
