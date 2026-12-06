//! Ephemeral view state: what is selected, what overlay is open, and what the last action said.
//!
//! Everything here is *this run's* state and nothing else. Persisted user choices — Crypt
//! collapse, card order, aliases, tracked/buried — live in
//! [`TrackingState`](agentlemancer_core::domain::TrackingState) and are read through
//! [`UiView`](crate::view::UiView), never mirrored here. The split is what stops the UI drifting
//! from the core: there is no local copy to get stale.
//!
//! # Modals — the third input design
//!
//! One overlay at a time, held in [`Overlay`]. Two of them are *armed by the shell* rather than
//! opened by a key, and that is the whole protocol for policy:
//!
//! ```text
//! key ──► Intent ──► shell ──► core::plan ──► Planned::NeedsConfirm(c)
//!                                              │
//!                     ui.arm_confirmation(c) ◄─┘
//!
//! y/enter ──► KeyOutcome::Act(c.on_confirm)  ── the *same Intent*, confirmed: true
//! ```
//!
//! The UI never decides that burying a live Card needs asking, never composes the question, and
//! never synthesises the confirmed `Intent`: it renders
//! [`ConfirmationReason`](agentlemancer_core::plan::ConfirmationReason) and hands
//! [`Confirmation::on_confirm`] straight back. `plan` re-decides from scratch, so a confirmation
//! that has gone stale (the Card died meanwhile) is re-planned honestly instead of being trusted.
//!
//! [`Refusal`] takes the same route in reverse: the shell reports it, the UI shows
//! [`RefusalReason`](agentlemancer_core::plan::RefusalReason)'s `full_in`
//! (`agentlemancer_core::plan::RefusalReason::full_in`) rendering, in [`UiState`]'s own
//! [`words`](UiState::words) — which already carries the remedy — and adds nothing of its own.
//! When the footer is too narrow to hold that whole sentence it shows `compact_in`, which `core`
//! also wrote: the UI chooses *which* form fits and rewords neither ([`FooterMessage`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, ChamberId, CryptId, HarnessKind, InertText, PaneId, Timestamp,
};
use agentlemancer_core::finder::FinderSort;
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{Confirmation, GoChoice, Refusal};
use agentlemancer_core::ports::{FocusReading, PaneObservation};
use agentlemancer_core::prune::PrunePreview;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::sweep::SweepVerdict;
use agentlemancer_core::tick_schedule::GatherRequestId;
use agentlemancer_core::worktree_remove::ForceOffer;
use ratatui::layout::Rect;

use crate::catalog::{FinderPick, FinderScope};
use crate::theme::decoration::Decorations;
use crate::theme::{Design, ThemeMode};
use crate::view::{Row, Section, chamber_of_card, find_chamber};

mod cosmetics;

pub(crate) use cosmetics::TITLE_LETTERS;

/// What the user is pointing at.
///
/// **An id, never a row index**: `Derived` is rebuilt every tick, so an index means a different
/// row each time the world changes underneath the user — the classic way a list UI acts on the
/// wrong row. An id survives a rebuild, and when it stops existing the selection is visibly lost
/// rather than silently re-pointed (see [`UiState::selection`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// A Crypt's header row. The only selectable thing in a collapsed Crypt, which is what makes
    /// it re-openable.
    Crypt(CryptId),
    /// A worktree row (`ADR-0031`).
    Chamber(ChamberId),
    /// A Card row under its worktree (a folded ancestor's row included).
    Card(CardId),
    /// A Card's row inside one of the two sections. Its own variant, so a Card selected in a
    /// section stays selected there and not on its tree row below.
    Attention(CardId, Section),
}

impl Selection {
    /// The Card this selection names, in a section or in the tree; `None` for a header or a
    /// worktree row.
    #[must_use]
    pub const fn card(&self) -> Option<&CardId> {
        match self {
            Self::Card(card) | Self::Attention(card, _) => Some(card),
            Self::Crypt(_) | Self::Chamber(_) => None,
        }
    }
}

/// The one overlay that may be open, or none.
///
/// Not a stack: a fixed 40-cell sidebar has no room for nesting, and "escape closes the thing you
/// see" is worth more than composability. Opening an overlay while one is open is refused by
/// [`handle_key`](crate::input::handle_key), never silently stacked.
///
/// Every overlay covers the whole sidebar area rather than floating — a centred box inside 30
/// cells is a box with no content.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Overlay {
    /// Nothing is open; keys act on the list.
    #[default]
    None,
    /// The **Finder** (`f`, or `F` scoped to a Crypt). Spans the whole Catalog, Raised and
    /// Buried Sessions alike (CONTEXT.md "Finder").
    ///
    /// Named for what it is, not for what its query field does: CONTEXT.md's Finder entry avoids
    /// "search" as the screen's name, and that Avoid list reaches identifiers too. The *matching*
    /// keeps the word — [`CatalogView::matches`](crate::catalog::CatalogView::matches) is a
    /// search, and it is only ever a stage of the Finder.
    Finder {
        /// What the user has typed so far, verbatim — no trimming, no case folding (matching
        /// folds, the query does not).
        query: String,
        /// Which row is selected — a Session or a hidden project — by id so it survives a
        /// Catalog refresh. `None` when there are no rows, or when the previously selected one
        /// stopped matching.
        selected: Option<FinderPick>,
        /// The Crypt this Finder is narrowed to, or `None` for the whole Catalog.
        ///
        /// Owned rather than a `CryptId` the renderer looks up per frame: a scope must keep
        /// naming the Crypt it was opened on even after that Crypt's last Card leaves the
        /// sidebar, which is precisely when a user is searching inside it
        /// ([`FinderScope`]).
        ///
        /// Cleared without closing: `backspace` on an **empty** query widens the Finder back to
        /// the whole Catalog. That is the one gesture that removes it, and it is deliberately the
        /// same key that removes the last thing typed — the scope is the token to the left of an
        /// empty query. `esc` still closes the overlay outright, so neither key has to mean both.
        scope: Option<FinderScope>,
    },
    /// Rename (`R`): a text input over one Card's alias.
    Rename {
        /// The Card being renamed — captured when the overlay opened, so the alias cannot land
        /// on a different Card if the selection moves.
        card: CardId,
        /// The Card's current display title (alias-over-native, already resolved), shown as
        /// dimmed context above the edit field — never editable, never touched again after the
        /// overlay opens.
        ///
        /// Kept apart from `input` on purpose (FIX: rename overlay pre-fill). Pre-filling
        /// `input` with this text was the bug: a Card whose current title outran the sidebar's
        /// truncated display let a user type without ever seeing the unchanged prefix, so
        /// "backspace the old title, type the new one" silently became "append to a title you
        /// cannot read in full". `input` now starts empty and `current` is read-only prose.
        current: String,
        /// The edit buffer. Starts empty, however long `current` is.
        input: String,
    },
    /// Summon (`s`): pick a Harness; the folder is fixed when the overlay opens.
    Summon {
        /// The folder the fresh Session will start in. **v1: this is the selected Crypt's own
        /// folder** ([`CryptId::as_path`](agentlemancer_core::domain::CryptId::as_path)) — there is no
        /// folder picker, because a path-entry field in a 40-cell sidebar is worse than useless
        /// and a directory browser is a feature, not a v1. Consequence, documented rather than
        /// hidden: Summon is impossible with no Crypt selected, and the key says so instead of
        /// guessing a folder (CONTEXT.md "Summon": *a chosen folder*).
        folder: PathBuf,
        /// The currently highlighted harness.
        harness: HarnessKind,
        /// Set when the overlay was opened for a worktree (`s` on a worktree row, or after `n`
        /// created one): `enter` lands with it (L7, `ADR-0044`). `None` keeps the default
        /// arrival.
        landing: Option<SummonLanding>,
    },
    /// The keyboard-only **Spellbook** (`S`), either its list or retained transcript mode.
    ///
    /// A variant of the one existing overlay enum, never a second stack: every Arc 5a overlay
    /// still covers the complete sidebar and layered Escape is handled inside its state.
    Spellbook(Box<crate::spellbook::SpellbookState>),
    /// A confirmation armed by the shell from `Planned::NeedsConfirm`. The UI renders it and
    /// hands [`Confirmation::on_confirm`] back on agreement; it composes no question of its own.
    Confirm(Confirmation),
    /// `d`'s forced deletion (`ADR-0055`): the typed-name field over the memory-only offer a
    /// completed git refusal armed. The scroll is [`UiState::overlay_scroll`]'s.
    ForceRemove {
        /// The offer: the words, the loss set and the minted target the typed name confirms.
        offer: Box<ForceOffer>,
        /// What has been typed, verbatim.
        input: String,
        /// Whether the last `enter` found the typed name wrong (`type "<name>" to delete it`).
        mismatch: bool,
    },
    /// `P`'s overlay (`ADR-0056`): reading the stale registrations, then their preview with the
    /// Yes/No answer. The scroll is [`UiState::overlay_scroll`]'s.
    Prune {
        /// The project, captured when `P` was pressed.
        crypt: CryptId,
        /// Its title (foreign: a folder's name; drawn inert).
        project: String,
        /// Where the overlay stands.
        stage: PruneStage,
    },
    /// The notices list (`!`), showing every [`Notice`](crate::notice::Notice) in full.
    Notices,
    /// The key map (`?`), rendered from [`KEY_HELP`](crate::input::KEY_HELP) — the same constant
    /// [`handle_key`](crate::input::handle_key)'s own documentation is written from, so what the
    /// user reads on screen and what the module doc claims cannot drift apart.
    Help,
    /// The Portal pane picker (`p`): every pane this tick observed, so the user can point at
    /// the one arrivals should rotate through (`ADR-0005`).
    ///
    /// Lists [`UiView::panes`](crate::view::UiView::panes) — this tick's observations and
    /// nothing else, so a pane that has closed cannot be picked and a pane that opened a second
    /// ago is already there. Designating one is not a Card action and produces no `Intent`: it
    /// is [`KeyOutcome::DesignatePortal`](crate::input::KeyOutcome::DesignatePortal), which the
    /// shell answers by writing its own sidecar.
    PortalPicker {
        /// The highlighted pane, by id so it survives a re-observation between keystrokes.
        /// `None` when this tick observed no panes at all.
        selected: Option<PaneId>,
    },
    /// The **info overlay** (`i`): every git fact of one worktree, or a project's listing, one
    /// fact per line with its age (`ADR-0032`) — or every fact of an agent (`I`) or of
    /// a Finder row (`ctrl-o`, R31). Read from this frame's `Derived` every time it is
    /// drawn, never copied here.
    Info {
        /// Whose facts are shown — captured when the overlay opened, so moving the selection
        /// underneath cannot change what is being read.
        subject: InfoSubject,
        /// How many **display lines** — the facts word-wrapped at the pane's width — are
        /// scrolled off the top (`j`/`k`, `↓`/`↑`, the wheel), so a fact longer than the body
        /// stays reachable to its last character.
        scroll: u16,
        /// The Finder this overlay was opened from (R31), which `esc` returns to exactly —
        /// its query, selection, scope and sort — as a return, not a new open. `None` for an
        /// overlay opened from the list, which `esc` simply closes.
        back: Option<FinderReturn>,
    },
    /// The **go-to picker** (`enter` on a worktree row with two or more places,
    /// `ADR-0031` "Go to worktree"): the worktree's places grouped by window and tab, then
    /// `＋ new tab here` and `＋ in the Portal`. Read from this frame's `Derived` every time it is
    /// drawn, never copied here.
    GoToPicker {
        /// The worktree being gone to — captured when the picker opened, so `enter` names the row
        /// the user chose from even after the world moved (`plan` revalidates it, r5 F-5).
        chamber: ChamberId,
        /// The highlighted choice, by pane id or create row, so it survives a re-observation
        /// between keystrokes.
        selected: GoChoice,
    },
    /// The **name field** (`n`, `ADR-0044`): a one-line branch name for a new worktree of one
    /// project.
    NewWorktree {
        /// The project, captured when the field opened.
        crypt: CryptId,
        /// Its title (already inert), for the field's title line.
        project: String,
        /// The typed name, verbatim.
        input: String,
        /// Where the field stands.
        stage: NewWorktreeStage,
    },
    /// The **place picker** (`ADR-0044`): a Summon opened for a worktree with two or more places
    /// that are not parked. Read from this frame's `Derived` every time it is drawn.
    LandingPicker {
        /// The worktree the agent lands with.
        chamber: ChamberId,
        /// The Harness chosen in the Summon picker.
        harness: HarnessKind,
        /// The new tab's title, kept so the intent can carry it.
        title: Option<InertText>,
        /// The highlighted place.
        selected: PaneId,
    },
}

/// Where a Summon opened for a worktree lands (L7, `ADR-0044`): with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummonLanding {
    /// The worktree.
    pub chamber: ChamberId,
    /// The new tab's title when no place takes the agent: `ψ <short>` for a repository's working
    /// tree; `None` (`WezTerm`'s own title) for a plain folder's row or when it could not be read.
    pub title: Option<InertText>,
}

/// Where the name field stands (`ADR-0044`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewWorktreeStage {
    /// Being typed.
    Editing,
    /// Refused before anything was written: the refusal's sentence, already inert.
    Refused(String),
    /// Sent: the creation runs off the UI thread; the name is frozen.
    Creating,
}

/// Where `P`'s overlay stands (`ADR-0056`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneStage {
    /// The survey is being read off the UI thread.
    Reading,
    /// The preview of every eligible stale registration, with the marked answer.
    Preview {
        /// What a Yes would ask to prune.
        preview: Box<PrunePreview>,
        /// The marked answer; starts on [`PruneAnswer::No`].
        answer: PruneAnswer,
    },
}

/// The preview's marked answer (`ADR-0056`): memory-only, always starting on `No`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PruneAnswer {
    /// `[Yes]`: `enter` prunes.
    Yes,
    /// `[No]`: `enter` closes, writing nothing.
    No,
}

/// What the info overlay ([`Overlay::Info`]) — and the cockpit's detail pane — describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InfoSubject {
    /// One worktree row: every fact of `ADR-0032`'s table, then its PR, places and agents.
    Chamber(ChamberId),
    /// One project header: its listing (fresh, stale, never succeeded, or not asked, with the
    /// failure's reason) and its base — the one place a project with no worktree row to press
    /// `i` on says why its worktrees are unknown (`ADR-0031`) — then its kind and its agents.
    Crypt(CryptId),
    /// One agent (`I`, R26): every fact of its Card, so whatever the detail pane clips —
    /// or a 40-column sidebar has no room for — is readable whole.
    Card(CardId),
    /// One Finder row (R31): a Session — Raised or Catalog-only — with every fact the
    /// Finder knows of it (and, when it is Raised, its agent's), or a hidden project. The
    /// full-facts surface of the full-screen Finder's detail pane, opened by `ctrl-o` or a click.
    Finder(FinderPick),
}

/// The Finder an info overlay was opened from (R31): everything `esc` needs to put that
/// exact Finder back — the query as typed, the selected row, the scope and the sort. The sort is
/// restored too, because a return is not an open (`ADR-0016`'s reset-on-open does not apply).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderReturn {
    /// The query, verbatim.
    pub query: String,
    /// The selected row, by identity.
    pub selected: Option<FinderPick>,
    /// The Crypt the Finder was narrowed to, if any.
    pub scope: Option<FinderScope>,
    /// The order its rows were in.
    pub sort: FinderSort,
}

/// One focus observation's place in the go-to picker's ranking (`ADR-0031` "Ranking",
/// r3 F-7): the next value of **one** monotonic in-memory counter the shell owns, taken when the
/// observation reaches agentlemancer — an accepted tick's `list-clients` reading, when the tick is
/// accepted (the bridge's focus feed, once the other source, is retired).
///
/// A count of arrivals, never a clock: two focus changes in one second, or a wall clock set back,
/// cannot reorder it, because no wall-clock value is ever compared. Never persisted; a restart
/// starts the numbering over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FocusSeq(u64);

impl FocusSeq {
    /// A sequence value from its number — for the shell's counter and for tests.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// The number itself.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    /// The value after this one: what the counter hands to the next observation. Saturates
    /// rather than wrapping, so a later observation can never rank below an earlier one.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// What the user **armed**: a Session waiting for a destination (`ADR-0017`), or a worktree
/// waiting for its third click (`ADR-0037`, Arc 18).
///
/// Spell-targeting reverses the arrival: `ctrl-t` in the Finder arms the selected Session, and the
/// *next* thing the user does — focusing a pane, or picking one from the mode this value can also
/// hold — is the destination. Arming never closes the Finder, so a user can cast one Session into
/// one pane and the next into another without reopening anything. A worktree is armed by the
/// mouse only and is **never Cast** (`ADR-0037`, D1): no pane is ever its destination, so pane
/// focus leaves it armed (Q9 (b)) and only its third click — which goes there — `esc`, a right
/// click on it, a click on another row, an overlay opening or an emitted action ends it.
///
/// **Ephemeral, and deliberately so.** It lives on [`UiState`] beside the selection and the shake,
/// is never written to `state.json`, and does not survive a restart. An armed Session is a gesture
/// half-finished, not a preference — persisting one would mean a sidebar that came back up already
/// pointing a Session at a pane the user has long since closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Armed {
    /// What is armed.
    subject: ArmedSubject,
    /// Its name as the arming drew it, scrubbed — see [`Armed::title`].
    title: String,
    /// Every pane that **existed** when the arming happened.
    ///
    /// A pane that was not here then can never be a touch (`ADR-0017`, B2): a pane the user has
    /// not focused is not a destination, and a pane that appeared *after* the arming has, by
    /// construction, never been focused *since* it. QA drove exactly that hole — a brand-new pane,
    /// never activated by anybody, completed a cast and Banished a bystander with zero gesture,
    /// because `wezterm cli split-pane` leaves its newcomer active and "active now, not active at
    /// arm time" read that as a focus.
    ///
    /// **Ignored, never refused**: a pane outside this set is simply not a
    /// touch, and the picker still reaches it.
    born_before: std::collections::BTreeSet<PaneId>,
    /// What the **previous** observation said about each pane's activity — the baseline a touch is
    /// a *transition* away from.
    ///
    /// Seeded at arm time and replaced every tick by [`UiState::observe_panes`]. A touch is an
    /// observed `false` → `true`, never "true now and not true at arm time": the latter fires once
    /// for a pane that was simply never in the arm snapshot and keeps firing for as long as
    /// nothing else moves, which is how a pane nobody touched became a destination.
    previous: std::collections::BTreeMap<PaneId, bool>,
    /// How the destination is being chosen.
    mode: TargetMode,
    /// Whether an `Intent` for this arming has been emitted and not yet answered for
    /// ([`UiState::mark_cast_pending`], `ADR-0017`, B3).
    pending: bool,
    /// What `list-clients` said when the shell stamped this arming (the wake that created it), and the baseline the
    /// next reading is a transition away from (`crate::input::focus_touched_pane`, ADR-0025). `None` until
    /// stamped: an unstamped arming admits no focus touch at all (fail closed).
    focus: Option<FocusStamp>,
}

/// The client focus an arming has consumed so far: the last reading ([`FocusReading`]) and the gather request after
/// which a reading is fresh (the highest posted when the arming was created; `None` when none had been).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FocusStamp {
    /// The last reading this arming consumed — the baseline a touch is a transition from.
    seen: FocusReading,
    /// A reading whose gather was requested at or before this predates the arming and is history.
    barrier: Option<GatherRequestId>,
}

/// What an [`Armed`] gesture points: one arming at a time, so arming either replaces the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArmedSubject {
    /// A Session, Cast into the next pane that qualifies (`ADR-0017`, `ADR-0025`).
    Card(CardId),
    /// A worktree row (`ADR-0037`, Arc 18): never Cast; its third click goes there.
    Chamber(ChamberId),
}

/// How an [`Armed`] Session's destination is being chosen (`ADR-0017`).
///
/// **A field, not a second [`Overlay`].** The picker is a *mode inside the Finder*, so `Overlay`
/// stays a single enum with no stacking machinery — the Finder's query, its rows and its scope are
/// all still there, and `esc` peels one layer instead of closing everything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetMode {
    /// **Touch-to-target**: the next pane the user focuses becomes the destination, observed on an
    /// ordinary tick and never captured. Nothing is intercepted, no key is grabbed, and the user's
    /// own `WezTerm` bindings keep working.
    Touch,
    /// The pane picker, for a user who would rather not leave the keyboard.
    Picker {
        /// The highlighted pane, by id so it survives a re-observation between keystrokes.
        /// `None` when this tick observed no pane worth offering.
        selected: Option<PaneId>,
    },
}

/// Which layer `esc` takes off (`ADR-0017`).
///
/// **Layered, one press per layer**: picker mode → armed → plain Finder → closed. Each press
/// undoes exactly the thing the last gesture did, which is what makes `esc` safe to lean on: a
/// user who has armed the wrong Session gets rid of the arming without losing the query they
/// typed to find it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeLayer {
    /// Leave the pane picker, staying armed and staying in the Finder.
    ClosePicker,
    /// Disarm, staying in the Finder with its query and scope intact.
    Disarm,
    /// Close the Finder — what `esc` has always done, and what it still does when nothing is
    /// armed.
    CloseFinder,
}

impl Armed {
    /// What is armed.
    #[must_use]
    pub const fn subject(&self) -> &ArmedSubject {
        &self.subject
    }

    /// The Session that will be cast, or `None` while a worktree is armed — the one question
    /// every cast path asks first, so an armed worktree is never Cast (D1).
    #[must_use]
    pub const fn card(&self) -> Option<&CardId> {
        match &self.subject {
            ArmedSubject::Card(card) => Some(card),
            ArmedSubject::Chamber(_) => None,
        }
    }

    /// The armed worktree, or `None` while a Session is armed.
    #[must_use]
    pub const fn chamber(&self) -> Option<&ChamberId> {
        match &self.subject {
            ArmedSubject::Chamber(chamber) => Some(chamber),
            ArmedSubject::Card(_) => None,
        }
    }

    /// Its name, as the banner and the footer draw it: **scrubbed** of control characters and
    /// newlines — a Session's title, or a worktree's `ψ <short>` / `⌂ <project>` label.
    ///
    /// A Session title is another program's file content. Every surface that draws one through
    /// [`Buffer::set_string`](ratatui::buffer::Buffer::set_string) is already safe — that function
    /// drops control characters itself — but a title is scrubbed *here*, once, at the moment it
    /// stops being a row's text and becomes remembered state, so that no later surface has to
    /// remember. The wave-30 incident is the reason the rule exists: a raw `ESC` inside an
    /// `ai-title` reached a `Paragraph` and renamed agentlemancer's own pane through `OSC 0`.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Whether `pane` existed when the arming happened — the first of touch-to-target's four
    /// conditions (`ADR-0017`, B2). A pane born since is never a touch.
    #[must_use]
    pub fn born_before_arming(&self, pane: PaneId) -> bool {
        self.born_before.contains(&pane)
    }

    /// Whether `pane` was observed **inactive** at the previous observation — the baseline half of
    /// the inactive→active transition a touch is.
    ///
    /// `false` both for a pane that was active and for one the previous observation did not
    /// mention at all, and those are the same answer on purpose: neither is evidence of a
    /// transition, and this rule's only permitted failure direction is to under-report.
    #[must_use]
    pub fn was_inactive(&self, pane: PaneId) -> bool {
        self.previous.get(&pane) == Some(&false)
    }

    /// Whether the pane set **changed** between the previous observation and `panes` — a pane
    /// appeared, or one vanished.
    ///
    /// A tick that answers `true` casts nothing (`ADR-0017`, B2). Structural churn pollutes the
    /// activation evidence: `WezTerm` activates a neighbour when a pane closes, and a split leaves
    /// its newcomer active, so a tick in which the world's shape moved cannot tell a person's
    /// focus from the mux's own bookkeeping. Suppressing the whole tick closes that class without
    /// having to enumerate it.
    #[must_use]
    pub fn pane_set_changed(&self, panes: &[PaneObservation]) -> bool {
        panes.len() != self.previous.len()
            || panes
                .iter()
                .any(|pane| !self.previous.contains_key(&pane.pane))
    }

    /// How the destination is being chosen.
    #[must_use]
    pub const fn mode(&self) -> &TargetMode {
        &self.mode
    }

    /// Every pane that existed when this arming happened.
    #[must_use]
    pub const fn born_before(&self) -> &std::collections::BTreeSet<PaneId> {
        &self.born_before
    }

    /// Each arming-time pane's active bit, retained for the polling touch path.
    #[must_use]
    pub const fn previous(&self) -> &BTreeMap<PaneId, bool> {
        &self.previous
    }

    /// Whether the shell has stamped this arming with the client focus it was created under
    /// ([`UiState::stamp_focus`]).
    #[must_use]
    pub const fn focus_stamped(&self) -> bool {
        self.focus.is_some()
    }

    /// Consumes one accepted tick's `reading` (ADR-0025): the baseline advances to it whatever happens, and
    /// the answer is the pair `(previous, fresh)` — the reading it replaces and whether its gather was requested after
    /// the arming. `None` for an unstamped arming.
    pub(crate) fn consume_focus(
        &mut self,
        reading: FocusReading,
        request: GatherRequestId,
    ) -> Option<(FocusReading, bool)> {
        let stamp = self.focus.as_mut()?;
        let fresh = stamp.barrier.is_none_or(|barrier| request > barrier);
        let previous = std::mem::replace(&mut stamp.seen, reading);
        Some((previous, fresh))
    }
}

/// One title, safe to remember and to draw anywhere — **wave 30's own scrubber**, not a second
/// one (`ADR-0017`, R6).
///
/// This function used to filter `char::is_control` and collapse whitespace, which is strictly
/// weaker than the rule the rest of agentlemancer holds titles to: it let every Unicode **bidi format
/// character** through, and those are exactly the characters that make a title render as words it
/// does not contain. A second, weaker copy of a security rule is how the first one stops being
/// true, so there is no copy any more —
/// [`scrub_title_text`](agentlemancer_core::domain::scrub_title_text) is the single home, and the
/// banner reaches it.
///
/// `None` — a title made of nothing but whitespace and stripped characters — becomes the empty
/// string here rather than an absence: the banner's job is to name what is armed, and it names it
/// with whatever the Session's own row was drawn with. An empty banner title says "this Session
/// has no name agentlemancer can render", which is true and is what the row said too.
fn scrubbed_for_banner(title: &str) -> String {
    agentlemancer_core::domain::scrub_title_text(title).unwrap_or_default()
}

/// How many frames one refusal shake lasts.
///
/// Fixed and small on purpose (`ADR-0005`): the effect exists to say "that did nothing" without
/// words, and an animation long enough to be watched is one long enough to be in the way. The
/// shell drives it with exactly this many bounded wakes and then stops — there is no loop, no
/// timer to cancel, and nothing to leak if agentlemancer is killed mid-shake.
pub const SHAKE_FRAMES: u8 = 4;

/// The bounded nudge a refused action gives the Card it named.
///
/// Pure data: the renderer is handed the frame index and offsets the Card's two content lines by
/// it ([`shake_offset`](crate::render::shake_offset)); the *timing* belongs entirely to the
/// shell. That split is what keeps `draw` a pure function of its inputs, and it is why a missed
/// frame simply ends the animation instead of desynchronising it — there is no clock here to
/// fall behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shake {
    /// The row that was refused. A shake follows the row, not the selection: if the selection
    /// moves while the frames are still arriving, the row that was refused keeps shaking.
    pub target: ShakeTarget,
    /// Which frame is being drawn, from `0` to [`SHAKE_FRAMES`] minus one.
    pub frame: u8,
    /// Whether a painted frame has displaced the target (`ADR-0005`, bugfix-3 amendment): set by
    /// the first painted frame that finds it so ([`UiState::acknowledge_painted`]).
    acknowledged: bool,
    /// The words of the refusal this shake carries while its hint withholds them, until the first
    /// painted frame decides whether the shake answered ([`UiState::hold_words`]).
    held: Option<Refusal>,
}

/// What a [`Shake`] nudges: a Card's rows, or a project's header (a refused `h`, `ADR-0031`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShakeTarget {
    /// Every row of this Card — its tree row, its section row, its folded row.
    Card(CardId),
    /// This project's header.
    Crypt(CryptId),
}

impl Shake {
    /// A shake on `target` at frame zero, nothing decided and no words held.
    const fn new(target: ShakeTarget) -> Self {
        Self {
            target,
            frame: 0,
            acknowledged: false,
            held: None,
        }
    }

    /// The Card shaking, or `None` when a header is.
    #[must_use]
    pub const fn card(&self) -> Option<&CardId> {
        match &self.target {
            ShakeTarget::Card(card) => Some(card),
            ShakeTarget::Crypt(_) => None,
        }
    }

    /// Whether a painted frame has displaced the target: the shake answered the refusal.
    #[must_use]
    pub const fn acknowledged(&self) -> bool {
        self.acknowledged
    }

    /// Whether the shake still carries refusal words no painted frame has decided.
    #[must_use]
    pub const fn has_held_words(&self) -> bool {
        self.held.is_some()
    }
}

/// One footer sentence in the two forms its **remedy-first budget** may have to choose between
/// (`ADR-0007`).
///
/// # The problem this solves
///
/// The footer wraps to at most [`FOOTER_MAX_LINES`](crate::render::FOOTER_MAX_LINES) lines and
/// then truncates, so at [`MIN_WIDTH`](crate::render::MIN_WIDTH) a message has room for three
/// short lines and not one word more. Truncation always eats the *last* clause — which is the
/// remedy on a refusal, and the news on a success ("it is now your Portal") — while the words
/// it spares are the ones the user needed least: the sixty characters of an absolute path inside a
/// pane description, spelled whole because `ADR-0007` says a shortened path is worse than a long
/// one.
///
/// So a message carries both forms, and the renderer picks the longest that *fits*
/// ([`wrap_footer_message`](crate::render::wrap_footer_message)) instead of cutting the only one
/// it has.
///
/// # The rule the two forms follow
///
/// Clauses rank: what happened (with the Card's own title) first, the remedy or the news second,
/// the pane description last — and last is where the budget is spent. A pane rendered as
/// [`describe_pane`](crate::view::describe_pane)'s whole sentence in `full` becomes the bare
/// `pane N` in `compact`: visibly less informative, never misleading, and never a *shortened path*,
/// which is the thing `ADR-0007` actually ruled out.
///
/// **`compact` is written, not derived.** Both forms are composed at the same site from the same
/// facts, so neither can drift from the other, and neither is a truncation of the other: a compact
/// form is a sentence somebody wrote and it ends where it means to. It may say less than `full`; it
/// may never say anything `full` does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FooterMessage {
    /// The whole sentence, for a footer with room for it.
    pub full: String,
    /// The same facts with the least load-bearing clauses spent, so that the remedy or the news
    /// survives a narrow pane.
    pub compact: String,
}

impl FooterMessage {
    /// A message with nothing to shed: both forms are the same words.
    ///
    /// Named rather than reached by constructing the struct with two equal strings, because it is
    /// a claim worth making deliberately — *this sentence has no clause it can give up* — and it
    /// is the honest answer for a port's own error text, which this crate never rewords.
    #[must_use]
    pub fn same(text: String) -> Self {
        Self {
            compact: text.clone(),
            full: text,
        }
    }

    /// A message in both of its forms, in the order they are spent: `full` first, `compact` when
    /// `full` does not fit.
    #[must_use]
    pub const fn tiered(full: String, compact: String) -> Self {
        Self { full, compact }
    }

    /// Appends `clause` to **both** forms — for a clause that has nothing to shed and must
    /// therefore survive into the compact tier as it stands.
    ///
    /// A clause with a shorter form of its own is not this: it is composed into both strings at
    /// the site, so that the compact tier gains the compact clause (`crate` `execute`'s own
    /// `Clause`). This exists for the ones that are already a handful of words — "no portal: the
    /// mux reports no tty for that pane" — where an abbreviation would be invention, not economy.
    pub fn push_str(&mut self, clause: &str) {
        self.full.push_str(clause);
        self.compact.push_str(clause);
    }

    /// The same message with `prefix` in front of both forms — the footer's notice badge, which
    /// is never part of what a composing site said.
    #[must_use]
    pub fn prefixed(&self, prefix: &str) -> Self {
        Self {
            full: format!("{prefix}{}", self.full),
            compact: format!("{prefix}{}", self.compact),
        }
    }
}

/// A one-line message under the list: what the last action did, said, or refused.
///
/// Transient by design — the next action replaces it, `esc` dismisses it — because a message
/// that lingers stops being read. Degradation does **not** go here; it goes in
/// [`Notices`](crate::notice::Notices), which cannot be dismissed while its cause persists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flash {
    /// The text in both of the forms the footer may choose between; the renderer picks one and
    /// truncates only if even the compact one does not fit.
    pub text: FooterMessage,
    /// How to colour it.
    pub tone: FlashTone,
}

/// The kind of thing a [`Flash`] is saying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashTone {
    /// It worked.
    Done,
    /// `core::plan` refused it. Normal, expected, and never an error.
    Refused,
    /// It was attempted and failed — a port error the shell surfaced.
    Failed,
    /// It was never attempted: a precondition the UI itself can see is missing. Distinct from
    /// [`Failed`](FlashTone::Failed) because nothing ran and nothing changed.
    Unavailable,
}

/// What one thing the shell did (or declined to do) turned out to be.
///
/// The shell reports **every** executed `Command` and every non-`Do` outcome through
/// [`UiState::report`], which is this crate's half of the "one outcome per `Command`, no silent
/// drops" invariant (ARCHITECTURE.md "Cross-cutting invariants"). An action that produces no
/// `ActionOutcome` is a bug in the shell, and the UI cannot cover for it — it will simply show
/// nothing, which is the honest consequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionOutcome {
    /// `core::plan` refused. Rendered from [`RefusalReason`](agentlemancer_core::plan::RefusalReason)'s
    /// own `Display`, which carries the remedy; the UI adds no wording of its own.
    Refused(Refusal),
    /// The `Command` ran and failed at a port.
    Failed {
        /// What was attempted, in the user's vocabulary ("Jump", "Resurrect", …).
        action: String,
        /// The port error's own message.
        detail: String,
    },
    /// The action was **never started**: something the UI itself needs before it can even build
    /// an `Intent` is missing — today only Summon with no Crypt selected, which means no chosen
    /// folder (CONTEXT.md "Summon": *a chosen folder*).
    ///
    /// Its own variant rather than a [`Failed`](ActionOutcome::Failed) with a friendly message,
    /// because `Failed` says a `Command` ran at a port and did not work. Nothing ran here, no
    /// port was touched, and nothing changed — reporting that as a failure would be a small lie
    /// about what agentlemancer just did, and the shell's "one outcome per `Command`" accounting
    /// would gain an outcome with no `Command` behind it.
    Unavailable {
        /// What the user asked for, in their vocabulary.
        action: String,
        /// What is missing, and — where there is one — what to do about it.
        reason: String,
    },
    /// The `Command` ran and succeeded.
    Done {
        /// What happened, in the user's vocabulary — in both of the forms a narrow footer may
        /// choose between ([`FooterMessage`]), so that the *news* in a success line ("it is now
        /// your Portal") is not what a truncation takes.
        summary: FooterMessage,
    },
}

/// Everything the UI itself remembers between keystrokes — and nothing more.
///
/// Fields are private: selection, overlay, and flash are only ever changed by
/// [`handle_key`](crate::input::handle_key) and by the shell's explicit
/// [`arm_confirmation`](UiState::arm_confirmation) / [`report`](UiState::report), so a renderer
/// cannot quietly move the selection while drawing.
///
/// **There is deliberately no scroll position here.** The viewport is *derived* from the
/// selection and the area at draw time
/// ([`first_visible_row`](crate::render::first_visible_row)), so it cannot go stale behind a
/// collapse, a re-derive, or a resize, and the selection is visible by construction rather than
/// by every mutation remembering to fix up an offset. The cost, stated rather than hidden: there
/// is no scroll offset the user can build up independently of the selection — moving the view
/// means moving the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiState {
    /// What is selected, by id. `None` before the first frame, or after the selected thing
    /// stopped existing.
    selection: Option<Selection>,
    /// The open overlay.
    overlay: Overlay,
    /// The last action's message.
    flash: Option<Flash>,
    /// How many flashes have ever been raised: the identity of the one up now, so an input can
    /// tell the flash it found from one it raised ([`Self::retire_seen_flash`]).
    flashes_raised: u64,
    /// Whether no worker snapshot has been accepted yet.
    waiting_for_first_snapshot: bool,
    /// The refusal shake in progress, if any.
    shake: Option<Shake>,
    /// The words of a refusal whose shake no painted frame displaced, waiting for the shell
    /// ([`Self::take_unpainted_words`]).
    unpainted_words: Option<Refusal>,
    /// Whether agentlemancer's own pane currently has the terminal's focus.
    focus: PaneFocus,
    /// Whether [`Self::set_focus`] has ever been called — i.e. whether [`Self::focus`]'s current
    /// value rests on an explicit report from the terminal, or is still the untouched default
    /// (`ADR-0014`, "Focus is reported, not inferred"; QA round 2, "make focus falsifiable").
    ///
    /// [`PaneFocus::Focused`] is ambiguous on its own — it is both "confirmed focused" and "no
    /// report has arrived yet" — and that ambiguity is exactly what made the QA finding this
    /// field answers hard to settle by reading a frame alone: a `Focused` first frame could be a
    /// true report or simply nothing having happened yet. This field disambiguates the two
    /// without changing what [`Self::focus`] means or costing [`PaneFocus`] a third variant —
    /// there are still exactly two things a pane's focus can *be*; this is a fact about
    /// *evidence*, not about the state itself.
    focus_reported: bool,
    /// The colours and glyphs in force, chosen once at startup from `config.toml`
    /// (`ADR-0014`). Not ephemeral like the four fields above, and deliberately here rather than
    /// on [`UiView`](crate::view::UiView): it is exactly what the UI remembers between
    /// keystrokes, and a view is rebuilt every frame.
    design: Design,
    /// The presentation every rendering reads and the words it speaks, chosen once at startup from
    /// `config.toml`'s `[theme] mode` (`ADR-0051`). [`ThemeMode::Plain`] — today's look and the
    /// plain words — is what [`UiState::new`] and [`UiState::with_design`] leave it at: the
    /// library's neutral state; the config's default of immersive is `config.rs`'s one rule.
    mode: ThemeMode,
    /// Each harness's configured class and avatar: what the immersive character sheet draws
    /// (`ADR-0052`); [`Decorations::shipped`] until the shell sets the config's.
    decorations: Decorations,
    /// Which order an open Finder puts its rows in (`ADR-0016`).
    ///
    /// **Here rather than inside [`Overlay::Finder`]**, and the trade-off is recorded rather than
    /// hidden: a variant field would have made "reset on every open" structural — a new Finder
    /// value would be a new sort, unarguable. It also would have meant editing twenty-six
    /// existing test pins to say so. The reset has exactly one call site either way
    /// (`input::open_finder_with_scope`, which both `f` and `F` funnel through), and this is
    /// where every other *preference of the surface* already lives: the selection, the shake, the
    /// focus report. Between two openings the value is stale and nothing reads it.
    finder_sort: FinderSort,
    /// What the user armed — a Session waiting for a destination (`ADR-0017`), or a worktree
    /// waiting for its third click (Arc 18).
    ///
    /// Here rather than inside [`Overlay::Finder`] for three reasons, in the order they decided
    /// it: every Finder keystroke *rebuilds* that variant, so arming stored there would have to be
    /// threaded through a dozen construction sites and would be lost the first time one was
    /// missed; **touch-to-target lands on a tick**, not a keystroke, so the shell must be able to
    /// read it without the overlay being handed to it; and the **Spells** initiative inherits
    /// arming and generalizes it past the Finder.
    ///
    /// Its lifetime is nonetheless exactly the Finder's, and that is made structural rather than
    /// remembered: [`UiState::open_overlay`] and [`UiState::close_overlay`] clear it for any
    /// overlay that is not a Finder, so an arming cannot outlive the surface that made it.
    armed: Option<Armed>,
    /// Every Card this UI **armed** since the shell last drained it, oldest first
    /// (`agentlemancer_core::reconcile::Reach::Arm`, Q7 seq 4).
    ///
    /// The arming itself is a fact of the moment and is replaced by the next one; this log is a
    /// different thing — the record that the gesture happened, which the shell hands to the next
    /// tick as one of the reaches it performed. Nothing here decides what it means: an arming
    /// points at a Card, and pointing is not looking (`Reach::is_attendance`).
    armings: Vec<agentlemancer_core::domain::CardId>,
    /// Running-or-completed Spell footer facts; captured output remains transcript-only.
    spell_footer: crate::spellbook::SpellFooter,
    /// The visible Spell catalog the Spellbook rows and the key map draw (ADR-0058); `None` until the
    /// first scan answered.
    spell_catalog: Option<agentlemancer_core::spell::catalog::SpellCatalog>,
    /// The Bar slot the first click armed (`ADR-0058`'s slice-4 amendment): memory only,
    /// separate from [`Self::armed`], never read by a Card's or worktree's Cast.
    spell_arming: Option<crate::spell_bar::SpellArming>,
    /// When each pane was last observed focused, as [`FocusSeq`] numbers (`ADR-0031`
    /// "Ranking"): the go-to picker preselects the place with the highest. In memory only, fed
    /// by the shell ([`Self::note_focus`]) and pruned to each accepted tick's panes
    /// ([`Self::retain_focus`]); it is not a state source.
    focus_seen: BTreeMap<PaneId, FocusSeq>,
    /// The size of the frame the shell draws into (and hit-tests against), as
    /// [`Self::set_frame_size`] last reported it — what the keyboard's "is the selected row on
    /// screen" gate and the info overlay's scroll bound lay out against, the way
    /// [`handle_mouse`](crate::input::handle_mouse) lays out against the size it is handed.
    /// `None` until a shell reports one: such a `UiState` (a harness that never draws) has no
    /// viewport to check against.
    frame_size: Option<(u16, u16)>,
    /// Whether the list draws Dead agents this session (`.`). Starts from `config.toml`'s
    /// `[list] dead`, set once by the shell ([`Self::set_dead_agents`]); never persisted — a
    /// view preference, not a fact about any Card.
    dead_agents: DeadAgents,
    /// Whether the list draws the Needs you and Working sections. `config.toml`'s
    /// `[list] sections`, set once by the shell at startup ([`Self::set_sections`]); no key
    /// changes it (`ADR-0037`, C1).
    sections: Sections,
    /// Whether the list animates (`ADR-0041`). `config.toml`'s `[list] animation`, set once by the
    /// shell at startup ([`Self::set_animation`]).
    animation: Animation,
    /// The wall clock the next frame is drawn at, set by the shell before each draw
    /// ([`Self::set_clock`]): the phase of the `NEEDS YOU` shimmer and of a row's entry sweep.
    /// `None` until a shell sets it, and a frame without a clock animates nothing — so a test
    /// that never sets one draws every frame identically.
    clock: Option<Timestamp>,
    /// The **unread** Cards (`ADR-0041`): every Card in Needs you that has not been read — clicked
    /// on either of its rows, or `enter`ed — since it entered. Each carries when it entered, or
    /// `None` for one already in Needs you at the first install (no entry to sweep). In memory
    /// only: a restart reads every Needs-you Card unread again.
    unread: BTreeMap<CardId, Option<Timestamp>>,
    /// The Cards the last install listed in Needs you, each with its state
    /// ([`Self::note_needs_you`]), against which the next one tells an entry. `None` before the
    /// first install.
    needs_you: Option<BTreeMap<CardId, CardState>>,
    /// Every Card this UI **read** since the shell last drained it, oldest first
    /// (`agentlemancer_core::reconcile::Reach::Read`). Like [`Self::armings`], the record that the
    /// gesture happened, handed to the next tick; the core decides what it clears (a `Done`).
    reads: Vec<CardId>,
    /// The read of a **Done** Card, held back while that Card stays selected
    /// ([`Self::read`]): the read that clears a Done also takes the Card out of Needs you, so
    /// delivered at once it would pull the row out from under the click that arms it and the one
    /// that Jumps. Released by [`Self::take_reads`] once the selection is on something else;
    /// dropped by [`Self::note_needs_you`] when the Card is no longer Done, so a later turn's
    /// Done is never cleared by a click on an earlier one.
    held_read: Option<CardId>,
    /// The list in sweep (`R`, `ADR-0045`), if it is.
    sweep: Option<SweepList>,
    /// The last sweep's outcome, every row (`ADR-0045`), shown under the notices.
    sweep_report: Option<SweepReport>,
    /// The last clean prune's per-registration result (`ADR-0056`), shown under the notices.
    prune_report: Option<PruneReportView>,
    /// The scroll of the confirmation or the notices overlay, whichever is open
    /// ([`Self::overlay_scroll`]); reset whenever an overlay opens or closes.
    overlay_scroll: u16,
    /// The cosmetic state of Arc 20 slice 6 (`ADR-0054`): effects, the mascot's bouts, tips, the
    /// title's letters and the settled frame's evidence. Memory only; see [`cosmetics`].
    cosmetics: cosmetics::Cosmetics,
}

/// The list in sweep (`R`, `ADR-0045`): one project's worktree rows with their boxes. Not an
/// overlay (L24): the list stays the list, and keys go to the sweep's handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepList {
    /// The project.
    pub crypt: CryptId,
    /// `R` found the project's header folded: its rows are drawn for the sweep only; the fold in
    /// the tracking is never touched.
    pub reveal: bool,
    /// Every worktree row `R` listed, with what the survey said and whether it is checked.
    pub rows: BTreeMap<ChamberId, SweepEntry>,
    /// Every Card the project held when `R` listed it: the selection on one of them is moved to the
    /// header when a revealed fold is restored.
    pub cards: BTreeSet<CardId>,
}

/// One listed row of a sweep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepEntry {
    /// `None` while its facts are being read.
    pub verdict: Option<SweepVerdict>,
    /// The box.
    pub checked: bool,
}

/// The last sweep's outcome, every row, clean or not (`ADR-0045`). Held for the life of the
/// cockpit; written nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepReport {
    /// The footer's full outcome sentence, already inert.
    pub summary: String,
    /// One entry per row, in run order.
    pub rows: Vec<SweepReportRow>,
}

/// The last clean prune's outcome (`ADR-0056`, Q8): the footer's sentence and every registration's
/// observed result, kept under the notices because a result with nothing wrong in it raises no
/// degradation. Held for the life of the cockpit; written nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReportView {
    /// The footer's outcome sentence, already inert.
    pub summary: String,
    /// One line per registration (and what git wrote), already inert.
    pub lines: Vec<String>,
}

/// One row of a [`SweepReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepReportRow {
    /// The worktree's name, already inert.
    pub name: String,
    /// Whether every step of the row's removal is as asked.
    pub clean: bool,
    /// What happened, line by line, git's own words verbatim and already inert.
    pub lines: Vec<String>,
}

/// Whether the list draws Dead agents: `.` flips it, `config.toml`'s `[list] dead` chooses where
/// each session starts (`ADR-0035`'s 2026-10-18 note).
///
/// While [`Self::Hidden`] every Dead quiet row and every Dead folded ancestor leaves the list and
/// the worktree rows' agent-glyph columns, and the list's header line says how many Dead agents
/// are hidden. The Finder is not a list view and is never filtered: Resurrect stays reachable
/// there. A Card the tick has no state for is not known to be Dead and is never hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum DeadAgents {
    /// Dead agents are listed — the default.
    #[default]
    Shown,
    /// Dead agents are left out of the list; the header line counts them.
    Hidden,
}

impl DeadAgents {
    /// Every spelling `[list] dead` accepts, in [`Self::key`]'s words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["shown", "hidden"]
    }

    /// The value's spelling in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Hidden => "hidden",
        }
    }

    /// The value `key` spells, or `None` for anything [`Self::accepted`] does not list (exact
    /// match: `"Hidden"` is not a spelling).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Shown, Self::Hidden]
            .into_iter()
            .find(|value| value.key() == key)
    }

    /// The other value — what `.` turns this one into.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Shown => Self::Hidden,
            Self::Hidden => Self::Shown,
        }
    }
}

/// Whether the list animates (`ADR-0041`): the `NEEDS YOU` header's shimmer while it is drawn,
/// the sweep across a row for [`ENTRY_SWEEP_MILLIS`] after its agent entered Needs you, and a
/// Busy agent's turning glyph (`ADR-0041`'s 2026-10-24 addendum). `config.toml`'s `[list]
/// animation` chooses it once at startup; no key changes it. Off, the header is drawn still in
/// `state.waiting`, a Busy glyph rests, and nothing wakes the loop for a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Animation {
    /// The shimmer, the entry sweep and the turning Busy glyph — the default.
    #[default]
    On,
    /// Nothing moves.
    Off,
}

impl Animation {
    /// Every spelling `[list] animation` accepts, in [`Self::key`]'s words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["on", "off"]
    }

    /// The value's spelling in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }

    /// The value `key` spells, or `None` for anything [`Self::accepted`] does not list (exact
    /// match: `"On"` is not a spelling).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::On, Self::Off]
            .into_iter()
            .find(|value| value.key() == key)
    }
}

/// How long a row sweeps after its agent entered Needs you (`ADR-0041`).
pub const ENTRY_SWEEP_MILLIS: i64 = 3_000;

/// How long one animation frame lasts: the shimmer's head and the sweep's move one cell per
/// frame, and the shell wakes the loop once per frame while anything animates (`ADR-0041`).
pub const FRAME_MILLIS: i64 = 100;

/// How many animation frames a turning Busy glyph shows each of its frames for
/// ([`GlyphTier::busy_frames`](crate::theme::GlyphTier::busy_frames)): 200 ms a step, so the
/// `unicode` half-disc turns once in 0.8 s and the `nerdfont` arc once in 1.2 s.
pub const BUSY_STEP_FRAMES: u64 = 2;

/// Whether the list draws the **Needs you** and **Working** sections — the copies of every
/// Waiting, Done and Busy agent on top of the tree (`ADR-0037` "Every agent under its worktree",
/// C1). `config.toml`'s `[list] sections` chooses it once at startup; no key changes it.
///
/// While [`Self::Hidden`] the list has no section header and so no divider, and every agent is
/// listed only by its agent row under its worktree. The header line and the project headers
/// still count who needs you: they count agents, never rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Sections {
    /// The sections are drawn on top of the tree — the default.
    #[default]
    Shown,
    /// No sections: every agent is listed under its worktree only.
    Hidden,
}

impl Sections {
    /// Every spelling `[list] sections` accepts, in [`Self::key`]'s words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["shown", "hidden"]
    }

    /// The value's spelling in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Hidden => "hidden",
        }
    }

    /// The value `key` spells, or `None` for anything [`Self::accepted`] does not list (exact
    /// match: `"Hidden"` is not a spelling).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Shown, Self::Hidden]
            .into_iter()
            .find(|value| value.key() == key)
    }
}

/// The list's two view choices, as one value [`crate::view::rows`] flattens with: whether it
/// draws Dead agents ([`DeadAgents`], `.`) and whether it draws the sections ([`Sections`]).
/// Neither is persisted; [`UiState::list_choices`] reads both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ListChoices {
    /// Whether Dead agents are listed.
    pub dead: DeadAgents,
    /// Whether the Needs you and Working sections are drawn.
    pub sections: Sections,
}

/// Whether agentlemancer's own pane has the terminal's focus (`ADR-0014`).
///
/// An enum rather than a `bool` because the default is a claim: **focused** is what a terminal
/// that never reports focus at all leaves the sidebar in, and "unfocused" is asserted only on an
/// explicit `FocusLost` from the terminal. A `bool` named `focused` would have made
/// `Default::default()` mean *unfocused*, which is a lie about a terminal that simply does not
/// implement the protocol — the whole sidebar would render permanently dimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub enum PaneFocus {
    /// The pane has focus — the default, and what silence means.
    #[default]
    Focused,
    /// The terminal reported that this pane lost focus.
    Unfocused,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}

impl UiState {
    /// A fresh view: nothing selected, nothing open, nothing said.
    ///
    /// The first [`handle_key`](crate::input::handle_key) with no selection selects the first
    /// row, so the sidebar is usable without the shell seeding anything.
    #[must_use]
    pub fn new() -> Self {
        Self::with_design(Design::default())
    }

    /// A fresh view drawn with `design` — what the shell builds once it has read `config.toml`.
    ///
    /// The design is fixed for the life of the value on purpose: there is no setter, so nothing
    /// can retheme the sidebar mid-session (see [`Design`]).
    #[must_use]
    pub fn with_design(design: Design) -> Self {
        Self {
            selection: None,
            overlay: Overlay::None,
            flash: None,
            flashes_raised: 0,
            waiting_for_first_snapshot: false,
            shake: None,
            unpainted_words: None,
            focus: PaneFocus::Focused,
            focus_reported: false,
            design,
            mode: ThemeMode::Plain,
            decorations: Decorations::shipped(),
            finder_sort: FinderSort::Match,
            armed: None,
            armings: Vec::new(),
            spell_footer: crate::spellbook::SpellFooter::None,
            spell_catalog: None,
            spell_arming: None,
            focus_seen: BTreeMap::new(),
            frame_size: None,
            dead_agents: DeadAgents::Shown,
            sections: Sections::Shown,
            animation: Animation::On,
            clock: None,
            unread: BTreeMap::new(),
            needs_you: None,
            reads: Vec::new(),
            held_read: None,
            sweep: None,
            sweep_report: None,
            prune_report: None,
            overlay_scroll: 0,
            cosmetics: cosmetics::Cosmetics::default(),
        }
    }

    /// Whether the list animates ([`Animation`]).
    #[must_use]
    pub const fn animation(&self) -> Animation {
        self.animation
    }

    /// Sets whether the list animates. The shell calls it once at startup with `config.toml`'s
    /// `[list] animation`; no key calls it (`ADR-0041`).
    pub const fn set_animation(&mut self, animation: Animation) {
        self.animation = animation;
    }

    /// Sets the wall clock the next frame is drawn at (`ADR-0041`). The shell calls it before
    /// each draw; the renderer reads it only through [`Self::shimmer_frame`] and
    /// [`Self::sweep_frame`], so drawing stays a function of this state.
    pub const fn set_clock(&mut self, now: Timestamp) {
        self.clock = Some(now);
    }

    /// Records which Cards `derived` lists in Needs you — every Waiting and Done Card — at
    /// `now`, the install's wall clock (`ADR-0041`). A Card that was not there at the last
    /// install **entered**: it is unread, and sweeps from `now`. Every Card in Needs you at the
    /// first install is unread with no sweep (nothing was seen entering). A Card that left is
    /// forgotten, so it is unread again the next time it enters. A held read
    /// ([`Self::read`]) whose Card is no longer Done is dropped: what it read is gone.
    pub fn note_needs_you(&mut self, derived: &Derived, now: Timestamp) {
        let current: BTreeMap<CardId, CardState> = derived
            .cards
            .iter()
            .filter(|card| matches!(card.state, CardState::Waiting | CardState::Done))
            .map(|card| (card.id.clone(), card.state))
            .collect();
        let first = self.needs_you.is_none();
        for card in current.keys() {
            let entered = self
                .needs_you
                .as_ref()
                .is_none_or(|before| !before.contains_key(card));
            if entered {
                // The sweep is motion: a closed surface (unfocused, covered, animation off) records
                // the Card as unread and bold with nothing to sweep now or later (Rule C).
                let sweeps = !first && self.motion_open();
                self.unread.insert(card.clone(), sweeps.then_some(now));
            }
        }
        self.unread.retain(|card, _| current.contains_key(card));
        if self
            .held_read
            .as_ref()
            .is_some_and(|card| current.get(card) != Some(&CardState::Done))
        {
            self.held_read = None;
        }
        self.needs_you = Some(current);
        self.note_states(derived, now);
    }

    /// Reads `card` (`ADR-0041`): a click on one of its rows or `enter` on it. It is no longer
    /// unread at once, and the read is logged for the shell ([`Self::take_reads`]) whatever it
    /// was — the core decides what a read clears. A read of a Card the last install listed
    /// **Done** is held while the Card stays selected (ADR-0041's 2026-10-23 addendum): the click
    /// that selects it must not move it out of Needs you before the click that arms it and the
    /// one that Jumps. A Jump clears that Done by itself.
    pub fn read(&mut self, card: &CardId) {
        self.unread.remove(card);
        let done = self
            .needs_you
            .as_ref()
            .is_some_and(|needs_you| needs_you.get(card) == Some(&CardState::Done));
        if !done {
            self.reads.push(card.clone());
            return;
        }
        if let Some(earlier) = self.held_read.replace(card.clone())
            && earlier != *card
        {
            self.reads.push(earlier);
        }
    }

    /// Takes every read since the last call, leaving none but a held one whose Card is still
    /// the selection ([`Self::read`]): the shell turns each into one
    /// [`agentlemancer_core::reconcile::Reached`] by [`agentlemancer_core::reconcile::Reach::Read`].
    pub fn take_reads(&mut self) -> Vec<CardId> {
        let selected = self.selection.as_ref().and_then(Selection::card);
        if self
            .held_read
            .as_ref()
            .is_some_and(|held| selected != Some(held))
            && let Some(held) = self.held_read.take()
        {
            self.reads.push(held);
        }
        std::mem::take(&mut self.reads)
    }

    /// Whether `card` is in Needs you and not read since it entered — drawn bold (`ADR-0041`).
    #[must_use]
    pub fn is_unread(&self, card: &CardId) -> bool {
        self.unread.contains_key(card)
    }

    /// The `NEEDS YOU` shimmer's frame: the clock in [`FRAME_MILLIS`] steps, or `None` when the
    /// list does not animate or no clock is set.
    #[must_use]
    pub fn shimmer_frame(&self) -> Option<u64> {
        match (self.animation, self.clock) {
            (Animation::On, Some(now)) => u64::try_from(now.as_millis() / FRAME_MILLIS).ok(),
            (Animation::On | Animation::Off, _) => None,
        }
    }

    /// The step a turning Busy glyph is at ([`Glyphs::state_at`](crate::theme::Glyphs::state_at)):
    /// the animation frame in [`BUSY_STEP_FRAMES`] steps, or `None` — the still glyph — when the
    /// list does not animate or no clock is set.
    #[must_use]
    pub fn busy_step(&self) -> Option<u64> {
        self.shimmer_frame().map(|frame| frame / BUSY_STEP_FRAMES)
    }

    /// How many frames `card`'s entry sweep has run, or `None` once [`ENTRY_SWEEP_MILLIS`] have
    /// passed since it entered Needs you, when it entered before the first install, when it was
    /// read, or when the list does not animate.
    #[must_use]
    pub fn sweep_frame(&self, card: &CardId) -> Option<u64> {
        let (Animation::On, Some(now), Some(Some(entered))) =
            (self.animation, self.clock, self.unread.get(card))
        else {
            return None;
        };
        let elapsed = now.as_millis().checked_sub(entered.as_millis())?;
        if elapsed >= ENTRY_SWEEP_MILLIS {
            return None;
        }
        u64::try_from(elapsed / FRAME_MILLIS).ok()
    }

    /// Whether the next frame differs from this one by time alone, so the shell must wake the
    /// loop for it (`ADR-0041`): the list animates, no overlay covers it, and `rows` draw a
    /// `NEEDS YOU` header, a row still sweeping, or a Busy agent whose glyph turns
    /// ([`Glyphs::spins`](crate::theme::Glyphs::spins)) — its state read from `derived`.
    #[must_use]
    pub fn animating(&self, rows: &[Row], derived: &Derived) -> bool {
        // Rule V (ADR-0054): the frame clock is held only while a drawn cell visibly changes
        // by time alone — the list animates, the pane has focus, no overlay covers it.
        if !self.motion_open() {
            return false;
        }
        let colour = !self.monochrome();
        let header = colour
            && self.header_evidence().unwrap_or(true)
            && rows.iter().any(|row| {
                matches!(
                    row,
                    Row::SectionHeader {
                        section: Section::NeedsYou,
                        ..
                    }
                )
            });
        let drawn = |card: &CardId| self.drawn_evidence(card).unwrap_or(true);
        let turning = self.design().glyphs().spins()
            && rows.iter().filter_map(Row::card).any(|card| {
                drawn(card)
                    && derived
                        .cards
                        .iter()
                        .any(|found| found.id == *card && found.state == CardState::Busy)
            });
        header
            || turning
            || (colour
                && self
                    .unread
                    .keys()
                    .any(|card| drawn(card) && self.sweep_frame(card).is_some()))
            || self.cosmetics_animate(rows)
    }

    /// Records the size of the frame the shell draws into — the width it hands
    /// [`draw_in`](crate::render::draw_in) and [`handle_mouse`](crate::input::handle_mouse),
    /// and the terminal's height. The shell reports it before replaying input and on every
    /// redraw, so a key is judged against the viewport the user is looking at: after the pane
    /// shrinks, a selected Card the list can no longer draw whole accepts no action
    /// (`crate::render::rows_on_screen`).
    pub fn set_frame_size(&mut self, width: u16, height: u16) {
        self.frame_size = Some((width, height));
    }

    /// Closes the overlay without the arming rules: what a probe clone does so its key is asked of
    /// the list beneath.
    pub(crate) fn forget_overlay(&mut self) {
        self.overlay = Overlay::None;
    }

    /// Forgets the recorded frame size: what a probe clone does before it asks a key what it would
    /// do, so the answer is judged against no viewport and lays no frame out.
    pub(crate) const fn forget_frame_size(&mut self) {
        self.frame_size = None;
    }

    /// The frame size [`Self::set_frame_size`] last recorded, `(width, height)`, or `None` when
    /// no shell has reported one.
    #[must_use]
    pub const fn frame_size(&self) -> Option<(u16, u16)> {
        self.frame_size
    }

    /// Records that `pane` was observed focused, numbered `seq` by the shell's one counter
    /// (`ADR-0031` "Ranking"). A pane keeps the highest number it was given, so a
    /// late call with an older number never demotes a newer observation.
    pub fn note_focus(&mut self, pane: PaneId, seq: FocusSeq) {
        let entry = self.focus_seen.entry(pane).or_insert(seq);
        *entry = (*entry).max(seq);
    }

    /// The number `pane`'s latest focus observation took, or `None` when neither source has
    /// observed it focused since it was last in a tick's pane list.
    #[must_use]
    pub fn focus_seq(&self, pane: PaneId) -> Option<FocusSeq> {
        self.focus_seen.get(&pane).copied()
    }

    /// Forgets every pane this tick's pane list does not hold, so a closed pane's number cannot
    /// outlive it.
    pub fn retain_focus(&mut self, panes: &[PaneObservation]) {
        self.focus_seen
            .retain(|pane, _| panes.iter().any(|observed| observed.pane == *pane));
    }

    /// The colours and glyphs this frame draws with.
    #[must_use]
    pub const fn design(&self) -> &Design {
        &self.design
    }

    /// The vocabulary every rendering reads: the mode's ([`ThemeMode::words`]).
    #[must_use]
    pub const fn words(&self) -> Words {
        self.mode.words()
    }

    /// The presentation in force (`[theme] mode`, `ADR-0051`).
    #[must_use]
    pub const fn mode(&self) -> ThemeMode {
        self.mode
    }

    /// Whether the immersive presentation is in force.
    #[must_use]
    pub const fn immersive(&self) -> bool {
        matches!(self.mode, ThemeMode::Immersive)
    }

    /// Whether the list must draw the startup diagnostic instead of an empty-world claim.
    #[must_use]
    pub const fn waiting_for_first_snapshot(&self) -> bool {
        self.waiting_for_first_snapshot
    }

    /// Marks the interval before the worker's first accepted snapshot.
    pub const fn await_first_snapshot(&mut self) {
        self.waiting_for_first_snapshot = true;
    }

    /// Marks the first complete worker snapshot accepted.
    pub const fn accept_first_snapshot(&mut self) {
        self.waiting_for_first_snapshot = false;
        self.end_title();
    }

    /// Which order an open Finder puts its rows in.
    ///
    /// Meaningless while no Finder is open, and reset to [`FinderSort::Match`] by every gesture
    /// that opens one — a sticky sort is invisible state, and a picker that silently remembers an
    /// order from ten minutes ago is a picker that surprises.
    #[must_use]
    pub const fn finder_sort(&self) -> FinderSort {
        self.finder_sort
    }

    /// Sets the Finder's order — `ctrl-s`, and the click on the title row's own indicator.
    pub const fn set_finder_sort(&mut self, sort: FinderSort) {
        self.finder_sort = sort;
    }

    /// Resets the Finder's order to [`FinderSort::Match`].
    ///
    /// The one call site is the one place either Finder key builds the overlay, which is what
    /// makes "reset on open" true for the key path and the mouse path at once.
    pub const fn reset_finder_sort(&mut self) {
        self.finder_sort = FinderSort::Match;
    }

    /// Sets the presentation and, with it, the words every rendering reads. Called once, by
    /// `run::Shell::open`, from `config.toml`'s `[theme] mode`; there is no other setter, so a
    /// mode change is a restart (`ADR-0051`, `ADR-0015`).
    pub const fn set_mode(&mut self, mode: ThemeMode) {
        self.mode = mode;
    }

    /// Sets each harness's class and avatar, as `config.toml`'s `[theme.harnesses.*]` chose them
    /// (`ADR-0052`). Called once, by `run::Shell::open`, beside [`Self::set_mode`].
    pub fn set_decorations(&mut self, decorations: Decorations) {
        self.decorations = decorations;
    }

    /// Each harness's class and avatar: what the immersive character sheet draws (`ADR-0052`).
    #[must_use]
    pub const fn decorations(&self) -> &Decorations {
        &self.decorations
    }

    /// Current safe Spell footer projection, containing no captured output.
    #[must_use]
    pub const fn spell_footer(&self) -> &crate::spellbook::SpellFooter {
        &self.spell_footer
    }

    /// Replaces the Spell footer projection after spawn, poll, or terminal completion. A run that
    /// starts — the footer going from no run to a running state — clears the Spell arming (ADR-0058).
    pub fn set_spell_footer(&mut self, footer: crate::spellbook::SpellFooter) {
        let running = |footer: &crate::spellbook::SpellFooter| {
            !matches!(
                footer,
                crate::spellbook::SpellFooter::None
                    | crate::spellbook::SpellFooter::Settled { .. }
                    | crate::spellbook::SpellFooter::Completed { .. }
            )
        };
        if running(&footer) && !running(&self.spell_footer) {
            self.spell_arming = None;
        }
        self.spell_footer = footer;
    }

    /// The Bar slot a first click armed, if any: the slot as drawn, the revisions of its files included.
    #[must_use]
    pub const fn spell_arming(&self) -> Option<&crate::spell_bar::SpellArming> {
        self.spell_arming.as_ref()
    }

    /// Ends the Spell arming (any of its six disarming gestures). A Card's `armed` is untouched.
    pub fn disarm_spell(&mut self) {
        self.spell_arming = None;
    }

    /// Arms `slot` (ADR-0058): one drawn state per slot, so a live or pending fade is cleared first.
    pub(crate) fn arm_spell(&mut self, slot: crate::spell_bar::BarSlot) {
        self.clear_bar_fade();
        self.spell_arming = Some(crate::spell_bar::SpellArming { slot });
    }

    /// Whether the Spell bar could be drawn: immersive, past the first snapshot, no overlay, the frame at
    /// least [`crate::spell_bar::BAR_MIN_WIDTH`] wide — the bar's conditions minus the catalog and the
    /// height (ADR-0058).
    #[must_use]
    pub fn spell_bar_wanted(&self) -> bool {
        self.immersive()
            && !self.waiting_for_first_snapshot
            && matches!(self.overlay, Overlay::None)
            && self
                .frame_size
                .is_some_and(|(width, _)| width >= crate::spell_bar::BAR_MIN_WIDTH)
    }

    /// Which surface wants the catalog observed: `Full` while the Spellbook or `?` is open, else `Bar`
    /// when [`Self::spell_bar_wanted`], else `None` (ADR-0058).
    #[must_use]
    pub fn catalog_demand(&self) -> agentlemancer_core::spell::catalog::CatalogDemand {
        use agentlemancer_core::spell::catalog::CatalogDemand;
        if matches!(self.overlay, Overlay::Spellbook(_) | Overlay::Help) {
            CatalogDemand::Full
        } else if self.spell_bar_wanted() {
            CatalogDemand::Bar
        } else {
            CatalogDemand::None
        }
    }

    /// The Bar slots of the installed catalog; `None` before the first scan answered.
    #[must_use]
    pub fn installed_bar_slots(&self) -> Option<Vec<crate::spell_bar::BarSlot>> {
        self.spell_catalog.as_ref().map(crate::spell_bar::bar_slots)
    }

    /// Reports a typed no-child or lifecycle refusal through the ordinary footer precedence.
    ///
    /// The shell uses this for Spellbook row refusals, one-at-a-time refusal, and the bare-sidebar
    /// `q` refusal. It does not alter [`Self::spell_footer`]: the persistent running/completed
    /// projection and the transient remedy are independent facts and must be visible together.
    pub fn report_spell_refusal(&mut self, refusal: agentlemancer_core::spell::SpellRefusal) {
        let full = refusal.full_in(self.words());
        let compact = refusal.compact_in(self.words());
        drop(refusal);
        self.raise_flash(Flash {
            text: FooterMessage::tiered(full, compact),
            tone: FlashTone::Refused,
        });
    }

    /// Flashes `phrase`: an answer the UI gives itself, with nothing asked of `plan` and nothing
    /// started — `space` on a row with no fold says [`Phrase::NothingToFold`] (Arc 18, R6)
    /// rather than doing nothing silently. [`FlashTone::Unavailable`]: nothing ran.
    ///
    /// [`Phrase::NothingToFold`]: agentlemancer_core::lexicon::Phrase::NothingToFold
    pub fn flash_phrase(&mut self, phrase: agentlemancer_core::lexicon::Phrase) {
        self.raise_flash(Flash {
            text: FooterMessage::same(phrase.display(self.words()).to_owned()),
            tone: FlashTone::Unavailable,
        });
    }

    /// Flashes a cast's fixed `words` (`ADR-0057` R1–R11): an answer the cast gives, already worded
    /// in the configured vocabulary, [`FlashTone::Refused`].
    pub fn flash_cast_words(&mut self, words: &str) {
        self.raise_flash(Flash {
            text: FooterMessage::same(words.to_owned()),
            tone: FlashTone::Refused,
        });
    }

    /// Flashes a cast's refusal in both footer forms (R12's compact form is shorter than its full
    /// one; every other refusal passes the same words twice), [`FlashTone::Refused`].
    pub fn flash_cast_tiered(&mut self, full: &str, compact: &str) {
        self.raise_flash(Flash {
            text: FooterMessage::tiered(full.to_owned(), compact.to_owned()),
            tone: FlashTone::Refused,
        });
    }

    /// Flashes N4 or N5: a digit that casts nothing says so, at once and with no scan.
    pub fn flash_digit(&mut self, feedback: &crate::spellbook::DigitFeedback) {
        let words = feedback.words(self.words());
        self.flash_cast_words(&words);
    }

    /// Flashes a refusal about a digit or the input path (N6, R12, N7) in both footer forms.
    pub fn flash_key_refusal(&mut self, refusal: &agentlemancer_core::spell::catalog::KeyRefusal) {
        let (full, compact) = (
            refusal.full_in(self.words()),
            refusal.compact_in(self.words()),
        );
        self.raise_flash(Flash {
            text: FooterMessage::tiered(full, compact),
            tone: FlashTone::Refused,
        });
    }

    /// The visible Spell catalog, when a scan has answered.
    #[must_use]
    pub const fn spell_catalog(&self) -> Option<&agentlemancer_core::spell::catalog::SpellCatalog> {
        self.spell_catalog.as_ref()
    }

    /// Installs `catalog` as the visible one if it is newer than the installed one, rebuilding an open
    /// Spellbook's rows (selection kept by identity, in every mode). Returns whether it was installed.
    pub fn set_spell_catalog(
        &mut self,
        catalog: agentlemancer_core::spell::catalog::SpellCatalog,
    ) -> bool {
        if self
            .spell_catalog
            .as_ref()
            .is_some_and(|installed| installed.generation >= catalog.generation)
        {
            return false;
        }
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.refresh(&catalog);
        }
        // A slot a new catalog no longer makes — changed in any field, its files' revisions included — ends
        // its arming and its fade (ADR-0058); a catalog whose only change is its generation changes nothing.
        let slots = crate::spell_bar::bar_slots(&catalog);
        if self
            .spell_arming
            .as_ref()
            .is_some_and(|arming| !slots.contains(&arming.slot))
        {
            self.spell_arming = None;
        }
        self.drop_bar_fade_unless(&slots);
        self.spell_catalog = Some(catalog);
        true
    }

    /// The open Spellbook is waiting on repository ask `ask` (`None`: it is not).
    pub fn set_spellbook_repo_pending(&mut self, ask: Option<u64>) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.repo_pending = ask;
        }
    }

    /// Records the repository fact of `card`'s folder in the open Spellbook's frozen context, whatever
    /// ask it came from (a thread that could not even start is `Unknown`).
    pub fn set_spellbook_repo_root(
        &mut self,
        card: &agentlemancer_core::domain::CardId,
        root: agentlemancer_core::plan::RepoRoot,
    ) {
        if let Overlay::Spellbook(state) = &mut self.overlay
            && let Some(selected) = &mut state.context.selected
            && &selected.card == card
        {
            selected.repo_root = Some(root);
            state.repo_pending = None;
        }
    }

    /// Applies a repository ask's answer iff the open Spellbook is the one that asked and the same Card
    /// is still its context; any other answer (closed, reopened, another Card) is dropped.
    pub fn apply_spellbook_repo_answer(
        &mut self,
        ask: u64,
        card: &agentlemancer_core::domain::CardId,
        root: agentlemancer_core::plan::RepoRoot,
    ) {
        if let Overlay::Spellbook(state) = &self.overlay
            && state.repo_pending == Some(ask)
        {
            self.set_spellbook_repo_root(card, root);
        }
    }

    /// Flashes fixed `words` — the same in both vocabularies, so no table entry translates them
    /// (`P`'s refusals, `ADR-0056`): an answer the UI gives itself, [`FlashTone::Unavailable`].
    pub fn flash_words(&mut self, words: &str) {
        self.raise_flash(Flash {
            text: FooterMessage::same(words.to_owned()),
            tone: FlashTone::Unavailable,
        });
    }

    /// Whether agentlemancer's own pane has the terminal's focus.
    ///
    /// Read by the renderer to pick between `surface.selection` and `surface.selection_idle`, and
    /// by nothing else: focus changes what a frame *looks* like and never what a key does.
    #[must_use]
    pub const fn focus(&self) -> PaneFocus {
        self.focus
    }

    /// Whether [`Self::focus`]'s current value came from an explicit terminal report, or is
    /// still the untouched [`PaneFocus::default`] — `gentle doctor`'s `focus:` row prints exactly
    /// this pair (`ADR-0014`, QA round 2).
    #[must_use]
    pub const fn focus_reported(&self) -> bool {
        self.focus_reported
    }

    /// Records a focus change the terminal reported (`TerminalEvent::Focus`).
    ///
    /// Idempotent on [`Self::focus`] itself, and the only way that field ever moves: agentlemancer
    /// never infers focus from a keystroke, because a terminal that delivers keys to an
    /// unfocused pane is a terminal whose report is the more trustworthy of the two.
    /// [`Self::focus_reported`] latches permanently `true` on the first call and stays there —
    /// once a report has arrived, "no report yet" can never become true again for the life of
    /// this value.
    pub const fn set_focus(&mut self, focus: PaneFocus) {
        self.focus = focus;
        self.focus_reported = true;
    }

    /// What is selected, as last chosen.
    ///
    /// May name a Card or Crypt that this frame's [`UiView`](crate::view::UiView) no longer has:
    /// the UI does not chase the world. The renderer highlights it only if it is on screen, and
    /// the next navigation key re-anchors to the first row — a visibly lost selection, never a
    /// selection that silently slid onto a neighbour. The one move it makes on its own is
    /// [`Self::follow_selection`]'s: an agent whose row changed with its state stays selected.
    #[must_use]
    pub fn selection(&self) -> Option<&Selection> {
        self.selection.as_ref()
    }

    /// Selects a row by id. For the shell's initial focus and for tests; navigation uses the
    /// key handler.
    pub fn select(&mut self, selection: Selection) {
        self.selection = Some(selection);
    }

    /// The pane's first selection (`ADR-0035` Y11, `ADR-0037` "No L", C3): when **this** frame
    /// draws the detail pane — the width [`Self::set_frame_size`] has just recorded, through the
    /// same [`pane_width`](crate::render::pane_width) [`Layout::of`](crate::render::Layout::of)
    /// reveals the pane by, never the previous frame's layout (which has none at startup or on
    /// the first resize past 104 columns) — and nothing is selected, selects **the top Needs you
    /// agent, else the first worktree row** of `rows` — never a project header, a Working agent,
    /// an agent under its worktree or a folded ancestor — so the pane opens describing something.
    /// With neither among `rows`, and at any width that draws no pane, nothing changes: those
    /// start with nothing selected until the first key. The shell calls it before each draw, after
    /// recording that draw's size, with that frame's rows; a selection the user made is never
    /// replaced.
    pub fn select_initial(&mut self, rows: &[Row]) {
        let draws_pane = self
            .frame_size
            .is_some_and(|(width, _)| crate::render::pane_width(width).is_some());
        if !draws_pane || self.selection.is_some() {
            return;
        }
        let needs_you = rows.iter().find(|row| {
            matches!(
                row,
                Row::AttentionCard {
                    section: Section::NeedsYou,
                    ..
                }
            )
        });
        let first_worktree = || {
            rows.iter()
                .find(|row| matches!(row, Row::ChamberRow { .. }))
        };
        self.selection = needs_you.or_else(first_worktree).and_then(Row::selection);
    }

    /// Moves a selection the rows of a newly installed `derived` no longer hold (`ADR-0037`
    /// "Every agent under its worktree", Arc 18). An agent has two rows while it needs
    /// you or works — its attention row ([`Selection::Attention`]) and its agent row under its
    /// worktree ([`Selection::Card`]) — and either can go while the other stays:
    ///
    /// 1. An attention row moves to the same agent's row in the other section (a Waiting agent
    ///    turned Busy), else to its agent row (it turned Idle), else up the tree (rule 3).
    /// 2. An agent row (a collapse hid it, or `.` and a death) goes up the tree (rule 3).
    /// 3. Up the tree: the agent's worktree row, else its project's header, else its attention
    ///    row — whichever `rows` hold first — else nothing changes (a lost selection, which the
    ///    next key re-anchors).
    /// 4. A worktree row moves to its project's header.
    ///
    /// The parents come from `derived` — the worktree a Card sits under ([`chamber_of_card`]),
    /// the project holding a worktree or an unplaced Card (`derived.crypts`) — never from which
    /// row happened to be drawn next to it. A selection `rows` still hold, a project header, and
    /// a row whose parent `rows` do not hold either stay as they are.
    ///
    /// The shell calls it whenever a new `Derived` is installed, before anything lays out a
    /// frame, plans a lane or handles input against it, with that state's rows.
    pub fn follow_selection(&mut self, rows: &[Row], derived: &Derived) {
        let Some(selection) = &self.selection else {
            return;
        };
        let held = |candidate: &Selection| rows.iter().any(|row| row.is_selected_by(candidate));
        if held(selection) {
            return;
        }
        let moved = match selection {
            Selection::Attention(card, section) => Section::ALL
                .into_iter()
                .filter(|other| other != section)
                .map(|other| Selection::Attention(card.clone(), other))
                .chain([Selection::Card(card.clone())])
                .find(|candidate| held(candidate))
                .or_else(|| up_the_tree(rows, derived, card)),
            Selection::Card(card) => up_the_tree(rows, derived, card),
            Selection::Chamber(chamber) => find_chamber(derived, chamber)
                .map(|(crypt, _)| Selection::Crypt(crypt.id.clone()))
                .filter(|candidate| held(candidate)),
            Selection::Crypt(_) => None,
        };
        if let Some(moved) = moved {
            self.selection = Some(moved);
        }
    }

    /// Moves a selection whose row `after` no longer holds to the row `j` would have selected
    /// from it in `before`: the first selectable row below it that `after` still holds, else the
    /// nearest such row above it. A selection `after` still holds, or one `before` did not hold
    /// either (a selection already lost, which the next navigation key re-anchors), stays as it
    /// is. `.` calls it with the list's rows before and after it hides the Dead agents, so the
    /// selection never rests on a row nobody can see.
    pub fn step_off_vanished(&mut self, before: &[Row], after: &[Row]) {
        let Some(selection) = &self.selection else {
            return;
        };
        if after.iter().any(|row| row.is_selected_by(selection)) {
            return;
        }
        let Some(at) = before.iter().position(|row| row.is_selected_by(selection)) else {
            return;
        };
        let survivor = |row: &Row| {
            row.selection()
                .filter(|candidate| after.iter().any(|kept| kept.is_selected_by(candidate)))
        };
        let below = before.get(at + 1..).unwrap_or_default();
        let above = before.get(..at).unwrap_or_default();
        if let Some(next) = below
            .iter()
            .find_map(survivor)
            .or_else(|| above.iter().rev().find_map(survivor))
        {
            self.selection = Some(next);
        }
    }

    /// Moves a selection on a row of a Card `gone` answers for to the row `j` would select from
    /// it among the rows of the other Cards — the next selectable row below, else the nearest
    /// above ([`Self::step_off_vanished`]). The shell calls it with the list's rows when a Bury
    /// lands, `gone` naming every Buried Card, so the next Bury is one key away (the operator's
    /// ask, 2026-10-24): a Buried Card's rows leave only at the next install, and
    /// [`Self::follow_selection`] could only lose a selection whose Card the new state no longer
    /// holds — nor may the step land on a Card buried a moment earlier in the same tick. A
    /// selection on a row of a Card `gone` does not answer for stays.
    pub fn step_off_gone(&mut self, rows: &[Row], gone: impl Fn(&CardId) -> bool) {
        let after: Vec<Row> = rows
            .iter()
            .filter(|row| !row.card().is_some_and(&gone))
            .cloned()
            .collect();
        self.step_off_vanished(rows, &after);
    }

    /// Whether the list draws Dead agents ([`DeadAgents`]).
    #[must_use]
    pub const fn dead_agents(&self) -> DeadAgents {
        self.dead_agents
    }

    /// Sets whether the list draws Dead agents. The shell calls it once at startup with
    /// `config.toml`'s `[list] dead`; `.` goes through [`crate::input::handle_key`], which also
    /// moves a selection the change hides ([`Self::step_off_vanished`]).
    pub const fn set_dead_agents(&mut self, dead: DeadAgents) {
        self.dead_agents = dead;
    }

    /// Whether the list draws the Needs you and Working sections ([`Sections`]).
    #[must_use]
    pub const fn sections(&self) -> Sections {
        self.sections
    }

    /// Sets whether the list draws the sections. The shell calls it once at startup with
    /// `config.toml`'s `[list] sections`; no key calls it (`ADR-0037`, C1).
    pub const fn set_sections(&mut self, sections: Sections) {
        self.sections = sections;
    }

    /// The list in sweep, when `R` put it there.
    #[must_use]
    pub const fn sweep(&self) -> Option<&SweepList> {
        self.sweep.as_ref()
    }

    /// The project drawn open for a sweep whatever the tracking's fold says: the swept project
    /// while its header was folded when `R` was pressed (`ADR-0045`).
    #[must_use]
    pub fn open_crypt(&self) -> Option<&CryptId> {
        self.sweep
            .as_ref()
            .filter(|sweep| sweep.reveal)
            .map(|sweep| &sweep.crypt)
    }

    /// Every row of the list this frame, as [`crate::view::rows`] flattens them with this UI's
    /// choices and the sweep's reveal: the one list the layout, the drawing, `navigate` and the
    /// hit test all read, so what is drawn and what `j` reaches cannot disagree.
    #[must_use]
    pub fn list_rows(&self, view: &crate::view::UiView<'_>) -> Vec<Row> {
        crate::view::rows_open(view, self.list_choices(), self.open_crypt())
    }

    /// Puts the list in sweep for `crypt` (`R`): every row of `chambers` listed, its facts being
    /// read and its box unchecked. Disarms anything armed and dismisses the flash.
    pub(crate) fn enter_sweep(
        &mut self,
        crypt: CryptId,
        chambers: Vec<ChamberId>,
        cards: BTreeSet<CardId>,
        reveal: bool,
    ) {
        self.armed = None;
        self.clear_flashes();
        self.sweep = Some(SweepList {
            crypt,
            reveal,
            rows: chambers
                .into_iter()
                .map(|chamber| {
                    (
                        chamber,
                        SweepEntry {
                            verdict: None,
                            checked: false,
                        },
                    )
                })
                .collect(),
            cards,
        });
    }

    /// The shell's seam: stores what the survey decided for `chamber`. `false`, and nothing
    /// changed, unless the list is in sweep for `crypt` and `chamber` is listed. The box starts
    /// checked only on proof (L8).
    pub fn settle_sweep_row(
        &mut self,
        crypt: &CryptId,
        chamber: &ChamberId,
        verdict: SweepVerdict,
    ) -> bool {
        let Some(sweep) = self.sweep.as_mut().filter(|sweep| &sweep.crypt == crypt) else {
            return false;
        };
        let Some(entry) = sweep.rows.get_mut(chamber) else {
            return false;
        };
        entry.checked =
            matches!(&verdict, SweepVerdict::Candidate(candidate) if candidate.proven());
        entry.verdict = Some(verdict);
        true
    }

    /// Leaves sweep: nothing was written. When the list had revealed a folded project, a selection
    /// on one of its rows (a worktree or an agent) moves to the project's header, as a fold moves
    /// it (`ADR-0037`).
    pub fn leave_sweep(&mut self) {
        let Some(sweep) = self.sweep.take() else {
            return;
        };
        if !sweep.reveal {
            return;
        }
        let hidden = match &self.selection {
            Some(Selection::Chamber(chamber)) => sweep.rows.contains_key(chamber),
            Some(Selection::Card(card) | Selection::Attention(card, _)) => {
                sweep.cards.contains(card)
            }
            Some(Selection::Crypt(_)) | None => false,
        };
        // A section copy of an agent stays on screen, so it keeps the selection.
        let hidden = hidden && !matches!(self.selection, Some(Selection::Attention(..)));
        if hidden {
            self.selection = Some(Selection::Crypt(sweep.crypt));
        }
    }

    /// Flips the box of a listed row.
    pub(crate) fn toggle_sweep(&mut self, chamber: &ChamberId) {
        if let Some(entry) = self
            .sweep
            .as_mut()
            .and_then(|sweep| sweep.rows.get_mut(chamber))
        {
            entry.checked = !entry.checked;
        }
    }

    /// The last sweep's outcome, every row.
    #[must_use]
    pub const fn sweep_report(&self) -> Option<&SweepReport> {
        self.sweep_report.as_ref()
    }

    /// The shell's seam: keeps `report` as the last sweep's outcome, replacing the previous one.
    pub fn settle_sweep_report(&mut self, report: SweepReport) {
        self.sweep_report = Some(report);
    }

    /// The last clean prune's per-registration result.
    #[must_use]
    pub const fn prune_report(&self) -> Option<&PruneReportView> {
        self.prune_report.as_ref()
    }

    /// The shell's seam: keeps `report` as the last prune's result, or — `None`, after a prune
    /// that raised its own notice — forgets the previous one.
    pub fn settle_prune_report(&mut self, report: Option<PruneReportView>) {
        self.prune_report = report;
    }

    /// The scroll of the confirmation or the notices overlay, in lines.
    #[must_use]
    pub const fn overlay_scroll(&self) -> u16 {
        self.overlay_scroll
    }

    pub(crate) const fn set_overlay_scroll(&mut self, scroll: u16) {
        self.overlay_scroll = scroll;
    }

    /// The list's two view choices this frame, as [`crate::view::rows`] takes them.
    #[must_use]
    pub const fn list_choices(&self) -> ListChoices {
        ListChoices {
            dead: self.dead_agents,
            sections: self.sections,
        }
    }

    /// The open overlay.
    #[must_use]
    pub const fn overlay(&self) -> &Overlay {
        &self.overlay
    }

    /// Closes whatever overlay is open, discarding its edit buffer. Idempotent.
    ///
    /// **Disarms** (`ADR-0017`): an arming belongs to the Finder that made it, and there is no
    /// surface outside the Finder that could show a user what they are still pointing.
    pub fn close_overlay(&mut self) {
        self.overlay = Overlay::None;
        self.overlay_scroll = 0;
        self.armed = None;
    }

    /// Installs the Spellbook snapshot frozen by the shell when `S` was pressed.
    ///
    /// This is the shell-facing opening seam. It is deliberately narrower than making
    /// the crate-internal generic overlay setter public: external code may open a Spellbook, but cannot manufacture
    /// any of the UI crate's other editing overlays or bypass their input transitions.
    pub fn open_spellbook(&mut self, state: crate::spellbook::SpellbookState) {
        self.open_overlay(Overlay::Spellbook(Box::new(state)));
    }

    /// Opens the typed Summon picker at the folder frozen when the Spellbook opened.
    pub fn open_summon_at(&mut self, folder: PathBuf) {
        self.open_overlay(Overlay::Summon {
            folder,
            harness: HarnessKind::ClaudeCode,
            landing: None,
        });
    }

    /// Whether the name field is waiting on the creation of `name` in `crypt` (`Creating`, for
    /// exactly that project and name) — the one predicate the three shell seams below share.
    fn creation_waits(&self, crypt: &CryptId, name: &str) -> bool {
        matches!(
            &self.overlay,
            Overlay::NewWorktree { crypt: open, input, stage: NewWorktreeStage::Creating, .. }
                if open == crypt && input == name
        )
    }

    /// Answers the name field waiting on the creation of `name` in `crypt` (`ADR-0044`) with a
    /// refusal before any write: the field stays open with `name`, its stage
    /// `Refused(sentence)` (`sentence` already inert). Returns `false` — changing nothing — when
    /// no name field is open, another overlay is, or the field is not `Creating` for exactly this
    /// `crypt` and `name`.
    pub fn refuse_creation(&mut self, crypt: &CryptId, name: &str, sentence: String) -> bool {
        if !self.creation_waits(crypt, name) {
            return false;
        }
        if let Overlay::NewWorktree { stage, .. } = &mut self.overlay {
            *stage = NewWorktreeStage::Refused(sentence);
        }
        true
    }

    /// Answers the name field waiting on the creation of `name` in `crypt` with a clean creation
    /// (L17, `ADR-0044`): closes it and opens the Summon picker at `folder` (Claude Code first,
    /// as `open_summon`), landing with the new worktree. Returns `false` — changing nothing, so
    /// no picker — under [`Self::refuse_creation`]'s conditions.
    pub fn summon_after_creation(
        &mut self,
        crypt: &CryptId,
        name: &str,
        folder: PathBuf,
        landing: SummonLanding,
    ) -> bool {
        if !self.creation_waits(crypt, name) {
            return false;
        }
        self.open_overlay(Overlay::Summon {
            folder,
            harness: HarnessKind::ClaudeCode,
            landing: Some(landing),
        });
        true
    }

    /// Closes the name field waiting on the creation of `name` in `crypt` (git ran and did not
    /// end cleanly; the outcome goes to the footer). Returns `false` — changing nothing — under
    /// [`Self::refuse_creation`]'s conditions.
    pub fn close_creation_field(&mut self, crypt: &CryptId, name: &str) -> bool {
        if !self.creation_waits(crypt, name) {
            return false;
        }
        self.close_overlay();
        true
    }

    /// Records the transcript body height implied by the sidebar's latest drawn frame.
    pub fn set_spellbook_frame_height(&mut self, frame_height: u16) {
        let Overlay::Spellbook(state) = &mut self.overlay else {
            return;
        };
        let (body, _) = crate::render::overlay_layout(Rect::new(0, 0, 1, frame_height));
        state.viewport_height = usize::from(body.height).max(1);
    }

    /// Applies the no-child/spawn commit result to the currently open Spellbook.
    ///
    /// A successful spawn enters transcript mode immediately; a refusal leaves the same list row
    /// selected. If the Spellbook was closed before the shell settled the action, no unrelated
    /// overlay is replaced.
    pub fn settle_spellbook_cast(
        &mut self,
        settlement: crate::spellbook::CastSettlement<'_>,
        body_height: usize,
    ) {
        let refusal = match &settlement {
            crate::spellbook::CastSettlement::Spawned { .. } => None,
            crate::spellbook::CastSettlement::Refused(refusal) => Some(refusal.clone()),
        };
        if matches!(settlement, crate::spellbook::CastSettlement::Spawned { .. }) {
            // The commit of history (S1's D18): the cast is accepted. A click may have armed a slot after
            // the `Step` footer was installed; an acceptance clears it, then the fade starts (ADR-0058).
            self.spell_arming = None;
            self.start_bar_fade();
        }
        let Overlay::Spellbook(state) = &mut self.overlay else {
            return;
        };
        crate::spellbook::settle_cast(state, settlement, body_height);
        if let Some(refusal) = refusal {
            self.report_spell_refusal(refusal);
        }
    }

    /// Refreshes the run projection in an open Spellbook without reopening a peeled overlay.
    ///
    /// Transcript mode follows newly appended output only while it was already pinned newest;
    /// an older line the user scrolled to remains the viewport anchor. List mode remains list
    /// mode, so polling cannot undo the first Escape layer. `outcome` becomes present only after
    /// terminal completion.
    pub fn refresh_spellbook_transcript(
        &mut self,
        name: &agentlemancer_core::spell::SpellName,
        transcript: &agentlemancer_core::spell::Transcript,
        outcome: Option<&agentlemancer_core::spell::SpellOutcome>,
        body_height: usize,
    ) {
        let Overlay::Spellbook(state) = &mut self.overlay else {
            return;
        };
        state.viewport_height = body_height.max(1);
        let width = usize::from(state.width);
        let old_lines = state
            .transcript
            .as_ref()
            .map_or(0, |current| current.lines().len());
        let old_newest = crate::spellbook::newest_for(state, old_lines, body_height, width);
        let was_pinned = state.scroll >= old_newest;
        state.transcript_name = Some(name.clone());
        state.transcript = Some(transcript.clone());
        state.outcome = outcome.cloned();
        let newest =
            crate::spellbook::newest_for(state, transcript.lines().len(), body_height, width);
        state.scroll = if state.mode == crate::spellbook::SpellbookMode::Transcript && was_pinned {
            newest
        } else {
            state.scroll.min(newest)
        };
    }

    /// Replaces a Spell file's account (T10–T15) drawn as the last lines of the open Spellbook's
    /// transcript mode.
    pub fn set_spellbook_summary(&mut self, summary: Vec<String>) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            let (lines, height, width) = (
                state
                    .transcript
                    .as_ref()
                    .map_or(0, |current| current.lines().len()),
                state.viewport_height,
                usize::from(state.width),
            );
            let was_pinned =
                state.scroll >= crate::spellbook::newest_for(state, lines, height, width);
            state.summary = summary;
            if was_pinned {
                state.scroll = crate::spellbook::newest_for(state, lines, height, width);
            }
        }
    }

    /// The open Spellbook shows the bottom line of a running check (`ADR-0057` X1).
    pub fn spell_checking(&mut self, spell: agentlemancer_core::spell::SpellId, text: String) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.mode = crate::spellbook::SpellbookMode::Checking { spell, text };
        }
    }

    /// The open Spellbook asks the Spell file's Inputs.
    pub fn open_answer_form(&mut self, form: crate::spellbook::AnswerForm) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.mode = crate::spellbook::SpellbookMode::Answering(Box::new(form));
        }
    }

    /// The open Spellbook shows why a cast did not start, under the retained list.
    pub fn spell_refused(
        &mut self,
        spell: agentlemancer_core::spell::SpellId,
        file: String,
        heading: String,
        lines: Vec<String>,
    ) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.mode = crate::spellbook::SpellbookMode::Refused {
                spell,
                file,
                heading,
                lines,
            };
        }
    }

    /// Returns the open Spellbook to its list (a cancelled or ended cast).
    pub fn spell_back_to_list(&mut self) {
        if let Overlay::Spellbook(state) = &mut self.overlay {
            state.mode = crate::spellbook::SpellbookMode::List;
        }
    }

    /// What the user armed — `None` when nothing is armed (`ADR-0017`, Arc 18).
    #[must_use]
    pub const fn armed(&self) -> Option<&Armed> {
        self.armed.as_ref()
    }

    /// Arms `subject` against `panes` — **this instant's whole observation**, which is both the
    /// set of panes that may ever be a touch and the baseline every later transition is measured
    /// from (`ADR-0017`, B2). A worktree keeps the same bookkeeping, and no touch ever reads it
    /// (`crate::input::touched_pane`, `crate::input::focus_touched_pane`: never a target for a
    /// worktree, Q9 (b)).
    ///
    /// Takes the observation rather than a pre-computed set on purpose: the first version took
    /// "the panes that were active", and the two facts a touch actually needs — *did this pane
    /// exist* and *was it inactive* — cannot both be recovered from that. A caller cannot hand in
    /// half the evidence any more.
    ///
    /// `title` is stored [scrubbed](Armed::title). Replaces any previous arming outright: `ctrl-t`
    /// on a second row re-arms rather than queueing, and arming a worktree replaces an armed
    /// Session and vice versa, because two armings and one pointing gesture is a question the user
    /// did not ask.
    ///
    /// Starts in [`TargetMode::Touch`]; `enter` is what opens the picker.
    ///
    /// **Clears the flash** (Arc 17 follow-up): the footer says `armed` while something is armed,
    /// and a flash outranks it there — so a flash from before the arming, already read, would hide
    /// the one fact the user must see now. A flash raised *after* the arming is news, and shows
    /// until the next key or click (`handle_key`, `handle_mouse`).
    pub fn arm(&mut self, subject: ArmedSubject, title: &str, panes: &[PaneObservation]) {
        self.clear_flashes();
        // The arming of a Card is a fact the shell owes the next tick — every way of arming one
        // passes through here (the click, `ctrl-t`, the picker), so recording it once, here,
        // cannot miss one (Q7 seq 4). Logged before the replacement below, which is what makes
        // re-arming on a second row two facts rather than one. A worktree's arming points at no
        // Card, so it is no reach at all.
        if let ArmedSubject::Card(card) = &subject {
            self.armings.push(card.clone());
        }
        self.armed = Some(Armed {
            subject,
            title: scrubbed_for_banner(title),
            born_before: panes.iter().map(|pane| pane.pane).collect(),
            previous: panes
                .iter()
                .map(|pane| (pane.pane, pane.is_active))
                .collect(),
            mode: TargetMode::Touch,
            pending: false,
            focus: None,
        });
    }

    /// Takes every arming since the last call, leaving none (Q7 seq 4).
    ///
    /// Drained, not read: the shell turns each one into exactly one
    /// [`agentlemancer_core::reconcile::Reached`] for the tick it installs, so one click is one fact
    /// and a tick with no click carries none. Disarming, disqualifying and the cast settling all
    /// leave the log alone — the gesture happened whatever became of it.
    pub fn take_armings(&mut self) -> Vec<agentlemancer_core::domain::CardId> {
        std::mem::take(&mut self.armings)
    }

    /// Stamps a fresh arming with the client focus it was created under: `reading` is the last accepted tick's
    /// `list-clients` reading (`FocusReading::NoClients` before the first) and `posted` the highest gather request
    /// posted so far, which is the barrier — a reading whose gather was requested at or before it is history, never
    /// a gesture. An arming already stamped keeps its stamp, so it names the instant the arming was created, not a
    /// later point in the same wake. Does nothing when nothing is armed.
    pub fn stamp_focus(&mut self, reading: FocusReading, posted: Option<GatherRequestId>) {
        if let Some(armed) = &mut self.armed
            && armed.focus.is_none()
        {
            armed.focus = Some(FocusStamp {
                seen: reading,
                barrier: posted,
            });
        }
    }

    /// Consumes one accepted tick's `list-clients` `reading` against the arming and answers the pane it touched, if
    /// any ([`crate::input::focus_touched_pane`]). The baseline advances either way.
    pub fn touch_by_focus(
        &mut self,
        reading: FocusReading,
        request: GatherRequestId,
        view: &crate::view::UiView<'_>,
    ) -> Option<PaneId> {
        crate::input::focus_touched_pane(self.armed.as_mut()?, reading, request, view)
    }

    /// Records this tick's pane observation as the baseline the **next** tick's transitions are
    /// measured against (`ADR-0017`, B2). Does nothing when nothing is armed.
    ///
    /// Called by the shell once per tick, **after** it has resolved this tick's touch: the order
    /// is what makes a transition a transition, and swapping it would make every tick compare an
    /// observation against itself and therefore never see one.
    pub fn observe_panes(&mut self, panes: &[PaneObservation]) {
        if let Some(armed) = &mut self.armed {
            armed.previous = panes
                .iter()
                .map(|pane| (pane.pane, pane.is_active))
                .collect();
        }
    }

    /// Marks the armed Session as having a cast **in flight** — an `Intent` emitted and not yet
    /// answered for (`ADR-0017`, B3).
    ///
    /// The arming deliberately survives the keystroke: eligibility is only the *first* of three
    /// places a cast can be refused, and `plan`'s `TargetUnobserved` and the mux's own orphan
    /// guard both answer after the `Intent` has left. QA reproduced a plain, unarmed Finder
    /// carrying a refusal in its footer, which is the user's intent thrown away by the surface
    /// that asked for it.
    pub fn mark_cast_pending(&mut self) {
        if let Some(armed) = &mut self.armed {
            armed.pending = true;
        }
    }

    /// Settles a cast that was [`mark_cast_pending`](Self::mark_cast_pending)ed: `landed` clears
    /// the arming, anything else keeps it and shakes.
    ///
    /// **The arming clears on the outcome, never on the keypress** (`ADR-0017`, B3) — which is the
    /// only seam at which all three defence lines are already known. Does nothing when nothing is
    /// armed, and nothing when the arming is not pending: a tick-observed touch and a picker
    /// `enter` both route here, and neither may settle a cast the other started.
    ///
    /// Answers whether this call **started** a shake (the armed Session's, on a refused cast that
    /// was pending, and only while the surface is open); the shell's refusal words read it
    /// (`ADR-0005`'s bugfix-3 amendment).
    pub fn settle_cast(&mut self, landed: bool) -> bool {
        let Some(armed) = &self.armed else {
            return false;
        };
        if !armed.pending {
            return false;
        }
        if landed {
            self.armed = None;
            return false;
        }
        let Some(session) = armed.card().cloned() else {
            // A worktree is never Cast, so no cast of one is ever pending (`cast_at` refuses it).
            return false;
        };
        if let Some(armed) = &mut self.armed {
            armed.pending = false;
        }
        // The words are `plan`'s or the port's, reported through the ordinary path; the shake is
        // this crate's half and says so only when it started and a frame displaces it.
        self.start_shake(session)
    }

    /// Clears the arming, leaving every other piece of state — the overlay, its query, its scope,
    /// the selection — exactly as it was. Idempotent.
    pub fn disarm(&mut self) {
        self.armed = None;
    }

    /// Switches how an armed Session's destination is being chosen. Does nothing when nothing is
    /// armed — a mode with no Session to cast is not a state this type can be put into.
    pub fn set_target_mode(&mut self, mode: TargetMode) {
        if let Some(armed) = &mut self.armed {
            armed.mode = mode;
        }
    }

    /// The last action's message, if it has not been superseded or dismissed.
    #[must_use]
    pub fn flash(&self) -> Option<&Flash> {
        self.flash.as_ref()
    }

    /// Clears the flash. `esc` does this when no overlay is open.
    pub fn dismiss_flash(&mut self) {
        self.clear_flashes();
    }

    /// The flash up now as a count of flashes raised so far — taken by an input handler before it
    /// acts and handed back to [`Self::retire_seen_flash`] after.
    pub(crate) const fn flashes_raised(&self) -> u64 {
        self.flashes_raised
    }

    /// Retires a flash the user has now acted past while a Card is armed (Arc 17 follow-up): when
    /// `raised_before` — [`Self::flashes_raised`] taken before the key or click — still names the
    /// flash up now and a Card is still armed, the flash goes and the footer's armed clause
    /// returns. A flash this same input raised stays (it is news), and so does any flash once the
    /// input disarmed: `esc` disarms before it touches a flash (`ADR-0025` D2, A4).
    pub(crate) fn retire_seen_flash(&mut self, raised_before: u64) {
        if self.armed.is_some() && self.flashes_raised == raised_before {
            self.clear_flashes();
        }
    }

    /// The refusal every key outside the title screen's allowlist gets (ADR-0054): nothing is
    /// read yet, so nothing acts. Today's refusal tone.
    pub fn flash_still_reading(&mut self) {
        self.raise_flash(Flash {
            text: FooterMessage::same("Still reading Sessions".to_owned()),
            tone: FlashTone::Refused,
        });
    }

    /// Puts `flash` up, replacing any other — the one place a flash is raised, so every flash
    /// counts in [`Self::flashes_raised`].
    fn raise_flash(&mut self, flash: Flash) {
        self.flash = Some(flash);
        self.flashes_raised = self.flashes_raised.wrapping_add(1);
    }

    /// The refusal shake in progress, if any — read by the renderer, never by a key handler.
    #[must_use]
    pub const fn shake(&self) -> Option<&Shake> {
        self.shake.as_ref()
    }

    /// Starts a shake on `card`, at frame zero, replacing any shake already running. Answers whether
    /// the shake **started**: `false` when the surface is closed (animation off, the pane
    /// unfocused, an overlay other than the Finder), in which case nothing was set and a shake
    /// already running is left alone.
    ///
    /// Called by the shell for every refusal that names a Card (`ADR-0005`). Whether the started
    /// shake is *seen* is decided by the first painted frame ([`Self::acknowledge_painted`]).
    pub fn start_shake(&mut self, card: CardId) -> bool {
        // Motion starts only on an open surface (Rule C); a target the frame about to be drawn does
        // not show is cleared by `settle_frame` before any paint.
        self.begin_shake(ShakeTarget::Card(card))
    }

    /// Starts a shake on a project's header — a refused `h` (`ADR-0031`: `(no folder)` cannot be
    /// hidden), whose refusal names no Card. The same frames and the same wake budget as
    /// [`Self::start_shake`], and the same answer.
    pub fn start_header_shake(&mut self, crypt: CryptId) -> bool {
        self.begin_shake(ShakeTarget::Crypt(crypt))
    }

    /// The one place a shake is set: the old one ends first ([`Self::end_shake`]).
    fn begin_shake(&mut self, target: ShakeTarget) -> bool {
        if !self.shake_open() {
            return false;
        }
        self.end_shake();
        self.shake = Some(Shake::new(target));
        true
    }

    /// Ends the running shake, if any. Words it still held (no settle decided them) were never
    /// answered by a painted frame and become [`Self::take_unpainted_words`]; the newest wins.
    pub(crate) fn end_shake(&mut self) {
        if let Some(Shake {
            held: Some(refusal),
            ..
        }) = self.shake.take()
        {
            self.unpainted_words = Some(refusal);
        }
    }

    /// Holds `refusal`'s words on the shake that **just started**: dropped at the first painted
    /// frame that *acknowledges* the shake ([`Self::acknowledge_painted`]: that frame displaces its
    /// target), and become [`Self::take_unpainted_words`] at the first painted frame that does
    /// not, or when the shake ends or is replaced before any paint decided it. A failed paint
    /// decides nothing and keeps them held. Reports them at once when no shake is running (a
    /// caller that held without a start still answers). Calling it replaces any words already
    /// held: only the newest shake is held.
    pub fn hold_words(&mut self, refusal: Refusal) {
        match &mut self.shake {
            Some(shake) => shake.held = Some(refusal),
            None => self.report(ActionOutcome::Refused(refusal)),
        }
    }

    /// The words of a refusal whose shake was not acknowledged, at most one (the newest), taken
    /// once. The shell reports them in `report_unpainted_words`, from `settle_before_paint` (a
    /// shake Rule C or time ended) and from `draw_then_reconcile` (a painted frame that did not
    /// displace the target).
    pub fn take_unpainted_words(&mut self) -> Option<Refusal> {
        self.unpainted_words.take()
    }

    /// Advances the shake by `frames` and ends it once it has run its course.
    ///
    /// Takes a count rather than stepping once because the shell coalesces the wakes it was sent
    /// while it was busy: two frames that arrived together advance two frames, so a slow tick
    /// makes the shake *end sooner*, never run longer than [`SHAKE_FRAMES`]. A shake that is not
    /// running ignores this entirely — there is no queue to drain.
    pub fn advance_shake(&mut self, frames: u8) {
        let Some(shake) = &mut self.shake else {
            return;
        };
        match shake.frame.checked_add(frames) {
            Some(next) if next < SHAKE_FRAMES => shake.frame = next,
            Some(_) | None => self.end_shake(),
        }
    }

    /// Opens `d`'s second, typed dialog over `offer` (`ADR-0055`): an empty field, no mismatch,
    /// scrolled to the top. The shell calls this after it reported the refused attempt.
    pub fn open_force_remove(&mut self, offer: Box<ForceOffer>) {
        self.open_overlay(Overlay::ForceRemove {
            offer,
            input: String::new(),
            mismatch: false,
        });
    }

    /// Replaces the typed text of the open second dialog **without** resetting its scroll (every
    /// keystroke is an edit, not a re-open); a no-op when no such dialog is open.
    pub(crate) fn edit_force_remove(&mut self, typed: String, wrong: bool) {
        if let Overlay::ForceRemove {
            input, mismatch, ..
        } = &mut self.overlay
        {
            *input = typed;
            *mismatch = wrong;
        }
    }

    /// Opens `P`'s overlay for `crypt` in its reading stage (`ADR-0056`): the survey runs off the
    /// UI thread, and this says so until its answer arrives.
    pub(crate) fn open_prune_reading(&mut self, crypt: CryptId, project: String) {
        self.open_overlay(Overlay::Prune {
            crypt,
            project,
            stage: PruneStage::Reading,
        });
    }

    /// Shows the survey's preview in `crypt`'s open prune overlay, the marked answer on **No**;
    /// `false` — and nothing changed — when that overlay is not open (the operator left it).
    pub fn show_prune_preview(&mut self, crypt: &CryptId, preview: PrunePreview) -> bool {
        let Overlay::Prune {
            crypt: open, stage, ..
        } = &mut self.overlay
        else {
            return false;
        };
        if open != crypt || !matches!(stage, PruneStage::Reading) {
            return false;
        }
        *stage = PruneStage::Preview {
            preview: Box::new(preview),
            answer: PruneAnswer::No,
        };
        self.overlay_scroll = 0;
        true
    }

    /// Closes `crypt`'s prune overlay — the survey refused, or the run settled; `false` when it
    /// is not the one open.
    pub fn close_prune(&mut self, crypt: &CryptId) -> bool {
        if matches!(&self.overlay, Overlay::Prune { crypt: open, .. } if open == crypt) {
            self.close_overlay();
            true
        } else {
            false
        }
    }

    /// Moves the preview's marked answer without resetting its scroll (`ADR-0056`).
    pub(crate) fn mark_prune_answer(&mut self, marked: PruneAnswer) {
        if let Overlay::Prune {
            stage: PruneStage::Preview { answer, .. },
            ..
        } = &mut self.overlay
        {
            *answer = marked;
        }
    }

    /// Arms the confirmation modal from a `Planned::NeedsConfirm`.
    ///
    /// The shell calls this and nothing else: the [`Confirmation`] is stored whole, so the
    /// `Intent` the user confirms is byte-identical to the one `plan` asked about. Replaces any
    /// open overlay — a confirmation is the answer to something the user just did, so it takes
    /// precedence over what they were doing before.
    pub fn arm_confirmation(&mut self, confirmation: Confirmation) {
        // Through [`Self::open_overlay`], so the one rule about what an arming outlives lives in
        // one place (`ADR-0017`).
        //
        // **This is load-bearing, and it is the one scoped exception to "a refused target stays
        // armed"** (D5). A cast no longer disarms as it emits — `UiState::settle_cast` clears it
        // on the outcome — but a confirmation is not an outcome: it is a question, and the
        // `Confirmation` it opens *carries the whole `Intent`*, target and all. The dialog is
        // therefore the record of intent from here on, and a mux refusal after a confirmed
        // re-submission does not re-arm anything. Recorded rather than repaired, because
        // re-arming from a dialog the user has already answered would put two records of one
        // intention on screen.
        self.open_overlay(Overlay::Confirm(confirmation));
    }

    /// Records what an action turned out to be, as a [`Flash`].
    ///
    /// The mapping is fixed here so every outcome is phrased one way:
    /// [`ActionOutcome::Refused`] renders `refusal.reason` (remedy included, verbatim — the UI
    /// never rewords a core refusal), [`ActionOutcome::Failed`] and
    /// [`ActionOutcome::Unavailable`] render `action: …` (differing in tone, because "it failed"
    /// and "it never started" are different claims), and [`ActionOutcome::Done`] renders its
    /// summary. Each replaces the previous flash: the newest
    /// answer is the one that matters, and a queue of stale messages is not honesty.
    ///
    /// Both tiers of a [`FooterMessage`] come from the site that composed the outcome, never from
    /// here: a refusal's two forms are
    /// [`RefusalReason::full_in`](agentlemancer_core::plan::RefusalReason::full_in) and
    /// [`RefusalReason::compact_in`](agentlemancer_core::plan::RefusalReason::compact_in), called with
    /// [`Self::words`] and written beside the refusal's own `Display`, and a success line's is the
    /// shell's. This crate re-derives neither, which is what stops a second, differently-worded
    /// spelling of a message from existing at all.
    /// [`ActionOutcome::Failed`] and [`ActionOutcome::Unavailable`] have nothing to shed —
    /// `detail` is a port's own message, quoted, and `reason` is one clause long — so both are
    /// [`FooterMessage::same`].
    pub fn report(&mut self, outcome: ActionOutcome) {
        let flash = self.flash_of(outcome);
        self.raise_flash(flash);
    }

    /// The [`Flash`] `outcome` is, phrased one way for every outcome ([`Self::report`]).
    fn flash_of(&self, outcome: ActionOutcome) -> Flash {
        match outcome {
            ActionOutcome::Refused(refusal) => Flash {
                text: FooterMessage::tiered(
                    refusal.reason.full_in(self.words()),
                    refusal.reason.compact_in(self.words()),
                ),
                tone: FlashTone::Refused,
            },
            ActionOutcome::Failed { action, detail } => Flash {
                text: FooterMessage::same(format!("{action}: {detail}")),
                tone: FlashTone::Failed,
            },
            ActionOutcome::Unavailable { action, reason } => Flash {
                text: FooterMessage::same(format!("{action}: {reason}")),
                tone: FlashTone::Unavailable,
            },
            ActionOutcome::Done { summary } => Flash {
                text: summary,
                tone: FlashTone::Done,
            },
        }
    }

    /// Replaces the open overlay outright.
    ///
    /// Crate-internal: [`handle_key`](crate::input::handle_key) is the only caller, since it is
    /// the only place a keystroke opens or edits a [`Search`](Overlay::Finder),
    /// [`Rename`](Overlay::Rename), [`Summon`](Overlay::Summon), or
    /// [`Notices`](Overlay::Notices) overlay. [`arm_confirmation`](Self::arm_confirmation) stays
    /// the crate's public way to open the one overlay the shell arms from outside a keystroke.
    pub(crate) fn open_overlay(&mut self, overlay: Overlay) {
        // **Arming survives exactly the Finder's own rebuilds** (`ADR-0017`). Every Finder
        // keystroke reopens `Overlay::Finder` with a new query or selection, and an arming must
        // ride through all of them; opening anything *else* ends the surface the arming belongs
        // to, so it ends with it. Structural rather than remembered: there is no site that has to
        // call `disarm` and could forget to.
        if self.armed.is_some()
            && matches!(self.overlay, Overlay::None)
            && matches!(overlay, Overlay::Finder { .. })
        {
            // Opening the Finder from the **bare sidebar** ends the surface a sidebar arming
            // belongs to, so the arming ends with it — before the Finder's own rebuild rule
            // below gets a chance to mistake it for a Finder arming that must survive (D2).
            // A Finder → Finder rebuild is the one arming that still rides through: that
            // transition never reaches this arm.
            self.armed = None;
        }
        if !matches!(overlay, Overlay::Finder { .. }) {
            self.armed = None;
        }
        self.overlay_scroll = 0;
        self.overlay = overlay;
        // An overlay covers the footer's bar: its arming and its fade end with the surface (ADR-0058, Rule C).
        self.spell_arming = None;
        self.clear_bar_fade();
    }
}

/// Rule 3 of [`UiState::follow_selection`]: `card`'s nearest row up the tree that `rows` hold —
/// its worktree row, else its project's header, else its attention row — read from `derived`'s
/// placement, never from row adjacency. `None` when `rows` hold none of them.
fn up_the_tree(rows: &[Row], derived: &Derived, card: &CardId) -> Option<Selection> {
    let held = |candidate: &Selection| rows.iter().any(|row| row.is_selected_by(candidate));
    let placed = chamber_of_card(derived, card);
    let worktree = placed.map(|(_, chamber)| Selection::Chamber(chamber.id.clone()));
    let project = placed
        .map(|(crypt, _)| crypt)
        .or_else(|| {
            derived
                .crypts
                .iter()
                .find(|crypt| crypt.cards.contains(card))
        })
        .map(|crypt| Selection::Crypt(crypt.id.clone()));
    let attention = Section::ALL
        .into_iter()
        .map(|section| Selection::Attention(card.clone(), section));
    worktree
        .into_iter()
        .chain(project)
        .chain(attention)
        .find(|candidate| held(candidate))
}

/// The shell's three seams on the name field (`ADR-0044`): each answers only the `Creating` field
/// of its own project and name.
#[cfg(test)]
mod creation_seam_tests {
    use super::{NewWorktreeStage, Overlay, SummonLanding, UiState};
    use agentlemancer_core::domain::{ChamberId, CryptId, HarnessKind};
    use std::path::PathBuf;

    fn crypt() -> CryptId {
        CryptId::new(PathBuf::from("/w/repo"))
    }

    fn field(name: &str, stage: NewWorktreeStage) -> Overlay {
        Overlay::NewWorktree {
            crypt: crypt(),
            project: "repo".to_owned(),
            input: name.to_owned(),
            stage,
        }
    }

    fn ui_with(overlay: Overlay) -> UiState {
        let mut ui = UiState::new();
        ui.open_overlay(overlay);
        ui
    }

    fn landing() -> SummonLanding {
        SummonLanding {
            chamber: ChamberId::new(PathBuf::from("/w/repo-fix")),
            title: None,
        }
    }

    #[test]
    fn refuse_creation_answers_only_the_creating_field_of_its_own_project_and_name() {
        let mut ui = ui_with(field("fix", NewWorktreeStage::Creating));
        assert!(ui.refuse_creation(&crypt(), "fix", "no".to_owned()));
        assert_eq!(
            ui.overlay(),
            &field("fix", NewWorktreeStage::Refused("no".to_owned()))
        );

        let refusals = |ui: &mut UiState, crypt: &CryptId, name: &str| {
            ui.refuse_creation(crypt, name, "no".to_owned())
        };
        let other = CryptId::new(PathBuf::from("/w/other"));
        for (overlay, crypt_asked, name) in [
            (Overlay::None, crypt(), "fix"),
            (Overlay::Help, crypt(), "fix"),
            (field("fix", NewWorktreeStage::Editing), crypt(), "fix"),
            (
                field("fix", NewWorktreeStage::Creating),
                crypt(),
                "other-name",
            ),
            (field("fix", NewWorktreeStage::Creating), other, "fix"),
        ] {
            let mut ui = ui_with(overlay.clone());
            assert!(!refusals(&mut ui, &crypt_asked, name), "{overlay:?}");
            assert_eq!(ui.overlay(), &overlay, "a no-op changes nothing");
        }
    }

    #[test]
    fn summon_after_creation_closes_the_field_and_opens_the_picker_with_the_landing() {
        let mut ui = ui_with(field("fix", NewWorktreeStage::Creating));
        let folder = PathBuf::from("/w/repo-fix");
        assert!(ui.summon_after_creation(&crypt(), "fix", folder.clone(), landing()));
        assert_eq!(
            ui.overlay(),
            &Overlay::Summon {
                folder,
                harness: HarnessKind::ClaudeCode,
                landing: Some(landing()),
            }
        );

        for overlay in [
            Overlay::None,
            field("fix", NewWorktreeStage::Editing),
            field("other", NewWorktreeStage::Creating),
        ] {
            let mut ui = ui_with(overlay.clone());
            assert!(!ui.summon_after_creation(&crypt(), "fix", PathBuf::from("/x"), landing()));
            assert_eq!(
                ui.overlay(),
                &overlay,
                "no picker for a field that is not waiting"
            );
        }
    }

    #[test]
    fn close_creation_field_closes_only_the_field_waiting_on_that_creation() {
        let mut ui = ui_with(field("fix", NewWorktreeStage::Creating));
        assert!(ui.close_creation_field(&crypt(), "fix"));
        assert_eq!(ui.overlay(), &Overlay::None);

        let mut ui = ui_with(Overlay::Notices);
        assert!(!ui.close_creation_field(&crypt(), "fix"));
        assert_eq!(ui.overlay(), &Overlay::Notices);
    }
}

#[cfg(test)]
mod force_and_prune_seam_tests {
    use std::path::PathBuf;

    use agentlemancer_core::domain::{CryptId, WorktreeTarget};
    use agentlemancer_core::prune::PrunePreview;
    use agentlemancer_core::worktree_remove::{
        Answered, BranchChoice, LockReading, LossSet, ShownDialog, offer_force,
    };

    use super::{Overlay, PruneAnswer, PruneStage, UiState};

    fn offer() -> Box<agentlemancer_core::worktree_remove::ForceOffer> {
        let target =
            WorktreeTarget::for_test(PathBuf::from("/w/repo"), PathBuf::from("/w/repo-feat"))
                .unwrap_or_else(|| panic!("a linked worktree"));
        let answered = Answered::for_test(
            BranchChoice::NoBranch,
            ShownDialog {
                branch: None,
                open_panes: (0, Vec::new()),
                buried: 0,
            },
        );
        let loss = LossSet::parse(b"? a.txt\0".to_vec(), Vec::new(), |_| Ok(true));
        Box::new(
            offer_force(&target, &answered, None, loss, &LockReading::Unlocked)
                .unwrap_or_else(|why| panic!("an offer: {why:?}")),
        )
    }

    #[test]
    fn the_second_dialog_opens_empty_and_a_keystroke_edits_it_without_resetting_the_scroll() {
        let mut ui = UiState::new();
        ui.open_force_remove(offer());
        ui.set_overlay_scroll(3);
        ui.edit_force_remove("repo".to_owned(), true);
        let Overlay::ForceRemove {
            input, mismatch, ..
        } = ui.overlay()
        else {
            panic!("the second dialog stays open");
        };
        assert_eq!((input.as_str(), *mismatch), ("repo", true));
        assert_eq!(ui.overlay_scroll(), 3);
        // Editing with no such dialog open does nothing.
        let mut closed = UiState::new();
        closed.edit_force_remove("x".to_owned(), false);
        assert_eq!(closed.overlay(), &Overlay::None);
    }

    fn crypt() -> CryptId {
        CryptId::new(PathBuf::from("/w/repo"))
    }

    fn preview() -> PrunePreview {
        PrunePreview::for_test(
            PathBuf::from("/w/repo"),
            "repo".to_owned(),
            vec![PathBuf::from("/w/gone")],
        )
    }

    #[test]
    fn a_survey_answer_shows_the_preview_on_no_only_in_the_overlay_it_was_asked_for() {
        let mut ui = UiState::new();
        ui.open_prune_reading(crypt(), "repo".to_owned());
        let other = CryptId::new(PathBuf::from("/w/other"));
        assert!(
            !ui.show_prune_preview(&other, preview()),
            "another project's answer"
        );
        assert!(ui.show_prune_preview(&crypt(), preview()));
        let Overlay::Prune {
            stage: PruneStage::Preview { answer, .. },
            ..
        } = ui.overlay()
        else {
            panic!("the preview");
        };
        assert_eq!(*answer, PruneAnswer::No);
        // A second answer for the same overlay is not a second preview.
        assert!(!ui.show_prune_preview(&crypt(), preview()));
        ui.mark_prune_answer(PruneAnswer::Yes);
        ui.set_overlay_scroll(2);
        ui.mark_prune_answer(PruneAnswer::No);
        assert_eq!(
            ui.overlay_scroll(),
            2,
            "moving the mark never resets the scroll"
        );
        assert!(ui.close_prune(&crypt()));
        assert_eq!(ui.overlay(), &Overlay::None);
        assert!(
            !ui.show_prune_preview(&crypt(), preview()),
            "the operator left"
        );
        assert!(!ui.close_prune(&crypt()));
    }

    #[test]
    fn a_re_opened_preview_starts_on_no_again() {
        let mut ui = UiState::new();
        ui.open_prune_reading(crypt(), "repo".to_owned());
        assert!(ui.show_prune_preview(&crypt(), preview()));
        ui.mark_prune_answer(PruneAnswer::Yes);
        ui.close_overlay();
        ui.open_prune_reading(crypt(), "repo".to_owned());
        assert!(ui.show_prune_preview(&crypt(), preview()));
        let Overlay::Prune {
            stage: PruneStage::Preview { answer, .. },
            ..
        } = ui.overlay()
        else {
            panic!("the preview");
        };
        assert_eq!(*answer, PruneAnswer::No);
    }
}
