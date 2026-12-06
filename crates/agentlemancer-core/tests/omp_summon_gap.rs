//! ADR-0028: the accepted Summon gap — no omp Card is minted from the Integration's events. The Card
//! appears when the Session's depth-2 file appears, and Summon's spawn receipt (ADR-0007) tracks
//! the pane in the meantime.
//!
//! QA's composition: an empty omp Catalog, no fd signal, no argv Session hint, and only an
//! `OmpSessionStart` from the installed Integration plus an interactive omp on the pane it claims.
//! It produced an `Unknown` Card for the fileless Session, holding pane 7 and pid 123, and
//! auto-Raised it.
//!
//! Two controls bound the fix: the same world WITH the file catalogued is a Card on pane 7
//! (regression pin — the hook channel still links a catalogued omp Session), and a Claude Code
//! `SessionStart` still mints a Card from the hook alone (regression pin — the gap is omp's, and
//! Arc 13 forbids moving how Claude Code Sessions are observed).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId, Timestamp,
    TrackingState, TrackingStateParts, WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, HarnessObservation, HarnessReach, PaneObservation, Pid, ProcessObservation,
    TtyName,
};
use agentlemancer_core::reconcile::{
    PortReach, Reconciled, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::tick_schedule::SampleReach;

const NOW: i64 = 1_000_000;
const PANE: u64 = 7;
const PID: u32 = 123;
const TTY: &str = "pts/7";
const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

fn id(harness: HarnessKind) -> CardId {
    CardId {
        harness,
        session: SessionId::new(A.to_owned()),
    }
}

fn folder() -> PathBuf {
    PathBuf::from("/work/proj")
}

/// One pane (7) running one interactive agent process of `harness` (pid 123) whose argv names no
/// Session, a `session_start` hook for Session A claiming that pane, nothing tracked, and the
/// harness's Catalog read — empty unless `catalogued`.
fn reconciled(harness: HarnessKind, catalogued: bool) -> Reconciled {
    let card = id(harness);
    let (command, kind) = match harness {
        HarnessKind::Omp => ("omp", HookEventKind::OmpSessionStart),
        HarnessKind::ClaudeCode => ("claude", HookEventKind::SessionStart),
        HarnessKind::Opencode => ("opencode", HookEventKind::SessionStart),
    };
    let mut events = FoldedEvents::new();
    events.absorb(HookEvent {
        harness: HookHarness::Known(harness),
        session: card.session.clone(),
        kind,
        cwd: folder(),
        pane: Some(PaneId::new(PANE)),
        at: Timestamp::new(NOW - 1_000),
        position: DeliveryIndex::new(1),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    });
    let sessions = if catalogued {
        vec![SessionListing {
            id: card.clone(),
            title: String::new(),
            title_is_derived: false,
            folder: folder(),
            last_active: Some(Timestamp::new(NOW - 500)),
        }]
    } else {
        Vec::new()
    };
    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: vec![PaneObservation {
            is_active: false,
            pane: PaneId::new(PANE),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(folder()),
            tty: Some(TtyName::new(TTY.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }],
        panes_reach: PortReach::Read,
        processes: vec![ProcessObservation {
            pid: Pid::new(PID),
            tty: Some(TtyName::new(TTY.to_owned())),
            command: command.to_owned(),
            args: command.to_owned(),
            harness: Some(harness),
            forwards_sessions: false,
            names_session: None,
        }],
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::from_failures(BTreeMap::new()),
        ttyless_processes_reach: SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions,
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: Vec::new(),
        spawns: Vec::new(),
        home: None,
        lineage: LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    reconcile(
        &snapshot,
        &events,
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    )
}

/// The finding: an omp Session with no depth-2 file has no Card and is not Raised, however
/// loudly its Integration reports it.
#[test]
fn an_omp_session_start_without_a_catalog_file_mints_no_card() {
    let outcome = reconciled(HarnessKind::Omp, false);
    let card = id(HarnessKind::Omp);
    assert!(
        outcome
            .derived
            .cards
            .iter()
            .all(|rendered| rendered.id != card),
        "no Card until the Session's depth-2 file exists: {:#?}",
        outcome.derived.cards
    );
    assert!(
        !outcome.tracking.tracked().contains(&card),
        "a fileless omp Session must not be auto-Raised"
    );
}

/// Regression pin: once the file exists the same world is a Card on the hook-claimed pane.
#[test]
fn the_same_omp_session_is_a_card_on_its_pane_once_its_file_exists() {
    let outcome = reconciled(HarnessKind::Omp, true);
    let card = id(HarnessKind::Omp);
    let Some(rendered) = outcome
        .derived
        .cards
        .iter()
        .find(|rendered| rendered.id == card)
    else {
        panic!(
            "a catalogued live omp Session is a Card: {:#?}",
            outcome.derived.cards
        );
    };
    assert_ne!(rendered.state, CardState::Dead, "{rendered:#?}");
    assert_eq!(
        rendered
            .pane
            .as_ref()
            .map(agentlemancer_core::domain::VerifiedPane::pane),
        Some(PaneId::new(PANE)),
        "{rendered:#?}"
    );
}

/// Regression pin: the gap is omp's alone — a Claude Code `SessionStart` still mints a Card for
/// a Session its Catalog has not listed yet, exactly as before the arc.
#[test]
fn a_claude_code_session_start_still_mints_a_card_before_its_transcript_exists() {
    let outcome = reconciled(HarnessKind::ClaudeCode, false);
    let card = id(HarnessKind::ClaudeCode);
    assert!(
        outcome
            .derived
            .cards
            .iter()
            .any(|rendered| rendered.id == card),
        "Claude Code's hook channel keeps minting Cards: {:#?}",
        outcome.derived.cards
    );
}
