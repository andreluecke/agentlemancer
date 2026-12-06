//! Arc 20 slice 5, acceptance A1 (P5.1) and A2 (P5.2): the character sheet A and the
//! Journal of the immersive mode (ADR-0052).
//!
//! Every test draws real frames through [`draw`] into a `TestBackend` and reads the cells back, and
//! reads the frame's own geometry ([`frame_at`]) and the preview gate ([`preview_target`]) — what a
//! terminal shows, what a click lands on and what the preview lane is allowed to read:
//!
//! - `p5_1_*` — the full sheet's order at 187 columns; every state, harness and fact quality; the
//!   compact sheet and its Journal in `I` at 40 and 92 with every fact below; the short side A at
//!   105–124; a short height; non-agent subjects; every harness wearing every avatar, through a
//!   state change; a hostile class; plain without decoration; ascii 7-bit;
//! - `p5_2_*` — the Journal's header, statuses and gate; no reading of another identity; inert
//!   controls; each action's click equal to its key; no attendance from drawing.
//!
//! The portraits are checked against an oracle written here by hand — the toy's pixel
//! maps, the pixel → role table and the half-block rule — never from the renderer's own tables.
//!
//! This file imports one symbol the slice adds, `UiState::set_decorations`; everything else
//! is today's public API.

#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "A missing cell or row is the test's failure."
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, InertText, ListingProvenance, PaneId, SessionId, StateReason, TickId,
    TrackingState, TrackingStateParts, TreeKind, VerifiedPane,
};
use agentlemancer_core::git_facts::{BranchName, ChamberFacts, GitAnswer, Inapplicable};
use agentlemancer_core::github::{
    AnswerKey, BranchEpochs, Checks, GithubFacts, MergeProgress, PrAnswer, PrFacts, PrNumber,
    PrState, PullRequest, ReviewState,
};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneEpoch, LedgerAnswer, LedgerBook, LedgerFacts, LedgerReading,
    LedgerRequestId, ModelName, Reason, SourceGeneration, Sourced, Span, Tokens, Usd, Validity,
};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::preview::{PanePreview, PreviewFailure, PreviewReading};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::{DetailLayout, PaneForm, frame_at, preview_target};
use agentlemancer_ui::theme::decoration::{Avatar, Decorations, HarnessDecoration};
use agentlemancer_ui::theme::roles::Rgb;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, Design, GlyphTier, Glyphs, InfoSubject, KeyCode, KeyEvent,
    KeyModifiers, KeyOutcome, MouseButton, MouseEvent, MouseEventKind, Notices, Overlay, PerState,
    RoleName, Section, Selection, StateSince, ThemeMode, UiState, UiView, draw, handle_key,
    handle_mouse,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const FEAT: &str = "/w/proj-feat";

/// The frame's clock and the accepted tick's instant: one second apart, inside the freshness bound.
const NOW: u64 = 6_000;
const ACCEPTED: u64 = 5_000;

/// Tall enough for the full sheet, its actions and a Journal of several rows.
const TALL: u16 = 45;

const WAITING_TITLE: &str = "answer the prompt";
const WAITING_PANE: u64 = 7;

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

fn id(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
        session: SessionId::new(session.to_owned()),
    }
}

fn waiting() -> CardId {
    id(HarnessKind::ClaudeCode, "waiting")
}
fn done() -> CardId {
    id(HarnessKind::Opencode, "done")
}
fn busy() -> CardId {
    id(HarnessKind::Omp, "busy")
}
fn idle() -> CardId {
    id(HarnessKind::ClaudeCode, "idle")
}
fn unknown() -> CardId {
    id(HarnessKind::Omp, "unknown")
}
fn dead() -> CardId {
    id(HarnessKind::Opencode, "dead")
}

fn verified(pane: u64) -> VerifiedPane {
    VerifiedPane::for_test(PaneId::new(pane), TickId::new(1))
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

fn sourced<T>(fact: Fact<T>, source: FactSource) -> Sourced<T> {
    Sourced::new(fact, source)
}

/// A busy-bearing stat whose wall and busy carry the same fact (no `(busy …)` bracket).
fn busy_time(fact: Fact<Span>) -> agentlemancer_core::ledger::BusyTime {
    let component = agentlemancer_core::ledger::TimeComponent::new(fact, FactSource::TurnRecords);
    agentlemancer_core::ledger::BusyTime {
        wall: component.clone(),
        busy: component,
    }
}

/// Waiting (cc): 12 turns, 61 % of an assumed 1,000,000 window left, an estimated $4.12, 37 tool
/// calls, `claude-opus-5-5`, 3.4 s model time, 12.0 s tool time.
fn waiting_facts() -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.turns = sourced(Fact::Exact(12), FactSource::Transcript);
    facts.tool_calls = sourced(Fact::Exact(37), FactSource::Transcript);
    facts.input = sourced(Fact::Exact(Tokens::new(52_400)), FactSource::Transcript);
    facts.output = sourced(Fact::Exact(Tokens::new(3_100)), FactSource::Transcript);
    facts.cache_read = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::Transcript);
    facts.cache_write = sourced(Fact::Exact(Tokens::new(0)), FactSource::Transcript);
    facts.context_used = sourced(Fact::Exact(Tokens::new(390_000)), FactSource::LatestRequest);
    facts.window = sourced(
        Fact::Assumed(Tokens::new(1_000_000)),
        FactSource::AssumedWindow,
    );
    facts.cost = sourced(
        Fact::Estimated(Usd::from_nanos(4_120_000_000)),
        FactSource::PriceTable,
    );
    facts.model = sourced(
        Fact::Exact(ModelName {
            provider: None,
            model: "claude-opus-5-5".to_owned(),
        }),
        FactSource::LatestRequest,
    );
    facts.model_time = busy_time(Fact::Exact(Span::from_millis(3_400)));
    facts.tool_time = busy_time(Fact::Exact(Span::from_millis(12_000)));
    facts
}

/// Done (oc): 3 turns, 95 % of an exact window left, a recorded zero cost.
fn done_facts() -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.turns = sourced(Fact::Exact(3), FactSource::MessageRows);
    facts.context_used = sourced(Fact::Exact(Tokens::new(10_000)), FactSource::MessageRows);
    facts.window = sourced(Fact::Exact(Tokens::new(200_000)), FactSource::ModelCatalog);
    facts.cost = sourced(Fact::Exact(Usd::from_nanos(0)), FactSource::SessionRow);
    facts
}

/// Idle (cc): a partial cost and an unknown context.
fn idle_facts() -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.turns = sourced(Fact::Exact(1), FactSource::Transcript);
    facts.context_used = sourced(
        Fact::Unknown(Reason::NotRecorded),
        FactSource::LatestRequest,
    );
    facts.window = sourced(
        Fact::Assumed(Tokens::new(1_000_000)),
        FactSource::AssumedWindow,
    );
    facts.cost = sourced(
        Fact::Partial(Usd::from_nanos(1_000_000_000)),
        FactSource::PriceTable,
    );
    facts
}

fn book_of(readings: Vec<(CardId, LedgerFacts)>) -> LedgerBook {
    let mut book = LedgerBook::new();
    for (n, (card, facts)) in readings.into_iter().enumerate() {
        let request = LedgerRequestId::new(u64::try_from(n).unwrap() + 1);
        book.demand(card.clone(), request);
        let installed = book.install(LedgerAnswer {
            card,
            validity: Validity {
                request,
                epoch: LaneEpoch::ZERO,
            },
            at: at(1_000),
            outcome: Ok(LedgerReading {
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
            }),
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

fn book() -> LedgerBook {
    book_of(vec![
        (waiting(), waiting_facts()),
        (done(), done_facts()),
        (idle(), idle_facts()),
    ])
}

/// A reading of `card`'s pane `pane`, started at 5000 ms.
fn reading(card: CardId, pane: u64, rows: &[&str]) -> PreviewReading {
    PreviewReading::Read(PanePreview {
        card,
        pane: PaneId::new(pane),
        read_at: at(ACCEPTED),
        rows: rows
            .iter()
            .map(|row| InertText::from_untrusted(row))
            .collect(),
    })
}

/// The owned inputs of a frame.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
    cockpit: CockpitFacts,
}

impl Scene {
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
            now: Some(at(NOW)),
            cockpit: &self.cockpit,
        }
    }

    fn card_mut(&mut self, wanted: &CardId) -> &mut Card {
        self.derived
            .cards
            .iter_mut()
            .find(|found| found.id == *wanted)
            .unwrap()
    }
}

/// One project, `proj` (a plain folder): its main checkout and the linked worktree `feat`. Waiting
/// (cc, permission, pane 7), Busy (om, pane 8) and Dead (oc) in `feat`; Done (oc, pane 9), Idle (cc,
/// pane 10) and Unknown (om, pane 11) in the main checkout. Ledger readings for Waiting, Done and
/// Idle; a reading of pane 7 accepted one second ago.
fn estate() -> Scene {
    let cards = vec![
        (
            Card {
                cause: Some(Cause::Permission),
                pane: Some(verified(WAITING_PANE)),
                ..card(waiting(), CardState::Waiting, WAITING_TITLE)
            },
            false,
        ),
        (
            Card {
                pane: Some(verified(9)),
                ..card(done(), CardState::Done, "ship the notes")
            },
            true,
        ),
        (
            Card {
                pane: Some(verified(8)),
                ..card(busy(), CardState::Busy, "refactor the parser")
            },
            false,
        ),
        (
            Card {
                pane: Some(verified(10)),
                ..card(idle(), CardState::Idle, "tidy up")
            },
            true,
        ),
        (
            Card {
                reason: StateReason::NeverSignalled,
                pane: Some(verified(11)),
                ..card(unknown(), CardState::Unknown, "silent one")
            },
            true,
        ),
        (card(dead(), CardState::Dead, "old spike"), false),
    ];
    let in_place = |main: bool| -> Vec<CardId> {
        cards
            .iter()
            .filter(|(_, at)| *at == main)
            .map(|(card, _)| card.id.clone())
            .collect()
    };
    let (main, feat) = (in_place(true), in_place(false));
    let cards: Vec<Card> = cards.into_iter().map(|(card, _)| card).collect();
    Scene {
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
        cockpit: CockpitFacts {
            ledger: Some(book()),
            preview: Some(reading(
                waiting(),
                WAITING_PANE,
                &["$ cargo test", "running 3 tests", "journal row three"],
            )),
            accepted_at: Some(at(ACCEPTED)),
            ..CockpitFacts::EMPTY
        },
    }
}

fn ui_of(mode: ThemeMode, tier: GlyphTier) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    ));
    ui.set_mode(mode);
    ui
}

fn immersive() -> UiState {
    ui_of(ThemeMode::Immersive, GlyphTier::Unicode)
}

fn plain() -> UiState {
    ui_of(ThemeMode::Plain, GlyphTier::Unicode)
}

/// `ui` sized `width` × `height` with `selection`.
fn selecting(mut ui: UiState, selection: Selection, width: u16, height: u16) -> UiState {
    ui.set_frame_size(width, height);
    ui.select(selection);
    ui
}

fn frame(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> Buffer {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    terminal.backend().buffer().clone()
}

/// The cells `[x, x + len)` of line `y`, joined.
fn cells(buffer: &Buffer, x: u16, y: u16, len: u16) -> String {
    (x..x + len)
        .map(|column| buffer.cell((column, y)).map_or(" ", |cell| cell.symbol()))
        .collect()
}

/// Every line of the frame, trailing blanks trimmed.
fn screen(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    (area.y..area.y + area.height)
        .map(|y| cells(buffer, area.x, y, area.width).trim_end().to_owned())
        .collect()
}

/// The detail pane the frame draws.
fn detail(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> DetailLayout {
    frame_at(view, ui, width, height)
        .detail
        .unwrap_or_else(|| panic!("a detail pane at {width}x{height}"))
}

/// The lines inside the pane's box (its border columns and its top and bottom lines left out),
/// each with its frame line, trimmed at both ends.
fn pane_lines(buffer: &Buffer, area: Rect) -> Vec<(u16, String)> {
    (area.y + 1..area.y + area.height.saturating_sub(1))
        .map(|y| {
            (
                y,
                cells(buffer, area.x + 1, y, area.width.saturating_sub(2))
                    .trim()
                    .to_owned(),
            )
        })
        .collect()
}

/// The first pane line holding `needle`, by its frame line.
fn y_holding(lines: &[(u16, String)], needle: &str) -> Option<u16> {
    lines
        .iter()
        .find(|(_, line)| line.contains(needle))
        .map(|(y, _)| *y)
}

fn line_holding<'a>(lines: &'a [(u16, String)], needle: &str) -> Option<&'a str> {
    lines
        .iter()
        .find(|(_, line)| line.contains(needle))
        .map(|(_, line)| line.as_str())
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

const HALF_BLOCKS: [&str; 3] = ["▀", "▄", "█"];

fn holds_half_block(buffer: &Buffer, area: Rect) -> bool {
    (area.y..area.y + area.height).any(|y| {
        (area.x..area.x + area.width).any(|x| {
            buffer
                .cell((x, y))
                .is_some_and(|cell| HALF_BLOCKS.contains(&cell.symbol()))
        })
    })
}

/// Whether any cell holds a character another program could steer a terminal with, or a bidi
/// override.
fn holds_control(buffer: &Buffer) -> bool {
    buffer.content().iter().any(|cell| {
        cell.symbol()
            .chars()
            .any(|ch| ch.is_control() || ch == '\u{202e}')
    })
}

// ---- the portrait oracle ------------------------------------------------------------------------

type Art = [&'static str; 12];

const SCRIBE: Art = [
    "....hhhh....",
    "...hHHHHh...",
    "..hHHHHHHh..",
    "..hHkkkkHh..",
    "..hkekkekh..",
    "..hkkkkkkh..",
    "...hkkkkh...",
    "..rhhhhhhr..",
    ".rHHhHHhHHr.",
    ".rHHhHHhHHr.",
    "rHHHhHHhHHHr",
    "rrrrrrrrrrrr",
];
const BONE_ARTIFICER: Art = [
    "....bbbb....",
    "...bBBBBb...",
    "..bBBBBBBb..",
    "..bkkbbkkb..",
    "..bkebbekb..",
    "..bBBkkBBb..",
    "...bBkkBb...",
    "....bbbb....",
    "..rrbbbbrr..",
    ".rHrbBBbrHr.",
    ".rHrbbbbrHr.",
    ".rrrrrrrrrr.",
];
const WISP: Art = [
    "....gggg....",
    "..gggggggg..",
    ".gggggggggg.",
    ".ggkkggkkgg.",
    ".ggkeggkegg.",
    ".gggggggggg.",
    ".gggkkkkggg.",
    ".gggggggggg.",
    ".gggrrrrggg.",
    ".gggggggggg.",
    ".gg.gggg.gg.",
    ".g...gg...g.",
];
const TOMB: Art = [
    "............",
    "....BBBB....",
    "...BbbbbB...",
    "..BbbbbbbB..",
    "..BbbBBbbB..",
    "..BbBBBBbB..",
    "..BbbBBbbB..",
    "..BbbBBbbB..",
    "..BbbbbbbB..",
    "..BbbbbbbB..",
    ".vBBBBBBBBv.",
    "vvvvvvvvvvvv",
];
const NECROMANCER: Art = [
    "....hhhh..c.",
    "...hHHHHh.b.",
    "..hHHHHHHhb.",
    "..hHkkkkHhb.",
    "..hkekkekhb.",
    "..hkkkkkkhb.",
    "...hkkkkh.b.",
    "..rhhhhhhrb.",
    ".rHHhHHhHHb.",
    ".rHHhHHhHHb.",
    "rHHHhHHhHHbr",
    "rrrrrrrrrrbr",
];

const fn art(avatar: Avatar) -> &'static Art {
    match avatar {
        Avatar::Scribe => &SCRIBE,
        Avatar::BoneArtificer => &BONE_ARTIFICER,
        Avatar::Wisp => &WISP,
        Avatar::Tomb => &TOMB,
        Avatar::Necromancer => &NECROMANCER,
    }
}

/// The ascii minis.
const fn mini(avatar: Avatar) -> [&'static str; 2] {
    match avatar {
        Avatar::Scribe => ["(oo)", "/==\\"],
        Avatar::BoneArtificer => ["[xx]", "/##\\"],
        Avatar::Wisp => ["(..)", "~~~~"],
        Avatar::Tomb => [".--.", "|++|"],
        Avatar::Necromancer => ["(oo)", "/||*"],
    }
}

const fn state_role(state: CardState) -> RoleName {
    match state {
        CardState::Dead => RoleName::StateDead,
        CardState::Busy => RoleName::StateBusy,
        CardState::Waiting => RoleName::StateWaiting,
        CardState::Idle => RoleName::StateIdle,
        CardState::Unknown => RoleName::StateUnknown,
        CardState::Done => RoleName::StateDone,
    }
}

/// The pixel → colour table.
fn pixel(ch: u8, state: CardState) -> Option<Rgb> {
    let theme = agentlemancer_ui::theme::load::built_in();
    let role = |name| theme.rgb(name);
    Some(match ch {
        b'h' => role(RoleName::TextDim).blend(role(RoleName::SurfaceBase), 0.62),
        b'H' => role(RoleName::TextSecondary).blend(role(RoleName::SurfaceBase), 0.45),
        b'k' => role(RoleName::TextInverse),
        b'e' => role(state_role(state)),
        b'b' => role(RoleName::TextPrimary),
        b'B' => role(RoleName::TextSecondary),
        b'g' => role(RoleName::TextPrimary).blend(role(RoleName::RoleFacet), 0.15),
        b'r' => role(RoleName::RoleFacet),
        b'v' => role(RoleName::StateIdle),
        b'c' => role(RoleName::RoleMatch),
        _ => return None,
    })
}

/// One expected portrait cell: its symbol, and the foreground and background it must wear (`None`:
/// not checked — an untouched cell, or the background of a single half block).
type Expected = (&'static str, Option<Rgb>, Option<Rgb>);

fn half_block(top: Option<Rgb>, bottom: Option<Rgb>) -> Expected {
    match (top, bottom) {
        (None, None) => (" ", None, None),
        (Some(a), None) => ("▀", Some(a), None),
        (None, Some(b)) => ("▄", Some(b), None),
        (Some(a), Some(b)) if a == b => ("█", Some(a), None),
        (Some(a), Some(b)) => ("▀", Some(a), Some(b)),
    }
}

/// The full portrait in the unicode tier: 6 lines of 12 cells.
fn unicode_portrait(avatar: Avatar, state: CardState) -> Vec<Vec<Expected>> {
    let art = art(avatar);
    (0..6)
        .map(|line| {
            let (top, bottom) = (art[2 * line].as_bytes(), art[2 * line + 1].as_bytes());
            (0..12)
                .map(|cell| half_block(pixel(top[cell], state), pixel(bottom[cell], state)))
                .collect()
        })
        .collect()
}

/// The full portrait in the ascii tier: 6 lines of 12 characters.
fn ascii_portrait(avatar: Avatar) -> Vec<String> {
    let [m0, m1] = mini(avatar);
    vec![
        "+----------+".to_owned(),
        "|          |".to_owned(),
        format!("|   {m0}   |"),
        format!("|   {m1}   |"),
        "|          |".to_owned(),
        "+----------+".to_owned(),
    ]
}

/// A portrait offset (at most 12) as a cell coordinate.
fn cell_u16(offset: usize) -> u16 {
    u16::try_from(offset).unwrap()
}

fn rgb(color: Color) -> Option<Rgb> {
    match color {
        Color::Rgb(red, green, blue) => Some(Rgb::new(red, green, blue)),
        _ => None,
    }
}

/// Where in `area` the unicode portrait's symbols are drawn, as its top-left cell.
fn find_unicode_portrait(
    buffer: &Buffer,
    area: Rect,
    expected: &[Vec<Expected>],
) -> Option<(u16, u16)> {
    let fits = |x: u16, y: u16| {
        expected.iter().enumerate().all(|(dy, line)| {
            line.iter().enumerate().all(|(dx, (symbol, _, _))| {
                buffer
                    .cell((x + cell_u16(dx), y + cell_u16(dy)))
                    .is_some_and(|cell| cell.symbol() == *symbol)
            })
        })
    };
    (area.y..(area.y + area.height).saturating_sub(6)).find_map(|y| {
        (area.x..(area.x + area.width).saturating_sub(12))
            .find_map(|x| fits(x, y).then_some((x, y)))
    })
}

fn find_ascii_portrait(buffer: &Buffer, area: Rect, expected: &[String]) -> Option<(u16, u16)> {
    (area.y..(area.y + area.height).saturating_sub(6)).find_map(|y| {
        (area.x..(area.x + area.width).saturating_sub(12)).find_map(|x| {
            expected
                .iter()
                .enumerate()
                .all(|(dy, line)| {
                    cells(buffer, x, y + cell_u16(dy), cell_u16(line.chars().count())) == *line
                })
                .then_some((x, y))
        })
    })
}

fn decorations_with(harness: HarnessKind, avatar: Avatar) -> Decorations {
    let mut decorations = Decorations::shipped();
    decorations.get_mut(harness).avatar = avatar;
    decorations
}

// ---- A1 (P5.1): information and layout ---------------------------------------------------------

#[test]
fn p5_1_the_full_sheet_draws_portrait_title_vitals_stats_quest_actions_and_journal_in_order() {
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let detail = detail(&view, &ui, 187, TALL);
    assert_eq!(detail.form, PaneForm::Facts, "187 draws the facts form");
    let buffer = frame(&view, &ui, 187, TALL);
    let lines = pane_lines(&buffer, detail.area);
    let text = || format!("{lines:#?}");

    // The border keeps the agent's title.
    assert!(
        cells(&buffer, detail.area.x, detail.area.y, detail.area.width).contains(WAITING_TITLE),
        "the box is titled with the agent's title"
    );
    let found = |needle: &str| {
        y_holding(&lines, needle).unwrap_or_else(|| panic!("{needle:?} on the sheet: {}", text()))
    };
    let class = found("claude-code · the Scribe");
    let state_line = found("Waiting");
    let level = found("Lv 12");
    let hp = found("HP");
    let gold = found("GOLD");
    let stats_rule = found("── Stats");
    let tools = found("tool calls");
    let quest = found("── Quest");
    let project = found("project");
    let actions = detail
        .action_zones
        .iter()
        .map(|zone| zone.area.y)
        .min()
        .unwrap_or_else(|| panic!("the sheet draws its actions: {}", text()));
    let journal = found("── Journal · pane 7 · read 1s ago");
    let order = [
        ("class", class),
        ("state", state_line),
        ("level", level),
        ("HP", hp),
        ("GOLD", gold),
        ("Stats", stats_rule),
        ("tool calls", tools),
        ("Quest", quest),
        ("project", project),
        ("actions", actions),
        ("Journal", journal),
    ];
    for pair in order.windows(2) {
        assert!(
            pair[0].1 < pair[1].1,
            "{} (line {}) before {} (line {}): {}",
            pair[0].0,
            pair[0].1,
            pair[1].0,
            pair[1].1,
            text()
        );
    }
    // The portrait: six lines of half blocks left of the side lines, starting on the class line.
    let expected = unicode_portrait(Avatar::Scribe, CardState::Waiting);
    let (_, top) = find_unicode_portrait(&buffer, detail.area, &expected)
        .unwrap_or_else(|| panic!("the scribe's portrait in the pane: {}", text()));
    assert_eq!(top, class, "the portrait's first line is the class line");
    assert!(hp > top + 5, "HP follows the portrait");

    let hp_line = line_holding(&lines, "HP").unwrap();
    assert!(
        hp_line.contains('♥') && hp_line.contains("61%*"),
        "{hp_line:?}"
    );
    assert!(
        line_holding(&lines, "tokens left").is_some_and(|line| line.contains("window assumed")),
        "the assumed window says so: {}",
        text()
    );
    let gold_line = line_holding(&lines, "GOLD").unwrap();
    assert!(
        gold_line.contains("~$4.12") && gold_line.contains("estimated"),
        "{gold_line:?}"
    );
    assert!(
        line_holding(&lines, "model").is_some_and(|line| line.contains("claude-opus-5-5")),
        "{}",
        text()
    );
    // The Journal's rows below its header.
    assert!(y_holding(&lines, "journal row three").is_some_and(|y| y > journal));
    // Nothing of the info overlay's internals, no deeds.
    for absent in ["ledger:", "generation", "/w/proj-feat", "raised", "deeds"] {
        assert!(
            !lines.iter().any(|(_, line)| line.contains(absent)),
            "{absent:?} is I's, not the sheet's: {}",
            text()
        );
    }
}

#[test]
fn p5_1_every_state_and_harness_reads_on_the_sheets_state_line() {
    for (found, state, class, glyph) in [
        (
            waiting(),
            CardState::Waiting,
            "claude-code · the Scribe",
            "!",
        ),
        (
            done(),
            CardState::Done,
            "opencode · the Bone Artificer",
            "✓",
        ),
        (busy(), CardState::Busy, "omp · the Wisp", "◐"),
        (idle(), CardState::Idle, "claude-code · the Scribe", "●"),
        (unknown(), CardState::Unknown, "omp · the Wisp", "◌"),
        (
            dead(),
            CardState::Dead,
            "opencode · the Bone Artificer",
            "○",
        ),
    ] {
        let scene = estate();
        let view = scene.view();
        let ui = selecting(immersive(), Selection::Card(found.clone()), 187, TALL);
        let detail = detail(&view, &ui, 187, TALL);
        let buffer = frame(&view, &ui, 187, TALL);
        let lines = pane_lines(&buffer, detail.area);
        let word = agentlemancer_ui::state_label_in(state, ui.words());
        assert!(
            line_holding(&lines, class).is_some(),
            "{state:?}: {class:?} on the sheet: {lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|(_, line)| line.contains(&format!("{glyph} {word}"))),
            "{state:?}: the state line reads `{glyph} {word}`: {lines:#?}"
        );
    }
}

#[test]
fn p5_1_every_quality_reads_in_its_own_words_and_unknown_is_never_zero() {
    // Waiting: estimated gold, assumed window. Done: exact window, a recorded zero. Idle: an
    // unknown context and a partial cost. Busy: never read (pending).
    for (found, hp, gold) in [
        (waiting(), "61%*", "~$4.12"),
        (done(), "95%", "$0.00"),
        (idle(), "♥ ?", "$?"),
        (busy(), "♥ ?", "$?"),
    ] {
        let scene = estate();
        let view = scene.view();
        let ui = selecting(immersive(), Selection::Card(found.clone()), 187, TALL);
        let detail = detail(&view, &ui, 187, TALL);
        let lines = pane_lines(&frame(&view, &ui, 187, TALL), detail.area);
        let context = format!("{}: {lines:#?}", found.session.as_str());
        let hp_line = line_holding(&lines, "HP").unwrap_or_else(|| panic!("{context}"));
        assert!(hp_line.contains(hp), "{context}: HP reads {hp:?}");
        assert!(!hp_line.contains("?*"), "{context}: no starred unknown");
        if hp.contains('?') {
            assert!(!hp_line.contains("0%"), "{context}: unknown is never 0%");
        }
        let gold_line = line_holding(&lines, "GOLD").unwrap_or_else(|| panic!("{context}"));
        assert!(gold_line.contains(gold), "{context}: GOLD reads {gold:?}");
    }
}

#[test]
fn p5_1_at_40_and_92_i_shows_the_compact_sheet_its_actions_the_journal_and_then_every_fact() {
    for width in [40, 92] {
        // At 40 the compact sheet's one-per-line Stats (I32) take 20 of the body's rows plus the
        // actions; the Journal needs its own minimum rows beyond them, so the frame there is taller.
        let height = if width == 40 { 34 } else { 30 };
        let scene = estate();
        let view = scene.view();
        let mut ui = selecting(
            immersive(),
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            height,
        );
        assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        assert!(matches!(
            ui.overlay(),
            Overlay::Info {
                subject: InfoSubject::Card(_),
                ..
            }
        ));
        let first = screen(&frame(&view, &ui, width, height)).join("\n");
        let context = format!("I at {width}:\n{first}");
        for needle in [
            "cc · the Scribe",
            "Lv 12 · HP ♥",
            "GOLD",
            "~$4.12",
            "Stats",
            "Quest",
            "── Journal · pane 7 · read 1s ago",
            Phrase::ActionJump.display(ui.words()),
        ] {
            assert!(first.contains(needle), "{context}\nmissing {needle:?}");
        }
        // EDITED (slice 5b, I32): Stats is a label/value table — the label and its value on one
        // line, aligned (was the packed pair `tool calls 37`).
        assert!(
            first
                .lines()
                .any(|line| line.contains("tool calls") && line.contains("37")),
            "{context}\nmissing the tool calls and their 37"
        );
        assert!(
            !first.contains("I all facts") && !first.contains("I every fact"),
            "{context}\nno self-referential hint and no `I` action inside `I`"
        );
        assert!(
            preview_target(&view, &frame_at(&view, &ui, width, height))
                .is_some_and(|target| target.card == waiting()),
            "{context}\nthe Journal on screen is read"
        );
        assert!(
            !first.contains("turns: 12"),
            "{context}\nthe facts follow the Journal"
        );

        // Scroll the whole column to its end (today's `j`, one line a press). The oracle is today's
        // complete `I` — plain, which slice 5 leaves unchanged — drawn on its own at this width:
        // every one of its lines (the first and last of them reaching the late provenance and raw
        // precision) must come up as a line of the immersive column, and the Journal must be
        // read exactly while some line of it is on screen.
        let oracle = complete_info_lines(width);
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut last = screen(&frame(&view, &ui, width, height));
        let mut steps = 0;
        loop {
            let text = last.join("\n");
            let target = preview_target(&view, &frame_at(&view, &ui, width, height));
            if text.contains("── Journal") {
                assert!(
                    target.is_some(),
                    "I at {width}, step {steps}: the Journal's header is on screen:\n{text}"
                );
            }
            seen.extend(last.iter().cloned());
            let _ = handle_key(key('j'), &mut ui, &view);
            let next = screen(&frame(&view, &ui, width, height));
            if next == last {
                break;
            }
            last = next;
            steps += 1;
            assert!(steps < 1000, "the scroll ends");
        }
        let end = last.join("\n");
        assert!(
            !end.contains("Journal"),
            "I at {width}: the end of the column is the facts:\n{end}"
        );
        assert!(
            preview_target(&view, &frame_at(&view, &ui, width, height)).is_none(),
            "I at {width}: a Journal scrolled off screen is not read"
        );
        for line in &oracle {
            assert!(
                seen.contains(line),
                "I at {width}: the fact line {line:?} of the complete info was never on screen"
            );
        }
        assert!(
            oracle.iter().any(|line| line.starts_with("note: assumed"))
                && oracle
                    .iter()
                    .any(|line| line.starts_with("handiwork: 12.0 s")),
            "the oracle reaches the late raw-precision and provenance facts: {oracle:#?}"
        );
        // Scrolling back brings the Journal, and its read, back.
        for _ in 0..=steps {
            let _ = handle_key(key('k'), &mut ui, &view);
        }
        assert!(
            preview_target(&view, &frame_at(&view, &ui, width, height)).is_some(),
            "I at {width}: back at the top the Journal is read again"
        );
    }
}

/// The lines of today's complete `I` for the Waiting agent at `width` — in plain, which slice 5
/// leaves unchanged (its overlay is the whole frame), less its heading and its two footer lines:
/// the independent oracle of "every fact" for the narrow immersive `I`.
fn complete_info_lines(width: u16) -> Vec<String> {
    let scene = estate();
    let view = scene.view();
    let mut ui = selecting(
        plain(),
        Selection::Attention(waiting(), Section::NeedsYou),
        width,
        400,
    );
    assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
    // The immersive column speaks the necromancer words for the four timing stats (the facts and
    // their order are the same): the plain oracle is read in them.
    let necromancer = |line: String| {
        line.replace("turn time", "in service")
            .replace("model time", "pondering")
            .replace("tool time", "handiwork")
            .replace("waiting time", "awaiting")
    };
    let lines: Vec<String> = screen(&frame(&view, &ui, width, 400))
        .into_iter()
        .filter(|line| !line.is_empty())
        .map(necromancer)
        .collect();
    assert!(lines.len() > 20, "today's complete info: {lines:#?}");
    lines[1..lines.len() - 2].to_vec()
}

/// The smallest frame height at which the immersive pane at `width` has room for its Journal
/// beside the Waiting agent's short side A.
fn height_with_journal(scene: &Scene, width: u16) -> u16 {
    let view = scene.view();
    (12..=400)
        .find(|height| {
            let ui = selecting(
                immersive(),
                Selection::Attention(waiting(), Section::NeedsYou),
                width,
                *height,
            );
            frame_at(&view, &ui, width, *height)
                .detail
                .is_some_and(|pane| pane.preview.is_some())
        })
        .unwrap_or_else(|| panic!("no frame height up to 400 leaves {width} columns a Journal"))
}

#[test]
fn p5_1_from_105_to_124_the_short_side_a_keeps_its_actions_and_the_remaining_journal() {
    // The pane's inner widths at these frames are 10, 20 and 29 cells (measured with `frame_at`):
    // the sheet's text wraps by words, a word wider than the pane breaking between graphemes, so
    // nothing is cut away — the fragments below are what each width shows.
    let scene = estate();
    let view = scene.view();
    let selection = Selection::Attention(waiting(), Section::NeedsYou);
    for (width, wanted) in [
        (105, &["Scri", "Lv 12", "♥", "61%*", "GOLD", "~$4.12"][..]),
        // EDITED (slice 5b, I33): 61 % fills 3 of 5 cells, the nearest (was ⌈⌉: 4).
        (
            115,
            &["Scribe", "Lv 12", "♥▰▰▰▱▱ 61%*", "GOLD", "~$4.12"][..],
        ),
        (
            124,
            &["cc · the Scribe", "Lv 12 · HP ♥▰▰▰▱▱ 61%*", "~$4.12"][..],
        ),
    ] {
        let height = height_with_journal(&scene, width);
        let mut ui = selecting(immersive(), selection.clone(), width, height);
        let pane = detail(&view, &ui, width, height);
        assert_eq!(pane.form, PaneForm::Short, "{width}: the short form");
        let buffer = frame(&view, &ui, width, height);
        let lines = pane_lines(&buffer, pane.area);
        let text = lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for needle in wanted {
            assert!(text.contains(needle), "{width}: {needle:?} in\n{text}");
        }
        assert!(
            holds_half_block(&buffer, pane.area),
            "{width}: the reduced portrait"
        );
        // The actions: kept, each zone exactly over its drawn label, inside the box.
        assert!(!pane.action_zones.is_empty(), "{width}: the actions");
        for zone in &pane.action_zones {
            assert_eq!(
                cells(&buffer, zone.area.x, zone.area.y, zone.area.width),
                zone.label,
                "{width}: a zone is its drawn label"
            );
            assert!(
                zone.area.x + zone.area.width < pane.area.x + pane.area.width,
                "{width}: inside the box"
            );
        }
        // The remaining Journal: its rule (cut at the pane's width), its rows, its read.
        let journal = pane
            .preview
            .unwrap_or_else(|| panic!("{width}: a Journal at {height}"));
        let header = cells(&buffer, journal.x, journal.y, journal.width);
        assert!(header.starts_with("── Journa"), "{width}: {header:?}");
        if width >= 115 {
            assert!(
                header.starts_with("── Journal · pane 7"),
                "{width}: {header:?}"
            );
        }
        // At the smallest height that has a Journal (`PREVIEW_MIN_ROWS` = 4, ADR-0034: a header
        // and three rows) the first body row is the reading's first, `$ cargo test`, cut at the
        // Journal's width as drawn (`…` as its last cell). The header is laid by
        // whole pieces, wrapped over as many rows as the width needs, each later row starting with
        // a piece (`pane …`, `read …`); the body starts under the last of them.
        let header_rows = (0..journal.height)
            .take_while(|offset| {
                let row = cells(&buffer, journal.x, journal.y + offset, journal.width);
                *offset == 0 || row.starts_with("pane ") || row.starts_with("read ")
            })
            .count();
        let header_rows = u16::try_from(header_rows).unwrap_or(1);
        if width == 124 {
            let header_text = (0..header_rows)
                .map(|offset| cells(&buffer, journal.x, journal.y + offset, journal.width))
                .collect::<Vec<_>>()
                .join(" ");
            assert!(header_text.contains("read"), "{width}: {header_text:?}");
        }
        let first_row = cells(&buffer, journal.x, journal.y + header_rows, journal.width);
        let first_text = "$ cargo test";
        let cap = usize::from(journal.width);
        let expected: String = if first_text.chars().count() > cap {
            first_text.chars().take(cap - 1).chain(['…']).collect()
        } else {
            first_text.to_owned()
        };
        assert_eq!(
            first_row.trim_end(),
            expected,
            "{width}: the first Journal row"
        );
        let target = preview_target(&view, &frame_at(&view, &ui, width, height))
            .unwrap_or_else(|| panic!("{width}: the drawn Journal is read"));
        assert_eq!(target.card, waiting());
        assert_eq!(target.pane.pane(), PaneId::new(WAITING_PANE));

        // `I` at these widths is today's complete info and reads nothing.
        assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        let info = screen(&frame(&view, &ui, width, height)).join("\n");
        assert!(
            info.contains("turns: 12") && !info.contains("Journal"),
            "{width}: I is today's complete info:\n{info}"
        );
        assert!(
            preview_target(&view, &frame_at(&view, &ui, width, height)).is_none(),
            "{width}: nothing is read under I"
        );
    }
    // With the sheet taking every row, the actions stay and the Journal says so, reading nothing.
    // EDITED (slice 5b, P7): the words are whole at every one of these widths, wrapped by
    // words where the pane is narrower than they are (was: cut to the pane's width at 105 and 115).
    for width in [105, 115, 124] {
        let height = 24;
        let ui = selecting(immersive(), selection.clone(), width, height);
        let pane = detail(&view, &ui, width, height);
        assert!(pane.preview.is_none(), "{width}: no Journal at {height}");
        assert!(!pane.action_zones.is_empty(), "{width}: the actions stay");
        let buffer = frame(&view, &ui, width, height);
        let at = pane
            .no_room
            .unwrap_or_else(|| panic!("{width}: the no-room words are placed"));
        assert_eq!(
            joined_rows(&buffer, at),
            "Journal needs more room",
            "{width}: its no-room words, whole"
        );
        assert!(
            preview_target(&view, &frame_at(&view, &ui, width, height)).is_none(),
            "{width}: no room, no read"
        );
    }
}

/// The rows of `area` in `buffer`, each trimmed, the non-empty ones joined by one blank: words
/// wrapped over several rows read back as one line.
fn joined_rows(buffer: &Buffer, area: Rect) -> String {
    (area.y..area.y + area.height)
        .map(|y| cells(buffer, area.x, y, area.width).trim().to_owned())
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn p5_1_the_short_side_a_counts_exactly_the_facts_a_short_height_hides() {
    // 124 columns: 29 cells, wide enough for the whole overflow line.
    let width = 124;
    let scene = estate();
    let view = scene.view();
    let selection = Selection::Attention(waiting(), Section::NeedsYou);
    // The facts rect's non-blank lines (the sheet's own, never the actions or the Journal).
    let facts_of = |height: u16| -> Vec<String> {
        let ui = selecting(immersive(), selection.clone(), width, height);
        let pane = detail(&view, &ui, width, height);
        let buffer = frame(&view, &ui, width, height);
        (pane.facts.y..pane.facts.y + pane.facts.height)
            .map(|y| {
                cells(&buffer, pane.facts.x, y, pane.facts.width)
                    .trim()
                    .to_owned()
            })
            .filter(|line| !line.is_empty())
            .collect()
    };
    let all = facts_of(120);
    assert!(
        !all.iter().any(|line| line.contains("facts · I all facts")),
        "everything fits at 120 rows: {all:#?}"
    );
    let short = facts_of(14);
    let overflow = short
        .iter()
        .find_map(|line| {
            line.strip_prefix('+')
                .and_then(|rest| rest.strip_suffix(" facts · I all facts"))
                .and_then(|n| n.parse::<usize>().ok())
        })
        .unwrap_or_else(|| panic!("the overflow line at 14 rows: {short:#?}"));
    let drawn = short.len() - 1;
    assert_eq!(
        overflow,
        all.len() - drawn,
        "the count is the non-blank lines not drawn: all {all:#?}\nshort {short:#?}"
    );
}

#[test]
fn p5_1_a_hostile_class_is_drawn_inert_and_the_native_identity_stays() {
    let scene = estate();
    let view = scene.view();
    let mut decorations = Decorations::shipped();
    // `Evil` leads, so it is on screen at the narrowest pane that draws a class (a word wider
    // than the pane breaks between graphemes, its head on a line of its own).
    *decorations.get_mut(HarnessKind::ClaudeCode) = HarnessDecoration {
        class: "Evil\u{1b}]0;pwned\u{7}\u{9b}2J\u{202e}One".to_owned(),
        avatar: Avatar::Scribe,
    };
    for width in [40, 115, 187] {
        let mut ui = immersive();
        ui.set_decorations(decorations.clone());
        let mut ui = selecting(
            ui,
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            TALL,
        );
        if width < 105 {
            assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        }
        let buffer = frame(&view, &ui, width, TALL);
        assert!(
            !holds_control(&buffer),
            "{width}: no control or bidi override reaches a cell"
        );
        let text = screen(&buffer).join("\n");
        let native = if width >= 125 {
            "claude-code ·"
        } else {
            "cc ·"
        };
        assert!(
            text.contains(native),
            "{width}: the native harness stays:\n{text}"
        );
        assert!(
            text.contains("Evil") && text.contains("<U+001B>"),
            "{width}: the class is drawn, its controls spelled:\n{text}"
        );
        if width == 187 {
            assert!(
                text.contains("Evil<U+001B>]0;pwned<U+0007><U+009B>2J<U+202E>One"),
                "{width}: the whole class, inert:\n{text}"
            );
        }
    }
}

#[test]
fn p5_1_a_short_height_at_187_draws_the_compact_sheet_and_keeps_the_actions() {
    let height = 18;
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        height,
    );
    let detail = detail(&view, &ui, 187, height);
    let buffer = frame(&view, &ui, 187, height);
    let lines = pane_lines(&buffer, detail.area);
    assert!(
        line_holding(&lines, "cc · the Scribe").is_some()
            && line_holding(&lines, "claude-code · the Scribe").is_none(),
        "the compact sheet's class line: {lines:#?}"
    );
    assert!(
        line_holding(&lines, "Lv 12 · HP ♥").is_some(),
        "one-line HP/GOLD: {lines:#?}"
    );
    assert!(!detail.action_zones.is_empty(), "the actions are kept");
    let journal = line_holding(&lines, "── Journal").is_some();
    let no_room = screen(&buffer)
        .iter()
        .any(|line| line.contains("Journal needs more room"));
    assert!(
        journal || no_room,
        "a Journal or its no-room words: {lines:#?}"
    );
}

#[test]
fn p5_1_a_project_a_worktree_a_plain_folder_and_no_selection_keep_todays_pane() {
    let scene = estate();
    let view = scene.view();
    let subjects = [
        Some(Selection::Crypt(CryptId::new(PathBuf::from(PROJ)))),
        Some(Selection::Chamber(ChamberId::new(PathBuf::from(FEAT)))),
        Some(Selection::Chamber(ChamberId::new(PathBuf::from(PROJ)))),
        None,
    ];
    for width in [115, 187] {
        for subject in &subjects {
            let pane = |mode| {
                let mut ui = ui_of(mode, GlyphTier::Unicode);
                ui.set_frame_size(width, TALL);
                if let Some(selection) = subject {
                    ui.select(selection.clone());
                }
                let detail = detail(&view, &ui, width, TALL);
                let buffer = frame(&view, &ui, width, TALL);
                (
                    detail
                        .fact_lines
                        .iter()
                        .map(|line| line.text().to_owned())
                        .collect::<Vec<_>>(),
                    holds_half_block(&buffer, detail.area),
                    pane_lines(&buffer, detail.area)
                        .into_iter()
                        .map(|(_, line)| line)
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            };
            let (plain_facts, _, _) = pane(ThemeMode::Plain);
            let (immersive_facts, art, text) = pane(ThemeMode::Immersive);
            assert_eq!(
                immersive_facts, plain_facts,
                "{subject:?} at {width}: today's facts in both modes"
            );
            assert!(!art, "{subject:?} at {width}: no portrait");
            for absent in ["Journal", "Stats", "Quest", "the Scribe", "♥"] {
                assert!(
                    !text.contains(absent),
                    "{subject:?} at {width}: no {absent:?} in\n{text}"
                );
            }
        }
    }
}

#[test]
fn p5_1_every_harness_wears_every_avatar_and_the_defaults_are_the_shipped_ones() {
    for (found, harness, default) in [
        (waiting(), HarnessKind::ClaudeCode, Avatar::Scribe),
        (done(), HarnessKind::Opencode, Avatar::BoneArtificer),
        (busy(), HarnessKind::Omp, Avatar::Wisp),
    ] {
        let state = match harness {
            HarnessKind::ClaudeCode => CardState::Waiting,
            HarnessKind::Opencode => CardState::Done,
            HarnessKind::Omp => CardState::Busy,
        };
        let scene = estate();
        let view = scene.view();
        // The default: no customization.
        let ui = selecting(immersive(), Selection::Card(found.clone()), 187, TALL);
        let area = detail(&view, &ui, 187, TALL).area;
        assert!(
            find_unicode_portrait(
                &frame(&view, &ui, 187, TALL),
                area,
                &unicode_portrait(default, state)
            )
            .is_some(),
            "{harness:?} wears {default:?} by default"
        );
        for avatar in Avatar::ALL {
            for tier in [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii] {
                let mut ui = ui_of(ThemeMode::Immersive, tier);
                ui.set_decorations(decorations_with(harness, avatar));
                let ui = selecting(ui, Selection::Card(found.clone()), 187, TALL);
                let buffer = frame(&view, &ui, 187, TALL);
                let shown = match tier {
                    GlyphTier::Ascii => {
                        find_ascii_portrait(&buffer, area, &ascii_portrait(avatar)).is_some()
                    }
                    GlyphTier::Unicode | GlyphTier::NerdFont => {
                        find_unicode_portrait(&buffer, area, &unicode_portrait(avatar, state))
                            .is_some()
                    }
                };
                assert!(
                    shown,
                    "{harness:?} configured {} in {}: {:#?}",
                    avatar.key(),
                    tier.key(),
                    pane_lines(&buffer, area)
                );
            }
        }
    }
}

#[test]
fn p5_1_a_state_change_keeps_the_portraits_cells_and_changes_only_the_eyes_glyph_and_word() {
    let theme = agentlemancer_ui::theme::load::built_in();
    let mut previous: Option<(u16, u16)> = None;
    for (state, glyph) in [
        (CardState::Waiting, "!"),
        (CardState::Busy, "◐"),
        (CardState::Dead, "○"),
    ] {
        let mut scene = estate();
        scene.card_mut(&waiting()).state = state;
        if state == CardState::Dead {
            scene.card_mut(&waiting()).pane = None;
        }
        let view = scene.view();
        let mut ui = immersive();
        ui.set_decorations(decorations_with(
            HarnessKind::ClaudeCode,
            Avatar::Necromancer,
        ));
        let ui = selecting(ui, Selection::Card(waiting()), 187, TALL);
        let detail = detail(&view, &ui, 187, TALL);
        let buffer = frame(&view, &ui, 187, TALL);
        let expected = unicode_portrait(Avatar::Necromancer, state);
        let (x, y) = find_unicode_portrait(&buffer, detail.area, &expected)
            .unwrap_or_else(|| panic!("{state:?}: the necromancer is kept"));
        if let Some(before) = previous {
            assert_eq!((x, y), before, "{state:?}: the portrait stays where it was");
        }
        previous = Some((x, y));
        // Every cell's colours as the oracle says: the eyes alone follow the state.
        for (dy, line) in expected.iter().enumerate() {
            for (dx, (symbol, fg, bg)) in line.iter().enumerate() {
                let cell = buffer.cell((x + cell_u16(dx), y + cell_u16(dy))).unwrap();
                if let Some(fg) = fg {
                    assert_eq!(rgb(cell.fg), Some(*fg), "{state:?} ({dx},{dy}) {symbol} fg");
                }
                if let Some(bg) = bg {
                    assert_eq!(rgb(cell.bg), Some(*bg), "{state:?} ({dx},{dy}) {symbol} bg");
                }
            }
        }
        // The eye pixel (art row 4, column 4: line 2, cell 4, its upper half) is the state's colour.
        let eye = buffer.cell((x + 4, y + 2)).unwrap();
        assert_eq!(
            eye.fg,
            theme.color(state_role(state)),
            "{state:?}: the eyes"
        );
        let lines = pane_lines(&buffer, detail.area);
        let word = agentlemancer_ui::state_label_in(state, ui.words());
        assert!(
            lines
                .iter()
                .any(|(_, line)| line.contains(&format!("{glyph} {word}"))),
            "{state:?}: `{glyph} {word}` on the state line: {lines:#?}"
        );
    }
}

#[test]
fn p5_1_plain_draws_todays_pane_no_class_no_portrait_and_no_journal() {
    let scene = estate();
    let view = scene.view();
    for width in [115, 187] {
        let ui = selecting(
            plain(),
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            TALL,
        );
        let detail = detail(&view, &ui, width, TALL);
        let buffer = frame(&view, &ui, width, TALL);
        let text = pane_lines(&buffer, detail.area)
            .into_iter()
            .map(|(_, line)| line)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            !holds_half_block(&buffer, detail.area),
            "{width}: no portrait"
        );
        for absent in ["the Scribe", "Journal", "♥", "Stats", "Quest"] {
            assert!(!text.contains(absent), "{width}: no {absent:?} in\n{text}");
        }
        if width >= 125 {
            for present in [
                "status",
                "harness",
                "ledger",
                "── Preview · pane 7 · read 1s ago",
            ] {
                assert!(text.contains(present), "{width}: {present:?} in\n{text}");
            }
        }
    }
    // Plain `I` at 40 is today's complete info, no sheet.
    let mut ui = selecting(
        plain(),
        Selection::Attention(waiting(), Section::NeedsYou),
        40,
        30,
    );
    assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
    let info = screen(&frame(&view, &ui, 40, 30)).join("\n");
    assert!(
        !info.contains("Journal") && !info.contains("the Scribe") && !info.contains('♥'),
        "plain I:\n{info}"
    );
}

#[test]
fn p5_1_ascii_sheets_are_seven_bit_and_say_their_overflow_in_ascii() {
    let scene = estate();
    let view = scene.view();
    for (width, height, open_info) in [(187, TALL, false), (124, TALL, false), (40, 30, true)] {
        let mut ui = selecting(
            ui_of(ThemeMode::Immersive, GlyphTier::Ascii),
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            height,
        );
        if open_info {
            assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        }
        let buffer = frame(&view, &ui, width, height);
        let text = screen(&buffer).join("\n");
        assert!(text.is_ascii(), "{width}: 7-bit:\n{text}");
        assert!(
            text.contains('[') && text.contains("61%*"),
            "{width}: the ascii bar:\n{text}"
        );
    }
    let ui = selecting(
        ui_of(ThemeMode::Immersive, GlyphTier::Ascii),
        Selection::Attention(waiting(), Section::NeedsYou),
        124,
        12,
    );
    let text = screen(&frame(&view, &ui, 124, 12)).join("\n");
    assert!(
        text.contains(" facts; I all facts"),
        "ascii overflow words:\n{text}"
    );
}

// ---- A2 (P5.2): the Journal and the actions -------------------------------------------------------

fn journal_frame(scene: &Scene, selection: Selection, height: u16) -> (Vec<String>, bool) {
    let view = scene.view();
    let ui = selecting(immersive(), selection, 187, height);
    let text = screen(&frame(&view, &ui, 187, height));
    let target = preview_target(&view, &frame_at(&view, &ui, 187, height)).is_some();
    (text, target)
}

#[test]
fn p5_2_the_journal_reads_the_selected_verified_pane_and_names_it() {
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let target = preview_target(&view, &frame_at(&view, &ui, 187, TALL))
        .unwrap_or_else(|| panic!("the drawn Journal is read"));
    assert_eq!(target.card, waiting());
    assert_eq!(target.pane.pane(), PaneId::new(WAITING_PANE));
    let text = screen(&frame(&view, &ui, 187, TALL)).join("\n");
    assert!(text.contains("── Journal · pane 7 · read 1s ago"), "{text}");
    assert!(text.contains("running 3 tests"), "{text}");
    assert!(
        !text.contains("preview ·"),
        "the immersive words only:\n{text}"
    );
}

#[test]
fn p5_2_every_journal_status_and_no_read_where_none_is_allowed() {
    // A blank screen: read, and said.
    let mut blank = estate();
    blank.cockpit.preview = Some(reading(waiting(), WAITING_PANE, &["", "   "]));
    let (text, read) = journal_frame(
        &blank,
        Selection::Attention(waiting(), Section::NeedsYou),
        TALL,
    );
    assert!(
        text.iter().any(|line| line.contains("blank screen")),
        "{text:#?}"
    );
    assert!(read, "a blank screen is still read");

    // No pane this tick, and a Dead agent: no verified pane, nothing read.
    let mut paneless = estate();
    paneless.card_mut(&waiting()).pane = None;
    for (scene, selection) in [
        (
            &paneless,
            Selection::Attention(waiting(), Section::NeedsYou),
        ),
        (&estate(), Selection::Card(dead())),
    ] {
        let (text, read) = journal_frame(scene, selection.clone(), TALL);
        assert!(
            text.iter().any(|line| line.contains("no verified pane")),
            "{selection:?}: {text:#?}"
        );
        assert!(!read, "{selection:?}: nothing is read");
    }

    // A stale tick: preview stale, nothing read.
    let mut stale = estate();
    stale.cockpit.accepted_at = Some(at(NOW - 3_000));
    let (text, read) = journal_frame(
        &stale,
        Selection::Attention(waiting(), Section::NeedsYou),
        TALL,
    );
    assert!(
        text.iter()
            .any(|line| line.contains("preview stale · the list last refreshed 3s ago")),
        "{text:#?}"
    );
    assert!(!read, "a stale tick permits no read");

    // A failed read: preview unavailable, and no rows of any earlier screen.
    let mut failed = estate();
    failed.cockpit.preview = Some(PreviewReading::Failed {
        card: waiting(),
        pane: PaneId::new(WAITING_PANE),
        at: at(ACCEPTED),
        why: PreviewFailure::NotReadable,
    });
    let (text, _) = journal_frame(
        &failed,
        Selection::Attention(waiting(), Section::NeedsYou),
        TALL,
    );
    assert!(
        text.iter()
            .any(|line| line.contains("preview unavailable · pane 7 not readable")),
        "{text:#?}"
    );
    assert!(
        !text.iter().any(|line| line.contains("running 3 tests")),
        "{text:#?}"
    );

    // Another identity's reading (an older pane of this Card) is never drawn.
    let mut other = estate();
    other.cockpit.preview = Some(reading(waiting(), 99, &["an old screen"]));
    let (text, _) = journal_frame(
        &other,
        Selection::Attention(waiting(), Section::NeedsYou),
        TALL,
    );
    assert!(
        text.iter().any(|line| line.contains("── Journal · pane 7"))
            && !text.iter().any(|line| line.contains("read 1s ago")),
        "{text:#?}"
    );
    assert!(
        !text.iter().any(|line| line.contains("an old screen")),
        "{text:#?}"
    );
}

#[test]
fn p5_2_no_room_says_journal_needs_more_room_and_reads_nothing() {
    let scene = estate();
    let (text, read) = journal_frame(
        &scene,
        Selection::Attention(waiting(), Section::NeedsYou),
        10,
    );
    assert!(
        text.iter()
            .any(|line| line.contains("Journal needs more room")),
        "{text:#?}"
    );
    assert!(!read, "no room, no read");
}

#[test]
fn p5_2_plain_speaks_the_same_header_and_statuses_under_its_own_name() {
    // Q44: `Journal` (immersive) / `Preview` (plain), the same `pane <id> · read <age> ago` header
    // and the same status words; plain keeps no word of its older labels.
    let plain_frame = |scene: &Scene, selection: Selection, height: u16| -> (String, bool) {
        let view = scene.view();
        let ui = selecting(plain(), selection, 187, height);
        let text = screen(&frame(&view, &ui, 187, height)).join("\n");
        let read = preview_target(&view, &frame_at(&view, &ui, 187, height)).is_some();
        (text, read)
    };
    let waiting_row = Selection::Attention(waiting(), Section::NeedsYou);
    let all = estate();
    let (text, read) = plain_frame(&all, waiting_row.clone(), TALL);
    assert!(
        text.contains("── Preview · pane 7 · read 1s ago") && text.contains("running 3 tests"),
        "{text}"
    );
    assert!(read, "the drawn Preview is read");

    let mut blank = estate();
    blank.cockpit.preview = Some(reading(waiting(), WAITING_PANE, &["", "   "]));
    let (text, _) = plain_frame(&blank, waiting_row.clone(), TALL);
    assert!(
        text.contains("blank screen") && !text.contains("(blank screen)"),
        "{text}"
    );

    let mut paneless = estate();
    paneless.card_mut(&waiting()).pane = None;
    for (scene, selection) in [
        (&paneless, waiting_row.clone()),
        (&estate(), Selection::Card(dead())),
    ] {
        let (text, read) = plain_frame(scene, selection, TALL);
        assert!(
            text.contains("no verified pane") && !text.contains("no preview:"),
            "{text}"
        );
        assert!(!read);
    }

    let mut stale = estate();
    stale.cockpit.accepted_at = Some(at(NOW - 3_000));
    let (text, read) = plain_frame(&stale, waiting_row.clone(), TALL);
    assert!(
        text.contains("preview stale · the list last refreshed 3s ago")
            && !text.contains("preview paused"),
        "{text}"
    );
    assert!(!read);

    let mut failed = estate();
    failed.cockpit.preview = Some(PreviewReading::Failed {
        card: waiting(),
        pane: PaneId::new(WAITING_PANE),
        at: at(ACCEPTED),
        why: PreviewFailure::NotReadable,
    });
    let (text, _) = plain_frame(&failed, waiting_row.clone(), TALL);
    assert!(
        text.contains("preview unavailable · pane 7 not readable")
            && !text.contains("running 3 tests"),
        "{text}"
    );

    let (text, read) = plain_frame(&all, waiting_row, 10);
    assert!(
        text.contains("Preview needs more room") && !text.contains("no room for the preview"),
        "{text}"
    );
    assert!(!read, "no room, no read");
    assert!(
        !text.contains("Journal"),
        "plain never says Journal:\n{text}"
    );
}

#[test]
fn p5_2_controls_osc_and_a_hostile_title_reach_the_sheet_and_the_journal_inert() {
    let mut scene = estate();
    scene.card_mut(&waiting()).title = "evil \u{1b}]0;pwn\u{7} title \u{9b}31m".to_owned();
    scene.cockpit.preview = Some(reading(
        waiting(),
        WAITING_PANE,
        &[
            "\u{1b}[31mred\u{1b}[0m",
            "osc \u{1b}]52;c;Zm9v\u{7} end",
            "c1 \u{9b}2J",
        ],
    ));
    let view = scene.view();
    for (width, open_info) in [(187, false), (40, true)] {
        let mut ui = selecting(
            immersive(),
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            TALL,
        );
        if open_info {
            assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        }
        let buffer = frame(&view, &ui, width, TALL);
        assert!(!holds_control(&buffer), "{width}: every control is inert");
        assert!(
            screen(&buffer).join("\n").contains("── Journal"),
            "{width}: the Journal is drawn"
        );
    }
}

#[test]
fn p5_2_an_action_zones_click_is_its_key_on_the_full_and_the_short_sheet() {
    let scene = estate();
    let view = scene.view();
    for width in [187, 124, 115, 105] {
        for selection in [
            Selection::Attention(waiting(), Section::NeedsYou),
            Selection::Card(dead()),
        ] {
            let ui = selecting(immersive(), selection.clone(), width, TALL);
            let zones = detail(&view, &ui, width, TALL).action_zones;
            assert!(
                !zones.is_empty(),
                "{width} {selection:?}: the sheet keeps its actions"
            );
            for zone in zones {
                let (mut by_key, mut by_click) = (ui.clone(), ui.clone());
                let keyed = handle_key(zone.key.0, &mut by_key, &view);
                let clicked = handle_mouse(
                    left_click(zone.area.x, zone.area.y),
                    &mut by_click,
                    &view,
                    width,
                    TALL,
                );
                assert_eq!(clicked, keyed, "{width} {selection:?}: {:?}", zone.label);
                assert_eq!(by_click, by_key, "{width} {selection:?}: {:?}", zone.label);
            }
        }
    }
}

#[test]
fn p5_2_in_the_narrow_i_a_key_and_its_labels_click_do_what_esc_then_the_key_does() {
    let scene = estate();
    let view = scene.view();
    let (width, height) = (40, 30);
    let mut open = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        width,
        height,
    );
    assert_eq!(handle_key(key('I'), &mut open, &view), KeyOutcome::Handled);
    let buffer = frame(&view, &open, width, height);
    for (label, pressed) in [
        (
            Phrase::ActionJump.display(open.words()),
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        ),
        (Phrase::ActionSlay.display(open.words()), key('x')),
        (Phrase::ActionBury.display(open.words()), key('b')),
    ] {
        // The reference: `esc`, then the key on the list.
        let mut reference = open.clone();
        assert_eq!(
            handle_key(
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                &mut reference,
                &view
            ),
            KeyOutcome::Handled
        );
        let expected = handle_key(pressed, &mut reference, &view);
        assert!(
            !matches!(expected, KeyOutcome::Ignored),
            "{label:?}: the list binds its key"
        );

        let mut keyed = open.clone();
        assert_eq!(
            handle_key(pressed, &mut keyed, &view),
            expected,
            "{label:?}: the key inside I"
        );
        assert_eq!(keyed, reference, "{label:?}: the key inside I");

        let (x, y) = (0..height)
            .find_map(|y| {
                let line = cells(&buffer, 0, y, width);
                line.find(label)
                    .map(|byte| (u16::try_from(line[..byte].chars().count()).unwrap(), y))
            })
            .unwrap_or_else(|| panic!("{label:?} is drawn in I:\n{}", screen(&buffer).join("\n")));
        let mut clicked = open.clone();
        assert_eq!(
            handle_mouse(left_click(x, y), &mut clicked, &view, width, height),
            expected,
            "{label:?}: a click on its label"
        );
        assert_eq!(clicked, reference, "{label:?}: a click on its label");
    }
}

#[test]
fn p5_2_opening_and_drawing_the_sheet_attends_nothing() {
    let scene = estate();
    let view = scene.view();
    for (width, selection) in [
        (40, Selection::Attention(done(), Section::NeedsYou)),
        (187, Selection::Attention(done(), Section::NeedsYou)),
    ] {
        // Opening the sheet, scrolling it and closing it emit no action: attendance is a click on
        // the row or a Jump (ADR-0041), never a look at the sheet.
        let mut ui = selecting(immersive(), selection, width, TALL);
        for pressed in [
            key('I'),
            key('j'),
            key('k'),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ] {
            let outcome = handle_key(pressed, &mut ui, &view);
            assert!(
                matches!(outcome, KeyOutcome::Handled | KeyOutcome::Ignored),
                "{width}: {pressed:?} on the sheet is no action: {outcome:?}"
            );
        }
    }
}

// ---- Quest pull-request words, Stats times, title-block badges, HP bar width (S-4..S-8, S-11) ----

/// `scene` with the worktree `feat` on its branch `feat` and `answer` held for it, as the `gh`
/// lane's round leaves it.
fn hold_pr_answer(scene: &mut Scene, answer: PrAnswer) {
    let chamber_id = ChamberId::new(PathBuf::from(FEAT));
    for crypt in &mut scene.derived.crypts {
        for row in &mut crypt.chambers {
            if row.id == chamber_id {
                row.branch = Some(BranchName::new("feat".to_owned()));
                row.listing = ListingProvenance::Fresh { sampled: at(1_000) };
            }
        }
    }
    let mut epochs = BranchEpochs::new();
    epochs.observe(&scene.derived);
    let epoch = epochs.map()[&chamber_id];
    let mut github = GithubFacts::NONE;
    github.answers.insert(
        AnswerKey {
            crypt: CryptId::new(PathBuf::from(PROJ)),
            chamber: chamber_id,
            branch: BranchName::new("feat".to_owned()),
        },
        (answer, epoch),
    );
    scene.cockpit.github = Some(github);
    scene.cockpit.epochs = Some(epochs);
}

fn known_pr(state: PrState, draft: bool, learned: u64) -> PrAnswer {
    PrAnswer::Known {
        value: PrFacts::PullRequest(PullRequest {
            number: PrNumber::new(12),
            state,
            draft,
            url: InertText::from_untrusted("https://github.com/o/r/pull/12"),
            head_oid: None,
            checks: Checks::None,
            review: ReviewState::NoneYet,
            merge: MergeProgress::Open,
        }),
        learned: at(learned),
    }
}

/// The Waiting Card's full sheet's `PR` line with the frame's clock at `now`.
fn full_sheet_pr_line(scene: &Scene, now: u64) -> String {
    let view = UiView {
        now: Some(at(now)),
        ..scene.view()
    };
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let detail = detail(&view, &ui, 187, TALL);
    let lines = pane_lines(&frame(&view, &ui, 187, TALL), detail.area);
    let Some((_, line)) = lines.iter().find(|(_, line)| line.starts_with("PR ")) else {
        panic!("a PR line on the sheet: {lines:#?}");
    };
    line.clone()
}

#[test]
fn p5_1_quest_tells_a_closed_pull_request_from_an_open_one() {
    for (state, word, other) in [
        (PrState::Open, "#12 open", "closed"),
        (PrState::Closed, "#12 closed", "open"),
    ] {
        let mut scene = estate();
        hold_pr_answer(&mut scene, known_pr(state, false, 5_000));
        let line = full_sheet_pr_line(&scene, NOW);
        assert!(line.contains(word), "{state:?}: {line:?}");
        assert!(!line.contains(other), "{state:?}: {line:?}");
    }
}

#[test]
fn p5_1_quest_says_draft_exactly_for_a_draft_pull_request() {
    for draft in [true, false] {
        let mut scene = estate();
        hold_pr_answer(&mut scene, known_pr(PrState::Open, draft, 5_000));
        let line = full_sheet_pr_line(&scene, NOW);
        assert!(line.contains("#12 open"), "draft {draft}: {line:?}");
        assert_eq!(line.contains("draft"), draft, "draft {draft}: {line:?}");
    }
}

#[test]
fn p5_1_quest_marks_a_pull_request_stale_only_after_twice_the_gh_refresh() {
    // `GH_TTL_MILLIS` is 60 s: learned at 1000 ms, an answer is stale when older than 120 s.
    let mut scene = estate();
    hold_pr_answer(&mut scene, known_pr(PrState::Open, false, 1_000));
    let fresh = full_sheet_pr_line(&scene, 121_000);
    assert!(
        fresh.contains("#12 open") && !fresh.contains("stale"),
        "exactly twice the refresh is not stale: {fresh:?}"
    );
    let stale = full_sheet_pr_line(&scene, 121_001);
    assert!(
        stale.contains("#12 open") && stale.contains("stale"),
        "one millisecond past twice the refresh is stale: {stale:?}"
    );
}

#[test]
fn p5_1_stats_keep_tool_time_apart_from_model_time() {
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let detail = detail(&view, &ui, 187, TALL);
    let lines = pane_lines(&frame(&view, &ui, 187, TALL), detail.area);
    let model = line_holding(&lines, "pondering").unwrap_or_else(|| panic!("{lines:#?}"));
    let tool = line_holding(&lines, "handiwork").unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(
        model.contains("3.4 s") && !model.contains("12.0 s"),
        "{model:?}"
    );
    assert!(
        tool.contains("12.0 s") && !tool.contains("3.4 s"),
        "{tool:?}"
    );
}

#[test]
fn p5_1_the_title_block_keeps_the_cards_badges() {
    // A detached Card (no verified pane) is still Waiting: the badge is beside the state, on the
    // full sheet and on the compact one.
    for (width, height) in [(187, TALL), (115, TALL)] {
        let mut scene = estate();
        let card = scene.card_mut(&waiting());
        card.pane = None;
        card.detached = true;
        let view = scene.view();
        let ui = selecting(
            immersive(),
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            height,
        );
        let detail = detail(&view, &ui, width, height);
        let lines = pane_lines(&frame(&view, &ui, width, height), detail.area);
        let text = format!("{width}: {lines:#?}");
        assert!(
            lines.iter().any(|(_, line)| line.contains("detached")),
            "the sheet names the badge: {text}"
        );
        assert!(
            lines.iter().any(|(_, line)| line.contains("Waiting")),
            "and keeps the state: {text}"
        );
        // A Card that is not detached wears no such badge.
        let plain_card = estate();
        let view = plain_card.view();
        let lines = pane_lines(&frame(&view, &ui, width, height), detail.area);
        assert!(
            !lines.iter().any(|(_, line)| line.contains("detached")),
            "no badge without the fact: {width}: {lines:#?}"
        );
    }
}

#[test]
fn p5_1_the_full_sheets_hp_bar_is_twenty_cells_wide_at_187() {
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let detail = detail(&view, &ui, 187, TALL);
    let lines = pane_lines(&frame(&view, &ui, 187, TALL), detail.area);
    let hp = line_holding(&lines, "HP").unwrap_or_else(|| panic!("{lines:#?}"));
    let count = |glyph: char| hp.chars().filter(|found| *found == glyph).count();
    // EDITED (slice 5b, I33): 61 % of 20 cells is 12.2, the nearest 12 filled and 8 empty (was
    // ⌈⌉: 13 and 7), the assumed window's `*` beside the number.
    assert_eq!((count('▰'), count('▱')), (12, 8), "{hp:?}");
    assert!(hp.contains("61%*"), "{hp:?}");
}

// ================================================================================================
// Arc 20 slice 5b (ADR-0053): the sheet's polish — the Quest says a plain
// folder once and the 105–124 sheet cuts no word (A1), Stats as a table (A2, I32), the nearest
// cell and the full portrait in the narrow `I` from 80 columns (A3, I33).
// ================================================================================================

const ALL_TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

/// The rows of `area`, each with its trailing blanks trimmed.
fn area_rows(buffer: &Buffer, area: Rect) -> Vec<String> {
    (area.y..area.y + area.height)
        .map(|y| cells(buffer, area.x, y, area.width).trim_end().to_owned())
        .collect()
}

/// [`estate`] with its one project a plain folder's one row (as reconcile lays it, V2): no git fact
/// applies, every agent under it.
fn plain_folder_estate() -> Scene {
    let mut scene = estate();
    let every: Vec<CardId> = scene
        .derived
        .cards
        .iter()
        .map(|card| card.id.clone())
        .collect();
    let plain = Inapplicable::PlainFolder;
    let mut row = chamber(PROJ, false, "proj", &every);
    row.listing = ListingProvenance::PlainFolder;
    row.created = GitAnswer::NotApplicable(plain);
    row.head = GitAnswer::NotApplicable(plain);
    row.locked = GitAnswer::NotApplicable(plain);
    row.prunable = GitAnswer::NotApplicable(plain);
    row.location = GitAnswer::NotApplicable(plain);
    row.upstream = GitAnswer::NotApplicable(plain);
    row.facts = ChamberFacts::inapplicable(plain);
    scene.derived.crypts[0].chambers = vec![row];
    scene
}

/// The sheet's own rows on screen for the Waiting agent: the full sheet's at 187 (the pane's
/// facts), the compact sheet's in the narrow `I` at 92 (the overlay's sheet rows).
fn sheet_rows(scene: &Scene, width: u16) -> Vec<String> {
    let view = scene.view();
    let mut ui = selecting(
        immersive(),
        Selection::Attention(waiting(), Section::NeedsYou),
        width,
        TALL,
    );
    if width < 105 {
        assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        let sheet = frame_at(&view, &ui, width, TALL)
            .info_sheet
            .unwrap_or_else(|| panic!("the narrow `I` draws the sheet at {width}"));
        area_rows(&frame(&view, &ui, width, TALL), sheet.facts)
    } else {
        let pane = detail(&view, &ui, width, TALL);
        area_rows(&frame(&view, &ui, width, TALL), pane.facts)
    }
}

#[test]
fn s5b_a1_the_quest_says_a_plain_folder_has_no_git_facts_once() {
    // P7: the git line said `no git facts: plain folder` twice (its lines and its
    // uncommitted counts each said it) and the PR line a third time. A Quest value never repeats a
    // sentence the Quest has already said.
    let needle = "no git facts: plain folder";
    for width in [187, 92] {
        let rows = sheet_rows(&plain_folder_estate(), width).join("\n");
        assert_eq!(rows.matches(needle).count(), 1, "{width}:\n{rows}");
        assert!(rows.contains("git"), "{width}: the git line stays:\n{rows}");
        // The same class: two absences in the same words (`not looked at yet`) are said once.
        let rows = sheet_rows(&estate(), width).join("\n");
        assert_eq!(
            rows.matches("not looked at yet").count(),
            1,
            "{width}:\n{rows}"
        );
    }
    // A repository's git facts are unchanged: its lines and its uncommitted counts, each once.
    let mut scene = estate();
    let learned = at(ACCEPTED);
    for chamber in &mut scene.derived.crypts[0].chambers {
        chamber.facts.lines = GitAnswer::Known {
            value: (12, 3),
            learned,
        };
        chamber.facts.changed = GitAnswer::Known { value: 2, learned };
        chamber.facts.untracked = GitAnswer::Known { value: 0, learned };
        chamber.facts.conflicted = GitAnswer::Known { value: 0, learned };
    }
    for width in [187, 92] {
        let rows = sheet_rows(&scene, width).join("\n");
        let git = rows
            .lines()
            .find(|line| line.contains("+12"))
            .unwrap_or_else(|| panic!("{width}: the lines added:\n{rows}"));
        assert!(
            git.contains('3'),
            "{width}: the lines removed beside them: {git:?}"
        );
        assert_eq!(rows.matches("+12").count(), 1, "{width}:\n{rows}");
        assert_eq!(rows.matches("2 changed").count(), 1, "{width}:\n{rows}");
    }
}

#[test]
fn s5b_a1_from_105_to_124_no_sheet_word_is_cut_and_the_overflow_counts_every_hidden_fact() {
    // P7: `+4 facts · I all fa…` and `Journal needs mor…` at 115. The exact words
    // are never cut: they wrap, and the layout makes room for them; the count stays the number of
    // the sheet's non-blank lines not drawn. Every sheet line is whole (wrapped, never cut with the
    // tier's mark) or counted. Every tier, every height from 10 to 80 rows.
    let scene = estate();
    let view = scene.view();
    let selection = Selection::Attention(waiting(), Section::NeedsYou);
    for tier in ALL_TIERS {
        let ui_at = |width: u16, height: u16| {
            selecting(
                ui_of(ThemeMode::Immersive, tier),
                selection.clone(),
                width,
                height,
            )
        };
        let (mark, join) = match tier {
            GlyphTier::Ascii => ("~", "; "),
            GlyphTier::Unicode | GlyphTier::NerdFont => ("…", " · "),
        };
        for width in [105, 110, 115, 120, 124] {
            // The whole sheet: the non-blank fact lines of a frame tall enough for all of them.
            let tall = ui_at(width, 200);
            let pane = detail(&view, &tall, width, 200);
            assert!(pane.overflow.is_none(), "{width}: 200 rows hold the sheet");
            let all = area_rows(&frame(&view, &tall, width, 200), pane.facts)
                .into_iter()
                .filter(|row| !row.trim().is_empty())
                .count();
            let (mut overflowed, mut no_room) = (false, false);
            for height in 10..=80 {
                let ui = ui_at(width, height);
                let pane = detail(&view, &ui, width, height);
                let buffer = frame(&view, &ui, width, height);
                let context = format!("{} at {width}x{height}", tier.key());
                let rows = area_rows(&buffer, pane.facts);
                for row in &rows {
                    assert!(
                        !row.trim_end().ends_with(mark),
                        "{context}: a sheet line cut with the tier's mark: {row:?}\n{rows:#?}"
                    );
                    if tier != GlyphTier::Ascii {
                        assert!(!row.contains('…'), "{context}: {row:?}");
                    }
                }
                if let Some(overflow) = pane.overflow
                    && pane.facts.height > 0
                {
                    overflowed = true;
                    let starts = rows
                        .iter()
                        .rposition(|row| {
                            let row = row.trim_start();
                            row.starts_with('+')
                                && row[1..].starts_with(|c: char| c.is_ascii_digit())
                        })
                        .unwrap_or_else(|| panic!("{context}: the overflow's rows:\n{rows:#?}"));
                    let words = rows[starts..]
                        .iter()
                        .map(|row| row.trim())
                        .filter(|row| !row.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    let count = usize::from(overflow.count());
                    assert_eq!(
                        words,
                        format!("+{count} facts{join}I all facts"),
                        "{context}: the overflow's words, whole"
                    );
                    let drawn = rows[..starts]
                        .iter()
                        .filter(|row| !row.trim().is_empty())
                        .count();
                    assert_eq!(
                        count,
                        all - drawn,
                        "{context}: the count is the non-blank sheet lines not drawn"
                    );
                }
                if let Some(at) = pane.no_room {
                    no_room = true;
                    assert_eq!(
                        joined_rows(&buffer, at),
                        "Journal needs more room",
                        "{context}: the no-room words, whole"
                    );
                }
            }
            assert!(
                overflowed && no_room,
                "{} at {width}: some height overflows the sheet and some has no Journal",
                tier.key()
            );
        }
    }
}

/// The nine Stats labels, in `pane_facts`' order (ADR-0051).
const STAT_LABELS: [&str; 9] = [
    "tool calls",
    "input",
    "output",
    "cached",
    "model",
    "in service",
    "pondering",
    "handiwork",
    "awaiting",
];

/// One table row split at runs of two or more blanks: each piece with the column it starts in.
fn pieces(row: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = row.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] == ' ' {
            at += 1;
            continue;
        }
        let start = at;
        while at < chars.len() && !(chars[at] == ' ' && chars.get(at + 1).is_none_or(|c| *c == ' '))
        {
            at += 1;
        }
        out.push((start, chars[start..at].iter().collect::<String>()));
    }
    out
}

/// The Stats block of a compact sheet's rows: the table's rows (the lines after the `Stats` line up
/// to the notes) and the notes (`? <reason>` lines), up to the blank line that ends the block.
fn stats_block(rows: &[String]) -> (Vec<String>, Vec<String>) {
    let head = rows
        .iter()
        .position(|row| row.trim() == "Stats")
        .unwrap_or_else(|| panic!("a `Stats` line of its own:\n{rows:#?}"));
    let block: Vec<String> = rows[head + 1..]
        .iter()
        .take_while(|row| !row.trim().is_empty())
        .cloned()
        .collect();
    let (notes, table): (Vec<String>, Vec<String>) = block
        .into_iter()
        .partition(|row| row.trim_start().starts_with("? "));
    (
        table,
        notes.iter().map(|note| note.trim().to_owned()).collect(),
    )
}

/// The narrow `I`'s compact sheet rows for the Waiting agent at `width`, over `scene`, in `ui`.
fn narrow_sheet_rows(scene: &Scene, ui: UiState, width: u16) -> Vec<String> {
    let view = scene.view();
    let mut ui = selecting(
        ui,
        Selection::Attention(waiting(), Section::NeedsYou),
        width,
        80,
    );
    assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
    let sheet = frame_at(&view, &ui, width, 80)
        .info_sheet
        .unwrap_or_else(|| panic!("the narrow `I` draws the sheet at {width}"));
    area_rows(&frame(&view, &ui, width, 80), sheet.facts)
}

/// Every label of the table with its value, from `table`'s rows, checking that each row's pieces
/// alternate label and value (no pair split across rows) and returning the pieces' columns.
fn table_pairs(table: &[String], context: &str) -> Vec<(String, String, usize, usize)> {
    let mut pairs = Vec::new();
    for row in table {
        let pieces = pieces(row);
        assert!(
            pieces.len().is_multiple_of(2) && !pieces.is_empty(),
            "{context}: a row of whole label/value pairs: {row:?}"
        );
        for pair in pieces.chunks(2) {
            let (label_at, label) = &pair[0];
            let (value_at, value) = &pair[1];
            assert!(
                STAT_LABELS.contains(&label.as_str()),
                "{context}: {label:?} is a Stats label: {row:?}"
            );
            pairs.push((label.clone(), value.clone(), *label_at, *value_at));
        }
    }
    pairs
}

#[test]
fn s5b_a2_from_80_columns_the_compact_stats_is_a_two_column_label_value_table() {
    // I32: in the narrow `I` from 80 columns Stats is a table of two columns of label/value pairs,
    // labels aligned and values aligned within each column, no pair split; every fact present.
    // The assertions read symbols only, so the table means the same under `NO_COLOR`.
    let scene = estate();
    for tier in ALL_TIERS {
        for width in [80, 92, 104] {
            let context = format!("{} at {width}", tier.key());
            let rows = narrow_sheet_rows(&scene, ui_of(ThemeMode::Immersive, tier), width);
            let (table, _) = stats_block(&rows);
            let pairs = table_pairs(&table, &context);
            let labels: Vec<&str> = pairs.iter().map(|(label, ..)| label.as_str()).collect();
            let mut sorted = labels.clone();
            sorted.sort_unstable();
            let mut want = STAT_LABELS.to_vec();
            want.sort_unstable();
            assert_eq!(sorted, want, "{context}: every Stats fact, once");
            assert!(
                table.iter().any(|row| pieces(row).len() == 4),
                "{context}: two columns:\n{table:#?}"
            );
            assert!(
                table.len() < STAT_LABELS.len(),
                "{context}: fewer rows than facts"
            );
            // Within each column the labels start in one column and the values in another.
            let columns: BTreeSet<usize> = pairs.iter().map(|(_, _, at, _)| *at).collect();
            assert_eq!(columns.len(), 2, "{context}: two label columns: {pairs:#?}");
            for label_at in &columns {
                let values: BTreeSet<usize> = pairs
                    .iter()
                    .filter(|(_, _, at, _)| at == label_at)
                    .map(|(_, _, _, value_at)| *value_at)
                    .collect();
                assert_eq!(
                    values.len(),
                    1,
                    "{context}: one value column per label column"
                );
            }
            let value_of = |label: &str| {
                pairs
                    .iter()
                    .find(|(found, ..)| found == label)
                    .map(|(_, value, ..)| value.clone())
                    .unwrap_or_default()
            };
            assert_eq!(value_of("tool calls"), "37", "{context}");
            assert_eq!(value_of("model"), "claude-opus-5-5", "{context}");
        }
    }
}

#[test]
fn s5b_a2_at_40_columns_the_compact_stats_is_one_pair_per_line() {
    // I32: at 40 one label/value pair per line, labels and values aligned; every fact present.
    let scene = estate();
    for tier in ALL_TIERS {
        let context = format!("{} at 40", tier.key());
        let rows = narrow_sheet_rows(&scene, ui_of(ThemeMode::Immersive, tier), 40);
        let (table, _) = stats_block(&rows);
        let pairs = table_pairs(&table, &context);
        assert_eq!(
            table.len(),
            STAT_LABELS.len(),
            "{context}: one per line:\n{table:#?}"
        );
        let labels: Vec<&str> = pairs.iter().map(|(label, ..)| label.as_str()).collect();
        assert_eq!(labels, STAT_LABELS, "{context}: in their order");
        let label_columns: BTreeSet<usize> = pairs.iter().map(|(_, _, at, _)| *at).collect();
        let value_columns: BTreeSet<usize> = pairs.iter().map(|(.., at)| *at).collect();
        assert_eq!(
            (label_columns.len(), value_columns.len()),
            (1, 1),
            "{context}: aligned: {pairs:#?}"
        );
    }
}

/// [`estate`] whose Waiting agent's model is a 100-cell `provider/model` identity (`openrouter/`
/// and an 89-cell id, no blank in it): valid, as a provider may record it, and wider than any one
/// column of the Stats table at 80 columns.
fn long_model_estate() -> (Scene, String) {
    let model: String = "claude-opus-5-5-".repeat(6).chars().take(89).collect();
    let mut scene = estate();
    let mut facts = waiting_facts();
    facts.model = sourced(
        Fact::Exact(ModelName {
            provider: Some("openrouter".to_owned()),
            model: model.clone(),
        }),
        FactSource::LatestRequest,
    );
    scene.cockpit.ledger = Some(book_of(vec![
        (waiting(), facts),
        (done(), done_facts()),
        (idle(), idle_facts()),
    ]));
    (scene, format!("openrouter/{model}"))
}

#[test]
fn s5b_a2_a_long_value_wraps_inside_its_column_and_the_table_keeps_two_columns() {
    // I32 from 80 columns has no one-column exception: a value wider than its column wraps inside
    // it (a word wider than the column broken between graphemes, as every sheet fact wraps), the
    // other column keeps its place, no pair is split across columns and every fact is whole. The
    // 100-cell model of the left column cannot fit unwrapped beside the right column at 80, 92 or
    // 104 columns.
    let (scene, model) = long_model_estate();
    assert_eq!(model.chars().count(), 100);
    for tier in ALL_TIERS {
        for width in [80, 92, 104] {
            let context = format!("{} at {width}", tier.key());
            let rows = narrow_sheet_rows(&scene, ui_of(ThemeMode::Immersive, tier), width);
            let (table, _) = stats_block(&rows);
            assert!(
                table.iter().all(|row| !row.contains('…')),
                "{context}: no cut mark:\n{table:#?}"
            );
            let first = pieces(&table[0]);
            assert_eq!(
                first.len(),
                4,
                "{context}: the first row holds a pair in each of two columns:\n{table:#?}"
            );
            let columns: Vec<usize> = first.iter().map(|(at, _)| *at).collect();
            let mut left: Vec<(String, String)> = Vec::new();
            let mut right: Vec<(String, String)> = Vec::new();
            for row in &table {
                for (at, piece) in pieces(row) {
                    if at == columns[0] {
                        left.push((piece, String::new()));
                    } else if at == columns[1] {
                        left.last_mut()
                            .unwrap_or_else(|| panic!("{context}: a value before its label"))
                            .1
                            .push_str(&piece);
                    } else if at == columns[2] {
                        right.push((piece, String::new()));
                    } else if at == columns[3] {
                        right
                            .last_mut()
                            .unwrap_or_else(|| panic!("{context}: a value before its label"))
                            .1
                            .push_str(&piece);
                    } else {
                        panic!("{context}: a piece in none of the four columns: {row:?}");
                    }
                }
            }
            let labels = |column: &[(String, String)]| -> Vec<String> {
                column.iter().map(|(label, _)| label.clone()).collect()
            };
            assert_eq!(
                labels(&left),
                ["tool calls", "input", "output", "cached", "model"],
                "{context}: the left column's pairs, in order"
            );
            assert_eq!(
                labels(&right),
                ["in service", "pondering", "handiwork", "awaiting"],
                "{context}: the right column's pairs, in order"
            );
            let value_of = |column: &[(String, String)], label: &str| {
                column
                    .iter()
                    .find(|(found, _)| found == label)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default()
            };
            assert_eq!(
                value_of(&left, "model"),
                model,
                "{context}: the whole model"
            );
            assert_eq!(value_of(&left, "tool calls"), "37", "{context}");
            assert_eq!(value_of(&right, "pondering"), "3.4 s", "{context}");
            assert!(
                table.len() > left.len(),
                "{context}: the long value took more than one row:\n{table:#?}"
            );
        }
    }
}

/// [`estate`] whose Waiting agent's tool calls are pending, input not recorded and output partial;
/// its four timing stats keep their marks inside the value and never make a note.
fn three_reasons_estate() -> Scene {
    let mut scene = estate();
    let mut facts = waiting_facts();
    facts.input = sourced(Fact::Unknown(Reason::NotRecorded), FactSource::Transcript);
    facts.output = sourced(Fact::Partial(Tokens::new(1_000)), FactSource::Transcript);
    facts.tool_calls = sourced(Fact::Pending, FactSource::NoReader);
    scene.cockpit.ledger = Some(book_of(vec![
        (waiting(), facts),
        (done(), done_facts()),
        (idle(), idle_facts()),
    ]));
    scene
}

#[test]
fn s5b_a2_an_unknown_stat_reads_question_mark_and_each_reason_is_said_once_under_the_table() {
    // I32: in every sheet form an unknown Stats value reads `?` in its place, and its reason is
    // said once, in one note under the table; distinct reasons get one note each, in the order of
    // the facts. A timing stat is the exception (ADR-0049): its mark stays inside the value
    // (`? (pending)`) and it never makes a note; the Waiting agent's turn and waiting times are
    // pending.
    for (scene, notes) in [
        (estate(), Vec::<&str>::new()),
        (
            three_reasons_estate(),
            vec!["? pending", "? not recorded", "? partial"],
        ),
    ] {
        for tier in ALL_TIERS {
            for width in [40, 92] {
                let context = format!("{} at {width}", tier.key());
                let rows = narrow_sheet_rows(&scene, ui_of(ThemeMode::Immersive, tier), width);
                let (table, found) = stats_block(&rows);
                assert_eq!(found, notes, "{context}: one note per reason:\n{rows:#?}");
                let pairs = table_pairs(&table, &context);
                for (label, value, ..) in &pairs {
                    if ["in service", "awaiting"].contains(&label.as_str()) {
                        assert_eq!(value, "? (pending)", "{context}: {label} keeps its mark");
                    } else {
                        assert!(
                            !value.contains("? ("),
                            "{context}: no reason inside {label}'s value: {value:?}"
                        );
                    }
                }
            }
        }
        // The full sheet at 187: its Stats lines read `?`, the notes under them.
        let view = scene.view();
        let ui = selecting(
            immersive(),
            Selection::Attention(waiting(), Section::NeedsYou),
            187,
            TALL,
        );
        let pane = detail(&view, &ui, 187, TALL);
        let lines = pane_lines(&frame(&view, &ui, 187, TALL), pane.area);
        let found: Vec<&str> = lines
            .iter()
            .map(|(_, line)| line.as_str())
            .filter(|line| line.starts_with("? "))
            .collect();
        assert_eq!(found, notes, "the full sheet's notes: {lines:#?}");
        let turn = line_holding(&lines, "in service").unwrap_or_else(|| panic!("{lines:#?}"));
        assert!(
            turn.ends_with("? (pending)"),
            "the full sheet keeps the timing mark: {turn:?}"
        );
        // The short side A at 124: the same notes.
        let ui = selecting(
            immersive(),
            Selection::Attention(waiting(), Section::NeedsYou),
            124,
            200,
        );
        let pane = detail(&view, &ui, 124, 200);
        let rows = area_rows(&frame(&view, &ui, 124, 200), pane.facts);
        for note in &notes {
            assert_eq!(
                rows.iter().filter(|row| row.trim() == *note).count(),
                1,
                "124: {note:?} once:\n{rows:#?}"
            );
        }
    }
}

#[test]
fn s5b_a2_plain_keeps_todays_detail_pane() {
    // I32 changes the sheet only: plain's pane keeps each fact's reason beside it, no notes.
    let scene = estate();
    let view = scene.view();
    let ui = selecting(
        plain(),
        Selection::Attention(waiting(), Section::NeedsYou),
        187,
        TALL,
    );
    let pane = detail(&view, &ui, 187, TALL);
    let lines = pane_lines(&frame(&view, &ui, 187, TALL), pane.area);
    let turn = line_holding(&lines, "turn time").unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(turn.contains("? (pending)"), "{turn:?}");
    assert!(
        !lines.iter().any(|(_, line)| line == "? pending"),
        "no notes in plain: {lines:#?}"
    );
}

/// [`estate`] whose Waiting agent has `left` per cent of an exact 100,000-token window left.
fn left_estate(left: u64) -> Scene {
    let mut scene = estate();
    let mut facts = waiting_facts();
    facts.context_used = sourced(
        Fact::Exact(Tokens::new(100_000 - left * 1_000)),
        FactSource::LatestRequest,
    );
    facts.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
    scene.cockpit.ledger = Some(book_of(vec![
        (waiting(), facts),
        (done(), done_facts()),
        (idle(), idle_facts()),
    ]));
    scene
}

#[test]
fn s5b_a3_the_sheets_wide_bar_rounds_to_the_nearest_cell() {
    // I33: the full sheet's 20-cell bar fills the nearest cell (half a cell rounds up), the number
    // beside it; ascii counts `#` and `.`. The required percentages, then those where the nearest
    // cell and the old rounding up part: 1 % and 2 % (empty), 22 %, 61 % and 97 %.
    for (left, filled) in [
        (0, 0),
        (9, 2),
        (10, 2),
        (49, 10),
        (50, 10),
        (79, 16),
        (80, 16),
        (89, 18),
        (90, 18),
        (95, 19),
        (100, 20),
        (1, 0),
        (2, 0),
        (22, 4),
        (61, 12),
        (97, 19),
    ] {
        for tier in ALL_TIERS {
            let scene = left_estate(left);
            let view = scene.view();
            let ui = selecting(
                ui_of(ThemeMode::Immersive, tier),
                Selection::Attention(waiting(), Section::NeedsYou),
                187,
                TALL,
            );
            let pane = detail(&view, &ui, 187, TALL);
            let lines = pane_lines(&frame(&view, &ui, 187, TALL), pane.area);
            let hp = line_holding(&lines, "HP").unwrap_or_else(|| panic!("{lines:#?}"));
            let (full, empty) = match tier {
                GlyphTier::Ascii => ('#', '.'),
                GlyphTier::Unicode | GlyphTier::NerdFont => ('▰', '▱'),
            };
            let count = |glyph: char| hp.chars().filter(|found| *found == glyph).count();
            assert_eq!(
                (count(full), count(empty)),
                (filled, 20 - filled),
                "{left} % in {}: {hp:?}",
                tier.key()
            );
            assert!(
                hp.contains(&format!(" {left}%")),
                "the number beside: {hp:?}"
            );
        }
    }
}

/// The reduced portrait's oracle: 2 lines of 4 cells sampling rows and columns 1,
/// 4, 7, 10 of the art, by the same half-block rule.
fn reduced_unicode_portrait(avatar: Avatar, state: CardState) -> Vec<Vec<Expected>> {
    let art = art(avatar);
    let sample =
        |row: usize, column: usize| pixel(art[1 + 3 * row].as_bytes()[1 + 3 * column], state);
    (0..2)
        .map(|line| {
            (0..4)
                .map(|column| half_block(sample(2 * line, column), sample(2 * line + 1, column)))
                .collect()
        })
        .collect()
}

#[test]
fn s5b_a3_the_narrow_i_draws_the_full_portrait_from_80_columns_and_the_reduced_one_at_40() {
    // I33: the compact sheet in the narrow `I` draws the full 12 × 6 portrait from 80 columns (it
    // fits); at 40 the 4 × 2 one stays, so the Journal keeps its lines. Every avatar, every tier.
    let scene = estate();
    let view = scene.view();
    for avatar in Avatar::ALL {
        for tier in ALL_TIERS {
            for width in [40, 80, 92, 104] {
                let mut ui = ui_of(ThemeMode::Immersive, tier);
                ui.set_decorations(decorations_with(HarnessKind::ClaudeCode, avatar));
                let mut ui = selecting(
                    ui,
                    Selection::Attention(waiting(), Section::NeedsYou),
                    width,
                    TALL,
                );
                assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
                let buffer = frame(&view, &ui, width, TALL);
                let area = Rect::new(0, 0, width, TALL);
                let context = format!("{} in {} at {width}", avatar.key(), tier.key());
                let (full, reduced) = match tier {
                    GlyphTier::Ascii => {
                        let mini: Vec<String> =
                            mini(avatar).iter().map(|line| (*line).to_owned()).collect();
                        (
                            find_ascii_portrait(&buffer, area, &ascii_portrait(avatar)).is_some(),
                            find_ascii_portrait(&buffer, area, &mini).is_some(),
                        )
                    }
                    GlyphTier::Unicode | GlyphTier::NerdFont => (
                        find_unicode_portrait(
                            &buffer,
                            area,
                            &unicode_portrait(avatar, CardState::Waiting),
                        )
                        .is_some(),
                        find_unicode_portrait(
                            &buffer,
                            area,
                            &reduced_unicode_portrait(avatar, CardState::Waiting),
                        )
                        .is_some(),
                    ),
                };
                if width >= 80 {
                    assert!(
                        full,
                        "{context}: the full portrait:\n{:#?}",
                        screen(&buffer)
                    );
                } else {
                    assert!(
                        !full && reduced,
                        "{context}: the reduced portrait only:\n{:#?}",
                        screen(&buffer)
                    );
                }
            }
        }
    }
}

// ================================================================================================
// Arc 20 slice 6, acceptance A8 (P7, ADR-0054): at
// 105–124 columns the Journal's header words are whole.
// ================================================================================================

#[test]
fn s6_a8_from_105_to_124_the_journal_header_words_are_whole() {
    // P7: `── Journal · pane 2…` at 115. The header's pieces — `Journal`, `pane <id>`,
    // `read <age> ago` — are the specified words: each is drawn whole, wrapping by pieces, and no
    // line that carries one is cut with the tier's mark. The pane's screen rows keep today's cut.
    let scene = estate();
    let view = scene.view();
    let selection = Selection::Attention(waiting(), Section::NeedsYou);
    let pane = format!("pane {WAITING_PANE}");
    for tier in ALL_TIERS {
        let mark = match tier {
            GlyphTier::Ascii => "~",
            GlyphTier::Unicode | GlyphTier::NerdFont => "…",
        };
        for width in [105, 110, 115, 120, 124] {
            let height = 60;
            let ui = selecting(
                ui_of(ThemeMode::Immersive, tier),
                selection.clone(),
                width,
                height,
            );
            let layout = detail(&view, &ui, width, height);
            // Narrower panes have no room for the Journal at all: their whole `Journal needs more
            // room` is s5b A1's. From 115 the Journal is drawn (P7).
            let Some(area) = layout.preview else {
                assert!(
                    width < 115,
                    "{width}: 60 rows and this pane leave the Journal its room"
                );
                continue;
            };
            let rows = area_rows(&frame(&view, &ui, width, height), area);
            let context = format!("{} at {width}", tier.key());
            for piece in ["Journal", pane.as_str(), "read 1s ago"] {
                let row = rows
                    .iter()
                    .find(|row| row.contains(piece))
                    .unwrap_or_else(|| {
                        panic!("{context}: `{piece}` drawn whole in the header:\n{rows:#?}")
                    });
                assert!(
                    !row.contains(mark),
                    "{context}: a header line carrying `{piece}` is cut: {row:?}\n{rows:#?}"
                );
            }
            // The header comes before the screen's rows, and the screen's last row is still drawn.
            let header_end = rows
                .iter()
                .rposition(|row| row.contains("read 1s ago"))
                .unwrap();
            let screen = rows
                .iter()
                .position(|row| row.starts_with("journal row"))
                .unwrap_or_else(|| panic!("{context}: the screen's last row:\n{rows:#?}"));
            assert!(header_end < screen, "{context}:\n{rows:#?}");
        }
    }
}

// ================================================================================================
// Arc 21 slice 1, #7 (W7.1, W7.3): the full and the compact Quest's lines read
// `merged` for a proven-merged branch — amending Arc 20's "full diff counts remain" — and keep the
// count for every other merge state.
// ================================================================================================

#[test]
fn w7_1_the_full_and_compact_quest_read_merged_for_a_proven_merge_and_the_count_otherwise() {
    use agentlemancer_core::git_facts::MergeState;
    let with_merge = |merge: MergeState| {
        let mut scene = estate();
        let learned = at(ACCEPTED);
        for chamber in &mut scene.derived.crypts[0].chambers {
            chamber.facts.merge = GitAnswer::Known {
                value: merge,
                learned,
            };
            chamber.facts.lines = GitAnswer::Known {
                value: (12, 3),
                learned,
            };
            chamber.facts.changed = GitAnswer::Known { value: 2, learned };
            chamber.facts.untracked = GitAnswer::Known { value: 0, learned };
            chamber.facts.conflicted = GitAnswer::Known { value: 0, learned };
        }
        scene
    };
    for merge in [MergeState::Landed { files: 2 }, MergeState::Merged] {
        let scene = with_merge(merge);
        // 187: the full sheet beside the list; 92: the compact sheet in the narrow `I`.
        for width in [187, 92] {
            let rows = sheet_rows(&scene, width).join("\n");
            assert!(
                rows.contains("merged"),
                "{merge:?} at {width}: the Quest says merged:\n{rows}"
            );
            assert!(
                !rows.contains("+12"),
                "{merge:?} at {width}: no count beside merged:\n{rows}"
            );
            assert_eq!(
                rows.matches("2 changed").count(),
                1,
                "{merge:?} at {width}: uncommitted work is still said:\n{rows}"
            );
        }
    }
    for merge in [
        MergeState::Unmerged,
        MergeState::PartlyLanded { landed: 1, of: 3 },
    ] {
        let scene = with_merge(merge);
        for width in [187, 92] {
            let rows = sheet_rows(&scene, width).join("\n");
            assert_eq!(
                rows.matches("+12").count(),
                1,
                "{merge:?} at {width}: the count stays:\n{rows}"
            );
        }
    }
}

#[test]
fn w7_2_w7_3_the_quest_reads_merged_only_for_a_proof_in_every_tier_without_colour_and_at_short_heights()
 {
    // D7 (design critic round 2): the boundaries of the Quest's `merged` — every merge answer that
    // is not a proof keeps exactly the rows the same facts drew before, whatever the lines answer —
    // in each tier, with and without colour, on the full sheet (187) and the compact sheet in the
    // narrow `I` (92), at the tall height and at two short ones. At the short heights the git line
    // may be cut by the layout; what is drawn never reads `merged` beside the raw count.
    use agentlemancer_core::git_facts::MergeState;
    let scene_with = |merge: GitAnswer<MergeState>, lines: GitAnswer<(u32, u32)>| {
        let mut scene = estate();
        let learned = at(ACCEPTED);
        for chamber in &mut scene.derived.crypts[0].chambers {
            chamber.facts.merge = merge.clone();
            chamber.facts.lines = lines.clone();
            chamber.facts.changed = GitAnswer::Known { value: 2, learned };
            chamber.facts.untracked = GitAnswer::Known { value: 0, learned };
            chamber.facts.conflicted = GitAnswer::Known { value: 0, learned };
        }
        scene
    };
    let known = |state: MergeState| GitAnswer::Known {
        value: state,
        learned: at(ACCEPTED),
    };
    let rows_in = |scene: &Scene, tier: GlyphTier, monochrome: bool, width: u16, height: u16| {
        let view = scene.view();
        let mut base = ui_of(ThemeMode::Immersive, tier);
        base.set_monochrome(monochrome);
        let mut ui = selecting(
            base,
            Selection::Attention(waiting(), Section::NeedsYou),
            width,
            height,
        );
        if width < 105 {
            assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
            let sheet = frame_at(&view, &ui, width, height)
                .info_sheet
                .unwrap_or_else(|| panic!("the narrow `I` draws the sheet at {width}x{height}"));
            area_rows(&frame(&view, &ui, width, height), sheet.facts)
        } else {
            let pane = detail(&view, &ui, width, height);
            area_rows(&frame(&view, &ui, width, height), pane.facts)
        }
    };
    // The Quest's `git` line alone: the cells beside it (Development, Review, Merge) read the
    // merge fact too and are not this test's subject.
    let git_line = |rows: Vec<String>| -> Vec<String> {
        rows.into_iter()
            .filter(|row| row.trim_start().starts_with("git "))
            .collect()
    };
    let lines_answers = [
        GitAnswer::Known {
            value: (12, 3),
            learned: at(ACCEPTED),
        },
        GitAnswer::Known {
            value: (0, 0),
            learned: at(ACCEPTED),
        },
        GitAnswer::Unknown(agentlemancer_core::git_facts::GitFailure {
            expected: "git to answer".to_owned(),
            found: "diff failed".to_owned(),
            at: at(ACCEPTED),
        }),
        GitAnswer::NotAsked,
    ];
    for tier in [GlyphTier::Unicode, GlyphTier::Ascii] {
        for monochrome in [false, true] {
            for width in [187_u16, 92] {
                for height in [TALL, 30, 18] {
                    let context = |what: &str| {
                        format!("{what}: {} mono {monochrome} {width}x{height}", tier.key())
                    };
                    for lines in &lines_answers {
                        let baseline = git_line(rows_in(
                            &scene_with(GitAnswer::NotAsked, lines.clone()),
                            tier,
                            monochrome,
                            width,
                            height,
                        ));
                        for merge in [
                            known(MergeState::Unmerged),
                            known(MergeState::Empty),
                            known(MergeState::PartlyLanded { landed: 1, of: 3 }),
                            GitAnswer::NotApplicable(Inapplicable::IsTheBase),
                        ] {
                            let rows = git_line(rows_in(
                                &scene_with(merge.clone(), lines.clone()),
                                tier,
                                monochrome,
                                width,
                                height,
                            ));
                            assert_eq!(
                                rows,
                                baseline,
                                "{}",
                                context(&format!("{merge:?} is no proof; lines {lines:?}"))
                            );
                        }
                        for merge in [
                            known(MergeState::Merged),
                            known(MergeState::Landed { files: 2 }),
                        ] {
                            let rows = rows_in(
                                &scene_with(merge.clone(), lines.clone()),
                                tier,
                                monochrome,
                                width,
                                height,
                            )
                            .join("\n");
                            assert!(
                                !rows.contains("+12"),
                                "{}:\n{rows}",
                                context(&format!(
                                    "{merge:?} with lines {lines:?}: no count beside the proof"
                                ))
                            );
                            if height == TALL {
                                assert!(
                                    rows.contains("merged"),
                                    "{}:\n{rows}",
                                    context(&format!(
                                        "{merge:?} with lines {lines:?} reads merged"
                                    ))
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
