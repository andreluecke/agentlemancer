//! A handful of `TestBackend` snapshots — deliberately few.
//!
//! Snapshot tests of a layout are refactor-brittle, so these cover only what the layout contract
//! promises and prose cannot pin down: the one-line attention and quiet rows at the design width
//! (and the selected attention row's second line), the truncation order at (and below) the
//! minimum width, a collapsed Crypt, the confirmation modal, the derived viewport, the
//! never-hidden notice badge, and the chrome cascade in a squeezed overlay. Everything else about
//! the UI is tested through `handle_key`, which is pure.
//!
//! Only cell *symbols* are asserted, with trailing blanks trimmed: styling is decoration and
//! pinning it here would make every colour tweak a test failure. What must not change without a
//! deliberate decision is the text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    AttributedProcess, Card, CardId, CardState, Chamber, ChamberId, Contested, Crypt, CryptId,
    HarnessKind, ListingProvenance, PaneId, SessionId, StateReason, TabId, TickId, Timestamp,
    TrackingState, TrackingStateParts, WindowId, WorktreeBadge,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{
    Confirmation, ConfirmationDefault, ConfirmationReason, Intent, Refusal, RefusalReason,
};
use agentlemancer_core::ports::{PaneObservation, Pid, TtyName};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::spell::SpellName;
use agentlemancer_ui::render::{
    first_visible_finder_card, first_visible_row, frame_at, wrap_footer, wrap_footer_message,
};
use agentlemancer_ui::{
    ActionOutcome, CatalogEntry, CatalogView, CockpitFacts, Design, FinderItem, FinderPick,
    FooterMessage, GlyphTier, Glyphs, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notice,
    NoticeScope, NoticeSeverity, Notices, PaneFocus, PaneOccupant, PerState, RoleName, Section,
    Selection, SpellFooter, StateSince, UiState, UiView, bare_pane, describe_pane, draw,
    handle_key, rows,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use ratatui::style::Color;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const SCRATCH: &str = "/w/scratch";

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn opencode(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: CardId, state: CardState, title: &str, folder: &str) -> Card {
    Card {
        id,
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: agentlemancer_core::domain::CardLineage::default(),
    }
}

fn tracking(collapsed: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![
            CryptId::new(PathBuf::from(PROJ)),
            CryptId::new(PathBuf::from(SCRATCH)),
        ],
        collapsed: collapsed
            .iter()
            .map(|folder| CryptId::new(PathBuf::from(folder)))
            .collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

/// One worktree row listing `cards` in order — the main checkout when `main`, else a linked
/// worktree — titled by its folder's own name, with every git fact not looked at yet.
fn chamber(path: &str, main: bool, cards: &[CardId]) -> Chamber {
    let id = PathBuf::from(path);
    Chamber {
        short: if main {
            "main".to_owned()
        } else {
            id.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        },
        title: id
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id: ChamberId::new(id),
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
        cards: cards.to_vec(),
        places: Vec::new(),
    }
}

/// The owned inputs of a frame, kept together so a test can hand out a `UiView` in one line.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    /// One Crypt per `(folder, title)`, holding the Cards whose folder matches, in `cards` order.
    fn new(cards: Vec<Card>, groups: &[(&str, &str)], collapsed: &[&str]) -> Self {
        let crypts = groups
            .iter()
            .map(|(folder, title)| Crypt {
                id: CryptId::new(PathBuf::from(*folder)),
                title: (*title).to_owned(),
                cards: cards
                    .iter()
                    .filter(|card| card.folder.as_path() == Path::new(*folder))
                    .map(|card| card.id.clone())
                    .collect(),
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            })
            .collect();
        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts,
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: tracking(collapsed),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
        }
    }

    /// Swaps in a loaded Catalog — the Finder's own tests need one; every other scene is
    /// deliberately unloaded, so this is opt-in rather than the constructor's own default.
    fn with_catalog(mut self, catalog: CatalogView) -> Self {
        self.catalog = catalog;
        self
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

    /// Hands `crypt` the worktree rows `reconcile` would have listed for it, in display order.
    fn with_chambers(mut self, crypt: &str, chambers: Vec<Chamber>) -> Self {
        let id = CryptId::new(PathBuf::from(crypt));
        match self.derived.crypts.iter_mut().find(|crypt| crypt.id == id) {
            Some(crypt) => crypt.chambers = chambers,
            None => panic!("test setup: no Crypt at {crypt}"),
        }
        self
    }
}

/// Six Cards in one Crypt, all under its main checkout's worktree row — more than any of the
/// viewport tests' areas can hold.
fn tall_scene() -> Scene {
    let ids: Vec<CardId> = (0..6).map(|index| claude(&format!("s-{index}"))).collect();
    let cards = ids
        .iter()
        .enumerate()
        .map(|(index, id)| card(id.clone(), CardState::Idle, &format!("card {index}"), PROJ))
        .collect();
    Scene::new(cards, &[(PROJ, "proj")], &[]).with_chambers(PROJ, vec![chamber(PROJ, true, &ids)])
}

/// Draws one frame and returns its lines, trailing blanks trimmed.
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

/// The design-width scene: a Busy Card in the main checkout and a Dead one in a linked worktree
/// of the one project.
fn design_width_scene() -> Scene {
    let mut scene = Scene::new(Vec::new(), &[(PROJ, "proj")], &[]);
    scene.derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ)),
            title: "proj".to_owned(),
            cards: vec![claude("s-live"), opencode("s-dead")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: vec![
                chamber(PROJ, true, &[claude("s-live")]),
                chamber("/w/proj-fix", false, &[opencode("s-dead")]),
            ],
        }],
        cards: vec![
            card(
                claude("s-live"),
                CardState::Busy,
                "refactor the parser",
                PROJ,
            ),
            Card {
                worktree: Some(WorktreeBadge::from_untrusted("proj-fix", "fix")),
                ..card(
                    opencode("s-dead"),
                    CardState::Dead,
                    "docs pass",
                    "/w/proj-fix",
                )
            },
        ],
        hidden_crypts: Vec::new(),
    };
    scene
}

#[test]
fn one_line_rows_at_the_design_width() {
    // REWRITTEN (Arc 17, R5): every row is one line with no blank separator. The
    // Busy Card was listed ONLY in the WORKING section (` g ` · title · age), never also under its
    // worktree; the Dead Card is a quiet row under `ψ proj-fix` (`    g ` · title · age). The
    // project header carries its attention counts (`◐1`) — no `(N)` count, no `f` strip — and no
    // row carries the `b x` strip. The footer holds the key hint because nothing is degraded.
    // REWRITTEN again (Arc 17 slice 5, R4): a worktree row is its name, its three
    // cells (empty and grey: nothing looked at yet), `✎`'s slot (`…`, not looked at yet) and one
    // state glyph per agent it holds — no where-badge.
    // EDITED (Arc 18 slice 3, `ADR-0037` C1): the Busy Card keeps its agent row under
    // `⌂ main` (`    g ` · title · age, its glyph and age in Busy's colour) besides its WORKING
    // row, and an open worktree row draws no agent glyph — its agents are the rows under it. One
    // line taller (9), so every row still fits.
    // EDITED (Arc 18 slice 4, R3, R4): the header opens with its fold arrow at
    // column 0 and each worktree row with its own at column 1 (no `> ` prefix: the selection is
    // the tint), and an agent row's glyph moves to column 5, its title to 7; every fact keeps
    // its distance from the right edge.
    let scene = design_width_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Card(opencode("s-dead")));
    let rule = "─".repeat(40);

    assert_eq!(
        rendered(40, 10, &scene.view(), &ui),
        vec![
            "WORKING 1",
            " ◐ refactor the parser                 ?",
            "",
            rule.as_str(),
            "▾ proj❯                               ◐1",
            " ▾ ⌂ main                    □□□ …",
            "     ◐ refactor the parser             ?",
            " ▾ ψ proj-fix                □□□ …",
            "     ○ docs pass                       ?",
            "j/k move  ? keys  q quit",
        ],
        "a selected quiet row stays one line; the section, divider, header, worktree rows and \
         Cards each take exactly one line, the age right-aligned in the last five cells"
    );
}

#[test]
fn the_selected_attention_row_at_the_design_width_grows_its_place_harness_and_reason() {
    // REWRITTEN (Arc 17): the old two-line Card's second line (state · harness)
    // lives on only on the SELECTED attention row in S: `   ⌂ main · cc · Busy` — its worktree,
    // its harness and its reason (the plain state word, no recorded reason being finer).
    // EDITED (Arc 18 slice 3, `ADR-0037` C1): the Busy Card's agent row sits under
    // `⌂ main`, and an open worktree row draws no agent glyph. One line taller (10).
    // EDITED (Arc 18 slice 4, R3, R4): the fold arrows at columns 0 and 1, the agent
    // rows' glyph at 5; every fact keeps its distance from the right edge.
    let scene = design_width_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-live"), Section::Working));
    let rule = "─".repeat(40);

    assert_eq!(
        rendered(40, 11, &scene.view(), &ui),
        vec![
            "WORKING 1",
            " ◐ refactor the parser                 ?",
            "   ⌂ main · cc · Busy · turns ? · … I",
            "",
            rule.as_str(),
            "▾ proj❯                               ◐1",
            " ▾ ⌂ main                    □□□ …",
            "     ◐ refactor the parser             ?",
            " ▾ ψ proj-fix                □□□ …",
            "     ○ docs pass                       ?",
            "j/k move  ? keys  q quit",
        ],
        "only the selected attention row grows, by exactly its second line"
    );
}

#[test]
fn at_thirty_cells_the_worktree_name_and_title_truncate_and_the_state_glyph_does_not() {
    // The degradation contract in one frame: the title is visibly cut, the Dead state is whole,
    // and the notice takes the footer — detection.feature's "a degradation notice is surfaced"
    // must survive the narrowest supported width.
    //
    // REWRITTEN (arc 15): the worktree's name is no longer derived from the Card's
    // badge; it is the observed worktree row `ψ <name>` the Card sits under, with its where-badge
    // right-aligned. The worktree name is what gives way on its row, before the where-badge; the
    // Card's title gives way on its own.
    //
    // REWRITTEN (Arc 17, R5): a Dead Card is a one-line quiet row whose state is its
    // glyph (`○`), never a word, so the state that must survive whole is the glyph — and the age
    // beside it. The row is one line now, so the 3-line list budget (30x4 minus the notice's
    // footer line) holds the project header too, and the `b x` strip is gone.
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ)),
            title: "proj".to_owned(),
            cards: vec![opencode("s-dead")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: vec![chamber(
                "/w/very-long-worktree-feature-branch",
                false,
                &[opencode("s-dead")],
            )],
        }],
        cards: vec![Card {
            worktree: Some(WorktreeBadge::from_untrusted(
                "very-long-worktree-feature-branch",
                "feature-branch",
            )),
            ..card(
                opencode("s-dead"),
                CardState::Dead,
                "refactor the argument parser now",
                "/w/very-long-worktree-feature-branch",
            )
        }],
        hidden_crypts: Vec::new(),
    };
    let tracking = tracking(&[]);
    let catalog = CatalogView::unloaded();
    let mut notices = Notices::none();
    notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "wezterm cli unreadable".to_owned(),
        detail: "expected a pane listing, found: timed out after 500ms".to_owned(),
    });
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
    ui.select(Selection::Card(opencode("s-dead")));

    // EDITED (Arc 18 slice 3): the open worktree row draws no agent glyph.
    // EDITED (Arc 18 slice 4, R3, R4): the fold arrows at columns 0 and 1, the agent
    // row's glyph at 5 — its title gives one more cell, the glyph and the age stay whole.
    assert_eq!(
        rendered(30, 4, &view, &ui),
        vec![
            "▾ proj❯",
            " ▾ ψ very-long-wo… □□□ …",
            "     ○ refactor the arg…     ?",
            "! wezterm cli unreadable",
        ]
    );
}

#[test]
fn a_collapsed_group_shows_only_its_header_and_what_it_hides() {
    // REWRITTEN (Arc 17, R5–R7): one-line rows, the divider between the sections and
    // the projects, and the header's count is its attention counts (`◐1`, the Busy Card it
    // holds) rather than the old `(N)`; an expanded project with nothing waiting, done or busy
    // shows none. The quiet Idle Card is one line, its age right-aligned, no `b x` strip.
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![
            Crypt {
                id: CryptId::new(PathBuf::from(PROJ)),
                title: "proj".to_owned(),
                cards: vec![claude("s-live"), opencode("s-dead")],
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: vec![chamber(PROJ, true, &[claude("s-live"), opencode("s-dead")])],
            },
            Crypt {
                id: CryptId::new(PathBuf::from(SCRATCH)),
                title: "scratch".to_owned(),
                cards: vec![claude("s-idle")],
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: vec![chamber(SCRATCH, true, &[claude("s-idle")])],
            },
        ],
        cards: vec![
            card(
                claude("s-live"),
                CardState::Busy,
                "refactor the parser",
                PROJ,
            ),
            card(opencode("s-dead"), CardState::Dead, "docs pass", PROJ),
            card(claude("s-idle"), CardState::Idle, "tidy up", SCRATCH),
        ],
        hidden_crypts: Vec::new(),
    };
    let tracking = tracking(&[PROJ]);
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
    ui.select(Selection::Card(claude("s-idle")));

    // The Busy Card stays in the WORKING section above the tree (a section answers "who needs
    // me", not "what is expanded"); below it the collapsed project draws its header alone.
    // EDITED (Arc 18 slice 4, R3, R4): the collapsed header's arrow is `▸`, the
    // expanded one's `▾`, at column 0; the worktree row's arrow at 1, the agent row's glyph at 5.
    let rule = "─".repeat(40);
    assert_eq!(
        rendered(40, 9, &view, &ui),
        vec![
            "WORKING 1",
            " ◐ refactor the parser                 ?",
            "",
            rule.as_str(),
            "▸ proj❯                               ◐1",
            "▾ scratch❯",
            " ▾ ⌂ main                    □□□ …",
            "     ● tidy up                         ?",
            "j/k move  ? keys  q quit",
        ],
        "the collapsed Group keeps its header and its count, and draws neither its worktree rows \
         nor its Cards — a Group that hid itself entirely would be a Group the user cannot get back"
    );
}

#[test]
fn the_confirmation_modal_renders_plans_own_words() {
    // actions.feature: "Burying a live card requires confirmation". The body is
    // ConfirmationReason's own Display, word-wrapped — the UI composes no question of its own,
    // so what is on screen is exactly what `core::plan` decided to ask.
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ)),
            title: "proj".to_owned(),
            cards: vec![claude("s-live")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        }],
        cards: vec![card(
            claude("s-live"),
            CardState::Busy,
            "refactor the parser",
            PROJ,
        )],
        hidden_crypts: Vec::new(),
    };
    let tracking = tracking(&[]);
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
    ui.select(Selection::Card(claude("s-live")));
    ui.arm_confirmation(Confirmation {
        on_confirm: Intent::Slay {
            card: claude("s-live"),
            confirmed: true,
        },
        reason: ConfirmationReason::SlayLive {
            card: claude("s-live"),
            state: CardState::Busy,
            process: AttributedProcess::for_test(
                Pid::new(4321),
                TickId::new(TICK),
                HarnessKind::ClaudeCode,
            ),
            title: String::new(),
        },
        default: ConfirmationDefault::Yes,
    });

    let reason = ConfirmationReason::SlayLive {
        card: claude("s-live"),
        state: CardState::Busy,
        process: AttributedProcess::for_test(
            Pid::new(4321),
            TickId::new(TICK),
            HarnessKind::ClaudeCode,
        ),
        title: String::new(),
    };
    // Height raised from 9 to 10 (`ADR-0020`): the fixture's `BuryLive` reason retargeted to
    // `SlayLive` (R-tests item 6) renders one clause longer, and needs one more wrapped body
    // line to fit whole rather than being silently truncated by this test's own viewport.
    let lines = rendered(40, 10, &view, &ui);

    assert_eq!(
        (
            lines[0].as_str(),
            lines[1].as_str(),
            lines[7].as_str(),
            lines[8].as_str(),
            lines[9].as_str(),
        ),
        (
            "confirm",
            "",
            "",
            "y confirm   n / esc cancel",
            "j/k move  ? keys  q quit",
        ),
        "the chrome: title, blank, body, blank, keys — and the footer survives the overlay, so a \
         degradation notice can never be hidden behind a modal"
    );
    assert_eq!(
        lines[2..7]
            .iter()
            .filter(|line| !line.is_empty())
            .cloned()
            .collect::<Vec<String>>()
            .join(" "),
        reason.full_in(ui.words()),
        "the body is plan's own sentence, greedy-wrapped and nothing else: the UI composes no \
         question of its own, so the words are asserted against core rather than copied here"
    );
}

#[test]
fn the_confirmation_modal_renders_the_plain_vocabulary_when_selected() {
    // B1 (ADR-0015 review): draw_confirm must route through
    // `ConfirmationReason::full_in(ui.words())` rather than `Display` (which stays pinned to the
    // necromancer column), or a plain-vocabulary user still sees "Bury"/"Slay"/"Resurrect" in the
    // one overlay that speaks a whole sentence. This is that plain-mode assertion; the sibling
    // test above pins the necromancer-mode default.
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ)),
            title: "proj".to_owned(),
            cards: vec![claude("s-live")],
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        }],
        cards: vec![card(
            claude("s-live"),
            CardState::Busy,
            "refactor the parser",
            PROJ,
        )],
        hidden_crypts: Vec::new(),
    };
    let tracking = tracking(&[]);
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
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
    ui.select(Selection::Card(claude("s-live")));
    let reason = ConfirmationReason::SlayLive {
        card: claude("s-live"),
        state: CardState::Busy,
        process: AttributedProcess::for_test(
            Pid::new(4321),
            TickId::new(TICK),
            HarnessKind::ClaudeCode,
        ),
        title: String::new(),
    };
    ui.arm_confirmation(Confirmation {
        on_confirm: Intent::Slay {
            card: claude("s-live"),
            confirmed: true,
        },
        reason: reason.clone(),
        default: ConfirmationDefault::Yes,
    });

    // Height raised from 9 to 10, same reason as this file's other confirm-modal test.
    let lines = rendered(40, 10, &view, &ui);
    let body = lines[2..7]
        .iter()
        .filter(|line| !line.is_empty())
        .cloned()
        .collect::<Vec<String>>()
        .join(" ");

    assert_eq!(
        body,
        reason.full_in(agentlemancer_core::lexicon::Words::Plain),
        "the body is plan's own plain-vocabulary sentence"
    );
    assert!(
        body.starts_with("Quit"),
        "plain vocabulary says Quit, not Slay: {body:?}"
    );
    assert!(
        !body.contains("Slay"),
        "the necromancer word must not leak through when plain is selected: {body:?}"
    );
}

/// Every control character the drawn buffer holds — what a terminal would read as a command
/// rather than as text, and therefore what no rendered cell may ever contain.
fn control_characters(lines: &[String]) -> Vec<char> {
    lines
        .iter()
        .flat_map(|line| line.chars())
        .filter(|ch| ch.is_control())
        .collect()
}

#[test]
fn an_overlay_never_lets_external_text_speak_escape_sequences_to_the_terminal() {
    // The QA finding of 2026-08-11. A Claude Code `ai-title` is arbitrary agent-written text from
    // somebody else's file; one carrying a raw ESC reached this overlay through the Card title in
    // `ConfirmationReason`'s own sentence, and the OSC 0 sequence inside it renamed agentlemancer's own
    // WezTerm pane — persistently. The Card, footer and Finder paths were never exposed
    // (`Buffer::set_string` drops control characters itself); `Paragraph`, which every overlay body
    // wraps with, does not. The adapter scrubs its titles now, and this is the second line of
    // defence for every other piece of external text an overlay renders — aliases, folder paths,
    // opencode's own titles.
    let hostile = "OSCTEST\u{1b}]0;PWNED-BY-TITLE\u{7}AFTER";
    let scene = Scene::new(
        vec![card(claude("s-live"), CardState::Busy, hostile, PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-live")));
    ui.arm_confirmation(Confirmation {
        on_confirm: Intent::Slay {
            card: claude("s-live"),
            confirmed: true,
        },
        reason: ConfirmationReason::SlayLive {
            card: claude("s-live"),
            state: CardState::Busy,
            process: AttributedProcess::for_test(
                Pid::new(4321),
                TickId::new(TICK),
                HarnessKind::ClaudeCode,
            ),
            title: hostile.to_owned(),
        },
        default: ConfirmationDefault::Yes,
    });

    let lines = rendered(40, 9, &scene.view(), &ui);

    assert_eq!(
        control_characters(&lines),
        Vec::<char>::new(),
        "not one control character reaches the screen, however the text got here"
    );
    assert!(
        lines.iter().any(|line| line.contains("OSCTEST")),
        "and the harmless text around it is still shown — this is a scrub, not a refusal: {lines:?}"
    );
}

#[test]
fn the_notices_overlay_scrubs_the_text_it_did_not_write_either() {
    // A notice's detail quotes another harness's output verbatim, on purpose — that is what makes
    // it diagnosable. The same rule therefore applies to it: the quote is text, never a command.
    // The overlay's own newlines survive, because those are this renderer's punctuation rather
    // than somebody else's bytes — they are what puts the detail on its own line below the
    // summary.
    let mut scene = Scene::new(
        vec![card(claude("s-live"), CardState::Idle, "quiet", PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    scene.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "wezterm cli unreadable".to_owned(),
        detail: "expected a pane listing, found: \u{1b}]0;PWNED\u{7}timed out".to_owned(),
    });
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-live")));
    let opened = handle_key(
        KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );
    assert_eq!(opened, KeyOutcome::Handled);

    let lines = rendered(40, 9, &scene.view(), &ui);

    assert_eq!(
        control_characters(&lines),
        Vec::<char>::new(),
        "a degradation notice quotes; it does not execute"
    );
    assert!(
        lines.iter().any(|line| line.contains("wezterm cli")),
        "the summary is still on screen: {lines:?}"
    );
    assert!(
        lines.iter().any(|line| line.contains("timed out")),
        "and so is the detail, on its own line, newline intact: {lines:?}"
    );
}

// ---- the derived viewport ---------------------------------------------------------------------

#[test]
fn the_viewport_scrolls_just_far_enough_to_show_a_selection_below_the_fold() {
    // REWRITTEN (arc 15): rows are 1 line (project header) + 1 line (its `⌂ main`
    // worktree row) + one row per Card.
    // REWRITTEN (Arc 17, ADR-0035): every row is one line and no separator follows a
    // Card, the heights coming from the frame's own layout. Selecting the fourth Card (index 5,
    // behind the header and the worktree row) must scroll, and land it just above the last line,
    // which counts the two Cards below it: in 4 lines cards 1–3 and the count fit, so the first
    // visible row is card 1 — index 3.
    let scene = tall_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-3")));

    let all_rows = rows(&scene.view(), agentlemancer_ui::ListChoices::default());
    let heights = frame_at(&scene.view(), &ui, 40, 5).list.heights;
    assert_eq!(heights, vec![1; all_rows.len()], "every row is one line");
    assert_eq!(
        first_visible_row(&all_rows, &heights, ui.selection(), 4),
        3,
        "the smallest scroll that shows the selected Card whole above the count"
    );
    // EDITED (Arc 18 slice 4, R4): an agent row's glyph sits at column 5, its title at 7.
    assert_eq!(
        rendered(40, 5, &scene.view(), &ui),
        vec![
            "     ● card 1                          ?",
            "     ● card 2                          ?",
            "     ● card 3                          ?",
            "  … 2 more",
            "j/k move  ? keys  q quit",
        ],
        "an action key must never aim at a Card the viewport pinned off screen, and what is \
         below it is counted"
    );
}

#[test]
fn the_viewport_returns_to_the_top_when_the_selection_does() {
    // REWRITTEN (arc 15): the project header, its `⌂ main` worktree row and the
    // Cards. REWRITTEN (Arc 17): one line each, so 6 lines hold the header, the
    // worktree row, cards 0–2 whole and the count of the Cards below, the heights read from the
    // frame's own layout.
    let scene = tall_scene();
    let all_rows = rows(&scene.view(), agentlemancer_ui::ListChoices::default());

    for selection in [
        Selection::Crypt(CryptId::new(PathBuf::from(PROJ))),
        Selection::Chamber(ChamberId::new(PathBuf::from(PROJ))),
        Selection::Card(claude("s-0")),
        Selection::Card(claude("s-2")),
    ] {
        let mut ui = UiState::new();
        ui.select(selection.clone());
        let heights = frame_at(&scene.view(), &ui, 40, 7).list.heights;
        assert_eq!(
            first_visible_row(&all_rows, &heights, Some(&selection), 6),
            0,
            "{selection:?}: a selection that fits from the top keeps the list at the top"
        );
    }
    let heights = vec![1; all_rows.len()];
    assert_eq!(
        first_visible_row(&all_rows, &heights, None, 6),
        0,
        "with nothing to keep visible the honest default is the beginning of the list"
    );
}

#[test]
fn a_row_that_cannot_fit_whole_is_replaced_by_a_more_indicator() {
    // Both lines or neither: a grown row cut in half would show half of what it grew to say.
    // The leftover line says how much is below instead.
    // REWRITTEN (Arc 17, ADR-0035; was
    // `a_card_that_cannot_fit_whole_is_replaced_by_a_more_indicator`): tree Cards are one line
    // now, so the row that can be cut is a grown one — the selected attention row in S, two
    // lines. Three Waiting Cards, the second selected: 4 lines hold the section header, the
    // first Card and the selected one's two lines; the third Card and the rest are counted —
    // EDITED (Arc 18 slice 3, `ADR-0037` C1): the rest now includes the three agent rows under
    // the worktree, so `… 6 more` (was 3).
    let cards: Vec<Card> = (0..3)
        .map(|index| {
            card(
                claude(&format!("w-{index}")),
                CardState::Waiting,
                &format!("waiting {index}"),
                PROJ,
            )
        })
        .collect();
    let scene = Scene::new(cards, &[(PROJ, "proj")], &[]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("w-1"), Section::NeedsYou));
    let all_rows = rows(&scene.view(), agentlemancer_ui::ListChoices::default());
    let heights = frame_at(&scene.view(), &ui, 40, 7).list.heights;
    assert_eq!(heights[2], 2, "the selected attention row grows in S");

    let lines = rendered(40, 7, &scene.view(), &ui);
    assert_eq!(
        lines,
        vec![
            "◆3 ✓0",
            "NEEDS YOU 3",
            " ◆ waiting 0                           ?",
            " ◆ waiting 1                           ?",
            second_line_in(40, "cc · Waiting").as_str(),
            "  … 6 more",
            "j/k move  ? keys  q quit",
        ],
        "a whole row or a count of what is hidden, never half a row: {all_rows:?}"
    );
}

// ---- the footer ------------------------------------------------------------------------------

#[test]
fn a_flash_never_hides_a_live_degradation_notice() {
    // detection.feature: the notice is surfaced for as long as its cause lasts — not until the
    // next keystroke produces a message. The badge says "degradation exists, press !"; the text
    // is the newest thing to say.
    let mut scene = tall_scene();
    scene.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "wezterm cli unreadable".to_owned(),
        detail: "expected a pane listing, found: timed out after 500ms".to_owned(),
    });
    scene.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Catalog,
        summary: "1 Catalog entry unreadable".to_owned(),
        detail: "/w/.claude/sessions/9.json: expected an object, found: EOF".to_owned(),
    });
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));

    let quiet = rendered(40, 4, &scene.view(), &ui);
    ui.report(ActionOutcome::Done {
        summary: FooterMessage::same("jumped to pane 3".to_owned()),
    });
    let flashing = rendered(40, 4, &scene.view(), &ui);

    assert_eq!(
        quiet[3], "!2 wezterm cli unreadable",
        "badge, count, then the most severe summary"
    );
    assert_eq!(
        flashing[3], "!2 jumped to pane 3",
        "the flash takes the text, the badge stays: two notices are still there and still say so"
    );
}

#[test]
fn a_failed_notices_marker_is_seven_bit_under_the_ascii_tier() {
    // QA round 2: `notice_marker` used to hardcode "\u{2717}" for `NoticeSeverity::Failed`
    // outside the glyph system entirely, so it drew that mark on screen even under
    // `tier = "ascii"` — the one undocumented ascii-tier leak. It must now come from the tiered
    // table like every other glyph, and the ascii tier must never show the raw ✗ byte.
    let mut scene = tall_scene();
    scene.notices.push(Notice {
        severity: NoticeSeverity::Failed,
        scope: NoticeScope::Mux,
        summary: "wezterm cli unreadable".to_owned(),
        detail: "expected a pane listing, found: timed out after 500ms".to_owned(),
    });
    let ascii_design = Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(GlyphTier::Ascii, PerState::Distinct),
    );
    let mut ui = UiState::with_design(ascii_design);
    ui.select(Selection::Card(claude("s-0")));

    let footer = rendered(40, 4, &scene.view(), &ui);

    assert_eq!(footer[3], "X wezterm cli unreadable");
    assert!(
        !footer[3].contains('\u{2717}'),
        "the ascii tier must never draw the unicode failed-notice mark: {:?}",
        footer[3]
    );
}

// ---- the footer wraps rather than truncating to one line --------------------------------------

#[test]
fn a_short_footer_text_is_returned_verbatim_with_its_own_spacing_intact() {
    // The fast path: text that already fits is not re-tokenized at all, so a deliberate double
    // space (`FOOTER_HINT`'s own separator between key groups) survives untouched.
    assert_eq!(
        wrap_footer("j/k move  ? keys  q quit", 40),
        vec!["j/k move  ? keys  q quit"],
    );
}

#[test]
fn a_long_footer_text_wraps_at_word_boundaries_with_every_word_intact() {
    let text = "cannot Jump to \"the England capital question\": it is Dead, with no live pane \
                to jump to";
    let lines = wrap_footer(text, 40);

    assert!(
        (2..=3).contains(&lines.len()),
        "this message needs more than one 40-cell line but fits in three: got {} lines: \
         {lines:?}",
        lines.len()
    );
    for line in &lines {
        assert!(
            line.chars().count() <= 40,
            "no wrapped line may exceed the width it was wrapped to: {line:?}"
        );
    }
    assert!(
        !lines.iter().any(|line| line.contains('…')),
        "the whole message fit in three lines, so nothing was cut: {lines:?}"
    );
    let rejoined = lines.join(" ");
    for word in text.split_whitespace() {
        assert!(
            rejoined.contains(word),
            "every word must still be readable somewhere in the wrapped lines: {word:?} missing \
             from {lines:?}"
        );
    }
}

#[test]
fn a_footer_text_that_still_overflows_three_lines_is_cut_with_the_mark_and_never_lies_about_it() {
    let text = "one two three four five six seven eight nine ten eleven twelve thirteen \
                fourteen fifteen sixteen seventeen eighteen nineteen twenty";
    let lines = wrap_footer(text, 40);

    assert_eq!(lines.len(), 3, "capped at FOOTER_MAX_LINES: {lines:?}");
    for line in &lines {
        assert!(line.chars().count() <= 40, "{line:?} overflows 40 cells");
    }
    assert!(
        lines[2].ends_with('…'),
        "content was left over, so the last line must say so visibly: {lines:?}"
    );
    assert!(
        !lines[0].contains('…') && !lines[1].contains('…'),
        "the mark belongs only on the line where content was actually cut: {lines:?}"
    );
}

#[test]
fn a_long_refusal_wraps_the_footer_and_shrinks_the_list_viewport_to_match() {
    // The exact shape of the reported defect: a long refusal that used to be silently cut to one
    // 40-column line, hiding its remedy. Same scene, same width; the only difference between the
    // two frames below is whether the flash is short or long.
    let scene = tall_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));

    let short = rendered(40, 12, &scene.view(), &ui);

    ui.report(ActionOutcome::Refused(Refusal {
        refused: Intent::Jump {
            card: claude("ba876877-6041-4b2e-9c3a-1234567890ab"),
        },
        reason: RefusalReason::CardIsDead {
            card: claude("ba876877-6041-4b2e-9c3a-1234567890ab"),
            title: String::new(),
        },
    }));
    let long = rendered(40, 12, &scene.view(), &ui);

    // The refusal's remedy — the whole point of a remedy-bearing refusal — must actually be on
    // screen, not hiding past column 40 of a single truncated line.
    let joined = long.join(" ");
    assert!(
        joined.contains("backspace"),
        "the remedy must survive the wrap: {long:?}"
    );
    assert!(
        joined.contains("ba876877…"),
        "the id is shortened (Fix 1) rather than eating the line by itself: {long:?}"
    );
    assert!(
        !joined.contains("6041-4b2e-9c3a-1234567890ab"),
        "the raw 36-character id must never appear in user-visible prose: {long:?}"
    );

    // The list above it lost exactly as many rows as the footer gained — `rendered` returns
    // exactly `height` lines regardless, so compare how many of the last non-footer rows still
    // show list content by counting where the two frames first diverge from the top.
    // EDITED (Arc 18 slice 4, R3): a project header now opens with its fold arrow in
    // column 0 (`▾`/`▸`) instead of a blank, and is list content like every row.
    let list_rows_shown = |lines: &[String]| {
        lines
            .iter()
            .take_while(|line| line.starts_with(['●', ' ', '▾', '▸']) || line.is_empty())
            .count()
    };
    assert!(
        list_rows_shown(&long) < list_rows_shown(&short),
        "a taller footer must shrink the list viewport, never overlap it: short={short:?} \
         long={long:?}"
    );
}

// ---- the footer's remedy-first budget (ADR-0007) -----------------------------------------------

/// The footer as it is actually drawn at `width`, for the tier tests below — the same
/// `footer_lines` `draw` and the mouse's hit-testing both call, so what these pin is what is on
/// screen.
fn footer_at(scene: &Scene, ui: &UiState, width: u16) -> String {
    agentlemancer_ui::render::footer_lines(&scene.view(), ui, width).join(" ")
}

/// A selected attention row's second line as the plain presentation draws it at `width` columns
/// (unicode tier, indent 3, the list capped at 92), worked out from ADR-0051's fit rule
/// independently of the renderer: today's `pieces` and the three unknown vitals (`turns ?`,
/// `context left ?`, `cost ?`) when all fit; otherwise the indicator's room is reserved first,
/// the pieces are cut (to `…`) only if they overrun what is left, each vital that still fits is
/// drawn in order and `… I` follows.
fn second_line_in(width: u16, pieces: &str) -> String {
    let (sep, more) = (" · ", "… I");
    let cells = |text: &str| text.chars().count();
    let room = usize::from(width.min(92)) - 3;
    let vitals = ["turns ?", "context left ?", "cost ?"];
    let used = cells(pieces);
    let all: usize = vitals.iter().map(|vital| cells(sep) + cells(vital)).sum();
    if used + all <= room {
        return format!("   {pieces}{sep}{}", vitals.join(sep));
    }
    let end = room - (cells(sep) + cells(more));
    let (shown, mut cursor) = if used > end {
        let kept: String = pieces.chars().take(end - 1).collect();
        (format!("{kept}…"), end)
    } else {
        (pieces.to_owned(), used)
    };
    let mut drawn = vec![shown];
    for vital in vitals {
        let need = cells(sep) + cells(vital);
        if cursor + need <= end {
            drawn.push(vital.to_owned());
            cursor += need;
        }
    }
    drawn.push(more.to_owned());
    format!("   {}", drawn.join(sep))
}

#[test]
fn a_refusal_spends_its_explanation_before_its_remedy_at_every_supported_width() {
    // The QA repro: at an ordinary sidebar width (49) and at MIN_WIDTH (30), the whole refusal
    // does not fit in FOOTER_MAX_LINES, and truncation takes the *last* clause — which is the
    // remedy, the only part of a refusal a user can act on. The compact tier exists so the words
    // that go are the explanation in the middle instead.
    let scene = tall_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    ui.report(ActionOutcome::Refused(Refusal {
        refused: Intent::Jump {
            card: claude("s-0"),
        },
        reason: RefusalReason::CardIsDead {
            card: claude("s-0"),
            title: "fix the sidebar".to_owned(),
        },
    }));

    for width in [30, 49, 120] {
        let footer = footer_at(&scene, &ui, width);
        assert!(
            footer.contains("press backspace"),
            "{width} cells: the remedy is what the budget is for: {footer:?}"
        );
        assert!(
            footer.contains("fix the sidebar"),
            "{width} cells: and the Card it is about is never the clause that pays: {footer:?}"
        );
        assert!(
            !footer.contains('…'),
            "{width} cells: nothing is cut, because a shorter sentence was written: {footer:?}"
        );
    }

    // The degradation order itself, one width at a time. 49 cells is where three lines still hold
    // the whole sentence, and 30 — MIN_WIDTH — is where they stop.
    assert!(
        footer_at(&scene, &ui, 120).contains("no live pane to jump to")
            && footer_at(&scene, &ui, 49).contains("no live pane to jump to"),
        "with room for the whole sentence, the whole sentence is what is shown"
    );
    let narrow = footer_at(&scene, &ui, 30);
    assert!(
        !narrow.contains("no live pane to jump to"),
        "at MIN_WIDTH the explanation is what is spent, not the remedy: {narrow:?}"
    );
}

#[test]
fn the_just_spawned_refusal_keeps_both_of_its_ways_forward_at_the_minimum_width() {
    // The refusal that most needs its remedy: a user who is told only "already starting" presses
    // the key again, which is the exact second resume ADR-0007 exists to stop. Both honest ways
    // forward — wait, or Summon a Session that really is new — survive 30 cells.
    let scene = tall_scene();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    ui.report(ActionOutcome::Refused(Refusal {
        refused: Intent::Resurrect {
            card: claude("s-0"),
            placement: agentlemancer_core::domain::Placement::SplitRight,
            confirmed: false,
        },
        reason: RefusalReason::JustSpawned {
            card: claude("s-0"),
            millis: 3_400,
            title: "fix the sidebar".to_owned(),
        },
    }));

    for width in [30, 49] {
        let footer = footer_at(&scene, &ui, width);
        assert!(
            footer.contains("wait") && footer.contains("press s to Summon"),
            "{width} cells: both ways forward, or the user presses the key again: {footer:?}"
        );
        assert!(
            footer.contains("3s"),
            "{width} cells: how long ago is the fact the refusal rests on: {footer:?}"
        );
        assert!(
            !footer.contains('…'),
            "{width} cells: nothing is cut, because a shorter sentence was written: {footer:?}"
        );
    }

    assert!(
        footer_at(&scene, &ui, 120).contains("a second process on one Session"),
        "the reasoning is spent only when it must be, never dropped from the message itself"
    );
}

#[test]
fn a_message_with_nothing_to_shed_is_still_cut_visibly_rather_than_shortened_by_the_renderer() {
    // The floor of the mechanism: `FooterMessage::same` says there is no shorter honest form, and
    // the renderer must not invent one — it truncates, with the mark, exactly as before.
    let lines = wrap_footer_message(
        &FooterMessage::same(
            "one two three four five six seven eight nine ten eleven twelve thirteen fourteen \
             fifteen sixteen seventeen"
                .to_owned(),
        ),
        30,
    );

    assert_eq!(lines.len(), 3, "FOOTER_MAX_LINES is unchanged: {lines:?}");
    assert!(
        lines[2].ends_with('…'),
        "content was left over, so it says so: {lines:?}"
    );
}

#[test]
fn the_compact_tier_is_chosen_by_measuring_the_wrap_not_by_a_width_threshold() {
    // The choice is "does the full form fit FOOTER_MAX_LINES lines of *this* width", answered by
    // the same wrap the footer draws with — so one cell more of pane can be the difference, and a
    // form that fits is never passed over.
    let message = FooterMessage::tiered(
        "Portal: your zsh pane in /w/agentlemancer (pane 12)".to_owned(),
        format!("Portal: {}", bare_pane(PaneId::new(12))),
    );

    assert_eq!(
        wrap_footer_message(&message, 60),
        vec!["Portal: your zsh pane in /w/agentlemancer (pane 12)"],
        "one line is enough for the full form, so the full form is what is shown"
    );
    assert_eq!(
        wrap_footer_message(&message, 12),
        vec!["Portal: pane", "12"],
        "three 12-cell lines cannot hold the full form, so the compact one is drawn whole"
    );
}

// ---- narrow widths ----------------------------------------------------------------------------

#[test]
fn below_the_minimum_width_the_title_gives_way_first_and_the_state_glyph_last() {
    // REWRITTEN (Arc 17, R5): a Dead Card is a one-line quiet row with no
    // state word and no second line, so the old second line's tiers (strip, program, label) are
    // gone. The ruled S order stands in their place: the title gives way before the age and the
    // glyph column — visibly, ending in the mark — and the state glyph, the one thing saying
    // which state this is, is the last thing standing.
    //
    // The Card sits under its observed `⌂ main` worktree row, five cells in (`CARD_INDENT`): a
    // quiet row is `     g ` · title · age (5), so each width below leaves its title column
    // `width − 12` cells. The resting hint wraps at these widths (`FOOTER_MAX_LINES` caps it at
    // 3); height 7 leaves the header, the worktree row and the Card room regardless.
    // EDITED (Arc 18 slice 4, R4): the indent is five cells, was four, so every width
    // below is one cell wider than before for the same title column; each claim is unchanged.
    let scene = Scene::new(
        vec![Card {
            worktree: Some(WorktreeBadge::from_untrusted("wt", "fix")),
            ..card(opencode("s-dead"), CardState::Dead, "docs pass", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(PROJ, vec![chamber(PROJ, true, &[opencode("s-dead")])]);
    let mut ui = UiState::new();
    ui.select(Selection::Card(opencode("s-dead")));
    let quiet_line = |width: u16| -> String {
        let lines = rendered(width, 7, &scene.view(), &ui);
        match lines.iter().find(|line| line.starts_with("     ○")) {
            Some(line) => line.clone(),
            None => panic!("no quiet row at {width} cells: {lines:?}"),
        }
    };

    assert_eq!(
        quiet_line(17),
        "     ○ doc…     ?",
        "17 cells: the title is cut, visibly, and the glyph and the age survive whole"
    );
    assert_eq!(
        quiet_line(14),
        "     ○ …     ?",
        "14 cells: the title is down to the mark alone — still visibly a cut title, never a \
         silently missing one — and the glyph and the age stand"
    );
    assert_eq!(
        quiet_line(12),
        "     ○",
        "12 cells: no title column is left, so the age goes with it; the state glyph stands"
    );
    assert_eq!(
        quiet_line(6),
        "     ○",
        "6 cells: one cell is left after the indent, and it holds the state glyph"
    );
}

// ---- the screen-corroborated reason (ADR-0013) --------------------------------------------------

#[test]
fn a_screen_corroborated_waiting_names_its_evidence_on_the_card_and_keeps_it_at_min_width() {
    // REWRITTEN (Arc 17, Q1): a Waiting Card is an attention row in NEEDS YOU,
    // never a tree Card. Its evidence is its reason word — `screen` for a ScreenCorroborated
    // Waiting with no recorded cause — on the selected row's second line in S (`   ⌂ main · cc ·
    // screen`) and in the reason column in M. The second line is cut from the right with the
    // mark, so below the supported width the reason gives way visibly, never silently.
    //
    // `Waiting` on a hook report and `Waiting` on a dialog read off the pane are the same summons
    // resting on very different evidence, and only one of them can be checked by walking over and
    // looking. So the reason is drawn beside the state — the only reason a *known* state carries
    // (ADR-0013) — and it must survive the narrowest supported width.
    let scene = Scene::new(
        vec![Card {
            reason: StateReason::ScreenCorroborated,
            ..card(
                claude("s-asking"),
                CardState::Waiting,
                "fix the parser",
                PROJ,
            )
        }],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(PROJ, vec![chamber(PROJ, true, &[claude("s-asking")])]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-asking"), Section::NeedsYou));

    // The attention row's own line, then (selected, in S) its second line.
    let attention_lines = |width: u16| -> (String, String) {
        let lines = rendered(width, 8, &scene.view(), &ui);
        match lines.iter().position(|line| line.starts_with(" ◆ fix the")) {
            Some(title) => (lines[title].clone(), lines[title + 1].clone()),
            None => panic!("no attention row at {width} cells: {lines:?}"),
        }
    };
    assert_eq!(
        attention_lines(40).1,
        second_line_in(40, "⌂ main · cc · screen"),
        "at the design width: the worktree, the program and the evidence the Waiting rests on"
    );
    assert_eq!(
        attention_lines(agentlemancer_ui::render::MIN_WIDTH).1,
        second_line_in(agentlemancer_ui::render::MIN_WIDTH, "⌂ main · cc · screen"),
        "at MIN_WIDTH the reason survives whole: a Waiting a user cannot check is exactly the \
         thing ADR-0013 exists to avoid"
    );
    let squeezed = attention_lines(20).1;
    assert!(
        squeezed.starts_with("   ⌂ main · cc") && squeezed.ends_with("· … I"),
        "below the supported width the reason yields to the `… I` indicator, which says there \
         is more in `I`: {squeezed:?}"
    );
    let (first, _) = attention_lines(80);
    assert!(
        first.contains(" screen "),
        "in M the reason column names the evidence on the row's own line: {first:?}"
    );
}

// ---- the title fallback -----------------------------------------------------------------------

#[test]
fn a_session_with_no_title_shows_the_same_fallback_the_catalog_does() {
    // REWRITTEN (Arc 17, R5–R7): the Idle Card is a one-line quiet row (no state word,
    // no `b x` strip) and the header has no `(N)` count or `f` strip.
    //
    // Card::title is documented as possibly empty (core refuses to invent one). A blank line in
    // the sidebar is unusable — and it must be the *same* name the Catalog overlay shows, or a
    // user cannot find by search what the sidebar called it.
    let scene = Scene::new(
        vec![card(claude("s-nameless"), CardState::Idle, "", PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-nameless")));

    // EDITED (Arc 18 slice 4, R3, R4): the header's arrow at column 0, the agent row's
    // glyph at 5.
    assert_eq!(
        rendered(40, 3, &scene.view(), &ui),
        vec![
            "▾ proj❯",
            "     ● proj                            ?",
            "j/k move  ? keys  q quit",
        ],
        "the folder's own name, exactly as CatalogEntry::display_title falls back"
    );
}

// ---- overlay chrome ---------------------------------------------------------------------------

#[test]
fn a_squeezed_overlay_keeps_its_input_line_and_drops_the_key_hint() {
    let scene = tall_scene();
    let mut ui = UiState::new();
    let view = scene.view();
    let _open = agentlemancer_ui::handle_key(
        agentlemancer_ui::KeyEvent::new(
            agentlemancer_ui::KeyCode::Char('f'),
            agentlemancer_ui::KeyModifiers::NONE,
        ),
        &mut ui,
        &view,
    );
    for ch in ['a', 'b'] {
        let _typed = agentlemancer_ui::handle_key(
            agentlemancer_ui::KeyEvent::new(
                agentlemancer_ui::KeyCode::Char(ch),
                agentlemancer_ui::KeyModifiers::NONE,
            ),
            &mut ui,
            &view,
        );
    }

    assert_eq!(
        rendered(40, 5, &view, &ui),
        vec![
            "find                                   ✕",
            "> ab",
            agentlemancer_core::lexicon::Phrase::CatalogNotLoaded.display(ui.words()),
            agentlemancer_core::lexicon::Phrase::FinderKeys.display(ui.words()),
            "j/k move  ? keys  q quit",
        ],
        "four content rows: the separators are dropped, the key hint survives, and the body \
         still gets the input line plus one row — the title line's own ✕ close button is drawn \
         at its right edge regardless"
    );
    assert_eq!(
        rendered(40, 3, &view, &ui),
        vec![
            "find                                   ✕",
            "> ab",
            "j/k move  ? keys  q quit",
        ],
        "two content rows: the key hint goes before the line the user is typing into"
    );
}

#[test]
fn truncation_is_visible_and_never_overflows() {
    assert_eq!(agentlemancer_ui::render::truncate("abc", 10), "abc");
    assert_eq!(
        agentlemancer_ui::render::truncate("abcdef", 4),
        "abc…",
        "exactly max_cells wide, and visibly cut"
    );
    assert_eq!(agentlemancer_ui::render::truncate("abcd", 1), "…");
    assert_eq!(agentlemancer_ui::render::truncate("abcd", 0), "");
}

#[test]
fn truncation_counts_display_cells_not_characters() {
    assert_eq!(
        agentlemancer_ui::render::truncate("日本語のタイトル", 5),
        "日本…",
        "two cells per character: counting chars would overflow the pane by a factor of two"
    );
}

/// The three-space gutter between two columns of the `?` overlay, which the readers below find a
/// column's start by.
const HELP_GUTTER: usize = 3;

/// The `?` overlay's body rows exactly where the renderer draws them — [`overlay_layout`] of the
/// frame's content area — so an overlay squeezed by the footer, or a tiny frame, is read in place.
///
/// [`overlay_layout`]: agentlemancer_ui::render::overlay_layout
fn help_body(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let lines = rendered(width, height, view, ui);
    let content = agentlemancer_ui::render::frame_at(view, ui, width, height).content;
    let (body, _keys_row) = agentlemancer_ui::render::overlay_layout(content);
    lines[usize::from(body.y)..usize::from(body.y + body.height)].to_vec()
}

/// Where each column of the help body starts, in characters: the first at 0, each next at the
/// first character that follows a gutter at least `DESIGN_WIDTH` past the previous start — a help
/// column is never narrower, and no description holds a run of three spaces.
fn help_column_starts(body: &[String]) -> Vec<usize> {
    let grids: Vec<Vec<char>> = body.iter().map(|line| line.chars().collect()).collect();
    let width = usize::from(agentlemancer_ui::render::DESIGN_WIDTH);
    let mut starts = vec![0];
    while let Some(next) = grids
        .iter()
        .filter_map(|chars| {
            let from = starts.last().copied().unwrap_or(0) + width;
            (from.max(HELP_GUTTER)..chars.len()).find(|at| {
                chars[*at] != ' ' && chars[at - HELP_GUTTER..*at].iter().all(|cell| *cell == ' ')
            })
        })
        .min()
    {
        starts.push(next);
    }
    starts
}

/// The help body cut into its columns, left to right, each line trimmed at its end.
fn help_columns(body: &[String]) -> Vec<Vec<String>> {
    let starts = help_column_starts(body);
    (0..starts.len())
        .map(|index| {
            let from = starts[index];
            let to = starts
                .get(index + 1)
                .map_or(usize::MAX, |next| next - HELP_GUTTER);
            body.iter()
                .map(|line| {
                    let chars: Vec<char> = line.chars().collect();
                    chars[from.min(chars.len())..to.min(chars.len())]
                        .iter()
                        .collect::<String>()
                        .trim_end()
                        .to_owned()
                })
                .collect()
        })
        .collect()
}

/// One key map entry as a help column draws it.
#[derive(Debug)]
struct DrawnHelp {
    keys: String,
    effect: String,
    /// The section heading drawn on the line directly above it, if any.
    heading: Option<String>,
    /// A blank line sits between it — or its heading, when it has one — and what is above it in
    /// its column, or the column's top.
    gap_before: bool,
    /// Its description starts on the key's own line.
    shares_line: bool,
}

/// Whether `line` is a key map section heading (`KeyHelp::section`) — the same in both
/// vocabularies, so read from the necromancer table.
fn is_help_heading(line: &str) -> bool {
    agentlemancer_ui::KEY_HELP
        .iter()
        .any(|entry| entry.section == Some(line))
}

/// One help column read back in order: a line equal to a section heading is that heading, not an
/// entry; any other line starting in the column's first cell opens an entry — its key up to the
/// first run of two spaces, the rest its description's first piece — and every indented line
/// after it continues that description. The `… n more` line is not an entry.
fn help_entries(column: &[String]) -> Vec<DrawnHelp> {
    let mut entries: Vec<DrawnHelp> = Vec::new();
    let mut blank = false;
    // A heading just read, and whether a blank line preceded it; dropped by a blank line after it.
    let mut heading: Option<(String, bool)> = None;
    for line in column {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank = true;
            heading = None;
            continue;
        }
        if trimmed.starts_with('…') {
            continue;
        }
        if is_help_heading(line) {
            heading = Some((line.clone(), blank));
            blank = false;
            continue;
        }
        if line.starts_with(' ') {
            if let Some(entry) = entries.last_mut() {
                if !entry.effect.is_empty() {
                    entry.effect.push(' ');
                }
                entry.effect.push_str(trimmed);
            }
        } else {
            let (keys, effect) = line.split_once("  ").unwrap_or((line.as_str(), ""));
            let (heading, gap_before) = match heading.take() {
                Some((name, gap)) => (Some(name), gap),
                None => (None, blank),
            };
            entries.push(DrawnHelp {
                keys: keys.to_owned(),
                effect: effect.trim().to_owned(),
                heading,
                gap_before,
                shares_line: !effect.trim().is_empty(),
            });
        }
        blank = false;
    }
    entries
}

/// The whole drawn key map as `(keys, description)`, read column by column.
fn help_table(body: &[String]) -> Vec<(String, String)> {
    help_columns(body)
        .iter()
        .flat_map(|column| help_entries(column))
        .map(|entry| (entry.keys, entry.effect))
        .collect()
}

/// Every `… n more` count the help body draws: its row, the character it starts at, and `n`.
fn help_more_counts(body: &[String]) -> Vec<(usize, usize, usize)> {
    body.iter()
        .enumerate()
        .filter_map(|(row, line)| {
            let byte = line.find("… ")?;
            let count = line[byte + "… ".len()..]
                .strip_suffix(" more")?
                .parse()
                .ok()?;
            Some((row, line[..byte].chars().count(), count))
        })
        .collect()
}

fn key_help_pairs(words: Words) -> Vec<(String, String)> {
    agentlemancer_ui::key_help(words)
        .iter()
        .map(|entry| (entry.keys.to_owned(), entry.effect.to_owned()))
        .collect()
}

/// The help's honesty at any area: what is drawn is `KEY_HELP`'s first entries, each whole, in
/// order; and when anything is hidden, exactly one `… n more` counts every hidden entry, on the
/// last column's last row — the last column of as many as fit at `width`, each at least
/// `DESIGN_WIDTH` wide.
fn assert_help_honest(width: u16, body: &[String], words: Words, context: &str) {
    if body.is_empty() {
        return;
    }
    let pairs = key_help_pairs(words);
    let table = help_table(body);
    assert_eq!(
        pairs.get(..table.len()),
        Some(table.as_slice()),
        "{context}: the drawn entries are the key map's first ones, whole and in order: {body:#?}"
    );
    let hidden = pairs.len() - table.len();
    let counts = help_more_counts(body);
    if hidden == 0 {
        assert!(
            counts.is_empty(),
            "{context}: nothing hidden, no count: {body:#?}"
        );
        return;
    }
    let design = usize::from(agentlemancer_ui::render::DESIGN_WIDTH);
    let most = ((usize::from(width) + HELP_GUTTER) / (design + HELP_GUTTER)).max(1);
    assert!(
        matches!(
            counts.as_slice(),
            [(row, at, count)] if *row + 1 == body.len() && *at >= (most - 1) * design && *count == hidden
        ),
        "{context}: one count of exactly the {hidden} hidden entries, on the last of {most} \
         columns' last row: {counts:?} {body:#?}"
    );
}

/// The sections (`KeyHelp::section`): each section's heading drawn exactly once, on the line
/// directly above its first entry, with a blank line before it except at a column's top; no other
/// entry has a heading or a blank line above it.
fn assert_section_headings(body: &[String], words: Words) {
    let help = agentlemancer_ui::key_help(words);
    let mut index = 0;
    for column in help_columns(body) {
        for (at, entry) in help_entries(&column).iter().enumerate() {
            let section = help.get(index).and_then(|meta| meta.section);
            assert_eq!(
                entry.heading.as_deref(),
                section,
                "{:?}: its section's heading directly above a section's first entry, and no \
                 heading above any other: {body:#?}",
                entry.keys
            );
            assert_eq!(
                entry.gap_before,
                section.is_some() && at > 0,
                "{:?}: a blank line before exactly a section's heading, never at a column's top: \
                 {body:#?}",
                entry.keys
            );
            index += 1;
        }
    }
    for heading in help.iter().filter_map(|meta| meta.section) {
        let drawn = help_columns(body)
            .iter()
            .flatten()
            .filter(|line| line.as_str() == heading)
            .count();
        assert_eq!(drawn, 1, "{heading:?} is drawn exactly once: {body:#?}");
    }
}

const BOTH_VOCABULARIES: [Words; 2] = [Words::Necromancer, Words::Plain];

fn open_help(scene: &Scene, words: Words) -> UiState {
    let mut ui = UiState::new();
    ui.set_mode(match words {
        agentlemancer_core::lexicon::Words::Plain => agentlemancer_ui::ThemeMode::Plain,
        agentlemancer_core::lexicon::Words::Necromancer => agentlemancer_ui::ThemeMode::Immersive,
    });
    // Opened the only way a user can: the `?` key. No test reaches past the seam to set it.
    let opened = handle_key(
        KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );
    assert_eq!(opened, KeyOutcome::Handled);
    ui
}

/// The help opened under a two-line footer — a running Spell's row below the ordinary one — so
/// the overlay is squeezed by the footer.
fn open_help_under_a_tall_footer(scene: &Scene, words: Words) -> UiState {
    let mut ui = open_help(scene, words);
    ui.set_spell_footer(SpellFooter::Running(SpellName::from_file_name(
        "background".as_ref(),
        words,
    )));
    ui
}

#[test]
fn the_key_map_overlay_renders_key_help_verbatim() {
    // The `?` overlay is a rendering of `KEY_HELP` and nothing else — the same constant
    // `agentlemancer_ui::input`'s doc table is written from, so what the user reads here and what the
    // module claims cannot drift apart (ADR-0004).
    //
    // At height 9 the body has room for only 4 lines (chrome takes the rest): the first two
    // entries — `j / k` on one line, `space` wrapped over two — then the last line is a
    // `… n more` count rather than silently showing 2 of the keys with no sign anything was
    // hidden — the same affordance `draw_list` uses for a Card list too long for its viewport.
    // EDITED (Arc 18 slice 4): `space`'s row now names all three folds, so at 40
    // columns its description wraps onto a second line; the frame is one line taller (was 8)
    // to hold it, and the claim — verbatim entries, then an honest count — is unchanged.
    // EDITED (key map sections): the first entry now carries its `NAVIGATE` heading line, so
    // the frame is one line taller again (was 9) to hold heading, `j / k` and `space`; the claim
    // is unchanged.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let body = help_body(40, 10, &scene.view(), &ui);

        assert_eq!(
            help_table(&body),
            key_help_pairs(words)[..2].to_vec(),
            "{body:?}"
        );
        assert_eq!(
            body.last(),
            Some(&format!("  … {} more", key_help_pairs(words).len() - 2)),
            "an honest count of what did not fit: {body:?}"
        );
    }
}

#[test]
fn a_help_overlay_tall_enough_for_every_entry_shows_no_more_indicator() {
    // The other half of FIX8: the indicator must appear only when something is actually hidden,
    // never as a permanent fixture of the overlay.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let body = help_body(60, 80, &scene.view(), &ui);

        assert!(help_more_counts(&body).is_empty(), "{body:?}");
        assert_eq!(help_table(&body), key_help_pairs(words), "{body:?}");
        assert_section_headings(&body, words);
    }
}

#[test]
fn every_key_map_line_fits_the_minimum_width_without_truncation() {
    // A truncated key hint teaches the wrong key. A key too wide for the key column takes a line
    // of its own, so all that must hold at 30 cells is the key itself.
    for entry in agentlemancer_ui::KEY_HELP {
        assert!(
            entry.keys.chars().count() <= 24,
            "{:?} is too wide to read whole at the minimum width",
            entry.keys
        );
        assert_eq!(
            agentlemancer_ui::render::truncate(entry.keys, 30),
            entry.keys,
            "{:?} would be truncated at the minimum width",
            entry.keys
        );
    }
}

#[test]
fn the_key_map_overlay_is_readable_at_the_sidebars_real_width() {
    // Two regressions this layout answers at the sidebar's real 40-cell width (DESIGN_WIDTH): a
    // single aligned line per entry once left the key column so wide that almost every
    // description truncated to three letters, and the two-lines-per-entry layout that replaced it
    // read as a page of line breaks (seen live, 2026-10-16). Now one table: every key and every
    // description whole, descriptions wrapping under themselves, all starting in one column.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let entries = key_help_pairs(words).len();

        // The height is an **input meaning "tall enough"**, not a budget — derived from the key
        // map itself so that adding an entry cannot make this pin quietly stop testing what it
        // claims. At most three lines per entry, a heading and a blank per section, and the
        // overlay's chrome. EDITED (key map sections): the headings replaced the three group
        // blanks, so the allowance counts the sections; the claim is unchanged.
        let sections = agentlemancer_ui::key_help(words)
            .iter()
            .filter(|entry| entry.section.is_some())
            .count();
        let tall_enough =
            u16::try_from(entries * 3 + sections * 2 + 5).unwrap_or_else(|_| panic!("a height"));
        let body = help_body(
            agentlemancer_ui::render::DESIGN_WIDTH,
            tall_enough,
            &scene.view(),
            &ui,
        );

        assert!(
            !body.iter().any(|line| line.contains('…')),
            "nothing is cut or hidden at 40 cells: {body:?}"
        );
        assert_eq!(help_table(&body), key_help_pairs(words), "{body:?}");
        assert_section_headings(&body, words);
        let columns: BTreeSet<usize> = body
            .iter()
            .filter_map(|line| {
                let text = line.trim_start();
                let indent = line.len() - text.len();
                if indent > 0 {
                    return (!text.is_empty()).then_some(indent);
                }
                let (keys, rest) = line.split_once("  ")?;
                Some(keys.len() + 2 + (rest.len() - rest.trim_start().len()))
            })
            .collect();
        assert_eq!(
            columns.len(),
            1,
            "every description starts in the same column: {columns:?} {body:?}"
        );
        let drawn = body.iter().filter(|line| !line.is_empty()).count();
        assert!(
            drawn < entries * 2,
            "keys share their line with their description — fewer lines than a key line plus a \
             description line each: {drawn} lines for {entries} entries: {body:?}"
        );
    }
}

#[test]
fn the_key_map_scrolls_by_whole_entries_to_its_last_key_and_back() {
    // At the sidebar's real width the sectioned map overflows 30 rows. It scrolls exactly as the
    // notices page does (`j`/`k`, `overlay_scroll`), by whole entries: every page is a contiguous
    // run of the key map's entries, `j` to the end reaches `q` under `MORE`, `k` back to the top
    // shows `NAVIGATE` again, and the `… n more` count stays honest for what is below.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let mut ui = open_help(&scene, words);
        ui.set_frame_size(40, 30);
        let pairs = key_help_pairs(words);
        let page_is_a_whole_run = |body: &[String], scroll: usize| {
            let table = help_table(body);
            assert!(!table.is_empty(), "a page shows entries: {body:#?}");
            assert_eq!(
                pairs.get(scroll..scroll + table.len()),
                Some(table.as_slice()),
                "scrolled {scroll}: a contiguous run of whole entries: {body:#?}"
            );
            let below = pairs.len() - scroll - table.len();
            let counts: Vec<usize> = help_more_counts(body)
                .into_iter()
                .map(|(_, _, count)| count)
                .collect();
            let expected: Vec<usize> = if below == 0 { Vec::new() } else { vec![below] };
            assert_eq!(
                counts, expected,
                "an honest count of what is below: {body:#?}"
            );
        };
        let top = help_body(40, 30, &scene.view(), &ui);
        assert_eq!(
            top.first().map(String::as_str),
            Some("NAVIGATE"),
            "{top:#?}"
        );
        page_is_a_whole_run(&top, 0);
        let mut moved = 0;
        while handle_key(
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            &mut ui,
            &scene.view(),
        ) == KeyOutcome::Handled
        {
            moved += 1;
            let body = help_body(40, 30, &scene.view(), &ui);
            page_is_a_whole_run(&body, usize::from(ui.overlay_scroll()));
            assert!(moved <= pairs.len(), "j stops at the end");
        }
        assert!(moved > 0, "j scrolls the key map");
        let bottom = help_body(40, 30, &scene.view(), &ui);
        assert_eq!(
            help_table(&bottom).last(),
            pairs.last(),
            "the last entry is reachable: {bottom:#?}"
        );
        assert!(bottom.iter().any(|line| line == "MORE"), "{bottom:#?}");
        while handle_key(
            KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            &mut ui,
            &scene.view(),
        ) == KeyOutcome::Handled
        {}
        assert_eq!(ui.overlay_scroll(), 0, "k returns to the top");
        let back = help_body(40, 30, &scene.view(), &ui);
        assert_eq!(
            back.first().map(String::as_str),
            Some("NAVIGATE"),
            "{back:#?}"
        );
        page_is_a_whole_run(&back, 0);
    }
}

#[test]
fn a_wide_key_map_flows_into_columns_and_shows_every_key() {
    // The cockpit's help (seen live, 2026-10-16): at 160 columns the two-lines-per-entry list
    // hid 13 keys behind `… 13 more` with most of the screen empty. A 100 × 36 overlay cannot
    // hold the table in one column, so it takes two, each at least DESIGN_WIDTH wide — read
    // left column then right, every entry, whole, in the key map's order, each section under its
    // heading. EDITED (key map sections; Arc 22 slice 3): the section headings and the `0-9` entry
    // add lines, so the frame is taller (was 30, then 36) to hold the whole table in two columns;
    // the claim is unchanged.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let body = help_body(100, 40, &scene.view(), &ui);

        assert_eq!(help_columns(&body).len(), 2, "{body:#?}");
        assert!(help_more_counts(&body).is_empty(), "{body:#?}");
        assert_eq!(help_table(&body), key_help_pairs(words), "{body:#?}");
        assert_section_headings(&body, words);
    }
}

#[test]
fn a_tall_wide_key_map_is_one_column_with_every_key_beside_its_description() {
    // As few columns as show every entry, and the key column that makes the table shortest: a
    // 160 × 100 overlay holds the whole map in one column, and at that width the key column can be
    // as wide as the widest key, so no key needs a line of its own — a narrower key column would
    // push the widest quarter of the keys onto lines of their own and lengthen the table.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let body = help_body(160, 100, &scene.view(), &ui);

        let columns = help_columns(&body);
        assert_eq!(columns.len(), 1, "{body:#?}");
        assert_eq!(help_table(&body), key_help_pairs(words), "{body:#?}");
        let alone: Vec<String> = help_entries(&columns[0])
            .into_iter()
            .filter(|entry| !entry.shares_line)
            .map(|entry| entry.keys)
            .collect();
        assert!(
            alone.is_empty(),
            "keys on a line of their own: {alone:?} {body:#?}"
        );
    }
}

#[test]
fn a_help_too_long_for_its_columns_counts_every_hidden_entry() {
    // 83 cells hold two columns of 40. From a body too short for anything to the first height
    // that holds the whole map, with and without a footer squeezing the overlay: what is drawn is
    // always the map's first entries whole and in order, and the one `… n more` on the second
    // column's last row counts every entry not drawn — in both columns, not just the last.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        for squeezed in [false, true] {
            let ui = if squeezed {
                open_help_under_a_tall_footer(&scene, words)
            } else {
                open_help(&scene, words)
            };
            if squeezed {
                assert_eq!(
                    agentlemancer_ui::render::footer_lines(&scene.view(), &ui, 83).len(),
                    2,
                    "the premise: a two-line footer"
                );
            }
            let mut two_columns_overflowed = false;
            let mut exact_fit = None;
            let mut hid_before = false;
            for height in 2..=60 {
                let body = help_body(83, height, &scene.view(), &ui);
                let context = format!("83×{height}, squeezed: {squeezed}, {words:?}");
                assert_help_honest(83, &body, words, &context);
                let hidden = help_table(&body).len() < key_help_pairs(words).len();
                if hidden && help_columns(&body).len() == 2 {
                    two_columns_overflowed = true;
                }
                if hid_before && !hidden && exact_fit.is_none() {
                    exact_fit = Some(height);
                }
                hid_before = hidden;
            }
            assert!(
                two_columns_overflowed,
                "the sweep reached two full columns that still overflow ({words:?}, {squeezed})"
            );
            assert!(
                exact_fit.is_some(),
                "the sweep reached the first height that holds every entry ({words:?}, {squeezed})"
            );
        }
    }
}

#[test]
fn the_help_overlay_is_honest_at_every_small_and_odd_area() {
    // Tiny and odd areas — widths below 3, the minimum width, either side of one and two
    // columns, heights down to 0, with and without a footer squeezing the overlay: no panic, and
    // from the minimum width up the same honesty as everywhere else.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        for squeezed in [false, true] {
            let ui = if squeezed {
                open_help_under_a_tall_footer(&scene, words)
            } else {
                open_help(&scene, words)
            };
            for width in [0, 1, 2, 3, 7, 29, 30, 31, 39, 40, 41, 42, 43, 79, 85, 86] {
                for height in 0..=14 {
                    let body = help_body(width, height, &scene.view(), &ui);
                    if width >= agentlemancer_ui::render::MIN_WIDTH {
                        let context = format!("{width}×{height}, squeezed: {squeezed}, {words:?}");
                        assert_help_honest(width, &body, words, &context);
                    }
                }
            }
        }
    }
}

#[test]
fn the_help_overlay_draws_at_the_widest_terminal() {
    // The widest area a terminal can report: the column arithmetic must not overflow `u16`, and
    // the map flows into enough columns to show every entry.
    let scene = Scene::new(Vec::new(), &[], &[]);
    for words in BOTH_VOCABULARIES {
        let ui = open_help(&scene, words);
        let body = help_body(u16::MAX, 8, &scene.view(), &ui);

        assert_eq!(help_table(&body), key_help_pairs(words), "{words:?}");
        assert!(help_more_counts(&body).is_empty(), "{words:?}");
    }
}

// ---- the Shadowrealm badge and the refusal shake (ADR-0005) -----------------------------------

#[test]
fn a_parked_card_is_badged_shadowrealm_and_keeps_its_own_state_label() {
    // REWRITTEN (Arc 17, Q5): a Waiting Card is an attention row in NEEDS YOU.
    // EDITED (Arc 18 slice 3, `ADR-0037` C1): it is listed under its project again too, as its
    // agent row, wearing the same badge glyph in the same column; one line taller (7 and 8). The
    // badge is its glyph (`☾`) at the right end of the title column; selected in S the attention
    // row grows its second line, which keeps
    // the state's own word (`Waiting`, nothing finer being recorded) and spells the badge out.
    //
    // CONTEXT.md "Shadowrealm": a badge, never a state. A Waiting Session that has been banished
    // is still Waiting — the badge says only where its pane hangs.
    let scene = Scene::new(
        vec![Card {
            shadowrealm: true,
            ..card(
                claude("s-parked"),
                CardState::Waiting,
                "answer the prompt",
                PROJ,
            )
        }],
        &[(PROJ, "proj")],
        &[],
    );
    let rule = "─".repeat(40);
    // EDITED (Arc 18 slice 4, R3, R4): the header's arrow at column 0, the agent row's
    // glyph at 5; the badge glyph and the age keep their distance from the right edge.

    assert_eq!(
        rendered(40, 8, &scene.view(), &UiState::new()),
        vec![
            "◆1 ✓0",
            "NEEDS YOU 1",
            " ◆ answer the prompt             ☾     ?",
            "",
            rule.as_str(),
            "▾ proj❯                               ◆1",
            "     ◆ answer the prompt         ☾     ?",
            "j/k move  ? keys  q quit",
        ],
        "unselected: one line, the Waiting glyph and the Shadowrealm glyph on it"
    );

    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-parked"), Section::NeedsYou));
    assert_eq!(
        rendered(40, 9, &scene.view(), &ui),
        vec![
            "◆1 ✓0",
            "NEEDS YOU 1",
            " ◆ answer the prompt             ☾     ?",
            second_line_in(
                40,
                &format!(
                    "cc · Waiting · {}",
                    agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Shadowrealm, ui.words())
                )
            )
            .as_str(),
            "",
            rule.as_str(),
            "▾ proj❯                               ◆1",
            "     ◆ answer the prompt         ☾     ?",
            "j/k move  ? keys  q quit",
        ],
        "selected: the second line still reads Waiting, and spells the badge out after it"
    );
}

#[test]
fn a_parked_worktree_card_keeps_its_shadowrealm_glyph_while_its_title_gives_way() {
    // REWRITTEN (arc 15): this Card carries both a Shadowrealm badge and a worktree
    // badge, but the worktree badge never competes for room — the Card sits under its observed
    // `ψ proj-fix` worktree row, which carries the name — so the Shadowrealm badge is the only
    // badge it shows.
    //
    // REWRITTEN (Arc 17, Q5, R5): an Idle Card is a one-line quiet row with no
    // second line, so the badge is its glyph (`☾`) at the right end of the title column, the
    // badge slot taken out of the title's room. As the pane narrows the title gives way,
    // visibly, and the glyph stays.
    let scene = Scene::new(
        vec![Card {
            shadowrealm: true,
            detached: false,
            contested: None,
            worktree: Some(WorktreeBadge::from_untrusted("proj-fix", "fix")),
            ..card(
                opencode("s-dead"),
                CardState::Idle,
                "docs pass",
                "/w/proj-fix",
            )
        }],
        &[("/w/proj-fix", "proj")],
        &[],
    )
    .with_chambers(
        "/w/proj-fix",
        vec![chamber("/w/proj-fix", false, &[opencode("s-dead")])],
    );
    let ui = UiState::new();

    // EDITED (Arc 18 slice 4, R4): the agent row's glyph at column 5, its title at 7, so
    // the narrow frame is one cell wider (was 18) for the same cut title.
    let wide = rendered(48, 4, &scene.view(), &ui);
    assert_eq!(wide[2], "     ● docs pass                         ☾     ?");

    let narrow = rendered(19, 6, &scene.view(), &ui);
    assert_eq!(
        narrow[2], "     ● doc… ☾     ?",
        "the title is cut with the mark; the Shadowrealm glyph and the age stay whole"
    );
}

// ---- StateReason (ADR-0006) --------------------------------------------------------------------

#[test]
fn two_cards_with_the_same_state_render_different_reasons() {
    // REWRITTEN (Arc 17, Q1): an Unknown Card is a quiet row, which shows no
    // reason at all; the reason lives on attention rows — in M's reason column on the row's own
    // line. Two Waiting Cards resting on different recorded reasons read differently there.
    //
    // The invariant this wave adds: `reason` is read straight off the Card `reconcile` produced,
    // never re-derived from `state` inside the renderer — two Cards sharing a state can read
    // completely differently, and each one's own `theme::reason_label` is what is on screen, not
    // something render.rs guessed from the state alone.
    let scene = Scene::new(
        vec![
            Card {
                reason: StateReason::AttentionUncorroborated,
                ..card(claude("s-a"), CardState::Waiting, "a", PROJ)
            },
            Card {
                reason: StateReason::SourcesDisagree,
                ..card(claude("s-b"), CardState::Waiting, "b", PROJ)
            },
        ],
        &[(PROJ, "proj")],
        &[],
    );

    let lines = rendered(100, 7, &scene.view(), &UiState::new());
    let row = |title: &str| -> String {
        match lines
            .iter()
            .find(|line| line.starts_with(&format!(" ◆ {title} ")))
        {
            Some(line) => line.clone(),
            None => panic!("no attention row titled {title}: {lines:?}"),
        }
    };
    assert!(row("a").contains(" attention unconfirmed "), "{lines:?}");
    assert!(row("b").contains(" sources disagree "), "{lines:?}");
}

#[test]
fn a_cut_reason_is_cut_visibly_and_never_lost() {
    // REWRITTEN (Arc 17) from
    // `the_reason_survives_the_program_dropping_but_gives_way_before_the_label`: a Dead Card is
    // a quiet row and shows no reason, and the second line's old tiers (program dropped before
    // the reason, the state label last) are replaced by the ruled order `ψ short · cc · reason`,
    // the reason gives way before the state glyph and the age on line 1, and visibly, ending in
    // the mark. EDITED (Arc 18 slice 1, R1): M's reason column is a fixed 24 cells, wider
    // than every reason word, so M no longer cuts one; it is asserted whole there instead.
    // EDITED (2026-10-21): the selected row grows in M too, its second line S's.
    let scene = Scene::new(
        vec![Card {
            reason: StateReason::AttentionUncorroborated,
            ..card(opencode("s-ask"), CardState::Waiting, "docs pass", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(PROJ, vec![chamber(PROJ, true, &[opencode("s-ask")])]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(opencode("s-ask"), Section::NeedsYou));

    let wide = rendered(44, 8, &scene.view(), &ui);
    assert_eq!(
        wide[3],
        second_line_in(44, "⌂ main · oc · attention unconfirmed"),
        "44 cells: the worktree, the program and the reason all fit whole: {wide:?}"
    );
    let narrow = rendered(agentlemancer_ui::render::MIN_WIDTH, 8, &scene.view(), &ui);
    assert_eq!(
        (narrow[2].as_str(), narrow[3].as_str()),
        (
            " ◆ docs pass                 ?",
            second_line_in(
                agentlemancer_ui::render::MIN_WIDTH,
                "⌂ main · oc · attention unconfirmed"
            )
            .as_str()
        ),
        "MIN_WIDTH: the reason is cut, ending in the mark; the glyph and the age stand"
    );
    // M (Arc 18, R1): the reason column is a fixed 24 cells, which holds the longest
    // reason word (`attention unconfirmed`, 21) whole, so at 80 nothing is cut; the selected row
    // still grows, with S's second line (2026-10-21).
    let medium = rendered(80, 8, &scene.view(), &ui);
    assert!(
        medium[2].contains(" attention unconfirmed "),
        "M at 80: the reason column holds the reason whole: {medium:?}"
    );
    assert_eq!(
        medium[3].trim_end(),
        second_line_in(80, "⌂ main · oc · attention unconfirmed"),
        "and the selected row's second line is S's: {medium:?}"
    );
}

#[test]
fn detached_wears_its_glyph_on_line_one_and_its_word_on_line_two_cut_never_dropped() {
    // REWRITTEN (Arc 17, Q5): an Idle Card is a quiet row with no second line,
    // so the badge's word is pinned on a Busy Card — `detached` is alive with no terminal — whose
    // attention row, selected in S, spells its badges after `ψ short · cc · reason`; line 1
    // wears the badge's glyph (`∅`).
    //
    // `card_badges`'s fixed order still puts `detached` ahead of a worktree badge for any caller
    // that draws both, but the sidebar is not one: the worktree's name is carried by the place
    // `⌂ main`, so `detached` alone is the badge at every width below (ADR-0006's Rule Dt).
    let scene = Scene::new(
        vec![Card {
            detached: true,
            contested: None,
            worktree: Some(WorktreeBadge::from_untrusted("wt", "fix")),
            ..card(opencode("s-bg"), CardState::Busy, "background run", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(PROJ, vec![chamber(PROJ, true, &[opencode("s-bg")])]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(opencode("s-bg"), Section::Working));

    let wide = rendered(38, 7, &scene.view(), &ui);
    assert_eq!(
        (wide[1].as_str(), wide[2].as_str()),
        (
            " ◐ background run              ∅     ?",
            second_line_in(38, "⌂ main · oc · Busy · detached").as_str()
        ),
        "38 cells: the glyph on line 1, the word whole on line 2"
    );
    assert_eq!(
        rendered(28, 7, &scene.view(), &ui)[2],
        second_line_in(28, "⌂ main · oc · Busy · detached"),
        "28 cells: the word is visibly cut, never silently dropped"
    );
}

// ---- the Contested badge (CONTEXT.md "Contested") ----------------------------------------------

#[test]
fn contested_wears_its_glyph_on_line_one_and_names_its_panes_on_line_two_cut_never_dropped() {
    // REWRITTEN (Arc 17, Q5): an Idle Card is a quiet row with no second line,
    // so the badge's word is pinned on a Busy Card's attention row, selected in S; line 1 wears
    // the badge's glyph (`!`, in the alarm colour).
    //
    // `card_badges`' fixed order: `contested` leads even the Shadowrealm and Detached badges,
    // because it is the only fact of the four that blocks three actions at once (Jump, Call, *and*
    // Slay — `RefusalReason::Contested`) rather than two, and it names exactly the panes a user
    // must go to. The panes are sorted ascending on the Card itself (`agentlemancer-core`'s own
    // contract), so `3, 7` is what a real tick would hand this function. The worktree's name is
    // the place `⌂ main`, never a badge, so `contested` is the only badge on the line.
    let scene = Scene::new(
        vec![Card {
            contested: Some(Contested {
                first: PaneId::new(3),
                second: PaneId::new(7),
                rest: Vec::new(),
            }),
            worktree: Some(WorktreeBadge::from_untrusted("wt", "fix")),
            ..card(opencode("s-contested"), CardState::Busy, "docs pass", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(PROJ, vec![chamber(PROJ, true, &[opencode("s-contested")])]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(
        opencode("s-contested"),
        Section::Working,
    ));

    let wide = rendered(48, 7, &scene.view(), &ui);
    assert_eq!(
        (wide[1].as_str(), wide[2].as_str()),
        (
            " ◐ docs pass                             !     ?",
            second_line_in(48, "⌂ main · oc · Busy · contested: 3, 7").as_str()
        ),
        "48 cells: contested shows whole, its panes named"
    );
    let min = rendered(agentlemancer_ui::render::MIN_WIDTH, 7, &scene.view(), &ui)[2].clone();
    assert!(
        min.starts_with("   ⌂ main · oc · Busy") && min.ends_with("· … I"),
        "MIN_WIDTH: the badge's word has no room beside the `… I` indicator, which says there is \
         more in `I` rather than hiding it: {min:?}"
    );
}

#[test]
fn a_card_badged_both_detached_and_contested_renders_both_rather_than_hiding_one() {
    // REWRITTEN (Arc 17, Q5): pinned on a Busy Card's attention row, selected
    // in S — both glyphs on line 1 in `card_badges`' order (`!∅`), both words on line 2.
    //
    // `detached` (tty-less) and `contested` (two panes) are mutually exclusive by construction —
    // but `card_badges` does not lean on that. A Card `reconcile` badged with both at once is a
    // `reconcile` bug, and this function's honest answer to a bug is to show what was actually
    // set, in its fixed order, rather than silently picking one.
    let scene = Scene::new(
        vec![Card {
            detached: true,
            contested: Some(Contested {
                first: PaneId::new(3),
                second: PaneId::new(7),
                rest: Vec::new(),
            }),
            ..card(opencode("s-both"), CardState::Busy, "docs pass", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    );
    let mut ui = UiState::new();
    ui.select(Selection::Attention(opencode("s-both"), Section::Working));

    let wide = rendered(48, 7, &scene.view(), &ui);
    assert_eq!(
        (wide[1].as_str(), wide[2].as_str()),
        (
            " ◐ docs pass                            !∅     ?",
            second_line_in(48, "oc · Busy · contested: 3, 7 · detached").as_str()
        ),
        "both badges shown whole, contested first — never one silently hiding the other"
    );
    assert_eq!(
        rendered(40, 7, &scene.view(), &ui)[2],
        second_line_in(40, "oc · Busy · contested: 3, 7 · detached"),
        "at 40 cells the second badge is visibly cut rather than dropped — still never silently \
         hidden"
    );
}

#[test]
fn a_worktree_named_like_the_contested_badge_still_draws_as_an_ordinary_worktree_badge() {
    // REWRITTEN (Arc 17, R5): the Idle Cards are one-line quiet rows, so the second
    // worktree row is the fourth line (index 3), not the sixth. EDITED (Arc 18 slice 3): an
    // open worktree row draws no agent glyph.
    //
    // A live-measured spoof (H3): `is_contested_badge` used to recover
    // the Contested badge's identity by `str::starts_with` on the *rendered* text, so a Card
    // whose worktree happened to be named `contested-fix` fired the sidebar's only alarm colour
    // (`role.alert`) on a Card with exactly one body — asserting that two processes were running
    // one Session when nothing of the sort was true. `card_badges` now tags every badge with its
    // own `Badge` identity, and `is_contested_badge` matches that tag, never the text.
    //
    // REWRITTEN (arc 15): the worktree's name is drawn by its observed worktree row
    // (`ψ contested-fix`), never on the Card's second line. This pins the spoof's tombstone in
    // that new home: the row named `contested-fix` draws in exactly the colours an ordinary
    // worktree row (`ψ docs-fix`) draws in, and never in the Contested alarm colour.
    let scene = Scene::new(
        vec![
            Card {
                worktree: Some(WorktreeBadge::from_untrusted("contested-fix", "m")),
                ..card(opencode("s-spoof"), CardState::Idle, "docs pass", PROJ)
            },
            Card {
                worktree: Some(WorktreeBadge::from_untrusted("docs-fix", "m")),
                ..card(opencode("s-plain"), CardState::Idle, "docs pass", PROJ)
            },
        ],
        &[(PROJ, "proj")],
        &[],
    )
    .with_chambers(
        PROJ,
        vec![
            chamber("/w/contested-fix", false, &[opencode("s-spoof")]),
            chamber("/w/docs-fix", false, &[opencode("s-plain")]),
        ],
    );
    let ui = UiState::new();
    let view = scene.view();

    // EDITED (Arc 18 slice 4, R3): each worktree row opens with its fold arrow at
    // column 1 (it holds an agent row) where the `> ` prefix's blanks were; the name still
    // starts at column 5.
    let lines = rendered(40, 9, &view, &ui);
    assert_eq!(
        (lines[1].as_str(), lines[3].as_str()),
        (
            " ▾ ψ contested-fix           □□□ …",
            " ▾ ψ docs-fix                □□□ …"
        ),
        "each worktree row draws its name whole, the first starting with the word `contested`"
    );

    let mut terminal = match Terminal::new(TestBackend::new(40, 9)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, &view, &ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    let theme = agentlemancer_ui::theme::load::built_in();
    let alert = theme.color(theme.alert_alias());
    let colours = |y: u16| -> Vec<Color> {
        (0..40)
            .map(|x| match buffer.cell((x, y)) {
                Some(cell) => cell.fg,
                None => panic!("no cell at ({x}, {y})"),
            })
            .collect()
    };
    let spoof = colours(1);
    let ordinary = colours(3);

    assert!(
        !spoof.contains(&alert),
        "`contested-fix` must not fire the Contested alarm colour: {spoof:?}"
    );
    // Both names start five cells in (the armed slot, the arrow, a blank, the glyph, a blank);
    // compare the cells the shorter name spans, and the cells, `✎` and the agent glyph (slice
    // 5's columns, which replaced the right-aligned where-badge at the same columns).
    assert_eq!(
        (&spoof[..13], &spoof[29..]),
        (&ordinary[..13], &ordinary[29..]),
        "the row named `contested-fix` draws in exactly the colours an ordinary worktree row does"
    );
}

#[test]
fn a_refused_card_shakes_by_one_column_and_comes_back() {
    // REWRITTEN (Arc 17, R5): the Dead Card is a one-line quiet row under the project,
    // and every row is one line — so the shake moves exactly one line per row, and either kind
    // of row shakes the same way. EDITED (Arc 18 slice 3, `ADR-0037` C1): the Busy Card has its
    // agent row under the project too, and a refused Card shakes on both its rows — the shake is
    // the Card's, like its arming — so the frame is one line taller (7).
    //
    // The bounded nudge: frame 0 pushes the row one column right, frame 1 puts it back, and so
    // on for SHAKE_FRAMES. Only the refused Card moves — nothing else on the frame does, which is
    // what makes the effect readable as "that one, that did nothing".
    let scene = Scene::new(
        vec![
            card(claude("s-live"), CardState::Busy, "refactor", PROJ),
            card(opencode("s-dead"), CardState::Dead, "docs pass", PROJ),
        ],
        &[(PROJ, "proj")],
        &[],
    );
    // EDITED (Arc 18 slice 4, R4): an agent row's glyph at column 5, its title at 7.
    let still_attention = " ◐ refactor                            ?";
    let still_quiet = "     ○ docs pass                       ?";
    let still_agent = "     ◐ refactor                        ?";
    let mut ui = UiState::new();
    ui.start_shake(opencode("s-dead"));

    // Lines: WORKING (0), its attention row (1), the gap (2), the divider (3), the header (4), the
    // Busy Card's agent row (5), the quiet row (6).
    let pushed = rendered(40, 8, &scene.view(), &ui);
    assert_eq!(
        (pushed[1].as_str(), pushed[5].as_str(), pushed[6].as_str()),
        (
            still_attention,
            still_agent,
            "      ○ docs pass                      ?"
        ),
        "the refused quiet row moves one column; the other Card's rows do not"
    );
    ui.advance_shake(1);
    assert_eq!(rendered(40, 8, &scene.view(), &ui)[6], still_quiet);

    ui.start_shake(claude("s-live"));
    let pushed = rendered(40, 8, &scene.view(), &ui);
    assert_eq!(
        (pushed[1].as_str(), pushed[5].as_str(), pushed[6].as_str()),
        (
            "  ◐ refactor                           ?",
            "      ◐ refactor                       ?",
            still_quiet
        ),
        "the refused Card's attention row and agent row move one column; the quiet row does not"
    );
    ui.advance_shake(1);
    let back = rendered(40, 8, &scene.view(), &ui);
    assert_eq!(
        (back[1].as_str(), back[5].as_str()),
        (still_attention, still_agent)
    );
}

#[test]
fn a_shake_never_pushes_a_title_past_the_panes_right_edge() {
    // The nudge eats one column of the Card's own budget rather than overflowing: at any width,
    // every line still fits.
    let scene = Scene::new(
        vec![card(
            claude("s-long"),
            CardState::Idle,
            "a title long enough to reach the very edge of the pane",
            PROJ,
        )],
        &[(PROJ, "proj")],
        &[],
    );
    let mut ui = UiState::new();
    ui.start_shake(claude("s-long"));

    for width in [30_u16, 40, 12] {
        let lines = rendered(width, 6, &scene.view(), &ui);
        for line in &lines {
            assert!(
                line.chars().count() <= usize::from(width),
                "{line:?} overflows {width} cells"
            );
        }
    }
}

// ---- the Portal picker overlay (ADR-0005) -------------------------------------------------

/// A scene whose view also carries this tick's panes and their occupants — the picker's only
/// input, and the four shapes it has to render honestly:
///
/// - pane 3: a folder, and a process on its tty attributed to Claude Code — no matching Card.
/// - pane 7: the **same folder** as pane 3, a different tab, and a *tracked Card's own title* —
///   proving two panes in one folder are told apart by more than a meaningless id.
/// - pane 5: a folder, but no attribution and no matching Card at all — the bare-shell case.
/// - pane 9: no folder and no attribution — the fully-unknown case.
fn picker_scene() -> (Scene, Vec<PaneObservation>, Vec<PaneOccupant>) {
    let scene = Scene::new(
        vec![card(claude("s-live"), CardState::Busy, "refactor", PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    let panes = vec![
        PaneObservation {
            is_active: false,
            pane: PaneId::new(3),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(PROJ)),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
        PaneObservation {
            is_active: false,
            pane: PaneId::new(7),
            tab: TabId::new(2),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(PROJ)),
            tty: Some(TtyName::new("ttys007".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
        PaneObservation {
            is_active: false,
            pane: PaneId::new(5),
            tab: TabId::new(3),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(SCRATCH)),
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
        PaneObservation {
            is_active: false,
            pane: PaneId::new(9),
            tab: TabId::new(4),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
    ];
    let occupants = vec![
        PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(3),
            harness: Some(HarnessKind::ClaudeCode),
            card_title: None,
            command: None,
        },
        PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(7),
            harness: None,
            card_title: Some("refactor".to_owned()),
            command: None,
        },
        // Deliberately nothing for panes 5 and 9: an honest absence, not a placeholder entry.
    ];
    (scene, panes, occupants)
}

/// The picker view over [`picker_scene`]'s fixture, tall enough to show all four candidates plus
/// the hint line without any of them being cut off — see the module-level layout arithmetic this
/// number is pinned to in `the_portal_picker_lists_this_ticks_panes_and_records_every_absence_honestly`.
const PICKER_HEIGHT: u16 = 14;

#[test]
fn the_portal_picker_lists_this_ticks_panes_and_records_every_absence_honestly() {
    let (scene, panes, occupants) = picker_scene();
    let view = UiView {
        panes: &panes,
        occupants: &occupants,
        ..scene.view()
    };
    let mut ui = UiState::new();
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(44, PICKER_HEIGHT, &view, &ui);

    assert_eq!(
        lines,
        vec![
            agentlemancer_core::lexicon::Phrase::PortalPickerTitle.display(ui.words()),
            "",
            "> t1 · proj · cc",
            "  /w/proj",
            "  t2 · proj · refactor",
            "  /w/proj",
            "  t3 · scratch",
            "  /w/scratch",
            "  t4 · folder unknown",
            "",
            "prefer a WezTerm key for `gentle portal`",
            "",
            "j/k pick   enter use   esc cancel",
            "j/k move  ? keys  q quit",
        ],
        "an attributed pane (cc), a pane matching a tracked Card's own title (refactor), a bare \
         shell with a folder but nobody attributed, and a fully unknown pane all read honestly — \
         and the two panes sharing /w/proj (t1 and t2) are told apart by tab and occupant alike"
    );
}

#[test]
fn two_panes_in_the_same_folder_are_told_apart_by_tab_and_occupant() {
    // The user's own complaint this fixed: "multiple panes in the same folder are
    // indistinguishable". Panes 3 and 7 share `/w/proj`; their first lines must not collide.
    let (scene, panes, occupants) = picker_scene();
    let view = UiView {
        panes: &panes,
        occupants: &occupants,
        ..scene.view()
    };
    let mut ui = UiState::new();
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(44, PICKER_HEIGHT, &view, &ui);
    // The folder's *first* line only — `" · proj"` never appears on the dimmed full-path line
    // underneath it, so this cannot double-count a candidate's own two rows.
    let proj_rows: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains(" · proj"))
        .collect();

    assert_eq!(proj_rows.len(), 2, "{lines:?}");
    assert_ne!(
        proj_rows[0], proj_rows[1],
        "same folder, different tab and occupant — the rows must read differently: {lines:?}"
    );
}

/// A pane's folder is foreign text: one that differs from another only by a control character
/// must not draw identically (ratatui drops control characters), or `enter` lands in the wrong
/// pane. Both lines show the character minted inert.
#[test]
fn folders_differing_only_by_a_control_character_never_draw_alike() {
    let (scene, mut panes, occupants) = picker_scene();
    panes.truncate(1);
    let mut twin = panes[0].clone();
    twin.pane = PaneId::new(8);
    twin.tab = TabId::new(2);
    twin.cwd = Some(PathBuf::from("/w/pr\u{1}oj"));
    panes[0].tab = TabId::new(2);
    panes.push(twin);
    let view = UiView {
        panes: &panes,
        occupants: &occupants,
        ..scene.view()
    };
    let mut ui = UiState::new();
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(44, PICKER_HEIGHT, &view, &ui);
    assert!(
        lines.contains(&"  t2 · pr<U+0001>oj".to_owned()),
        "{lines:?}"
    );
    assert!(lines.contains(&"  /w/pr<U+0001>oj".to_owned()), "{lines:?}");
}

#[test]
fn the_portal_pickers_hint_names_gentle_portal_and_avoids_the_bare_word_elsewhere() {
    // The picker's hint is the one place in this crate that renders a CLI command by name, so it
    // gets its own sweep: `gentle portal` must be there, and neither "focus" (Jump's Avoid list) nor
    // "slot" (the Portal's own, CONTEXT.md) may appear anywhere in the line.
    let (scene, panes, occupants) = picker_scene();
    let view = UiView {
        panes: &panes,
        occupants: &occupants,
        ..scene.view()
    };
    let mut ui = UiState::new();
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(44, PICKER_HEIGHT, &view, &ui);
    let hint = lines
        .iter()
        .find(|line| line.contains("gentle portal"))
        .unwrap_or_else(|| panic!("the picker names `gentle portal` somewhere: {lines:?}"));
    for avoided in ["focus", "slot"] {
        assert!(
            !hint
                .to_lowercase()
                .split(|c: char| !c.is_ascii_alphabetic())
                .any(|word| word == avoided),
            "{hint:?} uses the avoided word {avoided:?}"
        );
    }
}

#[test]
fn the_portal_picker_says_so_when_the_tick_observed_no_panes() {
    let (scene, _panes, _occupants) = picker_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(40, 6, &view, &ui);

    assert!(
        lines.contains(&"no panes observed this tick".to_owned()),
        "{lines:?}"
    );
}

#[test]
fn the_summon_overlays_footer_names_every_commit_key() {
    // FIX 8: `s` used to open a footer that only mentioned `enter`, even though `t` and `w` also
    // commit Summon (send it to a new tab or window, the user following along — `ADR-0005`). A
    // footer that names only one of three working keys is worse than none: it reads as complete.
    let scene = tall_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));
    let _open = handle_key(
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );

    let lines = rendered(44, 8, &view, &ui);

    assert!(
        lines.contains(
            &agentlemancer_core::lexicon::Phrase::SummonKeys
                .display(ui.words())
                .to_owned()
        ),
        "{lines:?}"
    );
}

// ---- describe_pane: one sentence for a pane, everywhere ----------------------------------------
//
// `ADR-0007`. A pane id is agentlemancer's join key and the user's nothing; every prose surface that
// names a pane the user already has renders it through one function so no two can drift.

/// A pane as this tick observed it.
fn observed_pane(id: u64, tab: u64, cwd: Option<&str>) -> PaneObservation {
    PaneObservation {
        is_active: false,
        pane: PaneId::new(id),
        tab: TabId::new(tab),
        window: WindowId::new(1),
        workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
        cwd: cwd.map(PathBuf::from),
        tty: Some(TtyName::new("ttys004".to_owned())),
        tab_title: None,
        pane_title: None,
        is_zoomed: false,
    }
}

fn occupant(
    pane: u64,
    harness: Option<HarnessKind>,
    card: Option<&str>,
    command: Option<&str>,
) -> PaneOccupant {
    PaneOccupant {
        commands: Vec::new(),
        pane: PaneId::new(pane),
        harness,
        card_title: card.map(str::to_owned),
        command: command.map(str::to_owned),
    }
}

#[test]
fn a_shell_pane_is_described_by_its_program_and_its_folder() {
    let pane = observed_pane(5, 3, Some("/Users/u/git/agentlemancer"));
    let who = occupant(5, None, None, Some("zsh"));

    assert_eq!(
        describe_pane(PaneId::new(5), Some(&pane), Some(&who)),
        "your zsh pane in /Users/u/git/agentlemancer (pane 5)",
        "the id stays, in parentheses: it is what a user checks against `wezterm cli list`"
    );
}

#[test]
fn a_tracked_cards_own_title_outranks_the_program_and_the_command() {
    // The strongest identifier a user has is the text the sidebar already shows for that Session.
    let pane = observed_pane(5, 3, Some("/w/proj"));
    let who = occupant(
        5,
        Some(HarnessKind::Opencode),
        Some("wave 19 contract"),
        Some("opencode"),
    );

    assert_eq!(
        describe_pane(PaneId::new(5), Some(&pane), Some(&who)),
        "your wave 19 contract pane in /w/proj (pane 5)"
    );
}

#[test]
fn a_program_outranks_the_bare_command_and_is_named_in_its_wire_word() {
    let pane = observed_pane(5, 3, Some("/w/proj"));
    let who = occupant(5, Some(HarnessKind::ClaudeCode), None, Some("node"));

    assert_eq!(
        describe_pane(PaneId::new(5), Some(&pane), Some(&who)),
        "your claude-code pane in /w/proj (pane 5)"
    );
}

#[test]
fn every_absence_degrades_one_clause_at_a_time_and_never_past_the_id() {
    let with_folder = observed_pane(5, 3, Some("/w/proj"));
    let without_folder = observed_pane(5, 3, None);
    let who = occupant(5, None, None, Some("zsh"));

    assert_eq!(
        describe_pane(PaneId::new(5), Some(&with_folder), None),
        "the pane in /w/proj (pane 5)",
        "no occupant: the folder still places it"
    );
    assert_eq!(
        describe_pane(PaneId::new(5), Some(&without_folder), Some(&who)),
        "your zsh pane on tab 3 (pane 5)",
        "no folder: the tab is the weakest place there is, and it is still a place"
    );
    assert_eq!(
        describe_pane(PaneId::new(5), Some(&without_folder), None),
        "the pane on tab 3 (pane 5)"
    );
}

#[test]
fn an_occupant_for_a_different_pane_is_never_attributed_to_this_one() {
    // The latent footgun a caller's own join could hand this function: an `occupant` that
    // genuinely describes some *other* pane must never be read as if it described this one — the
    // same honest-absence discipline as a missing occupant, not a silent misattribution.
    let pane = observed_pane(5, 3, Some("/w/proj"));
    let mismatched = occupant(9, Some(HarnessKind::ClaudeCode), Some("wrong pane"), None);

    assert_eq!(
        describe_pane(PaneId::new(5), Some(&pane), Some(&mismatched)),
        "the pane in /w/proj (pane 5)",
        "an occupant naming pane 9 must not describe pane 5"
    );
}

#[test]
fn a_pane_agentlemancer_created_this_instant_is_named_and_not_described() {
    // It is in no listing yet — the same absence spawn receipts exist for. Describing a pane
    // nobody has looked at would be an invention (`ADR-0007`).
    assert_eq!(describe_pane(PaneId::new(12), None, None), "pane 12");
    assert_eq!(
        describe_pane(
            PaneId::new(12),
            None,
            Some(&occupant(12, None, None, Some("zsh")))
        ),
        "pane 12",
        "an occupant without an observation places nothing: there is no folder and no tab"
    );
}

// ---- the Finder's two-line cards (wave 23) -------------------------------------------------

/// When the Finder's own [`CatalogView`] snapshot was taken — every age below is measured from
/// this, not from now, exactly like [`crate::catalog::CatalogView::finder_cards`] documents.
const FINDER_REFRESHED: i64 = 1_700_000_000_000;

/// One Finder-visible Catalog entry, `age_millis` before [`FINDER_REFRESHED`] (or `None` for a
/// harness that records no stamp) — the fixture builder every Finder test in this file shares.
fn finder_entry(
    id: CardId,
    title: &str,
    folder: &str,
    age_millis: Option<i64>,
    raised: bool,
    buried: bool,
) -> CatalogEntry {
    CatalogEntry {
        id,
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(folder),
        last_active: age_millis.map(|age| Timestamp::new(FINDER_REFRESHED - age)),
        // buried wins — the same precedence `TrackingState::from_parts` gives the same
        // contradiction (M1).
        standing: if buried {
            Some(agentlemancer_core::domain::Standing::Buried)
        } else if raised {
            Some(agentlemancer_core::domain::Standing::Raised)
        } else {
            None
        },
        superseded: false,
    }
}

/// A loaded Catalog snapshot stamped at [`FINDER_REFRESHED`], holding `entries` in Catalog order.
fn finder_catalog(entries: Vec<CatalogEntry>) -> CatalogView {
    CatalogView {
        entries,
        skipped: Vec::new(),
        refreshed_at: Some(Timestamp::new(FINDER_REFRESHED)),
        home: None,
        enrichment: agentlemancer_core::finder::Enrichment::new(),
    }
}

/// Opens the Finder over the whole Catalog, the same way `f` would.
fn opened_finder(view: &UiView<'_>) -> UiState {
    // The Finder layout tests below pin the necromancer words (their cut positions depend on
    // them), so they say so: the presentation is configured, not assumed.
    let mut ui = UiState::new();
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    let opened = handle_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
        &mut ui,
        view,
    );
    assert_eq!(
        opened,
        KeyOutcome::Handled,
        "test setup: 'f' must open the Finder"
    );
    ui
}

#[test]
fn a_finder_card_is_two_lines_with_a_right_aligned_age_and_an_ordered_badge() {
    // Line 1: the title, then the age right-aligned. Line 2: the state dot and label in their
    // own colour, then the standing badge, then the Harness symbol — CONTEXT.md "Finder":
    // "title and age above, state, standing, and Harness below".
    let scene = Scene::new(
        vec![card(
            claude("s-live"),
            CardState::Busy,
            "refactor the parser",
            PROJ,
        )],
        &[(PROJ, "proj")],
        &[],
    )
    .with_catalog(finder_catalog(vec![finder_entry(
        claude("s-live"),
        "refactor the parser",
        PROJ,
        Some(300_000), // 5 minutes before the snapshot
        true,
        false,
    )]));
    let view = scene.view();
    let ui = opened_finder(&view);

    assert_eq!(
        rendered(40, 8, &view, &ui),
        vec![
            // `ADR-0016`: the title row now carries `n of m` (dim, the scope before filters —
            // one Session, unfiltered), and the key line names the verb `enter` would actually
            // perform on the row under the cursor, which here is Raised. Neither is what this
            // test is *about* — the two content lines below are — and both have their own pins.
            // The Raised key line is also one cell shorter than the Raise one, so it fits whole
            // where its sibling truncated: `esc cancel`, not `esc canc…`.
            "find                            1 of 1 ✕",
            "",
            ">",
            "refactor the parser                   5m",
            "◐ Busy · raised · cc",
            "",
            "enter jump   ctrl-t cast   esc cancel",
            "j/k move  ? keys  q quit",
        ],
        "row 0 is the title, the body starts at row 2 (row 1 is the chrome's own blank), the \
         query line has nothing typed yet, the card's two lines follow, then the overlay's own \
         key line, then the footer — which is unrelated to the overlay and always the last line"
    );
}

#[test]
fn at_thirty_cells_a_finder_titles_gives_way_before_its_age_or_state_label() {
    // The age never truncates (it is two or three cells at most) and the state label never
    // truncates either — the title is what gives way, exactly like a sidebar Card's own title.
    let scene = Scene::new(
        vec![card(
            claude("s-long"),
            CardState::Idle,
            "refactor the argument parser end to end",
            PROJ,
        )],
        &[(PROJ, "proj")],
        &[],
    )
    .with_catalog(finder_catalog(vec![finder_entry(
        claude("s-long"),
        "refactor the argument parser end to end",
        PROJ,
        Some(3_600_000), // 1 hour
        false,
        false,
    )]));
    let view = scene.view();
    let ui = opened_finder(&view);

    let lines = rendered(30, 8, &view, &ui);
    assert_eq!(lines[3], "refactor the argument pars… 1h");
    assert_eq!(lines[4], "● Idle · cc");
}

#[test]
fn a_finder_cards_age_is_a_question_mark_when_the_catalog_has_no_stamp_for_it() {
    // `theme::age_tag(None)` — a harness that records no trustworthy `last_active`, or (as here)
    // an unrefreshed Catalog's own honest absence, is `?`, never `0s`.
    let scene = Scene::new(Vec::new(), &[], &[]).with_catalog(finder_catalog(vec![finder_entry(
        opencode("s-no-stamp"),
        "spike",
        PROJ,
        None,
        false,
        true,
    )]));
    let view = scene.view();
    let ui = opened_finder(&view);

    let lines = rendered(40, 8, &view, &ui);
    assert_eq!(lines[3], "spike                                  ?");
    assert_eq!(
        lines[4],
        format!(
            "◌ Unknown · {} · oc",
            agentlemancer_core::lexicon::Term::BuriedBadge.display(ui.words())
        )
    );
}

#[test]
fn the_finder_badge_gives_way_before_the_program_symbol_as_width_narrows() {
    // This module's own "Truncation order", applied to the Finder: the standing badge is the
    // least protected of the three facts on line 2 (state label, badge, harness), so it goes
    // first — the harness symbol survives narrower than the badge does.
    let raised_card = || {
        Scene::new(
            vec![card(claude("s-raised"), CardState::Busy, "x", PROJ)],
            &[(PROJ, "proj")],
            &[],
        )
        .with_catalog(finder_catalog(vec![finder_entry(
            claude("s-raised"),
            "x",
            PROJ,
            Some(0),
            true,
            false,
        )]))
    };

    // "◐ Busy" is 6 cells wide; "◐ Busy · raised" is 16; "◐ Busy · raised · cc" is 21.
    let wide = raised_card();
    let view = wide.view();
    let ui = opened_finder(&view);
    assert_eq!(
        rendered(40, 8, &view, &ui)[4],
        "◐ Busy · raised · cc",
        "sanity: both the badge and the program fit at the design width"
    );

    let narrow = raised_card();
    let view = narrow.view();
    let ui = opened_finder(&view);
    // 18 cells: room for "◐ Busy · cc" (11) but not for the badge alongside it too. Found by
    // content rather than by row index — the footer itself wraps at this width
    // (`wrap_footer_message`), which shifts every row below it, and that shift is not what this
    // test is about.
    let lines = rendered(18, 12, &view, &ui);
    assert!(
        lines.iter().any(|line| line == "◐ Busy · cc"),
        "the badge must be dropped and the program symbol must survive: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("raised")),
        "the badge must not still be present at 18 cells: {lines:?}"
    );
}

#[test]
fn an_unraised_and_unburied_finder_card_shows_no_badge_at_all() {
    // A Session nobody has ever Raised or buried gets neither badge — the two are not a binary
    // (`tests/finder.rs`'s own `the_finder_lists_raised_and_buried_sessions_alike`).
    let scene = Scene::new(Vec::new(), &[], &[]).with_catalog(finder_catalog(vec![finder_entry(
        claude("s-loose"),
        "one-off",
        PROJ,
        Some(0),
        false,
        false,
    )]));
    let view = scene.view();
    let ui = opened_finder(&view);

    assert_eq!(rendered(40, 8, &view, &ui)[4], "◌ Unknown · cc");
}

#[test]
fn the_finders_scroll_keeps_a_selection_below_the_fold_whole() {
    // Today the Finder has no scroll and a below-fold selection is invisible — this is the fix:
    // `first_visible_finder_card` mirrors `first_visible_row`'s own "smallest start that shows
    // the selection whole" rule, halved for two-line cards.
    let entries: Vec<CatalogEntry> = (0..6)
        .map(|index| {
            finder_entry(
                claude(&format!("s-{index}")),
                &format!("card {index}"),
                PROJ,
                Some(0),
                false,
                false,
            )
        })
        .collect();
    let scene = Scene::new(Vec::new(), &[], &[]).with_catalog(finder_catalog(entries));
    let view = scene.view();
    let mut ui = opened_finder(&view);
    for _ in 0..5 {
        let stepped = handle_key(
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            &mut ui,
            &view,
        );
        assert_eq!(stepped, KeyOutcome::Handled);
    }

    // A body 5 rows tall holds the query line plus exactly two two-line cards (rows 1-2, 3-4) —
    // never enough to show all six without scrolling.
    let lines = rendered(40, 8, &view, &ui);
    assert!(
        lines.iter().any(|line| line.starts_with("card 5")),
        "the last card, now selected, must be on screen: {lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.starts_with("card 0")),
        "scrolling to show the selection must not also show the first card twice over: {lines:?}"
    );
}

#[test]
fn first_visible_finder_card_is_the_smallest_start_that_shows_the_selection_whole() {
    // The pure half of the scroll fix, exercised directly: every card costs exactly two lines and
    // row 0 is always the query line, so a body 5 rows tall holds the query line plus exactly two
    // whole cards (rows 1-2, 3-4) — never a third, and never half of one.
    let card_at = |index: usize| {
        FinderItem::Session(agentlemancer_ui::FinderCard {
            id: claude(&format!("s-{index}")),
            title: format!("card {index}"),
            age_millis: None,
            state: CardState::Idle,
            badge: None,
            harness: HarnessKind::ClaudeCode,
            folder: std::path::PathBuf::from("/w/proj"),
            crypt_title: "proj".to_owned(),
            branch: None,
            repo: None,
            badges: agentlemancer_core::finder::RowBadges::default(),
            folder_missing: false,
            hit: agentlemancer_core::finder::RowMatch::default(),
            hidden_crypt: None,
        })
    };
    let cards: Vec<FinderItem> = (0..6).map(card_at).collect();
    let id = |index: usize| FinderPick::Session(claude(&format!("s-{index}")));

    assert_eq!(
        first_visible_finder_card(&cards, None, 5),
        0,
        "no selection: the honest default is the top"
    );
    assert_eq!(
        first_visible_finder_card(&cards, Some(&id(0)), 5),
        0,
        "the first card already fits from the top"
    );
    assert_eq!(
        first_visible_finder_card(&cards, Some(&id(1)), 5),
        0,
        "the second card still fits alongside the first"
    );
    assert_eq!(
        first_visible_finder_card(&cards, Some(&id(2)), 5),
        1,
        "the third card does not fit alongside the first two: scroll just far enough"
    );
    assert_eq!(
        first_visible_finder_card(&cards, Some(&id(5)), 5),
        4,
        "the last card lands at the bottom edge, showing only itself and its neighbour"
    );
    assert_eq!(
        first_visible_finder_card(&cards, Some(&FinderPick::Session(claude("s-gone"))), 5),
        0,
        "a selection naming no card in the list is the same honest default as no selection"
    );
}

#[test]
fn a_scoped_finders_title_line_names_the_group_with_its_own_neon_tag() {
    // CONTEXT.md "Finder": "scoped to one Crypt, in which case the scope is named in its title
    // line" — the same neon tag the Crypt header itself draws, so a user reads one colour for
    // one Crypt everywhere it appears.
    let scene = Scene::new(
        vec![card(claude("s-live"), CardState::Busy, "x", PROJ)],
        &[(PROJ, "proj")],
        &[],
    )
    .with_catalog(finder_catalog(vec![finder_entry(
        claude("s-live"),
        "x",
        PROJ,
        Some(0),
        true,
        false,
    )]));
    let mut ui = UiState::new();
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    let view = scene.view();
    ui.select(Selection::Crypt(CryptId::new(PathBuf::from(PROJ))));
    let opened = handle_key(
        KeyEvent::new(KeyCode::Char('F'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    assert_eq!(opened, KeyOutcome::Handled);

    let lines = rendered(40, 8, &view, &ui);
    assert_eq!(
        lines[0], "find proj❯                      1 of 1 ✕",
        "the tag and the title are one string now — the scope's own decided title (`proj`) is \
         drawn whole on the neon background, closed by the edge glyph, never spelled a second \
         time in plain text beside it; `ADR-0016`'s `n of m` sits to its right, and the tag \
         keeps every cell it had — the count is placed against what is left over"
    );
    assert_eq!(
        // `ADR-0016`: the selected row is Raised, so the scoped key line names Jump too.
        lines[6],
        "enter jump   ctrl-t cast   backspace wi…",
        "the scoped key line (row 6 — row 7 is the footer, unrelated to the overlay) names the \
         widen gesture instead of repeating cancel"
    );
}

#[test]
fn a_group_headers_neon_tag_carries_its_own_colours_and_the_edge_is_one_cell() {
    // Deliberately rewritten for this wave's contracted layout change: the neon tag now carries
    // the Crypt's full decided title (never a two-letter abbreviation), sitting after the prefix,
    // the collapse marker, and one column of padding — not immediately after the prefix.
    // An Idle Card, so no attention section (arc 15) sits above the header: row 0 is
    // the header itself.
    let scene = Scene::new(
        vec![card(claude("s-live"), CardState::Idle, "x", PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    let ui = UiState::new();
    let view = scene.view();
    let mut terminal = match Terminal::new(TestBackend::new(40, 4)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, &view, &ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    // `UiState::new()` draws with the built-in theme and the default (unicode) tier — the same
    // pair `ui.design()` hands the renderer, so this is exactly what was drawn.
    let theme = agentlemancer_ui::theme::load::built_in();
    let color = theme.tag_for("proj");
    let edge_glyph =
        agentlemancer_ui::Glyphs::default().structure(agentlemancer_ui::Structure::CryptTagEdge);

    // "▾" (the fold arrow, 1 cell, at column 0 — Arc 18, R3: no prefix), " " (padding, 1
    // cell), then the title itself — "proj" — on `color`, in `RoleName::TextInverse`, starting
    // at column 2. EDITED (Arc 18 slice 4, R3): was column 4, behind the `  ` prefix.
    for (offset, _) in "proj".chars().enumerate() {
        let column = 2 + u16::try_from(offset).unwrap_or(u16::MAX);
        let Some(cell) = buffer.cell((column, 0)) else {
            panic!("no cell at column {column}")
        };
        assert_eq!(cell.fg, theme.color(RoleName::TextInverse));
        assert_eq!(cell.bg, color);
    }
    // The edge sits immediately after the title: the tag's own colour as its foreground, on the
    // pane's default background — never a background colour of its own.
    let edge_column = 2 + u16::try_from("proj".chars().count()).unwrap_or(u16::MAX);
    let Some(edge) = buffer.cell((edge_column, 0)) else {
        panic!("no cell at column {edge_column}")
    };
    assert_eq!(edge.symbol(), edge_glyph);
    assert_eq!(edge.fg, color);
    assert_eq!(edge.bg, Color::Reset);
}

#[test]
fn a_group_headers_truncation_order_keeps_its_counts_then_truncates_the_name() {
    // This module's own "Truncation order" contract, applied to a Crypt header: the name itself
    // truncates — visibly, ending in the mark — and last of all the header's own chrome: the
    // fold arrow, its one column of padding, and the neon tag's own closing edge
    // (`Structure::CryptTagEdge`), which stay put for as long as anything beside the bare arrow
    // fits at all.
    // REWRITTEN (Arc 17, R7, R8; was
    // `a_group_headers_truncation_order_drops_the_strip_then_the_count_then_truncates_the_name`):
    // the `f` strip and the `(n)` count are gone; the header shows its attention counts, which
    // are reserved before the name and give way — whole, the last first — only once the name is
    // down to its mark.
    // EDITED (Arc 18 slice 4, R3): the header has no two-cell `> ` prefix any more, so
    // every width below is two cells narrower than before for the same line; the counts stay
    // one block against the right edge (R16).
    const TITLE: &str = "abcdefghijklmnopqrstuvwxyz";
    let scene = Scene::new(
        vec![
            card(claude("s-a"), CardState::Waiting, "a", PROJ),
            card(claude("s-b"), CardState::Busy, "b", PROJ),
        ],
        &[(PROJ, TITLE)],
        &[],
    );
    let ui = UiState::new();
    let view = scene.view();
    let line = |width: u16| {
        let lines = rendered(width, 14, &view, &ui);
        match lines.iter().find(|line| line.contains('▾')) {
            Some(line) => line.clone(),
            None => panic!("no project header at {width}: {lines:?}"),
        }
    };

    assert_eq!(
        line(35),
        "▾ abcdefghijklmnopqrstuvwxyz❯ ◆1 ◐1",
        "everything fits: the whole title and the counts, and no `(n)` and no `f`"
    );
    assert_eq!(
        line(34),
        "▾ abcdefghijklmnopqrstuvwx…❯ ◆1 ◐1",
        "one cell narrower: the title truncates, visibly — the counts are reserved"
    );
    assert_eq!(line(13), "▾ abc…❯ ◆1 ◐1");
    assert_eq!(
        line(7),
        "▾ …❯ ◆1",
        "with the title down to its mark, the last count gives way whole"
    );
    assert_eq!(
        line(4),
        "▾ …❯",
        "the title is down to the mark alone, but the arrow, padding, and edge — the header's \
         own chrome — are still every one of them drawn"
    );
}

#[test]
fn the_finders_close_button_hit_test_agrees_with_where_it_is_drawn() {
    // The shared layout `finder_close_column` both `draw_finder_title` and `finder_close_at`
    // call — this pins the drawn `✕`'s column against what a click would resolve to. Checked
    // unscoped and scoped, and at MIN_WIDTH as well as the design width — the button and its own
    // hit-region must appear, or vanish, together.
    let scene = Scene::new(
        vec![card(claude("s-live"), CardState::Busy, "x", PROJ)],
        &[(PROJ, "proj")],
        &[],
    );
    let view = scene.view();

    for width in [
        agentlemancer_ui::render::MIN_WIDTH,
        agentlemancer_ui::render::DESIGN_WIDTH,
    ] {
        for scoped in [false, true] {
            let mut ui = UiState::new();
            let key = if scoped {
                ui.select(Selection::Crypt(CryptId::new(PathBuf::from(PROJ))));
                KeyCode::Char('F')
            } else {
                KeyCode::Char('f')
            };
            let opened = handle_key(KeyEvent::new(key, KeyModifiers::NONE), &mut ui, &view);
            assert_eq!(opened, KeyOutcome::Handled, "scoped={scoped} width={width}");

            let lines = rendered(width, 8, &view, &ui);
            let Some(column) = lines[0].chars().position(|ch| ch == '✕') else {
                panic!(
                    "scoped={scoped} width={width}: the ✕ must be drawn at this width: {:?}",
                    lines[0]
                );
            };
            let column = u16::try_from(column).unwrap_or(u16::MAX);

            assert!(
                agentlemancer_ui::render::finder_close_at(width, column),
                "scoped={scoped} width={width}: the exact column the ✕ was drawn at must hit-test \
                 true"
            );
            assert!(
                !agentlemancer_ui::render::finder_close_at(width, column - 1),
                "scoped={scoped} width={width}: one column to the left must not"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// Lineage folds (`ADR-0012`)
// ---------------------------------------------------------------------------------------

/// A head Card with one Dead ancestor folded behind it, plus an ordinary Card for contrast.
fn lineage_scene(expanded: bool) -> Scene {
    let head = claude("s-head");
    let ancestor = claude("s-ancestor");
    let mut cards = vec![
        Card {
            lineage: agentlemancer_core::domain::CardLineage {
                superseded: false,
                folded: vec![ancestor.clone()],
            },
            ..card(head, CardState::Idle, "the live line", PROJ)
        },
        Card {
            lineage: agentlemancer_core::domain::CardLineage {
                superseded: true,
                folded: Vec::new(),
            },
            ..card(ancestor.clone(), CardState::Dead, "the old line", PROJ)
        },
    ];
    cards.push(card(claude("s-plain"), CardState::Idle, "unrelated", PROJ));
    let mut scene = Scene::new(cards, &[(PROJ, "proj")], &[]);
    if expanded {
        scene.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::new(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![CryptId::new(PathBuf::from(PROJ))],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: BTreeSet::from([claude("s-head")]),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });
    }
    scene
}

#[test]
fn a_folded_ancestor_contributes_no_row_of_its_own_while_the_fold_is_closed() {
    let scene = lineage_scene(false);

    let rows = rows(&scene.view(), agentlemancer_ui::ListChoices::default());

    let cards: Vec<&CardId> = rows
        .iter()
        .filter_map(agentlemancer_ui::Row::card)
        .collect();
    assert_eq!(cards, [&claude("s-head"), &claude("s-plain")]);
}

#[test]
fn opening_the_fold_puts_the_ancestor_immediately_after_its_head() {
    let scene = lineage_scene(true);

    let rows = rows(&scene.view(), agentlemancer_ui::ListChoices::default());

    let cards: Vec<&CardId> = rows
        .iter()
        .filter_map(agentlemancer_ui::Row::card)
        .collect();
    assert_eq!(
        cards,
        [&claude("s-head"), &claude("s-ancestor"), &claude("s-plain")],
        "a lineage reads in its own order, right under the Card it belongs to"
    );
}

#[test]
fn a_folded_ancestor_is_one_line_carrying_its_state_and_the_superseded_badge() {
    let scene = lineage_scene(true);

    let lines = rendered(40, 12, &scene.view(), &UiState::new());

    let folded = lines
        .iter()
        .find(|line| line.contains("the old line"))
        .cloned()
        .unwrap_or_default();
    assert!(
        folded.contains("Dead"),
        "{folded}: the state is stated, never implied"
    );
    assert!(folded.contains("superseded"), "{folded}");
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("the old line"))
            .count(),
        1,
        "one line, not two"
    );
}

#[test]
fn a_refused_folded_ancestor_shakes_exactly_like_any_other_card_row() {
    // The bug QA found in wave 31, in the one place it was visible: `enter` on a folded Dead
    // ancestor plans the same `CardIsDead` refusal an ordinary Dead Card does, and the shell
    // always starts the shake for it — but the folded row was drawn without ever consulting
    // `ui.shake()`, so with `hints = "once"` having already spent that refusal's words the second
    // Jump onto a fold was completely silent. The shake is the half of a refusal that is never
    // optional (`ADR-0005`), which makes it the half a row may not skip.
    //
    // 44 cells (was 40, arc 15): this test pins the move, not the truncation order.
    // EDITED (Arc 18 slice 1, R16): the facts block is anchored to the right edge like a
    // `Row::Card`'s age, so the nudge moves the lead and the title one column right while the
    // block keeps its place — exactly as a `Row::Card`'s title moves and its age stays.
    let scene = lineage_scene(true);
    let mut ui = UiState::new();
    let at_rest = rendered(44, 12, &scene.view(), &ui);
    let resting = line_with(&at_rest, "the old line");

    ui.start_shake(claude("s-ancestor"));
    let pushed = rendered(44, 12, &scene.view(), &ui);
    let moved = line_with(&pushed, "the old line");
    let head = |line: &str| -> String {
        let end = line
            .find("the old line")
            .map_or(0, |at| at + "the old line".len());
        line[..end].to_owned()
    };
    assert_eq!(
        head(&moved),
        format!(" {}", head(&resting)),
        "the folded row's lead and title move one column right, exactly as a `Row::Card`'s do"
    );
    assert!(
        moved.ends_with("Dead · superseded")
            && resting.ends_with("Dead · superseded")
            && moved.chars().count() == resting.chars().count(),
        "and its facts keep their place against the edge, as a `Row::Card`'s age does: \
         {resting:?} → {moved:?}"
    );
    assert_eq!(
        line_with(&pushed, "the live line"),
        line_with(&at_rest, "the live line"),
        "and nothing else on the frame moves — that is what makes the nudge readable"
    );

    ui.advance_shake(1);
    assert_eq!(
        line_with(&rendered(44, 12, &scene.view(), &ui), "the old line"),
        resting,
        "and it comes back"
    );
}

/// The one rendered line holding `needle`, or a failure naming what was on screen instead — the
/// lineage tests address rows by what they say rather than by index, because a fold changes how
/// many lines precede everything below it.
fn line_with(lines: &[String], needle: &str) -> String {
    match lines.iter().find(|line| line.contains(needle)) {
        Some(line) => line.clone(),
        None => panic!("no line holding {needle:?} in {lines:?}"),
    }
}

/// `scene` with `id`'s Card made Waiting: an attention row in NEEDS YOU, whose second line —
/// selected, in S — spells its badges' words out, where a quiet row shows only their glyphs.
fn waiting(mut scene: Scene, id: &CardId) -> Scene {
    for found in &mut scene.derived.cards {
        if found.id == *id {
            found.state = CardState::Waiting;
        }
    }
    scene
}

/// The line right after the one holding `title` — a grown attention row's second line.
fn second_line_of(lines: &[String], title: &str) -> String {
    match lines.iter().position(|line| line.contains(title)) {
        Some(index) => lines.get(index + 1).cloned().unwrap_or_default(),
        None => panic!("no line holding {title:?} in {lines:?}"),
    }
}

#[test]
fn the_head_card_wears_a_lineage_badge_counting_exactly_what_it_hides() {
    // REWRITTEN (Arc 17, Q5, R13): a quiet row wears a badge as its glyph only
    // (`≡`), never a word, so the count lives where badge words do — on an attention row's
    // selected second line. The quiet head says that it hides rows; followed into NEEDS YOU as a
    // Waiting head, it says how many.
    let quiet = lineage_scene(false);
    let lines = rendered(40, 12, &quiet.view(), &UiState::new());
    assert!(
        line_with(&lines, "the live line").contains('≡'),
        "{lines:?}"
    );

    let scene = waiting(lineage_scene(false), &claude("s-head"));
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-head"), Section::NeedsYou));
    let lines = rendered(40, 12, &scene.view(), &ui);
    assert!(
        second_line_of(&lines, "the live line").contains(&format!(
            "{}: 1",
            agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Lineage, ui.words())
        )),
        "{lines:?}"
    );
}

/// The living-middle shape: one Card that is both continued by something *and* hiding rows of its
/// own, which is the only way both lineage badges land on one line.
fn both_badges_scene() -> Scene {
    let middle = claude("s-middle");
    let ancestor = claude("s-ancestor");
    let cards = vec![
        Card {
            lineage: agentlemancer_core::domain::CardLineage {
                superseded: true,
                folded: vec![ancestor.clone()],
            },
            ..card(middle, CardState::Idle, "the middle", PROJ)
        },
        Card {
            lineage: agentlemancer_core::domain::CardLineage {
                superseded: true,
                folded: Vec::new(),
            },
            ..card(ancestor, CardState::Dead, "the old line", PROJ)
        },
    ];
    Scene::new(cards, &[(PROJ, "proj")], &[])
}

/// [`both_badges_scene`]'s middle made Waiting and selected, drawn at [`MIN_WIDTH`]: the line
/// holding its title, then its second line.
///
/// [`MIN_WIDTH`]: agentlemancer_ui::render::MIN_WIDTH
fn both_badges_at_min_width() -> (String, String) {
    let scene = waiting(both_badges_scene(), &claude("s-middle"));
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-middle"), Section::NeedsYou));
    let lines = rendered(agentlemancer_ui::render::MIN_WIDTH, 12, &scene.view(), &ui);
    (
        line_with(&lines, "the middle"),
        second_line_of(&lines, "the middle"),
    )
}

#[test]
fn at_min_width_the_badge_that_says_rows_are_hidden_outlives_the_superseded_one() {
    // REWRITTEN (Arc 17, Q5): badge words live on a selected attention row's
    // second line, cut from the right — so the order they are pushed in is still protection
    // order. Line 1 carries every badge's glyph, uncapped, in that same order (`≡»`).
    //
    // `lineage: N` is the only mark on the whole screen saying a fold is hiding rows — losing it
    // first would turn a fold into a silently shorter list — while `superseded` describes a
    // Session the user can still see, and is restated in full by the Resurrect confirmation at
    // the moment it matters (`ADR-0012`).
    let (first, second) = both_badges_at_min_width();
    assert!(
        first.contains("≡»"),
        "{first:?}: both glyphs, the lineage one first"
    );
    let lead =
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Lineage, UiState::new().words());
    assert!(
        second.contains(lead),
        "{second:?}: its word survives at MIN_WIDTH — whole or visibly cut, ahead of the \
         `… I` indicator — and never a stub"
    );
    assert!(
        !second.contains("superseded"),
        "{second:?}: the less protected badge is what gives way"
    );
}

#[test]
fn at_min_width_a_lineage_badge_is_whole_or_visibly_cut_and_never_a_readable_half() {
    // REWRITTEN (Arc 17): the badge words are on the selected attention row's
    // second line (the middle made Waiting), cut from the right with the mark.
    //
    // The cascade's own rule, held to by the two lineage badges: the last thing on the line is
    // either a badge that is entirely there or text that visibly says it is not, and neither
    // badge can be misread as complete when it is not.
    let (_, second) = both_badges_at_min_width();
    let body = second
        .trim_end()
        .strip_suffix(" · … I")
        .unwrap_or(second.trim_end());
    let last = body.rsplit(" · ").next().unwrap_or_default();
    let whole = format!(
        "{}: 1",
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Lineage, UiState::new().words())
    );
    assert!(
        last == whole || last.ends_with('…'),
        "{second:?}: the last badge on the line is whole, or visibly cut"
    );
    assert!(
        !second.contains("superseded"),
        "{second:?}: and a badge that did not fit is not silently completed"
    );
}

#[test]
fn at_min_width_a_head_that_hides_rows_still_says_so() {
    // REWRITTEN (Arc 17, Q5): the head is a quiet row, which says it with the
    // lineage glyph (`≡`) beside its title — badge glyphs are uncapped, the one sign of folded
    // rows on a quiet row.
    //
    // The narrowest supported sidebar still states the one thing a fold must never hide: that it
    // is hiding something.
    let scene = lineage_scene(false);

    let lines = rendered(
        agentlemancer_ui::render::MIN_WIDTH,
        12,
        &scene.view(),
        &UiState::new(),
    );

    assert!(
        line_with(&lines, "the live line").contains('≡'),
        "{lines:?}"
    );
}

#[test]
fn a_card_with_nothing_folded_wears_no_lineage_badge() {
    // REWRITTEN (Arc 17, Q5 (a)): a one-line row wears the lineage badge as its glyph
    // `≡`, and its word only on a selected attention row's second line — so the check covers
    // both the glyph on the quiet row and the word on a grown row of the same, unfolded Card.
    let cards = vec![card(claude("s-plain"), CardState::Idle, "unrelated", PROJ)];
    let scene = Scene::new(cards, &[(PROJ, "proj")], &[]);
    let lines = rendered(40, 8, &scene.view(), &UiState::new());
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("lineage") || line.contains('≡')),
        "{lines:?}: the badge counts hidden rows, so no hidden rows is no badge"
    );

    let cards = vec![card(
        claude("s-plain"),
        CardState::Waiting,
        "unrelated",
        PROJ,
    )];
    let scene = Scene::new(cards, &[(PROJ, "proj")], &[]);
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-plain"), Section::NeedsYou));
    let lines = rendered(40, 8, &scene.view(), &ui);
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("lineage") || line.contains('≡')),
        "{lines:?}: nor on the selected row's second line"
    );
}

#[test]
fn space_states_the_fold_it_wants_rather_than_asking_plan_to_toggle() {
    // REWRITTEN (Arc 18): `l` is retired; the claim — the key states the fold it
    // wants, absolute — is kept on `space` from the head's agent row.
    let scene = lineage_scene(false);
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-head")));

    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::SetFold {
            fold: agentlemancer_core::domain::Fold::Lineage(claude("s-head")),
            folded: false,
        })
    );
}

#[test]
fn space_on_an_open_fold_asks_to_close_it() {
    // REWRITTEN (Arc 18): from `l` to `space`, the claim unchanged.
    let scene = lineage_scene(true);
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-head")));

    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::SetFold {
            fold: agentlemancer_core::domain::Fold::Lineage(claude("s-head")),
            folded: true,
        })
    );
}

#[test]
fn a_selected_folded_ancestor_is_a_card_row_and_every_card_action_reaches_it() {
    // Resurrect is the reason a user opens a fold at all, so a folded row must be a Card row in
    // every sense — selectable, and never gated out as "not on screen".
    let scene = lineage_scene(true);
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-ancestor")));

    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Bury {
            card: claude("s-ancestor"),
        })
    );
}

#[test]
fn a_card_hidden_inside_a_closed_fold_is_not_on_screen_and_no_action_reaches_it() {
    let scene = lineage_scene(false);
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-ancestor")));

    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
        &mut ui,
        &scene.view(),
    );

    assert_eq!(outcome, KeyOutcome::Ignored);
}

/// The background of one cell, for the two tests that are *about* colour — everything else in
/// this file deliberately asserts symbols only (module doc).
fn background_at(
    width: u16,
    height: u16,
    view: &UiView<'_>,
    ui: &UiState,
    x: u16,
    y: u16,
) -> Color {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    match terminal.backend().buffer().cell((x, y)) {
        Some(cell) => cell.bg,
        None => panic!("no cell at ({x}, {y})"),
    }
}

#[test]
fn an_unfocused_pane_keeps_its_selection_and_steps_the_tint_down() {
    // REWRITTEN (Arc 17, R5): a quiet row is one line, so its wash is one line and
    // the row below it is untouched; the two-line wash lives on the selected attention row in S,
    // pinned at the end on a Done Card.
    //
    // `ADR-0014`, README rule 4: an unfocused pane **keeps** its selection. The tint steps from
    // `surface.selection` to `surface.selection_idle` — it is not dropped — because the claim
    // being made changes from "this is where you are" to "this is where you were", and a user who
    // tabbed away must still see which row every key would act on.
    let scene = tall_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));
    let theme = ui.design().theme();
    let focused_tint = theme.color(RoleName::SurfaceSelection);
    let idle_tint = theme.color(RoleName::SurfaceSelectionIdle);
    assert_ne!(focused_tint, idle_tint, "the two tints are distinct roles");

    // The Card's row is row 2 (row 0 is the Crypt header, row 1 its `⌂ main` worktree row).
    assert_eq!(ui.focus(), PaneFocus::Focused, "focused is the default");
    assert_eq!(background_at(40, 8, &view, &ui, 4, 2), focused_tint);

    ui.set_focus(PaneFocus::Unfocused);
    assert_eq!(background_at(40, 8, &view, &ui, 4, 2), idle_tint);

    // And the rows around it are untouched — stepping down is not dimming the pane.
    assert_ne!(background_at(40, 8, &view, &ui, 4, 1), idle_tint);
    assert_ne!(background_at(40, 8, &view, &ui, 4, 3), idle_tint);

    ui.set_focus(PaneFocus::Focused);
    assert_eq!(
        background_at(40, 8, &view, &ui, 4, 2),
        focused_tint,
        "regaining focus steps back up"
    );

    // Both lines of a grown attention row, not just the first: its selection is a two-line wash
    // either way. Rows: the count (0), NEEDS YOU (1), the Done row (2, 3), the divider (4).
    let done = done_scene();
    let done_view = done.view();
    let mut ui = UiState::new();
    ui.select(Selection::Attention(claude("s-done"), Section::NeedsYou));
    ui.set_focus(PaneFocus::Unfocused);
    assert_eq!(background_at(40, 8, &done_view, &ui, 4, 2), idle_tint);
    assert_eq!(background_at(40, 8, &done_view, &ui, 4, 3), idle_tint);
    assert_ne!(background_at(40, 8, &done_view, &ui, 4, 4), idle_tint);
}

#[test]
fn focus_reported_latches_true_only_once_set_focus_is_called() {
    // QA round 2, "make focus falsifiable": `PaneFocus::Focused` alone cannot distinguish "a
    // report confirmed this" from "nothing has happened yet" — `focus_reported` is the field that
    // can, and `gentle doctor`'s `focus:` row leans on it.
    let mut ui = UiState::new();
    assert_eq!(ui.focus(), PaneFocus::Focused, "the untouched default");
    assert!(
        !ui.focus_reported(),
        "a fresh UiState has received no terminal report at all"
    );

    ui.set_focus(PaneFocus::Focused);
    assert!(
        ui.focus_reported(),
        "an explicit FocusGained is a report too, even though it agrees with the default"
    );

    let mut unfocused = UiState::new();
    unfocused.set_focus(PaneFocus::Unfocused);
    assert!(unfocused.focus_reported());
    unfocused.set_focus(PaneFocus::Focused);
    assert!(
        unfocused.focus_reported(),
        "the flag latches permanently true and never resets"
    );
}

#[test]
fn an_unfocused_selected_title_steps_down_to_what_every_other_title_uses() {
    // The recorded deviation from the handover (`design/README.md` rule 4): "steps back down"
    // resolves to the terminal's **own** foreground, which is exactly what an unselected title
    // already draws in — rather than to `text.primary`, which would invent a fourth title
    // treatment to serve a rule about two.
    let scene = tall_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-0")));

    let title_fg = |ui: &UiState| -> Color {
        let mut terminal = match Terminal::new(TestBackend::new(40, 8)) {
            Ok(terminal) => terminal,
            Err(error) => panic!("could not build a test terminal: {error}"),
        };
        if let Err(error) = terminal.draw(|frame| draw(frame, &view, ui)) {
            panic!("draw failed: {error}");
        }
        // The first title character: row 2 (behind the header and the `⌂ main` worktree row),
        // column 7 (the five-cell tree indent, the state glyph and its space). EDITED (Arc 18
        // slice 4, R4): was column 6, behind a four-cell indent.
        match terminal.backend().buffer().cell((7, 2)) {
            Some(cell) => cell.fg,
            None => panic!("no cell"),
        }
    };

    let selected_and_focused = title_fg(&ui);
    ui.set_focus(PaneFocus::Unfocused);
    let selected_and_unfocused = title_fg(&ui);

    let mut unselected = UiState::new();
    unselected.select(Selection::Card(claude("s-1")));
    let never_selected = title_fg(&unselected);

    assert_ne!(
        selected_and_focused, never_selected,
        "a focused selection brightens its title"
    );
    assert_eq!(
        selected_and_unfocused, never_selected,
        "an unfocused selection's title is exactly what an unselected title is"
    );
}

#[test]
fn every_state_draws_its_own_shape_on_a_card_and_in_the_finder() {
    // REWRITTEN (Arc 17, R5): a Waiting, Done or Busy Card was listed once, as an
    // attention row in its section (` g ` · title) — under the header count when Waiting or Done
    // — and an Idle, Unknown or Dead Card is a quiet row under its project (`     g ` · title
    // since Arc 18's R4). Since Arc 18 (`ADR-0037` C1) a Waiting, Done or Busy Card also has
    // its agent row under its project, the attention row its copy; the row read here — its
    // attention row, else its quiet row — opens with its glyph.
    //
    // `ADR-0014`, R-per-state-glyphs: the two call sites, pinned together, because the whole
    // point is that a Session reads the same in the sidebar and in the Finder. The *word* is
    // still the guarantee — this is the second carrier, and it is now testable.
    let expected = [
        (CardState::Dead, "○"),
        (CardState::Busy, "◐"),
        (CardState::Waiting, "◆"),
        (CardState::Idle, "●"),
        (CardState::Unknown, "◌"),
        (CardState::Done, "✓"),
    ];
    let ui = UiState::new();
    for (state, glyph) in expected {
        assert_eq!(
            ui.design().glyphs().state(state),
            glyph,
            "{state:?} draws its own shape"
        );

        let scene = Scene::new(
            vec![card(claude("s-1"), state, "refactor", PROJ)],
            &[(PROJ, "proj")],
            &[],
        );
        let view = scene.view();
        let lines = rendered(40, 9, &view, &ui);
        let (line, lead) = match state {
            CardState::Waiting | CardState::Done => (2, " "),
            CardState::Busy => (1, " "),
            // EDITED (Arc 18 slice 4, R4): the agent row's glyph sits at column 5.
            CardState::Dead | CardState::Idle | CardState::Unknown => (1, "     "),
        };
        assert!(
            lines[line].starts_with(&format!("{lead}{glyph} refactor")),
            "the Card's row opens with {glyph}: {lines:?}"
        );
    }

    // The Finder's own line 2 uses the same table, so a Card found is a Card recognised.
    let scene = Scene::new(
        vec![card(claude("s-x"), CardState::Unknown, "refactor", PROJ)],
        &[(PROJ, "proj")],
        &[],
    )
    .with_catalog(finder_catalog(vec![finder_entry(
        claude("s-x"),
        "refactor",
        PROJ,
        Some(300_000),
        true,
        false,
    )]));
    let view = scene.view();
    let finder = opened_finder(&view);
    let lines = rendered(40, 8, &view, &finder);
    assert!(
        lines.iter().any(|line| line.starts_with("◌ Unknown")),
        "a Finder row's state glyph comes from the same table: {lines:?}"
    );
}

// ---------------------------------------------------------------------------------------
// The lexicon (`ADR-0015`, Wave B): `Words::Plain` renders the boring column.
//
// Necromancer-mode snapshots are pinned untouched everywhere above; these three are the plain
// column's own — `UiState::words` defaults to `Words::Necromancer`, so every prior test in this
// file renders exactly as it always has, unaffected by `UiState` growing this field.
// ---------------------------------------------------------------------------------------

#[test]
fn a_plain_vocabulary_card_with_badges_reads_parked_and_older() {
    // REWRITTEN (Arc 17, Q5): badge words are spelled only on a selected
    // attention row's second line — a quiet row shows their glyphs alone — so the Card is
    // Waiting and selected in its section.
    //
    // The two badges whose word actually differs between vocabularies: `shadowrealm` → `parked`
    // and `lineage: N` → `older: N` (`detached`/`contested`/`superseded` are already boring
    // words, identical in both columns — `ADR-0015`'s own note).
    let ancestor = claude("s-ancestor");
    let scene = Scene::new(
        vec![Card {
            shadowrealm: true,
            lineage: agentlemancer_core::domain::CardLineage {
                superseded: false,
                folded: vec![ancestor],
            },
            ..card(opencode("s-head"), CardState::Waiting, "docs pass", PROJ)
        }],
        &[(PROJ, "proj")],
        &[],
    );
    let mut ui = UiState::new();
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
    ui.select(Selection::Attention(opencode("s-head"), Section::NeedsYou));

    let lines = rendered(44, 8, &scene.view(), &ui);
    assert_eq!(
        second_line_of(&lines, "docs pass"),
        second_line_in(44, "oc · Waiting · parked · older: 1"),
        "a Card's badges read plain: {lines:?}"
    );
}

#[test]
fn a_plain_vocabulary_empty_sidebar_reads_no_sessions_shown() {
    let derived = Derived {
        tick: TickId::new(TICK),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    };
    let tracking = tracking(&[]);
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
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);

    assert_eq!(
        rendered(40, 2, &view, &ui),
        vec!["no sessions shown", "j/k move  ? keys  q quit"]
    );
}

#[test]
fn a_plain_vocabulary_finder_reads_search_show_and_shown() {
    // The Finder's own title (`Phrase::SummonTitle`'s sibling, `Phrase::FinderKeys`… — this
    // overlay's title is drawn separately by `draw_finder_title`, unaffected by this wave), key
    // line, and the Raised badge, all in the plain column: "search" is drawn where "find" is (the
    // Finder's title is not itself lexicon-routed — CONTEXT.md's "Finder" already spells its own
    // screen name that way, `ADR-0015`), `enter show` replaces `enter raise`, and `shown` replaces
    // `raised` on the card's own second line.
    let scene = Scene::new(
        vec![card(
            claude("s-live"),
            CardState::Busy,
            "refactor the parser",
            PROJ,
        )],
        &[(PROJ, "proj")],
        &[],
    )
    .with_catalog(finder_catalog(vec![finder_entry(
        claude("s-live"),
        "refactor the parser",
        PROJ,
        Some(300_000),
        true,
        false,
    )]));
    let view = scene.view();
    let mut ui = opened_finder(&view);
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);

    assert_eq!(
        rendered(40, 8, &view, &ui),
        vec![
            "find                            1 of 1 ✕",
            "",
            ">",
            "refactor the parser                   5m",
            "◐ Busy · shown · cc",
            "",
            // `ADR-0016`: this row is **Raised**, so `enter` Jumps — and Plain's word for Jump is
            // "go to". `enter show` is what an *unraised* row reads, pinned in the sibling test
            // below so the claim this test was written for keeps a home of its own.
            "enter go to   ctrl-t send   esc cancel",
            "j/k move  ? keys  q quit",
        ],
    );
}

#[test]
fn a_plain_vocabulary_finder_on_an_unraised_row_still_reads_enter_show() {
    // The other half of the pin above, split out when `ADR-0016` made `enter` state-dependent:
    // Plain's word for Raise is "show", and it is what the key line reads on a Session with no
    // Card. Same Catalog entry, same words — only the sidebar has no Card for it, so the row is
    // unraised and `enter` has nowhere to Jump to.
    let scene = Scene::new(vec![], &[], &[]).with_catalog(finder_catalog(vec![finder_entry(
        claude("s-live"),
        "refactor the parser",
        PROJ,
        Some(300_000),
        false,
        false,
    )]));
    let view = scene.view();
    let mut ui = opened_finder(&view);
    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);

    let lines = rendered(40, 8, &view, &ui);
    assert_eq!(
        lines[6], "enter show   ctrl-t send   esc cancel",
        "an unraised row has no Card to go to, so the verb is Show: {lines:?}"
    );
}

// ---------------------------------------------------------------------------------------
// Arc 14, criterion 27: Done looks right in the sidebar, and the Q10 header count line
// ---------------------------------------------------------------------------------------

fn ascii_ui() -> UiState {
    UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(GlyphTier::Ascii, PerState::Distinct),
    ))
}

/// One Done Card and one Idle Card, in one Crypt.
fn done_scene() -> Scene {
    Scene::new(
        vec![
            card(claude("s-done"), CardState::Done, "fix the parser", PROJ),
            card(claude("s-idle"), CardState::Idle, "docs pass", PROJ),
        ],
        &[(PROJ, "proj")],
        &[],
    )
}

#[test]
fn a_done_card_draws_its_check_its_ascii_plus_and_the_word_done_at_both_widths() {
    // REWRITTEN (Arc 17, R5): the Done Card's attention row is in NEEDS YOU (line
    // 2, under the count line and the section header) — since Arc 18 (`ADR-0037` C1) a copy of
    // its agent row under its project; its word is on the attention row's second line, which it
    // grows when selected in S — `   cc · Done`, the plain state word being its reason when
    // nothing finer is recorded.
    let scene = done_scene();
    // The second line's separator is the tier's own (`design/glyphs.toml`): `·` in Unicode, `-` in
    // ASCII. Only the glyph and the word are Done's; the separator is the tier's.
    for (mut ui, glyph, separator) in [(UiState::new(), "✓", "·"), (ascii_ui(), "+", "-")] {
        assert_eq!(ui.design().glyphs().state(CardState::Done), glyph);
        ui.select(Selection::Attention(claude("s-done"), Section::NeedsYou));
        for width in [
            agentlemancer_ui::render::DESIGN_WIDTH,
            agentlemancer_ui::render::MIN_WIDTH,
        ] {
            let lines = rendered(width, 10, &scene.view(), &ui);
            assert!(
                lines[2].starts_with(&format!(" {glyph} fix the parser")),
                "{lines:?}"
            );
            assert!(
                lines[3].starts_with(&format!("   cc {separator} Done")),
                "{lines:?}"
            );
        }
    }
    assert_eq!(
        agentlemancer_ui::theme::state_label(CardState::Done),
        "Done"
    );
}

#[test]
fn the_header_count_is_the_first_line_exactly_when_something_waits_or_is_done() {
    let waiting_and_done = Scene::new(
        vec![
            card(claude("s-w"), CardState::Waiting, "asks", PROJ),
            card(claude("s-d1"), CardState::Done, "one", PROJ),
            card(claude("s-d2"), CardState::Done, "two", PROJ),
        ],
        &[(PROJ, "proj")],
        &[],
    );
    for width in [
        agentlemancer_ui::render::DESIGN_WIDTH,
        agentlemancer_ui::render::MIN_WIDTH,
    ] {
        assert_eq!(
            rendered(width, 12, &waiting_and_done.view(), &UiState::new())[0],
            "◆1 ✓2"
        );
        assert_eq!(
            rendered(width, 12, &waiting_and_done.view(), &ascii_ui())[0],
            "!1 +2"
        );
        let quiet = tall_scene();
        let lines = rendered(width, 12, &quiet.view(), &UiState::new());
        assert!(
            lines[0].contains("proj"),
            "no count line when nothing waits or is done: {lines:?}"
        );
        let only_done = done_scene();
        assert_eq!(
            rendered(width, 12, &only_done.view(), &UiState::new())[0],
            "◆0 ✓1"
        );
    }
}

#[test]
fn the_count_includes_cards_hidden_in_a_collapsed_crypt() {
    let scene = Scene::new(
        vec![
            card(claude("s-d"), CardState::Done, "hidden", SCRATCH),
            card(claude("s-i"), CardState::Idle, "shown", PROJ),
        ],
        &[(PROJ, "proj"), (SCRATCH, "scratch")],
        &[SCRATCH],
    );
    assert_eq!(rendered(40, 10, &scene.view(), &UiState::new())[0], "◆0 ✓1");
}

/// A Card banished to the Shadowrealm is still a tracked, un-buried Card (Q10: the count is over
/// every one of them), and its state is its own (the badge is never a state) — so a Done and a
/// Waiting Card parked out of sight are counted like any other. (Operator saboteur pass,
/// 2026-10-12: leaving parked Cards out of the count was caught only by an incidental snapshot.)
#[test]
fn the_count_includes_cards_parked_in_the_shadowrealm() {
    let parked = |id: &str, state: CardState, title: &str| Card {
        shadowrealm: true,
        ..card(claude(id), state, title, PROJ)
    };
    let scene = Scene::new(
        vec![
            parked("s-d", CardState::Done, "parked and done"),
            parked("s-w", CardState::Waiting, "parked and asking"),
            card(claude("s-i"), CardState::Idle, "here", PROJ),
        ],
        &[(PROJ, "proj")],
        &[],
    );
    assert_eq!(rendered(40, 10, &scene.view(), &UiState::new())[0], "◆1 ✓1");
}

#[test]
fn the_count_line_displaces_one_card_row_and_the_order_never_changes() {
    // REWRITTEN (Arc 17, R5): the Done Card was listed ONLY in NEEDS YOU. EDITED (Arc
    // 18 slice 3, `ADR-0037` C1): every agent is under its worktree again, so the tree holds all
    // six Cards in their own order — the Done one last, where Derived puts it, not moved for its
    // state — and the section its copy.
    //
    // Six Cards, the last Done: the count line costs the list one row, and no other Card moves
    // for its state.
    let mut cards: Vec<Card> = (0..5)
        .map(|index| {
            card(
                claude(&format!("s-{index}")),
                CardState::Idle,
                &format!("card {index}"),
                PROJ,
            )
        })
        .collect();
    cards.push(card(claude("s-5"), CardState::Done, "card 5", PROJ));
    let scene = Scene::new(cards, &[(PROJ, "proj")], &[]);
    let lines = rendered(40, 40, &scene.view(), &UiState::new());
    assert_eq!(lines[0], "◆0 ✓1");
    let titles = |tree: bool| -> Vec<String> {
        lines
            .iter()
            .filter(|line| line.contains("card ") && line.starts_with("    ") == tree)
            .map(|line| {
                line.trim_start_matches(|c: char| !c.is_ascii_alphabetic())
                    .trim_end_matches(|c: char| !c.is_ascii_alphanumeric())
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(
        titles(false),
        ["card 5"],
        "the section holds the Done Card alone: {lines:?}"
    );
    assert_eq!(
        titles(true),
        ["card 0", "card 1", "card 2", "card 3", "card 4", "card 5"],
        "{lines:?}"
    );
}

#[test]
fn the_count_line_is_chrome_a_click_on_it_selects_nothing_and_cards_stay_clickable() {
    // REWRITTEN (Arc 17, R5): the Done Card's attention row is its NEEDS YOU row (line
    // 2). EDITED (Arc 18 slice 3, `ADR-0037` C1): its agent row is the tree's first Card row
    // (line 5), the Idle quiet row the next (line 6). A click on any selects that row's own Card.
    use agentlemancer_ui::{MouseButton, MouseEvent, MouseEventKind, handle_mouse};
    let click = |row: u16| MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let scene = done_scene();
    let view = scene.view();
    let lines = rendered(40, 12, &view, &UiState::new());
    assert_eq!(lines[0], "◆0 ✓1");

    let mut ui = UiState::new();
    let _ = handle_mouse(click(0), &mut ui, &view, 40, 12);
    assert_eq!(
        ui.selection(),
        None,
        "a click on the count resolves to no row"
    );

    // A click on a Card's own line selects it — in its section, or in the tree.
    let mut ui = UiState::new();
    let _ = handle_mouse(click(2), &mut ui, &view, 40, 12);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(claude("s-done"), Section::NeedsYou)),
        "a click on a section Card's own line still selects that Card, in its section: {lines:?}"
    );

    let mut ui = UiState::new();
    let _ = handle_mouse(click(6), &mut ui, &view, 40, 12);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Card(claude("s-done"))),
        "a click on a Card's agent row selects that row: {lines:?}"
    );

    let mut ui = UiState::new();
    let _ = handle_mouse(click(7), &mut ui, &view, 40, 12);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Card(claude("s-idle"))),
        "a click on a tree Card's own line still selects that Card: {lines:?}"
    );
}

#[test]
fn an_open_overlay_hides_the_count_with_the_list_it_counts() {
    let scene = done_scene();
    let view = scene.view();
    let finder = opened_finder(&view);
    let lines = rendered(40, 12, &view, &finder);
    assert!(lines.iter().all(|line| !line.contains("✓1")), "{lines:?}");
}
