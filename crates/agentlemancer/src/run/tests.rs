//! The run loop's unit tests.
use super::{
    Card, InputEvent, action_label, drain_wakes, finder_just_opened, hook_event, is_finder,
    pane_occupants, validate_portal,
};
use crate::execute::disqualification;
use crate::poll::Wake;
use crate::sidecar::{Portal, PortalWitness};
use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, PaneId, Placement, SessionId, Timestamp,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEventKind, HookHarness, TransitionKind,
};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::Intent;
use agentlemancer_core::ports::{PaneObservation, ProcessObservation, TtyName};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach};
use agentlemancer_core::tick_schedule::{
    ActionGeneration, GatherCause, GatherEnvelope, TickSchedule,
};
use agentlemancer_event_log::{DeliveredEvent, HookEventV1};
use agentlemancer_ui::{Overlay, PaneOccupant};
use std::path::PathBuf;

#[test]
fn gather_wake_is_whole_and_every_existing_wake_keeps_its_fold() {
    use agentlemancer_ui::{
        KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, PaneFocus,
    };
    use std::sync::mpsc;

    let mut schedule = TickSchedule::new();
    let Some(request) = schedule.request(GatherCause::Startup) else {
        panic!("startup must request one gather");
    };
    assert_eq!(request.generation(), ActionGeneration::ZERO);
    let snapshot = TickSnapshot {
        tick: agentlemancer_core::domain::TickId::new(1),
        now: Timestamp::new(1),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
        programs: Vec::new(),
        repos: Vec::new(),
        spawns: Vec::new(),
        home: None,
        lineage: agentlemancer_core::lineage::LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    };
    let envelope = GatherEnvelope {
        request,
        snapshot: crate::gather::Gathered {
            snapshot,
            finder: None,
            draw_limit: None,
            costs: agentlemancer_core::tick_schedule::ProbeCosts::default(),
            list_clients_ms: 0, // criterion 26's trace naming: the neutral value
            screen_cursor: None,
            worktree_costs: crate::gather::WorktreeCosts::default(),
        },
    };
    let key = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
    let mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    let (wake, woken) = mpsc::channel();
    for queued in [
        Wake::Tick,
        Wake::Tick,
        Wake::Events,
        Wake::State,
        Wake::Key(key),
        Wake::Mouse(mouse),
        Wake::Focus(PaneFocus::Unfocused),
        Wake::InputFailed("input".to_owned()),
        Wake::InputEnded("ended".to_owned()),
        Wake::WatchFailed("watch".to_owned()),
        Wake::Shake,
    ] {
        if let Err(error) = wake.send(queued) {
            panic!("fixture channel must remain open: {error:?}");
        }
    }
    let drained = drain_wakes(Wake::Gathered(Box::new(envelope.clone())), &woken);
    assert_eq!(drained.gathered, Some(envelope));
    assert!(drained.derive);
    assert!(drained.reload);
    assert_eq!(drained.gather_cause, Some(GatherCause::FilesChanged));
    assert_eq!(drained.tick_wakes, 2);
    assert_eq!(
        drained.input,
        vec![InputEvent::Key(key), InputEvent::Mouse(mouse)]
    );
    assert_eq!(drained.focus, Some(PaneFocus::Unfocused));
    assert_eq!(drained.notices.len(), 3);
    assert_eq!(drained.shakes, 1);
}

fn delivered(line: u64, harness: &str, kind: &str) -> DeliveredEvent {
    DeliveredEvent {
        // Generation 0: the shape of a Session whose event file has never rotated, which is
        // every Session until one exceeds the cap (ADR-0006).
        generation: 0,
        line,
        // In no spawn run: a Claude Code line, and the shape of every line before ADR-0039.
        run: agentlemancer_event_log::SpawnRunPlace::alone(line),
        event: HookEventV1 {
            v: HookEventV1::VERSION,
            program: harness.to_owned(),
            session: SessionId::new("s1".to_owned()),
            kind: kind.to_owned(),
            cwd: PathBuf::from("/home/u/proj"),
            pane: Some(PaneId::new(7)),
            at: Timestamp::new(1_700_000_000_000),
            note: None,
            tool: None,
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        },
    }
}

#[test]
fn a_lines_note_travels_into_the_fold_unparsed() {
    // The seam carries the value; interpreting it belongs to `NotificationNote`, so a
    // spelling this agentlemancer does not know must arrive intact rather than as an absence.
    let mut line = delivered(1, "claude-code", "Notification");
    line.event.note = Some("something new".to_owned());

    assert_eq!(hook_event(&line).note.as_deref(), Some("something new"));
    assert_eq!(
        hook_event(&delivered(1, "claude-code", "Notification")).note,
        None,
        "and a line without one carries no note, never an invented default"
    );
}

#[test]
fn a_log_line_becomes_the_folds_own_event_with_its_line_as_the_delivery_index() {
    // The backfill mapping: at-least-once delivery is only safe because the position comes
    // from the line number, so a re-read hands the fold the same position for the same line.
    let event = hook_event(&delivered(42, "claude-code", "Stop"));

    assert_eq!(event.harness, HookHarness::Known(HarnessKind::ClaudeCode));
    assert_eq!(event.kind, HookEventKind::Stop);
    assert_eq!(event.position, DeliveryIndex::new(42));
    assert_eq!(event.cwd, PathBuf::from("/home/u/proj"));
    assert_eq!(event.pane, Some(PaneId::new(7)));
}

#[test]
fn an_unknown_program_or_kind_is_kept_verbatim_rather_than_coerced() {
    let event = hook_event(&delivered(1, "claude-next", "SomethingNew"));

    assert_eq!(
        event.harness,
        HookHarness::Unrecognized {
            raw: "claude-next".to_owned()
        },
        "a program a newer agentlemancer supports must never be filed under a supported one"
    );
    assert_eq!(
        event.kind,
        HookEventKind::Unrecognized {
            raw: "SomethingNew".to_owned()
        }
    );
}

#[test]
fn backfilling_a_whole_log_reconstructs_the_present_from_disk() {
    // persistence.feature: hooks fire while agentlemancer is not running, and a fresh process
    // must fold them rather than start blank.
    let mut folded = FoldedEvents::new();
    folded.absorb_all(
        [
            delivered(1, "claude-code", "SessionStart"),
            delivered(2, "claude-code", "UserPromptSubmit"),
            delivered(3, "claude-code", "Stop"),
        ]
        .iter()
        .map(hook_event),
    );

    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s1".to_owned()),
    };
    match folded.session(&card) {
        Some(session) => {
            assert_eq!(
                session.last_transition().map(|t| t.kind),
                Some(TransitionKind::Finished),
                "the last line read is the Session's last transition"
            );
            assert_eq!(session.cwd(), PathBuf::from("/home/u/proj"));
        }
        None => panic!("the backfilled Session must be in the fold"),
    }
}

#[test]
fn a_replayed_backfill_folds_to_the_same_value() {
    // At-least-once delivery: a re-read after a stale cursor must be invisible.
    let lines = [
        delivered(1, "claude-code", "SessionStart"),
        delivered(2, "claude-code", "Stop"),
    ];
    let mut once = FoldedEvents::new();
    once.absorb_all(lines.iter().map(hook_event));
    let mut twice = FoldedEvents::new();
    twice.absorb_all(lines.iter().map(hook_event));
    twice.absorb_all(lines.iter().rev().map(hook_event));

    assert_eq!(once, twice);
}

#[test]
fn every_intent_is_named_in_the_users_own_vocabulary() {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s".to_owned()),
    };
    let cases = [
        (
            Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from("/w"),
                placement: Placement::SplitRight,
            },
            "Summon",
        ),
        (
            Intent::Resurrect {
                card: card.clone(),
                placement: Placement::SplitRight,
                confirmed: false,
            },
            "Resurrect",
        ),
        (Intent::Jump { card: card.clone() }, "Jump"),
        (Intent::Bury { card: card.clone() }, "Bury"),
        (Intent::Undo { candidate: None }, "Undo"),
        (
            Intent::ArchiveWorktree {
                folder: PathBuf::from("/w/proj-fix"),
                detached_head: None,
                toplevel: None,
            },
            "Delete",
        ),
        (
            Intent::Raise {
                session: card.clone(),
            },
            "Raise",
        ),
        (
            Intent::Rename {
                card,
                alias: "a".to_owned(),
            },
            "Rename",
        ),
        (
            Intent::SetFold {
                fold: agentlemancer_core::domain::Fold::Crypt(CryptId::new(PathBuf::from("/w"))),
                folded: true,
            },
            "Collapse",
        ),
        (
            Intent::SetFold {
                fold: agentlemancer_core::domain::Fold::Crypt(CryptId::new(PathBuf::from("/w"))),
                folded: false,
            },
            "Expand",
        ),
    ];

    for (intent, expected) in cases {
        assert_eq!(
            action_label(&intent, Words::Necromancer),
            expected,
            "{intent:?}"
        );
    }
}

/// One representative `Intent` per variant, with its expected `action_label` in each
/// vocabulary — [`action_label_is_exhaustive_over_intent_and_translates_in_both_vocabularies`]'s
/// own fixture, pulled out to keep that test under `clippy::too_many_lines`.
fn action_label_cases() -> Vec<(Intent, &'static str, &'static str)> {
    let crypt = CryptId::new(PathBuf::from("/w"));
    let mut cases = Vec::from(card_action_label_cases());
    cases.extend([
        (
            Intent::AddCrypt {
                crypt: crypt.clone(),
            },
            "Add",
            "Add",
        ),
        (
            Intent::HideCrypt {
                crypt: crypt.clone(),
            },
            "Hide",
            "Hide",
        ),
        (Intent::UnhideCrypt { crypt }, "Unhide", "Unhide"),
        (Intent::Zoom, "Zoom", "Zoom"),
    ]);
    cases
}

/// The thirteen Card, worktree and Crypt-collapse cases of [`action_label_cases`].
fn card_action_label_cases() -> [(Intent, &'static str, &'static str); 13] {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s".to_owned()),
    };
    [
        (
            Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from("/w"),
                placement: Placement::SplitRight,
            },
            "Summon",
            "Start",
        ),
        (
            Intent::Resurrect {
                card: card.clone(),
                placement: Placement::SplitRight,
                confirmed: false,
            },
            "Resurrect",
            "Resume",
        ),
        (Intent::Jump { card: card.clone() }, "Jump", "Go to"),
        (
            Intent::Call {
                card: card.clone(),
                placement: Placement::SplitRight,
            },
            "Call",
            "Bring here",
        ),
        (
            Intent::Slay {
                card: card.clone(),
                confirmed: false,
            },
            "Slay",
            "Quit",
        ),
        (Intent::Bury { card: card.clone() }, "Bury", "Hide"),
        (Intent::Undo { candidate: None }, "Undo", "Undo"),
        (
            Intent::ArchiveWorktree {
                folder: PathBuf::from("/w/proj-fix"),
                detached_head: None,
                toplevel: None,
            },
            "Delete",
            "Delete",
        ),
        (
            Intent::RemoveWorktree {
                folder: PathBuf::from("/w/proj-fix"),
                facts: None,
                answer: agentlemancer_core::worktree_remove::RemoveAnswer::Ask,
            },
            "Delete",
            "Delete",
        ),
        (
            Intent::Raise {
                session: card.clone(),
            },
            "Raise",
            "Show",
        ),
        (
            Intent::Rename {
                card: card.clone(),
                alias: "a".to_owned(),
            },
            "Rename",
            "Rename",
        ),
        (
            Intent::SetFold {
                fold: agentlemancer_core::domain::Fold::Crypt(CryptId::new(PathBuf::from("/w"))),
                folded: true,
            },
            "Collapse",
            "Collapse",
        ),
        (
            Intent::SetFold {
                fold: agentlemancer_core::domain::Fold::Lineage(card),
                folded: false,
            },
            "Expand",
            "Expand",
        ),
    ]
}

#[test]
fn action_label_is_exhaustive_over_intent_and_translates_in_both_vocabularies() {
    // Wave B (`ADR-0015`): one representative `Intent` per variant, matched exhaustively (no
    // `_` arm) so a variant added later fails to compile here — the same discipline
    // `every_intent_is_named_in_the_users_own_vocabulary` holds itself to for the
    // necromancer column alone, extended to both.
    let cases = action_label_cases();
    for (intent, necromancer, plain) in &cases {
        match intent {
            Intent::Summon { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Resurrect { .. }
            | Intent::Jump { .. }
            | Intent::Call { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom => {}
        }
        assert_eq!(
            action_label(intent, Words::Necromancer),
            *necromancer,
            "{intent:?}"
        );
        assert_eq!(action_label(intent, Words::Plain), *plain, "{intent:?}");
    }
}

#[test]
fn only_the_finder_costs_a_catalog_refresh() {
    assert!(is_finder(&Overlay::Finder {
        query: String::new(),
        selected: None,
        scope: None,
    }));
    for overlay in [Overlay::None, Overlay::Notices] {
        assert!(!is_finder(&overlay), "{overlay:?}");
    }
}

/// An open Finder, for the truth table below.
fn finder() -> Overlay {
    Overlay::Finder {
        query: String::new(),
        selected: None,
        scope: None,
    }
}

#[test]
fn the_catalog_is_refreshed_on_the_opening_transition_and_on_no_other() {
    // The rule both input paths obey through one method (`Shell::settle_finder`), pinned as a
    // truth table because the wave-23 QA findings were both "one path applied this and the
    // other did not". Refresh-and-anchor happens **once per open**: not while the user types
    // inside an open Finder (a full re-read of every harness's store per keystroke, and a
    // selection re-anchored out from under the one they are moving), and not when some other
    // overlay opens.
    assert!(
        finder_just_opened(false, &finder()),
        "closed → open is the transition, whichever gesture caused it"
    );
    assert!(
        !finder_just_opened(true, &finder()),
        "already open: a keystroke inside the Finder refreshes nothing"
    );
    assert!(
        !finder_just_opened(true, &Overlay::None),
        "open → closed refreshes nothing either"
    );
    for other in [Overlay::None, Overlay::Notices, Overlay::Help] {
        assert!(
            !finder_just_opened(false, &other),
            "{other:?} is not the Finder"
        );
    }
}

mod input_ordering {
    //! FIX 1 regression: `drain_wakes` must hand `Shell::serve` key and mouse events in the
    //! order they arrived, never split into "every key, then every click" — a click
    //! followed by a keystroke in the same batch must act on the Card the click just
    //! selected, not on whatever was selected before the batch arrived.

    use super::super::{InputEvent, Wake, drain_wakes};
    use agentlemancer_core::domain::{
        Card, CardId, CardState, Crypt, CryptId, HarnessKind, Placement, SessionId, StateReason,
        TickId, TrackingState, TrackingStateParts,
    };
    use agentlemancer_core::plan::Intent;
    use agentlemancer_core::reconcile::Derived;
    use agentlemancer_ui::{
        CatalogView, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton, MouseEvent,
        MouseEventKind, Notices, Selection, UiState, UiView, handle_key, handle_mouse,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;
    use std::sync::mpsc;

    fn card(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    /// One Crypt, two Dead Cards: `first` on content row 1, `second` on content row 2 (each
    /// Card is one quiet row with no separator after it, per `agentlemancer-ui`'s layout — the
    /// same shape `agentlemancer-ui`'s own `tests/mouse.rs` fixture uses).
    struct Fixture {
        derived: Derived,
        tracking: TrackingState,
        catalog: CatalogView,
        notices: Notices,
        since: agentlemancer_ui::StateSince,
    }

    impl Fixture {
        fn new(first: &CardId, second: &CardId) -> Self {
            let group = CryptId::new(PathBuf::from("/w"));
            let make = |id: &CardId| Card {
                id: id.clone(),
                state: CardState::Dead,
                reason: StateReason::SignalsAgree,
                cause: None,
                pane: None,
                agent: None,
                title: String::new(),
                folder: PathBuf::from("/w"),
                worktree: None,
                shadowrealm: false,
                detached: false,
                contested: None,
                lineage: agentlemancer_core::domain::CardLineage::default(),
            };
            Self {
                derived: Derived {
                    tick: TickId::new(1),
                    crypts: vec![Crypt {
                        id: group.clone(),
                        title: "w".to_owned(),
                        cards: vec![first.clone(), second.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: Vec::new(),
                    }],
                    cards: vec![make(first), make(second)],
                    hidden_crypts: Vec::new(),
                },
                tracking: TrackingState::from_parts(TrackingStateParts {
                    tracked: BTreeSet::from([first.clone(), second.clone()]),
                    buried: BTreeSet::new(),
                    adopted: BTreeSet::new(),
                    aliases: BTreeMap::new(),
                    group_order: vec![group],
                    collapsed: BTreeSet::new(),
                    card_order: BTreeMap::new(),
                    lineage_expanded: std::collections::BTreeSet::new(),
                    seen: std::collections::BTreeMap::new(),
                    crypts_added: std::collections::BTreeSet::new(),
                    crypts_hidden: std::collections::BTreeSet::new(),
                    folded_chambers: std::collections::BTreeSet::new(),
                }),
                catalog: CatalogView::unloaded(),
                notices: Notices::none(),
                since: agentlemancer_ui::StateSince::default(),
            }
        }

        fn view(&self) -> UiView<'_> {
            UiView {
                derived: &self.derived,
                tracking: &self.tracking,
                catalog: &self.catalog,
                notices: &self.notices,
                panes: &[],
                own_pane: None,
                occupants: &[],
                since: &self.since,
                now: None,
                cockpit: &agentlemancer_ui::CockpitFacts::EMPTY,
            }
        }
    }

    fn left_click(row: u16) -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    /// Replays `events` through `handle_key`/`handle_mouse` in order — the same replay
    /// `Shell::serve` performs via `on_key`/`on_mouse`, minus the `Shell` — and returns the
    /// last `Act` intent produced.
    fn replay(ui: &mut UiState, view: &UiView<'_>, events: Vec<InputEvent>) -> Option<Intent> {
        let mut last = None;
        for event in events {
            let outcome = match event {
                InputEvent::Key(key) => handle_key(key, ui, view),
                InputEvent::Mouse(mouse) => handle_mouse(mouse, ui, view, 40, 21),
            };
            if let KeyOutcome::Act(intent) = outcome {
                last = Some(intent);
            }
        }
        last
    }

    #[test]
    fn drain_wakes_keeps_a_click_and_a_key_in_arrival_order() {
        let (wake, woken) = mpsc::channel();
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE);
        let mouse = left_click(1);
        if let Err(error) = wake.send(Wake::Key(key)) {
            panic!("an open channel must accept the send, got {error:?}");
        }

        // `first` (the mouse) simulates what `serve` was already handed; the key is queued
        // behind it on the channel, exactly as a click-then-keypress burst would arrive.
        let drained = drain_wakes(Wake::Mouse(mouse), &woken);

        assert_eq!(
            drained.input,
            vec![InputEvent::Mouse(mouse), InputEvent::Key(key)],
            "arrival order must survive the drain, not be split into keys-then-mice"
        );
    }

    /// REWRITTEN (Arc 17, R5): rows are one line with no separator now, so
    /// `second`'s row is content row 2, not 4; the claim is unchanged.
    #[test]
    fn a_click_then_key_batch_acts_on_the_clicked_card() {
        let first = card("s-first");
        let second = card("s-second");
        let fixture = Fixture::new(&first, &second);
        let mut ui = UiState::new();
        ui.select(Selection::Card(first.clone()));

        // The batch as it would arrive on the wake channel: a click on `second`'s row
        // (content row 2), then a keystroke that acts on the selection. The key is `c` — the
        // come-here gesture — because `r` is the rename overlay now and opens no `Intent` at
        // all (ADR-0005's key map). `second` is Dead, so both the click's own `Jump` and the
        // queued `c`'s `Resurrect` name it; `replay` keeps the *last* `Act`, which is the
        // keystroke's.
        let (wake, woken) = mpsc::channel();
        let sent = wake.send(Wake::Key(KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::NONE,
        )));
        if let Err(error) = sent {
            panic!("an open channel must accept the send, got {error:?}");
        }
        let drained = drain_wakes(Wake::Mouse(left_click(2)), &woken);

        let Some(acted) = replay(&mut ui, &fixture.view(), drained.input) else {
            panic!("the batch must produce a Resurrect intent");
        };

        assert_eq!(
            acted,
            Intent::Resurrect {
                card: second.clone(),
                placement: Placement::SplitRight,
                confirmed: false,
            },
            "the keystroke queued behind the click must act on the Card the click just \
                 selected, not the one selected before the batch arrived"
        );
    }
}

mod shake_coalescing {
    //! NIT 22: `drain_wakes` is what coalesces a burst of [`Wake::Shake`] beats — piled up
    //! on the channel while the loop was busy drawing something else — into one count, which
    //! `Shell::serve` then hands to a single [`UiState::advance_shake`](agentlemancer_ui::UiState::advance_shake)
    //! call. `poll::tests` covers the *sending* half (`spawn_shake`/`shake`); this covers the
    //! *counting* half, and `agentlemancer-ui`'s own
    //! `coalesced_beats_end_a_shake_early_rather_than_letting_it_run_long` covers what the
    //! count then does to the animation.

    use super::super::{Wake, drain_wakes};
    use std::sync::mpsc;

    #[test]
    fn a_burst_of_shakes_coalesces_into_one_count() {
        let (wake, woken) = mpsc::channel();
        for _ in 0..3 {
            if let Err(error) = wake.send(Wake::Shake) {
                panic!("an open channel must accept the send, got {error:?}");
            }
        }

        // `first` simulates the beat `serve` was already handed; three more are queued
        // behind it, exactly as a burst arriving faster than the loop can draw would look.
        let drained = drain_wakes(Wake::Shake, &woken);

        assert_eq!(
            drained.shakes, 4,
            "every beat in the burst must be counted, not collapsed into a single frame"
        );
    }

    #[test]
    fn shakes_are_bounded_and_saturate_rather_than_wrap() {
        let (wake, woken) = mpsc::channel();
        for _ in 0..300 {
            if let Err(error) = wake.send(Wake::Shake) {
                panic!("an open channel must accept the send, got {error:?}");
            }
        }

        let drained = drain_wakes(Wake::Shake, &woken);

        assert_eq!(
            drained.shakes,
            u8::MAX,
            "a count past u8's range must saturate, never wrap back toward zero"
        );
    }

    #[test]
    fn a_shake_does_not_by_itself_ask_for_a_re_derive() {
        // A refusal shake is a pure animation beat, not new truth to reconcile: a tick spent
        // entirely on shakes must not cost a pass it does not need.
        let (_wake, woken) = mpsc::channel();

        let drained = drain_wakes(Wake::Shake, &woken);

        assert!(!drained.derive);
        assert!(!drained.reload);
    }
}

mod refusal_hints {
    //! ADR-0005: an action refusal shakes the Card it named, always, and explains itself in
    //! full as often as `hints` says. These pin the two pure halves the shell drives that
    //! with — which Card a refusal is about, and what *kind* it is.

    use super::super::{HintKind, refusal_kind, refused_card};
    use agentlemancer_core::domain::{CardId, CardState, CryptId, HarnessKind, PaneId, SessionId};
    use agentlemancer_core::plan::{Intent, Refusal, RefusalReason};
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    fn group() -> CryptId {
        CryptId::new(PathBuf::from("/w/proj"))
    }

    /// Every `RefusalReason` this build can produce, so both helpers are exercised over the
    /// whole enum rather than over the handful a test happened to think of.
    #[expect(
        clippy::too_many_lines,
        reason = "One entry per refusal reason, the whole enum."
    )]
    fn every_reason() -> Vec<RefusalReason> {
        let mut reasons = vec![
            RefusalReason::UnknownCard { card: card() },
            RefusalReason::NotDead {
                card: card(),
                state: CardState::Busy,
                title: String::new(),
            },
            RefusalReason::CardIsDead {
                card: card(),
                title: String::new(),
            },
            RefusalReason::PaneNotVerified {
                card: card(),
                state: CardState::Idle,
                title: String::new(),
            },
            RefusalReason::JumpIntoShadowrealm {
                card: card(),
                title: String::new(),
            },
            RefusalReason::Detached {
                card: card(),
                state: CardState::Busy,
                title: String::new(),
            },
            RefusalReason::NothingToCall {
                card: card(),
                title: String::new(),
            },
            RefusalReason::CallPaneNotVerified {
                card: card(),
                state: CardState::Busy,
                title: String::new(),
            },
            RefusalReason::NothingToSlay {
                card: card(),
                title: String::new(),
            },
            RefusalReason::NoAttributableProcess {
                card: card(),
                state: CardState::Unknown,
                title: String::new(),
            },
            RefusalReason::JustSpawned {
                card: card(),
                millis: 3_000,
                title: String::new(),
            },
            RefusalReason::CallJustSpawned {
                card: card(),
                millis: 3_000,
                title: String::new(),
            },
            RefusalReason::Contested {
                card: card(),
                panes: vec![PaneId::new(8), PaneId::new(9)],
                title: String::new(),
            },
            RefusalReason::FolderUnavailable {
                folder: PathBuf::from("/gone"),
            },
            RefusalReason::ResurrectionFolderGone {
                card: card(),
                folder: PathBuf::from("/gone"),
                title: String::new(),
            },
            RefusalReason::AlreadyRaised { card: card() },
            RefusalReason::BlankAlias {
                card: card(),
                title: String::new(),
            },
            RefusalReason::UnknownCrypt { crypt: group() },
            RefusalReason::FoldUnchanged {
                fold: agentlemancer_core::domain::Fold::Crypt(group()),
                folded: true,
            },
            RefusalReason::FoldUnsavable {
                chamber: agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/fix")),
            },
            RefusalReason::NotRaised {
                card: card(),
                buried: true,
                title: String::new(),
            },
            RefusalReason::AlreadyAdded { crypt: group() },
            RefusalReason::AlreadyHidden { crypt: group() },
            RefusalReason::NotHidden { crypt: group() },
            RefusalReason::CannotHideNoFolder,
            RefusalReason::UnknownChamber {
                chamber: agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/fix")),
            },
            RefusalReason::PlaceGone {
                chamber: agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/fix")),
                pane: PaneId::new(3),
            },
            RefusalReason::ChamberFolderUnavailable {
                chamber: agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/fix")),
                folder: agentlemancer_core::git_facts::GitAnswer::NotAsked,
            },
        ];
        reasons.extend(zoom_reasons());
        reasons
    }

    /// `z`'s three refusals (`ADR-0033`) — none of them names a Card.
    fn zoom_reasons() -> [RefusalReason; 3] {
        [
            RefusalReason::NotInsideWezterm,
            RefusalReason::OwnPaneUnobserved {
                pane: PaneId::new(3),
            },
            RefusalReason::OwnPaneStale { age_millis: 2_500 },
        ]
    }

    #[test]
    fn every_kind_of_refusal_has_its_own_name() {
        // Two rules sharing a name would teach one lesson and silence the other for good,
        // which is the one way a hint can hide something the user has not been told. Now
        // that `refusal_kind` returns `HintKind` rather than a bare `&'static str` (M2), a
        // copy-pasted arm that reuses an existing variant is visible in the diff as the same
        // identifier, not a string indistinguishable from a fresh one — the `is_empty` check
        // this test used to run is gone with it: an enum variant cannot be empty.
        let kinds: BTreeSet<HintKind> = every_reason().iter().map(refusal_kind).collect();

        assert_eq!(
            kinds.len(),
            every_reason().len(),
            "each RefusalReason must map to a distinct kind: {kinds:?}"
        );
    }

    #[test]
    fn every_hint_kind_variant_is_in_all() {
        // `H4`'s pattern (`core::lexicon`, `lexicon.rs::every_term_variant_is_in_all`): the
        // driving array is a hand-written literal *independent* of `HintKind::ALL`, not
        // derived from it — driving from `ALL` itself (the R2-review defect this replaces)
        // can only ever catch a duplicate in `ALL`, never an omission, because a variant
        // missing from `ALL` is then also missing from the loop and never gets asserted
        // against. The exhaustive match with no `_` arm still forces this literal to be
        // extended the moment a variant is added to `HintKind` (or the match fails to
        // compile) — but the assertion below is what actually fails the *test*, not just the
        // *compile*, when that variant is added here and left out of `ALL`.
        for value in [
            HintKind::UnknownCard,
            HintKind::NotDead,
            HintKind::CardIsDead,
            HintKind::PaneNotVerified,
            HintKind::Detached,
            HintKind::JustSpawned,
            HintKind::CallJustSpawned,
            HintKind::Contested,
            HintKind::JumpIntoShadowrealm,
            HintKind::NothingToCall,
            HintKind::CallPaneNotVerified,
            HintKind::NothingToSlay,
            HintKind::NoAttributableProcess,
            HintKind::FolderUnavailable,
            HintKind::ResurrectionFolderGone,
            HintKind::AlreadyRaised,
            HintKind::BlankAlias,
            HintKind::UnknownCrypt,
            HintKind::FoldUnchanged,
            HintKind::NothingFolded,
            HintKind::FoldUnsavable,
            HintKind::NotRaised,
            HintKind::TargetUnobserved,
            HintKind::NothingToUndo,
            HintKind::ArchiveRefused,
            HintKind::PortalAppendRightMismatch,
            HintKind::AlreadyAdded,
            HintKind::AlreadyHidden,
            HintKind::NotHidden,
            HintKind::CannotHideNoFolder,
            HintKind::UnknownChamber,
            HintKind::PlaceGone,
            HintKind::PlaceParked,
            HintKind::ChamberFolderUnavailable,
            HintKind::NotInsideWezterm,
            HintKind::OwnPaneUnobserved,
            HintKind::OwnPaneStale,
        ] {
            match value {
                HintKind::UnknownCard
                | HintKind::NotDead
                | HintKind::CardIsDead
                | HintKind::PaneNotVerified
                | HintKind::Detached
                | HintKind::JustSpawned
                | HintKind::CallJustSpawned
                | HintKind::Contested
                | HintKind::JumpIntoShadowrealm
                | HintKind::NothingToCall
                | HintKind::CallPaneNotVerified
                | HintKind::NothingToSlay
                | HintKind::NoAttributableProcess
                | HintKind::FolderUnavailable
                | HintKind::ResurrectionFolderGone
                | HintKind::AlreadyRaised
                | HintKind::BlankAlias
                | HintKind::UnknownCrypt
                | HintKind::FoldUnchanged
                | HintKind::NothingFolded
                | HintKind::FoldUnsavable
                | HintKind::NotRaised
                | HintKind::TargetUnobserved
                | HintKind::NothingToUndo
                | HintKind::ArchiveRefused
                | HintKind::PortalAppendRightMismatch
                | HintKind::AlreadyAdded
                | HintKind::AlreadyHidden
                | HintKind::NotHidden
                | HintKind::CannotHideNoFolder
                | HintKind::UnknownChamber
                | HintKind::PlaceGone
                | HintKind::PlaceParked
                | HintKind::ChamberFolderUnavailable
                | HintKind::NotInsideWezterm
                | HintKind::OwnPaneUnobserved
                | HintKind::OwnPaneStale => {}
            }
            assert!(
                HintKind::ALL.contains(&value),
                "{value:?} is missing from HintKind::ALL"
            );
        }
    }

    #[test]
    fn every_hint_kind_round_trips_its_own_wire_key() {
        // `hints.json`'s bytes are the one-way door, not this type (M2): every variant's
        // `wire_key` must parse back to itself, or a build upgrade would silently re-show
        // every hint the file already recorded.
        for kind in HintKind::ALL {
            assert_eq!(HintKind::from_wire_key(kind.wire_key()), Some(kind));
        }
    }

    #[test]
    fn a_refusal_that_names_a_card_shakes_it_and_one_that_does_not_shakes_nothing() {
        for reason in every_reason() {
            let names_a_card = !matches!(
                reason,
                RefusalReason::FolderUnavailable { .. }
                    | RefusalReason::UnknownCrypt { .. }
                    | RefusalReason::FoldUnchanged { .. }
                    | RefusalReason::FoldUnsavable { .. }
                    | RefusalReason::AlreadyAdded { .. }
                    | RefusalReason::AlreadyHidden { .. }
                    | RefusalReason::NotHidden { .. }
                    | RefusalReason::CannotHideNoFolder
                    | RefusalReason::UnknownChamber { .. }
                    | RefusalReason::PlaceGone { .. }
                    | RefusalReason::ChamberFolderUnavailable { .. }
                    | RefusalReason::NotInsideWezterm
                    | RefusalReason::OwnPaneUnobserved { .. }
                    | RefusalReason::OwnPaneStale { .. }
            );
            let refusal = Refusal {
                refused: Intent::Jump { card: card() },
                reason,
            };

            assert_eq!(
                refused_card(&refusal).is_some(),
                names_a_card,
                "{:?}",
                refusal.reason
            );
        }
    }

    #[test]
    fn the_shadowrealm_refusal_is_about_a_card_and_has_its_own_lesson() {
        // The one refusal this wave added: it shakes the parked Card, and it teaches its own
        // remedy rather than borrowing "cannot Jump to a Dead Card"'s.
        let refusal = Refusal {
            refused: Intent::Jump { card: card() },
            reason: RefusalReason::JumpIntoShadowrealm {
                card: card(),
                title: String::new(),
            },
        };

        assert_eq!(refused_card(&refusal), Some(card()));
        assert_ne!(
            refusal_kind(&refusal.reason),
            refusal_kind(&RefusalReason::CardIsDead {
                card: card(),
                title: String::new(),
            })
        );
    }
}

mod store_notices {
    //! `NoticeScope::Store`: a save that failed mid-session, a reload that failed after
    //! another instance wrote `state.json`, and — the reused-scope case `degradation`'s doc
    //! comment explains — an unknown `config.toml` key. The first two are exercised against
    //! a real [`Store`] over a real unwritable directory — the only honest way to raise a
    //! genuine `StoreError` — rather than a fake, matching `execute.rs`'s own
    //! `make_unwritable`/`make_writable` pattern.

    use super::super::{config_unknown_key, reload_failed, save_failed};
    use agentlemancer_core::domain::TrackingState;
    use agentlemancer_store::Store;
    use agentlemancer_ui::{NoticeScope, NoticeSeverity};
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn store_in(dir: &TempDir) -> Store {
        match Store::open(dir.path().to_path_buf()) {
            Ok(store) => store,
            Err(error) => panic!("opening a temp store must succeed, got {error:?}"),
        }
    }

    /// Makes `dir` unwritable, so `Store::save`'s temp write fails. Returns whether it
    /// worked: running as root ignores directory permissions, and a test that silently
    /// passed there would be worthless.
    #[cfg(unix)]
    fn make_unwritable(dir: &std::path::Path) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        let readonly = std::fs::Permissions::from_mode(0o500);
        std::fs::set_permissions(dir, readonly).is_ok()
            && std::fs::write(dir.join("probe"), b"x").is_err()
    }

    /// Puts `dir` back, so the temp directory can be cleaned up.
    #[cfg(unix)]
    fn make_writable(dir: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }

    #[cfg(unix)]
    #[test]
    fn a_save_failure_against_an_unwritable_dir_is_a_store_scoped_notice() {
        let dir = temp();
        let store = store_in(&dir);
        if !make_unwritable(dir.path()) {
            make_writable(dir.path());
            panic!("this test needs a directory it cannot write to; run it as a normal user");
        }

        let result = store.save(&TrackingState::default());
        make_writable(dir.path());
        let error = match result {
            Ok(()) => panic!("a save against an unwritable dir must fail"),
            Err(error) => error,
        };

        let notice = save_failed(store.state_path(), &error);
        assert_eq!(notice.scope, NoticeScope::Store);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "tracking not saved");
        assert!(
            notice
                .detail
                .contains(&store.state_path().display().to_string()),
            "{}",
            notice.detail
        );
        assert!(
            notice.detail.contains("not on disk"),
            "the user must be told this session's changes are only on screen: {}",
            notice.detail
        );
    }

    #[test]
    fn a_reload_failure_is_a_store_scoped_notice_and_names_the_path() {
        // A reload's failure mode is content, not permissions (`agentlemancer_store::StoreError`
        // has no fake, so a real `Corrupt` is raised the same way `agentlemancer-store`'s own
        // tests do: a state file that is not valid UTF-8).
        let dir = temp();
        let store = store_in(&dir);
        if let Err(error) = std::fs::write(store.state_path(), [0xff, 0xfe, 0xfd]) {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        let Err(error) = store.load() else {
            panic!("a non-UTF-8 state file must not load");
        };

        let notice = reload_failed(store.state_path(), &error);
        assert_eq!(notice.scope, NoticeScope::Store);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "tracking not reloaded");
        assert!(
            notice
                .detail
                .contains(&store.state_path().display().to_string()),
            "{}",
            notice.detail
        );
        assert!(
            notice
                .detail
                .contains("keeps the tracking data it already had"),
            "the user must be told nothing was lost: {}",
            notice.detail
        );
    }

    #[test]
    fn an_unknown_config_key_is_a_store_scoped_degradation_naming_the_key() {
        let notice =
            config_unknown_key("/home/u/.config/agentlemancer/config.toml: unknown key `typo`");
        assert_eq!(notice.scope, NoticeScope::Store);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "unknown config key");
        assert!(notice.detail.contains("typo"), "{}", notice.detail);
    }
}

mod event_log_rotation {
    //! `Shell::rotate_events`: the one call site per tick (ADR-0006). A failed attempt is a
    //! single `NoticeScope::EventLog` degradation ([`event_log_not_rotated`]); a successful
    //! one is silent and — the invariant three prior waves' worst bug lived in — never
    //! disturbs the delivery cursor, so a Session's fold is exactly the same before and
    //! after its event file rotates out from under it.

    use super::super::{Shell, event_log_not_rotated};
    use agentlemancer_core::domain::{PaneId, SessionId, Timestamp};
    use agentlemancer_event_log::{EVENT_FILE_MAX_BYTES, EventLog, HookEventV1};
    use agentlemancer_store::Store;
    use agentlemancer_ui::{NoticeScope, NoticeSeverity};
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn event(session: &str) -> HookEventV1 {
        HookEventV1 {
            v: HookEventV1::VERSION,
            program: "claude-code".to_owned(),
            session: SessionId::new(session.to_owned()),
            kind: "PostToolUse".to_owned(),
            cwd: PathBuf::from("/home/u/proj"),
            pane: Some(PaneId::new(7)),
            at: Timestamp::new(1_700_000_000_000),
            note: None,
            tool: Some("Bash".to_owned()),
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        }
    }

    /// Appends to `log` until its `session` family is over the rotation cap, exactly the
    /// volume ADR-0006 describes ("a heavy hour of ~2 000 tool calls").
    fn fill_past_the_cap(log: &EventLog, session: &str) {
        let path = log.event_file("claude-code", &SessionId::new(session.to_owned()));
        while std::fs::metadata(&path).map_or(0, |metadata| metadata.len()) <= EVENT_FILE_MAX_BYTES
        {
            if let Err(error) = log.append(&event(session)) {
                panic!("filling the fixture must append cleanly, got {error:?}");
            }
        }
    }

    /// A `Shell` over a real, temporary log and store — every other port faked or emptied,
    /// since this fixture is about the event-log call site alone, not the mux, the process
    /// table, or any Harness.
    fn shell_over(log: EventLog, store: Store, data_dir: PathBuf) -> Shell {
        Shell::for_test(crate::run::TestParts {
            ports: crate::run::TestParts::quiet_ports(&data_dir),
            store,
            log,
            data_dir,
        })
    }

    #[test]
    fn a_rotation_failure_is_an_event_log_scoped_notice() {
        // A real, retriable `EventLogError`: the root is replaced with a plain file, so
        // `rotate`'s own directory listing fails honestly rather than being faked.
        let dir = temp();
        let root = dir.path().join("events");
        let log = match EventLog::open(root.clone()) {
            Ok(log) => log,
            Err(error) => panic!("opening a fresh root must succeed, got {error:?}"),
        };
        if let Err(error) = std::fs::remove_dir(&root) {
            panic!("removing the empty fixture root must succeed, got {error:?}");
        }
        if let Err(error) = std::fs::write(&root, b"not a directory") {
            panic!("writing the fixture file must succeed, got {error:?}");
        }

        let Err(error) = log.rotate() else {
            panic!("rotating against a root that is not a directory must fail");
        };

        let notice = event_log_not_rotated(&error);
        assert_eq!(notice.scope, NoticeScope::EventLog);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "event log not rotated");
        assert!(
            notice.detail.contains("unbounded"),
            "the user must be told what a missed rotation costs: {}",
            notice.detail
        );
    }

    #[test]
    fn a_draw_limit_is_said_once_per_engagement_and_clamps_drawing_and_hit_testing() {
        let dir = temp();
        let log = match EventLog::open(dir.path().join("events")) {
            Ok(log) => log,
            Err(error) => panic!("opening a fresh root must succeed, got {error:?}"),
        };
        let store = match Store::open(dir.path().to_path_buf()) {
            Ok(store) => store,
            Err(error) => panic!("opening a temp store must succeed, got {error:?}"),
        };
        let mut shell = shell_over(log, store, dir.path().to_path_buf());
        assert_eq!(
            shell.draw_columns(138),
            138,
            "no limit: the terminal's own width"
        );

        // The 2026-09-08 live shape: a 40-column slot, a pty claiming 138.
        let limit = agentlemancer_core::ports::DrawLimit {
            columns: 40,
            reported: 138,
            neighbour: agentlemancer_core::domain::PaneId::new(27),
            neighbour_left: 41,
        };
        shell.install_draw_limit(Some(limit));
        assert_eq!(
            shell.draw_columns(138),
            40,
            "drawing and hit-testing share the room"
        );
        assert_eq!(
            shell.draw_columns(30),
            30,
            "a limit never widens a narrow terminal"
        );
        assert_eq!(shell.standing.len(), 1, "{:?}", shell.standing);
        assert_eq!(shell.standing[0].scope, NoticeScope::Mux);
        assert_eq!(shell.standing[0].summary, "drawing narrower than the pane");
        assert!(
            shell.standing[0]
                .detail
                .contains("pane 27 starts at column 41")
                && shell.standing[0].detail.contains("resize the window"),
            "the notice names the neighbour and the remedy: {}",
            shell.standing[0].detail
        );

        shell.install_draw_limit(Some(limit));
        assert_eq!(
            shell.standing.len(),
            1,
            "the same standing limit is not said again"
        );

        shell.install_draw_limit(None);
        assert_eq!(
            shell.draw_columns(138),
            138,
            "a lifted limit draws the whole pty again"
        );
        assert_eq!(shell.standing.len(), 1, "a lifted limit is silent");

        shell.install_draw_limit(Some(limit));
        assert_eq!(
            shell.standing.len(),
            2,
            "re-engaging after a lift is said again"
        );
    }

    #[test]
    fn rotate_events_is_silent_on_success_and_never_disturbs_the_fold() {
        let dir = temp();
        let log = match EventLog::open(dir.path().join("events")) {
            Ok(log) => log,
            Err(error) => panic!("opening a fresh root must succeed, got {error:?}"),
        };
        fill_past_the_cap(&log, "big");

        let store = match Store::open(dir.path().to_path_buf()) {
            Ok(store) => store,
            Err(error) => panic!("opening a temp store must succeed, got {error:?}"),
        };
        let mut shell = shell_over(log, store, dir.path().to_path_buf());
        shell.backfill();
        let before = shell.folded.clone();
        assert!(
            !before.sessions().collect::<Vec<_>>().is_empty(),
            "the fixture must have folded at least one Session before rotating"
        );

        shell.rotate_events();

        assert!(
            shell.standing.is_empty(),
            "a rotation that archived an oversized file is not a degradation: {:?}",
            shell.standing
        );

        // The one-outcome invariant under test: the cursor `rotate_events` left behind is
        // still exactly what the next `read_since` needs — nothing here rebuilds or resets
        // it — and a read against it re-delivers the archived lines on the positions they
        // always had, so the fold this tick produces is identical to the one backfill did.
        match shell.log.read_since(&shell.cursor) {
            Ok(read) => shell.absorb(read.events, read.skipped, read.cursor),
            Err(error) => panic!("reading after a rotation must succeed, got {error:?}"),
        }

        assert_eq!(
            shell.folded, before,
            "a rotation must be invisible to the fold: same positions, same duplicates \
                 absorbed, same Session state"
        );
    }
}

mod terminal_notices {
    //! `NoticeScope::Terminal`: an input poll that failed, the input reader giving up for
    //! good, and a frame that could not be drawn. `TerminalError`'s fields are public (an
    //! enum variant's fields share its own visibility), so a pure test can build one
    //! directly rather than needing a real tty.

    use super::super::{frame_not_drawn, input_ended, input_failed};
    use agentlemancer_ui::{NoticeScope, NoticeSeverity, TerminalError};

    #[test]
    fn an_input_failure_is_a_terminal_scoped_notice() {
        let notice = input_failed("could not read input: broken pipe");
        assert_eq!(notice.scope, NoticeScope::Terminal);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "input failed");
        assert_eq!(notice.detail, "could not read input: broken pipe");
    }

    #[test]
    fn input_ending_is_a_terminal_scoped_notice_that_says_how_to_leave() {
        let notice = input_ended("3 consecutive failures, the last: broken pipe");
        assert_eq!(notice.scope, NoticeScope::Terminal);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "input has ended");
        assert!(
            notice.detail.contains("close the pane or kill the process"),
            "the only way out must be spelled out: {}",
            notice.detail
        );
    }

    #[test]
    fn a_draw_failure_is_a_terminal_scoped_notice() {
        let error = TerminalError::Draw {
            source: std::io::Error::other("stdout gone"),
        };

        let notice = frame_not_drawn(&error);
        assert_eq!(notice.scope, NoticeScope::Terminal);
        assert_eq!(notice.severity, NoticeSeverity::Degraded);
        assert_eq!(notice.summary, "frame not drawn");
        assert!(
            notice.detail.contains("not this tick's truth"),
            "{}",
            notice.detail
        );
    }
}

mod portal_validation {
    //! FIX 3: `validate_portal` is the whole of the recycled-pane-id guard, pulled out of
    //! [`Shell`] so it is exercised without a running mux — a `portal.pane` is either
    //! confirmed by its witness against this tick's own observations, or answered as no Portal
    //! at all for this one action, with the sidecar's own copy of `portal` left untouched by
    //! the caller ([`Shell::validated_portal`]).

    use super::{PaneObservation, Portal, PortalWitness, TtyName, validate_portal};
    use agentlemancer_core::domain::{PaneId, TabId, TickId, WindowId};

    fn observed(pane: u64, tty: &str, cwd: &str) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(std::path::PathBuf::from(cwd)),
            tty: Some(TtyName::new(tty.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn no_portal_designated_needs_no_witness_and_passes_through_unchanged() {
        let portal = Portal::default();
        assert_eq!(
            validate_portal(&portal, &[], TickId::new(1)).pane(),
            portal.pane
        );
    }

    #[test]
    fn a_matching_witness_confirms_the_portal_unchanged() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: Some(PortalWitness {
                tty: Some(TtyName::new("ttys004".to_owned())),
                cwd: Some(std::path::PathBuf::from("/work/agentlemancer")),
            }),
        };
        let panes = [observed(5, "ttys004", "/work/agentlemancer")];

        assert_eq!(
            validate_portal(&portal, &panes, TickId::new(1)).pane(),
            portal.pane
        );
    }

    #[test]
    fn a_portal_with_no_witness_at_all_is_treated_as_none_designated() {
        // The old-format / never-witnessed shape: `pane` present, `witness` absent.
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let panes = [observed(5, "ttys004", "/work/agentlemancer")];

        let validated = validate_portal(&portal, &panes, TickId::new(1));
        assert_eq!(validated.pane(), None, "no witness is never trusted blind");
    }

    #[test]
    fn a_recycled_pane_id_with_a_disagreeing_tty_is_treated_as_none_designated() {
        // The threat FIX 3 exists for: `WezTerm` restarted, pane ids reset to zero, and pane
        // 5 is now a completely different, innocent pane.
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: Some(PortalWitness {
                tty: Some(TtyName::new("ttys004".to_owned())),
                cwd: Some(std::path::PathBuf::from("/work/agentlemancer")),
            }),
        };
        let panes = [observed(5, "ttys009", "/home/someone/notes")];

        assert_eq!(
            validate_portal(&portal, &panes, TickId::new(1)).pane(),
            None
        );
    }

    #[test]
    fn a_portal_pane_missing_from_this_ticks_observations_is_treated_as_none_designated() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: Some(PortalWitness {
                tty: Some(TtyName::new("ttys004".to_owned())),
                cwd: None,
            }),
        };

        assert_eq!(validate_portal(&portal, &[], TickId::new(1)).pane(), None);
    }

    #[test]
    fn the_sidecars_own_designation_is_never_cleared_by_a_mismatch() {
        // `validate_portal` answers a *validated copy* for this one action; it must not be
        // read as instructions to forget the designation (that would defeat "the pane may
        // just be back after a restore, no need for another `gentle portal`").
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };

        let validated = validate_portal(&portal, &[], TickId::new(1));

        assert_eq!(validated.pane(), None);
        assert_eq!(
            portal.pane,
            Some(PaneId::new(5)),
            "the caller's own copy of `portal` is untouched by validation"
        );
    }
}

mod portal_gone_notices {
    //! ADR-0006's "a Portal that fails its witness says so, every tick, until it is
    //! fixed": `portal_gone_notice` is [`Shell::notices_for`]'s pure half, taking that
    //! one call's own `validate_portal` result as a parameter rather than recomputing or
    //! caching it — see `Shell::validated_portal`'s own doc comment for why a per-tick cache
    //! shared between the notice and arrival placement was a wave-18 regression, fixed by
    //! giving each call site its own `validate_portal` call instead.

    use super::super::{ArrivalMode, portal_gone_notice};
    use crate::portal::ValidatedPortal;
    use crate::sidecar::Portal;
    use agentlemancer_core::domain::{PaneId, TabId, TickId, WindowId};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::ports::PaneObservation;
    use agentlemancer_ui::{NoticeScope, PaneOccupant};

    fn observed(pane: u64) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn no_portal_designated_is_never_a_portal_notice() {
        assert_eq!(
            portal_gone_notice(
                &Portal::default(),
                &ValidatedPortal::NONE,
                ArrivalMode::Portal,
                &[],
                &[],
                Words::Necromancer,
            ),
            None
        );
    }

    #[test]
    fn a_portal_that_validated_confirmed_is_never_a_portal_notice() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let validated = ValidatedPortal::for_test(portal.pane, TickId::new(1));
        let panes = [observed(5)];

        assert_eq!(
            portal_gone_notice(
                &portal,
                &validated,
                ArrivalMode::Portal,
                &panes,
                &[],
                Words::Necromancer
            ),
            None,
            "a confirmed validation (validated.pane == portal.pane) has nothing to say"
        );
    }

    #[test]
    fn append_right_mode_says_nothing_even_when_the_witness_failed() {
        // Nothing rotates through the Portal under `append-right`, so a mismatch there is not
        // this notice's business (`Shell::note_portal_mode_mismatch_once` covers the config
        // mismatch itself, on its own hint).
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let validated = ValidatedPortal::NONE;

        assert_eq!(
            portal_gone_notice(
                &portal,
                &validated,
                ArrivalMode::AppendRight,
                &[],
                &[],
                Words::Necromancer
            ),
            None
        );
    }

    #[test]
    fn a_failed_witness_under_portal_mode_names_the_gone_pane() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let validated = ValidatedPortal::NONE;

        let Some(notice) = portal_gone_notice(
            &portal,
            &validated,
            ArrivalMode::Portal,
            &[],
            &[],
            Words::Necromancer,
        ) else {
            panic!("a designated Portal with no confirmed validation is a notice");
        };

        assert_eq!(notice.scope, NoticeScope::Portal);
        assert!(
            notice.detail.contains("no pane 5 in this tick's pane list"),
            "{notice:?}"
        );
    }

    #[test]
    fn a_failed_witness_with_the_pane_still_present_describes_it_rather_than_calling_it_gone() {
        // FIX 3's other failure shape: the pane id is still there this tick, but its tty (or
        // cwd) no longer matches what was witnessed at designation — a different pane
        // entirely, most likely after a `WezTerm` restart recycled the id. `ADR-0007`: the
        // description is the same `describe_pane` prose every other surface uses — here,
        // degraded to "the pane on tab N" since `observed()` carries no cwd and no occupant
        // is given.
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let validated = ValidatedPortal::NONE;
        let panes = [observed(5)];

        let Some(notice) = portal_gone_notice(
            &portal,
            &validated,
            ArrivalMode::Portal,
            &panes,
            &[],
            Words::Necromancer,
        ) else {
            panic!("a designated Portal with no confirmed validation is a notice");
        };

        assert!(
            notice.detail.contains(
                "the pane on tab 1 (pane 5) is present but no longer matches what was \
                     designated"
            ),
            "{notice:?}"
        );
    }

    #[test]
    fn a_failed_witness_with_a_known_occupant_names_it_too() {
        // The occupant-enriched half of the same case: when `occupants` names something for
        // the still-present pane, that is what the notice says instead of the bare "the
        // pane" fallback.
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let validated = ValidatedPortal::NONE;
        let panes = [observed(5)];
        let occupants = [PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(5),
            harness: None,
            card_title: None,
            command: Some("psql".to_owned()),
        }];

        let Some(notice) = portal_gone_notice(
            &portal,
            &validated,
            ArrivalMode::Portal,
            &panes,
            &occupants,
            Words::Necromancer,
        ) else {
            panic!("a designated Portal with no confirmed validation is a notice");
        };

        assert!(
            notice.detail.contains(
                "your psql pane on tab 1 (pane 5) is present but no longer matches what \
                     was designated"
            ),
            "{notice:?}"
        );
    }
}

mod portal_gone_wiring {
    //! The pure functions in `portal_gone_notices` and `portal_validation` are
    //! exercised on their own above; this exercises the *wiring* through a real
    //! [`Shell::pass`]/[`Shell::designate_portal`]/[`Shell::validated_portal`]:
    //!
    //! - the notice clears itself the tick a mismatch is fixed, with no lifetime rule of its
    //!   own (ADR-0006);
    //! - [`Shell::validated_portal`] is always computed fresh against `self.portal` and
    //!   `self.panes` as they stand at the moment it is called, **not** a value cached
    //!   earlier in the tick — a wave-18 review found that a per-tick cache went stale the
    //!   moment [`Shell::designate_portal`] (or [`Shell::act`] itself adopting a rotation's own
    //!   `batch.portal`) mutated `self.portal` after the cache was taken, and an arrival
    //!   rotated through the *pre*-mutation Portal as a result.

    use super::super::Shell;
    use crate::config::{ArrivalMode, ArrivalsConfig, Config};
    use crate::sidecar::{self, Portal, PortalWitness};
    use agentlemancer_core::domain::{PaneId, TabId, WindowId};
    use agentlemancer_core::ports::fakes::FakeMux;
    use agentlemancer_core::ports::{PaneObservation, TtyName};
    use agentlemancer_event_log::EventLog;
    use agentlemancer_store::Store;
    use agentlemancer_ui::NoticeScope;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn observed(pane: u64, tty: &str) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: Some(TtyName::new(tty.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    /// A `Shell` with `arrivals.mode = "portal"`, over a real temp data dir (so the
    /// sidecar round-trips) and whatever `mux` this test scripted — every other port faked or
    /// emptied, since this fixture is about the one-`validate_portal`-call wiring alone.
    fn shell_over(data_dir: PathBuf, mux: FakeMux) -> Shell {
        let store = match Store::open(data_dir.clone()) {
            Ok(store) => store,
            Err(error) => panic!("a fresh temp store must open, got {error:?}"),
        };
        let log = match EventLog::open(store.events_root()) {
            Ok(log) => log,
            Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
        };
        Shell {
            config: Config {
                arrivals: ArrivalsConfig {
                    mode: ArrivalMode::Portal,
                },
                ..Config::default()
            },
            ..Shell::for_test(crate::run::TestParts {
                ports: crate::gather::Ports {
                    mux: Box::new(mux),
                    ..crate::run::TestParts::quiet_ports(&data_dir)
                },
                store,
                log,
                data_dir,
            })
        }
    }

    #[test]
    fn a_gone_portal_notices_every_tick_until_it_is_fixed_and_the_notice_clears_itself() {
        let dir = temp();
        let mut shell = shell_over(dir.path().to_path_buf(), FakeMux::new());

        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: Some(PortalWitness {
                tty: Some(TtyName::new("ttys004".to_owned())),
                cwd: None,
            }),
        };
        if let Err(error) = sidecar::save_portal(&sidecar::portal_path_in(&shell.data_dir), &portal)
        {
            panic!("writing the fixture sidecar must succeed, got {error:?}");
        }

        // Tick 1: this tick's mux shows no panes at all — the designated pane is gone.
        shell.pass();
        assert!(
            shell
                .notices
                .items
                .iter()
                .any(|notice| notice.scope == NoticeScope::Portal),
            "a designated Portal with nothing to confirm it must notice every tick: {:?}",
            shell.notices
        );
        assert_eq!(
            shell.validated_portal().pane(),
            None,
            "an arrival's own fresh validation agrees: nothing designated this tick either"
        );

        // Tick 2: the pane is back with a matching tty — the notice clears itself, no action
        // taken by the user at all (ADR-0006: "disappears on its own when its cause does").
        // A fresh `FakeMux`, scripted before it is boxed, replaces the tick-1 one wholesale —
        // `Ports::mux` is `pub` for exactly this: a test scripting what the *next* tick's mux
        // answers without needing shared interior mutability across ticks.
        let next_mux = FakeMux::new();
        next_mux.set_panes(vec![observed(5, "ttys004")]);
        shell.ports.mux = Box::new(next_mux);
        shell.pass();
        assert!(
            !shell
                .notices
                .items
                .iter()
                .any(|notice| notice.scope == NoticeScope::Portal),
            "a confirmed Portal has nothing left to notice: {:?}",
            shell.notices
        );
        assert_eq!(shell.validated_portal().pane(), Some(PaneId::new(5)));
    }

    #[test]
    fn designating_a_portal_and_immediately_reading_validated_portal_sees_the_new_designation() {
        // The regression this wave's review found: `designate_portal` (the `p` picker, or a
        // `WezTerm` keybinding running `gentle portal` that this shell then reloads) mutates
        // `self.portal` in memory outside `Shell::pass`, and a `validated_portal()` cached
        // earlier in the same tick would still answer with whatever was designated (or
        // nothing) *before* that mutation — exactly backwards from "designate then
        // immediately arrive must use the fresh designation".
        let dir = temp();
        let mux = FakeMux::new();
        mux.set_panes(vec![observed(7, "ttys007")]);
        let mut shell = shell_over(dir.path().to_path_buf(), mux);

        // One real pass populates `self.panes` from the mux, exactly as production does
        // before any key is ever handled.
        shell.pass();
        assert_eq!(
            shell.validated_portal().pane(),
            None,
            "nothing is designated yet"
        );

        // The picker's own gesture — no second `pass()` in between, exactly like a user
        // pressing `p`, `enter`, then an arrival key in the same breath.
        shell.designate_portal(PaneId::new(7));

        assert_eq!(
            shell.validated_portal().pane(),
            Some(PaneId::new(7)),
            "an arrival read immediately after designating must see the new Portal, not a \
                 value computed before the designation happened"
        );
    }
}

mod screen_corroboration {
    //! **The wiring of `ADR-0013`, through a real [`Shell::pass`]** — the half neither
    //! `agentlemancer_core::screen`'s recognizer tests nor `reconcile`'s Rule Sc tests can reach:
    //! that a tick actually *plans*, *spends*, and *re-reconciles*, that it spends nothing at
    //! all when there is nothing to corroborate, and that nothing about a screen is
    //! remembered from one tick to the next.
    //!
    //! The world is the shape this channel exists for: one live Claude Code Session in a pane,
    //! no Integration installed, and therefore nothing on earth that says what it is doing.

    use super::super::Shell;
    use crate::test_doubles::StubAdapter;
    use agentlemancer_core::domain::{
        CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, StateReason, TabId,
        Timestamp, WindowId,
    };
    use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable, MuxCall};
    use agentlemancer_core::ports::{
        Evidence, PaneObservation, Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
    };
    use agentlemancer_event_log::EventLog;
    use agentlemancer_store::Store;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tempfile::TempDir;

    /// The capture, compiled in — the same bytes `agentlemancer_core::screen` matches on, so a
    /// wiring test and a recognizer test can never be arguing about two different screens.
    const DIALOG: &str =
        include_str!("../../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

    const PANE: u64 = 5;
    const TTY: &str = "ttys004";
    const PID: u32 = 4_321;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    /// One live Session: catalogued, its pid named by its own store and running on the tty of
    /// the one pane the mux reports — and **no hook events at all**, which is what leaves it
    /// `Unknown` and therefore worth reading a screen for.
    ///
    /// `alive` says whether the world holds that pane and that process at all; `false` is the
    /// same Session with nothing running, which must never be probed.
    fn shell_over(dir: &TempDir, mux: &Arc<FakeMux>, alive: bool) -> Shell {
        let now = crate::clock::now();
        let processes = FakeProcessTable::new();
        if alive {
            mux.set_panes(vec![PaneObservation {
                is_active: false,
                pane: PaneId::new(PANE),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from("/w/proj")),
                tty: Some(TtyName::new(TTY.to_owned())),
                tab_title: None,
                pane_title: None,
                is_zoomed: false,
            }]);
            processes.set_tty(
                TtyName::new(TTY.to_owned()),
                vec![ProcessObservation {
                    pid: Pid::new(PID),
                    tty: Some(TtyName::new(TTY.to_owned())),
                    command: "claude".to_owned(),
                    args: "claude".to_owned(),
                    harness: Some(HarnessKind::ClaudeCode),
                    forwards_sessions: false,
                    names_session: None,
                }],
            );
        }
        let adapter = StubAdapter::new(HarnessKind::ClaudeCode)
            .with_sessions(vec![SessionListing {
                id: card(),
                title: "fix the parser".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/w/proj"),
                last_active: None,
            }])
            .with_signals(vec![SessionSignal {
                session: SessionId::new("s1".to_owned()),
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(now.as_millis() - 1_000)),
                evidence: Evidence::Process { pid: Pid::new(PID) },
            }]);

        let data_dir = dir.path().to_path_buf();
        let store = match Store::open(data_dir.clone()) {
            Ok(store) => store,
            Err(error) => panic!("a fresh temp store must open, got {error:?}"),
        };
        let log = match EventLog::open(store.events_root()) {
            Ok(log) => log,
            Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
        };
        Shell::for_test(crate::run::TestParts {
            ports: crate::gather::Ports {
                mux: Box::new(Arc::clone(mux)),
                processes: Box::new(processes),
                adapters: vec![Box::new(adapter)],
                ..crate::run::TestParts::quiet_ports(&data_dir)
            },
            store,
            log,
            data_dir,
        })
    }

    fn state_of(shell: &Shell) -> Option<(CardState, StateReason)> {
        shell
            .derived
            .cards
            .iter()
            .find(|found| found.id == card())
            .map(|found| (found.state, found.reason))
    }

    /// How many screens this mux was asked for — the cost bound, counted rather than assumed.
    fn screen_reads(mux: &FakeMux) -> usize {
        mux.calls()
            .iter()
            .filter(|call| matches!(call, MuxCall::ReadScreen { .. }))
            .count()
    }

    #[test]
    fn a_pass_reads_the_pane_of_an_unknown_card_and_a_dialog_makes_it_waiting() {
        let dir = temp();
        let mux = Arc::new(FakeMux::new());
        let mut shell = shell_over(&dir, &mux, true);
        mux.set_screen(PaneId::new(PANE), DIALOG.to_owned());

        shell.pass();

        assert_eq!(
            state_of(&shell),
            Some((CardState::Waiting, StateReason::ScreenCorroborated)),
            "the pane's own screen is showing an unanswered permission dialog"
        );
        assert_eq!(screen_reads(&mux), 1, "one pane, one process spawn");
    }

    #[test]
    fn nothing_about_a_screen_is_remembered_from_one_tick_to_the_next() {
        // The corroboration was the whole basis for the state, so it goes when the dialog
        // does — on the very next tick, with nothing sticky left behind (`ADR-0013`).
        let dir = temp();
        let mux = Arc::new(FakeMux::new());
        let mut shell = shell_over(&dir, &mux, true);
        mux.set_screen(PaneId::new(PANE), DIALOG.to_owned());
        shell.pass();
        assert_eq!(
            state_of(&shell).map(|(state, _reason)| state),
            Some(CardState::Waiting)
        );

        // The user answered it; the pane shows the agent's own screen again.
        mux.set_screen(PaneId::new(PANE), "⏺ Reading the file\n".to_owned());
        shell.pass();

        assert_eq!(
            state_of(&shell).map(|(state, _reason)| state),
            Some(CardState::Unknown),
            "an unrecognized screen says nothing at all, and un-says what it never said"
        );
        assert_eq!(screen_reads(&mux), 2, "still one read per tick, no more");
    }

    #[test]
    fn a_pane_that_cannot_be_read_costs_the_card_nothing_and_raises_no_notice() {
        let dir = temp();
        let mux = Arc::new(FakeMux::new());
        let mut shell = shell_over(&dir, &mux, true);
        mux.fail_next_read_screen(agentlemancer_core::ports::MuxError::CommandFailed {
            argv: vec!["cli".to_owned(), "get-text".to_owned()],
            stderr: "no such pane".to_owned(),
        });

        shell.pass();

        assert_eq!(
            state_of(&shell).map(|(state, _reason)| state),
            Some(CardState::Unknown),
            "a pane that closed mid-tick is not evidence of anything"
        );
        assert!(
            shell.notices.items.is_empty(),
            "an optional corroborating channel falling silent is not a degradation of \
                 anything the user can act on: {:?}",
            shell.notices
        );
    }

    #[test]
    fn a_tick_with_nothing_to_corroborate_never_spawns_a_process_for_a_screen() {
        // A Dead Card: no pane, nothing to read — and the gate must stop before the spawn,
        // which is the whole cost claim.
        let dir = temp();
        let mux = Arc::new(FakeMux::new());
        let mut shell = shell_over(&dir, &mux, false);
        mux.set_screen(PaneId::new(PANE), DIALOG.to_owned());
        shell.tracking = agentlemancer_core::domain::TrackingState::from_parts(
            agentlemancer_core::domain::TrackingStateParts {
                tracked: std::collections::BTreeSet::from([card()]),
                buried: std::collections::BTreeSet::new(),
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
            },
        );

        shell.pass();

        assert_eq!(
            state_of(&shell).map(|(state, _reason)| state),
            Some(CardState::Dead)
        );
        assert_eq!(
            screen_reads(&mux),
            0,
            "the mux was never asked: {:?}",
            mux.calls()
        );
    }
}

mod portal_disqualification {
    //! FIX 5 (defense in depth) / FIX 6: `disqualification` is the second, independent gate
    //! `Shell::act` consults after [`validate_portal`] — a Portal that is genuinely designated
    //! and witness-confirmed can still be refused before the mux ever sees it, when it names
    //! agentlemancer's own pane or a pane already inside the Shadowrealm.
    //!
    //! **Amended `ADR-0009` (2026-08-10 addendum).** The Shadowrealm check reads a pane's
    //! `workspace` now, nothing remembered — so these panes carry a `workspace` instead of a
    //! shared tab id.

    use super::{PaneObservation, Portal, disqualification};
    use crate::execute::PortalDisqualification;
    use agentlemancer_core::domain::{PaneId, TabId, WindowId};

    fn observed(pane: u64, workspace: &str) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: workspace.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn no_portal_designated_is_never_disqualified() {
        assert_eq!(disqualification(None, None, &[]), None);
    }

    #[test]
    fn an_ordinary_portal_is_not_disqualified() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let panes = [observed(5, agentlemancer_core::ports::DEFAULT_WORKSPACE)];

        assert_eq!(
            disqualification(portal.pane, Some(PaneId::new(99)), &panes),
            None
        );
    }

    #[test]
    fn a_portal_that_is_agentlemancers_own_pane_is_disqualified() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };

        assert_eq!(
            disqualification(portal.pane, Some(PaneId::new(5)), &[]),
            Some(PortalDisqualification::OwnPane)
        );
    }

    #[test]
    fn own_pane_is_checked_before_the_shadowrealm_workspace() {
        // Both conditions can be true at once (agentlemancer's own pane happens to sit in the
        // Shadowrealm workspace); the more specific, more surprising claim wins.
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let panes = [observed(
            5,
            agentlemancer_core::ports::SHADOWREALM_WORKSPACE,
        )];

        assert_eq!(
            disqualification(portal.pane, Some(PaneId::new(5)), &panes),
            Some(PortalDisqualification::OwnPane)
        );
    }

    #[test]
    fn a_portal_inside_the_shadowrealm_workspace_is_disqualified() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let panes = [observed(
            5,
            agentlemancer_core::ports::SHADOWREALM_WORKSPACE,
        )];

        assert_eq!(
            disqualification(portal.pane, Some(PaneId::new(99)), &panes),
            Some(PortalDisqualification::InShadowrealm)
        );
    }

    #[test]
    fn a_portal_in_the_default_workspace_is_not_disqualified() {
        let portal = Portal {
            pane: Some(PaneId::new(5)),
            witness: None,
        };
        let panes = [observed(5, agentlemancer_core::ports::DEFAULT_WORKSPACE)];

        assert_eq!(disqualification(portal.pane, None, &panes), None);
    }
}

mod cast_settling {
    //! The predicate that decides whether an `Intent` is a **cast** (`ADR-0017`, D4).
    //!
    //! It used to be `cast_target_facts(..).is_some()`, which is `None` in *exactly* the case
    //! `RefusalReason::TargetUnobserved` fires — so the settle seam was bypassed on its own
    //! primary trigger: the arming stayed pending forever, and nothing cleared it.

    use crate::run::Shell;
    use agentlemancer_core::domain::{CardId, HarnessKind, PaneId, Placement, SessionId};
    use agentlemancer_core::plan::Intent;

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    #[test]
    fn an_intent_is_a_cast_exactly_when_its_placement_names_a_pane() {
        let target = PaneId::new(9);
        assert_eq!(
            Shell::cast_placement(&Intent::Call {
                card: card(),
                placement: Placement::AtPane(target),
            }),
            Some(target)
        );
        assert_eq!(
            Shell::cast_placement(&Intent::Resurrect {
                card: card(),
                placement: Placement::AtPane(target),
                confirmed: false,
            }),
            Some(target)
        );
        for placement in [
            Placement::SplitRight,
            Placement::NewTab,
            Placement::NewWindow,
        ] {
            assert_eq!(
                Shell::cast_placement(&Intent::Call {
                    card: card(),
                    placement,
                }),
                None,
                "{placement:?} is an ordinary arrival"
            );
        }
        assert_eq!(
            Shell::cast_placement(&Intent::Jump { card: card() }),
            None,
            "an Intent with no placement can never be a cast"
        );
    }

    #[test]
    fn a_cast_is_still_a_cast_when_its_target_was_never_observed() {
        // The whole point of D4: this is the state `TargetUnobserved` is raised in, and the
        // settle seam must run *here* above all. A predicate derived from the gathered facts
        // answers `false` precisely when the answer matters most.
        let never_observed = PaneId::new(4242);
        assert_eq!(
            Shell::cast_placement(&Intent::Call {
                card: card(),
                placement: Placement::AtPane(never_observed),
            }),
            Some(never_observed),
            "what makes an Intent a cast is the placement it carries, and nothing else"
        );
    }
}

mod pane_occupancy {
    //! `pane_occupants` is the Portal picker's "who lives there" join, pulled out of
    //! [`Shell`] for the same reason `validate_portal` and `disqualification` are: two
    //! independent, honestly-`None`-on-doubt attributions, exercised without a running mux
    //! or process table.

    use super::{Card, PaneObservation, PaneOccupant, ProcessObservation, pane_occupants};
    use agentlemancer_core::domain::{
        CardId, CardState, HarnessKind, PaneId, SessionId, StateReason, TabId, TickId,
        VerifiedPane, WindowId,
    };
    use agentlemancer_core::ports::{Pid, TtyName};

    /// **The measured shape, end to end** (`ADR-0017`, D9).
    ///
    /// Every other test of the costless rule hands `eligibility` a command list somebody
    /// wrote. This one starts from *captured `ps` output* — an idle powerlevel10k pane on the
    /// author's own machine, 2026-08-15 — and runs the whole production chain over it: the
    /// parser, the de-duplicating occupant join, and the rule. That matters because the two
    /// halves disagree about shape and the disagreement is invisible from either side: `ps`
    /// reports **four** `zsh` rows, `pane_occupants` de-duplicates them to one, so the unit
    /// fixture `["zsh","zsh","zsh","zsh","gitstatusd-darwi"]` is a list production cannot
    /// actually produce. Both must reach the same verdict, and only a chain test can say so.
    #[test]
    fn a_captured_idle_p10k_pane_is_costless_through_the_whole_chain() {
        const CAPTURED: &str =
            include_str!("../../../agentlemancer-system/fixtures/ps/macos_p10k_idle.txt");

        let tty = TtyName::new("ttys004".to_owned());
        let processes = match agentlemancer_system::ps::parse_process_list(CAPTURED, &tty) {
            Ok(processes) => processes,
            Err(error) => panic!("the captured listing must parse: {error:?}"),
        };
        assert_eq!(
            processes.len(),
            5,
            "four shells and one helper, as captured: {processes:?}"
        );

        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let occupants = pane_occupants(&panes, &processes, &[]);
        let occupant = match occupants.as_slice() {
            [occupant] => occupant,
            other => panic!("one pane, one occupant: {other:?}"),
        };
        assert_eq!(
            occupant.commands,
            vec!["zsh".to_owned(), "gitstatusd-darwi".to_owned()],
            "the join de-duplicates, so the rule sees two names and not five"
        );
        assert_eq!(
            occupant.command, None,
            "and `command` stays honestly absent, because two distinct names is not one word"
        );

        let facts = agentlemancer_core::target::TargetFacts {
            pane: PaneId::new(3),
            cwd: None,
            commands: occupant.commands.clone(),
            harness: occupant.harness,
            raised_card: None,
        };
        assert_eq!(
            agentlemancer_core::target::eligibility(&facts),
            agentlemancer_core::target::Eligibility::Costless {
                shell: "zsh".to_owned()
            },
            "the pane every idle WezTerm tty on that machine looked like must be castable at"
        );
    }

    /// The same chain with a job in the pane: the carve-out forgives the prompt's own daemon
    /// and nothing else, and the refusal names what a Banish would hide.
    #[test]
    fn a_captured_p10k_pane_with_a_job_is_refused_naming_the_job() {
        const CAPTURED: &str =
            include_str!("../../../agentlemancer-system/fixtures/ps/macos_p10k_idle.txt");

        let tty = TtyName::new("ttys004".to_owned());
        let mut processes = match agentlemancer_system::ps::parse_process_list(CAPTURED, &tty) {
            Ok(processes) => processes,
            Err(error) => panic!("the captured listing must parse: {error:?}"),
        };
        processes.push(ProcessObservation {
            pid: Pid::new(9001),
            tty: Some(tty.clone()),
            command: "psql".to_owned(),
            args: "psql agentlemancer".to_owned(),
            harness: None,
            names_session: None,
            forwards_sessions: false,
        });

        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let occupants = pane_occupants(&panes, &processes, &[]);
        let occupant = match occupants.as_slice() {
            [occupant] => occupant,
            other => panic!("one pane, one occupant: {other:?}"),
        };

        let facts = agentlemancer_core::target::TargetFacts {
            pane: PaneId::new(3),
            cwd: None,
            commands: occupant.commands.clone(),
            harness: occupant.harness,
            raised_card: None,
        };
        assert_eq!(
            agentlemancer_core::target::eligibility(&facts),
            agentlemancer_core::target::Eligibility::Refused(
                agentlemancer_core::target::Ineligible::Busy {
                    commands: vec!["psql".to_owned()]
                }
            )
        );
    }

    fn pane(id: u64, tty: Option<&str>, cwd: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(id),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: cwd.map(std::path::PathBuf::from),
            tty: tty.map(|tty| TtyName::new(tty.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    fn process(pid: u32, tty: &str, harness: Option<HarnessKind>) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(TtyName::new(tty.to_owned())),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness,
            forwards_sessions: false,
            names_session: None,
        }
    }

    fn card_at(session: &str, title: &str, pane_id: u64) -> Card {
        Card {
            id: CardId {
                harness: HarnessKind::ClaudeCode,
                session: SessionId::new(session.to_owned()),
            },
            state: CardState::Busy,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(PaneId::new(pane_id), TickId::new(1))),
            agent: None,
            title: title.to_owned(),
            folder: std::path::PathBuf::from("/w/proj"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        }
    }

    #[test]
    fn a_pane_with_one_attributed_process_carries_the_programs_symbol() {
        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let processes = [process(100, "ttys004", Some(HarnessKind::ClaudeCode))];

        let occupants = pane_occupants(&panes, &processes, &[]);

        assert_eq!(
            occupants,
            vec![PaneOccupant {
                commands: vec!["claude".to_owned()],
                pane: PaneId::new(3),
                harness: Some(HarnessKind::ClaudeCode),
                card_title: None,
                // The tty holds exactly one distinct command, so it is named too — the
                // weakest of the three joins, kept beside the others rather than instead of
                // them (`ADR-0007`; `describe_pane` picks which one is spoken).
                command: Some("claude".to_owned()),
            }]
        );
    }

    #[test]
    fn a_pane_matching_a_tracked_cards_verified_pane_carries_its_title() {
        let panes = [pane(7, None, Some("/w/proj"))];
        let cards = [card_at("s-live", "refactor", 7)];

        let occupants = pane_occupants(&panes, &[], &cards);

        assert_eq!(
            occupants,
            vec![PaneOccupant {
                commands: Vec::new(),
                pane: PaneId::new(7),
                harness: None,
                card_title: Some("refactor".to_owned()),
                command: None,
            }]
        );
    }

    #[test]
    fn a_bare_shell_with_no_attribution_and_no_card_earns_no_occupant_entry() {
        let panes = [pane(5, None, Some("/w/scratch"))];

        let occupants = pane_occupants(&panes, &[], &[]);

        assert!(
            occupants.is_empty(),
            "an honest omission, not a placeholder entry: {occupants:?}"
        );
    }

    #[test]
    fn two_distinct_programs_on_one_tty_are_never_guessed_between() {
        // Mirrors `core::reconcile`'s Rule P: several candidates is `None`, not a pick.
        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let processes = [
            process(100, "ttys004", Some(HarnessKind::ClaudeCode)),
            process(101, "ttys004", Some(HarnessKind::Opencode)),
        ];

        let occupants = pane_occupants(&panes, &processes, &[]);

        match occupants.as_slice() {
            [occupant] => assert_eq!(
                occupant.harness, None,
                "two attributed programs on one tty is a doubt, and doubt names nothing"
            ),
            other => panic!("one entry, for the command both share: {other:?}"),
        }
    }

    #[test]
    fn two_distinct_commands_on_one_tty_name_no_occupant_command() {
        // The command join's own ambiguity guard, the same shape as the harness join's: a
        // shell with something running under it is not "your zsh pane" (`ADR-0007`).
        //
        // **Widened 2026-08-15 (`ADR-0017`)**: this used to assert the *whole occupant* was
        // omitted, which was the right reading while `command` was the only thing a bare
        // shell-plus-job pane could contribute. It now contributes `commands`, which is
        // exactly what a cast's refusal must name — so the entry survives and it is
        // `command` alone that stays honestly `None`. What used to be this test's claim is
        // now `a_pane_the_process_table_names_nothing_for_is_still_an_honest_omission`
        // below, which is the case that genuinely has nothing to say.
        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let processes = [
            ProcessObservation {
                command: "zsh".to_owned(),
                ..process(100, "ttys004", None)
            },
            ProcessObservation {
                command: "psql".to_owned(),
                ..process(101, "ttys004", None)
            },
        ];

        let occupants = pane_occupants(&panes, &processes, &[]);

        match occupants.as_slice() {
            [occupant] => {
                assert_eq!(
                    occupant.command, None,
                    "a shell with something running under it names neither honestly"
                );
                assert_eq!(
                    occupant.commands,
                    vec!["zsh".to_owned(), "psql".to_owned()],
                    "and both are kept, because a cast's refusal must name them"
                );
            }
            other => panic!("one entry, carrying both commands: {other:?}"),
        }
    }

    #[test]
    fn a_pane_the_process_table_names_nothing_for_is_still_an_honest_omission() {
        // What the test above used to assert, moved to the case that actually holds it: a
        // pane with no harness, no Card, no command *and* no commands has nothing to say,
        // and a placeholder entry with every field empty would be a second spelling of an
        // absence (`ADR-0017`).
        let panes = [pane(3, None, Some("/w/proj"))];

        let occupants = pane_occupants(&panes, &[], &[]);

        assert!(
            occupants.is_empty(),
            "nothing known about a pane is an omission, never an empty entry: {occupants:?}"
        );
    }

    #[test]
    fn a_card_title_and_a_program_attribution_can_both_be_carried_at_once() {
        // `render::pane_occupant_label` and `describe_pane` decide which wins on screen; the
        // join itself keeps all three facts rather than pre-choosing one.
        let panes = [pane(3, Some("ttys004"), Some("/w/proj"))];
        let processes = [process(100, "ttys004", Some(HarnessKind::ClaudeCode))];
        let cards = [card_at("s-live", "refactor", 3)];

        let occupants = pane_occupants(&panes, &processes, &cards);

        assert_eq!(
            occupants,
            vec![PaneOccupant {
                commands: vec!["claude".to_owned()],
                pane: PaneId::new(3),
                harness: Some(HarnessKind::ClaudeCode),
                card_title: Some("refactor".to_owned()),
                command: Some("claude".to_owned()),
            }]
        );
    }
}

mod hint_decisions {
    //! FIX 9: `hint_decision` is `Shell::hint_is_due`'s whole pure half (`ADR-0005`, "Refusal
    //! hints") — what `HintMode` says about showing a *kind* of refusal in full again, and
    //! whether the seen-set changed answering that (which is exactly when the caller writes
    //! the sidecar, so pinning `changed` here pins "written at most once per kind" too).

    use super::super::{HintKind, HintMode, hint_decision};
    use crate::sidecar::Hints;

    #[test]
    fn once_suppresses_the_second_occurrence_of_the_same_kind() {
        let mut hints = Hints::default();

        let (first_due, first_changed) =
            hint_decision(HintMode::Once, &mut hints, HintKind::CardIsDead);
        assert!(first_due, "the first refusal of a kind must explain itself");
        assert!(first_changed, "seeing a new kind changes the seen-set");

        let (second_due, second_changed) =
            hint_decision(HintMode::Once, &mut hints, HintKind::CardIsDead);
        assert!(
            !second_due,
            "the same kind again must not repeat the remedy"
        );
        assert!(
            !second_changed,
            "an already-seen kind must not write the sidecar again"
        );
    }

    #[test]
    fn once_treats_two_different_kinds_as_two_separate_lessons() {
        let mut hints = Hints::default();
        let (_, first_changed) = hint_decision(HintMode::Once, &mut hints, HintKind::CardIsDead);
        let (second_due, second_changed) =
            hint_decision(HintMode::Once, &mut hints, HintKind::NothingToCall);

        assert!(first_changed);
        assert!(second_due, "a different kind is its own first time");
        assert!(second_changed);
    }

    #[test]
    fn always_never_suppresses() {
        let mut hints = Hints::default();

        for _ in 0..3 {
            let (due, changed) = hint_decision(HintMode::Always, &mut hints, HintKind::CardIsDead);
            assert!(due, "always means always, every single time");
            assert!(
                !changed,
                "always never consults or updates the seen-set at all"
            );
        }
    }

    #[test]
    fn never_always_suppresses() {
        let mut hints = Hints::default();

        for _ in 0..3 {
            let (due, changed) = hint_decision(HintMode::Never, &mut hints, HintKind::CardIsDead);
            assert!(!due, "never means never, every single time");
            assert!(
                !changed,
                "never never consults or updates the seen-set either"
            );
        }
    }

    #[test]
    fn the_seen_set_only_changes_on_the_one_call_that_reports_it() {
        // The production rule this whole type exists to make checkable: `Shell::hint_is_due`
        // writes the sidecar exactly when `changed` is `true`, so an assertion that `changed`
        // is `true` on exactly one of many calls for the same kind *is* the "written exactly
        // once per kind" claim, without needing a real sidecar or a whole `Shell`.
        let mut hints = Hints::default();
        let mut writes = 0;
        for _ in 0..5 {
            let (_, changed) = hint_decision(HintMode::Once, &mut hints, HintKind::CardIsDead);
            if changed {
                writes += 1;
            }
        }
        assert_eq!(writes, 1, "the sidecar must be written exactly once");
    }
}

mod portal_notices {
    //! `portal_designated_summary` and `portal_mode_mismatch_decision` are
    //! `Shell::note_portal_designated`'s and `Shell::note_portal_mode_mismatch_once`'s
    //! whole pure halves — surfacing a Portal designation the shell learned about from
    //! its own sidecar (`gentle portal`, run from outside this process) rather than from a
    //! keystroke, and the one-time reminder that a designated Portal does nothing under
    //! `arrivals.mode = "append-right"`.

    use super::super::{ArrivalMode, portal_designated_summary, portal_mode_mismatch_decision};
    use crate::sidecar::Hints;
    use agentlemancer_core::domain::{HarnessKind, PaneId, TabId, WindowId};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::ports::{PaneObservation, TtyName};
    use agentlemancer_ui::PaneOccupant;
    use std::path::PathBuf;

    fn observed(pane: u64, cwd: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: cwd.map(PathBuf::from),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn a_fresh_designation_names_the_pane_the_way_the_picker_does() {
        // `ADR-0007`: every prose surface that names a pane goes through the same
        // `agentlemancer_ui::describe_pane` the Portal picker uses, not a second, ad hoc rendering.
        let panes = vec![observed(4, Some("/w/agentlemancer"))];

        let summary =
            portal_designated_summary(None, Some(PaneId::new(4)), &panes, &[], Words::Necromancer);

        match summary {
            Some(summary) => {
                assert_eq!(
                    summary.full,
                    "portal set: the pane in /w/agentlemancer (pane 4)"
                );
                assert_eq!(
                    summary.compact, "portal set: pane 4",
                    "the compact tier spends the description, never the news (`ADR-0007`)"
                );
            }
            None => panic!("a fresh designation must be reported"),
        }
    }

    #[test]
    fn a_fresh_designation_names_the_occupant_too_when_one_is_known() {
        let panes = vec![observed(4, Some("/w/agentlemancer"))];
        let occupants = vec![PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(4),
            harness: Some(HarnessKind::ClaudeCode),
            card_title: None,
            command: None,
        }];

        let summary = portal_designated_summary(
            None,
            Some(PaneId::new(4)),
            &panes,
            &occupants,
            Words::Necromancer,
        );

        match summary {
            Some(summary) => assert_eq!(
                summary.full,
                "portal set: your claude-code pane in /w/agentlemancer (pane 4)"
            ),
            None => panic!("a fresh designation must be reported"),
        }
    }

    #[test]
    fn a_fresh_designation_still_names_the_pane_when_nothing_was_observed() {
        let summary =
            portal_designated_summary(None, Some(PaneId::new(4)), &[], &[], Words::Necromancer);

        match summary {
            Some(summary) => assert_eq!(
                summary.full, "portal set: pane 4",
                "a pane not yet in any listing is an honest omission, never a guessed one"
            ),
            None => panic!("a fresh designation must be reported"),
        }
    }

    #[test]
    fn the_same_portal_seen_again_says_nothing() {
        // The ordinary case, every ~1s tick: nothing changed, so nothing is said.
        let summary = portal_designated_summary(
            Some(PaneId::new(4)),
            Some(PaneId::new(4)),
            &[],
            &[],
            Words::Necromancer,
        );

        assert_eq!(summary, None);
    }

    #[test]
    fn a_designation_this_shell_made_itself_says_nothing_the_next_tick() {
        // `Shell::designate_portal` (the `p` picker) updates `self.portal.pane` in memory before
        // the sidecar is ever re-read, so by the time `pass` captures `previous` it already
        // equals the picker's own choice — no second flash on top of the picker's own.
        let summary = portal_designated_summary(
            Some(PaneId::new(7)),
            Some(PaneId::new(7)),
            &[],
            &[],
            Words::Necromancer,
        );

        assert_eq!(summary, None);
    }

    #[test]
    fn no_portal_designated_says_nothing() {
        let summary = portal_designated_summary(None, None, &[], &[], Words::Necromancer);

        assert_eq!(summary, None);
    }

    #[test]
    fn a_new_designation_over_an_old_one_still_speaks() {
        let summary = portal_designated_summary(
            Some(PaneId::new(4)),
            Some(PaneId::new(9)),
            &[],
            &[],
            Words::Necromancer,
        );

        match summary {
            Some(summary) => assert_eq!(summary.full, "portal set: pane 9"),
            None => panic!("a fresh designation must be reported"),
        }
    }

    #[test]
    fn the_mismatch_notice_is_due_once_when_a_portal_is_set_and_the_mode_is_append_right() {
        let mut hints = Hints::default();

        let (first_due, first_changed) = portal_mode_mismatch_decision(
            Some(PaneId::new(4)),
            ArrivalMode::AppendRight,
            &mut hints,
        );
        assert!(first_due, "the first tick with a mismatch must say so");
        assert!(
            first_changed,
            "seeing it for the first time changes the seen-set"
        );

        let (second_due, second_changed) = portal_mode_mismatch_decision(
            Some(PaneId::new(4)),
            ArrivalMode::AppendRight,
            &mut hints,
        );
        assert!(
            !second_due,
            "the same standing mismatch is not re-announced"
        );
        assert!(
            !second_changed,
            "an already-seen mismatch never writes the sidecar again"
        );
    }

    #[test]
    fn no_portal_designated_is_never_a_mismatch() {
        let mut hints = Hints::default();

        let (due, changed) =
            portal_mode_mismatch_decision(None, ArrivalMode::AppendRight, &mut hints);

        assert!(!due);
        assert!(!changed);
    }

    #[test]
    fn portal_mode_is_never_a_mismatch() {
        let mut hints = Hints::default();

        let (due, changed) =
            portal_mode_mismatch_decision(Some(PaneId::new(4)), ArrivalMode::Portal, &mut hints);

        assert!(!due, "the config already agrees with the designation");
        assert!(!changed);
    }
}

mod repo_root_for {
    //! `Shell::repo_root_for`'s three-way answer (review findings M6/M-d):
    //! `RepoRoot::Unknown` the moment any
    //! ancestor's own `git` probe errors, distinct from every ancestor definitively
    //! answering "not a repository" (`RepoRoot::NotARepository`) — no test pinned the
    //! `Unknown` arm before this one.

    use super::super::Shell;
    use agentlemancer_event_log::EventLog;
    use agentlemancer_store::Store;
    use std::path::PathBuf;
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    /// A `Shell` whose `git` probe points at a binary that cannot exist — every
    /// `RepoProbe::resolve` call this run makes therefore answers
    /// `Err(RepoProbeError::Unavailable)`, the shape `repo_root_for` reads as `unresolved`.
    /// Every other port is faked or emptied, since this fixture is about that one field
    /// alone.
    fn shell_over(data_dir: PathBuf) -> Shell {
        let store = match Store::open(data_dir.clone()) {
            Ok(store) => store,
            Err(error) => panic!("a fresh temp store must open, got {error:?}"),
        };
        let log = match EventLog::open(store.events_root()) {
            Ok(log) => log,
            Err(error) => panic!("a fresh temp event log must open, got {error:?}"),
        };
        Shell::for_test(crate::run::TestParts {
            ports: crate::run::TestParts::quiet_ports(&data_dir),
            store,
            log,
            data_dir,
        })
    }

    #[test]
    fn a_git_probe_that_errors_on_every_ancestor_answers_unknown_not_not_a_repository() {
        let dir = temp();
        let shell = shell_over(dir.path().to_path_buf());

        let root = shell.repo_root_for(std::path::Path::new("/no/such/folder/at/all"));

        assert_eq!(
            root,
            agentlemancer_core::plan::RepoRoot::Unknown,
            "a git-unavailable probe on every ancestor is not the same claim as every \
                 ancestor answering \"not a repository\" — M6 gave the two claims separate \
                 representations, and this pins the honest one being chosen"
        );
    }
}
