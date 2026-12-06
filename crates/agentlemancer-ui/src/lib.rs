//! Sidebar rendering and input mapping: draw one tick's `Derived` truth into a ratatui
//! frame (fixed-width aware — designed for 40 cells, degrading to 30) and translate keys
//! into `Intent`s. The UI never executes anything; effectful keys surface as data for
//! the shell to plan. Nothing outside this crate imports ratatui or crossterm.
//!
//! # The one rule this crate exists to keep
//!
//! **The UI never displays a state the core did not derive** (PRINCIPLES.md, prime directive).
//! Every Card state, Crypt, title, and badge on screen comes from a [`Derived`] the shell
//! handed in this frame; every refusal and confirmation on screen comes from a
//! [`Planned`](agentlemancer_core::plan::Planned) the shell got back from `core::plan`. This crate
//! composes no state of its own, caches nothing across ticks, and has no fallback that would
//! let a stale frame look like a fresh one. Where a signal is missing, the missing-ness is what
//! gets rendered (`Unknown`, "Catalog not loaded", a degradation notice) — never a plausible
//! substitute.
//!
//! # The seam
//!
//! Two entry points, one input bundle:
//!
//! - [`draw`] renders a frame from a [`UiView`] plus the ephemeral [`UiState`].
//! - [`handle_key`] and [`handle_mouse`] are pure: each mutates only [`UiState`] and returns a
//!   [`KeyOutcome`] the shell interprets. Neither performs I/O, plans anything, or decides
//!   policy. `handle_mouse` hit-tests against the same row layout [`draw`] draws (see
//!   [`render::ListLayout`], [`render::row_index_at`] and [`render::overlay_layout`]), so a click
//!   can never select something the renderer did not put there. A mouse event queued behind other
//!   input no frame has shown yet goes through [`handle_mouse_as_drawn`] instead: hit-tested
//!   against the frame last drawn — what the user clicked on — and revalidated against the state.
//!
//! Both take the same [`UiView`], so there is exactly one thing to learn about what the UI can
//! see, and a key or mouse handler can never react to something the renderer could not show.
//!
//! # Shapes that differ from ADR-0003's first design
//!
//! 1. **`draw` and `handle_key` take a [`UiView`] rather than a bare `&Derived`.** `Derived`
//!    carries neither Crypt collapse (that is persisted user choice, in
//!    [`TrackingState`](agentlemancer_core::domain::TrackingState)) nor the **Catalog** (which is,
//!    by definition, everything *not* in the sidebar) nor the shell's degradation reports. A
//!    renderer given only `Derived` would have to invent all three. The bundle is documented
//!    input-by-input on [`UiView`].
//! 2. **`handle_key` returns [`KeyOutcome`], not `Option<Intent>`.** Quit, "nothing is bound to
//!    that key", and "handled locally" are all real answers that `Option<Intent>` cannot express
//!    without lying by omission.
//! 3. **Every fold goes through `Intent` like everything else**
//!    ([`Intent::SetFold`](agentlemancer_core::plan::Intent::SetFold): a project, a worktree or a
//!    Lineage, `ADR-0037`). It is a persisted user choice living in `TrackingState`
//!    (chambers.feature: "Collapsing a Crypt persists"), whose fields are `pub(crate)` to core —
//!    so only `plan` may write it. A fold is sent *absolutely* (the UI computes the target from
//!    the `TrackingState` it just rendered, never a toggle core has to interpret), and edge cases
//!    — a fold already closed — are `plan`'s refusals, not the UI's judgement.
//! 4. **This crate owns the terminal** ([`terminal`]): setup, teardown, drawing, and the input
//!    read. With the event loop in the binary, the shell would otherwise have had to import
//!    crossterm, and the "nothing outside this crate" rule would have been a comment instead of a
//!    boundary. The shell's whole vocabulary is [`TerminalSession`], [`terminal::read_event`],
//!    [`terminal::restore_terminal`], and the re-exported
//!    [`KeyEvent`]/[`KeyCode`]/[`KeyModifiers`]/[`MouseEvent`]/[`MouseEventKind`]/[`MouseButton`]
//!    — no ratatui or crossterm type crosses the crate line.
//! 5. **Mouse support reuses [`KeyOutcome`] rather than inventing a parallel type.** A click and
//!    a keystroke resolve to the same answers — "nothing bound", "handled locally", "act on this
//!    `Intent`", "quit", and the rest of [`KeyOutcome`]'s variants — so [`handle_mouse`] returns
//!    exactly the type [`handle_key`] does, and the shell's one `match` over it
//!    (`agentlemancer::run::Shell::on_key`, `Shell::on_mouse`) needn't learn a second vocabulary.
//!
//! [`Derived`]: agentlemancer_core::reconcile::Derived

pub mod animation;
pub mod catalog;
pub mod cells;
pub mod input;
pub mod notice;
pub mod render;
pub mod spell_bar;
pub mod spell_glyph;
pub mod spellbook;
pub mod state;
pub mod terminal;
pub mod theme;
pub mod view;

#[cfg(test)]
mod lineage_vitals_tests;
#[cfg(test)]
mod sweep_tests;

pub use crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

pub use crate::animation::{
    BOUT_GAP_MILLIS, BOUT_MILLIS, EffectKind, IDLE_MILLIS, LookClass, Pose, Saying, effect_level,
    effect_rising, next_bout_change, next_visible_bout_change, pose_at,
};
pub use crate::catalog::{
    CatalogEntry, CatalogView, FinderBadge, FinderCard, FinderItem, FinderPick, FinderRequest,
    FinderScope,
};
pub use crate::cells::{
    AGENT_COLUMN, Cell, Fill, Health, agent_glyph_spans, cell_spans, cells_word_parts, cells_words,
    worktree_cells,
};
pub use crate::input::{
    KEY_HELP, KeyOutcome, cast_at, escape_layer, focus_touched_pane, handle_key, handle_mouse,
    handle_mouse_as_drawn, key_help, mutates_finder_query, reanchor_finder,
    selected_card_on_screen, spell_project_for_selection, summon_folder_for_selection,
    touched_pane,
};
pub use crate::notice::{Notice, NoticeScope, NoticeSeverity, Notices};
#[cfg(feature = "testkit")]
pub use crate::render::frame_lines;
pub use crate::render::{
    FrameLayout, GO_PICKER_TAB_ORDER, HIDDEN_MARK, draw, drawn_finder_items, finder_banner_row,
    finder_body_height, finder_count_text, finder_sort_at, finder_sort_text, finder_title_right,
    finder_value_hint, frame_layout, info_lines, planned_fact_rows, project_info_lines,
    visible_finder_cards,
};
pub use crate::spell_bar::{BarSlot, bar_slots};
pub use crate::spell_glyph::judge_glyph;
pub use crate::spellbook::{
    AnswerForm, CastSettlement, FormInput, FormInputKind, SpellFooter, SpellbookAction,
    SpellbookMode, SpellbookRow, SpellbookState, draw_spell_footer, draw_spellbook,
    handle_spellbook_key, settle_cast, spellbook_key_help,
};
pub use crate::state::{
    ActionOutcome, Animation, Armed, ArmedSubject, DeadAgents, EscapeLayer, FRAME_MILLIS,
    FinderReturn, Flash, FlashTone, FocusSeq, FooterMessage, InfoSubject, ListChoices,
    NewWorktreeStage, Overlay, PaneFocus, PruneReportView, SHAKE_FRAMES, Sections, Selection,
    Shake, ShakeTarget, SummonLanding, SweepReport, SweepReportRow, TargetMode, UiState,
};
pub use crate::terminal::{SetupStep, TerminalError, TerminalEvent, TerminalSession};
pub use crate::theme::{
    Badge, Design, GlyphTier, Glyphs, Mark, PerState, Quest, RoleName, Structure, ThemeChoice,
    ThemeError, ThemeMode, badge_word, load_design, state_label_in,
};
pub use crate::view::{
    CockpitFacts, CryptCounts, ListingGap, PaneOccupant, Row, Section, StateSince, UiView,
    bare_pane, chamber_label, chamber_of_card, describe_pane, find_chamber, row_fold, rows,
};
