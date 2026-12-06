//! Acceptance test for A9 (`ADR-0020`, D14, carried onto `ADR-0031`'s observed worktree rows):
//! `s` on a chambered Card starts Summon in that chamber's own folder, not its Crypt's root — and
//! a chamber path is told apart from another chamber sharing its basename, because two
//! same-basename worktrees draw identical labels and are never merged, so a test comparing
//! basenames alone would prove nothing about which folder was actually chosen.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardState, Chamber, ChamberId, Crypt, CryptId, HarnessKind, ListingProvenance,
    SessionId, StateReason, TickId, TrackingState, TrackingStateParts, WorktreeBadge,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::plan::Intent;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices, Overlay,
    Selection, StateSince, UiState, UiView, chamber_label, draw, find_chamber, handle_key,
    summon_folder_for_selection,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const TICK: u64 = 1;
const PROJ_ROOT: &str = "/w/proj";
const CHAMBER_A: &str = "/w/proj/.worktrees/fix-1234";
const OTHER_ROOT: &str = "/w/other";
/// Deliberately the **same basename** as `CHAMBER_A` — a different repository's own worktree.
const CHAMBER_B: &str = "/w/other/.worktrees/fix-1234";
/// Long enough that it cannot fit whole even at width 40 — for the truncation-scales-with-width
/// test (F10-I4), where `CHAMBER_A`'s own 27 characters (deliberately kept short so the
/// same-basename tests above stay readable) fits untruncated at both widths this suite renders.
const CHAMBER_LONG: &str = "/w/proj/.worktrees/a-genuinely-long-branch-name-here/fix-1234";

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn chambered_card(id: &CardId, folder: &str, worktree_basename: &str) -> Card {
    Card {
        id: id.clone(),
        state: CardState::Dead,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: "docs pass".to_owned(),
        folder: PathBuf::from(folder),
        worktree: Some(WorktreeBadge::from_untrusted(worktree_basename, "fix")),
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: agentlemancer_core::domain::CardLineage::default(),
    }
}

/// One observed worktree row at `path` holding `cards`, titled by the folder's own name — every
/// git fact not looked at yet.
fn chamber(path: &str, main: bool, cards: &[&CardId]) -> Chamber {
    let id = PathBuf::from(path);
    let title = id
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    Chamber {
        id: ChamberId::new(id),
        short: if main {
            "main".to_owned()
        } else {
            title.clone()
        },
        title,
        branch: None,
        main,
        tree: agentlemancer_core::domain::TreeKind::Working,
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
        cards: cards.iter().map(|id| (*id).clone()).collect(),
        places: Vec::new(),
    }
}

fn plain_root_card(id: &CardId, folder: &str) -> Card {
    Card {
        id: id.clone(),
        state: CardState::Idle,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: "main checkout work".to_owned(),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: agentlemancer_core::domain::CardLineage::default(),
    }
}

/// Two Crypts, `proj` and `other`, each with one Raised Card under its main checkout's row and
/// one chambered Dead Card under a linked worktree row whose basename is the **same**
/// (`fix-1234`) in both — the same-basename hazard A9 asks for. The worktree rows are observed
/// (`Crypt::chambers`), exactly as `reconcile` hands them to the UI (`ADR-0031`).
struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Fixture {
    fn new() -> Self {
        let proj_root_card = card_id("s-proj-root");
        let proj_chamber_card = card_id("s-proj-chamber");
        let other_root_card = card_id("s-other-root");
        let other_chamber_card = card_id("s-other-chamber");

        let cards = vec![
            plain_root_card(&proj_root_card, PROJ_ROOT),
            chambered_card(&proj_chamber_card, CHAMBER_A, "fix-1234"),
            plain_root_card(&other_root_card, OTHER_ROOT),
            chambered_card(&other_chamber_card, CHAMBER_B, "fix-1234"),
        ];

        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: vec![
                    Crypt {
                        id: CryptId::new(PathBuf::from(PROJ_ROOT)),
                        title: "proj".to_owned(),
                        cards: vec![proj_root_card.clone(), proj_chamber_card.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: vec![
                            chamber(PROJ_ROOT, true, &[&proj_root_card]),
                            chamber(CHAMBER_A, false, &[&proj_chamber_card]),
                        ],
                    },
                    Crypt {
                        id: CryptId::new(PathBuf::from(OTHER_ROOT)),
                        title: "other".to_owned(),
                        cards: vec![other_root_card.clone(), other_chamber_card.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: vec![
                            chamber(OTHER_ROOT, true, &[&other_root_card]),
                            chamber(CHAMBER_B, false, &[&other_chamber_card]),
                        ],
                    },
                ],
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::from([
                    proj_root_card,
                    proj_chamber_card,
                    other_root_card,
                    other_chamber_card,
                ]),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![
                    CryptId::new(PathBuf::from(PROJ_ROOT)),
                    CryptId::new(PathBuf::from(OTHER_ROOT)),
                ],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: CatalogView {
                entries: Vec::new(),
                skipped: Vec::new(),
                refreshed_at: None,
                home: None,
                enrichment: agentlemancer_core::finder::Enrichment::new(),
            },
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

    /// A fresh `UiState` with `selection` made.
    fn ui(selection: Selection) -> UiState {
        let mut ui = UiState::new();
        ui.select(selection);
        ui
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

/// Whether the Summon overlay is open at `folder` with Claude Code highlighted — matched with
/// `..`, so the `landing` field Arc 19 slice 3 adds (`ADR-0044`; an agent row leaves it `None`,
/// pinned by `the_emitted_summon_intent_names_the_chamber_folder`) does not change what is read.
fn summon_opened_at(ui: &UiState, folder: &str) -> bool {
    matches!(
        ui.overlay(),
        Overlay::Summon {
            folder: at,
            harness: HarnessKind::ClaudeCode,
            ..
        } if at.as_path() == std::path::Path::new(folder)
    )
}

#[test]
fn s_on_a_chambered_card_starts_summon_in_the_chamber_folder_not_the_crypt_root() {
    let fixture = Fixture::new();
    let mut ui = Fixture::ui(Selection::Card(card_id("s-proj-chamber")));

    let outcome = handle_key(typed('s'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(
        summon_opened_at(&ui, CHAMBER_A),
        "the chamber's own toplevel, not `proj`'s root — even though both are candidates: {:?}",
        ui.overlay()
    );
}

#[test]
fn s_on_a_main_checkout_card_still_starts_summon_in_the_crypt_root() {
    let fixture = Fixture::new();
    let mut ui = Fixture::ui(Selection::Card(card_id("s-proj-root")));

    let outcome = handle_key(typed('s'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(
        summon_opened_at(&ui, PROJ_ROOT),
        "unchanged: a Card with no chamber summons at its Crypt's own root: {:?}",
        ui.overlay()
    );
}

#[test]
fn two_chambers_sharing_a_basename_still_summon_in_their_own_distinct_folders() {
    let fixture = Fixture::new();

    // The hazard is real in the observed rows: two worktree rows with the same label, two
    // different identities.
    let id_a = ChamberId::new(PathBuf::from(CHAMBER_A));
    let id_b = ChamberId::new(PathBuf::from(CHAMBER_B));
    let (Some((crypt_a, row_a)), Some((crypt_b, row_b))) = (
        find_chamber(&fixture.derived, &id_a),
        find_chamber(&fixture.derived, &id_b),
    ) else {
        panic!(
            "both worktrees must be listed: {:?}",
            fixture.derived.crypts
        )
    };
    assert_eq!(chamber_label(crypt_a, row_a), chamber_label(crypt_b, row_b));
    assert_ne!(row_a.id, row_b.id);

    // The folder each selection names is its own Card's worktree path, never its basename.
    for (card, folder) in [
        ("s-proj-chamber", CHAMBER_A),
        ("s-other-chamber", CHAMBER_B),
    ] {
        let ui = Fixture::ui(Selection::Card(card_id(card)));
        assert_eq!(
            summon_folder_for_selection(&ui, &fixture.view()),
            Some(PathBuf::from(folder)),
            "{card} summons in its own worktree's path"
        );
    }

    let mut ui_a = Fixture::ui(Selection::Card(card_id("s-proj-chamber")));
    let outcome_a = handle_key(typed('s'), &mut ui_a, &fixture.view());
    let mut ui_b = Fixture::ui(Selection::Card(card_id("s-other-chamber")));
    let outcome_b = handle_key(typed('s'), &mut ui_b, &fixture.view());

    assert_eq!(outcome_a, KeyOutcome::Handled);
    assert_eq!(outcome_b, KeyOutcome::Handled);
    assert!(summon_opened_at(&ui_a, CHAMBER_A), "{:?}", ui_a.overlay());
    assert!(
        summon_opened_at(&ui_b, CHAMBER_B),
        "the two chambers draw the same basename (`fix-1234`) but must never be confused: \
         comparing basenames alone would prove nothing about which folder was actually chosen: \
         {:?}",
        ui_b.overlay()
    );
    assert_ne!(
        ui_a.overlay(),
        ui_b.overlay(),
        "same basename, different toplevel — the two Summon overlays must differ"
    );
}

#[test]
fn the_emitted_summon_intent_names_the_chamber_folder() {
    let fixture = Fixture::new();
    let mut ui = Fixture::ui(Selection::Card(card_id("s-proj-chamber")));
    let _open = handle_key(typed('s'), &mut ui, &fixture.view());

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    match outcome {
        KeyOutcome::Act(Intent::Summon { folder, .. }) => {
            assert_eq!(folder, PathBuf::from(CHAMBER_A));
        }
        other => panic!("expected Intent::Summon naming the chamber folder, got {other:?}"),
    }
}

// ---- F10-I4: A9's own render-at-width coverage — D14 changes only which folder is chosen, so
// the drawn overlay must still show it via the existing full-path/truncation rendering, at both
// widths the layout contract promises (40, and MIN_WIDTH 30). Mirrors `agentlemancer-ui/tests/
// render.rs`'s own `rendered` helper exactly. ------------------------------------------------

fn rendered(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

/// A single chambered Card whose own chamber is `CHAMBER_LONG`, listed exactly like `Fixture`'s
/// own chambered cards — kept separate from `Fixture` so the same-basename tests above are
/// unaffected by a folder long enough to force truncation.
fn long_chamber_fixture() -> (Derived, TrackingState, CatalogView, Notices, UiState) {
    let id = card_id("s-long-chamber");
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ_ROOT)),
            title: "proj".to_owned(),
            cards: vec![id.clone()],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: vec![chamber(CHAMBER_LONG, false, &[&id])],
        }],
        cards: vec![chambered_card(&id, CHAMBER_LONG, "fix-1234")],
        hidden_crypts: Vec::new(),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([id.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ_ROOT))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let catalog = CatalogView {
        entries: Vec::new(),
        skipped: Vec::new(),
        refreshed_at: None,
        home: None,
        enrichment: agentlemancer_core::finder::Enrichment::new(),
    };
    let notices = Notices::none();
    let mut ui = UiState::new();
    ui.select(Selection::Card(id));
    (derived, tracking, catalog, notices, ui)
}

/// The Summon overlay's own folder line — the first non-blank body line after the title
/// (`draw_summon`, `agentlemancer-ui/src/render.rs`: title, blank, folder, then harness rows).
fn folder_line(lines: &[String]) -> &str {
    lines[2].as_str()
}

#[test]
fn a_chambered_summon_still_shows_the_folder_full_when_it_fits_at_both_widths() {
    // `CHAMBER_A` (27 chars) is short enough to render whole at both widths this layout
    // contract promises — the existing full-path rendering D14 must not have disturbed.
    let fixture = Fixture::new();
    let mut ui = Fixture::ui(Selection::Card(card_id("s-proj-chamber")));
    let _open = handle_key(typed('s'), &mut ui, &fixture.view());

    for width in [40u16, 30u16] {
        let lines = rendered(width, 8, &fixture.view(), &ui);
        assert_eq!(
            folder_line(&lines),
            CHAMBER_A,
            "at width {width}, a short chamber path must still show whole, untruncated"
        );
    }
}

#[test]
fn a_long_chamber_path_truncates_more_aggressively_at_min_width_than_at_40() {
    let (derived, tracking, catalog, notices, mut ui) = long_chamber_fixture();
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
    let _open = handle_key(typed('s'), &mut ui, &view);
    assert!(
        summon_opened_at(&ui, CHAMBER_LONG),
        "sanity: the long chamber path is what got selected: {:?}",
        ui.overlay()
    );

    let at_40 = folder_line(&rendered(40, 8, &view, &ui)).to_owned();
    let at_30 = folder_line(&rendered(30, 8, &view, &ui)).to_owned();

    assert_ne!(
        at_40, CHAMBER_LONG,
        "the folder is long enough that even width 40 must truncate it"
    );
    assert!(
        at_40.len() > at_30.len(),
        "a narrower body must truncate more aggressively: width 40 gave {at_40:?} \
         ({} cells), width 30 gave {at_30:?} ({} cells)",
        at_40.len(),
        at_30.len()
    );
    for line in [&at_40, &at_30] {
        assert!(
            CHAMBER_LONG.starts_with(line.trim_end_matches('…')),
            "truncation must keep the path's own prefix, never invent or reorder characters: \
             {line:?}"
        );
    }
}
