//! The world kit shared by the core suites that drive the real fold and `reconcile` over one
//! tick's plain data: the constants, the observation builders, the `World` a tick is taken from,
//! and the Claude-shaped screen rules. A module, not a test target.
//!
//! Every suite compiles this module into its own binary and uses a subset of it, so an item that
//! some suites leave unused carries its own `allow(dead_code)`. It is `allow`, not `expect`: in
//! the suites that do use the item the expectation would go unfulfilled. `World`'s methods are the
//! exception: every suite leaves at least one of them unused, so that `impl` carries an `expect`.

#![expect(
    clippy::allow_attributes,
    reason = "each per-item `allow(dead_code)` below is unused in some suites and used in others"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, StateReason, TabId, TickId,
    Timestamp, TrackingState, WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, FocusReading, HarnessObservation, HarnessReach, PaneObservation,
    Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{
    PortReach, Reach, Reached, Reconciled, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::{Gate, Matcher, Region, Rule, RuleOutcome, RuleSet, TitleClass};
use agentlemancer_core::screen::ScreenObservation;
use agentlemancer_core::tick_schedule::SampleReach;

/// The tick's wall clock in every world here.
#[allow(dead_code, reason = "only some of the suites use it")]
pub const NOW: i64 = 1_000_000_000;
/// The Card's own pane, tab and tty.
pub const PANE: u64 = 1;
pub const TAB: u64 = 1;
#[allow(dead_code, reason = "only some of the suites use it")]
pub const TTY: &str = "ttys001";
pub const PID: u32 = 4242;
pub const PROJ: &str = "/w/proj";

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn ago(millis: i64) -> i64 {
    NOW - millis
}

pub fn card(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
        session: SessionId::new(session.to_owned()),
    }
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn claude(session: &str) -> CardId {
    card(HarnessKind::ClaudeCode, session)
}

/// One pane, as `wezterm cli list` reports it.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn pane(id: u64, tab: u64, tty: &str, title: Option<&str>, zoomed: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(tab),
        window: WindowId::new(1),
        workspace: DEFAULT_WORKSPACE.to_owned(),
        cwd: Some(PathBuf::from(PROJ)),
        tty: Some(TtyName::new(tty.to_owned())),
        tab_title: None,
        is_active: false,
        is_zoomed: zoomed,
        pane_title: title.map(str::to_owned),
    }
}

/// A process on `tty`, attributed to `harness` the way `gather` attributes a bare invocation.
pub fn process(
    pid: u32,
    tty: &str,
    harness: Option<HarnessKind>,
    command: &str,
) -> ProcessObservation {
    ProcessObservation {
        pid: Pid::new(pid),
        tty: Some(TtyName::new(tty.to_owned())),
        command: command.to_owned(),
        args: command.to_owned(),
        harness,
        forwards_sessions: false,
        names_session: None,
    }
}

/// One hook event for `id`, reported from `pane`, stamped `at`, at delivery line `position`.
pub fn event(id: &CardId, kind: &str, at: i64, position: u64, pane: u64) -> HookEvent {
    HookEvent {
        harness: HookHarness::Known(id.harness),
        session: id.session.clone(),
        kind: HookEventKind::from_wire(kind),
        cwd: PathBuf::from(PROJ),
        pane: Some(PaneId::new(pane)),
        at: Timestamp::new(at),
        position: DeliveryIndex::new(position),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    }
}

/// One Session on one pane: everything one tick observed, as plain data.
#[allow(dead_code, reason = "only some of the suites use it")]
pub struct World {
    pub now: i64,
    pub sessions: Vec<(CardId, u64, u64)>,
    pub panes: Vec<PaneObservation>,
    pub processes: Vec<ProcessObservation>,
    pub events: FoldedEvents,
    pub screens: Vec<ScreenObservation>,
    pub focus: FocusReading,
    pub attended: Vec<CardId>,
    pub delivery_watermark: Option<BTreeMap<CardId, DeliveryIndex>>,
    pub tracking: TrackingState,
    pub rules: RuleSet,
}

#[expect(dead_code, reason = "only some of the suites use it")]
impl World {
    /// `sessions` are `(card, pane, pid)`: each catalogued, its pid named by a fresh status file
    /// and running on its pane's tty — alive, with nothing said about what it is doing.
    pub fn new(sessions: &[(CardId, u64, u64)]) -> Self {
        let mut panes = Vec::new();
        let mut processes = Vec::new();
        for (id, pane_id, pid) in sessions {
            let tty = format!("ttys{pane_id:03}");
            panes.push(pane(*pane_id, TAB, &tty, None, false));
            let command = match id.harness {
                HarnessKind::ClaudeCode => "claude",
                HarnessKind::Opencode => "opencode",
                HarnessKind::Omp => "omp",
            };
            processes.push(process(
                u32::try_from(*pid).unwrap_or(PID),
                &tty,
                Some(id.harness),
                command,
            ));
        }
        Self {
            now: NOW,
            sessions: sessions.to_vec(),
            panes,
            processes,
            events: FoldedEvents::new(),
            screens: Vec::new(),
            focus: FocusReading::NoClients,
            attended: Vec::new(),
            delivery_watermark: None,
            tracking: TrackingState::default(),
            rules: RuleSet::new(Vec::new()),
        }
    }

    /// The ordinary single Claude Code Session `s1` on pane 1.
    pub fn one_claude() -> Self {
        Self::new(&[(claude("s1"), PANE, u64::from(PID))])
    }

    pub fn absorb(&mut self, event: HookEvent) {
        self.events.absorb(event);
    }

    /// `kind` for the first Session, from its own pane.
    pub fn hook(&mut self, kind: &str, at: i64, position: u64) {
        let (id, pane_id, _) = self.sessions[0].clone();
        self.events.absorb(event(&id, kind, at, position, pane_id));
    }

    pub fn snapshot(&self) -> TickSnapshot {
        let mut programs: BTreeMap<HarnessKind, HarnessObservation> = BTreeMap::new();
        for (id, _pane, pid) in &self.sessions {
            let observation = programs
                .entry(id.harness)
                .or_insert_with(|| HarnessObservation {
                    harness: id.harness,
                    at: Timestamp::new(self.now),
                    reach: HarnessReach::Read,
                    sessions: Vec::new(),
                    signals: Vec::new(),
                    skipped: Vec::new(),
                    lineage: Vec::new(),
                    non_sessions: Vec::new(),
                });
            observation.sessions.push(SessionListing {
                id: id.clone(),
                title: id.session.as_str().to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(PROJ),
                last_active: Some(Timestamp::new(self.now)),
            });
            observation.signals.push(SessionSignal {
                session: id.session.clone(),
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(self.now - 1_000)),
                evidence: Evidence::Process {
                    pid: Pid::new(u32::try_from(*pid).unwrap_or(PID)),
                },
            });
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
            focus: self.focus,
            attended: self
                .attended
                .iter()
                .map(|card| Reached {
                    card: card.clone(),
                    by: Reach::Jump,
                })
                .collect(),
            delivery_watermark: self.delivery_watermark.clone(),
            plain_folders: std::collections::BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    /// One reconcile; the world's tracking becomes the result's, as the shell's loop does.
    pub fn tick(&mut self) -> Reconciled {
        let outcome = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &self.rules,
        );
        self.tracking = outcome.tracking.clone();
        outcome
    }

    /// The shell's two-pass tick: a first pass with no screens, a second with `screens`, chained
    /// on the first pass's own tracking and merged exactly as `run.rs` merges them.
    pub fn two_pass(&mut self, screens: Vec<ScreenObservation>) -> (Reconciled, Reconciled) {
        let saved = std::mem::take(&mut self.screens);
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
        let _ = saved;
        let merged = first.clone().merge(second);
        self.tracking = merged.tracking.clone();
        (first, merged)
    }
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn state_of(outcome: &Reconciled, id: &CardId) -> Option<CardState> {
    outcome
        .derived
        .cards
        .iter()
        .find(|card| &card.id == id)
        .map(|card| card.state)
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn reason_of(outcome: &Reconciled, id: &CardId) -> Option<StateReason> {
    outcome
        .derived
        .cards
        .iter()
        .find(|card| &card.id == id)
        .map(|card| card.reason)
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn rule(id: &str, outcome: RuleOutcome, priority: i32, region: Region, gate: Gate) -> Rule {
    Rule {
        id: id.to_owned(),
        outcome,
        priority,
        region,
        gate,
        visible: agentlemancer_core::rules::Visibility {
            idle: matches!(outcome, RuleOutcome::Idle),
            blocker: matches!(outcome, RuleOutcome::Blocked),
            working: matches!(outcome, RuleOutcome::Working),
        },
        skip_state_update: false,
        word: None,
    }
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn all_of(matchers: Vec<Matcher>) -> Gate {
    Gate {
        matchers,
        ..Gate::default()
    }
}

#[allow(dead_code, reason = "only some of the suites use it")]
pub fn contains(text: &str) -> Matcher {
    Matcher::Contains(text.to_owned())
}

/// A Claude-shaped test manifest in herdr's priority order, written in
/// the shipped literal vocabulary. `agentlemancer-core` parses no TOML, so the shipped file's own
/// classifications are pinned where it is parsed (criterion 13).
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn claude_like_rules() -> RuleSet {
    RuleSet::new(vec![
        rule(
            "osc_title_working",
            RuleOutcome::Working,
            1100,
            Region::OscTitle,
            all_of(vec![Matcher::TitleClassPrefix(TitleClass::Spinner)]),
        ),
        Rule {
            skip_state_update: true,
            visible: agentlemancer_core::rules::Visibility {
                idle: false,
                blocker: false,
                working: false,
            },
            ..rule(
                "transcript_viewer",
                RuleOutcome::Unknown,
                1000,
                Region::BottomNonEmptyLines(3),
                all_of(vec![contains("showing detailed transcript")]),
            )
        },
        rule(
            "live_turn_working",
            RuleOutcome::Working,
            970,
            Region::BottomNonEmptyLines(12),
            all_of(vec![Matcher::LineContains("esc to interrupt".to_owned())]),
        ),
        rule(
            "live_prompt_box",
            RuleOutcome::Idle,
            950,
            Region::PromptBoxBody,
            Gate {
                matchers: vec![Matcher::LineStartsWith("❯".to_owned())],
                not: vec![
                    all_of(vec![contains("esc to cancel")]),
                    all_of(vec![contains("enter to select")]),
                ],
                ..Gate::default()
            },
        ),
        rule(
            "bash_permission_prompt",
            RuleOutcome::Blocked,
            850,
            Region::WholeRecent,
            Gate {
                matchers: vec![contains("do you want to proceed?")],
                any: vec![
                    all_of(vec![contains("bash command")]),
                    all_of(vec![contains("tab to amend")]),
                ],
                ..Gate::default()
            },
        ),
        rule(
            "osc_title_idle",
            RuleOutcome::Idle,
            250,
            Region::OscTitle,
            all_of(vec![Matcher::StartsWith("✳ ".to_owned())]),
        ),
    ])
}

/// A full-width horizontal rule as Claude Code draws it.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn hr() -> String {
    "─".repeat(80)
}

/// Claude 2.1.288's screen after a Ctrl+C'd turn, measured live: the prompt box is back.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn interrupted_screen() -> String {
    format!(
        "  Ran 1 shell command\n  ⎿  Interrupted · What should Claude do instead?\n{hr}\n❯ \n{hr}\n  ⏸ manual mode on · ? for shortcuts · ← 1 agent\n",
        hr = hr()
    )
}

/// A turn in flight: the live spinner line and the `esc to interrupt` footer under the box.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn working_screen() -> String {
    format!(
        "✻ Hullaballooing… (7s · ↓ 131 tokens)\n{hr}\n❯ \n{hr}\n  ⏸ manual mode on · esc to interrupt · ← 1 agent\n",
        hr = hr()
    )
}

/// The 2026-08-11 permission dialog, the capture's `#` header stripped at its separator.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn dialog_screen() -> String {
    const CAPTURE: &str =
        include_str!("../../../../docs/captures/2026-08-11-claude-permission-dialog.txt");
    match CAPTURE.split_once("# -------") {
        Some((_header, body)) => body
            .split_once('\n')
            .map_or(body, |(_rest, screen)| screen)
            .to_owned(),
        None => CAPTURE.to_owned(),
    }
}

/// A fresh reading of `pane`'s screen, stamped at the world's `now`.
#[allow(dead_code, reason = "only some of the suites use it")]
pub fn screen(world: &World, pane_id: u64, text: String) -> ScreenObservation {
    ScreenObservation {
        pane: PaneId::new(pane_id),
        at: Timestamp::new(world.now),
        text,
    }
}
