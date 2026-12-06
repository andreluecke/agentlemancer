//! Acceptance coverage for A2's shell/input lifecycle (`ADR-0020`, D3) through the real `Shell`.
use super::{HintKind, Shell};
use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, HarnessKind, SessionId, Standing, StateReason, TickId,
    TrackingState, TrackingStateParts,
};
use agentlemancer_core::plan::Intent;
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_event_log::EventLog;
use agentlemancer_store::Store;
use agentlemancer_system::repo_probe::RepoProbe;
use std::collections::BTreeSet;
use std::path::PathBuf;
use tempfile::TempDir;

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: &CardId) -> Card {
    Card {
        id: id.clone(),
        state: CardState::Idle,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: String::new(),
        folder: PathBuf::from("/w/proj"),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

/// A real `Store`/`EventLog` over a fresh temp dir (so `Command::SaveTracking` genuinely
/// persists, or genuinely fails when `break_store` removes the directory underneath it), and
/// every other port faked or emptied — this fixture never touches the mux, a process table,
/// or any Harness.
pub(super) fn shell_over(dir: &TempDir, raised: &[&CardId]) -> Shell {
    let data_dir = dir.path().to_path_buf();
    let store = match Store::open(data_dir.clone()) {
        Ok(store) => store,
        Err(error) => panic!("a fresh temp store must open, got {error:?}"),
    };
    let log = match EventLog::open(store.events_root()) {
        Ok(log) => log,
        Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
    };
    let cards: Vec<Card> = raised.iter().map(|id| card(id)).collect();
    Shell {
        tracking: TrackingState::from_parts(TrackingStateParts {
            tracked: raised.iter().map(|id| (*id).clone()).collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        }),
        derived: Derived {
            tick: TickId::new(0),
            crypts: Vec::new(),
            cards,
            hidden_crypts: Vec::new(),
        },
        ..Shell::for_test(crate::run::TestParts {
            ports: crate::run::TestParts::quiet_ports(&data_dir),
            store,
            log,
            data_dir,
        })
    }
}

#[test]
fn a_fresh_shell_has_nothing_to_undo() {
    // "restarting loses it": a brand-new `Shell` (what every process start is) never has an
    // undo slot — the field's own default, not a derived fact this test could get wrong.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let shell = shell_over(&dir, &[]);
    assert!(shell.undo.is_none());
}

/// F16-I1: `a_fresh_shell_has_nothing_to_undo` only proves a brand-new `Shell`'s own `undo`
/// field defaults to `None` — true even if a future change made `Shell::open` persist and
/// restore the slot from disk, since that test never earns one first. This test earns a real
/// slot on one `Shell` (call it the process before a restart), then constructs a **second,
/// independent** `Shell` over the exact same on-disk directory (`shell_over(&dir, ..)` opens
/// a fresh `Store`/`EventLog` each call — this is what a real restart does, not a fixture
/// shortcut) and proves `u` there refuses honestly. Placed here, inline, rather than in
/// `crates/agentlemancer/tests/`: it needs `Shell::undo` and `Shell::tracking`, both crate-private
/// fields no external test file can reach, exactly like every other test in this module.
#[test]
fn u_after_a_restart_refuses_because_the_slot_never_left_the_old_process() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");

    let mut before_restart = shell_over(&dir, &[&id]);
    before_restart.act(Intent::Bury { card: id.clone() });
    assert!(
        before_restart.undo.is_some(),
        "sanity: the Bury must have earned a slot before the simulated restart"
    );

    // A brand-new `Shell` over the *same* directory — `Store::open`/`EventLog::open` inside
    // `shell_over` read the real files `before_restart` just wrote, exactly as a real process
    // restart would; only `Shell::undo`'s own in-memory field cannot have followed along,
    // because nothing ever persists it (D3: "one step, in memory").
    let mut after_restart = shell_over(&dir, &[]);
    assert!(
        after_restart.undo.is_none(),
        "a new process must never inherit the previous one's undo slot"
    );

    after_restart.act(Intent::Undo { candidate: None });

    assert_eq!(
        after_restart.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Refused),
        "u in the restarted process must refuse honestly, not silently do nothing"
    );
}

#[test]
fn a_bury_refused_at_plan_time_earns_no_slot_and_offers_no_archive() {
    // F8-I9: distinct from a save that ran and failed (D4's own execution-seam test) — this
    // is `plan_bury` itself refusing (an untracked Card has nothing to untrack), so
    // `Shell::act`'s `Planned::Do` arm — the only place `settle_undo_slot` is ever called —
    // is never reached at all.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let untracked = card_id("s-not-tracked");
    // `shell_over(&dir, &[])` tracks nothing, but still carries the Card in `Derived` —
    // exactly "known to this tick, but not Raised", which is what `plan_bury` refuses.
    let mut shell = shell_over(&dir, &[]);
    shell.derived.cards.push(card(&untracked));

    shell.act(Intent::Bury {
        card: untracked.clone(),
    });

    assert!(
        shell.undo.is_none(),
        "a refused Bury must earn no undo slot"
    );
    assert_eq!(shell.tracking.standing(&untracked), None);
}

#[test]
fn a_successful_bury_replaces_the_generic_saved_footer_with_the_a3_success_line() {
    // F12-I2: the pure `bury_done_summary` constructor is tested directly in
    // `crates/agentlemancer-core/tests/bury_undo_archive.rs`; this proves the *shell* actually
    // calls it and shows its answer, replacing `Command::SaveTracking`'s own generic
    // "saved" footer, in **both** vocabularies.
    for (words, expected) in [
        (
            agentlemancer_core::lexicon::Words::Necromancer,
            "buried \"fix the thing\" · u to undo",
        ),
        (
            agentlemancer_core::lexicon::Words::Plain,
            "hid \"fix the thing\" · u to undo",
        ),
    ] {
        let dir = match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let id = card_id("s1");
        let mut shell = shell_over(&dir, &[&id]);
        shell.derived.cards = vec![Card {
            title: "fix the thing".to_owned(),
            ..card(&id)
        }];
        shell.ui.set_mode(match words {
            agentlemancer_core::lexicon::Words::Plain => agentlemancer_ui::ThemeMode::Plain,
            agentlemancer_core::lexicon::Words::Necromancer => {
                agentlemancer_ui::ThemeMode::Immersive
            }
        });

        shell.act(Intent::Bury { card: id.clone() });

        let flash = shell
            .ui
            .flash()
            .unwrap_or_else(|| panic!("a successful Bury must leave a flash, words={words:?}"));
        assert_eq!(
            flash.text.full, expected,
            "the footer's full form, words={words:?}"
        );
        assert_eq!(
            flash.text.compact, expected,
            "already as short as the tiers get, words={words:?}"
        );
    }
}

#[test]
fn bury_then_u_restores_the_card_and_card_order_is_untouched() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let mut shell = shell_over(&dir, &[&id]);
    let card_order_before = shell.tracking.card_order().clone();

    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(shell.undo.is_some(), "a successful Bury must record a slot");

    shell.act(Intent::Undo { candidate: None });
    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Raised),
        "u must restore the Card"
    );
    assert_eq!(
        shell.tracking.card_order(),
        &card_order_before,
        "card_order is never touched by Bury or Undo (A2)"
    );
}

/// `ADR-0031`, R3 (step0-r6 F-5): a header-key project hide replaces an earlier Bury in the
/// one-step slot; `u` then unhides the project in memory and on disk, the Card that Bury
/// buried stays Buried, and the slot is spent.
#[test]
fn a_header_hide_after_a_bury_takes_the_slot_and_u_unhides_only_the_project() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let mut shell = shell_over(&dir, &[&id]);
    let project = agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/old-thing"));

    shell.act(Intent::Bury { card: id.clone() });
    assert!(shell.undo.is_some(), "the Bury fills the slot first");
    shell.act(Intent::HideCrypt {
        crypt: project.clone(),
    });
    assert!(shell.tracking.crypts_hidden().contains(&project));

    shell.act(Intent::Undo { candidate: None });

    assert!(
        !shell.tracking.crypts_hidden().contains(&project),
        "u unhides the project in memory"
    );
    let on_disk = match shell.store.load() {
        Ok(state) => state,
        Err(error) => panic!("the state file must load, got {error:?}"),
    };
    assert!(
        !on_disk.crypts_hidden().contains(&project),
        "and in the state file"
    );
    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Buried),
        "the earlier Bury is not undone"
    );
    assert!(shell.undo.is_none(), "one u consumes the slot");
}

/// R3: a hide written by `gentle project hide` reaches the shell only as a reload of the state
/// file, so it never fills the slot and `u` cannot reverse it.
#[test]
fn a_hide_the_cli_wrote_is_not_undone_by_u() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let mut shell = shell_over(&dir, &[]);
    let project = agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/old-thing"));
    let mut written = shell.tracking.clone();
    if let agentlemancer_core::plan::Planned::Do(
        agentlemancer_core::plan::Command::SaveTracking(next),
        _,
    ) = agentlemancer_core::plan::plan_project(
        agentlemancer_core::plan::ProjectVerb::Hide,
        project.clone(),
        &written,
    ) {
        written = next;
    }
    if let Err(error) = shell.store.save(&written) {
        panic!("the other process's save must land, got {error:?}");
    }
    shell.reload_tracking();
    assert!(shell.tracking.crypts_hidden().contains(&project));

    shell.act(Intent::Undo { candidate: None });

    assert!(
        shell.tracking.crypts_hidden().contains(&project),
        "the CLI's hide stays"
    );
    assert_eq!(
        shell.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Refused)
    );
}

/// R3, slice-4 review F-2: header hide → unhidden elsewhere and reloaded → hidden again by
/// `gentle project hide` and reloaded → `u` refuses; the newer hide stays on disk.
#[test]
fn a_header_hide_slot_dies_when_its_mark_is_seen_gone_and_never_undoes_a_later_cli_hide() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let mut shell = shell_over(&dir, &[]);
    let project = agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/old-thing"));
    shell.act(Intent::HideCrypt {
        crypt: project.clone(),
    });
    assert!(shell.undo.is_some());

    let other_process = |shell: &mut Shell, verb| {
        let mut state = match shell.store.load() {
            Ok(state) => state,
            Err(error) => panic!("the state file must load, got {error:?}"),
        };
        if let agentlemancer_core::plan::Planned::Do(
            agentlemancer_core::plan::Command::SaveTracking(next),
            _,
        ) = agentlemancer_core::plan::plan_project(verb, project.clone(), &state)
        {
            state = next;
        }
        if let Err(error) = shell.store.save(&state) {
            panic!("the other process's save must land, got {error:?}");
        }
        shell.reload_tracking();
    };
    other_process(&mut shell, agentlemancer_core::plan::ProjectVerb::Unhide);
    other_process(&mut shell, agentlemancer_core::plan::ProjectVerb::Hide);

    shell.act(Intent::Undo { candidate: None });

    let on_disk = match shell.store.load() {
        Ok(state) => state,
        Err(error) => panic!("the state file must load, got {error:?}"),
    };
    assert!(
        on_disk.crypts_hidden().contains(&project),
        "the newer CLI hide stays"
    );
    assert_eq!(
        shell.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Refused)
    );
}

/// slice4-r2 F-2: a hide-Undo whose save fails keeps its slot — the failed write left memory
/// ahead of disk, and that unpersisted state is no observation of the mark.
#[test]
fn a_failed_hide_undo_keeps_its_slot() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s-live");
    let mut shell = shell_over(&dir, &[&id]);
    shell.derived.cards = vec![Card {
        pane: Some(agentlemancer_core::domain::VerifiedPane::for_test(
            agentlemancer_core::domain::PaneId::new(7),
            agentlemancer_core::domain::TickId::new(0),
        )),
        ..card(&id)
    }];
    let project = agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/failed-undo"));
    shell.act(Intent::HideCrypt {
        crypt: project.clone(),
    });
    let earned = shell.undo.clone();
    assert_eq!(
        earned,
        Some(agentlemancer_core::plan::UndoCandidate::HideCrypt {
            crypt: project.clone()
        })
    );
    if let Err(error) = std::fs::remove_dir_all(&shell.data_dir) {
        panic!("remove the store's own directory: {error:?}");
    }

    shell.act(Intent::Undo { candidate: None });

    assert!(shell.tracking_unsaved, "the undo's save failed");
    assert_eq!(shell.undo, earned, "a failed undo keeps its slot");

    // slice4-r3 F-2: an unrelated action that lands but writes nothing is no observation of
    // the record either.
    shell.act(Intent::Jump { card: id });
    assert_eq!(
        shell.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Done),
        "the unrelated Jump landed"
    );
    assert!(shell.tracking_unsaved, "Jump saved no tracking");
    assert_eq!(
        shell.undo, earned,
        "Jump must not spend an unpersisted undo slot"
    );
}

#[test]
fn u_with_nothing_to_undo_refuses_honestly() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let mut shell = shell_over(&dir, &[]);

    shell.act(Intent::Undo { candidate: None });

    assert!(shell.undo.is_none());
    assert_eq!(
        shell.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Refused),
        "a refusal must be reported, not silently swallowed"
    );
}

#[test]
fn a_second_u_refuses_the_slot_is_consumed_once() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let mut shell = shell_over(&dir, &[&id]);

    shell.act(Intent::Bury { card: id.clone() });
    shell.act(Intent::Undo { candidate: None });
    assert!(shell.undo.is_none(), "one u consumes the slot");

    let standing_after_first_undo = shell.tracking.standing(&id);
    shell.act(Intent::Undo { candidate: None });

    assert_eq!(
        shell.tracking.standing(&id),
        standing_after_first_undo,
        "a second u must not change anything further"
    );
    assert_eq!(
        shell.ui.flash().map(|flash| flash.tone),
        Some(agentlemancer_ui::FlashTone::Refused),
        "a second u must refuse honestly, not silently do nothing"
    );
}

#[test]
fn bury_a_then_bury_b_u_restores_b_only() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let a = card_id("s-a");
    let b = card_id("s-b");
    let mut shell = shell_over(&dir, &[&a, &b]);

    shell.act(Intent::Bury { card: a.clone() });
    shell.act(Intent::Bury { card: b.clone() });
    shell.act(Intent::Undo { candidate: None });

    assert_eq!(
        shell.tracking.standing(&b),
        Some(Standing::Raised),
        "the second (latest) Bury is what u restores"
    );
    assert_eq!(
        shell.tracking.standing(&a),
        Some(Standing::Buried),
        "the first Bury is not touched by this u — its own slot was already replaced"
    );
}

/// The operator's ask (2026-10-24): a Bury moves the selection to the next row at once, so
/// the next Bury is one key away — never onto a Card buried earlier in the same tick, and up
/// to the nearest row above when the buried Card was the last.
#[test]
fn a_bury_moves_the_selection_to_the_next_row_never_onto_another_buried_card() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let (a, b, c) = (card_id("s-a"), card_id("s-b"), card_id("s-c"));
    let mut shell = shell_over(&dir, &[&a, &b, &c]);
    let project = agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/proj"));
    shell.derived.crypts = vec![agentlemancer_core::domain::Crypt {
        id: project.clone(),
        title: "proj".to_owned(),
        cards: vec![a.clone(), b.clone(), c.clone()],
        kind: agentlemancer_core::domain::CryptKind::Folder,
        hidden: false,
        chambers: Vec::new(),
    }];
    let card = |id: &CardId| Some(agentlemancer_ui::Selection::Card(id.clone()));

    shell
        .ui
        .select(agentlemancer_ui::Selection::Card(b.clone()));
    shell.act(Intent::Bury { card: b.clone() });
    assert_eq!(shell.ui.selection().cloned(), card(&c), "the next row");

    // Still this tick: `b`'s row is drawn until the next install, and is skipped.
    shell.act(Intent::Bury { card: c.clone() });
    assert_eq!(
        shell.ui.selection().cloned(),
        card(&a),
        "the last row's Bury steps up, over the Card buried a moment earlier"
    );

    shell
        .ui
        .select(agentlemancer_ui::Selection::Crypt(project.clone()));
    shell.act(Intent::Raise { session: c.clone() });
    shell.act(Intent::Bury { card: c.clone() });
    assert_eq!(
        shell.ui.selection().cloned(),
        Some(agentlemancer_ui::Selection::Crypt(project)),
        "a Bury of a Card not selected leaves the selection where it is"
    );
}

#[test]
fn an_unrelated_action_between_bury_and_u_does_not_clear_the_slot() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let other = card_id("s-other");
    let mut shell = shell_over(&dir, &[&id, &other]);

    shell.act(Intent::Bury { card: id.clone() });
    assert!(shell.undo.is_some());

    // An unrelated Bury/Raise-free action: Raise on a Session already Raised refuses, but
    // must not touch the undo slot either way (D3: "unrelated actions leave it alone").
    shell.act(Intent::Raise {
        session: other.clone(),
    });

    assert!(
        shell.undo.is_some(),
        "an unrelated action must leave an earlier valid slot exactly as it was"
    );
    shell.act(Intent::Undo { candidate: None });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Raised));
}

#[test]
fn u_refuses_and_overwrites_nothing_when_the_card_was_raised_again_from_elsewhere() {
    // D3: the Card was Raised again (e.g. from the Finder) since the Bury that wrote the
    // slot — restoring over it would undo the user's newer choice.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let mut shell = shell_over(&dir, &[&id]);

    shell.act(Intent::Bury { card: id.clone() });
    assert!(shell.undo.is_some());
    // Simulates a Raise from the Finder landing between the Bury and the `u` keystroke —
    // the store now disagrees with what the slot remembers writing.
    shell.act(Intent::Raise {
        session: id.clone(),
    });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Raised));

    shell.act(Intent::Undo { candidate: None });

    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Raised),
        "u must refuse rather than overwrite the newer standing"
    );
}

#[test]
fn a_bury_whose_save_fails_earns_no_slot_and_preserves_an_earlier_valid_one() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let earlier = card_id("s-earlier");
    let failing = card_id("s-failing");
    let mut shell = shell_over(&dir, &[&earlier, &failing]);

    // A first, genuinely successful Bury — the "earlier valid slot" D4/A2 says must survive.
    shell.act(Intent::Bury {
        card: earlier.clone(),
    });
    let slot_after_first = shell.undo.clone();
    assert!(slot_after_first.is_some());

    // Break the store *after* it opened, so the next `SaveTracking` genuinely fails I/O
    // rather than being refused at plan time.
    if let Err(error) = std::fs::remove_dir_all(&shell.data_dir) {
        panic!("remove the store's own directory: {error:?}");
    }

    shell.act(Intent::Bury {
        card: failing.clone(),
    });

    assert_eq!(
        shell.undo, slot_after_first,
        "a failed save must not replace the earlier valid slot (D4)"
    );
}

#[test]
fn a_reload_after_a_failed_save_does_not_undo_the_users_standing_choice() {
    // ADR-0020 D4, amended 2026-09-08: a Bury whose SaveTracking fails leaves the choice
    // standing in memory, but `state.json` still holds the old, Raised standing. A reload
    // wake (state.json changed under us) must not read that stale copy back over the live
    // choice — measured on Linux as J16's cross-platform flake, where a read-only data dir
    // made every save fail and inotify then flooded reload wakes that reverted the Bury.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s1");
    let mut shell = shell_over(&dir, &[&id]);
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Raised));

    // Bury while the store's own directory is unwritable, so the save genuinely fails I/O
    // and `state.json` is left holding the pre-Bury (Raised) standing.
    if let Err(error) = std::fs::remove_dir_all(&shell.data_dir) {
        panic!("remove the store's own directory: {error:?}");
    }
    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Buried),
        "the failed save still leaves the choice standing in memory (D4)"
    );
    assert!(
        shell.tracking_unsaved,
        "a failed tracking save must be recorded so a reload cannot revert it"
    );

    // A reload wake fires (as inotify floods them on Linux). It must be a no-op here.
    shell.reload_tracking();
    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Buried),
        "a reload of the stale on-disk copy must not undo the user's Bury"
    );

    // Once the store can be written again, a successful save clears the flag and reloads
    // resume for the genuine cross-instance case.
    if let Err(error) = std::fs::create_dir_all(&shell.data_dir) {
        panic!("recreate the store's own directory: {error:?}");
    }
    shell.act(Intent::Raise {
        session: id.clone(),
    });
    assert!(
        !shell.tracking_unsaved,
        "a successful save brings disk level with memory and re-enables reload"
    );
}

#[test]
fn nothing_to_undo_names_no_card_to_shake() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let mut shell = shell_over(&dir, &[]);
    assert!(shell.ui.shake().is_none());

    shell.act(Intent::Undo { candidate: None });

    assert!(
        shell.ui.shake().is_none(),
        "NothingToUndo names no Card (u has no on-screen row of its own) — nothing to shake"
    );
}

#[test]
fn nothing_to_undo_round_trips_its_own_hint_kind() {
    assert_eq!(
        HintKind::from_wire_key(HintKind::NothingToUndo.wire_key()),
        Some(HintKind::NothingToUndo)
    );
}

// ---- F12-I3: A7's offer-time probe failure — no dialog opens, the reason is surfaced -----

#[test]
fn a_probe_that_cannot_answer_at_offer_time_opens_no_dialog_and_surfaces_why() {
    // D10: "fail closed... with the reason said out loud." Distinct from the two-gate test
    // below (which proves a *safe* offer-time probe arms a dialog): here `self.ports.repos`
    // itself cannot even run `git`, so the very first probe — the one `offer_archive` makes
    // before ever considering a dialog — is inconclusive.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let id = card_id("s-chambered");
    let mut shell = shell_over(&dir, &[&id]);
    // `shell_over` already points `repos` at a nonexistent git binary — the probe can never
    // answer, which is exactly D10's "cannot look" case.
    let chamber = agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/proj-fix"));
    assert!(shell.standing.is_empty(), "sanity: nothing degraded yet");

    shell.offer_archive(&chamber);

    assert_eq!(
        shell.ui.overlay(),
        &agentlemancer_ui::Overlay::None,
        "an inconclusive probe must never arm a dialog"
    );
    assert!(
        !shell.standing.is_empty(),
        "the reason must be said out loud, not silently swallowed"
    );
    let full_text =
        agentlemancer_core::plan::ArchiveSafetyRefusal::ProbeInconclusive.full_in(shell.ui.words());
    assert!(
        shell
            .standing
            .iter()
            .any(|notice| notice.detail == full_text),
        "the standing notice must name D10's own ProbeInconclusive sentence: {:?}",
        shell.standing
    );
}

// ---- F10-I2: the two-gate proof, against a real git repository ---------------------------

/// Runs git inside `cwd` through the crate's hermetic fixture command
/// ([`crate::test_doubles::fixture_git`]): a cleared environment bound to `dir`.
fn git(dir: &std::path::Path, cwd: &std::path::Path, args: &[&str]) {
    let output = match crate::test_doubles::fixture_git(dir)
        .args(args)
        .current_dir(cwd)
        .output()
    {
        Ok(output) => output,
        Err(error) => panic!("running git: {error:?}"),
    };
    assert!(
        output.status.success(),
        "`git {args:?}` in {} failed: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one cohesive real-repository scenario"
)]
fn offer_archive_arms_a_dialog_when_safe_then_the_confirmed_seam_refuses_without_calling_the_remover()
 {
    // A7/D10, the actual two-gate sequence (F10-I2): `bury_undo_archive.rs`'s plan-level test
    // proves the *second* read alone refuses; this proves the *first* read really does arm a
    // dialog against a genuinely safe repository, that burying the Card is what triggers it,
    // and that the port is never called once the repository is mutated to become unsafe
    // before the confirmed seam re-probes — against real `git`, not a fact handed in by hand.
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let root = match dir.path().canonicalize() {
        Ok(root) => root,
        Err(error) => panic!("canonicalizing the temp dir: {error:?}"),
    };
    let repo = root.join("repo");
    if let Err(error) = std::fs::create_dir_all(&repo) {
        panic!("creating the repo folder: {error:?}");
    }
    git(&root, &repo, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &root,
        &repo,
        &["config", "--local", "user.name", "agentlemancer tests"],
    );
    git(
        &root,
        &repo,
        &[
            "config",
            "--local",
            "user.email",
            "tests@agentlemancer.invalid",
        ],
    );
    git(
        &root,
        &repo,
        &["config", "--local", "commit.gpgsign", "false"],
    );
    git(
        &root,
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
    );
    let worktree = root.join("wt");
    git(
        &root,
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "fix-1234",
            &worktree.display().to_string(),
        ],
    );

    let id = card_id("s-chambered");
    let store = match Store::open(root.clone()) {
        Ok(store) => store,
        Err(error) => panic!("a fresh temp store must open, got {error:?}"),
    };
    let log = match EventLog::open(store.events_root()) {
        Ok(log) => log,
        Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
    };
    let (repos, worktrees) = crate::test_doubles::fixture_probes(&root);
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let remover_handle = remover.clone();
    let mut shell = Shell {
        tracking: TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([id.clone()]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        }),
        derived: Derived {
            tick: TickId::new(0),
            crypts: Vec::new(),
            cards: vec![Card {
                folder: worktree.clone(),
                // `ADR-0043`, L21: only a Dead Card's Bury offers the removal.
                state: CardState::Dead,
                ..card(&id)
            }],
            hidden_crypts: Vec::new(),
        },
        chamber_of: std::collections::BTreeMap::from([(
            id.clone(),
            agentlemancer_core::domain::ChamberId::new(worktree.clone()),
        )]),
        worktree_remover: Box::new(remover),
        catalogs: read_catalogs(),
        ..Shell::for_test(crate::run::TestParts {
            ports: crate::gather::Ports {
                repos,
                worktrees,
                ..crate::run::TestParts::quiet_ports(&root)
            },
            store,
            log,
            data_dir: root.clone(),
        })
    };

    // Gate 1: the repository is genuinely safe right now (a freshly branched worktree), so
    // burying the last Card in it must arm the archive confirmation.
    shell.act(Intent::Bury { card: id.clone() });

    let confirmation = match shell.ui.overlay() {
        agentlemancer_ui::Overlay::Confirm(confirmation) => confirmation.clone(),
        other => {
            panic!("a safe, now-empty chamber must arm the archive confirmation: got {other:?}")
        }
    };
    let Intent::ArchiveWorktree { folder, .. } = &confirmation.on_confirm else {
        panic!("the armed confirmation must re-submit Intent::ArchiveWorktree");
    };
    assert_eq!(
        *folder, worktree,
        "naming the chamber that was just emptied"
    );

    // Mutate the *same* repository to become unsafe between the offer and the answer —
    // exactly the window D10's own doc says a stale probe would miss.
    git(
        &root,
        &worktree,
        &["checkout", "--quiet", "--detach", "HEAD"],
    );
    git(
        &root,
        &worktree,
        &["commit", "--quiet", "--allow-empty", "-m", "now unsafe"],
    );

    // Gate 2: answering "yes" re-submits the confirmation's own `on_confirm` — `Shell::act`'s
    // `enrich` step must re-probe fresh and refuse, never reaching the remover.
    shell.act(confirmation.on_confirm);

    assert_eq!(
        remover_handle.call_count(),
        0,
        "the confirmed seam's own fresh probe must refuse before the port is ever called"
    );
}

/// F16-I2/A8: a git refusal at the confirmed seam must leave the Card's own `Standing`
/// exactly where the Bury already put it — `Buried`. `execute.rs::worktree_removal_tests`
/// exercises `remove_worktree`'s own two-tier footer/notice split in isolation and cannot see
/// `TrackingState` at all; this drives a real Bury through a real `Shell`, against a real
/// (still-safe) git repository, with `crate::test_doubles::RefusingWorktreeRemover` standing in
/// for git's own dirty-worktree refusal, and reads `shell.tracking` afterwards — the one fact
/// no `execute.rs`-level test could ever observe.
#[test]
fn a_git_refusal_at_the_confirmed_seam_leaves_the_card_buried() {
    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let root = match dir.path().canonicalize() {
        Ok(root) => root,
        Err(error) => panic!("canonicalizing the temp dir: {error:?}"),
    };
    let worktree = linked_worktree(&root);

    let id = card_id("s-chambered-refused");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::RefusingWorktreeRemover),
    );

    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Buried),
        "sanity: the Bury itself must land before the archive offer is even considered"
    );

    let confirmation = match shell.ui.overlay() {
        agentlemancer_ui::Overlay::Confirm(confirmation) => confirmation.clone(),
        other => {
            panic!("a safe, now-empty chamber must arm the archive confirmation: got {other:?}")
        }
    };

    // The repository is left exactly as safe as it was at offer time — only the port itself
    // refuses, exactly like git would for a dirty worktree.
    shell.act(confirmation.on_confirm);

    assert_eq!(
        shell.tracking.standing(&id),
        Some(Standing::Buried),
        "a failed removal must never change what Bury already decided about the Card"
    );
}

fn canonical_temp() -> (TempDir, PathBuf) {
    let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
    let root = dir
        .path()
        .canonicalize()
        .unwrap_or_else(|error| panic!("canonicalizing the temp dir: {error:?}"));
    (dir, root)
}

/// Every Harness's Catalog read: the removal's gate 6c reads absence as proof only then.
fn read_catalogs() -> Vec<(
    agentlemancer_core::domain::HarnessKind,
    agentlemancer_core::ports::HarnessReach,
)> {
    agentlemancer_core::domain::HarnessKind::ALL
        .map(|harness| (harness, agentlemancer_core::ports::HarnessReach::Read))
        .to_vec()
}

/// `ADR-0043`, L21: the offer is a removal — after its Yes reached the write, `u` has nothing
/// older to undo, even when git refused.
#[test]
fn the_offers_removal_clears_the_undo_slot_whatever_its_outcome() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offered");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::RefusingWorktreeRemover),
    );
    shell.act(Intent::Bury { card: id.clone() });
    assert!(shell.undo.is_some(), "the Bury earned its slot");
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("the Bury of the Dead Card offers the removal")
    };
    shell.act(confirmation.on_confirm);
    assert_eq!(shell.undo, None, "a removal leaves nothing older for u");
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(worktree.is_dir(), "git refused; nothing was removed");
}

/// `ADR-0043`: `d`'s Yes removes, Buries the Dead Card in it and clears the slot.
#[test]
fn a_requested_removal_buries_its_dead_card_and_clears_the_undo_slot() {
    use agentlemancer_core::worktree_remove::{BranchChoice, RemoveAnswer};
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-in-it");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.undo = Some(agentlemancer_core::plan::UndoCandidate::Bury {
        card: card_id("s-older"),
        previous: Standing::Raised,
        set_to: Standing::Buried,
    });
    shell.act(Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Dialog(BranchChoice::NotProven {
            branch: agentlemancer_core::git_facts::BranchName::new("fix-5678".to_owned()),
        }),
    });
    assert_eq!(calls.call_count(), 1, "the removal reached the write");
    assert_eq!(shell.undo, None, "a removal leaves nothing older for u");
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(!shell.tracking_unsaved, "the Bury was saved");
    let saved = shell
        .store
        .load()
        .unwrap_or_else(|error| panic!("state.json reads back: {error}"));
    assert!(saved.is_buried(&id));
}

/// `ADR-0043`, L21: a Session with no Card running in the worktree refuses `d` before any
/// dialog, and nothing is written.
#[test]
fn d_on_a_worktree_a_buried_agent_still_runs_in_refuses_before_any_dialog() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-beside");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.uncarded_agents = vec![agentlemancer_core::domain::UncardedAgent {
        id: card_id("s-ghost"),
        folder: worktree.join("src"),
        title: "the ghost agent".to_owned(),
        standing: Some(Standing::Buried),
        reading: agentlemancer_core::domain::UncardedReading::Alive,
    }];
    shell.act(Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    });
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no dialog over a running agent"
    );
    let said = shell
        .ui
        .flash()
        .map(|flash| flash.text.full.clone())
        .unwrap_or_default();
    assert!(said.contains("Slay it first"), "{said}");
    assert!(
        said.contains("the ghost agent") && said.contains("Buried"),
        "{said}"
    );
    assert_eq!(calls.call_count(), 0);
}

/// A probe whose one answer, `working_folder`, is a cell the test moves between the Ask and the Yes.
struct MovingCwd(std::sync::Arc<std::sync::Mutex<PathBuf>>);

impl agentlemancer_core::ports::OpenFileProbe for MovingCwd {
    fn open_files(
        &self,
        pid: agentlemancer_core::ports::Pid,
    ) -> Result<Vec<PathBuf>, agentlemancer_core::ports::OpenFilesError> {
        Err(agentlemancer_core::ports::OpenFilesError::Unreadable {
            pid,
            reason: "not asked".to_owned(),
        })
    }
    fn working_folder(
        &self,
        _pid: agentlemancer_core::ports::Pid,
    ) -> Result<PathBuf, agentlemancer_core::ports::ProcessFactError> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone())
    }
    fn started(
        &self,
        pid: agentlemancer_core::ports::Pid,
    ) -> Result<agentlemancer_core::ports::ProcessStart, agentlemancer_core::ports::ProcessFactError>
    {
        Err(agentlemancer_core::ports::ProcessFactError::Unreadable {
            pid,
            reason: "not asked".to_owned(),
        })
    }
}

/// `ADR-0043`'s 2026-11-16 amendment (S2-A3): a folderless un-Carded Session is placed by its process's working
/// folder, read at the Ask and **again** at the Yes — never cached across the dialog. A pid that moved into the
/// target between them refuses at the Yes with no write.
#[test]
fn s2_a3_a_pid_that_moved_into_the_target_refuses_at_the_yes_with_no_write() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap_or_else(|error| panic!("a folder: {error:?}"));
    let id = card_id("s-dead-beside");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let cwd = std::sync::Arc::new(std::sync::Mutex::new(elsewhere));
    shell.ports.fd_probe = Box::new(MovingCwd(cwd.clone()));
    let ghost = card_id("s-ghost");
    shell.uncarded_agents = vec![agentlemancer_core::domain::UncardedAgent {
        id: ghost.clone(),
        folder: PathBuf::new(),
        title: "the ghost agent".to_owned(),
        standing: Some(Standing::Buried),
        reading: agentlemancer_core::domain::UncardedReading::Alive,
    }];
    shell.working_folder_pids = std::collections::BTreeMap::from([(
        ghost,
        vec![agentlemancer_core::ports::Pid::new(4242)],
    )]);
    shell.act(Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!(
            "a process working elsewhere is no refusal: {}",
            flash_text(&shell)
        )
    };
    *cwd.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = worktree.join("src");
    shell.act(confirmation.on_confirm);
    assert!(
        flash_text(&shell).contains("Slay it first"),
        "the Yes re-read the working folder: {}",
        flash_text(&shell)
    );
    assert_eq!(calls.call_count(), 0, "a refusal at the Yes writes nothing");
}

/// The same through the real Linux probe and two real child processes (a `cat` kept alive on a pipe): the one
/// working in the target refuses `d` as working in it, the one working elsewhere asks for the removal.
#[cfg(target_os = "linux")]
#[test]
fn s2_a3_a_real_process_is_placed_by_its_own_working_folder() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    use std::process::{Command, Stdio};
    if crate::isolated_test::isolated(
        module_path!(),
        "s2_a3_a_real_process_is_placed_by_its_own_working_folder",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let elsewhere = root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap_or_else(|error| panic!("a folder: {error:?}"));
    let spawn = |folder: &std::path::Path| {
        Command::new("cat")
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("spawning cat: {error:?}"))
    };
    let (mut outside, mut inside) = (spawn(&elsewhere), spawn(&worktree));
    let ghost = card_id("s-ghost");
    for (child, working_inside) in [(&outside, false), (&inside, true)] {
        let id = card_id("s-dead-beside");
        let remover = crate::test_doubles::RecordingWorktreeRemover::new();
        let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
        shell.ports.fd_probe = Box::new(agentlemancer_system::open_files::ProcFd::new("/proc"));
        shell.uncarded_agents = vec![agentlemancer_core::domain::UncardedAgent {
            id: ghost.clone(),
            folder: PathBuf::new(),
            title: "the ghost agent".to_owned(),
            standing: Some(Standing::Buried),
            reading: agentlemancer_core::domain::UncardedReading::Alive,
        }];
        shell.working_folder_pids = std::collections::BTreeMap::from([(
            ghost.clone(),
            vec![agentlemancer_core::ports::Pid::new(child.id())],
        )]);
        shell.act(Intent::RemoveWorktree {
            folder: worktree.clone(),
            facts: None,
            answer: RemoveAnswer::Ask,
        });
        let asked = matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_));
        assert_eq!(
            asked,
            !working_inside,
            "working inside: {working_inside}; said: {}",
            flash_text(&shell)
        );
        if working_inside {
            assert!(flash_text(&shell).contains("Slay it first"));
        }
    }
    for child in [&mut outside, &mut inside] {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// `ADR-0005`, bugfix-3 amendment (S1-A1): a removal refusal is also kept in Notices, once,
/// with its compact and full sentences — `d`'s scope refusal acted twice.
#[test]
fn d_scope_refusal_is_kept_as_one_notice_with_its_full_sentence() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-beside");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.config.hints = crate::config::HintMode::Once;
    shell.hints.mark_seen(HintKind::ArchiveRefused);
    shell.uncarded_agents = vec![agentlemancer_core::domain::UncardedAgent {
        id: card_id("s-ghost"),
        folder: worktree.join("src"),
        title: "the ghost agent".to_owned(),
        standing: Some(Standing::Buried),
        reading: agentlemancer_core::domain::UncardedReading::Alive,
    }];
    for _ in 0..2 {
        shell.ui.dismiss_flash();
        shell.act(Intent::RemoveWorktree {
            folder: worktree.clone(),
            facts: None,
            answer: RemoveAnswer::Ask,
        });
        assert!(
            flash_text(&shell).contains("Slay it first"),
            "the kind is seen under once and the words still show: {}",
            flash_text(&shell)
        );
    }
    let [notice] = shell.action_failures.as_slice() else {
        panic!("one notice, kept: {:?}", shell.action_failures);
    };
    assert_eq!(notice.severity, agentlemancer_ui::NoticeSeverity::Failed);
    assert!(notice.detail.contains("Slay it first"), "{}", notice.detail);
    assert_eq!(notice.detail, flash_text(&shell));
}

/// The same for the offer's refused Yes (`ADR-0020`'s offer re-planned through the scope
/// gates): its words show with the kind seen, and one notice keeps the sentence.
#[test]
fn the_offers_refused_yes_shows_its_words_and_is_kept_as_one_notice() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offered-kept");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.config.hints = crate::config::HintMode::Once;
    shell.hints.mark_seen(HintKind::ArchiveRefused);
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("the safe chamber offers the removal")
    };
    shell
        .derived
        .cards
        .push(busy_card_at("s-running-inside", &worktree));
    for _ in 0..2 {
        shell.ui.dismiss_flash();
        shell.act(confirmation.on_confirm.clone());
        assert!(
            !flash_text(&shell).is_empty(),
            "the refusal answers every time"
        );
    }
    assert_eq!(calls.call_count(), 0, "no removal under a running agent");
    let [notice] = shell.action_failures.as_slice() else {
        panic!("one notice, kept: {:?}", shell.action_failures);
    };
    assert_eq!(notice.detail, flash_text(&shell));
}

/// The flash's full text, empty when none.
fn flash_text(shell: &Shell) -> String {
    shell
        .ui
        .flash()
        .map(|flash| flash.text.full.clone())
        .unwrap_or_default()
}

/// A Catalog read result where the first Harness's store is unreadable.
fn unreadable_catalogs() -> Vec<(
    agentlemancer_core::domain::HarnessKind,
    agentlemancer_core::ports::HarnessReach,
)> {
    let mut catalogs = read_catalogs();
    if let Some((_, reach)) = catalogs.first_mut() {
        *reach = agentlemancer_core::ports::HarnessReach::Unreadable {
            path: PathBuf::from("/nonexistent/sessions"),
            expected: "a readable session directory".to_owned(),
            found: "permission denied".to_owned(),
        };
    }
    catalogs
}

/// A Busy Card whose recorded folder is `folder`.
fn busy_card_at(session: &str, folder: &std::path::Path) -> Card {
    Card {
        folder: folder.to_path_buf(),
        state: CardState::Busy,
        ..card(&card_id(session))
    }
}

/// `ADR-0043`, F-1: the offer's Yes runs the scope gates over fresh facts. A worktree
/// that appears beneath the target after the offer opened stops the removal: the remover is
/// never called and the nested work stays.
#[test]
fn the_offers_yes_refuses_when_a_worktree_appeared_beneath_the_target_after_it_opened() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offered-nested");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("the safe chamber offers the removal")
    };
    let nested = worktree.join("inner");
    git(
        &root,
        &root.join("repo"),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "inner",
            &nested.display().to_string(),
        ],
    );
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0, "no removal over nested work");
    assert!(nested.is_dir(), "the nested worktree is untouched");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("inside"),
        "{}",
        flash_text(&shell)
    );
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
}

/// The same Yes, a running agent whose recorded folder is a symlink to the target that
/// appeared after the offer opened: its physical form places it in the worktree.
#[test]
fn the_offers_yes_refuses_when_an_aliased_running_agent_appeared_after_it_opened() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offered-aliased");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("the safe chamber offers the removal")
    };
    let alias = root.join("alias");
    if let Err(error) = std::os::unix::fs::symlink(&worktree, &alias) {
        panic!("the alias: {error}");
    }
    shell
        .derived
        .cards
        .push(busy_card_at("s-running-alias", &alias));
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0, "no removal under a running agent");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("Slay it first"),
        "{}",
        flash_text(&shell)
    );
}

/// The offer is not armed at all when a running agent's physical place is the chamber the
/// Bury just emptied, nor when a Harness's Catalog could not be read.
#[test]
fn no_offer_opens_over_an_aliased_running_agent_or_an_unreadable_catalog() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let alias = root.join("alias");
    if let Err(error) = std::os::unix::fs::symlink(&worktree, &alias) {
        panic!("the alias: {error}");
    }
    let id = card_id("s-bury-aliased");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::StubWorktreeRemover),
    );
    shell
        .derived
        .cards
        .push(busy_card_at("s-running-alias", &alias));
    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no offer over a running agent in the same folder"
    );

    let id = card_id("s-bury-unread");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::StubWorktreeRemover),
    );
    shell.catalogs = unreadable_catalogs();
    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no offer while a Catalog is unread"
    );
}

/// `d` (`RemoveAnswer::Ask`) and its Yes run the same gates over fresh facts: an unreadable
/// Catalog refuses at the Ask, and one that becomes unreadable after the dialog opened
/// refuses at the Yes. Nothing is written either time.
#[test]
fn d_refuses_over_an_unreadable_catalog_at_the_ask_and_at_the_yes() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-d");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let ask = Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    };
    shell.catalogs = unreadable_catalogs();
    shell.act(ask.clone());
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no dialog over an unread Catalog"
    );
    assert!(
        flash_text(&shell).contains("could not read"),
        "{}",
        flash_text(&shell)
    );

    shell.catalogs = read_catalogs();
    shell.act(ask);
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("a readable Catalog and no agent: the dialog opens")
    };
    shell.catalogs = unreadable_catalogs();
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0, "the Yes re-reads the scope");
    assert!(worktree.is_dir());
    assert!(
        !shell.tracking.is_buried(&id),
        "a refused removal Buries nothing"
    );
    let saved = shell
        .store
        .load()
        .unwrap_or_else(|error| panic!("state.json reads back: {error}"));
    assert!(!saved.is_buried(&id));
}

/// A creation runner that does nothing until its gate's sender is dropped.
struct HeldCreation(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl crate::creation::CreationRunner for HeldCreation {
    fn run(&self, _job: &crate::creation::CreationJob) -> crate::creation::CreationReport {
        if let Ok(gate) = self.0.lock() {
            let _ = gate.recv();
        }
        crate::creation::CreationReport::Refused {
            sentence: "held".to_owned(),
        }
    }
}

/// What holds one creation of `name` in flight in `shell`: dropping it lets the creation
/// end, and [`settle_held`] settles it as the loop would.
struct Held {
    gate: std::sync::mpsc::Sender<()>,
    woken: std::sync::mpsc::Receiver<crate::poll::Wake>,
}

fn hold_a_creation(shell: &mut Shell, name: &str) -> Held {
    let (gate, released) = std::sync::mpsc::channel();
    let (wake, woken) = std::sync::mpsc::channel();
    let job = crate::creation::CreationJob {
        crypt: agentlemancer_core::domain::CryptId::new(PathBuf::from("/w/repo")),
        project: PathBuf::from("/w/repo"),
        name: name.to_owned(),
        template: agentlemancer_core::worktree_path::PathTemplate::default_template(),
        hide: crate::hide::HideSet::empty(),
    };
    let runner = std::sync::Arc::new(HeldCreation(std::sync::Mutex::new(released)));
    if let Err(error) = shell.creation.creations.start(job, runner, wake) {
        panic!("the creation thread starts: {error}");
    }
    Held { gate, woken }
}

fn settle_held(shell: &mut Shell, held: Held) {
    drop(held.gate);
    let Ok(crate::poll::Wake::Created(_)) =
        held.woken.recv_timeout(std::time::Duration::from_secs(30))
    else {
        panic!("the held creation ends with a Wake::Created");
    };
    shell.creation.creations.finish();
}

/// `ADR-0044`: while this cockpit's creation runs, `d`'s Ask and Yes refuse naming it
/// and the remover is never called; the gate lifts with the settling, and the dialog opens.
#[test]
fn d_refuses_at_the_ask_and_at_the_yes_while_a_creation_runs_and_not_after() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-creating");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let ask = Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    };
    let held = hold_a_creation(&mut shell, "fix-1");
    shell.act(ask.clone());
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no dialog while a creation runs"
    );
    assert!(
        flash_text(&shell).contains("still creating the worktree fix-1"),
        "{}",
        flash_text(&shell)
    );
    settle_held(&mut shell, held);

    shell.act(ask);
    assert!(
        matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "the creation settled: the dialog opens"
    );
    assert_eq!(calls.call_count(), 0);
}

/// The same gate at `d`'s Yes: a dialog opened before the creation started is refused, and
/// the same Yes removes once the creation settled.
#[test]
fn d_yes_refuses_while_a_creation_runs_and_removes_after_it_settled() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-creating-yes");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the dialog opens")
    };
    let held = hold_a_creation(&mut shell, "fix-2");
    shell.act(confirmation.on_confirm.clone());
    assert_eq!(calls.call_count(), 0, "the Yes refuses while it runs");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree fix-2"),
        "{}",
        flash_text(&shell)
    );
    settle_held(&mut shell, held);
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 1, "settled: the same Yes removes");
}

/// The offer is the second door: a Bury that empties a chamber during a creation offers
/// nothing but is Buried; an offer armed before a creation started is refused at its Yes.
#[test]
fn the_offer_is_neither_armed_nor_accepted_while_a_creation_runs() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offer-creating");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::StubWorktreeRemover),
    );
    let held = hold_a_creation(&mut shell, "fix-1");
    shell.act(Intent::Bury { card: id.clone() });
    assert_eq!(shell.tracking.standing(&id), Some(Standing::Buried));
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no offer while a creation runs"
    );
    settle_held(&mut shell, held);

    let id = card_id("s-offer-armed");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the safe chamber offers the removal")
    };
    let held = hold_a_creation(&mut shell, "fix-2");
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0, "the offer's Yes refuses");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree fix-2"),
        "{}",
        flash_text(&shell)
    );
    settle_held(&mut shell, held);
}

/// `ADR-0057`, D10: a Spell file's cast derives its context at its initiation from the
/// live selection and the gathered world — not from the Spellbook's opening snapshot — and
/// runs no git.
#[test]
fn a_spell_cast_derives_its_context_from_the_live_selection_and_world() {
    use super::creation_tests::{crypt_id, repository};
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-spell-context");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::StubWorktreeRemover),
    );
    shell.derived = repository();
    shell.ui.set_frame_size(92, 40);
    shell
        .ui
        .select(agentlemancer_ui::Selection::Crypt(crypt_id()));
    let first = shell.spell_cast_context();
    assert!(
        matches!(
            first.project.as_ref().map(|project| &project.kind),
            Some(agentlemancer_core::spell::cast::ProjectKind::Repository { main })
                if main == std::path::Path::new("/w/repo")
        ),
        "{:?}",
        first.project
    );
    assert!(first.legacy.selected.is_none(), "a header selects no Card");
    // The world changes after the Spellbook was opened: the next initiation reads it now.
    shell.derived.crypts.clear();
    assert!(
        shell.spell_cast_context().project.is_none(),
        "a selection the world no longer draws is no context"
    );
}

/// A Spell file whose one Step creates the worktree `name` in the fixture repository, cast
/// through the shell's own Spell owner with a creator that waits on a gate (`ADR-0057`).
struct HeldSpell {
    release: std::sync::mpsc::Sender<()>,
    wakes: std::sync::mpsc::Receiver<crate::poll::Wake>,
    _dir: TempDir,
}

fn cast_a_spell_creation(shell: &mut Shell, repo: &std::path::Path, name: &str) -> HeldSpell {
    cast_a_spell_creation_answering(
        shell,
        repo,
        name,
        crate::spell_steps::shell_ports::CreatorAnswer::Clean,
    )
}

fn cast_a_spell_creation_answering(
    shell: &mut Shell,
    repo: &std::path::Path,
    name: &str,
    answer: crate::spell_steps::shell_ports::CreatorAnswer,
) -> HeldSpell {
    let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
    let (release, gate) = std::sync::mpsc::channel();
    let (wake, wakes) = std::sync::mpsc::channel();
    shell.wake = Some(wake);
    shell.spells = crate::spell::SpellRuns::with_files(
        crate::spell_steps::FileEngine::gated_answering_for_test(gate, answer),
    );
    shell.spells_dir = dir.path().to_path_buf();
    let file = dir.path().join("made.toml");
    let body = format!(
        "version = 1\nname = \"Made\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"{name}\"\n",
        repo.display()
    );
    if let Err(error) = std::fs::write(&file, body) {
        panic!("writing the Spell: {error:?}");
    }
    shell.begin_spell_file(&agentlemancer_core::spell::SpellId::new(file));
    HeldSpell {
        release,
        wakes,
        _dir: dir,
    }
}

/// Delivers the Spell's worker answers as the loop would, until `done` holds.
fn pump_spell(shell: &mut Shell, held: &HeldSpell, done: impl Fn(&Shell) -> bool) {
    while !done(shell) {
        let Ok(crate::poll::Wake::Spell(wake)) =
            held.wakes.recv_timeout(std::time::Duration::from_secs(30))
        else {
            panic!("a Spell worker answered in time")
        };
        shell.on_spell_wake(*wake);
    }
}

/// `ADR-0057`: while a Spell's `worktree.add` runs, `d`'s Ask and Yes
/// refuse naming it exactly as for a held `n` creation, and the same Yes removes once the
/// creation has been observed settled.
#[test]
fn d_ask_and_yes_refuse_while_a_spell_creation_runs_and_not_after_it_settled() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    if crate::isolated_test::isolated(
        module_path!(),
        "d_ask_and_yes_refuse_while_a_spell_creation_runs_and_not_after_it_settled",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-spell-creating");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let ask = Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    };
    shell.act(ask.clone());
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the dialog opens")
    };
    let held = cast_a_spell_creation(&mut shell, &root.join("repo"), "spell-made");
    pump_spell(&mut shell, &held, |shell| shell.spells.creating().is_some());
    assert_eq!(shell.creating_name().as_deref(), Some("spell-made"));

    shell.act(confirmation.on_confirm.clone());
    assert_eq!(calls.call_count(), 0, "the Yes refuses while it runs");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree spell-made"),
        "{}",
        flash_text(&shell)
    );
    shell.ui.close_overlay();
    shell.act(ask);
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no dialog while a Spell creation runs"
    );

    // Released, the worker answers; the exclusion lifts only when that answer is settled.
    let _ = held.release.send(());
    assert!(
        shell.creating_name().is_some(),
        "the release alone settles nothing"
    );
    pump_spell(&mut shell, &held, |shell| shell.creating_name().is_none());
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 1, "settled: the same Yes removes");
}

/// The offer is the second door: armed before a Spell's creation started it is refused at its
/// Yes, and a Bury during one offers nothing.
#[test]
fn the_offer_is_refused_while_a_spell_creation_runs() {
    if crate::isolated_test::isolated(
        module_path!(),
        "the_offer_is_refused_while_a_spell_creation_runs",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offer-spell-creating");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the safe chamber offers the removal")
    };
    let held = cast_a_spell_creation(&mut shell, &root.join("repo"), "spell-offer");
    pump_spell(&mut shell, &held, |shell| shell.spells.creating().is_some());
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0, "the offer's Yes refuses");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree spell-offer"),
        "{}",
        flash_text(&shell)
    );
    let _ = held.release.send(());
    pump_spell(&mut shell, &held, |shell| shell.creating_name().is_none());
}

/// A Spell's `worktree.add` that would start under an `n` creation fails before it starts:
/// the gated creator is never reached, so the cast settles without the gate being opened.
#[test]
fn a_spell_creation_does_not_start_under_an_n_creation() {
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-spell-under-n");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(crate::test_doubles::StubWorktreeRemover),
    );
    let n_creation = hold_a_creation(&mut shell, "fix-1");
    let held = cast_a_spell_creation(&mut shell, &root.join("repo"), "spell-blocked");
    pump_spell(&mut shell, &held, |shell| !shell.spells.active_for_test());
    assert_eq!(
        shell.spells.creating(),
        None,
        "the Spell's creation never started"
    );
    assert_eq!(shell.creating_name().as_deref(), Some("fix-1"));
    settle_held(&mut shell, n_creation);
}

/// Requests a first gather, runs `act` while it is in flight and asserts that the action
/// generation advanced exactly once, that the old envelope then completes `Stale` and that one
/// replacement carries the new generation.
fn assert_gather_goes_stale_once(shell: &mut Shell, act: impl FnOnce(&mut Shell, u64)) {
    use agentlemancer_core::tick_schedule::{GatherCause, GatherCompletion, GatherEnvelope};
    let generation = |shell: &Shell| {
        shell
            .runtime
            .as_ref()
            .map_or(0, |runtime| runtime.schedule.generation().as_u64())
    };
    let Some(in_flight) = shell
        .runtime
        .as_mut()
        .and_then(|runtime| runtime.schedule.request(GatherCause::Startup))
    else {
        panic!("the first gather is requested")
    };
    let before = generation(shell);
    act(shell, before);
    assert_eq!(generation(shell), before + 1, "advanced exactly once");
    let completion = shell.runtime.as_mut().map(|runtime| {
        runtime.schedule.complete(GatherEnvelope {
            request: in_flight,
            snapshot: (),
        })
    });
    match completion {
        Some(GatherCompletion::DroppedStale { replacement, .. }) => {
            assert_eq!(replacement.generation().as_u64(), before + 1);
        }
        other => panic!("the held gather's envelope is stale: {other:?}"),
    }
}

/// With a gather in flight, a Spell creation's write — whether it was
/// created, failed, was stopped or its thread was lost — advances the action generation once,
/// before its outcome is recorded; the old envelope then completes `Stale` and one
/// replacement stamped with the new generation is requested. A pane spawn does the same
/// through `PaneSpawned`; a refusal advances nothing.
#[test]
fn a_spell_write_makes_the_gather_in_flight_stale_once_and_a_refusal_does_not() {
    use crate::spell_steps::shell_ports::CreatorAnswer;
    if crate::isolated_test::isolated(
        module_path!(),
        "a_spell_write_makes_the_gather_in_flight_stale_once_and_a_refusal_does_not",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let _worktree = linked_worktree(&root);
    let repo = root.join("repo");
    for (answer, name) in [
        (CreatorAnswer::Clean, "stale-created"),
        (CreatorAnswer::Failed, "stale-failed"),
        (CreatorAnswer::Stopped, "stale-stopped"),
        (CreatorAnswer::Lost, "stale-lost"),
    ] {
        let data = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let (mut shell, _mux) = super::go_to_worktree_tests::shell(&data);
        assert_gather_goes_stale_once(&mut shell, |shell, before| {
            let held = cast_a_spell_creation_answering(shell, &repo, name, answer);
            pump_spell(shell, &held, |shell| shell.spells.creating().is_some());
            let now = shell
                .runtime
                .as_ref()
                .map_or(0, |runtime| runtime.schedule.generation().as_u64());
            assert_eq!(now, before, "{answer:?}: nothing was written yet");
            let _ = held.release.send(());
            pump_spell(shell, &held, |shell| !shell.spells.active_for_test());
        });
    }

    // A pane spawn's write is accounted through the same door.
    let data = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
    let (mut shell, _mux) = super::go_to_worktree_tests::shell(&data);
    assert_gather_goes_stale_once(&mut shell, |shell, _| {
        super::spell_shell::apply_effect(
            &mut shell.runtime,
            &crate::spell_steps::ShellEffect::PaneSpawned,
        );
    });

    // A pre-effect refusal (the project folder cannot be read) writes nothing.
    let data = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
    let (mut shell, _mux) = super::go_to_worktree_tests::shell(&data);
    let generation = |shell: &Shell| {
        shell
            .runtime
            .as_ref()
            .map_or(0, |runtime| runtime.schedule.generation().as_u64())
    };
    let settled = generation(&shell);
    let held = cast_a_spell_creation(&mut shell, &root.join("missing"), "refused");
    pump_spell(&mut shell, &held, |shell| !shell.spells.active_for_test());
    assert_eq!(generation(&shell), settled, "a refusal advances nothing");
}

/// After `esc`: a creation asked to stop is still running until its answer is
/// observed, so `d`'s Yes, its Ask and the offer stay closed through the stop and open only at
/// the observed settlement.
#[test]
fn esc_on_a_running_spell_creation_keeps_the_destructive_gates_closed_until_it_settles() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    if crate::isolated_test::isolated(
        module_path!(),
        "esc_on_a_running_spell_creation_keeps_the_destructive_gates_closed_until_it_settles",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-spell-esc");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let ask = Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    };
    shell.act(ask.clone());
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the dialog opens")
    };
    let held = cast_a_spell_creation(&mut shell, &root.join("repo"), "spell-esc");
    pump_spell(&mut shell, &held, |shell| shell.spells.creating().is_some());

    shell.spells.cancel();
    assert_eq!(
        shell.creating_name().as_deref(),
        Some("spell-esc"),
        "asked to stop is not settled"
    );
    shell.act(confirmation.on_confirm.clone());
    assert_eq!(calls.call_count(), 0, "the Yes refuses after esc");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree spell-esc"),
        "{}",
        flash_text(&shell)
    );
    shell.ui.close_overlay();
    shell.act(ask);
    assert!(
        !matches!(shell.ui.overlay(), agentlemancer_ui::Overlay::Confirm(_)),
        "no dialog after esc while the creation is unsettled"
    );

    let _ = held.release.send(());
    pump_spell(&mut shell, &held, |shell| shell.creating_name().is_none());
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 1, "settled: the same Yes removes");
}

/// ADR-0020's offer, armed before a Spell's creation started, stays refused after `esc` asked
/// the creation to stop — a stop requested is not a settlement — and is accepted once the
/// creation's answer is observed.
#[test]
fn the_offer_stays_closed_after_esc_on_a_spell_creation_until_it_settles() {
    if crate::isolated_test::isolated(
        module_path!(),
        "the_offer_stays_closed_after_esc_on_a_spell_creation_until_it_settles",
    )
    .is_none()
    {
        return;
    }
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-offer-spell-esc");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    shell.act(Intent::Bury { card: id.clone() });
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("no creation: the safe chamber offers the removal")
    };
    let held = cast_a_spell_creation(&mut shell, &root.join("repo"), "spell-offer-esc");
    pump_spell(&mut shell, &held, |shell| shell.spells.creating().is_some());

    shell.spells.cancel();
    assert_eq!(
        shell.creating_name().as_deref(),
        Some("spell-offer-esc"),
        "asked to stop is not settled"
    );
    shell.act(confirmation.on_confirm.clone());
    assert_eq!(calls.call_count(), 0, "the offer's Yes refuses after esc");
    assert!(worktree.is_dir());
    assert!(
        flash_text(&shell).contains("still creating the worktree spell-offer-esc"),
        "{}",
        flash_text(&shell)
    );

    let _ = held.release.send(());
    pump_spell(&mut shell, &held, |shell| shell.creating_name().is_none());
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 1, "settled: the same Yes removes");
}

/// `d`'s Yes against a running aliased agent that appeared after the dialog opened, and a
/// worktree that appeared beneath the target: the same refusals as the offer's.
#[test]
fn d_yes_refuses_when_nested_work_or_an_aliased_agent_appeared_after_the_dialog_opened() {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-dead-d-yes");
    let remover = crate::test_doubles::RecordingWorktreeRemover::new();
    let calls = remover.clone();
    let mut shell = chambered_shell(&root, &worktree, &id, Box::new(remover));
    let ask = Intent::RemoveWorktree {
        folder: worktree.clone(),
        facts: None,
        answer: RemoveAnswer::Ask,
    };
    shell.act(ask.clone());
    let agentlemancer_ui::Overlay::Confirm(confirmation) = shell.ui.overlay().clone() else {
        panic!("the dialog opens")
    };
    let alias = root.join("alias");
    if let Err(error) = std::os::unix::fs::symlink(&worktree, &alias) {
        panic!("the alias: {error}");
    }
    shell
        .derived
        .cards
        .push(busy_card_at("s-running-alias", &alias));
    shell.act(confirmation.on_confirm.clone());
    assert_eq!(calls.call_count(), 0);
    assert!(
        flash_text(&shell).contains("Slay it first"),
        "{}",
        flash_text(&shell)
    );

    shell.derived.cards.pop();
    let nested = worktree.join("inner");
    git(
        &root,
        &root.join("repo"),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "inner",
            &nested.display().to_string(),
        ],
    );
    shell.act(confirmation.on_confirm);
    assert_eq!(calls.call_count(), 0);
    assert!(nested.is_dir(), "the nested worktree is untouched");
    assert!(!shell.tracking.is_buried(&id));
}

/// `ADR-0043`: memory adopts a requested removal's Bury whenever its save was
/// attempted, and is marked ahead of disk only when the read-back showed `state.json` behind.
#[test]
fn a_removals_bury_is_adopted_and_marked_unsaved_only_when_state_json_is_behind() {
    use crate::removal::{Branch, Bury, OnDisk, RemovalReport, Worktree};
    use agentlemancer_core::worktree_remove::{BranchStep, WorktreeRemoval};
    let (_dir, root) = canonical_temp();
    let worktree = linked_worktree(&root);
    let id = card_id("s-adopted");
    let mut buried = TrackingState::default();
    buried = TrackingState::from_parts(TrackingStateParts {
        buried: BTreeSet::from([id.clone()]),
        ..parts(&buried)
    });
    let target =
        agentlemancer_core::domain::WorktreeTarget::for_test(root.join("repo"), worktree.clone())
            .unwrap_or_else(|| panic!("distinct paths mint"));
    let commands = vec![agentlemancer_core::plan::Command::RemoveRequestedWorktree {
        removal: Box::new(WorktreeRemoval::for_test(
            target,
            BranchStep::NoBranch,
            Some(buried.clone()),
            vec![(id.clone(), String::new())],
        )),
    }];
    for (bury, adopted, unsaved) in [
        (Bury::Saved, true, false),
        (
            Bury::AfterError {
                error: "sync".to_owned(),
                on_disk: OnDisk::All,
            },
            true,
            false,
        ),
        (
            Bury::AfterError {
                error: "denied".to_owned(),
                on_disk: OnDisk::NoneOf,
            },
            true,
            true,
        ),
        (
            Bury::AfterError {
                error: "denied".to_owned(),
                on_disk: OnDisk::Some { k: 1 },
            },
            true,
            true,
        ),
        (
            Bury::AfterError {
                error: "denied".to_owned(),
                on_disk: OnDisk::Unknown {
                    found: "unreadable".to_owned(),
                },
            },
            true,
            true,
        ),
        (Bury::NotReached, false, false),
    ] {
        let mut shell = chambered_shell(
            &root,
            &worktree,
            &id,
            Box::new(crate::test_doubles::StubWorktreeRemover),
        );
        let report = RemovalReport {
            name: "wt".to_owned(),
            path: worktree.clone(),
            buried: vec![(id.clone(), String::new())],
            worktree: Worktree::Removed,
            bury: bury.clone(),
            branch: Branch::None,
        };
        shell.adopt_removal(&commands, Some(&report));
        assert_eq!(shell.tracking.is_buried(&id), adopted, "{bury:?}");
        assert_eq!(shell.tracking_unsaved, unsaved, "{bury:?}");
    }
}

fn parts(tracking: &TrackingState) -> TrackingStateParts {
    TrackingStateParts {
        tracked: tracking.tracked(),
        buried: tracking.buried(),
        adopted: BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    }
}

/// A fresh repository under `root` with one commit and the linked worktree `root/wt` on
/// branch `fix-5678`; answers that worktree's path.
fn linked_worktree(root: &std::path::Path) -> PathBuf {
    let repo = root.join("repo");
    if let Err(error) = std::fs::create_dir_all(&repo) {
        panic!("creating the repo folder: {error:?}");
    }
    git(root, &repo, &["init", "--quiet", "--initial-branch=main"]);
    git(
        root,
        &repo,
        &["config", "--local", "user.name", "agentlemancer tests"],
    );
    git(
        root,
        &repo,
        &[
            "config",
            "--local",
            "user.email",
            "tests@agentlemancer.invalid",
        ],
    );
    git(
        root,
        &repo,
        &["config", "--local", "commit.gpgsign", "false"],
    );
    git(
        root,
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
    );
    let worktree = root.join("wt");
    git(
        root,
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "fix-5678",
            &worktree.display().to_string(),
        ],
    );
    worktree
}

/// A shell over `root` with one tracked Card `id` whose folder is the linked `worktree`, its
/// chamber known, removals going to `remover`, and git questions answered through the
/// fixture's own roots ([`crate::test_doubles::fixture_probes`]).
fn chambered_shell(
    root: &std::path::Path,
    worktree: &std::path::Path,
    id: &CardId,
    remover: Box<dyn agentlemancer_core::ports::WorktreeRemover>,
) -> Shell {
    let store = match Store::open(root.to_path_buf()) {
        Ok(store) => store,
        Err(error) => panic!("a fresh temp store must open, got {error:?}"),
    };
    let log = match EventLog::open(store.events_root()) {
        Ok(log) => log,
        Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
    };
    let (repos, worktrees) = crate::test_doubles::fixture_probes(root);
    Shell {
        tracking: TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([id.clone()]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        }),
        derived: Derived {
            tick: TickId::new(0),
            crypts: Vec::new(),
            cards: vec![Card {
                folder: worktree.to_path_buf(),
                // `ADR-0043`, L21: only a Dead Card's Bury offers the removal.
                state: CardState::Dead,
                ..card(id)
            }],
            hidden_crypts: Vec::new(),
        },
        chamber_of: std::collections::BTreeMap::from([(
            id.clone(),
            agentlemancer_core::domain::ChamberId::new(worktree.to_path_buf()),
        )]),
        worktree_remover: remover,
        catalogs: read_catalogs(),
        ..Shell::for_test(crate::run::TestParts {
            ports: crate::gather::Ports {
                repos,
                worktrees,
                ..crate::run::TestParts::quiet_ports(root)
            },
            store,
            log,
            data_dir: root.to_path_buf(),
        })
    }
}

/// A removal that changes the repository — here, the worktree's branch is renamed, as a
/// partially effective git command may leave it — and still fails with git's own refusal.
struct ChangingThenRefusingRemover {
    home: PathBuf,
}

impl agentlemancer_core::ports::WorktreeRemover for ChangingThenRefusingRemover {
    fn remove(
        &self,
        target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        git(
            &self.home,
            target.toplevel(),
            &["branch", "--move", "fix-5678", "renamed-mid-removal"],
        );
        agentlemancer_core::ports::WorktreeRemover::remove(
            &crate::test_doubles::RefusingWorktreeRemover,
            target,
        )
    }

    fn read_loss(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> agentlemancer_core::worktree_remove::LossReading {
        agentlemancer_core::worktree_remove::LossReading::Unread {
            found: "this double reads nothing".to_owned(),
        }
    }

    fn force_remove(
        &self,
        _force: &agentlemancer_core::worktree_remove::ConfirmedForce,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        unimplemented!("no test using this double exercises a forced removal")
    }
}

/// `ADR-0024`: a failed removal is still an attempted git write, so the shell
/// clears the whole repository cache before the failure is reported — and the next lookup,
/// inside the cache's TTL, answers the repository as it is now, not as it was cached.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one real-repository scenario with its control"
)]
fn a_failed_removal_that_changed_the_repository_is_never_answered_from_the_cache() {
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    use agentlemancer_system::repo_cache::RepoCache;

    let dir = match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    };
    let root = match dir.path().canonicalize() {
        Ok(root) => root,
        Err(error) => panic!("canonicalizing the temp dir: {error:?}"),
    };
    let worktree = linked_worktree(&root);
    let fixture = crate::test_doubles::fixture_git(&root);
    let probe = RepoProbe::with_env(
        fixture
            .get_envs()
            .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
            .collect(),
    );

    // The cache the shell's runtime clears, and a control cache nothing clears; both learn
    // the worktree on `fix-5678` at elapsed 0.
    let mut cache = RepoCache::new(probe.clone());
    let mut uncleared = RepoCache::new(probe.clone());
    let seeded = cache
        .resolve(&worktree, ElapsedMillis::new(0))
        .ok()
        .flatten();
    assert!(
        format!("{seeded:?}").contains("fix-5678"),
        "seeded with the branch as it was: {seeded:?}"
    );
    assert_eq!(
        uncleared
            .resolve(&worktree, ElapsedMillis::new(0))
            .ok()
            .flatten(),
        seeded
    );

    let id = card_id("s-removal-cache");
    let mut shell = chambered_shell(
        &root,
        &worktree,
        &id,
        Box::new(ChangingThenRefusingRemover { home: root.clone() }),
    );
    let gather_ports = crate::gather::Ports {
        mux: Box::new(FakeMux::new()),
        processes: Box::new(FakeProcessTable::new()),
        adapters: Vec::new(),
        repos: RepoProbe::at(PathBuf::from("/nonexistent-git-binary-agentlemancer-test")),
        fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
            "/nonexistent",
        )),
        omp_agent_dir: None,
        worktrees: crate::test_doubles::fixture_probes(&root).1,
        worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
    };
    let (gatherer, _gatherers_own) = crate::gather::ProductionGatherer::new(gather_ports);
    let (wake, _wakes) = std::sync::mpsc::channel();
    let observations = root.join("observations.jsonl");
    shell.runtime = Some(super::TickRuntime {
        worker: super::GatherWorker::spawn(Box::new(gatherer), wake),
        repo_cache_invalidator: cache.invalidator(),
        schedule: agentlemancer_core::tick_schedule::TickSchedule::new(),
        elapsed: super::ElapsedSource::Controlled(PathBuf::from("/missing-elapsed")),
        trace: None,
        pending_keys: Vec::new(),
        observer: Some(super::e2e_probe::Probe::writing_to(observations.clone())),
        cockpit: super::Cockpit::default(),
    });

    shell.act(Intent::Bury { card: id.clone() });
    let confirmation = match shell.ui.overlay() {
        agentlemancer_ui::Overlay::Confirm(confirmation) => confirmation.clone(),
        other => {
            panic!("a safe, now-empty chamber must arm the archive confirmation: got {other:?}")
        }
    };
    shell.act(confirmation.on_confirm);

    // The failed attempt changed the repository; inside the TTL, an uncleared cache would
    // still answer the old branch (the control) — the shell's cache asks git again.
    let now = probe.resolve(&worktree).ok().flatten();
    assert!(
        format!("{now:?}").contains("renamed-mid-removal"),
        "the repository changed: {now:?}"
    );
    assert_eq!(
        uncleared
            .resolve(&worktree, ElapsedMillis::new(1))
            .ok()
            .flatten(),
        seeded,
        "the control: nothing cleared, the stale answer is still served"
    );
    assert_eq!(
        cache
            .resolve(&worktree, ElapsedMillis::new(1))
            .ok()
            .flatten(),
        now,
        "after a failed removal the next lookup observes the repository as it is now"
    );

    // The whole cache was cleared for this attempt before its failure was reported.
    let removal: Vec<String> = std::fs::read_to_string(&observations)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains("\"repo_cache_invalidated\"") || line.contains("removal"))
        .map(str::to_owned)
        .collect();
    assert_eq!(
        removal,
        [
            r#"{"attempt":0,"observation":"repo_cache_invalidated"}"#,
            r#"{"attempt":0,"observation":"removal_reported","outcome":"failed"}"#,
        ],
        "invalidated, then reported failed"
    );
}
