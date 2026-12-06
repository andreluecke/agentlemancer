//! **Finder v2c, ghost completion** (`ADR-0018`) as a spec: what the query line draws ahead of the
//! caret, which keys take it, what happens when there is nothing to take, and what the key line
//! says while a user sits on a bare `key:`.
//!
//! The *rule* — which characters a ghost is — is pinned in the core, by
//! `crates/agentlemancer-core/tests/completion.rs`. This file pins the seams the user actually touches:
//! the drawing, the accept keys, the precedence against v2b's armed banner and picker, the publish
//! gate, and the one thing that is deliberately unchanged (`esc`).
//!
//! Pure tests — no terminal beyond `TestBackend`, no I/O, no temp dirs.

use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Crypt, CryptId, HarnessKind, PaneId, SessionId, Standing,
    StateReason, TabId, TickId, Timestamp, TrackingState, WindowId,
};
use agentlemancer_core::finder::{Enrichment, FacetKey};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::ports::{PaneObservation, TtyName};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::render::{MIN_WIDTH, truncate};
use agentlemancer_ui::{
    Armed, CatalogEntry, CatalogView, CockpitFacts, EscapeLayer, FinderPick, KeyCode, KeyEvent,
    KeyModifiers, KeyOutcome, Notices, Overlay, PaneOccupant, RoleName, StateSince, TargetMode,
    UiState, UiView, draw, escape_layer, finder_value_hint, handle_key, mutates_finder_query,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const REFRESHED: i64 = 1_700_000_000_000;

/// agentlemancer's own pane.
const OWN: u64 = 1;
/// A bare idle shell, so the picker has something to offer.
const SHELL: u64 = 2;

// ---- fixture -----------------------------------------------------------------------------------

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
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

fn entry(id: CardId, title: &str, standing: Option<Standing>) -> CatalogEntry {
    CatalogEntry {
        id,
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(PROJ),
        last_active: Some(Timestamp::new(REFRESHED - 1_000)),
        standing,
        superseded: false,
    }
}

fn pane(id: u64, active: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(id),
        window: WindowId::new(0),
        workspace: "default".to_owned(),
        cwd: Some(PathBuf::from(PROJ)),
        tty: Some(TtyName::new(format!("/dev/ttys{id:03}"))),
        tab_title: None,
        is_active: active,
        pane_title: None,
        is_zoomed: false,
    }
}

fn occupant(id: u64, commands: &[&str]) -> PaneOccupant {
    PaneOccupant {
        pane: PaneId::new(id),
        harness: None,
        card_title: None,
        command: match commands {
            [only] => Some((*only).to_owned()),
            _ => None,
        },
        commands: commands.iter().map(|word| (*word).to_owned()).collect(),
    }
}

struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    panes: Vec<PaneObservation>,
    occupants: Vec<PaneOccupant>,
    since: StateSince,
}

impl Fixture {
    fn new() -> Self {
        let derived = Derived {
            tick: TickId::new(TICK),
            crypts: vec![Crypt {
                id: CryptId::new(PathBuf::from(PROJ)),
                title: "proj".to_owned(),
                cards: vec![claude("s-live"), claude("s-dead")],
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            }],
            cards: vec![
                card(claude("s-live"), CardState::Waiting, "parser rewrite"),
                card(claude("s-dead"), CardState::Dead, "docs pass"),
            ],
            hidden_crypts: Vec::new(),
        };
        let catalog = CatalogView {
            entries: vec![
                entry(claude("s-live"), "parser rewrite", Some(Standing::Raised)),
                entry(claude("s-dead"), "docs pass", Some(Standing::Raised)),
            ],
            skipped: Vec::new(),
            refreshed_at: Some(Timestamp::new(REFRESHED)),
            home: None,
            enrichment: Enrichment::new(),
        };
        Self {
            derived,
            tracking: TrackingState::default(),
            catalog,
            notices: Notices::none(),
            panes: vec![pane(OWN, true), pane(SHELL, false)],
            occupants: vec![
                occupant(OWN, &["agentlemancer"]),
                occupant(SHELL, &["-zsh"]),
            ],
            since: StateSince::default(),
        }
    }

    fn view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: Some(PaneId::new(OWN)),
            occupants: &self.occupants,
            since: &self.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    }
}

/// The Finder, open, with `text` typed into it one real keystroke at a time.
fn finder_with(fixture: &Fixture, text: &str) -> UiState {
    let mut ui = UiState::new();
    assert_eq!(
        handle_key(typed('f'), &mut ui, &fixture.view()),
        KeyOutcome::Handled,
        "`f` opens the Finder"
    );
    for ch in text.chars() {
        let _ = handle_key(typed(ch), &mut ui, &fixture.view());
    }
    ui
}

/// The open Finder's query, or a panic naming what was open instead.
fn query_of(ui: &UiState) -> String {
    match ui.overlay() {
        Overlay::Finder { query, .. } => query.clone(),
        other => panic!("the Finder is not open: {other:?}"),
    }
}

/// The Finder, open and armed on `session` through the real `ctrl-t`, with `text` typed in
/// **afterwards** — which is also the order the gesture happens in for real: a user finds the
/// Session, arms it, and only then narrows again for the next one.
fn armed_with(fixture: &Fixture, session: &str, text: &str) -> UiState {
    let mut ui = finder_with(fixture, "");
    // Walk to the top, then down onto the wanted row — the same walk `spell_targeting.rs` uses, because
    // ranking follows the query and a helper that only stepped forward would depend on where the
    // last gesture left the caret.
    while handle_key(key(KeyCode::Up), &mut ui, &fixture.view()) != KeyOutcome::Ignored {}
    let wanted = FinderPick::Session(claude(session));
    for _ in 0..16 {
        if matches!(ui.overlay(), Overlay::Finder { selected, .. } if selected.as_ref() == Some(&wanted))
        {
            break;
        }
        if handle_key(key(KeyCode::Down), &mut ui, &fixture.view()) == KeyOutcome::Ignored {
            break;
        }
    }
    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Handled,
        "`ctrl-t` arms"
    );
    assert!(ui.armed().is_some(), "the Session is armed");
    for ch in text.chars() {
        let _ = handle_key(typed(ch), &mut ui, &fixture.view());
    }
    ui
}

/// One drawn frame's lines, trailing blanks trimmed.
fn rendered(fixture: &Fixture, ui: &UiState, width: u16, height: u16) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height))
        .unwrap_or_else(|_| panic!("a TestBackend terminal"));
    terminal
        .draw(|frame| draw(frame, &fixture.view(), ui))
        .unwrap_or_else(|_| panic!("a frame"));
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

/// The query line — the one row beginning with the Finder's `> ` prompt.
fn query_line(frame: &[String]) -> &str {
    frame
        .iter()
        .find(|line| line.starts_with("> "))
        .unwrap_or_else(|| panic!("no query line in the frame: {frame:?}"))
}

/// The foreground colours of the row holding `needle`, cell by cell.
fn row_colors(
    fixture: &Fixture,
    ui: &UiState,
    width: u16,
    height: u16,
    needle: &str,
) -> Vec<ratatui::style::Color> {
    let mut terminal = Terminal::new(TestBackend::new(width, height))
        .unwrap_or_else(|_| panic!("a TestBackend terminal"));
    terminal
        .draw(|frame| draw(frame, &fixture.view(), ui))
        .unwrap_or_else(|_| panic!("a frame"));
    let buffer = terminal.backend().buffer().clone();
    let row = (0..height)
        .find(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, *y)).map_or(" ", Cell::symbol))
                .collect();
            line.contains(needle)
        })
        .unwrap_or_else(|| panic!("no row holds {needle:?}"));
    (0..width)
        .map(|x| {
            buffer
                .cell((x, row))
                .map_or(ratatui::style::Color::Reset, |cell| cell.fg)
        })
        .collect()
}

/// The **overlay's** key line, which is also where the value hint draws.
///
/// The last frame row belongs to the sidebar's own footer (`j/k move  ? keys  q quit`), which is
/// drawn outside the overlay area and is not what this wave touches; the overlay's key line is the
/// last non-empty row above it (`overlay_layout` puts it on the overlay's own last row).
fn key_line(frame: &[String]) -> &str {
    let last = frame.len().saturating_sub(1);
    frame[..last]
        .iter()
        .rev()
        .find(|line| !line.is_empty())
        .unwrap_or_else(|| panic!("no overlay key line in the frame: {frame:?}"))
}

// ---- the ghost is drawn, and only drawn ---------------------------------------------------------

#[test]
fn a_partial_key_draws_its_completion_after_the_caret() {
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "st");
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(
        query_line(&frame),
        "> state:",
        "the ghost draws the rest of the key and its colon"
    );
}

#[test]
fn the_ghost_is_never_in_the_query_itself() {
    // The whole discipline of this wave in one assertion: what is drawn is not what is filtered
    // on. If the ghost were inserted, the rows would rerank on a suggestion the user never
    // accepted — which is `ADR-0016`'s "never reorder under the caret", applied to a feature
    // whose entire purpose is to suggest.
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "st");
    assert_eq!(
        query_of(&ui),
        "st",
        "the query holds exactly what was typed"
    );
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(
        query_line(&frame),
        "> state:",
        "and the ghost is only drawn"
    );
}

#[test]
fn the_ghost_draws_in_text_dim_and_never_recolours_what_was_typed() {
    // `[finder.syntax]`'s own `ghost = "text.dim"`, read through the loaded `Design` rather than a
    // literal colour (`ADR-0014`) — **and the ruling this test was rewritten to pin** (`ADR-0018`,
    // A13). An earlier draft expected the typed `st` to draw in `role.facet`, on the theory that a
    // ghost completing it to `state:` makes it a facet key. It does not, and the reason is
    // `tokenize`'s own contract: the colours "mirror `Query::parse`'s own classification of the
    // same token exactly, so the filter and the colours can never disagree about what a token
    // *is*". With `st` typed, `Query::parse` produces a **free-text word** and the rows on screen
    // are the ones matching the word "st" — so painting it as a facet key would claim a filter
    // that is not running.
    //
    // It is the wave's own rule seen from the palette's side: the ghost is drawn, never inserted.
    // Recolouring the typed text would be the ghost inserting itself into the *meaning* of what
    // the user typed, one keystroke before they agreed to it.
    let fixture = Fixture::new();
    let theme_probe = UiState::new();
    let dim = theme_probe.design().theme().color(RoleName::TextDim);
    let facet = theme_probe.design().theme().color(RoleName::RoleFacet);
    let primary = theme_probe.design().theme().color(RoleName::TextPrimary);
    let waiting = theme_probe.design().theme().state_color(CardState::Waiting);
    assert_ne!(dim, facet, "the roles are distinguishable at all");
    assert_ne!(dim, primary);
    assert_ne!(dim, waiting);

    // `> state:` — `st` is what was typed and is still free text; `ate:` is the ghost.
    let free_text = finder_with(&fixture, "st");
    let colors = row_colors(&fixture, &free_text, 40, 24, "state:");
    assert_eq!(colors[2], primary, "the typed `s` is still free text");
    assert_eq!(colors[3], primary, "and so is the `t`");
    assert_eq!(colors[4], dim, "the ghost's first cell is dim");
    assert_eq!(colors[7], dim, "and so is its last");

    // And where the typed text genuinely *is* a facet, it draws as one — the colours follow the
    // parsed query, not the suggestion. `> st:waiting`, with `aiting` ghosted.
    let facet_typed = finder_with(&fixture, "st:w");
    let colors = row_colors(&fixture, &facet_typed, 40, 24, "st:waiting");
    assert_eq!(colors[2], facet, "`st:` is a real facet key now");
    assert_eq!(colors[4], facet, "colon included");
    assert_eq!(
        colors[5], waiting,
        "and its value draws in that state's colour"
    );
    assert_eq!(
        colors[6], dim,
        "the ghost stays dim even completing a value"
    );
    assert_eq!(colors[11], dim, "all the way to its end");
}

#[test]
fn a_query_with_nothing_to_suggest_draws_exactly_what_was_typed() {
    let fixture = Fixture::new();
    for text in ["parser", "st:", "b:s", "st:zebra"] {
        let ui = finder_with(&fixture, text);
        let frame = rendered(&fixture, &ui, 40, 24);
        assert_eq!(query_line(&frame), format!("> {text}"), "{text:?}");
    }
}

#[test]
fn the_ghost_is_clamped_to_the_query_lines_own_cells() {
    // `ADR-0016`'s clamping rule: a suggestion may never paint past the line it belongs to, and it
    // is the first thing to go when the line is full — what the user typed outranks what agentlemancer
    // guessed they meant.
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "st");
    for width in [6u16, 7, 8, 12, 40] {
        let frame = rendered(&fixture, &ui, width, 24);
        let line = query_line(&frame);
        assert!(
            line.chars().count() <= usize::from(width),
            "at width {width} the query line overflowed: {line:?}"
        );
        assert!(
            line.starts_with("> st"),
            "the typed text survives at width {width}: {line:?}"
        );
    }
}

// ---- accepting it --------------------------------------------------------------------------------

#[test]
fn tab_accepts_the_ghost() {
    let fixture = Fixture::new();
    let mut ui = finder_with(&fixture, "st");
    assert_eq!(
        handle_key(key(KeyCode::Tab), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(query_of(&ui), "state:");
}

#[test]
fn right_accepts_the_ghost_too_and_nothing_else_does() {
    // `finder.toml`'s `accept = ["tab", "right"]  # and nothing else`.
    let fixture = Fixture::new();
    let mut ui = finder_with(&fixture, "st");
    assert_eq!(
        handle_key(key(KeyCode::Right), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(query_of(&ui), "state:");

    for other in [
        key(KeyCode::Left),
        key(KeyCode::BackTab),
        key(KeyCode::Down),
        key(KeyCode::Up),
        KeyEvent::new(KeyCode::Tab, KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT),
    ] {
        let mut ui = finder_with(&fixture, "st");
        let _ = handle_key(other, &mut ui, &fixture.view());
        assert_eq!(query_of(&ui), "st", "{other:?} must not accept a ghost");
    }
}

#[test]
fn accepting_a_value_ghost_completes_the_value() {
    let fixture = Fixture::new();
    let mut ui = finder_with(&fixture, "st:w");
    assert_eq!(
        handle_key(key(KeyCode::Tab), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(query_of(&ui), "st:waiting");
}

#[test]
fn tab_with_nothing_to_accept_is_ignored_and_never_a_refusal() {
    // `ADR-0018`: this surface **cannot refuse**, so no shake is wired to it. A key that nudged
    // the list every time it found nothing to do would fire on the empty query, on every free-text
    // word, and on every ambiguous prefix — which is most of the time a Finder is open — and there
    // would be no refusal to write, because nothing was refused.
    let fixture = Fixture::new();
    for text in ["", "parser", "st:", "b:s"] {
        for accept in [key(KeyCode::Tab), key(KeyCode::Right)] {
            let mut ui = finder_with(&fixture, text);
            assert_eq!(
                handle_key(accept, &mut ui, &fixture.view()),
                KeyOutcome::Ignored,
                "{text:?} + {accept:?}"
            );
            assert_eq!(query_of(&ui), text, "{text:?} is unchanged");
            assert!(ui.shake().is_none(), "{text:?} must not shake");
            assert!(ui.flash().is_none(), "{text:?} must not say anything");
        }
    }
}

#[test]
fn accepting_a_ghost_narrows_the_rows_exactly_as_typing_it_would_have() {
    // The ghost is a typing shortcut and not a second way in: the state after accepting is
    // byte-identical to the state after typing the same characters, rows and selection included.
    let fixture = Fixture::new();
    let mut accepted = finder_with(&fixture, "st:w");
    assert_eq!(
        handle_key(key(KeyCode::Tab), &mut accepted, &fixture.view()),
        KeyOutcome::Handled
    );
    let typed_out = finder_with(&fixture, "st:waiting");
    assert_eq!(accepted.overlay(), typed_out.overlay());
    assert_eq!(
        rendered(&fixture, &accepted, 40, 24),
        rendered(&fixture, &typed_out, 40, 24)
    );
}

#[test]
fn the_accept_keys_publish_enrichment_like_every_other_query_edit() {
    // `ADR-0016`'s seam: a key that edits the query is a user who has given up the row they were
    // on. `tab`/`→` answer `true` unconditionally — exactly as `backspace` has always answered
    // `true` on an empty query with no scope to drop — because this question is asked *before* the
    // keystroke is handled and answers what a key means, not what it turned out to do.
    for accept in [key(KeyCode::Tab), key(KeyCode::Right)] {
        assert!(mutates_finder_query(accept), "{accept:?} edits the query");
    }
    for other in [
        key(KeyCode::BackTab),
        key(KeyCode::Left),
        KeyEvent::new(KeyCode::Tab, KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT),
        key(KeyCode::Down),
        key(KeyCode::Enter),
        key(KeyCode::Esc),
    ] {
        assert!(!mutates_finder_query(other), "{other:?} must not publish");
    }
}

// ---- what this wave deliberately does not change --------------------------------------------------

#[test]
fn a_visible_ghost_is_not_an_escape_layer() {
    // A ghost is a pure function of the query text: there is nothing to arm, nothing to remember,
    // and therefore nothing for `esc` to peel. `escape_layer` is untouched by this wave, and a
    // user who does not want the suggestion simply keeps typing.
    let fixture = Fixture::new();
    let mut ui = finder_with(&fixture, "st");
    assert_eq!(escape_layer(ui.armed()), EscapeLayer::CloseFinder);
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.overlay(),
        &Overlay::None,
        "one `esc` still closes the Finder outright"
    );
}

#[test]
fn enter_never_accepts_a_ghost() {
    // `finder.toml`: `enter = "acts on the selected Card, never accepts a ghost"`. With a ghost on
    // screen, `enter` does exactly what `ADR-0016` says it does to the row under the cursor — here
    // a Raised row, so it Jumps and closes.
    let fixture = Fixture::new();
    let mut ui = finder_with(&fixture, "parser");
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(query_line(&frame), "> parser", "no ghost over free text");
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert!(
        matches!(outcome, KeyOutcome::Act(_)),
        "enter still acts on the row: {outcome:?}"
    );
}

// ---- the interplay with v2b ------------------------------------------------------------------------

#[test]
fn the_ghost_still_draws_while_a_session_is_armed() {
    // Arming never closes the Finder and never stops it being usable (`ADR-0017`), so the query
    // line is still a query line and still suggests.
    let fixture = Fixture::new();
    let mut ui = armed_with(&fixture, "s-live", "");
    for ch in "st".chars() {
        let _ = handle_key(typed(ch), &mut ui, &fixture.view());
    }
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(query_line(&frame), "> state:");
    assert!(ui.armed().is_some(), "and the arming survives typing");
}

#[test]
fn accepting_a_ghost_while_armed_keeps_the_arming() {
    let fixture = Fixture::new();
    let mut ui = armed_with(&fixture, "s-live", "st");
    let armed_before = ui.armed().and_then(|armed| armed.card().cloned());
    assert_eq!(
        handle_key(key(KeyCode::Tab), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(query_of(&ui), "state:");
    assert_eq!(
        ui.armed().and_then(|armed| armed.card().cloned()),
        armed_before,
        "editing the query is not a gesture at a pane"
    );
}

#[test]
fn the_picker_neither_draws_a_ghost_nor_takes_the_accept_keys() {
    // The picker replaces the query line with the pane list and the query is not editable while it
    // is open (`ADR-0017`). Both halves fall out structurally: `draw_target_picker` takes the body
    // before `draw_query_line` is reached, and `handle_target_picker` binds neither key.
    let fixture = Fixture::new();
    let mut ui = armed_with(&fixture, "s-live", "st");
    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &fixture.view()),
        KeyOutcome::Handled,
        "`enter` while armed opens the picker"
    );
    assert!(matches!(
        ui.armed().map(Armed::mode),
        Some(TargetMode::Picker { .. })
    ));
    let frame = rendered(&fixture, &ui, 40, 24);
    assert!(
        frame
            .iter()
            .any(|line| line == Phrase::TargetPickerTitle.display(ui.words())),
        "the picker has the body: {frame:?}"
    );
    // The picker marks its own selected pane with `> `, so the test is not "no `> ` anywhere" but
    // the sharper one: the *query* — the thing a ghost would attach to — is not on screen at all.
    assert!(
        !frame.iter().any(|line| line.starts_with("> st")),
        "the query line is gone while the picker has the body: {frame:?}"
    );
    for accept in [key(KeyCode::Tab), key(KeyCode::Right)] {
        assert_eq!(
            handle_key(accept, &mut ui, &fixture.view()),
            KeyOutcome::Ignored,
            "{accept:?} in the picker"
        );
        assert_eq!(query_of(&ui), "st", "and the query is untouched");
    }
}

// ---- the hint line ---------------------------------------------------------------------------------

#[test]
fn a_bare_key_and_a_colon_replaces_the_key_line_with_that_keys_values() {
    // `finder.toml`'s `hint_line = "while the caret sits after a key: with no value yet"`.
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "st:");
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(key_line(&frame), "dead busy waiting idle unknown done");
}

#[test]
fn the_hint_leaves_as_soon_as_a_value_is_started() {
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "st:w");
    let frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(
        key_line(&frame),
        Phrase::FinderKeysRaised.display(ui.words()),
        "the ordinary key line is back"
    );
}

#[test]
fn the_two_open_valued_keys_are_taught_in_words_and_in_both_vocabularies() {
    // They have nothing to list, so each gets a whole sentence per vocabulary — never one sentence
    // with a word swapped (`ADR-0015`).
    for words in Words::ALL {
        assert_eq!(
            finder_value_hint(FacetKey::Age, words),
            Phrase::FinderHintAge.display(words)
        );
        assert_eq!(
            finder_value_hint(FacetKey::Crypt, words),
            Phrase::FinderHintCrypt.display(words)
        );
    }
}

#[test]
fn the_value_list_is_the_same_in_both_vocabularies_because_it_is_the_query_language() {
    // `st:waiting` is spelled `st:waiting` under `[theme] mode = "plain"` too: these are input
    // tokens the parser has to recognize, not words a surface chose to describe something with.
    // Translating them would produce a hint that teaches a query the parser refuses.
    for key in [FacetKey::State, FacetKey::Harness, FacetKey::Badge] {
        assert_eq!(
            finder_value_hint(key, Words::Necromancer),
            finder_value_hint(key, Words::Plain),
            "{key:?}"
        );
    }
}

#[test]
fn both_prose_hints_fit_the_narrowest_supported_sidebar_in_both_vocabularies() {
    // The two open-valued keys are the only hints written as *prose*, so they are the only ones
    // that can be shortened — and therefore the only ones that must fit (`ADR-0018`, F4). The
    // plain age hint first shipped at 34 cells and was cut to "bare means newer…" at MIN_WIDTH: a
    // hint whose own explanation was the thing that did not fit. Both columns are now 30.
    //
    // The *value lists* are deliberately not held to this: they are the query language, and
    // `badge`'s eight words cannot be shortened without inventing a vocabulary a Card does not
    // draw. `the_badge_hint_is_truncated_rather_than_shortened` pins that decision instead.
    for key in [FacetKey::Age, FacetKey::Crypt] {
        for words in Words::ALL {
            let hint = finder_value_hint(key, words);
            let cells = u16::try_from(hint.chars().count()).unwrap_or(u16::MAX);
            assert!(
                cells <= MIN_WIDTH,
                "{key:?} in {words} is {cells} cells and truncates at MIN_WIDTH: {hint:?}"
            );
            assert_eq!(
                truncate(&hint, MIN_WIDTH),
                hint,
                "{key:?} in {words} must survive MIN_WIDTH whole"
            );
        }
    }
}

#[test]
fn the_badge_hint_is_truncated_rather_than_shortened() {
    // Eight badge names do not fit in forty cells. They are cut by the same `truncate` every other
    // line in the overlay uses, which teaches the shape of the answer without inventing a second,
    // shorter badge vocabulary that would not match what a Card draws (`ADR-0018`).
    let fixture = Fixture::new();
    let ui = finder_with(&fixture, "b:");
    let full = finder_value_hint(FacetKey::Badge, Words::Necromancer);
    assert!(full.chars().count() > 40, "the premise: {full:?}");
    let frame = rendered(&fixture, &ui, 40, 24);
    let line = key_line(&frame);
    assert!(line.chars().count() <= 40, "{line:?}");
    assert!(line.starts_with("shadowrealm detached"), "{line:?}");
}

#[test]
fn armed_outranks_the_hint_and_the_picker_outranks_both() {
    // The precedence, stated once and pinned here: while a Session is armed the key line is
    // carrying news — what `enter` and `esc` now do — and a list of the values `st:` accepts is
    // not news.
    let fixture = Fixture::new();
    let mut ui = armed_with(&fixture, "s-live", "st:");
    let armed_frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(
        key_line(&armed_frame),
        Phrase::FinderKeysArmed.display(ui.words())
    );

    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    let picker_frame = rendered(&fixture, &ui, 40, 24);
    assert_eq!(
        key_line(&picker_frame),
        Phrase::TargetPickerKeys.display(ui.words())
    );
}

#[test]
fn the_hint_and_the_ghost_are_complements_and_never_both_silent_on_a_bare_key() {
    // The seam between the two, from the surface's side: at `s` the ghost speaks and the key line
    // is ordinary; at `s:` the ghost is silent and the key line teaches. Neither moment leaves a
    // user with nothing at all.
    //
    // The query is `s` rather than `st` **on purpose**: `s` is free text that matches both fixture
    // rows, so the ordinary key line names a verb for a row that is really there. An earlier draft
    // used `st`, which matches neither title — the key line then read `FinderKeys` because there
    // was no selection at all, and the test was quietly asserting something about an *empty*
    // Finder while claiming to be about completion. That interplay is real and now has its own
    // pin below, rather than riding along inside this one.
    let fixture = Fixture::new();

    let before = finder_with(&fixture, "s");
    let before_frame = rendered(&fixture, &before, 40, 24);
    assert_eq!(query_line(&before_frame), "> state:");
    assert_eq!(
        key_line(&before_frame),
        Phrase::FinderKeysRaised.display(before.words()),
        "a row is selected, and it is Raised, so `enter` jumps"
    );

    let after = finder_with(&fixture, "s:");
    let after_frame = rendered(&fixture, &after, 40, 24);
    assert_eq!(query_line(&after_frame), "> s:");
    assert_eq!(
        key_line(&after_frame),
        "dead busy waiting idle unknown done"
    );
}

#[test]
fn a_query_that_matches_nothing_still_ghosts_and_still_hints() {
    // Deliberately pinned (`ADR-0018`, A14), because it is the moment completion is worth the
    // most: a user has typed something that found nothing, and the ghost is what tells them the
    // characters they typed are one keystroke from being a facet. Neither the ghost nor the hint
    // reads the row list, so an empty result set cannot silence either — and the key line honestly
    // names the unraised verb, because there is no row under the cursor to jump to.
    let fixture = Fixture::new();

    let ghosting = finder_with(&fixture, "st");
    let ghost_frame = rendered(&fixture, &ghosting, 40, 24);
    assert!(
        ghost_frame.iter().any(|line| line == "no matches"),
        "the premise: `st` matches neither fixture title: {ghost_frame:?}"
    );
    assert_eq!(query_line(&ghost_frame), "> state:", "and it still ghosts");
    assert_eq!(
        key_line(&ghost_frame),
        Phrase::FinderKeys.display(ghosting.words()),
        "no row, so no jump to offer"
    );

    // `b:zzz` matches nothing either, and is the other kind of nothing: a value no badge answers
    // to. It ghosts nothing (there is no candidate) but the query line still draws it.
    let impossible = finder_with(&fixture, "b:zzz");
    let impossible_frame = rendered(&fixture, &impossible, 40, 24);
    assert_eq!(query_line(&impossible_frame), "> b:zzz");
}
