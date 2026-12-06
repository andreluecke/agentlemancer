//! Frames the real renderer draws, for the hermetic tests of the motion gauge's stimulus readers (bugfix-3 slice 1,
//! S1-A4). Included with `#[path]` by `motion_stimulus_tiers.rs` (the shared
//! library readers, per tier) and `ledger_efficiency.rs` (the gauge's own window predicates): no `WezTerm`, no process —
//! `agentlemancer_ui::frame_lines` (the `testkit` feature) draws the cockpit's frame for an owned world, the way the
//! shell does around one draw (the clock, the cosmetics, the layout and its settle, then the paint). Not every includer
//! uses every helper.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, SessionId, StateReason, TickId, Timestamp, TrackingState,
    TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, Design, GlyphTier, Glyphs, Notices, PerState, StateSince, ThemeMode,
    UiState, UiView,
};

/// The two presentations every test reads.
pub const MODES: [ThemeMode; 2] = [ThemeMode::Immersive, ThemeMode::Plain];

/// The three glyph tiers every test reads.
pub const TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

const PROJ: &str = "/w/proj";
const FEAT: &str = "/w/proj-feat";

/// M rows with room for the mascot under a small list; below 92, so no tip line.
pub const W: u16 = 80;
/// The frame's height.
pub const H: u16 = 40;

/// The width from which the immersive footer draws its tip line (`render::TIP_MIN_WIDTH`).
pub const TIP_W: u16 = 92;

/// A Card id of `harness` and `session`.
pub fn id(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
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

fn chamber(path: &str, main: bool, short: &str, cards: &[CardId]) -> Chamber {
    let id = PathBuf::from(path);
    Chamber {
        short: short.to_owned(),
        title: id
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id: ChamberId::new(id),
        branch: None,
        main,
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
        facts: ChamberFacts::not_asked(),
        cards: cards.to_vec(),
        places: Vec::new(),
    }
}

fn tracking() -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    })
}

/// The owned inputs of a frame: one project, its main checkout and the linked worktree `feat`.
pub struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
    cockpit: CockpitFacts,
}

impl Scene {
    /// `cards`, each in the main checkout (`true`) or in `feat`.
    fn new(cards: Vec<(Card, bool)>) -> Self {
        let in_place = |main: bool| -> Vec<CardId> {
            cards
                .iter()
                .filter(|(_, at)| *at == main)
                .map(|(card, _)| card.id.clone())
                .collect()
        };
        let (main, feat) = (in_place(true), in_place(false));
        let cards: Vec<Card> = cards.into_iter().map(|(card, _)| card).collect();
        Self {
            derived: Derived {
                tick: TickId::new(7),
                crypts: vec![Crypt {
                    id: CryptId::new(PathBuf::from(PROJ)),
                    title: "proj".to_owned(),
                    cards: cards.iter().map(|card| card.id.clone()).collect(),
                    kind: CryptKind::Folder,
                    hidden: false,
                    chambers: vec![
                        chamber(PROJ, true, "main", &main),
                        chamber(FEAT, false, "feat", &feat),
                    ],
                }],
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: tracking(),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
            cockpit: CockpitFacts::EMPTY,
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
            cockpit: &self.cockpit,
        }
    }
}

/// Every state, one agent each: Waiting, Busy and Dead in `feat`; Done, Idle and Unknown in the main checkout.
pub fn world() -> Scene {
    Scene::new(vec![
        (
            card(
                id(HarnessKind::ClaudeCode, "waiting"),
                CardState::Waiting,
                "answer me",
            ),
            false,
        ),
        (
            card(
                id(HarnessKind::Opencode, "done"),
                CardState::Done,
                "ship it",
            ),
            true,
        ),
        (
            card(
                id(HarnessKind::Omp, "busy"),
                CardState::Busy,
                "working hard",
            ),
            false,
        ),
        (
            card(
                id(HarnessKind::ClaudeCode, "idle"),
                CardState::Idle,
                "tidy up",
            ),
            true,
        ),
        (
            card(
                id(HarnessKind::Opencode, "dead"),
                CardState::Dead,
                "old spike",
            ),
            false,
        ),
        (
            card(
                id(HarnessKind::Omp, "unknown"),
                CardState::Unknown,
                "who knows",
            ),
            true,
        ),
    ])
}

/// An Idle and a Dead agent: nothing needs you, nothing works — the mascot's idle world.
pub fn quiet() -> Scene {
    Scene::new(vec![
        (
            card(
                id(HarnessKind::ClaudeCode, "idle"),
                CardState::Idle,
                "tidy up",
            ),
            true,
        ),
        (
            card(
                id(HarnessKind::Opencode, "dead"),
                CardState::Dead,
                "old spike",
            ),
            false,
        ),
    ])
}

/// One agent in `state` in the main checkout, titled `title` and named `session` — and nothing else in the world.
pub fn only(state: CardState, session: &str, title: &str) -> Scene {
    Scene::new(vec![(
        card(id(HarnessKind::ClaudeCode, session), state, title),
        true,
    )])
}

/// A UI in `mode` and `tier`.
pub fn ui_of(mode: ThemeMode, tier: GlyphTier) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    ));
    ui.set_mode(mode);
    ui
}

/// One draw as the shell makes it at `ms` after an arbitrary origin: the clock, the cosmetics, the layout about to be
/// drawn and its settle, then the paint — the frame's text, one line per row.
pub fn draw(ui: &mut UiState, scene: &Scene, ms: i64, width: u16, height: u16) -> String {
    ui.set_clock(Timestamp::new(1_800_000_000_000 + ms));
    let view = scene.view();
    ui.advance_cosmetics(&view);
    let layout = agentlemancer_ui::render::frame_at(&view, ui, width, height);
    ui.settle_frame(&layout);
    agentlemancer_ui::frame_lines(&scene.view(), ui, width, height).join("\n")
}
