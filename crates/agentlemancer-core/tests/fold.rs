//! Rule F (`ADR-0037` "One fold", R7, R8): a worktree's fold through `plan` — the one
//! write is `folded_chambers`, a fold already in the asked state is refused, a worktree this tick
//! does not draw is refused, and a worktree whose path is not UTF-8 is refused before the store
//! could be asked to write it. The Crypt and Lineage folds' cases live beside Rule F in
//! `plan.rs`' own tests.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, Chamber, ChamberId, Crypt, CryptId, CryptKind, Fold, HarnessKind, ListingProvenance,
    ListingState, SessionId, TickId, TrackingState, TrackingStateParts,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::plan::{
    Command, Intent, PlanFacts, Planned, RefusalReason, RepoRoot, plan,
};
use agentlemancer_core::reconcile::Derived;

const ROOT: &str = "/w/repo";
const FIX: &str = "/w/repo-fix";

fn chamber(id: ChamberId) -> Chamber {
    Chamber {
        id,
        short: "fix".to_owned(),
        title: "repo-fix".to_owned(),
        branch: None,
        main: false,
        tree: agentlemancer_core::domain::TreeKind::Working,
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

fn drawn(chambers: Vec<Chamber>) -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(ROOT)),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers,
            cards: Vec::new(),
        }],
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    }
}

fn fix() -> ChamberId {
    ChamberId::new(PathBuf::from(FIX))
}

/// A record with one choice of every other kind, so "only `folded_chambers` changed" means
/// something.
fn tracking(folded: &[ChamberId]) -> TrackingState {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s1".to_owned()),
    };
    TrackingState::from_parts(TrackingStateParts {
        tracked: [card.clone()].into(),
        buried: std::collections::BTreeSet::new(),
        adopted: std::collections::BTreeSet::new(),
        aliases: BTreeMap::from([(card.clone(), "alias".to_owned())]),
        group_order: vec![CryptId::new(PathBuf::from(ROOT))],
        collapsed: [CryptId::new(PathBuf::from("/w/other"))].into(),
        card_order: BTreeMap::new(),
        lineage_expanded: [card].into(),
        seen: BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: folded.iter().cloned().collect(),
    })
}

fn fold(chamber: ChamberId, folded: bool, derived: &Derived, before: &TrackingState) -> Planned {
    plan(
        Intent::SetFold {
            fold: Fold::Chamber(chamber),
            folded,
        },
        derived,
        before,
        &PlanFacts {
            folder: PathBuf::new(),
            folder_exists: false,
            repo_root: RepoRoot::NotARepository,
            just_spawned: None,
            target: None,
            chamber_of: BTreeMap::new(),
            own_pane: agentlemancer_core::plan::OwnPaneFact::NotInWezterm,
        },
    )
}

fn refused(planned: Planned) -> RefusalReason {
    match planned {
        Planned::Refuse(refusal) => refusal.reason,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn folding_a_drawn_worktree_saves_it_in_folded_chambers_and_nothing_else() {
    let before = tracking(&[]);
    let planned = fold(fix(), true, &drawn(vec![chamber(fix())]), &before);
    assert_eq!(
        planned,
        Planned::Do(Command::SaveTracking(tracking(&[fix()])), Vec::new())
    );
}

#[test]
fn opening_a_folded_worktree_removes_its_entry() {
    let before = tracking(&[fix()]);
    let planned = fold(fix(), false, &drawn(vec![chamber(fix())]), &before);
    assert_eq!(
        planned,
        Planned::Do(Command::SaveTracking(tracking(&[])), Vec::new())
    );
}

#[test]
fn a_worktree_already_in_the_asked_state_is_refused_never_silently_written() {
    for (already, asked) in [(vec![fix()], true), (Vec::new(), false)] {
        let before = tracking(&already);
        assert_eq!(
            refused(fold(fix(), asked, &drawn(vec![chamber(fix())]), &before)),
            RefusalReason::FoldUnchanged {
                fold: Fold::Chamber(fix()),
                folded: asked,
            }
        );
    }
}

#[test]
fn a_worktree_this_tick_does_not_draw_is_refused_as_a_stale_frame() {
    let before = tracking(&[]);
    assert_eq!(
        refused(fold(fix(), true, &drawn(Vec::new()), &before)),
        RefusalReason::UnknownChamber { chamber: fix() }
    );
}

#[test]
fn the_three_polarities_are_read_in_one_place() {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s1".to_owned()),
    };
    let other = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s2".to_owned()),
    };
    let state = tracking(&[fix()]);
    // `collapsed` present: folded.
    assert!(state.is_folded(&Fold::Crypt(CryptId::new(PathBuf::from("/w/other")))));
    assert!(!state.is_folded(&Fold::Crypt(CryptId::new(PathBuf::from(ROOT)))));
    // `folded_chambers` present: folded; a worktree never folded reads open.
    assert!(state.is_folded(&Fold::Chamber(fix())));
    assert!(!state.is_folded(&Fold::Chamber(ChamberId::new(PathBuf::from(ROOT)))));
    // `lineage_expanded` present: open; absent: folded, the Lineage's default.
    assert!(!state.is_folded(&Fold::Lineage(card)));
    assert!(state.is_folded(&Fold::Lineage(other)));
}

/// R8: `state.json` records the fold as a string; a non-UTF-8 path would fail every later save.
#[cfg(unix)]
#[test]
fn folding_a_worktree_whose_path_is_not_utf8_is_refused_and_nothing_is_saved() {
    use std::os::unix::ffi::OsStrExt;
    let odd = ChamberId::new(PathBuf::from(std::ffi::OsStr::from_bytes(
        b"/w/repo-\xff\xfe",
    )));
    let before = tracking(&[]);
    let planned = fold(
        odd.clone(),
        true,
        &drawn(vec![chamber(odd.clone())]),
        &before,
    );
    assert_eq!(
        refused(planned),
        RefusalReason::FoldUnsavable {
            chamber: odd.clone()
        },
        "refused by plan, so the store is never asked"
    );
    let words = RefusalReason::FoldUnsavable { chamber: odd }.to_string();
    assert!(words.contains("not UTF-8"), "{words}");
    assert!(words.contains("nothing changed"), "{words}");
}
