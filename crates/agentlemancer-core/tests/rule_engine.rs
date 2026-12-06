//! Arc 14, criterion 9 — no match proves nothing (`ADR-0030`; herdr's idle fallback refused).
//!
//! Every screen no rule matches — the zsh prompt, the yazi screen, agentlemancer's own sidebar, and
//! the empty and blank-row screens moved here from `screen.rs`'s retired matcher tests (Q19 seq 5)
//! — is no pick at all: the Card reads exactly what the other signals derived, Unknown when they
//! derived nothing, and a fresh report is never withdrawn.

use agentlemancer_core::domain::CardState;
use agentlemancer_core::rules::{PaneSurface, RuleSet};

mod support;

use support::{
    PANE, World, ago, claude, claude_like_rules, reason_of, screen, state_of, working_screen,
};

const ZSH: &str =
    include_str!("../../agentlemancer-e2e/fixtures/screens/none-zsh-prompt.screen.txt");
const YAZI: &str =
    include_str!("../../agentlemancer-e2e/fixtures/screens/none-yazi-file-manager.screen.txt");
const SIDEBAR: &str =
    include_str!("../../agentlemancer-e2e/fixtures/screens/none-agentlemancer-sidebar.screen.txt");

fn no_match_screens() -> [(&'static str, &'static str); 5] {
    [
        ("zsh prompt", ZSH),
        ("yazi", YAZI),
        ("agentlemancer sidebar", SIDEBAR),
        ("empty", ""),
        ("blank rows", "   \n   \n"),
    ]
}

#[test]
fn a_screen_no_rule_matches_is_no_pick_at_all() {
    let rules = claude_like_rules();
    for (name, text) in no_match_screens() {
        assert_eq!(
            rules.evaluate(&PaneSurface {
                title: None,
                screen: Some(text),
            }),
            None,
            "{name}"
        );
    }
}

#[test]
fn a_live_card_whose_screen_matches_nothing_reads_unknown_never_idle() {
    let id = claude("s1");
    let baseline = World::one_claude().tick();
    for (name, text) in no_match_screens() {
        let mut world = World::one_claude();
        world.rules = claude_like_rules();
        let screens = vec![screen(&world, PANE, text.to_owned())];
        let outcome = world.two_pass(screens).1;
        assert_eq!(state_of(&outcome, &id), Some(CardState::Unknown), "{name}");
        assert_eq!(
            reason_of(&outcome, &id),
            reason_of(&baseline, &id),
            "{name}"
        );
    }
}

#[test]
fn a_screen_that_matches_nothing_withdraws_nothing_another_signal_established() {
    let id = claude("s1");
    for (kind, expected) in [
        ("UserPromptSubmit", CardState::Busy),
        ("PermissionRequest", CardState::Waiting),
        ("Stop", CardState::Idle),
    ] {
        for (name, text) in no_match_screens() {
            let mut reference = World::one_claude();
            reference.hook(kind, ago(1_000), 1);
            let baseline = reference.tick();

            let mut world = World::one_claude();
            world.rules = claude_like_rules();
            world.hook(kind, ago(1_000), 1);
            let screens = vec![screen(&world, PANE, text.to_owned())];
            let outcome = world.two_pass(screens).1;
            assert_eq!(state_of(&outcome, &id), Some(expected), "{kind} / {name}");
            assert_eq!(
                reason_of(&outcome, &id),
                reason_of(&baseline, &id),
                "{kind} / {name}"
            );
        }
    }
}

#[test]
fn a_refused_manifest_contributes_nothing_either() {
    use agentlemancer_core::rules::RuleRefusal;
    let id = claude("s1");
    let mut world = World::one_claude();
    world.rules = RuleSet::refused(RuleRefusal::Unparsable {
        expected: "a TOML table".to_owned(),
        found: "garbage".to_owned(),
    });
    world.panes[0].pane_title = Some("◐ Claude Code".to_owned());
    let screens = vec![screen(&world, PANE, working_screen())];
    assert_eq!(
        state_of(&world.two_pass(screens).1, &id),
        Some(CardState::Unknown)
    );
    assert_eq!(world.rules.rules(), []);
    assert!(world.rules.refusal().is_some());
}
