//! The owned world, the UI state and the frames Arc 20 slice 6's UI tests draw.
//! Shared by `immersive_startup_footer.rs`,
//! `immersive_animation.rs` and `reading_progress.rs` through `#[path]`; not a test target of its own
//! (cargo does not build `tests/support/*.rs` as one). Every file uses a different subset.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, each using a different subset"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, SessionId, StateReason, TickId, Timestamp, TrackingState,
    TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneEpoch, LedgerAnswer, LedgerBook, LedgerFacts, LedgerReading,
    LedgerRequestId, SourceGeneration, Sourced, Usd, Validity,
};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, Design, GlyphTier, Glyphs, Notices, PerState, StateSince, ThemeMode,
    UiState, UiView, draw,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

pub const TICK: u64 = 7;
pub const PROJ: &str = "/w/proj";
pub const FEAT: &str = "/w/proj-feat";

pub fn id(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
        session: SessionId::new(session.to_owned()),
    }
}

pub fn card(id: CardId, state: CardState, title: &str) -> Card {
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

pub fn chamber(path: &str, main: bool, short: &str, cards: &[CardId]) -> Chamber {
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

pub fn tracking() -> TrackingState {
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

/// The owned inputs of a frame.
pub struct Scene {
    pub derived: Derived,
    pub tracking: TrackingState,
    pub catalog: CatalogView,
    pub notices: Notices,
    pub since: StateSince,
    pub cockpit: CockpitFacts,
}

impl Scene {
    /// One project, `proj`: its main checkout and the linked worktree `feat`, holding `cards`
    /// where the flag says (`true`: the main checkout).
    pub fn new(cards: Vec<(Card, bool)>) -> Self {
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
                tick: TickId::new(TICK),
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

    /// No Card, no project: the world before the first gather.
    pub fn empty() -> Self {
        Self {
            derived: Derived {
                tick: TickId::new(0),
                crypts: Vec::new(),
                cards: Vec::new(),
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::default(),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
            cockpit: CockpitFacts::EMPTY,
        }
    }

    /// The same world with its project a **repository** (so `R` on its header enters the sweep) titled
    /// `title`.
    #[must_use]
    pub fn into_repository(mut self, title: &str) -> Self {
        for crypt in &mut self.derived.crypts {
            crypt.kind = agentlemancer_core::domain::CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: agentlemancer_core::domain::ListingState::NotAsked,
            };
            title.clone_into(&mut crypt.title);
        }
        self
    }

    pub fn view(&self) -> UiView<'_> {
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

    /// Sets `card`'s state (the world of a later install).
    pub fn set_state(&mut self, card: &CardId, state: CardState) {
        for found in &mut self.derived.cards {
            if found.id == *card {
                found.state = state;
            }
        }
    }
}

pub fn ui_of(mode: ThemeMode, tier: GlyphTier) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    ));
    ui.set_mode(mode);
    ui
}

pub fn immersive() -> UiState {
    ui_of(ThemeMode::Immersive, GlyphTier::Unicode)
}

pub fn frame(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Buffer {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    terminal.backend().buffer().clone()
}

/// Line `y` of `buffer`, trailing blanks trimmed.
pub fn line(buffer: &Buffer, y: u16) -> String {
    let width = buffer.area.width;
    (0..width)
        .map(|x| buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()))
        .collect::<String>()
        .trim_end()
        .to_owned()
}

/// Every line of `buffer`, joined by newlines.
pub fn text(buffer: &Buffer) -> String {
    (0..buffer.area.height)
        .map(|y| line(buffer, y))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The wall clock `ms` milliseconds after an arbitrary origin.
pub fn ts(ms: i64) -> Timestamp {
    Timestamp::new(1_800_000_000_000 + ms)
}

/// The ledger lane's clock at `ms`.
pub fn at(ms: u64) -> ElapsedMillis {
    ElapsedMillis::new(ms)
}

/// Facts with nothing read but `cost`.
pub fn cost_facts(cost: Fact<Usd>) -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.cost = Sourced::new(cost, FactSource::Transcript);
    facts
}

/// A book holding one current reading of `facts` per Card.
pub fn book_of(readings: Vec<(CardId, LedgerFacts)>) -> LedgerBook {
    let mut book = LedgerBook::new();
    for (n, (card, facts)) in readings.into_iter().enumerate() {
        let request = LedgerRequestId::new(u64::try_from(n).unwrap_or(0) + 1);
        book.demand(card.clone(), request);
        let installed = book.install(LedgerAnswer {
            card,
            validity: Validity {
                request,
                epoch: LaneEpoch::ZERO,
            },
            at: at(1_000),
            outcome: Ok(reading_of(facts)),
        });
        assert!(
            matches!(
                installed,
                agentlemancer_core::ledger::Installed::Accepted(_)
            ),
            "test setup: the reading is installed"
        );
    }
    book
}

pub fn reading_of(facts: LedgerFacts) -> LedgerReading {
    LedgerReading {
        generation: SourceGeneration::new(1),
        coverage: Coverage {
            bytes: 1_000,
            lines: 10,
            files: 1,
        },
        prices: None,
        facts,
        timing: agentlemancer_core::ledger::TimingEvidence::default(),
        timing_revision: 0,
    }
}
