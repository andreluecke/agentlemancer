//! `ADR-0043`'s pure rules: the proven-merged verdict, who is in a worktree, the panes that
//! stay, Rule Rw's gates and branch steps, the dialog's box, and every word per vocabulary.

use std::path::{Path, PathBuf};

use super::{
    BranchChoice, BranchLine, BranchStep, BranchVerdict, KeepReason, Membership, MergeEvidence,
    NotProvenWhy, OwnWork, PhysicalFolder, PrNote, RemovalFacts, RemovalRefusal, RemoveAnswer,
    RepoReading, branch_verdict, membership, occupants, open_panes, scope_refusal,
    uncarded_occupants,
};
use crate::domain::{
    Card, CardId, CardLineage, CardState, DetachedHeadFacts, HarnessKind, PaneId, SessionId,
    Standing, StateReason, TabId, TickId, TrackingState, UncardedAgent, UncardedReading, WindowId,
};
use crate::git_facts::{
    BaseBranch, BaseSource, BranchName, FolderPresence, GitAnswer, GitFailure, Inapplicable,
    MergeState, Oid,
};
use crate::github::{
    Checks, MergeProgress, PrAnswer, PrFacts, PrNumber, PrState, PullRequest, ReviewState,
};
use crate::lexicon::Words;
use crate::plan::{
    Command, ConfirmationDefault, ConfirmationReason, Intent, OwnPaneFact, PlanFacts, Planned,
    RefusalReason, RepoRoot, bury_offer_blocked, plan,
};
use crate::ports::{HarnessReach, PaneObservation};
use crate::reconcile::Derived;
use crate::tick_schedule::ElapsedMillis;

const AT: ElapsedMillis = ElapsedMillis::new(0);
const ROOT: &str = "/w/repo";
const FEAT: &str = "/w/repo-feat";

fn oid(digit: char) -> Oid {
    Oid::parse(&digit.to_string().repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

fn name(branch: &str) -> BranchName {
    BranchName::new(branch.to_owned())
}

fn base() -> BaseBranch {
    BaseBranch {
        name: name("main"),
        tip: oid('b'),
        source: BaseSource::Main,
    }
}

fn known<T>(value: T) -> GitAnswer<T> {
    GitAnswer::known(value, AT)
}

fn unknown<T>(found: &str) -> GitAnswer<T> {
    GitAnswer::Unknown(GitFailure {
        expected: "a fact".to_owned(),
        found: found.to_owned(),
        at: AT,
    })
}

/// A clean linked worktree on `feat` at `a…`, with its own recorded work and nothing merged,
/// every Harness's Catalog read and the two listed folders resolved to themselves.
fn facts() -> RemovalFacts {
    RemovalFacts {
        folder: known(FolderPresence::Present),
        repo: RepoReading::Repository {
            root: PathBuf::from(ROOT),
            toplevel: PathBuf::from(FEAT),
        },
        listed: Ok(vec![PathBuf::from(ROOT), PathBuf::from(FEAT)]),
        detached_head: Some(DetachedHeadFacts {
            unreferenced_commits: 0,
        }),
        branch: Some(name("feat")),
        tip: Some(oid('a')),
        base: known(base()),
        merge: known(MergeState::Unmerged),
        own_work: known(OwnWork::Recorded { newest: oid('a') }),
        pr: PrAnswer::NotAsked,
        panes: Vec::new(),
        uncarded_agents: Vec::new(),
        working_folders: std::collections::BTreeMap::new(),
        catalogs: HarnessKind::ALL
            .map(|harness| (harness, HarnessReach::Read))
            .to_vec(),
        physical: [ROOT, FEAT]
            .map(|path| {
                (
                    PathBuf::from(path),
                    PhysicalFolder::Resolved(PathBuf::from(path)),
                )
            })
            .into_iter()
            .collect(),
        creating: None,
        sweeping: None,
    }
}

fn pr(state: PrState, head: Option<Oid>) -> PrAnswer {
    PrAnswer::Known {
        value: PrFacts::PullRequest(PullRequest {
            number: PrNumber::new(12),
            state,
            draft: false,
            url: crate::domain::InertText::from_untrusted("https://github.com/o/r/pull/12"),
            head_oid: head,
            checks: Checks::None,
            review: ReviewState::NoneYet,
            merge: MergeProgress::Open,
        }),
        learned: AT,
    }
}

fn merged() -> PrState {
    PrState::Merged {
        at: crate::domain::Timestamp::new(1),
    }
}

fn why(verdict: Option<BranchVerdict>) -> (NotProvenWhy, Option<PrNote>) {
    match verdict {
        Some(BranchVerdict::NotProven { why, pr, .. }) => (why, pr),
        other => panic!("expected not proven, got {other:?}"),
    }
}

fn evidence(verdict: Option<BranchVerdict>) -> (MergeEvidence, Option<BaseBranch>) {
    match verdict {
        Some(BranchVerdict::Proven { evidence, base, .. }) => (evidence, base),
        other => panic!("expected proven, got {other:?}"),
    }
}

#[test]
fn a_detached_head_has_no_branch_line_and_an_unread_tip_proves_nothing() {
    let detached = RemovalFacts {
        branch: None,
        ..facts()
    };
    assert_eq!(branch_verdict(&detached), None);
    let unread = RemovalFacts {
        tip: None,
        merge: known(MergeState::Landed { files: 2 }),
        ..facts()
    };
    assert_eq!(why(branch_verdict(&unread)).0, NotProvenWhy::TipUnread);
}

#[test]
fn own_work_is_decided_before_either_proof_and_overrides_both() {
    // L5: `Landed` by blobs, `Merged`, and a pull request merged at the very tip each prove
    // nothing without the branch's own recorded work.
    let proofs = [
        (known(MergeState::Landed { files: 3 }), PrAnswer::NotAsked),
        (known(MergeState::Merged), PrAnswer::NotAsked),
        (known(MergeState::Unmerged), pr(merged(), Some(oid('a')))),
    ];
    for (merge, pr) in proofs {
        let nothing = RemovalFacts {
            merge: merge.clone(),
            pr: pr.clone(),
            own_work: known(OwnWork::Nothing),
            ..facts()
        };
        assert_eq!(
            why(branch_verdict(&nothing)),
            (NotProvenWhy::NoOwnCommits, None)
        );
        let unknown_work = RemovalFacts {
            merge: merge.clone(),
            pr: pr.clone(),
            own_work: unknown("no creation record in the reflog (expired or never written)"),
            ..facts()
        };
        assert_eq!(
            why(branch_verdict(&unknown_work)).0,
            NotProvenWhy::OwnWorkUnknown {
                found: "no creation record in the reflog (expired or never written)".to_owned()
            }
        );
        for unasked in [
            GitAnswer::NotAsked,
            GitAnswer::NotApplicable(Inapplicable::Unborn),
        ] {
            let not_read = RemovalFacts {
                merge: merge.clone(),
                pr: pr.clone(),
                own_work: unasked,
                ..facts()
            };
            assert_eq!(
                why(branch_verdict(&not_read)).0,
                NotProvenWhy::OwnWorkUnknown {
                    found: "its reflog was not read".to_owned()
                }
            );
        }
    }
}

#[test]
fn landed_and_merged_prove_against_the_base_and_a_merged_pr_at_the_tip_needs_none() {
    let landed = RemovalFacts {
        merge: known(MergeState::Landed { files: 1 }),
        ..facts()
    };
    assert_eq!(
        evidence(branch_verdict(&landed)),
        (MergeEvidence::Landed { base: name("main") }, Some(base()))
    );
    let in_base = RemovalFacts {
        merge: known(MergeState::Merged),
        ..facts()
    };
    assert_eq!(
        evidence(branch_verdict(&in_base)),
        (MergeEvidence::InBase { base: name("main") }, Some(base()))
    );
    let by_pr = RemovalFacts {
        pr: pr(merged(), Some(oid('a'))),
        ..facts()
    };
    assert_eq!(
        evidence(branch_verdict(&by_pr)),
        (
            MergeEvidence::PullRequest {
                number: PrNumber::new(12)
            },
            None
        )
    );
}

#[test]
fn empty_and_zero_landed_files_never_prove_even_beside_a_merged_pr() {
    let empty = RemovalFacts {
        merge: known(MergeState::Empty),
        pr: pr(merged(), Some(oid('a'))),
        ..facts()
    };
    assert_eq!(
        why(branch_verdict(&empty)),
        (NotProvenWhy::NoOwnCommits, None)
    );
    let zero = RemovalFacts {
        merge: known(MergeState::Landed { files: 0 }),
        ..facts()
    };
    assert_eq!(
        why(branch_verdict(&zero)).0,
        NotProvenWhy::Unmerged { base: name("main") }
    );
}

#[test]
fn a_pr_elsewhere_open_or_closed_is_named_and_proves_nothing() {
    for (answer, note) in [
        (
            pr(merged(), Some(oid('c'))),
            Some(PrNote::MergedElsewhere {
                number: PrNumber::new(12),
                head: Some(oid('c')),
                tip: oid('a'),
            }),
        ),
        (
            pr(merged(), None),
            Some(PrNote::MergedElsewhere {
                number: PrNumber::new(12),
                head: None,
                tip: oid('a'),
            }),
        ),
        (
            pr(PrState::Open, Some(oid('a'))),
            Some(PrNote::Open {
                number: PrNumber::new(12),
            }),
        ),
        (
            pr(PrState::Closed, Some(oid('a'))),
            Some(PrNote::Closed {
                number: PrNumber::new(12),
            }),
        ),
        (PrAnswer::Off, None),
    ] {
        let facts = RemovalFacts {
            pr: answer,
            ..facts()
        };
        assert_eq!(
            why(branch_verdict(&facts)),
            (NotProvenWhy::Unmerged { base: name("main") }, note)
        );
    }
}

#[test]
fn every_other_merge_answer_says_why_it_is_not_proof() {
    let cases = [
        (
            known(MergeState::PartlyLanded { landed: 1, of: 3 }),
            known(base()),
            NotProvenWhy::PartlyLanded {
                landed: 1,
                of: 3,
                base: name("main"),
            },
        ),
        (
            GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            known(base()),
            NotProvenWhy::IsTheBase,
        ),
        (
            unknown("shallow clone: history incomplete"),
            known(base()),
            NotProvenWhy::MergeUnknown {
                found: "shallow clone: history incomplete".to_owned(),
            },
        ),
        (
            GitAnswer::NotAsked,
            known(base()),
            NotProvenWhy::MergeUnknown {
                found: "the merge fact was not read".to_owned(),
            },
        ),
        (
            known(MergeState::Landed { files: 2 }),
            unknown("none of them exists"),
            NotProvenWhy::MergeUnknown {
                found: "no base branch".to_owned(),
            },
        ),
    ];
    for (merge, base, expected) in cases {
        let facts = RemovalFacts {
            base,
            merge,
            ..facts()
        };
        assert_eq!(why(branch_verdict(&facts)).0, expected);
    }
}

fn card(session: &str, folder: &str, state: CardState) -> Card {
    Card {
        id: CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        },
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: format!("{session} title"),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn ghost(folder: &str) -> UncardedAgent {
    UncardedAgent {
        id: CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s-ghost".to_owned()),
        },
        folder: PathBuf::from(folder),
        title: "the ghost".to_owned(),
        standing: Some(Standing::Buried),
        reading: UncardedReading::Alive,
    }
}

#[test]
fn membership_is_the_longest_listed_prefix_so_a_nested_worktree_keeps_its_own() {
    let mut facts = with_resolved(
        facts(),
        &[
            "/w/repo-feat/src",
            "/w/repo-feat/nested/x",
            "/w/repo-feature",
            "/w/repo/lib",
            "/w/repo-feat/nested/y",
        ],
    );
    facts.listed = Ok(vec![
        PathBuf::from(ROOT),
        PathBuf::from(FEAT),
        PathBuf::from("/w/repo-feat/nested"),
    ]);
    facts = with_resolved(facts, &["/w/repo-feat/nested"]);
    let cards = [
        card("s-in", "/w/repo-feat/src", CardState::Dead),
        card("s-nested", "/w/repo-feat/nested/x", CardState::Dead),
        card("s-sibling", "/w/repo-feature", CardState::Dead),
        card("s-main", "/w/repo/lib", CardState::Dead),
    ];
    let found: Vec<&str> = occupants(&cards, &facts, Path::new(FEAT))
        .iter()
        .map(|(card, found)| {
            assert_eq!(*found, Membership::In);
            card.id.session.as_str()
        })
        .collect();
    assert_eq!(found, ["s-in"]);
    facts.uncarded_agents = vec![ghost("/w/repo-feat/nested/y"), ghost("/w/repo-feat")];
    assert_eq!(uncarded_occupants(&facts, Path::new(FEAT)).len(), 1);
}

#[test]
fn an_empty_or_relative_spelling_is_unknown_and_a_missing_physical_form_is_unknown() {
    let facts = facts();
    let at = |named: &str| {
        membership(
            Path::new(named),
            Path::new(FEAT),
            facts.listed.as_deref().unwrap_or(&[]),
            &facts.physical,
        )
    };
    assert_eq!(
        at(""),
        Membership::Unresolved {
            found: "no folder was recorded".to_owned()
        }
    );
    assert_eq!(
        at("repo-feat/src"),
        Membership::Unresolved {
            found: "the recorded folder is relative".to_owned()
        }
    );
    assert_eq!(at("/w/repo-feat/src"), Membership::In);
    assert_eq!(
        at("/w/never-resolved"),
        Membership::Unresolved {
            found: "not resolved".to_owned()
        }
    );
}

fn pane(id: u64, tab: u64, title: Option<&str>, cwd: &str, workspace: &str) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(tab),
        window: WindowId::new(0),
        workspace: workspace.to_owned(),
        cwd: Some(PathBuf::from(cwd)),
        tty: None,
        tab_title: title.map(str::to_owned),
        is_active: false,
        is_zoomed: false,
        pane_title: None,
    }
}

#[test]
fn the_open_pane_line_counts_panes_and_names_each_tab_once() {
    let mut facts = with_resolved(facts(), &["/w/link"]);
    facts.panes = vec![
        pane(1, 3, Some("ψ feat"), "/w/repo-feat", "default"),
        pane(2, 3, Some("ψ feat"), "/w/repo-feat/src", "default"),
        pane(3, 4, None, "/w/repo-feat", "default"),
        pane(
            4,
            5,
            Some("\u{1b}[31mred"),
            "/w/repo-feat",
            crate::ports::SHADOWREALM_WORKSPACE,
        ),
        pane(5, 6, Some("main"), "/w/repo", "default"),
        // Another spelling of the folder counts; one whose place is unknown does not.
        pane(6, 7, Some("alias"), "/w/alias", "default"),
        pane(7, 8, Some("lost"), "/w/lost", "default"),
    ];
    facts = aliased(facts, "/w/alias", FEAT);
    facts = unresolved(facts, "/w/lost");
    let (count, labels) = open_panes(&facts, Path::new(FEAT));
    assert_eq!(count, 5);
    assert_eq!(
        labels,
        [
            "tab ψ feat",
            "tab 4",
            "tab <U+001B>[31mred (parked)",
            "tab alias"
        ]
    );
}

fn derived(cards: Vec<Card>) -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: Vec::new(),
        cards,
        hidden_crypts: Vec::new(),
    }
}

fn plan_facts() -> PlanFacts {
    PlanFacts {
        target: None,
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        chamber_of: std::collections::BTreeMap::new(),
        own_pane: OwnPaneFact::NotInWezterm,
    }
}

fn tracking(raised: &[&Card]) -> TrackingState {
    let mut tracking = TrackingState::default();
    for card in raised {
        tracking.standing.insert(card.id.clone(), Standing::Raised);
    }
    tracking
}

fn run(
    facts: Option<RemovalFacts>,
    answer: RemoveAnswer,
    cards: Vec<Card>,
    tracking: &TrackingState,
) -> Planned {
    plan(
        Intent::RemoveWorktree {
            folder: PathBuf::from(FEAT),
            facts: facts.map(Box::new),
            answer,
        },
        &derived(cards),
        tracking,
        &plan_facts(),
    )
}

fn refusal(planned: Planned) -> RemovalRefusal {
    match planned {
        Planned::Refuse(refusal) => match refusal.reason {
            RefusalReason::RemovalRefused(reason) => reason,
            other => panic!("expected a removal refusal, got {other:?}"),
        },
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn removal(planned: Planned) -> super::WorktreeRemoval {
    match planned {
        Planned::Do(Command::RemoveRequestedWorktree { removal }, rest) if rest.is_empty() => {
            *removal
        }
        other => panic!("expected one requested removal, got {other:?}"),
    }
}

fn direct(delete_branch: bool) -> RemoveAnswer {
    RemoveAnswer::Direct { delete_branch }
}

#[test]
#[expect(clippy::too_many_lines, reason = "one case per gate, in gate order")]
fn every_gate_refuses_in_order_and_writes_nothing() {
    let none = TrackingState::default();
    assert_eq!(
        refusal(run(None, direct(false), Vec::new(), &none)),
        RemovalRefusal::NotObserved
    );
    let cases: Vec<(RemovalFacts, RemovalRefusal)> = vec![
        (
            RemovalFacts {
                folder: known(FolderPresence::Gone),
                repo: RepoReading::Unread {
                    found: "never reached".to_owned(),
                },
                ..facts()
            },
            RemovalRefusal::FolderGone {
                folder: PathBuf::from(FEAT),
            },
        ),
        (
            RemovalFacts {
                folder: unknown("permission denied"),
                ..facts()
            },
            RemovalRefusal::FolderUnread {
                folder: PathBuf::from(FEAT),
                found: "permission denied".to_owned(),
            },
        ),
        (
            RemovalFacts {
                folder: GitAnswer::NotAsked,
                ..facts()
            },
            RemovalRefusal::NotObserved,
        ),
        (
            RemovalFacts {
                repo: RepoReading::Unread {
                    found: "exit 1".to_owned(),
                },
                listed: Err(GitFailure {
                    expected: "never reached".to_owned(),
                    found: "never reached".to_owned(),
                    at: AT,
                }),
                ..facts()
            },
            RemovalRefusal::RepoUnread {
                folder: PathBuf::from(FEAT),
                found: "exit 1".to_owned(),
            },
        ),
        (
            RemovalFacts {
                repo: RepoReading::NotARepository,
                ..facts()
            },
            RemovalRefusal::NotAWorktree {
                folder: PathBuf::from(FEAT),
            },
        ),
        (
            RemovalFacts {
                repo: RepoReading::Repository {
                    root: PathBuf::from(ROOT),
                    toplevel: PathBuf::from(ROOT),
                },
                ..facts()
            },
            RemovalRefusal::NotAWorktree {
                folder: PathBuf::from(FEAT),
            },
        ),
        (
            RemovalFacts {
                repo: RepoReading::Repository {
                    root: PathBuf::from(FEAT),
                    toplevel: PathBuf::from(FEAT),
                },
                ..facts()
            },
            RemovalRefusal::MainCheckout {
                folder: PathBuf::from(FEAT),
            },
        ),
        (
            RemovalFacts {
                listed: Err(GitFailure {
                    expected: "the listing".to_owned(),
                    found: "exit 128".to_owned(),
                    at: AT,
                }),
                detached_head: None,
                ..facts()
            },
            RemovalRefusal::ListingUnread {
                found: "exit 128".to_owned(),
            },
        ),
        (
            RemovalFacts {
                detached_head: Some(DetachedHeadFacts {
                    unreferenced_commits: 2,
                }),
                ..facts()
            },
            RemovalRefusal::Unreferenced(crate::plan::ArchiveSafetyRefusal::UnreferencedCommits {
                count: 2,
            }),
        ),
        (
            RemovalFacts {
                detached_head: None,
                ..facts()
            },
            RemovalRefusal::Unreferenced(crate::plan::ArchiveSafetyRefusal::ProbeInconclusive),
        ),
    ];
    for (facts, expected) in cases {
        assert_eq!(
            refusal(run(Some(facts), direct(false), Vec::new(), &none)),
            expected
        );
    }
}

#[test]
fn every_session_in_it_that_is_not_dead_refuses_cards_first() {
    for state in [
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
        CardState::Done,
    ] {
        let living = card("s-live", "/w/repo-feat", state);
        let tracking = tracking(&[&living]);
        let facts = RemovalFacts {
            uncarded_agents: vec![ghost("/w/repo-feat")],
            detached_head: None,
            ..facts()
        };
        assert_eq!(
            refusal(run(
                Some(facts),
                direct(false),
                vec![living.clone()],
                &tracking
            )),
            RemovalRefusal::LivingAgent {
                card: living.id.clone(),
                title: living.title.clone(),
                state,
            },
            "{state:?}"
        );
    }
    let facts = RemovalFacts {
        uncarded_agents: vec![ghost("/w/repo-feat/src")],
        detached_head: None,
        ..facts()
    };
    let dead = card("s-dead", "/w/repo-feat", CardState::Dead);
    let tracking = tracking(&[&dead]);
    assert_eq!(
        refusal(run(Some(facts), direct(false), vec![dead], &tracking)),
        RemovalRefusal::LivingUncarded {
            card: ghost("").id,
            title: "the ghost".to_owned(),
            standing: Some(Standing::Buried),
            reading: UncardedReading::Alive,
        }
    );
}

#[test]
fn the_key_asks_with_default_no_and_the_branch_line_its_verdict_names() {
    let dead = card("s-dead", "/w/repo-feat", CardState::Dead);
    let tracking = tracking(&[&dead]);
    let proven = RemovalFacts {
        merge: known(MergeState::Landed { files: 1 }),
        panes: vec![pane(1, 3, Some("ψ feat"), "/w/repo-feat", "default")],
        ..facts()
    };
    let cases = [
        (
            proven,
            BranchChoice::Checked {
                branch: name("feat"),
                tip: oid('a'),
            },
            Some(BranchLine::Proven {
                branch: name("feat"),
                evidence: MergeEvidence::Landed { base: name("main") },
                checked: true,
            }),
            (1, vec!["tab ψ feat".to_owned()]),
        ),
        (
            facts(),
            BranchChoice::NotProven {
                branch: name("feat"),
            },
            Some(BranchLine::NotProven {
                branch: name("feat"),
            }),
            (0, Vec::new()),
        ),
        (
            RemovalFacts {
                branch: None,
                ..facts()
            },
            BranchChoice::NoBranch,
            None,
            (0, Vec::new()),
        ),
    ];
    for (facts, choice, line, panes) in cases {
        match run(
            Some(facts),
            RemoveAnswer::Ask,
            vec![dead.clone()],
            &tracking,
        ) {
            Planned::NeedsConfirm(confirmation) => {
                assert_eq!(confirmation.default, ConfirmationDefault::No);
                assert_eq!(
                    confirmation.on_confirm,
                    Intent::RemoveWorktree {
                        folder: PathBuf::from(FEAT),
                        facts: None,
                        answer: RemoveAnswer::Dialog(choice.clone()),
                    }
                );
                assert_eq!(
                    confirmation.reason,
                    ConfirmationReason::RemoveWorktree {
                        worktree: "repo-feat".to_owned(),
                        branch: line.clone(),
                        open_panes: panes.clone(),
                        buried: 1,
                    }
                );
            }
            other => panic!("the key asks: {other:?}"),
        }
    }
}

#[test]
fn the_cli_deletes_only_a_proven_branch_and_refuses_before_any_write_otherwise() {
    let none = TrackingState::default();
    let proven = RemovalFacts {
        merge: known(MergeState::Merged),
        ..facts()
    };
    let removal = removal(run(Some(proven), direct(true), Vec::new(), &none));
    match removal.branch() {
        BranchStep::Delete(deletion) => {
            assert_eq!(deletion.root(), Path::new(ROOT));
            assert_eq!(deletion.branch(), &name("feat"));
            assert_eq!(deletion.tip(), &oid('a'));
            assert_eq!(deletion.base(), Some(&base()));
        }
        other => panic!("a proven branch is deleted: {other:?}"),
    }
    assert_eq!(removal.target().toplevel(), Path::new(FEAT));
    assert_eq!(removal.bury(), None);
    assert_eq!(
        refusal(run(Some(facts()), direct(true), Vec::new(), &none)),
        RemovalRefusal::BranchNotProven {
            branch: name("feat"),
            why: NotProvenWhy::Unmerged { base: name("main") },
            pr: None,
        }
    );
    let detached = RemovalFacts {
        branch: None,
        ..facts()
    };
    assert_eq!(
        refusal(run(Some(detached.clone()), direct(true), Vec::new(), &none)),
        RemovalRefusal::DetachedNoBranch
    );
    assert_eq!(
        removal_branch(run(Some(detached), direct(false), Vec::new(), &none)),
        BranchStep::NoBranch
    );
    assert_eq!(
        removal_branch(run(Some(facts()), direct(false), Vec::new(), &none)),
        BranchStep::Keep {
            branch: name("feat"),
            why: KeepReason::NotAsked,
        }
    );
}

fn removal_branch(planned: Planned) -> BranchStep {
    removal(planned).branch().clone()
}

#[test]
fn the_dialogs_yes_is_decided_against_a_fresh_verdict() {
    let none = TrackingState::default();
    let checked = RemoveAnswer::Dialog(BranchChoice::Checked {
        branch: name("feat"),
        tip: oid('a'),
    });
    let landed = known(MergeState::Landed { files: 1 });
    let keep = |why| BranchStep::Keep {
        branch: name("feat"),
        why,
    };
    let fresh_proven = RemovalFacts {
        merge: landed.clone(),
        ..facts()
    };
    match removal_branch(run(Some(fresh_proven), checked.clone(), Vec::new(), &none)) {
        BranchStep::Delete(deletion) => assert_eq!(deletion.tip(), &oid('a')),
        other => panic!("same branch, same tip, still proven: {other:?}"),
    }
    let moved_proven = RemovalFacts {
        merge: landed,
        tip: Some(oid('c')),
        ..facts()
    };
    let moved = keep(KeepReason::Moved {
        from: oid('a'),
        to: oid('c'),
    });
    assert_eq!(
        removal_branch(run(Some(moved_proven), checked.clone(), Vec::new(), &none)),
        moved
    );
    let moved_unproven = RemovalFacts {
        tip: Some(oid('c')),
        ..facts()
    };
    assert_eq!(
        removal_branch(run(
            Some(moved_unproven),
            checked.clone(),
            Vec::new(),
            &none
        )),
        moved
    );
    assert_eq!(
        removal_branch(run(Some(facts()), checked.clone(), Vec::new(), &none)),
        keep(KeepReason::NoLongerProven)
    );
    let unread = RemovalFacts {
        tip: None,
        ..facts()
    };
    assert_eq!(
        removal_branch(run(Some(unread), checked.clone(), Vec::new(), &none)),
        keep(KeepReason::NoLongerProven)
    );
    let elsewhere = RemovalFacts {
        branch: Some(name("other")),
        merge: known(MergeState::Merged),
        ..facts()
    };
    assert_eq!(
        removal_branch(run(Some(elsewhere), checked.clone(), Vec::new(), &none)),
        keep(KeepReason::NoLongerOnBranch)
    );
    let detached = RemovalFacts {
        branch: None,
        ..facts()
    };
    assert_eq!(
        removal_branch(run(Some(detached.clone()), checked, Vec::new(), &none)),
        keep(KeepReason::NoLongerOnBranch)
    );
    let unchecked = RemoveAnswer::Dialog(BranchChoice::Unchecked {
        branch: name("feat"),
        tip: oid('a'),
    });
    assert_eq!(
        removal_branch(run(Some(facts()), unchecked, Vec::new(), &none)),
        keep(KeepReason::Unchecked)
    );
    let not_proven = RemoveAnswer::Dialog(BranchChoice::NotProven {
        branch: name("feat"),
    });
    assert_eq!(
        removal_branch(run(Some(facts()), not_proven, Vec::new(), &none)),
        keep(KeepReason::NotProven)
    );
    let no_branch = RemoveAnswer::Dialog(BranchChoice::NoBranch);
    assert_eq!(
        removal_branch(run(Some(detached), no_branch.clone(), Vec::new(), &none)),
        BranchStep::NoBranch
    );
    assert_eq!(
        removal_branch(run(Some(facts()), no_branch, Vec::new(), &none)),
        keep(KeepReason::NoLongerOnBranch)
    );
}

#[test]
fn the_dead_raised_cards_in_it_and_their_folded_ancestors_are_buried_with_it() {
    let ancestor = card("s-old", "/w/repo-feat", CardState::Dead);
    let older = card("s-older", "/w/repo-feat", CardState::Dead);
    let mut head = card("s-head", "/w/repo-feat", CardState::Dead);
    head.lineage.folded = vec![ancestor.id.clone(), older.id.clone()];
    let unraised = card("s-unraised", "/w/repo-feat", CardState::Dead);
    let elsewhere = card("s-main", "/w/repo", CardState::Dead);
    let tracking = tracking(&[&head, &ancestor, &older, &elsewhere]);
    let removal = removal(run(
        Some(facts()),
        direct(false),
        vec![head.clone(), unraised.clone(), elsewhere.clone()],
        &tracking,
    ));
    assert_eq!(
        removal.buried(),
        [
            (head.id.clone(), head.title.clone()),
            (ancestor.id.clone(), String::new()),
            (older.id.clone(), String::new())
        ]
    );
    let Some(bury) = removal.bury() else {
        panic!("a Bury is planned")
    };
    assert!(bury.is_buried(&head.id) && bury.is_buried(&ancestor.id));
    assert!(bury.is_buried(&older.id));
    assert_eq!(bury.standing(&older.id), Some(Standing::Buried));
    assert_eq!(bury.standing(&elsewhere.id), Some(Standing::Raised));
    assert_eq!(bury.standing(&unraised.id), None);
}

#[test]
fn space_flips_a_proven_box_and_its_answer_together_and_nothing_else() {
    let dead = card("s-dead", "/w/repo-feat", CardState::Dead);
    let proven = RemovalFacts {
        merge: known(MergeState::Landed { files: 1 }),
        ..facts()
    };
    let Planned::NeedsConfirm(asked) = run(
        Some(proven),
        RemoveAnswer::Ask,
        vec![dead.clone()],
        &tracking(&[&dead]),
    ) else {
        panic!("the key asks")
    };
    let Some(unchecked) = asked.toggle_branch() else {
        panic!("a proven box toggles")
    };
    assert_eq!(
        unchecked.on_confirm,
        Intent::RemoveWorktree {
            folder: PathBuf::from(FEAT),
            facts: None,
            answer: RemoveAnswer::Dialog(BranchChoice::Unchecked {
                branch: name("feat"),
                tip: oid('a'),
            }),
        }
    );
    assert!(
        unchecked
            .reason
            .full_in(Words::Necromancer)
            .contains("\n[ ] also delete branch feat (merged: landed on main)")
    );
    assert_eq!(unchecked.toggle_branch(), Some(asked.clone()));
    let Planned::NeedsConfirm(unproven) = run(
        Some(facts()),
        RemoveAnswer::Ask,
        Vec::new(),
        &TrackingState::default(),
    ) else {
        panic!("the key asks")
    };
    assert_eq!(unproven.toggle_branch(), None);
}

#[test]
fn the_dialog_reads_one_line_per_fact_in_each_vocabulary() {
    let reason = ConfirmationReason::RemoveWorktree {
        worktree: "repo-\u{1b}feat".to_owned(),
        branch: Some(BranchLine::Proven {
            branch: name("feat"),
            evidence: MergeEvidence::PullRequest {
                number: PrNumber::new(12),
            },
            checked: true,
        }),
        open_panes: (2, vec!["tab ψ feat".to_owned(), "tab 4".to_owned()]),
        buried: 2,
    };
    assert_eq!(
        reason.full_in(Words::Necromancer),
        "Delete the worktree \"repo-<U+001B>feat\"? Yes / No\n\
         [x] also delete branch feat (merged: PR #12)\n\
         2 open panes stay: tab ψ feat, tab 4\n\
         2 Dead Cards in it are Buried with it"
    );
    assert_eq!(
        reason.full_in(Words::Plain),
        "Delete the worktree \"repo-<U+001B>feat\"? Yes / No\n\
         [x] also delete branch feat (merged: PR #12)\n\
         2 open panes stay: tab ψ feat, tab 4\n\
         2 dead rows in it are hidden with it"
    );
    let single = ConfirmationReason::RemoveWorktree {
        worktree: "repo-wip".to_owned(),
        branch: Some(BranchLine::NotProven {
            branch: name("wip"),
        }),
        open_panes: (1, vec!["tab ψ wip".to_owned()]),
        buried: 1,
    };
    assert_eq!(
        single.full_in(Words::Necromancer),
        "Delete the worktree \"repo-wip\"? Yes / No\n\
         branch wip is kept (not proven merged)\n\
         1 open pane stays: tab ψ wip\n\
         1 Dead Card in it is Buried with it"
    );
    assert!(
        single
            .full_in(Words::Plain)
            .ends_with("1 dead row in it is hidden with it")
    );
}

#[test]
#[expect(clippy::too_many_lines, reason = "one case per refusal")]
fn every_refusal_says_nothing_was_removed_and_mints_foreign_text_inert() {
    let hostile = PathBuf::from("/w/repo-\u{1b}]0;x\u{7}");
    let ghost_card = ghost("").id;
    let cases = [
        (
            RemovalRefusal::MainCheckout {
                folder: hostile.clone(),
            },
            "/w/repo-<U+001B>]0;x<U+0007> is the main checkout of its project, which is never \
             removed — nothing was removed",
        ),
        (
            RemovalRefusal::FolderGone {
                folder: PathBuf::from(FEAT),
            },
            "the folder /w/repo-feat is already gone — nothing was removed",
        ),
        (
            RemovalRefusal::FolderUnread {
                folder: PathBuf::from(FEAT),
                found: "permission denied".to_owned(),
            },
            "could not read the folder /w/repo-feat (permission denied) — nothing was removed",
        ),
        (
            RemovalRefusal::NotAWorktree {
                folder: PathBuf::from(FEAT),
            },
            "/w/repo-feat is not a linked worktree's own folder — nothing was removed",
        ),
        (
            RemovalRefusal::RepoUnread {
                folder: PathBuf::from(FEAT),
                found: "fatal: \u{202e}no".to_owned(),
            },
            "could not tell whether /w/repo-feat is a linked worktree: git could not answer \
             (fatal: <U+202E>no) — nothing was removed",
        ),
        (
            RemovalRefusal::ListingUnread {
                found: "exit 128".to_owned(),
            },
            "could not list the worktrees of its project (exit 128) — nothing was removed",
        ),
        (
            RemovalRefusal::Unreferenced(crate::plan::ArchiveSafetyRefusal::UnreferencedCommits {
                count: 2,
            }),
            "its HEAD is detached and carries 2 commit(s) no branch, tag, or remote holds — \
             removing it would lose them for good; nothing was removed",
        ),
        (
            RemovalRefusal::Unreferenced(crate::plan::ArchiveSafetyRefusal::ProbeInconclusive),
            "agentlemancer could not confirm its detached HEAD holds no commits of its own — nothing \
             was removed",
        ),
        (
            RemovalRefusal::BranchNotProven {
                branch: name("feat"),
                why: NotProvenWhy::NoOwnCommits,
                pr: Some(PrNote::MergedElsewhere {
                    number: PrNumber::new(12),
                    head: Some(oid('c')),
                    tip: oid('a'),
                }),
            },
            "--delete-branch refused: branch feat is not proven merged (it has no commits of its \
             own; PR #12 was merged at ccccccc, not at its tip aaaaaaa) — nothing was removed",
        ),
        (
            RemovalRefusal::DetachedNoBranch,
            "--delete-branch refused: the worktree has a detached HEAD, so it has no branch to \
             delete — nothing was removed",
        ),
        (
            RemovalRefusal::NotObserved,
            "the worktree could not be observed — nothing was removed",
        ),
    ];
    for (reason, full) in cases {
        assert_eq!(reason.full_in(Words::Necromancer), full);
        assert_eq!(
            reason.full_in(Words::Plain),
            full,
            "no vocabulary word in it"
        );
        assert!(
            !reason
                .compact_in(Words::Necromancer)
                .contains("nothing was removed")
        );
    }
    let living = RemovalRefusal::LivingAgent {
        card: ghost_card.clone(),
        title: "fix \u{1b}the parser".to_owned(),
        state: CardState::Unknown,
    };
    assert_eq!(
        living.full_in(Words::Necromancer),
        "an agent is still working in it — Slay it first: \"fix <U+001B>the parser\" \
         (claude-code, Unknown); nothing was removed"
    );
    assert_eq!(
        living.compact_in(Words::Plain),
        "an agent is still working in it — Quit it first"
    );
    let uncarded = RemovalRefusal::LivingUncarded {
        card: ghost_card,
        title: String::new(),
        standing: None,
        reading: UncardedReading::Undecided(StateReason::ReachDegraded {
            surface: crate::domain::DegradedSurface::Mux,
        }),
    };
    assert_eq!(
        uncarded.full_in(Words::Necromancer),
        "an agent is still working in it — Slay it first: session s-ghost (claude-code, not \
         Raised, Unknown: mux unreadable); Raise it from the Finder to reach it; nothing was \
         removed"
    );
    assert_eq!(
        uncarded.full_in(Words::Plain),
        "an agent is still working in it — Quit it first: session s-ghost (claude-code, not \
         shown, Unknown: mux unreadable); show it from search to reach it; nothing was removed"
    );
}

#[test]
fn the_offer_is_blocked_by_a_buried_card_that_was_not_dead_before_the_bury() {
    let dead = card("s-dead", FEAT, CardState::Dead);
    assert!(!bury_offer_blocked(&dead.id, std::slice::from_ref(&dead)));
    let unknown = card("s-dead", FEAT, CardState::Unknown);
    assert!(bury_offer_blocked(
        &unknown.id,
        std::slice::from_ref(&unknown)
    ));
    assert!(!bury_offer_blocked(&dead.id, &[]));
}

/// `facts()` with every folder in `paths` resolved to itself.
fn with_resolved(mut facts: RemovalFacts, paths: &[&str]) -> RemovalFacts {
    for path in paths {
        facts.physical.insert(
            PathBuf::from(path),
            PhysicalFolder::Resolved(PathBuf::from(path)),
        );
    }
    facts
}

fn aliased(mut facts: RemovalFacts, spelling: &str, real: &str) -> RemovalFacts {
    facts.physical.insert(
        PathBuf::from(spelling),
        PhysicalFolder::Resolved(PathBuf::from(real)),
    );
    facts
}

fn unresolved(mut facts: RemovalFacts, spelling: &str) -> RemovalFacts {
    facts.physical.insert(
        PathBuf::from(spelling),
        PhysicalFolder::Unresolved {
            found: "permission denied".to_owned(),
        },
    );
    facts
}

#[test]
fn another_worktree_beneath_the_target_refuses_by_spelling_and_by_physical_form() {
    let mut by_spelling = facts();
    by_spelling.listed = Ok(vec![
        PathBuf::from(ROOT),
        PathBuf::from(FEAT),
        PathBuf::from("/w/repo-feat/child"),
    ]);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &by_spelling, &[]),
        Some(RemovalRefusal::NestedWorktree {
            nested: PathBuf::from("/w/repo-feat/child")
        })
    );
    let mut by_alias = facts();
    by_alias.listed = Ok(vec![
        PathBuf::from(ROOT),
        PathBuf::from(FEAT),
        PathBuf::from("/w/link-to-child"),
    ]);
    let by_alias = aliased(by_alias, "/w/link-to-child", "/w/repo-feat/child");
    assert_eq!(
        scope_refusal(Path::new(FEAT), &by_alias, &[]),
        Some(RemovalRefusal::NestedWorktree {
            nested: PathBuf::from("/w/link-to-child")
        })
    );
    // A sibling whose name merely starts with the target's is not beneath it.
    let mut sibling = facts();
    sibling.listed = Ok(vec![
        PathBuf::from(ROOT),
        PathBuf::from(FEAT),
        PathBuf::from("/w/repo-feature"),
    ]);
    let sibling = with_resolved(sibling, &["/w/repo-feature"]);
    assert_eq!(scope_refusal(Path::new(FEAT), &sibling, &[]), None);
}

#[test]
fn a_worktree_or_target_whose_place_is_unknown_refuses_as_unknown() {
    let mut nested = facts();
    nested.listed = Ok(vec![
        PathBuf::from(ROOT),
        PathBuf::from(FEAT),
        PathBuf::from("/w/other"),
    ]);
    let nested = unresolved(nested, "/w/other");
    assert_eq!(
        scope_refusal(Path::new(FEAT), &nested, &[]),
        Some(RemovalRefusal::NestedUnresolved {
            nested: PathBuf::from("/w/other"),
            found: "permission denied".to_owned()
        })
    );
    let own = unresolved(facts(), FEAT);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &own, &[]),
        Some(RemovalRefusal::FolderUnresolved {
            folder: PathBuf::from(FEAT),
            found: "permission denied".to_owned()
        })
    );
    let mut absent = facts();
    absent.physical.clear();
    assert!(matches!(
        scope_refusal(Path::new(FEAT), &absent, &[]),
        Some(RemovalRefusal::FolderUnresolved { .. })
    ));
}

#[test]
fn a_repository_root_beneath_the_target_refuses() {
    let mut hub = facts();
    hub.repo = RepoReading::Repository {
        root: PathBuf::from("/w/repo-feat/hub"),
        toplevel: PathBuf::from(FEAT),
    };
    let hub = with_resolved(hub, &["/w/repo-feat/hub"]);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &hub, &[]),
        Some(RemovalRefusal::RepositoryInside {
            root: PathBuf::from("/w/repo-feat/hub")
        })
    );
}

#[test]
fn a_living_session_is_in_the_target_by_its_physical_form_and_unknown_when_unresolved() {
    let living = card("s-live", "/w/link", CardState::Busy);
    let by_alias = aliased(facts(), "/w/link", FEAT);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &by_alias, std::slice::from_ref(&living)),
        Some(RemovalRefusal::LivingAgent {
            card: living.id.clone(),
            title: living.title.clone(),
            state: CardState::Busy,
        })
    );
    let elsewhere = with_resolved(facts(), &["/w/link"]);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &elsewhere, std::slice::from_ref(&living)),
        None
    );
    let lost = unresolved(facts(), "/w/link");
    assert!(matches!(
        scope_refusal(Path::new(FEAT), &lost, std::slice::from_ref(&living)),
        Some(RemovalRefusal::OccupancyUnresolved {
            harness: HarnessKind::ClaudeCode,
            ..
        })
    ));
    // A Dead Card whose place is unknown is neither a refusal nor in the Bury set.
    let dead = card("s-dead", "/w/link", CardState::Dead);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &lost, std::slice::from_ref(&dead)),
        None
    );
    assert!(
        occupants(std::slice::from_ref(&dead), &lost, Path::new(FEAT))
            .iter()
            .all(|(_, found)| *found != Membership::In)
    );
    // The same for a Session with no Card.
    let mut ghosted = aliased(facts(), "/w/link", FEAT);
    ghosted.uncarded_agents = vec![ghost("/w/link")];
    assert!(matches!(
        scope_refusal(Path::new(FEAT), &ghosted, &[]),
        Some(RemovalRefusal::LivingUncarded { .. })
    ));
    let mut lost_ghost = unresolved(facts(), "/w/link");
    lost_ghost.uncarded_agents = vec![ghost("/w/link")];
    assert!(matches!(
        scope_refusal(Path::new(FEAT), &lost_ghost, &[]),
        Some(RemovalRefusal::OccupancyUnresolved { .. })
    ));
}

#[test]
fn a_living_session_with_no_absolute_recorded_folder_refuses_and_a_dead_one_neither_blocks_nor_is_buried()
 {
    for named in ["", "repo-feat"] {
        let living = card("s-live", named, CardState::Idle);
        assert!(
            matches!(
                scope_refusal(Path::new(FEAT), &facts(), std::slice::from_ref(&living)),
                Some(RemovalRefusal::OccupancyUnresolved { .. })
            ),
            "a living Card recorded at {named:?}"
        );
        let mut ghosted = facts();
        ghosted.uncarded_agents = vec![ghost(named)];
        assert!(
            matches!(
                scope_refusal(Path::new(FEAT), &ghosted, &[]),
                Some(RemovalRefusal::OccupancyUnresolved { .. })
            ),
            "a Session with no Card recorded at {named:?}"
        );
        let dead = card("s-dead", named, CardState::Dead);
        assert_eq!(
            scope_refusal(Path::new(FEAT), &facts(), std::slice::from_ref(&dead)),
            None,
            "a Dead Card recorded at {named:?}"
        );
        assert!(
            occupants(std::slice::from_ref(&dead), &facts(), Path::new(FEAT))
                .iter()
                .all(|(_, found)| *found != Membership::In)
        );
    }
}

#[test]
fn every_harness_catalog_must_be_read_or_absent_before_no_agents_counts() {
    let unreadable = |harness: HarnessKind| {
        let mut facts = facts();
        for (kind, reach) in &mut facts.catalogs {
            if *kind == harness {
                *reach = HarnessReach::Unreadable {
                    path: PathBuf::from("/h"),
                    expected: "list".to_owned(),
                    found: "permission denied".to_owned(),
                };
            }
        }
        facts
    };
    for harness in HarnessKind::ALL {
        assert_eq!(
            scope_refusal(Path::new(FEAT), &unreadable(harness), &[]),
            Some(RemovalRefusal::CatalogUnread {
                harness,
                found: "permission denied".to_owned()
            })
        );
        let mut missing = facts();
        missing.catalogs.retain(|(kind, _)| *kind != harness);
        assert_eq!(
            scope_refusal(Path::new(FEAT), &missing, &[]),
            Some(RemovalRefusal::CatalogUnread {
                harness,
                found: "not observed".to_owned()
            })
        );
    }
    let mut absent = facts();
    absent.catalogs = HarnessKind::ALL
        .map(|harness| {
            (
                harness,
                HarnessReach::Absent {
                    path: PathBuf::from("/h"),
                },
            )
        })
        .to_vec();
    assert_eq!(scope_refusal(Path::new(FEAT), &absent, &[]), None);
    // Any one unreadable observation of a Harness wins over a read one.
    let mut mixed = facts();
    mixed.catalogs.push((
        HarnessKind::Omp,
        HarnessReach::Unreadable {
            path: PathBuf::from("/h"),
            expected: "list".to_owned(),
            found: "locked".to_owned(),
        },
    ));
    assert!(matches!(
        scope_refusal(Path::new(FEAT), &mixed, &[]),
        Some(RemovalRefusal::CatalogUnread {
            harness: HarnessKind::Omp,
            ..
        })
    ));
}

#[test]
fn the_scope_refusals_read_the_same_compact_and_full_in_both_vocabularies() {
    let cases = [
        (
            RemovalRefusal::NestedWorktree {
                nested: PathBuf::from("/w/repo-feat/\u{1b}child"),
            },
            "the worktree /w/repo-feat/<U+001B>child is inside it, so removing it would delete \
             that worktree too — nothing was removed",
            "another worktree is inside it: <U+001B>child",
        ),
        (
            RemovalRefusal::RepositoryInside {
                root: PathBuf::from("/w/repo"),
            },
            "the repository /w/repo is inside it, so removing it would delete the repository \
             too — nothing was removed",
            "the repository is inside it",
        ),
        (
            RemovalRefusal::CatalogUnread {
                harness: HarnessKind::Opencode,
                found: "locked".to_owned(),
            },
            "could not read the opencode sessions (locked), so whether an agent is working in it \
             is unknown — nothing was removed",
            "could not read the opencode sessions",
        ),
        (
            RemovalRefusal::OccupancyUnresolved {
                title: "fix".to_owned(),
                harness: HarnessKind::Omp,
                found: "denied".to_owned(),
            },
            "could not tell whether an agent is working in it: the folder of \"fix\" (omp) could \
             not be resolved (denied) — nothing was removed",
            "could not tell whether an agent is working in it",
        ),
    ];
    for (refusal, full, compact) in cases {
        for words in Words::ALL {
            assert_eq!(refusal.full_in(words), full);
            assert_eq!(refusal.compact_in(words), compact);
        }
    }
}

#[test]
fn a_creation_in_flight_refuses_first_and_none_changes_no_other_gate() {
    let creating = RemovalFacts {
        listed: Err(GitFailure {
            expected: "the worktree listing".to_owned(),
            found: "not read".to_owned(),
            at: AT,
        }),
        creating: Some("fix-1".to_owned()),
        ..facts()
    };
    assert_eq!(
        scope_refusal(Path::new(FEAT), &creating, &[]),
        Some(RemovalRefusal::CreationRunning {
            name: "fix-1".to_owned()
        }),
        "gate 5′ answers before gate 5's unread listing"
    );
    let settled = RemovalFacts {
        creating: None,
        ..creating
    };
    assert_eq!(
        scope_refusal(Path::new(FEAT), &settled, &[]),
        Some(RemovalRefusal::ListingUnread {
            found: "not read".to_owned()
        })
    );
    assert_eq!(scope_refusal(Path::new(FEAT), &facts(), &[]), None);
}

#[test]
fn rule_rw_refuses_while_a_creation_runs_and_builds_no_removal() {
    let none = TrackingState::default();
    let creating = || RemovalFacts {
        creating: Some("fix-1".to_owned()),
        ..facts()
    };
    for answer in [
        direct(false),
        direct(true),
        RemoveAnswer::Ask,
        RemoveAnswer::Dialog(BranchChoice::NoBranch),
    ] {
        assert_eq!(
            refusal(run(Some(creating()), answer, Vec::new(), &none)),
            RemovalRefusal::CreationRunning {
                name: "fix-1".to_owned()
            }
        );
    }
    removal(run(Some(facts()), direct(false), Vec::new(), &none));
}

#[test]
fn the_creation_refusal_reads_in_both_vocabularies_with_the_name_inert() {
    let refusal = RemovalRefusal::CreationRunning {
        name: "fix\u{1b}]0;x".to_owned(),
    };
    for words in Words::ALL {
        assert_eq!(
            refusal.full_in(words),
            "agentlemancer is still creating the worktree fix<U+001B>]0;x — wait until it finishes; \
             nothing was removed"
        );
        assert_eq!(
            refusal.compact_in(words),
            "agentlemancer is still creating the worktree fix<U+001B>]0;x — wait until it finishes"
        );
    }
}

#[test]
fn a_sweep_in_flight_refuses_after_a_creation_and_before_every_other_gate() {
    let sweeping = RemovalFacts {
        listed: Err(GitFailure {
            expected: "the worktree listing".to_owned(),
            found: "not read".to_owned(),
            at: AT,
        }),
        sweeping: Some("agentlemancer".to_owned()),
        ..facts()
    };
    assert_eq!(
        scope_refusal(Path::new(FEAT), &sweeping, &[]),
        Some(RemovalRefusal::SweepRunning {
            project: "agentlemancer".to_owned()
        }),
        "gate 5″ answers before gate 5's unread listing"
    );
    let both = RemovalFacts {
        creating: Some("fix-1".to_owned()),
        ..sweeping.clone()
    };
    assert_eq!(
        scope_refusal(Path::new(FEAT), &both, &[]),
        Some(RemovalRefusal::CreationRunning {
            name: "fix-1".to_owned()
        }),
        "gate 5′ stays first"
    );
    let settled = RemovalFacts {
        sweeping: None,
        ..sweeping
    };
    assert_eq!(
        scope_refusal(Path::new(FEAT), &settled, &[]),
        Some(RemovalRefusal::ListingUnread {
            found: "not read".to_owned()
        })
    );
}

#[test]
fn rule_rw_refuses_while_a_sweep_runs_and_builds_no_removal() {
    let none = TrackingState::default();
    let sweeping = || RemovalFacts {
        sweeping: Some("agentlemancer".to_owned()),
        ..facts()
    };
    for answer in [
        direct(false),
        direct(true),
        RemoveAnswer::Ask,
        RemoveAnswer::Dialog(BranchChoice::NoBranch),
    ] {
        assert_eq!(
            refusal(run(Some(sweeping()), answer, Vec::new(), &none)),
            RemovalRefusal::SweepRunning {
                project: "agentlemancer".to_owned()
            }
        );
    }
}

#[test]
fn the_sweep_refusal_reads_in_both_vocabularies_with_the_project_inert() {
    let refusal = RemovalRefusal::SweepRunning {
        project: "ag\u{1b}]0;x".to_owned(),
    };
    for words in Words::ALL {
        assert_eq!(
            refusal.full_in(words),
            "agentlemancer is sweeping ag<U+001B>]0;x — wait until it finishes; nothing was removed"
        );
        assert_eq!(
            refusal.compact_in(words),
            "agentlemancer is sweeping ag<U+001B>]0;x — wait until it finishes"
        );
    }
}

fn project_derived() -> Derived {
    use crate::domain::{Crypt, CryptId, CryptKind, ListingState};
    Derived {
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(ROOT)),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers: Vec::new(),
            cards: Vec::new(),
        }],
        ..derived(Vec::new())
    }
}

fn sweep_pick(folder: &str) -> crate::plan::SweepPick {
    crate::plan::SweepPick {
        folder: PathBuf::from(folder),
        choice: BranchChoice::NoBranch,
        open_panes: (0, Vec::new()),
        buried: 0,
    }
}

fn sweep(
    picks: Vec<crate::plan::SweepPick>,
    answer: crate::plan::SweepAnswer,
    derived: &Derived,
) -> Planned {
    use crate::domain::CryptId;
    plan(
        Intent::Sweep {
            crypt: CryptId::new(PathBuf::from(ROOT)),
            picks,
            answer,
        },
        derived,
        &TrackingState::default(),
        &plan_facts(),
    )
}

#[test]
fn rule_sw_asks_one_question_and_its_yes_starts_the_run() {
    use crate::plan::SweepAnswer;
    let derived = project_derived();
    let picks = vec![sweep_pick("/w/a"), sweep_pick("/w/b")];
    let Planned::NeedsConfirm(confirmation) = sweep(picks.clone(), SweepAnswer::Ask, &derived)
    else {
        panic!("Ask is one question");
    };
    assert_eq!(confirmation.default, ConfirmationDefault::No);
    assert_eq!(
        confirmation.reason,
        ConfirmationReason::Sweep {
            project: "repo".to_owned(),
            picks: picks.clone()
        }
    );
    // Re-submitting the question's own on_confirm is the protocol, and it starts the run.
    let Intent::Sweep { answer, .. } = &confirmation.on_confirm else {
        panic!("the question re-submits a sweep");
    };
    assert_eq!(*answer, SweepAnswer::Yes);
    let planned = plan(
        confirmation.on_confirm,
        &derived,
        &TrackingState::default(),
        &plan_facts(),
    );
    match planned {
        Planned::Do(
            Command::StartSweep {
                project,
                picks: run,
                ..
            },
            rest,
        ) => {
            assert_eq!(project, "repo");
            assert_eq!(run, picks);
            assert_eq!(rest, Vec::new());
        }
        other => panic!("expected StartSweep, got {other:?}"),
    }
}

#[test]
fn rule_sw_refuses_an_empty_pick_list_and_a_project_no_tick_draws() {
    use crate::domain::CryptId;
    use crate::plan::SweepAnswer;
    for answer in [SweepAnswer::Ask, SweepAnswer::Yes] {
        match sweep(Vec::new(), answer, &project_derived()) {
            Planned::Refuse(refusal) => {
                assert_eq!(refusal.reason, RefusalReason::SweepNothingChecked);
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        match sweep(vec![sweep_pick("/w/a")], answer, &derived(Vec::new())) {
            Planned::Refuse(refusal) => assert_eq!(
                refusal.reason,
                RefusalReason::UnknownCrypt {
                    crypt: CryptId::new(PathBuf::from(ROOT))
                }
            ),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
}

#[test]
fn a_sweep_row_is_decided_exactly_as_d_decides_it() {
    let none = TrackingState::default();
    let facts = facts();
    for answer in [
        RemoveAnswer::Ask,
        RemoveAnswer::Dialog(BranchChoice::NoBranch),
    ] {
        assert_eq!(
            crate::plan::plan_removal_row(
                Path::new(FEAT),
                &facts,
                &answer,
                &derived(Vec::new()),
                &none
            ),
            run(Some(facts.clone()), answer, Vec::new(), &none)
        );
    }
}

#[test]
fn the_bury_lands_in_the_tracking_of_the_moment() {
    let card = |session: &str| CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    };
    let (a, b) = (card("a"), card("b"));
    let target = crate::domain::WorktreeTarget::mint(PathBuf::from(ROOT), PathBuf::from(FEAT))
        .unwrap_or_else(|| panic!("a linked worktree target"));
    let removal = super::WorktreeRemoval::for_test(
        target,
        BranchStep::NoBranch,
        None,
        vec![(a.clone(), "a".to_owned())],
    );
    let mut now = TrackingState::default();
    now.standing.insert(a.clone(), Standing::Raised);
    now.standing.insert(b.clone(), Standing::Raised);
    let buried = removal
        .bury_into(&now)
        .unwrap_or_else(|| panic!("one Card is buried"));
    assert_eq!(buried.standing.get(&a), Some(&Standing::Buried));
    // What the operator did meanwhile is kept, never overwritten by the plan's snapshot.
    assert_eq!(buried.standing.get(&b), Some(&Standing::Raised));
    let nothing = super::WorktreeRemoval::for_test(
        crate::domain::WorktreeTarget::mint(PathBuf::from(ROOT), PathBuf::from(FEAT))
            .unwrap_or_else(|| panic!("a linked worktree target")),
        BranchStep::NoBranch,
        None,
        Vec::new(),
    );
    assert_eq!(nothing.bury_into(&now), None);
}

// ---------------------------------------------------------------------------------------------
// ADR-0055: the first dialog's answer, the offer and Rule Ft.
// ---------------------------------------------------------------------------------------------

use super::{Answered, ForceOffer, LockReading, LossReading, LossSet, ShownDialog, offer_force};
use crate::plan::Confirmation;

fn checked() -> BranchChoice {
    BranchChoice::Checked {
        branch: name("feat"),
        tip: oid('a'),
    }
}

fn landed_facts() -> RemovalFacts {
    RemovalFacts {
        merge: known(MergeState::Landed { files: 1 }),
        ..facts()
    }
}

fn loss_of(records: &[&str]) -> LossReading {
    let mut bytes = Vec::new();
    for record in records {
        bytes.extend_from_slice(record.as_bytes());
        bytes.push(0);
    }
    LossSet::parse(bytes, Vec::new(), |_| Ok(true))
}

fn answered_with(choice: BranchChoice) -> Answered {
    Answered::for_test(
        choice,
        ShownDialog {
            branch: None,
            open_panes: (0, Vec::new()),
            buried: 0,
        },
    )
}

/// The offer `d`'s refusal of `FEAT` would arm over `loss`, from the removal a first Yes planned.
fn offer_over(choice: BranchChoice, loss: LossReading) -> ForceOffer {
    let planned = removal(run(
        Some(landed_facts()),
        RemoveAnswer::Dialog(choice.clone()),
        Vec::new(),
        &TrackingState::default(),
    ));
    offer_force(
        planned.target(),
        &answered_with(choice),
        Some("fatal: contains modified or untracked files".to_owned()),
        loss,
        &LockReading::Unlocked,
    )
    .unwrap_or_else(|why| panic!("an offer: {why:?}"))
}

struct Fresh {
    facts: Option<RemovalFacts>,
    loss: Option<LossReading>,
    locked: Option<LockReading>,
    cards: Vec<Card>,
}

impl Fresh {
    fn same(loss: LossReading) -> Self {
        Self {
            facts: Some(landed_facts()),
            loss: Some(loss),
            locked: Some(LockReading::Unlocked),
            cards: Vec::new(),
        }
    }
}

fn force(offer: &ForceOffer, typed: &str, fresh: Fresh) -> Planned {
    plan(
        Intent::ForceRemoveWorktree {
            offer: Box::new(offer.clone()),
            typed: typed.to_owned(),
            facts: fresh.facts.map(Box::new),
            loss: fresh.loss.map(Box::new),
            locked: fresh.locked,
        },
        &derived(fresh.cards),
        &TrackingState::default(),
        &plan_facts(),
    )
}

fn forced(planned: Planned) -> super::WorktreeRemoval {
    match planned {
        Planned::Do(Command::ForceRemoveWorktree { force }, rest) if rest.is_empty() => {
            force.removal().clone()
        }
        other => panic!("expected one forced removal, got {other:?}"),
    }
}

const DIRTY: &str = "1 .M N... 100644 100644 100644 aaaa bbbb f.txt";

#[test]
fn a_yes_carries_the_dialogs_choice_and_lines_and_plan_keeps_them_as_the_answer() {
    let Planned::NeedsConfirm(confirmation) = run(
        Some(landed_facts()),
        RemoveAnswer::Ask,
        Vec::new(),
        &TrackingState::default(),
    ) else {
        panic!("the first dialog");
    };
    // A `space` toggle rewrites the answer and the line together; Yes carries both as they stand.
    let Some(toggled) = confirmation.toggle_branch() else {
        panic!("a proven branch has a box");
    };
    let Intent::RemoveWorktree {
        answer: RemoveAnswer::Confirmed { choice, shown },
        ..
    } = toggled.confirmed()
    else {
        panic!("a d dialog's Yes is Confirmed");
    };
    assert!(matches!(choice, BranchChoice::Unchecked { .. }));
    assert!(matches!(
        shown.branch,
        Some(BranchLine::Proven { checked: false, .. })
    ));
    // Every other confirmation re-submits its own intent verbatim.
    let other = Confirmation {
        on_confirm: Intent::Zoom,
        reason: ConfirmationReason::ArchiveWorktree {
            worktree: "w".to_owned(),
        },
        default: ConfirmationDefault::No,
    };
    assert_eq!(other.confirmed(), Intent::Zoom);

    let planned = removal(run(
        Some(landed_facts()),
        toggled.confirmed_answer(),
        Vec::new(),
        &TrackingState::default(),
    ));
    let answered = planned.answered().cloned();
    assert_eq!(
        answered.as_ref().map(|answer| answer.choice().clone()),
        Some(BranchChoice::Unchecked {
            branch: name("feat"),
            tip: oid('a')
        }),
        "the answer's own choice, not the BranchStep it decided"
    );
    for plain in [
        RemoveAnswer::Dialog(checked()),
        RemoveAnswer::Direct {
            delete_branch: false,
        },
    ] {
        assert_eq!(
            removal(run(
                Some(landed_facts()),
                plain,
                Vec::new(),
                &TrackingState::default()
            ))
            .answered(),
            None,
            "the sweep's and the CLI's answers are never an offer's source"
        );
    }
}

trait ConfirmedAnswer {
    fn confirmed_answer(&self) -> RemoveAnswer;
}

impl ConfirmedAnswer for Confirmation {
    fn confirmed_answer(&self) -> RemoveAnswer {
        match self.confirmed() {
            Intent::RemoveWorktree { answer, .. } => answer,
            other => panic!("a d dialog's Yes: {other:?}"),
        }
    }
}

#[test]
fn the_exact_basename_and_unchanged_bytes_mint_the_one_capability() {
    let offer = offer_over(checked(), loss_of(&[DIRTY]));
    assert_eq!(offer.name(), "repo-feat");
    let fresh = Fresh::same(loss_of(&[DIRTY]));
    let minted = forced(force(&offer, "repo-feat", fresh));
    assert_eq!(minted.target(), offer.target());
    assert!(matches!(minted.branch(), BranchStep::Delete(_)));
}

#[test]
fn a_wrong_empty_cased_or_lossy_name_is_refused_before_anything_else() {
    let offer = offer_over(checked(), loss_of(&[DIRTY]));
    for typed in [
        "",
        "y",
        "repo-fea",
        "REPO-FEAT",
        "repo-feat ",
        "repo-feat\u{fffd}",
    ] {
        // Fresh facts that would refuse on the gates too: the name decides first.
        let fresh = Fresh {
            facts: None,
            ..Fresh::same(loss_of(&[DIRTY]))
        };
        assert_eq!(
            refusal(force(&offer, typed, fresh)),
            RemovalRefusal::NameMismatch {
                name: "repo-feat".to_owned()
            },
            "{typed:?}"
        );
    }
}

#[test]
fn the_plain_gates_are_asked_again_on_fresh_facts_and_refuse_with_their_own_words() {
    let offer = offer_over(checked(), loss_of(&[DIRTY]));
    let none = Fresh {
        facts: None,
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    assert_eq!(
        refusal(force(&offer, "repo-feat", none)),
        RemovalRefusal::NotObserved
    );
    let living = Fresh {
        cards: vec![card("s1", FEAT, CardState::Busy)],
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    assert!(matches!(
        refusal(force(&offer, "repo-feat", living)),
        RemovalRefusal::LivingAgent { .. }
    ));
    let creating = Fresh {
        facts: Some(RemovalFacts {
            creating: Some("new".to_owned()),
            ..landed_facts()
        }),
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    assert_eq!(
        refusal(force(&offer, "repo-feat", creating)),
        RemovalRefusal::CreationRunning {
            name: "new".to_owned()
        }
    );
    let sweeping = Fresh {
        facts: Some(RemovalFacts {
            sweeping: Some("repo".to_owned()),
            ..landed_facts()
        }),
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    assert_eq!(
        refusal(force(&offer, "repo-feat", sweeping)),
        RemovalRefusal::SweepRunning {
            project: "repo".to_owned()
        }
    );
}

#[test]
fn the_lock_and_the_loss_are_re_read_and_only_changed_bytes_refuse() {
    let offer = offer_over(checked(), loss_of(&[DIRTY]));
    let with = |locked, loss| Fresh {
        loss,
        locked,
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    for (locked, expected) in [
        (Some(LockReading::Locked), RemovalRefusal::ForceLocked),
        (
            Some(LockReading::Unread {
                found: "x".to_owned(),
            }),
            RemovalRefusal::ForceLossUnread,
        ),
        (None, RemovalRefusal::ForceLossUnread),
    ] {
        assert_eq!(
            refusal(force(
                &offer,
                "repo-feat",
                with(locked, Some(loss_of(&[DIRTY])))
            )),
            expected
        );
    }
    assert_eq!(
        refusal(force(
            &offer,
            "repo-feat",
            with(
                Some(LockReading::Unlocked),
                Some(LossReading::Unread {
                    found: "timed out".to_owned()
                })
            )
        )),
        RemovalRefusal::ForceLossUnread
    );
    assert_eq!(
        refusal(force(
            &offer,
            "repo-feat",
            with(Some(LockReading::Unlocked), None)
        )),
        RemovalRefusal::ForceLossUnread
    );
    for changed in [
        loss_of(&[DIRTY, "? appeared.txt"]),
        loss_of(&["1 M. N... 100644 100644 100644 aaaa bbbb f.txt"]),
        loss_of(&["? f.txt"]),
    ] {
        assert_eq!(
            refusal(force(
                &offer,
                "repo-feat",
                with(Some(LockReading::Unlocked), Some(changed))
            )),
            RemovalRefusal::ForceLossChanged
        );
    }
    // The amended residual: git's bytes for the path are identical, so a content edit that keeps
    // the status is not seen. This pins what the design says is not protected.
    let same_status = with(Some(LockReading::Unlocked), Some(loss_of(&[DIRTY])));
    assert!(matches!(
        force(&offer, "repo-feat", same_status),
        Planned::Do(Command::ForceRemoveWorktree { .. }, _)
    ));
}

#[test]
fn a_target_that_is_not_the_confirmed_one_is_refused() {
    let offer = offer_over(checked(), loss_of(&[DIRTY]));
    let moved = with_resolved(
        RemovalFacts {
            repo: RepoReading::Repository {
                root: PathBuf::from("/w/elsewhere"),
                toplevel: PathBuf::from(FEAT),
            },
            listed: Ok(vec![PathBuf::from("/w/elsewhere"), PathBuf::from(FEAT)]),
            ..landed_facts()
        },
        &["/w/elsewhere"],
    );
    let fresh = Fresh {
        facts: Some(moved),
        ..Fresh::same(loss_of(&[DIRTY]))
    };
    assert_eq!(
        refusal(force(&offer, "repo-feat", fresh)),
        RemovalRefusal::ForceTargetMoved
    );
}

#[test]
fn the_branch_consent_is_the_first_answer_narrowed_by_fresh_facts_never_widened() {
    let moved_tip = |digit: char| RemovalFacts {
        tip: Some(oid(digit)),
        ..landed_facts()
    };
    let kept = |planned: super::WorktreeRemoval| match planned.branch() {
        BranchStep::Keep { why, .. } => Some(why.clone()),
        BranchStep::NoBranch | BranchStep::Delete(_) => None,
    };
    let at = |facts: RemovalFacts, choice: BranchChoice| {
        let offer = offer_over(choice, loss_of(&[DIRTY]));
        let fresh = Fresh {
            facts: Some(facts),
            ..Fresh::same(loss_of(&[DIRTY]))
        };
        forced(force(&offer, "repo-feat", fresh))
    };
    // Nothing moved: the checked answer deletes.
    assert!(matches!(
        at(landed_facts(), checked()).branch(),
        BranchStep::Delete(_)
    ));
    // The tip moved while the second dialog was open: kept, at the tip it moved to.
    assert_eq!(
        kept(at(moved_tip('c'), checked())),
        Some(KeepReason::Moved {
            from: oid('a'),
            to: oid('c')
        })
    );
    // The tip moved and moved back: consent was given at `a` and is honoured at `a`.
    assert!(matches!(
        at(moved_tip('a'), checked()).branch(),
        BranchStep::Delete(_)
    ));
    // Proof lost, tip unchanged.
    let unproven = RemovalFacts {
        merge: known(MergeState::Unmerged),
        ..facts()
    };
    assert_eq!(
        kept(at(unproven, checked())),
        Some(KeepReason::NoLongerProven)
    );
    // A kept answer is never turned into a delete by a fresh proof.
    let unchecked = BranchChoice::Unchecked {
        branch: name("feat"),
        tip: oid('a'),
    };
    assert_eq!(
        kept(at(landed_facts(), unchecked)),
        Some(KeepReason::Unchecked)
    );
    let not_proven = BranchChoice::NotProven {
        branch: name("feat"),
    };
    assert_eq!(
        kept(at(landed_facts(), not_proven)),
        Some(KeepReason::NotProven)
    );
}

// ---- `ADR-0043`'s 2026-11-16 amendment: a process's working folder places a folderless Session ----------

/// The working folders of `id`'s linked pids: `Some(path)` read, `None` not (`ProcessFactError`).
fn working_of(id: &CardId, folders: &[Option<&str>]) -> super::RemovalFacts {
    let mut facts = with_resolved(facts(), &["/w/elsewhere", "/w/repo-feat/src"]);
    facts.working_folders.insert(
        id.clone(),
        folders
            .iter()
            .zip(100_u32..)
            .map(|(folder, pid)| super::ProcessFolder {
                pid: crate::ports::Pid::new(pid),
                folder: folder.map(PathBuf::from),
            })
            .collect(),
    );
    facts
}

/// A living Card and an un-Carded Session, each recorded at `recorded`, with the same working folders: what
/// `scope_refusal`, `d`'s plan and a sweep row's plan each say. The three entry points must agree.
fn decided(recorded: &str, folders: &[Option<&str>]) -> [Option<RemovalRefusal>; 2] {
    let none = TrackingState::default();
    let living = card("s-live", recorded, CardState::Idle);
    let carded = working_of(&living.id, folders);
    let carded_scope = scope_refusal(Path::new(FEAT), &carded, std::slice::from_ref(&living));
    let by_d = run(
        Some(carded.clone()),
        direct(false),
        vec![living.clone()],
        &none,
    );
    let by_row = crate::plan::plan_removal_row(
        Path::new(FEAT),
        &carded,
        &direct(false),
        &derived(vec![living.clone()]),
        &none,
    );
    assert_eq!(by_d, by_row, "d and a sweep row decide alike");
    match (&carded_scope, by_d) {
        (None, Planned::Do(..)) => {}
        (Some(scope), planned) => assert_eq!(&refusal(planned), scope),
        (None, other) => panic!("scope clear but the plan was {other:?}"),
    }

    let ghost = UncardedAgent {
        folder: PathBuf::from(recorded),
        ..ghost("")
    };
    let mut ghosted = working_of(&ghost.id, folders);
    ghosted.uncarded_agents = vec![ghost];
    let ghost_scope = scope_refusal(Path::new(FEAT), &ghosted, &[]);
    let by_d = run(Some(ghosted.clone()), direct(false), Vec::new(), &none);
    let by_row = crate::plan::plan_removal_row(
        Path::new(FEAT),
        &ghosted,
        &direct(false),
        &derived(Vec::new()),
        &none,
    );
    assert_eq!(
        by_d, by_row,
        "d and a sweep row decide an un-Carded Session alike"
    );
    match (&ghost_scope, by_d) {
        (None, Planned::Do(..)) => {}
        (Some(scope), planned) => assert_eq!(&refusal(planned), scope),
        (None, other) => panic!("scope clear but the plan was {other:?}"),
    }
    [carded_scope, ghost_scope]
}

#[test]
fn s2_a2_a_working_folder_outside_the_target_does_not_refuse() {
    assert_eq!(decided("", &[Some("/w/elsewhere")]), [None, None]);
    assert_eq!(decided("repo-feat", &[Some("/w/elsewhere")]), [None, None]);
}

#[test]
fn s2_a2_a_working_folder_inside_the_target_refuses_as_working_in_it() {
    let [carded, ghosted] = decided("", &[Some("/w/repo-feat/src")]);
    assert!(
        matches!(carded, Some(RemovalRefusal::LivingAgent { .. })),
        "{carded:?}"
    );
    assert!(
        matches!(ghosted, Some(RemovalRefusal::LivingUncarded { .. })),
        "{ghosted:?}"
    );
}

#[test]
fn s2_a2_no_pid_unread_unusable_or_unresolved_stays_occupancy_unresolved() {
    let unresolved_words = |recorded: &str| {
        if recorded.is_empty() {
            "no folder was recorded"
        } else {
            "the recorded folder is relative"
        }
    };
    for recorded in ["", "repo-feat"] {
        let by_physical = {
            // A working folder whose physical form could not be resolved (a stale mount, a denied parent).
            let living = card("s-live", recorded, CardState::Busy);
            let mut facts = working_of(&living.id, &[Some("/w/lost")]);
            facts = unresolved(facts, "/w/lost");
            scope_refusal(Path::new(FEAT), &facts, std::slice::from_ref(&living))
        };
        let no_pid = {
            let living = card("s-live", recorded, CardState::Busy);
            scope_refusal(Path::new(FEAT), &facts(), std::slice::from_ref(&living))
        };
        let readings = [
            decided(recorded, &[None])[0].clone(),
            decided(recorded, &[Some("relative/dir")])[0].clone(),
            by_physical,
            no_pid,
        ];
        for reading in readings {
            match reading {
                Some(RemovalRefusal::OccupancyUnresolved { found, .. }) => {
                    assert_eq!(found, unresolved_words(recorded));
                }
                other => {
                    panic!("recorded {recorded:?}: expected OccupancyUnresolved, got {other:?}")
                }
            }
        }
    }
}

#[test]
fn s2_a2_any_pid_inside_wins_and_every_pid_must_be_read_for_out() {
    assert_eq!(
        decided("", &[Some("/w/elsewhere"), Some("/w/elsewhere")]),
        [None, None]
    );
    for folders in [
        [Some("/w/elsewhere"), None],
        [None, Some("/w/elsewhere")],
        [Some("/w/elsewhere"), Some("relative")],
    ] {
        let [carded, ghosted] = decided("", &folders);
        assert!(
            matches!(carded, Some(RemovalRefusal::OccupancyUnresolved { .. })),
            "{folders:?}: {carded:?}"
        );
        assert!(matches!(
            ghosted,
            Some(RemovalRefusal::OccupancyUnresolved { .. })
        ));
    }
    for folders in [
        [None, Some("/w/repo-feat/src")],
        [Some("/w/repo-feat/src"), Some("/w/elsewhere")],
    ] {
        let [carded, _] = decided("", &folders);
        assert!(
            matches!(carded, Some(RemovalRefusal::LivingAgent { .. })),
            "{folders:?}"
        );
    }
}

#[test]
fn s2_a2_a_recorded_in_is_never_turned_out() {
    let [carded, ghosted] = decided("/w/repo-feat/src", &[Some("/w/elsewhere")]);
    assert!(matches!(carded, Some(RemovalRefusal::LivingAgent { .. })));
    assert!(matches!(
        ghosted,
        Some(RemovalRefusal::LivingUncarded { .. })
    ));
}

#[test]
fn s2_a2_a_recorded_out_keeps_its_meaning() {
    // Operator ruling O2: a working folder inside the target never turns a recorded `/w/elsewhere` into `In`.
    assert_eq!(
        decided("/w/elsewhere", &[Some("/w/repo-feat/src")]),
        [None, None]
    );
}

#[test]
fn s2_a2_a_dead_card_is_never_weighed_by_a_working_folder() {
    let dead = card("s-dead", "", CardState::Dead);
    let facts = working_of(&dead.id, &[Some("/w/repo-feat/src")]);
    assert_eq!(
        scope_refusal(Path::new(FEAT), &facts, std::slice::from_ref(&dead)),
        None
    );
}
