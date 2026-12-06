//! Acceptance tests for A5 (`ADR-0020`, D7, D8): the archive confirmation's own key behaviour
//! (`enter` declining, since its default is No — unlike every confirmation before this arc),
//! and the render/mouse surfaces D8/D15 still owe (the drawn dialog must show which answer is
//! the default, and A10's mouse binding).

use agentlemancer_core::domain::CardId;
use agentlemancer_core::domain::{CardLineage, HarnessKind, Placement, SessionId, TickId};
use agentlemancer_core::plan::{Confirmation, ConfirmationDefault, ConfirmationReason, Intent};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton,
    MouseEvent, MouseEventKind, Notices, Overlay, StateSince, UiState, UiView, draw, handle_key,
    handle_mouse,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use std::path::PathBuf;

fn archive_confirmation() -> Confirmation {
    Confirmation {
        on_confirm: Intent::ArchiveWorktree {
            folder: PathBuf::from("/w/proj-fix"),
            detached_head: None,
            toplevel: None,
        },
        reason: ConfirmationReason::ArchiveWorktree {
            worktree: "fix-1234".to_owned(),
        },
        default: ConfirmationDefault::No,
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn empty_view() -> (
    Derived,
    agentlemancer_core::domain::TrackingState,
    CatalogView,
    Notices,
) {
    let _ = CardLineage::default();
    (
        Derived {
            tick: TickId::new(1),
            crypts: Vec::new(),
            cards: Vec::new(),
            hidden_crypts: Vec::new(),
        },
        agentlemancer_core::domain::TrackingState::default(),
        CatalogView::unloaded(),
        Notices::none(),
    )
}

#[test]
fn enter_on_the_archive_confirmation_declines_because_its_default_is_no() {
    // D8: "enter answers the default" — the archive dialog's own default is No, unlike every
    // confirmation this codebase shipped before this arc (Yes).
    let (derived, tracking, catalog, notices) = empty_view();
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
    ui.arm_confirmation(archive_confirmation());

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &view);

    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "enter must decline (close without acting), never emit Intent::ArchiveWorktree"
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn y_still_confirms_the_archive_dialog_despite_its_no_default() {
    let (derived, tracking, catalog, notices) = empty_view();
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

    for code in [KeyCode::Char('y'), KeyCode::Char('Y')] {
        let mut ui = UiState::new();
        ui.arm_confirmation(archive_confirmation());

        let outcome = handle_key(key(code), &mut ui, &view);

        match outcome {
            KeyOutcome::Act(Intent::ArchiveWorktree { folder, .. }) => {
                assert_eq!(folder, PathBuf::from("/w/proj-fix"));
            }
            other => panic!("{code:?} must confirm: got {other:?}"),
        }
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

#[test]
fn n_and_esc_decline_the_archive_dialog() {
    let (derived, tracking, catalog, notices) = empty_view();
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

    for code in [KeyCode::Char('n'), KeyCode::Char('N'), KeyCode::Esc] {
        let mut ui = UiState::new();
        ui.arm_confirmation(archive_confirmation());

        let outcome = handle_key(key(code), &mut ui, &view);

        assert_eq!(outcome, KeyOutcome::Handled, "{code:?}");
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

/// Draws one real frame — the same `agentlemancer_ui::draw` the production terminal calls, over a
/// `TestBackend` (F10-I3: not a call to the pure `confirm_keys_for` helper by itself, which can
/// pass while `draw_confirm` still ignores it) — and returns its lines, trailing blanks trimmed,
/// mirroring `agentlemancer-ui/tests/render.rs`'s own `rendered` helper exactly.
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

/// The line the rendered frame draws its key-help hint on — the one line, out of the whole
/// frame, that mentions cancelling (every confirm dialog's key-help says so, regardless of
/// default).
fn key_help_line(lines: &[String]) -> &str {
    lines
        .iter()
        .find(|line| line.contains("cancel"))
        .map_or_else(
            || panic!("no rendered line mentions cancelling: {lines:?}"),
            String::as_str,
        )
}

#[test]
fn the_drawn_dialog_names_which_answer_is_the_default() {
    // D8: "the drawn dialog must show which answer is the default," tightened by `F14-I3` (any
    // two differing lines would satisfy a bare inequality) and narrowed again by `F20-I1`: this
    // no longer pins an exact literal (D8 never asked for specific wording, only that the
    // default be identified) — it asserts the two requested facts directly. The lines must
    // differ, and only the No-default one may name `enter` — the one word that actually
    // identifies which answer the default is, since the Yes-default line is the unchanged pre-arc
    // shape that never mentioned `enter` at all.
    let (derived, tracking, catalog, notices) = empty_view();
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

    let mut no_default_ui = UiState::new();
    no_default_ui.arm_confirmation(archive_confirmation());
    let no_default_lines = rendered(40, 10, &view, &no_default_ui);
    let no_default_line = key_help_line(&no_default_lines);

    let mut yes_default_ui = UiState::new();
    yes_default_ui.arm_confirmation(Confirmation {
        default: ConfirmationDefault::Yes,
        ..archive_confirmation()
    });
    let yes_default_lines = rendered(40, 10, &view, &yes_default_ui);
    let yes_default_line = key_help_line(&yes_default_lines);

    assert_ne!(
        no_default_line, yes_default_line,
        "the drawn line must actually change between a No-default and a Yes-default dialog"
    );
    assert!(
        no_default_line.contains("enter"),
        "a No-default dialog must name `enter` as part of what it identifies: {no_default_line:?}"
    );
    assert!(
        !yes_default_line.contains("enter"),
        "a Yes-default dialog is the unchanged pre-arc shape, which never named `enter`: {yes_default_line:?}"
    );
}

/// F12-I3: A5's regression is pinned for `SlayLive` in `crates/agentlemancer-ui/tests/keys.rs`'s own
/// `confirming_re_emits_the_exact_intent_plan_asked_about` (R-tests item 5's own retargeting);
/// `ResurrectSuperseded` is the *other* Yes-default confirmation D8 promises is unchanged, and
/// had no test of its own naming it directly.
fn resurrect_superseded_confirmation() -> Confirmation {
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("s-superseded".to_owned()),
    };
    Confirmation {
        on_confirm: Intent::Resurrect {
            card: card.clone(),
            placement: Placement::SplitRight,
            confirmed: true,
        },
        reason: ConfirmationReason::ResurrectSuperseded {
            card,
            title: String::new(),
        },
        default: ConfirmationDefault::Yes,
    }
}

#[test]
fn enter_still_confirms_resurrect_superseded_unchanged_by_d8() {
    let (derived, tracking, catalog, notices) = empty_view();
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
    ui.arm_confirmation(resurrect_superseded_confirmation());

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &view);

    assert_eq!(
        outcome,
        KeyOutcome::Act(resurrect_superseded_confirmation().on_confirm),
        "enter must still confirm ResurrectSuperseded — its own default stayed Yes, D8 only \
         added a No default for the archive dialog"
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// Column positions derived from **structural facts** about `confirm_keys_for`'s own documented
/// contract, never from a copy of its wording (`F20-I1`: an earlier version hardcoded a full
/// duplicate literal here, over-specifying spacing D8 never asked this arc to pin). Reading the
/// real text from `confirm_keys_for` itself keeps this non-tautological too (`F14-I1`'s own
/// finding): the claim under test — first cell is Yes, last cell is No, the documented separator
/// sits between them — is independent of exactly how `confirm_key_zones` computes its own split.
fn no_default_text() -> String {
    agentlemancer_ui::render::confirm_keys_for(
        ConfirmationDefault::No,
        agentlemancer_core::lexicon::Words::Necromancer,
    )
    .to_owned()
}

/// The Yes-phrase always leads the line (D8/D17's own routing: the default's own key-help text
/// always names `y`/`enter` first) — column 0 is inside it for any wording.
const YES_CLICK_COLUMN: u16 = 0;

/// The No-phrase always trails the line — the text's own last character is inside it for any
/// wording.
fn no_click_column(text: &str) -> u16 {
    u16::try_from(text.chars().count().saturating_sub(1)).unwrap_or(0)
}

/// One cell inside the three-space gap `confirm_keys_for`'s own doc states as a promise between
/// the two phrases — found by searching for the documented separator itself, never by assuming
/// where any particular word ends.
fn gap_click_column(text: &str) -> u16 {
    let split = text
        .find("   ")
        .unwrap_or_else(|| panic!("no three-space separator found in {text:?}"));
    u16::try_from(split + 1).unwrap_or(0)
}

/// Sets up an archive-confirmation `UiState`/`UiView`/geometry at `width`, and returns
/// `(ui, view, height, keys_row)` — shared scaffolding for every click test below.
fn confirm_scene(
    width: u16,
) -> (
    UiState,
    Derived,
    agentlemancer_core::domain::TrackingState,
    CatalogView,
    Notices,
    u16,
    u16,
) {
    let (derived, tracking, catalog, notices) = empty_view();
    let mut ui = UiState::new();
    ui.arm_confirmation(archive_confirmation());
    let height = 10u16;
    (ui, derived, tracking, catalog, notices, width, height)
}

/// A10/D15: a click on the cell the Yes-phrase's own leading character was **actually drawn on**
/// confirms the archive dialog — never a fraction of the row, never a cell the screen left
/// blank. The click column is [`YES_CLICK_COLUMN`], a structural fact independent of
/// [`agentlemancer_ui::render::confirm_key_zones`] itself, so this cannot pass merely because the
/// test and the implementation share one bug.
#[test]
fn a_click_on_the_drawn_yes_phrase_confirms_the_archive_dialog_at_widths_40_and_30() {
    for width in [40u16, 30u16] {
        let (mut ui, derived, tracking, catalog, notices, width, height) = confirm_scene(width);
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
        let footer_height =
            u16::try_from(agentlemancer_ui::render::footer_lines(&view, &ui, width).len())
                .unwrap_or(1)
                .min(height);
        let content_area = ratatui::layout::Rect::new(0, 0, width, height - footer_height);
        let (_body, keys_row) = agentlemancer_ui::render::overlay_layout(content_area);
        let row = keys_row.unwrap_or_else(|| panic!("no keys row drawn at width {width}"));

        let outcome = handle_mouse(
            left_click(YES_CLICK_COLUMN, row),
            &mut ui,
            &view,
            width,
            height,
        );

        match outcome {
            KeyOutcome::Act(Intent::ArchiveWorktree { folder, .. }) => {
                assert_eq!(folder, PathBuf::from("/w/proj-fix"), "width {width}");
            }
            other => {
                panic!("width {width}: a click on the drawn Yes-phrase must confirm: got {other:?}")
            }
        }
        assert_eq!(ui.overlay(), &Overlay::None, "width {width}");
    }
}

/// The No-phrase's own mirror — its last cell, wherever that lands for the real drawn text.
#[test]
fn a_click_on_the_drawn_no_phrase_declines_the_archive_dialog_at_widths_40_and_30() {
    for width in [40u16, 30u16] {
        let (mut ui, derived, tracking, catalog, notices, width, height) = confirm_scene(width);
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
        let footer_height =
            u16::try_from(agentlemancer_ui::render::footer_lines(&view, &ui, width).len())
                .unwrap_or(1)
                .min(height);
        let content_area = ratatui::layout::Rect::new(0, 0, width, height - footer_height);
        let (_body, keys_row) = agentlemancer_ui::render::overlay_layout(content_area);
        let row = keys_row.unwrap_or_else(|| panic!("no keys row drawn at width {width}"));
        let column = no_click_column(&no_default_text());

        let outcome = handle_mouse(left_click(column, row), &mut ui, &view, width, height);

        assert_eq!(
            outcome,
            KeyOutcome::Handled,
            "width {width}: a click on the drawn No-phrase must decline, never emit \
             Intent::ArchiveWorktree"
        );
        assert_eq!(ui.overlay(), &Overlay::None, "width {width}");
    }
}

/// F14-I1's own explicit demand: a click that lands where the screen drew **nothing** — the
/// three-space gap between the two phrases, the blank padding past the drawn text at a width
/// wider than the text itself, and the title row — must fire neither answer. `Ignored`, not a
/// guess. Both `40` and `MIN_WIDTH` `30` (`F14-I1`, this round): all three no-op cases are
/// proven at both widths, not only the wider one where a narrower hit-zone
/// regression could still slip through. At `30`, `no_default_text()` is exactly 30 cells — the
/// full text fits with no truncation and so leaves **no** blank padding past it; the
/// blank-padding sub-case is therefore only asserted where padding actually exists, per width,
/// rather than assumed at every width (a width where it does not hold is not this test's job to
/// invent one).
#[test]
fn a_click_on_a_blank_cell_in_the_confirm_dialog_is_a_no_op() {
    for width in [40u16, 30u16] {
        let (mut ui, derived, tracking, catalog, notices, width, height) = confirm_scene(width);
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
        let footer_height =
            u16::try_from(agentlemancer_ui::render::footer_lines(&view, &ui, width).len())
                .unwrap_or(1)
                .min(height);
        let content_area = ratatui::layout::Rect::new(0, 0, width, height - footer_height);
        let (_body, keys_row) = agentlemancer_ui::render::overlay_layout(content_area);
        let row = keys_row.unwrap_or_else(|| panic!("no keys row drawn at width {width}"));
        let text = no_default_text();

        // The separator gap itself, between the two phrases — present at every width, since the
        // full (untruncated) text is only 30 cells and both widths under test are `>= 30`.
        let on_the_gap = handle_mouse(
            left_click(gap_click_column(&text), row),
            &mut ui,
            &view,
            width,
            height,
        );
        assert_eq!(
            on_the_gap,
            KeyOutcome::Ignored,
            "width {width}: a click on the separator gap between the two phrases must fire \
             neither answer"
        );
        assert_eq!(
            ui.overlay(),
            &Overlay::Confirm(archive_confirmation()),
            "width {width}"
        );

        // Past the drawn text entirely: only meaningful where the row is wider than the text —
        // at `MIN_WIDTH` 30 the text fills the row exactly, so there is no blank cell to click.
        let past_the_text_column = u16::try_from(text.chars().count()).unwrap_or(width);
        if past_the_text_column < width {
            let past_the_text = handle_mouse(
                left_click(past_the_text_column, row),
                &mut ui,
                &view,
                width,
                height,
            );
            assert_eq!(
                past_the_text,
                KeyOutcome::Ignored,
                "width {width}: a click past the drawn text, in blank padding, must fire \
                 neither answer"
            );
            assert_eq!(
                ui.overlay(),
                &Overlay::Confirm(archive_confirmation()),
                "width {width}"
            );
        }

        // The title row, one row above the keys row — not the keys row at all.
        let on_the_title = handle_mouse(
            left_click(YES_CLICK_COLUMN, row - 1),
            &mut ui,
            &view,
            width,
            height,
        );
        assert_eq!(
            on_the_title,
            KeyOutcome::Ignored,
            "width {width}: a click on the dialog's title row must fire neither answer"
        );
        assert_eq!(
            ui.overlay(),
            &Overlay::Confirm(archive_confirmation()),
            "width {width}"
        );
    }
}
