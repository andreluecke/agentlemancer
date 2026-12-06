//! A2's first-frame contract: diagnostic ink, no Card and no empty-world claim.

use agentlemancer_core::domain::{TickId, TrackingState};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{CatalogView, CockpitFacts, Notices, StateSince, UiState, UiView, draw};
use ratatui::Terminal;
use ratatui::backend::TestBackend;

fn frame(words: Words) -> String {
    let derived = Derived {
        tick: TickId::new(0),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let view = UiView {
        derived: &derived,
        tracking: &tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &StateSince::default(),
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    };
    let mut ui = UiState::new();
    ui.set_mode(match words {
        Words::Plain => agentlemancer_ui::ThemeMode::Plain,
        Words::Necromancer => agentlemancer_ui::ThemeMode::Immersive,
    });
    ui.await_first_snapshot();
    let mut terminal = match Terminal::new(TestBackend::new(40, 4)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("test terminal must open: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, &view, &ui)) {
        panic!("startup frame must draw: {error}");
    }
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(ratatui::buffer::Cell::symbol)
        .collect()
}

#[test]
fn startup_draws_one_identical_diagnostic_and_no_cards_in_both_vocabularies() {
    // Arc 20 slice 6 (ADR-0054): plain keeps the
    // diagnostic; immersive draws its title screen instead. Neither claims an empty world.
    let necromancer = frame(Words::Necromancer);
    let plain = frame(Words::Plain);
    assert_ne!(
        necromancer, plain,
        "immersive draws the title screen, plain today's line"
    );
    assert!(plain.contains("observing the first tick..."));
    assert!(necromancer.contains("Waiting for the first observation"));
    assert!(!necromancer.contains("observing the first tick..."));
    for drawn in [&necromancer, &plain] {
        assert!(!drawn.contains("no Raised Sessions"));
        assert!(!drawn.contains("no sessions shown"));
    }
}
