//! ADR-0022: a local alias carrying a raw `ESC` never reaches a Raised Card's `title` unscrubbed.
//!
//! D3/D4: `scrub_title_text` (`agentlemancer_core::domain`) is the one home for this rule, and every
//! title-consuming boundary must route into it — never draw its own weaker copy. `reconcile.rs`'s
//! `build_card_facts` resolves `Card::title` as
//! `tracking.aliases().get(id).cloned().unwrap_or(native_title)`, with no scrub on either side:
//! this is one of the two unscrubbed paths R4 confirmed (the other is opencode's native title,
//! `crates/agentlemancer-agents/tests/opencode_title_scrub.rs`; the buried-Finder-row half of A4's
//! "both a Raised Card and a buried Finder row" is
//! `crates/agentlemancer-ui/tests/finder_alias_scrub.rs`).
//!
//! Wave 30's own finding is why this matters: the overlays are `Paragraph`-rendered and do not
//! filter control characters the way `Buffer::set_string` does, so a raw `ESC` reaching a drawn
//! title can speak `OSC 0` to the user's own terminal and rename agentlemancer's pane out from under
//! it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, HarnessKind, SessionId, SessionListing, TickId, Timestamp, TrackingState,
    TrackingStateParts, scrub_title_text,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
use agentlemancer_core::reconcile::{
    PortReach, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};

const NOW: i64 = 1_700_000_000_000;

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

#[test]
fn a_local_alias_with_a_raw_escape_reaches_a_raised_cards_title_scrubbed() {
    let id = card_id("s1");
    let hostile_alias = "renamed\u{1b}]0;pwned\u{07} pane".to_owned();

    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: id.clone(),
                title: "native title".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/w/proj"),
                last_active: Some(Timestamp::new(NOW)),
            }],
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: Vec::<RepoResolution>::new(),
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
        tracked: BTreeSet::from([id.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(id.clone(), hostile_alias)]),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    let raised = reconciled.derived.cards.iter().find(|found| found.id == id);
    let rendered = match raised {
        Some(found) => found.title.clone(),
        None => panic!("Card {id:?} must be Raised for this test to say anything"),
    };

    // The exact scrubbed value, not merely "no control characters survived": a `bool`-shaped
    // check like `all(is_title_text)` also passes if the implementation dropped the title
    // entirely or substituted unrelated safe text, neither of which is the fix (review finding
    // R3).
    let Some(expected) = scrub_title_text("renamed\u{1b}]0;pwned\u{07} pane") else {
        panic!("the hostile alias must scrub to non-empty text, or this fixture proves nothing");
    };
    assert_eq!(
        rendered, expected,
        "a title reaching a Card must equal `scrub_title_text`'s own answer for the raw alias, \
         not merely contain no control characters"
    );
}

/// The griller's own R5 ruling: an alias that `scrub_title_text` reduces to nothing (here, one
/// made entirely of control bytes and an OSC escape — no printable text at all) is **absent for
/// display**, not blank — it must yield to the folder's own (scrubbed) native title, exactly as
/// an unset alias already does, rather than showing an empty string a user could mistake for
/// `theme::UNTITLED`. `plan.rs`'s own `RefusalReason::BlankAlias` already refuses to *write* a
/// visibly blank alias, but that check runs on the raw bytes at rename time — it cannot see that
/// this alias's raw bytes are non-empty and non-whitespace (an escape sequence has real bytes)
/// while still scrubbing to nothing, so this is a distinct case the write-time gate cannot catch.
#[test]
fn an_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title() {
    let id = card_id("s1");
    // Every character here is in Unicode's control category (`char::is_control`) — C0 (`ESC`,
    // `BEL`, backspace, form feed) and C1 (`CSI`, `OSC`) — and none of them is printable payload,
    // unlike an OSC *sequence* (`ESC ] 0 ; text BEL`), whose digits, semicolon and text are
    // ordinary printable characters `scrub_title_text` leaves standing once the `ESC`/`BEL`
    // bytes around them are gone. `scrub_title_text` must answer `None` for this fixture, or it
    // is not testing the "reduces to nothing" case it claims to.
    let all_control_alias = "\u{1b}\u{07}\u{1b}\u{9d}\u{08}\u{0c}".to_owned();
    assert_eq!(
        scrub_title_text(&all_control_alias),
        None,
        "this fixture's alias must scrub to nothing, or it is not testing the case it claims to"
    );

    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: id.clone(),
                title: "native title".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/w/proj"),
                last_active: Some(Timestamp::new(NOW)),
            }],
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: Vec::<RepoResolution>::new(),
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
        tracked: BTreeSet::from([id.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(id.clone(), all_control_alias.clone())]),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    let raised = reconciled.derived.cards.iter().find(|found| found.id == id);
    let rendered = match raised {
        Some(found) => found.title.clone(),
        None => panic!("Card {id:?} must be Raised for this test to say anything"),
    };
    assert_eq!(
        rendered, "native title",
        "an alias that scrubs to nothing must yield to the Card's own (scrubbed) native title, \
         never render as an empty string"
    );

    // The verbatim, unscrubbed alias survives untouched in `TrackingState` — reconciling a title
    // is a read, never a write, and a hostile alias is not proof enough to discard a user's own
    // stored choice.
    assert_eq!(
        reconciled.tracking.aliases().get(&id),
        Some(&all_control_alias),
        "an alias that scrubs to nothing for display must still be the exact bytes a user wrote \
         when read back from `TrackingState` — this rule governs what is *shown*, never what is \
         *persisted*"
    );
}
