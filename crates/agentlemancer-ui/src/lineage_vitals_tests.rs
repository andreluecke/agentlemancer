//! `ADR-0052` decisions 2-3 for an expanded Lineage: a visible, unselected ancestor row is an
//! agent row like any other, so an immersive M list draws its health bar and gold and the ledger
//! lane is asked for its Card — and for no ancestor a fold, the viewport, `.`, S or plain hides.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, SessionId, StateReason, TickId, TrackingState,
    TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::reconcile::Derived;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

use crate::render::{frame_at, ledger_targets};
use crate::theme::load::built_in;
use crate::{
    CatalogView, CockpitFacts, DeadAgents, Design, GlyphTier, Glyphs, Notices, PerState, Row,
    Selection, StateSince, ThemeMode, UiState, UiView, draw,
};

const PROJ: &str = "/w/proj";

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: CardId, state: CardState, title: &str) -> Card {
    Card {
        id,
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(PROJ),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

/// An owned world: one folder project whose main checkout holds the Idle head `head` and, folded
/// behind it, the Dead `old` ancestor (`expanded`: the fold is open).
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    fn new(expanded: bool) -> Self {
        let (head, old) = (id("head"), id("old"));
        let mut head_card = card(head.clone(), CardState::Idle, "current line");
        head_card.lineage.folded = vec![old.clone()];
        let mut old_card = card(old.clone(), CardState::Dead, "old spike");
        old_card.lineage.superseded = true;
        let cards = vec![head.clone(), old.clone()];
        let mut facts = ChamberFacts::not_asked();
        facts.changed = GitAnswer::NotAsked;
        let chamber = Chamber {
            id: ChamberId::new(PathBuf::from(PROJ)),
            short: "main".to_owned(),
            title: "proj".to_owned(),
            branch: None,
            main: true,
            tree: TreeKind::Working,
            folder: GitAnswer::NotAsked,
            hidden: false,
            created: GitAnswer::NotAsked,
            head: GitAnswer::NotAsked,
            locked: GitAnswer::NotAsked,
            prunable: GitAnswer::NotAsked,
            listing: ListingProvenance::Resolved,
            location: GitAnswer::NotAsked,
            upstream: GitAnswer::NotAsked,
            facts,
            cards: cards.clone(),
            places: Vec::new(),
        };
        Self {
            derived: Derived {
                tick: TickId::new(1),
                crypts: vec![Crypt {
                    id: CryptId::new(PathBuf::from(PROJ)),
                    title: "proj".to_owned(),
                    cards,
                    kind: CryptKind::Folder,
                    hidden: false,
                    chambers: vec![chamber],
                }],
                cards: vec![head_card, old_card],
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::new(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![CryptId::new(PathBuf::from(PROJ))],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: if expanded {
                    BTreeSet::from([head])
                } else {
                    BTreeSet::new()
                },
                seen: BTreeMap::new(),
                crypts_added: BTreeSet::new(),
                crypts_hidden: BTreeSet::new(),
                folded_chambers: BTreeSet::new(),
            }),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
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
            cockpit: &CockpitFacts::EMPTY,
        }
    }
}

/// A unicode UI in `mode` with the head selected.
fn ui(mode: ThemeMode) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        built_in(),
        Glyphs::new(GlyphTier::Unicode, PerState::Distinct),
    ));
    ui.set_mode(mode);
    ui.select(Selection::Card(id("head")));
    ui
}

fn demanded(scene: &Scene, ui: &mut UiState, width: u16, height: u16) -> Vec<CardId> {
    ui.set_frame_size(width, height);
    ledger_targets(&scene.view(), ui)
        .into_iter()
        .map(|target| target.card)
        .collect()
}

fn ancestor_is_placed(scene: &Scene, ui: &UiState, width: u16, height: u16) -> bool {
    frame_at(&scene.view(), ui, width, height)
        .list
        .placed
        .iter()
        .any(|placed| matches!(&placed.row, Row::FoldedCard { card, .. } if *card == id("old")))
}

/// The drawn text line holding `needle`.
fn line_with(scene: &Scene, ui: &UiState, width: u16, height: u16, needle: &str) -> Option<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).ok()?;
    terminal.draw(|frame| draw(frame, &scene.view(), ui)).ok()?;
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect::<String>()
        })
        .find(|line| line.contains(needle))
}

#[test]
fn a_visible_unselected_ancestor_wears_vitals_and_is_demanded_after_the_selected_head() {
    let scene = Scene::new(true);
    for width in [80, 92, 187] {
        let mut ui = ui(ThemeMode::Immersive);
        assert!(ancestor_is_placed(&scene, &ui, width, 20), "{width}");
        assert_eq!(
            demanded(&scene, &mut ui, width, 20),
            vec![id("head"), id("old")],
            "{width}"
        );
        // Its own right-anchored health bar and gold (the ledger has not been read: unknown, never 0).
        let line = line_with(&scene, &ui, width, 20, "old spike")
            .unwrap_or_else(|| panic!("the ancestor row at {width}"));
        assert!(
            line.contains('♥') && line.contains("$?"),
            "{width}: {line:?}"
        );
        assert!(!line.contains("0%"), "{width}: {line:?}");
    }
}

#[test]
fn an_ancestor_a_fold_the_viewport_dot_s_or_plain_hides_is_not_demanded() {
    let open = Scene::new(true);
    let closed = Scene::new(false);

    // A closed fold places no ancestor row.
    let mut ui_closed = ui(ThemeMode::Immersive);
    assert!(!ancestor_is_placed(&closed, &ui_closed, 92, 20));
    assert_eq!(demanded(&closed, &mut ui_closed, 92, 20), vec![id("head")]);

    // `.` hides a Dead ancestor.
    let mut hidden = ui(ThemeMode::Immersive);
    hidden.set_dead_agents(DeadAgents::Hidden);
    assert!(!ancestor_is_placed(&open, &hidden, 92, 20));
    assert_eq!(demanded(&open, &mut hidden, 92, 20), vec![id("head")]);

    // S (below 80) and plain draw and demand nothing of an ancestor's vitals.
    for (mode, width) in [
        (ThemeMode::Immersive, 40),
        (ThemeMode::Immersive, 79),
        (ThemeMode::Plain, 92),
        (ThemeMode::Plain, 187),
    ] {
        let mut ui = ui(mode);
        assert_eq!(
            demanded(&open, &mut ui, width, 20),
            vec![id("head")],
            "{mode:?} at {width}"
        );
        if let Some(line) = line_with(&open, &ui, width, 20, "old spike") {
            assert!(!line.contains('♥'), "{mode:?} at {width}: {line:?}");
        }
    }

    // A frame too short to place the ancestor row demands only the head: demanded exactly when
    // placed, and both cases occur between 1 and 19 rows.
    let mut short = ui(ThemeMode::Immersive);
    let mut seen = (false, false);
    for height in 1..20 {
        let placed = ancestor_is_placed(&open, &short, 92, height);
        let got = demanded(&open, &mut short, 92, height);
        assert_eq!(got.contains(&id("old")), placed, "height {height}: {got:?}");
        assert_eq!(got.first(), Some(&id("head")), "height {height}: {got:?}");
        if placed {
            seen.0 = true;
        } else {
            seen.1 = true;
        }
    }
    assert_eq!(
        seen,
        (true, true),
        "the heights cover placed and scrolled off"
    );
}
