//! Arc 17 (`ADR-0035`, Q1 (a)): the **cause** of a Waiting Card — kept by the fold from the
//! attention event's kind, note and tool, carried by `reconcile` only while the Card is Waiting by
//! that claim, and taken from the picked screen rule's `word` for a screen-corroborated Waiting.
//! Never a tool name, never a guess: a Waiting nothing explains carries no cause.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardState, Cause, HarnessKind, PaneId, SessionId, SessionListing, StateReason,
    TabId, TickId, Timestamp, TrackingState, WindowId,
};
use agentlemancer_core::events_fold::{
    ASK_USER_QUESTION_TOOL, DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
    NotificationNote, OMP_ASK_TOOL,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, FocusReading, HarnessObservation, HarnessReach, PaneObservation,
    Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
use agentlemancer_core::rules::{Gate, Matcher, Region, Rule, RuleOutcome, RuleSet, Visibility};
use agentlemancer_core::screen::ScreenObservation;
use agentlemancer_core::tick_schedule::SampleReach;

/// The tick's wall clock.
const NOW: i64 = 1_000_000_000;
const PANE: u64 = 1;
const PID: u32 = 4242;
const TTY: &str = "ttys001";
const PROJ: &str = "/w/proj";
/// What the test dialog rule looks for.
const DIALOG: &str = "Do you want to proceed?";

fn card(harness: HarnessKind) -> CardId {
    CardId {
        harness,
        session: SessionId::new("s1".to_owned()),
    }
}

/// One wire event for `id`, with its note and tool, at delivery line `position`.
fn event(
    id: &CardId,
    kind: &str,
    note: Option<&str>,
    tool: Option<&str>,
    at: i64,
    position: u64,
) -> HookEvent {
    HookEvent {
        harness: HookHarness::Known(id.harness),
        session: id.session.clone(),
        kind: HookEventKind::from_wire(kind),
        cwd: PathBuf::from(PROJ),
        pane: Some(PaneId::new(PANE)),
        at: Timestamp::new(at),
        position: DeliveryIndex::new(position),
        note: note.map(str::to_owned),
        tool: tool.map(str::to_owned),
        aborted: false,
        level: None,
    }
}

/// One live Session of `id`'s Harness on pane 1: catalogued, its pid named by a fresh status file
/// and running on the pane's tty — alive, with nothing said about what it is doing.
struct World {
    id: CardId,
    events: FoldedEvents,
    screens: Vec<ScreenObservation>,
    rules: RuleSet,
}

impl World {
    fn new(harness: HarnessKind) -> Self {
        Self {
            id: card(harness),
            events: FoldedEvents::new(),
            screens: Vec::new(),
            rules: RuleSet::new(Vec::new()),
        }
    }

    fn hook(&mut self, kind: &str, note: Option<&str>, tool: Option<&str>, at: i64, line: u64) {
        let event = event(&self.id, kind, note, tool, at, line);
        self.events.absorb(event);
    }

    fn snapshot(&self) -> TickSnapshot {
        let command = match self.id.harness {
            HarnessKind::ClaudeCode => "claude",
            HarnessKind::Opencode => "opencode",
            HarnessKind::Omp => "omp",
        };
        TickSnapshot {
            tick: TickId::new(7),
            now: Timestamp::new(NOW),
            panes: vec![PaneObservation {
                pane: PaneId::new(PANE),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from(PROJ)),
                tty: Some(TtyName::new(TTY.to_owned())),
                tab_title: None,
                is_active: false,
                is_zoomed: false,
                pane_title: None,
            }],
            panes_reach: PortReach::Read,
            processes: vec![ProcessObservation {
                pid: Pid::new(PID),
                tty: Some(TtyName::new(TTY.to_owned())),
                command: command.to_owned(),
                args: command.to_owned(),
                harness: Some(self.id.harness),
                forwards_sessions: false,
                names_session: None,
            }],
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: vec![HarnessObservation {
                harness: self.id.harness,
                at: Timestamp::new(NOW),
                reach: HarnessReach::Read,
                sessions: vec![SessionListing {
                    id: self.id.clone(),
                    title: "s1".to_owned(),
                    title_is_derived: false,
                    folder: PathBuf::from(PROJ),
                    last_active: Some(Timestamp::new(NOW)),
                }],
                signals: vec![SessionSignal {
                    session: self.id.session.clone(),
                    source: SignalSource::StatusFile,
                    observed_at: Some(Timestamp::new(NOW - 1_000)),
                    evidence: Evidence::Process { pid: Pid::new(PID) },
                }],
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            }],
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: LineageResolution::default(),
            screens: self.screens.clone(),
            focus: FocusReading::NoClients,
            attended: Vec::new(),
            // An empty restart watermark: every turn-end edge is new, so an unseen `Stop` reads
            // Done, as in `done_seen.rs`.
            delivery_watermark: Some(BTreeMap::new()),
            plain_folders: BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    /// The shell's two-pass tick (a screenless pass, then one with this world's screens), merged
    /// as `run.rs` merges them; the Session's Card.
    fn card(&self) -> Card {
        let first = reconcile(
            &self.snapshot(),
            &self.events,
            TrackingState::default(),
            &self.rules,
        );
        let second = reconcile(
            &self.snapshot(),
            &self.events,
            first.tracking.clone(),
            &self.rules,
        );
        let merged = first.merge(second);
        match merged
            .derived
            .cards
            .into_iter()
            .find(|card| card.id == self.id)
        {
            Some(card) => card,
            None => panic!("no Card for {:?}", self.id),
        }
    }
}

/// A one-rule manifest: a BLOCKED rule over the whole screen that matches [`DIALOG`], with `word`.
fn dialog_rules(word: Option<Cause>) -> RuleSet {
    RuleSet::new(vec![Rule {
        id: "test_dialog".to_owned(),
        outcome: RuleOutcome::Blocked,
        priority: 850,
        region: Region::WholeRecent,
        gate: Gate {
            matchers: vec![Matcher::Contains(DIALOG.to_lowercase())],
            ..Gate::default()
        },
        visible: Visibility {
            idle: false,
            blocker: true,
            working: false,
        },
        skip_state_update: false,
        word,
    }])
}

fn dialog_screen() -> ScreenObservation {
    ScreenObservation {
        pane: PaneId::new(PANE),
        at: Timestamp::new(NOW),
        text: format!(" Bash command\n   rm -rf target\n {DIALOG}\n ❯ 1. Yes\n   2. No\n"),
    }
}

/// One attention event — its Harness, wire kind, note and tool — and the cause it names.
type AttentionRow = (
    HarnessKind,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
    Option<Cause>,
);

/// Q1 (a)'s table: every attention event, by kind, note and tool.
fn attention_table() -> Vec<AttentionRow> {
    vec![
        (
            HarnessKind::ClaudeCode,
            "Notification",
            Some(NotificationNote::PERMISSION_PROMPT_TYPE),
            None,
            Some(Cause::Permission),
        ),
        (
            HarnessKind::ClaudeCode,
            "Notification",
            Some(NotificationNote::ELICITATION_TYPE),
            None,
            Some(Cause::Form),
        ),
        // A note this build does not recognize as a cause, its prose fallback, and no note at
        // all: still an attention claim, with no cause.
        (
            HarnessKind::ClaudeCode,
            "Notification",
            Some("auth_needed"),
            None,
            None,
        ),
        (
            HarnessKind::ClaudeCode,
            "Notification",
            Some("Claude needs your permission to use Bash"),
            None,
            None,
        ),
        (HarnessKind::ClaudeCode, "Notification", None, None, None),
        (
            HarnessKind::ClaudeCode,
            "PermissionRequest",
            None,
            None,
            Some(Cause::Approval),
        ),
        (
            HarnessKind::ClaudeCode,
            "PreToolUse",
            None,
            Some(ASK_USER_QUESTION_TOOL),
            Some(Cause::Question),
        ),
        (
            HarnessKind::Opencode,
            "permission.asked",
            None,
            None,
            Some(Cause::Permission),
        ),
        (
            HarnessKind::Opencode,
            "question.asked",
            None,
            None,
            Some(Cause::Question),
        ),
        (
            HarnessKind::Omp,
            "tool_approval_requested",
            None,
            None,
            Some(Cause::Approval),
        ),
        (
            HarnessKind::Omp,
            "tool_execution_start",
            None,
            Some(OMP_ASK_TOOL),
            Some(Cause::Question),
        ),
    ]
}

#[test]
fn the_fold_keeps_each_attention_events_cause_on_its_transition() {
    for (harness, kind, note, tool, expected) in attention_table() {
        let id = card(harness);
        let mut events = FoldedEvents::new();
        events.absorb(event(&id, kind, note, tool, NOW - 1_000, 1));
        let transition = events
            .session(&id)
            .and_then(|folded| folded.last_transition().copied());
        assert_eq!(
            transition.map(|transition| transition.cause),
            Some(expected),
            "{kind} / {note:?} / {tool:?}"
        );
    }
}

#[test]
fn a_fresh_attention_claim_puts_its_cause_on_the_waiting_card() {
    for (harness, kind, note, tool, expected) in attention_table() {
        let mut world = World::new(harness);
        world.hook(kind, note, tool, NOW - 1_000, 1);
        let card = world.card();
        assert_eq!(
            card.state,
            CardState::Waiting,
            "{kind} / {note:?} / {tool:?}"
        );
        assert_eq!(card.cause, expected, "{kind} / {note:?} / {tool:?}");
    }
}

#[test]
fn a_waiting_with_no_recorded_cause_carries_none() {
    // The UI then reads the plain state word: nothing is guessed.
    let mut world = World::new(HarnessKind::ClaudeCode);
    world.hook("Notification", None, None, NOW - 1_000, 1);
    let card = world.card();
    assert_eq!(card.state, CardState::Waiting);
    assert_eq!(card.reason, StateReason::SignalsAgree);
    assert_eq!(card.cause, None);
}

#[test]
fn a_tool_name_or_a_non_attention_event_never_names_a_cause() {
    let id = card(HarnessKind::ClaudeCode);
    for (kind, note, tool) in [
        ("PreToolUse", None, Some("Bash")),
        ("PostToolUse", None, Some(ASK_USER_QUESTION_TOOL)),
        (
            "Notification",
            Some(NotificationNote::IDLE_PROMPT_TYPE),
            None,
        ),
        ("UserPromptSubmit", None, None),
        ("Stop", None, None),
    ] {
        let mut events = FoldedEvents::new();
        events.absorb(event(&id, kind, note, tool, NOW - 1_000, 1));
        let cause = events
            .session(&id)
            .and_then(|folded| folded.last_transition().copied())
            .and_then(|transition| transition.cause);
        assert_eq!(cause, None, "{kind} / {note:?} / {tool:?}");
    }
}

#[test]
fn a_later_non_attention_transition_clears_the_cause() {
    for (later, state) in [
        ("PostToolUse", CardState::Busy),
        ("UserPromptSubmit", CardState::Busy),
        ("Stop", CardState::Done),
    ] {
        let mut world = World::new(HarnessKind::ClaudeCode);
        world.hook("PermissionRequest", None, None, NOW - 2_000, 1);
        assert_eq!(world.card().cause, Some(Cause::Approval), "{later}");
        world.hook(later, None, None, NOW - 1_000, 2);
        let card = world.card();
        assert_eq!(card.state, state, "{later}");
        assert_eq!(card.cause, None, "{later}");
    }
}

#[test]
fn busy_idle_done_and_unknown_never_carry_a_cause() {
    let mut cases: Vec<(&str, i64, CardState)> = vec![
        ("UserPromptSubmit", NOW - 1_000, CardState::Busy),
        ("Stop", NOW - 1_000, CardState::Done),
    ];
    // An attention claim older than its 30-minute window no longer makes the Card Waiting, and
    // its cause does not outlive it.
    cases.push((
        "PermissionRequest",
        NOW - 31 * 60 * 1_000,
        CardState::Unknown,
    ));
    for (kind, at, state) in cases {
        let mut world = World::new(HarnessKind::ClaudeCode);
        world.hook(kind, None, None, at, 1);
        let card = world.card();
        assert_eq!(card.state, state, "{kind}");
        assert_eq!(card.cause, None, "{kind}");
    }
    let mut errored = World::new(HarnessKind::Opencode);
    errored.hook("session.error", None, None, NOW - 1_000, 1);
    let card = errored.card();
    assert_eq!(card.state, CardState::Idle);
    assert_eq!(card.cause, None);
}

#[test]
fn a_screen_corroborated_waiting_takes_the_picked_rules_word() {
    for word in Cause::ALL.into_iter().map(Some).chain([None]) {
        let mut world = World::new(HarnessKind::ClaudeCode);
        world.rules = dialog_rules(word);
        world.screens = vec![dialog_screen()];
        let card = world.card();
        assert_eq!(card.state, CardState::Waiting, "{word:?}");
        assert_eq!(card.reason, StateReason::ScreenCorroborated, "{word:?}");
        assert_eq!(card.cause, word);
    }
}

#[test]
fn a_reported_waiting_keeps_its_own_cause_whatever_the_screen_rule_says() {
    let mut world = World::new(HarnessKind::ClaudeCode);
    world.rules = dialog_rules(Some(Cause::Screen));
    world.screens = vec![dialog_screen()];
    world.hook("PermissionRequest", None, None, NOW - 1_000, 1);
    let card = world.card();
    assert_eq!(card.state, CardState::Waiting);
    assert_ne!(card.reason, StateReason::ScreenCorroborated);
    assert_eq!(card.cause, Some(Cause::Approval));
}
