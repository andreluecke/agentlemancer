//! The shell's half of the motion contract (`ADR-0054`): which scripted outcomes
//! earn an effect, and that every cancellation is decided before the paint and leaves no producer.
//!
//! Inline under `run` because it drives `Shell`'s private fields; built on
//! [`super::preview_lane_tests::Rig`] (the real shell and gather worker over a `FakeMux`, a wake
//! channel in the test's hand) with the presentation switched to immersive and the motion gate
//! open. Every outcome case runs `Shell::act` whole — `plan`, `execute_all`, `queue_effects`,
//! `settle_undo_slot` — over the scripted mux; none builds a `Batch` by hand.

use std::sync::Arc;
use std::time::Duration;

use agentlemancer_core::domain::{CardId, ChamberId, HarnessKind, InertText, PaneId, Placement};
use agentlemancer_core::plan::{Intent, LandingChoice};
use agentlemancer_core::ports::fakes::{FakeProcessTable, MuxCall};
use agentlemancer_core::ports::{MuxError, TerminateError};
use agentlemancer_core::preview::PreviewCommand;
use agentlemancer_store::Store;
use agentlemancer_ui::{
    Animation, EffectKind, KeyCode, KeyEvent, KeyModifiers, PaneFocus, ThemeMode,
};
use tempfile::TempDir;

use super::github_lane_tests::until;
use super::preview_lane_tests::{Agent, Rig, WIDE, card, draw_frame_into};
use super::{EffectWatch, SHAKE_FRAMES};
use crate::config::ArrivalMode;
use crate::poll::{self, Wake};
use crate::preview_lane::{LaneInput, PreviewLane};
use crate::test_doubles::StubAdapter;

/// How a case scripts the mux before the action.
type Script = Box<dyn Fn(&Rig)>;

/// One partial-arrival case: its words, whether it rotates through the Portal, its mux script and
/// the action it runs.
type Case<'a> = (&'a str, bool, Script, fn(&mut Outcomes));

/// One cancellation: its words and what causes it.
type Cause<'a> = (&'a str, fn(&mut Rig));

/// The pane every scripted spawn reports.
const NEWCOMER: u64 = 42;

/// The pane of the fixture's live agent, and the Portal the rotation cases designate.
const LIVE_PANE: u64 = 5;

fn timestamp_now() -> agentlemancer_core::domain::Timestamp {
    crate::clock::now()
}

/// Opens the motion surface on `rig`'s shell — immersive, animation on, focused, no overlay — at
/// `WIDE`, and draws once so the frame about to be painted has been settled (`drawn_cards`,
/// `settled_size`).
fn open_the_surface(rig: &mut Rig) {
    let shell = &mut rig.shell;
    shell.ui.set_mode(ThemeMode::Immersive);
    shell.ui.set_animation(Animation::On);
    shell.ui.set_focus(PaneFocus::Focused);
    shell.record_terminal_size(Some(WIDE));
    shell.ui.set_clock(timestamp_now());
    if let Err(error) = draw_frame_into(shell, WIDE, false) {
        panic!("the fixture's first frame must draw: {error:?}");
    }
}

/// A shake's producer that never beats within a test (an hour between beats) but is a real
/// [`poll::Stopper`] thread: it is *there* to be stopped, and it cannot end the shake by itself.
fn hold_a_shake(rig: &mut Rig) {
    rig.shell.ui.start_shake(card("a"));
    rig.shell.shake_stop = Some(poll::spawn_shake(
        rig.sender.clone(),
        SHAKE_FRAMES,
        Duration::from_secs(3600),
    ));
}

/// A frame later than any settled one, drawn through the production seam.
fn draw(rig: &mut Rig) {
    let size = rig.size.get();
    if let Err(error) = draw_frame_into(&mut rig.shell, size, false) {
        panic!("the frame must draw: {error:?}");
    }
}

// ---- outcomes: what each scripted action earns ----------------------------------------------

/// The immersive fixture the outcome cases run `Shell::act` on.
struct Outcomes {
    rig: Rig,
    /// A real folder: Rule S asks the filesystem for it.
    folder: TempDir,
}

impl Outcomes {
    /// A live agent (pane 5) and a Dead Session, the scripted mux behind the shell's own ports, an
    /// adapter for Claude Code and — when `rotation` — Portal arrivals through pane 5.
    fn new(rotation: bool) -> Self {
        let mut rig = Rig::new(&[
            Agent::live("a", LIVE_PANE),
            Agent {
                session: "dead",
                pane: 9,
                listed: false,
                running: false,
            },
        ]);
        rig.tick();
        open_the_surface(&mut rig);
        rig.mux.set_spawned_pane(PaneId::new(NEWCOMER));
        rig.shell.ports.mux = Box::new(Arc::clone(&rig.mux));
        rig.shell.ports.adapters = vec![Box::new(StubAdapter::new(HarnessKind::ClaudeCode))];
        let folder = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        match rig
            .shell
            .derived
            .cards
            .iter_mut()
            .find(|found| found.id == card("dead"))
        {
            Some(dead) => dead.folder = folder.path().to_path_buf(),
            None => panic!("the fixture's Dead Session is a Card"),
        }
        if rotation {
            rig.shell.config.arrivals.mode = ArrivalMode::Portal;
            rig.shell.designate_portal(PaneId::new(LIVE_PANE));
            assert_eq!(
                rig.shell.validated_portal().pane(),
                Some(PaneId::new(LIVE_PANE)),
                "the fixture's Portal validates against this tick's panes"
            );
        }
        Self { rig, folder }
    }

    fn summon(&mut self) {
        let folder = self.folder.path().to_path_buf();
        self.rig.shell.act(Intent::Summon {
            harness: HarnessKind::ClaudeCode,
            folder,
            placement: Placement::SplitRight,
        });
    }

    fn resurrect(&mut self) {
        self.rig.shell.act(Intent::Resurrect {
            card: card("dead"),
            placement: Placement::SplitRight,
            confirmed: false,
        });
    }

    fn landing(&mut self, titled: bool) {
        let chamber = ChamberId::new(self.folder.path().to_path_buf());
        self.rig.shell.act(Intent::SummonWithChamber {
            harness: HarnessKind::ClaudeCode,
            chamber,
            title: titled.then(|| InertText::from_untrusted("ψ work")),
            landing: LandingChoice::NewTab,
        });
    }

    fn slay(&mut self) {
        self.rig.shell.act(Intent::Slay {
            card: card("a"),
            confirmed: true,
        });
    }

    /// The effects the shell is waiting to start.
    fn queued(&self) -> Vec<(EffectKind, EffectWatch)> {
        self.rig
            .shell
            .pending_effects
            .iter()
            .map(|pending| (pending.kind, pending.watch.clone()))
            .collect()
    }

    /// Whether the mux was asked to start a pane at all: the control that a case's empty queue is
    /// not an action that never ran.
    fn spawned(&self) -> bool {
        self.rig
            .mux
            .calls()
            .iter()
            .any(|call| matches!(call, MuxCall::Spawn(_) | MuxCall::SpawnIntoPortal { .. }))
    }

    fn notices_stand(&self) -> bool {
        !self.rig.shell.action_failures.is_empty()
    }
}

#[test]
fn a_whole_summon_resurrect_and_landing_each_queue_exactly_one_effect_for_the_newcomer() {
    let newcomer = EffectWatch::Pane(PaneId::new(NEWCOMER));

    let mut fresh = Outcomes::new(false);
    fresh.summon();
    assert!(fresh.spawned());
    assert_eq!(fresh.queued(), vec![(EffectKind::Summon, newcomer.clone())]);
    assert!(
        !fresh.notices_stand(),
        "a whole Summon says nothing is wrong"
    );

    let mut resumed = Outcomes::new(false);
    resumed.resurrect();
    assert!(resumed.spawned());
    assert_eq!(
        resumed.queued(),
        vec![(EffectKind::Resurrect, newcomer.clone())]
    );

    let mut rotated = Outcomes::new(true);
    rotated.summon();
    assert!(rotated.spawned());
    assert_eq!(
        rotated.queued(),
        vec![(EffectKind::Summon, newcomer.clone())],
        "a clean rotation through the Portal is a whole arrival"
    );
    assert!(!rotated.notices_stand());

    let mut landed = Outcomes::new(false);
    landed.landing(true);
    assert!(landed.spawned());
    assert_eq!(landed.queued(), vec![(EffectKind::Summon, newcomer)]);
    assert!(!landed.notices_stand());
}

#[test]
fn a_partial_arrival_queues_no_effect_and_its_notice_stands() {
    let unactivated = || MuxError::ArrivedButNotActivated {
        newcomer: NEWCOMER,
        reason: "the mux refused the activation".to_owned(),
    };
    let banish_failed = || MuxError::BanishFailedAfterArrival {
        newcomer: NEWCOMER,
        occupant: LIVE_PANE,
        reason: "the Shadowrealm refused".to_owned(),
    };
    let cases: Vec<Case> = vec![
        (
            "a fresh spawn that arrived but was not activated",
            false,
            Box::new(move |rig| rig.mux.fail_next_spawn(unactivated())),
            Outcomes::summon,
        ),
        (
            "a rotation that arrived but was not activated",
            true,
            Box::new(move |rig| rig.mux.fail_next_portal_arrival(unactivated())),
            Outcomes::summon,
        ),
        (
            "a rotation whose Banish failed after the arrival",
            true,
            Box::new(move |rig| rig.mux.fail_next_portal_arrival(banish_failed())),
            Outcomes::summon,
        ),
        (
            "a Resurrect rotation whose Banish failed after the arrival",
            true,
            Box::new(move |rig| rig.mux.fail_next_portal_arrival(banish_failed())),
            Outcomes::resurrect,
        ),
        (
            "a Resurrect that arrived but was not activated",
            false,
            Box::new(move |rig| rig.mux.fail_next_spawn(unactivated())),
            Outcomes::resurrect,
        ),
        (
            "the Portal gone: the fallback append",
            true,
            Box::new(|rig| {
                rig.mux
                    .fail_next_portal_arrival(MuxError::MoveTargetUnresolved {
                        expected: "the Portal pane".to_owned(),
                        found: "no such pane".to_owned(),
                    });
            }),
            Outcomes::summon,
        ),
        (
            "a landing whose tab title could not be set",
            false,
            Box::new(|rig| {
                rig.mux.fail_next_set_tab_title(MuxError::CommandFailed {
                    argv: vec!["set-tab-title".to_owned()],
                    stderr: "refused".to_owned(),
                });
            }),
            |outcomes| outcomes.landing(true),
        ),
        (
            "a landing that arrived but was not activated",
            false,
            Box::new(move |rig| rig.mux.fail_next_spawn(unactivated())),
            |outcomes| outcomes.landing(false),
        ),
    ];
    for (why, rotation, script, act) in cases {
        let mut outcomes = Outcomes::new(rotation);
        script(&outcomes.rig);
        act(&mut outcomes);
        assert!(
            outcomes.spawned(),
            "{why}: a pane was really asked for, so an empty queue is a decision"
        );
        assert_eq!(
            outcomes.queued(),
            Vec::new(),
            "{why}: a partial arrival earns no success animation"
        );
        assert!(
            outcomes.notices_stand(),
            "{why}: what went wrong is still said"
        );
    }
}

#[test]
fn a_refused_or_failed_start_and_a_slay_that_did_not_deliver_queue_no_effect() {
    // A folder that is not there: Rule S refuses before any mux call.
    let mut refused = Outcomes::new(false);
    if let Err(error) = std::fs::remove_dir_all(refused.folder.path()) {
        panic!("remove the Summon's folder: {error:?}");
    }
    refused.summon();
    assert!(!refused.spawned(), "the refusal never reached the mux");
    assert_eq!(refused.queued(), Vec::new());

    // The mux refuses the spawn outright: no newcomer.
    let mut failed = Outcomes::new(false);
    failed.rig.mux.fail_next_spawn(MuxError::CommandFailed {
        argv: vec!["spawn".to_owned()],
        stderr: "no such pane".to_owned(),
    });
    failed.summon();
    assert!(failed.spawned());
    assert_eq!(
        failed.queued(),
        Vec::new(),
        "a refused spawn has no newcomer"
    );

    // A Slay whose signal was not delivered, then the control: the same Slay delivered.
    let mut undelivered = Outcomes::new(false);
    let processes = FakeProcessTable::new();
    processes.fail_next_terminate(TerminateError::Refused {
        argv: vec!["kill".to_owned()],
        stderr: "no such process".to_owned(),
    });
    undelivered.rig.shell.ports.processes = Box::new(processes);
    undelivered.slay();
    assert_eq!(
        undelivered.queued(),
        Vec::new(),
        "a failed Slay earns nothing"
    );
    assert!(undelivered.notices_stand());

    let mut whole = Outcomes::new(false);
    whole.slay();
    assert_eq!(
        whole.queued(),
        vec![(EffectKind::Slay, EffectWatch::Dead(card("a")))],
        "a delivered Slay waits to see its Card Dead"
    );
}

/// The Card the Bury cases act on, whose rows the settled frame holds.
fn buried_card() -> CardId {
    card("a")
}

#[test]
fn a_saved_bury_starts_its_departure_and_an_unsaved_one_none() {
    let mut saved = Outcomes::new(false);
    saved.rig.shell.act(Intent::Bury {
        card: buried_card(),
    });
    saved.rig.shell.ui.set_clock(timestamp_now());
    assert!(!saved.rig.shell.tracking_unsaved, "the control saved");
    assert_eq!(
        saved
            .rig
            .shell
            .ui
            .effect_of(&buried_card())
            .map(|(kind, _)| kind),
        Some(EffectKind::Bury),
        "a Bury that reached state.json departs"
    );

    let mut unsaved = Outcomes::new(false);
    let elsewhere = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
    let root = elsewhere.path().join("store");
    unsaved.rig.shell.store =
        Store::open(root.clone()).unwrap_or_else(|error| panic!("a store must open: {error:?}"));
    if let Err(error) = std::fs::remove_dir_all(&root) {
        panic!("remove the store's own directory: {error:?}");
    }
    unsaved.rig.shell.act(Intent::Bury {
        card: buried_card(),
    });
    unsaved.rig.shell.ui.set_clock(timestamp_now());
    assert!(
        unsaved.rig.shell.tracking_unsaved,
        "the save failed: memory is ahead of disk"
    );
    assert_eq!(
        unsaved.rig.shell.ui.effect_of(&buried_card()),
        None,
        "a Bury that did not reach state.json leaves nothing to depart"
    );
}

// ---- cancellation: decided before the paint, no producer left -------------------------------

/// A running shake with its producer, an effect on the same Card, and the control that both are
/// live on the settled frame.
fn motion_running() -> Rig {
    let mut rig = Rig::new(&[Agent::live("a", LIVE_PANE)]);
    rig.tick();
    open_the_surface(&mut rig);
    hold_a_shake(&mut rig);
    rig.shell
        .ui
        .start_effect(card("a"), EffectKind::Summon, timestamp_now());
    rig.shell.ui.set_clock(timestamp_now());
    draw(&mut rig);
    assert!(
        rig.shell.ui.shake().is_some(),
        "the control: the shake runs"
    );
    assert!(
        rig.shell.shake_stop.is_some(),
        "the control: its producer runs"
    );
    assert!(
        rig.shell.ui.effect_of(&card("a")).is_some(),
        "the control: the effect runs on the settled frame"
    );
    rig
}

#[test]
fn a_cancelled_shake_stops_its_producer_and_a_queued_beat_draws_nothing() {
    let causes: [Cause; 3] = [
        ("focus lost", |rig| {
            rig.serve(Wake::Focus(PaneFocus::Unfocused));
        }),
        ("an overlay", |rig| {
            rig.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
        }),
        ("a resize", |rig| {
            rig.size.set((120, 40));
            rig.shell.record_terminal_size(Some((120, 40)));
            rig.nudge();
        }),
    ];
    for (why, cause) in causes {
        let mut rig = motion_running();
        cause(&mut rig);
        assert!(rig.shell.ui.shake().is_none(), "{why}: the shake is gone");
        assert!(
            rig.shell.shake_stop.is_none(),
            "{why}: its producer is stopped and joined, not left to run out"
        );
        assert_eq!(
            rig.shell.ui.effect_of(&card("a")),
            None,
            "{why}: the effect is gone with it"
        );

        // A beat that was already queued when the shake ended finds nothing to advance, starts no
        // producer and changes no state the next frame would draw.
        assert!(rig.sender.send(Wake::Shake).is_ok());
        let before = rig.shell.ui.clone();
        rig.serve(Wake::Shake);
        assert!(rig.shell.ui.shake().is_none(), "{why}: no shake came back");
        assert!(
            rig.shell.shake_stop.is_none(),
            "{why}: no producer came back"
        );
        assert!(
            rig.shell.ui == before,
            "{why}: a stale beat changes nothing a frame would show"
        );
    }
}

/// The preview lane the rig's shell runs.
fn preview_lane(rig: &Rig) -> Option<&PreviewLane> {
    rig.shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.preview.as_ref())
}

/// Ends the preview lane behind the shell's back, so the next drawn frame's lane reconcile sees it
/// gone and the frame is drawn again from the new facts (R34).
fn end_the_preview_lane(rig: &Rig) {
    let Some(sender) = preview_lane(rig).map(PreviewLane::sender) else {
        panic!("the rig runs a preview lane");
    };
    assert!(
        sender
            .send(LaneInput::command(PreviewCommand::Shutdown))
            .is_ok()
    );
    until("the preview lane to end", || {
        preview_lane(rig).is_some_and(PreviewLane::is_finished)
    });
}

#[test]
fn settle_runs_before_every_draw_including_the_redraw_after_a_lane_reconcile() {
    let mut rig = motion_running();
    end_the_preview_lane(&rig);
    // The surface closes (focus lost) before the next frame: nothing may be painted of the motion.
    rig.shell.ui.set_focus(PaneFocus::Unfocused);

    let size = rig.size.get();
    let settles = || super::SETTLES_BEFORE_PAINT.with(std::cell::Cell::get);
    let settled_before = settles();
    let mut seen = Vec::new();
    let result = rig.shell.draw_then_reconcile(|shell| {
        seen.push((
            shell.ui.shake().is_some(),
            shell.ui.effect_of(&card("a")).is_some(),
            shell.shake_stop.is_some(),
            settles() - settled_before,
        ));
        Ok(agentlemancer_ui::render::drawn_frame(
            &shell.ui_view(),
            &shell.ui,
            size.0,
            size.1,
        ))
    });
    assert!(result.is_ok());
    assert_eq!(
        seen,
        vec![(false, false, false, 1), (false, false, false, 2)],
        "the lane seen gone redraws the frame, and each of the two draws found the surface \
         already settled — one settle before the first, a second before the redraw — with no \
         shake, no effect and no producer"
    );
}

#[test]
fn an_unreadable_terminal_size_cancels_every_live_motion() {
    let mut rig = motion_running();
    // The control: the same size read again cancels nothing.
    rig.shell.record_terminal_size(Some(WIDE));
    rig.shell.settle_before_paint();
    assert!(rig.shell.ui.shake().is_some());
    assert!(rig.shell.ui.effect_of(&card("a")).is_some());

    rig.shell.record_terminal_size(None);
    assert_eq!(
        rig.shell.ui.frame_size(),
        Some((0, 0)),
        "an unreadable terminal size is (0, 0)"
    );
    rig.shell.settle_before_paint();
    assert!(rig.shell.ui.shake().is_none(), "the shake ended");
    assert!(rig.shell.shake_stop.is_none(), "and its producer stopped");
    assert_eq!(
        rig.shell.ui.effect_of(&card("a")),
        None,
        "no row is placed in a frame with no size, so no effect survives it"
    );
}
