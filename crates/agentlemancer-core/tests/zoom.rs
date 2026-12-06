//! Rule Z (`ADR-0033`, R1, R2, R30): `z` zooms agentlemancer's own pane the opposite way
//! from what a **fresh** observation of it says, and refuses with the reason as data otherwise.
//! The shell's half — the clock and the accepted tick — is pinned in `crates/agentlemancer/src/run.rs`
//! (R37); this is the core half, with the fact injected.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{PaneId, TabId, TickId, TrackingState, WindowId};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{
    Command, FRESH_TICK_MILLIS, Intent, OwnPaneFact, PlanFacts, Planned, Refusal, RefusalReason,
    RepoRoot, plan,
};
use agentlemancer_core::ports::{OwnPane, PaneObservation, Zoom};
use agentlemancer_core::reconcile::Derived;

const OWN: u64 = 4;

fn no_derived() -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    }
}

fn facts(own_pane: OwnPaneFact) -> PlanFacts {
    PlanFacts {
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        target: None,
        chamber_of: BTreeMap::new(),
        own_pane,
    }
}

fn zoom(own_pane: OwnPaneFact) -> Planned {
    plan(
        Intent::Zoom,
        &no_derived(),
        &TrackingState::default(),
        &facts(own_pane),
    )
}

fn refused(reason: RefusalReason) -> Planned {
    Planned::Refuse(Refusal {
        refused: Intent::Zoom,
        reason,
    })
}

fn listed(pane: u64, is_zoomed: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(pane),
        tab: TabId::new(1),
        window: WindowId::new(1),
        workspace: "default".to_owned(),
        cwd: None,
        tty: None,
        tab_title: None,
        is_active: true,
        is_zoomed,
        pane_title: None,
    }
}

#[test]
fn an_unzoomed_own_pane_is_zoomed_in_and_a_zoomed_one_out() {
    // R1: the direction is the observed state's opposite, absolute, never a toggle.
    for (zoomed, direction) in [(false, Zoom::In), (true, Zoom::Out)] {
        assert_eq!(
            zoom(OwnPaneFact::Observed {
                pane: PaneId::new(OWN),
                zoomed,
            }),
            Planned::Do(
                Command::SetZoom {
                    pane: OwnPane::for_test(PaneId::new(OWN)),
                    zoom: direction,
                },
                Vec::new(),
            ),
            "observed zoomed: {zoomed}"
        );
    }
}

#[test]
fn outside_wezterm_or_off_the_list_zoom_refuses_with_the_reason_as_data() {
    assert_eq!(
        zoom(OwnPaneFact::NotInWezterm),
        refused(RefusalReason::NotInsideWezterm)
    );
    assert_eq!(
        zoom(OwnPaneFact::Unobserved {
            pane: PaneId::new(OWN),
        }),
        refused(RefusalReason::OwnPaneUnobserved {
            pane: PaneId::new(OWN),
        })
    );
}

#[test]
fn a_direction_read_from_a_stale_tick_is_refused_never_acted_on() {
    // The planner's injected-`Stale` case (step0-r2 audit): no `SetZoom`, and the age carried.
    assert_eq!(
        zoom(OwnPaneFact::Stale {
            pane: PaneId::new(OWN),
            age: 3_000,
        }),
        refused(RefusalReason::OwnPaneStale { age_millis: 3_000 })
    );
}

#[test]
fn the_fact_is_fresh_strictly_below_the_bound_and_stale_at_it() {
    let panes = [listed(1, false), listed(OWN, true)];
    assert_eq!(FRESH_TICK_MILLIS, 2_500);
    assert_eq!(
        OwnPaneFact::observe(Some(PaneId::new(OWN)), &panes, Some(2_499)),
        OwnPaneFact::Observed {
            pane: PaneId::new(OWN),
            zoomed: true,
        }
    );
    assert_eq!(
        OwnPaneFact::observe(Some(PaneId::new(OWN)), &panes, Some(2_500)),
        OwnPaneFact::Stale {
            pane: PaneId::new(OWN),
            age: 2_500,
        }
    );
}

#[test]
fn the_fact_reads_only_the_own_pane_and_never_an_undated_list() {
    // Another pane's `is_zoomed` is never borrowed for agentlemancer's own (R2).
    let others = [listed(1, true)];
    assert_eq!(
        OwnPaneFact::observe(Some(PaneId::new(OWN)), &others, Some(0)),
        OwnPaneFact::Unobserved {
            pane: PaneId::new(OWN),
        }
    );
    // A list the shell cannot date is not acted on, whatever it holds.
    assert_eq!(
        OwnPaneFact::observe(Some(PaneId::new(OWN)), &[listed(OWN, false)], None),
        OwnPaneFact::Unobserved {
            pane: PaneId::new(OWN),
        }
    );
    assert_eq!(
        OwnPaneFact::observe(None, &[listed(OWN, false)], Some(0)),
        OwnPaneFact::NotInWezterm
    );
}

#[test]
fn every_zoom_refusal_says_zoom_and_the_remedy_in_both_forms_and_vocabularies() {
    for reason in [
        RefusalReason::NotInsideWezterm,
        RefusalReason::OwnPaneUnobserved {
            pane: PaneId::new(OWN),
        },
        RefusalReason::OwnPaneStale { age_millis: 2_500 },
    ] {
        for words in [Words::Necromancer, Words::Plain] {
            for text in [reason.full_in(words), reason.compact_in(words)] {
                assert!(text.starts_with("cannot zoom"), "{text}");
                assert!(!text.contains("toggle"), "{text}");
            }
        }
    }
    assert!(
        RefusalReason::OwnPaneStale { age_millis: 2_500 }
            .full_in(Words::Necromancer)
            .contains("last refreshed 2.5s ago"),
        "the stale refusal says how long the list has not refreshed"
    );
    assert!(
        RefusalReason::OwnPaneUnobserved {
            pane: PaneId::new(OWN),
        }
        .compact_in(Words::Plain)
        .contains("pane 4"),
        "the unobserved refusal names the pane"
    );
}
