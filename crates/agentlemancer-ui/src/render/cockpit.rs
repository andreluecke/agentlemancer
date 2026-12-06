//! The cockpit (`ADR-0033`, `ADR-0035`): one frame's whole geometry, and the detail pane drawn
//! from it.
//!
//! # One frame, one geometry (`ADR-0033`)
//!
//! [`frame_layout`] is the only place a frame is cut up: the footer at the **frame** width, the
//! content above it, the layout ([`Layout::of`]: **S** while the content is narrower than
//! [`COCKPIT_WIDTH`], **M** from there), the rows the list draws whole, and — when M reveals its
//! pane and no overlay is open — the detail pane's own rectangles, its fact lines after the
//! overflow rule and its action zones. Drawing ([`super::draw_in`]), the keyboard's on-screen
//! gate (`input`'s `on_screen_rows`, which reads [`FrameLayout::list_rows`]), the fact lane's plan
//! ([`super::planned_fact_rows`]) and mouse hit-testing ([`crate::input::handle_mouse`]) all read
//! that one value, so none of them can compute a footer, a height or a split of its own and
//! disagree with the screen.
//!
//! # S, M and the revealed pane (`ADR-0035` Y1, `ADR-0037` "No L")
//!
//! One list at every width; a wider layout only adds. **S** is the sidebar: the list over the
//! whole content area. **M** is the same list, wider, up to [`LIST_CAP`] (92) columns; past
//! that it stops growing, and once the columns right of it, less one blank, are at least
//! [`PANE_MIN`] ([`pane_width`]: from 105) they are the **detail pane** — its short form while it
//! has fewer than [`PANE_FACTS_INNER`] inner columns (below 125), the curated detail from there:
//!
//! ```text
//! x 0 .............. 91 92 93 94 ............................... width-1
//! │ the list          │  ╭ ψ feature-x ─────────────────────────────╮
//! │ (the same rows    │  │status                                    │
//! │  as S)            │  │  branch      feature-x                   │
//! │                   │  │  cells       ⬓ □ □  pushed · no PR       │
//! │                   │  │…                                         │
//! │                   │  │enter go to its pane   i info   …         │
//! │                   │  ╰──────────────────────────────────────────╯
//! └──────── footer, spanning the frame ──────────────────────────────────┘
//! ```
//!
//! The detail pane is a rounded box in `surface.rule` over its whole rectangle (`ADR-0035`): its
//! border stands where Arc 16's two-cell gutter was, so its text is as wide as it was.
//!
//! # The short form ([`PaneForm::Short`])
//!
//! The subject's title in the box's border — an agent's title, `ψ <short name>` or `⌂ <project>`
//! for a worktree, a project's name — then one fact per line, word-wrapped, no labels (the toy's
//! `detail_narrow`): an agent's state glyph and word with its age, its reason, its worktree and
//! its harness; a worktree's cells and `✎`, its cells in words one part per line, its branch and
//! every agent's glyph; a project's attention counts and its worktree count. No actions, no
//! preview, no places; with nothing selected, the box alone.
//!
//! # The facts form ([`PaneForm::Facts`])
//!
//! The subject's title on the box's top border (`ψ <full worktree name>`, `⌂ <project> · main
//! checkout`, the agent's title, the project's name), then its curated sections — section heads,
//! values in one aligned label column (the toy's `kv`):
//!
//! - a **worktree**: `status` (branch, the cells and their words, base, a gone upstream),
//!   `changes` (lines and ahead/behind, uncommitted counts, the last commit, created), `agents N`
//!   and `places N`;
//! - an **agent**: `status` (state and reason, since, harness, worktree and branch, badges), then,
//!   after its actions, the preview;
//! - a **project**: `project` (path, worktrees, attention counts).
//!
//! An age is drawn only where a fact is stale — older than twice its lane's refresh (`ADR-0035`, R21).
//! The internals
//! (listing, `HEAD`, locked, prunable, folder, hidden, the counting ages) are the info overlay's
//! alone: [`detail_lines`] spells every fact, so the overlay loses nothing (`ADR-0033`'s "every
//! fact has a surface that shows it all"). One blank line, then the action labels
//! ([`detail_actions`]), each a zone whose click is dispatched as its key through
//! [`crate::input::handle_key`] (R32). For an agent, the rows left after the actions are
//! the preview's ([`DetailLayout::preview`]). The full-screen Finder's pane is unchanged (R12):
//! no box, a heading line, and every fact.
//!
//! **Sections and actions come first**: the actions keep their rows at the pane's foot, the
//! sections take what is left, and a line that does not fit — vertically, or horizontally (drawn
//! clipped), the title on the border included — is counted on the last row, `… n more — i shows
//! them all` (`I` for an agent), naming the key whose overlay wraps every fact instead of clipping
//! it (`ADR-0033`: the `i` and `I` overlays show every fact).
//!
//! # The preview (`ADR-0034`)
//!
//! A dim header `Preview · pane N · read <age> ago` (`Journal` instead of `Preview` on the
//! immersive sheet, `ADR-0052`), then the **last** rows of the selected agent's latest reading
//! that fit — after its blank bottom rows are dropped, so text at the top of a mostly blank screen
//! is shown, and a screen blank throughout reads `blank screen` (X4 (6)) —
//! each through [`preview_row`]: the preview-only display policy on top of the lane's per-row
//! inert mint, then clipped at the pane's width, never rewrapped. A reading is drawn only for its
//! own [`PreviewIdentity`]; a failed read, a closed gate or a stale tick draws a fixed agentlemancer
//! label instead of rows, never the mux's text and never the old rows. [`preview_target`] is the
//! gate: what the shell's lane may read for this frame, from the same [`FrameLayout`] the frame is
//! drawn from (R22, R40).

use agentlemancer_core::domain::{
    Card, CardId, CardState, Chamber, Crypt, CryptId, CryptKind, CryptKindTag, Fold, InertText,
    Location,
};
use agentlemancer_core::finder::{BadgeFacet, Query};
use agentlemancer_core::git_facts::{GitAnswer, Inapplicable};
use agentlemancer_core::github::{
    BranchAsk, Checks, GH_TTL_MILLIS, GhAsk, PrAnswer, PrApplicability, PrFacts, PrInapplicable,
    PrState, PullRequest, RepoAsk, RollupState, TipFingerprint, pr_applicability,
};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::preview::{
    PREVIEW_PERMIT_MILLIS, PreviewFailure, PreviewIdentity, PreviewReading, PreviewTarget,
};
use agentlemancer_core::tick_schedule::{ElapsedMillis, REPO_CACHE_TTL_MILLIS};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::buffer::{Buffer, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::symbols::border;
use ratatui::text::Span;

use super::{
    FOOTER_MAX_LINES, card_badges, cell_width, finder_banner_row, first_visible_row_led, fold_zone,
    header_count, immersive, inert, info_lines, list_area, overlay_layout, project_info_lines,
    row_leads, row_lines, shake_offset, truncate_in, visible_rows, yes_no,
};
use crate::catalog::{
    FinderBadge, FinderCard, FinderCrypt, FinderItem, FinderPick, FinderRequest, FinderScope,
};
use crate::cells::{
    cell_spans, cells_git_learned, cells_word_parts, cells_words, every_agent_glyph, proven_merged,
    worktree_cells,
};
use crate::state::{Armed, InfoSubject, Overlay, Selection, ShakeTarget, TargetMode, UiState};
use crate::theme::{
    Badge, Design, GlyphTier, Glyphs, Mark, RoleName, Structure, Theme, age_tag, badge_word,
    display_title, reason_label, state_label_in,
};
use crate::view::{
    CryptCounts, Row, RowFold, UiView, chamber_label, chamber_of_card, crypt_title, find_chamber,
    row_fold, worktree_name,
};

/// The narrowest **list** that draws M (Y1): 80 columns. One column less draws S, the sidebar.
/// The list is the content area up to [`LIST_CAP`], so the cut is on the list's width and the
/// frame's alike (`ADR-0037` "No L").
pub const COCKPIT_WIDTH: u16 = 80;

/// The widest the list grows (`ADR-0037` "No L"): 92 columns. Past it the list stops growing and
/// the columns right of it, after one blank, are the detail pane's once there are
/// [`PANE_MIN`] of them.
pub const LIST_CAP: u16 = 92;

/// The narrowest detail pane drawn, its box included: 12 columns, so from a 105-column frame.
/// Narrower, the columns right of the capped list stay blank.
pub const PANE_MIN: u16 = 12;

/// The fewest inner columns (inside the box's two borders) the curated detail is drawn in: 30, so
/// from a 32-column pane and a 125-column frame. Below it the pane draws its short form
/// ([`PaneForm::Short`]).
pub const PANE_FACTS_INNER: u16 = 30;

/// The blank column between the capped list and the detail pane.
const PANE_SEPARATOR: u16 = 1;

/// The detail pane's width, its box included, in a content area `width` columns wide: the
/// columns right of the capped list and its blank, `Some` once they are at least [`PANE_MIN`] —
/// `width − 93` from 105 columns, `None` below. The one rule [`Layout::of`] and
/// [`UiState::select_initial`] both read, so the first selection is decided by the very frame that
/// draws the pane, never by the previous one.
#[must_use]
pub const fn pane_width(width: u16) -> Option<u16> {
    let taken = LIST_CAP + PANE_SEPARATOR;
    if width < taken + PANE_MIN {
        return None;
    }
    Some(width - taken)
}

/// The blank cells between the full-screen Finder's table and its detail pane's text
/// (`density.toml`'s gutter); the cockpit's pane has its box's border there instead.
const DETAIL_GUTTER: u16 = 2;

/// The blank between two action labels on one line — the three spaces every key line uses.
const ACTION_SEPARATOR: &str = "   ";

/// Where the facts form's action lines start inside the box: two cells in, as the labelled lines
/// do (the toy's `actions`). Every action zone and the no-room status sit at this indent.
const ACTION_INDENT: u16 = 2;

/// The fewest rows the preview needs below the actions: its header (its rule line) plus three
/// rows. With fewer, [`DetailLayout::preview`] is `None`.
const PREVIEW_MIN_ROWS: u16 = 4;

/// The blank line between the facts form's actions and its preview (the toy's layout `5`).
const PREVIEW_GAP: u16 = 1;

/// How many cells the preview's rule line runs to — the toy's `── preview ───…` — cut at the pane's
/// width; a header longer than this ends with two rule cells instead.
const PREVIEW_RULE_WIDTH: u16 = 38;

/// The layout a content area is drawn in: a pure function of its width (`ADR-0035` Y1, `ADR-0037`
/// "No L"). One row grammar in both; M only adds — columns to S's rows, and past [`LIST_CAP`] the
/// detail pane beside its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// The content area is narrower than [`COCKPIT_WIDTH`]: the sidebar — the list is all of it.
    S {
        /// The list's rectangle: the whole content area.
        list: Rect,
    },
    /// From [`COCKPIT_WIDTH`]: the list is `min(width, LIST_CAP)` wide from the content area's
    /// left edge; `pane` is `Some` once the columns right of it, less one blank, are at least
    /// [`PANE_MIN`] ([`pane_width`]). Between 93 and 104 columns the right 1–12 are blank.
    M {
        /// The list's rectangle: the content area's left `min(width, LIST_CAP)` columns.
        list: Rect,
        /// The detail pane right of the list's blank column, when one is drawn.
        pane: Option<Pane>,
    },
}

/// The detail pane M reveals right of its capped list: where, and in which form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane {
    /// The pane's rectangle, its box included: from the column after the list's blank to the
    /// content area's right edge.
    pub area: Rect,
    /// What the pane draws at that width.
    pub form: PaneForm,
}

/// What a detail pane draws, by its width (`ADR-0037` "No L").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneForm {
    /// Fewer than [`PANE_FACTS_INNER`] inner columns (a pane of 12 to 31): the subject's title in
    /// the box's border, then one fact per line, word-wrapped, no labels — no actions, no preview,
    /// no places.
    Short,
    /// At least [`PANE_FACTS_INNER`] inner columns: the curated detail (`ADR-0035`), its actions
    /// and, for an agent, its preview. The full-screen Finder's pane is always this form.
    Facts,
}

impl PaneForm {
    /// The form a pane `width` columns wide, its box included, draws.
    #[must_use]
    pub const fn of(width: u16) -> Self {
        if width.saturating_sub(2) < PANE_FACTS_INNER {
            Self::Short
        } else {
            Self::Facts
        }
    }
}

impl Layout {
    /// The layout for `content` — the frame minus its footer.
    #[must_use]
    pub const fn of(content: Rect) -> Self {
        if content.width < COCKPIT_WIDTH {
            return Self::S { list: content };
        }
        let list_width = if content.width < LIST_CAP {
            content.width
        } else {
            LIST_CAP
        };
        let pane = match pane_width(content.width) {
            Some(width) => Some(Pane {
                area: Rect {
                    x: content.x + LIST_CAP + PANE_SEPARATOR,
                    y: content.y,
                    width,
                    height: content.height,
                },
                form: PaneForm::of(width),
            }),
            None => None,
        };
        Self::M {
            list: Rect {
                x: content.x,
                y: content.y,
                width: list_width,
                height: content.height,
            },
            pane,
        }
    }

    /// Where the list is drawn, in every layout.
    #[must_use]
    pub const fn list(&self) -> Rect {
        match *self {
            Self::S { list } | Self::M { list, .. } => list,
        }
    }

    /// The detail pane this layout reveals, if any: only M past [`LIST_CAP`] draws one.
    #[must_use]
    pub const fn pane(&self) -> Option<Pane> {
        match *self {
            Self::S { .. } => None,
            Self::M { pane, .. } => pane,
        }
    }

    /// The band this layout is, without its rectangles.
    #[must_use]
    pub const fn band(&self) -> Band {
        match self {
            Self::S { .. } => Band::S,
            Self::M { .. } => Band::M,
        }
    }
}

/// Which of the two layouts a frame is (`ADR-0035` Y1, `ADR-0037`) — what a list row reads to
/// decide its columns ([`ListLayout::band`]), never the frame width again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Band {
    /// A list narrower than [`COCKPIT_WIDTH`]: the sidebar.
    #[default]
    S,
    /// A list from [`COCKPIT_WIDTH`] to [`LIST_CAP`] wide: the wide rows, with or without the
    /// detail pane beside them.
    M,
}

/// One frame's whole geometry (R22): computed once by [`frame_layout`], read by drawing,
/// the keyboard's on-screen gate, the fact lane's plan and mouse hit-testing alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameLayout {
    /// The whole frame this value was computed for.
    pub area: Rect,
    /// The footer's rectangle: its lines wrapped at the **frame** width, one to
    /// [`FOOTER_MAX_LINES`] of them, spanning the frame in both bands.
    pub footer: Rect,
    /// The footer's lines, as [`super::footer_lines`] wrapped them for [`Self::footer`].
    pub footer_lines: Vec<String>,
    /// The cells of each footer line's keycaps, parallel to [`Self::footer_lines`] (immersive).
    pub footer_caps: Vec<Vec<std::ops::Range<u16>>>,
    /// The left column's width: the footer's lines are cut at it (the frame's width with no bar).
    pub footer_left: u16,
    /// The immersive footer's Spell bar in frame coordinates, with its slots' click zones — the one
    /// value paint and hit-testing both read; `None` when no bar is drawn (ADR-0058).
    pub spell_bar: Option<crate::spell_bar::SpellBar>,
    /// The frame minus the footer: where the list, the detail pane or an overlay is drawn.
    pub content: Rect,
    /// The band [`Self::content`]'s width falls in.
    pub layout: Layout,
    /// The list's own geometry — the rows it draws whole, where each sits, and its `… n more`
    /// line — which `draw_list` paints and a click on the list resolves against. Empty while an
    /// overlay owns the content area.
    pub list: ListLayout,
    /// The rows the list draws **whole**, top to bottom ([`ListLayout::placed`]'s rows) — what
    /// the keyboard's on-screen gate and the fact lane read. Empty while an overlay owns the
    /// content area. Their columns within a row (which fit, what is cut) and their heights
    /// ([`ListLayout::heights`]) use the list's width.
    pub list_rows: Vec<Row>,
    /// The detail pane, `Some` only when one is drawn: the cockpit band with no overlay open.
    pub detail: Option<DetailLayout>,
    /// The full-screen Finder's geometry (R6), `Some` only while the Finder is open at
    /// or above [`COCKPIT_WIDTH`]: its table in the left ⌈width/2⌉ cells, its detail pane in the
    /// right ⌊width/2⌋. Below that width the Finder is the 40-column overlay it always was.
    pub finder: Option<FinderLayout>,
    /// The open Finder's sort indicator: its cells on the title line, as this frame draws it —
    /// what a click on the title line toggles the order by. `None` when it is not drawn: no free
    /// text in the query, the Catalog not loaded, the pane picker over the Finder, no Finder open.
    pub finder_sort: Option<Rect>,
    /// The narrow Finder's rows (below [`COCKPIT_WIDTH`]), top to bottom: what each names and the
    /// frame line its first line is on — two lines each, exactly as `draw_finder` draws them, so
    /// a click names the row the screen showed. Empty for the full-screen Finder (its rows are
    /// [`FinderLayout::rows`]), under the pane picker, and with no Finder open.
    pub finder_cards: Vec<(FinderPick, u16)>,
    /// The open Finder's rows for its query, scope and sort — Sessions, then hidden projects —
    /// **ranked once for this frame**: what `draw_finder` draws, the table's and the narrow rows'
    /// placements, the title line's `n of m` count and a click's current listing all read this one
    /// value, so no frame ranks the Catalog twice. Empty with no Finder open or the Catalog not
    /// loaded.
    pub finder_items: Vec<FinderItem>,
    /// The narrow `I` overlay's sheet (`ADR-0052`): its action zones and its Journal rows as this
    /// frame places them at the overlay's scroll — `Some` only for an immersive agent `I` with no
    /// detail pane (below 105 columns), opened from the list. `facts` holds the sheet's rows on
    /// screen, `action_zones` the zones on screen, `preview` the Journal's rows while any of its
    /// lines is on screen, `no_room` where `Journal needs more room` is drawn.
    pub info_sheet: Option<DetailLayout>,
    /// Whether the title screen draws the name in block letters in this frame: the first-gather
    /// title is the frame's content and its layout kept the letters at this height and width
    /// (`render::title`'s one fit). The evidence the title's frame clock is judged by.
    pub title_blocks: bool,
}

/// One column of the full-screen Finder's table, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    /// The Session's title, with its gone-folder or hidden marker and its standing badge dim
    /// after it: the badge gives way first, the marker keeps its cells by cutting the title's
    /// tail while the title keeps at least eight cells. Flexible, at least 16 cells; never shed.
    Title,
    /// The Session's state, 8 cells; never shed.
    State,
    /// The Harness symbol, 3 cells.
    Harness,
    /// The project, then `/worktree` when the folder lies in a drawn non-main worktree; `?` when
    /// not known. Flexible, at least 10 cells.
    Project,
    /// The branch, `?` when agentlemancer does not know it (R7). Flexible, at least 10 cells.
    Branch,
    /// The age tag (`?` when there is none), 4 cells.
    Age,
}

/// The full-screen Finder's geometry for one frame (R6, R22): computed once by
/// [`frame_layout`], read by the drawing, the clicks and the preview lane alike.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderLayout {
    /// The table: the left ⌈width/2⌉ cells of the content area. Its title, query, count and key
    /// lines are the Finder's own, laid out at this width exactly as the narrow Finder lays them
    /// out at its own.
    pub table: Rect,
    /// Each column the table draws, after the shed order (branch, then project/worktree, then
    /// harness, then age), with the cells it takes on every row line.
    pub columns: Vec<(Column, Rect)>,
    /// Every row drawn, top to bottom, one line each: what it names and the frame line it is on.
    pub rows: Vec<(FinderPick, u16)>,
    /// The close button's cell on the table's title line, when it fits.
    pub close: Option<Rect>,
    /// The detail pane for the selected row, in the right ⌊width/2⌋ cells. `None` while the pane
    /// picker covers the rows, and while no row is selected (there is nothing to describe).
    pub detail: Option<DetailLayout>,
}

/// The list's geometry in one frame: computed once by [`frame_layout`], drawn by `draw_list` and
/// hit-tested by a click, so neither repeats the scroll, the row layout or a row's height.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListLayout {
    /// The list's whole rectangle (the header count's line included).
    pub area: Rect,
    /// The band the list is drawn in: what every row reads to decide its columns.
    pub band: Band,
    /// The header count drawn on the list's first line, when it has anything to say.
    pub header: super::HeaderCount,
    /// Where the rows lay out: [`Self::area`] below the header count's line.
    pub rows_area: Rect,
    /// Every row's lines this frame, parallel to the frame's rows (`view::rows`): computed once,
    /// by one function (`render::row_lines`), from the row, the selection, the band and the
    /// list's width — read by the scroll, the drawing and the hit-test alike (`ADR-0035`).
    pub heights: Vec<u16>,
    /// The blank lines laid before each row, parallel to [`Self::heights`] (`ADR-0051`): one
    /// before the WORKING header after a NEEDS YOU one and one before the
    /// divider, in both themes. A gap belongs to no row: it has no hit zone and is never selected.
    pub leads: Vec<u16>,
    /// Every row drawn whole, top to bottom, with the line its first line is on.
    pub placed: Vec<PlacedRow>,
    /// The `… n more` line, when a row did not fit whole.
    pub more: Option<ListMore>,
    /// No row exists this tick: the list says so instead.
    pub empty: bool,
}

/// One row the list draws whole: which row, the frame line its first line is on, how many lines
/// it has this frame (two only for a grown attention or agent row), and its fold arrow with the
/// arrow's click zone (Arc 18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedRow {
    /// The row.
    pub row: Row,
    /// The frame line its first line is drawn on.
    pub y: u16,
    /// Its lines this frame ([`ListLayout::heights`]).
    pub lines: u16,
    /// Its fold arrow this frame ([`row_fold`]): the fold and whether it is closed — `None` for
    /// a row with no arrow.
    pub arrow: Option<RowFold>,
    /// The arrow's click zone (Q4): the arrow's cell and the cell after it, on the row's
    /// first line, where the arrow is drawn this frame — a refusal shake included — clipped to the
    /// list; `None` when [`Self::arrow`] is, or when the list is too narrow to draw the arrow. The
    /// list draws the arrow in its first cell, and a left click in it toggles the fold.
    pub fold: Option<Rect>,
}

/// The list's `… n more` line: how many rows below it are not drawn, and the line it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListMore {
    /// Rows not drawn below the last whole one.
    pub hidden: usize,
    /// The frame line the indicator is drawn on.
    pub y: u16,
}

/// The detail pane's geometry for one frame: where its heading, facts, actions and preview sit,
/// which fact lines it draws, and the zone each action label is clickable in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailLayout {
    /// The whole pane, its gutter or its box included.
    pub area: Rect,
    /// What the pane describes: the list's selection, or `None` when nothing (drawn this tick) is
    /// selected.
    pub subject: Option<InfoSubject>,
    /// The cockpit's pane is a rounded box in `surface.rule` around [`Self::area`], titled on its
    /// top border (`ADR-0035`), in either form; the full-screen Finder's pane is not.
    pub boxed: bool,
    /// What the pane draws: the short form or the curated detail ([`PaneForm`]). The full-screen
    /// Finder's pane is [`PaneForm::Facts`].
    pub form: PaneForm,
    /// The heading's cells: in the cockpit the title's, on the box's top border; in the Finder its
    /// first line.
    pub heading: Rect,
    /// The fact rows, the overflow line included when there is one.
    pub facts: Rect,
    /// The fact lines drawn, top to bottom — a prefix of the subject's lines: in the facts form
    /// its curated sections ([`detail_lines`]'s internals stay in the `i` overlay), in the short
    /// form its facts wrapped one line each, in the Finder every fact.
    pub fact_lines: Vec<DetailLine>,
    /// `Some` exactly when a fact line was not drawn, or drawn clipped: what the last fact row
    /// says instead.
    pub overflow: Option<Overflow>,
    /// The action rows.
    pub actions: Rect,
    /// Each drawn action label and the key a click on it is dispatched as (R32).
    pub action_zones: Vec<ActionZone>,
    /// The rows of an agent's preview (its header and its rows), `None` when fewer than four are
    /// left below the actions, the subject is not an agent, or the pane is the short form: then
    /// nothing is read ([`preview_target`]) and the facts form says there is no room.
    pub preview: Option<Rect>,
    /// Where an agent's pane says `no room for the preview` when [`Self::preview`] is `None`:
    /// on the action area's last line, after its last label when that line has room, else on an
    /// action row of its own taken from the facts. `None` for a non-agent, an agent with a
    /// preview, the short form, or a pane too short for even that row.
    pub no_room: Option<Rect>,
    /// The full-screen Finder's dim, unclickable note (R33) — what the list offers on
    /// this Session's own row — each line with the cells it is drawn in. Empty everywhere else.
    pub note: Vec<(Rect, String)>,
    /// Whether the pane (or the narrow `I`) wears the immersive character sheet (`ADR-0052`): its
    /// preview is then the Journal, and its overflow line says `+<n> facts · I all facts`. Only
    /// the list's agent subject in the immersive mode; `false` in plain and for every other pane.
    pub sheet: bool,
}

/// One clickable action label of the detail pane: where it is drawn, what it says, and the key a
/// click on it is dispatched as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionZone {
    /// The cells the label occupies, on one line.
    pub area: Rect,
    /// The label as drawn (cut with the truncation mark only when the pane is narrower than it).
    pub label: String,
    /// The key the label advertises.
    pub key: ActionKey,
}

/// The key an action label advertises; a click on its zone is dispatched as exactly this key,
/// through [`crate::input::handle_key`], with the same state and view (R32) — so a click
/// opens, confirms and refuses exactly what the key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionKey(pub KeyEvent);

impl ActionKey {
    /// A plain character key (shift is spelled by the character itself, `F`, `I`).
    const fn char(ch: char) -> Self {
        Self(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE))
    }

    /// A control chord on a character: the Finder's `ctrl-t`, `ctrl-u`, `ctrl-o`.
    const fn ctrl(ch: char) -> Self {
        Self(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
    }

    /// `enter`, bare.
    const fn enter() -> Self {
        Self(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
    }

    /// `esc`, bare.
    const fn esc() -> Self {
        Self(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
    }
}

/// How the detail pane says some of its facts are not fully shown, and where they all are
/// (R26).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overflow {
    /// Fact lines not drawn at all (no row left for them).
    pub hidden_lines: u16,
    /// Fact lines drawn, but cut at the pane's right edge.
    pub clipped_lines: u16,
    /// The surface that shows every one of them.
    pub route: FullFactsRoute,
    /// The rows the overflow's words take: `1` everywhere but the character sheet, whose exact
    /// words (`+<n> facts · I all facts`) wrap rather than being cut (`ADR-0053`).
    pub rows: u16,
}

impl Overflow {
    /// How many fact lines are not fully shown — the `n` of `… n more`.
    #[must_use]
    pub const fn count(&self) -> u16 {
        self.hidden_lines + self.clipped_lines
    }
}

/// Which surface shows every fact the detail pane could not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullFactsRoute {
    /// `i`: the info overlay on the project or the worktree.
    InfoKey,
    /// `I`: the info overlay on the agent.
    AgentInfoKey,
    /// The full-screen Finder (R31): `ctrl-o`, or a click on the overflow line or the
    /// heading, opens the info overlay on the selected row.
    FinderRow,
}

/// One line of a subject's facts: for the info overlay and the Finder's pane, one `label: value`
/// fact (R26); for the cockpit's facts form, one line of its curated sections
/// (`ADR-0035`) — a section head, a labelled line, an agent, a place, or the blank
/// between sections; for the short form, one wrapped line of one fact. The pane draws its styled
/// spans and clips them; the overlay wraps its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailLine {
    /// What is drawn, left to right; every foreign part already minted inert.
    spans: Vec<Span<'static>>,
    /// The spans' text, concatenated: what a clipped cell count and the overlay read.
    text: String,
    /// Whether the line spells the worktree's pull-request facts — what the `gh` gate asks for
    /// when the line is drawn ([`planned_pr_rows`]).
    pr: bool,
    /// Whether the line is a rule or another spacer: never counted as a hidden fact, like a blank.
    spacer: bool,
}

impl DetailLine {
    /// A line in the terminal's default style.
    fn plain(text: String) -> Self {
        Self {
            spans: vec![Span::raw(text.clone())],
            text,
            pr: false,
            spacer: false,
        }
    }

    /// A line drawn as `spans`.
    pub(super) fn styled(spans: Vec<Span<'static>>) -> Self {
        let text = spans.iter().map(|span| span.content.as_ref()).collect();
        Self {
            spans,
            text,
            pr: false,
            spacer: false,
        }
    }

    /// The same line, marked as a spacer (a sheet's rule): never counted as a fact.
    pub(super) fn spacer(self) -> Self {
        Self {
            spacer: true,
            ..self
        }
    }

    /// The same line, marked as spelling the worktree's pull-request facts.
    pub(super) fn with_pr(self) -> Self {
        Self { pr: true, ..self }
    }

    /// The line's text, every foreign part already minted inert (`ADR-0026`).
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The line as drawn: its text in styled pieces.
    #[must_use]
    pub fn spans(&self) -> &[Span<'static>] {
        &self.spans
    }

    /// Whether the line spells the worktree's pull-request facts (its `PR:` line, or the cells
    /// in words), so that drawing it asks the `gh` lane for that worktree (R9).
    #[must_use]
    pub const fn shows_pr(&self) -> bool {
        self.pr
    }

    /// Whether the line is the blank between two sections: never counted as a hidden fact.
    fn is_blank(&self) -> bool {
        self.text.is_empty() || self.spacer
    }
}

/// The list [`frame_layout`] places in `area` when no overlay is open (`ADR-0053`): the footer from
/// [`footer_lines`] — which does not depend on the overlay — and the list's rows in what is left.
/// Under an overlay `frame_layout` keeps its list empty, so the ledger demand asks this for the rows
/// the list beneath last drew.
#[must_use]
pub(super) fn bare_list(view: &UiView<'_>, ui: &UiState, area: Rect) -> ListLayout {
    let footer_height = if area.width == 0 || area.height == 0 {
        0
    } else {
        u16::try_from(
            super::footer_plan_in(view, ui, area.width, Some(area.height), true)
                .lines
                .len(),
        )
        .unwrap_or(FOOTER_MAX_LINES)
        .min(area.height)
    };
    let content = Rect {
        height: area.height - footer_height,
        ..area
    };
    let layout = Layout::of(content);
    list_layout(view, ui, &ui.list_rows(view), layout.list(), layout.band())
}

/// Whether the frame `layout` is about to paint draws the running refusal shake's target
/// **displaced** (`ADR-0005`, bugfix-3 amendment): the shake is running, its current frame moves
/// the target ([`shake_offset`]) and the surface `layout` is draws it there. The one place "the
/// shake is on screen" is decided; it reads the placements the drawing itself reads, never a
/// second width or surface rule.
///
/// - No overlay: a placed row of the list names the Card ([`Row::card`]) or the Crypt header
///   ([`Row::group`]), and the list is wider than the offset (`shaken_bounds`' refusal to shake a
///   one-cell row).
/// - The narrow Finder: a Card with a row in [`FrameLayout::finder_cards`], or the armed Session's
///   banner row when it exists. The Finder never draws a header's shake.
/// - The full-screen Finder's table draws no row's shake: only the armed Session's banner.
/// - Under the pane picker, and under any other overlay: never.
#[must_use]
pub(crate) fn shake_displaced(ui: &UiState, layout: &FrameLayout) -> bool {
    let Some(shake) = ui.shake() else {
        return false;
    };
    let offset = shake_offset(shake.frame);
    if offset == 0 {
        return false;
    }
    let fits = |width: u16| width > offset;
    match ui.overlay() {
        Overlay::None => {
            fits(layout.list.rows_area.width)
                && layout.list.placed.iter().any(|placed| match &shake.target {
                    ShakeTarget::Card(card) => placed.row.card() == Some(card),
                    ShakeTarget::Crypt(crypt) => placed.row.group() == Some(crypt),
                })
        }
        Overlay::Finder { .. } => {
            if matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. })) {
                return false;
            }
            let ShakeTarget::Card(card) = &shake.target else {
                return false;
            };
            let area = layout
                .finder
                .as_ref()
                .map_or(layout.content, |wide| wide.table);
            let (whole_body, _) = overlay_layout(area);
            let (body, banner) = finder_banner_row(whole_body, ui.armed().is_some());
            let banner_shaken = banner.is_some()
                && ui.armed().and_then(Armed::card) == Some(card)
                && fits(whole_body.width);
            let row_shaken = layout.finder.is_none()
                && fits(body.width)
                && layout
                    .finder_cards
                    .iter()
                    .any(|(pick, _)| pick.session() == Some(card));
            banner_shaken || row_shaken
        }
        _ => false,
    }
}

/// The frame's whole geometry in `area` (R22): the footer wrapped at `area`'s width, the
/// content above it, the band, the rows the list draws whole and — when M reveals its pane and no
/// overlay is open — the detail pane in its form; with the Finder open at or above
/// [`COCKPIT_WIDTH`], the full-screen Finder's table and detail pane ([`FinderLayout`]).
///
/// Total: a zero-sized area gives zero-sized rectangles, no footer lines, no rows and no pane.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one geometry for the whole frame: footer, content, list, pane, Finder"
)]
pub fn frame_layout(view: &UiView<'_>, ui: &UiState, area: Rect) -> FrameLayout {
    let plan = if area.width == 0 || area.height == 0 {
        super::FooterPlan::default()
    } else {
        super::footer_plan(view, ui, area.width, Some(area.height))
    };
    let (footer_lines, footer_caps, footer_left) = (plan.lines, plan.caps, plan.left);
    let footer_height = u16::try_from(footer_lines.len())
        .unwrap_or(FOOTER_MAX_LINES)
        .min(area.height);
    let content = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: area.height - footer_height,
    };
    let footer = Rect {
        x: area.x,
        y: area.y + content.height,
        width: area.width,
        height: footer_height,
    };
    let spell_bar = plan.bar.map(|bar| bar.shifted(area.x, footer.y));
    let layout = Layout::of(content);
    let bare = matches!(ui.overlay(), Overlay::None);
    let all_rows = ui.list_rows(view);
    let list = if bare {
        list_layout(view, ui, &all_rows, layout.list(), layout.band())
    } else {
        ListLayout {
            band: layout.band(),
            ..ListLayout::default()
        }
    };
    let list_rows: Vec<Row> = list
        .placed
        .iter()
        .map(|placed| placed.row.clone())
        .collect();
    let detail = match layout.pane() {
        Some(pane) if bare => {
            let subject = subject_of(ui, &all_rows);
            Some(match pane.form {
                PaneForm::Facts => {
                    detail_layout(view, ui, pane.area, subject, &list_rows, PaneForm::Facts)
                }
                // The immersive agent's short side A keeps its actions and the rest of the
                // Journal; every other short form is `detail_short`'s (`ADR-0052`).
                PaneForm::Short if sheet_card(view, ui, subject.as_ref()).is_some() => {
                    detail_layout(view, ui, pane.area, subject, &list_rows, PaneForm::Short)
                }
                PaneForm::Short => detail_short(view, ui, pane.area, subject),
            })
        }
        Some(_) | None => None,
    };
    // The open Finder's rows, ranked once for this frame and shared below and with drawing.
    let finder_items = finder_listing(view, ui);
    // The full-screen Finder is unchanged by the bands and the pane (R12): a table over
    // the whole content area at 80 columns and up.
    let finder = match (layout, ui.overlay()) {
        (Layout::M { .. }, Overlay::Finder { selected, .. }) => Some(finder_layout(
            view,
            ui,
            content,
            selected.as_ref(),
            &finder_items,
        )),
        (Layout::M { .. } | Layout::S { .. }, _) => None,
    };
    let (finder_sort, finder_cards) = if let Overlay::Finder {
        query,
        selected,
        scope,
    } = ui.overlay()
    {
        finder_targets(
            view,
            ui,
            finder.as_ref().map_or(content, |wide| wide.table),
            (query, scope.as_ref()),
            (finder.is_none(), selected.as_ref()),
            &finder_items,
        )
    } else {
        (None, Vec::new())
    };
    let info_sheet = narrow_info_sheet(view, ui, content);
    let title_blocks = super::title::title_blocks_drawn(view, ui, content);
    FrameLayout {
        area,
        footer,
        footer_lines,
        footer_caps,
        footer_left,
        spell_bar,
        content,
        layout,
        list,
        list_rows,
        detail,
        finder,
        finder_sort,
        finder_cards,
        finder_items,
        info_sheet,
        title_blocks,
    }
}

/// The open Finder's rows for its query, scope and sort — Sessions, then hidden projects
/// ([`CatalogView::finder_items`](crate::catalog::CatalogView::finder_items)) — the one ranking
/// of the Catalog a frame makes ([`FrameLayout::finder_items`]). Empty with no Finder open or the
/// Catalog not loaded.
fn finder_listing(view: &UiView<'_>, ui: &UiState) -> Vec<FinderItem> {
    let Overlay::Finder { query, scope, .. } = ui.overlay() else {
        return Vec::new();
    };
    if !view.catalog.is_loaded() {
        return Vec::new();
    }
    view.catalog.finder_items(
        &FinderRequest {
            query,
            scope: scope.as_ref(),
            sort: ui.finder_sort(),
        },
        view.derived,
    )
}

/// What the open Finder's title line and narrow rows name in this frame (R22), through the
/// functions `draw_finder` draws them with, from the frame's one ranking (`items`): the sort
/// indicator's cells in `table` (its title line is `table`'s first) after the `n of m` count of
/// `items`' Sessions, and — for the narrow Finder (`narrow`, scrolled from `selected`) — the
/// two-line rows its body shows. The full-screen Finder's rows are its [`FinderLayout::rows`].
/// The pane picker draws neither.
fn finder_targets(
    view: &UiView<'_>,
    ui: &UiState,
    table: Rect,
    (query, scope): (&str, Option<&FinderScope>),
    (narrow, selected): (bool, Option<&FinderPick>),
    items: &[FinderItem],
) -> (Option<Rect>, Vec<(FinderPick, u16)>) {
    if !view.catalog.is_loaded()
        || matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. }))
    {
        return (None, Vec::new());
    }
    let count = super::finder_count_text(finder_sessions(items), view.catalog.scope_total(scope));
    let word = Query::parse(query)
        .has_free_text()
        .then(|| super::finder_sort_text(ui.finder_sort(), ui.words()));
    let sort = super::finder_title_right(table.width, &count, word)
        .and_then(|right| right.sort)
        .map(|(start, span)| Rect::new(table.x + start, table.y, span, 1));
    if !narrow {
        return (sort, Vec::new());
    }
    let (whole_body, _keys_row) = super::overlay_layout(table);
    // The armed banner shortens the rows from the bottom, as `draw_finder` draws it.
    let (body, _banner_row) = super::finder_banner_row(whole_body, ui.armed().is_some());
    let start = super::first_visible_finder_card(items, selected, body.height);
    let rows = super::finder_rows(items.len(), start, body.height)
        .into_iter()
        .filter_map(|row| {
            items
                .get(row.index)
                .map(|item| (item.pick(), body.y + row.y))
        })
        .collect();
    (sort, rows)
}

/// How many of the Finder's `items` are Sessions — the `n` of its title line's `n of m`, counted
/// from the frame's one ranking rather than by ranking again.
#[must_use]
pub(super) fn finder_sessions(items: &[FinderItem]) -> usize {
    items
        .iter()
        .filter(|item| matches!(item, FinderItem::Session(_)))
        .count()
}

/// The fixed width of each fixed column, the least width of each flexible one, and the flexible
/// columns' shares of what is left: title 50 %, project/worktree 25 %, branch 25 %.
const fn column_rule(column: Column) -> (ColumnWidth, u16) {
    match column {
        Column::Title => (ColumnWidth::Flexible { min: 16 }, 2),
        Column::State => (ColumnWidth::Fixed(8), 0),
        Column::Harness => (ColumnWidth::Fixed(3), 0),
        Column::Project | Column::Branch => (ColumnWidth::Flexible { min: 10 }, 1),
        Column::Age => (ColumnWidth::Fixed(4), 0),
    }
}

/// A column's width rule.
#[derive(Debug, Clone, Copy)]
enum ColumnWidth {
    /// Always exactly this wide.
    Fixed(u16),
    /// A share of the rest, never below `min`.
    Flexible {
        /// The least width the column is drawn at; below it, the column is shed.
        min: u16,
    },
}

/// The full-screen Finder table's columns at a table `width`, left to right, each
/// with its offset from the table's left edge and its width, one blank cell between two: every
/// column first, then — while a flexible column's minimum cannot be met — shedding branch, then
/// project/worktree, then harness, then age. Title and state are never shed; a table narrower
/// than both at their least gives the title what is left beside the state.
#[must_use]
pub fn table_columns(width: u16) -> Vec<(Column, u16, u16)> {
    const ORDER: [Column; 6] = [
        Column::Title,
        Column::State,
        Column::Harness,
        Column::Project,
        Column::Branch,
        Column::Age,
    ];
    const SHED: [Column; 4] = [
        Column::Branch,
        Column::Project,
        Column::Harness,
        Column::Age,
    ];
    for shed in 0..=SHED.len() {
        let present: Vec<Column> = ORDER
            .into_iter()
            .filter(|column| !SHED[..shed].contains(column))
            .collect();
        if let Some(widths) = column_widths(&present, width) {
            let mut x = 0;
            return present
                .into_iter()
                .zip(widths)
                .map(|(column, cells)| {
                    let placed = (column, x, cells);
                    x += cells + 1;
                    placed
                })
                .collect();
        }
    }
    // Narrower than title and state at their least: the state keeps its cells, the title takes
    // what is left.
    let state = column_rule(Column::State).0;
    let state = match state {
        ColumnWidth::Fixed(cells) | ColumnWidth::Flexible { min: cells } => cells.min(width),
    };
    let title = width.saturating_sub(state + 1);
    vec![
        (Column::Title, 0, title),
        (Column::State, width - state, state),
    ]
}

/// Each of `present`'s widths in `width` cells, or `None` when a flexible column would fall
/// below its minimum.
fn column_widths(present: &[Column], width: u16) -> Option<Vec<u16>> {
    let separators = u16::try_from(present.len().saturating_sub(1)).unwrap_or(u16::MAX);
    let fixed: u16 = present
        .iter()
        .map(|column| match column_rule(*column).0 {
            ColumnWidth::Fixed(cells) => cells,
            ColumnWidth::Flexible { .. } => 0,
        })
        .sum();
    let rest = width.checked_sub(fixed)?.checked_sub(separators)?;
    let weights: u16 = present.iter().map(|column| column_rule(*column).1).sum();
    let share = |column: Column| {
        if weights == 0 {
            return 0;
        }
        u16::try_from(u32::from(rest) * u32::from(column_rule(column).1) / u32::from(weights))
            .unwrap_or(rest)
    };
    // The title takes every cell the other shares' rounding left over.
    let others: u16 = present
        .iter()
        .filter(|column| **column != Column::Title)
        .map(|column| match column_rule(*column).0 {
            ColumnWidth::Fixed(_) => 0,
            ColumnWidth::Flexible { .. } => share(*column),
        })
        .sum();
    present
        .iter()
        .map(|column| {
            let cells = match (column, column_rule(*column).0) {
                (_, ColumnWidth::Fixed(cells)) => cells,
                (Column::Title, ColumnWidth::Flexible { .. }) => rest - others,
                (_, ColumnWidth::Flexible { .. }) => share(*column),
            };
            match column_rule(*column).0 {
                ColumnWidth::Flexible { min } if cells < min => None,
                ColumnWidth::Flexible { .. } | ColumnWidth::Fixed(_) => Some(cells),
            }
        })
        .collect()
}

/// The full-screen Finder's geometry in `content` (R6): the table at the left
/// ⌈width/2⌉ cells with its own title, query and key lines exactly as the narrow Finder lays them
/// out ([`super::overlay_layout`], [`super::finder_banner_row`]), one line per row below the
/// query line, scrolled so the selected row is on screen; and the detail pane at the right
/// ⌊width/2⌋ cells for the selected row — none while the pane picker covers the rows. The rows
/// are placed from `items`, the frame's one ranking ([`FrameLayout::finder_items`]).
fn finder_layout(
    view: &UiView<'_>,
    ui: &UiState,
    content: Rect,
    selected: Option<&FinderPick>,
    items: &[FinderItem],
) -> FinderLayout {
    let table_width = content.width.div_ceil(2);
    let table = Rect {
        width: table_width,
        ..content
    };
    let detail_area = Rect {
        x: content.x + table_width,
        width: content.width - table_width,
        ..content
    };
    let close = super::finder_close_column(table.width)
        .filter(|_| table.height > 0)
        .map(|column| Rect::new(table.x + column, table.y, 1, 1));
    let picking = matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. }));
    let mut result = FinderLayout {
        table,
        columns: Vec::new(),
        rows: Vec::new(),
        close,
        detail: None,
    };
    if picking {
        // The picker covers the rows and the detail pane is not drawn (R33).
        return result;
    }
    let whole_body = super::overlay_layout(table).0;
    let body = super::finder_banner_row(whole_body, ui.armed().is_some()).0;
    // Row 0 of the body is the query line; every row below it is one table line.
    let room = usize::from(body.height.saturating_sub(1));
    let position = selected.and_then(|pick| items.iter().position(|item| item.is(pick)));
    let start = position.map_or(0, |index| (index + 1).saturating_sub(room));
    let first = body.y + 1;
    result.rows = items
        .iter()
        .skip(start)
        .take(room)
        .zip(first..)
        .map(|(item, y)| (item.pick(), y))
        .collect();
    let lines = u16::try_from(result.rows.len()).unwrap_or(u16::MAX);
    result.columns = table_columns(table.width)
        .into_iter()
        .map(|(column, x, width)| (column, Rect::new(table.x + x, first, width, lines)))
        .collect();
    result.detail = selected
        .filter(|_| position.is_some())
        .map(|pick| finder_detail_layout(view, ui, detail_area, pick));
    result
}

/// The full-screen Finder's detail pane in `area` (its gutter included) for the selected row
/// (R31, R33): the heading, the row's facts after the overflow rule (its overflow line
/// naming `ctrl-o` and the click), the Finder's own keys for the row and mode as clickable labels,
/// the dim note naming what the list offers on the Session's own row, and — for a Raised living
/// Session — the rows left over for its preview, or `no room for the preview` on a row of its own.
fn finder_detail_layout(
    view: &UiView<'_>,
    ui: &UiState,
    area: Rect,
    pick: &FinderPick,
) -> DetailLayout {
    let inner = Rect {
        x: area.x + DETAIL_GUTTER.min(area.width),
        y: area.y,
        width: area.width.saturating_sub(DETAIL_GUTTER),
        height: area.height,
    };
    let heading = Rect {
        height: inner.height.min(1),
        ..inner
    };
    let below_heading = inner.y + heading.height;
    let subject = InfoSubject::Finder(pick.clone());
    let roster = finder_actions(view, ui, pick);
    let action_lines = wrap_actions(&roster, inner.width, ui.design().glyphs());
    let note_lines: Vec<String> = finder_note(view, ui, pick)
        .map(|note| super::wrap_words(&note, inner.width))
        .unwrap_or_default();
    let lines = detail_lines(view, ui, &subject);
    let fit = Fit {
        lines: &lines,
        route: FullFactsRoute::FinderRow,
        title_cut: false,
        sheet: None,
    };
    let count = |rows: usize| u16::try_from(rows).unwrap_or(u16::MAX);
    let action_rows = count(action_lines.len()).saturating_add(count(note_lines.len()));
    let mut stack = stack_detail(inner, below_heading, action_rows, fit);
    let bottom = inner.y + inner.height;
    let below_actions = stack.actions.y + stack.actions.height;
    let left = bottom.saturating_sub(below_actions);
    let raised_card = match pick {
        FinderPick::Session(id) => view
            .catalog
            .is_raised_now(id, view.derived)
            .then(|| view.derived.cards.iter().find(|card| card.id == *id))
            .flatten(),
        FinderPick::Crypt(_) => None,
    };
    let (preview, no_room) = match raised_card {
        Some(_) if left >= PREVIEW_MIN_ROWS => (
            Some(Rect {
                x: inner.x,
                y: below_actions,
                width: inner.width,
                height: left,
            }),
            None,
        ),
        // No room for the preview: the pane says so on an action row of its own, taken from the
        // facts when it must be (their overflow line then counts what that hid), never dropped.
        Some(_) => {
            stack = stack_detail(inner, below_heading, action_rows.saturating_add(1), fit);
            let y = stack.actions.y + stack.actions.height.saturating_sub(1);
            let no_room = (stack.actions.height > action_rows)
                .then(|| Rect::new(inner.x, y, cell_width(NO_ROOM).min(inner.width), 1));
            (None, no_room)
        }
        None => (None, None),
    };
    let note_top = stack.actions.y + count(action_lines.len());
    let note_end = stack.actions.y + stack.actions.height - u16::from(no_room.is_some());
    let note = note_lines
        .into_iter()
        .zip(note_top..note_end)
        .map(|(text, y)| (Rect::new(inner.x, y, inner.width, 1), text))
        .collect();
    let action_zones = zones_of(action_lines, stack.actions);
    DetailLayout {
        area,
        subject: Some(subject),
        boxed: false,
        form: PaneForm::Facts,
        heading,
        facts: stack.facts,
        fact_lines: lines.into_iter().take(stack.shown).collect(),
        overflow: stack.overflow,
        actions: stack.actions,
        action_zones,
        preview,
        no_room,
        note,
        sheet: false,
    }
}

/// The full-screen Finder's clickable actions for the selected row and mode (R33): the
/// Finder's own keys only — its key line's words, never a bare letter, since every printable key
/// types into the query — each with the key a click on it is dispatched as through
/// [`crate::input::handle_key`]:
///
/// - a Raised Session: `enter jump`, `ctrl-t` arm, `ctrl-u unhide` when its project is hidden,
///   `ctrl-o every fact`;
/// - a Session with no Card (Catalog-only or Buried): `enter raise`, then the same;
/// - a hidden-project row: `ctrl-u unhide`, `ctrl-o every fact`;
/// - armed (touch): `enter pick a pane`, `esc` to take the arming off;
/// - the pane picker: nothing (it covers the rows; no pane is drawn).
#[must_use]
pub fn finder_actions(
    view: &UiView<'_>,
    ui: &UiState,
    pick: &FinderPick,
) -> Vec<(&'static str, ActionKey)> {
    let words = ui.words();
    match ui.armed().map(Armed::mode) {
        Some(TargetMode::Picker { .. }) => return Vec::new(),
        Some(TargetMode::Touch) => {
            return vec![
                (PICK_A_PANE, ActionKey::enter()),
                (Phrase::FinderActionUnarm.display(words), ActionKey::esc()),
            ];
        }
        None => {}
    }
    match pick {
        FinderPick::Session(id) => {
            let enter = if view.catalog.is_raised_now(id, view.derived) {
                Phrase::ActionJump
            } else {
                Phrase::FinderActionRaise
            };
            let mut roster = vec![
                (enter.display(words), ActionKey::enter()),
                (
                    Phrase::FinderActionCast.display(words),
                    ActionKey::ctrl('t'),
                ),
            ];
            if finder_card(view, ui, id).is_some_and(|card| card.hidden_crypt.is_some()) {
                roster.push((UNHIDE, ActionKey::ctrl('u')));
            }
            roster.push((EVERY_FACT, ActionKey::ctrl('o')));
            roster
        }
        FinderPick::Crypt(_) => vec![
            (UNHIDE, ActionKey::ctrl('u')),
            (EVERY_FACT, ActionKey::ctrl('o')),
        ],
    }
}

/// The full-screen Finder's dim note for the selected row (R33, R38): what the sidebar
/// offers on **this Session's own row in the list**, generated from its Card's current state by
/// [`detail_actions`] (its letters only — `enter` is already a Finder key); for a Session with no
/// Card, that `enter` raise gives it a row, and no letter, since what `c` would do is not known
/// yet. `None` for a hidden-project row and while armed.
#[must_use]
pub fn finder_note(view: &UiView<'_>, ui: &UiState, pick: &FinderPick) -> Option<String> {
    if ui.armed().is_some() {
        return None;
    }
    let FinderPick::Session(id) = pick else {
        return None;
    };
    if !view.catalog.is_raised_now(id, view.derived) {
        return Some(Phrase::FinderNoteUnraised.display(ui.words()).to_owned());
    }
    // Its own row in the list is its agent row: the Lineage action is offered there when that row
    // draws an arrow.
    let agent_row = Row::Card { card: id.clone() };
    let lineage = row_fold(view, &agent_row, ui.dead_agents()).is_some();
    let subject = InfoSubject::Card(id.clone());
    let letters: Vec<&str> = detail_actions(view, ui.words(), &subject, lineage)
        .into_iter()
        .filter(|(_, key)| key.0.code != KeyCode::Enter)
        .map(|(label, _)| label)
        .collect();
    (!letters.is_empty()).then(|| {
        format!(
            "on its row in the list: {}",
            letters.join(ui.design().glyphs().separator())
        )
    })
}

/// `ctrl-o`'s label in the Finder's detail pane (R31, Q4 (a)); the same in both
/// vocabularies.
const EVERY_FACT: &str = "ctrl-o every fact";

/// `ctrl-u`'s label (`ADR-0031`); the same in both vocabularies.
const UNHIDE: &str = "ctrl-u unhide";

/// `enter`'s label while armed (`ADR-0017`), the armed key line's own words.
const PICK_A_PANE: &str = "enter pick a pane";

/// The Finder's own row for Session `id`, with every fact the Finder joins for it — looked up
/// over the whole Catalog (no query, no scope), so a row's facts never depend on what was typed.
pub(super) fn finder_card(view: &UiView<'_>, ui: &UiState, id: &CardId) -> Option<FinderCard> {
    view.catalog
        .finder_cards(
            &FinderRequest {
                query: "",
                scope: None,
                sort: ui.finder_sort(),
            },
            view.derived,
        )
        .into_iter()
        .find(|card| card.id == *id)
}

/// The Finder's own hidden-project row for `id`, over the whole Catalog.
fn finder_crypt(view: &UiView<'_>, ui: &UiState, id: &CryptId) -> Option<FinderCrypt> {
    view.catalog
        .finder_crypts(
            &FinderRequest {
                query: "",
                scope: None,
                sort: ui.finder_sort(),
            },
            view.derived,
        )
        .into_iter()
        .find(|crypt| crypt.id == *id)
}

/// The list's geometry in `list` — the header count's line, every row's height (once, by
/// `render::row_lines`), the scroll, the rows it draws whole with their lines, and the `… n more`
/// line: the one row layout `draw_list` paints and a click resolves against.
fn list_layout(
    view: &UiView<'_>,
    ui: &UiState,
    all_rows: &[Row],
    list: Rect,
    band: Band,
) -> ListLayout {
    if list.width == 0 || list.height == 0 {
        return ListLayout {
            band,
            ..ListLayout::default()
        };
    }
    let header = header_count(view, ui.dead_agents());
    let rows_area = list_area(header, list);
    let heights: Vec<u16> = all_rows
        .iter()
        .map(|row| row_lines(view, row, ui))
        .collect();
    let mut result = ListLayout {
        area: list,
        band,
        header,
        rows_area,
        heights: Vec::new(),
        leads: Vec::new(),
        placed: Vec::new(),
        more: None,
        empty: all_rows.is_empty(),
    };
    let leads = row_leads(all_rows);
    if all_rows.is_empty() || rows_area.height == 0 {
        result.heights = heights;
        result.leads = leads;
        return result;
    }
    let start = first_visible_row_led(all_rows, &heights, &leads, ui.selection(), rows_area.height);
    let (visible, overflow, next_y) =
        visible_rows(all_rows, &heights, &leads, start, rows_area.height);
    let dead = ui.dead_agents();
    result.placed = visible
        .iter()
        .map(|entry| {
            let row = &all_rows[entry.index];
            let y = rows_area.y + entry.y;
            let arrow = row_fold(view, row, dead);
            let fold = arrow
                .as_ref()
                .and_then(|_| fold_zone(ui, row, rows_area, y));
            PlacedRow {
                row: row.clone(),
                y,
                lines: entry.lines,
                arrow,
                fold,
            }
        })
        .collect();
    if overflow {
        result.more = Some(ListMore {
            hidden: all_rows.len() - (start + visible.len()),
            y: rows_area.y + next_y,
        });
    }
    result.heights = heights;
    result.leads = leads;
    result
}

/// The detail pane's subject for the list's selection: the project, the worktree or the agent it
/// names — `None` when nothing is selected or the selection names no row this tick.
fn subject_of(ui: &UiState, all_rows: &[Row]) -> Option<InfoSubject> {
    let selection = ui.selection()?;
    if !all_rows.iter().any(|row| row.is_selected_by(selection)) {
        return None;
    }
    Some(match selection {
        Selection::Crypt(crypt) => InfoSubject::Crypt(crypt.clone()),
        Selection::Chamber(chamber) => InfoSubject::Chamber(chamber.clone()),
        Selection::Card(card) | Selection::Attention(card, _) => InfoSubject::Card(card.clone()),
    })
}

/// The agent the immersive character sheet describes for `subject` (`ADR-0052`): the list's agent
/// subject in the immersive mode, when its Card is drawn this tick. `None` in plain and for every
/// other subject — a project, a worktree, the Finder's pane, nothing selected.
fn sheet_card<'a>(
    view: &UiView<'a>,
    ui: &UiState,
    subject: Option<&InfoSubject>,
) -> Option<&'a Card> {
    if !ui.immersive() {
        return None;
    }
    let Some(InfoSubject::Card(id)) = subject else {
        return None;
    };
    view.derived.cards.iter().find(|card| card.id == *id)
}

/// The fact lines the detail pane draws for `subject`: the curated sections, or — for the immersive
/// agent (`ADR-0052`) — the full sheet when it, a blank, the `actions` action rows, the gap and the
/// Journal's four rows fit the pane's inner height, else the compact sheet (always, in the short
/// form).
fn detail_fact_lines(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    (inner, form): (Rect, PaneForm),
    actions: usize,
) -> Vec<DetailLine> {
    let Some(card) = sheet_card(view, ui, Some(subject)) else {
        return pane_lines(view, ui, subject);
    };
    let full = (form == PaneForm::Facts)
        .then(|| immersive::full_sheet(view, ui, card, inner.width))
        .filter(|full| {
            // The sheet, a blank, the actions, a blank and the Journal's four rows.
            let rows = full.len() + 1 + actions;
            rows + usize::from(PREVIEW_GAP + PREVIEW_MIN_ROWS) <= usize::from(inner.height)
        });
    // The pane's compact forms keep the 4 × 2 portrait (`ADR-0053`): the short side A cannot hold
    // the full one and a short height is where rows are scarce.
    full.unwrap_or_else(|| {
        immersive::compact_sheet(view, ui, card, inner.width, immersive::Portrait::Reduced)
    })
}

/// The actions the detail pane offers for `subject`: [`detail_actions`] when the list draws the
/// selected row whole (`crate::input`'s gate — a label for a key that would be ignored is not
/// drawn, R32), with the Lineage action only from the agent row that draws its arrow
/// (R5, R6), never from an attention row.
fn pane_roster(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
    list_rows: &[Row],
) -> Vec<(&'static str, ActionKey)> {
    let selected_row = ui
        .selection()
        .and_then(|selection| list_rows.iter().find(|row| row.is_selected_by(selection)));
    let lineage = selected_row.is_some_and(|row| {
        matches!(
            row_fold(view, row, ui.dead_agents()),
            Some(RowFold {
                fold: Fold::Lineage(_),
                ..
            })
        )
    });
    if selected_row.is_some() {
        detail_actions(view, ui.words(), subject, lineage)
    } else {
        Vec::new()
    }
}

/// The detail pane's geometry in `area` for `subject`, the list's selection (`ADR-0035`): a
/// rounded box over the whole of `area`, its title on the top border, its sections inside
/// the border — where Arc 16's two-cell gutter was, so the text is as wide as it was.
///
/// For the immersive mode's agent subject the facts are the character sheet (`ADR-0052`): the full
/// sheet when it, the actions, the gap and the Journal's four rows fit the pane, else the compact
/// one; with `form` [`PaneForm::Short`] (105–124 columns) always the compact one, the short side
/// A — the same stack of facts, actions and Journal, in the box of the short form.
fn detail_layout(
    view: &UiView<'_>,
    ui: &UiState,
    area: Rect,
    subject: Option<InfoSubject>,
    list_rows: &[Row],
    form: PaneForm,
) -> DetailLayout {
    let inner = Rect {
        x: area.x + area.width.min(1),
        y: area.y + area.height.min(1),
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(2),
    };
    // The title's cells: the top border between its two corners.
    let heading = Rect {
        y: area.y,
        height: area.height.min(1),
        ..inner
    };
    let empty = Rect { height: 0, ..inner };
    let Some(subject) = subject else {
        return DetailLayout {
            area,
            subject: None,
            boxed: true,
            form,
            heading,
            facts: empty,
            fact_lines: Vec::new(),
            overflow: None,
            actions: empty,
            action_zones: Vec::new(),
            preview: None,
            no_room: None,
            note: Vec::new(),
            sheet: false,
        };
    };

    let roster = pane_roster(view, ui, &subject, list_rows);
    let action_lines = wrap_actions(
        &roster,
        inner.width.saturating_sub(ACTION_INDENT),
        ui.design().glyphs(),
    );
    let sheet = sheet_card(view, ui, Some(&subject));
    let lines = detail_fact_lines(view, ui, &subject, (inner, form), action_lines.len());
    let fit = Fit {
        lines: &lines,
        route: match subject {
            InfoSubject::Card(_) => FullFactsRoute::AgentInfoKey,
            InfoSubject::Crypt(_) | InfoSubject::Chamber(_) => FullFactsRoute::InfoKey,
            InfoSubject::Finder(_) => FullFactsRoute::FinderRow,
        },
        title_cut: form == PaneForm::Facts
            && cell_width(&boxed_title(&pane_title(view, ui, &subject))) > heading.width,
        sheet: sheet.map(|_| ui.design().glyphs().tier()),
    };
    let action_count = u16::try_from(action_lines.len()).unwrap_or(u16::MAX);
    let bottom = inner.y + inner.height;
    let mut stack = stack_detail(inner, inner.y, action_count, fit);
    let below_actions = stack.actions.y + stack.actions.height;
    let left = bottom.saturating_sub(below_actions);

    let (preview, no_room) = match subject {
        // One blank line, then the preview's rule line and its rows (the toy's layout `5`).
        InfoSubject::Card(_) if left >= PREVIEW_GAP + PREVIEW_MIN_ROWS => (
            Some(Rect {
                x: inner.x,
                y: below_actions + PREVIEW_GAP,
                width: inner.width,
                height: left - PREVIEW_GAP,
            }),
            None,
        ),
        // No room for the preview: the pane says so in the action area's last line.
        InfoSubject::Card(_) => (
            None,
            place_no_room(inner, inner.y, &action_lines, fit, &mut stack),
        ),
        InfoSubject::Crypt(_) | InfoSubject::Chamber(_) | InfoSubject::Finder(_) => (None, None),
    };
    let action_zones = zones_of(
        action_lines,
        Rect {
            x: stack.actions.x + ACTION_INDENT,
            ..stack.actions
        },
    );

    DetailLayout {
        area,
        subject: Some(subject),
        boxed: true,
        form,
        heading,
        facts: stack.facts,
        fact_lines: lines.into_iter().take(stack.shown).collect(),
        overflow: stack.overflow,
        actions: stack.actions,
        action_zones,
        preview,
        no_room,
        note: Vec::new(),
        sheet: sheet.is_some(),
    }
}

/// The agent the narrow `I` draws the character sheet for (`ADR-0052`): the
/// immersive mode's info overlay on an agent opened from the list, in a `content` area too narrow
/// for a detail pane (below 105 columns), when its Card is drawn this tick.
pub(super) fn narrow_info_card<'a>(
    view: &UiView<'a>,
    ui: &UiState,
    content: Rect,
) -> Option<&'a Card> {
    if !ui.immersive() || pane_width(content.width).is_some() {
        return None;
    }
    let Overlay::Info {
        subject: InfoSubject::Card(id),
        back: None,
        ..
    } = ui.overlay()
    else {
        return None;
    };
    view.derived.cards.iter().find(|card| card.id == *id)
}

/// The narrow `I`'s geometry in `content` at the overlay's own scroll, when it draws the sheet.
fn narrow_info_sheet(view: &UiView<'_>, ui: &UiState, content: Rect) -> Option<DetailLayout> {
    let card = narrow_info_card(view, ui, content)?;
    let scroll = match ui.overlay() {
        Overlay::Info { scroll, .. } => *scroll,
        _ => 0,
    };
    Some(info_sheet_layout(view, ui, content, card, scroll))
}

/// The narrow `I`'s one scrolling column (`ADR-0052`), top to bottom: the compact
/// sheet, a blank, the action lines (less `I every fact`, the surface itself), a blank, the Journal
/// — its header and rows filling what the first screen has left, or the one no-room line — a blank,
/// the rule `── every fact ` and today's complete `I` lines.
struct InfoColumn {
    /// The compact sheet's lines.
    sheet: Vec<DetailLine>,
    /// The action lines, wrapped to the body's width less [`ACTION_INDENT`].
    actions: Vec<ActionLine>,
    /// How many lines the Journal takes, `None` when it is the no-room words instead.
    journal: Option<u16>,
    /// The no-room words, wrapped to the body's width: one line from 23 cells up.
    no_room: Vec<String>,
    /// Today's complete `I` lines, wrapped at the body's width.
    facts: Vec<String>,
}

impl InfoColumn {
    /// The column for `card` in a body `body`: the Journal takes what the first screen leaves after
    /// the sheet and the actions, or is the no-room line when that is under
    /// [`PREVIEW_MIN_ROWS`].
    fn of(view: &UiView<'_>, ui: &UiState, card: &Card, body: Rect) -> Self {
        // The compact sheet draws the full portrait from 80 columns and the 4 × 2 one below
        // (`ADR-0053`, I33).
        let portrait = if body.width >= NARROW_I_FULL_PORTRAIT {
            immersive::Portrait::Full
        } else {
            immersive::Portrait::Reduced
        };
        let sheet = immersive::compact_sheet(view, ui, card, body.width, portrait);
        let subject = InfoSubject::Card(card.id.clone());
        let roster = info_roster(view, ui, &subject);
        let actions = wrap_actions(
            &roster,
            body.width.saturating_sub(ACTION_INDENT),
            ui.design().glyphs(),
        );
        let above = sheet.len() + 1 + actions.len() + 1;
        let left = usize::from(body.height).saturating_sub(above);
        let journal = u16::try_from(left)
            .ok()
            .filter(|left| *left >= PREVIEW_MIN_ROWS);
        Self {
            sheet,
            actions,
            journal,
            no_room: sheet_words(NO_ROOM_JOURNAL, body.width),
            facts: super::info_display_lines(view, ui, &subject, body.width),
        }
    }

    /// The rows before the Journal: the sheet, a blank, the actions and a blank.
    fn journal_start(&self) -> usize {
        self.sheet.len() + 1 + self.actions.len() + 1
    }

    /// How many rows the Journal (or its no-room line) takes.
    fn journal_len(&self) -> usize {
        self.journal.map_or(self.no_room.len().max(1), usize::from)
    }

    /// The first row of the closing blank and rule.
    fn rule_row(&self) -> usize {
        self.journal_start() + self.journal_len() + 1
    }

    /// The column's rows in all.
    fn total(&self) -> usize {
        self.rule_row() + 1 + self.facts.len()
    }
}

/// The actions the narrow `I` offers for `subject`: the list's roster for the selected agent row
/// (`detail_actions`) less `I every fact` — empty when the selection is not this agent's row.
fn info_roster(
    view: &UiView<'_>,
    ui: &UiState,
    subject: &InfoSubject,
) -> Vec<(&'static str, ActionKey)> {
    let all_rows = ui.list_rows(view);
    let selected = ui
        .selection()
        .and_then(|selection| all_rows.iter().find(|row| row.is_selected_by(selection)));
    let Some(row) = selected else {
        return Vec::new();
    };
    if subject_of(ui, &all_rows).as_ref() != Some(subject) {
        return Vec::new();
    }
    let lineage = matches!(
        row_fold(view, row, ui.dead_agents()),
        Some(RowFold {
            fold: Fold::Lineage(_),
            ..
        })
    );
    detail_actions(view, ui.words(), subject, lineage)
        .into_iter()
        .filter(|(_, key)| key.0.code != KeyCode::Char('I'))
        .collect()
}

/// The largest scroll the narrow `I` takes in `content`: the column's last row on the body's last
/// line (`0` when everything fits).
pub(super) fn info_sheet_limit(view: &UiView<'_>, ui: &UiState, card: &Card, body: Rect) -> u16 {
    let column = InfoColumn::of(view, ui, card, body);
    u16::try_from(column.total().saturating_sub(usize::from(body.height))).unwrap_or(u16::MAX)
}

/// The narrow `I`'s geometry in `content` at `scroll` (clamped to the column's end): the body
/// below the overlay's title, the sheet's rows, the action zones and the Journal's rows that are
/// on screen ([`FrameLayout::info_sheet`]).
fn info_sheet_layout(
    view: &UiView<'_>,
    ui: &UiState,
    content: Rect,
    card: &Card,
    scroll: u16,
) -> DetailLayout {
    let body = super::overlay_layout(content).0;
    let column = InfoColumn::of(view, ui, card, body);
    let skip = usize::from(scroll).min(column.total().saturating_sub(usize::from(body.height)));
    let shown = |row: usize| (skip..skip + usize::from(body.height)).contains(&row);
    let y_of = |row: usize| body.y + u16::try_from(row - skip).unwrap_or(0);
    let actions_start = column.sheet.len() + 1;
    let mut zones: Vec<ActionZone> = Vec::new();
    let mut action_rows: Vec<u16> = Vec::new();
    for (at, line) in column.actions.iter().enumerate() {
        let row = actions_start + at;
        if !shown(row) {
            continue;
        }
        action_rows.push(y_of(row));
        for (x, label, key) in line {
            zones.push(ActionZone {
                area: Rect::new(body.x + ACTION_INDENT + x, y_of(row), cell_width(label), 1),
                label: label.clone(),
                key: *key,
            });
        }
    }
    let actions = match (action_rows.first(), action_rows.last()) {
        (Some(first), Some(last)) => Rect::new(body.x, *first, body.width, last - first + 1),
        _ => Rect::new(body.x, body.y, body.width, 0),
    };
    let start = column.journal_start();
    let visible: Vec<usize> = (start..start + column.journal_len())
        .filter(|row| shown(*row))
        .collect();
    let (preview, no_room) = match (column.journal, visible.first(), visible.last()) {
        (Some(_), Some(first), Some(last)) => (
            Some(Rect::new(
                body.x,
                y_of(*first),
                body.width,
                u16::try_from(last - first + 1).unwrap_or(1),
            )),
            None,
        ),
        (None, Some(first), Some(last)) => (
            None,
            Some(Rect::new(
                body.x,
                y_of(*first),
                body.width,
                u16::try_from(last - first + 1).unwrap_or(1),
            )),
        ),
        _ => (None, None),
    };
    DetailLayout {
        area: content,
        subject: Some(InfoSubject::Card(card.id.clone())),
        boxed: false,
        form: PaneForm::Facts,
        heading: Rect::new(content.x, content.y, content.width, content.height.min(1)),
        facts: body,
        fact_lines: column
            .sheet
            .iter()
            .enumerate()
            .filter(|(at, _)| shown(*at))
            .map(|(_, line)| line.clone())
            .collect(),
        overflow: None,
        actions,
        action_zones: zones,
        preview,
        no_room,
        note: Vec::new(),
        sheet: true,
    }
}

/// Draws the narrow `I` (`ADR-0052`) into `body`, `scroll` rows down its column (clamped to the
/// end): the compact sheet, the actions, the Journal — the preview's own lines, read only while one
/// of them is on screen — the rule and today's complete `I`.
pub(super) fn draw_info_sheet(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
    scroll: u16,
    (area, body): (Rect, Rect),
) {
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    let column = InfoColumn::of(view, ui, card, body);
    let skip = usize::from(scroll).min(column.total().saturating_sub(usize::from(body.height)));
    let journal_start = column.journal_start();
    let journal = column
        .journal
        .map(|height| preview_content(view, glyphs, &card.id, (body.width, height), (true, true)));
    let rule = super::immersive::rule_line(ui, "every fact", body.width);
    let primary = Style::default().fg(theme.color(RoleName::TextPrimary));
    for (offset, row) in (skip..skip + usize::from(body.height)).enumerate() {
        let y = body.y + u16::try_from(offset).unwrap_or(0);
        if row >= column.total() {
            break;
        }
        if let Some(line) = column.sheet.get(row) {
            draw_clipped(buf, glyphs, (body.x, y, body.width), line);
        } else if row < journal_start {
            // The blanks, and the action lines (their zones draw them below).
        } else if row < journal_start + column.journal_len() {
            let at = row - journal_start;
            match &journal {
                Some(content) => {
                    if let Some((text, status)) = content.get(at) {
                        let style = if *status { dim } else { Style::default() };
                        buf.set_string(body.x, y, text, style);
                    }
                }
                None => {
                    if let Some(text) = column.no_room.get(at) {
                        buf.set_string(body.x, y, text, dim);
                    }
                }
            }
        } else if row == column.rule_row() {
            draw_clipped(buf, glyphs, (body.x, y, body.width), &rule);
        } else if row > column.rule_row()
            && let Some(line) = column.facts.get(row - column.rule_row() - 1)
        {
            buf.set_stringn(body.x, y, line, usize::from(body.width), primary);
        }
    }
    let layout = info_sheet_layout(view, ui, area, card, scroll);
    draw_action_zones(buf, theme, &layout.action_zones, dim);
}

/// The short form's geometry in `area` for `subject` (`ADR-0037` "No L", the toy's
/// `detail_narrow`): the same rounded box as [`detail_layout`]'s, its title on the top border
/// ([`short_title`]), then one fact per line ([`short_facts`]), each word-wrapped to the box's
/// inner width, no labels. No actions, no preview (so [`preview_target`] reads nothing), no
/// places, no click zones. Lines that do not fit the pane's height give their last row to the
/// overflow line, as the facts form's do; the title is cut on the border like any title and is
/// not counted, since the short form names it to say what is described, not to spell it whole.
/// Nothing selected: the box alone, no title and no lines.
fn detail_short(
    view: &UiView<'_>,
    ui: &UiState,
    area: Rect,
    subject: Option<InfoSubject>,
) -> DetailLayout {
    let inner = Rect {
        x: area.x + area.width.min(1),
        y: area.y + area.height.min(1),
        width: area.width.saturating_sub(2),
        height: area.height.saturating_sub(2),
    };
    let heading = Rect {
        y: area.y,
        height: area.height.min(1),
        ..inner
    };
    let lines: Vec<DetailLine> = subject.as_ref().map_or_else(Vec::new, |subject| {
        short_facts(view, ui, subject)
            .into_iter()
            .flat_map(|fact| wrap_fact(fact, inner.width))
            .collect()
    });
    let route = match &subject {
        Some(InfoSubject::Card(_)) => FullFactsRoute::AgentInfoKey,
        Some(InfoSubject::Crypt(_) | InfoSubject::Chamber(_)) | None => FullFactsRoute::InfoKey,
        Some(InfoSubject::Finder(_)) => FullFactsRoute::FinderRow,
    };
    let fit = Fit {
        lines: &lines,
        route,
        title_cut: false,
        sheet: None,
    };
    let (shown, overflow) = fit_facts(fit, inner.height, inner.width);
    let facts_height = u16::try_from(shown)
        .unwrap_or(u16::MAX)
        .saturating_add(u16::from(overflow.is_some() && inner.height > 0));
    let facts = Rect {
        height: facts_height,
        ..inner
    };
    DetailLayout {
        area,
        subject,
        boxed: true,
        form: PaneForm::Short,
        heading,
        facts,
        fact_lines: lines.into_iter().take(shown).collect(),
        overflow,
        actions: Rect {
            y: facts.y + facts.height,
            height: 0,
            ..inner
        },
        action_zones: Vec::new(),
        preview: None,
        no_room: None,
        note: Vec::new(),
        sheet: false,
    }
}

/// The short form's title on the top border (`ADR-0037`): an agent's title, `ψ <short name>`
/// for a linked worktree and `⌂ <project>` for the project's own folder, a project's name — each
/// minted inert by the function that spells it.
fn short_title(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> String {
    let glyphs = ui.design().glyphs();
    match subject {
        InfoSubject::Chamber(chamber) => find_chamber(view.derived, chamber).map_or_else(
            || "worktree".to_owned(),
            |(crypt, found)| {
                let name = if super::is_own_folder(found) {
                    crypt_title(crypt)
                } else {
                    worktree_name(crypt, found)
                };
                format!("{} {name}", super::chamber_glyph(glyphs, found))
            },
        ),
        InfoSubject::Crypt(_) | InfoSubject::Card(_) | InfoSubject::Finder(_) => {
            pane_title(view, ui, subject)
        }
    }
}

/// The short form's facts for `subject`, one per entry, unlabelled (`ADR-0037`, intent "The short
/// form"; the toy's `detail_narrow`):
///
/// - an **agent** (a folded ancestor included): its state glyph and word in the state's colour
///   with its age; its reason — the word the row's reason column shows (`ADR-0035`'s honesty
///   word, else the Cause, else the plain state word); its worktree as the row names it
///   (`ψ <short>` or `⌂ main`), when one is drawn; its harness's full name;
/// - a **worktree**: its cells and `✎` as the row draws them, spaced; its cells in words, one
///   part per line ([`cells_word_parts`]); its branch; every agent's glyph, most urgent first —
///   the Dead included whatever `.` chooses for the list, since `.` is a view preference of the
///   list's rows, not a fact about the worktree (intent "The short form": "every agent's glyph");
/// - a **project**: its attention counts (`◆n ✓m ◐k`, each only when non-zero, as its header);
///   its worktree count.
///
/// A subject this tick does not hold has no facts.
fn short_facts(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> Vec<Vec<Span<'static>>> {
    let design = ui.design();
    let theme = design.theme();
    let glyphs = design.glyphs();
    let words = ui.words();
    let dim = fg(theme, RoleName::TextDim);
    let secondary = fg(theme, RoleName::TextSecondary);
    match subject {
        InfoSubject::Card(id) => {
            let Some(card) = view.derived.cards.iter().find(|card| card.id == *id) else {
                return Vec::new();
            };
            let mut facts = vec![
                vec![
                    Span::styled(
                        format!(
                            "{} {}",
                            glyphs.state(card.state),
                            state_label_in(card.state, words)
                        ),
                        Style::default().fg(theme.state_color(card.state)),
                    ),
                    Span::styled(format!(" {}", super::card_age(view, &card.id)), dim),
                ],
                vec![Span::styled(super::reason_word(card, words), secondary)],
            ];
            if let Some((crypt, chamber)) = chamber_of_card(view.derived, &card.id) {
                facts.push(vec![Span::styled(
                    format!(
                        "{} {}",
                        super::chamber_glyph(glyphs, chamber),
                        worktree_name(crypt, chamber)
                    ),
                    secondary,
                )]);
            }
            facts.push(vec![Span::styled(card.id.harness.display_name(), dim)]);
            facts
        }
        InfoSubject::Chamber(chamber) => worktree_short_facts(view, ui, chamber),
        InfoSubject::Crypt(crypt) => {
            let Some(found) = super::find_crypt(view, crypt) else {
                return Vec::new();
            };
            let counts = CryptCounts::of(view, found.cards.iter());
            let mut attention = Vec::new();
            for (state, count) in [
                (CardState::Waiting, counts.waiting),
                (CardState::Done, counts.done),
                (CardState::Busy, counts.busy),
            ] {
                if count == 0 {
                    continue;
                }
                if !attention.is_empty() {
                    attention.push(Span::raw(" "));
                }
                attention.push(Span::styled(
                    format!("{}{count}", glyphs.state(state)),
                    Style::default().fg(theme.state_color(state)),
                ));
            }
            let mut facts = Vec::new();
            if !attention.is_empty() {
                facts.push(attention);
            }
            let worktrees = found.chambers.len();
            facts.push(vec![Span::styled(
                format!(
                    "{worktrees} {}",
                    if worktrees == 1 {
                        "worktree"
                    } else {
                        "worktrees"
                    }
                ),
                secondary,
            )]);
            facts
        }
        InfoSubject::Finder(_) => Vec::new(),
    }
}

/// [`short_facts`] for a worktree: its cells and `✎` as the row draws them, spaced; its cells in
/// words, one part per line; its branch; every agent's glyph — the Dead included even while `.`
/// hides them from the list, which is a view preference, not a fact about the worktree. A
/// worktree this tick does not draw has no facts.
fn worktree_short_facts(
    view: &UiView<'_>,
    ui: &UiState,
    chamber: &agentlemancer_core::domain::ChamberId,
) -> Vec<Vec<Span<'static>>> {
    let Some((crypt, found)) = find_chamber(view.derived, chamber) else {
        return Vec::new();
    };
    let design = ui.design();
    let theme = design.theme();
    let dim = fg(theme, RoleName::TextDim);
    let secondary = fg(theme, RoleName::TextSecondary);
    let mut facts = Vec::new();
    let cells = worktree_cells(view, crypt, found);
    let mut marks = Vec::new();
    if cells.is_some() {
        marks.extend(cell_spans(cells, true, design));
    }
    if let Some(dirty) = super::dirty_span(found, design) {
        if !marks.is_empty() {
            marks.push(Span::raw(" "));
        }
        marks.push(dirty);
    }
    if !marks.is_empty() {
        facts.push(marks);
    }
    facts.extend(
        cells_word_parts(view, design.glyphs(), crypt, found)
            .into_iter()
            .map(|part| vec![Span::styled(part, secondary)]),
    );
    if let Some(branch) = &found.branch {
        facts.push(vec![Span::styled(inert(branch.as_str()), dim)]);
    }
    let states: Vec<CardState> = found
        .cards
        .iter()
        .filter_map(|card| view.derived.cards.iter().find(|c| c.id == *card))
        .map(|card| card.state)
        .collect();
    let agents = every_agent_glyph(&states, design);
    if !agents.is_empty() {
        facts.push(agents);
    }
    facts
}

/// One fact's spans word-wrapped into lines of at most `width` cells (the short form's "one fact
/// per line, wrapped"): words are the runs between single spaces, a word may span several styled
/// spans, and one word wider than a whole line is broken across lines of its own between
/// grapheme clusters, each keeping its span's style. Every width is measured grapheme by grapheme
/// as the buffer draws it ([`super::display_cells`]), so a flag, a ZWJ family or a base with its
/// combining marks is never split. A fact with no words has no lines.
pub(super) fn wrap_fact(spans: Vec<Span<'static>>, width: u16) -> Vec<DetailLine> {
    if width == 0 {
        return Vec::new();
    }
    let mut words: Vec<Vec<Span<'static>>> = Vec::new();
    let mut open = false;
    for span in spans {
        for (at, piece) in span.content.split(' ').enumerate() {
            if at > 0 {
                open = false;
            }
            if piece.is_empty() {
                continue;
            }
            if !open {
                words.push(Vec::new());
                open = true;
            }
            if let Some(word) = words.last_mut() {
                word.push(Span::styled(piece.to_owned(), span.style));
            }
        }
    }
    let mut lines: Vec<Vec<Span<'static>>> = Vec::new();
    let mut line: Vec<Span<'static>> = Vec::new();
    let mut used: u16 = 0;
    for word in words {
        let cells: u16 = word
            .iter()
            .map(|span| super::display_cells(&span.content))
            .sum();
        let gap = u16::from(!line.is_empty());
        if used.saturating_add(gap).saturating_add(cells) <= width {
            if gap > 0 {
                line.push(Span::raw(" "));
            }
            line.extend(word);
            used = used + gap + cells;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        if cells <= width {
            line.extend(word);
            used = cells;
            continue;
        }
        // Wider than a whole line: broken between grapheme clusters, never past the edge.
        for span in word {
            let mut piece = String::new();
            for grapheme in span.styled_graphemes(Style::default()) {
                let grapheme_cells = grapheme.symbol.cell_width();
                if used > 0 && used.saturating_add(grapheme_cells) > width {
                    if !piece.is_empty() {
                        line.push(Span::styled(std::mem::take(&mut piece), span.style));
                    }
                    lines.push(std::mem::take(&mut line));
                    used = 0;
                }
                piece.push_str(grapheme.symbol);
                used = used.saturating_add(grapheme_cells);
            }
            if !piece.is_empty() {
                line.push(Span::styled(piece, span.style));
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines.into_iter().map(DetailLine::styled).collect()
}

/// Where an agent's pane with no room for the preview says so: after the last action
/// label when the last action line has room for it, else on one more action row, which `stack`
/// is re-laid out to give up from the facts (their overflow line then counts what that hid) —
/// never dropped for want of a spare row. `None` only when not even that row exists. Either way
/// it starts at the action lines' indent ([`ACTION_INDENT`]), whose columns `action_lines` holds.
/// The sheet's words (`Journal needs more room`) are exact: when they do not fit one line of the
/// room they wrap, and the re-laid stack gives up as many action rows as they take
/// (`ADR-0053`).
fn place_no_room(
    inner: Rect,
    below_heading: u16,
    action_lines: &[ActionLine],
    fit: Fit<'_>,
    stack: &mut Stack,
) -> Option<Rect> {
    let label = cell_width(NO_ROOM);
    let room = inner.width.saturating_sub(ACTION_INDENT);
    let left = inner.x + inner.width.min(ACTION_INDENT);
    let action_count = u16::try_from(action_lines.len()).unwrap_or(u16::MAX);
    let rows = if fit.sheet.is_some() {
        u16::try_from(sheet_words(NO_ROOM_JOURNAL, room).len())
            .unwrap_or(u16::MAX)
            .max(1)
    } else {
        1
    };
    let every_line_drawn = stack.actions.height == action_count && action_count > 0;
    let after_last = action_lines
        .last()
        .and_then(|line| line.iter().map(|(x, text, _)| x + cell_width(text)).max())
        .map(|end| end + cell_width(ACTION_SEPARATOR))
        .filter(|x| rows == 1 && every_line_drawn && x.saturating_add(label) <= room);
    if let Some(x) = after_last {
        let y = stack.actions.y + stack.actions.height - 1;
        return Some(Rect::new(left + x, y, label, 1));
    }
    *stack = stack_detail(inner, below_heading, action_count.saturating_add(rows), fit);
    let y = (stack.actions.y + stack.actions.height).saturating_sub(rows);
    (stack.actions.height >= action_count.saturating_add(rows)).then(|| {
        Rect::new(
            left,
            y,
            if rows == 1 { label.min(room) } else { room },
            rows,
        )
    })
}

/// What a selected agent's plain detail pane says when no preview fits (`ADR-0052`, Q44); the
/// immersive sheet says [`NO_ROOM_JOURNAL`]. Both are 23 cells, so a layout reserves the same room
/// for either.
const NO_ROOM: &str = "Preview needs more room";

/// What the immersive sheet says when no Journal fits.
const NO_ROOM_JOURNAL: &str = "Journal needs more room";

/// The width from which the narrow `I`'s compact sheet draws the full 12 × 6 portrait (`ADR-0053`,
/// I33); below it the 4 × 2 one.
const NARROW_I_FULL_PORTRAIT: u16 = 80;

/// What a pane fits into its fact rows, and what its overflow line names.
#[derive(Debug, Clone, Copy)]
struct Fit<'a> {
    /// The subject's lines, top to bottom.
    lines: &'a [DetailLine],
    /// The surface that shows everything the pane cannot.
    route: FullFactsRoute,
    /// The heading cuts the subject's title: one more thing the pane does not show whole, so it
    /// is counted like a clipped line (the overlay wraps the title whole).
    title_cut: bool,
    /// `Some` exactly when the pane wears the character sheet: the tier its overflow words
    /// (`+<n> facts · I all facts`) are spelled in, wrapped whole onto [`Overflow::rows`] rows.
    sheet: Option<GlyphTier>,
}

/// The character sheet's overflow words (`ADR-0052`, Q36): the count of facts not drawn and the
/// key to all of them, in the tier's separator.
fn sheet_overflow_words(count: u16, tier: GlyphTier) -> String {
    let join = match tier {
        GlyphTier::Ascii => "; ",
        GlyphTier::Unicode | GlyphTier::NerdFont => " \u{b7} ",
    };
    format!("+{count} facts{join}I all facts")
}

/// `words` wrapped by words to `width` cells — a word wider than the line broken between
/// graphemes — one string per row ([`wrap_fact`]'s rule, the one every sheet fact wraps by).
fn sheet_words(words: &str, width: u16) -> Vec<String> {
    wrap_fact(vec![Span::raw(words.to_owned())], width)
        .into_iter()
        .map(|line| line.text().to_owned())
        .collect()
}

/// The facts and actions stacked in `inner` below the heading: `action_rows` rows kept at the
/// pane's foot (as many as fit), one blank between them and the facts when there is room, and
/// the facts — after the overflow rule — in what is left.
struct Stack {
    shown: usize,
    overflow: Option<Overflow>,
    facts: Rect,
    actions: Rect,
}

/// Lays out [`Stack`] for `action_rows` action rows.
fn stack_detail(inner: Rect, below_heading: u16, action_rows: u16, fit: Fit<'_>) -> Stack {
    let avail = (inner.y + inner.height).saturating_sub(below_heading);
    let action_rows = action_rows.min(avail);
    let rest = avail - action_rows;
    // One blank between the facts and the actions, unless it would leave no fact row at all.
    let facts_room = if action_rows > 0 && rest >= 2 {
        rest - 1
    } else {
        rest
    };
    let (shown, overflow) = fit_facts(fit, facts_room, inner.width);
    let shown_rows = u16::try_from(shown).unwrap_or(u16::MAX);
    // The overflow's words take their rows after the facts; words that do not fit the room (a
    // sheet's, wrapped) leave the facts rectangle empty (`ADR-0053`).
    let facts_height = match &overflow {
        Some(overflow) if facts_room > 0 => {
            let height = shown_rows.saturating_add(overflow.rows);
            if height <= facts_room { height } else { 0 }
        }
        Some(_) | None => shown_rows,
    };
    let facts = Rect {
        x: inner.x,
        y: below_heading,
        width: inner.width,
        height: facts_height,
    };
    let gap = u16::from(action_rows > 0 && rest > facts_height);
    let actions = Rect {
        x: inner.x,
        y: facts.y + facts.height + gap,
        width: inner.width,
        height: action_rows,
    };
    Stack {
        shown,
        overflow,
        facts,
        actions,
    }
}

/// How many of the lines the fact rows draw in `room` rows of `width` cells, and the overflow
/// that says what they could not: everything fits whole (the title included) → all of them and
/// no overflow; otherwise the last row is the overflow line, counting the lines not drawn (never
/// a blank between sections) and the lines drawn clipped, the cut title among them.
///
/// On the character sheet the overflow's words are exact and wrap, so they take
/// [`Overflow::rows`] rows; `k`, the rows reserved, grows until the words the count makes fit them
/// (`ADR-0053`). When the words need more rows than `room` holds, nothing is drawn and the overflow
/// stays, with its rows, for the layout to give a facts rectangle of no height.
fn fit_facts(fit: Fit<'_>, room: u16, width: u16) -> (usize, Option<Overflow>) {
    let lines = fit.lines;
    let total = lines.len();
    let room = usize::from(room);
    let clipped = |shown: &[DetailLine]| {
        shown
            .iter()
            .filter(|line| cell_width(line.text()) > width)
            .count()
            + usize::from(fit.title_cut)
    };
    if total <= room && clipped(lines) == 0 {
        return (total, None);
    }
    let overflow_of = |shown: usize, rows: u16| Overflow {
        hidden_lines: u16::try_from(
            lines[shown..]
                .iter()
                .filter(|line| !line.is_blank())
                .count(),
        )
        .unwrap_or(u16::MAX),
        clipped_lines: u16::try_from(clipped(&lines[..shown])).unwrap_or(u16::MAX),
        route: fit.route,
        rows,
    };
    let Some(tier) = fit.sheet else {
        let shown = if room == 0 {
            0
        } else if total < room {
            total
        } else {
            room - 1
        };
        return (shown, Some(overflow_of(shown, 1)));
    };
    let mut reserved = 1usize;
    loop {
        let shown = if total + reserved <= room {
            total
        } else {
            room.saturating_sub(reserved)
        };
        let overflow = overflow_of(shown, 1);
        let rows = sheet_words(&sheet_overflow_words(overflow.count(), tier), width).len();
        if rows <= reserved {
            return (
                shown,
                Some(Overflow {
                    rows: u16::try_from(rows).unwrap_or(u16::MAX),
                    ..overflow
                }),
            );
        }
        reserved = rows;
    }
}

/// The clickable zone of every action label drawn in `actions`, one action line per row.
fn zones_of(action_lines: Vec<ActionLine>, actions: Rect) -> Vec<ActionZone> {
    action_lines
        .into_iter()
        .take(usize::from(actions.height))
        .zip(actions.y..)
        .flat_map(|(line, y)| {
            line.into_iter().map(move |(x, label, key)| ActionZone {
                area: Rect {
                    x: actions.x + x,
                    y,
                    width: cell_width(&label),
                    height: 1,
                },
                label,
                key,
            })
        })
        .collect()
}

/// The action labels laid out in lines of `width` cells, wrapped only between labels: each
/// label's column, its text (cut only when one label alone is wider than the pane) and its key.
fn wrap_actions(roster: &[(&str, ActionKey)], width: u16, glyphs: Glyphs) -> Vec<ActionLine> {
    let mut lines: Vec<ActionLine> = Vec::new();
    if width == 0 {
        return lines;
    }
    let separator = cell_width(ACTION_SEPARATOR);
    let mut line: ActionLine = Vec::new();
    let mut used: u16 = 0;
    for (text, key) in roster {
        let label = truncate_in(text, width, glyphs);
        let cells = cell_width(&label);
        let mut x = if line.is_empty() { 0 } else { used + separator };
        if !line.is_empty() && x.saturating_add(cells) > width {
            lines.push(std::mem::take(&mut line));
            x = 0;
        }
        line.push((x, label, *key));
        used = x + cells;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// One line of action labels: each label's column within the line, its text, and its key.
type ActionLine = Vec<(u16, String, ActionKey)>;

/// Every fact of `subject`, one `label: value` line each (`ADR-0033`): what the info overlay
/// draws (wrapped, so every character is reachable) and the full-screen Finder's pane draws
/// (clipped). The detail pane's facts form draws its curated sections instead (`ADR-0035`);
/// every line it leaves out is here, so `i` loses nothing.
///
/// - A **worktree**: [`info_lines`] — its git facts, upstream and last commit included — then
///   `PR:` (or `PR #n …` when a pull request is known) and, for a known pull request, `checks:`,
///   then `cells:` (the cells in words, [`cells_words`]), then `hidden:`, `places:` and one
///   `agent:` line per agent. The `PR:`, `checks:` and `cells:` lines [show the pull
///   request](DetailLine::shows_pr).
/// - A **project**: [`project_info_lines`] — its first four lines unchanged — then `kind:`,
///   `hidden:`, `worktrees:` and the agents by state.
/// - An **agent**: its state, the reason when the Card's own line shows one, `since:`, harness and
///   session, folder, project, worktree and branch, pane, its process, and its badges.
///
/// Every value is spelled by the function the info overlay already used (`spell`, `age_words`,
/// `inert`), and one line says so when the subject is not drawn this tick.
#[must_use]
pub fn detail_lines(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> Vec<DetailLine> {
    let glyphs = ui.design().glyphs();
    let lines = match subject {
        InfoSubject::Chamber(chamber) => {
            let mut lines: Vec<DetailLine> = info_lines(view, glyphs, chamber)
                .into_iter()
                .map(DetailLine::plain)
                .collect();
            if let Some((crypt, found)) = find_chamber(view.derived, chamber) {
                lines.extend(
                    pr_lines(view, glyphs, &crypt.id, found)
                        .into_iter()
                        .map(|line| DetailLine::plain(line).with_pr()),
                );
                lines.push(
                    DetailLine::plain(format!(
                        "cells: {}",
                        cells_words(view, glyphs, crypt, found)
                    ))
                    .with_pr(),
                );
                lines.extend(
                    chamber_lines(view, ui, found)
                        .into_iter()
                        .map(DetailLine::plain),
                );
            }
            return lines;
        }
        InfoSubject::Crypt(crypt) => {
            let mut lines = project_info_lines(view, glyphs, crypt);
            if let Some(found) = super::find_crypt(view, crypt) {
                lines.extend(project_lines(view, ui, found));
            }
            lines
        }
        InfoSubject::Card(card) => card_info_lines(view, ui, card),
        InfoSubject::Finder(FinderPick::Session(id)) => session_info_lines(view, ui, id),
        InfoSubject::Finder(FinderPick::Crypt(id)) => finder_crypt_info_lines(view, ui, id),
    };
    lines.into_iter().map(DetailLine::plain).collect()
}

/// The width of the label column the facts form aligns its values to, after the two-cell indent
/// (`{:<12}`, the toy's `kv`).
pub(super) const LABEL_WIDTH: usize = 12;

/// The git fact lane's refresh (`ADR-0032`, its 10 s TTL; [`REPO_CACHE_TTL_MILLIS`]): a git fact
/// older than twice this says its age in the pane ([`stale_age`]); younger, it is as fresh as the
/// lane keeps it and no age is drawn (`ADR-0035`, R21).
const GIT_REFRESH_MILLIS: u64 = REPO_CACHE_TTL_MILLIS;

/// The facts form's lines for `subject` (`ADR-0035`): the curated sections, every
/// internal left to the `i` overlay ([`detail_lines`]). One line saying so when the subject is not
/// drawn this tick.
fn pane_lines(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> Vec<DetailLine> {
    let lines = match subject {
        InfoSubject::Chamber(chamber) => match find_chamber(view.derived, chamber) {
            Some((crypt, found)) => return worktree_pane(view, ui, crypt, found),
            None => info_lines(view, ui.design().glyphs(), chamber),
        },
        InfoSubject::Crypt(crypt) => match super::find_crypt(view, crypt) {
            Some(found) => return project_pane(view, ui, found),
            None => project_info_lines(view, ui.design().glyphs(), crypt),
        },
        InfoSubject::Card(card) => {
            match view.derived.cards.iter().find(|found| found.id == *card) {
                Some(found) => return agent_pane(view, ui, found),
                None => card_info_lines(view, ui, card),
            }
        }
        InfoSubject::Finder(_) => return detail_lines(view, ui, subject),
    };
    lines.into_iter().map(DetailLine::plain).collect()
}

/// `role`'s colour as a style.
pub(super) fn fg(theme: &Theme, role: RoleName) -> Style {
    Style::default().fg(theme.color(role))
}

/// A section's head (`status`, `changes`, `agents 3`), bold.
pub(super) fn head(theme: &Theme, text: String) -> DetailLine {
    DetailLine::styled(vec![Span::styled(
        text,
        fg(theme, RoleName::TextSecondary).add_modifier(Modifier::BOLD),
    )])
}

/// One labelled line: the label dim in its aligned column, then `value`. A label that already
/// fills the column is followed by one blank, so it never runs into its value.
pub(super) fn kv(theme: &Theme, label: &str, value: Vec<Span<'static>>) -> DetailLine {
    let mut spans = Vec::with_capacity(value.len() + 1);
    let gap = if label.chars().count() >= LABEL_WIDTH {
        " "
    } else {
        ""
    };
    spans.push(Span::styled(
        format!("  {label:<LABEL_WIDTH$}{gap}"),
        fg(theme, RoleName::TextDim),
    ));
    spans.extend(value);
    DetailLine::styled(spans)
}

/// The blank between two sections.
pub(super) fn blank() -> DetailLine {
    DetailLine::plain(String::new())
}

/// An indented dim line under a section head (`none`).
fn note(theme: &Theme, text: &str) -> DetailLine {
    DetailLine::styled(vec![Span::styled(
        format!("  {text}"),
        fg(theme, RoleName::TextDim),
    )])
}

/// ` · 3m ago` (the separator `glyphs`') when `learned` is older than **twice** `refresh` at this
/// frame — a fact its lane should have refreshed by now and did not (R21); `None` for a
/// fresh fact, and without a clock. Twice, not once: with many worktrees a lane round runs a
/// little past its refresh, and a threshold of one refresh would flicker an age in on every fact
/// a round reaches late.
pub(super) fn stale_age(
    glyphs: Glyphs,
    now: Option<ElapsedMillis>,
    learned: ElapsedMillis,
    refresh: u64,
) -> Option<String> {
    let now = now?;
    (now.as_u64().saturating_sub(learned.as_u64()) > refresh.saturating_mul(2)).then(|| {
        format!(
            "{}{}",
            glyphs.separator(),
            super::age_words(Some(now), learned)
        )
    })
}

/// One git answer in the pane: the value `known` spells, with its age only when stale; `Unknown
/// — <reason>`; `not looked at yet`; or the not-applicable reason (`no commit yet`, `this is the
/// base`). The separator and the dash are `design`'s tier's.
fn answer_spans<T>(
    view: &UiView<'_>,
    design: &Design,
    answer: &GitAnswer<T>,
    known: impl FnOnce(&T) -> Vec<Span<'static>>,
) -> Vec<Span<'static>> {
    answer_spans_aged(view, design, answer, true, known)
}

/// [`answer_spans`] for an answer the fact lane keeps by the sampled OIDs it was read from —
/// lines, each remote's ahead/behind, the last commit — which draws **no age** (ADR-0035's
/// bugfix-2 addendum, narrowing R21): it is served only while the refs lane still samples those
/// OIDs and is never asked again meanwhile, so an age would never mean "its lane should have
/// refreshed it by now".
fn kept_answer_spans<T>(
    view: &UiView<'_>,
    design: &Design,
    answer: &GitAnswer<T>,
    known: impl FnOnce(&T) -> Vec<Span<'static>>,
) -> Vec<Span<'static>> {
    answer_spans_aged(view, design, answer, false, known)
}

/// The body of [`answer_spans`] and [`kept_answer_spans`]: `aged` draws R21's stale age.
fn answer_spans_aged<T>(
    view: &UiView<'_>,
    design: &Design,
    answer: &GitAnswer<T>,
    aged: bool,
    known: impl FnOnce(&T) -> Vec<Span<'static>>,
) -> Vec<Span<'static>> {
    let theme = design.theme();
    let dim = fg(theme, RoleName::TextDim);
    match answer {
        GitAnswer::Known { value, learned } => {
            let mut spans = known(value);
            if aged
                && let Some(age) =
                    stale_age(design.glyphs(), view.now, *learned, GIT_REFRESH_MILLIS)
            {
                spans.push(Span::styled(age, dim));
            }
            spans
        }
        GitAnswer::Unknown(failure) => vec![Span::styled(
            format!("Unknown{}{}", design.glyphs().dash(), inert(&failure.found)),
            fg(theme, RoleName::TextSecondary),
        )],
        GitAnswer::NotAsked => vec![Span::styled("not looked at yet", dim)],
        GitAnswer::NotApplicable(reason) => {
            vec![Span::styled(super::inapplicable_words(*reason), dim)]
        }
    }
}

/// A worktree's pane: `status` (branch, the cells and their words, base, a gone
/// upstream), `changes` (lines and ahead/behind, uncommitted counts, the last commit, created),
/// `agents N` and `places N`.
fn worktree_pane(
    view: &UiView<'_>,
    ui: &UiState,
    crypt: &Crypt,
    found: &Chamber,
) -> Vec<DetailLine> {
    let design = ui.design();
    let theme = design.theme();
    let mut lines = vec![head(theme, "status".to_owned())];
    let branch = match (&found.branch, &found.location) {
        (Some(branch), _) => Span::styled(inert(branch.as_str()), fg(theme, RoleName::TextPrimary)),
        (
            None,
            GitAnswer::Known {
                value: Location::Detached,
                ..
            },
        ) => Span::styled("detached HEAD", fg(theme, RoleName::TextSecondary)),
        (None, _) => Span::styled("none named by a listing", fg(theme, RoleName::TextDim)),
    };
    lines.push(kv(theme, "branch", vec![branch]));
    lines.push(kv(theme, "cells", cells_spans(view, ui, crypt, found)).with_pr());
    lines.push(kv(theme, "base", base_spans(view, design, crypt)));
    if let GitAnswer::Known {
        value: Some(upstream),
        ..
    } = &found.upstream
        && upstream.gone
    {
        // The upstream's own answer, so a stale one says its age (R21).
        let gone = format!("{}: gone", inert(super::upstream_name(&upstream.name)));
        lines.push(kv(
            theme,
            "upstream",
            answer_spans(view, design, &found.upstream, |_| {
                vec![Span::styled(gone, fg(theme, RoleName::TextSecondary))]
            }),
        ));
    }
    lines.push(blank());
    lines.push(head(theme, "changes".to_owned()));
    lines.push(kv(theme, "lines", lines_spans(view, crypt, design, found)));
    lines.push(kv(theme, "uncommitted", uncommitted_spans(view, ui, found)));
    lines.push(kv(
        theme,
        "last commit",
        kept_answer_spans(view, design, &found.facts.last_commit, |commit| {
            vec![
                Span::styled(inert(&commit.subject), fg(theme, RoleName::TextPrimary)),
                Span::styled(
                    format!("{}{}", design.glyphs().separator(), commit.at.utc_minute()),
                    fg(theme, RoleName::TextDim),
                ),
            ]
        }),
    ));
    lines.push(kv(
        theme,
        "created",
        answer_spans(view, design, &found.created, |created| {
            vec![Span::styled(
                created.utc_minute(),
                fg(theme, RoleName::TextSecondary),
            )]
        }),
    ));
    lines.push(blank());
    lines.extend(agents_section(view, ui, found));
    lines.push(blank());
    lines.extend(places_section(view, ui, found));
    lines
}

/// The cells, spaced, then their words ([`cells_words`]), then the age of the facts the words
/// rest on when one of them is older than twice its lane's refresh ([`stale_age`], R21): the git
/// location and upstream behind a no-PR row's words ([`cells_git_learned`], 10 s) and the `gh`
/// answer (60 s). When more than one is stale the oldest says its age, so a fresh answer from one
/// lane never hides a stale fact from the other. A blank-celled row (R2) says why in words alone.
fn cells_spans(
    view: &UiView<'_>,
    ui: &UiState,
    crypt: &Crypt,
    found: &Chamber,
) -> Vec<Span<'static>> {
    let design = ui.design();
    let theme = design.theme();
    let cells = worktree_cells(view, crypt, found);
    let mut spans = Vec::new();
    if cells.is_some() {
        spans.extend(cell_spans(cells, true, design));
        spans.push(Span::raw("  "));
    }
    spans.push(Span::styled(
        cells_words(view, design.glyphs(), crypt, found),
        fg(theme, RoleName::TextSecondary),
    ));
    let gh = match view.cockpit.github().answer(&crypt.id, found) {
        PrAnswer::Known { learned, .. } => Some((learned, GH_TTL_MILLIS)),
        PrAnswer::Off | PrAnswer::NotAsked | PrAnswer::Unknown(_) | PrAnswer::NotApplicable(_) => {
            None
        }
    };
    let git = cells_git_learned(view, crypt, found).map(|learned| (learned, GIT_REFRESH_MILLIS));
    let stalest = [git, gh]
        .into_iter()
        .flatten()
        .filter_map(|(learned, refresh)| {
            stale_age(design.glyphs(), view.now, learned, refresh).map(|age| (learned, age))
        })
        .min_by_key(|(learned, _)| *learned);
    if let Some((_, age)) = stalest {
        spans.push(Span::styled(age, fg(theme, RoleName::TextDim)));
    }
    spans
}

/// The project's base branch and the rule that chose it, aged only when stale.
fn base_spans(view: &UiView<'_>, design: &Design, crypt: &Crypt) -> Vec<Span<'static>> {
    let theme = design.theme();
    match &crypt.kind {
        CryptKind::Repository { base, .. } => answer_spans(view, design, base, |base| {
            vec![Span::styled(
                super::base_name(base),
                fg(theme, RoleName::TextSecondary),
            )]
        }),
        CryptKind::Folder | CryptKind::Home | CryptKind::NoFolder => vec![Span::styled(
            super::inapplicable_words(Inapplicable::PlainFolder),
            fg(theme, RoleName::TextDim),
        )],
    }
}

/// The lines the branch's own work adds and removes (`+x` green, `−y` red, R10, the minus
/// `design`'s tier's) — or `merged` when the row's own facts prove the branch merged
/// ([`proven_merged`], W3), in the lines' place and with no age — then each remote holding the
/// branch with its ahead/behind as of the last fetch.
pub(super) fn lines_spans(
    view: &UiView<'_>,
    crypt: &Crypt,
    design: &Design,
    found: &Chamber,
) -> Vec<Span<'static>> {
    let theme = design.theme();
    let dim = fg(theme, RoleName::TextDim);
    let mut spans = if proven_merged(view, crypt, found) {
        vec![Span::styled("merged", fg(theme, RoleName::StateIdle))]
    } else {
        kept_answer_spans(view, design, &found.facts.lines, |(added, removed)| {
            vec![
                Span::styled(format!("+{added}"), fg(theme, RoleName::StateIdle)),
                Span::raw(" "),
                Span::styled(
                    format!("{}{removed}", design.glyphs().mark(Mark::Minus)),
                    fg(theme, RoleName::RoleDanger),
                ),
            ]
        })
    };
    if let GitAnswer::Known {
        value: Location::Pushed(remotes),
        ..
    } = &found.location
    {
        for remote in remotes {
            spans.push(Span::styled(design.glyphs().separator(), dim));
            spans.push(Span::styled(
                format!("{} ", inert(remote.remote.as_str())),
                fg(theme, RoleName::TextSecondary),
            ));
            spans.extend(kept_answer_spans(
                view,
                design,
                &remote.ahead_behind,
                |(ahead, behind)| {
                    vec![
                        Span::styled(format!("{ahead} ahead"), fg(theme, RoleName::RoleFacet)),
                        Span::styled(", ", dim),
                        Span::styled(
                            format!("{behind} behind"),
                            fg(theme, RoleName::StateWaiting),
                        ),
                    ]
                },
            ));
        }
    }
    spans
}

/// The uncommitted counts: `clean`, or `✎` and each non-zero count (`2 changed · 1 untracked`);
/// with any count not known, its answer instead — once when the three say the same (`not looked
/// at yet`), else each count with its own — so an Unknown never reads clean (R3).
pub(super) fn uncommitted_spans(
    view: &UiView<'_>,
    ui: &UiState,
    found: &Chamber,
) -> Vec<Span<'static>> {
    let design = ui.design();
    let theme = design.theme();
    let dim = fg(theme, RoleName::TextDim);
    let counts = [
        (&found.facts.changed, "changed"),
        (&found.facts.untracked, "untracked"),
        (&found.facts.conflicted, "conflicted"),
    ];
    let known: Option<Vec<(u32, ElapsedMillis, &str)>> = counts
        .iter()
        .map(|(answer, word)| match answer {
            GitAnswer::Known { value, learned } => Some((*value, *learned, *word)),
            GitAnswer::Unknown(_) | GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => None,
        })
        .collect();
    let Some(known) = known else {
        let each: Vec<Vec<Span<'static>>> = counts
            .iter()
            .map(|(answer, _)| {
                answer_spans(view, design, answer, |count| {
                    vec![Span::styled(
                        count.to_string(),
                        fg(theme, RoleName::TextSecondary),
                    )]
                })
            })
            .collect();
        if each.iter().all(|spans| *spans == each[0]) {
            return each.into_iter().next().unwrap_or_default();
        }
        let mut spans = Vec::new();
        for (at, ((_, word), answer)) in counts.iter().zip(each).enumerate() {
            if at > 0 {
                spans.push(Span::styled(design.glyphs().separator(), dim));
            }
            spans.push(Span::styled(format!("{word} "), dim));
            spans.extend(answer);
        }
        return spans;
    };
    let dirty: Vec<String> = known
        .iter()
        .filter(|(count, _, _)| *count > 0)
        .map(|(count, _, word)| format!("{count} {word}"))
        .collect();
    let mut spans = if dirty.is_empty() {
        vec![Span::styled("clean", dim)]
    } else {
        vec![
            Span::styled(
                ui.design().glyphs().structure(Structure::Dirty),
                fg(theme, RoleName::StateBusy),
            ),
            Span::raw(" "),
            Span::styled(
                dirty.join(design.glyphs().separator()),
                fg(theme, RoleName::TextSecondary),
            ),
        ]
    };
    if let Some(oldest) = known.iter().map(|(_, learned, _)| *learned).min()
        && let Some(age) = stale_age(design.glyphs(), view.now, oldest, GIT_REFRESH_MILLIS)
    {
        spans.push(Span::styled(age, dim));
    }
    spans
}

/// `agents N`, then one line per agent of the worktree: its glyph and state word in the state's
/// colour, its title, its harness's full name and how long it has been in its state.
fn agents_section(view: &UiView<'_>, ui: &UiState, found: &Chamber) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let words = ui.words();
    let mut lines = vec![head(theme, format!("agents {}", found.cards.len()))];
    if found.cards.is_empty() {
        lines.push(note(theme, "none"));
    }
    for id in &found.cards {
        let Some(card) = view.derived.cards.iter().find(|card| card.id == *id) else {
            lines.push(note(theme, Phrase::NoCardForSession.display(words)));
            continue;
        };
        let state = Style::default().fg(theme.state_color(card.state));
        lines.push(DetailLine::styled(vec![
            Span::styled(
                format!("  {} ", ui.design().glyphs().state(card.state)),
                state,
            ),
            Span::styled(format!("{:<9}", state_label_in(card.state, words)), state),
            Span::styled(
                inert(&display_title(&card.title, &card.folder)),
                fg(theme, RoleName::TextPrimary),
            ),
            Span::styled(
                format!(
                    "  {}{}{}",
                    card.id.harness.display_name(),
                    ui.design().glyphs().separator(),
                    super::card_age(view, &card.id)
                ),
                fg(theme, RoleName::TextDim),
            ),
        ]));
    }
    lines
}

/// `places N`, then one line per place of the worktree: its pane, the agent whose pane it is, its
/// tab (with the mux's title) and window, and whether it is parked in the Shadowrealm.
fn places_section(view: &UiView<'_>, ui: &UiState, found: &Chamber) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let sep = ui.design().glyphs().separator();
    let dim = fg(theme, RoleName::TextDim);
    let mut lines = vec![head(theme, format!("places {}", found.places.len()))];
    if found.places.is_empty() {
        let dash = ui.design().glyphs().dash();
        lines.push(note(
            theme,
            &format!("none open{dash}enter opens a tab here"),
        ));
    }
    for place in &found.places {
        let mut spans = vec![Span::styled(
            format!("  pane {}", place.pane.pane().as_u64()),
            fg(theme, RoleName::TextPrimary),
        )];
        if let Some(card) = place
            .card
            .as_ref()
            .and_then(|id| view.derived.cards.iter().find(|card| card.id == *id))
        {
            spans.push(Span::styled(
                format!("  {} ", ui.design().glyphs().state(card.state)),
                Style::default().fg(theme.state_color(card.state)),
            ));
            spans.push(Span::styled(
                inert(&display_title(&card.title, &card.folder)),
                fg(theme, RoleName::TextSecondary),
            ));
        }
        let tab = place.tab_title.as_ref().map_or_else(
            || format!("  tab {}", place.tab.as_u64()),
            |title| {
                format!(
                    "  tab {} \u{201c}{}\u{201d}",
                    place.tab.as_u64(),
                    title.as_str()
                )
            },
        );
        spans.push(Span::styled(
            format!("{tab}{sep}window {}", place.window.as_u64()),
            dim,
        ));
        if place.parked {
            spans.push(Span::styled(
                format!("{sep}{}", badge_word(Badge::Shadowrealm, ui.words())),
                dim,
            ));
        }
        lines.push(DetailLine::styled(spans));
    }
    lines
}

/// An agent's pane: `status` — its state glyph and word with the reason when the
/// reason says more than the state, since when, its harness's full name, its worktree (short
/// name) and branch, and its badges in words when it wears any. Its actions and preview follow
/// in the layout.
fn agent_pane(view: &UiView<'_>, ui: &UiState, card: &Card) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let words = ui.words();
    let glyphs = ui.design().glyphs();
    let state_style = Style::default().fg(theme.state_color(card.state));
    let word = state_label_in(card.state, words);
    let mut state = vec![Span::styled(
        format!("{} {word}", glyphs.state(card.state)),
        state_style,
    )];
    let reason = super::reason_word(card, words);
    if reason != word {
        state.push(Span::styled(
            format!("{}{reason}", glyphs.separator()),
            fg(theme, RoleName::TextSecondary),
        ));
    }
    let since = view.since.since(&card.id).map_or_else(
        || Span::styled("not seen changing yet", fg(theme, RoleName::TextDim)),
        |since| Span::styled(super::age_words(view.now, since), state_style),
    );
    let worktree = chamber_of_card(view.derived, &card.id).map_or_else(
        || {
            vec![Span::styled(
                "none drawn this tick",
                fg(theme, RoleName::TextDim),
            )]
        },
        |(crypt, chamber)| {
            let glyph = glyphs.structure(if chamber.main {
                Structure::ChamberMain
            } else {
                Structure::ChamberLinked
            });
            let mut spans = vec![Span::styled(
                format!("{glyph} {}", worktree_name(crypt, chamber)),
                fg(theme, RoleName::TextSecondary),
            )];
            if let Some(branch) = &chamber.branch {
                spans.push(Span::styled(
                    format!("  {}", inert(branch.as_str())),
                    fg(theme, RoleName::TextDim),
                ));
            }
            spans
        },
    );
    let mut lines = vec![
        head(theme, "status".to_owned()),
        kv(theme, "state", state),
        kv(theme, "since", vec![since]),
        kv(
            theme,
            "harness",
            vec![Span::styled(
                card.id.harness.display_name(),
                fg(theme, RoleName::TextPrimary),
            )],
        ),
        kv(theme, "worktree", worktree),
    ];
    let badges: Vec<String> = card_badges(
        &card.lineage,
        card.shadowrealm,
        card.detached,
        card.contested.as_ref(),
        words,
    )
    .into_iter()
    .map(|(_badge, text)| text)
    .collect();
    if !badges.is_empty() {
        lines.push(kv(
            theme,
            "badges",
            vec![Span::styled(
                badges.join(ui.design().glyphs().separator()),
                fg(theme, RoleName::TextSecondary),
            )],
        ));
    }
    // The ledger's facts (`ADR-0051`), in compact words: a value, `~v` for an
    // estimate, `? (<reason>)` where nothing is known — never a zero for an absence.
    lines.push(blank());
    lines.push(head(theme, "ledger".to_owned()));
    lines.extend(
        super::ledger::pane_facts(view, ui.words(), &card.id)
            .into_iter()
            .map(|(label, value)| {
                kv(
                    theme,
                    label,
                    vec![Span::styled(value, fg(theme, RoleName::TextPrimary))],
                )
            }),
    );
    lines
}

/// A project's pane: `project` — its path, how many worktrees are drawn, and its
/// attention counts (Waiting, Done, Busy, each only when non-zero, as the project header's R7).
fn project_pane(view: &UiView<'_>, ui: &UiState, found: &Crypt) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let words = ui.words();
    let dim = fg(theme, RoleName::TextDim);
    let mut attention = Vec::new();
    for state in [CardState::Waiting, CardState::Done, CardState::Busy] {
        let count = found
            .cards
            .iter()
            .filter(|id| {
                view.derived
                    .cards
                    .iter()
                    .any(|card| card.id == **id && card.state == state)
            })
            .count();
        if count == 0 {
            continue;
        }
        if !attention.is_empty() {
            attention.push(Span::styled(ui.design().glyphs().separator(), dim));
        }
        attention.push(Span::styled(
            format!(
                "{} {count} {}",
                ui.design().glyphs().state(state),
                state_label_in(state, words)
            ),
            Style::default().fg(theme.state_color(state)),
        ));
    }
    if attention.is_empty() {
        attention.push(Span::styled("none", dim));
    }
    vec![
        head(theme, "project".to_owned()),
        kv(
            theme,
            "path",
            vec![Span::styled(
                inert(&found.id.as_path().to_string_lossy()),
                fg(theme, RoleName::TextPrimary),
            )],
        ),
        kv(
            theme,
            "worktrees",
            vec![Span::styled(
                found.chambers.len().to_string(),
                fg(theme, RoleName::TextPrimary),
            )],
        ),
        kv(theme, "attention", attention),
    ]
}

/// The title the facts form draws on its top border: `ψ <full worktree name>`, `⌂
/// <project> · main checkout`, the agent's title, the project's name — the whole of it, which
/// the border may cut (the pane then counts it, and the overlay shows it whole).
pub(super) fn pane_title(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> String {
    let glyphs = ui.design().glyphs();
    match subject {
        InfoSubject::Chamber(chamber) => find_chamber(view.derived, chamber).map_or_else(
            || "worktree".to_owned(),
            |(crypt, found)| {
                if !found.main {
                    return format!(
                        "{} {}",
                        glyphs.structure(Structure::ChamberLinked),
                        chamber_label(crypt, found)
                    );
                }
                let main = glyphs.structure(Structure::ChamberMain);
                match crypt.kind {
                    CryptKind::Repository { .. } => {
                        format!(
                            "{main} {}{}main checkout",
                            crypt_title(crypt),
                            glyphs.separator()
                        )
                    }
                    CryptKind::Folder | CryptKind::Home | CryptKind::NoFolder => {
                        format!("{main} {}", crypt_title(crypt))
                    }
                }
            },
        ),
        InfoSubject::Crypt(crypt) => {
            super::find_crypt(view, crypt).map_or_else(|| "project".to_owned(), crypt_title)
        }
        InfoSubject::Card(card) => view
            .derived
            .cards
            .iter()
            .find(|found| found.id == *card)
            .map_or_else(
                || {
                    agentlemancer_core::lexicon::Term::Agent
                        .display(ui.words())
                        .to_owned()
                },
                |found| inert(&display_title(&found.title, &found.folder)),
            ),
        InfoSubject::Finder(_) => detail_heading(view, ui, subject),
    }
}

/// The title as the top border carries it: one blank on each side.
fn boxed_title(title: &str) -> String {
    format!(" {title} ")
}

/// The `PR:` line and, for a known pull request, its `checks:` line: the lane's
/// answer for the worktree's current branch, joined at draw time ([`GithubFacts::answer`]), in
/// agentlemancer's fixed words — never gh's or git's text. "no checks" (GitHub's `null` rollup) is
/// not zero checks. The separator and the dash are `glyphs`' tier's.
///
/// [`GithubFacts::answer`]: agentlemancer_core::github::GithubFacts::answer
fn pr_lines(
    view: &UiView<'_>,
    glyphs: Glyphs,
    crypt: &agentlemancer_core::domain::CryptId,
    found: &agentlemancer_core::domain::Chamber,
) -> Vec<String> {
    let (sep, dash) = (glyphs.separator(), glyphs.dash());
    let answer = view.cockpit.github().answer(crypt, found);
    let pr = match &answer {
        PrAnswer::Off => "PR: off (config.toml [github] pull_requests = false)".to_owned(),
        PrAnswer::NotAsked => "PR: not asked yet".to_owned(),
        PrAnswer::NotApplicable(why) => format!(
            "PR: {}",
            match why {
                PrInapplicable::Detached => "no branch (detached HEAD)",
                PrInapplicable::BareRepository => "bare repository: no branch",
                PrInapplicable::PlainFolder => "no git facts: plain folder",
            }
        ),
        PrAnswer::Unknown(reason) => format!("PR: Unknown{dash}{}", reason.words()),
        PrAnswer::Known {
            value: PrFacts::NoPullRequest,
            learned,
        } => format!("PR: no PR{sep}{}", super::age_words(view.now, *learned)),
        PrAnswer::Known {
            value: PrFacts::PullRequest(pr),
            learned,
        } => {
            let state = match pr.state {
                PrState::Open => "open".to_owned(),
                PrState::Closed => "closed".to_owned(),
                PrState::Merged { at } => format!("merged {}", at.utc_minute()),
            };
            let draft = if pr.draft {
                format!("{sep}draft")
            } else {
                String::new()
            };
            format!(
                "PR #{} {state}{draft}{sep}{}{sep}{}",
                pr.number.get(),
                pr.url.as_str(),
                super::age_words(view.now, *learned)
            )
        }
    };
    let mut lines = vec![pr];
    if let PrAnswer::Known {
        value: PrFacts::PullRequest(pr),
        ..
    } = &answer
    {
        lines.push(checks_line(glyphs, pr, found));
    }
    lines
}

/// A known pull request's checks in words, without the `checks: ` label (the character sheet's
/// Quest `checks` line).
pub(super) fn checks_words(glyphs: Glyphs, pr: &PullRequest, found: &Chamber) -> String {
    let line = checks_line(glyphs, pr, found);
    line.strip_prefix("checks: ")
        .map_or_else(|| line.clone(), str::to_owned)
}

/// A known pull request's `checks:` line: GitHub's rollup state and its grouped counts of
/// GitHub's own total, the commit they ran on, and whether the worktree's own tip is that
/// commit; `no checks` only when GitHub returned the last commit with no rollup; Unknown when it
/// returned no last commit, so nothing about checks was read.
fn checks_line(
    glyphs: Glyphs,
    pr: &PullRequest,
    found: &agentlemancer_core::domain::Chamber,
) -> String {
    let (sep, dash) = (glyphs.separator(), glyphs.dash());
    let mut line = match pr.checks {
        Checks::None => "checks: no checks".to_owned(),
        Checks::NotRead => {
            format!("checks: Unknown{dash}GitHub returned no last commit for this pull request")
        }
        Checks::Rollup { state, counts } => {
            let state = match state {
                RollupState::Success => "SUCCESS",
                RollupState::Failure => "FAILURE",
                RollupState::Pending => "PENDING",
                RollupState::Error => "ERROR",
                RollupState::Expected => "EXPECTED",
                RollupState::Unrecognized => "a state agentlemancer does not know",
            };
            let parts: Vec<String> = [
                (counts.passed, "passed"),
                (counts.failed, "failed"),
                (counts.pending, "pending"),
                (counts.skipped, "skipped"),
                (
                    counts.unrecognized,
                    "in a state agentlemancer does not know",
                ),
            ]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, word)| format!("{n} {word}"))
            .collect();
            if parts.is_empty() {
                format!("checks: {state}{sep}none grouped of {}", counts.total)
            } else {
                format!(
                    "checks: {state}{sep}{} of {}",
                    parts.join(sep),
                    counts.total
                )
            }
        }
    };
    if let Some(oid) = &pr.head_oid {
        line.push_str(sep);
        line.push_str("on ");
        line.push_str(&super::short_oid(oid.as_str()));
        match &found.head {
            GitAnswer::Known {
                value: Some(local), ..
            } => {
                if local != oid {
                    line.push_str(sep);
                    line.push_str("local tip differs");
                }
            }
            GitAnswer::Known { value: None, .. }
            | GitAnswer::NotAsked
            | GitAnswer::Unknown(_)
            | GitAnswer::NotApplicable(_) => {
                line.push_str(sep);
                line.push_str("local tip Unknown");
            }
        }
    }
    if matches!(pr.state, PrState::Merged { .. }) && pr.head_oid.is_some() {
        line.push_str(" (last commit before the merge)");
    }
    line
}

/// A worktree's facts beyond [`info_lines`] and its PR: whether it is hidden, its places and its
/// agents.
fn chamber_lines(
    view: &UiView<'_>,
    ui: &UiState,
    found: &agentlemancer_core::domain::Chamber,
) -> Vec<String> {
    let glyphs = ui.design().glyphs();
    let mut lines = vec![format!("hidden: {}", yes_no(found.hidden))];
    lines.push(if found.places.is_empty() {
        "places: none".to_owned()
    } else {
        let panes: Vec<String> = found
            .places
            .iter()
            .map(|place| format!("pane {}", place.pane.pane().as_u64()))
            .collect();
        format!(
            "places: {}{}{}",
            found.places.len(),
            glyphs.dash(),
            panes.join(", ")
        )
    });
    if found.cards.is_empty() {
        lines.push("agents: none".to_owned());
    }
    for id in &found.cards {
        lines.push(
            match view.derived.cards.iter().find(|card| card.id == *id) {
                Some(card) => format!(
                    "agent: {} {}{}{}",
                    glyphs.state(card.state),
                    inert(&display_title(&card.title, &card.folder)),
                    glyphs.separator(),
                    state_label_in(card.state, ui.words())
                ),
                None => format!("agent: {}", Phrase::NoCardForSession.display(ui.words())),
            },
        );
    }
    lines
}

/// A project's facts beyond [`project_info_lines`]: its kind, whether it is hidden, how many
/// worktrees are drawn, and its agents counted by state.
fn project_lines(
    view: &UiView<'_>,
    ui: &UiState,
    found: &agentlemancer_core::domain::Crypt,
) -> Vec<String> {
    let kind = match found.kind {
        CryptKind::Repository { .. } => "git repository",
        CryptKind::Folder => "plain folder",
        CryptKind::Home => "~",
        CryptKind::NoFolder => "(no folder)",
    };
    let order = [
        CardState::Waiting,
        CardState::Done,
        CardState::Busy,
        CardState::Idle,
        CardState::Unknown,
        CardState::Dead,
    ];
    let states: Vec<Option<CardState>> = found
        .cards
        .iter()
        .map(|id| {
            view.derived
                .cards
                .iter()
                .find(|card| card.id == *id)
                .map(|card| card.state)
        })
        .collect();
    let mut counts: Vec<String> = order
        .iter()
        .filter_map(|state| {
            let n = states.iter().filter(|seen| **seen == Some(*state)).count();
            (n > 0).then(|| format!("{n} {}", state_label_in(*state, ui.words())))
        })
        .collect();
    let missing = states.iter().filter(|seen| seen.is_none()).count();
    if missing > 0 {
        counts.push(format!(
            "{missing} {}",
            Phrase::NoCardForSession.display(ui.words())
        ));
    }
    vec![
        format!("kind: {kind}"),
        format!("hidden: {}", yes_no(found.hidden)),
        format!("worktrees: {} drawn", found.chambers.len()),
        if counts.is_empty() {
            "agents: none".to_owned()
        } else {
            format!("agents: {}", counts.join(ui.design().glyphs().separator()))
        },
    ]
}

/// Every fact of one agent, or one line saying it is not drawn this
/// tick.
fn card_info_lines(
    view: &UiView<'_>,
    ui: &UiState,
    id: &agentlemancer_core::domain::CardId,
) -> Vec<String> {
    let words = ui.words();
    let (sep, dash) = (
        ui.design().glyphs().separator(),
        ui.design().glyphs().dash(),
    );
    let Some(card) = view.derived.cards.iter().find(|card| card.id == *id) else {
        return vec![format!(
            "{} is not drawn this tick{dash}esc closes",
            inert(id.session.as_str())
        )];
    };
    // The whole title, every character (F-1): the heading clips it to the pane, and the info
    // overlay wraps this line, so `I` always shows what the heading cut.
    let mut lines = vec![
        format!(
            "title: {}",
            inert(&display_title(&card.title, &card.folder))
        ),
        format!("state: {}", state_label_in(card.state, words)),
    ];
    if let Some(reason) = reason_label(card.reason) {
        lines.push(format!("reason: {reason}"));
    }
    lines.push(format!(
        "since: {}",
        view.since.since(&card.id).map_or_else(
            || "not seen changing yet".to_owned(),
            |since| super::age_words(view.now, since)
        )
    ));
    lines.push(format!(
        "harness: {}{sep}session {}",
        card.id.harness.display_name(),
        inert(card.id.session.as_str())
    ));
    lines.push(format!("folder: {}", inert(&card.folder.to_string_lossy())));
    let crypt = view
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.cards.contains(&card.id));
    lines.push(format!(
        "project: {}",
        crypt.map_or_else(|| "none drawn this tick".to_owned(), crypt_title)
    ));
    match chamber_of_card(view.derived, &card.id) {
        Some((owner, chamber)) => {
            lines.push(format!(
                "worktree: {}",
                inert(&chamber_label(owner, chamber))
            ));
            lines.push(format!(
                "branch: {}",
                chamber.branch.as_ref().map_or_else(
                    || "none named by a listing".to_owned(),
                    |branch| inert(branch.as_str())
                )
            ));
        }
        None => lines.push("worktree: none drawn this tick".to_owned()),
    }
    lines.push(format!(
        "pane: {}",
        card.pane.as_ref().map_or_else(
            || "no pane this tick".to_owned(),
            |verified| {
                let pane = verified.pane();
                view.panes
                    .iter()
                    .find(|observed| observed.pane == pane)
                    .map_or_else(
                        || format!("{}", pane.as_u64()),
                        |observed| {
                            format!(
                                "{}{sep}window {}{sep}tab {}{sep}workspace {}",
                                pane.as_u64(),
                                observed.window.as_u64(),
                                observed.tab.as_u64(),
                                inert(&observed.workspace)
                            )
                        },
                    )
            }
        )
    ));
    lines.push(format!(
        "agent process: {}",
        card.agent.as_ref().map_or_else(
            || format!("not identified{dash}Slay refuses"),
            |agent| format!("identified (pid {})", agent.pid().as_u32())
        )
    ));
    lines.extend(card_badge_lines(card, words, ui.design().glyphs()));
    lines
}

/// Every fact the Finder holds of Session `id` (R31) — each field of its [`FinderCard`]:
/// title, standing, state, harness and session, folder (with the gone-folder marker), project,
/// repository, branch, hidden project, badges and age, `?` where agentlemancer does not know — then,
/// when it is Raised, every fact of its agent ([`card_info_lines`]) not already spelled exactly
/// so above. One line saying so when the Catalog does not hold it.
fn session_info_lines(view: &UiView<'_>, ui: &UiState, id: &CardId) -> Vec<String> {
    let words = ui.words();
    let (sep, dash) = (
        ui.design().glyphs().separator(),
        ui.design().glyphs().dash(),
    );
    let Some(card) = finder_card(view, ui, id) else {
        return vec![format!(
            "{} is not in the Catalog{dash}esc closes",
            inert(id.session.as_str())
        )];
    };
    let standing = card.badge.map_or("none", |badge| match badge {
        FinderBadge::Raised => badge_word(Badge::Raised, words),
        FinderBadge::Buried => badge_word(Badge::Buried, words),
        FinderBadge::Superseded => badge_word(Badge::Superseded, words),
    });
    let mut folder = format!("folder: {}", inert(&card.folder.to_string_lossy()));
    if card.folder_missing {
        folder.push_str(sep);
        folder.push_str(Phrase::FinderGoneFolder.display(words));
    }
    let badges: Vec<&str> = BadgeFacet::ALL
        .into_iter()
        .filter(|badge| card.badges.has(*badge))
        .map(BadgeFacet::value)
        .collect();
    let mut lines = vec![
        format!("title: {}", inert(&card.title)),
        format!("standing: {standing}"),
        format!("state: {}", state_label_in(card.state, words)),
        format!(
            "harness: {}{sep}session {}",
            card.harness.display_name(),
            inert(id.session.as_str())
        ),
        folder,
        format!("project: {}", unknown_if_empty(&inert(&card.crypt_title))),
        format!(
            "repository: {}",
            card.repo.as_deref().map_or_else(|| "?".to_owned(), inert)
        ),
        format!(
            "branch: {}",
            card.branch.as_deref().map_or_else(|| "?".to_owned(), inert)
        ),
        format!(
            "hidden project: {}",
            card.hidden_crypt.as_ref().map_or_else(
                || "no".to_owned(),
                |crypt| inert(&crypt.as_path().to_string_lossy())
            )
        ),
        format!(
            "badges: {}",
            if badges.is_empty() {
                "none".to_owned()
            } else {
                badges.join(sep)
            }
        ),
        format!("age: {}", age_tag(card.age_millis)),
    ];
    if view.catalog.is_raised_now(id, view.derived) {
        // The agent's facts follow; a line spelled exactly as one above (its title, state,
        // harness, folder) is the same fact and is not said twice.
        for line in card_info_lines(view, ui, id) {
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
    lines
}

/// Every fact of a hidden project's Finder row (R31): its title, path, kind (`?` when
/// nothing this tick resolved it) and that it is hidden.
fn finder_crypt_info_lines(view: &UiView<'_>, ui: &UiState, id: &CryptId) -> Vec<String> {
    let Some(crypt) = finder_crypt(view, ui, id) else {
        return vec![format!(
            "{} is not hidden any more{}esc closes",
            inert(&id.as_path().to_string_lossy()),
            ui.design().glyphs().dash()
        )];
    };
    let kind = match crypt.kind {
        Some(CryptKindTag::Repository) => "git repository",
        Some(CryptKindTag::Folder) => "plain folder",
        Some(CryptKindTag::Home) => "~",
        Some(CryptKindTag::NoFolder) => "(no folder)",
        None => "?",
    };
    vec![
        format!("title: {}", crypt.title),
        format!("path: {}", crypt.path),
        format!("kind: {kind}"),
        "hidden: yes".to_owned(),
    ]
}

/// `text`, or `?` when it is empty: a cell nobody knows reads `?`, never blank (R7).
fn unknown_if_empty(text: &str) -> String {
    if text.is_empty() {
        "?".to_owned()
    } else {
        text.to_owned()
    }
}

/// An agent's badges line, then its own recorded `worktree/branch` badge (F-2) as git named it
/// when the Card was read — beside, never instead of, the listing's worktree and branch facts:
/// the two sources keep their own provenance (`reconcile` never reads a branch back from a badge).
fn card_badge_lines(
    card: &agentlemancer_core::domain::Card,
    words: Words,
    glyphs: Glyphs,
) -> [String; 2] {
    let sep = glyphs.separator();
    let badges: Vec<String> = card_badges(
        &card.lineage,
        card.shadowrealm,
        card.detached,
        card.contested.as_ref(),
        words,
    )
    .into_iter()
    .map(|(_badge, text)| text)
    .collect();
    [
        format!(
            "badges: {}",
            if badges.is_empty() {
                "none".to_owned()
            } else {
                badges.join(sep)
            }
        ),
        format!(
            "recorded worktree: {}",
            card.worktree.as_ref().map_or_else(
                || "none (not in a linked worktree)".to_owned(),
                |badge| format!(
                    "{}{sep}branch {}",
                    badge.worktree.as_str(),
                    badge.branch.as_str()
                )
            )
        ),
    ]
}

/// The heading the detail pane and the info overlay share for `subject`: `project <title>`,
/// `worktree <label>`, an agent's state glyph and title, or — for a Finder row — the Session's
/// state glyph and title as the Finder draws them, or `project <title>` for a hidden project.
#[must_use]
pub(super) fn detail_heading(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> String {
    let words = ui.words();
    match subject {
        InfoSubject::Chamber(chamber) => find_chamber(view.derived, chamber).map_or_else(
            || "worktree".to_owned(),
            |(crypt, found)| format!("worktree {}", chamber_label(crypt, found)),
        ),
        InfoSubject::Crypt(crypt) => super::find_crypt(view, crypt).map_or_else(
            || "project".to_owned(),
            |found| format!("project {}", crypt_title(found)),
        ),
        InfoSubject::Card(card) => view
            .derived
            .cards
            .iter()
            .find(|found| found.id == *card)
            .map_or_else(
                || {
                    agentlemancer_core::lexicon::Term::Agent
                        .display(words)
                        .to_owned()
                },
                |found| {
                    format!(
                        "{} {}",
                        ui.design().glyphs().state(found.state),
                        inert(&display_title(&found.title, &found.folder))
                    )
                },
            ),
        InfoSubject::Finder(FinderPick::Session(id)) => finder_card(view, ui, id).map_or_else(
            || {
                agentlemancer_core::lexicon::Term::Session
                    .display(words)
                    .to_owned()
            },
            |card| {
                format!(
                    "{} {}",
                    ui.design().glyphs().state(card.state),
                    inert(&card.title)
                )
            },
        ),
        InfoSubject::Finder(FinderPick::Crypt(id)) => finder_crypt(view, ui, id).map_or_else(
            || "project".to_owned(),
            |crypt| format!("project {}", crypt.title),
        ),
    }
}

/// The actions the detail pane offers for `subject` on the bare list — only keys the list's own
/// key map binds — each with the key it advertises, generated from the entry's **current state**
/// (R38), never written down:
///
/// - a project: `enter` collapse or expand (as it stands), `h` hide (not for a hidden project, nor
///   for `(no folder)`, which cannot be hidden), `i` info, `s` Summon here, `F` Finder here;
/// - a worktree: `enter` going there (a new tab with no place, its pane with one, the picker with
///   two or more), `i`, `s`, `F`;
/// - a living agent: `enter` jump, `c` call, `t`, `w`, `x` slay, `b` bury, `r` rename, `space`
///   lineage (only when `lineage`: the selected row is the agent row drawing a Lineage
///   arrow), `I` every fact;
/// - a Dead agent: `c` resurrect, `t`, `w`, `b`, `r`, `space` (as above), `I` — no `enter` (a
///   Jump is refused) and no `x` (there is nothing to Slay).
///
/// Empty for a subject not drawn this tick, and for a Finder row: the list binds no key on one,
/// and the Finder's own roster is [`finder_actions`].
#[must_use]
pub fn detail_actions(
    view: &UiView<'_>,
    words: Words,
    subject: &InfoSubject,
    lineage: bool,
) -> Vec<(&'static str, ActionKey)> {
    let finder_and_summon = [
        ("i info", ActionKey::char('i')),
        (
            Phrase::ActionSummonHere.display(words),
            ActionKey::char('s'),
        ),
        (
            Phrase::ActionFinderHere.display(words),
            ActionKey::char('F'),
        ),
    ];
    match subject {
        InfoSubject::Crypt(crypt) => {
            let Some(found) = super::find_crypt(view, crypt) else {
                return Vec::new();
            };
            let fold = if view.tracking.collapsed().contains(crypt) {
                "enter expand"
            } else {
                "enter collapse"
            };
            let mut roster = vec![(fold, ActionKey::enter())];
            let hideable = match found.kind {
                CryptKind::NoFolder => false,
                CryptKind::Repository { .. } | CryptKind::Folder | CryptKind::Home => !found.hidden,
            };
            if hideable {
                roster.push(("h hide (u undoes)", ActionKey::char('h')));
            }
            roster.extend(finder_and_summon);
            roster
        }
        InfoSubject::Chamber(chamber) => {
            let Some((_, found)) = find_chamber(view.derived, chamber) else {
                return Vec::new();
            };
            let go = match found.places.len() {
                0 => "enter new tab here",
                1 => "enter go to its pane",
                _ => "enter pick a place",
            };
            let mut roster = vec![(go, ActionKey::enter())];
            roster.extend(finder_and_summon);
            roster
        }
        InfoSubject::Card(card) => {
            let Some(found) = view.derived.cards.iter().find(|found| found.id == *card) else {
                return Vec::new();
            };
            let dead = match found.state {
                CardState::Dead => true,
                CardState::Busy
                | CardState::Waiting
                | CardState::Idle
                | CardState::Unknown
                | CardState::Done => false,
            };
            let mut roster = Vec::new();
            if dead {
                roster.push((Phrase::ActionResurrect.display(words), ActionKey::char('c')));
            } else {
                roster.push((Phrase::ActionJump.display(words), ActionKey::enter()));
                roster.push((Phrase::ActionCall.display(words), ActionKey::char('c')));
            }
            roster.push(("t new tab", ActionKey::char('t')));
            roster.push(("w new window", ActionKey::char('w')));
            if !dead {
                roster.push((Phrase::ActionSlay.display(words), ActionKey::char('x')));
            }
            roster.push((Phrase::ActionBury.display(words), ActionKey::char('b')));
            roster.push(("r rename", ActionKey::char('r')));
            if lineage {
                roster.push((Phrase::ActionLineage.display(words), ActionKey::char(' ')));
            }
            roster.push(("I every fact", ActionKey::char('I')));
            roster
        }
        InfoSubject::Finder(_) => Vec::new(),
    }
}

/// Draws the detail pane from its layout: in the cockpit the rounded box and its title (the short
/// form's [`short_title`] or the facts form's [`pane_title`]), in the Finder the heading; the fact
/// lines in their styles, clipped to the pane with the truncation mark; the overflow line; and
/// the action labels, their key in bold. The short form with nothing selected is the box alone.
pub(super) fn draw_detail(
    buf: &mut Buffer,
    view: &UiView<'_>,
    ui: &UiState,
    detail: &DetailLayout,
) {
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    if detail.boxed {
        draw_box(
            buf,
            detail.area,
            box_set(ui.design().glyphs().tier()),
            fg(theme, RoleName::SurfaceRule),
        );
    }
    let heading = detail.heading;
    if heading.height == 0 || heading.width == 0 {
        return;
    }
    let Some(subject) = &detail.subject else {
        match detail.form {
            PaneForm::Short => return,
            PaneForm::Facts => {}
        }
        // In the cockpit the box's first line inside the border; in the Finder its heading line.
        let at = if detail.boxed { detail.facts } else { heading };
        if at.y < detail.area.y + detail.area.height.saturating_sub(u16::from(detail.boxed)) {
            buf.set_string(
                at.x,
                at.y,
                truncate_in(
                    &format!(
                        "nothing selected{}j/k choose a row",
                        ui.design().glyphs().dash()
                    ),
                    at.width,
                    ui.design().glyphs(),
                ),
                dim,
            );
        }
        return;
    };
    let title = match (detail.boxed, detail.form) {
        (true, PaneForm::Short) => boxed_title(&short_title(view, ui, subject)),
        (true, PaneForm::Facts) => boxed_title(&pane_title(view, ui, subject)),
        (false, PaneForm::Short | PaneForm::Facts) => detail_heading(view, ui, subject),
    };
    buf.set_string(
        heading.x,
        heading.y,
        truncate_in(&title, heading.width, ui.design().glyphs()),
        Style::default()
            .fg(theme.color(RoleName::TextPrimary))
            .add_modifier(Modifier::BOLD),
    );
    let facts = detail.facts;
    for (line, y) in detail.fact_lines.iter().zip(facts.y..) {
        draw_clipped(buf, ui.design().glyphs(), (facts.x, y, facts.width), line);
    }
    if let Some(overflow) = &detail.overflow
        && facts.height > 0
    {
        let route = match overflow.route {
            FullFactsRoute::InfoKey => "i shows them all",
            FullFactsRoute::AgentInfoKey => "I shows them all",
            FullFactsRoute::FinderRow => "ctrl-o or click here",
        };
        if detail.sheet {
            // The character sheet's own words (`ADR-0052`, Q36), whole: wrapped onto the rows
            // the layout reserved for them (`ADR-0053`).
            let words = sheet_overflow_words(overflow.count(), ui.design().glyphs().tier());
            let first = facts.y + facts.height - overflow.rows.min(facts.height);
            for (text, y) in sheet_words(&words, facts.width).into_iter().zip(first..) {
                buf.set_string(facts.x, y, text, dim);
            }
        } else {
            let text = format!(
                "{} {} more{}{route}",
                ui.design().glyphs().structure(Structure::Truncate),
                overflow.count(),
                ui.design().glyphs().dash(),
            );
            buf.set_string(
                facts.x,
                facts.y + facts.height - 1,
                truncate_in(&text, facts.width, ui.design().glyphs()),
                dim,
            );
        }
    }
    draw_action_zones(buf, theme, &detail.action_zones, dim);
    for (at, text) in &detail.note {
        buf.set_string(
            at.x,
            at.y,
            truncate_in(text, at.width, ui.design().glyphs()),
            dim,
        );
    }
    match subject {
        InfoSubject::Card(card) | InfoSubject::Finder(FinderPick::Session(card)) => {
            draw_preview(buf, view, ui.design().glyphs(), detail, card, dim);
        }
        InfoSubject::Crypt(_)
        | InfoSubject::Chamber(_)
        | InfoSubject::Finder(FinderPick::Crypt(_)) => {}
    }
}

/// Draws each action label in its zone: its key bold, the words after it dim.
fn draw_action_zones(buf: &mut Buffer, theme: &Theme, zones: &[ActionZone], dim: Style) {
    let key_style = Style::default()
        .fg(theme.color(RoleName::TextPrimary))
        .add_modifier(Modifier::BOLD);
    for zone in zones {
        let (key, rest) = zone
            .label
            .split_once(' ')
            .map_or((zone.label.as_str(), ""), |(key, rest)| (key, rest));
        buf.set_stringn(
            zone.area.x,
            zone.area.y,
            key,
            usize::from(zone.area.width),
            key_style,
        );
        if !rest.is_empty() {
            let offset = cell_width(key) + 1;
            if offset < zone.area.width {
                buf.set_stringn(
                    zone.area.x + offset,
                    zone.area.y,
                    rest,
                    usize::from(zone.area.width - offset),
                    dim,
                );
            }
        }
    }
}

/// The ascii tier's box: 7-bit corners and edges, as every ascii glyph is (`glyphs.toml`).
const ASCII_BOX: border::Set<'static> = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

/// The box the cockpit's detail pane is drawn in, in `tier`: rounded where the font draws
/// box-drawing characters, 7-bit in ascii.
const fn box_set(tier: GlyphTier) -> border::Set<'static> {
    match tier {
        GlyphTier::Unicode | GlyphTier::NerdFont => border::ROUNDED,
        GlyphTier::Ascii => ASCII_BOX,
    }
}

/// Draws `set`'s border around the edge of `area` in `style`; nothing in an area too small for
/// two corners.
fn draw_box(buf: &mut Buffer, area: Rect, set: border::Set<'static>, style: Style) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let right = area.x + area.width - 1;
    let bottom = area.y + area.height - 1;
    for x in area.x + 1..right {
        buf.set_string(x, area.y, set.horizontal_top, style);
        buf.set_string(x, bottom, set.horizontal_bottom, style);
    }
    for y in area.y + 1..bottom {
        buf.set_string(area.x, y, set.vertical_left, style);
        buf.set_string(right, y, set.vertical_right, style);
    }
    buf.set_string(area.x, area.y, set.top_left, style);
    buf.set_string(right, area.y, set.top_right, style);
    buf.set_string(area.x, bottom, set.bottom_left, style);
    buf.set_string(right, bottom, set.bottom_right, style);
}

/// Draws `line`'s spans in `width` cells from `(x, y)`; a line wider than that is cut one cell
/// short and ends with `glyphs`' truncation mark (`…`, ascii `~`), as [`truncate_in`] cuts a
/// plain line.
fn draw_clipped(
    buf: &mut Buffer,
    glyphs: Glyphs,
    (x, y, width): (u16, u16, u16),
    line: &DetailLine,
) {
    let cut = cell_width(line.text()) > width;
    let end = x.saturating_add(if cut { width.saturating_sub(1) } else { width });
    let mut at = x;
    for span in line.spans() {
        if at >= end {
            break;
        }
        at = buf
            .set_stringn(at, y, &span.content, usize::from(end - at), span.style)
            .0;
    }
    if cut && width > 0 {
        buf.set_string(
            at,
            y,
            glyphs.structure(Structure::Truncate),
            Style::default(),
        );
    }
}

/// What the `gh` lane may ask about for this frame (Arc 17 R9, ADR-0035 amending ADR-0034):
/// the worktree whose **pull-request facts are drawn** — the detail pane's subject is a worktree
/// whose `cells` line ([`DetailLine::shows_pr`]) is among [`DetailLayout::fact_lines`], the
/// immersive agent's character sheet draws its worktree's `PR`, stage or `checks` line (among the
/// pane's drawn lines, or the narrow `I`'s rows on screen at its scroll), or the info overlay on a
/// worktree shows its `PR:`, `checks:` or `cells:` line inside the scrolled window — first, then
/// every worktree row the list draws whole
/// ([`FrameLayout::list_rows`]) in every band, the 40-column sidebar included; each only when
/// [`pr_applicability`] says it can be asked, with its tips (R23) and its worktree's epoch (R46),
/// and each once. One [`RepoAsk`] per project, the drawn `PR:` line's project first, then in list
/// order. An overlay covers the list (its rows are empty), so it asks only for what it draws. The
/// lane turned off asks nothing.
///
/// Read from the same [`FrameLayout`] the frame is drawn from (R22, R40).
#[must_use]
pub fn planned_pr_rows(view: &UiView<'_>, ui: &UiState, layout: &FrameLayout) -> GhAsk {
    if !view.cockpit.github().pull_requests {
        return GhAsk::default();
    }
    let epochs = view.cockpit.epochs().map();
    let listed = layout.list_rows.iter().filter_map(|row| match row {
        Row::ChamberRow { chamber, .. } => Some(chamber.clone()),
        Row::SectionHeader { .. }
        | Row::AttentionCard { .. }
        | Row::Divider
        | Row::CryptHeader { .. }
        | Row::Card { .. }
        | Row::FoldedCard { .. } => None,
    });
    let mut repos: Vec<RepoAsk> = Vec::new();
    let mut seen: Vec<agentlemancer_core::domain::ChamberId> = Vec::new();
    for chamber in drawn_pr_line(view, ui, layout).into_iter().chain(listed) {
        if seen.contains(&chamber) {
            continue;
        }
        seen.push(chamber.clone());
        let Some((crypt, row)) = find_chamber(view.derived, &chamber) else {
            continue;
        };
        let asked = match pr_applicability(row) {
            PrApplicability::Ask(branch) => epochs.get(&row.id).map(|epoch| BranchAsk {
                chamber: row.id.clone(),
                branch,
                tips: TipFingerprint::of(row),
                epoch: *epoch,
            }),
            PrApplicability::Inapplicable(_)
            | PrApplicability::NotAsked
            | PrApplicability::Unknown(_) => None,
        };
        let Some(asked) = asked else {
            continue;
        };
        match repos.iter_mut().find(|repo| repo.crypt == crypt.id) {
            Some(repo) => repo.branches.push(asked),
            None => repos.push(RepoAsk {
                crypt: crypt.id.clone(),
                branches: vec![asked],
            }),
        }
    }
    GhAsk { repos }
}

/// The worktree of the agent `card` whose pull-request facts the character sheet in `detail` draws
/// (a Quest `PR` pair or line, its stages or its checks, [`DetailLine::shows_pr`]), among the
/// sheet lines that are on screen ([`DetailLayout::fact_lines`]). `None` when no such line is
/// drawn or the Card has no worktree row this tick.
fn sheet_pr_chamber(
    view: &UiView<'_>,
    detail: &DetailLayout,
    card: &CardId,
) -> Option<agentlemancer_core::domain::ChamberId> {
    if !detail.fact_lines.iter().any(DetailLine::shows_pr) {
        return None;
    }
    chamber_of_card(view.derived, card).map(|(_, chamber)| chamber.id.clone())
}

/// The worktree whose pull-request facts this frame draws, if any: in the detail pane among the
/// fact lines it draws (its `cells` line), or in the info overlay inside its scrolled window (its
/// `PR:`, `checks:` or `cells:` line).
fn drawn_pr_line(
    view: &UiView<'_>,
    ui: &UiState,
    layout: &FrameLayout,
) -> Option<agentlemancer_core::domain::ChamberId> {
    if let Some(detail) = &layout.detail {
        return match &detail.subject {
            Some(InfoSubject::Chamber(chamber)) => detail
                .fact_lines
                .iter()
                .any(DetailLine::shows_pr)
                .then(|| chamber.clone()),
            Some(InfoSubject::Card(card)) => sheet_pr_chamber(view, detail, card),
            Some(InfoSubject::Crypt(_) | InfoSubject::Finder(_)) | None => None,
        };
    }
    if let Some(sheet) = &layout.info_sheet {
        // The narrow `I`'s sheet rows that are on screen at the overlay's scroll.
        return match &sheet.subject {
            Some(InfoSubject::Card(card)) => sheet_pr_chamber(view, sheet, card),
            Some(InfoSubject::Crypt(_) | InfoSubject::Chamber(_) | InfoSubject::Finder(_))
            | None => None,
        };
    }
    if let Overlay::Info {
        subject: subject @ InfoSubject::Chamber(chamber),
        scroll,
        ..
    } = ui.overlay()
    {
        let shown = detail_lines(view, ui, subject)
            .iter()
            .enumerate()
            .filter(|(_, line)| line.shows_pr())
            .any(|(line, _)| super::info_fact_on_screen(view, ui, subject, *scroll, layout, line));
        return shown.then(|| chamber.clone());
    }
    None
}

/// What the preview lane may read for this frame (R30): `Some` only
/// when **all** hold — a detail pane is drawn (the cockpit with no overlay, or the full-screen
/// Finder at or above [`COCKPIT_WIDTH`] on a Raised Session); its subject is an agent that is not
/// `Dead` and has a pane verified by the latest accepted tick; that tick was accepted less than
/// [`PREVIEW_PERMIT_MILLIS`] before [`UiView::now`]; and the pane has room for the preview
/// ([`DetailLayout::preview`]). The target's permit is that tick's instant
/// ([`crate::view::CockpitFacts::accepted_at`]), never this frame's.
///
/// Read from the same [`FrameLayout`] the frame is drawn from, so a frame too short for the
/// preview reads nothing, and a stalled gather stops reading whatever the selection does.
#[must_use]
pub fn preview_target(view: &UiView<'_>, layout: &FrameLayout) -> Option<PreviewTarget> {
    let detail = layout
        .detail
        .as_ref()
        .or(layout.info_sheet.as_ref())
        .or_else(|| {
            layout
                .finder
                .as_ref()
                .and_then(|finder| finder.detail.as_ref())
        })?;
    detail.preview?;
    let Some(InfoSubject::Card(id) | InfoSubject::Finder(FinderPick::Session(id))) =
        &detail.subject
    else {
        return None;
    };
    let card = view.derived.cards.iter().find(|card| card.id == *id)?;
    if is_dead(card.state) {
        return None;
    }
    let pane = card.pane.clone()?;
    let verified_at = view.cockpit.accepted_at?;
    match freshness(view) {
        Freshness::Fresh => {}
        Freshness::Stale(_) | Freshness::Undated => return None,
    }
    Some(PreviewTarget {
        card: id.clone(),
        pane,
        verified_at,
    })
}

/// `Dead`, matched exhaustively: a Dead agent has no pane to preview.
const fn is_dead(state: CardState) -> bool {
    match state {
        CardState::Dead => true,
        CardState::Busy
        | CardState::Waiting
        | CardState::Idle
        | CardState::Unknown
        | CardState::Done => false,
    }
}

/// How old the latest accepted tick is at this frame, against R30's bound.
#[derive(Debug, Clone, Copy)]
enum Freshness {
    /// Accepted less than [`PREVIEW_PERMIT_MILLIS`] ago: a pane it verified may be read.
    Fresh,
    /// Accepted at this instant, [`PREVIEW_PERMIT_MILLIS`] or more ago: nothing is read.
    Stale(agentlemancer_core::tick_schedule::ElapsedMillis),
    /// No accepted tick, or no clock: no permit can be proven, and none is claimed stale.
    Undated,
}

/// The latest accepted tick's [`Freshness`] at [`UiView::now`].
fn freshness(view: &UiView<'_>) -> Freshness {
    let (Some(accepted), Some(now)) = (view.cockpit.accepted_at, view.now) else {
        return Freshness::Undated;
    };
    if now.as_u64().saturating_sub(accepted.as_u64()) >= PREVIEW_PERMIT_MILLIS {
        Freshness::Stale(accepted)
    } else {
        Freshness::Fresh
    }
}

/// One preview row as drawn (`ADR-0034`, "The preview's inert boundary"): the preview-only display
/// policy on the lane's minted row, its trailing spaces dropped, then clipped to `width` cells
/// with the truncation mark in the last cell when cut — never wrapped. `get-text` keeps a row's
/// trailing blank cells, and the mark for a cut made only of blanks would claim text was hidden.
///
/// The policy encodes, as the visible `<U+XXXX>` placeholder [`InertText`] uses, every code point
/// that is invisible or can make the terminal disagree with ratatui about its neighbours' cells:
/// U+2028 and U+2029; the joiners and invisible operators U+200C, U+200D, U+2060–U+2064, U+034F,
/// U+00AD, U+180E; the variation selectors U+FE00–U+FE0F and U+E0100–U+E01EF and the skin-tone
/// modifiers U+1F3FB–U+1F3FF; the tag characters U+E0000–U+E007F; a tab; and every zero-width
/// character (ratatui's own cell width 0) beyond the **second** in an unbroken run after a base
/// character — or with no base character before it on the row, where it would join whatever the
/// terminal drew to the row's left. `InertText` itself is unchanged (Q2 (a)).
#[must_use]
pub fn preview_row(row: &InertText, width: u16) -> String {
    preview_row_in(row, width, Glyphs::default())
}

/// [`preview_row`] with the truncation mark of `glyphs`' tier (`…`, ascii `~`): what the preview
/// and the Journal draw, so an ascii frame holds no character outside 7-bit.
#[must_use]
pub fn preview_row_in(row: &InertText, width: u16, glyphs: Glyphs) -> String {
    let text = row.as_str();
    let mut shown = String::with_capacity(text.len());
    let mut based = false;
    let mut run: u16 = 0;
    let mut buffer = [0_u8; 4];
    for ch in text.chars() {
        let zero_width = cell_width(ch.encode_utf8(&mut buffer)) == 0;
        let keep = if is_preview_encoded(ch) {
            false
        } else if zero_width {
            based && run < 2
        } else {
            true
        };
        if zero_width || is_preview_encoded(ch) {
            run = run.saturating_add(1);
        } else {
            based = true;
            run = 0;
        }
        if keep {
            shown.push(ch);
        } else {
            use std::fmt::Write as _;
            let _ = write!(shown, "<U+{:04X}>", u32::from(ch));
        }
    }
    clip_to_last_cell(
        shown.trim_end_matches(' '),
        width,
        glyphs.structure(Structure::Truncate),
    )
}

/// `text` clipped to `width` cells with the truncation `mark` in exactly the last cell when cut
/// (`ADR-0034`): the shared `truncate` stops before a double-width character that does not fit
/// whole, which would put the mark one cell early, so the preview pads that cell first. Preview
/// only; every other surface keeps `truncate` as it is.
fn clip_to_last_cell(text: &str, width: u16, mark: &str) -> String {
    let cut = super::truncate_with_mark(text, width, mark);
    if cell_width(text) <= width {
        return cut;
    }
    let short = width.saturating_sub(cell_width(&cut));
    match cut.strip_suffix(mark) {
        Some(kept) if short > 0 => {
            format!("{kept}{}{mark}", " ".repeat(usize::from(short)))
        }
        Some(_) | None => cut,
    }
}

/// The code points the preview always encodes, whatever surrounds them (`ADR-0034`'s list).
const fn is_preview_encoded(ch: char) -> bool {
    matches!(
        ch,
        '\t' | '\u{2028}'
            | '\u{2029}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{2060}'..='\u{2064}'
            | '\u{034F}'
            | '\u{00AD}'
            | '\u{180E}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{E0100}'..='\u{E01EF}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// The preview header as the toy's rule line: two rule cells and the header (`preview · pane 7 ·
/// 1s ago`), then rule cells to [`PREVIEW_RULE_WIDTH`] cells — at least two, so a long header
/// still reads as a rule. The rule cell is the tier's divider ([`Structure::Divider`]: `─`, ascii
/// `_`). The caller cuts it at the pane's width, the facts staying on the rule as far as they fit.
fn preview_rule(glyphs: Glyphs, header: &str) -> String {
    let rule = glyphs.structure(Structure::Divider);
    let text = format!("{} {header} ", rule.repeat(2));
    let fill = PREVIEW_RULE_WIDTH.saturating_sub(cell_width(&text)).max(2);
    format!("{text}{}", rule.repeat(usize::from(fill)))
}

/// The boxed header where its rule line would not fit `width` (P7): `── ` and then
/// whole pieces joined by the tier's separator, wrapped by pieces onto as many lines as needed —
/// each later line from the pane's left edge, no trailing rule. A piece is never cut unless it is
/// wider than the whole width, and then it alone is, with the tier's mark.
fn header_lines(glyphs: Glyphs, pieces: &[String], width: u16) -> Vec<String> {
    let lead = format!("{} ", glyphs.structure(Structure::Divider).repeat(2));
    let sep = glyphs.separator();
    let mut lines: Vec<String> = Vec::new();
    let mut current = lead;
    let mut empty = true;
    for piece in pieces {
        let joined = if empty {
            format!("{current}{piece}")
        } else {
            format!("{current}{sep}{piece}")
        };
        if cell_width(&joined) <= width {
            current = joined;
            empty = false;
        } else if empty {
            // Nothing precedes it on this line: the piece alone is too wide, and only it is cut.
            lines.push(truncate_in(&joined, width, glyphs));
            current = String::new();
            empty = true;
        } else {
            lines.push(std::mem::take(&mut current));
            if cell_width(piece) <= width {
                current.clone_from(piece);
                empty = false;
            } else {
                lines.push(truncate_in(piece, width, glyphs));
                empty = true;
            }
        }
    }
    if !empty {
        lines.push(current);
    }
    lines
}

/// The fixed label a failed read shows instead of rows (`ADR-0034`): agentlemancer's own words naming
/// the pane, never the mux's text.
fn failure_label(why: PreviewFailure, pane: u64) -> String {
    match why {
        PreviewFailure::NotReadable => format!("pane {pane} not readable"),
        PreviewFailure::TimedOut => format!("pane {pane} read timed out"),
        PreviewFailure::MuxUnavailable => "wezterm could not be run".to_owned(),
        PreviewFailure::NotText => format!("pane {pane} did not return text"),
        PreviewFailure::LaneStopped => "preview stopped — restart agentlemancer".to_owned(),
    }
}

/// The no-room words (`Preview needs more room`, the Journal's `Journal needs more room`), where the
/// layout reserved them ([`DetailLayout::no_room`]): the plain pane's cut at the pane's width with
/// the tier's mark, the sheet's — exact words — wrapped by words onto the rows reserved
/// (`ADR-0053`).
fn draw_no_room(buf: &mut Buffer, glyphs: Glyphs, detail: &DetailLayout, dim: Style) {
    let Some(at) = detail.no_room else {
        return;
    };
    if detail.sheet {
        for (text, y) in sheet_words(NO_ROOM_JOURNAL, at.width)
            .into_iter()
            .zip(at.y..at.y + at.height)
        {
            buf.set_string(at.x, y, text, dim);
        }
    } else {
        buf.set_string(at.x, at.y, truncate_in(NO_ROOM, at.width, glyphs), dim);
    }
}

/// What the preview of a screen blank throughout says, in one dim line (X4 (6)).
const BLANK_SCREEN: &str = "blank screen";

/// One line of a preview as drawn: its text (already cut to the area's width) and whether it is a
/// dim status or header line (`true`) or a row of the pane's own screen (`false`).
pub(super) type PreviewLine = (String, bool);

/// The lines of the selected agent's preview in an area `width` × `height` (`ADR-0034`, `ADR-0052`
/// Q44): the one set of words both modes speak, the name alone differing — `Journal` for the
/// immersive sheet's own, `Preview` everywhere else:
///
/// - `no verified pane` for a Dead agent or one with no pane this tick, and `preview stale · the
///   list last refreshed <age>` while the latest accepted tick is stale — one line, nothing read;
/// - otherwise the header — `<Name> · pane 7 · read 3s ago` (`<Name> · pane 7` with no reading for
///   this identity yet), as the rule line when `boxed` — and, for this agent's own identity only,
///   its last rows with text (the read's blank bottom rows dropped first, X4 (6)), `blank screen`
///   for a screen blank throughout, `preview unavailable · <label>` for a failed read, or `waiting
///   for the first read`.
///
/// At most `height` lines.
pub(super) fn preview_content(
    view: &UiView<'_>,
    glyphs: Glyphs,
    id: &CardId,
    (width, height): (u16, u16),
    (boxed, journal): (bool, bool),
) -> Vec<PreviewLine> {
    let Some(card) = view.derived.cards.iter().find(|card| card.id == *id) else {
        return Vec::new();
    };
    let line = |text: &str| -> PreviewLine { (truncate_in(text, width, glyphs), true) };
    let mut lines: Vec<PreviewLine> = Vec::new();
    let pane = card
        .pane
        .as_ref()
        .map(agentlemancer_core::domain::VerifiedPane::pane)
        .filter(|_| !is_dead(card.state));
    let Some(pane) = pane else {
        return vec![line("no verified pane")];
    };
    let sep = glyphs.separator();
    if let Freshness::Stale(accepted) = freshness(view) {
        return vec![line(&format!(
            "preview stale{sep}the list last refreshed {}",
            super::age_words(view.now, accepted)
        ))];
    }
    let identity = PreviewIdentity {
        card: id.clone(),
        pane,
    };
    let reading = view
        .cockpit
        .preview
        .as_ref()
        .filter(|reading| reading.identity() == identity);
    let name = if journal { "Journal" } else { "Preview" };
    let mut pieces = vec![name.to_owned(), format!("pane {}", pane.as_u64())];
    if let Some(PreviewReading::Read(preview)) = reading {
        pieces.push(format!(
            "read {}",
            super::age_words(view.now, preview.read_at)
        ));
    }
    let header = pieces.join(sep);
    // The Journal's words are whole (P7); the plain Preview's rule keeps today's cut.
    if journal && boxed && cell_width(&preview_rule(glyphs, &header)) > width {
        lines.extend(
            header_lines(glyphs, &pieces, width)
                .into_iter()
                .map(|text| line(&text)),
        );
    } else if boxed {
        lines.push(line(&preview_rule(glyphs, &header)));
    } else {
        lines.push(line(&header));
    }
    match reading {
        None => lines.push(line("waiting for the first read")),
        Some(PreviewReading::Failed { why, .. }) => lines.push(line(&format!(
            "preview unavailable{sep}{}",
            failure_label(*why, pane.as_u64())
        ))),
        Some(PreviewReading::Read(preview)) => {
            // X4 (6): the screen's blank bottom rows are not its tail; the last rows with text are.
            let written = preview
                .rows
                .iter()
                .rposition(|row| !row.as_str().trim_end_matches(' ').is_empty())
                .map_or(0, |last| last + 1);
            if written == 0 {
                lines.push(line(BLANK_SCREEN));
            } else {
                let rows = &preview.rows[..written];
                let room = usize::from(height.saturating_sub(1));
                let skip = rows.len().saturating_sub(room);
                lines.extend(
                    rows.iter()
                        .skip(skip)
                        .map(|row| (preview_row_in(row, width, glyphs), false)),
                );
            }
        }
    }
    lines.truncate(usize::from(height));
    lines
}

/// Draws the selected agent's preview area ([`preview_content`]): a one-line status when the gate
/// is closed (Dead, no pane, a stale tick), the no-room line when the layout left none, otherwise
/// the header and the reading for this agent's own identity.
fn draw_preview(
    buf: &mut Buffer,
    view: &UiView<'_>,
    glyphs: Glyphs,
    detail: &DetailLayout,
    id: &CardId,
    dim: Style,
) {
    let Some(area) = detail.preview else {
        draw_no_room(buf, glyphs, detail, dim);
        return;
    };
    let content = preview_content(
        view,
        glyphs,
        id,
        (area.width, area.height),
        (detail.boxed, detail.sheet),
    );
    for ((text, status), y) in content.iter().zip(area.y..) {
        let style = if *status { dim } else { Style::default() };
        buf.set_string(area.x, y, text, style);
    }
}
