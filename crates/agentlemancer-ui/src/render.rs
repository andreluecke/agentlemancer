//! Drawing one frame: the fixed-width sidebar, its overlays, the cockpit's detail pane beside it,
//! and the footer that makes degradation impossible to miss.
//!
//! # The geometry
//!
//! The sidebar is a fixed-width `WezTerm` pane: **designed for [`DESIGN_WIDTH`] cells, and must
//! stay honest down to [`MIN_WIDTH`]**. Narrower than that is not supported — but "not
//! supported" still means "does not lie": the shed order below is what gives way, in that order.
//!
//! At [`COCKPIT_WIDTH`] columns or more the list is drawn wider (**M**), up to [`LIST_CAP`]; past
//! it, from 105 columns ([`pane_width`]), the **detail pane** is revealed beside it (`ADR-0033`,
//! `ADR-0035`, `ADR-0037` "No L"). One [`frame_layout`] per frame cuts it up for drawing, the
//! keyboard's on-screen gate and mouse hit-testing alike (`cockpit`'s own module doc). **One row
//! grammar at every width** (`ADR-0035`): a wider band only adds columns to the same
//! rows.
//!
//! ```text
//! ┌────────────────────────────────────────┐ 40 cells (S)
//! │◆1 ✓0                                   │ header count      (chrome, 1 line)
//! │NEEDS YOU 1                             │ section header    (passive)
//! │ ◆ answer the prompt                 3m│ attention row     (glyph · title · badges · age)
//! │   ψ fix · cc · permission              │   its 2nd line: only while selected (S: always)
//! │WORKING 1                               │ section header
//! │ ◐ refactor the parser              12s│ attention row
//! │────────────────────────────────────────│ divider           (passive)
//! │  ▾ proj❯                          ◆1 ◐1│ project header    (pill · counts at the edge)
//! │   ψ fix                                │ worktree row
//! │     ◆ answer the prompt              3m│ agent row         (every agent, under its worktree)
//! │   ⌂ main                               │ worktree row
//! │     ● docs pass                      1h│ quiet row         (an Idle, Unknown, Dead agent row)
//! │j/k move  ? keys  q quit                │ footer            (always the last line)
//! └────────────────────────────────────────┘
//! ```
//!
//! (The selection tint and the bright title are colour, so this rendering cannot show them. Each
//! state draws its own glyph — see [`theme`](crate::theme)'s "Five shapes, because one dot was
//! not redundancy".)
//!
//! **Every row is anchored to its right edge** (`ADR-0037`, Arc 18): a lead, the name
//! or title, then fixed-width fact columns laid from the right edge leftwards; the name or title
//! takes what is left. S's columns keep their distance from the edge at every width; M adds
//! columns to their left — on an attention row the worktree (`ψ short`, 16 cells), the harness
//! (`cc`/`oc`/`om`, 4) and the reason (24), on an agent row the harness and the reason (blank on
//! a quiet row), on a worktree row `↑a ↓b` (10) and `+x −y` (16) — and spaces the cells, the one
//! thing that moves at 80. There is no action strip: Bury, Slay and "Finder here" are their keys,
//! and the detail pane's clickable actions in its facts form (`ADR-0035`, R8).
//!
//! - **The last line is always the footer**, and it is two things at once, because one line has
//!   to carry both:
//!   - a **notice badge** — `!` (degraded) or `✗` (failed), with the count when there is
//!     more than one — shown *whenever [`Notices`] is non-empty*, flash or no flash. It asserts
//!     only "degradation exists, press `!` to read it", so a transient action message can never
//!     bury a live degradation (detection.feature: "a degradation notice is surfaced" — for as
//!     long as its cause lasts, not until the next keystroke).
//!   - the **text**: the flash if there is one, else the most severe notice's summary, else
//!     [`FOOTER_HINT`]. The newest thing to say, whatever it is.
//!
//!   Neither can be scrolled away or hidden behind an overlay — the footer is drawn over
//!   overlays too.
//!
//!   The text wraps to at most [`FOOTER_MAX_LINES`] lines and only then truncates — and because
//!   truncation always takes the *last* clause, which is the remedy on a refusal and the news on a
//!   success, a message arrives in two written forms
//!   ([`FooterMessage`], `ADR-0007`). [`wrap_footer_message`] picks
//!   the longest that fits; the clause that pays is the pane description, which degrades to
//!   [`bare_pane`](crate::view::bare_pane), never to a shortened path.
//! - Everything above it is the list viewport, scrolled by whole [`Row`]s. **The scroll position
//!   is derived, never remembered**: [`first_visible_row`] picks the smallest scroll that shows
//!   the selection whole, so the selection is on screen after navigation, after a collapse, and
//!   after a re-derive, without any of them having to maintain an offset.
//! - **Every row is one line**, with no blank between rows, except the **selected row of a
//!   Waiting, Done or Busy agent** — its attention row or its agent row alike (Q8 (a),
//!   amended 2026-10-21) — which grows a second line in every band: an attention row's
//!   worktree, harness and reason, an agent row's harness and reason (its worktree is the row
//!   above it), then the words of the badges it wears — never the title again. A quiet row never
//!   grows. A row's height is decided once per frame by `row_lines` into
//!   [`ListLayout::heights`] — a pure function of the row and the selection — and the scroll, the
//!   drawing and the hit-test all read that one result
//!   (`ADR-0035`). A grown row is drawn whole or not at all: a row that does not fit
//!   is replaced by a `… n more` indicator in the leftover line, so what is hidden is visible as
//!   a count.
//! - **Every agent has an agent row** under its worktree (`ADR-0037`); a **Waiting, Done or Busy
//!   agent also has an attention row** in its section while `[list] sections` shows them. An
//!   attention row's glyph and age wear the state's colour, and so do the agent row's of a
//!   Waiting, Done or Busy agent, whose title is drawn like the attention row's; a **quiet row**
//!   — the agent row of an Idle, Unknown or Dead agent — draws its title `state.dead` when Dead,
//!   `text.secondary` otherwise, its age dim and its reason blank. Each row's **reason** (M's
//!   column, and the grown row's second line) is [`theme::reason_label`](crate::theme::reason_label)'s honesty
//!   word, else the Card's recorded cause, else the plain state word — read off the same
//!   `Card` the state comes from, never a guess (ADR-0006).
//! - **Badges are glyphs** on one-line rows (Q5 (a)): one cell per badge the Card
//!   wears, from the tier's badge slot, at the right end of the title column — the title gives
//!   up the cells. Their words are on a grown row's second line, in `I` and in
//!   the detail pane. Contested is `role.alert`, every other badge `text.dim`.
//! - The title shown is [`theme::display_title`](crate::theme::display_title) — the *same*
//!   never-blank fallback the Catalog overlay uses, so a Session whose harness stores no title
//!   is one name in both places instead of a blank line in one of them — minted inert at the
//!   interpolation like every foreign string a row draws (titles, short names; `ADR-0026`).
//! - A **project header is one line**: `marker chevron title` on its neon tag, then its Waiting,
//!   Done and Busy counts, each only when non-zero, with the tier's own state glyphs in the
//!   state colours (R7). A worktree row reads its **short name** ([`Chamber::short`]).
//! - Crypt order is `derived.crypts` order, card order is `Crypt::cards` order inside a worktree
//!   and oldest change first inside a section. **The tree never sorts by state**: a list that
//!   reorders itself while you reach for a key is a list that acts on the wrong Card.
//!
//! # Shed order (what gives way as the list narrows)
//!
//! In every band the **title** (or a worktree's name) gives way first — it truncates with
//! [`Structure::Truncate`] — because every fact column is a fixed block against the right edge;
//! the badge glyphs take their cells out of the title. A column that does not hold its text cuts
//! it with the truncation mark, so a cut word is never mistakable for a whole one; the whole
//! title is in the detail pane and `I`.
//!
//! # Overlays
//!
//! An overlay replaces the list viewport (not the footer). Full-width, never a floating box —
//! there is no room for one inside 30 cells. Layout, uniformly:
//!
//! ```text
//! row 0        title
//! row 1        (blank)
//! rows 2..     body
//! last row-1   (blank, if it fits)
//! last row     key line, e.g. "y confirm   n / esc cancel"
//! ```
//!
//! When the area cannot hold all of that, chrome gives way before content, in this order:
//! **the blank separators first, then the key line, and the body never falls below one row while
//! any row is left.** A Finder squeezed to four content rows therefore still shows its
//! input line — an overlay that renders a title and a key hint but not the field you are typing
//! into is worse than useless, and the key hint is the one part the user can do without.
//!
//! Body text that must wrap is rendered with
//! `Paragraph::new(..).wrap(Wrap { trim: true })` — greedy word wrap — so the wrapping is
//! ratatui's, deterministic, and asserted in the snapshot tests rather than reinvented. It is also
//! the one widget here that does *not* filter control characters out of its text, so everything
//! handed to it goes through `dialog_text` first.
//!
//! # What the renderer may not do
//!
//! - No state it was not handed. A row's glyph comes from
//!   [`CardState`] via [`theme`](crate::theme); there is no
//!   "probably still Busy" path, and a `CardId` in a Crypt with no `Card` in `derived.cards`
//!   renders as a visible placeholder rather than vanishing.
//! - No empty-state that overclaims. An empty sidebar renders "no Raised Sessions"; an
//!   unrefreshed Catalog renders "Catalog not loaded" — never "no matches"
//!   ([`CatalogView::is_loaded`](crate::catalog::CatalogView::is_loaded)).
//! - No colour-only meaning. Every state carries its own shape (the tier's glyph); its word is on
//!   the attention row's reason, the selected row's second line, `I` and the detail pane; colour
//!   is decoration.
//!
//! # Shared with mouse hit-testing
//!
//! A click has to answer the same question drawing does — "what is at this row?" —
//! [`crate::input::handle_mouse`] answers it from the frame's own [`ListLayout`] (the rows placed
//! with their heights, the same placements [`row_line_at`] resolves), and [`overlay_layout`] plus
//! the frame's own Finder rows and sort indicator ([`FrameLayout::finder_cards`],
//! [`FinderLayout::rows`], [`FrameLayout::finder_sort`]) for the Finder, rather than recomputing
//! any of it. Two independent
//! implementations of "where is row N" would eventually disagree, and a click that disagrees with
//! the screen is exactly the kind of lie the prime directive forbids.

use std::path::Path;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Contested, Crypt, CryptId,
    InertText, ListingProvenance, Location, PaneId, StateReason, TreeKind, short_session_id,
};
use agentlemancer_core::git_facts::{FolderPresence, GitAnswer};
use agentlemancer_core::plan::{ConfirmationDefault, GoChoice};
use agentlemancer_core::ports::PaneObservation;
use agentlemancer_core::sweep::{SweepMark, SweepNote};
use ratatui::Frame;
use ratatui::buffer::{Buffer, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

use agentlemancer_core::lexicon::{Phrase, Term, Words};

use crate::animation::Tip;
use crate::cells::{
    AGENT_COLUMN, agent_glyph_spans, cell_spans, cells_width, proven_merged, worktree_cells,
};

use crate::notice::{NoticeSeverity, Notices};
use crate::state::{
    Armed, DeadAgents, FooterMessage, InfoSubject, Overlay, PaneFocus, SHAKE_FRAMES, Selection,
    ShakeTarget, UiState,
};
use crate::theme::roles::tag_index_for;
use crate::theme::{
    Badge, Design, GlyphTier, Glyphs, Mark, Motion, PerState, Quest, RoleName, SELECTION_BLANK,
    SELECTION_MARKER, Structure, TagIndex, Theme, ThemeMode, age_tag, badge_word, display_title,
    harness_symbol, reason_label, state_label_in,
};
use crate::view::{
    CryptCounts, ListingGap, PaneOccupant, Row, Section, UiView, chamber_of_card, crypt_title,
    find_chamber, worktree_name,
};

mod cockpit;
mod effects;
mod finder;
mod immersive;
mod ledger;
pub(crate) mod mascot;
mod overlays;
mod spell_bar;
mod title;

pub(crate) use cockpit::shake_displaced;
pub use finder::{
    FinderTitleRight, drawn_finder_items, finder_banner_row, finder_body_height, finder_close_at,
    finder_count_text, finder_sort_at, finder_sort_text, finder_title_right, finder_value_hint,
    first_visible_finder_card, visible_finder_cards,
};
use finder::{draw_finder, finder_close_column, finder_rows};
pub use ledger::ledger_targets;
pub use overlays::{
    GO_PICKER_TAB_ORDER, info_lines, info_scroll_limit, page_display_lines, page_scroll_limit,
    project_info_lines,
};
use overlays::{
    PickerKind, age_words, base_name, draw_confirm, draw_force_remove, draw_help, draw_info,
    draw_new_worktree, draw_notices, draw_picker, draw_prune, draw_rename, draw_summon, find_crypt,
    inapplicable_words, info_display_lines, info_fact_on_screen, short_oid, upstream_name, yes_no,
};

pub use cockpit::{
    ActionKey, ActionZone, Band, COCKPIT_WIDTH, Column, DetailLayout, DetailLine, FinderLayout,
    FrameLayout, FullFactsRoute, LIST_CAP, Layout, ListLayout, ListMore, Overflow,
    PANE_FACTS_INNER, PANE_MIN, Pane, PaneForm, PlacedRow, detail_actions, detail_lines,
    finder_actions, finder_note, frame_layout, pane_width, planned_pr_rows, preview_row,
    preview_row_in, preview_target, table_columns,
};

/// The width the sidebar is designed for, in cells.
pub const DESIGN_WIDTH: u16 = 40;

/// The narrowest width the layout is held honest at, in cells. Below it, drawing still succeeds
/// and still truncates rather than lying — it is simply not a width anyone should choose.
pub const MIN_WIDTH: u16 = 30;

/// The footer's resting text: the keys worth knowing, short enough to fit [`MIN_WIDTH`] whole.
///
/// Deliberately fits without truncation — a truncated key hint teaches the wrong key. It names
/// `?` rather than trying to list a map that has outgrown one line: the whole map lives in
/// [`crate::input::KEY_HELP`] and the `?` overlay renders it.
pub const FOOTER_HINT: &str = "j/k move  ? keys  q quit";

/// The key line under the confirmation overlay — the fixed, default-blind shape every
/// confirmation before `ADR-0020` drew (`Confirmation::default` was always `Yes`).
pub const CONFIRM_KEYS: &str = "y confirm   n / esc cancel";

/// The key line under the confirmation overlay, naming which answer `enter` picks
/// (`ADR-0020`, D8: "the drawn dialog must show which answer is the default").
///
/// # Builder's contract
///
/// `ConfirmationDefault::Yes` reads exactly like [`CONFIRM_KEYS`] today (unchanged rendering for
/// every pre-arc confirmation, `SlayLive`/`ResurrectSuperseded` included — a regression this
/// function's own test pins). `ConfirmationDefault::No` reads differently, naming `enter`
/// alongside `n`/`esc` as what already declines. Both arms join their Yes-phrase and No-phrase
/// with exactly the same three-space separator [`CONFIRM_KEYS`] already uses — a promise
/// [`confirm_key_zones`] depends on structurally, not a coincidence of wording — so any future
/// change to either phrase must keep the separator, never remove it. `draw_confirm` (this file)
/// calls this instead of the bare `CONFIRM_KEYS` constant.
///
/// Takes `words` and matches it exhaustively alongside `default`, per D17's own routing rule
/// (`F20-I1`): every new user-facing sentence is written out per vocabulary, never left
/// unrouted, even where — as here — there is no domain noun in "y"/"n"/"esc"/"enter"/"confirm"/
/// "cancel" for the lexicon to translate, so both vocabularies read identically on purpose. The
/// identical arms are two separate arms, not a merged `|` pattern (`F16-I3`'s own precedent),
/// with `#[expect(clippy::match_same_arms)]` recording that the duplication is deliberate.
#[must_use]
#[expect(
    clippy::match_same_arms,
    reason = "each vocabulary's sentence is its own arm, even where the two read the same"
)]
pub fn confirm_keys_for(default: ConfirmationDefault, words: Words) -> &'static str {
    match (default, words) {
        (ConfirmationDefault::Yes, Words::Necromancer) => CONFIRM_KEYS,
        (ConfirmationDefault::Yes, Words::Plain) => CONFIRM_KEYS,
        (ConfirmationDefault::No, Words::Necromancer) => "y confirm   n/esc/enter cancel",
        (ConfirmationDefault::No, Words::Plain) => "y confirm   n/esc/enter cancel",
    }
}

/// The three spaces every [`confirm_keys_for`] arm uses to separate its Yes-phrase from its
/// No-phrase — [`confirm_key_zones`]'s only splitting rule, and the reason [`confirm_keys_for`]'s
/// own doc states it as a promise rather than an incidental fact about today's wording.
const CONFIRM_KEY_SEPARATOR: &str = "   ";

/// The confirm dialog's keys row, split into the exact cells the Yes-phrase and No-phrase were
/// actually drawn on — never a fraction of the row, never a cell the screen left blank
/// (`ADR-0020`, A10/D15; tightened by review finding `F14-I1`, which found an
/// earlier width-midpoint split making *every* cell in the row actionable, including blank
/// padding, a click on which would fire an answer the screen never showed).
///
/// Reads [`confirm_keys_for`]`(default, words)`, [`truncate`]s it exactly as `overlay_chrome`
/// would draw it at this `area`'s own width, then splits the **truncated** text on
/// `CONFIRM_KEY_SEPARATOR` — so hit-testing can never disagree with what a narrow frame
/// actually left on screen. `None` when the area draws no keys row at all (too short —
/// [`overlay_layout`]'s own case), *or* when truncation cut so deep the separator itself no
/// longer survives (nothing distinguishable to click, keyboard still works) — both read as
/// "nothing here the screen can promise a click means."
#[must_use]
pub fn confirm_key_zones(
    area: Rect,
    default: ConfirmationDefault,
    words: Words,
) -> Option<(Rect, Rect)> {
    let (_, keys_row) = overlay_layout(area);
    let row = keys_row?;
    let drawn = truncate(confirm_keys_for(default, words), area.width);
    let split = drawn.find(CONFIRM_KEY_SEPARATOR)?;
    let no_start = split + CONFIRM_KEY_SEPARATOR.len();
    let yes = Rect::new(area.x, row, u16::try_from(split).unwrap_or(0), 1);
    let no = Rect::new(
        area.x + u16::try_from(no_start).unwrap_or(0),
        row,
        u16::try_from(drawn.len() - no_start).unwrap_or(0),
        1,
    );
    Some((yes, no))
}

// ---- the header count (`ADR-0029`, A8: `◆n ✓m`; `ADR-0035`'s 2026-10-18 note: `n dead hidden`) --

/// The numbers drawn above the list: how many tracked Cards wait, how many are Done, and how many
/// Dead agents `.` keeps off the list.
///
/// A count, not a row: it is chrome like the footer, never selectable and never clickable
/// ([`header_count`]'s own doc says where its one line is taken from). The line is
/// `<waiting glyph><n> <done glyph><m>` — two glyph cells, two decimal counts, one separating
/// space, never padded, never elided, never truncated to push a Card line off — drawn only when
/// `n + m` is not zero, and `<k> dead hidden` at the line's right end while `k` is not zero:
/// `draw_header_count` spells it, and `draw_list` lays the rows out in the lines left below it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeaderCount {
    /// Tracked Cards in [`CardState::Waiting`].
    pub waiting: usize,
    /// Tracked Cards in [`CardState::Done`].
    pub done: usize,
    /// Tracked Cards in [`CardState::Dead`] while the list hides Dead agents
    /// ([`DeadAgents::Hidden`]); `0` while it shows them.
    pub dead_hidden: usize,
}

impl HeaderCount {
    /// How many lines of the list viewport this count takes: one, or none when it has nothing to
    /// say ([`header_count`]: zero counts draw no line at all).
    #[must_use]
    pub const fn lines(self) -> u16 {
        if self.waiting + self.done + self.dead_hidden == 0 {
            0
        } else {
            1
        }
    }
}

/// The count above the list, over **every** tracked, un-buried Card this tick.
///
/// Counted from [`Derived::cards`](agentlemancer_core::reconcile::Derived::cards) rather than from the
/// rows: the number answers *somebody-needs-me*, not *what-the-viewport-shows*, so a Card inside a
/// collapsed Crypt, behind a closed Lineage fold, parked in the Shadowrealm or detached from any
/// terminal is counted exactly like one on screen — scrolling and folding are the operator's own
/// acts, and a Done parked out of sight is the case the number exists for. A Card this tick has
/// no state for is counted as neither: absence is absence, never a guess.
///
/// The hidden count follows the same rule: while `dead` is [`DeadAgents::Hidden`] it is every
/// Dead Card this tick, folded or collapsed alike, because `.` hides every one of them — so the
/// list is never silent about what it leaves out.
///
/// Draws nothing when every number is zero — which is why every frame without a Waiting or Done
/// Card and with Dead agents shown, including every geometry fixture written before `ADR-0029`,
/// is byte-identical to what it was. [`HeaderCount::lines`] is the one place the list layout and
/// the mouse hit-test read that from, so drawing and hit-testing cannot disagree about where the
/// list starts.
#[must_use]
pub fn header_count(view: &UiView<'_>, dead: DeadAgents) -> HeaderCount {
    let mut count = HeaderCount::default();
    for card in &view.derived.cards {
        match card.state {
            CardState::Waiting => count.waiting += 1,
            CardState::Done => count.done += 1,
            CardState::Dead => match dead {
                DeadAgents::Shown => {}
                DeadAgents::Hidden => count.dead_hidden += 1,
            },
            CardState::Busy | CardState::Idle | CardState::Unknown => {}
        }
    }
    count
}

/// Draws one frame.
///
/// Reads `view` and `ui` and mutates neither (the renderer never moves the selection). Total:
/// any area, including one too small for a single Card, produces a frame rather than a panic;
/// a zero-height area draws nothing at all.
///
/// Backend-generic through ratatui's own `Backend` seam — `CrosstermBackend` in production,
/// `TestBackend` in tests. We define no port of our own (ARCHITECTURE.md "Dependency strategy":
/// two adapters already exist upstream).
pub fn draw(frame: &mut Frame<'_>, view: &UiView<'_>, ui: &UiState) {
    draw_in(frame, frame.area(), view, ui);
}

/// One frame [`draw_in`] really drew into an off-screen `width` × `height` buffer, returned as the
/// layout drawn — what `TerminalSession::draw_within` returns in production. The test seam a
/// shell test draws its frames through, so the lanes are told of a frame that was drawn (R22,
/// R40). Only built with the `testkit` feature.
#[cfg(feature = "testkit")]
#[must_use]
pub fn drawn_frame(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> FrameLayout {
    // The test backend's error type is `Infallible`: neither step can fail.
    let Ok(mut terminal) =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height));
    let mut drawn = None;
    let Ok(_) = terminal.draw(|frame| drawn = Some(draw_in(frame, frame.area(), view, ui)));
    drawn.unwrap_or_else(|| frame_at(view, ui, 0, 0))
}

/// One frame [`draw`]n into an off-screen `width` × `height` buffer, as its lines of text (each
/// line's cell symbols joined, trailing blanks trimmed) — the test seam a crate without ratatui
/// (the `agentlemancer` shell, `crates/agentlemancer/Cargo.toml`) reads the rendered sidebar through, so a
/// gather's real `Derived` can be checked against what the screen actually shows. Only built
/// with the `testkit` feature, which only dev-dependencies enable.
#[cfg(feature = "testkit")]
#[must_use]
pub fn frame_lines(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> Vec<String> {
    // The test backend's error type is `Infallible`: neither step can fail.
    let Ok(mut terminal) =
        ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height));
    let Ok(_) = terminal.draw(|frame| draw(frame, view, ui));
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| {
                    buffer
                        .cell((x, y))
                        .map_or(" ", ratatui::buffer::Cell::symbol)
                })
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

/// [`draw`] into `area` rather than the whole frame — the seam the shell uses to draw **no wider
/// than the room its pane actually has** when the mux reports the pane wider than that
/// (`agentlemancer_core::ports::DrawLimit`, `ADR-0025`'s 2026-09-08 addendum). Cells outside `area`
/// are left untouched, which ratatui's diff renders as cleared — so nothing of agentlemancer's is
/// painted where a neighbouring pane is drawn.
///
/// `area` is clamped to the frame's **actual** area before anything is laid out, so a terminal
/// that shrank since the caller last measured it is drawn at its real size, never past its edge.
/// Returns the frame's one geometry ([`frame_layout`]) exactly as drawn — the value the caller
/// plans the lanes with after the draw (R22, R40), so what the lanes may read and what the
/// frame shows cannot diverge. [`frame_layout`] is a pure function of the state and the area:
/// for the same state and area every consumer computes this same value.
pub fn draw_in(frame: &mut Frame<'_>, area: Rect, view: &UiView<'_>, ui: &UiState) -> FrameLayout {
    let area = area.intersection(frame.area());
    let layout = frame_layout(view, ui, area);
    draw_frame(frame, view, ui, &layout);
    layout
}

/// [`frame_layout`] for a `width` × `height` frame at the origin — the seam a shell, which holds
/// no ratatui type of its own (`lib.rs`'s deviation 4), computes a frame's one geometry through
/// from the current state, immediately before it acts on it (the lanes, the fact lane's plan).
#[must_use]
pub fn frame_at(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> FrameLayout {
    frame_layout(view, ui, Rect::new(0, 0, width, height))
}

/// How many cells `text` takes when this renderer draws it: each grapheme as ratatui's buffer
/// measures it (`CellWidth`, `unicode-width` on the whole grapheme — so `❤️`, a ZWJ family, a flag
/// or a keycap are each one wide grapheme), control characters skipped as the buffer skips them.
#[must_use]
pub fn display_cells(text: &str) -> u16 {
    Span::raw(text)
        .styled_graphemes(Style::default())
        .fold(0u16, |used, grapheme| {
            used.saturating_add(grapheme.symbol.cell_width())
        })
}

/// [`truncate_in`] that **never cuts through a grapheme** (ADR-0058): the same contract — it
/// fits ⇒ unchanged, else the longest prefix plus the tier's mark, never wider than `max_cells`, `0` ⇒
/// empty, `1` ⇒ the mark — but it walks graphemes measured exactly as [`display_cells`] measures them,
/// so a ZWJ sequence, a flag, a keycap, a skin-toned emoji or a base with its combining mark is kept or
/// dropped whole. Used by the Spell bar's names and file names only.
#[must_use]
pub(crate) fn truncate_graphemes_in(text: &str, max_cells: u16, glyphs: Glyphs) -> String {
    if max_cells == 0 {
        return String::new();
    }
    if display_cells(text) <= max_cells {
        return text.to_owned();
    }
    let mark = glyphs.structure(Structure::Truncate);
    let mark_cells = display_cells(mark);
    if max_cells <= mark_cells {
        return mark.to_owned();
    }
    let budget = max_cells - mark_cells;
    let mut kept = String::new();
    let mut used: u16 = 0;
    for grapheme in Span::raw(text).styled_graphemes(Style::default()) {
        let cells = grapheme.symbol.cell_width();
        if used.saturating_add(cells) > budget {
            break;
        }
        used += cells;
        kept.push_str(grapheme.symbol);
    }
    kept.push_str(mark);
    kept
}

/// Splits one screen line read back from a terminal at the list's right edge: the text in its
/// first `list_width` **cells** (the list's width, [`LIST_CAP`] once the pane is drawn), and the
/// rest. Measured grapheme by grapheme exactly as the renderer's buffer measures what it draws
/// ([`display_cells`]), so a wide character or an emoji sequence (variation selector, ZWJ, flag,
/// keycap) is one grapheme of its drawn width and a combining mark stays with its base. A
/// grapheme that would cross the list's last cell starts the right side. The journeys' seam for
/// "the list column" (R20).
#[must_use]
pub fn split_list_column(line: &str, list_width: u16) -> (&str, &str) {
    let start = line.as_ptr() as usize;
    let mut used: u16 = 0;
    let span = Span::raw(line);
    for grapheme in span.styled_graphemes(Style::default()) {
        let cells = grapheme.symbol.cell_width();
        if used.saturating_add(cells) > list_width {
            // The grapheme is a slice of `line` itself (`Span::raw` borrows it): its offset.
            let offset = (grapheme.symbol.as_ptr() as usize).saturating_sub(start);
            return line.split_at_checked(offset).unwrap_or((line, ""));
        }
        used = used.saturating_add(cells);
    }
    (line, "")
}

/// Draws one frame from its one geometry (R22): `layout`, computed by [`draw_in`] from the
/// frame's actual area. Nothing here recomputes a footer, a height, a split or a row's place.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per overlay, each drawn by its own function"
)]
fn draw_frame(frame: &mut Frame<'_>, view: &UiView<'_>, ui: &UiState, layout: &FrameLayout) {
    if layout.area.width == 0 || layout.area.height == 0 {
        return;
    }
    let content_area = layout.content;

    match ui.overlay() {
        Overlay::None if ui.immersive() && ui.waiting_for_first_snapshot() => {
            // The title screen takes the whole content: the list and the detail pane have no
            // world to show yet.
            title::draw_title(frame.buffer_mut(), view, ui, content_area);
        }
        Overlay::None => {
            draw_list(frame.buffer_mut(), view, ui, &layout.list);
            if let Some(detail) = &layout.detail {
                cockpit::draw_detail(frame.buffer_mut(), view, ui, detail);
            }
            if ui.immersive() {
                effects::paint_effects(frame.buffer_mut(), ui, layout);
                mascot::draw_mascot(frame.buffer_mut(), ui, &layout.list);
            }
        }
        Overlay::Finder {
            query,
            selected,
            scope,
        } => {
            draw_finder(
                frame.buffer_mut(),
                view,
                ui,
                query,
                selected.as_ref(),
                scope.as_ref(),
                layout,
            );
            if let Some(detail) = layout
                .finder
                .as_ref()
                .and_then(|finder| finder.detail.as_ref())
            {
                cockpit::draw_detail(frame.buffer_mut(), view, ui, detail);
            }
        }
        Overlay::Rename {
            card,
            current,
            input,
        } => {
            draw_rename(frame.buffer_mut(), ui, card, current, input, content_area);
        }
        Overlay::Summon {
            folder, harness, ..
        } => {
            draw_summon(
                frame.buffer_mut(),
                folder,
                *harness,
                content_area,
                ui.words(),
            );
        }
        Overlay::NewWorktree {
            project,
            input,
            stage,
            ..
        } => draw_new_worktree(frame, ui, (project, input, stage), content_area),
        Overlay::LandingPicker {
            chamber, selected, ..
        } => {
            draw_picker(
                frame.buffer_mut(),
                view,
                ui,
                chamber,
                GoChoice::Place(*selected),
                (content_area, PickerKind::Landing),
            );
        }
        Overlay::Spellbook(state) => {
            crate::spellbook::draw_spellbook(
                frame.buffer_mut(),
                content_area,
                state,
                ui.words(),
                ui.design(),
            );
        }
        Overlay::Confirm(confirmation) => draw_confirm(frame, ui, confirmation, content_area),
        Overlay::ForceRemove {
            offer,
            input,
            mismatch,
        } => draw_force_remove(frame, ui, (offer, input, *mismatch), content_area),
        Overlay::Prune { project, stage, .. } => {
            draw_prune(frame, ui, (project, stage), content_area);
        }
        Overlay::PortalPicker { selected } => {
            draw_portal_picker(
                frame.buffer_mut(),
                ui,
                view,
                selected.as_ref(),
                content_area,
            );
        }
        Overlay::Notices => draw_notices(frame, ui, view.notices, content_area),
        Overlay::Help => draw_help(frame.buffer_mut(), ui, content_area),
        Overlay::Info {
            subject, scroll, ..
        } => {
            draw_info(frame.buffer_mut(), view, ui, subject, *scroll, content_area);
        }
        Overlay::GoToPicker { chamber, selected } => {
            draw_picker(
                frame.buffer_mut(),
                view,
                ui,
                chamber,
                *selected,
                (content_area, PickerKind::Go),
            );
        }
    }

    draw_footer(frame.buffer_mut(), ui, layout);
    if ui.monochrome() {
        monochrome_pass(frame.buffer_mut(), layout.area);
    }
}

/// Under `NO_COLOR` no cell of the frame carries a colour (ADR-0054's OP-11 note, A18): the last statement of
/// [`draw_frame`] resets every cell's `fg`, `bg` and `underline_color` in `area` to [`Color::Reset`] and
/// touches nothing else. crossterm writes nothing for a colour under `NO_COLOR` but still wraps that nothing in an
/// empty `ESC [ m`, which resets every attribute, so a bold, dim or reverse cell whose colours differ from its
/// neighbour's would arrive written bold and at once reset. Running after every site that builds a `Style`, the pass
/// cannot be bypassed by a future one.
fn monochrome_pass(buf: &mut Buffer, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.fg = Color::Reset;
                cell.bg = Color::Reset;
                cell.underline_color = Color::Reset;
            }
        }
    }
}

/// How many lines `row` takes this frame: a pure function of the row, `ui`'s selection, words and
/// glyphs, **computed once per frame** by `cockpit::list_layout`
/// into [`ListLayout::heights`]; drawing, scrolling and hit-testing all read that one result
/// (`ADR-0035`, R1), so they cannot disagree about what fits or where a row is.
///
/// Every row is one line except the **selected row of a Waiting, Done or Busy agent**, its
/// attention row or its agent row alike (Arc 18, Q8 (a), amended 2026-10-21): two in
/// every band, its second line saying where, which harness and why ([`grown_second_line`]).
/// Quiet rows, folded ancestors, headers, worktree rows and the divider never grow. No row
/// leaves a blank line after itself.
fn row_lines(view: &UiView<'_>, row: &Row, ui: &UiState) -> u16 {
    // A selected worktree row of the swept project grows to say why it has, or has no, box
    // (`ADR-0045`): the layout, the drawing and the hit test all read this one height.
    if let Row::ChamberRow { group, .. } = row
        && ui.sweep().is_some_and(|sweep| &sweep.crypt == group)
        && ui
            .selection()
            .is_some_and(|selection| row.is_selected_by(selection))
    {
        return 2;
    }
    let kind = match row {
        Row::AttentionCard { card, .. } => Some((card, CardRow::Attention)),
        Row::Card { card } => Some((card, CardRow::Agent)),
        Row::SectionHeader { .. }
        | Row::Divider
        | Row::CryptHeader { .. }
        | Row::ChamberRow { .. }
        | Row::FoldedCard { .. } => None,
    };
    let Some((card, kind)) = kind else {
        return 1;
    };
    if !ui
        .selection()
        .is_some_and(|selection| row.is_selected_by(selection))
    {
        return 1;
    }
    let Some(found) = view.derived.cards.iter().find(|found| found.id == *card) else {
        // A placeholder attention row grows to say why it has nothing to show (its second line);
        // a placeholder agent row is a quiet row.
        return match kind {
            CardRow::Attention => 2,
            CardRow::Agent => 1,
        };
    };
    let per_state = ui.design().glyphs().per_state();
    if AgentText::of(view, found, kind, ui.mode(), per_state).grows() {
        2
    } else {
        1
    }
}

/// One row's lines from a frame's heights, `1` for an index past them — total, never a panic.
fn lines_at(heights: &[u16], index: usize) -> u16 {
    heights.get(index).copied().unwrap_or(1)
}

/// The first row the viewport shows, so that the selected row is fully visible.
///
/// Derived, not remembered (see [`UiState`]): the answer is a pure function of the rows, their
/// heights this frame ([`ListLayout::heights`]), the selection, and the height, so it cannot be
/// stale after a collapse hid the rows it was counting, after `reconcile` rebuilt the list, after
/// a resize, or after the selection moved off a grown row and shrank it.
///
/// The rule, exactly: the **smallest** start from which the selected row still fits whole inside
/// `height` — less the last line when rows follow the selection, which the viewport keeps for
/// the `… n more` count of what is below (with one-line rows a viewport is otherwise filled
/// exactly, and rows below it would vanish without a word). So a selection that fits from the
/// top keeps the list at the top (scrolling back up re-pins to row 0), and a selection below the
/// fold scrolls just far enough, landing just above the count. Documented consequence: there is
/// no independent scroll offset — the view follows the selection and nothing else.
///
/// `0` when there is no selection, when it names no row this tick, or when the rows are empty:
/// with nothing to keep visible, the honest default is the beginning of the list.
#[must_use]
pub fn first_visible_row(
    all_rows: &[Row],
    heights: &[u16],
    selection: Option<&Selection>,
    height: u16,
) -> usize {
    first_visible_row_led(all_rows, heights, &[], selection, height)
}

/// [`first_visible_row`] with the frame's [`ListLayout::leads`]: the blank lines the attention
/// sections and the divider are separated by (`ADR-0051`) take room in the viewport
/// like a row's lines, except at its first line — a gap separates two drawn rows. Leads parallel
/// `all_rows`; an index past them has none.
#[must_use]
pub fn first_visible_row_led(
    all_rows: &[Row],
    heights: &[u16],
    leads: &[u16],
    selection: Option<&Selection>,
    height: u16,
) -> usize {
    let Some(selected) = selection.and_then(|selection| {
        all_rows
            .iter()
            .position(|row| row.is_selected_by(selection))
    }) else {
        return 0;
    };

    let height = usize::from(height);
    let mut start = selected;
    let below = usize::from(selected + 1 < all_rows.len());
    let mut used = usize::from(lines_at(heights, selected)) + below;
    // The selected row's own lead counts once a row is placed above it.
    while start > 0 {
        // Extending the start up by one row makes the old first row follow another: its lead now
        // counts.
        let previous =
            usize::from(lines_at(heights, start - 1)) + usize::from(lead_at(leads, start));
        if used + previous > height {
            break;
        }
        used += previous;
        start -= 1;
    }
    start
}

/// A row's lead from a frame's leads, `0` for an index past them.
fn lead_at(leads: &[u16], index: usize) -> u16 {
    leads.get(index).copied().unwrap_or(0)
}

/// The lead of every row of `rows`, parallel to it: `1` for the WORKING section header when a
/// NEEDS YOU header precedes it, `1` for the divider, `0` for every other row (`ADR-0051`).
/// A section hidden or empty draws no header, so no lead exists for it; the
/// divider exists only after a drawn section (`view::rows`).
#[must_use]
pub fn row_leads(rows: &[Row]) -> Vec<u16> {
    let mut needs_you_seen = false;
    rows.iter()
        .map(|row| match row {
            Row::SectionHeader {
                section: Section::NeedsYou,
                ..
            } => {
                needs_you_seen = true;
                0
            }
            Row::SectionHeader {
                section: Section::Working,
                ..
            } => u16::from(needs_you_seen),
            Row::Divider => 1,
            Row::AttentionCard { .. }
            | Row::CryptHeader { .. }
            | Row::ChamberRow { .. }
            | Row::FoldedCard { .. }
            | Row::Card { .. } => 0,
        })
        .collect()
}

/// The display width of `text`, ratatui's own reckoning — the single measurement every width
/// decision in this module shares with [`truncate`].
fn cell_width(text: &str) -> u16 {
    u16::try_from(Span::raw(text).width()).unwrap_or(u16::MAX)
}

/// One [`Row`] as laid out in a viewport: which row it is, and where its lines start and end,
/// relative to the top of the viewport (`y == 0` is the viewport's first line).
///
/// The unit [`visible_rows`] walks in, and the unit [`row_line_at`] searches — the same value
/// twice, so drawing and hit-testing cannot independently miscompute where a row sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VisibleRow {
    /// This row's index into the full row list (not just the visible slice).
    index: usize,
    /// The line, relative to the viewport's top, this row's first line occupies.
    y: u16,
    /// How many lines this row occupies this frame ([`ListLayout::heights`]).
    lines: u16,
}

/// Walks `all_rows[start..]` and lays each one out in a viewport `height` lines tall, one after
/// another with no blank between them, stopping the instant a row would not fit whole (a grown
/// row is drawn with both its lines or not at all) — or would take the viewport's **last** line
/// while more rows follow it: that line is the `… n more` count's, so what is hidden below is
/// always visible as a count. The first row placed is exempt, so a viewport of one line still
/// shows a row ([`first_visible_row`] makes it the selection).
///
/// Returns the rows that fit, whether rows are hidden below with a line left to count them on,
/// and the first unused line — where the "… n more" indicator belongs, immediately after the
/// last visible row.
///
/// The single layout computation [`draw_list`] draws from and [`row_line_at`] hit-tests
/// against — extracted so the two can never disagree about which line a row is on (the prime
/// directive's "never lie", applied to clicks: a divergence here would let a click select a row
/// the screen shows something else at).
fn visible_rows(
    all_rows: &[Row],
    heights: &[u16],
    leads: &[u16],
    start: usize,
    height: u16,
) -> (Vec<VisibleRow>, bool, u16) {
    let mut result = Vec::new();
    let mut y: u16 = 0;
    for index in start..all_rows.len() {
        if y >= height {
            return (result, false, y);
        }
        // A gap separates two drawn rows: none opens the viewport.
        let lead = if result.is_empty() {
            0
        } else {
            lead_at(leads, index)
        };
        let lines = lines_at(heights, index);
        let follows = index + 1 < all_rows.len();
        let takes_count_line = follows && y + lead + lines == height && !result.is_empty();
        if lead + lines > height - y || takes_count_line {
            return (result, true, y);
        }
        result.push(VisibleRow {
            index,
            y: y + lead,
            lines,
        });
        y += lead + lines;
    }
    (result, false, y)
}

/// The index into `all_rows` that the viewport line `offset` belongs to, **and** which of that
/// row's own lines `offset` is (`0` for its first line, `1` for a grown attention row's second) —
/// in the same viewport `draw_list` draws (`start` from [`first_visible_row`], `heights` the
/// frame's [`ListLayout::heights`], `height` the same content area's height). The pure half of
/// mouse hit-testing, shared with drawing through `visible_rows` so a click can never select a row
/// the renderer did not put there: a click on a grown row's second line names that row, and a
/// click on the line below it names the row drawn there.
///
/// `None` on the "… n more" leftover line, past the last drawn row, or when `offset` is not
/// covered by any row at all (an empty list, or a `height` of `0`).
#[must_use]
pub fn row_line_at(
    all_rows: &[Row],
    heights: &[u16],
    leads: &[u16],
    start: usize,
    height: u16,
    offset: u16,
) -> Option<(usize, u16)> {
    let (visible, _overflow, _next) = visible_rows(all_rows, heights, leads, start, height);
    visible
        .into_iter()
        .find(|entry| offset >= entry.y && offset < entry.y + entry.lines)
        .map(|entry| (entry.index, offset - entry.y))
}

/// The row index alone, in the same viewport [`row_line_at`] resolves.
#[must_use]
pub fn row_index_at(
    all_rows: &[Row],
    heights: &[u16],
    leads: &[u16],
    start: usize,
    height: u16,
    offset: u16,
) -> Option<usize> {
    row_line_at(all_rows, heights, leads, start, height, offset).map(|(index, _line)| index)
}

/// Where the list viewport sits in a content `area` once the header count has taken its line —
/// the same line [`draw_header_count`] takes, for [`planned_fact_rows`], which lays out without
/// drawing.
fn list_area(header: HeaderCount, area: Rect) -> Rect {
    let taken = header.lines().min(area.height);
    Rect {
        x: area.x,
        y: area.y + taken,
        width: area.width,
        height: area.height - taken,
    }
}

/// Draws the list viewport from the frame's [`ListLayout`]: the header count, then each row
/// [`frame_layout`] placed — the sections, the divider, the project headers, worktree rows and
/// agent rows — and the `… n more` line. The scroll, every row's line and every row's height
/// come from the layout, never recomputed here.
fn draw_list(buf: &mut Buffer, view: &UiView<'_>, ui: &UiState, list: &ListLayout) {
    let area = list.area;
    if area.width == 0 || area.height == 0 {
        return;
    }
    if list.empty {
        let empty = if ui.waiting_for_first_snapshot() {
            "observing the first tick..."
        } else {
            Phrase::EmptySidebar.display(ui.words())
        };
        buf.set_string(
            area.x,
            area.y,
            truncate(empty, area.width),
            Style::default(),
        );
        return;
    }
    // The header count owns the viewport's first line whenever it has anything to say (A8,
    // `ADR-0029`), and pays for it out of the list's own height: the rows, the scroll and the
    // "… n more" indicator lay out in what is left below it (`ListLayout::rows_area`).
    draw_header_count(buf, ui, area, list.header);
    let area = list.rows_area;
    let selection = ui.selection();

    for placed in &list.placed {
        let row = &placed.row;
        let y = placed.y;
        let selected = selection.is_some_and(|selection| row.is_selected_by(selection));
        // The arrow is drawn where the frame placed its click zone, shake included.
        let arrow = drawn_arrow(placed);
        let card_at = |card: &CardId| CardPlacement {
            x: area.x,
            y,
            width: area.width,
            selected,
            shaken: shake_for(ui, card),
            band: list.band,
            lines: placed.lines,
        };
        match row {
            Row::SectionHeader { section, count } => {
                draw_section_header(buf, ui, (area.x, y, area.width), *section, *count);
            }
            Row::AttentionCard { card, .. } => {
                draw_attention_card(buf, view, ui, card, card_at(card));
            }
            Row::Divider => draw_divider(buf, ui, area.x, y, area.width),
            Row::CryptHeader { group, .. } => {
                let (x, width) = shaken_bounds(area.x, area.width, header_shake_for(ui, group));
                if let Some(facts) = CryptHeaderFacts::of(row) {
                    let at = CryptHeaderPlacement {
                        x,
                        y,
                        width,
                        selected,
                        arrow,
                    };
                    draw_crypt_header(buf, ui, at, facts);
                }
            }
            Row::ChamberRow { chamber, .. } => {
                draw_chamber_row(
                    buf,
                    view,
                    ui,
                    chamber,
                    CryptHeaderPlacement {
                        x: area.x,
                        y,
                        width: area.width,
                        selected,
                        arrow,
                    },
                    list.band,
                );
            }
            Row::FoldedCard { card, .. } => {
                draw_folded_card(buf, ui, view, card, card_at(card));
            }
            Row::Card { card } => {
                draw_agent_row(buf, view, ui, (card, arrow), card_at(card));
            }
        }
    }

    if let Some(more) = list.more {
        // A grown row is drawn whole or not at all: the leftover line says how much is below.
        buf.set_string(
            area.x,
            more.y,
            truncate(&more_indicator(more.hidden), area.width),
            Style::default(),
        );
    }
}

/// The worktree rows the fact lane should ask about next (`ADR-0032` "facts" lane):
/// only rows on screen in `frame`, the frame's one geometry (R22). While the info overlay
/// shows a worktree, that worktree alone; while no overlay is open, every worktree row the list
/// viewport shows ([`FrameLayout::list_rows`]), top to bottom; while any other overlay owns the
/// surface (the Finder, a project's info, the go-to picker…), none — the list is not drawn, so no
/// badge is on screen.
///
/// A row scrolled out of view, or inside a collapsed project, is not planned: its badge is not on
/// screen, so a git call for it would buy nothing the user can see. The gather intersects this
/// plan with its own drawn rows and asks about at most four.
#[must_use]
pub fn planned_fact_rows(ui: &UiState, frame: &FrameLayout) -> Vec<ChamberId> {
    if let Overlay::Info {
        subject: InfoSubject::Chamber(chamber),
        ..
    } = ui.overlay()
    {
        return vec![chamber.clone()];
    }
    frame
        .list_rows
        .iter()
        .filter_map(|row| match row {
            Row::ChamberRow { chamber, .. } => Some(chamber.clone()),
            Row::SectionHeader { .. }
            | Row::AttentionCard { .. }
            | Row::Divider
            | Row::CryptHeader { .. }
            | Row::Card { .. }
            | Row::FoldedCard { .. } => None,
        })
        .collect()
}

/// One section's header line: the section's name in capitals and how many Cards it lists
/// (`NEEDS YOU 3`), bold, never selected. `Working` is passive ink, `text.dim`;
/// `Needs you` wears `state.waiting`, the colour that summons a human, so a section that only
/// exists while someone is needed is seen at a glance (the operator's ruling, 2026-10-21) — and,
/// while the list animates, a `text.selected` head shimmers across it one cell per frame
/// (`ADR-0041`). The count is beside the word, so neither the colour nor the motion carries
/// meaning of its own. `at` is `(x, y, width)`.
fn draw_section_header(
    buf: &mut Buffer,
    ui: &UiState,
    at: (u16, u16, u16),
    section: Section,
    count: usize,
) {
    let (x, y, width) = at;
    let theme = ui.design().theme();
    if ui.immersive() {
        draw_section_bar(buf, ui, at, section, count);
        return;
    }
    let (term, role) = match section {
        Section::NeedsYou => (Term::NeedsYou, RoleName::StateWaiting),
        Section::Working => (Term::Working, RoleName::TextDim),
    };
    let text = truncate(
        &format!("{} {count}", term.display(ui.words()).to_uppercase()),
        width,
    );
    let style = Style::default()
        .fg(theme.color(role))
        .add_modifier(Modifier::BOLD);
    buf.set_string(x, y, &text, style);
    if let (Section::NeedsYou, Some(frame)) = (section, ui.shimmer_frame()) {
        sweep(
            buf,
            (x, y, cell_width(&text)),
            frame,
            theme.color(role),
            theme.color(RoleName::TextSelected),
            false,
        );
    }
}

/// How far the NEEDS YOU bar's ground is moved from `surface.base` toward `state.waiting`
/// (the toy's `section_row`); the header text clears 4.5:1 on it in every shipped theme.
const BAR_NEEDS_YOU: f64 = 0.22;

/// How far the WORKING bar's ground is moved from `surface.base` toward `state.busy`.
const BAR_WORKING: f64 = 0.14;

/// The immersive section header (`ADR-0051`): a bar — every cell of the line on a
/// ground blended from existing roles — with `<WORD><separator><count>` drawn from column 1, bold,
/// in `state.waiting` (NEEDS YOU) or `text.secondary` (WORKING). The NEEDS YOU shimmer
/// (`ADR-0041`) still crosses the words.
fn draw_section_bar(
    buf: &mut Buffer,
    ui: &UiState,
    at: (u16, u16, u16),
    section: Section,
    count: usize,
) {
    let (x, y, width) = at;
    let theme = ui.design().theme();
    let (term, role, toward, factor) = match section {
        Section::NeedsYou => (
            Term::NeedsYou,
            RoleName::StateWaiting,
            RoleName::StateWaiting,
            BAR_NEEDS_YOU,
        ),
        Section::Working => (
            Term::Working,
            RoleName::TextSecondary,
            RoleName::StateBusy,
            BAR_WORKING,
        ),
    };
    let bar = theme
        .rgb(RoleName::SurfaceBase)
        .blend(theme.rgb(toward), factor)
        .color();
    buf.set_style(Rect::new(x, y, width, 1), Style::default().bg(bar));
    let room = width.saturating_sub(1);
    let text = truncate(
        &format!(
            "{}{}{count}",
            term.display(ui.words()).to_uppercase(),
            ui.design().glyphs().separator()
        ),
        room,
    );
    let style = Style::default()
        .fg(theme.color(role))
        .add_modifier(Modifier::BOLD);
    buf.set_string(x + 1, y, &text, style);
    if let (Section::NeedsYou, Some(frame)) = (section, ui.shimmer_frame()) {
        sweep(
            buf,
            (x + 1, y, cell_width(&text)),
            frame,
            theme.color(role),
            theme.color(RoleName::TextSelected),
            false,
        );
    }
}

/// The **divider** (R5): [`Structure::Divider`] across the whole list width, in
/// `surface.rule` — passive, never selected.
fn draw_divider(buf: &mut Buffer, ui: &UiState, x: u16, y: u16, width: u16) {
    let rule = ui
        .design()
        .glyphs()
        .structure(Structure::Divider)
        .repeat(usize::from(width));
    buf.set_string(
        x,
        y,
        rule,
        Style::default().fg(ui.design().theme().color(RoleName::SurfaceRule)),
    );
}

/// Draws the header count into the viewport's first line and returns the area the rows get.
///
/// The count pays for its line out of the list's own height: [`HeaderCount::lines`] is the one
/// fact `draw_list` and `crate::input`'s hit-test both read, which is what makes the count chrome
/// rather than a row — a click on it resolves to nothing at all.
///
/// Each number wears its own state's colour, the one colour rule a state glyph already has
/// (`theme::roles`); that is why this is three runs and not one string — the space between the two
/// numbers belongs to `text.dim`, like every other separator. The two shapes come from the tier
/// table, not from [`Glyphs::state`]: `PerState::OneShape` collapses a *Card's* silhouette to one
/// dot, and a line that drew the same cell twice would delete the distinction it exists to draw.
///
/// The counts are drawn only when one of them is not zero; `k dead hidden` is drawn in
/// `text.dim` at the line's right end while `.` hides any Dead agent, cut before it would
/// overwrite a count.
fn draw_header_count(buf: &mut Buffer, ui: &UiState, area: Rect, count: HeaderCount) -> Rect {
    let taken = count.lines().min(area.height);
    if taken > 0 {
        let design = ui.design();
        let tier = design.glyphs().tier();
        let mut used = 0;
        if count.waiting + count.done > 0 {
            let waiting = format!("{}{}", tier.state(CardState::Waiting), count.waiting);
            let done = format!("{}{}", tier.state(CardState::Done), count.done);
            used = cell_width(&waiting) + 1 + cell_width(&done);
            draw_styled_line(
                buf,
                area.x,
                area.y,
                &[
                    (
                        waiting,
                        state_label_style(design.theme(), CardState::Waiting),
                    ),
                    (
                        " ".to_owned(),
                        Style::default().fg(design.theme().color(RoleName::TextDim)),
                    ),
                    (done, state_label_style(design.theme(), CardState::Done)),
                ],
            );
        }
        if count.dead_hidden > 0 {
            let note = format!(
                "{} {} hidden",
                count.dead_hidden,
                state_label_in(CardState::Dead, ui.words()).to_lowercase()
            );
            let gap = u16::from(used > 0);
            let room = area.width.saturating_sub(used + gap);
            let note = truncate(&note, room);
            let width = cell_width(&note);
            buf.set_string(
                area.x + area.width - width,
                area.y,
                note,
                Style::default().fg(design.theme().color(RoleName::TextDim)),
            );
        }
    }
    Rect {
        x: area.x,
        y: area.y + taken,
        width: area.width,
        height: area.height - taken,
    }
}

/// The indicator drawn in a leftover line that cannot hold a whole Card.
///
/// Spelled at [`Structure::Truncate`]'s **default tier**, like [`truncate`] itself — see that
/// function's own doc for why neither is threaded to the live [`Glyphs`] this wave.
fn more_indicator(hidden: usize) -> String {
    format!(
        "{SELECTION_BLANK}{} {hidden} more",
        Structure::Truncate.tier_default()
    )
}

/// How far right a refusal shake pushes a Card's content on frame `frame`.
///
/// Alternates one column right and one column back, over [`SHAKE_FRAMES`] frames, and then the
/// shake is over. **Right and back rather than right and left**, and that is the terminal being
/// honest rather than a design compromise: the list is drawn from the pane's own left edge, so
/// there is no column to the left of column zero to move into. Pushing further right instead
/// would make the "left" half of a shake read as a bigger rightward jump, which is a different
/// motion; ending where it started is what a nudge actually looks like.
///
/// A frame index past the end yields `0` — a shake the shell forgot to end simply stops moving
/// rather than drifting off the pane.
#[must_use]
pub const fn shake_offset(frame: u8) -> u16 {
    if frame >= SHAKE_FRAMES {
        return 0;
    }
    if frame.is_multiple_of(2) { 1 } else { 0 }
}

/// How far right this frame's refusal shake pushes `card` ([`shake_offset`]), `0` when `card` is
/// not the one shaking.
///
/// Read by **every** card-row arm of [`draw_list`] — a tree Card, a section's Card, a folded
/// ancestor — and that is the point of it being a function. Each is a row the user selects and
/// acts on, so each can be *refused* on, and the shake is the effect of a refusal that names a Card
/// (`ADR-0005`). A card-row arm that skipped this turned the second Jump onto a Dead ancestor into
/// silence (QA, wave 31).
fn shake_for(ui: &UiState, card: &CardId) -> u16 {
    ui.shake()
        .filter(|shake| shake.card() == Some(card))
        .map_or(0, |shake| shake_offset(shake.frame))
}

/// How far right this frame's refusal shake pushes the header of `group` — a refused `h`
/// (`ADR-0031`), the one refusal about a header rather than a Card.
fn header_shake_for(ui: &UiState, group: &CryptId) -> u16 {
    ui.shake()
        .filter(|shake| matches!(&shake.target, ShakeTarget::Crypt(crypt) if crypt == group))
        .map_or(0, |shake| shake_offset(shake.frame))
}

/// The left edge and width a shaking row actually draws into.
///
/// The nudge eats one column of the row's own budget rather than overflowing the pane: a shake
/// must never push a title past the right edge that would otherwise have fitted. Too narrow to
/// shake at all leaves the row where it belongs — a row jittering in a two-cell pane would be
/// noise rather than a signal, and the flash still carries the refusal when the hint mode allows
/// one.
const fn shaken_bounds(x: u16, width: u16, shaken: u16) -> (u16, u16) {
    match width.checked_sub(shaken) {
        Some(narrowed) if narrowed > 0 => (x.saturating_add(shaken), narrowed),
        Some(_) | None => (x, width),
    }
}

/// Where one Card row's content goes, and how it is decorated — the parameters
/// [`draw_attention_card`], [`draw_agent_row`] and [`draw_folded_card`] would otherwise take
/// seven of.
///
/// One type for every card row, deliberately: every *decision* about where a card row goes — its
/// column, its selection tint, its shake, its band and its height this frame — is the same
/// decision, and separate structs would be separate places for the shake to be forgotten in.
#[derive(Debug, Clone, Copy)]
struct CardPlacement {
    /// The leftmost column of the list.
    x: u16,
    /// The line the row's first line goes on.
    y: u16,
    /// How wide the list is.
    width: u16,
    /// Whether this Card is the selected one.
    selected: bool,
    /// How far right this frame's refusal shake pushes it ([`shake_offset`]), `0` for a Card
    /// that is not shaking.
    shaken: u16,
    /// The band the list is drawn in ([`ListLayout::band`]).
    band: Band,
    /// The lines this row takes this frame ([`ListLayout::heights`]): `2` only for a grown
    /// attention or agent row.
    lines: u16,
}

/// How far an agent row's glyph and a folded ancestor's marker are indented (`ADR-0031`: agents
/// are rows under their worktree) — past the worktree row's own glyph and the agent row's
/// Lineage arrow ([`LINEAGE_ARROW_X`], Arc 18, R4), so the tree reads as one at every
/// supported width, [`MIN_WIDTH`] included.
const CARD_INDENT: u16 = 5;

/// How far a worktree row is indented under its project header — one cell, where its fold
/// arrow sits (Arc 18, R3), so its glyph sits two cells right of the header's arrow.
const CHAMBER_ROW_INDENT: u16 = 1;

/// The column an agent row's **Lineage** arrow is drawn in (Arc 18, R4): under the
/// worktree row's `⌂`/`ψ`, two cells left of the agent's own glyph.
const LINEAGE_ARROW_X: u16 = 3;

/// The column `row`'s fold arrow is drawn in, from its row's left edge (Arc 18): a
/// project header's at 0, a worktree row's at [`CHAMBER_ROW_INDENT`], an agent row's at
/// [`LINEAGE_ARROW_X`]; `None` for a row kind that never has one. Whether the row has an arrow
/// this frame is [`row_fold`](crate::view::row_fold)'s answer.
const fn arrow_column(row: &Row) -> Option<u16> {
    match row {
        Row::CryptHeader { .. } => Some(0),
        Row::ChamberRow { .. } => Some(CHAMBER_ROW_INDENT),
        Row::Card { .. } => Some(LINEAGE_ARROW_X),
        Row::SectionHeader { .. }
        | Row::AttentionCard { .. }
        | Row::Divider
        | Row::FoldedCard { .. } => None,
    }
}

/// How far right this frame's refusal shake pushes `row`: a card row by its Card's shake
/// ([`shake_for`]), a project header by its project's ([`header_shake_for`]), `0` for a row no
/// refusal can name.
fn row_shake(ui: &UiState, row: &Row) -> u16 {
    match row {
        Row::Card { card } | Row::AttentionCard { card, .. } | Row::FoldedCard { card, .. } => {
            shake_for(ui, card)
        }
        Row::CryptHeader { group, .. } => header_shake_for(ui, group),
        Row::SectionHeader { .. } | Row::Divider | Row::ChamberRow { .. } => 0,
    }
}

/// The click zone of `row`'s fold arrow on line `y` of `rows` this frame (Arc 18, Q4):
/// the cell the arrow is drawn in and the cell after it, clipped to the list — `None` for a row
/// kind with no arrow, or a list too narrow to draw it. The arrow moves with its row's refusal
/// shake ([`row_shake`], [`shaken_bounds`]), so the zone does too.
///
/// Computed once per frame, by `list_layout` into [`PlacedRow::fold`]: the
/// list draws the arrow in the zone's first cell ([`drawn_arrow`]) and a click resolves against
/// the whole zone, so the arrow a user sees and the cells that fold it never disagree.
fn fold_zone(ui: &UiState, row: &Row, rows: Rect, y: u16) -> Option<Rect> {
    let column = arrow_column(row)?;
    let (x, width) = shaken_bounds(rows.x, rows.width, row_shake(ui, row));
    (column < width).then(|| Rect {
        x: x + column,
        y,
        width: 2.min(width - column),
        height: 1,
    })
}

/// The fold arrow `placed` draws this frame: the column of its click zone's first cell
/// ([`fold_zone`]) and whether its fold is closed — `None` for a row with no arrow, or none that
/// fits.
fn drawn_arrow(placed: &PlacedRow) -> Option<(u16, bool)> {
    placed
        .arrow
        .as_ref()
        .zip(placed.fold)
        .map(|(arrow, zone)| (zone.x, arrow.folded))
}

/// Draws a fold arrow (`fold_open` `▾` / `fold_closed` `▸`, ascii `v`/`>`) at `(x, y)`, dim, the
/// one arrow every kind of fold wears (`ADR-0037` "One fold"). Nothing past `end`.
fn draw_fold_arrow(buf: &mut Buffer, ui: &UiState, (x, y, end): (u16, u16, u16), folded: bool) {
    let glyph = ui.design().glyphs().structure(if folded {
        Structure::FoldClosed
    } else {
        Structure::FoldOpen
    });
    let dim = Style::default().fg(ui.design().theme().color(RoleName::TextDim));
    put(buf, (x, y, end), glyph, 1, dim);
}

// ---- the row grammar (`ADR-0035`, `ADR-0037`, Arc 18) --------------------------------------

/// The age column every agent row ends with: five cells, the age right-aligned in it.
const AGE_COLUMN: u16 = 5;

/// An attention row's lead: one blank, the state glyph, one blank (` g `).
const ATTENTION_LEAD: u16 = 3;

/// An agent row's lead: [`CARD_INDENT`] cells (the Lineage arrow at [`LINEAGE_ARROW_X`] among
/// them), the state glyph, one blank (`   ▸ g `) — the title from column 7 (Arc 18, R4).
const AGENT_LEAD: u16 = CARD_INDENT + 2;

/// M: the attention row's project column, the project's title (`agentlemancer`).
const PLACE_COLUMN: u16 = 16;

/// M: the harness column (`cc`, `oc`, `om`) of attention and agent rows.
const HARNESS_COLUMN: u16 = 4;

/// M: the reason column of attention and agent rows — a fixed 24 cells (Arc 18,
/// R1, the toy's `WHY`), so no column but the title moves while the list is resized.
const REASON_COLUMN: u16 = 24;

/// M, immersive: the health bar's block on an agent row (`ADR-0052`, I24): the heart, five cells,
/// a blank and up to six cells of value, then the block's own blank last cell.
const HP_COLUMN: u16 = 15;

/// M, immersive: the gold block on an agent row (`ADR-0052`, I24): up to ten cells
/// (`~$12345.67`), then its blank last cell.
const GOLD_COLUMN: u16 = 11;

/// What a grown attention row's second line starts with: blanks under the glyph column, so the
/// line reads under the title.
pub(crate) const SECOND_LINE_INDENT: &str = "   ";

/// Which of an agent's two rows is drawn (`ADR-0037` "Every agent under its worktree"): its
/// attention row in a section, or its agent row under its worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CardRow {
    /// [`Row::AttentionCard`]: ` g ` lead, M's project column.
    Attention,
    /// [`Row::Card`]: [`AGENT_LEAD`], no project column — its worktree is the row above.
    Agent,
}

impl CardRow {
    /// The cells before this row's title, in both presentations (`ADR-0052`, I23: the Waiting
    /// marker takes the glyph's cell, so the title keeps today's column).
    const fn lead(self) -> u16 {
        match self {
            Self::Attention => ATTENTION_LEAD,
            Self::Agent => AGENT_LEAD,
        }
    }
}

/// One agent row's columns in one band and list width (Arc 18, R1, R15): a lead, the
/// title column, then fixed-width blocks laid from the right edge leftwards — in S the age (5)
/// and, under [`PerState::OneShape`], the state-word block left of it; M adds, to their
/// left, the reason (24) and the harness (4), and an attention row its worktree (16). The title
/// takes what the lead and the blocks leave, so within a band only the title's width follows the
/// list's. Each column keeps its last cell blank, so the next one never touches it. Below the
/// width the blocks need the title is empty and the row is cut at its right edge.
#[derive(Debug, Clone, Copy)]
struct AgentRowColumns {
    /// The lead before the title: the glyph and its blanks.
    lead: u16,
    /// The title column, the badge glyphs' slot included.
    title: u16,
    /// The project column; `0` in S and on an agent row.
    place: u16,
    /// The harness column; `0` in S and in the immersive M row.
    harness: u16,
    /// The immersive health bar's block ([`HP_COLUMN`]); `0` in S and in plain.
    hp: u16,
    /// The immersive gold block ([`GOLD_COLUMN`]); `0` in S and in plain.
    gold: u16,
    /// The reason column; `0` in S.
    reason: u16,
    /// The state-word block ([`state_word_block`]); `0` under [`PerState::Distinct`].
    state: u16,
}

impl AgentRowColumns {
    /// The columns of an attention row `width` cells wide in `band`, with a `state`-cell
    /// state-word block: S's age and state word; M adds `project · harness · reason`.
    ///
    /// Immersive M puts the health bar and the gold where the project and harness columns are in
    /// plain (`ADR-0052`, I24): `hp · gold · reason`.
    const fn attention(band: Band, width: u16, state: u16, immersive: bool) -> Self {
        let lead = CardRow::Attention.lead();
        match (band, immersive) {
            (Band::S, _) => Self::laid(lead, width, (0, 0, 0, 0, 0), state),
            (Band::M, false) => Self::laid(
                lead,
                width,
                (PLACE_COLUMN, HARNESS_COLUMN, 0, 0, REASON_COLUMN),
                state,
            ),
            (Band::M, true) => Self::laid(
                lead,
                width,
                (0, 0, HP_COLUMN, GOLD_COLUMN, REASON_COLUMN),
                state,
            ),
        }
    }

    /// The columns of an agent row `width` cells wide in `band`: S's age and state word; M
    /// adds `harness · reason`, so the two line up with the attention rows'.
    const fn agent(band: Band, width: u16, state: u16, immersive: bool) -> Self {
        let lead = CardRow::Agent.lead();
        match (band, immersive) {
            (Band::S, _) => Self::laid(lead, width, (0, 0, 0, 0, 0), state),
            (Band::M, false) => {
                Self::laid(lead, width, (0, HARNESS_COLUMN, 0, 0, REASON_COLUMN), state)
            }
            (Band::M, true) => Self::laid(
                lead,
                width,
                (0, 0, HP_COLUMN, GOLD_COLUMN, REASON_COLUMN),
                state,
            ),
        }
    }

    /// The title takes `width` less the lead and every block: the worktree, harness and reason
    /// columns of `blocks`, the state-word block and the age.
    const fn laid(lead: u16, width: u16, blocks: (u16, u16, u16, u16, u16), state: u16) -> Self {
        let (place, harness, hp, gold, reason) = blocks;
        let fixed = lead + place + harness + hp + gold + reason + state + AGE_COLUMN;
        Self {
            lead,
            title: width.saturating_sub(fixed),
            place,
            harness,
            hp,
            gold,
            reason,
            state,
        }
    }

    /// Where the project column starts, from the row's left edge.
    const fn place_x(self) -> u16 {
        self.lead + self.title
    }

    /// Where the harness column starts, from the row's left edge.
    const fn harness_x(self) -> u16 {
        self.place_x() + self.place
    }

    /// Where the immersive health bar's block starts, from the row's left edge.
    const fn hp_x(self) -> u16 {
        self.harness_x() + self.harness
    }

    /// Where the immersive gold block starts, from the row's left edge.
    const fn gold_x(self) -> u16 {
        self.hp_x() + self.hp
    }

    /// Where the reason column starts, from the row's left edge.
    const fn reason_x(self) -> u16 {
        self.gold_x() + self.gold
    }

    /// Where the state-word block starts, from the row's left edge: right before the age.
    const fn state_x(self) -> u16 {
        self.reason_x() + self.reason
    }
}

/// The cells the badge glyphs take out of a title column (Q5 (a)): one per badge plus
/// one blank before them, nothing without a badge. No cap: a lineage glyph is the only sign of
/// folded rows on an agent row.
fn badge_slot(badges: usize) -> u16 {
    if badges == 0 {
        0
    } else {
        u16::try_from(badges).unwrap_or(u16::MAX).saturating_add(1)
    }
}

/// How many cells of a `column`-wide title column the title itself may use beside `badges`
/// badge glyphs: the column less its blank last cell and the badges' slot.
fn title_room(column: u16, badges: usize) -> u16 {
    column.saturating_sub(1).saturating_sub(badge_slot(badges))
}

/// Draws an agent's `title` at `(x, y)`, cut to `room` cells, in `style` — **bold while the
/// Card is unread** (`ADR-0041`), and while its entry sweep runs a bright head crossing it one
/// cell per frame ([`UiState::sweep_frame`]), with a halo and a trail in the state's colour.
/// Both rows of a Card draw their title through here, so they read alike.
fn put_agent_title(
    buf: &mut Buffer,
    ui: &UiState,
    (card, state): (&CardId, CardState),
    at: (u16, u16, u16),
    title: &str,
    room: u16,
    style: Style,
) {
    let style = if ui.is_unread(card) {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    };
    // Immersive cuts with the tier's own mark (`…`, ascii `~`), so its ascii frame stays 7-bit
    // (A4); plain keeps today's mark until the list's truncation is made tier-aware (R20),
    // because plain is today's look.
    let title = if ui.immersive() {
        truncate_in(title, room, ui.design().glyphs())
    } else {
        truncate(title, room)
    };
    put(buf, at, &title, room, style);
    // A live effect on the Card's rows draws as if the sweep were not running (ADR-0054).
    if ui.live_effect(card).is_some() {
        return;
    }
    let Some(frame) = ui.sweep_frame(card) else {
        return;
    };
    let (x, y, end) = at;
    let len = cell_width(&title).min(room).min(end.saturating_sub(x));
    let theme = ui.design().theme();
    sweep(
        buf,
        (x, y, len),
        frame,
        theme.state_color(state),
        theme.color(RoleName::TextSelected),
        true,
    );
}

/// One sweep frame over the `len` cells from `(x, y)` (`ADR-0041`): a head at `frame` modulo
/// `len + 6` — so a gap of six frames between passes — drawn in `bright`, the cells beside it
/// halfway between `base` and `bright`, and, when `trail`, the cells two away in `base`. Every
/// other cell keeps its colour; only the foreground changes, never a glyph.
fn sweep(
    buf: &mut Buffer,
    (x, y, len): (u16, u16, u16),
    frame: u64,
    base: Color,
    bright: Color,
    trail: bool,
) {
    let head = frame % (u64::from(len) + 6);
    for offset in 0..len {
        let distance = u64::from(offset).abs_diff(head);
        let colour = match distance {
            0 => bright,
            1 => halfway(base, bright),
            2 if trail => base,
            _ => continue,
        };
        if let Some(cell) = buf.cell_mut((x + offset, y)) {
            cell.set_fg(colour);
        }
    }
}

/// The colour halfway between `a` and `b` when both are RGB — every shipped theme's are — else
/// `b`.
fn halfway(a: Color, b: Color) -> Color {
    match (a, b) {
        (Color::Rgb(ar, ag, ab), Color::Rgb(br, bg, bb)) => {
            let mid = |one: u8, other: u8| one.midpoint(other);
            Color::Rgb(mid(ar, br), mid(ag, bg), mid(ab, bb))
        }
        _ => b,
    }
}

/// A Card's title as a list row draws it: [`display_title`]'s never-blank fallback, minted inert
/// at the interpolation (`ADR-0026`) — a title is another program's bytes.
fn card_title(found: &Card) -> String {
    inert(&display_title(&found.title, &found.folder))
}

/// How long `card` has been in its current state, as an agent row's age column spells it (from
/// [`UiView::since`] to [`UiView::now`]; `?` when either is unknown).
fn card_age(view: &UiView<'_>, card: &CardId) -> String {
    let age = match (view.now, view.since.since(card)) {
        (Some(now), Some(since)) => i64::try_from(now.as_u64().saturating_sub(since.as_u64())).ok(),
        (Some(_) | None, _) => None,
    };
    age_tag(age)
}

/// Where an attention row's **reason** comes from (Q1 (a)), from recorded facts
/// only — [`reason_word`]'s precedence, kept as a value.
enum ReasonSource {
    /// [`reason_label`]'s honesty word: the state itself is uncertain.
    Honesty(String),
    /// The Card's [`Cause`] — a cause only a Waiting Card has.
    Cause(Cause),
    /// No recorded reason: the plain state word (`Waiting`, `Busy`, `Done`).
    State,
}

impl ReasonSource {
    /// `found`'s reason: the honesty word when the state itself is uncertain — except
    /// `ScreenCorroborated`, whose word is the Card's cause when it has one (the screen rule's own
    /// word) — else the cause, else the plain state word. Never a guess.
    fn of(found: &Card) -> Self {
        if found.reason == StateReason::ScreenCorroborated
            && let Some(cause) = found.cause
        {
            return Self::Cause(cause);
        }
        match (reason_label(found.reason), found.cause) {
            (Some(word), _) => Self::Honesty(word),
            (None, Some(cause)) => Self::Cause(cause),
            (None, None) => Self::State,
        }
    }

    /// The word the reason column draws, for a Card in `state`.
    fn word(self, state: CardState, words: Words) -> String {
        match self {
            Self::Honesty(word) => word,
            Self::Cause(cause) => cause.word().to_owned(),
            Self::State => state_label_in(state, words).to_owned(),
        }
    }
}

/// The **reason** an attention row shows ([`ReasonSource`]): the honesty word, else the cause's
/// word, else the plain state word. Never a guess: a Card with no recorded reason reads its state.
fn reason_word(found: &Card, words: Words) -> String {
    ReasonSource::of(found).word(found.state, words)
}

/// The plain state word an agent row draws dim in its state-word block (Arc 18, R15):
/// under [`PerState::OneShape`] every state draws one glyph, so without the word the row would
/// say its state in colour alone. `None` under [`PerState::Distinct`], whose glyphs already tell
/// every state apart.
const fn one_shape_state_word(
    per_state: PerState,
    state: CardState,
    words: Words,
) -> Option<&'static str> {
    match per_state {
        PerState::Distinct => None,
        PerState::OneShape => Some(state_label_in(state, words)),
    }
}

/// The state-word block every attention and agent row reserves right before its age (Arc 18,
/// R15): under [`PerState::OneShape`] the widest state label of `words` plus its blank, in
/// S and M alike, whatever the row's own state or reason — so no column moves between rows,
/// bands or states; `0` under [`PerState::Distinct`], where no row has the block.
fn state_word_block(per_state: PerState, words: Words) -> u16 {
    match per_state {
        PerState::Distinct => 0,
        PerState::OneShape => [
            CardState::Dead,
            CardState::Busy,
            CardState::Waiting,
            CardState::Idle,
            CardState::Unknown,
            CardState::Done,
        ]
        .into_iter()
        .map(|state| cell_width(state_label_in(state, words)))
        .max()
        .unwrap_or(0)
        .saturating_add(1),
    }
}

/// Draws `word` right-aligned in the state-word block of `columns` ([`state_word_block`]), its
/// last cell blank, on a row whose left edge is `x` and right edge `end`.
fn draw_state_word(
    buf: &mut Buffer,
    at: (u16, u16, u16),
    columns: AgentRowColumns,
    word: &str,
    style: Style,
) {
    let (x, y, end) = at;
    let block = x.saturating_add(columns.state_x());
    let room = columns.state.saturating_sub(1);
    let start = block
        .saturating_add(room)
        .saturating_sub(cell_width(word))
        .max(block);
    put(buf, (start, y, end), word, room, style);
}

/// Everything one attention row or agent row says, decided once for its drawing and for its
/// height ([`row_lines`]), so the two cannot disagree about what is cut.
struct AgentText<'a> {
    /// Which of the agent's rows this is.
    row: CardRow,
    /// Whether the agent is Waiting, Done or Busy — the agents the sections list. Such an agent
    /// row draws its reason and grows when selected (Arc 18, Q8 (a)); a quiet row
    /// does neither.
    listed: bool,
    /// The title, minted inert ([`card_title`]).
    title: String,
    /// The worktree the Card sits under, with its project — `None` when no drawn worktree lists
    /// it.
    chamber: Option<(&'a Crypt, &'a Chamber)>,
    /// The harness's short name (`cc`, `oc`, `om`).
    harness: &'static str,
    /// The reason word ([`reason_word`]); empty on a quiet row, which has no reason.
    reason: String,
    /// The state word [`one_shape_state_word`] gives this row's state, `None` under
    /// [`PerState::Distinct`].
    state_word: Option<&'static str>,
    /// The state-word block this row reserves before its age ([`state_word_block`]).
    state_block: u16,
    /// The badges it wears, in [`card_badges`]' order, each with its word.
    badges: Vec<(Badge, String)>,
    /// Whether the immersive presentation draws this row: its bar and gold blocks in M
    /// ([`AgentRowColumns`]).
    immersive: bool,
}

impl<'a> AgentText<'a> {
    /// What `found`'s `row` says this tick, its glyphs drawn `per_state`.
    fn of(
        view: &UiView<'a>,
        found: &Card,
        row: CardRow,
        mode: ThemeMode,
        per_state: PerState,
    ) -> Self {
        let words = mode.words();
        let listed = Section::of(found.state).is_some();
        Self {
            row,
            listed,
            title: card_title(found),
            chamber: chamber_of_card(view.derived, &found.id),
            harness: harness_symbol(found.id.harness),
            reason: if listed {
                reason_word(found, words)
            } else {
                String::new()
            },
            state_word: one_shape_state_word(per_state, found.state, words),
            state_block: state_word_block(per_state, words),
            badges: card_badges(
                &found.lineage,
                found.shadowrealm,
                found.detached,
                found.contested.as_ref(),
                words,
            ),
            immersive: mode == ThemeMode::Immersive,
        }
    }

    /// The cells before this row's title ([`CardRow::lead`]).
    const fn lead(&self) -> u16 {
        self.row.lead()
    }

    /// This row's columns `width` cells wide in `band` ([`AgentRowColumns::attention`] or
    /// [`AgentRowColumns::agent`]).
    const fn columns(&self, band: Band, width: u16) -> AgentRowColumns {
        match self.row {
            CardRow::Attention => {
                AgentRowColumns::attention(band, width, self.state_block, self.immersive)
            }
            CardRow::Agent => AgentRowColumns::agent(band, width, self.state_block, self.immersive),
        }
    }

    /// Whether this row, selected, grows a second line (Q8 (a), amended
    /// 2026-10-21): every listed row — a Waiting, Done or Busy agent — in every band, and never a
    /// quiet row.
    const fn grows(&self) -> bool {
        self.listed
    }
}

/// Draws `text` at `(cursor, y)`, cut to `room` cells and never past the row's right edge `end`.
fn put(buf: &mut Buffer, at: (u16, u16, u16), text: &str, room: u16, style: Style) {
    let (cursor, y, end) = at;
    let room = room.min(end.saturating_sub(cursor));
    if room > 0 {
        buf.set_string(cursor, y, truncate(text, room), style);
    }
}

/// [`put`] with the cut ending in the tier's own truncation mark, so an ascii row never gets
/// the unicode ellipsis.
fn put_in(
    buf: &mut Buffer,
    at: (u16, u16, u16),
    text: &str,
    room: u16,
    style: Style,
    glyphs: Glyphs,
) {
    let (cursor, y, end) = at;
    let room = room.min(end.saturating_sub(cursor));
    if room > 0 {
        buf.set_string(cursor, y, truncate_in(text, room, glyphs), style);
    }
}

/// The style a badge glyph or word is drawn in: `role.alert` for Contested, the one badge that
/// reports a fault (`design/README.md` rule 6), `text.dim` for every other.
fn badge_style(theme: &Theme, badge: Badge) -> Style {
    match badge {
        Badge::Contested => Style::default().fg(theme.color(theme.alert_alias())),
        Badge::Worktree
        | Badge::Shadowrealm
        | Badge::Detached
        | Badge::Superseded
        | Badge::Lineage
        | Badge::Raised
        | Badge::Buried => Style::default().fg(theme.color(RoleName::TextDim)),
    }
}

/// Draws one glyph per badge (Q5 (a)) at the right end of a title column that starts
/// at `column_x` and is `column` cells wide, before its blank last cell, never past `end`.
fn draw_badge_glyphs(
    buf: &mut Buffer,
    ui: &UiState,
    at: (u16, u16, u16),
    column: u16,
    badges: &[(Badge, String)],
) {
    let (column_x, y, end) = at;
    let count = u16::try_from(badges.len()).unwrap_or(u16::MAX);
    let first = column_x.saturating_add(column.saturating_sub(1).saturating_sub(count));
    for (cursor, (badge, _)) in (first..end).zip(badges) {
        buf.set_string(
            cursor,
            y,
            ui.design().glyphs().badge(*badge),
            badge_style(ui.design().theme(), *badge),
        );
    }
}

/// Draws an agent row's age right-aligned in the last [`AGE_COLUMN`] cells of `[x, end)`.
fn draw_age(buf: &mut Buffer, at: (u16, u16, u16), age: &str, style: Style) {
    let (x, y, end) = at;
    let room = AGE_COLUMN.min(end.saturating_sub(x));
    if room == 0 {
        return;
    }
    let age = truncate(age, room);
    buf.set_string(end - cell_width(&age), y, age, style);
}

/// The style a selected row's title takes while agentlemancer's pane has the terminal's focus —
/// bright, never bold: in the list bold says **unread** (`ADR-0041`, `design/README.md` rule 7),
/// and a selected title drawn bold read as a click that had not read it — or `None` when the row
/// is not selected or the pane is unfocused, where the row's own colour applies.
fn selected_title_style(ui: &UiState, selected: bool) -> Option<Style> {
    (selected && ui.focus() == PaneFocus::Focused)
        .then(|| Style::default().fg(ui.design().theme().color(RoleName::TextSelected)))
}

/// Draws one **agent row** (Arc 18): a Card under its worktree, its **Lineage** arrow
/// when `arrow` is `Some` — at the column the frame placed it ([`drawn_arrow`]: [`LINEAGE_ARROW_X`]
/// from the row's shaken left edge), and whether its fold is closed (R4) — its
/// glyph at [`CARD_INDENT`] · title · badge glyphs, then its blocks from the right edge
/// ([`AgentRowColumns::agent`]): in M the harness and the reason, then, under
/// [`PerState::OneShape`], the state-word block (R15), then the age.
///
/// A Waiting, Done or Busy agent's row reads like its attention row (the toy's `rows_flow`):
/// its title in the terminal's own foreground, as every attention row's title, its age in the
/// state's colour, and its reason the attention row's ([`reason_word`]); selected, it grows a
/// second line (Q8 (a), amended 2026-10-21): in every band its harness, its reason
/// and its badges' words — never its title again, and never its worktree, which is the row
/// above it. A **quiet row** (Idle, Unknown, Dead) draws its title in
/// `state.dead` for a Dead Card and `text.secondary` otherwise, its age and state word dim, its
/// reason column blank, and never grows: the worktree row above is its context, and its badges'
/// words are in `I` and the detail pane.
///
/// A `CardId` with no `Card` this tick renders an honest placeholder — its short id, harness and
/// [`Phrase::NoCardForSession`] — rather than vanishing (`rows`' contract).
fn draw_agent_row(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    (card, arrow): (&CardId, Option<(u16, bool)>),
    at: CardPlacement,
) {
    let (x, width) = shaken_bounds(at.x, at.width, at.shaken);
    if width == 0 {
        return;
    }
    let (y, end) = (at.y, x + width);
    // The tint steps down while agentlemancer's own pane is unfocused: the selection is kept, not
    // dropped, because a user who tabbed away must still see where they were (`ADR-0014`). An
    // armed row wears the armed tint and mark instead, focused or not ([`card_tint`]). A grown
    // row's second line takes the same tint.
    wash_card(buf, ui, card, at.selected, Rect::new(x, y, width, at.lines));
    if is_armed(ui, card) {
        draw_armed_mark(buf, ui, (x, y, width));
    }
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    if let Some((column, folded)) = arrow {
        draw_fold_arrow(buf, ui, (column, y, end), folded);
    }
    let Some(found) = view.derived.cards.iter().find(|c| c.id == *card) else {
        // `reconcile` promises this cannot happen; an honest placeholder rather than a silently
        // dropped row if it ever does. No `Card` exists this tick to have a title, so the id is
        // the only thing to name — shortened like every other session reference.
        let sep = glyphs.structure(Structure::Separator);
        let text = format!(
            "{} ({}){sep}{}",
            short_session_id(&card.session),
            card.harness.display_name(),
            Phrase::NoCardForSession.display(ui.words())
        );
        put(
            buf,
            (x + CARD_INDENT, y, end),
            &text,
            width,
            Style::default(),
        );
        return;
    };
    let state_style = Style::default().fg(theme.state_color(found.state));
    put(
        buf,
        (x + CARD_INDENT, y, end),
        agent_glyph(ui, found.state),
        1,
        agent_glyph_style(ui, found.state),
    );
    let text = AgentText::of(view, found, CardRow::Agent, ui.mode(), glyphs.per_state());
    let columns = text.columns(at.band, width);
    let title_style = selected_title_style(ui, at.selected).unwrap_or_else(|| {
        if text.listed {
            Style::default()
        } else {
            Style::default().fg(theme.color(if found.state == CardState::Dead {
                RoleName::StateDead
            } else {
                RoleName::TextSecondary
            }))
        }
    });
    let title_x = x + columns.lead;
    put_agent_title(
        buf,
        ui,
        (card, found.state),
        (title_x, y, end),
        &text.title,
        title_room(columns.title, text.badges.len()),
        title_style,
    );
    draw_badge_glyphs(buf, ui, (title_x, y, end), columns.title, &text.badges);
    if columns.reason > 0 {
        if columns.harness > 0 {
            put(
                buf,
                (x + columns.harness_x(), y, end),
                text.harness,
                columns.harness - 1,
                dim,
            );
        }
        draw_vitals_blocks(buf, view, ui, card, (x, y, end), columns);
        put(
            buf,
            (x + columns.reason_x(), y, end),
            &text.reason,
            columns.reason.saturating_sub(1),
            dim,
        );
    }
    if columns.title > 0 {
        if let Some(word) = text.state_word {
            draw_state_word(buf, (x, y, end), columns, word, dim);
        }
        let age_style = if text.listed { state_style } else { dim };
        draw_age(buf, (x, y, end), &card_age(view, card), age_style);
    }
    if at.lines >= 2 {
        draw_grown_line(
            buf,
            view,
            ui,
            (card, &text, None, columns.hp > 0),
            (x, y + 1, end),
        );
    }
}

/// The fewest cells a folded ancestor's title keeps before its facts block sheds a part (Arc 18,
/// R16, `ADR-0012`'s narrow-row rule).
const FOLDED_TITLE_MIN: u16 = 12;

/// One folded ancestor's single line: the selection prefix, the fold marker, the Card's title,
/// and its facts — its state label, the separator and the `superseded` badge word — as one
/// block against the row's right edge (Arc 18, R16); the title takes what is left.
///
/// **The state is on the line, not implied.** Everything in a fold is Dead by `reconcile` Rule
/// Ln's own condition, and drawing the label anyway is the cheap way to keep that a fact the
/// screen states rather than one the reader has to know. The block is the same at every width
/// until the title would get fewer than [`FOLDED_TITLE_MIN`] cells: then it sheds the badge word,
/// then the state label, so on the narrowest rows the title is the last thing to give way,
/// because the title is the only reason the fold was opened.
///
/// A `CardId` with no `Card` this tick renders the same honest placeholder a `Row::Card` does:
/// hiding it would be the silent failure (`rows`' contract).
///
/// **A folded row shakes**, on the same one column and the same budget rule a `Row::Card` does
/// ([`shaken_bounds`]). It is a row a user can select, act on, and be refused on — Jump onto a
/// Dead ancestor is exactly that — and the shake is the half of a refusal that is never optional
/// (`ADR-0005`).
fn draw_folded_card(
    buf: &mut Buffer,
    ui: &UiState,
    view: &UiView<'_>,
    card: &CardId,
    at: CardPlacement,
) {
    let CardPlacement {
        x,
        y,
        width,
        selected,
        shaken,
        ..
    } = at;
    // A folded row's selection is its `> ` prefix in plain, never a tint; immersive adds the
    // static glow across the whole list width, as on every other selected row (`ADR-0051`). An
    // **armed** folded row is washed in `surface.armed` across the whole list width and opens
    // with the armed mark, exactly as an armed agent row does ([`card_tint`], [`draw_armed_mark`]).
    if is_armed(ui, card) {
        let (row_x, row_width) = shaken_bounds(x, width, shaken);
        if let Some(tint) = card_tint(ui, card, selected) {
            buf.set_style(Rect::new(row_x, y, row_width, 1), Style::default().bg(tint));
        }
        draw_armed_mark(buf, ui, (row_x, y, row_width));
    } else if selected && ui.immersive() {
        let (row_x, row_width) = shaken_bounds(x, width, shaken);
        wash_selected(buf, ui, Rect::new(row_x, y, row_width, 1));
    }
    // At the head's own indent, under its agent row (Arc 18, R5): Rule Ln
    // folds only within one worktree, so the ancestors read as one block with their head.
    let (row_x, row_width) = shaken_bounds(x, width, shaken);
    let (x, width) = (
        x + CARD_INDENT.min(width),
        width.saturating_sub(CARD_INDENT),
    );
    let (x, width) = shaken_bounds(x, width, shaken);
    let prefix = if selected {
        SELECTION_MARKER
    } else {
        SELECTION_BLANK
    };
    let lineage_marker = ui.design().glyphs().structure(Structure::LineageRow);
    let Some(found) = view.derived.cards.iter().find(|found| &found.id == card) else {
        buf.set_string(
            x,
            y,
            truncate(
                &format!(
                    "{prefix}{lineage_marker}{}",
                    Phrase::NoCardForSession.display(ui.words())
                ),
                width,
            ),
            Style::default(),
        );
        return;
    };
    let lead = format!("{prefix}{lineage_marker}");
    let lead_width = cell_width(&lead);
    let (columns, block, title_room) = folded_layout(
        view,
        ui,
        found,
        (at.band, row_x, row_width),
        (
            x.saturating_add(lead_width),
            width.saturating_sub(lead_width),
        ),
    );
    let vitals = columns.hp > 0;
    let theme = ui.design().theme();
    let style = if selected {
        Style::default().fg(theme.color(RoleName::TextSelected))
    } else {
        Style::default().fg(theme.color(RoleName::TextDim))
    };
    let end = x.saturating_add(width);
    put(buf, (x, y, end), &lead, lead_width, style);
    put(
        buf,
        (x.saturating_add(lead_width), y, end),
        &card_title(found),
        title_room,
        style,
    );
    if vitals {
        draw_vitals_blocks(buf, view, ui, card, (row_x, y, end), columns);
    }
    if let Some(block) = block {
        let block_width = cell_width(&block);
        put(
            buf,
            (end.saturating_sub(block_width), y, end),
            &block,
            block_width,
            style,
        );
    }
}

/// A folded ancestor's layout: the agent-row columns it shares, its facts block and the cells its
/// title keeps. `rest` is `(x, width)` of the cells after the lead, `row` the row's `(band, x,
/// width)` before the fold's indent.
///
/// An immersive M ancestor is an agent row like any other (`ADR-0052`, I24): its health bar and
/// gold sit in the agent rows' own right-anchored blocks, the title stops before them, and the
/// facts block keeps to the reason, state-word and age cells right of them. Elsewhere the block
/// sheds parts so the title keeps [`FOLDED_TITLE_MIN`] cells.
fn folded_layout(
    view: &UiView<'_>,
    ui: &UiState,
    found: &Card,
    (band, row_x, row_width): (Band, u16, u16),
    (x, rest): (u16, u16),
) -> (AgentRowColumns, Option<String>, u16) {
    let sep = ui.design().glyphs().structure(Structure::Separator);
    let state = state_label_in(found.state, ui.words());
    let superseded = badge_word(Badge::Superseded, ui.words());
    let text = AgentText::of(
        view,
        found,
        CardRow::Agent,
        ui.mode(),
        ui.design().glyphs().per_state(),
    );
    let columns = text.columns(band, row_width);
    let vitals = columns.hp > 0;
    let facts_room = row_width.saturating_sub(columns.reason_x());
    // The title column less its blank last cell, beside `block`.
    let room = |block: &str| rest.saturating_sub(cell_width(block).saturating_add(1));
    let block = [format!("{state}{sep}{superseded}"), state.to_owned()]
        .into_iter()
        .find(|block| {
            if vitals {
                cell_width(block) < facts_room
            } else {
                room(block) >= FOLDED_TITLE_MIN
            }
        });
    let title_room = if vitals {
        row_x
            .saturating_add(columns.hp_x())
            .saturating_sub(x)
            .saturating_sub(1)
    } else {
        block.as_deref().map_or(rest, room)
    };
    (columns, block, title_room)
}

/// The badges a Card carries on its second line, in the fixed order they are shown:
/// [`contested_badge`] first when more than one process is running the Session,
/// [`SHADOWREALM_BADGE`] next when the Card's pane is parked, then [`DETACHED_BADGE`] when it is
/// alive with no terminal at all, then [`LINEAGE_BADGE`] with how many rows fold behind it, then
/// [`SUPERSEDED_BADGE`] when something continues this Session. The `worktree/branch` badge is not
/// one of them any more: the worktree row the Card sits under names its worktree (`ADR-0031`).
///
/// All five are **badges, never states** — where a Session's pane hangs, whether it has one at
/// all, where its folder is, how many bodies it has, and what became of its conversation
/// (`ADR-0012`). A Waiting Session in the Shadowrealm
/// renders `Waiting · cc · shadowrealm`: the state label is untouched, which is the whole point
/// (CONTEXT.md "Shadowrealm", ADR-0006's Rule Dt).
///
/// `shadowrealm` and `detached` are mutually exclusive by construction (`reconcile`'s Rule Dt
/// requires no verified pane, which Shadowrealm membership implies one was); `detached` and
/// `contested` likewise (Rule Dt's tty-less requirement against Rule C's two-panes one) — but
/// this function does not rely on any of that. It renders whichever flags are set, in this fixed
/// order, unconditionally: a Card `reconcile` badged with more than one of these at once is a
/// `reconcile` bug, and the honest response to a bug is to show what was actually set, not to
/// silently pick one and hide the contradiction.
///
/// Contested leads because it is the most cells-worth-protecting fact of the four: it is the only
/// one that blocks **three** actions at once (Jump, Call, *and* Slay, `RefusalReason::Contested`)
/// rather than two, and it is the rarest and most alarming thing this sidebar can say about a
/// Card — a user who sees `contested` needs to read exactly which panes before anything else on
/// the line. Shadowrealm and Detached come next: [`draw_second_line`] cuts a grown row's second
/// line at its end, so badges are lost from the last one backwards, and each is a fact about
/// *right now* that also explains a refusal.
///
/// **The two lineage badges sit below those three** (`ADR-0012`), by the same measure: neither
/// blocks an action, so neither outranks a refusal's explanation.
///
/// **`lineage: N` leads `superseded`**, which is to say it is the one that survives when a Card
/// wears both and the cells run out. Badges are dropped last-first, so order here *is* protection
/// order, and `lineage: N` is the only mark on the whole screen that says rows are being hidden —
/// losing it turns a fold into a silently shorter list, which is the one thing this feature must
/// never look like. `superseded` is a fact about a Session the user can still see and still act
/// on, and it is restated in full by the Resurrect confirmation at the moment it matters.
///
/// Returns each badge's [`Badge`] identity alongside its rendered text (H3, the review's
/// architectural audit): the consumer decides `role.alert` from the tag, not from the text.
fn card_badges(
    lineage: &CardLineage,
    shadowrealm: bool,
    detached: bool,
    contested: Option<&Contested>,
    words: Words,
) -> Vec<(Badge, String)> {
    let mut badges = Vec::new();
    if let Some(contested) = contested {
        badges.push((Badge::Contested, contested_badge(contested, words)));
    }
    if shadowrealm {
        badges.push((
            Badge::Shadowrealm,
            badge_word(Badge::Shadowrealm, words).to_owned(),
        ));
    }
    if detached {
        badges.push((
            Badge::Detached,
            badge_word(Badge::Detached, words).to_owned(),
        ));
    }
    if !lineage.folded.is_empty() {
        badges.push((
            Badge::Lineage,
            format!(
                "{}: {}",
                badge_word(Badge::Lineage, words),
                lineage.folded.len()
            ),
        ));
    }
    if lineage.superseded {
        badges.push((
            Badge::Superseded,
            badge_word(Badge::Superseded, words).to_owned(),
        ));
    }
    badges
}

/// The Contested badge's own text: [`badge_word`]`(`[`Badge::Contested`]`, words)` plus the
/// panes, named (CONTEXT.md "Contested": "the Card is badged `contested` with the panes named")
/// — `contested: 3, 7`, bare numbers rather than `pane 3, pane 7` because the card second line
/// has no cells to spare for a word the badge's own name already supplies.
///
/// Takes [`Contested`] directly rather than a slice (M11): its `first`/`second` fields already
/// prove at
/// least two panes, so there is no empty case left to hedge against here — `panes` used to be
/// documented as "expected non-empty", checked by the one caller; now the type says it.
fn contested_badge(contested: &Contested, words: Words) -> String {
    let numbers: Vec<String> = contested
        .panes()
        .iter()
        .map(|pane| pane.as_u64().to_string())
        .collect();
    format!(
        "{}: {}",
        badge_word(Badge::Contested, words),
        numbers.join(", ")
    )
}

/// The key line under the Portal picker.
const PORTAL_PICKER_KEYS: &str = "j/k pick   enter use   esc cancel";

/// The picker's own bottom line: the primary, day-to-day way to designate the Portal is a
/// `WezTerm` keybinding, not typing this command by hand — `docs/wezterm.md` has the snippet.
/// Fits [`DESIGN_WIDTH`] whole, deliberately, like [`FOOTER_HINT`].
const PORTAL_PICKER_HINT: &str = "prefer a WezTerm key for `gentle portal`";

/// Draws the Portal pane picker: every pane this tick observed, with the highlighted one
/// marked, its tab, its folder, and — because a bare pane id told a user nothing, and two panes
/// in the same folder were otherwise indistinguishable — who best-effort lives there.
///
/// Two lines per candidate, in the same shape a Card uses: the tab, the folder's last component,
/// and the occupant (when known) on the first line; the folder's full path, dimmed, on the
/// second. [`draw_pane_row`] is where the honest absences live — an unknown folder, an
/// unattributed pane — never a placeholder that would make either look like a fact. The picker's
/// last row is reserved for [`PORTAL_PICKER_HINT`] whenever there is a spare row to give it. An
/// empty list says the mux reported no panes rather than pretending there is nothing to choose:
/// the notices say *why* it is empty.
fn draw_portal_picker(
    buf: &mut Buffer,
    ui: &UiState,
    view: &UiView<'_>,
    selected: Option<&PaneId>,
    area: Rect,
) {
    let body = overlay_chrome(
        buf,
        area,
        Phrase::PortalPickerTitle.display(ui.words()),
        PORTAL_PICKER_KEYS,
        None,
    );
    if body.height == 0 {
        return;
    }

    // The hint gets the body's own last row when there is a spare one — never at the cost of the
    // "no panes" message, and never by splitting a candidate's own two lines in half.
    let (list, hint_row) = if body.height >= 2 {
        (
            Rect::new(body.x, body.y, body.width, body.height - 1),
            Some(body.y + body.height - 1),
        )
    } else {
        (body, None)
    };

    // agentlemancer's own pane, and any pane parked in the Shadowrealm, are never candidates (FIX 5,
    // `UiView::pickable_panes`'s own docs): the list drawn here must be exactly the list
    // `input.rs`'s stepping and `enter` validate against, or `j`/`k` could highlight a row this
    // function then fails to draw a marker for.
    let candidates = view.pickable_panes();
    if candidates.is_empty() {
        buf.set_string(
            list.x,
            list.y,
            truncate("no panes observed this tick", list.width),
            Style::default(),
        );
    } else {
        let mut y = list.y;
        let bottom = list.y + list.height;
        for pane in candidates {
            // Both lines or neither: a folder with no path underneath it would read as a Card
            // whose second line got cut off, which is not what happened here.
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

    if let Some(row) = hint_row {
        buf.set_string(
            area.x,
            row,
            truncate(PORTAL_PICKER_HINT, area.width),
            Style::default().fg(ui.design().theme().color(RoleName::TextDim)),
        );
    }
}

/// One picker row's two lines, at `(x, y)`/`(x, y + 1)`.
///
/// First line: the marker, the tab id, the folder's last component (or "folder unknown" — never
/// the root directory standing in for an absence), then — when [`UiView::occupant_of`] found
/// one — who lives there. Second line: the folder's whole path, dimmed, indented to match a
/// Card's own second line; blank when the folder itself is unknown, since repeating "folder
/// unknown" there would teach nothing the first line had not already said.
fn draw_pane_row(
    buf: &mut Buffer,
    ui: &UiState,
    view: &UiView<'_>,
    pane: &PaneObservation,
    at: TitleLine,
) {
    let TitleLine {
        x,
        y,
        width,
        selected,
    } = at;
    let prefix = if selected {
        SELECTION_MARKER
    } else {
        SELECTION_BLANK
    };
    let sep = ui.design().glyphs().structure(Structure::Separator);
    // A pane's folder is foreign: minted inert (`ADR-0026`), so a control character in it shows
    // as `<U+…>` rather than vanishing and two different folders never draw alike.
    let folder = pane.cwd.as_deref().and_then(Path::file_name).map_or_else(
        || "folder unknown".to_owned(),
        |name| inert(&name.to_string_lossy()),
    );
    let mut first = format!("{prefix}t{}{sep}{folder}", pane.tab.as_u64());
    if let Some(occupant) = view.occupant_of(pane.pane).and_then(pane_occupant_label) {
        first.push_str(sep);
        first.push_str(&occupant);
    }
    buf.set_string(x, y, truncate(&first, width), Style::default());

    let path = pane
        .cwd
        .as_ref()
        .map_or_else(String::new, |cwd| inert(&cwd.to_string_lossy()));
    let second = format!("{SELECTION_BLANK}{path}");
    buf.set_string(
        x,
        y + 1,
        truncate(&second, width),
        Style::default().fg(ui.design().theme().color(RoleName::TextDim)),
    );
}

/// "Who lives there", for one occupant: the matching Card's own title — the strongest identifier
/// a user has, already the same text the sidebar shows for that Session — when this tick found
/// one, else the Harness symbol a process on the pane's tty was attributed to, else
/// nothing. Never both at once: showing the symbol *beside* a title that already implies it would
/// spend a cell repeating a fact the title already carries.
fn pane_occupant_label(occupant: &PaneOccupant) -> Option<String> {
    occupant.card_title.clone().or_else(|| {
        occupant
            .harness
            .map(|harness| harness_symbol(harness).to_owned())
    })
}

/// Where a Portal picker row's first line goes, and whether it is the highlighted one — the four
/// values [`draw_pane_row`] would otherwise take loose.
#[derive(Clone, Copy)]
struct TitleLine {
    /// The leftmost column.
    x: u16,
    /// The line it goes on.
    y: u16,
    /// How wide the line is.
    width: u16,
    /// Whether this Card is the selected one.
    selected: bool,
}

/// A state label's own [`Style`]: [`Theme::state_color`], bold exactly for [`CardState::Waiting`]
/// (`design/README.md` rule 7's attribute ration: "Bold: … the Waiting label") — the one state
/// that demands a human, so the one state label allowed to say so twice, in colour and in weight.
/// Shared by the header count and the Finder's second line, so the two can never disagree about
/// what Waiting looks like.
fn state_label_style(theme: &Theme, state: CardState) -> Style {
    let style = Style::default().fg(theme.state_color(state));
    if state == CardState::Waiting {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    }
}

/// The background a selected row is washed with this frame: `surface.selection` while agentlemancer's
/// own pane has the terminal's focus, `surface.selection_idle` while it does not (`ADR-0014`).
///
/// One function, so the sidebar's Cards and the Finder's cards can never disagree about what
/// "selected" looks like — and so the unfocused step is one edit rather than two.
///
/// An unfocused pane **keeps its selection**: the row is still tinted, still marked, and still
/// the row every key acts on. Only the tint steps down, which is the whole claim being made —
/// "this is where you were", not "this is where you are".
fn selection_tint(ui: &UiState) -> Color {
    ui.design().theme().color(match ui.focus() {
        PaneFocus::Focused => RoleName::SurfaceSelection,
        PaneFocus::Unfocused => RoleName::SurfaceSelectionIdle,
    })
}

/// Whether `card` is the Card armed right now (`ADR-0025` D2, `ADR-0017`).
fn is_armed(ui: &UiState, card: &CardId) -> bool {
    ui.armed().and_then(Armed::card) == Some(card)
}

/// Whether `chamber` is the worktree armed right now (Arc 18).
fn is_armed_chamber(ui: &UiState, chamber: &ChamberId) -> bool {
    ui.armed().and_then(Armed::chamber) == Some(chamber)
}

/// The background a Card's row is washed with this frame, if any: `surface.armed` while the Card
/// is armed — focused or not, and over the selection tint on a row that is both, because "this
/// one will be cast" is news the selection is not — else [`selection_tint`] while it is
/// `selected`, else none.
///
/// One function for the sidebar's agent rows and the Finder's cards, so the two cannot disagree
/// about what "armed" looks like (Arc 17 follow-up: the operator could not see that a double
/// click had armed an agent).
fn card_tint(ui: &UiState, card: &CardId, selected: bool) -> Option<Color> {
    if is_armed(ui, card) {
        Some(ui.design().theme().color(RoleName::SurfaceArmed))
    } else if selected {
        Some(selection_tint(ui))
    } else {
        None
    }
}

/// How far the glow's hot end is moved from `surface.selection` toward `role.facet` (`ADR-0051`):
/// the largest whole percent at which every text, state and role foreground keeps
/// its own floor (4.5; `surface.rule` 3) on the hot ground in the three shipped themes — measured
/// 2026-10-29: 8.4 % Cold Crypt, 8.7 % Votive, 10.7 % Séance. The toy's 38 % meets no floor.
const GLOW_FACET: f64 = 0.08;

/// Where, as a share of a row's width in percent, the glow has faded to exactly `surface.selection`.
const GLOW_TINT_AT: u32 = 35;

/// Washes the selected row `rect` (every line of it): today's flat selection tint, or — immersive
/// and focused — the static glow (`ADR-0051`): from a facet-warmed hot end at the left edge, fading
/// to `surface.selection` at [`GLOW_TINT_AT`] percent of the width and on to `surface.base` at the
/// right edge, with [`Structure::GlowEdge`] in cell 0 of every line, in `role.facet` — a shape, so
/// the selection reads without colour. A row's own fold arrow, drawn after, keeps cell 0. The glow
/// reads no clock: it is a function of the mode, the focus and the width.
fn wash_selected(buf: &mut Buffer, ui: &UiState, rect: Rect) {
    if !(ui.immersive() && ui.focus() == PaneFocus::Focused) {
        buf.set_style(rect, Style::default().bg(selection_tint(ui)));
        return;
    }
    let theme = ui.design().theme();
    let tint = theme.rgb(RoleName::SurfaceSelection);
    let base = theme.rgb(RoleName::SurfaceBase);
    let facet = theme.rgb(RoleName::RoleFacet);
    let hot = tint.blend(facet, GLOW_FACET);
    let width = u32::from(rect.width);
    let knee = width * GLOW_TINT_AT / 100;
    let edge = ui.design().glyphs().structure(Structure::GlowEdge);
    for y in rect.y..rect.y.saturating_add(rect.height) {
        for offset in 0..rect.width {
            let at = u32::from(offset);
            let ground = if at < knee {
                hot.blend(tint, f64::from(offset) / f64::from(knee))
            } else {
                tint.blend(base, f64::from(at - knee) / f64::from(width - knee))
            };
            if let Some(cell) = buf.cell_mut((rect.x + offset, y)) {
                cell.set_bg(ground.color());
                if offset == 0 {
                    cell.set_symbol(edge).set_fg(facet.color());
                }
            }
        }
    }
}

/// Washes `rect`, a Card's row: `surface.armed` while the Card is armed — outranking the selection
/// and the glow, focused or not — else, while `selected`, the selection's wash ([`wash_selected`]).
fn wash_card(buf: &mut Buffer, ui: &UiState, card: &CardId, selected: bool, rect: Rect) {
    if is_armed(ui, card) {
        buf.set_style(
            rect,
            Style::default().bg(ui.design().theme().color(RoleName::SurfaceArmed)),
        );
    } else if selected {
        wash_selected(buf, ui, rect);
    }
}

/// The glyph an agent row, its attention copy and the sheet's state line draw for `state`
/// (`ADR-0052`, I23): in the immersive mode a Waiting agent's is the quest marker `!`, in every
/// tier and under `per_state = false`; otherwise the tier's state glyph, the Busy glyph's turning
/// frame included.
pub(crate) fn agent_glyph(ui: &UiState, state: CardState) -> &'static str {
    let glyphs = ui.design().glyphs();
    if ui.immersive() && state == CardState::Waiting {
        glyphs.quest(Quest::Waiting)
    } else {
        glyphs.state_at(state, ui.busy_step())
    }
}

/// The style an agent row's glyph is drawn in: the state's colour, bold for the immersive Waiting
/// marker.
pub(crate) fn agent_glyph_style(ui: &UiState, state: CardState) -> Style {
    let style = Style::default().fg(ui.design().theme().state_color(state));
    if ui.immersive() && state == CardState::Waiting {
        style.add_modifier(Modifier::BOLD)
    } else {
        style
    }
}

/// Draws the tier's [`Structure::Armed`] mark in the first cell of an agent row at `(x, y)` — the
/// cell every agent row leaves blank — so an armed row says so in a shape, not in
/// `surface.armed` alone (`NO_COLOR`, a colour-blind eye). `role.alert`, the role the Finder's
/// armed banner draws its word in. Nothing when `width` is zero.
fn draw_armed_mark(buf: &mut Buffer, ui: &UiState, (x, y, width): (u16, u16, u16)) {
    if width == 0 {
        return;
    }
    let theme = ui.design().theme();
    buf.set_string(
        x,
        y,
        ui.design().glyphs().structure(Structure::Armed),
        Style::default().fg(theme.color(theme.alert_alias())),
    );
}

/// Draws pre-fitted styled runs left to right from `(x, y)`. Every run is drawn with its own
/// [`Style`], so [`Buffer::set_style`]'s field-by-field patching (only `fg` here) leaves an
/// already-painted [`selection_tint`] background untouched underneath.
fn draw_styled_line(buf: &mut Buffer, x: u16, y: u16, segments: &[(String, Style)]) {
    let mut cursor = x;
    for (text, style) in segments {
        buf.set_string(cursor, y, text, *style);
        cursor += cell_width(text);
    }
}

// ---- the Crypt header's own neon tag and counts ------------------------------------------------

/// The single space between the collapse marker and the neon tag's own opening edge — named
/// because [`crypt_header_layout`]'s own "Truncation order" groups it with
/// [`Structure::CryptTagEdge`] and the collapse marker as the header's chrome, the three things
/// that outlast the name itself.
const CRYPT_TAG_PADDING: &str = " ";

/// The `hidden` mark a V8-drawn project header or worktree row wears (`ADR-0031`, CONTEXT.md
/// "Hidden") — [`Term::Hidden`], which both vocabularies spell exactly this way (Q3), so a
/// layout answer can measure it with no [`Words`] in hand.
pub const HIDDEN_MARK: &str = "hidden";

/// One Crypt header's line, laid out at `width` — the widths [`draw_crypt_header`] draws.
///
/// Truncation order, least protected first: `name` — the Crypt's own decided title, drawn on the
/// neon tag itself — truncates down to [`Structure::Truncate`] alone. **The attention counts are
/// reserved first** (R7: a collapsed project still says who in it needs you; Arc 18,
/// R16: they are one block right-aligned against the row's edge, as wide as their own
/// text, so it changes only when a count changes, never on a resize), each whole or not at all,
/// the last first. **The `hidden` mark is reserved next** (step0-r3 F-6): a V8-drawn
/// header must never read as an ordinary one, so the name gives way to it. **The listing mark is
/// reserved next** (`ADR-0031`: a project whose listing never succeeded says so, never "no
/// worktrees"): `?` when no listing ever succeeded, `…` when none was asked this tick. The pill,
/// the listing mark and the `hidden` mark are drawn from the left and take what the counts leave.
/// The fold arrow (`fold_open`/`fold_closed`, at column 0 — Arc 18, R3: no selection
/// prefix; the selection is the row's tint), its one column of [`CRYPT_TAG_PADDING`], and
/// [`Structure::CryptTagEdge`] are never dropped while any of that still fits.
///
/// Holds a [`TagIndex`] rather than a drawn [`Color`], deliberately: this is a layout answer, and
/// a layout answer must not depend on a palette. [`draw_crypt_header`] resolves the index to a
/// colour through the live [`Theme`].
struct CryptHeaderLine {
    /// The palette entry [`tag_index_for`] hashed `title` to — the tag's own background, once
    /// resolved through a [`Theme`].
    tag: TagIndex,
    /// The (possibly truncated) title, drawn on the tag's background. Empty only when even the
    /// fixed chrome (prefix, marker, padding, edge) does not fit at `width`; the caller reads that
    /// as "fall back to the bare prefix".
    name: String,
    /// The listing mark (` ?` or ` …`) for a repository whose worktrees no listing names this
    /// tick — present whenever any of the line is.
    listing: Option<String>,
    /// The attention counts that fit, in order (Waiting, Done, Busy), each non-zero — drawn as
    /// ` <glyph><n>`.
    counts: Vec<(CardState, usize)>,
    /// The trailing ` hidden` mark, for a V8-drawn header — present whenever any of the line is.
    hidden: Option<String>,
}

/// What a Crypt header line says, apart from where it goes ([`CryptHeaderPlacement`]).
#[derive(Debug, Clone, Copy)]
struct CryptHeaderFacts<'a> {
    /// The Crypt's decided title.
    title: &'a str,
    /// Whether it is collapsed.
    collapsed: bool,
    /// Whether it is drawn only by V8 (the operator hid it).
    hidden: bool,
    /// Why its worktrees are not known from a listing, if they are not.
    listing: Option<ListingGap>,
    /// Its Waiting, Done and Busy counts.
    counts: CryptCounts,
}

impl<'a> CryptHeaderFacts<'a> {
    /// What `row` says, when it is a [`Row::CryptHeader`].
    const fn of(row: &'a Row) -> Option<Self> {
        match row {
            Row::CryptHeader {
                title,
                collapsed,
                hidden,
                listing,
                counts,
                ..
            } => Some(Self {
                title: title.as_str(),
                collapsed: *collapsed,
                hidden: *hidden,
                listing: *listing,
                counts: *counts,
            }),
            Row::SectionHeader { .. }
            | Row::AttentionCard { .. }
            | Row::Divider
            | Row::ChamberRow { .. }
            | Row::Card { .. }
            | Row::FoldedCard { .. } => None,
        }
    }
}

/// The header's spelling of a [`ListingGap`]: a worktree row's own `?` (Unknown) and `…`
/// (`NotAsked`) marks, so one vocabulary covers a row's facts and a project's listing.
const fn listing_mark(gap: ListingGap) -> &'static str {
    match gap {
        ListingGap::Never => "?",
        ListingGap::NotAsked => "…",
    }
}

/// The cells one attention count takes on a project header: a blank, the state's glyph (one cell
/// in every tier, `theme::glyphs`' own test) and the decimal count.
fn count_width(count: usize) -> u16 {
    2 + cell_width(&count.to_string())
}

fn crypt_header_layout(facts: CryptHeaderFacts<'_>, width: u16) -> CryptHeaderLine {
    let CryptHeaderFacts {
        title,
        collapsed,
        hidden,
        listing,
        counts,
    } = facts;
    let tag = tag_index_for(title);
    // The marker's and edge's *cell counts* are the same in every tier (`Structure::cells`'s own
    // contract) — this layout needs only that fact, never the drawn glyph or a live `Glyphs`.
    let marker_structure = if collapsed {
        Structure::FoldClosed
    } else {
        Structure::FoldOpen
    };
    let fixed_width = u16::try_from(marker_structure.cells()).unwrap_or(1)
        + cell_width(CRYPT_TAG_PADDING)
        + u16::try_from(Structure::CryptTagEdge.cells()).unwrap_or(1);
    if fixed_width >= width {
        return CryptHeaderLine {
            tag,
            name: String::new(),
            listing: None,
            counts: Vec::new(),
            hidden: None,
        };
    }

    let mut remaining = width - fixed_width;
    // The counts are reserved first (Arc 18, R16): each whole, in order, while the name
    // keeps one cell — so the block against the right edge changes only when a count does.
    let mut kept = Vec::new();
    for (state, count) in [
        (CardState::Waiting, counts.waiting),
        (CardState::Done, counts.done),
        (CardState::Busy, counts.busy),
    ] {
        if count == 0 {
            continue;
        }
        let cells = count_width(count);
        if cells >= remaining {
            break;
        }
        remaining -= cells;
        kept.push((state, count));
    }
    let hidden_text = hidden.then(|| {
        // Reserved next; at a width too narrow for the whole word it still shows what fits,
        // leaving the name one cell.
        let fitted = truncate(&format!(" {HIDDEN_MARK}"), remaining.saturating_sub(1));
        remaining = remaining.saturating_sub(cell_width(&fitted));
        fitted
    });
    let listing_text = listing.map(|gap| {
        // Reserved next, the same way: what fits, leaving the name one cell.
        let fitted = truncate(
            &format!(" {}", listing_mark(gap)),
            remaining.saturating_sub(1),
        );
        remaining = remaining.saturating_sub(cell_width(&fitted));
        fitted
    });
    let name = if cell_width(title) <= remaining {
        title.to_owned()
    } else {
        truncate(title, remaining)
    };
    CryptHeaderLine {
        tag,
        name,
        listing: listing_text,
        counts: kept,
        hidden: hidden_text,
    }
}

/// Where one header-like line goes (a Crypt header, a worktree row), and whether it is selected —
/// kept apart from the line's *content* the same way [`CardPlacement`] is kept apart from a
/// Card's own `CardId`, which keeps the functions under Clippy's argument-count budget.
#[derive(Debug, Clone, Copy)]
struct CryptHeaderPlacement {
    /// The leftmost column of the header's own line.
    x: u16,
    /// The line the header goes on.
    y: u16,
    /// How wide the list is.
    width: u16,
    /// Whether this header is the selected row.
    selected: bool,
    /// The line's fold arrow this frame ([`drawn_arrow`]): the column it is drawn in — its click
    /// zone's first cell — and whether its fold is closed; `None` for a line with no arrow.
    arrow: Option<(u16, bool)>,
}

/// Draws one Crypt header line: the fold arrow at column 0 (Arc 18, R3; where the frame
/// placed it, [`CryptHeaderPlacement::arrow`]), one column of
/// [`CRYPT_TAG_PADDING`], the neon tag — the Crypt's own decided `title`
/// ([`RoleName::TextInverse`] text on [`CryptHeaderLine::tag`]'s colour) closed by
/// [`Structure::CryptTagEdge`] — the listing mark and the `hidden` mark when V8 draws it; and the
/// attention counts (R7: Waiting, Done and Busy, each only when non-zero, with the tier's
/// own state glyph in the state's colour) as one block right-aligned against the row's edge
/// (Arc 18, R16). A selected header is tinted like every selected row; it has no `> `
/// prefix (R3).
///
/// Neon lives on the tag alone: everything else on this line keeps the terminal's own default
/// colour, so the loud [`Theme::tag`] palette is decoration on the title that carries it and
/// nowhere else.
fn draw_crypt_header(
    buf: &mut Buffer,
    ui: &UiState,
    at: CryptHeaderPlacement,
    facts: CryptHeaderFacts<'_>,
) {
    let CryptHeaderPlacement {
        x,
        y,
        width,
        selected,
        arrow,
    } = at;
    if width == 0 {
        return;
    }
    if selected {
        wash_selected(buf, ui, Rect::new(x, y, width, 1));
    }
    let end = x + width;
    if let Some((column, folded)) = arrow {
        draw_fold_arrow(buf, ui, (column, y, end), folded);
    }
    let line = crypt_header_layout(facts, width);
    if line.name.is_empty() {
        // Not even the fixed chrome (arrow, padding, edge) fits: the arrow is all there is room
        // for.
        return;
    }

    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let color = theme.tag(line.tag);
    let edge = glyphs.structure(Structure::CryptTagEdge);
    let marker = glyphs.structure(if facts.collapsed {
        Structure::FoldClosed
    } else {
        Structure::FoldOpen
    });
    let mut cursor = x + cell_width(marker);
    buf.set_string(cursor, y, CRYPT_TAG_PADDING, Style::default());
    cursor += cell_width(CRYPT_TAG_PADDING);
    buf.set_string(
        cursor,
        y,
        &line.name,
        Style::default()
            .fg(theme.color(RoleName::TextInverse))
            .bg(color),
    );
    cursor += cell_width(&line.name);
    buf.set_string(cursor, y, edge, Style::default().fg(color));
    cursor += cell_width(edge);
    if let Some(listing) = &line.listing {
        buf.set_string(cursor, y, listing, Style::default());
        cursor += cell_width(listing);
    }
    if let Some(hidden) = &line.hidden {
        buf.set_string(
            cursor,
            y,
            hidden,
            Style::default().fg(theme.color(RoleName::TextDim)),
        );
    }
    let counts: Vec<(String, Style)> = line
        .counts
        .iter()
        .map(|(state, count)| {
            (
                format!(" {}{count}", glyphs.tier().state(*state)),
                Style::default().fg(theme.state_color(*state)),
            )
        })
        .collect();
    let block: u16 = counts.iter().map(|(text, _)| cell_width(text)).sum();
    draw_styled_line(buf, (x + width).saturating_sub(block), y, &counts);
}

/// Whether a worktree row is the project's own folder — its main checkout, or a plain folder's
/// one row — rather than a linked worktree: what `⌂` against `ψ` says.
fn is_own_folder(chamber: &Chamber) -> bool {
    chamber.main || matches!(chamber.listing, ListingProvenance::PlainFolder)
}

/// The glyph a worktree row opens with: the project's own folder ([`is_own_folder`]) or a linked
/// worktree.
fn chamber_glyph(glyphs: Glyphs, chamber: &Chamber) -> &'static str {
    glyphs.structure(if is_own_folder(chamber) {
        Structure::ChamberMain
    } else {
        Structure::ChamberLinked
    })
}

/// The name the footer's armed clause gives an armed worktree (Arc 18): the glyph its
/// row opens with ([`chamber_glyph`]), then `<short>` for a linked worktree ([`worktree_name`]) or
/// `<project>` for the project's own folder ([`crypt_title`]) — `ψ feat`, `⌂ agentlemancer` — the name
/// minted inert (`ADR-0026`), since a short name is cut from another program's bytes.
pub(crate) fn armed_chamber_label(glyphs: Glyphs, crypt: &Crypt, chamber: &Chamber) -> String {
    let name = if is_own_folder(chamber) {
        crypt_title(crypt)
    } else {
        worktree_name(crypt, chamber)
    };
    format!("{} {name}", chamber_glyph(glyphs, chamber))
}

/// A worktree row's lead before `⌂`/`ψ`: the armed mark's cell ([`draw_armed_chamber_mark`]),
/// the fold arrow at [`CHAMBER_ROW_INDENT`] and a blank (Arc 18, R3).
const CHAMBER_LEAD: u16 = CHAMBER_ROW_INDENT + 2;

/// The `✎` column of a worktree row: the mark between two blanks.
const DIRTY_COLUMN: u16 = 3;

/// M: a worktree row's `↑a ↓b` column.
const TRACK_COLUMN: u16 = 10;

/// M: a worktree row's `+x −y` column.
const LINES_COLUMN: u16 = 16;

/// A worktree row's columns in one band and list width (Arc 18, R2): the lead, the
/// name, then fixed-width blocks laid from the right edge leftwards — in S the agent glyphs
/// ([`AGENT_COLUMN`]), `✎` (3) and the cells packed (3); M draws the cells spaced (5) and
/// adds, to their left, `+x −y` ([`LINES_COLUMN`]) and `↑a ↓b` ([`TRACK_COLUMN`]). Read left to
/// right in M: `name · ↑a ↓b · +x −y · cells · ✎ · glyphs`. The name has no cap: it takes what
/// the blocks leave, so between 79 and 80 only the cells' left edge moves. Below the width the
/// blocks need the name is empty and the row is cut at its right edge.
#[derive(Debug, Clone, Copy)]
struct ChamberRowColumns {
    /// The name column (`⌂`/`ψ`, the short name and its marks), its last cell blank.
    name: u16,
    /// Whether the cells are spaced (M) or packed (S).
    spaced: bool,
    /// The `↑a ↓b` column; `0` in S.
    track: u16,
    /// The `+x −y` column; `0` in S.
    lines: u16,
}

impl ChamberRowColumns {
    /// The columns of a worktree row `width` cells wide in `band`.
    const fn of(band: Band, width: u16) -> Self {
        let (spaced, track, lines) = match band {
            Band::S => (false, 0, 0),
            Band::M => (true, TRACK_COLUMN, LINES_COLUMN),
        };
        let fixed =
            CHAMBER_LEAD + track + lines + cells_width(spaced) + DIRTY_COLUMN + AGENT_COLUMN;
        Self {
            name: width.saturating_sub(fixed),
            spaced,
            track,
            lines,
        }
    }

    /// Where the `↑a ↓b` column starts, from the row's left edge.
    const fn track_x(self) -> u16 {
        CHAMBER_LEAD + self.name
    }

    /// Where the `+x −y` column starts, from the row's left edge.
    const fn lines_x(self) -> u16 {
        self.track_x() + self.track
    }

    /// Where the cells start, from the row's left edge.
    const fn cells_x(self) -> u16 {
        self.lines_x() + self.lines
    }

    /// Where the `✎` column starts, from the row's left edge.
    const fn dirty_x(self) -> u16 {
        self.cells_x() + cells_width(self.spaced)
    }

    /// Where the agent glyphs start, from the row's left edge.
    const fn glyphs_x(self) -> u16 {
        self.dirty_x() + DIRTY_COLUMN
    }
}

/// The words a worktree row keeps beside its name whatever the width, each reserved before the
/// name, which gives way first: `bare` for a bare hub's own row, `gone` when its folder is gone,
/// `hidden` when V8 alone draws it (step0-r3 F-6: a V8 row never reads as an ordinary one).
fn chamber_marks(chamber: &Chamber) -> Vec<&'static str> {
    let mut marks = Vec::new();
    if chamber.tree == TreeKind::Bare {
        marks.push("bare");
    }
    if matches!(
        chamber.folder,
        GitAnswer::Known {
            value: FolderPresence::Gone,
            ..
        }
    ) {
        marks.push("gone");
    }
    if chamber.hidden {
        marks.push(HIDDEN_MARK);
    }
    marks
}

/// A dim mark for a fact the lane holds no value for: `?` Unknown (R3: never a blank that would
/// read "clean"), the tier's `…` (ascii `~`) not looked at yet; `None` for a known or
/// inapplicable fact.
const fn missing_mark<T>(answer: &GitAnswer<T>, glyphs: Glyphs) -> Option<&'static str> {
    match answer {
        GitAnswer::Unknown(_) => Some("?"),
        GitAnswer::NotAsked => Some(glyphs.structure(Structure::Truncate)),
        GitAnswer::Known { .. } | GitAnswer::NotApplicable(_) => None,
    }
}

/// The `✎` column's mark (R3): `✎` in `state.busy` when changed, untracked or
/// conflicted is known and non-zero; else a dim `?` when one is Unknown, `…` when one is not
/// looked at yet; nothing when all are known clean or not applicable.
fn dirty_span(chamber: &Chamber, design: &Design) -> Option<Span<'static>> {
    let counts = [
        &chamber.facts.changed,
        &chamber.facts.untracked,
        &chamber.facts.conflicted,
    ];
    let theme = design.theme();
    if counts
        .iter()
        .any(|count| count.value().is_some_and(|count| *count > 0))
    {
        return Some(Span::styled(
            design.glyphs().structure(Structure::Dirty),
            Style::default().fg(theme.color(RoleName::StateBusy)),
        ));
    }
    let missing = counts
        .iter()
        .filter_map(|count| missing_mark(count, design.glyphs()))
        .min_by_key(|mark| *mark != "?")?;
    Some(Span::styled(
        missing,
        Style::default().fg(theme.color(RoleName::TextDim)),
    ))
}

/// M: the `↑a ↓b` column (R10) from the first remote whose ahead/behind is
/// known and not in sync — the tier's ahead mark ([`Mark::Ahead`], ascii `^`) in `role.facet`,
/// its behind mark (ascii `v`) in `state.waiting`, each only when non-zero; a dim `?`/`…` when no
/// remote's count is known; nothing when every remote is in sync or the branch is not pushed.
/// `count` spells each count: exact, or compact ([`compact_count`]) when the exact token does
/// not fit (R25, [`fitted_column`]).
fn track_spans(chamber: &Chamber, design: &Design, count: fn(u32) -> String) -> Vec<Span<'static>> {
    let theme = design.theme();
    let Some(Location::Pushed(remotes)) = chamber.location.value() else {
        return Vec::new();
    };
    let mut missing = None;
    for remote in remotes {
        if let GitAnswer::Known {
            value: (ahead, behind),
            ..
        } = &remote.ahead_behind
        {
            let mut spans = Vec::new();
            if *ahead > 0 {
                spans.push(Span::styled(
                    format!("{}{}", design.glyphs().mark(Mark::Ahead), count(*ahead)),
                    Style::default().fg(theme.color(RoleName::RoleFacet)),
                ));
            }
            if *behind > 0 {
                let gap = if spans.is_empty() { "" } else { " " };
                spans.push(Span::styled(
                    format!(
                        "{gap}{}{}",
                        design.glyphs().mark(Mark::Behind),
                        count(*behind)
                    ),
                    Style::default().fg(theme.color(RoleName::StateWaiting)),
                ));
            }
            if !spans.is_empty() {
                return spans;
            }
        } else {
            missing = missing.or_else(|| missing_mark(&remote.ahead_behind, design.glyphs()));
        }
    }
    missing
        .map(|mark| Span::styled(mark, Style::default().fg(theme.color(RoleName::TextDim))))
        .into_iter()
        .collect()
}

/// M: the `+x −y` column (R10) — committed lines against the merge base, `+`
/// in `state.idle`, the tier's minus ([`Mark::Minus`], ascii `-`) in `role.danger`, when either is
/// non-zero; a dim `?`/`…` when the fact is not held; nothing for the base's own row (not
/// applicable) or no change. `count` spells each count, as for [`track_spans`].
fn lines_spans(
    view: &UiView<'_>,
    crypt: &Crypt,
    chamber: &Chamber,
    design: &Design,
    count: fn(u32) -> String,
) -> Vec<Span<'static>> {
    let theme = design.theme();
    if proven_merged(view, crypt, chamber) {
        // A proven merge reads `merged` in place of `+x −y` (W3): one word in every glyph tier.
        return vec![Span::styled(
            "merged",
            Style::default().fg(theme.color(RoleName::StateIdle)),
        )];
    }
    match &chamber.facts.lines {
        GitAnswer::Known {
            value: (added, removed),
            ..
        } if *added > 0 || *removed > 0 => vec![
            Span::styled(
                format!("+{}", count(*added)),
                Style::default().fg(theme.color(RoleName::StateIdle)),
            ),
            Span::styled(
                format!(" {}{}", design.glyphs().mark(Mark::Minus), count(*removed)),
                Style::default().fg(theme.color(RoleName::RoleDanger)),
            ),
        ],
        other => missing_mark(other, design.glyphs())
            .map(|mark| Span::styled(mark, Style::default().fg(theme.color(RoleName::TextDim))))
            .into_iter()
            .collect(),
    }
}

/// A count as a worktree row's column spells it when its exact token does not fit (R25):
/// exact below 1 000, then `Nk` for thousands and `NM` for millions, each the floor (`5678` →
/// `5k`), so a large count never loses digits silently. The detail pane and `i` keep the exact
/// count.
fn compact_count(count: u32) -> String {
    match count {
        0..1_000 => count.to_string(),
        1_000..1_000_000 => format!("{}k", count / 1_000),
        _ => format!("{}M", count / 1_000_000),
    }
}

/// A count spelled exactly.
fn exact_count(count: u32) -> String {
    count.to_string()
}

/// One count column fitted to `room` cells (R25, as amended): the exact token whenever the
/// whole token fits; else each count of 1 000 or more compact ([`compact_count`]); a compact token
/// that still does not fit is cut with the tier's truncation mark ([`fit_spans`]).
fn fitted_column(
    spans: impl Fn(fn(u32) -> String) -> Vec<Span<'static>>,
    room: u16,
    glyphs: Glyphs,
) -> Vec<Span<'static>> {
    let exact = spans(exact_count);
    let width: u16 = exact.iter().map(|span| cell_width(&span.content)).sum();
    if width <= room {
        return exact;
    }
    fit_spans(spans(compact_count), room, glyphs)
}

/// `spans` fitted to `room` cells (R25): whole when they fit, else cut at the span that
/// does not fit, which then ends with the tier's truncation mark in the column's last cell — a
/// cut count is visibly cut, never a shorter number.
fn fit_spans(spans: Vec<Span<'static>>, room: u16, glyphs: Glyphs) -> Vec<Span<'static>> {
    let total: u16 = spans.iter().map(|span| cell_width(&span.content)).sum();
    if total <= room {
        return spans;
    }
    let mark = glyphs.structure(Structure::Truncate);
    let mut fitted = Vec::with_capacity(spans.len());
    let mut used: u16 = 0;
    for span in spans {
        let width = cell_width(&span.content);
        if used + width < room {
            used += width;
            fitted.push(span);
            continue;
        }
        let keep = room.saturating_sub(used).saturating_sub(cell_width(mark));
        let mut kept = String::new();
        let mut kept_width: u16 = 0;
        for ch in span.content.chars() {
            let mut utf8 = [0_u8; 4];
            let next = kept_width + cell_width(ch.encode_utf8(&mut utf8));
            if next > keep {
                break;
            }
            kept.push(ch);
            kept_width = next;
        }
        kept.push_str(mark);
        fitted.push(Span::styled(kept, span.style));
        break;
    }
    fitted
}

/// Draws `spans` from `cursor`, cut to `room` cells and never past `end`.
fn put_spans(buf: &mut Buffer, at: (u16, u16, u16), spans: Vec<Span<'static>>, room: u16) {
    let (cursor, y, end) = at;
    let room = room.min(end.saturating_sub(cursor));
    if room > 0 {
        buf.set_line(cursor, y, &Line::from(spans), room);
    }
}

/// Draws one **worktree row** (`ADR-0035`, Arc 18): its fold arrow at
/// [`CHAMBER_ROW_INDENT`] when [`CryptHeaderPlacement::arrow`] is `Some` (where the frame placed
/// it, and whether it is folded; none while nothing would be drawn under it), `⌂` or
/// `ψ` with the worktree's **short name**
/// ([`Chamber::short`], minted inert) and its marks ([`chamber_marks`]), then its blocks against
/// the right edge ([`ChamberRowColumns`]): in M `↑a ↓b` ([`track_spans`]) and `+x −y`
/// ([`lines_spans`]), then the three cells ([`worktree_cells`], packed in S, spaced in M),
/// `✎` ([`dirty_span`]) and, only while the worktree is folded, the agent glyphs
/// ([`folded_agent_glyphs`], R4) of every Card the worktree holds — an open worktree shows its
/// agents as rows and the glyph block blank (`ADR-0037`, Arc 18). The name gives way
/// first; a selected row is tinted like every selected row and has no `> ` prefix (R3). The
/// **armed** worktree's whole row is washed in `surface.armed_chamber` instead, over the selection
/// tint, and opens with the armed mark ([`draw_armed_chamber_mark`], Arc 18, R9, R10).
fn draw_chamber_row(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    chamber: &ChamberId,
    at: CryptHeaderPlacement,
    band: Band,
) {
    let CryptHeaderPlacement {
        x,
        y,
        width,
        selected,
        arrow,
    } = at;
    if width == 0 {
        return;
    }
    if is_armed_chamber(ui, chamber) {
        buf.set_style(
            Rect::new(x, y, width, 1),
            Style::default().bg(ui.design().theme().color(RoleName::SurfaceArmedChamber)),
        );
        draw_armed_chamber_mark(buf, ui, (x, y));
    } else if selected {
        wash_selected(buf, ui, Rect::new(x, y, width, 1));
    }
    let end = x + width;
    // The sweep form (`ADR-0045`): a box in columns 0–2 where the armed mark and the fold arrow
    // would be, the glyph one cell later.
    let swept = crate::input::swept_mark(ui, view, chamber);
    if let Some((column, folded)) = arrow.filter(|_| swept.is_none()) {
        draw_fold_arrow(buf, ui, (column, y, end), folded);
    }
    let lead = x + (CHAMBER_LEAD + u16::from(swept.is_some())).min(width);
    let Some((crypt, found)) = find_chamber(view.derived, chamber) else {
        // `rows` only emits drawn worktrees; an honest placeholder if that ever fails.
        put(
            buf,
            (lead, y, end),
            "(worktree not drawn)",
            width,
            Style::default(),
        );
        return;
    };
    let design = ui.design();
    let dim = Style::default().fg(design.theme().color(RoleName::TextDim));
    let columns = ChamberRowColumns::of(band, width);
    let name = format!(
        "{} {}",
        chamber_glyph(design.glyphs(), found),
        worktree_name(crypt, found)
    );
    let marks = chamber_marks(found).join(" ");
    let name_room = columns.name.saturating_sub(1 + u16::from(swept.is_some()));
    let (name_room, marks) = if marks.is_empty() {
        (name_room, marks)
    } else {
        // The marks are reserved first; the name keeps at least its glyph.
        let marks = truncate_in(&marks, name_room.saturating_sub(2), design.glyphs());
        (name_room.saturating_sub(cell_width(&marks) + 1), marks)
    };
    let title_style = selected_title_style(ui, selected).unwrap_or_default();
    // Cut with the tier's own mark (`…`, ascii `~`), so an ascii frame stays 7-bit (s1-anchor F-3).
    let name = truncate_in(&name, name_room, design.glyphs());
    put(buf, (lead, y, end), &name, name_room, title_style);
    if !marks.is_empty() {
        put(
            buf,
            (lead + name_room + 1, y, end),
            &marks,
            cell_width(&marks),
            dim,
        );
    }
    if columns.track > 0 {
        let room = columns.track - 1;
        let track = fitted_column(
            |count| track_spans(found, design, count),
            room,
            design.glyphs(),
        );
        put_spans(buf, (x + columns.track_x(), y, end), track, room);
        let room = columns.lines - 1;
        let lines = fitted_column(
            |count| lines_spans(view, crypt, found, design, count),
            room,
            design.glyphs(),
        );
        put_spans(buf, (x + columns.lines_x(), y, end), lines, room);
    }
    let cells = cell_spans(worktree_cells(view, crypt, found), columns.spaced, design);
    put_spans(
        buf,
        (x + columns.cells_x(), y, end),
        cells,
        cells_width(columns.spaced),
    );
    if let Some(dirty) = dirty_span(found, design) {
        put_spans(buf, (x + columns.dirty_x() + 1, y, end), vec![dirty], 1);
    }
    if arrow.is_some_and(|(_, folded)| folded) {
        let at = (x + columns.glyphs_x(), y, end);
        put_spans(buf, at, folded_agent_glyphs(view, ui, found), AGENT_COLUMN);
    }
    if let Some((mark, note)) = &swept {
        draw_sweep_extras(buf, ui, (x, y, width), selected, (*mark, note));
    }
}

/// A swept worktree row's box in columns 0–2 and, when the row is selected, its note on the
/// second line, dim and cut with the tier's mark (`ADR-0045`).
fn draw_sweep_extras(
    buf: &mut Buffer,
    ui: &UiState,
    (x, y, width): (u16, u16, u16),
    selected: bool,
    (mark, note): (SweepMark, &SweepNote),
) {
    let design = ui.design();
    let dim = Style::default().fg(design.theme().color(RoleName::TextDim));
    let end = x + width;
    let (text, style) = match mark {
        SweepMark::Checked => (
            "[x]",
            Style::default()
                .fg(design.theme().color(RoleName::TextPrimary))
                .add_modifier(Modifier::BOLD),
        ),
        SweepMark::Unchecked => ("[ ]", dim),
        SweepMark::Reading => ("[?]", dim),
        SweepMark::NoBox => ("   ", dim),
    };
    put(buf, (x, y, end), text, 3.min(width), style);
    if selected {
        let line = y + 1;
        wash_selected(buf, ui, Rect::new(x, line, width, 1));
        let room = width.saturating_sub(4);
        let words = truncate_in(&note.words(ui.words()), room, design.glyphs());
        put(buf, (x + 4, line, end), &words, room, dim);
    }
}

/// Draws the tier's [`Structure::ArmedChamber`] mark (`⇨`, ascii `$`) in column 0 of the armed
/// worktree's row — the cell every worktree row leaves blank — in `state.idle` (Arc 18, R9),
/// so the worktree's arming is said in a shape of its own, not in `surface.armed_chamber` alone.
fn draw_armed_chamber_mark(buf: &mut Buffer, ui: &UiState, (x, y): (u16, u16)) {
    buf.set_string(
        x,
        y,
        ui.design().glyphs().structure(Structure::ArmedChamber),
        Style::default().fg(ui.design().theme().color(RoleName::StateIdle)),
    );
}

/// The glyph block a folded worktree row draws ([`agent_glyph_spans`], R4): one glyph per agent
/// `chamber` holds — less the Dead ones while `.` hides them, since a glyph for a row the list
/// does not draw would be an agent nobody can select.
fn folded_agent_glyphs(view: &UiView<'_>, ui: &UiState, chamber: &Chamber) -> Vec<Span<'static>> {
    let states: Vec<CardState> = chamber
        .cards
        .iter()
        .filter_map(|card| view.derived.cards.iter().find(|c| c.id == *card))
        .map(|card| card.state)
        .filter(|state| match ui.dead_agents() {
            DeadAgents::Shown => true,
            DeadAgents::Hidden => *state != CardState::Dead,
        })
        .collect();
    agent_glyph_spans(&states, ui.design())
}

/// An attention row whose `Card` is not in this tick's `Derived`: its short id and harness, and on a
/// grown row why it has nothing to show. `reconcile` promises this cannot happen; an honest
/// placeholder, never a vanished row.
fn draw_attention_placeholder(
    buf: &mut Buffer,
    ui: &UiState,
    card: &CardId,
    (x, y, end): (u16, u16, u16),
    lines: u16,
) {
    let width = end.saturating_sub(x);
    let text = format!(
        "{} ({})",
        short_session_id(&card.session),
        card.harness.display_name()
    );
    put(
        buf,
        (x + CardRow::Attention.lead(), y, end),
        &text,
        width,
        Style::default(),
    );
    if lines > 1 {
        let missing = format!(
            "{SECOND_LINE_INDENT}{}",
            Phrase::NoCardForSession.display(ui.words())
        );
        put(buf, (x, y + 1, end), &missing, width, Style::default());
    }
}

/// Draws one **attention row** (Arc 18): ` g ` · title · badge glyphs, then its blocks
/// from the right edge ([`AgentRowColumns::attention`]): in M the project · harness ·
/// reason; under [`PerState::OneShape`] the state-word block, its word dim and right-aligned, in
/// S and M alike and whatever the reason says (R15); then the age, in the state's colour.
/// One line, or two when [`ListLayout::heights`] grew it — the selected row only: in every band
/// its second line is `ψ short · harness · reason` plus the badges' words (Q8 (a),
/// amended 2026-10-21). The first line names the project and the second the worktree (the
/// operator's ruling, 2026-10-24): a section mixes projects, and a worktree's short name says
/// nothing without its project.
fn draw_attention_card(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    card: &CardId,
    at: CardPlacement,
) {
    let (x, width) = shaken_bounds(at.x, at.width, at.shaken);
    if width == 0 {
        return;
    }
    let (y, end) = (at.y, x + width);
    // Every line of the row — a grown row's second line too — takes the one tint ([`card_tint`]):
    // the armed tint while armed, else the selection tint while selected.
    wash_card(buf, ui, card, at.selected, Rect::new(x, y, width, at.lines));
    if is_armed(ui, card) {
        draw_armed_mark(buf, ui, (x, y, width));
    }
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let Some(found) = view.derived.cards.iter().find(|c| c.id == *card) else {
        draw_attention_placeholder(buf, ui, card, (x, y, end), at.lines);
        return;
    };
    let state_style = Style::default().fg(theme.state_color(found.state));
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let secondary = Style::default().fg(theme.color(RoleName::TextSecondary));
    let text = AgentText::of(
        view,
        found,
        CardRow::Attention,
        ui.mode(),
        glyphs.per_state(),
    );
    let columns = text.columns(at.band, width);
    let lead_x = x + columns.lead;
    put(
        buf,
        (x + 1, y, end),
        agent_glyph(ui, found.state),
        1,
        agent_glyph_style(ui, found.state),
    );
    let title_style = selected_title_style(ui, at.selected).unwrap_or_default();
    put_agent_title(
        buf,
        ui,
        (card, found.state),
        (lead_x, y, end),
        &text.title,
        title_room(columns.title, text.badges.len()),
        title_style,
    );
    draw_badge_glyphs(buf, ui, (lead_x, y, end), columns.title, &text.badges);
    let place = text.chamber.map(|(crypt, chamber)| {
        format!(
            "{} {}",
            chamber_glyph(glyphs, chamber),
            worktree_name(crypt, chamber)
        )
    });
    if columns.reason > 0 {
        if columns.place > 0
            && let Some(crypt) = project_of(view, &text, card)
        {
            put(
                buf,
                (x + columns.place_x(), y, end),
                &truncate_in(&crypt_title(crypt), columns.place - 1, glyphs),
                columns.place - 1,
                secondary,
            );
        }
        if columns.harness > 0 {
            put(
                buf,
                (x + columns.harness_x(), y, end),
                text.harness,
                columns.harness - 1,
                dim,
            );
        }
        draw_vitals_blocks(buf, view, ui, card, (x, y, end), columns);
        put(
            buf,
            (x + columns.reason_x(), y, end),
            &text.reason,
            columns.reason.saturating_sub(1),
            dim,
        );
    }
    if columns.title > 0 {
        if let Some(word) = text.state_word {
            draw_state_word(buf, (x, y, end), columns, word, dim);
        }
        draw_age(buf, (x, y, end), &card_age(view, card), state_style);
    }
    if at.lines >= 2 {
        draw_grown_line(
            buf,
            view,
            ui,
            (card, &text, place, columns.hp > 0),
            (x, y + 1, end),
        );
    }
}

/// Draws a selected agent row's grown second line at `(x, y)` (`ADR-0052`, I24): from M in the
/// immersive mode — where the first line carries the bar and the gold and no longer names the
/// project — the project first, then today's pieces and the level alone; else today's pieces and
/// the three vitals. `place` is an attention row's worktree; an agent row passes `None`.
fn draw_grown_line(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    (card, text, place, wide): (&CardId, &AgentText<'_>, Option<String>, bool),
    (x, y, end): (u16, u16, u16),
) {
    let project = wide
        .then(|| project_of(view, text, card))
        .flatten()
        .map(crypt_title);
    let pieces = grown_second_line(text, (project, place), ui.design().theme());
    let vitals = ledger::vitals(view, ui, card, wide);
    // A first read's progress (I29) is the one thing the line must say whole: it is reserved before
    // the pieces, which are cut instead of it.
    let reading = ledger::reading_words(view, card).is_some();
    draw_second_line(
        buf,
        ui,
        (x, y, end),
        text.lead(),
        (&pieces, &vitals, reading),
    );
}

/// The project an attention row names (the operator's ruling, 2026-10-24): the one the Card's
/// worktree is in, else the one holding it unplaced — `(no folder)` — or `None` when no drawn
/// project lists it.
fn project_of<'a>(view: &UiView<'a>, text: &AgentText<'a>, card: &CardId) -> Option<&'a Crypt> {
    text.chamber.map(|(crypt, _)| crypt).or_else(|| {
        view.derived
            .crypts
            .iter()
            .find(|crypt| crypt.cards.contains(card))
    })
}

/// What a grown row's second line says, in order, in every band (Q8 (a), amended
/// 2026-10-21): an attention row's worktree (`place`; an agent row passes `None`, its worktree
/// being the row above it), the harness and the reason, then the words of every badge it wears.
/// Never the title again: a second line carries what the first does not (the operator's ruling,
/// 2026-10-21).
///
/// `project` is the project's title, given only on an immersive M row (`ADR-0052`, I24), whose first
/// line no longer names it: it opens the line on both copies, before the worktree.
fn grown_second_line(
    text: &AgentText<'_>,
    (project, place): (Option<String>, Option<String>),
    theme: &Theme,
) -> Vec<(String, Style)> {
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let mut pieces: Vec<(String, Style)> = Vec::new();
    if let Some(project) = project {
        pieces.push((
            project,
            Style::default().fg(theme.color(RoleName::TextSecondary)),
        ));
    }
    if let Some(place) = place {
        pieces.push((
            place,
            Style::default().fg(theme.color(RoleName::TextSecondary)),
        ));
    }
    pieces.push((text.harness.to_owned(), dim));
    pieces.push((text.reason.clone(), dim));
    pieces.extend(
        text.badges
            .iter()
            .map(|(badge, word)| (word.clone(), badge_style(theme, *badge))),
    );
    pieces
}

/// Draws an immersive M row's health bar and gold in their blocks (`ADR-0052`, I24), each cut at
/// its block's last blank cell with the tier's truncation mark; nothing in S or plain.
fn draw_vitals_blocks(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    card: &CardId,
    (x, y, end): (u16, u16, u16),
    columns: AgentRowColumns,
) {
    if columns.hp == 0 {
        return;
    }
    let glyphs = ui.design().glyphs();
    let (bar, gold) = ledger::row_vitals(view, ui, card);
    for (pieces, at, room) in [
        (bar, x + columns.hp_x(), columns.hp - 1),
        (gold, x + columns.gold_x(), columns.gold - 1),
    ] {
        let mut cursor = at;
        let mut left = room;
        for (text, style) in pieces {
            put_in(buf, (cursor, y, end), &text, left, style, glyphs);
            let used = cell_width(&text).min(left);
            cursor = cursor.saturating_add(used);
            left -= used;
        }
    }
}

/// The pieces of a grown second line: text and the style it is drawn in.
type StyledPieces = [(String, Style)];

/// Draws a grown row's second line at `(x, y)`: `indent` blanks — the row's lead, so the line
/// reads under its title — then `pieces` joined by the tier's [`Structure::Separator`], then the
/// ledger's `vitals` (ADR-0051), cut at the row's right edge `end` with the truncation mark.
///
/// Today's pieces and all three vitals when they fit. Otherwise `… I` (ascii `... I`) is **reserved
/// first** at the right edge: today's pieces are laid out in what is left (a long worktree name, a
/// long reason or a badge word is cut before the indicator is), each vital is drawn only whole — a
/// later, shorter one may still take room an earlier one did not fit — and the indicator follows,
/// so a left-out vital is always discoverable. A quiet row has no vitals and never reaches here.
fn draw_second_line(
    buf: &mut Buffer,
    ui: &UiState,
    at: (u16, u16, u16),
    indent: u16,
    (pieces, vitals, reserve): (&StyledPieces, &StyledPieces, bool),
) {
    let (x, y, end) = at;
    let width = end.saturating_sub(x);
    let sep = ui.design().glyphs().structure(Structure::Separator);
    let sep_width = cell_width(sep);
    let dim = Style::default().fg(ui.design().theme().color(RoleName::TextDim));
    let start = x.saturating_add(indent);
    let room = end.saturating_sub(start);
    let joined = |parts: &[(String, Style)]| -> u16 {
        parts
            .iter()
            .map(|(text, _)| cell_width(text))
            .sum::<u16>()
            .saturating_add(
                sep_width.saturating_mul(u16::try_from(parts.len().saturating_sub(1)).unwrap_or(0)),
            )
    };
    let vitals_width: u16 = vitals
        .iter()
        .map(|(text, _)| sep_width.saturating_add(cell_width(text)))
        .sum();
    let everything_fits = joined(pieces).saturating_add(vitals_width) <= room;
    let more = more_vitals(ui.design().glyphs());
    let reserved = if reserve {
        vitals_width
    } else {
        sep_width.saturating_add(cell_width(more))
    };
    // Nothing can be reserved on a row narrower than the indicator: `put`'s clip applies to it.
    let pieces_end = if everything_fits || room < reserved {
        end
    } else {
        end - reserved
    };
    let mut cursor = start;
    let glyphs = ui.design().glyphs();
    for (index, (piece, style)) in pieces.iter().enumerate() {
        if index > 0 {
            put_in(buf, (cursor, y, pieces_end), sep, width, dim, glyphs);
            cursor = cursor.saturating_add(sep_width);
        }
        put_in(buf, (cursor, y, pieces_end), piece, width, *style, glyphs);
        cursor = cursor.saturating_add(cell_width(piece));
    }
    let mut drawn_all = true;
    let mut cursor = cursor.min(pieces_end);
    for (text, style) in vitals {
        let need = sep_width.saturating_add(cell_width(text));
        let limit = if reserve { end } else { pieces_end };
        if everything_fits || cursor.saturating_add(need) <= limit {
            put_in(buf, (cursor, y, end), sep, width, dim, glyphs);
            put_in(
                buf,
                (cursor + sep_width, y, end),
                text,
                width,
                *style,
                glyphs,
            );
            cursor = cursor.saturating_add(need);
        } else {
            drawn_all = false;
        }
    }
    if !drawn_all {
        put_in(buf, (cursor, y, end), sep, width, dim, glyphs);
        put_in(buf, (cursor + sep_width, y, end), more, width, dim, glyphs);
    }
}

/// What a second line says when a vital did not fit: `… I`, pointing at the info overlay that
/// shows every fact; `... I` in the ascii tier.
fn more_vitals(glyphs: Glyphs) -> &'static str {
    match glyphs.tier() {
        GlyphTier::Ascii => "... I",
        GlyphTier::Unicode | GlyphTier::NerdFont => "\u{2026} I",
    }
}

/// Where an overlay's body sits within its content `area`, and which row (if any) the key line
/// is drawn on — the layout table below, computed once so `overlay_chrome` and mouse
/// hit-testing (an overlay click has to know where the body starts before it can say which row
/// of it was clicked) cannot disagree about where the body is.
///
/// Chrome gives way before content as the area shrinks — the blank separators first, then the key
/// line — so the body keeps at least one row for as long as any row is left. That is why a
/// four-row search overlay still shows the line you are typing into.
///
/// | Rows below the title | Layout |
/// |---|---|
/// | 0 | title only, empty body |
/// | 1 | body (1) |
/// | 2 | body (1), keys |
/// | 3 | body (2), keys |
/// | n ≥ 4 | blank, body (n−3), blank, keys |
#[must_use]
pub fn overlay_layout(area: Rect) -> (Rect, Option<u16>) {
    if area.width == 0 || area.height == 0 {
        return (Rect::new(area.x, area.y, 0, 0), None);
    }
    let remaining = area.height - 1;
    let (body_top, body_height, keys_row) = match remaining {
        0 => (area.y + 1, 0, None),
        1 => (area.y + 1, 1, None),
        2 => (area.y + 1, 1, Some(area.y + 2)),
        3 => (area.y + 1, 2, Some(area.y + 3)),
        _ => (area.y + 2, remaining - 3, Some(area.y + remaining)),
    };
    (
        Rect::new(area.x, body_top, area.width, body_height),
        keys_row,
    )
}

/// Draws an overlay's title and key line, and returns the `Rect` its body may draw into.
///
/// The layout itself is [`overlay_layout`]; this adds the two lines of chrome that layout leaves
/// room for.
///
/// `danger` is `Some(theme)` for exactly one caller, [`draw_confirm`]'s own danger surface
/// (`design/README.md` rule 8: "the danger bar — its own line, never a Card's" — one of the four
/// things allowed to set a background): the title row is filled full-width in `role.danger`
/// under `text.inverse`, [`Buffer::set_style`]'s field-by-field patching leaving it in place once
/// [`Buffer::set_string`] draws the title text over it with an `fg`-only [`Style`]. Every other
/// overlay passes `None` and gets the plain title row it always has.
fn overlay_chrome(
    buf: &mut Buffer,
    area: Rect,
    title: &str,
    keys: &str,
    danger: Option<&Theme>,
) -> Rect {
    if area.width == 0 || area.height == 0 {
        return Rect::new(area.x, area.y, 0, 0);
    }
    let title_style = match danger {
        Some(theme) => {
            buf.set_style(
                Rect::new(area.x, area.y, area.width, 1),
                Style::default().bg(theme.color(RoleName::RoleDanger)),
            );
            Style::default().fg(theme.color(RoleName::TextInverse))
        }
        None => Style::default(),
    };
    buf.set_string(area.x, area.y, truncate(title, area.width), title_style);

    let (body, keys_row) = overlay_layout(area);
    if let Some(row) = keys_row {
        buf.set_string(area.x, row, truncate(keys, area.width), Style::default());
    }
    body
}

/// The icon that marks a footer notice, by severity — one call into the tiered glyph table
/// ([`Glyphs::structure`]), not a literal.
///
/// QA round 2: this used to hardcode `"\u{2717}"` for [`NoticeSeverity::Failed`] outside the
/// glyph system entirely — the one undocumented ascii-tier leak, verified drawing that mark on
/// screen even under `tier = "ascii"`. [`NoticeSeverity::Degraded`]'s `!` was never wrong (it is
/// already 7-bit, so there was nothing for a tier to change), but it moves into the same table so
/// the footer's two notice markers live in exactly one place between them, both covered by the
/// same width, uniqueness, and ascii-7-bit tests as every other glyph.
const fn notice_marker(glyphs: Glyphs, severity: NoticeSeverity) -> &'static str {
    match severity {
        NoticeSeverity::Degraded => glyphs.structure(Structure::NoticeDegraded),
        NoticeSeverity::Failed => glyphs.structure(Structure::NoticeFailed),
    }
}

/// The badge that says degradation exists at all, or `None` when nothing is degraded.
///
/// The most severe notice's marker, plus the count when there is more than one. Its claim is
/// narrow and always true: *there are notices, press `!`*. It says nothing about the text beside
/// it, which is why it can sit next to a flash without either misreading the other.
fn notice_badge(glyphs: Glyphs, notices: &Notices) -> Option<String> {
    let marker = notice_marker(glyphs, notices.most_severe()?.severity);
    let count = notices.items.len();
    Some(if count > 1 {
        format!("{marker}{count}")
    } else {
        marker.to_owned()
    })
}

/// The footer's whole message, unwrapped and in both of its forms: the notice badge whenever
/// there are notices, then the text.
///
/// The text is the flash if there is one, else the armed clause while a Card is armed
/// ([`armed_footer_message`]), else the most severe notice's summary, else [`FOOTER_HINT`]. The
/// badge is **not** part of that precedence — it is always there while its cause is, so an action
/// message can never hide a live degradation, and it comes first so that wrapping or truncating a
/// long flash cannot push it off the first line. It prefixes *both* forms
/// ([`FooterMessage::prefixed`]), so which form the width picks can never decide whether a live
/// degradation is announced.
///
/// **While a Card is armed the footer says so** (Arc 17 follow-up): a notice no longer takes the
/// armed clause's place — its badge stands in front of it — because an arming nobody can see casts
/// the agent into whichever pane next takes the focus. The one message that outranks it is a
/// flash, and only a flash raised *after* the arming: arming clears a stale one
/// ([`UiState::arm`]), and the next key or click retires the new one
/// ([`crate::input::handle_key`]), so the armed clause is back one gesture later.
///
/// A notice summary and [`FOOTER_HINT`] are [`FooterMessage::same`]: both are already written for
/// a narrow footer (`Notice::summary`'s own contract, "one short line"), so there is nothing for
/// either to shed and inventing a shorter spelling here would be this crate rewording a message it
/// did not compose.
fn footer_message(view: &UiView<'_>, ui: &UiState) -> FooterMessage {
    let text = if let Some(flash) = ui.flash() {
        flash.text.clone()
    } else if let Some(sweep) = sweep_footer_message(view, ui) {
        sweep
    } else if let Some(armed) = ui.armed() {
        armed_footer_message(ui.words(), armed)
    } else if let Some(notice) = view.notices.most_severe() {
        FooterMessage::same(notice.summary.clone())
    } else {
        FooterMessage::same(FOOTER_HINT.to_owned())
    };
    match notice_badge(ui.design().glyphs(), view.notices) {
        Some(badge) => text.prefixed(&format!("{badge} ")),
        None => text,
    }
}

/// The footer while the list is in sweep and no flash outranks it (`ADR-0045`): the project, how
/// many boxes are checked, and the three keys — `sweep {project}: {k} checked · space check · enter
/// delete · esc leave`, compact `{k} checked · space · enter · esc`; one wording in both
/// vocabularies.
fn sweep_footer_message(view: &UiView<'_>, ui: &UiState) -> Option<FooterMessage> {
    let sweep = ui.sweep()?;
    let crypt = view
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == sweep.crypt)?;
    let checked = crypt
        .chambers
        .iter()
        .filter(|chamber| {
            matches!(
                crate::input::swept_mark(ui, view, &chamber.id),
                Some((SweepMark::Checked, _))
            )
        })
        .count();
    let project = agentlemancer_core::domain::InertText::from_untrusted(&crypt_title(crypt));
    // The immersive ascii tier brackets the keys, one word each, so a cap is the whole `[key]`.
    let key = |name: &str| {
        if ui.immersive() && ui.design().glyphs().tier() == GlyphTier::Ascii {
            format!("[{name}]")
        } else {
            name.to_owned()
        }
    };
    let (space, enter, esc) = (key("space"), key("enter"), key("esc"));
    Some(FooterMessage::tiered(
        format!(
            "sweep {}: {checked} checked · {space} check · {enter} delete · {esc} leave",
            project.as_str()
        ),
        format!("{checked} checked · {space} · {enter} · {esc}"),
    ))
}

/// Whether the footer's text is the armed clause this frame: a Card is armed and no flash raised
/// since outranks it ([`footer_message`]'s precedence).
fn armed_clause_shown(ui: &UiState) -> bool {
    ui.armed().is_some() && ui.flash().is_none()
}

/// The armed clause, above notices and Spell status and below a flash raised since.
///
/// The Finder banner's own words — [`Term::Armed`] with the already-scrubbed name from
/// [`Armed::title`] — in both footer forms, so the two-click gesture is visible on the bare
/// sidebar exactly as it is in the Finder (D2, A6). An armed worktree's name is its
/// [`armed_chamber_label`], `armed ψ <short>` or `armed ⌂ <project>` (Arc 18). Nothing
/// here has a clause to shed: a name, cut, stops naming what is armed, so both forms carry the
/// same sentence and `wrap_footer_message` spends only *that* if even it does not fit.
fn armed_footer_message(words: Words, armed: &Armed) -> FooterMessage {
    let sentence = format!("{} {}", Term::Armed.display(words), armed.title());
    FooterMessage::same(sentence)
}

/// The greatest number of lines the footer will wrap to before it starts truncating instead of
/// growing further.
///
/// Bounded so a long refusal's remedy — the whole point of a remedy-bearing refusal — gets real
/// room to read, without letting one long message threaten to swallow the entire list viewport
/// underneath it (`draw`'s own doc, "The last line is always the footer").
///
/// **Three lines is the budget, and it is not what gives way when a message does not fit**: the
/// *message* does, to the shorter form its own composing site wrote for exactly this
/// ([`wrap_footer_message`]). Growing this number instead would buy one more message's remedy at
/// the cost of a list row on every frame, including the frames with nothing to say.
pub const FOOTER_MAX_LINES: u16 = 3;

/// The frame width from which the footer's second line is a tip (ADR-0054).
pub const TIP_MIN_WIDTH: u16 = 92;

/// The ordinary keys' line in the immersive footer, in the tier's spelling: the words of
/// [`FOOTER_HINT`], the ascii tier bracketing each key.
const FOOTER_HINT_ASCII: &str = "[j/k] move  [?] keys  [q] quit";

/// Which words of a clause are keys, drawn as caps (ADR-0054): by ordinal from the start (the
/// resting hint) or from the end (the sweep's clause, whose leading words hold an inert project
/// name of any word count).
#[derive(Debug, Clone, Copy)]
enum CapWords {
    /// Prose from its producer: never parsed for keys.
    None,
    /// These word ordinals counted from the clause's first word.
    FromStart(&'static [usize]),
    /// These word ordinals counted from the clause's last word: the full form's, then the compact
    /// form's (the two spell the keys at different distances from the end).
    FromEnd(&'static [usize], &'static [usize]),
}

/// The footer's text and its caps: [`footer_lines`] and the cell ranges of the keys drawn as caps,
/// one list per line. Computed once per frame for the draw and the click routing alike.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FooterPlan {
    /// The wrapped lines: the footer's rows, each already cut to [`Self::left`] cells.
    pub lines: Vec<String>,
    /// The cells of each line's caps, parallel to [`Self::lines`].
    pub caps: Vec<Vec<std::ops::Range<u16>>>,
    /// The left column's width: the frame's with no bar, else what the bar leaves it (ADR-0058).
    pub left: u16,
    /// The Spell bar, positioned relative to the footer's first row; `None` with no bar.
    pub bar: Option<crate::spell_bar::SpellBar>,
}

/// The cell ranges of the words of `lines` — one clause, already wrapped — that `caps` names.
fn cap_ranges(lines: &[String], caps: CapWords, compact: bool) -> Vec<Vec<std::ops::Range<u16>>> {
    let words: Vec<Vec<(u16, u16)>> = lines
        .iter()
        .map(|line| {
            let mut found = Vec::new();
            let mut column: u16 = 0;
            let mut start: Option<u16> = None;
            for ch in line.chars().chain(std::iter::once(' ')) {
                if ch.is_whitespace() {
                    if let Some(from) = start.take() {
                        found.push((from, column));
                    }
                } else if start.is_none() {
                    start = Some(column);
                }
                column = column.saturating_add(cell_width(ch.encode_utf8(&mut [0; 4])));
            }
            found
        })
        .collect();
    let total: usize = words.iter().map(Vec::len).sum();
    let mut index = 0_usize;
    words
        .into_iter()
        .map(|line| {
            line.into_iter()
                .filter_map(|(from, to)| {
                    let at = index;
                    index += 1;
                    let wanted = match caps {
                        CapWords::None => false,
                        CapWords::FromStart(set) => set.contains(&at),
                        CapWords::FromEnd(full, short) => {
                            (if compact { short } else { full }).contains(&(total - 1 - at))
                        }
                    };
                    wanted.then_some(from..to)
                })
                .collect()
        })
        .collect()
}

/// The footer's lines this frame, already wrapped to `width` — the one computation
/// [`draw`] and [`crate::input::handle_mouse`]'s click routing both call, so the list viewport
/// they lay out around it can never disagree about how tall the footer turned out to be (module
/// doc, "Shared with mouse hit-testing"). `pub` (not `pub(crate)`) so a test can assert the same
/// agreement from outside the crate, the way `tests/mouse.rs` does.
#[must_use]
pub fn footer_lines(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<String> {
    footer_plan(view, ui, width, ui.frame_size().map(|(_, height)| height)).lines
}

/// [`footer_lines`] with the caps: plain's footer is today's, one clause in one slot; the
/// immersive footer is a **stack** (ADR-0054) — the notice, progress, armed guidance and
/// the flash, each on its own line in this order, then the keys as caps, then a tip.
pub(crate) fn footer_plan(
    view: &UiView<'_>,
    ui: &UiState,
    width: u16,
    rows: Option<u16>,
) -> FooterPlan {
    footer_plan_in(view, ui, width, rows, false)
}

/// [`footer_plan`], `bare` saying to plan the footer of the list **uncovered**: what the list
/// beneath an open overlay last drew its rows around (the ledger's demand reads it), tip line
/// included.
///
/// `rows` is the frame's height when known: the Spell bar is drawn only while the frame keeps
/// [`crate::spell_bar::MIN_CONTENT_ROWS`] content rows (ADR-0058).
pub(crate) fn footer_plan_in(
    view: &UiView<'_>,
    ui: &UiState,
    width: u16,
    rows: Option<u16>,
    bare: bool,
) -> FooterPlan {
    if !ui.immersive() || width == 0 {
        let lines = today_footer_lines(view, ui, width);
        let caps = vec![Vec::new(); lines.len()];
        return FooterPlan {
            lines,
            caps,
            left: width,
            bar: None,
        };
    }
    spell_bar::spell_bar_plan(view, ui, width, rows, bare)
        .unwrap_or_else(|| immersive_stack_plan(view, ui, width, bare))
}

/// The immersive footer's clauses in a fixed order — the notice (with its badge), the sweep, the
/// progress report, the armed Card, the flash — each with the words of it that are keys.
fn footer_clauses(view: &UiView<'_>, ui: &UiState) -> Vec<(FooterMessage, CapWords)> {
    let glyphs = ui.design().glyphs();
    let mut clauses: Vec<(FooterMessage, CapWords)> = Vec::new();
    if let Some(notice) = view.notices.most_severe() {
        let mut message = FooterMessage::same(notice.summary.clone());
        if let Some(badge) = notice_badge(glyphs, view.notices) {
            message = message.prefixed(&format!("{badge} "));
        }
        clauses.push((message, CapWords::None));
    }
    if let Some(sweep) = sweep_footer_message(view, ui) {
        clauses.push((sweep, CapWords::FromEnd(SWEEP_CAPS, SWEEP_CAPS_COMPACT)));
    }
    if let Some(flash) = ui.progress_flash() {
        clauses.push((flash.text.clone(), CapWords::None));
    }
    if let Some(armed) = ui.armed() {
        clauses.push((armed_footer_message(ui.words(), armed), CapWords::None));
    }
    if let Some(flash) = ui.flash() {
        clauses.push((flash.text.clone(), CapWords::None));
    }
    clauses
}

/// The immersive footer with no bar: today's stack of clauses, the keys line while fewer than
/// `keys_until` lines exist, then a tip.
fn immersive_stack_plan(view: &UiView<'_>, ui: &UiState, width: u16, bare: bool) -> FooterPlan {
    let glyphs = ui.design().glyphs();
    let ascii = glyphs.tier() == GlyphTier::Ascii;
    let clauses = footer_clauses(view, ui);
    let spell = if armed_clause_shown(ui) {
        None
    } else {
        crate::spellbook::spell_footer_line(ui.spell_footer(), ui.words(), glyphs, width)
    };
    let (clause_count, spell_lines) = (clauses.len(), usize::from(spell.is_some()));
    let mut lines: Vec<String> = Vec::new();
    let mut caps: Vec<Vec<std::ops::Range<u16>>> = Vec::new();
    if clause_count == 1 && spell.is_none() {
        // One clause alone is exactly today's footer.
        let (message, cap_words) = &clauses[0];
        lines = wrap_footer_message(message, width);
        let compact = wrap_words(&message.full, width).len() > usize::from(FOOTER_MAX_LINES);
        caps = cap_ranges(&lines, *cap_words, compact);
    } else if clause_count > 0 {
        let budget = usize::from(FOOTER_MAX_LINES)
            .saturating_sub(spell_lines)
            .max(clause_count);
        let mut spare = budget - clause_count;
        let mut stacked: Vec<Vec<String>> = vec![Vec::new(); clause_count];
        // The spare lines go to the clauses in the reverse order: the flash first.
        let mut compacts = vec![false; clause_count];
        for index in (0..clause_count).rev() {
            let room = 1 + spare;
            let wrapped = wrap_footer_message_to(
                &clauses[index].0,
                width,
                u16::try_from(room).unwrap_or(FOOTER_MAX_LINES),
            );
            compacts[index] = wrap_words(&clauses[index].0.full, width).len() > room;
            spare = spare.saturating_sub(wrapped.len().saturating_sub(1));
            stacked[index] = wrapped;
        }
        for (((_, cap_words), clause_lines), compact) in clauses.iter().zip(stacked).zip(compacts) {
            caps.extend(cap_ranges(&clause_lines, *cap_words, compact));
            lines.extend(clause_lines);
        }
    }
    let keys_until = if width >= TIP_MIN_WIDTH { 2 } else { 1 };
    if clause_count == 0 && spell.is_some() {
        // Nothing but a Spell's status to say: the keys stay first, the Spell's line after them, as
        // today's footer has it.
        let hint = if ascii {
            FOOTER_HINT_ASCII
        } else {
            FOOTER_HINT
        };
        caps.extend(cap_ranges(
            &[hint.to_owned()],
            CapWords::FromStart(HINT_CAPS),
            false,
        ));
        lines.push(hint.to_owned());
    }
    if let Some(spell) = &spell {
        lines.push(spell.clone());
        caps.push(Vec::new());
    }
    if lines.len() < keys_until {
        let hint = if ascii {
            FOOTER_HINT_ASCII
        } else {
            FOOTER_HINT
        };
        caps.extend(cap_ranges(
            &[hint.to_owned()],
            CapWords::FromStart(HINT_CAPS),
            false,
        ));
        lines.push(hint.to_owned());
    }
    if width >= TIP_MIN_WIDTH && lines.len() < 2 && (bare || matches!(ui.overlay(), Overlay::None))
    {
        let tips = eligible_tips(view, ui);
        if !tips.is_empty() {
            let tip = tips[usize::try_from(ui.tip_turns()).unwrap_or(0) % tips.len()];
            let text = format!("{} tip: {}", glyphs.motion(Motion::Tip), tip.words());
            lines.push(truncate_in(&text, width, glyphs));
            caps.push(Vec::new());
        }
    }
    FooterPlan {
        lines,
        caps,
        left: width,
        bar: None,
    }
}

/// The ordinals of the resting hint's keys (`j/k`, `?`, `q`), from its first word.
const HINT_CAPS: &[usize] = &[0, 2, 4];

/// The ordinals of the sweep clause's keys (`esc`, `enter`, `space`), from its last word, in the
/// full form; the compact form's (`esc` 0, `enter` 2, `space` 4) are named by [`SWEEP_CAPS_COMPACT`].
const SWEEP_CAPS: &[usize] = &[1, 4, 7];

/// The sweep's compact form's key ordinals, from its last word.
const SWEEP_CAPS_COMPACT: &[usize] = &[0, 2, 4];

/// The tips this selection can use right now, in [`Tip::ALL`]'s order, **decided by the key itself
/// on a clone** of the UI (`UiState: Clone`): `space` must yield a fold, `enter` a Jump to a Card
/// with a pane, `I` an open info overlay — so a tip never promises what its key does not do.
#[must_use]
pub fn eligible_tips(view: &UiView<'_>, ui: &UiState) -> Vec<Tip> {
    use crate::input::{KeyOutcome, handle_key};
    use agentlemancer_core::plan::Intent;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    Tip::ALL
        .into_iter()
        .filter(|tip| {
            // A clone with no frame size: asking a key what it would do must not lay a frame out
            // (which would ask the footer, which asks this).
            let mut probe = ui.clone();
            probe.forget_frame_size();
            probe.forget_overlay();
            match tip {
                Tip::Fold => matches!(
                    handle_key(
                        KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                        &mut probe,
                        view
                    ),
                    KeyOutcome::Act(Intent::SetFold { .. })
                ),
                Tip::Jump => match handle_key(
                    KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                    &mut probe,
                    view,
                ) {
                    KeyOutcome::Act(Intent::Jump { card }) => view
                        .derived
                        .cards
                        .iter()
                        .any(|found| found.id == card && found.pane.is_some()),
                    _ => false,
                },
                Tip::Info => {
                    let _ = handle_key(
                        KeyEvent::new(KeyCode::Char('I'), KeyModifiers::NONE),
                        &mut probe,
                        view,
                    );
                    matches!(probe.overlay(), Overlay::Info { .. })
                }
            }
        })
        .collect()
}

/// Today's footer: the one message the precedence of [`footer_message`] picks, wrapped, and the
/// Spell clause one bounded line after it.
fn today_footer_lines(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<String> {
    let ordinary = footer_message(view, ui);
    let Some(spell) = crate::spellbook::spell_footer_line(
        ui.spell_footer(),
        ui.words(),
        ui.design().glyphs(),
        width,
    ) else {
        return wrap_footer_message(&ordinary, width);
    };
    if width == 0 {
        return vec![String::new()];
    }
    // **The armed clause outranks Spell status** (D2, A6): what the user is doing now beats what
    // runs in the background, so while the armed clause is the ordinary message the Spell clause
    // is not drawn at all — notices or not, since the notice badge rides in front of the clause.
    // A flash raised since the arming is the ordinary message instead, and the Spell clause comes
    // back with it (`ADR-0023`).
    if armed_clause_shown(ui) {
        return wrap_footer_message(&ordinary, width);
    }

    // Spell status is persistent but lower priority than the ordinary remedy/news message. Give
    // it one bounded row so neither fact can truncate the other out of existence.
    let mut lines = wrap_footer_message_to(&ordinary, width, FOOTER_MAX_LINES.saturating_sub(1));
    lines.push(spell);
    lines
}

fn wrap_footer_message_to(message: &FooterMessage, width: u16, max_lines: u16) -> Vec<String> {
    if width == 0 || max_lines == 0 {
        return Vec::new();
    }
    let full = wrap_words(&message.full, width);
    if full.len() <= usize::from(max_lines) {
        return full;
    }
    let compact = wrap_words(&message.compact, width);
    let limit = usize::from(max_lines);
    if compact.len() <= limit {
        return compact;
    }
    if limit == 1 {
        return vec![truncate(&message.compact, width)];
    }

    // Compact prose orders identity first and its remedy/news last. If even that form needs more
    // rows, spend the middle explanation rather than either load-bearing edge.
    let mut bounded = compact[..limit - 1].to_vec();
    if let Some(last_kept) = bounded.last_mut() {
        last_kept.push_str(&" ".repeat(usize::from(width).saturating_add(1)));
        *last_kept = truncate(last_kept, width);
    }
    if let Some(last) = compact.last() {
        bounded.push(last.clone());
    }
    bounded
}

/// Wraps the **longest form of `message` that actually fits** [`FOOTER_MAX_LINES`] lines of
/// `width` — the footer's remedy-first budget (`ADR-0007`, [`FooterMessage`]).
///
/// [`FooterMessage::full`] whenever it wraps whole; otherwise [`FooterMessage::compact`], which
/// says less so that the clause that matters — the remedy on a refusal, the news on a success —
/// is inside the budget rather than past its truncation mark. If even the compact form overflows
/// (a Session title longer than the whole footer, say), it is cut by [`wrap_footer`] exactly as
/// before and *visibly*, with the mark: this chooses which sentence to show, and never invents a
/// shorter one.
///
/// The decision is a **measurement**, not a width threshold: the same greedy wrap the footer
/// draws with decides it, so "it fits" cannot mean one thing here and another two lines later.
///
/// `pub` for the same reason [`footer_lines`] is, and for one more: it is how a composing site in
/// another crate — `agentlemancer`'s `execute`, which writes the success lines — pins that its own two
/// forms degrade in the intended order at a given width, without building a whole `UiView` to ask.
#[must_use]
pub fn wrap_footer_message(message: &FooterMessage, width: u16) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    let full = wrap_words(&message.full, width);
    if full.len() <= usize::from(FOOTER_MAX_LINES) {
        return full;
    }
    wrap_footer(&message.compact, width)
}

/// Word-wraps `text` to `width` cells, never producing more than [`FOOTER_MAX_LINES`] lines.
///
/// Wraps at word boundaries ([`str::split_whitespace`]), greedily. If the text still does not
/// fit in [`FOOTER_MAX_LINES`] lines, the last line is cut with [`Structure::Truncate`] —
/// [`truncate`]'s own promise, extended from one line to a bounded handful: `…` appears **only**
/// when content is actually left over, never on a message that happened to fill the last line
/// exactly.
///
/// A single "word" wider than `width` on its own (an unbroken path, say) is hard-broken across
/// lines of its own via `split_at_width` rather than overflowing one — display-width aware
/// (`cell_width`) and char-boundary safe, so this can never panic or split a multi-cell
/// grapheme, the same guarantee [`truncate`] makes.
///
/// Always returns at least one line (possibly empty), including for `width == 0` or empty
/// `text`, so a caller never special-cases "the footer drew nothing".
#[must_use]
pub fn wrap_footer(text: &str, width: u16) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    let mut lines = wrap_words(text, width);
    let max_lines = usize::from(FOOTER_MAX_LINES);
    if lines.len() > max_lines {
        // Re-join whatever did not fit and let `truncate` do the one-line ellipsis it already
        // knows how to do correctly, rather than reimplementing that logic here.
        let overflow = lines[max_lines - 1..].join(" ");
        lines.truncate(max_lines - 1);
        lines.push(truncate(&overflow, width));
    }
    lines
}

/// Word-wraps `text` to `width` cells with **no cap and no truncation** — [`wrap_footer`]'s first
/// half, split out so that "does this form fit in [`FOOTER_MAX_LINES`]?" is answered by counting
/// the lines the footer would actually draw ([`wrap_footer_message`]) rather than by a second,
/// approximate measurement that could disagree with the wrap.
///
/// Same guarantees as [`wrap_footer`] otherwise: word boundaries, a hard break for a word wider
/// than the pane, and at least one line for any input.
pub(crate) fn wrap_words(text: &str, width: u16) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    // The common case — the resting hint, a short flash, a one-notice summary — already fits.
    // Returned verbatim rather than run through the word splitter below, which only knows single
    // spaces: `FOOTER_HINT`'s own double spaces between key groups are meaningful and must
    // survive a frame that never needed to wrap at all.
    if cell_width(text) <= width {
        return vec![text.to_owned()];
    }

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_width: u16 = 0;

    for word in text.split_whitespace() {
        let word_width = cell_width(word);
        if word_width > width {
            // Wider than a whole empty line: flush what we have, then hard-break the word itself
            // across as many lines as it takes.
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                current_width = 0;
            }
            let mut rest = word;
            while !rest.is_empty() {
                let (chunk, tail) = split_at_width(rest, width);
                lines.push(chunk);
                rest = tail;
            }
            continue;
        }
        let needed = word_width + u16::from(!current.is_empty());
        if current_width.saturating_add(needed) <= width {
            if !current.is_empty() {
                current.push(' ');
                current_width += 1;
            }
            current.push_str(word);
            current_width += word_width;
        } else {
            lines.push(std::mem::take(&mut current));
            word.clone_into(&mut current);
            current_width = word_width;
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// Splits the longest whole-character prefix of `s` that fits in `width` cells off as its own
/// `String`, returning it alongside the remaining `&str` — [`wrap_footer`]'s hard break for a
/// single word wider than the pane. Char-boundary safe like [`truncate`]'s own walk, and always
/// makes progress (takes at least one character) even when that one character alone is wider
/// than `width`, so a caller looping on the remainder can never spin forever.
fn split_at_width(s: &str, width: u16) -> (String, &str) {
    let mut used: u16 = 0;
    let mut end = 0;
    for (index, ch) in s.char_indices() {
        let mut buf = [0_u8; 4];
        let w = cell_width(ch.encode_utf8(&mut buf));
        let Some(next_used) = used.checked_add(w) else {
            break;
        };
        if next_used > width && end > 0 {
            break;
        }
        used = next_used;
        end = index + ch.len_utf8();
        if next_used >= width {
            break;
        }
    }
    (s[..end].to_owned(), &s[end..])
}

/// Draws the always-visible footer, over whatever else was drawn this frame — one already-wrapped
/// line per row of the footer's area, from [`footer_lines`]. In immersive the resting keys are
/// caps (`text.inverse` on `text.dim`) with their labels `text.dim`, the sweep's keys are caps too,
/// and a tip is dim italic; plain is today's plain text.
fn draw_footer(buf: &mut Buffer, ui: &UiState, layout: &FrameLayout) {
    let area = layout.footer;
    if area.width == 0 || area.height == 0 {
        return;
    }
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let cap = Style::default()
        .fg(theme.color(RoleName::TextInverse))
        .bg(theme.color(RoleName::TextDim));
    let tip_mark = ui.design().glyphs().motion(Motion::Tip);
    for (offset, line) in layout
        .footer_lines
        .iter()
        .take(usize::from(area.height))
        .enumerate()
    {
        let y = area.y + u16::try_from(offset).unwrap_or(0);
        let text = truncate(line, layout.footer_left.min(area.width));
        let style = if !ui.immersive() {
            Style::default()
        } else if line.starts_with(&format!("{tip_mark} tip: ")) {
            dim.add_modifier(Modifier::ITALIC)
        } else if line == FOOTER_HINT || line == FOOTER_HINT_ASCII {
            dim
        } else {
            Style::default()
        };
        buf.set_string(area.x, y, text, style);
        for range in layout.footer_caps.get(offset).into_iter().flatten() {
            let width = range.end.saturating_sub(range.start);
            if range.end > layout.footer_left.min(area.width) {
                continue;
            }
            buf.set_style(Rect::new(area.x + range.start, y, width, 1), cap);
        }
    }
    if let Some(bar) = &layout.spell_bar {
        spell_bar::draw_spell_bar(buf, ui, bar);
    }
}

/// Fits `text` into `max_cells` display columns.
///
/// Returns `text` unchanged when it already fits. Otherwise the longest prefix whose width
/// leaves room for [`Structure::Truncate`]'s mark, plus that mark — so the
/// result is *always* exactly `max_cells` wide or less, and always visibly truncated. `max_cells
/// == 0` yields an empty string; `max_cells == 1` yields the mark alone.
///
/// Width is display width, not `char` count: a CJK title is two cells per character, and
/// counting `char`s would overflow the pane by a factor of two. The measurement is ratatui's own
/// ([`Span::width`](ratatui::text::Span::width)), so the renderer and this function cannot
/// disagree about what fits.
///
/// Never splits a `char`, and never a multi-cell *character* — a CJK ideograph or a lone emoji is
/// kept or dropped whole. It **can** split a multi-`char` grapheme cluster, because it measures and
/// steps by `char`: a ZWJ emoji sequence whose tail does not fit is cut mid-cluster and the
/// leading `char`s render on their own. That is cosmetic (the result is still within budget and
/// still valid UTF-8) and is stated rather than fixed, since fixing it means a grapheme-
/// segmentation dependency — a decision for a human, not this function (Boring Tech First).
///
/// **Spelled at [`Structure::Truncate`]'s default tier, not the live [`Glyphs`].** This is the one
/// place `ADR-0014`'s theming sweep stops short: `truncate` is `pub`, called from dozens of sites
/// throughout this module (many of them pure, with no [`Glyphs`] in hand), and its own unit tests
/// (`tests/render.rs`) pin the two-argument signature and the literal mark — threading a tier
/// through it is a signature change this wave's "never touch a test" rule does not license.
/// [`Structure::tier_default`]'s own doc names this as its one caller besides the density test.
#[must_use]
pub fn truncate(text: &str, max_cells: u16) -> String {
    truncate_with_mark(text, max_cells, Structure::Truncate.tier_default())
}

/// [`truncate`] with `glyphs`' own truncation mark (`…`, ascii `~`) — for the surfaces Arc 17
/// drew new (the detail pane's title, its clipped facts, the preview's header; R20 keeps
/// the list on the default mark until the list's truncation is made tier-aware).
#[must_use]
pub(crate) fn truncate_in(text: &str, max_cells: u16, glyphs: Glyphs) -> String {
    truncate_with_mark(text, max_cells, glyphs.structure(Structure::Truncate))
}

/// The cut both [`truncate`] and [`truncate_in`] make, ending with `mark` (one cell).
fn truncate_with_mark(text: &str, max_cells: u16, mark: &str) -> String {
    if max_cells == 0 {
        return String::new();
    }
    if cell_width(text) <= max_cells {
        return text.to_owned();
    }
    if max_cells == 1 {
        return mark.to_owned();
    }

    let budget = max_cells - cell_width(mark);
    let mut result = String::new();
    let mut used: u16 = 0;
    for ch in text.chars() {
        let mut buf = [0_u8; 4];
        let width = cell_width(ch.encode_utf8(&mut buf));
        let Some(next_used) = used.checked_add(width) else {
            break;
        };
        if next_used > budget {
            break;
        }
        result.push(ch);
        used = next_used;
    }
    result.push_str(mark);
    result
}

/// One foreign string minted inert at its interpolation (`ADR-0026`).
fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

#[cfg(test)]
mod leads_tests {
    use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};

    use super::{first_visible_row_led, row_leads, visible_rows};
    use crate::state::Selection;
    use crate::view::{Row, Section};

    fn card(name: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(name.to_owned()),
        }
    }

    /// NEEDS YOU (a), WORKING (b), the divider.
    fn rows() -> Vec<Row> {
        vec![
            Row::SectionHeader {
                section: Section::NeedsYou,
                count: 1,
            },
            Row::AttentionCard {
                card: card("a"),
                section: Section::NeedsYou,
            },
            Row::SectionHeader {
                section: Section::Working,
                count: 1,
            },
            Row::AttentionCard {
                card: card("b"),
                section: Section::Working,
            },
            Row::Divider,
        ]
    }

    #[test]
    fn a_working_header_after_needs_you_and_the_divider_each_take_one_blank_line() {
        assert_eq!(row_leads(&rows()), [0, 0, 1, 0, 1]);
        // WORKING alone (NEEDS YOU empty) has no lead: there is no section before it.
        let alone = rows().split_off(2);
        assert_eq!(row_leads(&alone), [0, 0, 1]);
    }

    #[test]
    fn a_gap_takes_room_in_the_viewport_except_at_its_first_line() {
        let rows = rows();
        let (heights, leads) = (vec![1; 5], row_leads(&rows));
        let (placed, overflow, next) = visible_rows(&rows, &heights, &leads, 0, 10);
        let ys: Vec<u16> = placed.iter().map(|row| row.y).collect();
        assert_eq!((ys, overflow, next), (vec![0, 1, 3, 4, 6], false, 7));
        // Starting at the WORKING header: the gap would be the viewport's first line, so none.
        let (placed, _, _) = visible_rows(&rows, &heights, &leads, 2, 10);
        let ys: Vec<u16> = placed.iter().map(|row| row.y).collect();
        assert_eq!(ys, [0, 1, 3]);
        // A row whose gap and lines do not fit is not placed: 4 lines hold a, its header, the gap
        // and WORKING's header, and the divider's gap leaves no room for it.
        let (placed, overflow, _) = visible_rows(&rows, &heights, &leads, 0, 4);
        assert_eq!(
            placed.len(),
            2,
            "the gap before WORKING takes the last line"
        );
        assert!(overflow);
    }

    #[test]
    fn the_scroll_counts_the_gaps_between_the_rows_it_keeps_in_view() {
        let rows = rows();
        let (heights, leads) = (vec![1; 5], row_leads(&rows));
        let selected = Selection::Attention(card("b"), Section::Working);
        // b is row 3: rows 0..=3 take 5 lines with the gap, plus the divider's line.
        assert_eq!(
            first_visible_row_led(&rows, &heights, &leads, Some(&selected), 6),
            0
        );
        assert_eq!(
            first_visible_row_led(&rows, &heights, &leads, Some(&selected), 4),
            2,
            "the gap is not counted against the first row"
        );
    }
}

#[cfg(test)]
mod second_line_tests {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    use super::draw_second_line;
    use crate::state::UiState;
    use crate::theme::{Design, GlyphTier, Glyphs, PerState};

    fn line(text: &str) -> (String, Style) {
        (text.to_owned(), Style::default())
    }

    /// The tier's own cut: a second line crowded past its width draws no character outside 7-bit
    /// in the ascii tier, whichever piece or vital is the one cut, and keeps `... I`.
    #[test]
    fn a_crowded_second_line_in_ascii_cuts_with_the_ascii_mark() {
        let design = Design::new(
            crate::theme::load::built_in(),
            Glyphs::new(GlyphTier::Ascii, PerState::Distinct),
        );
        let ui = UiState::with_design(design);
        for width in [6_u16, 12, 20, 28, 36] {
            let mut buf = Buffer::empty(Rect::new(0, 0, width, 1));
            let pieces = [line("a-very-long-worktree-name"), line("a long reason")];
            let vitals = [line("Lv 12"), line("HP 87%"), line("$12.34")];
            draw_second_line(&mut buf, &ui, (0, 0, width), 2, (&pieces, &vitals, false));
            let text: String = (0..width)
                .map(|x| buf[(x, 0)].symbol().to_owned())
                .collect();
            assert!(text.is_ascii(), "width {width}: non-ascii in {text:?}");
        }
    }
}

/// `ADR-0051` (A18): under `NO_COLOR` no cell carries a colour, so crossterm — which writes nothing for a colour
/// but still wraps that nothing in an empty `ESC [ m` that resets every attribute — never separates a modifier from
/// its text. The bytes are read through a minimal SGR interpreter, never the buffer: the buffer was right, the bytes
/// were wrong.
#[cfg(test)]
mod monochrome_tests {
    use super::monochrome_pass;
    use crossterm::style::Colored;
    use ratatui::Terminal;
    use ratatui::backend::CrosstermBackend;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier, Style};

    /// A buffer of `bold red on blue` AB, `dim green on black` CD and `reverse` EF — every pair's colours differ
    /// from its left neighbour's, the shape that exposed the defect.
    fn styled(buf: &mut Buffer) {
        let bold = Style::new()
            .fg(Color::Red)
            .bg(Color::Blue)
            .add_modifier(Modifier::BOLD);
        let dim = Style::new()
            .fg(Color::Green)
            .bg(Color::Black)
            .add_modifier(Modifier::DIM);
        let reverse = Style::new()
            .fg(Color::Rgb(1, 2, 3))
            .add_modifier(Modifier::REVERSED);
        buf.set_string(0, 0, "AB", bold);
        buf.set_string(2, 0, "CD", dim);
        buf.set_string(4, 0, "EF", reverse);
    }

    #[test]
    fn the_pass_clears_every_colour_and_keeps_every_modifier() {
        let area = Rect::new(0, 0, 8, 2);
        let mut buf = Buffer::empty(area);
        styled(&mut buf);
        if let Some(cell) = buf.cell_mut((0, 0)) {
            cell.underline_color = Color::Yellow;
        }
        monochrome_pass(&mut buf, area);
        for y in 0..2 {
            for x in 0..8 {
                let Some(cell) = buf.cell((x, y)) else {
                    panic!("a cell at ({x}, {y})");
                };
                assert_eq!(
                    (cell.fg, cell.bg, cell.underline_color),
                    (Color::Reset, Color::Reset, Color::Reset),
                    "({x}, {y})"
                );
            }
        }
        let modifier = |x| buf.cell((x, 0)).map(|cell| cell.modifier);
        assert_eq!(modifier(0), Some(Modifier::BOLD));
        assert_eq!(modifier(2), Some(Modifier::DIM));
        assert_eq!(modifier(4), Some(Modifier::REVERSED));
    }

    /// The SGR state of each printed character of `bytes`: `(char, bold)`, reading `ESC [ … m` the way a terminal
    /// does — an empty parameter list is `0`, a reset.
    fn printed_bold(bytes: &[u8]) -> Vec<(char, bool)> {
        let text = String::from_utf8_lossy(bytes).into_owned();
        let mut out = Vec::new();
        let mut bold = false;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\u{1b}' {
                if c.is_ascii_alphabetic() {
                    out.push((c, bold));
                }
                continue;
            }
            if chars.peek() != Some(&'[') {
                continue;
            }
            chars.next();
            let mut params = String::new();
            let mut last = ' ';
            for next in chars.by_ref() {
                if next.is_ascii_digit() || next == ';' {
                    params.push(next);
                } else {
                    last = next;
                    break;
                }
            }
            if last != 'm' {
                continue;
            }
            // An empty parameter is `0`, so `ESC [ m` and `ESC [ ; m` both reset every attribute.
            for param in params.split(';') {
                match param {
                    "" | "0" | "22" => bold = false,
                    "1" => bold = true,
                    _ => {}
                }
            }
        }
        out
    }

    /// A byte sink the test keeps a handle on after the backend took the writer.
    #[derive(Clone, Default)]
    struct Sink(std::rc::Rc<std::cell::RefCell<Vec<u8>>>);

    impl std::io::Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Draws `styled` into a byte sink, with or without the pass, colours disabled as `NO_COLOR` does.
    fn drawn_bytes(with_pass: bool) -> Vec<u8> {
        Colored::set_ansi_color_disabled(true);
        let sink = Sink::default();
        let Ok(mut terminal) = Terminal::with_options(
            CrosstermBackend::new(sink.clone()),
            ratatui::TerminalOptions {
                viewport: ratatui::Viewport::Fixed(Rect::new(0, 0, 8, 1)),
            },
        ) else {
            panic!("a terminal over a byte sink");
        };
        let Ok(_) = terminal.draw(|frame| {
            let area = frame.area();
            styled(frame.buffer_mut());
            if with_pass {
                monochrome_pass(frame.buffer_mut(), area);
            }
        }) else {
            panic!("drawing into the sink");
        };
        Colored::set_ansi_color_disabled(false);
        sink.0.borrow().clone()
    }

    #[test]
    fn a_bold_cell_arrives_bold_at_its_text_after_the_pass_and_not_without_it() {
        let after = printed_bold(&drawn_bytes(true));
        assert!(
            after.iter().any(|(c, bold)| *c == 'A' && *bold)
                && after.iter().any(|(c, bold)| *c == 'B' && *bold),
            "the bold text is bold when it reaches the terminal: {after:?}"
        );
        for (c, bold) in &after {
            assert!(
                *bold == matches!(c, 'A' | 'B'),
                "only the bold cells are bold: {c} {bold}"
            );
        }
        // The control that proves the interpreter sees the defect: without the pass the colour differences write
        // an empty SGR after the modifier and the bold is reset before its text.
        let before = printed_bold(&drawn_bytes(false));
        assert!(
            before
                .iter()
                .any(|(c, bold)| matches!(c, 'A' | 'B') && !*bold),
            "without the pass a bold cell's bold is lost: {before:?}"
        );
    }
}
