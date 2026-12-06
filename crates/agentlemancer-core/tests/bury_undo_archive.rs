//! Acceptance tests for `ADR-0020`'s `plan`-level rules: A1 (Bury asks nothing), A2 (Rule
//! Undo's plan-level contract), A5/D7 (the archive confirmation's byte-identical rendering),
//! and A7 (Rule Archive's D10 safety gate, and that a re-derivation failure refuses without
//! ever building a `Command::RemoveWorktree`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, ChamberId, DetachedHeadFacts, HarnessKind, SessionId,
    Standing, StateReason, TrackingState, TrackingStateParts,
};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{
    ArchiveRefusal, ArchiveSafety, ArchiveSafetyRefusal, Command, ConfirmationReason, Intent,
    PlanFacts, Planned, RefusalReason, RepoRoot, UndoCandidate, archive_safety, bury_done_summary,
    hide_done_summary, plan,
};
use agentlemancer_core::reconcile::Derived;

const PROJ: &str = "/w/proj";
const CHAMBER: &str = "/w/proj-fix";
const TICK: u64 = 1;

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: &CardId, state: CardState, folder: &str) -> Card {
    Card {
        id: id.clone(),
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: "a title".to_owned(),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn derived(cards: Vec<Card>) -> Derived {
    Derived {
        tick: agentlemancer_core::domain::TickId::new(TICK),
        crypts: Vec::new(),
        cards,
        hidden_crypts: Vec::new(),
    }
}

fn tracking(raised: &[&CardId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: raised.iter().map(|id| (*id).clone()).collect(),
        buried: std::collections::BTreeSet::new(),
        adopted: std::collections::BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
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

// ---- A1 — Bury asks nothing ----------------------------------------------------------------

#[test]
fn bury_of_a_busy_card_is_a_direct_do_never_a_needs_confirm() {
    let id = card_id("s-live");
    let planned = plan(
        Intent::Bury { card: id.clone() },
        &derived(vec![card(&id, CardState::Busy, PROJ)]),
        &tracking(&[&id]),
        &no_facts(),
    );

    match planned {
        Planned::Do(Command::SaveTracking(next), rest) => {
            assert!(rest.is_empty(), "one Command only");
            assert_eq!(next.standing(&id), Some(Standing::Buried));
        }
        other => panic!("Bury of a live Card must not ask: got {other:?}"),
    }
}

// ---- A2 — Undo -------------------------------------------------------------------------------

#[test]
fn undo_restores_the_previous_standing_when_the_slot_still_matches() {
    let id = card_id("s-buried");
    let tracking_now = TrackingState::from_parts(TrackingStateParts {
        tracked: std::collections::BTreeSet::new(),
        buried: std::collections::BTreeSet::from([id.clone()]),
        adopted: std::collections::BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let candidate = UndoCandidate::Bury {
        card: id.clone(),
        previous: Standing::Raised,
        set_to: Standing::Buried,
    };

    let planned = plan(
        Intent::Undo {
            candidate: Some(candidate),
        },
        &derived(Vec::new()),
        &tracking_now,
        &no_facts(),
    );

    match planned {
        Planned::Do(Command::SaveTracking(next), _) => {
            assert_eq!(next.standing(&id), Some(Standing::Raised), "restored");
        }
        other => panic!("a matching slot must restore: got {other:?}"),
    }
}

#[test]
fn undo_refuses_honestly_when_there_is_no_slot() {
    let planned = plan(
        Intent::Undo { candidate: None },
        &derived(Vec::new()),
        &tracking(&[]),
        &no_facts(),
    );

    assert_eq!(
        planned,
        Planned::Refuse(agentlemancer_core::plan::Refusal {
            refused: Intent::Undo { candidate: None },
            reason: RefusalReason::NothingToUndo,
        }),
        "no candidate at all must refuse, never silently do nothing"
    );
}

#[test]
fn undo_refuses_and_overwrites_nothing_when_the_standing_moved_on() {
    // D3: the Card was Raised again from the Finder (or the store changed) since that Bury —
    // the slot is stale, and restoring over it would undo the user's newer choice.
    let id = card_id("s-raised-again");
    let tracking_now = tracking(&[&id]); // now Raised — no longer the Buried standing the slot wrote
    let candidate = UndoCandidate::Bury {
        card: id.clone(),
        previous: Standing::Raised,
        set_to: Standing::Buried,
    };

    let planned = plan(
        Intent::Undo {
            candidate: Some(candidate.clone()),
        },
        &derived(Vec::new()),
        &tracking_now,
        &no_facts(),
    );

    assert_eq!(
        planned,
        Planned::Refuse(agentlemancer_core::plan::Refusal {
            refused: Intent::Undo {
                candidate: Some(candidate)
            },
            reason: RefusalReason::NothingToUndo,
        }),
        "a stale slot refuses rather than overwriting the newer standing"
    );
    assert_eq!(
        tracking_now.standing(&id),
        Some(Standing::Raised),
        "and the caller's own tracking value is untouched either way (plan takes it by reference)"
    );
}

// ---- A5 / D7 — the archive confirmation's byte-identical rendering ---------------------------

#[test]
fn the_archive_confirmation_is_byte_identical_in_both_vocabularies() {
    // D7: named exemption — a filesystem fact has no necromancer/plain pair of its own to
    // translate through.
    let reason = ConfirmationReason::ArchiveWorktree {
        worktree: "fix-1234".to_owned(),
    };
    assert_eq!(
        reason.full_in(Words::Plain),
        reason.full_in(Words::Necromancer),
    );
    assert_eq!(
        reason.full_in(Words::Necromancer),
        "Delete the worktree \"fix-1234\"? Yes / No",
    );
}

// ---- A7 — the D10 gate -------------------------------------------------------------------

#[test]
fn a_positive_unreferenced_count_is_unsafe() {
    // F8-I4: one coherent observation, not a paired `detached` bool read separately — the count
    // alone already answers D10's whole question (a branch's own commits are always excluded by
    // `--not --branches`, so a positive count can only ever mean a detached `HEAD`).
    let facts = DetachedHeadFacts {
        unreferenced_commits: 3,
    };
    assert_eq!(
        archive_safety(Some(&facts)),
        ArchiveSafety::Unsafe(ArchiveSafetyRefusal::UnreferencedCommits { count: 3 }),
    );
}

#[test]
fn a_zero_count_is_safe() {
    // The ordinary case: `HEAD` on a branch (or a detached `HEAD` with nothing of its own) —
    // `git rev-list --count HEAD --not --branches --tags --remotes` is structurally `0` for the
    // former, since every one of `HEAD`'s own commits is reachable via the branch it sits on.
    let facts = DetachedHeadFacts {
        unreferenced_commits: 0,
    };
    assert_eq!(archive_safety(Some(&facts)), ArchiveSafety::Safe);
}

#[test]
fn a_probe_that_could_not_answer_is_unsafe_never_a_guess() {
    assert_eq!(
        archive_safety(None),
        ArchiveSafety::Unsafe(ArchiveSafetyRefusal::ProbeInconclusive),
    );
}

#[test]
fn the_gate_runs_again_at_the_confirmed_seam_and_refuses_without_a_command() {
    // A7's own two-probes-disagree case: safe at offer time, unsafe by the time the user
    // answers — re-planning the confirmed `Intent` must refuse and never reach
    // `Command::RemoveWorktree`.
    let head = card_id("s-head");
    let facts = PlanFacts {
        folder: PathBuf::from(CHAMBER),
        folder_exists: true,
        repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
        chamber_of: BTreeMap::new(), // the chamber is empty — nothing repopulated it
        ..no_facts()
    };

    let planned = plan(
        Intent::ArchiveWorktree {
            folder: PathBuf::from(CHAMBER),
            detached_head: Some(DetachedHeadFacts {
                unreferenced_commits: 1,
            }),
            toplevel: Some(PathBuf::from(CHAMBER)),
        },
        &derived(Vec::new()),
        &tracking(&[]),
        &facts,
    );

    match planned {
        Planned::Refuse(refusal) => {
            assert_eq!(
                refusal.reason,
                RefusalReason::ArchiveRefused(ArchiveRefusal::Unsafe(
                    ArchiveSafetyRefusal::UnreferencedCommits { count: 1 }
                )),
            );
        }
        other => panic!("an unsafe gate must refuse, never plan the removal: got {other:?}"),
    }
    let _ = head; // fixture symmetry with the module's other tests
}

#[test]
fn a_safe_empty_chamber_plans_the_removal_with_a_minted_target() {
    let facts = PlanFacts {
        folder: PathBuf::from(CHAMBER),
        folder_exists: true,
        repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
        chamber_of: BTreeMap::new(),
        ..no_facts()
    };

    let planned = plan(
        Intent::ArchiveWorktree {
            folder: PathBuf::from(CHAMBER),
            detached_head: Some(DetachedHeadFacts {
                unreferenced_commits: 0,
            }),
            toplevel: Some(PathBuf::from(CHAMBER)),
        },
        &derived(Vec::new()),
        &tracking(&[]),
        &facts,
    );

    match planned {
        Planned::Do(Command::RemoveWorktree { target }, rest) => {
            assert!(rest.is_empty(), "expected `rest` to be empty, got {rest:?}");
            assert_eq!(target.root(), std::path::Path::new(PROJ));
            assert_eq!(target.toplevel(), std::path::Path::new(CHAMBER));
        }
        other => panic!("a safe, empty, still-linked chamber must plan the removal: got {other:?}"),
    }
}

#[test]
fn a_repopulated_chamber_refuses_and_names_the_reason() {
    let occupant = card_id("s-back");
    let chamber_of = BTreeMap::from([(occupant.clone(), ChamberId::new(PathBuf::from(CHAMBER)))]);
    let facts = PlanFacts {
        folder: PathBuf::from(CHAMBER),
        folder_exists: true,
        repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
        chamber_of,
        ..no_facts()
    };

    let planned = plan(
        Intent::ArchiveWorktree {
            folder: PathBuf::from(CHAMBER),
            detached_head: Some(DetachedHeadFacts {
                unreferenced_commits: 0,
            }),
            toplevel: Some(PathBuf::from(CHAMBER)),
        },
        &derived(vec![card(&occupant, CardState::Idle, CHAMBER)]),
        &tracking(&[&occupant]),
        &facts,
    );

    match planned {
        Planned::Refuse(refusal) => {
            assert_eq!(
                refusal.reason,
                RefusalReason::ArchiveRefused(ArchiveRefusal::ChamberRepopulated),
            );
        }
        other => panic!("a repopulated chamber must refuse: got {other:?}"),
    }
}

// ---- A3 — the offer's footer prose (D17e) ---------------------------------------------------

#[test]
fn bury_success_line_names_the_title_and_the_undo_key_in_both_vocabularies() {
    let session = SessionId::new("s-buried".to_owned());

    let (full, compact) = bury_done_summary("fix the thing", &session, Words::Necromancer);
    assert_eq!(full, "buried \"fix the thing\" · u to undo");
    assert_eq!(compact, full, "already as short as the tiers get");

    let (full, compact) = bury_done_summary("fix the thing", &session, Words::Plain);
    assert_eq!(full, "hid \"fix the thing\" · u to undo");
    assert_eq!(compact, full);
}

#[test]
fn bury_success_line_falls_back_to_the_short_id_when_the_title_is_blank() {
    let session = SessionId::new("s-buried".to_owned());
    let (full, _) = bury_done_summary("", &session, Words::Necromancer);
    assert!(
        full.starts_with("buried session "),
        "a blank title must fall back to the short session id: {full:?}"
    );
}

#[test]
fn bury_success_line_scrubs_a_hostile_local_alias() {
    // D17(e): `reconcile.rs`'s alias override (`TrackingState::aliases()`) returns a stored
    // `String` untouched — an untrusted, user-typed-then-persisted source. `R17`: proven against
    // **both** hazards the seam must close in **one** fixture, not split across the two sources —
    // a raw `ESC` (would let a local alias speak an OSC escape sequence to agentlemancer's own
    // terminal) and `U+202E`, a bidi override (category `Cf`, not `Cc`, so `Buffer::set_string`'s
    // own `char::is_control` filter would not have caught it either).
    let session = SessionId::new("s-buried".to_owned());
    let hostile_alias = "fix\u{1b}]0;pwned\u{07} it\u{202e}, too";

    // Negative control: the fixture itself must actually carry both raw hazards, or the
    // assertions below would pass vacuously against an already-clean string.
    assert!(
        hostile_alias.contains('\u{1b}') && hostile_alias.contains('\u{202e}'),
        "fixture sanity: the raw, unscrubbed alias must carry both hazards: {hostile_alias:?}"
    );

    let (full, _) = bury_done_summary(hostile_alias, &session, Words::Necromancer);

    assert!(
        !full.contains('\u{1b}'),
        "the ESC must not survive: {full:?}"
    );
    assert!(
        !full.contains('\u{202e}'),
        "the bidi override must not survive: {full:?}"
    );
    assert!(
        full.contains("fix") && full.contains("it") && full.contains("too"),
        "the surrounding, non-hostile text on both sides of both hazards must still read: {full:?}"
    );
}

#[test]
fn bury_success_line_scrubs_a_hostile_opencode_title() {
    // D17(e): the opencode adapter copies its SQLite `title` column into `SessionListing`
    // without ever calling `scrub_title_text` — a second, independent untrusted source. `R17`:
    // the same both-hazards-in-one-fixture proof as the local-alias test above, against this
    // independent source, so neither seam can be scrubbing only the hazard its own fixture
    // happened to carry.
    let session = SessionId::new("s-buried".to_owned());
    let hostile_opencode_title = "docs\u{1b}]0;pwned\u{07}\u{202e}pass";

    // Negative control: the fixture itself must actually carry both raw hazards, or the
    // assertions below would pass vacuously against an already-clean string.
    assert!(
        hostile_opencode_title.contains('\u{1b}') && hostile_opencode_title.contains('\u{202e}'),
        "fixture sanity: the raw, unscrubbed title must carry both hazards: {hostile_opencode_title:?}"
    );

    let (full, _) = bury_done_summary(hostile_opencode_title, &session, Words::Necromancer);

    assert!(
        !full.contains('\u{1b}'),
        "the ESC must not survive: {full:?}"
    );
    assert!(
        !full.contains('\u{202e}'),
        "the bidi override must not survive: {full:?}"
    );
    assert!(
        full.contains("docs") && full.contains("pass"),
        "the surrounding, non-hostile text on both sides of both hazards must still read: {full:?}"
    );
}

#[test]
fn bury_success_line_falls_back_to_the_short_id_when_nothing_survives_scrubbing() {
    // A title that is nothing but control/bidi characters scrubs to empty and must fall back
    // exactly like `session_reference` does everywhere else — never an empty pair of quotes.
    let session = SessionId::new("s-buried".to_owned());
    let (full, _) = bury_done_summary("\u{1b}\u{202e}", &session, Words::Necromancer);
    assert!(
        full.starts_with("buried session "),
        "a title that scrubs to nothing must fall back to the short session id: {full:?}"
    );
}

/// A project title is a folder name — foreign text like a Session title — so the hide success
/// line scrubs it through the same central scrub, and a title that scrubs to nothing is left
/// out rather than quoted empty.
#[test]
fn hide_success_line_scrubs_a_hostile_folder_name_and_never_quotes_nothing() {
    let hostile = "repo\u{1b}]0;pwned\u{07}\u{202e}name";
    assert!(
        hostile.contains('\u{1b}') && hostile.contains('\u{202e}'),
        "fixture sanity: the raw name must carry both hazards: {hostile:?}"
    );

    let (full, compact) = hide_done_summary(hostile, Words::Necromancer);

    assert_eq!(full, compact);
    assert!(
        !full.contains('\u{1b}'),
        "the ESC must not survive: {full:?}"
    );
    assert!(
        !full.contains('\u{202e}'),
        "the bidi override must not survive: {full:?}"
    );
    assert!(
        full.starts_with("hid the Crypt \"repo") && full.ends_with("name\" · u to undo"),
        "the readable name and the undo still read: {full:?}"
    );

    let (empty, _) = hide_done_summary("\u{1b}\u{202e}", Words::Plain);
    assert_eq!(empty, "hid the project · u to undo");
}

/// F14-I2: `facts.repo_root: RepoRoot::Root(_)` alone cannot distinguish "`folder` is a linked
/// worktree's own toplevel" from "`folder` is an ordinary subdirectory somewhere inside that
/// repository" — both resolve to the same repository root by an ancestor walk. `toplevel` is
/// the fresh, folder-exact witness (`Intent::ArchiveWorktree::toplevel`'s own doc) that closes
/// the gap: here it names a *different* path than `folder` itself (`git` would say `folder`'s
/// own toplevel is `PROJ`, i.e. `folder` is merely a subdirectory of the main checkout — the
/// exact shape the review's own read of `run.rs` names), so this must refuse
/// `NoLongerLinkedWorktree` rather than mint a `WorktreeTarget` for a directory nobody ever
/// asked to have removed.
#[test]
fn an_ordinary_repository_subdirectory_is_refused_never_minted() {
    let subdirectory = format!("{PROJ}/src");
    let facts = PlanFacts {
        folder: PathBuf::from(&subdirectory),
        folder_exists: true,
        repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
        chamber_of: BTreeMap::new(),
        ..no_facts()
    };

    let planned = plan(
        Intent::ArchiveWorktree {
            folder: PathBuf::from(&subdirectory),
            detached_head: Some(DetachedHeadFacts {
                unreferenced_commits: 0,
            }),
            // `git rev-parse --show-toplevel` for an ordinary subdirectory answers the
            // *repository's* toplevel (`PROJ`), never the subdirectory itself — exactly what a
            // fresh, honest probe of `subdirectory` would say.
            toplevel: Some(PathBuf::from(PROJ)),
        },
        &derived(Vec::new()),
        &tracking(&[]),
        &facts,
    );

    match planned {
        Planned::Refuse(refusal) => {
            assert_eq!(
                refusal.reason,
                RefusalReason::ArchiveRefused(ArchiveRefusal::NoLongerLinkedWorktree),
                "an ordinary subdirectory of a repository must never be treated as a worktree \
                 toplevel, no matter what facts.repo_root says"
            );
        }
        other => panic!(
            "a folder that is not itself a worktree toplevel must refuse rather than mint: got {other:?}"
        ),
    }
}

/// F14-I2: at the confirmed seam, `derived.cards` is still *this tick's pre-Bury snapshot* — it
/// still lists the very Card whose Bury raised this offer, because burying it only updated
/// `TrackingState`, not `Derived` (which is only recomputed on the next poll). A repopulation
/// check that trusts `derived.cards` membership alone would see that stale row and wrongly
/// refuse `ChamberRepopulated` on every single archive offer, forever. `tracking.is_buried`
/// is what tells the two cases apart: this test's chamber holds exactly one Card, already
/// `Buried` in `tracking`, and archiving must proceed as if the chamber were genuinely empty.
#[test]
fn a_stale_pre_bury_card_row_is_not_treated_as_reoccupying_the_chamber() {
    let just_buried = card_id("s-just-buried");
    let chamber_of =
        BTreeMap::from([(just_buried.clone(), ChamberId::new(PathBuf::from(CHAMBER)))]);
    let facts = PlanFacts {
        folder: PathBuf::from(CHAMBER),
        folder_exists: true,
        repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
        chamber_of,
        ..no_facts()
    };
    let stale_tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: std::collections::BTreeSet::new(),
        buried: std::collections::BTreeSet::from([just_buried.clone()]),
        adopted: std::collections::BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    let planned = plan(
        Intent::ArchiveWorktree {
            folder: PathBuf::from(CHAMBER),
            detached_head: Some(DetachedHeadFacts {
                unreferenced_commits: 0,
            }),
            toplevel: Some(PathBuf::from(CHAMBER)),
        },
        // The pre-Bury snapshot: `just_buried` is still listed as an ordinary, present Card —
        // this is the exact staleness the fix must see past.
        &derived(vec![card(&just_buried, CardState::Idle, CHAMBER)]),
        &stale_tracking,
        &facts,
    );

    match planned {
        Planned::Do(Command::RemoveWorktree { target }, _) => {
            assert_eq!(target.toplevel(), std::path::Path::new(CHAMBER));
        }
        other => panic!(
            "a chamber whose only occupant is already Buried in TrackingState must not read as \
             repopulated, even though Derived::cards has not caught up yet: got {other:?}"
        ),
    }
}
