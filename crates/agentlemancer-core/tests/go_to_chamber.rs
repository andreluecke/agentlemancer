//! Rule Gw (`ADR-0031`, F-14, r5 F-5): going to a worktree revalidates the UI's
//! explicit choice against this tick. A parked place is Called, any other place is activated, a
//! new shell needs the folder known present, and a choice captured from an older frame is refused
//! with nothing spawned, activated or moved.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, Chamber, ChamberId, Crypt, CryptId, CryptKind, HarnessKind, InertText,
    ListingProvenance, ListingState, PaneId, Place, Placement, SessionId, TabId, TickId,
    TrackingState, VerifiedPane, WindowId,
};
use agentlemancer_core::git_facts::{
    ChamberFacts, FolderPresence, GitAnswer, GitFailure, Inapplicable,
};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{
    Command, GoChoice, Intent, PlanFacts, Planned, RefusalReason, RepoRoot, ShellPlacement,
    ShellSpawnRequest, plan,
};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;

const ROOT: &str = "/w/repo";
const FIX: &str = "/w/repo-fix";

fn place(pane: u64, parked: bool, card: Option<CardId>) -> Place {
    Place {
        pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
        window: WindowId::new(1),
        tab: TabId::new(pane),
        parked,
        tab_title: Some(InertText::from_untrusted("tab")),
        cwd: PathBuf::from(FIX),
        card,
    }
}

fn row(folder: GitAnswer<FolderPresence>, places: Vec<Place>) -> Chamber {
    Chamber {
        id: ChamberId::new(PathBuf::from(FIX)),
        short: "repo-fix".to_owned(),
        title: "repo-fix".to_owned(),
        branch: None,
        main: false,
        tree: agentlemancer_core::domain::TreeKind::Working,
        folder,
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
        places,
    }
}

fn derived(chambers: Vec<Chamber>) -> Derived {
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

fn present() -> GitAnswer<FolderPresence> {
    GitAnswer::Known {
        value: FolderPresence::Present,
        learned: ElapsedMillis::new(5),
    }
}

fn go(choice: GoChoice, derived: &Derived) -> Planned {
    plan(
        Intent::GoToChamber {
            chamber: ChamberId::new(PathBuf::from(FIX)),
            choice,
        },
        derived,
        &TrackingState::default(),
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
fn a_place_is_activated_and_a_parked_place_is_called_to_the_default_arrival() {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s".to_owned()),
    };
    let rows = derived(vec![row(
        present(),
        vec![place(3, false, Some(card)), place(4, true, None)],
    )]);

    assert_eq!(
        go(GoChoice::Place(PaneId::new(3)), &rows),
        Planned::Do(
            Command::Activate(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
            Vec::new()
        )
    );
    assert_eq!(
        go(GoChoice::Place(PaneId::new(4)), &rows),
        Planned::Do(
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(4), TickId::new(1)),
                placement: Placement::SplitRight,
            },
            Vec::new()
        )
    );
}

#[test]
fn a_new_shell_opens_at_the_worktree_folder_in_a_tab_or_the_portal() {
    let rows = derived(vec![row(present(), Vec::new())]);
    for (choice, placement) in [
        (GoChoice::NewTab, ShellPlacement::NewTab),
        (GoChoice::InPortal, ShellPlacement::Portal),
    ] {
        assert_eq!(
            go(choice, &rows),
            Planned::Do(
                Command::SpawnShell(ShellSpawnRequest {
                    cwd: PathBuf::from(FIX),
                    placement,
                }),
                Vec::new()
            ),
            "{choice:?}"
        );
    }
}

#[test]
fn a_new_shell_needs_the_folder_known_present() {
    let failure = GitFailure {
        expected: "the folder to be readable".to_owned(),
        found: "permission denied".to_owned(),
        at: ElapsedMillis::new(2),
    };
    for folder in [
        GitAnswer::Known {
            value: FolderPresence::Gone,
            learned: ElapsedMillis::new(1),
        },
        GitAnswer::Unknown(failure),
        GitAnswer::NotAsked,
        GitAnswer::NotApplicable(Inapplicable::PlainFolder),
    ] {
        let rows = derived(vec![row(folder.clone(), Vec::new())]);
        for choice in [GoChoice::NewTab, GoChoice::InPortal] {
            assert_eq!(
                refused(go(choice, &rows)),
                RefusalReason::ChamberFolderUnavailable {
                    chamber: ChamberId::new(PathBuf::from(FIX)),
                    folder: folder.clone(),
                },
                "{choice:?} at {folder:?}"
            );
        }
    }
}

#[test]
fn a_choice_from_an_older_frame_is_refused_and_nothing_happens() {
    // r5 F-5: the row was hidden or removed since the choice was captured, its folder still there.
    let gone_row = derived(Vec::new());
    for choice in [
        GoChoice::Place(PaneId::new(3)),
        GoChoice::NewTab,
        GoChoice::InPortal,
    ] {
        assert_eq!(
            refused(go(choice, &gone_row)),
            RefusalReason::UnknownChamber {
                chamber: ChamberId::new(PathBuf::from(FIX)),
            },
            "{choice:?}"
        );
    }

    // The row is drawn but the chosen pane left it.
    let rows = derived(vec![row(present(), vec![place(4, false, None)])]);
    assert_eq!(
        refused(go(GoChoice::Place(PaneId::new(3)), &rows)),
        RefusalReason::PlaceGone {
            chamber: ChamberId::new(PathBuf::from(FIX)),
            pane: PaneId::new(3),
        }
    );
}

#[test]
fn a_choice_for_a_row_gone_from_the_frame_is_refused_even_while_another_row_holds_its_pane() {
    // Slice-6 review F-3: the chosen row is gone, its folder still there, while another drawn row
    // of the same project survives — folder present, and holding the chosen pane among its own
    // places. Revalidation is by the row's identity: a lookup that took any surviving row, or that
    // looked the pane up across rows, would spawn at the obsolete path or move that pane.
    let mut survivor = row(present(), vec![place(3, false, None), place(4, true, None)]);
    survivor.id = ChamberId::new(PathBuf::from(ROOT));
    survivor.title = "repo".to_owned();
    survivor.main = true;
    for place in &mut survivor.places {
        place.cwd = PathBuf::from(ROOT);
    }
    let frame = derived(vec![survivor]);
    for choice in [
        GoChoice::Place(PaneId::new(3)),
        GoChoice::Place(PaneId::new(4)),
        GoChoice::NewTab,
        GoChoice::InPortal,
    ] {
        assert_eq!(
            refused(go(choice, &frame)),
            RefusalReason::UnknownChamber {
                chamber: ChamberId::new(PathBuf::from(FIX)),
            },
            "{choice:?}"
        );
    }
}

#[test]
fn the_refusals_say_what_was_not_opened_with_the_path_inert() {
    let reason = RefusalReason::ChamberFolderUnavailable {
        chamber: ChamberId::new(PathBuf::from("/w/odd\u{1b}[2J")),
        folder: GitAnswer::Known {
            value: FolderPresence::Gone,
            learned: ElapsedMillis::new(1),
        },
    };
    let said = reason.full_in(Words::Plain);
    assert!(said.contains("its folder is gone"), "{said}");
    assert!(said.contains("worktree"), "{said}");
    assert!(!said.contains('\u{1b}'), "{said:?}");
    let said = RefusalReason::PlaceGone {
        chamber: ChamberId::new(PathBuf::from(FIX)),
        pane: PaneId::new(3),
    }
    .full_in(Words::Necromancer);
    assert!(
        said.contains("pane 3 is no longer in the Chamber at /w/repo-fix"),
        "{said}"
    );
}
