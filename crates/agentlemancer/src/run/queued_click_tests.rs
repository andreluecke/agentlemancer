//! Arc 17 final F-1 and final-r2 F-1: a mouse event queued behind other input of the same batch
//! that changed what is drawn is hit-tested against the frame the screen actually showed when the
//! user clicked — the last frame drawn — never against a geometry the earlier input changed and no
//! frame has drawn yet; it acts only on a target still there, exactly as an unqueued click acts on
//! it. Input that changed nothing (a release, an unbound key) leaves the click unqueued.
//!
//! Every case goes through the real shell the way production does: one frame drawn
//! ([`draw_frame_into`], the run loop's [`Shell::draw_then_reconcile`]), then one batch of wakes
//! drained by a single [`Shell::serve`], then the next draw. Two Waiting Cards in S, where the
//! selected attention row grows a second line, so a selection change moves every row below it.
//!
//! Inline under `run` because it drives `Shell`'s private fields and methods.

use std::path::PathBuf;
use std::sync::mpsc;

use agentlemancer_core::domain::{
    CardId, CardState, Crypt, CryptId, CryptKind, HarnessKind, Placement, SessionId,
    SessionListing, Timestamp,
};
use agentlemancer_core::finder::FolderFacts;
use agentlemancer_core::plan::{
    Confirmation, ConfirmationDefault, ConfirmationReason, Intent, RepoRoot,
};
use agentlemancer_ui::{
    FinderPick, FinderReturn, FrameLayout, InfoSubject, KeyCode, KeyEvent, KeyModifiers,
    MouseButton, MouseEvent, MouseEventKind, Overlay, Row, Section, Selection, Shake, UiState,
};
use tempfile::TempDir;

use super::Shell;
use super::archive_undo_tests::shell_over;
use super::preview_lane_tests::draw_frame_into;
use crate::poll::Wake;
use crate::test_doubles::StubAdapter;

/// An S frame: the selected attention row is two lines whatever it says.
const S: (u16, u16) = (40, 24);

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn temp_dir() -> TempDir {
    TempDir::new().unwrap_or_else(|error| panic!("a temp dir must be creatable: {error:?}"))
}

/// The shell over two Raised, Waiting Cards `a` and `b`, with no pane — so a Call on either is
/// refused by name (`CallPaneNotVerified`) and shakes exactly the Card it was aimed at.
fn two_waiting(dir: &TempDir) -> Shell {
    let (a, b) = (id("a"), id("b"));
    let mut shell = shell_over(dir, &[&a, &b]);
    for card in &mut shell.derived.cards {
        card.state = CardState::Waiting;
        card.title = format!("agent {}", card.id.session.as_str());
    }
    shell
}

/// The attention rows as the frame about to be drawn places them, top to bottom: each row, its
/// first line and its height.
fn attention_rows(shell: &Shell) -> Vec<(Row, u16, u16)> {
    agentlemancer_ui::render::frame_at(&shell.ui_view(), &shell.ui, S.0, S.1)
        .list
        .placed
        .into_iter()
        .filter(|placed| matches!(placed.row, Row::AttentionCard { .. }))
        .map(|placed| (placed.row, placed.y, placed.lines))
        .collect()
}

/// Selects `row` and draws the frame the user then looks at; returns where both attention rows
/// are on that frame.
fn drawn_with(shell: &mut Shell, row: &Row) -> Vec<(Row, u16, u16)> {
    let selection = row
        .selection()
        .unwrap_or_else(|| panic!("an attention row is selectable: {row:?}"));
    shell.ui.select(selection);
    let placed = attention_rows(shell);
    assert_eq!(
        placed.len(),
        2,
        "both Cards draw an attention row: {placed:?}"
    );
    draw_frame_into(shell, S, false)
        .unwrap_or_else(|error| panic!("the test frame draws: {error:?}"));
    placed
}

/// Serves `batch` as one drained wake, exactly as the run loop does when input piles up behind a
/// slow wake: every wake is queued before `serve` drains them, and the frame is drawn only after.
fn serve_batch(shell: &mut Shell, batch: Vec<Wake>) {
    serve_batch_at(shell, S, batch);
}

/// [`serve_batch`] at the terminal size `size`.
fn serve_batch_at(shell: &mut Shell, size: (u16, u16), batch: Vec<Wake>) {
    let (wake, woken) = mpsc::channel();
    let mut batch = batch.into_iter();
    let first = batch
        .next()
        .unwrap_or_else(|| panic!("a batch has a first wake"));
    for queued in batch {
        wake.send(queued)
            .unwrap_or_else(|error| panic!("the wake channel is open: {error:?}"));
    }
    let _ = shell.serve(first, &woken, &|| Some(size));
    let _ = draw_frame_into(shell, size, false);
}

fn click(button: MouseButton, row: u16) -> Wake {
    Wake::Mouse(MouseEvent {
        kind: MouseEventKind::Down(button),
        column: 4,
        row,
        modifiers: KeyModifiers::NONE,
    })
}

fn card_of(row: &Row) -> CardId {
    row.card()
        .cloned()
        .unwrap_or_else(|| panic!("an attention row is a Card: {row:?}"))
}

/// The Card the batch's Call was aimed at, read from the shake its refusal started.
fn called(shell: &Shell) -> Option<CardId> {
    shell.ui.shake().and_then(Shake::card).cloned()
}

#[test]
fn a_right_click_queued_behind_a_selecting_click_calls_the_card_drawn_under_it() {
    let dir = temp_dir();
    let mut shell = two_waiting(&dir);
    let placed = attention_rows(&shell);
    // The lower row selected: the upper is one line, the lower two, directly below it.
    let drawn = drawn_with(&mut shell, &placed[1].0);
    let (upper, upper_y, upper_lines) = drawn[0].clone();
    let (lower, lower_y, _) = drawn[1].clone();
    assert_eq!((upper_lines, lower_y), (1, upper_y + 1), "{drawn:?}");

    // A left click selects the upper row (which grows into the line below it); a right click,
    // queued behind it before any frame shows that growth, lands on the lower row as drawn.
    serve_batch(
        &mut shell,
        vec![
            click(MouseButton::Left, upper_y),
            click(MouseButton::Right, lower_y),
        ],
    );

    assert_eq!(
        called(&shell),
        Some(card_of(&lower)),
        "the right click Calls the Card drawn where it landed, never {:?}",
        card_of(&upper)
    );
    assert_eq!(shell.ui.selection(), lower.selection().as_ref());
}

#[test]
fn a_click_queued_behind_j_acts_on_the_row_the_screen_showed() {
    let dir = temp_dir();
    let mut shell = two_waiting(&dir);
    let placed = attention_rows(&shell);
    // The upper row selected: its second line is drawn directly above the lower row.
    let drawn = drawn_with(&mut shell, &placed[0].0);
    let (upper, upper_y, upper_lines) = drawn[0].clone();
    let (lower, _, _) = drawn[1].clone();
    assert_eq!(upper_lines, 2, "{drawn:?}");

    // `j` moves the selection down (the upper row shrinks, the lower grows into its old line);
    // the right click queued behind it was aimed at the upper row's drawn second line.
    serve_batch(
        &mut shell,
        vec![
            Wake::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)),
            click(MouseButton::Right, upper_y + 1),
        ],
    );

    assert_eq!(
        called(&shell),
        Some(card_of(&upper)),
        "the right click Calls the Card drawn where it landed, never {:?}",
        card_of(&lower)
    );
    assert_eq!(shell.ui.selection(), upper.selection().as_ref());
}

#[test]
fn a_click_queued_behind_the_key_that_closed_an_overlay_lands_on_the_overlay_drawn() {
    let dir = temp_dir();
    let mut shell = two_waiting(&dir);
    let placed = attention_rows(&shell);
    let drawn = drawn_with(&mut shell, &placed[0].0);
    let (upper, _, _) = drawn[0].clone();
    let (lower, lower_y, _) = drawn[1].clone();
    // `?` opens the key map, which covers the list on the frame the user then sees.
    serve_batch(
        &mut shell,
        vec![Wake::Key(KeyEvent::new(
            KeyCode::Char('?'),
            KeyModifiers::NONE,
        ))],
    );
    assert!(matches!(shell.ui.overlay(), Overlay::Help), "`?` opened it");

    // `esc` closes it; a right click queued behind it landed on the key map's text, not on the
    // row the list draws there once it is gone.
    serve_batch(
        &mut shell,
        vec![
            Wake::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            click(MouseButton::Right, lower_y),
        ],
    );

    assert!(matches!(shell.ui.overlay(), Overlay::None), "esc closed it");
    assert_eq!(called(&shell), None, "nothing was Called");
    assert_eq!(
        shell.ui.selection(),
        upper.selection().as_ref(),
        "the selection stays where it was, never {:?}",
        card_of(&lower)
    );
}

// ---------------------------------------------------------------------------------------------
// final-r2 F-1: input that changed nothing does not make a queued click "behind" anything, and
// a queued click on an overlay still drawn the same acts exactly as it would have unqueued.
// ---------------------------------------------------------------------------------------------

/// A large frame: the capped list beside the detail pane's curated detail (`ADR-0037`), the
/// full-screen Finder.
const L: (u16, u16) = (161, 40);

fn key(code: KeyCode) -> Wake {
    Wake::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn mouse(kind: MouseEventKind, column: u16, row: u16, modifiers: KeyModifiers) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers,
    }
}

fn left(column: u16, row: u16) -> MouseEvent {
    mouse(
        MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        KeyModifiers::NONE,
    )
}

/// [`two_waiting`] in the project they live in (so the list draws its header), with `a`
/// selected and the Catalog the Finder opens over: `a` the newer of the two, its first row.
fn scene(dir: &TempDir) -> Shell {
    let mut shell = two_waiting(dir);
    shell.derived.crypts = vec![Crypt {
        id: CryptId::new(PathBuf::from("/w/proj")),
        title: "proj".to_owned(),
        kind: CryptKind::Folder,
        hidden: false,
        chambers: Vec::new(),
        cards: vec![id("a"), id("b")],
    }];
    let listing = |session: &str, ago: i64| SessionListing {
        id: id(session),
        title: format!("agent {session}"),
        title_is_derived: false,
        folder: PathBuf::from("/w/proj"),
        last_active: Some(Timestamp::new(crate::clock::now().as_millis() - ago)),
    };
    shell.ports.adapters = vec![Box::new(
        StubAdapter::new(HarnessKind::ClaudeCode)
            .with_sessions(vec![listing("a", 60_000), listing("b", 120_000)]),
    )];
    shell
        .ui
        .select(Selection::Attention(id("a"), Section::NeedsYou));
    shell
}

/// Draws the frame the user then looks at, at `size`, and returns its layout.
fn draw_at(shell: &mut Shell, size: (u16, u16)) -> FrameLayout {
    draw_frame_into(shell, size, false)
        .unwrap_or_else(|error| panic!("the test frame draws: {error:?}"));
    agentlemancer_ui::render::frame_at(&shell.ui_view(), &shell.ui, size.0, size.1)
}

/// A click gesture found on the frame drawn: the shell as it drew it, and that frame's layout.
type Gesture = fn(&Shell, &FrameLayout) -> MouseEvent;

/// The cell `text` starts at on `drawn`, the frame `shell` drew, top line first — searched in
/// the list column, or the full-screen Finder's table, never in a detail pane beside it.
fn drawn_cell(shell: &Shell, drawn: &FrameLayout, text: &str) -> (u16, u16) {
    let (width, height) = (drawn.area.width, drawn.area.height);
    let left_part = drawn
        .finder
        .as_ref()
        .map_or_else(|| drawn.layout.list(), |wide| wide.table);
    let columns = usize::from(left_part.x + left_part.width);
    let lines = agentlemancer_ui::frame_lines(&shell.ui_view(), &shell.ui, width, height);
    lines
        .iter()
        .enumerate()
        .find_map(|(row, line)| {
            let shown: String = line.chars().take(columns).collect();
            shown.find(text).map(|byte| {
                let column = shown[..byte].chars().count();
                (
                    u16::try_from(column).unwrap_or(u16::MAX),
                    u16::try_from(row).unwrap_or(u16::MAX),
                )
            })
        })
        .unwrap_or_else(|| panic!("{text:?} is drawn: {lines:#?}"))
}

/// A right click on `b`'s drawn row.
fn right_on_b(shell: &Shell, drawn: &FrameLayout) -> MouseEvent {
    let (column, row) = drawn_cell(shell, drawn, "agent b");
    mouse(
        MouseEventKind::Down(MouseButton::Right),
        column,
        row,
        KeyModifiers::NONE,
    )
}

/// A ctrl+left click on `b`'s drawn row.
fn ctrl_left_on_b(shell: &Shell, drawn: &FrameLayout) -> MouseEvent {
    let (column, row) = drawn_cell(shell, drawn, "agent b");
    mouse(
        MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        KeyModifiers::CONTROL,
    )
}

/// The full-screen or narrow Finder's `✕`, on its title line.
fn finder_close(frame: &FrameLayout) -> MouseEvent {
    let table = frame
        .finder
        .as_ref()
        .map_or(frame.content, |wide| wide.table);
    let column = (0..table.width)
        .find(|column| agentlemancer_ui::render::finder_close_at(table.width, *column))
        .unwrap_or_else(|| panic!("the Finder draws its close button: {frame:#?}"));
    left(table.x + column, table.y)
}

/// Opens the Finder with `f` and draws it at `size`.
fn open_finder(shell: &mut Shell, size: (u16, u16)) -> FrameLayout {
    serve_batch_at(shell, size, vec![key(KeyCode::Char('f'))]);
    assert!(
        matches!(shell.ui.overlay(), Overlay::Finder { .. }),
        "`f` opened the Finder"
    );
    draw_at(shell, size)
}

/// A Superseded-Resurrect confirmation about `a`: its Yes is an Intent the planner refuses by
/// name (`a` is not Dead), so a Yes shows as `a` shaking.
fn confirm_about_a() -> Confirmation {
    Confirmation {
        on_confirm: Intent::Resurrect {
            card: id("a"),
            placement: Placement::SplitRight,
            confirmed: true,
        },
        reason: ConfirmationReason::ResurrectSuperseded {
            card: id("a"),
            title: "agent a".to_owned(),
        },
        default: ConfirmationDefault::Yes,
    }
}

/// The drawn confirmation's Yes and No, as clicks.
fn confirm_answers(shell: &Shell, frame: &FrameLayout) -> (MouseEvent, MouseEvent) {
    let Some((yes, no)) = agentlemancer_ui::render::confirm_key_zones(
        frame.content,
        ConfirmationDefault::Yes,
        shell.ui.words(),
    ) else {
        panic!("the confirmation draws its answers: {frame:#?}");
    };
    (left(yes.x, yes.y), left(no.x, no.y))
}

#[test]
fn an_ignored_release_does_not_stop_a_queued_click_on_the_finders_close_button() {
    let dir = temp_dir();
    let mut shell = scene(&dir);
    let drawn = open_finder(&mut shell, S);
    let close = finder_close(&drawn);
    let release = mouse(
        MouseEventKind::Up(MouseButton::Left),
        close.column,
        close.row,
        KeyModifiers::NONE,
    );

    serve_batch(&mut shell, vec![Wake::Mouse(release), Wake::Mouse(close)]);

    assert_eq!(
        shell.ui.overlay(),
        &Overlay::None,
        "the ✕ closed the Finder"
    );
}

#[test]
fn an_unbound_key_does_not_stop_a_queued_click_on_the_confirmations_answers() {
    for answer_yes in [false, true] {
        let dir = temp_dir();
        let mut shell = scene(&dir);
        shell.ui.arm_confirmation(confirm_about_a());
        let drawn = draw_at(&mut shell, S);
        let (yes, no) = confirm_answers(&shell, &drawn);
        let answer = if answer_yes { yes } else { no };

        serve_batch(
            &mut shell,
            vec![key(KeyCode::Char('w')), Wake::Mouse(answer)],
        );

        assert_eq!(shell.ui.overlay(), &Overlay::None, "answered: {answer_yes}");
        assert_eq!(
            called(&shell),
            answer_yes.then(|| id("a")),
            "Yes acts, No cancels"
        );
    }
}

/// One queued gesture whose target the earlier input left exactly as drawn: in one shell the
/// batch `[earlier, gesture]`; in a second, identical shell `earlier` alone, its frame drawn, then
/// `gesture` — the ordinary path. Both end in the same state. `earlier` must change what the UI
/// holds (or the queued gesture would take the ordinary path itself). Returns the second shell's
/// state between the two batches and after, for the case to say what the gesture did.
fn queued_acts_as_unqueued(
    size: (u16, u16),
    set_up: fn(&mut Shell, (u16, u16)),
    earlier: &Wake,
    gesture: Gesture,
) -> (UiState, UiState) {
    let (queued_dir, unqueued_dir) = (temp_dir(), temp_dir());
    let (mut queued, mut unqueued) = (scene(&queued_dir), scene(&unqueued_dir));
    set_up(&mut queued, size);
    set_up(&mut unqueued, size);
    let drawn = draw_at(&mut queued, size);
    let _ = draw_at(&mut unqueued, size);
    let event = gesture(&queued, &drawn);
    let before = unqueued.ui.clone();

    serve_batch_at(&mut queued, size, vec![earlier.clone(), Wake::Mouse(event)]);
    serve_batch_at(&mut unqueued, size, vec![earlier.clone()]);
    let between = unqueued.ui.clone();
    assert_ne!(before, between, "{earlier:?} changes what the UI holds");
    serve_batch_at(&mut unqueued, size, vec![Wake::Mouse(event)]);

    assert_eq!(queued.ui, unqueued.ui, "{event:?} behind {earlier:?}");
    assert_eq!(
        queued.tracking, unqueued.tracking,
        "{event:?} behind {earlier:?}"
    );
    (between, unqueued.ui)
}

/// Nothing beyond [`scene`]: the bare list with `a` selected.
fn bare(_: &mut Shell, _: (u16, u16)) {}

/// [`scene`] with the Finder open.
fn in_finder(shell: &mut Shell, size: (u16, u16)) {
    let _ = open_finder(shell, size);
}

#[test]
fn a_queued_list_gesture_on_an_unchanged_target_acts_exactly_as_unqueued() {
    // `c` on `a`, which has no pane: refused by name — `a` shakes and the footer says why, and
    // nothing on the list moves.
    let refused_call = key(KeyCode::Char('c'));
    let on_b = |shell: &Shell, drawn: &FrameLayout| {
        let (column, row) = drawn_cell(shell, drawn, "agent b");
        left(column, row)
    };
    let (between, after) = queued_acts_as_unqueued(S, bare, &refused_call, on_b);
    assert_eq!(
        after.selection(),
        Some(&Selection::Attention(id("b"), Section::NeedsYou)),
        "a left click selects b"
    );
    assert_ne!(between, after);

    for arrive in [right_on_b as Gesture, ctrl_left_on_b] {
        let (_, after) = queued_acts_as_unqueued(S, bare, &refused_call, arrive);
        assert_eq!(
            after.shake().and_then(Shake::card),
            Some(&id("b")),
            "the Call on b is refused by name"
        );
    }

    let header = |shell: &Shell, drawn: &FrameLayout| {
        let (column, row) = drawn_cell(shell, drawn, "proj");
        left(column, row)
    };
    let (_, after) = queued_acts_as_unqueued(S, bare, &refused_call, header);
    assert_eq!(
        after.selection(),
        Some(&Selection::Crypt(CryptId::new(PathBuf::from("/w/proj")))),
        "the header is selected and folded"
    );

    // The footer is text, not a button, queued or not.
    let footer = |_: &Shell, drawn: &FrameLayout| left(1, drawn.footer.y);
    let (between, after) = queued_acts_as_unqueued(S, bare, &refused_call, footer);
    assert_eq!(between, after, "a click on the footer does nothing");
}

#[test]
fn a_queued_click_on_an_unchanged_action_label_acts_exactly_as_unqueued() {
    let refused_call = key(KeyCode::Char('c'));
    let label = |_: &Shell, drawn: &FrameLayout| {
        let Some(zone) = drawn
            .detail
            .as_ref()
            .and_then(|detail| detail.action_zones.last())
        else {
            panic!("a's pane offers actions: {drawn:#?}");
        };
        left(zone.area.x, zone.area.y)
    };
    let (between, after) = queued_acts_as_unqueued(L, bare, &refused_call, label);
    assert_ne!(between, after, "the label's key did something");
}

#[test]
fn a_queued_click_on_an_unchanged_finder_target_acts_exactly_as_unqueued() {
    for size in [S, L] {
        // `↓` moves the Finder's selection from `a` to `b`; the rows stay where they were.
        let down = key(KeyCode::Down);
        let row_a = |shell: &Shell, drawn: &FrameLayout| {
            let (column, row) = drawn_cell(shell, drawn, "agent a");
            left(column, row)
        };
        let (between, after) = queued_acts_as_unqueued(size, in_finder, &down, row_a);
        assert!(
            matches!(
                between.overlay(),
                Overlay::Finder { selected: Some(FinderPick::Session(card)), .. } if *card == id("b")
            ),
            "{size:?}: {:?}",
            between.overlay()
        );
        assert!(
            matches!(
                after.overlay(),
                Overlay::Finder { selected: Some(FinderPick::Session(card)), .. } if *card == id("a")
            ),
            "{size:?}: the click selected a: {:?}",
            after.overlay()
        );

        // The `✕` is the same `✕` whatever the Finder lists: behind `↓`, or behind a typed
        // letter that changed every row.
        for earlier in [down.clone(), key(KeyCode::Char('z'))] {
            let (_, after) =
                queued_acts_as_unqueued(size, in_finder, &earlier, |_, drawn| finder_close(drawn));
            assert_eq!(after.overlay(), &Overlay::None, "{size:?} {earlier:?}");
        }
    }
}

#[test]
fn a_queued_click_on_a_finder_row_behind_a_query_change_does_nothing() {
    for size in [S, L] {
        let dir = temp_dir();
        let mut shell = scene(&dir);
        let drawn = open_finder(&mut shell, size);
        let (column, row) = drawn_cell(&shell, &drawn, "agent b");
        let typed_dir = temp_dir();
        let mut typed = scene(&typed_dir);
        let _ = open_finder(&mut typed, size);
        serve_batch_at(&mut typed, size, vec![key(KeyCode::Char('a'))]);

        // `a` changes the query, so the rows drawn are not the rows it lists now; the click
        // queued behind it was aimed at b's drawn row.
        serve_batch_at(
            &mut shell,
            size,
            vec![key(KeyCode::Char('a')), Wake::Mouse(left(column, row))],
        );

        assert_eq!(shell.ui, typed.ui, "{size:?}: the click did nothing");
    }
}

#[test]
fn a_queued_click_on_a_finder_or_confirmation_already_closed_does_nothing() {
    let dir = temp_dir();
    let mut shell = scene(&dir);
    let drawn = open_finder(&mut shell, S);
    let (column, row) = drawn_cell(&shell, &drawn, "agent b");
    serve_batch(
        &mut shell,
        vec![
            key(KeyCode::Esc),
            Wake::Mouse(left(column, row)),
            Wake::Mouse(finder_close(&drawn)),
        ],
    );
    assert_eq!(shell.ui.overlay(), &Overlay::None);
    assert_eq!(
        shell.ui.selection(),
        Some(&Selection::Attention(id("a"), Section::NeedsYou)),
        "neither click landed on the list the Finder covered"
    );

    let dir = temp_dir();
    let mut shell = scene(&dir);
    shell.ui.arm_confirmation(confirm_about_a());
    let drawn = draw_at(&mut shell, S);
    let (yes, _) = confirm_answers(&shell, &drawn);
    serve_batch(&mut shell, vec![key(KeyCode::Char('n')), Wake::Mouse(yes)]);
    assert_eq!(shell.ui.overlay(), &Overlay::None);
    assert_eq!(
        called(&shell),
        None,
        "the Yes of a dialog `n` closed acts on nothing"
    );
    assert_eq!(
        shell.ui.selection(),
        Some(&Selection::Attention(id("a"), Section::NeedsYou))
    );
}

// ---------------------------------------------------------------------------------------------
// final-r3: a queued click on the Finder resolves against the rows, the sort control and the
// detail pane as drawn — never against rows the current facts would rank there now.
// ---------------------------------------------------------------------------------------------

/// [`scene`], with `b` listed in a folder of its own, `/w/other`: a fact about that folder ranks
/// `b` alone.
fn scene_apart(dir: &TempDir) -> Shell {
    let mut shell = scene(dir);
    let listing = |session: &str, folder: &str, ago: i64| SessionListing {
        id: id(session),
        title: format!("agent {session}"),
        title_is_derived: false,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(crate::clock::now().as_millis() - ago)),
    };
    shell.ports.adapters = vec![Box::new(
        StubAdapter::new(HarnessKind::ClaudeCode).with_sessions(vec![
            listing("a", "/w/proj", 60_000),
            listing("b", "/w/other", 120_000),
        ]),
    )];
    shell
}

/// Opens the Finder and types `w`: both rows are kept by their folders, `a` — the newer — first.
fn on_query_w(shell: &mut Shell, size: (u16, u16)) {
    let _ = open_finder(shell, size);
    serve_batch_at(shell, size, vec![key(KeyCode::Char('w'))]);
}

/// Records, unpublished, that `/w/other` lies in a repository named `w`: once published, the
/// query `w` ranks `b` by it, ahead of `a`.
///
/// `#[cfg(test)]` on the item itself, though the whole module is test-only: the source-level net
/// in `tests/snapshot_installation_spelling.rs` reads every file under `src/` and counts the
/// production `.record(` calls with each `#[cfg(test)]` item removed — and this file's own
/// module attribute stands in `run.rs`, where that net cannot see it from here.
#[cfg(test)]
fn record_pending_fact(shell: &mut Shell) {
    shell.catalog.enrichment.record(
        PathBuf::from("/w/other"),
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::Root(PathBuf::from("/w/w")),
        },
    );
}

/// The frame line `text` starts on in the frame `shell` would draw now at `size`.
fn line_now(shell: &Shell, size: (u16, u16), text: &str) -> u16 {
    let now = agentlemancer_ui::render::frame_at(&shell.ui_view(), &shell.ui, size.0, size.1);
    drawn_cell(shell, &now, text).1
}

#[test]
fn a_queued_click_on_a_drawn_finder_row_selects_its_session_after_published_facts_reorder_it() {
    for size in [S, L] {
        for accept in [KeyCode::Right, KeyCode::Tab] {
            let dir = temp_dir();
            let mut shell = scene_apart(&dir);
            on_query_w(&mut shell, size);
            let drawn = draw_at(&mut shell, size);
            let (column, row) = drawn_cell(&shell, &drawn, "agent a");
            assert!(
                row < drawn_cell(&shell, &drawn, "agent b").1,
                "{size:?}: a, the newer, is drawn first"
            );
            record_pending_fact(&mut shell);

            // `→`/`tab` publishes the pending fact (it may change what the query selects) and,
            // with no ghost to accept, does nothing else; the click behind it was aimed at a.
            serve_batch_at(
                &mut shell,
                size,
                vec![key(accept), Wake::Mouse(left(column, row))],
            );

            assert!(
                line_now(&shell, size, "agent b") < line_now(&shell, size, "agent a"),
                "{size:?} {accept:?}: the published fact put b first"
            );
            assert!(
                matches!(
                    shell.ui.overlay(),
                    Overlay::Finder { query, selected: Some(FinderPick::Session(card)), .. }
                        if query == "w" && *card == id("a")
                ),
                "{size:?} {accept:?}: the click selects a, the Session drawn there: {:?}",
                shell.ui.overlay()
            );
        }
    }
}

/// One queued gesture whose target the earlier input replaced: in one shell the batch
/// `[earlier, gesture]`, in a second identical shell `earlier` alone — both end in the same
/// state. `earlier` must change what the UI holds, so the gesture is judged as drawn.
fn queued_does_nothing(
    size: (u16, u16),
    set_up: fn(&mut Shell, (u16, u16)),
    earlier: &Wake,
    gesture: Gesture,
) {
    let (queued_dir, alone_dir) = (temp_dir(), temp_dir());
    let (mut queued, mut alone) = (scene(&queued_dir), scene(&alone_dir));
    set_up(&mut queued, size);
    set_up(&mut alone, size);
    let drawn = draw_at(&mut queued, size);
    let _ = draw_at(&mut alone, size);
    let event = gesture(&queued, &drawn);
    let before = alone.ui.clone();

    serve_batch_at(&mut queued, size, vec![earlier.clone(), Wake::Mouse(event)]);
    serve_batch_at(&mut alone, size, vec![earlier.clone()]);

    assert_ne!(before, alone.ui, "{earlier:?} changes what the UI holds");
    assert_eq!(
        queued.ui, alone.ui,
        "{event:?} behind {earlier:?} did nothing"
    );
    assert_eq!(queued.tracking, alone.tracking);
}

/// Opens the Finder and types `a`: free text, so the sort indicator is drawn; both rows match,
/// `a` — the newer — selected.
fn on_query_a(shell: &mut Shell, size: (u16, u16)) {
    let _ = open_finder(shell, size);
    serve_batch_at(shell, size, vec![key(KeyCode::Char('a'))]);
}

/// A click on the drawn sort indicator's word, on the Finder's title line.
fn sort_control(shell: &Shell, drawn: &FrameLayout) -> MouseEvent {
    let word = agentlemancer_ui::render::finder_sort_text(shell.ui.finder_sort(), shell.ui.words());
    let (column, row) = drawn_cell(shell, drawn, word);
    assert_eq!(
        row, drawn.content.y,
        "the sort indicator is on the title line"
    );
    left(column, row)
}

/// A click on the full-screen Finder detail pane's heading.
fn pane_heading(_: &Shell, drawn: &FrameLayout) -> MouseEvent {
    let Some(detail) = drawn.finder.as_ref().and_then(|wide| wide.detail.as_ref()) else {
        panic!("the full-screen Finder draws its pane: {drawn:#?}");
    };
    left(detail.heading.x, detail.heading.y)
}

fn ctrl(ch: char) -> Wake {
    Wake::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
}

#[test]
fn a_queued_click_on_the_finders_sort_control_toggles_the_order_it_showed_and_no_other() {
    for size in [S, L] {
        // `↓` moves the selection; the listing and its order are as drawn.
        let (between, after) =
            queued_acts_as_unqueued(size, on_query_a, &key(KeyCode::Down), sort_control);
        assert_ne!(
            between.finder_sort(),
            after.finder_sort(),
            "{size:?}: the click toggled the order"
        );

        // `ctrl-s` already changed the order the control showed; a typed letter changed what
        // the Finder lists.
        for earlier in [ctrl('s'), key(KeyCode::Char('g'))] {
            queued_does_nothing(size, on_query_a, &earlier, sort_control);
        }
    }
}

#[test]
fn a_queued_click_on_the_finder_panes_heading_opens_every_fact_of_the_row_it_described() {
    // A typed letter keeps `a` selected and described; the heading drawn was a's.
    let (between, after) =
        queued_acts_as_unqueued(L, on_query_a, &key(KeyCode::Char('g')), pane_heading);
    assert_eq!(
        after.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Finder(FinderPick::Session(id("a"))),
            scroll: 0,
            back: Some(FinderReturn {
                query: "ag".to_owned(),
                selected: Some(FinderPick::Session(id("a"))),
                scope: None,
                sort: between.finder_sort(),
            }),
        }
    );

    // `↓` moved the pane to b: the heading drawn described a.
    queued_does_nothing(L, on_query_a, &key(KeyCode::Down), pane_heading);
}
