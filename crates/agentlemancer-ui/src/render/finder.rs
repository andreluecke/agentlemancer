//! Drawing the Finder: its two-line cards, the wide table, the armed banner and target picker, and
//! the query line with its token colours.

use agentlemancer_core::domain::{CardState, CryptKindTag, PaneId};
use agentlemancer_core::finder::{
    FacetKey, FinderSort, Query, TokenRole, ghost, hint_key, hint_values, tokenize,
};
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use super::{
    Column, FinderLayout, FrameLayout, HIDDEN_MARK, TitleLine, card_tint, cell_width, cockpit,
    draw_pane_row, draw_styled_line, frame_layout, inert, overlay_layout, selection_tint,
    shake_for, shaken_bounds, state_label_style, truncate,
};
use crate::catalog::{FinderBadge, FinderCard, FinderCrypt, FinderItem, FinderPick, FinderScope};
use crate::state::{Armed, Overlay, TargetMode, UiState};
use crate::theme::{
    Badge, Glyphs, RoleName, SELECTION_BLANK, Structure, Theme, age_tag, badge_word,
    harness_symbol, state_label_in,
};
use crate::view::{UiView, chamber_label, crypt_title};

// ---- the Finder's two-line cards ---------------------------------------------------------------

/// One Finder card's body-relative row span, laid out by [`finder_rows`] — the shared unit
/// [`draw_finder`] draws from and the frame's narrow Finder rows ([`FrameLayout::finder_cards`],
/// which clicks hit-test against) are laid out by (module doc, "Shared with
/// mouse hit-testing"), mirroring [`VisibleRow`](super::VisibleRow) for the sidebar's own list.
#[derive(Debug, Clone, Copy)]
pub(super) struct FinderRow {
    /// This card's index into the (already query-and-scope-filtered) card list
    /// [`CatalogView::finder_cards`](crate::catalog::CatalogView::finder_cards) returned.
    pub(super) index: usize,
    /// The body-relative row its title line starts on; its state line is always `y + 1`.
    pub(super) y: u16,
}

/// Lays out Finder cards `start..cards_len` inside a body `height` rows tall, stopping the
/// instant a card's two lines would not both fit — a card is drawn whole or not at all, the
/// whole-row fit [`visible_rows`](super::visible_rows) keeps for the list's rows. Row `0` is
/// always the query input
/// line (drawn by [`draw_finder`] itself, never by this function), so the first card's own `y` is
/// `1` at the earliest. Unlike the list, whose rows are one line except a grown selected row
/// ([`ListLayout::heights`](super::ListLayout::heights)), every narrow-Finder entry costs exactly
/// two lines.
///
/// The single computation [`draw_finder`] and [`FrameLayout::finder_cards`] both walk, so a click
/// can never
/// select a Session the screen did not draw there.
pub(super) fn finder_rows(cards_len: usize, start: usize, height: u16) -> Vec<FinderRow> {
    let mut result = Vec::new();
    let mut y: u16 = 1;
    for index in start..cards_len {
        let Some(next) = y.checked_add(2) else {
            break;
        };
        if next > height {
            break;
        }
        result.push(FinderRow { index, y });
        y = next;
    }
    result
}

/// The first Finder row the viewport shows, so the selected one is fully visible — the Finder's
/// own [`first_visible_row`](super::first_visible_row), mirrored: the **smallest** start from
/// which the selected row still
/// fits whole inside `height`. `0` when there is no selection, when it names no row in `items`,
/// or when `items` is empty.
///
/// Every row — a Session's card or a hidden project's — costs exactly two lines and row `0` is
/// always the query line (`finder_rows`'s own contract), so the available space is `height` minus
/// one: derived fresh from `items`, `selected`, and `height` every frame, never a remembered
/// offset that could go stale behind a re-filtered Catalog.
#[must_use]
pub fn first_visible_finder_card(
    items: &[FinderItem],
    selected: Option<&FinderPick>,
    height: u16,
) -> usize {
    let Some(selected_index) =
        selected.and_then(|pick| items.iter().position(|item| item.is(pick)))
    else {
        return 0;
    };
    let available = height.saturating_sub(1);
    let mut start = selected_index;
    let mut used: u16 = 2;
    while start > 0 {
        let Some(next_used) = used.checked_add(2) else {
            break;
        };
        if next_used > available {
            break;
        }
        used = next_used;
        start -= 1;
    }
    start
}

/// How many rows the Finder's own body gets in a terminal `width` × `height` — the height
/// [`visible_finder_cards`] must be given.
///
/// **It takes the same inputs [`draw`](super::draw) does, and computes the same two steps, by
/// calling them.** The footer is not a fixed line: it grows to fit its own text, up to
/// [`FOOTER_MAX_LINES`](super::FOOTER_MAX_LINES), and
/// how many lines that turns out to be depends on the notices, the flash, the vocabulary and the
/// width. So a body height derived from the terminal height alone is wrong by one to three rows —
/// which is one or two whole Finder cards, and was measured as two rows planned for probing
/// against one row actually drawn. The shell asks for the number the renderer *used*, never a
/// number that looks like it.
///
/// A `u16` in and a `u16` out, deliberately: the shell needs this to decide which rows are worth a
/// probe (`ADR-0016`), and **no ratatui type crosses this crate's line** (`lib.rs`'s deviation 4).
///
/// **Armed-aware since `ADR-0017` (R1).** An armed banner costs the body its last row and the pane
/// picker takes the body outright, so a height computed from the footer alone was one row too
/// generous while armed and wholly imaginary while picking — the shell planned probes against rows
/// nobody drew, and anchored a scroll against a list that was not on screen. This function's own
/// doc has always promised "the number the renderer *used*, never a number that looks like it";
/// these two states are what it costs to keep that true.
#[must_use]
pub fn finder_body_height(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> u16 {
    if width == 0 || height == 0 {
        return 0;
    }
    finder_body_height_in(ui, &frame_layout(view, ui, Rect::new(0, 0, width, height)))
}

/// [`finder_body_height`] in `frame`, the current state's one geometry (R22).
fn finder_body_height_in(ui: &UiState, frame: &FrameLayout) -> u16 {
    let whole_body = overlay_layout(
        frame
            .finder
            .as_ref()
            .map_or(frame.content, |wide| wide.table),
    )
    .0;
    // The picker draws the pane list into the whole body and **no Finder rows at all**, so the
    // honest number of drawn rows is zero (`draw_finder`'s own early return).
    if matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. })) {
        return 0;
    }
    // `draw_finder`'s own third line, called rather than copied.
    finder_banner_row(whole_body, ui.armed().is_some()).0.height
}

/// The Finder rows **currently drawn**, in screen order — the exact rows `draw_finder` put on
/// screen for this `selected` and `height`, as the narrow Finder draws them: two lines each.
///
/// The shell's own input to `ADR-0016`'s budgeted enrichment goes through [`drawn_finder_items`],
/// which answers for the full-screen Finder's one-line rows too; this is its narrow half, a pure
/// function of a height.
#[must_use]
pub fn visible_finder_cards<'a>(
    items: &'a [FinderItem],
    selected: Option<&FinderPick>,
    height: u16,
) -> Vec<&'a FinderItem> {
    let start = first_visible_finder_card(items, selected, height);
    finder_rows(items.len(), start, height)
        .into_iter()
        .map(|row| &items[row.index])
        .collect()
}

/// The Finder rows **drawn** in a `width` × `height` frame of the current state, in screen order
/// — the shell's input to `ADR-0016`'s budgeted enrichment: only rows a user can see are worth a
/// process spawn, and "a user can see it" is a layout question this module is the only honest
/// answer to. Read from the frame's one geometry ([`frame_layout`], R22) and its one
/// ranking ([`FrameLayout::finder_items`]): the full-screen Finder's table rows
/// ([`FinderLayout::rows`]) at or above [`COCKPIT_WIDTH`](super::COCKPIT_WIDTH), the narrow
/// Finder's two-line rows
/// ([`FrameLayout::finder_cards`]) below it. Empty when no Finder is open, the Catalog is not
/// loaded or the pane picker covers the rows.
#[must_use]
pub fn drawn_finder_items(
    view: &UiView<'_>,
    ui: &UiState,
    width: u16,
    height: u16,
) -> Vec<FinderItem> {
    if width == 0 || height == 0 || !matches!(ui.overlay(), Overlay::Finder { .. }) {
        return Vec::new();
    }
    let frame = frame_layout(view, ui, Rect::new(0, 0, width, height));
    let placed = frame
        .finder
        .as_ref()
        .map_or(&frame.finder_cards, |wide| &wide.rows);
    placed
        .iter()
        .filter_map(|(pick, _)| {
            frame
                .finder_items
                .iter()
                .find(|item| item.is(pick))
                .cloned()
        })
        .collect()
}

/// The close button that closes the Finder, drawn at the top-right of its title line (row 0) —
/// the mouse's own path to what a bare `esc` already does in the Finder (`close_overlay`,
/// unconditionally, scoped or not — `agentlemancer_ui::input`'s own `handle_finder`).
///
/// Spelled in the live [`Glyphs`] tier ([`Structure::FinderClose`]: `✕` in the unicode and
/// nerdfont tiers, `x` in ascii) — the ascii tier's escape hatch is real, not merely documented,
/// because [`Structure::FinderClose`] is exactly one cell in every tier
/// ([`Structure::cells`]'s own contract), so [`finder_close_column`] stays width-pure without
/// ever holding a [`Glyphs`] value to agree with what is actually drawn.
const FINDER_CLOSE_WIDTH: u16 = 1;

/// Where the Finder's close button sits on its title line, if it fits at all — the shared layout
/// [`draw_finder_title`] (drawing) and [`finder_close_at`] (hit-testing) both call, so a click can
/// never close something the screen did not draw there (module doc, "Shared with mouse
/// hit-testing").
///
/// `None` below two cells: one for the button itself, and at least one left over for `find`,
/// which must never be crowded off its own title line by a button that outlives it. At
/// [`MIN_WIDTH`](super::MIN_WIDTH) and above there is always room for both.
pub(super) fn finder_close_column(width: u16) -> Option<u16> {
    if width < FINDER_CLOSE_WIDTH.saturating_add(1) {
        return None;
    }
    Some(width - FINDER_CLOSE_WIDTH)
}

/// Whether a click at `column` on the Finder's title line (row 0) names the Finder's close button
/// — the pure half of that click, resolved against the exact column `draw_finder_title` would
/// draw it at for this `width`, so a click can never close something the screen did not show
/// there. The caller (`finder_target`) is what turns `true` into the same [`KeyOutcome`](crate::input::KeyOutcome) `esc` produces.
#[must_use]
pub fn finder_close_at(width: u16, column: u16) -> bool {
    finder_close_column(width) == Some(column)
}

/// The Finder's own title line (row 0): `find`, plus — only when the Finder is **scoped**
/// (CONTEXT.md "Finder": "the scope is named in its title line") — the same neon tag
/// [`draw_crypt_header`](super::draw_crypt_header) draws for that Crypt (the scope's own decided
/// title, on the colour
/// [`Theme::tag_for`] hashes it to, closed by [`Structure::CryptTagEdge`]) — and, whenever there
/// is a cell to spare for it beside that text, [`Structure::FinderClose`] at the line's own
/// right edge ([`finder_close_column`]).
///
/// [`overlay_layout`] still owns *where* row 0 is (mouse hit-testing depends on that being
/// unchanged); this owns only what is drawn on it. The close button's own column is reserved
/// **before** the title text is measured, so the text can never truncate into it and the two can
/// never draw on top of each other.
fn draw_finder_title(
    buf: &mut Buffer,
    ui: &UiState,
    area: Rect,
    scope: Option<&FinderScope>,
    right: Option<&FinderTitleRight>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let close_column = finder_close_column(area.width);
    let text_width = right.map_or_else(
        || close_column.unwrap_or(area.width),
        |right| right.start.saturating_sub(1),
    );

    match scope {
        None => {
            buf.set_string(
                area.x,
                area.y,
                truncate("find", text_width),
                Style::default(),
            );
        }
        Some(scope) => {
            let color = theme.tag_for(&scope.title);
            let edge = glyphs.structure(Structure::CryptTagEdge);
            let prefix_width = cell_width("find ");
            let edge_width = cell_width(edge);
            if prefix_width >= text_width {
                // Too narrow even for "find " beside the tag: the prefix alone, truncated.
                buf.set_string(
                    area.x,
                    area.y,
                    truncate("find", text_width),
                    Style::default(),
                );
            } else {
                buf.set_string(area.x, area.y, "find ", Style::default());
                let mut cursor = area.x + prefix_width;
                let remaining = text_width - prefix_width;
                if remaining > edge_width {
                    let name = truncate(&scope.title, remaining - edge_width);
                    buf.set_string(
                        cursor,
                        area.y,
                        &name,
                        Style::default()
                            .fg(theme.color(RoleName::TextInverse))
                            .bg(color),
                    );
                    cursor += cell_width(&name);
                    buf.set_string(cursor, area.y, edge, Style::default().fg(color));
                }
                // Else: no room left for the tag itself beside "find " — drawn as far as it goes,
                // same as any other truncation this module does.
            }
        }
    }

    // Dim throughout: the count and the sort indicator are chrome about the list, never a claim
    // about a Session (`design/README.md`'s "Separators, badges, key hints, ages" role).
    if let Some(right) = right {
        buf.set_string(
            area.x + right.start,
            area.y,
            &right.text,
            Style::default().fg(theme.color(RoleName::TextDim)),
        );
    }

    if let Some(col) = close_column {
        buf.set_string(
            area.x + col,
            area.y,
            glyphs.structure(Structure::FinderClose),
            Style::default().fg(theme.color(RoleName::TextDim)),
        );
    }
}

/// The narrowest the Finder's title row keeps its own name on: `find`, four cells.
///
/// The right-hand block (`ADR-0016`'s count and sort indicator) is offered only when it fits
/// *beside* this, with one blank column of separation on each side. `find` is what tells the user
/// which overlay they are in; a count that crowded it out would be a number with no subject.
const FINDER_TITLE_NAME_WIDTH: u16 = 4;

/// Where the Finder title row's right-hand block lands — the shared layout drawing and
/// hit-testing both call, so a click can never toggle something the screen did not draw
/// (this module's "Shared with mouse hit-testing" contract).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderTitleRight {
    /// First column of the whole block, relative to the row's own `x`.
    pub start: u16,
    /// The text drawn there, separator included.
    pub text: String,
    /// Where the clickable sort indicator sits inside the row, as `(start, width)`, or `None`
    /// when there is no free text to sort by and the indicator was therefore never offered.
    pub sort: Option<(u16, u16)>,
}

/// Lays out the Finder title row's `n of m · sort` block, right-aligned beside the close button.
///
/// `sort` is `None` whenever the query carries no free text: with nothing to be relevant to the
/// order is pinned to newest-first, and a toggle offering a choice that changes nothing would be a
/// control that lies (`ADR-0016`). It is dropped first when the row is too narrow, then the count
/// itself; `find` and `✕` are never crowded out by either.
///
/// Widths only — no palette, no [`Glyphs`] — so a layout answer never depends on a theme
/// (`ADR-0014`'s split of `fit_second_line` from `card_second_line_content`, applied here).
#[must_use]
pub fn finder_title_right(width: u16, count: &str, sort: Option<&str>) -> Option<FinderTitleRight> {
    let text_width = finder_close_column(width).unwrap_or(width);
    let sep = " \u{b7} ";
    let count_width = cell_width(count);
    let room = |block: u16| {
        text_width
            .checked_sub(block)
            .is_some_and(|left| left >= FINDER_TITLE_NAME_WIDTH + 2)
    };

    if let Some(sort) = sort {
        let full = count_width
            .saturating_add(cell_width(sep))
            .saturating_add(cell_width(sort));
        if room(full) {
            let start = text_width - 1 - full;
            return Some(FinderTitleRight {
                start,
                text: format!("{count}{sep}{sort}"),
                sort: Some((start + count_width + cell_width(sep), cell_width(sort))),
            });
        }
    }
    if room(count_width) {
        return Some(FinderTitleRight {
            start: text_width - 1 - count_width,
            text: count.to_owned(),
            sort: None,
        });
    }
    None
}

/// The title row's count: `n of m`, where `m` is the scope **before** filters (`ADR-0016`).
#[must_use]
pub fn finder_count_text(shown: usize, total: usize) -> String {
    format!("{shown} of {total}")
}

/// What the Finder's key line says while the caret sits after a bare registered key
/// (`ADR-0018`, `finder.toml`'s `hint_line`).
///
/// Two shapes, and the split is the registry's own: a key with a **closed value set** is taught by
/// listing it, verbatim and **untranslated**, because those words are the query language rather
/// than prose about it ([`hint_values`]'s doc). The two **open-valued** keys have nothing to list,
/// so each gets a whole sentence per vocabulary instead — never one sentence with a word swapped
/// (`ADR-0015`).
///
/// The result is truncated by the caller like every other line in this module. `badge`'s eight
/// values do not fit in forty cells and are cut, which teaches the shape of the answer without
/// promising the whole set; recorded in `ADR-0018` rather than solved by inventing a second,
/// shorter badge vocabulary that would not match what a Card draws.
#[must_use]
pub fn finder_value_hint(key: FacetKey, words: Words) -> String {
    match key {
        FacetKey::State | FacetKey::Harness | FacetKey::Badge => hint_values(key).join(" "),
        FacetKey::Age => Phrase::FinderHintAge.display(words).to_owned(),
        FacetKey::Crypt => Phrase::FinderHintCrypt.display(words).to_owned(),
    }
}

/// The word the sort indicator draws, in the live vocabulary.
#[must_use]
pub const fn finder_sort_text(sort: FinderSort, words: Words) -> &'static str {
    match sort {
        FinderSort::Match => Phrase::FinderSortMatch.display(words),
        FinderSort::Age => Phrase::FinderSortAge.display(words),
    }
}

/// Whether a click at `column` on the Finder's title line (row 0) lands on the sort indicator —
/// the pure half of that click, resolved against the exact columns [`finder_title_right`] would
/// place it at.
///
/// `false` whenever the indicator was not drawn, which includes every query with no free text in
/// it: a control that is not on screen cannot be clicked, and this is where that is enforced
/// rather than in the handler.
#[must_use]
pub fn finder_sort_at(width: u16, count: &str, sort: Option<&str>, column: u16) -> bool {
    finder_title_right(width, count, sort)
        .and_then(|right| right.sort)
        .is_some_and(|(start, span)| column >= start && column < start + span)
}

/// One Finder card's title line: the title, truncated to make room for
/// [`theme::age_tag`](crate::theme::age_tag), right-aligned — the age itself never truncates
/// (it is two or three cells at most); when even it plus one blank column of separation does not
/// fit, it is dropped instead of crowding the title down to nothing.
/// How many cells a Finder card's **title** actually gets on line 1, once the right-aligned age
/// tag has taken its own — the one computation [`draw_finder_card_line1`] (drawing) and
/// [`paint_title_matches`] (highlighting) both call.
///
/// Two callers, one answer, for the reason this module gives everywhere else: a highlight painted
/// past the title's own last cell lands on the age tag, which is a different fact in a different
/// colour, and `role.match` over `5m` claims the query matched a number nobody typed.
///
/// The whole `width` when even the age plus one blank column of separation does not fit — the case
/// [`draw_finder_card_line1`] answers by dropping the age rather than crowding the title to
/// nothing.
///
/// Widths only, no palette (`ADR-0014`'s `fit_second_line` split, applied to line 1).
fn finder_title_width(width: u16, age_millis: Option<i64>) -> u16 {
    cell_width(&age_tag(age_millis))
        .checked_add(1)
        .and_then(|needed| width.checked_sub(needed))
        .unwrap_or(width)
}

fn draw_finder_card_line1(
    buf: &mut Buffer,
    theme: &Theme,
    at: TitleLine,
    title: &str,
    age_millis: Option<i64>,
) {
    let TitleLine {
        x,
        y,
        width,
        selected,
    } = at;
    if width == 0 {
        return;
    }
    // Bold: `design/README.md` rule 7's "a Finder match" — the Finder's own counterpart of the
    // sidebar's selected-title bold, since a Finder row is a matched Session rather than a Card.
    let title_style = if selected {
        Style::default()
            .fg(theme.color(RoleName::TextSelected))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    let age = age_tag(age_millis);
    let age_width = cell_width(&age);
    let title_width = finder_title_width(width, age_millis);
    buf.set_string(x, y, truncate(title, title_width), title_style);
    if title_width == width {
        // No room for the age beside the title, so it is dropped rather than crowding the title to
        // nothing (`finder_title_width`'s own contract).
        return;
    }
    let age_x = x + width - age_width;
    buf.set_string(
        age_x,
        y,
        &age,
        Style::default().fg(theme.color(RoleName::TextDim)),
    );
}

/// The two optional pieces a Finder card's second line carries after its state label, bundled so
/// [`finder_card_line2`] stays inside Clippy's argument budget and so the two can never be passed
/// in the wrong order (they are both `Option<&str>`).
#[derive(Debug, Clone, Copy)]
struct Line2Tail<'a> {
    /// The gone-folder marker, when a probe came back saying the folder is not there.
    marker: Option<&'a str>,
    /// The standing badge, when the user has chosen either way about this Session.
    badge: Option<&'a str>,
}

/// One Finder card's second line, as styled runs: the state's own glyph and its label together in
/// the state's own colour, then the gone-folder **marker** (`ADR-0016`), the standing badge
/// ([`RAISED_BADGE`]/[`BURIED_BADGE`], omitted for `None`) and the Harness symbol, in that
/// order, dimmed and [`Structure::Separator`]-joined — the same dim/separator discipline
/// [`draw_second_line`](super::draw_second_line) uses for a grown attention row's second line.
///
/// Truncation order, least protected first (this module's own "Truncation order" contract,
/// applied to the Finder — badges are less protected than the harness name there too): the
/// standing badge gives way first, then the **marker**, then the Harness symbol, and the
/// dot-and-label never truncates while any of them can still give way — only once none fits
/// beside it does the label itself give way, visibly, ending in the mark.
///
/// The marker outranks the standing badge on purpose: `raised`/`buried`/`superseded` is a fact the
/// sidebar and the Catalog both already state elsewhere, while "this folder is not there" is news
/// about whether the row can be acted on at all, and it is stated nowhere else on screen.
fn finder_card_line2(
    theme: &Theme,
    glyphs: Glyphs,
    state: CardState,
    tail: Line2Tail<'_>,
    harness: &str,
    width: u16,
    words: Words,
) -> Vec<(String, Style)> {
    let Line2Tail { marker, badge } = tail;
    let label_style = state_label_style(theme, state);
    let dim_style = Style::default().fg(theme.color(RoleName::TextDim));
    let sep = glyphs.structure(Structure::Separator);

    let dot_and_label = format!("{} {}", glyphs.state(state), state_label_in(state, words));
    let dot_and_label_width = cell_width(&dot_and_label);
    let sep_width = cell_width(sep);
    let piece_width =
        |piece: Option<&str>| piece.map_or(0, |text| sep_width.saturating_add(cell_width(text)));

    let harness_width = sep_width.saturating_add(cell_width(harness));
    let with_harness = dot_and_label_width.saturating_add(harness_width);
    let with_marker = with_harness.saturating_add(piece_width(marker));
    let full_width = with_marker.saturating_add(piece_width(badge));

    let compose = |marker: Option<&str>, badge: Option<&str>, harness: Option<&str>| {
        let mut runs = vec![(dot_and_label.clone(), label_style)];
        for piece in [marker, badge, harness].into_iter().flatten() {
            runs.push((sep.to_owned(), dim_style));
            runs.push((piece.to_owned(), dim_style));
        }
        runs
    };

    if full_width <= width {
        return compose(marker, badge, Some(harness));
    }
    // Tier: the badge — the least protected piece — gives way first.
    if with_marker <= width {
        return compose(marker, None, Some(harness));
    }
    // Tier: the marker gives way; the harness symbol stays.
    if with_harness <= width {
        return compose(None, None, Some(harness));
    }
    // Tier: the harness symbol gives way too.
    if dot_and_label_width <= width {
        return vec![(dot_and_label, label_style)];
    }
    // The promise has run out: the label (with its dot) itself gives way, visibly, ending in the
    // mark.
    vec![(truncate(&dot_and_label, width), label_style)]
}

/// Draws one Finder card's two content lines at `(x, y)`, plus its tint:
/// [`draw_finder_card_line1`] then [`finder_card_line2`], with the selected card's title bright
/// ([`RoleName::TextSelected`]) and a full-width [`card_tint`] wash across both lines — the
/// same wash a list row gets across every line [`ListLayout::heights`](super::ListLayout::heights)
/// gives it ([`draw_attention_card`](super::draw_attention_card),
/// [`draw_chamber_row`](super::draw_chamber_row)), so a selected entry — or the armed one, in
/// `surface.armed` — reads alike in both.
fn draw_finder_card(
    buf: &mut Buffer,
    ui: &UiState,
    x: u16,
    y: u16,
    width: u16,
    card: &FinderCard,
    selected: bool,
) {
    if width == 0 {
        return;
    }
    // **A Finder row that can be refused must be able to shake** (`ADR-0005`; wave 31's exact
    // defect, found again by review in this wave). A cast is refused *on the armed row*, and the
    // words are a tutorial `hints = "once"` spends after the first time — so without this the
    // second refusal of the same kind produced nothing on screen at all. Read through the same
    // `shake_for` the sidebar's own card rows read.
    let (x, width) = shaken_bounds(x, width, shake_for(ui, &card.id));
    if let Some(tint) = card_tint(ui, &card.id, selected) {
        buf.set_style(Rect::new(x, y, width, 2), Style::default().bg(tint));
    }
    let theme = ui.design().theme();
    draw_finder_card_line1(
        buf,
        theme,
        TitleLine {
            x,
            y,
            width,
            selected,
        },
        &card.title,
        card.age_millis,
    );
    let badge = match card.badge {
        Some(FinderBadge::Raised) => Some(badge_word(Badge::Raised, ui.words())),
        Some(FinderBadge::Buried) => Some(badge_word(Badge::Buried, ui.words())),
        Some(FinderBadge::Superseded) => Some(badge_word(Badge::Superseded, ui.words())),
        None => None,
    };
    paint_title_matches(buf, theme, x, y, width, card);
    // The gone-folder marker and a hidden project's `hidden` (`ADR-0031`) share the marker slot:
    // both are news about the row's place that is stated nowhere else in the Finder, and `ctrl-u`
    // on the row is what the `hidden` one is for.
    let gone = card
        .folder_missing
        .then(|| Phrase::FinderGoneFolder.display(ui.words()));
    let hidden = card.hidden_crypt.as_ref().map(|_| HIDDEN_MARK);
    let sep = ui.design().glyphs().structure(Structure::Separator);
    let marker_text = match (gone, hidden) {
        (Some(gone), Some(hidden)) => Some(format!("{gone}{sep}{hidden}")),
        (Some(one), None) | (None, Some(one)) => Some(one.to_owned()),
        (None, None) => None,
    };
    let marker = marker_text.as_deref();
    let segments = finder_card_line2(
        theme,
        ui.design().glyphs(),
        card.state,
        Line2Tail { marker, badge },
        harness_symbol(card.harness),
        width,
        ui.words(),
    );
    draw_styled_line(buf, x, y + 1, &segments);
}

/// Draws one hidden-project row of the Finder: two lines, like a Session's card, so
/// the layout stays one row = two lines. Line 1 is the title with `hidden` right-aligned; line 2
/// is the kind (or `?` when nothing this tick resolved it) and the path, dimmed. Both strings
/// arrive minted inert ([`FinderCrypt`]).
fn draw_finder_crypt(buf: &mut Buffer, ui: &UiState, at: TitleLine, crypt: &FinderCrypt) {
    let TitleLine {
        x,
        y,
        width,
        selected,
    } = at;
    if width == 0 {
        return;
    }
    let theme = ui.design().theme();
    if selected {
        buf.set_style(
            Rect::new(x, y, width, 2),
            Style::default().bg(selection_tint(ui)),
        );
    }
    let title_style = if selected {
        Style::default()
            .fg(theme.color(RoleName::TextSelected))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let mark_width = cell_width(HIDDEN_MARK);
    // `hidden` is the row's whole point: reserved first, the title takes what is left.
    let title_room = width.saturating_sub(mark_width + 1);
    if title_room == 0 {
        buf.set_string(x, y, truncate(HIDDEN_MARK, width), dim);
    } else {
        buf.set_string(x, y, truncate(&crypt.title, title_room), title_style);
        buf.set_string(x + width - mark_width, y, HIDDEN_MARK, dim);
    }
    let kind = match crypt.kind {
        Some(CryptKindTag::Repository) => "git",
        Some(CryptKindTag::Folder) => "folder",
        Some(CryptKindTag::Home) => "~",
        Some(CryptKindTag::NoFolder) => "(no folder)",
        None => "?",
    };
    let sep = ui.design().glyphs().structure(Structure::Separator);
    let line2 = format!("{SELECTION_BLANK}{kind}{sep}{}", crypt.path);
    buf.set_string(x, y + 1, truncate(&line2, width), dim);
}

/// Paints [`RoleName::RoleMatch`] over the runs of a Finder card's title the query actually hit
/// ([`RowMatch::title_spans`]).
///
/// **Painted over what was drawn, never drawn instead of it.** [`Buffer::set_style`] patches `fg`
/// only, so the [`selection_tint`] wash underneath survives, and a span that fell inside text the
/// title-line truncation dropped is simply not painted — highlighting a cell that is showing a
/// different character would be worse than not highlighting at all.
///
/// Byte offsets become columns through [`cell_width`] over the title's own prefix, which is the
/// same measure [`truncate`] used to decide what fits, so the two cannot disagree about where a
/// character landed.
fn paint_title_matches(
    buf: &mut Buffer,
    theme: &Theme,
    x: u16,
    y: u16,
    width: u16,
    card: &FinderCard,
) {
    // The **title's** own cells, not the card's: the age tag sits in the columns beyond this, and
    // `role.match` over `5m` would claim the query matched a number nobody typed.
    paint_title_spans(
        buf,
        theme,
        x,
        y,
        finder_title_width(width, card.age_millis),
        card,
    );
}

/// [`paint_title_matches`] over exactly the title's own `width` cells — the narrow card's title
/// width, or the full-screen Finder table's title cell.
fn paint_title_spans(
    buf: &mut Buffer,
    theme: &Theme,
    x: u16,
    y: u16,
    width: u16,
    card: &FinderCard,
) {
    if card.hit.title_spans.is_empty() {
        return;
    }
    let style = Style::default().fg(theme.color(RoleName::RoleMatch));
    for span in &card.hit.title_spans {
        let (Some(before), Some(inside)) = (
            card.title.get(..span.start),
            card.title.get(span.start..span.end),
        ) else {
            // A span that does not land on `char` boundaries is not drawn. `evaluate`'s contract
            // forbids one; this is the arm that keeps a violated contract from painting garbage.
            continue;
        };
        let start = cell_width(before);
        if start >= width {
            continue;
        }
        let painted = cell_width(inside).min(width - start);
        if painted == 0 {
            continue;
        }
        buf.set_style(Rect::new(x + start, y, painted, 1), style);
    }
}

/// Draws the Finder: its title line (scoped or not, with `ADR-0016`'s `n of m · sort` block), the
/// syntax-coloured query, then the matching Sessions as two-line cards and, below them, the
/// matching hidden projects, scrolled so the selected row is always whole on screen
/// ([`first_visible_finder_card`]). The `n of m` count is of Sessions, as it always was.
///
/// At or above [`COCKPIT_WIDTH`](super::COCKPIT_WIDTH) (`frame.finder`) the same lines are drawn
/// in the
/// table's half of the frame, and the rows are the table's: one line each, in columns, exactly
/// where [`FinderLayout::rows`] puts them.
pub(super) fn draw_finder(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    query: &str,
    selected: Option<&FinderPick>,
    scope: Option<&FinderScope>,
    frame: &FrameLayout,
) {
    let area = frame
        .finder
        .as_ref()
        .map_or(frame.content, |wide| wide.table);
    if area.width == 0 || area.height == 0 {
        return;
    }
    let sort = ui.finder_sort();
    // The frame's one ranking of the Catalog ([`FrameLayout::finder_items`]), never a second.
    let items = &frame.finder_items;

    // **The picker binds no mouse, so the picker draws no controls** (`ADR-0017`, R9). While the
    // pane list has the body, `ctrl-s` is `Ignored` and a click on the title row is `Ignored`, so
    // a sort indicator drawn there would be a control offering a choice it cannot make — "a
    // control that changes nothing is a control that lies" (`ADR-0016`), applied to the state that
    // made it inert. The **count** goes with it: `n of m` is a claim about rows this frame is not
    // showing. The `✕` is drawn and stays live: closing is what it does, and `esc` still peels a
    // layer, so the two are different gestures rather than one dead one.
    let picking = matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. }));
    let right = (view.catalog.is_loaded() && !picking).then(|| {
        let count = finder_count_text(
            cockpit::finder_sessions(items),
            view.catalog.scope_total(scope),
        );
        let sort_text = Query::parse(query)
            .has_free_text()
            .then(|| finder_sort_text(sort, ui.words()));
        finder_title_right(area.width, &count, sort_text)
    });
    let right = right.flatten();
    draw_finder_title(buf, ui, area, scope, right.as_ref());

    // The key line names the verb `enter` would actually perform on the row under the cursor
    // (`ADR-0016`): a Finder that always said "raise" would be offering to Raise a Session that
    // already has a Card. Whole strings per vocabulary, never one string with a word swapped.
    // The same question `enter` itself asks (`CatalogView::is_raised_now`), so the label and the
    // key can never disagree — including for the one tick after a Bury, when `derived` still holds
    // a Card for a Session the user has already put away.
    let on_raised = selected
        .and_then(FinderPick::session)
        .is_some_and(|id| view.catalog.is_raised_now(id, view.derived));
    // **Armed replaces the key line outright** (`ADR-0017`), scoped or not: while a Session is
    // pointed, what `enter` and `esc` do is the news, and `backspace widens` is the clause that
    // gives way for it.
    //
    // **The value hint borrows this same row** (`ADR-0018`), and the precedence is stated once,
    // here: picker → armed → hint → key line. The hint is offered only while nothing is armed and
    // nothing is being picked, because in both of those states the key line is carrying *news* —
    // what `enter` and `esc` now do — and a list of the values `b:` accepts is not news. It is
    // therefore impossible for the hint to hide the armed banner's own instructions, structurally
    // rather than by care.
    let hint = (!picking && ui.armed().is_none())
        .then(|| hint_key(query))
        .flatten();
    let keys = match hint {
        Some(key) => finder_value_hint(key, ui.words()),
        None => match (ui.armed().map(Armed::mode), scope.is_some(), on_raised) {
            (Some(TargetMode::Picker { .. }), _, _) => Phrase::TargetPickerKeys,
            (Some(TargetMode::Touch), _, _) => Phrase::FinderKeysArmed,
            (None, true, true) => Phrase::FinderScopedKeysRaised,
            (None, true, false) => Phrase::FinderScopedKeys,
            (None, false, true) => Phrase::FinderKeysRaised,
            (None, false, false) => Phrase::FinderKeys,
        }
        .display(ui.words())
        .to_owned(),
    };
    let (whole_body, keys_row) = overlay_layout(area);
    if let Some(row) = keys_row {
        buf.set_string(area.x, row, truncate(&keys, area.width), Style::default());
    }
    if whole_body.height == 0 {
        return;
    }

    // **Picker mode takes the body** (`ADR-0017`): the pane list replaces the query line and the
    // rows, because the query is not editable while it is open and rows nobody can act on are
    // rows in the way. The Finder's title row above it is untouched — the surface is still the
    // Finder, and `esc` comes straight back to it.
    if let Some(TargetMode::Picker { selected: pane }) = ui.armed().map(Armed::mode) {
        draw_target_picker(buf, ui, view, pane.as_ref(), whole_body);
        return;
    }

    let (body, banner_row) = finder_banner_row(whole_body, ui.armed().is_some());
    if let (Some(row), Some(armed)) = (banner_row, ui.armed()) {
        draw_armed_banner(buf, ui, armed, whole_body.x, row, whole_body.width);
    }
    if body.height == 0 {
        return;
    }
    let bottom = body.y + body.height;
    let mut y = body.y;

    draw_query_line(buf, ui, body.x, y, body.width, query);
    y += 1;
    if y >= bottom {
        return;
    }

    if !view.catalog.is_loaded() {
        buf.set_string(
            body.x,
            y,
            truncate(Phrase::CatalogNotLoaded.display(ui.words()), body.width),
            Style::default(),
        );
        return;
    }

    if items.is_empty() {
        buf.set_string(
            body.x,
            y,
            truncate("no matches", body.width),
            Style::default(),
        );
        return;
    }

    match &frame.finder {
        Some(wide) => draw_finder_table(buf, view, ui, items, selected, wide),
        None => draw_finder_rows(buf, ui, items, selected, body),
    }
}

/// The full-screen Finder's rows: one line each, exactly where
/// [`FinderLayout::rows`] puts them, in [`FinderLayout::columns`]' cells, one blank between two.
/// A Session's title carries its match highlight, then, dim, its gone-folder or hidden marker and
/// its standing badge: the badge gives way first; the marker keeps its cells by cutting the
/// title's tail while the title keeps [`TABLE_TITLE_KEPT`] cells, and is dropped only below that
/// ([`draw_table_title`]). A cell agentlemancer does not know reads `?` (R7). A hidden project's row is
/// its title, then `hidden`, its kind and its path, dim, across the rest of the line.
fn draw_finder_table(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    items: &[FinderItem],
    selected: Option<&FinderPick>,
    wide: &FinderLayout,
) {
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    for (pick, y) in &wide.rows {
        let Some(item) = items.iter().find(|item| item.is(pick)) else {
            continue;
        };
        let is_selected = selected == Some(pick);
        // The armed Session's row wears the armed tint, over the selection tint ([`card_tint`]);
        // a hidden project's row is never armed.
        let tint = match item {
            FinderItem::Session(card) => card_tint(ui, &card.id, is_selected),
            FinderItem::Crypt(_) => is_selected.then(|| selection_tint(ui)),
        };
        if let Some(tint) = tint {
            buf.set_style(
                Rect::new(wide.table.x, *y, wide.table.width, 1),
                Style::default().bg(tint),
            );
        }
        let title_style = if is_selected {
            Style::default()
                .fg(theme.color(RoleName::TextSelected))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        match item {
            FinderItem::Session(card) => {
                for (column, cell) in &wide.columns {
                    let (x, width) = (cell.x, cell.width);
                    match column {
                        Column::Title => {
                            draw_table_title(buf, ui, card, (x, *y, width), title_style);
                        }
                        Column::State => {
                            buf.set_string(
                                x,
                                *y,
                                truncate(state_label_in(card.state, ui.words()), width),
                                state_label_style(theme, card.state),
                            );
                        }
                        Column::Harness => {
                            buf.set_string(
                                x,
                                *y,
                                truncate(harness_symbol(card.harness), width),
                                dim,
                            );
                        }
                        Column::Project => {
                            buf.set_string(
                                x,
                                *y,
                                truncate(&project_cell(view, card), width),
                                Style::default(),
                            );
                        }
                        Column::Branch => {
                            let branch = card
                                .branch
                                .as_deref()
                                .map_or_else(|| UNKNOWN_CELL.to_owned(), inert);
                            buf.set_string(x, *y, truncate(&branch, width), Style::default());
                        }
                        Column::Age => {
                            buf.set_string(x, *y, truncate(&age_tag(card.age_millis), width), dim);
                        }
                    }
                }
            }
            FinderItem::Crypt(crypt) => {
                let title = wide
                    .columns
                    .iter()
                    .find(|(column, _)| *column == Column::Title)
                    .map(|(_, cell)| *cell);
                if let Some(cell) = title {
                    buf.set_string(cell.x, *y, truncate(&crypt.title, cell.width), title_style);
                    let rest_x = cell.x + cell.width + 1;
                    let end = wide.table.x + wide.table.width;
                    if rest_x < end {
                        let kind = match crypt.kind {
                            Some(CryptKindTag::Repository) => "git",
                            Some(CryptKindTag::Folder) => "folder",
                            Some(CryptKindTag::Home) => "~",
                            Some(CryptKindTag::NoFolder) => "(no folder)",
                            None => UNKNOWN_CELL,
                        };
                        let sep = ui.design().glyphs().structure(Structure::Separator);
                        let rest = format!("{HIDDEN_MARK}{sep}{kind}{sep}{}", crypt.path);
                        buf.set_string(rest_x, *y, truncate(&rest, end - rest_x), dim);
                    }
                }
            }
        }
    }
}

/// What a full-screen Finder table cell nobody knows reads (R7): `?`, as the Finder's age already
/// spells it — never blank, since a blank branch cell would read "no branch".
const UNKNOWN_CELL: &str = crate::theme::AGE_UNKNOWN;

/// One Session's title cell in `at` (`x`, `y`, `width`): the title with its match highlight, then
/// dim, separator-joined, the gone-folder / hidden marker and the standing badge. The
/// badge gives way first. The marker is news about the row stated nowhere else in the table, so
/// it keeps its cells — the title's tail is cut for it — while the title keeps at least
/// [`TABLE_TITLE_KEPT`] cells; only in a cell narrower than that does the marker give way too.
fn draw_table_title(
    buf: &mut Buffer,
    ui: &UiState,
    card: &FinderCard,
    at: (u16, u16, u16),
    style: Style,
) {
    let (x, y, width) = at;
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let sep = ui.design().glyphs().structure(Structure::Separator);
    let title = inert(&card.title);
    let gone = card
        .folder_missing
        .then(|| Phrase::FinderGoneFolder.display(ui.words()));
    let hidden = card.hidden_crypt.as_ref().map(|_| HIDDEN_MARK);
    let marker = match (gone, hidden) {
        (Some(gone), Some(hidden)) => Some(format!("{gone}{sep}{hidden}")),
        (Some(one), None) | (None, Some(one)) => Some(one.to_owned()),
        (None, None) => None,
    };
    let badge = card.badge.map(|badge| match badge {
        FinderBadge::Raised => badge_word(Badge::Raised, ui.words()),
        FinderBadge::Buried => badge_word(Badge::Buried, ui.words()),
        FinderBadge::Superseded => badge_word(Badge::Superseded, ui.words()),
    });
    let tail_of = |pieces: &[Option<&str>]| -> String {
        let mut tail = String::new();
        for piece in pieces.iter().flatten() {
            tail.push_str(sep);
            tail.push_str(piece);
        }
        tail
    };
    let title_cells = cell_width(&title);
    let full = tail_of(&[marker.as_deref(), badge]);
    let with_marker_only = tail_of(&[marker.as_deref()]);
    let tail = if title_cells.saturating_add(cell_width(&full)) <= width {
        full
    } else if width.saturating_sub(cell_width(&with_marker_only)) >= TABLE_TITLE_KEPT {
        with_marker_only
    } else {
        String::new()
    };
    let room = width.saturating_sub(cell_width(&tail));
    let shown = truncate(&title, room);
    buf.set_string(x, y, &shown, style);
    if title == card.title {
        paint_title_spans(buf, theme, x, y, cell_width(&shown).min(room), card);
    }
    if !tail.is_empty() {
        buf.set_string(x + cell_width(&shown), y, &tail, dim);
    }
}

/// The fewest cells a Session's title keeps in the table when its marker takes the rest of the
/// title cell ([`draw_table_title`]): enough to tell the row from its neighbours.
const TABLE_TITLE_KEPT: u16 = 8;

/// The project/worktree cell of a Session's table row: the drawn project holding its
/// folder, then `/<worktree>` when the folder lies in one of its linked worktrees (not the main
/// checkout, and not the project's own folder); else the project its folder names; `?` when
/// neither is known.
fn project_cell(view: &UiView<'_>, card: &FinderCard) -> String {
    let drawn = view
        .derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.chambers.iter().map(move |chamber| (crypt, chamber)))
        .filter(|(_, chamber)| card.folder.starts_with(chamber.id.as_path()))
        .max_by_key(|(_, chamber)| chamber.id.as_path().components().count());
    let text = match drawn {
        Some((crypt, chamber)) if !chamber.main && chamber.id.as_path() != crypt.id.as_path() => {
            format!("{}/{}", crypt_title(crypt), chamber_label(crypt, chamber))
        }
        Some((crypt, _)) => crypt_title(crypt),
        None => inert(&card.crypt_title),
    };
    if text.is_empty() {
        UNKNOWN_CELL.to_owned()
    } else {
        text
    }
}

/// The Finder's rows — Sessions, then hidden projects — scrolled so the selected one is whole.
fn draw_finder_rows(
    buf: &mut Buffer,
    ui: &UiState,
    items: &[FinderItem],
    selected: Option<&FinderPick>,
    body: Rect,
) {
    let start = first_visible_finder_card(items, selected, body.height);
    for row in finder_rows(items.len(), start, body.height) {
        let item = &items[row.index];
        let is_selected = selected.is_some_and(|pick| item.is(pick));
        let at = TitleLine {
            x: body.x,
            y: body.y + row.y,
            width: body.width,
            selected: is_selected,
        };
        match item {
            FinderItem::Session(card) => {
                draw_finder_card(buf, ui, at.x, at.y, at.width, card, is_selected);
            }
            FinderItem::Crypt(crypt) => draw_finder_crypt(buf, ui, at, crypt),
        }
    }
}

/// The Finder's body, minus the row an **armed** banner takes, and that row (`ADR-0017`).
///
/// **Shared by drawing and by hit-testing**, like every other layout answer in this module: the
/// banner shortens the card list from the *bottom*, so row 0 stays the query line and every
/// existing offset keeps meaning what it meant. `crate::input`'s own click handler calls this
/// before it reads the frame's Finder rows, so a click can never select a card the screen drew
/// somewhere else.
///
/// The banner sits at the body's last row, immediately above the key line, because the two say one
/// thing between them: what is armed, and what to press.
///
/// Widths and rows only — no palette, no [`Glyphs`] — so a layout answer never depends on a theme.
/// `None` when nothing is armed, and also when the body is a single row: a banner that cost the
/// query line would hide the thing the user is typing into.
#[must_use]
pub fn finder_banner_row(body: Rect, armed: bool) -> (Rect, Option<u16>) {
    if !armed || body.height < 2 {
        return (body, None);
    }
    (
        Rect::new(body.x, body.y, body.width, body.height - 1),
        Some(body.y + body.height - 1),
    )
}

/// The armed banner: one line naming the Session that is waiting for a destination
/// (`ADR-0017`).
///
/// Drawn through [`Buffer::set_string`], which drops control characters — and the title arrived
/// already scrubbed ([`Armed::title`]), so this is the second of two defences rather than the
/// only one.
///
/// Whole sentences per vocabulary (`ADR-0015`'s grammar rule); the title is *data from another
/// program's file* interpolated into one, exactly as `plan`'s refusals interpolate a Session's
/// title. `role.alert` for the word that says something is armed — the same role the Contested
/// badge draws in, and for the same reason: it is a standing condition the user must be able to
/// see at a glance, not a colour chosen for emphasis.
fn draw_armed_banner(buf: &mut Buffer, ui: &UiState, armed: &Armed, x: u16, y: u16, width: u16) {
    let theme = ui.design().theme();
    // The banner shakes with the Session it names: it is the one surface always on screen while
    // armed, and a refused cast whose row is scrolled out of the body would otherwise nudge
    // nothing at all (`ADR-0017`, B5).
    let (x, width) = shaken_bounds(x, width, armed.card().map_or(0, |card| shake_for(ui, card)));
    // A **bare word** — the lexicon's first tier, exactly like a badge (`ADR-0015`).
    let label = Term::Armed.display(ui.words());
    let title = armed.title();
    let label_style = Style::default().fg(theme.color(theme.alert_alias()));
    buf.set_string(x, y, truncate(label, width), label_style);
    let Some(remaining) = width.checked_sub(cell_width(label) + 1) else {
        return;
    };
    if remaining == 0 {
        return;
    }
    buf.set_string(
        x + cell_width(label) + 1,
        y,
        truncate(title, remaining),
        Style::default().fg(theme.color(RoleName::TextPrimary)),
    );
}

/// The pane picker, drawn **inside** the Finder while a Session is armed (`ADR-0017`).
///
/// The same rows the Portal picker draws, from the same candidate list
/// ([`UiView::pickable_panes`]) — so the two surfaces cannot disagree about which panes agentlemancer
/// is willing to point at — with the Finder's own title row still above it.
///
/// Its own title line is drawn on the body's first row rather than through
/// [`overlay_chrome`](super::overlay_chrome):
/// the Finder already owns the overlay's title row, and a second chrome call would overwrite the
/// scope tag the user opened the Finder with.
fn draw_target_picker(
    buf: &mut Buffer,
    ui: &UiState,
    view: &UiView<'_>,
    selected: Option<&PaneId>,
    body: Rect,
) {
    if body.height == 0 {
        return;
    }
    let theme = ui.design().theme();
    // **The picker needs a shaking surface of its own** (`ADR-0017`, D12). While it has the body
    // the banner is not drawn and the Finder's rows are not drawn, so a refused cast — which is
    // exactly what `enter` in here can produce — had nothing on screen to nudge. Under
    // `hints = "once"` that is a keystroke with no visible answer at all, which is wave 31's
    // defect one level down. Its title row is the line always on screen here, and it names the
    // gesture that was refused.
    let shaken = ui
        .armed()
        .and_then(Armed::card)
        .map_or(0, |card| shake_for(ui, card));
    let (title_x, title_width) = shaken_bounds(body.x, body.width, shaken);
    buf.set_string(
        title_x,
        body.y,
        truncate(Phrase::TargetPickerTitle.display(ui.words()), title_width),
        Style::default().fg(theme.color(theme.alert_alias())),
    );
    let list = Rect::new(body.x, body.y + 1, body.width, body.height - 1);
    if list.height == 0 {
        return;
    }
    let candidates = view.pickable_panes();
    if candidates.is_empty() {
        buf.set_string(
            list.x,
            list.y,
            truncate(Phrase::TargetPickerEmpty.display(ui.words()), list.width),
            Style::default(),
        );
        return;
    }
    let mut y = list.y;
    let bottom = list.y + list.height;
    for pane in candidates {
        // Both lines or neither — [`draw_portal_picker`]'s own promise, for its own reason.
        if y + 1 >= bottom {
            break;
        }
        let selected = selected == Some(&pane.pane);
        draw_pane_row(
            buf,
            ui,
            view,
            pane,
            TitleLine {
                x: list.x,
                y,
                width: list.width,
                selected,
            },
        );
        y += 2;
    }
}

/// Draws the query input line — `> ` and then the query itself, coloured run by run from
/// [`agentlemancer_core::finder::tokenize`] (`[finder.syntax]`, `ADR-0016`).
///
/// Every colour is a Wave A **role** (`ADR-0014`): a facet key is `role.facet`, a negation and the
/// prompt are `text.dim`, a state value is **that state's own colour** — so the filter and its
/// results agree by construction — and a registered key with an impossible value is `role.danger`,
/// which is the only warning the query line gives and the only one it needs.
///
/// Any byte no run covers is drawn unstyled rather than dropped: `tokenize`'s contract makes that
/// unreachable for whitespace-separated input, and this is what keeps a violated contract from
/// losing the user's own text.
fn draw_query_line(buf: &mut Buffer, ui: &UiState, x: u16, y: u16, width: u16, query: &str) {
    let theme = ui.design().theme();
    // `[finder.syntax]` has a row for every coloured run of this line and **none for the prompt**,
    // so the prompt is drawn unstyled — the same `Style::default()` every other overlay's `> `
    // uses. Dimming it was an invented role assignment and is reverted; a design system's silence
    // about a glyph is not a licence to pick a colour for it.
    let prompt = "> ";
    buf.set_string(x, y, truncate(prompt, width), Style::default());
    let Some(mut remaining) = width.checked_sub(cell_width(prompt)) else {
        return;
    };
    let mut cursor = x + cell_width(prompt);
    let mut at = 0usize;
    let draw =
        |buf: &mut Buffer, text: &str, style: Style, cursor: &mut u16, remaining: &mut u16| {
            if *remaining == 0 || text.is_empty() {
                return;
            }
            let fitted = truncate(text, *remaining);
            let drawn = cell_width(&fitted);
            buf.set_string(*cursor, y, &fitted, style);
            *cursor += drawn;
            *remaining = remaining.saturating_sub(drawn);
        };
    for token in tokenize(query) {
        if let Some(gap) = query.get(at..token.start) {
            draw(buf, gap, Style::default(), &mut cursor, &mut remaining);
        }
        if let Some(text) = query.get(token.start..token.end) {
            draw(
                buf,
                text,
                Style::default().fg(query_token_color(theme, token.role)),
                &mut cursor,
                &mut remaining,
            );
        }
        at = token.end;
    }
    if let Some(tail) = query.get(at..) {
        draw(buf, tail, Style::default(), &mut cursor, &mut remaining);
    }

    // **The ghost, last and dim** (`ADR-0018`). Drawn *after* every byte the user typed and never
    // inserted into `query` — accepting it is a keystroke (`tab`/`→`), and until then this line is
    // the only place it exists. That is what makes "a suggestion can never reorder the rows"
    // structural: `finder_cards` is called on `query`, which this function does not own and cannot
    // change.
    //
    // It shares `remaining` with everything before it, so it is clamped to the query line's own
    // cells exactly like the typed text is (`ADR-0016`'s clamping rule), and it is what gives way
    // first as the line fills — which is the right direction: what the user typed outranks what
    // agentlemancer guessed they meant.
    //
    // **It gives way, it does not disappear.** `truncate` spends the last cell on its own mark, so
    // at `remaining == 1` the ghost is a lone dim `…` rather than nothing at all. That is honest by
    // *colour* — the mark is `text.dim`, and the typed text before it is not — but it is the same
    // glyph the line uses for "your own text was cut", so at exactly one spare cell the two read
    // alike. Named in `ADR-0018`'s honest negatives rather than fixed here: suppressing it would
    // mean the ghost knowing about `truncate`'s internals, and the ambiguity costs one cell.
    //
    // `text.dim` is `[finder.syntax]`'s own `ghost` row, taken through the role rather than the
    // colour (`ADR-0014`).
    if let Some(ghost) = ghost(query) {
        draw(
            buf,
            &ghost,
            Style::default().fg(theme.color(RoleName::TextDim)),
            &mut cursor,
            &mut remaining,
        );
    }
}

/// The colour one query-line run is drawn in — `[finder.syntax]` as roles, exhaustive with no
/// `_` arm so a new [`TokenRole`] must be given one deliberately.
fn query_token_color(theme: &Theme, role: TokenRole) -> Color {
    match role {
        TokenRole::FacetKey => theme.color(RoleName::RoleFacet),
        TokenRole::Negation => theme.color(RoleName::TextDim),
        TokenRole::StateValue(state) => theme.state_color(state),
        TokenRole::HarnessValue | TokenRole::CryptValue => theme.color(RoleName::TextSecondary),
        TokenRole::OtherValue | TokenRole::FreeText => theme.color(RoleName::TextPrimary),
        TokenRole::InvalidValue => theme.color(RoleName::RoleDanger),
    }
}
