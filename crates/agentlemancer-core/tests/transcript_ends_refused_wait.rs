//! bugfix-2 acceptance 4, D7 — a refused Claude permission reads Idle (`refused`); Rule Tr
//! (`ADR-0040`).
//!
//! No Claude Code hook fires when the operator dismisses a permission dialog (measured on 2.1.303).
//! Claude Code's own transcript (its refusal
//! ending) and the status file of every live process (`idle`), both stamped after the newest
//! hook, together end that Waiting — `Idle`, never Done. Either alone ends nothing. Each case
//! below is a measured event sequence.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionListing, SkippedSession, StateReason, TabId,
    TickId, Timestamp, TrackingState, WindowId,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    ActivityHint, DEFAULT_WORKSPACE, Evidence, FocusReading, HarnessObservation, HarnessReach,
    PaneObservation, Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{
    ATTENTION_VALIDITY_MILLIS, PortReach, Reach, Reached, Reconciled, RuleTrVerdict,
    STATE_SIGNAL_VALIDITY_MILLIS, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::{Gate, Matcher, Region, Rule, RuleOutcome, RuleSet};
use agentlemancer_core::screen::ScreenObservation;
use agentlemancer_core::tick_schedule::SampleReach;

/// The tick's wall clock in every world here.
const NOW: i64 = 1_000_000_000_000;
/// A second Claude Code process of the same Session (a status file of its own).
const OTHER_PID: u32 = 5555;

mod support;

use support::{PANE, PID, PROJ, TAB, card, claude, event, process};

const fn ago(millis: i64) -> i64 {
    NOW - millis
}

fn tty_of(pane_id: u64) -> String {
    format!("ttys{pane_id:03}")
}

/// One pane, as `wezterm cli list` reports it.
fn pane(id: u64, title: Option<&str>) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(TAB),
        window: WindowId::new(1),
        workspace: DEFAULT_WORKSPACE.to_owned(),
        cwd: Some(PathBuf::from(PROJ)),
        tty: Some(TtyName::new(tty_of(id))),
        tab_title: None,
        is_active: false,
        is_zoomed: false,
        pane_title: title.map(str::to_owned),
    }
}

/// One tick's world: Sessions on panes, their hooks, and the extra signals and unreadable
/// entries a harness's store reported.
struct World {
    now: i64,
    /// `(card, pane, pid)`: catalogued, running on its pane's tty.
    sessions: Vec<(CardId, u64, u32)>,
    /// Whether each Session's own pid is named by a readable status file (`Evidence::Process`).
    status_file_names_pid: bool,
    panes: Vec<PaneObservation>,
    processes: Vec<ProcessObservation>,
    events: FoldedEvents,
    signals: Vec<(HarnessKind, SessionSignal)>,
    skipped: Vec<SkippedSession>,
    screens: Vec<ScreenObservation>,
    attended: Vec<CardId>,
    tracking: TrackingState,
    rules: RuleSet,
}

impl World {
    fn new(sessions: &[(CardId, u64, u32)]) -> Self {
        let mut panes = Vec::new();
        let mut processes = Vec::new();
        for (id, pane_id, pid) in sessions {
            panes.push(pane(*pane_id, Some("✳ Claude Code")));
            let command = match id.harness {
                HarnessKind::ClaudeCode => "claude",
                HarnessKind::Opencode => "opencode",
                HarnessKind::Omp => "omp",
            };
            processes.push(process(*pid, &tty_of(*pane_id), Some(id.harness), command));
        }
        Self {
            now: NOW,
            sessions: sessions.to_vec(),
            status_file_names_pid: true,
            panes,
            processes,
            events: FoldedEvents::new(),
            signals: Vec::new(),
            skipped: Vec::new(),
            screens: Vec::new(),
            attended: Vec::new(),
            tracking: TrackingState::default(),
            rules: RuleSet::new(Vec::new()),
        }
    }

    /// The ordinary single Claude Code Session `s1` on pane 1.
    fn one_claude() -> Self {
        Self::new(&[(claude("s1"), PANE, PID)])
    }

    fn id(&self) -> CardId {
        self.sessions[0].0.clone()
    }

    /// `kind` for the first Session, from its own pane.
    fn hook(&mut self, kind: &str, at: i64, position: u64) {
        let (id, pane_id, _) = self.sessions[0].clone();
        self.events.absorb(event(&id, kind, at, position, pane_id));
    }

    /// A hook carrying the wire's `note` (a `Notification`'s kind) or `tool` (a `PreToolUse`'s).
    fn hook_with(
        &mut self,
        kind: &str,
        at: i64,
        position: u64,
        note: Option<&str>,
        tool: Option<&str>,
    ) {
        let (id, pane_id, _) = self.sessions[0].clone();
        let mut hook = event(&id, kind, at, position, pane_id);
        hook.note = note.map(str::to_owned);
        hook.tool = tool.map(str::to_owned);
        self.events.absorb(hook);
    }

    fn signal(&mut self, source: SignalSource, at: i64, evidence: Evidence) {
        let id = self.id();
        self.signals.push((
            id.harness,
            SessionSignal {
                session: id.session,
                source,
                observed_at: Some(Timestamp::new(at)),
                evidence,
            },
        ));
    }

    /// The transcript's refusal ending, stamped `at` by its marker record.
    fn refusal(&mut self, at: i64) {
        self.signal(SignalSource::Transcript, at, Evidence::RefusalEndedTurn);
    }

    /// `pid`'s status file says `idle` since `at` — its unrecognized hint, and its `IdleSince`.
    fn idle_status(&mut self, pid: u32, at: i64) {
        self.status(pid, "idle", at);
        self.signal(
            SignalSource::StatusFile,
            at,
            Evidence::IdleSince { pid: Pid::new(pid) },
        );
    }

    /// `pid`'s status file says `status` (and names `pid`), with no `IdleSince`.
    fn status(&mut self, pid: u32, status: &str, at: i64) {
        self.signal(
            SignalSource::StatusFile,
            at,
            Evidence::Process { pid: Pid::new(pid) },
        );
        self.signal(
            SignalSource::StatusFile,
            at,
            Evidence::Activity(ActivityHint::Unrecognized {
                found: status.to_owned(),
            }),
        );
    }

    fn snapshot(&self) -> TickSnapshot {
        let mut programs: BTreeMap<HarnessKind, HarnessObservation> = BTreeMap::new();
        let observation = |harness: HarnessKind| HarnessObservation {
            harness,
            at: Timestamp::new(self.now),
            reach: HarnessReach::Read,
            sessions: Vec::new(),
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        };
        for (id, _pane, pid) in &self.sessions {
            let entry = programs
                .entry(id.harness)
                .or_insert_with(|| observation(id.harness));
            entry.sessions.push(SessionListing {
                id: id.clone(),
                title: id.session.as_str().to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(PROJ),
                last_active: Some(Timestamp::new(self.now)),
            });
            if self.status_file_names_pid {
                entry.signals.push(SessionSignal {
                    session: id.session.clone(),
                    source: SignalSource::StatusFile,
                    observed_at: Some(Timestamp::new(self.now - 1_000)),
                    evidence: Evidence::Process {
                        pid: Pid::new(*pid),
                    },
                });
            }
        }
        for (harness, signal) in &self.signals {
            programs
                .entry(*harness)
                .or_insert_with(|| observation(*harness))
                .signals
                .push(signal.clone());
        }
        for skip in &self.skipped {
            programs
                .entry(skip.harness)
                .or_insert_with(|| observation(skip.harness))
                .skipped
                .push(skip.clone());
        }
        TickSnapshot {
            tick: TickId::new(7),
            now: Timestamp::new(self.now),
            panes: self.panes.clone(),
            panes_reach: PortReach::Read,
            processes: self.processes.clone(),
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: programs.into_values().collect(),
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: LineageResolution::default(),
            screens: self.screens.clone(),
            focus: FocusReading::NoClients,
            attended: self
                .attended
                .iter()
                .map(|card| Reached {
                    card: card.clone(),
                    by: Reach::Jump,
                })
                .collect(),
            // Done possible: no restart watermark holds any edge back.
            delivery_watermark: Some(BTreeMap::new()),
            plain_folders: BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    /// One reconcile; the world's tracking becomes the result's, as the shell's loop does.
    fn tick(&mut self) -> Reconciled {
        let outcome = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &self.rules,
        );
        self.tracking = outcome.tracking.clone();
        outcome
    }

    /// The shell's two-pass tick, the second pass over `screens`, merged as `run.rs` merges.
    fn two_pass(&mut self, screens: Vec<ScreenObservation>) -> Reconciled {
        let first = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &self.rules,
        );
        self.screens = screens;
        let second = reconcile(
            &self.snapshot(),
            &self.events,
            first.tracking.clone(),
            &self.rules,
        );
        let merged = first.merge(second);
        self.tracking = merged.tracking.clone();
        merged
    }
}

fn reading(outcome: &Reconciled, id: &CardId) -> Option<(CardState, StateReason)> {
    outcome
        .derived
        .cards
        .iter()
        .find(|card| &card.id == id)
        .map(|card| (card.state, card.reason))
}

fn verdict(outcome: &Reconciled, id: &CardId) -> Option<RuleTrVerdict> {
    outcome.refusals.get(id).map(|reading| reading.verdict)
}

const IDLE_REFUSED: Option<(CardState, StateReason)> =
    Some((CardState::Idle, StateReason::RequestRefused));

fn waiting(outcome: &Reconciled, id: &CardId) -> bool {
    reading(outcome, id).is_some_and(|(state, _)| state == CardState::Waiting)
}

/// Run 1's hooks: `UserPromptSubmit`, `PermissionRequest`, then the 6 s `permission_prompt`
/// Notification — the newest event, stamped `ago(20 s)`.
fn run_1_hooks(world: &mut World) {
    world.hook("UserPromptSubmit", ago(32_000), 1);
    world.hook_with("PermissionRequest", ago(26_000), 2, None, Some("Bash"));
    world.hook_with(
        "Notification",
        ago(20_000),
        3,
        Some("permission_prompt"),
        None,
    );
}

/// Both of Claude Code's records after Esc: the refusal at `ago(3 s)`, `idle` 42 ms later.
fn both_records(world: &mut World) {
    world.refusal(ago(3_000));
    world.idle_status(PID, ago(2_958));
}

fn refused_run_1() -> World {
    let mut world = World::one_claude();
    run_1_hooks(&mut world);
    both_records(&mut world);
    world
}

// ---- the measured refusals ---------------------------------------------------------------------

#[test]
fn a_refused_bash_permission_reads_idle_not_done() {
    // Red at the base: the hooks alone read Waiting, and nothing ends it.
    let mut before = World::one_claude();
    run_1_hooks(&mut before);
    let id = before.id();
    assert!(waiting(&before.tick(), &id));

    let mut world = refused_run_1();
    let outcome = world.tick();
    assert_eq!(reading(&outcome, &id), IDLE_REFUSED);
    assert_eq!(verdict(&outcome, &id), Some(RuleTrVerdict::Applied));
    let card = outcome.derived.cards.iter().find(|card| card.id == id);
    assert_eq!(
        card.and_then(|card| card.cause),
        None,
        "an Idle carries no cause"
    );

    // Looked at, and looked at again: still Idle, never Done — a refused turn did not finish.
    world.attended = vec![id.clone()];
    assert_eq!(reading(&world.tick(), &id), IDLE_REFUSED);
    world.attended.clear();
    assert_eq!(reading(&world.tick(), &id), IDLE_REFUSED);
}

#[test]
fn a_refused_question_and_a_refused_plan_read_idle() {
    // Run 6: `PreToolUse(AskUserQuestion)` and its `PermissionRequest`, then Esc.
    let mut question = World::one_claude();
    question.hook("UserPromptSubmit", ago(30_000), 1);
    question.hook_with("PreToolUse", ago(25_000), 2, None, Some("AskUserQuestion"));
    question.hook_with(
        "PermissionRequest",
        ago(24_990),
        3,
        None,
        Some("AskUserQuestion"),
    );
    both_records(&mut question);
    let id = question.id();
    assert_eq!(reading(&question.tick(), &id), IDLE_REFUSED);

    // Run 7: `PermissionRequest(ExitPlanMode)`, then Esc.
    let mut plan = World::one_claude();
    plan.hook("UserPromptSubmit", ago(30_000), 1);
    plan.hook_with(
        "PermissionRequest",
        ago(25_000),
        2,
        None,
        Some("ExitPlanMode"),
    );
    both_records(&mut plan);
    assert_eq!(reading(&plan.tick(), &id), IDLE_REFUSED);
}

// ---- what keeps the Waiting --------------------------------------------------------------------

#[test]
fn a_queued_subagent_dialog_keeps_waiting() {
    // Run 9: the main transcript ends exactly as run 1's, and the status file stays `waiting`.
    let mut world = World::one_claude();
    run_1_hooks(&mut world);
    world.refusal(ago(3_000));
    world.status(PID, "waiting", ago(20_100));
    let id = world.id();
    let outcome = world.tick();
    assert!(waiting(&outcome, &id), "{:?}", reading(&outcome, &id));
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NotEveryLiveProcessIdle)
    );
}

#[test]
fn either_record_alone_keeps_waiting() {
    let mut transcript_only = World::one_claude();
    run_1_hooks(&mut transcript_only);
    transcript_only.refusal(ago(3_000));
    let id = transcript_only.id();
    assert!(waiting(&transcript_only.tick(), &id));

    let mut status_only = World::one_claude();
    run_1_hooks(&mut status_only);
    status_only.idle_status(PID, ago(2_958));
    let outcome = status_only.tick();
    assert!(waiting(&outcome, &id));
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NoRefusalAfterNewestEvent)
    );
}

#[test]
fn a_refusal_older_than_the_newest_hook_keeps_waiting() {
    // A new request after the refusal: its records describe the old one.
    let mut newer_request = refused_run_1();
    newer_request.hook_with("PermissionRequest", ago(1_000), 4, None, Some("Bash"));
    let id = newer_request.id();
    assert!(waiting(&newer_request.tick(), &id));

    // Residual 1: Esc lands just before the 6 s `permission_prompt` timer fires, so that
    // Notification is stamped after the refusal — the Card stays Waiting.
    let mut late_notification = World::one_claude();
    late_notification.hook("UserPromptSubmit", ago(32_000), 1);
    late_notification.hook_with("PermissionRequest", ago(9_000), 2, None, Some("Bash"));
    late_notification.refusal(ago(3_010));
    late_notification.idle_status(PID, ago(2_990));
    late_notification.hook_with(
        "Notification",
        ago(2_980),
        3,
        Some("permission_prompt"),
        None,
    );
    assert!(waiting(&late_notification.tick(), &id));
}

#[test]
fn a_later_prompt_reads_busy_and_a_later_request_reads_waiting() {
    let mut world = refused_run_1();
    let id = world.id();
    assert_eq!(reading(&world.tick(), &id), IDLE_REFUSED);

    world.hook("UserPromptSubmit", ago(1_000), 4);
    assert_eq!(
        reading(&world.tick(), &id).map(|(state, _)| state),
        Some(CardState::Busy)
    );

    world.hook_with("PermissionRequest", ago(500), 5, None, Some("Bash"));
    assert!(waiting(&world.tick(), &id));
}

#[test]
fn the_idle_outlives_the_attention_window_and_lapses_with_the_state_window() {
    let mut world = World::one_claude();
    world.hook(
        "UserPromptSubmit",
        ago(ATTENTION_VALIDITY_MILLIS + 72_000),
        1,
    );
    world.hook_with(
        "PermissionRequest",
        ago(ATTENTION_VALIDITY_MILLIS + 60_000),
        2,
        None,
        Some("Bash"),
    );
    world.refusal(ago(ATTENTION_VALIDITY_MILLIS + 30_000));
    world.idle_status(PID, ago(ATTENTION_VALIDITY_MILLIS + 29_958));
    let id = world.id();

    // At 31 min the request alone would read `Unknown · no signal`; the refusal still reads Idle.
    let mut lapsed = World::one_claude();
    lapsed.hook(
        "UserPromptSubmit",
        ago(ATTENTION_VALIDITY_MILLIS + 72_000),
        1,
    );
    lapsed.hook_with(
        "PermissionRequest",
        ago(ATTENTION_VALIDITY_MILLIS + 60_000),
        2,
        None,
        Some("Bash"),
    );
    assert!(matches!(
        reading(&lapsed.tick(), &id),
        Some((CardState::Unknown, StateReason::NoSignal { .. }))
    ));
    assert_eq!(reading(&world.tick(), &id), IDLE_REFUSED);

    // Past the 8 h state window the records are stale too: Unknown, as before.
    world.now = NOW + STATE_SIGNAL_VALIDITY_MILLIS;
    let outcome = world.tick();
    assert!(
        matches!(
            reading(&outcome, &id),
            Some((CardState::Unknown, StateReason::NoSignal { .. }))
        ),
        "{:?}",
        reading(&outcome, &id)
    );
}

#[test]
fn a_dead_session_stays_dead() {
    let mut world = refused_run_1();
    let id = world.id();
    // Raised while alive, so the Card is still drawn once its process is gone.
    assert_eq!(reading(&world.tick(), &id), IDLE_REFUSED);
    world.processes.clear();
    let outcome = world.tick();
    assert_eq!(
        reading(&outcome, &id).map(|(state, _)| state),
        Some(CardState::Dead)
    );
    assert_eq!(verdict(&outcome, &id), Some(RuleTrVerdict::NotAlive));
}

#[test]
fn a_future_stamp_proves_nothing() {
    // A refusal stamped an hour ahead of the clock.
    let mut future_refusal = World::one_claude();
    run_1_hooks(&mut future_refusal);
    future_refusal.refusal(NOW + 3_600_000);
    future_refusal.idle_status(PID, ago(2_958));
    let id = future_refusal.id();
    assert!(waiting(&future_refusal.tick(), &id));

    // A status file whose `statusUpdatedAt` sits an hour in the future (Rule F, review C2).
    let mut future_idle = World::one_claude();
    run_1_hooks(&mut future_idle);
    future_idle.refusal(ago(3_000));
    future_idle.idle_status(PID, NOW + 3_600_000);
    let outcome = future_idle.tick();
    assert!(waiting(&outcome, &id));
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NotEveryLiveProcessIdle)
    );
}

/// The stamp of run 1's newest hook, its `permission_prompt` Notification ([`run_1_hooks`]).
const NEWEST_HOOK: i64 = ago(20_000);

#[test]
fn an_idle_status_at_or_before_the_newest_hook_proves_nothing() {
    // Review F-3: the refusal is fresh and after the newest hook, so G3 holds every time; only the
    // status file's `IdleSince` moves across the hook — one before, at, and one after.
    let id = claude("s1");
    for (idle_at, expected_idle) in [
        (NEWEST_HOOK - 1, false),
        (NEWEST_HOOK, false),
        (NEWEST_HOOK + 1, true),
    ] {
        let mut world = World::one_claude();
        run_1_hooks(&mut world);
        world.refusal(ago(3_000));
        world.idle_status(PID, idle_at);
        let outcome = world.tick();
        if expected_idle {
            assert_eq!(reading(&outcome, &id), IDLE_REFUSED, "{idle_at}");
        } else {
            assert!(
                waiting(&outcome, &id),
                "{idle_at}: {:?}",
                reading(&outcome, &id)
            );
            assert_eq!(
                verdict(&outcome, &id),
                Some(RuleTrVerdict::NotEveryLiveProcessIdle),
                "{idle_at}"
            );
        }
    }
}

#[test]
fn an_independently_expired_idle_status_keeps_the_reading_before_rule_tr() {
    // Review F-3: a request older than the state window, a status file `idle` after it but itself
    // past the window, and a fresh refusal after both: G3 holds and G4 declines on the expired
    // stamp alone. The request lapsed long ago, so the reading kept is its `Unknown · no signal`.
    let lapsed_request = |world: &mut World| {
        world.hook(
            "UserPromptSubmit",
            ago(STATE_SIGNAL_VALIDITY_MILLIS + 72_000),
            1,
        );
        world.hook_with(
            "PermissionRequest",
            ago(STATE_SIGNAL_VALIDITY_MILLIS + 60_000),
            2,
            None,
            Some("Bash"),
        );
    };
    let mut before = World::one_claude();
    lapsed_request(&mut before);
    let id = before.id();
    let untouched = reading(&before.tick(), &id);
    assert!(
        matches!(
            untouched,
            Some((CardState::Unknown, StateReason::NoSignal { .. }))
        ),
        "{untouched:?}"
    );

    let mut world = World::one_claude();
    lapsed_request(&mut world);
    world.refusal(ago(3_000));
    world.idle_status(PID, ago(STATE_SIGNAL_VALIDITY_MILLIS + 59_999));
    let outcome = world.tick();
    assert_eq!(reading(&outcome, &id), untouched);
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NotEveryLiveProcessIdle)
    );
}

#[test]
fn an_unrecognized_event_after_the_request_keeps_its_reading() {
    let mut without = World::one_claude();
    run_1_hooks(&mut without);
    without.hook("SomeFutureHook", ago(10_000), 4);
    let id = without.id();
    let before = reading(&without.tick(), &id);

    let mut world = World::one_claude();
    run_1_hooks(&mut world);
    world.hook("SomeFutureHook", ago(10_000), 4);
    both_records(&mut world);
    let outcome = world.tick();
    assert_eq!(reading(&outcome, &id), before);
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NoUnansweredRequest)
    );
}

/// The one screen rule a dialog needs: `bash_permission_prompt`, in the shipped vocabulary.
fn dialog_rules() -> RuleSet {
    RuleSet::new(vec![Rule {
        id: "bash_permission_prompt".to_owned(),
        outcome: RuleOutcome::Blocked,
        priority: 850,
        region: Region::WholeRecent,
        gate: Gate {
            matchers: vec![Matcher::Contains("do you want to proceed?".to_owned())],
            any: vec![Gate {
                matchers: vec![Matcher::Contains("bash command".to_owned())],
                ..Gate::default()
            }],
            ..Gate::default()
        },
        visible: agentlemancer_core::rules::Visibility {
            idle: false,
            blocker: true,
            working: false,
        },
        skip_state_update: false,
        word: None,
    }])
}

/// Run 9's screen after Esc on the main dialog: the subagent's dialog `2 of 2` is drawn.
fn queued_dialog_screen() -> String {
    const CAPTURE: &str =
        include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-queued-subagent-dialog.txt");
    match CAPTURE.split_once("# -------") {
        Some((_header, body)) => body
            .split_once('\n')
            .map_or(body, |(_rest, screen)| screen)
            .to_owned(),
        None => CAPTURE.to_owned(),
    }
}

#[test]
fn a_screen_corroborated_waiting_is_not_ended() {
    // The request lapsed (Unknown), a fresh screen shows a dialog (Rule Tl lifts it to
    // `Waiting · screen`), and both records say refused: the drawn dialog keeps the Waiting.
    let mut world = World::one_claude();
    world.rules = dialog_rules();
    world.hook(
        "UserPromptSubmit",
        ago(ATTENTION_VALIDITY_MILLIS + 72_000),
        1,
    );
    world.hook_with(
        "PermissionRequest",
        ago(ATTENTION_VALIDITY_MILLIS + 60_000),
        2,
        None,
        Some("Bash"),
    );
    world.refusal(ago(3_000));
    world.idle_status(PID, ago(2_958));
    let id = world.id();
    let screens = vec![ScreenObservation {
        pane: PaneId::new(PANE),
        at: Timestamp::new(world.now),
        text: queued_dialog_screen(),
    }];
    let outcome = world.two_pass(screens);
    assert_eq!(
        reading(&outcome, &id),
        Some((CardState::Waiting, StateReason::ScreenCorroborated))
    );
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NoUnansweredRequest)
    );
}

#[test]
fn a_fresh_hook_waiting_beside_a_dialog_on_its_own_fresh_screen_is_not_ended() {
    // Review F-1: the request is fresh (hook Waiting, not `Waiting · screen`), both records say
    // refused, and the verified pane's fresh screen still shows a dialog (run 9's queued one).
    // Positive evidence of a dialog keeps the Waiting, whatever raised it.
    let mut world = refused_run_1();
    world.rules = dialog_rules();
    let id = world.id();
    let screens = vec![ScreenObservation {
        pane: PaneId::new(PANE),
        at: Timestamp::new(world.now),
        text: queued_dialog_screen(),
    }];
    let outcome = world.two_pass(screens);
    assert!(
        matches!(
            reading(&outcome, &id),
            Some((CardState::Waiting, reason)) if reason != StateReason::ScreenCorroborated
        ),
        "{:?}",
        reading(&outcome, &id)
    );
    assert_eq!(verdict(&outcome, &id), Some(RuleTrVerdict::DialogOnScreen));
}

// ---- every live process, and only live ones (review C1) ----------------------------------------

#[test]
fn a_dead_pids_idle_status_file_is_ignored_and_a_live_waiting_one_blocks() {
    // Two status files of the Session: the live pid still says `waiting`, a dead pid's stale
    // file says `idle`. The dead one proves nothing, and the live one blocks.
    let mut blocked = World::one_claude();
    run_1_hooks(&mut blocked);
    blocked.refusal(ago(3_000));
    blocked.status(PID, "waiting", ago(20_100));
    blocked.idle_status(OTHER_PID, ago(2_958));
    let id = blocked.id();
    assert!(waiting(&blocked.tick(), &id));

    // The other way round: the live pid says `idle`, the dead pid's file says `waiting`.
    let mut ended = World::one_claude();
    run_1_hooks(&mut ended);
    ended.refusal(ago(3_000));
    ended.idle_status(PID, ago(2_958));
    ended.status(OTHER_PID, "waiting", ago(20_100));
    assert_eq!(reading(&ended.tick(), &id), IDLE_REFUSED);
}

/// The Session's two live Claude Code processes on its pane: `PID`, whose status file is the
/// question, and `OTHER_PID`, whose status file says `idle` after the newest hook.
fn two_live_processes() -> World {
    let mut world = World::one_claude();
    world.status_file_names_pid = false;
    world.processes.push(process(
        OTHER_PID,
        &tty_of(PANE),
        Some(HarnessKind::ClaudeCode),
        "claude",
    ));
    run_1_hooks(&mut world);
    world.refusal(ago(3_000));
    world.idle_status(OTHER_PID, ago(2_958));
    world
}

#[test]
fn a_live_pid_with_an_unreadable_status_file_keeps_waiting() {
    let mut world = two_live_processes();
    world.skipped.push(SkippedSession {
        harness: HarnessKind::ClaudeCode,
        path: PathBuf::from(format!("/home/u/.claude/sessions/{PID}.json")),
        expected: "a JSON object with a `sessionId` field".to_owned(),
        found: "EOF while parsing".to_owned(),
    });
    let id = world.id();
    let outcome = world.tick();
    assert!(waiting(&outcome, &id), "{:?}", reading(&outcome, &id));
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NotEveryLiveProcessIdle)
    );
}

#[test]
fn a_live_pid_with_no_status_file_keeps_waiting() {
    let mut world = two_live_processes();
    let id = world.id();
    let outcome = world.tick();
    assert!(waiting(&outcome, &id), "{:?}", reading(&outcome, &id));
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NotEveryLiveProcessIdle)
    );
}

/// Run 1 refused, its status file still naming `PID` — but this tick's only process with that pid
/// is attributed `harness` (review F-2: a retained status file outliving its Claude process, the
/// pid now reused). No pane, so liveness rests on the status file's pid link alone (Rule L1).
fn reused_pid(harness: Option<HarnessKind>, command: &str) -> World {
    let mut world = refused_run_1();
    world.panes.clear();
    world.processes = vec![process(PID, &tty_of(PANE), harness, command)];
    world
}

#[test]
fn a_status_files_pid_held_by_another_harness_or_a_helper_keeps_waiting() {
    let id = claude("s1");
    // Control: the pid is positively Claude Code's, and the refusal ends the request.
    assert_eq!(
        reading(
            &reused_pid(Some(HarnessKind::ClaudeCode), "claude").tick(),
            &id
        ),
        IDLE_REFUSED
    );
    for (harness, command) in [(Some(HarnessKind::Omp), "omp"), (None, "sleep")] {
        let outcome = reused_pid(harness, command).tick();
        assert!(
            waiting(&outcome, &id),
            "{harness:?}: {:?}",
            reading(&outcome, &id)
        );
        assert_eq!(
            verdict(&outcome, &id),
            Some(RuleTrVerdict::ProcessNotClaudeCode),
            "{harness:?}"
        );
    }
}

// ---- what Rule Tr never touches ----------------------------------------------------------------

#[test]
fn opencode_and_omp_cards_are_never_touched() {
    for (harness, ask) in [
        (HarnessKind::Opencode, "permission.asked"),
        (HarnessKind::Omp, "tool_approval_requested"),
    ] {
        let build = |records: bool| {
            let mut world = World::new(&[(card(harness, "s1"), PANE, PID)]);
            world.hook(ask, ago(26_000), 1);
            if records {
                world.refusal(ago(3_000));
                world.idle_status(PID, ago(2_958));
            }
            world
        };
        let id = card(harness, "s1");
        let before = reading(&build(false).tick(), &id);
        let outcome = build(true).tick();
        assert_eq!(reading(&outcome, &id), before, "{harness:?}");
        assert_eq!(verdict(&outcome, &id), None, "{harness:?} is never read");
    }
}

#[test]
fn a_busy_card_is_not_ended_by_a_refusal_record() {
    // G7: a reported Busy (a Ctrl+C'd turn) stays with Rule Tl's 30 s.
    let mut world = World::one_claude();
    world.hook("UserPromptSubmit", ago(30_000), 1);
    world.hook("PostToolUse", ago(20_000), 2);
    both_records(&mut world);
    let id = world.id();
    let outcome = world.tick();
    assert_eq!(
        reading(&outcome, &id).map(|(state, _)| state),
        Some(CardState::Busy)
    );
    assert_eq!(
        verdict(&outcome, &id),
        Some(RuleTrVerdict::NoUnansweredRequest)
    );
}
