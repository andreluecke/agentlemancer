//! Keys and mouse events in, [`KeyOutcome`] out — pure, total, and policy-free.
//!
//! [`handle_key`] and [`handle_mouse`] mutate [`UiState`] (selection, scroll, overlay, flash) and
//! return what the *shell* must do about the input. Neither performs I/O, calls the clock, or —
//! the part that matters — **decides anything**. Neither can tell whether Jumping to a Card is
//! allowed, whether burying it needs confirming, or whether an alias is acceptable: both emit the
//! [`Intent`] and `core::plan` answers. A UI that pre-judged would eventually disagree with the
//! core, and a disagreement between them is a lie on screen.
//!
//! # Mouse
//!
//! [`handle_mouse`] is the click/wheel counterpart, documented on the function itself — its own
//! doc table is the key map's mouse equivalent. It hit-tests against the exact layout
//! [`draw`](crate::render::draw) drew — the list's [`ListLayout`](crate::render::ListLayout),
//! whose rows and heights were computed once for the frame, [`crate::render::overlay_layout`],
//! and the Finder's own rows and sort indicator as the frame placed them
//! ([`FrameLayout::finder_cards`], [`crate::render::FinderLayout::rows`],
//! [`FrameLayout::finder_sort`]) — so a click can never select something the screen does not
//! show there.
//!
//! # The key map
//!
//! Keyboard-first; every action reachable without a modifier except the one that would be
//! destructive to fat-finger (rename).
//!
//! **[`KEY_HELP`] is the map.** It is a `const` this module owns, and the `?` overlay renders it
//! verbatim. Two tests in `crates/agentlemancer-ui/tests/keys.rs` hold it to the handlers below,
//! in both directions: `every_key_the_help_lists_is_really_bound` asserts that every
//! *single-character* entry is actually bound, so the on-screen help cannot promise a key this
//! file does not honour — it exercises only single-character list bindings, because the rest name
//! keys (`enter`, `esc`) or gestures (`click`, `right-click / ctrl+click`, `right-click armed`) that
//! have their own dedicated tests instead. `every_bound_single_char_key_is_in_key_help` is the
//! reverse: every single-character key the list handler binds to something other than `Ignored`
//! must appear in `KEY_HELP`, so a future binding added below without a line there cannot go
//! undiscoverable.
//!
//! ## Three gestures, three sentences
//!
//! The map is organised around the user's own mental model of where an agent and a person can be
//! relative to each other (CONTEXT.md; `ADR-0005`): **"I go to the agent; the agent comes to me;
//! I send the agent somewhere."** Each sentence is one gesture, and no gesture means two of them.
//!
//! | Sentence | Gesture | What it emits |
//! |---|---|---|
//! | I go to the agent | `enter`; a click selects, a click on the selected Card arms, a click on the armed Card Jumps (`ADR-0035` Y4) | [`Intent::Jump`] — **only** Jump |
//! | The agent comes to me | `backspace`, `c`, right click (on the armed Card it disarms instead, emitting nothing), ctrl+click | [`Intent::Call`] for a living Card, [`Intent::Resurrect`] for a Dead one, at the default arrival |
//! | I send the agent somewhere | `t`, `w` | The same two verbs, at `NewTab` / `NewWindow` — and the user is taken along |
//!
//! **`enter` no longer resurrects, deliberately.** It used to, and the reversal is on the record
//! (`ADR-0004`'s 2026-08-08 amendment): one gesture that means "go there" for a live Card and
//! "start it here" for a Dead one is two sentences wearing one key, and the come-here gesture
//! already covers the second. `enter` on a Dead Card is now a refusal that names Resurrect — and
//! the refusal *teaches*, once, then shakes (`ADR-0005`).
//!
//! The come-here and send-somewhere gestures still read the Card's state to choose the verb: a
//! **living** Card is Called — its existing pane is moved, one pty, never a copy — and a **Dead**
//! one is Resurrected. `Busy`, `Waiting`, `Idle`, `Unknown` and `Done` are all living, matched
//! exhaustively so a new state cannot fall through into the wrong verb. The key itself
//! contributes only a [`Placement`], and `core::plan` passes it
//! through unexamined (ADR-0004).
//!
//! ## List (no overlay)
//!
//! [`KEY_HELP`] lists every list key and mouse gesture, in sections, in the order `?` draws them;
//! `KEY_HELP_PLAIN` is the same table in plain words, and [`key_help`] picks one. This doc keeps
//! no copy of either: read them for what each key does. [`handle_mouse`]'s own doc says how a
//! click is hit-tested.
//!
//! `r` is **rename** (it was `R`); `R` is the **sweep** (`ADR-0045`). The old `r` — an explicit
//! Resurrect — is gone: the come-here gesture already Resurrects a Dead Card, and two keys for
//! one action is one key that eventually disagrees.
//!
//! Rows, not lines, are the unit of navigation ([`Row`]): a row is however many lines
//! [`ListLayout::heights`](crate::render::ListLayout::heights) gives it this frame — one, or two
//! for the grown selected row of a Waiting, Done or Busy agent, its attention row or its agent row
//! (`render::row_lines`) — and is selected as one thing. An agent that needs you or works has two
//! rows while the sections are shown, and `j`/`k` visit both (`ADR-0037`). **A
//! collapsed Crypt contributes no Card rows**, so navigation
//! skips its Cards without any special case — it walks the row list, and the row list already
//! reflects collapse (chambers.feature: collapsing hides the Cards; the header stays reachable so
//! it can be re-opened).
//!
//! ## Overlays
//!
//! An open overlay takes **every** key. Typing `b` into the rename field renames; it never
//! buries. Only `ctrl+c` is universal.
//!
//! | Overlay | Keys |
//! |---|---|
//! | Finder | printable → query; `backspace` deletes, and on an empty query **clears the scope** instead (widening to the whole Catalog, overlay still open); `tab`/`→` accept the ghost completion, or do nothing at all (`ADR-0018`); `↑`/`↓` select a row; `enter` → [`Intent::Raise`] (ignored on a hidden-project row); `ctrl-u` → [`Intent::UnhideCrypt`] on a hidden-project row or on a Session row whose project is hidden; `ctrl-o` → every fact of the selected row in the info overlay ([`InfoSubject::Finder`], `ADR-0033`; ignored while armed or in the pane picker); `esc` closes |
//! | Rename | printable → buffer; `backspace`; `enter` → [`Intent::Rename`] **verbatim, blank included**; `esc` cancels |
//! | Summon | `j`/`k`/`↑`/`↓`/`←`/`→` pick the harness; `enter`/`t`/`w` → [`Intent::Summon`] at the default arrival / a new tab / a new window; `esc` cancels |
//! | Portal picker | `j`/`k`/`↑`/`↓` pick a pane; `enter` → [`KeyOutcome::DesignatePortal`]; `esc` cancels |
//! | Confirm | `y`/`Y`/`enter` → re-emit [`Confirmation::on_confirm`](agentlemancer_core::plan::Confirmation::on_confirm) (`enter` answers the dialog's default); `n`/`N`/`esc` cancels; `space` in `d`'s dialog toggles the branch box (`Confirmation::toggle_branch`, `ADR-0043`); `j`/`k`/`↑`/`↓`/`PageUp`/`PageDown`/`Home`/`End` scroll a question longer than its body (`ADR-0045`); anything else is ignored |
//! | Notices | `j`/`k`/`↑`/`↓`/`PageUp`/`PageDown`/`Home`/`End` scroll a list longer than its body; `esc` closes |
//! | Help | `j`/`k`/`↑`/`↓`/`PageUp`/`PageDown`/`Home`/`End` scroll a key map longer than its body, by whole entries; `esc` closes |
//! | Info | `j`/`k`/`↑`/`↓` scroll; `esc` closes — or, opened from the Finder by `ctrl-o`, returns to that exact Finder (query, selection, scope, sort) |
//! | Go-to picker | `j`/`k`/`↑`/`↓` pick a place or a create row; `enter` → [`Intent::GoToChamber`] with that explicit choice; `esc` closes |
//! | Name field | printable → name (shift included); `backspace`; `enter` on an empty name → refused in place, else [`KeyOutcome::CreateWorktree`] and the field waits (`Creating`); `esc` closes (git runs on) |
//! | Place picker | `j`/`k`/`↑`/`↓` pick a place that is not parked; `enter` → [`Intent::SummonWithChamber`] beside it; `esc` closes |
//!
//! **The Summon overlay's commit key chooses the placement**, which is why `t` and `w` are bound
//! there at all: `enter` is the default arrival, `t` a new tab, `w` a new window — the same three
//! the list's own gestures offer, so Summon is not the one arrival that cannot be aimed. It is
//! safe to spell them as bare letters *because that overlay has no text field*: its only step is
//! a two-item harness picker. Should it ever gain one — a folder to type, say — these bindings
//! must move behind that step rather than compete with typing, and this paragraph is the note
//! that says so.
//!
//! A [`KeyCode::Char`] binding matches the **character**, with
//! or without [`KeyModifiers::SHIFT`](crossterm::event::KeyModifiers::SHIFT) set: shift is
//! already expressed in `'R'` vs `'r'`, and terminals disagree about whether they also set the
//! flag. `ctrl` and `alt` are *not* ignored — `ctrl+r` is not `r`.
//!
//! Every **non-`Char`** key is stricter, because it has no such spelling: arrows, `enter`, `esc`,
//! and `backspace` bind on *no modifier at all*. So `ctrl+↓` and `shift+↓` navigate nothing — a
//! chord agentlemancer does not define does nothing, never the nearest thing it does define.
//!
//! `j`/`k` are navigation in the list and *letters* in a text field. That is not an
//! inconsistency to fix: a text field that swallows navigation is the expected behaviour, and
//! the arrow keys work everywhere for exactly this reason.
//!
//! # A fold is an `Intent` like any other
//!
//! It is a persisted user choice living in
//! [`TrackingState`](agentlemancer_core::domain::TrackingState), so only `core::plan` may write it
//! — and it does, through [`Intent::SetFold`] (Rule F). The UI sends a fold **absolutely**,
//! never as a toggle. A key computes it as `!tracking.is_folded(fold)` from the current
//! `TrackingState`, which is what the next frame draws. A click on an arrow carries the
//! [`RowFold`] of the frame it landed on and requests `!drawn.folded`, so a
//! second click queued against the same frame restates the same request; once the first was
//! saved, `plan` answers the repeat with
//! [`RefusalReason::FoldUnchanged`](agentlemancer_core::plan::RefusalReason::FoldUnchanged) — the
//! user asked for a state that already holds. `l`, the Lineage's own key until Arc 18, is
//! retired: `space` folds the selected row's own fold, whichever kind it is (`ADR-0037`).
//!
//! # Blank aliases, dead Cards, live burials
//!
//! All three are refused by `core::plan`, and none of them is checked here. `enter` on an empty
//! rename field emits `Intent::Rename { alias: "" }`; `plan` answers
//! [`RefusalReason::BlankAlias`](agentlemancer_core::plan::RefusalReason::BlankAlias); the shell
//! reports it; the flash shows the remedy `plan` wrote. One rule, in one place, rendered — not
//! two rules that can drift.
//!
//! [`Intent`]: agentlemancer_core::plan::Intent
//! [`Intent::Jump`]: agentlemancer_core::plan::Intent::Jump
//! [`Intent::Call`]: agentlemancer_core::plan::Intent::Call
//! [`Intent::Rename`]: agentlemancer_core::plan::Intent::Rename
//! [`Intent::Resurrect`]: agentlemancer_core::plan::Intent::Resurrect
//! [`Intent::Summon`]: agentlemancer_core::plan::Intent::Summon
//! [`Intent::Raise`]: agentlemancer_core::plan::Intent::Raise
//! [`Intent::SetFold`]: agentlemancer_core::plan::Intent::SetFold
//! [`Intent::UnhideCrypt`]: agentlemancer_core::plan::Intent::UnhideCrypt
//! [`Intent::GoToChamber`]: agentlemancer_core::plan::Intent::GoToChamber

use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, ChamberId, CryptId, Fold, HarnessKind, InertText, PaneId, Placement,
};
use agentlemancer_core::finder::{FinderSort, Query};
use agentlemancer_core::landing::{
    Chosen, Landing, LandingPane, summon_landing, worktree_tab_title,
};
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_core::plan::{
    Confirmation, ConfirmationDefault, GoChoice, Intent, LandingChoice, SweepAnswer, SweepPick,
};
use agentlemancer_core::ports::FocusReading;
use agentlemancer_core::prune::PrunePreview;
use agentlemancer_core::spell::catalog::{
    FolderObservation, KeyBinding, SpellCatalog, SpellKey, SpellMark,
};
use agentlemancer_core::sweep::{SweepMark, SweepVerdict, sweep_hold, sweep_row};
use agentlemancer_core::target::{Eligibility, Ineligible, TargetFacts, eligibility};
use agentlemancer_core::tick_schedule::GatherRequestId;
use agentlemancer_core::worktree_remove::ForceOffer;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use crate::catalog::{FinderCard, FinderItem, FinderPick, FinderRequest, FinderScope};
use crate::render::{ActionKey, FrameLayout, finder_banner_row, finder_close_at, overlay_layout};
use crate::state::{
    ActionOutcome, Armed, ArmedSubject, DeadAgents, EscapeLayer, FinderReturn, FooterMessage,
    InfoSubject, NewWorktreeStage, Overlay, PruneAnswer, PruneStage, Selection, SummonLanding,
    TargetMode, UiState,
};
use crate::view::{
    Row, RowFold, UiView, chamber_of_card, crypt_title, find_chamber, go_choices, ranked_place,
    row_fold,
};

/// What the shell must do about one keystroke.
///
/// Every outcome is distinct and the set is exhaustive — an `Option<Intent>` would collapse most
/// of them into `None` and the shell could not tell "handled" from "no such binding" from "the
/// user asked to quit" (No Silent Failures, applied to input).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOutcome {
    /// No binding. The [`UiState`] is unchanged. Worth surfacing rather than swallowing: an
    /// unbound key in a modal is how a user discovers the modal is modal.
    Ignored,
    /// Handled entirely inside the UI — selection moved, an overlay opened or closed, a flash
    /// dismissed. Nothing for the shell to do but redraw.
    Handled,
    /// The user asked for something that touches the world. The shell gathers
    /// [`PlanFacts`](agentlemancer_core::plan::PlanFacts), calls `core::plan`, executes any
    /// `Command`s, and reports every outcome back through
    /// [`UiState::report`](crate::state::UiState::report) — or arms the modal through
    /// [`UiState::arm_confirmation`](crate::state::UiState::arm_confirmation) when `plan`
    /// answers `NeedsConfirm`.
    Act(Intent),
    /// The user picked a pane to be the **Portal**, in [`Overlay::PortalPicker`].
    ///
    /// Not an [`Intent`], and that is a deliberate boundary rather than an oversight. Every
    /// `Intent` is a decision `core::plan` makes about a **Card** against this tick's truth; the
    /// Portal is none of those things — it is a pane that usually has no Session at all, and
    /// what it changes is a shell-owned sidecar (`agentlemancer::sidecar`), not the
    /// [`TrackingState`](agentlemancer_core::domain::TrackingState) whose fields are core's to write.
    /// Routing it through `plan` would mean teaching the pure core about a value it never
    /// decides anything with. (This is *not* the removed `KeyOutcome::Persist`, which asked the
    /// shell to write core-owned data behind `plan`'s back — see this crate's own module docs.)
    ///
    /// The shell writes the sidecar and reports the result; the pane id is an observation from
    /// this tick's [`UiView::panes`](crate::view::UiView::panes), and it is validated again
    /// against a live pane list before any arrival ever uses it.
    DesignatePortal(PaneId),
    /// A Spellbook lifecycle effect for the shell-owned process runner.
    ///
    /// This remains distinct from [`KeyOutcome::Act`]: a Spell is not a Card intent planned by
    /// `agentlemancer-core::plan`, and successful spawn owns an in-memory transcript in the shell.
    Spellbook(crate::spellbook::SpellbookAction),
    /// The name field's `enter` (`ADR-0044`): create the worktree `name` in the project `crypt`,
    /// off the UI thread. Not an [`Intent`]: no Card is decided about, and every fact the
    /// decision needs is a git read the UI thread must not wait on (`ADR-0024`).
    CreateWorktree {
        /// The project the field was opened for.
        crypt: CryptId,
        /// The typed name, verbatim.
        name: String,
    },
    /// `R` on a repository's header (`ADR-0045`): the list is in sweep for `crypt`; read the
    /// removal facts of `folders` off the UI thread. Not an [`Intent`]: nothing is decided yet.
    SurveySweep {
        /// The project the list is in sweep for.
        crypt: CryptId,
        /// Its worktrees that may have a box, in the project's row order.
        folders: Vec<PathBuf>,
    },
    /// `P` on a repository's header (`ADR-0056`): the prune overlay is open in its reading stage;
    /// read the stale registrations off the UI thread. Not an [`Intent`]: nothing is decided yet.
    SurveyPrune {
        /// The project the overlay is open for.
        crypt: CryptId,
    },
    /// Yes in `P`'s preview (`ADR-0056`): re-survey, ask git what it would prune and prune exactly
    /// the previewed set — or write nothing. Not an [`Intent`]: `plan` decides nothing here.
    RunPrune {
        /// What the preview showed.
        preview: PrunePreview,
    },
    /// The user asked to leave. The shell restores the terminal and exits; agentlemancer dying
    /// affects nothing it observed (prime directive).
    Quit,
}

/// One line of the key map: what to press, and what pressing it does.
///
/// `keys` alone is fitted for a narrow sidebar — short enough that
/// [`MIN_WIDTH`](crate::render::MIN_WIDTH) shows it whole, because a truncated key hint teaches the
/// wrong key. `render::draw_help` draws the map as one table: the keys in a shared key column,
/// each `effect` beside its key in one description column, word-wrapped under itself and never
/// truncated. A key wider than that key column takes a line of its own, its `effect` on the lines
/// under it, so one long key never squeezes every description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyHelp {
    /// The key or keys, spelled as the user reads them on their keyboard.
    pub keys: &'static str,
    /// What they do, in CONTEXT.md's vocabulary verbatim — no synonym for an action's own name.
    pub effect: &'static str,
    /// The heading of the section this entry opens — `Some` on the first entry of each section
    /// ("NAVIGATE", "GO TO IT", "BRING IT HERE, SEND IT AWAY", "AGENTS", "WORKTREES AND
    /// PROJECTS", "FINDER", "MOUSE", "MORE"), `None` on the rest. `render::draw_help` draws the
    /// heading on its own line above the entry, set off by a blank line except at a column's top.
    /// Headings are vocabulary-neutral, identical in both [`key_help`] tables. Purely a rendering
    /// hint: no key behaves any differently because of where it falls, and the sections live only
    /// here, in the single source, so they cannot drift from what the overlay actually draws.
    pub section: Option<&'static str>,
}

/// The key map, in the order the `?` overlay lists it, in sections ([`KeyHelp::section`]).
///
/// **The single source.** [`crate::render::draw`] renders exactly this for
/// [`Overlay::Help`]. Two tests in `crates/agentlemancer-ui/tests/keys.rs` hold it to the list
/// handler in both directions (see this module's doc), so the help cannot promise a keystroke
/// that does nothing. Adding a binding means adding a line here and in `KEY_HELP_PLAIN` in the
/// same change — that is the whole anti-drift mechanism, and it is deliberately the cheapest
/// possible one.
pub const KEY_HELP: &[KeyHelp] = &[
    KeyHelp {
        keys: "j / k",
        effect: "select next / previous",
        section: Some("NAVIGATE"),
    },
    KeyHelp {
        keys: "space",
        effect: "fold / open a Crypt, worktree, lineage",
        section: None,
    },
    KeyHelp {
        keys: ".",
        effect: "hide / show Dead agents",
        section: None,
    },
    KeyHelp {
        keys: "z",
        effect: "zoom to the whole tab, and back",
        section: None,
    },
    KeyHelp {
        keys: "i",
        effect: "git facts (project, worktree or Card)",
        section: None,
    },
    KeyHelp {
        keys: "I",
        effect: "every fact of the selected agent",
        section: None,
    },
    KeyHelp {
        keys: "enter",
        effect: "Jump to it — go to the agent",
        section: Some("GO TO IT"),
    },
    KeyHelp {
        keys: "enter",
        effect: "on a worktree: go there or pick one",
        section: None,
    },
    KeyHelp {
        keys: "backspace / c",
        effect: "come here: Call, or Resurrect if Dead",
        section: Some("BRING IT HERE, SEND IT AWAY"),
    },
    KeyHelp {
        keys: "p",
        effect: "pick the Portal",
        section: None,
    },
    KeyHelp {
        keys: "t",
        effect: "send it to a new tab, and go along",
        section: None,
    },
    KeyHelp {
        keys: "w",
        effect: "send it to a new window, and go along",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+t",
        effect: "cast it at a pane",
        section: None,
    },
    KeyHelp {
        keys: "s",
        effect: "Summon a new Session — on a worktree, with it",
        section: Some("AGENTS"),
    },
    KeyHelp {
        keys: "r",
        effect: "Rename",
        section: None,
    },
    KeyHelp {
        keys: "b",
        effect: "Bury (u to undo)",
        section: None,
    },
    KeyHelp {
        keys: "x",
        effect: "Slay (asks first)",
        section: None,
    },
    KeyHelp {
        keys: "u",
        effect: "undo the last Bury or project hide",
        section: None,
    },
    KeyHelp {
        keys: "n",
        effect: "a new worktree from a name, then Summon there",
        section: Some("WORKTREES AND PROJECTS"),
    },
    KeyHelp {
        keys: "d",
        effect: "on a worktree: tear it down — asks first, no undo",
        section: None,
    },
    KeyHelp {
        keys: "R",
        effect: "on a Crypt: sweep its worktrees — check, then tear down, asks first",
        section: None,
    },
    KeyHelp {
        keys: "P",
        effect: "prune registrations",
        section: None,
    },
    KeyHelp {
        keys: "space",
        effect: "in the dialog: tick / untick the branch",
        section: None,
    },
    KeyHelp {
        keys: "h",
        effect: "on a Crypt header: hide the project",
        section: None,
    },
    KeyHelp {
        keys: "f",
        effect: "Finder: every Session, any standing",
        section: Some("FINDER"),
    },
    KeyHelp {
        keys: "shift+F",
        effect: "Finder, scoped to this Crypt",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+u",
        effect: "in the Finder: unhide a project",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+o",
        effect: "in the Finder: every fact of the row",
        section: None,
    },
    KeyHelp {
        keys: "click",
        effect: "on an arrow: fold; else select; again: arm; again: as enter",
        section: Some("MOUSE"),
    },
    KeyHelp {
        keys: "right-click / ctrl+click",
        effect: "select, then come here",
        section: None,
    },
    KeyHelp {
        keys: "right-click armed",
        effect: "unarm, keep it selected",
        section: None,
    },
    KeyHelp {
        keys: "S",
        effect: "open the Spellbook",
        section: Some("MORE"),
    },
    KeyHelp {
        keys: "0-9",
        effect: "cast the Spell with that key (1-9; bound ones below)",
        section: None,
    },
    KeyHelp {
        keys: "!",
        effect: "notices",
        section: None,
    },
    KeyHelp {
        keys: "?",
        effect: "this list",
        section: None,
    },
    KeyHelp {
        keys: "esc",
        effect: "close, or clear the message",
        section: None,
    },
    KeyHelp {
        keys: "q",
        effect: "leave agentlemancer",
        section: None,
    },
];

/// [`KEY_HELP`], in `words` — `KEY_HELP` is the necromancer table, unchanged.
///
/// One entry per [`KEY_HELP`] entry, in the same order, with the same `keys` and `section` —
/// only `effect` differs. `the_plain_key_map_has_the_same_shape_as_the_necromancer_one`
/// (`crates/agentlemancer-ui/tests/lexicon.rs`) holds the two tables to that shape, so a key added
/// to one and forgotten in the other fails a test rather than silently teaching a stale key map.
#[must_use]
pub const fn key_help(words: Words) -> &'static [KeyHelp] {
    match words {
        Words::Necromancer => KEY_HELP,
        Words::Plain => KEY_HELP_PLAIN,
    }
}

/// One entry of the key map as `?` draws it (ADR-0058): an ordinary key, a Spell's digit with its
/// mark and name, or the one line that says the spells folder could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpEntry {
    /// An ordinary key of [`key_help`]; its strings are `'static`.
    Key(&'static KeyHelp),
    /// A bound digit.
    Spell(SpellHelp),
    /// H4: the folder could not be listed, drawn under `NUMBER KEYS` instead of any Spell entry.
    Unreadable(String),
}

/// A bound digit in the key map. Runtime text, so owned: no runtime string is given a static lifetime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellHelp {
    /// The digit.
    pub key: SpellKey,
    /// What the slot draws; `None` for a digit claimed twice (a blank slot).
    pub mark: Option<SpellMark>,
    /// The Spell's name (inert), or H3's words for a digit claimed twice.
    pub name: String,
    /// What follows the name: H2's tail for a Spell that cannot be cast, H3's for a claim made twice.
    pub note: Option<String>,
}

/// The heading of the Spell section of the key map (vocabulary-neutral, like every heading).
pub const NUMBER_KEYS_HEADING: &str = "NUMBER KEYS";

/// The key map `?` draws: [`key_help`], then — when the catalog binds a digit, or its folder is unreadable —
/// one entry per bound digit in digit order. Paint and scroll both read this one value, so no digit is
/// listed that the catalog does not bind.
#[must_use]
pub fn key_map(words: Words, catalog: Option<&SpellCatalog>) -> Vec<HelpEntry> {
    let mut map: Vec<HelpEntry> = key_help(words).iter().map(HelpEntry::Key).collect();
    let Some(catalog) = catalog else {
        return map;
    };
    if let FolderObservation::Unreadable(_) = catalog.folder() {
        let spells = match words {
            Words::Necromancer => "spells",
            Words::Plain => "scripts",
        };
        map.push(HelpEntry::Unreadable(format!(
            "the {spells} folder could not be read — S says why"
        )));
        return map;
    }
    let neither = match words {
        Words::Necromancer => "cast",
        Words::Plain => "sent",
    };
    for (key, binding) in catalog.bound_keys() {
        match binding {
            KeyBinding::Unbound => {}
            KeyBinding::One(id) => {
                let Some(file) = catalog.files.get(&id) else {
                    continue;
                };
                let name = file
                    .name
                    .as_ref()
                    .map_or_else(|| file.file.clone(), |name| name.as_str().to_owned());
                let note = file.fatal().then(|| match words {
                    Words::Necromancer => "cannot be cast; S shows why".to_owned(),
                    Words::Plain => "can't be sent; S shows why".to_owned(),
                });
                map.push(HelpEntry::Spell(SpellHelp {
                    key,
                    mark: Some(file.mark()),
                    name: InertText::from_untrusted(&name).as_str().to_owned(),
                    note,
                }));
            }
            KeyBinding::Claimed(ids) => {
                let files: Vec<String> = ids
                    .iter()
                    .filter_map(|id| catalog.files.get(id))
                    .map(|file| InertText::from_untrusted(&file.file).as_str().to_owned())
                    .collect();
                map.push(HelpEntry::Spell(SpellHelp {
                    key,
                    mark: None,
                    name: format!("claimed by {}", files.join(", ")),
                    note: Some(format!("neither is {neither}")),
                }));
            }
        }
    }
    map
}

/// The plain-vocabulary key map — see [`key_help`].
const KEY_HELP_PLAIN: &[KeyHelp] = &[
    KeyHelp {
        keys: "j / k",
        effect: "select next / previous",
        section: Some("NAVIGATE"),
    },
    KeyHelp {
        keys: "space",
        effect: "fold / open a project, worktree, older sessions",
        section: None,
    },
    KeyHelp {
        keys: ".",
        effect: "hide / show Dead agents",
        section: None,
    },
    KeyHelp {
        keys: "z",
        effect: "zoom to the whole tab, and back",
        section: None,
    },
    KeyHelp {
        keys: "i",
        effect: "git facts (project, worktree or row)",
        section: None,
    },
    KeyHelp {
        keys: "I",
        effect: "every fact of the selected agent",
        section: None,
    },
    KeyHelp {
        keys: "enter",
        effect: "go to the agent",
        section: Some("GO TO IT"),
    },
    KeyHelp {
        keys: "enter",
        effect: "on a worktree: go there or pick one",
        section: None,
    },
    KeyHelp {
        keys: "backspace / c",
        effect: "bring it here, or resume it if Dead",
        section: Some("BRING IT HERE, SEND IT AWAY"),
    },
    KeyHelp {
        keys: "p",
        effect: "pick the landing pane",
        section: None,
    },
    KeyHelp {
        keys: "t",
        effect: "send it to a new tab, and go along",
        section: None,
    },
    KeyHelp {
        keys: "w",
        effect: "send it to a new window, and go along",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+t",
        effect: "send it to a pane",
        section: None,
    },
    KeyHelp {
        keys: "s",
        effect: "start a new session — on a worktree, with it",
        section: Some("AGENTS"),
    },
    KeyHelp {
        keys: "r",
        effect: "Rename",
        section: None,
    },
    KeyHelp {
        keys: "b",
        effect: "hide it (u to undo)",
        section: None,
    },
    KeyHelp {
        keys: "x",
        effect: "quit the agent (asks first)",
        section: None,
    },
    KeyHelp {
        keys: "u",
        effect: "undo the last hide",
        section: None,
    },
    KeyHelp {
        keys: "n",
        effect: "a new worktree from a name, then start there",
        section: Some("WORKTREES AND PROJECTS"),
    },
    KeyHelp {
        keys: "d",
        effect: "on a worktree: delete it — asks first, no undo",
        section: None,
    },
    KeyHelp {
        keys: "R",
        effect: "on a project: sweep its worktrees — check, then delete, asks first",
        section: None,
    },
    KeyHelp {
        keys: "P",
        effect: "prune registrations",
        section: None,
    },
    KeyHelp {
        keys: "space",
        effect: "in the dialog: tick / untick the branch",
        section: None,
    },
    KeyHelp {
        keys: "h",
        effect: "on a folder header: hide the project",
        section: None,
    },
    KeyHelp {
        keys: "f",
        effect: "search: every session, shown or hidden",
        section: Some("FINDER"),
    },
    KeyHelp {
        keys: "shift+F",
        effect: "search, scoped to this folder",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+u",
        effect: "in the search: unhide a project",
        section: None,
    },
    KeyHelp {
        keys: "ctrl+o",
        effect: "in the search: every fact of the row",
        section: None,
    },
    KeyHelp {
        keys: "click",
        effect: "on an arrow: fold; else select; again: pick; again: as enter",
        section: Some("MOUSE"),
    },
    KeyHelp {
        keys: "right-click / ctrl+click",
        effect: "select, then bring it here",
        section: None,
    },
    KeyHelp {
        keys: "right-click armed",
        effect: "unpick, keep it selected",
        section: None,
    },
    KeyHelp {
        keys: "S",
        effect: "open Scripts",
        section: Some("MORE"),
    },
    KeyHelp {
        keys: "0-9",
        effect: "send the script with that key (1-9; bound ones below)",
        section: None,
    },
    KeyHelp {
        keys: "!",
        effect: "notices",
        section: None,
    },
    KeyHelp {
        keys: "?",
        effect: "this list",
        section: None,
    },
    KeyHelp {
        keys: "esc",
        effect: "close, or clear the message",
        section: None,
    },
    KeyHelp {
        keys: "q",
        effect: "leave agentlemancer",
        section: None,
    },
];

/// Turns one keystroke into an outcome, against this frame's view.
///
/// Pure: the only thing it mutates is `ui`. Total: every [`KeyEvent`] — including ones with
/// modifier combinations nothing binds, and including keys arriving while the selection names a
/// row that no longer exists — produces an outcome and never panics.
///
/// Invariants the tests hold it to:
///
/// - Never emits an [`Intent`] naming a Card that is not a row in this frame (`plan` would
///   refuse it as `UnknownCard`, but emitting it at all would mean the UI acted on something the
///   user could not see).
/// - Never emits `Intent::Slay { confirmed: true }` or `Intent::Resurrect { confirmed: true, .. }`
///   from a keystroke — `true` only ever comes from re-emitting a [`Confirmation`] the shell
///   armed. `Intent::Bury` has no `confirmed` field to violate this on (`ADR-0020`, D1/D2: Bury
///   stopped asking for confirmation entirely — corrected here, `F20-I4`, from a stale mention
///   of the pre-arc shape that survived the removal).
/// - With no selection, the first navigation key selects the first row and emits nothing.
/// - An open overlay consumes every key except `ctrl+c`.
///
/// Judges the key against the **current** state's frame: the frame [`UiState::set_frame_size`]
/// last recorded (the shell records the terminal's size as it reports it now, before each input),
/// laid out once here from the current selection, overlay and notices (R22: every consumer
/// computes the same pure [`crate::render::frame_layout`] for the same state). A key never acts
/// on a row that is not on screen in that frame.
///
/// **A key retires a flash the user saw while a Card is armed** (Arc 17 follow-up,
/// `UiState::retire_seen_flash`): the footer's armed clause gives way to a flash raised after the
/// arming only until the next key or click, so the arming is never hidden for longer than that.
#[must_use]
pub fn handle_key(key: KeyEvent, ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    // The first statement: before the first gather there is no world to act on (ADR-0054).
    if startup_held(ui) && matches!(ui.overlay(), Overlay::None) {
        return held_key(key, ui, view);
    }
    let raised_before = ui.flashes_raised();
    let frame = sized_frame(ui, view);
    let outcome = handle_key_in(key, ui, view, frame.as_ref());
    ui.retire_seen_flash(raised_before);
    outcome
}

/// Whether the immersive title screen is up: the first gather has not been accepted, so the list
/// holds no world to act on (`ADR-0054`). Plain keeps today's startup.
fn startup_held(ui: &UiState) -> bool {
    ui.immersive() && ui.waiting_for_first_snapshot()
}

/// A key while the title screen is up — an **allowlist** of what has no world effect: `q` and
/// `ctrl-c` quit, `?` opens help, `esc` and the navigation keys do nothing (no row exists). Every
/// other key, with any modifier, says `Still reading Sessions` and changes nothing else: nothing
/// is selected, armed, folded, put in sweep, opened or emitted.
fn held_key(key: KeyEvent, ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    let bare = key.modifiers.is_empty();
    match key.code {
        KeyCode::Char('c') if key.modifiers == KeyModifiers::CONTROL => KeyOutcome::Quit,
        KeyCode::Char('?') if bare || key.modifiers == KeyModifiers::SHIFT => {
            ui.open_overlay(Overlay::Help);
            KeyOutcome::Handled
        }
        KeyCode::Char('q') if bare => handle_key_in(key, ui, view, None),
        KeyCode::Char('j' | 'k')
        | KeyCode::Esc
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Up
        | KeyCode::Down
        | KeyCode::Home
        | KeyCode::End
        | KeyCode::PageUp
        | KeyCode::PageDown
            if bare =>
        {
            KeyOutcome::Handled
        }
        _ => {
            ui.flash_still_reading();
            KeyOutcome::Handled
        }
    }
}

/// The frame [`UiState::frame_size`] names, laid out once from the current state — the one
/// geometry a key or helper is judged against. `None` when no size was ever recorded (a harness
/// that never draws): every row this tick then counts as on screen.
fn sized_frame(ui: &UiState, view: &UiView<'_>) -> Option<FrameLayout> {
    ui.frame_size().map(|(width, height)| {
        crate::render::frame_layout(view, ui, Rect::new(0, 0, width, height))
    })
}

/// [`handle_key`] judged against `frame`, the current state's one geometry (R22). The
/// list's on-screen gate, the info overlay's scroll bound and the Summon folder all read it;
/// nothing recomputes a footer, a height or a row's place. `None`: no frame was ever sized, every
/// row counts as on screen.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per overlay, as the dispatch always was"
)]
fn handle_key_in(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> KeyOutcome {
    // The one universal binding: a modal must never be able to trap the user.
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return KeyOutcome::Quit;
    }
    // A key disarms an armed Spell, and does what it does today afterwards; a bare `esc` only disarms
    // (ADR-0058, D-13: with a Card armed too, the first `esc` takes the Spell off).
    if ui.spell_arming().is_some() {
        ui.disarm_spell();
        if key.code == KeyCode::Esc && key.modifiers.is_empty() {
            return KeyOutcome::Handled;
        }
    }

    // Captured before dispatch: the arming rule below asks which *surface* the key hit, not
    // which overlay the handler left open.
    let on_bare_sidebar = matches!(ui.overlay(), Overlay::None);
    let outcome = match ui.overlay().clone() {
        Overlay::None if ui.sweep().is_some() => handle_sweep(key, ui, view, frame),
        Overlay::None => handle_list(key, ui, view, frame),
        Overlay::Finder {
            query,
            selected,
            scope,
        } => handle_finder(key, ui, view, query, selected, scope),
        Overlay::Rename {
            card,
            current,
            input,
        } => handle_rename(key, ui, card, current, input),
        Overlay::Summon {
            folder,
            harness,
            landing,
        } => handle_summon(key, ui, view, (folder, harness, landing)),
        Overlay::Spellbook(state) => {
            let mut state = *state;
            let transcript_lines = state
                .transcript
                .as_ref()
                .map_or(0, |transcript| transcript.lines().len());
            let viewport_height = state.viewport_height;
            state.width = ui.frame_size().map_or(0, |(width, _)| width);
            let running = match ui.spell_footer() {
                crate::spellbook::SpellFooter::Running(name)
                | crate::spellbook::SpellFooter::Checking(name)
                | crate::spellbook::SpellFooter::Answering { name, .. }
                | crate::spellbook::SpellFooter::Observing { name, .. }
                | crate::spellbook::SpellFooter::Focusing { name, .. }
                | crate::spellbook::SpellFooter::Step { name, .. } => Some(name.clone()),
                crate::spellbook::SpellFooter::None
                | crate::spellbook::SpellFooter::Settled { .. }
                | crate::spellbook::SpellFooter::Completed { .. } => None,
            };
            match crate::spellbook::handle_spellbook_key(
                Some(&mut state),
                key,
                running.as_ref(),
                transcript_lines,
                viewport_height,
            ) {
                crate::spellbook::SpellbookAction::Ignored => KeyOutcome::Ignored,
                crate::spellbook::SpellbookAction::Handled => {
                    ui.open_spellbook(state);
                    KeyOutcome::Handled
                }
                crate::spellbook::SpellbookAction::Close => {
                    ui.close_overlay();
                    KeyOutcome::Handled
                }
                crate::spellbook::SpellbookAction::Quit => KeyOutcome::Quit,
                crate::spellbook::SpellbookAction::DigitFeedback(feedback) => {
                    ui.flash_digit(&feedback);
                    KeyOutcome::Handled
                }
                action => KeyOutcome::Spellbook(action),
            }
        }
        Overlay::Confirm(confirmation) => scroll_page(key, ui, view, frame)
            .unwrap_or_else(|| handle_confirm(key, ui, &confirmation)),
        Overlay::ForceRemove {
            offer,
            input,
            mismatch: _,
        } => handle_force_remove(key, ui, view, frame, (offer, input)),
        Overlay::Prune { stage, .. } => handle_prune(key, ui, view, frame, stage),
        Overlay::PortalPicker { selected } => handle_portal_picker(key, ui, view, selected),
        Overlay::Notices | Overlay::Help => {
            scroll_page(key, ui, view, frame).unwrap_or_else(|| handle_read_only_overlay(key, ui))
        }
        Overlay::Info {
            subject,
            scroll,
            back,
        } => handle_info(key, ui, view, (subject, scroll, back), frame),
        Overlay::GoToPicker { chamber, selected } => {
            handle_go_picker(key, ui, view, chamber, selected)
        }
        Overlay::NewWorktree {
            crypt,
            project,
            input,
            stage,
        } => handle_new_worktree(key, ui, (crypt, project, input), &stage),
        Overlay::LandingPicker {
            chamber,
            harness,
            title,
            selected,
        } => handle_landing_picker(key, ui, view, (chamber, harness, title), selected),
    };

    // D2: a **bare-sidebar** gesture that actually emits an `Intent` disarms first — the arming
    // belongs to the two-click gesture (Card, then pane), not to a Jump or a Bury, and
    // a stale arming must never ride behind an unrelated action. Structural rather than
    // remembered: there is no per-key site that has to call `disarm` and could forget to. The
    // Finder's own `Act`s are untouched — its arming is `ADR-0017`'s, cleared by `settle_cast` on
    // the outcome, and a Finder rebuild must survive its own keystrokes.
    if on_bare_sidebar
        && (matches!(outcome, KeyOutcome::Act(_))
            || matches!(
                outcome,
                KeyOutcome::Spellbook(crate::spellbook::SpellbookAction::CastKey { .. })
            ))
    {
        ui.disarm();
    }
    outcome
}

/// Whether this keystroke **changes what the Finder's query selects** — the gate the shell
/// publishes enrichment on (`ADR-0016`).
///
/// Exactly the keys that edit the query line: a plain printable character, and `backspace` (which
/// deletes a character, or on an empty query drops the scope — both change the row set). Nothing
/// else, and deliberately **not** `↑`/`↓`: the rule is that a probe answered a tick late
/// must never reorder results *under the user's caret*, and a navigation key is precisely the
/// moment the caret is being aimed. Publishing there would let a probe move the row a user was
/// stepping onto, which is the whole defect the seam exists to prevent.
///
/// `ctrl-s` is left out on purpose too, even though it visibly reorders: it reorders by the
/// **user's own instruction**, and folding a silent fact-change into that keystroke would make the
/// toggle look like it had done something it did not do.
///
/// `tab` and `→` join the list (`ADR-0018`): accepting a ghost appends to the query, which is the
/// same edit typing those characters would have made. They answer `true` **unconditionally**, even
/// when there was no ghost to accept and the query is therefore unchanged — exactly as `backspace`
/// has always answered `true` on an empty query with no scope to drop. This function is asked
/// before the keystroke is handled and answers what a key *means*, not what it turned out to do;
/// splitting that would mean handing it the query as well as the key.
///
/// Lives here, in the crate that owns the key map, so the shell never has to know which keys mean
/// what — it asks.
#[must_use]
pub fn mutates_finder_query(key: KeyEvent) -> bool {
    match key.code {
        KeyCode::Char(_) => is_plain(key.modifiers),
        KeyCode::Backspace | KeyCode::Tab | KeyCode::Right => is_bare(key.modifiers),
        _ => false,
    }
}

/// Whether `modifiers` carries nothing but (optionally) shift — the "plain character" test a
/// `KeyCode::Char` binding requires, so `ctrl+r` and `alt+r` never read as `r`.
///
/// Shift is tolerated for `Char` codes *only* because shift is already expressed in the character
/// itself (`'R'` vs `'r'`): terminals disagree about whether they also set the flag, and a CSI-u
/// terminal's base key plus Shift is turned into the typed letter at the input boundary
/// ([`crate::terminal::key_as_typed`], issue #11). Non-`Char` keys have no such spelling, so they
/// use [`is_bare`] instead.
fn is_plain(modifiers: KeyModifiers) -> bool {
    modifiers.difference(KeyModifiers::SHIFT).is_empty()
}

/// Whether `modifiers` is exactly "no modifier at all" — the arm every non-`Char` binding
/// requires, so `ctrl+↓` is not navigation and `alt+enter` is not Jump. An unbound combination is
/// [`KeyOutcome::Ignored`], never quietly treated as the unmodified key.
fn is_bare(modifiers: KeyModifiers) -> bool {
    modifiers.is_empty()
}

/// Whether `modifiers` is exactly control and nothing else — the Finder's `ctrl-s` (sort) and
/// `ctrl-t` (arm), and nothing else today. Deliberately *not* tolerant of shift: `ctrl+shift+s` is
/// a chord agentlemancer does not define, and an undefined chord must do nothing at all rather than the
/// nearest thing it does define.
fn is_control(modifiers: KeyModifiers) -> bool {
    modifiers == KeyModifiers::CONTROL
}

/// The rows a key may act on: those the list draws whole in `frame`, the frame the user is looking
/// at ([`FrameLayout::list_rows`], R22) — so a selected row the viewport cannot fit whole
/// (a pane shorter than its lines in [`ListLayout::heights`](crate::render::ListLayout::heights),
/// a terminal that shrank under it) accepts no Bury, Slay, rename, arming or any other action
/// until navigation brings it back on screen. With no frame
/// (a harness that never draws) there is no viewport to check against, so every row this tick
/// counts.
fn on_screen_rows(frame: Option<&FrameLayout>, all_rows: &[Row]) -> Vec<Row> {
    match frame {
        Some(frame) => frame.list_rows.clone(),
        None => all_rows.to_vec(),
    }
}

/// Whether the current selection names one of `on_screen` ([`on_screen_rows`]).
fn selection_is_on_screen(on_screen: &[Row], selection: &Selection) -> bool {
    on_screen.iter().any(|row| row.is_selected_by(selection))
}

/// The selected Card, but only when its selected row — in a section or under its worktree — is
/// on screen ([`on_screen_rows`]): the gate every card-targeted action key passes through, so a
/// stale, hidden or scrolled-off selection never reaches an `Intent`. `None` covers "nothing is
/// selected", "a header or a worktree row is selected", and "the row is hidden, gone or not
/// drawn whole".
///
/// A [`Row::FoldedCard`] counts: it is on screen, the user selected it, and refusing to act on it
/// would be the sidebar pretending a row it drew is not there (`ADR-0012`). A Card hidden *inside*
/// a closed fold is not a row at all and correctly fails this gate.
fn selected_on_screen_card(ui: &UiState, all_rows: &[Row]) -> Option<CardId> {
    let selection = ui.selection()?;
    let card = selection.card()?;
    selection_is_on_screen(all_rows, selection).then(|| card.clone())
}

/// The Crypt a Card is placed in this tick, by `Derived`'s own placement — used to resolve a
/// Card selection into the Crypt `space` or `s` acts on.
fn group_for_card<'a>(view: &UiView<'a>, card: &CardId) -> Option<&'a CryptId> {
    view.derived
        .crypts
        .iter()
        .find(|crypt| crypt.cards.contains(card))
        .map(|crypt| &crypt.id)
}

/// The Crypt the selected row belongs to, when that row is on screen: the header itself, a
/// worktree row's project, or a Card's project.
fn selected_group(ui: &UiState, view: &UiView<'_>, all_rows: &[Row]) -> Option<CryptId> {
    let selection = ui.selection()?;
    if !selection_is_on_screen(all_rows, selection) {
        return None;
    }
    match selection {
        Selection::Crypt(group) => Some(group.clone()),
        Selection::Chamber(chamber) => {
            find_chamber(view.derived, chamber).map(|(crypt, _)| crypt.id.clone())
        }
        Selection::Card(card) | Selection::Attention(card, _) => {
            group_for_card(view, card).cloned()
        }
    }
}

/// The worktree the selected row is or sits under, when that row is on screen — a worktree row
/// itself, or a Card's worktree (a folded ancestor's is its head's when no worktree lists it).
fn selected_chamber(ui: &UiState, view: &UiView<'_>, all_rows: &[Row]) -> Option<ChamberId> {
    let selection = ui.selection()?;
    let row = all_rows.iter().find(|row| row.is_selected_by(selection))?;
    match row {
        Row::ChamberRow { chamber, .. } => Some(chamber.clone()),
        Row::Card { card } | Row::AttentionCard { card, .. } => {
            chamber_of_card(view.derived, card).map(|(_, chamber)| chamber.id.clone())
        }
        Row::FoldedCard { card, head } => chamber_of_card(view.derived, card)
            .or_else(|| chamber_of_card(view.derived, head))
            .map(|(_, chamber)| chamber.id.clone()),
        Row::SectionHeader { .. } | Row::Divider | Row::CryptHeader { .. } => None,
    }
}

/// One step of a one-at-a-time move: forward (down/next) or backward (up/previous). Kept as an
/// enum rather than a signed delta so stepping stays in `usize` throughout — no cast can wrap or
/// lose a sign.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Forward,
    Backward,
}

/// `index` moved one `Step` within `[0, len)`, or `None` at an edge.
fn stepped_index(index: usize, len: usize, step: Step) -> Option<usize> {
    let moved = match step {
        Step::Forward => index.checked_add(1),
        Step::Backward => index.checked_sub(1),
    }?;
    (moved < len).then_some(moved)
}

/// Moves `ui`'s selection one `Step`, or re-anchors to the first row when there is no current
/// selection or the current one no longer names a row.
///
/// A [`Row::SectionHeader`] is on screen but never a [`Selection`]: landing on one steps again in
/// the same direction, exactly as if the header were not drawn at all, until a selectable row is
/// found or the list runs out (`KeyOutcome::Ignored`, the same answer an ordinary edge gives).
fn navigate(all_rows: &[Row], ui: &mut UiState, step: Step) -> KeyOutcome {
    if all_rows.is_empty() {
        return KeyOutcome::Ignored;
    }
    let current_index = ui.selection().and_then(|selection| {
        all_rows
            .iter()
            .position(|row| row.is_selected_by(selection))
    });
    // With no prior selection every press lands on the first selectable row from the top,
    // whichever key was pressed — the base case `navigate` always had.
    let scan_step = if current_index.is_some() {
        step
    } else {
        Step::Forward
    };
    let mut next_index = match current_index {
        None => 0,
        Some(index) => match stepped_index(index, all_rows.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    loop {
        if let Some(selection) = all_rows[next_index].selection() {
            ui.select(selection);
            return KeyOutcome::Handled;
        }
        next_index = match stepped_index(next_index, all_rows.len(), scan_step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        };
    }
}

/// Emits the absolute [`Intent::SetFold`] that toggles `fold` (Rule F: the UI states the fold it
/// wants, computed from the very `TrackingState` this frame rendered, never a toggle `plan`
/// interprets — so re-sending after a reload cannot flip it the wrong way).
fn toggle_fold(view: &UiView<'_>, fold: Fold) -> KeyOutcome {
    let folded = !view.tracking.is_folded(&fold);
    KeyOutcome::Act(Intent::SetFold { fold, folded })
}

/// `.`: hide or show every Dead agent in the list ([`DeadAgents`], `ADR-0035`'s 2026-10-18 note,
/// moved from `d` by its 2026-11-10 note).
///
/// A view choice, not an [`Intent`]: nothing is persisted and `plan` has nothing to decide. A
/// selected row the change hides moves to the row `j` would have selected from it
/// ([`UiState::step_off_vanished`]), and the flash says which way the list now reads — the header
/// line counts what is hidden, but a toggle with no Dead agent to hide would otherwise change
/// nothing on screen.
fn toggle_dead(ui: &mut UiState, view: &UiView<'_>, all_rows: &[Row]) -> KeyOutcome {
    let dead = ui.dead_agents().toggled();
    ui.set_dead_agents(dead);
    ui.step_off_vanished(all_rows, &ui.list_rows(view));
    let label = crate::theme::state_label_in(CardState::Dead, ui.words());
    let (full, compact) = match dead {
        DeadAgents::Shown => (
            format!("{label} agents shown — press . to hide them"),
            format!("{label} shown (.)"),
        ),
        DeadAgents::Hidden => (
            format!("{label} agents hidden — press . to show them"),
            format!("{label} hidden (.)"),
        ),
    };
    ui.report(ActionOutcome::Done {
        summary: FooterMessage::tiered(full, compact),
    });
    KeyOutcome::Handled
}

/// `enter`: toggle a header, go to a worktree row (`ADR-0031`), or Jump to a Card that is on
/// screen — state-blind, always Jump, even on a Dead Card or one in the Shadowrealm, which `plan`
/// refuses honestly rather than this key quietly meaning something else depending on state
/// (`enter_intent_for`, `ADR-0005`).
fn activate_selected(ui: &mut UiState, view: &UiView<'_>, all_rows: &[Row]) -> KeyOutcome {
    match ui.selection().cloned() {
        // A header acts only while the list draws it (slice5-r2 F-2), like every other target.
        Some(selection @ Selection::Crypt(_)) if !selection_is_on_screen(all_rows, &selection) => {
            KeyOutcome::Ignored
        }
        Some(Selection::Crypt(group)) => toggle_fold(view, Fold::Crypt(group)),
        Some(selection @ Selection::Chamber(_)) => {
            let on_screen = selection_is_on_screen(all_rows, &selection);
            match selection {
                Selection::Chamber(chamber) if on_screen => go_to_chamber(ui, view, chamber),
                Selection::Chamber(_)
                | Selection::Crypt(_)
                | Selection::Card(_)
                | Selection::Attention(..) => KeyOutcome::Ignored,
            }
        }
        Some(Selection::Card(_) | Selection::Attention(..)) | None => {
            match selected_on_screen_card(ui, all_rows) {
                // `enter` on a Card reads it (`ADR-0041`), whatever the Jump then does.
                Some(card) => {
                    ui.read(&card);
                    KeyOutcome::Act(enter_intent_for(card))
                }
                None => KeyOutcome::Ignored,
            }
        }
    }
}

/// Going to a worktree row (`ADR-0031` "Go to worktree"), decided from the `Derived` on screen
/// and always sent as an **explicit** choice (F-14): no place opens a new tab at its folder, one
/// place is that pane (activated, or Called when parked — `plan`'s call), two or more open the
/// go-to picker with the most recently focused place preselected ([`ranked_place`]), else the
/// first in (window, tab, pane) order. `plan` revalidates whatever is sent against its own tick.
fn go_to_chamber(ui: &mut UiState, view: &UiView<'_>, chamber: ChamberId) -> KeyOutcome {
    let Some((_, found)) = find_chamber(view.derived, &chamber) else {
        return KeyOutcome::Ignored;
    };
    match found.places.as_slice() {
        [] => KeyOutcome::Act(Intent::GoToChamber {
            chamber,
            choice: GoChoice::NewTab,
        }),
        [only] => KeyOutcome::Act(Intent::GoToChamber {
            chamber,
            choice: GoChoice::Place(only.pane.pane()),
        }),
        [first, ..] => {
            let pane = ranked_place(found, ui).unwrap_or_else(|| first.pane.pane());
            ui.open_overlay(Overlay::GoToPicker {
                chamber,
                selected: GoChoice::Place(pane),
            });
            KeyOutcome::Handled
        }
    }
}

/// Every key binding while the go-to picker is open: `j`/`k`/`↑`/`↓` move over this frame's
/// choices ([`go_choices`]), `enter` sends the highlighted one, `esc` closes.
///
/// `enter` sends the highlighted choice **as it is**, even when this frame no longer draws the
/// worktree or no longer lists the place: the choice was the user's, and `plan` refuses a stale one
/// honestly (`UnknownChamber`, `PlaceGone`, r5 F-5) rather than this crate quietly substituting
/// another.
fn handle_go_picker(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    chamber: ChamberId,
    selected: GoChoice,
) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    let step = match key.code {
        KeyCode::Char('j') if plain => Step::Forward,
        KeyCode::Down if bare => Step::Forward,
        KeyCode::Char('k') if plain => Step::Backward,
        KeyCode::Up if bare => Step::Backward,
        KeyCode::Enter if bare => {
            ui.close_overlay();
            return KeyOutcome::Act(Intent::GoToChamber {
                chamber,
                choice: selected,
            });
        }
        KeyCode::Esc if bare => {
            ui.close_overlay();
            return KeyOutcome::Handled;
        }
        _ => return KeyOutcome::Ignored,
    };
    step_go_selection(ui, view, chamber, selected, step)
}

/// `↑`/`↓`/`j`/`k` (and the wheel) inside the go-to picker: moves the highlight over this frame's
/// choices, ignored at either end or when the worktree is no longer drawn. A highlight this frame
/// no longer lists re-anchors to the first choice.
fn step_go_selection(
    ui: &mut UiState,
    view: &UiView<'_>,
    chamber: ChamberId,
    selected: GoChoice,
    step: Step,
) -> KeyOutcome {
    let Some((_, found)) = find_chamber(view.derived, &chamber) else {
        return KeyOutcome::Ignored;
    };
    let choices = go_choices(found);
    let next = match choices.iter().position(|choice| *choice == selected) {
        None => 0,
        Some(index) => match stepped_index(index, choices.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    ui.open_overlay(Overlay::GoToPicker {
        chamber,
        selected: choices[next],
    });
    KeyOutcome::Handled
}

/// The `Intent` `enter` (and a left click on the Card that is already armed) emits for an
/// on-screen Card: [`Intent::Jump`], whatever the Card's state is.
///
/// **One gesture, one sentence.** `enter` used to Resurrect a Dead Card, and the reversal is a
/// user decision on the record (`ADR-0004`'s 2026-08-08 amendment, `ADR-0005`): "I go to the
/// agent" and "start it here" are two different intentions, the come-here gesture already covers
/// the second, and a key that quietly means the other thing depending on state is a key you
/// cannot trust. On a Dead Card `plan` now answers
/// [`CardIsDead`](agentlemancer_core::plan::RefusalReason::CardIsDead), whose remedy names Resurrect;
/// on a Card in the Shadowrealm it answers
/// [`JumpIntoShadowrealm`](agentlemancer_core::plan::RefusalReason::JumpIntoShadowrealm), whose remedy
/// names come-here. Both refusals teach once and then simply shake (`ADR-0005`).
///
/// Deliberately state-blind, so there is nothing here for a new [`CardState`] to fall through.
const fn enter_intent_for(card: CardId) -> Intent {
    Intent::Jump { card }
}

/// Where a come-here arrival lands *by default*: appended at the right edge of the necromancer's
/// own tab, full height (ADR-0004) — or, when the user has set `arrivals.mode = "portal"`,
/// rotated through the designated Portal instead (`ADR-0005`).
///
/// The UI names the *default arrival* and nothing more: which of the two it turns out to be is
/// the shell's reading of `config.toml`, made once in `agentlemancer::execute`. This crate must not
/// know — a UI that branched on the arrival mode would be a second place for that policy to live.
/// Named once here so `backspace`, `c`, a right click, and the Summon overlay's `enter` cannot
/// drift into disagreeing about what "here" means.
const DEFAULT_PLACEMENT: Placement = Placement::SplitRight;

/// This frame's state for `card`, or `None` when `derived.cards` holds no `Card` for an id the
/// rows nonetheless named — the "cannot happen, but `reconcile` promises rather than guarantees"
/// case the renderer documents too.
fn card_state(view: &UiView<'_>, card: &CardId) -> Option<CardState> {
    view.derived
        .cards
        .iter()
        .find(|c| c.id == *card)
        .map(|c| c.state)
}

/// The `Intent` an *arrival* key (`c`, `t`, `w`, a right click) emits for an on-screen Card:
/// [`Intent::Call`] for a living Card, [`Intent::Resurrect`] for a Dead one — both landing at
/// `placement`.
///
/// The state decides the verb and the key decides the place, which is the whole binding scheme
/// (see the module docs). Matched exhaustively on [`CardState`], like [`enter_intent_for`]: a new
/// state must fail to compile here rather than fall through into whichever verb was listed last.
///
/// `None` — no `Card` in `derived.cards` for an id the rows named — keeps the living answer,
/// `Call`, for the same reason `enter_intent_for` keeps `Jump`: it is the one that touches
/// nothing, and `plan` refuses it honestly as `UnknownCard` rather than this crate guessing that
/// a Card it cannot see the state of should be resurrected.
///
/// `Done` is a **living** state (`is_alive`, `ADR-0029`), so it is Called like the other four: a
/// Call moves the pane, it does not look at the Card. Attendance is a *completed* Jump and nothing
/// else, so pressing `c` on a Done Card neither clears it nor pretends to.
fn arrival_intent_for(view: &UiView<'_>, card: CardId, placement: Placement) -> Intent {
    match card_state(view, &card) {
        Some(CardState::Dead) => Intent::Resurrect {
            card,
            placement,
            confirmed: false,
        },
        Some(
            CardState::Busy
            | CardState::Waiting
            | CardState::Idle
            | CardState::Unknown
            | CardState::Done,
        )
        | None => Intent::Call { card, placement },
    }
}

/// `c` / `t` / `w`: the arrival keys, for a Card that is a row this tick.
fn arrive_selected(
    ui: &UiState,
    view: &UiView<'_>,
    all_rows: &[Row],
    placement: Placement,
) -> KeyOutcome {
    match selected_on_screen_card(ui, all_rows) {
        Some(card) => KeyOutcome::Act(arrival_intent_for(view, card, placement)),
        None => KeyOutcome::Ignored,
    }
}

/// `space`: fold or open the selected row's own **Fold** (`ADR-0037` "One fold", Arc 18, R6)
/// — a project header's, a worktree row's or an agent row's Lineage, exactly when the row
/// draws an arrow ([`row_fold`]). On a folded ancestor it folds its head's Lineage and selects
/// the head's agent row. On a selected row with no fold — an attention row, an agent row with no
/// ancestors to show, a worktree with nothing under it — it flashes
/// [`Phrase::NothingToFold`] and emits nothing: never a silent no-op, never another row's fold.
fn toggle_selected(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    let Some(selection) = ui.selection().cloned() else {
        return KeyOutcome::Ignored;
    };
    let Some(row) = on_screen.iter().find(|row| row.is_selected_by(&selection)) else {
        return KeyOutcome::Ignored;
    };
    if let Row::FoldedCard { head, .. } = row {
        let head = head.clone();
        ui.select(Selection::Card(head.clone()));
        return toggle_fold(view, Fold::Lineage(head));
    }
    if let Some(arrow) = row_fold(view, row, ui.dead_agents()) {
        return toggle_fold(view, arrow.fold);
    }
    ui.flash_phrase(Phrase::NothingToFold);
    KeyOutcome::Handled
}

/// `r`: opens the rename overlay. `current` is the Card's display title, shown as read-only
/// context; `input` starts **empty** — typing replaces the Card's title rather than appending to
/// a copy of it the user cannot see in full (see [`Overlay::Rename`]'s own docs).
fn open_rename(ui: &mut UiState, view: &UiView<'_>, card: CardId) -> KeyOutcome {
    let current = view
        .derived
        .cards
        .iter()
        .find(|c| c.id == card)
        .map(|c| c.title.clone())
        .unwrap_or_default();
    ui.open_overlay(Overlay::Rename {
        card,
        current,
        input: String::new(),
    });
    KeyOutcome::Handled
}

/// The folder both `s` and the Spellbook's built-in Summon use for the current selection.
///
/// **Target contract (`ADR-0020`, D14 — "Summon becomes chamber-aware", carried onto `ADR-0031`'s
/// rows):** a selected worktree row's own folder; a selected (on-screen) Card's worktree folder,
/// else its enclosing Crypt's; a selected Crypt header always uses its own folder directly. `None`
/// when nothing names a folder — the caller must say so rather than guessing one
/// (`Overlay::Summon`'s doc).
///
/// This is public because opening the Spellbook happens at the binary shell boundary while `s`
/// is handled in this crate. Keeping the decision here prevents those two production paths from
/// independently deriving what D10 requires to be the same frozen folder.
#[must_use]
pub fn summon_folder_for_selection(ui: &UiState, view: &UiView<'_>) -> Option<PathBuf> {
    let frame = sized_frame(ui, view);
    summon_folder_in(ui, view, frame.as_ref())
}

/// [`summon_folder_for_selection`] judged against `frame`, the current state's one geometry
/// (R22) — the same frame the key `s` is judged against.
fn summon_folder_in(
    ui: &UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> Option<PathBuf> {
    let all_rows = ui.list_rows(view);
    // Only a selection the list draws whole names a folder (slice5-r3 F-1), like every other key.
    let on_screen = on_screen_rows(frame, &all_rows);
    if let Some(selection @ Selection::Crypt(group)) = ui.selection() {
        return selection_is_on_screen(&on_screen, selection)
            .then(|| group.as_path().to_path_buf());
    }
    if let Some(chamber) = selected_chamber(ui, view, &on_screen) {
        return Some(chamber.as_path().to_path_buf());
    }
    selected_group(ui, view, &on_screen).map(|group| group.as_path().to_path_buf())
}

/// The project of the selected row, as `n` reads it (`ADR-0044` L20) — read from memory alone: the
/// selected row's Crypt, whether it is a repository with a main checkout, and the worktree the row
/// is or sits under. The Spell file's cast freezes this at initiation (`ADR-0057`). `None`
/// when no row is selected or it is not drawn whole.
#[must_use]
pub fn spell_project_for_selection(
    ui: &UiState,
    view: &UiView<'_>,
) -> Option<agentlemancer_core::spell::cast::SpellProject> {
    use agentlemancer_core::domain::{CryptKind, TreeKind};
    use agentlemancer_core::spell::cast::{ProjectKind, SpellProject};
    let frame = sized_frame(ui, view);
    let all_rows = ui.list_rows(view);
    let on_screen = on_screen_rows(frame.as_ref(), &all_rows);
    let group = selected_group(ui, view, &on_screen)?;
    let crypt = view.derived.crypts.iter().find(|crypt| crypt.id == group)?;
    let kind = match &crypt.kind {
        CryptKind::Folder => ProjectKind::PlainFolder,
        CryptKind::Home => ProjectKind::Home,
        CryptKind::NoFolder => ProjectKind::NoFolder,
        CryptKind::Repository { .. } => {
            let bare_hub = crypt.chambers.iter().any(|chamber| {
                chamber.id.as_path() == crypt.id.as_path() && chamber.tree == TreeKind::Bare
            });
            if bare_hub {
                ProjectKind::BareHub
            } else {
                ProjectKind::Repository {
                    main: crypt.id.as_path().to_path_buf(),
                }
            }
        }
    };
    // A plain folder, `~` and a row with no folder have no worktrees to tell apart: the list draws
    // one row for them, so the form's context line names the project alone.
    let worktree = match kind {
        ProjectKind::Repository { .. } | ProjectKind::BareHub => {
            selected_chamber(ui, view, &on_screen).and_then(|chamber| {
                find_chamber(view.derived, &chamber).map(|(owner, found)| {
                    if found.id.as_path() == owner.id.as_path() {
                        "⌂ main".to_owned()
                    } else {
                        agentlemancer_core::landing::worktree_tab_title(&found.short)
                            .as_str()
                            .to_owned()
                    }
                })
            })
        }
        ProjectKind::PlainFolder | ProjectKind::Home | ProjectKind::NoFolder => None,
    };
    Some(SpellProject {
        title: crypt_title(crypt),
        kind,
        worktree,
    })
}

/// The selected Card, only while its selected row is drawn whole: the Spellbook's selected-Card
/// context passes the same gate as every Card-targeted key, so a scrolled-off or undrawn
/// selection never becomes a spell's context (slice5-r3 F-1). Public for the same reason as
/// [`summon_folder_for_selection`]: the Spellbook opens at the binary shell boundary.
#[must_use]
pub fn selected_card_on_screen(ui: &UiState, view: &UiView<'_>) -> Option<CardId> {
    let frame = sized_frame(ui, view);
    let all_rows = ui.list_rows(view);
    selected_on_screen_card(ui, &on_screen_rows(frame.as_ref(), &all_rows))
}

/// `s`: opens Summon for the selected row's own folder — the Card's own chamber when it has one,
/// else its enclosing Crypt's (see [`summon_folder_for_selection`]), or reports why it could not.
fn open_summon(ui: &mut UiState, view: &UiView<'_>, frame: Option<&FrameLayout>) -> KeyOutcome {
    if let Some(folder) = summon_folder_in(ui, view, frame) {
        let landing = summon_landing_for_selection(ui, view, frame);
        ui.open_overlay(Overlay::Summon {
            folder,
            harness: HarnessKind::ClaudeCode,
            landing,
        });
    } else {
        let words = ui.words();
        // Wave A rename (`ADR-0015`): this reason now
        // says "Crypt" in the necromancer column too — the residue is closed.
        let reason = match words {
            Words::Necromancer => {
                "no Crypt is selected, so there is no folder to start in — select a Crypt \
                 or one of its Cards first"
            }
            Words::Plain => {
                "no folder is selected, so there is nowhere to start in — select a folder \
                 or one of its rows first"
            }
        };
        ui.report(ActionOutcome::Unavailable {
            action: Term::Summon.display(words).to_owned(),
            reason: reason.to_owned(),
        });
    }
    KeyOutcome::Handled
}

/// Where a Summon opened on the current selection lands (L7, `ADR-0044`): with the worktree when
/// a worktree row is selected and drawn whole, else `None` — a header, an agent row and the
/// Spellbook's Summon keep today's arrival. The new tab's title is `ψ <short>` for a repository's
/// working tree and `None` for a plain folder's row.
fn summon_landing_for_selection(
    ui: &UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> Option<SummonLanding> {
    let all_rows = ui.list_rows(view);
    let on_screen = on_screen_rows(frame, &all_rows);
    let selection = ui.selection()?;
    let Selection::Chamber(chamber) = selection else {
        return None;
    };
    if !selection_is_on_screen(&on_screen, selection) {
        return None;
    }
    let (crypt, found) = find_chamber(view.derived, chamber)?;
    let title = (matches!(
        crypt.kind,
        agentlemancer_core::domain::CryptKind::Repository { .. }
    ) && found.tree == agentlemancer_core::domain::TreeKind::Working)
        .then(|| worktree_tab_title(&found.short));
    Some(SummonLanding {
        chamber: chamber.clone(),
        title,
    })
}

/// `n`: opens the name field for the selected row's project (`ADR-0044`, L20) — a header, a
/// worktree row, an agent row or its attention copy, on screen. A project that is no repository
/// with a main checkout flashes why and opens nothing.
fn open_new_worktree(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    use agentlemancer_core::domain::{CryptKind, TreeKind};
    let Some(group) = selected_group(ui, view, on_screen) else {
        ui.flash_phrase(Phrase::CreateNeedsProject);
        return KeyOutcome::Handled;
    };
    let Some(crypt) = view.derived.crypts.iter().find(|crypt| crypt.id == group) else {
        ui.flash_phrase(Phrase::CreateNeedsProject);
        return KeyOutcome::Handled;
    };
    let refusal = match &crypt.kind {
        CryptKind::Folder => Some(Phrase::CreateInPlainFolder),
        CryptKind::Home => Some(Phrase::CreateInHome),
        CryptKind::NoFolder => Some(Phrase::CreateInNoFolder),
        CryptKind::Repository { .. } => crypt
            .chambers
            .iter()
            .any(|chamber| {
                chamber.id.as_path() == crypt.id.as_path() && chamber.tree == TreeKind::Bare
            })
            .then_some(Phrase::CreateInBareHub),
    };
    if let Some(phrase) = refusal {
        ui.flash_phrase(phrase);
        return KeyOutcome::Handled;
    }
    ui.open_overlay(Overlay::NewWorktree {
        crypt: crypt.id.clone(),
        project: crypt_title(crypt),
        input: String::new(),
        stage: NewWorktreeStage::Editing,
    });
    KeyOutcome::Handled
}

/// Every key binding while the name field is open (`ADR-0044`): plain characters (shift
/// included, as the rename field) and `backspace` edit — an edit clears a refusal's reason —,
/// `enter` on an empty name refuses it in place, on a name asks the shell to create, `esc` closes
/// (git, once asked, is not stopped). While `Creating` the name is frozen: only `esc` is bound.
fn handle_new_worktree(
    key: KeyEvent,
    ui: &mut UiState,
    (crypt, project, mut input): (CryptId, String, String),
    stage: &NewWorktreeStage,
) -> KeyOutcome {
    let editing = match stage {
        NewWorktreeStage::Editing | NewWorktreeStage::Refused(_) => true,
        NewWorktreeStage::Creating => false,
    };
    let reopen = |ui: &mut UiState, input: String, stage: NewWorktreeStage| {
        ui.open_overlay(Overlay::NewWorktree {
            crypt: crypt.clone(),
            project: project.clone(),
            input,
            stage,
        });
    };
    match key.code {
        KeyCode::Esc if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        KeyCode::Char(ch) if editing && is_plain(key.modifiers) => {
            input.push(ch);
            reopen(ui, input, NewWorktreeStage::Editing);
            KeyOutcome::Handled
        }
        KeyCode::Backspace if editing && is_bare(key.modifiers) => {
            input.pop();
            reopen(ui, input, NewWorktreeStage::Editing);
            KeyOutcome::Handled
        }
        KeyCode::Enter if editing && is_bare(key.modifiers) => {
            if input.is_empty() {
                let sentence =
                    agentlemancer_core::worktree_create::CreateRefusal::EmptyName.sentence();
                reopen(ui, input, NewWorktreeStage::Refused(sentence));
                KeyOutcome::Handled
            } else {
                reopen(ui, input.clone(), NewWorktreeStage::Creating);
                KeyOutcome::CreateWorktree { crypt, name: input }
            }
        }
        _ => KeyOutcome::Ignored,
    }
}

/// The Finder's Session rows for a query and scope — the single filter
/// ([`CatalogView::finder_cards`](crate::catalog::CatalogView::finder_cards)), read where only the
/// Session rows matter (the count, a Session's own title).
fn finder_cards(
    view: &UiView<'_>,
    query: &str,
    scope: Option<&FinderScope>,
    sort: FinderSort,
) -> Vec<FinderCard> {
    view.catalog
        .finder_cards(&FinderRequest { query, scope, sort }, view.derived)
}

/// Every Finder row for a query and scope — Sessions, then hidden projects
/// ([`CatalogView::finder_items`](crate::catalog::CatalogView::finder_items)), so stepping the
/// selection can never walk a different list than the one drawn.
fn finder_items(
    view: &UiView<'_>,
    query: &str,
    scope: Option<&FinderScope>,
    sort: FinderSort,
) -> Vec<FinderItem> {
    view.catalog
        .finder_items(&FinderRequest { query, scope, sort }, view.derived)
}

/// The row to select after a query or scope change: the previous selection when it still
/// matches, otherwise the top row, otherwise `None`.
///
/// **Selection follows identity; ranking follows the query** (`ADR-0016`). The selection is a
/// [`FinderPick`], never an index, so a rerank moves rows underneath it and it lands on the same
/// row — and when that row no longer survives the query at all, it re-anchors to the top match
/// rather than to whatever now happens to occupy the old row number.
fn reanchor_selected(
    view: &UiView<'_>,
    query: &str,
    scope: Option<&FinderScope>,
    sort: FinderSort,
    previous: Option<&FinderPick>,
) -> Option<FinderPick> {
    let items = finder_items(view, query, scope, sort);
    if let Some(previous) = previous
        && items.iter().any(|item| item.is(previous))
    {
        return Some(previous.clone());
    }
    items.first().map(FinderItem::pick)
}

/// `f`: opens the Finder over the whole Catalog, with the first match (if any) selected.
fn open_finder(ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    open_finder_with_scope(ui, view, None)
}

/// `F`: opens the Finder scoped to the selected row's Crypt, or reports why it could not.
///
/// The Crypt is resolved exactly as `s` (Summon) resolves its folder — the selected Crypt, or the
/// Crypt this tick places the selected Card in — so the two keys can never disagree about which
/// Crypt "this one" means. With nothing selected there is no Crypt to scope to, and the key says
/// so instead of quietly opening the unscoped Finder: a scoped screen that silently is not scoped
/// is the kind of small lie the prime directive rules out.
fn open_scoped_finder(ui: &mut UiState, view: &UiView<'_>, all_rows: &[Row]) -> KeyOutcome {
    let Some(scope) = selected_crypt_scope(ui, view, all_rows) else {
        let words = ui.words();
        // Wave A rename (`ADR-0015`): this reason now
        // says "Crypt" in the necromancer column too, same as [`open_summon`].
        let reason = match words {
            Words::Necromancer => {
                "no Crypt is selected, so there is nothing to scope to — select a Crypt or \
                 one of its Cards, or press f for the whole Catalog"
            }
            Words::Plain => {
                "no folder is selected, so there is nothing to scope to — select a folder or \
                 one of its rows, or press f for the whole session list"
            }
        };
        ui.report(ActionOutcome::Unavailable {
            action: Term::Finder.display(words).to_owned(),
            reason: reason.to_owned(),
        });
        return KeyOutcome::Handled;
    };
    open_finder_with_scope(ui, view, Some(scope))
}

/// Re-anchors an open Finder's selection against `view` — **the second half of every
/// Finder-opening gesture**, and the shell's to call.
///
/// # The ordering invariant this exists to keep
///
/// **Note, 2026-08-15 (`ADR-0016`)**: the *row-order* invariant this function was written beside —
/// "the row order is a function of the snapshot and of nothing the user is typing" — is **retired**
/// for the query surface, replaced by *selection follows identity; ranking follows the query*
/// (`CatalogView::finder_cards`). What is written below is a different rule that survives it
/// untouched: it is about **when the Catalog is read**, not about what order its rows come back in.
/// A gesture that opens the Finder still refreshes first and anchors from the refreshed view, and
/// re-anchoring still keeps the selected Session where it survives — which is now not a
/// concession but the whole mechanism.
///
/// The gesture that opens the Finder is also the gesture that first fills the Catalog
/// (`agentlemancer::run`'s `refresh_catalog`, driven by the same keystroke or click). So a Finder is
/// always opened against a Catalog that is one refresh behind the frame that will draw it — on
/// the first ever open, against an entirely empty one. The rule, in one sentence:
///
/// > **A gesture that opens the Finder refreshes the Catalog first and anchors the selection from
/// > that refreshed view — identically for the key path and the mouse path.**
///
/// The shell keeps the first half by refreshing on the open transition; this function is the
/// second half, and it takes the *refreshed* [`UiView`] so there is exactly one view involved and
/// nothing cached to go stale (the wave-18 lesson). One refresh per open, one anchor, and no path
/// that renders from a fresher Catalog than it selected from.
///
/// Skipping it is not cosmetic: `step_finder_selection` reads "no selection" as "anchor to index
/// 0", so a `None` left behind by a cold Catalog makes the first `↓` land on the card *already* at
/// the top of the screen — every step after it then sits one card behind what the user is pointing
/// at, and `enter` commits to the wrong Session (QA finding, wave 23).
///
/// Anchoring follows the same rule every other re-anchor in this module does
/// (`reanchor_selected`): keep the selection when the refreshed list still holds it — a refresh
/// must never yank a Finder the user has already moved around in back to the top — else the top
/// row, else nothing. **Selection follows identity** (`ADR-0016`), here as everywhere else.
///
/// **Total and idempotent.** With any other overlay open, or none, it does nothing at all: it is
/// called on one transition, but a helper that quietly rewrote a different overlay would be a
/// second place overlay state is decided.
pub fn reanchor_finder(ui: &mut UiState, view: &UiView<'_>) {
    let Overlay::Finder {
        query,
        selected,
        scope,
    } = ui.overlay().clone()
    else {
        return;
    };
    let selected = reanchor_selected(
        view,
        &query,
        scope.as_ref(),
        ui.finder_sort(),
        selected.as_ref(),
    );
    ui.open_overlay(Overlay::Finder {
        query,
        selected,
        scope,
    });
}

/// Opens the Finder at `scope` with the first match (if any) selected — the one place either
/// Finder key builds the overlay, so scoped and unscoped cannot drift apart.
///
/// The selection computed here is provisional by construction: the Catalog this view carries is
/// the one from *before* the gesture's own refresh, and it is [`reanchor_finder`] — called by the
/// shell once that refresh has happened — that settles it.
fn open_finder_with_scope(
    ui: &mut UiState,
    view: &UiView<'_>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    // **Reset on open** (`ADR-0016`): the one call site, so the key path and the mouse path
    // cannot disagree, and a sort chosen ten minutes ago cannot decide what a fresh Finder shows.
    ui.reset_finder_sort();
    let query = String::new();
    let selected = reanchor_selected(view, &query, scope.as_ref(), ui.finder_sort(), None);
    ui.open_overlay(Overlay::Finder {
        query,
        selected,
        scope,
    });
    KeyOutcome::Handled
}

/// The Crypt `F` would scope the Finder to for the current selection, with the title the header
/// showed for it ([`crypt_title`], inert like the header's own) — `None` when nothing selected
/// names a Crypt.
fn selected_crypt_scope(ui: &UiState, view: &UiView<'_>, all_rows: &[Row]) -> Option<FinderScope> {
    let group = selected_group(ui, view, all_rows)?;
    let title = view
        .derived
        .crypts
        .iter()
        .find(|candidate| candidate.id == group)
        .map(crypt_title)
        .unwrap_or_default();
    Some(FinderScope {
        crypt: group,
        title,
    })
}

/// `h`: [`Intent::HideCrypt`] for the selected project header, when it is on screen — and
/// nothing on any other row (R4). `(no folder)` is sent like any other header: `plan` owns its
/// refusal (`CannotHideNoFolder`), and the shell shakes the header and says why.
fn hide_selected(ui: &UiState, all_rows: &[Row]) -> KeyOutcome {
    match ui.selection() {
        Some(selection @ Selection::Crypt(group))
            if selection_is_on_screen(all_rows, selection) =>
        {
            KeyOutcome::Act(Intent::HideCrypt {
                crypt: group.clone(),
            })
        }
        Some(
            Selection::Crypt(_)
            | Selection::Chamber(_)
            | Selection::Card(_)
            | Selection::Attention(..),
        )
        | None => KeyOutcome::Ignored,
    }
}

/// `d`: removes the selected worktree row (`ADR-0043`, L20) — `plan` runs the gates and opens
/// the dialog. Any other selection, or none, flashes why and emits nothing (the house pattern
/// for a key on the wrong row).
fn remove_selected(ui: &mut UiState, on_screen: &[Row]) -> KeyOutcome {
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    match ui.selection() {
        Some(selection @ Selection::Chamber(chamber))
            if selection_is_on_screen(on_screen, selection) =>
        {
            KeyOutcome::Act(Intent::RemoveWorktree {
                folder: chamber.as_path().to_path_buf(),
                facts: None,
                answer: RemoveAnswer::Ask,
            })
        }
        Some(
            Selection::Chamber(_)
            | Selection::Crypt(_)
            | Selection::Card(_)
            | Selection::Attention(..),
        )
        | None => {
            ui.flash_phrase(Phrase::RemoveNeedsWorktree);
            KeyOutcome::Handled
        }
    }
}

/// `i`: opens the info overlay on the selected worktree row, on the worktree a selected Card
/// sits under (R4), or on a selected project header — its listing, the one place a project whose
/// listing never succeeded, with no worktree row to press `i` on, says why (`ADR-0031`).
fn open_info(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    let subject = match ui.selection() {
        Some(selection @ Selection::Crypt(crypt))
            if selection_is_on_screen(on_screen, selection) =>
        {
            InfoSubject::Crypt(crypt.clone())
        }
        Some(_) | None => match selected_chamber(ui, view, on_screen) {
            Some(chamber) => InfoSubject::Chamber(chamber),
            None => return KeyOutcome::Ignored,
        },
    };
    ui.open_overlay(Overlay::Info {
        subject,
        scroll: 0,
        back: None,
    });
    KeyOutcome::Handled
}

/// `I`: opens the info overlay on the selected **agent** itself — every fact of its Card (R26),
/// the full-facts route for whatever the cockpit's detail pane clips, at every width. On any
/// other row it does exactly what `i` does.
fn open_card_info(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    let Some(card) = selected_on_screen_card(ui, on_screen) else {
        return open_info(ui, view, on_screen);
    };
    ui.open_overlay(Overlay::Info {
        subject: InfoSubject::Card(card),
        scroll: 0,
        back: None,
    });
    KeyOutcome::Handled
}

/// Every key binding while the info overlay is open: scroll by one display line, and `esc`
/// closes — or, when the overlay was opened from the Finder (`ctrl-o`, R31), returns to
/// that exact Finder: its query, selection, scope and sort, as a return rather than a new open.
/// Read-only like the notices list — there is nothing to edit in a list of facts, and no key here
/// raises, arms or unhides.
///
/// The scroll steps within `0..=`[`info_scroll_limit`](crate::render::info_scroll_limit) for
/// `frame` — the facts word-wrapped exactly as the overlay draws them — so `j` reaches a long
/// fact's last characters and stops at the last screenful, and `k` comes back to the top. A
/// scroll left past a new limit (the pane grew) steps from the limit. With no `frame` (a
/// `UiState` no shell has sized) nothing was drawn to scroll through: `j` does nothing.
fn handle_info(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    open: (InfoSubject, u16, Option<FinderReturn>),
    frame: Option<&FrameLayout>,
) -> KeyOutcome {
    let (subject, scroll, back) = open;
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    let forward = match key.code {
        KeyCode::Esc if bare => {
            match back {
                Some(FinderReturn {
                    query,
                    selected,
                    scope,
                    sort,
                }) => {
                    ui.set_finder_sort(sort);
                    ui.open_overlay(Overlay::Finder {
                        query,
                        selected,
                        scope,
                    });
                }
                None => ui.close_overlay(),
            }
            return KeyOutcome::Handled;
        }
        KeyCode::Down if bare => true,
        KeyCode::Char('j') if plain => true,
        KeyCode::Up if bare => false,
        KeyCode::Char('k') if plain => false,
        _ => {
            // The narrow immersive `I` draws the list's actions (`ADR-0052`): a key one of its
            // drawn labels advertises closes the overlay and is the list's key — exactly `esc`,
            // then the key — so what the sheet shows it does not lie about.
            let advertised = back.is_none()
                && (plain || bare)
                && frame
                    .and_then(|frame| frame.info_sheet.as_ref())
                    .is_some_and(|sheet| {
                        sheet.action_zones.iter().any(|zone| {
                            zone.key.0.code == key.code
                                && (key.modifiers == zone.key.0.modifiers
                                    || (plain && is_plain(zone.key.0.modifiers)))
                        })
                    });
            if advertised {
                ui.close_overlay();
                return handle_key(key, ui, view);
            }
            return KeyOutcome::Ignored;
        }
    };
    let limit = frame.map_or(0, |frame| {
        crate::render::info_scroll_limit(view, ui, &subject, frame)
    });
    let current = scroll.min(limit);
    let next = if forward {
        current.checked_add(1).filter(|next| *next <= limit)
    } else {
        current.checked_sub(1)
    };
    match next {
        Some(scroll) => {
            ui.open_overlay(Overlay::Info {
                subject,
                scroll,
                back,
            });
            KeyOutcome::Handled
        }
        None => KeyOutcome::Ignored,
    }
}

/// Every key binding while no overlay is open. Navigation walks every row this tick; every other
/// key acts only on a row that is on screen ([`on_screen_rows`]).
fn handle_list(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> KeyOutcome {
    let all_rows = ui.list_rows(view);
    let on_screen = on_screen_rows(frame, &all_rows);
    let bare = is_bare(key.modifiers);
    let plain = is_plain(key.modifiers);

    match key.code {
        KeyCode::Down if bare => navigate(&all_rows, ui, Step::Forward),
        KeyCode::Up if bare => navigate(&all_rows, ui, Step::Backward),
        KeyCode::Char('j') if plain => navigate(&all_rows, ui, Step::Forward),
        KeyCode::Char('k') if plain => navigate(&all_rows, ui, Step::Backward),
        KeyCode::Enter if bare => activate_selected(ui, view, &on_screen),
        // `h` — hide, on a project header only (`ADR-0031`, R4). `plan` decides, `(no folder)`'s
        // refusal included; this key does not pre-empt it. Anywhere else it is unbound.
        KeyCode::Char('h') if plain => hide_selected(ui, &on_screen),
        KeyCode::Char('i') if plain => open_info(ui, view, &on_screen),
        KeyCode::Char('I') if plain => open_card_info(ui, view, &on_screen),
        KeyCode::Char(' ') if plain => toggle_selected(ui, view, &on_screen),
        KeyCode::Char('.') if plain => toggle_dead(ui, view, &all_rows),
        // The come-here gesture, in both spellings. `backspace` is the one that reads as a
        // sentence — "pull it back to me" — and `c` is kept because it is what the key map has
        // always said and what muscle memory reaches for.
        KeyCode::Backspace if bare => arrive_selected(ui, view, &on_screen, DEFAULT_PLACEMENT),
        KeyCode::Char('c') if plain => arrive_selected(ui, view, &on_screen, DEFAULT_PLACEMENT),
        KeyCode::Char('t') if plain => arrive_selected(ui, view, &on_screen, Placement::NewTab),
        KeyCode::Char('w') if plain => arrive_selected(ui, view, &on_screen, Placement::NewWindow),
        KeyCode::Char('b') if plain => match selected_on_screen_card(ui, &on_screen) {
            Some(card) => KeyOutcome::Act(Intent::Bury { card }),
            None => KeyOutcome::Ignored,
        },
        // `ADR-0020`, D3: `candidate: None` here, always — this UI layer has no access to the
        // shell's own undo slot; `Shell::act`'s own `enrich` step attaches the real value
        // (`self.undo`), freshly, immediately before `plan` ever sees this `Intent`. Selection-
        // independent, unlike every other letter here: `u` restores whatever the shell itself
        // last buried, not whatever row happens to be selected right now.
        KeyCode::Char('u') if plain => KeyOutcome::Act(Intent::Undo { candidate: None }),
        // `confirmed: false`, always — Slay still asks every time (ADR-0004); Bury above no
        // longer does (`ADR-0020`, D1).
        KeyCode::Char('x') if plain => match selected_on_screen_card(ui, &on_screen) {
            Some(card) => KeyOutcome::Act(Intent::Slay {
                card,
                confirmed: false,
            }),
            None => KeyOutcome::Ignored,
        },
        // `d` — remove the selected worktree (`ADR-0043`, L20): `plan` runs the gates (the main
        // checkout included, so the key and the CLI refuse it in the same words), then asks.
        KeyCode::Char('d') if plain => remove_selected(ui, &on_screen),
        KeyCode::Char('r') if plain => match selected_on_screen_card(ui, &on_screen) {
            Some(card) => open_rename(ui, view, card),
            None => KeyOutcome::Ignored,
        },
        KeyCode::Char('p') if plain => open_portal_picker(ui, view),
        KeyCode::Char('s') if plain => open_summon(ui, view, frame),
        KeyCode::Char('n') if plain => open_new_worktree(ui, view, &on_screen),
        KeyCode::Char('R') if plain => open_sweep(ui, view, &on_screen),
        KeyCode::Char('P') if plain => open_prune(ui, view, &on_screen),
        KeyCode::Char('S') if plain => {
            KeyOutcome::Spellbook(crate::spellbook::SpellbookAction::Open)
        }
        // A digit is a Spell initiation (ADR-0058): the shell scans afresh and resolves it. `0` and a
        // modified digit say so at once and cast nothing.
        KeyCode::Char(ch @ '0'..='9') => match crate::spellbook::digit_press(ch, key.modifiers) {
            Some(crate::spellbook::DigitPress::Cast(key)) => {
                KeyOutcome::Spellbook(crate::spellbook::SpellbookAction::CastKey { key })
            }
            Some(crate::spellbook::DigitPress::Feedback(feedback)) => {
                ui.flash_digit(&feedback);
                KeyOutcome::Handled
            }
            None => KeyOutcome::Ignored,
        },
        KeyCode::Char('f') if plain => open_finder(ui, view),
        KeyCode::Char('F') if plain => open_scoped_finder(ui, view, &on_screen),
        KeyCode::Char('t') if is_control(key.modifiers) => {
            arm_sidebar_selection(ui, view, &on_screen)
        }
        KeyCode::Char('!') if plain => {
            ui.open_overlay(Overlay::Notices);
            KeyOutcome::Handled
        }
        KeyCode::Char('?') if plain => {
            ui.open_overlay(Overlay::Help);
            KeyOutcome::Handled
        }
        // `z` — zoom agentlemancer's own pane (`ADR-0033`). Selection-independent, like `u`: the
        // Intent carries no direction, because the direction is this tick's (`plan` Rule Z).
        KeyCode::Char('z') if plain => KeyOutcome::Act(Intent::Zoom),
        KeyCode::Esc if bare => {
            if ui.armed().is_some() {
                disarm_sidebar(ui)
            } else if ui.flash().is_some() || ui.progress_flash().is_some() {
                ui.dismiss_flash();
                KeyOutcome::Handled
            } else {
                KeyOutcome::Ignored
            }
        }
        KeyCode::Char('q') if plain => KeyOutcome::Quit,
        _ => KeyOutcome::Ignored,
    }
}

/// Every key binding while the Finder is open.
///
/// `backspace` deletes the last character typed, and on an **empty** query it clears the scope
/// instead, widening the Finder to the whole Catalog without closing it: the scope is the token to
/// the left of an empty query, and this is the key that removes the token to the left. With no
/// scope left to clear it is the no-op it always was. `esc` closes outright, so no key means both.
///
/// # `enter` is state-dependent here (`ADR-0016`)
///
/// On a **Raised** row it Jumps — it has a Card, so it has a place to go — and closes. On an
/// unraised or buried row it **Raises and stays open**, repeatable, with the selection left on the
/// row the keystroke just changed: it now wears the badge it earned, and moving off it would hide
/// the only feedback the gesture produced. `ADR-0005`'s "`enter` is Jump and only Jump" is scoped
/// to the **sidebar**, where every row already has a Card and a second meaning would be a guess;
/// in the Finder most rows have no Card at all, and the two surfaces genuinely differ.
///
/// `ctrl-s` flips the sort, but only while there is free text to be relevant to — with none, the
/// order is pinned to newest-first whatever the toggle says, and a control that changes nothing is
/// a control that lies. It says so instead ([`nothing_to_sort`]).
///
/// # `tab` and `→` accept the ghost (`ADR-0018`)
///
/// The ghost is drawn by `render`, never held here: it is a pure function of the query text
/// ([`agentlemancer_core::finder::ghost`]), so there is nothing to arm, nothing to dismiss, and nothing
/// for `esc` to peel — [`escape_layer`] is untouched by this wave. `enter` never accepts one;
/// it does what it has always done to the row under the cursor, armed or not.
fn handle_finder(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    mut query: String,
    selected: Option<FinderPick>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    // **Picker mode is a mode, not a second overlay** (`ADR-0017`). While it is open the Finder's
    // rows are replaced by the pane list and the query is not editable — `j`/`k` step, `enter`
    // casts, `esc` comes back, and everything else is `Ignored`, exactly as the Portal picker
    // behaves. A query field that kept taking characters while its own rows were off screen would
    // be a field editing something nobody can see.
    if let Some(TargetMode::Picker { selected: pane }) = ui.armed().map(Armed::mode) {
        return handle_target_picker(key, ui, view, *pane);
    }
    match key.code {
        KeyCode::Char(ch) if is_plain(key.modifiers) => {
            query.push(ch);
            reopen_finder(ui, view, query, selected.as_ref(), scope)
        }
        KeyCode::Backspace if is_bare(key.modifiers) => {
            let scope = if query.is_empty() {
                None
            } else {
                query.pop();
                scope
            };
            reopen_finder(ui, view, query, selected.as_ref(), scope)
        }
        KeyCode::Down if is_bare(key.modifiers) => {
            step_finder_selection(ui, view, query, selected.as_ref(), scope, Step::Forward)
        }
        KeyCode::Up if is_bare(key.modifiers) => {
            step_finder_selection(ui, view, query, selected.as_ref(), scope, Step::Backward)
        }
        KeyCode::Char('s') if is_control(key.modifiers) => {
            toggle_finder_sort(ui, view, query, selected.as_ref(), scope)
        }
        // `ctrl-t` — **arm** (`ADR-0017`). Control-modified so it cannot collide with typing, and
        // Finder-only: the sidebar's own `backspace`/`c`/`t`/`w` are the three sentences and stay
        // untouched. Checked before `Enter`/`Esc` below only because it is a `Char`; the arms are
        // disjoint.
        KeyCode::Char('t') if is_control(key.modifiers) => match selected {
            // A project is not a Session: there is nothing to cast, and the row says so by what
            // it is. Nothing happens, as for any key a row does not bind.
            Some(FinderPick::Crypt(_)) => KeyOutcome::Ignored,
            Some(FinderPick::Session(session)) => {
                arm_selected(ui, view, query, Some(session), scope)
            }
            None => arm_selected(ui, view, query, None, scope),
        },
        // `ctrl-u` — **unhide** (`ADR-0031`, R4): a control key, because printable keys type
        // into the query. On a hidden-project row, or on a Session row whose project is hidden.
        KeyCode::Char('u') if is_control(key.modifiers) => {
            unhide_selected(ui, view, &query, selected.as_ref(), scope.as_ref())
        }
        // `ctrl-o` — **every fact** of the selected row (R31, Q4 (a)): the info overlay on
        // it, remembering this exact Finder so `esc` comes back to it. A control key, because
        // printable keys type into the query; not while a Session is armed (that mode owns the
        // Finder), and the pane picker never reaches here.
        KeyCode::Char('o') if is_control(key.modifiers) => {
            open_finder_info(ui, query, selected, scope)
        }
        // **`tab` and `→` accept the ghost, and nothing else does** (`ADR-0018`,
        // `finder.toml`'s `accept = ["tab", "right"]`). Both are bare-only: `shift+tab` arrives as
        // `KeyCode::BackTab` and falls through to `Ignored`, which is where the handover's
        // "shift-tab cycles back" proposal ends — there is no candidate ring to cycle through.
        KeyCode::Tab | KeyCode::Right if is_bare(key.modifiers) => {
            accept_ghost(ui, view, query, selected.as_ref(), scope)
        }
        KeyCode::Enter if is_bare(key.modifiers) => {
            if ui.armed().is_some() {
                // Armed, still choosing by touch: `enter` opens the picker rather than committing.
                // The Finder is still open behind it, the query is still there, `esc` comes back.
                open_target_picker(ui, view)
            } else {
                match selected {
                    Some(FinderPick::Session(session)) => enter_on(ui, view, query, session, scope),
                    // A hidden project is found here to be unhidden, not entered.
                    Some(FinderPick::Crypt(_)) => KeyOutcome::Ignored,
                    None => nothing_to_raise(ui, view, scope.as_ref()),
                }
            }
        }
        // **Layered `esc`** (`ADR-0017`): picker → armed → plain Finder → closed, one press per
        // layer. Which layer is a pure question, answered in one place.
        KeyCode::Esc if is_bare(key.modifiers) => escape(ui),
        _ => KeyOutcome::Ignored,
    }
}

/// `ctrl-u` in the Finder: [`Intent::UnhideCrypt`] for the selected hidden-project row, or for
/// the hidden project a selected Session row belongs to. On any other row it says why nothing
/// happened, because a silent key teaches nothing (wave 23).
fn unhide_selected(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: &str,
    selected: Option<&FinderPick>,
    scope: Option<&FinderScope>,
) -> KeyOutcome {
    let crypt = match selected {
        Some(FinderPick::Crypt(crypt)) => Some(crypt.clone()),
        Some(FinderPick::Session(session)) => finder_cards(view, query, scope, ui.finder_sort())
            .into_iter()
            .find(|card| &card.id == session)
            .and_then(|card| card.hidden_crypt),
        None => None,
    };
    if let Some(crypt) = crypt {
        return KeyOutcome::Act(Intent::UnhideCrypt { crypt });
    }
    let words = ui.words();
    let reason = match words {
        Words::Necromancer => {
            "nothing hidden is selected — pick a hidden project's row, or a Session whose \
             project is hidden"
        }
        Words::Plain => {
            "nothing hidden is selected — pick a hidden project's row, or a session whose \
             project is hidden"
        }
    };
    ui.report(ActionOutcome::Unavailable {
        action: "unhide".to_owned(),
        reason: reason.to_owned(),
    });
    KeyOutcome::Handled
}

/// `ctrl-o` in the Finder, and a click on its detail pane's heading or overflow line (R31,
/// Q4 (a)): opens the info overlay on the selected row — every fact of the Session (and its
/// agent's, when it is Raised) or of the hidden project — holding this exact Finder (query,
/// selection, scope and sort) so `esc` returns to it. [`KeyOutcome::Ignored`] while a Session is
/// armed (the arming owns the Finder) and with nothing selected; the query is never touched.
fn open_finder_info(
    ui: &mut UiState,
    query: String,
    selected: Option<FinderPick>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    if ui.armed().is_some() {
        return KeyOutcome::Ignored;
    }
    let Some(pick) = selected else {
        return KeyOutcome::Ignored;
    };
    let sort = ui.finder_sort();
    ui.open_overlay(Overlay::Info {
        subject: InfoSubject::Finder(pick.clone()),
        scroll: 0,
        back: Some(FinderReturn {
            query,
            selected: Some(pick),
            scope,
            sort,
        }),
    });
    KeyOutcome::Handled
}

/// `tab` / `→`: appends the ghost to the query, or does nothing at all (`ADR-0018`).
///
/// **Not a refusal.** With no ghost on screen there was no offer to decline, so this is
/// [`KeyOutcome::Ignored`] — the same answer `z` gets — rather than a shake and a sentence. A key
/// that nudged the list every time it found nothing to do would fire on the empty query, on every
/// free-text word, and on every ambiguous prefix, which is most of the time a Finder is open; and
/// there would be no refusal to write, because nothing was refused. `ADR-0018` records that this
/// surface **cannot refuse**, which is why no shake is wired to it.
///
/// Accepting goes through [`reopen_finder`] like every other query edit, so the selection
/// re-anchors by identity and the rows rerank exactly as they would have if the user had typed the
/// same characters — which is the point: the ghost is a typing shortcut, not a second way in.
fn accept_ghost(
    ui: &mut UiState,
    view: &UiView<'_>,
    mut query: String,
    selected: Option<&FinderPick>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    match agentlemancer_core::finder::ghost(&query) {
        Some(ghost) => {
            query.push_str(&ghost);
            reopen_finder(ui, view, query, selected, scope)
        }
        None => KeyOutcome::Ignored,
    }
}

/// One `esc`, one layer — the single site both the Finder's own handler and the picker's route
/// through, so [`escape_layer`]'s claim to be the authority is a fact rather than a comment.
fn escape(ui: &mut UiState) -> KeyOutcome {
    match escape_layer(ui.armed()) {
        EscapeLayer::ClosePicker => ui.set_target_mode(TargetMode::Touch),
        EscapeLayer::Disarm => ui.disarm(),
        EscapeLayer::CloseFinder => ui.close_overlay(),
    }
    KeyOutcome::Handled
}

/// Which layer one `esc` press takes off, given what (if anything) is armed (`ADR-0017`).
///
/// Pure, total, and the single authority: the key handler above, and any later surface that
/// inherits arming (**Spells**), read the layering from here rather than each re-deriving it from
/// two `Option`s.
///
/// | armed | mode | layer |
/// |---|---|---|
/// | no | — | [`EscapeLayer::CloseFinder`] |
/// | yes | [`TargetMode::Touch`] | [`EscapeLayer::Disarm`] |
/// | yes | [`TargetMode::Picker`] | [`EscapeLayer::ClosePicker`] |
///
/// **One press per layer, never two at once.** A single `esc` that both closed the picker and
/// disarmed would make the gesture unrepeatable: a user who opened the picker to look at the pane
/// list, and then decided to point with the mouse after all, would have lost the arming as well.
#[must_use]
pub fn escape_layer(armed: Option<&Armed>) -> EscapeLayer {
    match armed {
        None => EscapeLayer::CloseFinder,
        Some(armed) => match armed.mode() {
            TargetMode::Touch => EscapeLayer::Disarm,
            TargetMode::Picker { .. } => EscapeLayer::ClosePicker,
        },
    }
}

/// The pane the user has **touched** since arming, if any — touch-to-target's whole rule
/// (`ADR-0017`).
///
/// Pure and total: a function of what is armed and what this tick observed, and of nothing else.
/// Called once per tick by the shell while the Finder is armed, and never otherwise — and the
/// shell calls [`UiState::observe_panes`] straight afterwards, which is what makes the *next*
/// tick's transitions measurable.
///
/// # The invariant
///
/// > **A pane the user never focused can never be cast at. The only permitted failure direction is
/// > to under-report.**
///
/// That sentence replaces the wave's first rule, which was "active now and not active at arm
/// time". QA falsified it live: a brand-new pane — spawned by `split-pane`, which leaves its
/// newcomer active, and never touched by anybody — completed a cast and Banished a bystander with
/// **zero** user gesture. "Not in the arm snapshot" is not evidence of a focus; it is evidence of
/// a pane that did not exist.
///
/// # The four conditions
///
/// A pane is the touch when **all** of them hold:
///
/// 1. **The tick is quiet.** No pane appeared and none vanished since the last observation
///    ([`Armed::pane_set_changed`]). A tick whose pane set moved casts nothing at all — `WezTerm`
///    activates a neighbour when a pane closes and leaves a newcomer active when a pane splits, so
///    structural churn is indistinguishable from a person's focus and is refused wholesale rather
///    than enumerated.
/// 2. **The pane existed when the arming happened** ([`Armed::born_before_arming`]). A pane born
///    since has never been focused *since the arming*, whatever its activity flag says.
/// 3. **An observed inactive→active transition** — [`Armed::was_inactive`] at the previous
///    observation, and [`is_active`](agentlemancer_core::ports::PaneObservation::is_active) now. A
///    *transition* is the evidence; a level is not.
/// 4. **It is a pane agentlemancer is willing to point at** ([`UiView::pickable_panes`]): not
///    agentlemancer's own — arming happens *in* the sidebar — and not parked in the Shadowrealm, which
///    is a pane the user cannot see and therefore cannot have focused.
///
/// The **first** such pane in the mux's own listing order wins. Two panes transitioning between
/// two ticks is a shape a person cannot produce with one gesture, and picking the earliest is a
/// stated tie-break rather than an unstated one.
///
/// # The accepted cost, stated rather than discovered
///
/// **A genuine focus during a churn tick is missed**, and so is one during the tick a Session was
/// armed in. The picker is the remedy, and it is one keypress away. That is the price of the
/// invariant above: this rule may fail to see a focus, and may never invent one.
///
/// `is_active` is also **not** "exactly one pane per tab" — the committed fixture holds a whole
/// window whose panes are all inactive, which is what an unfocused window looks like. What is true
/// is narrower: *at most* one pane per tab carries it, no `wezterm cli` field names a window's
/// active tab (`ADR-0005`), and nothing names the active *window*. So a tab switch that
/// changes no pane's activity produces no touch, and neither does raising a window.
///
/// **Never a target for an armed worktree** (Arc 18, Q9 (b)): a worktree is never Cast,
/// so a pane taking the focus while one is armed is no touch and leaves it armed.
#[must_use]
pub fn touched_pane(armed: &Armed, view: &UiView<'_>) -> Option<PaneId> {
    if armed.card().is_none() || armed.pane_set_changed(view.panes) {
        return None;
    }
    view.pickable_panes()
        .into_iter()
        .find(|pane| {
            pane.is_active && armed.born_before_arming(pane.pane) && armed.was_inactive(pane.pane)
        })
        .map(|pane| pane.pane)
}

/// Resolves whether one accepted tick's `list-clients` reading is a touch for this arming (ADR-0025).
///
/// A touch is a **transition**, never a level. On every accepted reading the shell calls this once, after the polled
/// [`touched_pane`] and only when that found none, and in this order: (1) `fresh` — the reading's gather was
/// requested after the arming's barrier (a slow GUI's reading in flight at the click is history); (2) the baseline
/// advances to the reading — fresh or not, touch or not, before any Cast is judged; (3) a
/// pane `p` is the touch only when `fresh`, the arming is a Card's (never a worktree's, `ADR-0037` Q9 (b)), the
/// previous reading is `Known(q)` and this one `Known(p)` with `p != q`, `p` existed at arming
/// ([`Armed::born_before_arming`]), is in this tick's listing and is one [`UiView::pickable_panes`] offers (not
/// agentlemancer's own, not in the Shadowrealm). `NoClients`, `NoFocusField`, `Ambiguous` and `Unreachable` on
/// either side admit nothing.
///
/// A transition is consumed once: a refused Cast leaves the arming standing, but the level that follows is no
/// transition, so a refused target that later becomes eligible with no further focus change casts nothing — the
/// `ADR-0017` invariant that this rule may fail to see a focus and may never invent one, and the model is the polled
/// rule's own advancing baseline. The client's reading is a witness of what the client reports; it grants no state.
/// An unstamped arming ([`Armed::focus_stamped`]) admits nothing and does not advance.
#[must_use]
pub fn focus_touched_pane(
    armed: &mut Armed,
    reading: FocusReading,
    request: GatherRequestId,
    view: &UiView<'_>,
) -> Option<PaneId> {
    let (previous, fresh) = armed.consume_focus(reading, request)?;
    if !fresh || armed.card().is_none() {
        return None;
    }
    let (FocusReading::Known(before), FocusReading::Known(pane)) = (previous, reading) else {
        return None;
    };
    if pane == before
        || !armed.born_before_arming(pane)
        || !view.panes.iter().any(|listed| listed.pane == pane)
        || !view
            .pickable_panes()
            .iter()
            .any(|pickable| pickable.pane == pane)
    {
        return None;
    }
    Some(pane)
}

/// `ctrl-t` on the bare sidebar: arms the selected Card exactly as a left click on it would —
/// the Finder's own key and the same `UiState::arm` it calls, so the touch rule gets the same
/// two facts it has today (D2). On a worktree row it arms nothing and flashes
/// [`Phrase::WorktreeNotCastable`] (Arc 18, R11): `ctrl-t` means "cast it at a pane", a
/// worktree is never Cast, and the mouse is how one is armed. `Ignored` when the selection is
/// neither (no selection, a Crypt, a collapsed-or-gone Card): there is no Session to point, and no
/// Finder overlay to say why here.
fn arm_sidebar_selection(ui: &mut UiState, view: &UiView<'_>, all_rows: &[Row]) -> KeyOutcome {
    if matches!(ui.selection(), Some(Selection::Chamber(_))) {
        ui.flash_phrase(Phrase::WorktreeNotCastable);
        return KeyOutcome::Handled;
    }
    let Some(card) = selected_on_screen_card(ui, all_rows) else {
        return KeyOutcome::Ignored;
    };
    let title = sidebar_card_title(view, &card);
    ui.arm(ArmedSubject::Card(card), &title, view.panes);
    KeyOutcome::Handled
}

/// Handles bare-sidebar Escape's new highest-priority disarm layer: clear the arming and stop,
/// leaving the flash (if any) exactly as it was and never reaching the Spell-cancel or
/// flash-dismiss code that runs when nothing is armed (D2).
fn disarm_sidebar(ui: &mut UiState) -> KeyOutcome {
    ui.disarm();
    KeyOutcome::Handled
}

/// This tick's display title for a sidebar `card`, as its row drew it — [`display_title`]'s
/// folder fallback included, so the footer clause names the Session by whatever its line would
/// have called it. Missing from `derived.cards` (a placeholder row) degrades to empty, exactly
/// like `open_rename`'s own lookup.
fn sidebar_card_title(view: &UiView<'_>, card: &CardId) -> String {
    view.derived
        .cards
        .iter()
        .find(|c| c.id == *card)
        .map(|found| crate::theme::display_title(&found.title, &found.folder))
        .unwrap_or_default()
}

/// `enter` on a selected Finder row: Jump if it is **Raised**, else Raise and stay open.
///
/// "Raised" is [`CatalogView::is_raised_now`](crate::catalog::CatalogView::is_raised_now) — this
/// tick's `Derived` *and* the Catalog's own standing, not `Derived` alone. The second clause is
/// what stops `enter` Jumping into a pane the user has just put away: for one tick after a Bury,
/// `derived` still holds that Session's Card. A row whose Card vanished between the frame and the
/// keystroke Raises instead of Jumping, which is the harmless direction.
fn enter_on(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: String,
    session: CardId,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    if view.catalog.is_raised_now(&session, view.derived) {
        ui.close_overlay();
        ui.read(&session);
        return KeyOutcome::Act(Intent::Jump { card: session });
    }
    // Stays open, and the selection stays on this row: it is about to wear a badge, and the only
    // way to see that is to still be looking at it.
    ui.open_overlay(Overlay::Finder {
        query,
        selected: Some(FinderPick::Session(session.clone())),
        scope,
    });
    KeyOutcome::Act(Intent::Raise { session })
}

/// `ctrl-s`: flips the Finder between best-match and newest-first order.
///
/// Refused, in words, while the query carries no free text. The overlay is rebuilt with the new
/// order and the selection re-anchored by identity — the row under the caret keeps its Session,
/// whatever row number it lands on.
fn toggle_finder_sort(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: String,
    selected: Option<&FinderPick>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    if !Query::parse(&query).has_free_text() {
        return nothing_to_sort(ui);
    }
    ui.set_finder_sort(ui.finder_sort().toggled());
    reopen_finder(ui, view, query, selected, scope)
}

/// `ctrl-s` with nothing to be relevant to: says why, and changes nothing.
///
/// Written out whole per vocabulary, never assembled from a [`Term`] (`ADR-0015`'s grammar rule).
fn nothing_to_sort(ui: &mut UiState) -> KeyOutcome {
    let words = ui.words();
    let (action, reason) = match words {
        Words::Necromancer => (
            "sort",
            "there is nothing to rank yet — with no words typed the Finder is pinned to newest \
             first, and sorting by match would change nothing",
        ),
        Words::Plain => (
            "sort",
            "there is nothing to rank yet — with no words typed the search is pinned to newest \
             first, and sorting by match would change nothing",
        ),
    };
    ui.report(ActionOutcome::Unavailable {
        action: action.to_owned(),
        reason: reason.to_owned(),
    });
    KeyOutcome::Handled
}

/// `enter` in a Finder with nothing selected: says why, and stays open.
///
/// A selection-less Finder is legitimate — an empty result set has nothing to select — but a key
/// that silently does nothing is how a user learns to distrust the screen, and this one used to be
/// exactly that ([`KeyOutcome::Ignored`], no feedback at all; QA finding, wave 23). Nothing ran and
/// nothing changed, so it is [`ActionOutcome::Unavailable`], never a failure.
///
/// The two absences are told apart, because the Finder already draws them apart ("Catalog not
/// loaded" against "no matches") and collapsing them here would put two claims in one sentence:
/// an unread Catalog is "we have not looked yet", an empty result set is "we looked and nothing
/// matched". The second names both ways out — widen, or close.
fn nothing_to_raise(
    ui: &mut UiState,
    view: &UiView<'_>,
    scope: Option<&FinderScope>,
) -> KeyOutcome {
    let words = ui.words();
    let reason = if view.catalog.is_loaded() {
        let widen = match (scope.is_some(), words) {
            (true, Words::Necromancer) => {
                " — backspace on an empty query widens it to the whole Catalog, esc closes"
            }
            (true, Words::Plain) => {
                " — backspace on an empty query widens it to the whole session list, esc closes"
            }
            (false, _) => " — backspace to widen the query, esc closes",
        };
        format!("nothing matches{widen}")
    } else {
        match words {
            Words::Necromancer => {
                "the Catalog has not been read yet, so there is nothing to Raise — it is read \
                 when the Finder opens; esc closes"
            }
            Words::Plain => {
                "the session list has not been read yet, so there is nothing to Show — it is \
                 read when the search opens; esc closes"
            }
        }
        .to_owned()
    };
    ui.report(ActionOutcome::Unavailable {
        action: Term::Raise.display(words).to_owned(),
        reason,
    });
    // Deliberately *not* closing: the query and the scope are exactly what the user must edit
    // next, and `esc` is the key that means "give up".
    KeyOutcome::Handled
}

/// `ctrl-t`: arms the selected Session, leaving the Finder open and fully usable (`ADR-0017`).
///
/// The overlay is rebuilt verbatim — same query, same scope, same selection — because arming
/// changes nothing about what the Finder is showing. What it changes is what `enter` and `esc`
/// mean, and what the banner says.
///
/// With nothing selected it says so and arms nothing: there is no Session to point, and a key that
/// silently did nothing is how a user learns to distrust the screen (wave 23's lesson, the same one
/// [`nothing_to_raise`] answers).
fn arm_selected(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: String,
    selected: Option<CardId>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    let Some(session) = selected else {
        return nothing_to_arm(ui, view);
    };
    // The title the banner will name it by, taken from the row the user is looking at rather than
    // re-derived: the Finder, the sidebar and the banner must call one Session one name.
    let title = finder_cards(view, &query, scope.as_ref(), ui.finder_sort())
        .into_iter()
        .find(|card| card.id == session)
        .map_or_else(String::new, |card| card.title);
    // This instant's whole pane observation: both the set of panes that may ever be a touch and
    // the baseline every later transition is measured from (`Armed`'s own fields, `ADR-0017` B2).
    ui.arm(ArmedSubject::Card(session.clone()), &title, view.panes);
    ui.open_overlay(Overlay::Finder {
        query,
        selected: Some(FinderPick::Session(session)),
        scope,
    });
    KeyOutcome::Handled
}

/// `ctrl-t` with nothing selected: says why, and arms nothing.
fn nothing_to_arm(ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    let words = ui.words();
    let (action, reason) = match (view.catalog.is_loaded(), words) {
        (true, Words::Necromancer) => (
            Term::Cast.display(words),
            "no row is selected, so there is no Session to cast — type to narrow the Finder, \
             then pick a row",
        ),
        (true, Words::Plain) => (
            Term::Cast.display(words),
            "no row is selected, so there is no session to send — type to narrow the search, \
             then pick a row",
        ),
        (false, Words::Necromancer) => (
            Term::Cast.display(words),
            "the Catalog has not been read yet, so there is no Session to cast — it is read \
             when the Finder opens",
        ),
        (false, Words::Plain) => (
            Term::Cast.display(words),
            "the session list has not been read yet, so there is no session to send — it is \
             read when the search opens",
        ),
    };
    ui.report(ActionOutcome::Unavailable {
        action: action.to_owned(),
        reason: reason.to_owned(),
    });
    KeyOutcome::Handled
}

/// `enter` while armed and choosing by touch: opens the pane picker **as a mode inside the
/// Finder** (`ADR-0017`).
///
/// Highlights the first pane worth offering, exactly as `p`'s own Portal picker does and from
/// exactly the same list ([`UiView::pickable_panes`]), so the two cannot disagree about which
/// panes agentlemancer is willing to point at.
fn open_target_picker(ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    ui.set_target_mode(TargetMode::Picker {
        selected: view.pickable_panes().first().map(|pane| pane.pane),
    });
    KeyOutcome::Handled
}

/// Every key binding while the pane picker is open **inside** the Finder (`ADR-0017`).
///
/// Deliberately the same map [`handle_portal_picker`] draws, minus its `esc`: this one's `esc` is
/// one layer of [`escape_layer`], not a close, because the Finder is still there behind it.
fn handle_target_picker(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    selected: Option<PaneId>,
) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    match key.code {
        KeyCode::Char('j') if plain => step_target_selection(ui, view, selected, Step::Forward),
        KeyCode::Down if bare => step_target_selection(ui, view, selected, Step::Forward),
        KeyCode::Char('k') if plain => step_target_selection(ui, view, selected, Step::Backward),
        KeyCode::Up if bare => step_target_selection(ui, view, selected, Step::Backward),
        KeyCode::Enter if bare => match selected {
            Some(pane) => cast_at(ui, view, pane),
            None => nothing_to_target(ui),
        },
        // **Through `escape_layer`, like every other `esc`** (`ADR-0017`, R2). The ADR calls that
        // function the single authority on the layering; answering here directly made its
        // `ClosePicker` arm dead in production, so the authority was a claim rather than a fact.
        //
        // `ctrl-t` is deliberately **not** bound here, and the ADR is what says so: re-arming
        // needs a Finder row to arm, and the picker has replaced the rows with panes. `esc`
        // first, then `ctrl-t`. `Phrase::TargetPickerKeys` does not spell that second step out —
        // it offers `j/k pick`, `enter cast`, `esc back` — and it should not: a key line names
        // what the keys *here* do, and `ctrl-t` is not one of them.
        KeyCode::Esc if bare => escape(ui),
        _ => KeyOutcome::Ignored,
    }
}

/// `↑`/`↓`/`j`/`k` inside the pane picker: moves the highlighted pane, ignored at either end or
/// with no panes at all — [`step_portal_selection`]'s twin, over the same candidate list.
fn step_target_selection(
    ui: &mut UiState,
    view: &UiView<'_>,
    selected: Option<PaneId>,
    step: Step,
) -> KeyOutcome {
    let candidates = view.pickable_panes();
    if candidates.is_empty() {
        return KeyOutcome::Ignored;
    }
    let current =
        selected.and_then(|pane| candidates.iter().position(|observed| observed.pane == pane));
    let next = match current {
        None => 0,
        Some(index) => match stepped_index(index, candidates.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    ui.set_target_mode(TargetMode::Picker {
        selected: Some(candidates[next].pane),
    });
    KeyOutcome::Handled
}

/// `enter` in a picker with nothing to point at: says why, and stays armed.
fn nothing_to_target(ui: &mut UiState) -> KeyOutcome {
    let words = ui.words();
    let (action, reason) = match words {
        Words::Necromancer => (
            Term::Cast.display(words),
            "this tick observed no pane to cast at — esc goes back, and the Session stays armed",
        ),
        Words::Plain => (
            Term::Cast.display(words),
            "this tick observed no pane to send to — esc goes back, and the session stays picked",
        ),
    };
    ui.report(ActionOutcome::Unavailable {
        action: action.to_owned(),
        reason: reason.to_owned(),
    });
    KeyOutcome::Handled
}

/// **The cast**: the one transition from "armed, and here is a destination" to an `Intent` or a
/// refusal (`ADR-0017`).
///
/// Both paths that can produce a destination go through this function — the picker's own `enter`,
/// and the shell's tick-observed touch ([`touched_pane`]) — so "may this pane be taken" is asked
/// once, by one caller, against one rule. Two implementations of that question would eventually
/// disagree, and the half they would disagree about is whether somebody's editor gets parked.
///
/// # What it returns, and what it did
///
/// - **[`KeyOutcome::Act`]** — the pane is eligible. The Session is **disarmed** and the Finder is
///   left open, so the next `ctrl-t` can point a second Session at a second pane without
///   reopening anything. The `Intent` is an ordinary [`Intent::Call`] or [`Intent::Resurrect`]
///   (`arrival_intent_for`, the same function the sidebar's come-here gesture uses) carrying
///   [`Placement::AtPane`]: casting is not a new verb, it is the two verbs agentlemancer already has,
///   aimed.
/// - **[`KeyOutcome::Handled`]** — the pane is **not** eligible. Nothing was attempted, nothing
///   moved, and the Session **stays armed**: the user missed, their intent did not change. The
///   refusal is reported in words that name the program, and the armed Session's own row shakes
///   ([`UiState::start_shake`]) — the words teach and the shake is unconditional, exactly as
///   `ADR-0005` rules for every other refusal.
/// - **[`KeyOutcome::Ignored`]** — nothing is armed, or a worktree is: it is never Cast (Arc 18,
///   D1), so the cast fails closed, emits nothing and leaves the arming as it is. Total
///   rather than a precondition: the shell calls this from a tick, and a tick can arrive after the
///   user disarmed.
///
/// Refusals are [`ActionOutcome::Unavailable`] rather than
/// [`ActionOutcome::Refused`], and the distinction is the
/// one that type already draws: **nothing ran**. No `Command` was built, no port was touched, and
/// `core::plan` was never asked — because the question is about a *pane*, and `plan` decides about
/// *Cards* (`ADR-0005`'s own boundary, `crate::target`'s module doc).
#[must_use]
pub fn cast_at(ui: &mut UiState, view: &UiView<'_>, target: PaneId) -> KeyOutcome {
    let Some(session) = ui.armed().and_then(Armed::card).cloned() else {
        return KeyOutcome::Ignored;
    };
    let facts = target_facts(view, target);
    // **Already there** (`ADR-0017`, B4): casting a living Session at the pane it is already in
    // is not an eligibility question — that pane is Card-or-costless by construction, being its
    // own Card's — and letting it through would send the user's own gesture into the mux's orphan
    // guard, whose refusal is written for the *Portal* and names it. Answered here, first, in
    // words about what the user actually did.
    if this_sessions_own_pane(view, &session, target) {
        return refuse_cast(ui, &session, already_there(ui.words(), target));
    }
    match eligibility(&facts) {
        Eligibility::CardIsTheWayBack { .. } | Eligibility::Costless { .. } => {
            // **The arming survives the keystroke** (`ADR-0017`, B3). Eligibility is only the
            // first of three places a cast can be refused; `plan`'s `TargetUnobserved` and the
            // mux's own orphan guard both answer after this `Intent` has left, and a Session
            // disarmed here would leave those two refusals landing on a plain Finder with the
            // user's intent already thrown away. `UiState::settle_cast` is what clears it, on the
            // outcome.
            ui.mark_cast_pending();
            KeyOutcome::Act(arrival_intent_for(view, session, Placement::AtPane(target)))
        }
        Eligibility::Refused(ineligible) => {
            let reason = ineligible_reason(ui.words(), target, &ineligible);
            refuse_cast(ui, &session, reason)
        }
    }
}

/// Reports one cast refusal and **keeps the arming**: the words, then the shake, then `Handled`.
///
/// The one site for all of `cast_at`'s own refusals, so "a refused target stays armed" cannot be
/// true at one of them and forgotten at another. The shake follows the **armed** Session — the row
/// the user is looking at, and the one that did not move — and is unconditional whatever
/// `hints` says about the words (`ADR-0005`).
fn refuse_cast(ui: &mut UiState, session: &CardId, reason: String) -> KeyOutcome {
    let words = ui.words();
    ui.report(ActionOutcome::Unavailable {
        action: cast_action(words).to_owned(),
        reason,
    });
    ui.start_shake(session.clone());
    KeyOutcome::Handled
}

/// Whether `target` is the pane this tick's `Derived` already verifies for `session` — the
/// already-there case (`ADR-0017`, B4).
fn this_sessions_own_pane(view: &UiView<'_>, session: &CardId, target: PaneId) -> bool {
    view.derived.cards.iter().any(|card| {
        &card.id == session
            && card
                .pane
                .as_ref()
                .is_some_and(|verified| verified.pane() == target)
    })
}

/// "It is already there" — the friendly refusal for a cast at a Session's own pane.
///
/// Whole sentences per vocabulary (`ADR-0015`'s grammar rule). It names **Jump** rather than
/// nothing, because "go and look at it" is the thing the user was one keystroke away from wanting,
/// and it says the arming survives so the next pane they point at still works.
fn already_there(words: Words, pane: PaneId) -> String {
    let pane = pane.as_u64();
    match words {
        Words::Necromancer => format!(
            "that Session is already in pane {pane}, so there is nothing to move — esc, then \
             enter, Jumps to it; or point at another pane, it is still armed"
        ),
        Words::Plain => format!(
            "that session is already in pane {pane}, so there is nothing to move — esc, then \
             enter, goes to it; or point at another pane, it is still picked"
        ),
    }
}

/// The facts [`crate::target::eligibility`] decides from, joined out of this frame's own view.
///
/// The UI's half of the join: [`UiView::occupants`] already carries what the shell attributed to
/// every pane this tick, and `derived` carries which Cards hold verified panes. Nothing is
/// re-derived — attributing a process to a Harness is knowledge this crate has no business having
/// a second opinion about ([`crate::view::PaneOccupant`]'s own docs).
///
/// `cwd` is left `None` here on purpose: it is the shell's to fill when it builds
/// [`PlanFacts`](agentlemancer_core::plan::PlanFacts), and this join exists only to answer eligibility.
/// Stated rather than left as a puzzle for a reader who finds two `TargetFacts` builders.
fn target_facts(view: &UiView<'_>, pane: PaneId) -> TargetFacts {
    let occupant = view.occupant_of(pane);
    TargetFacts {
        pane,
        cwd: None,
        commands: occupant
            .map(|occupant| occupant.commands.clone())
            .unwrap_or_default(),
        harness: occupant.and_then(|occupant| occupant.harness),
        raised_card: view
            .derived
            .cards
            .iter()
            .find(|card| {
                card.pane
                    .as_ref()
                    .is_some_and(|verified| verified.pane() == pane)
            })
            .map(|card| card.id.clone()),
    }
}

/// The word a cast's own outcomes are reported under — [`Term::Cast`], which is a **bare word**
/// and therefore exactly what the lexicon's first tier is for (`ADR-0015`).
const fn cast_action(words: Words) -> &'static str {
    Term::Cast.display(words)
}

/// Why a pane may not be taken, in `words` — **naming the program** (`ADR-0017`).
///
/// Whole sentences per vocabulary under an exhaustive `match`, never a template with a word
/// substituted in (`ADR-0015`'s grammar rule). The program names interpolated here are *data from
/// the world*, not domain words: quoting `psql` inside a sentence is what `plan`'s own refusals
/// already do with a Session's title.
fn ineligible_reason(words: Words, pane: PaneId, ineligible: &Ineligible) -> String {
    let pane = pane.as_u64();
    match (words, ineligible) {
        (Words::Necromancer, Ineligible::Program { command }) => format!(
            "pane {pane} is running {command}, and Banishing it would put it out of sight with \
             no Card to bring it back — cast at an idle shell, or at a Raised Session's pane"
        ),
        (Words::Plain, Ineligible::Program { command }) => format!(
            "pane {pane} is running {command}, and parking it would put it out of sight with no \
             row to bring it back — send it to an idle shell, or to a shown session's pane"
        ),
        (Words::Necromancer, Ineligible::Busy { commands }) => format!(
            "pane {pane} is running {}, so it is not an idle shell — cast at an idle shell, or \
             at a Raised Session's pane",
            program_list(commands)
        ),
        (Words::Plain, Ineligible::Busy { commands }) => format!(
            "pane {pane} is running {}, so it is not an idle shell — send it to an idle shell, \
             or to a shown session's pane",
            program_list(commands)
        ),
        // **The remedy names every step it takes** (`ADR-0017`, R7). The first wording said
        // "Raise it first, then cast at it", which is unperformable from where the user is
        // standing: while armed, `enter` opens the pane picker rather than Raising the selected
        // row. `esc` is the step that was missing, and leaving it out made the sentence read like
        // one keystroke when it is three.
        (Words::Necromancer, Ineligible::UnraisedSession { harness }) => format!(
            "pane {pane} holds a {} Session that is not Raised, so Banishing it would leave no \
             Card to bring it back — esc, find it, enter to Raise it, then arm and cast again",
            harness.display_name()
        ),
        (Words::Plain, Ineligible::UnraisedSession { harness }) => format!(
            "pane {pane} holds a {} session that is not shown, so parking it would leave no row \
             to bring it back — esc, find it, enter to show it, then pick and send again",
            harness.display_name()
        ),
        (Words::Necromancer, Ineligible::Unattributable) => format!(
            "nothing could be attributed to pane {pane} this tick, so agentlemancer cannot say what \
             taking it would hide — cast at a pane it can see into"
        ),
        (Words::Plain, Ineligible::Unattributable) => format!(
            "nothing could be attributed to pane {pane} this tick, so agentlemancer cannot say what \
             taking it would hide — send it to a pane it can see into"
        ),
    }
}

/// A handful of program names as prose: `zsh`, `zsh and psql`, `zsh, psql and vim`.
///
/// Not a domain sentence and not translated: these are the kernel's own strings, joined with the
/// one connective both vocabularies share.
fn program_list(commands: &[String]) -> String {
    match commands {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Reopens the Finder with a changed query or scope, re-anchoring the selection to whatever still
/// matches — the one place a keystroke rebuilds the overlay, so the selection cannot survive a
/// filter change that dropped the row it names.
fn reopen_finder(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: String,
    selected: Option<&FinderPick>,
    scope: Option<FinderScope>,
) -> KeyOutcome {
    let selected = reanchor_selected(view, &query, scope.as_ref(), ui.finder_sort(), selected);
    ui.open_overlay(Overlay::Finder {
        query,
        selected,
        scope,
    });
    KeyOutcome::Handled
}

/// `↑`/`↓` inside the Finder: moves the highlighted row (a Session, or a hidden project below
/// them), ignored at either end or with no rows.
fn step_finder_selection(
    ui: &mut UiState,
    view: &UiView<'_>,
    query: String,
    selected: Option<&FinderPick>,
    scope: Option<FinderScope>,
    step: Step,
) -> KeyOutcome {
    let items = finder_items(view, &query, scope.as_ref(), ui.finder_sort());
    if items.is_empty() {
        return KeyOutcome::Ignored;
    }
    let current_index = selected.and_then(|pick| items.iter().position(|item| item.is(pick)));
    let next_index = match current_index {
        None => 0,
        Some(index) => match stepped_index(index, items.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    let selected = Some(items[next_index].pick());
    ui.open_overlay(Overlay::Finder {
        query,
        selected,
        scope,
    });
    KeyOutcome::Handled
}

/// Every key binding while the rename overlay is open. `current` rides along unchanged on every
/// keystroke — it is read-only context, never part of the edit buffer.
fn handle_rename(
    key: KeyEvent,
    ui: &mut UiState,
    card: CardId,
    current: String,
    mut input: String,
) -> KeyOutcome {
    match key.code {
        KeyCode::Char(ch) if is_plain(key.modifiers) => {
            input.push(ch);
            ui.open_overlay(Overlay::Rename {
                card,
                current,
                input,
            });
            KeyOutcome::Handled
        }
        KeyCode::Backspace if is_bare(key.modifiers) => {
            input.pop();
            ui.open_overlay(Overlay::Rename {
                card,
                current,
                input,
            });
            KeyOutcome::Handled
        }
        KeyCode::Enter if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Act(Intent::Rename { card, alias: input })
        }
        KeyCode::Esc if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

/// The Harnesses Summon can start, in the fixed order the overlay cycles through.
///
/// The length `3` here is deliberate, not a shortcut: `HarnessKind::ALL` fails to compile against
/// it the moment a fourth Harness exists, so this array cannot silently go stale (H1).
const SUMMON_PROGRAMS: [HarnessKind; 3] = HarnessKind::ALL;

/// Moves the highlighted Summon harness one `Step`, wrapping.
fn step_program(
    ui: &mut UiState,
    (folder, harness, landing): (PathBuf, HarnessKind, Option<SummonLanding>),
    step: Step,
) -> KeyOutcome {
    let len = SUMMON_PROGRAMS.len();
    let index = SUMMON_PROGRAMS
        .iter()
        .position(|candidate| *candidate == harness)
        .unwrap_or(0);
    let next = match step {
        Step::Forward => (index + 1) % len,
        // `len - 1` never underflows: `SUMMON_PROGRAMS` is a fixed, non-empty array.
        Step::Backward => (index + len - 1) % len,
    };
    let harness = SUMMON_PROGRAMS[next];
    ui.open_overlay(Overlay::Summon {
        folder,
        harness,
        landing,
    });
    KeyOutcome::Handled
}

/// Every key binding while the Summon overlay is open.
fn handle_summon(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    (folder, harness, landing): (PathBuf, HarnessKind, Option<SummonLanding>),
) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    let state = (folder.clone(), harness, landing.clone());
    match key.code {
        KeyCode::Char('j') if plain => step_program(ui, state, Step::Forward),
        KeyCode::Down | KeyCode::Right if bare => step_program(ui, state, Step::Forward),
        KeyCode::Char('k') if plain => step_program(ui, state, Step::Backward),
        KeyCode::Up | KeyCode::Left if bare => step_program(ui, state, Step::Backward),
        // The commit key chooses the placement — the same three the list's own gestures offer, so
        // a Summon can be aimed like any other arrival. Safe as bare letters only because this
        // overlay has no text field; see the module docs. On a worktree `enter` lands with it
        // (L7, `ADR-0044`).
        KeyCode::Enter if bare => match landing {
            Some(landing) => land(ui, view, harness, landing),
            None => summon(ui, harness, folder, DEFAULT_PLACEMENT),
        },
        KeyCode::Char('t') if plain => summon(ui, harness, folder, Placement::NewTab),
        KeyCode::Char('w') if plain => summon(ui, harness, folder, Placement::NewWindow),
        KeyCode::Esc if bare => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

/// Closes the Summon overlay and emits the `Intent` its commit key chose.
fn summon(
    ui: &mut UiState,
    harness: HarnessKind,
    folder: PathBuf,
    placement: Placement,
) -> KeyOutcome {
    ui.close_overlay();
    KeyOutcome::Act(Intent::Summon {
        harness,
        folder,
        placement,
    })
}

/// `enter` in a Summon opened for a worktree (L7, `ADR-0044`): decided by the rule `gentle summon`
/// uses ([`summon_landing`]) over the places on screen — none: a new tab; one: a split beside it;
/// two or more: the place picker, the choice the operator's. A worktree this frame does not draw
/// (the one `n` just created, before the next gather) has no place: a new tab. `plan`
/// revalidates whatever is sent.
fn land(
    ui: &mut UiState,
    view: &UiView<'_>,
    harness: HarnessKind,
    landing: SummonLanding,
) -> KeyOutcome {
    ui.close_overlay();
    let SummonLanding { chamber, title } = landing;
    let landing = match find_chamber(view.derived, &chamber) {
        None => LandingChoice::NewTab,
        Some((_, found)) => {
            let places: Vec<LandingPane> = found
                .places
                .iter()
                .map(|place| LandingPane {
                    pane: place.pane.pane(),
                    window: place.window,
                    tab: place.tab,
                    cwd: Some(place.cwd.clone()),
                    parked: place.parked,
                })
                .collect();
            match summon_landing(&places, ranked_place(found, ui), false) {
                Landing::NewTab => LandingChoice::NewTab,
                Landing::Beside {
                    pane,
                    chosen: Chosen::OnlyPlace,
                } => LandingChoice::Beside(pane),
                Landing::Beside {
                    pane,
                    chosen: Chosen::Preferred { .. } | Chosen::FirstInTabOrder { .. },
                } => {
                    ui.open_overlay(Overlay::LandingPicker {
                        chamber,
                        harness,
                        title,
                        selected: pane,
                    });
                    return KeyOutcome::Handled;
                }
            }
        }
    };
    KeyOutcome::Act(Intent::SummonWithChamber {
        harness,
        chamber,
        title,
        landing,
    })
}

/// Every key binding while the place picker is open: `j`/`k`/`↑`/`↓` move over this frame's
/// non-parked places, `enter` lands beside the highlighted one, `esc` closes. `enter` sends the
/// highlighted pane as it is, even when this frame no longer lists it: `plan` refuses a stale one
/// honestly (`UnknownChamber`, `PlaceGone`, `PlaceParked`) rather than this crate substituting
/// another.
fn handle_landing_picker(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    (chamber, harness, title): (
        ChamberId,
        HarnessKind,
        Option<agentlemancer_core::domain::InertText>,
    ),
    selected: PaneId,
) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    let step = match key.code {
        KeyCode::Char('j') if plain => Step::Forward,
        KeyCode::Down if bare => Step::Forward,
        KeyCode::Char('k') if plain => Step::Backward,
        KeyCode::Up if bare => Step::Backward,
        KeyCode::Enter if bare => {
            ui.close_overlay();
            return KeyOutcome::Act(Intent::SummonWithChamber {
                harness,
                chamber,
                title,
                landing: LandingChoice::Beside(selected),
            });
        }
        KeyCode::Esc if bare => {
            ui.close_overlay();
            return KeyOutcome::Handled;
        }
        _ => return KeyOutcome::Ignored,
    };
    step_landing_selection(ui, view, (chamber, harness, title), selected, step)
}

/// `↑`/`↓`/`j`/`k` (and the wheel) inside the place picker: moves the highlight over this frame's
/// non-parked places, ignored at either end or when the worktree is no longer drawn. A highlight
/// this frame no longer lists re-anchors to the first place.
fn step_landing_selection(
    ui: &mut UiState,
    view: &UiView<'_>,
    (chamber, harness, title): (
        ChamberId,
        HarnessKind,
        Option<agentlemancer_core::domain::InertText>,
    ),
    selected: PaneId,
    step: Step,
) -> KeyOutcome {
    let Some((_, found)) = find_chamber(view.derived, &chamber) else {
        return KeyOutcome::Ignored;
    };
    let places = crate::view::landing_places(found);
    let next = match places
        .iter()
        .position(|place| place.pane.pane() == selected)
    {
        None => 0,
        Some(index) => match stepped_index(index, places.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    let Some(place) = places.get(next) else {
        return KeyOutcome::Ignored;
    };
    let selected = place.pane.pane();
    ui.open_overlay(Overlay::LandingPicker {
        chamber,
        harness,
        title,
        selected,
    });
    KeyOutcome::Handled
}

/// `p`: opens the Portal pane picker over this tick's panes, with the first one highlighted.
///
/// Opens even when the tick observed no pickable panes at all: the overlay then says so, which is
/// a more useful answer than a key that appears to do nothing (the mux may be unreadable, and the
/// notices say why). agentlemancer's own pane, and any pane parked in the Shadowrealm, are excluded
/// from the candidates ([`UiView::pickable_panes`]) — never offered as the Portal in the first
/// place, rather than merely refused later if picked.
fn open_portal_picker(ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    ui.open_overlay(Overlay::PortalPicker {
        selected: view.pickable_panes().first().map(|pane| pane.pane),
    });
    KeyOutcome::Handled
}

/// Every key binding while the Portal picker is open.
///
/// `enter` designates the highlighted pane and closes; there is no confirmation, because
/// designating the Portal changes nothing about anybody's Session — it only tells the *next* arrival
/// where to land, and pressing `p` again replaces it.
fn handle_portal_picker(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    selected: Option<PaneId>,
) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    let bare = is_bare(key.modifiers);
    match key.code {
        KeyCode::Char('j') if plain => step_portal_selection(ui, view, selected, Step::Forward),
        KeyCode::Down if bare => step_portal_selection(ui, view, selected, Step::Forward),
        KeyCode::Char('k') if plain => step_portal_selection(ui, view, selected, Step::Backward),
        KeyCode::Up if bare => step_portal_selection(ui, view, selected, Step::Backward),
        KeyCode::Enter if bare => match selected {
            Some(pane)
                if view
                    .pickable_panes()
                    .iter()
                    .any(|observed| observed.pane == pane) =>
            {
                ui.close_overlay();
                KeyOutcome::DesignatePortal(pane)
            }
            // Nothing highlighted, a pane that stopped being observed while the overlay was
            // open, or (defense in depth) agentlemancer's own pane, which `pickable_panes` never
            // offers but a stale `selected` from a resized frame could in principle still name.
            Some(_) | None => KeyOutcome::Ignored,
        },
        KeyCode::Esc if bare => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

/// `↑`/`↓`/`j`/`k` inside the Portal picker: moves the highlighted pane, ignored at either end or
/// with no panes at all.
fn step_portal_selection(
    ui: &mut UiState,
    view: &UiView<'_>,
    selected: Option<PaneId>,
    step: Step,
) -> KeyOutcome {
    let candidates = view.pickable_panes();
    if candidates.is_empty() {
        return KeyOutcome::Ignored;
    }
    let current =
        selected.and_then(|pane| candidates.iter().position(|observed| observed.pane == pane));
    let next = match current {
        None => 0,
        Some(index) => match stepped_index(index, candidates.len(), step) {
            Some(next) => next,
            None => return KeyOutcome::Ignored,
        },
    };
    ui.open_overlay(Overlay::PortalPicker {
        selected: Some(candidates[next].pane),
    });
    KeyOutcome::Handled
}

/// Every key binding while `d`'s second dialog is open (`ADR-0055`). Printable characters append
/// to the field — `y`, `j` and `k` included: there is no Yes shortcut and no vim scroll here, a
/// name may contain them — and only the non-letter keys scroll the body. `enter` submits only the
/// exact basename, compared byte for byte; anything else keeps the dialog open and says so
/// inline, writing nothing. `esc` closes, writing nothing and claiming nothing.
fn handle_force_remove(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
    (offer, mut input): (Box<ForceOffer>, String),
) -> KeyOutcome {
    if !matches!(key.code, KeyCode::Char(_))
        && let Some(outcome) = scroll_page(key, ui, view, frame)
    {
        return outcome;
    }
    match key.code {
        KeyCode::Esc if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        KeyCode::Enter if is_bare(key.modifiers) => {
            if input.as_bytes() == offer.name().as_bytes() {
                ui.close_overlay();
                KeyOutcome::Act(Intent::ForceRemoveWorktree {
                    offer,
                    typed: input,
                    facts: None,
                    loss: None,
                    locked: None,
                })
            } else {
                ui.edit_force_remove(input, true);
                KeyOutcome::Handled
            }
        }
        KeyCode::Backspace if is_bare(key.modifiers) => {
            input.pop();
            ui.edit_force_remove(input, false);
            KeyOutcome::Handled
        }
        KeyCode::Char(typed) if is_plain(key.modifiers) => {
            input.push(typed);
            ui.edit_force_remove(input, false);
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

/// Every key binding while the confirmation overlay is open.
fn handle_confirm(key: KeyEvent, ui: &mut UiState, confirmation: &Confirmation) -> KeyOutcome {
    let plain = is_plain(key.modifiers);
    match key.code {
        // `Y` as well as `y`: shift is not a different answer, and a user holding shift from
        // the previous keystroke must not have their confirmation silently swallowed.
        KeyCode::Char('y' | 'Y') if plain => {
            let intent = confirmation.confirmed();
            ui.close_overlay();
            KeyOutcome::Act(intent)
        }
        // `enter` answers the *default* (`ADR-0020`, D8) — `Yes` for every confirmation this
        // codebase shipped before this arc (unchanged behaviour), `No` for the archive dialog
        // alone.
        KeyCode::Enter if is_bare(key.modifiers) => match confirmation.default {
            ConfirmationDefault::Yes => {
                let intent = confirmation.confirmed();
                ui.close_overlay();
                KeyOutcome::Act(intent)
            }
            ConfirmationDefault::No => {
                ui.close_overlay();
                KeyOutcome::Handled
            }
        },
        KeyCode::Char('n' | 'N') if plain => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        KeyCode::Esc if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        // `space` — `d`'s dialog's branch box (`ADR-0043`, L19): the box and the answer flip
        // together; any other dialog has no box.
        KeyCode::Char(' ') if plain => match confirmation.toggle_branch() {
            Some(next) => {
                ui.open_overlay(Overlay::Confirm(next));
                KeyOutcome::Handled
            }
            None => KeyOutcome::Ignored,
        },
        _ => KeyOutcome::Ignored,
    }
}

/// Every key binding while a read-only overlay — the notices list or the key map — is open.
///
/// One handler for both because they have exactly one binding between them and no state to edit;
/// two copies of "esc closes" would be two places for it to stop being true.
fn handle_read_only_overlay(key: KeyEvent, ui: &mut UiState) -> KeyOutcome {
    match key.code {
        KeyCode::Esc if is_bare(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        _ => KeyOutcome::Ignored,
    }
}

/// The keys that scroll a page that overflows its body — the confirmation, the notices list
/// (`ADR-0045`) and the key map (counted in whole entries, `render::page_scroll_limit`):
/// `j`/`↓` one line down, `k`/`↑` one up, `PageDown`/`PageUp` a body height,
/// `Home`/`End` the top and the limit, clamped to `0..=limit`. `None` when `key` is none of them;
/// a press that moves nothing is [`KeyOutcome::Ignored`]. With no `frame` nothing scrolls.
fn scroll_page(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> Option<KeyOutcome> {
    let bare = is_bare(key.modifiers);
    let plain = is_plain(key.modifiers);
    let (forward, by) = match key.code {
        KeyCode::Down if bare => (true, 1_u16),
        KeyCode::Char('j') if plain => (true, 1),
        KeyCode::Up if bare => (false, 1),
        KeyCode::Char('k') if plain => (false, 1),
        KeyCode::PageDown | KeyCode::PageUp if bare => {
            let height = frame.map_or(1, |frame| overlay_layout(frame.content).0.height.max(1));
            (key.code == KeyCode::PageDown, height)
        }
        KeyCode::Home | KeyCode::End if bare => (key.code == KeyCode::End, u16::MAX),
        _ => return None,
    };
    let limit = frame.map_or(0, |frame| crate::render::page_scroll_limit(view, ui, frame));
    let current = ui.overlay_scroll().min(limit);
    let next = if forward {
        current.saturating_add(by).min(limit)
    } else {
        current.saturating_sub(by)
    };
    if next == current {
        return Some(KeyOutcome::Ignored);
    }
    ui.set_overlay_scroll(next);
    Some(KeyOutcome::Handled)
}

/// `R` (`ADR-0045`, L20): on a repository's header, puts the list in sweep for that project — open
/// or folded: a folded project's rows are drawn for the sweep only and no fold is written — and
/// asks the shell to read each worktree's facts; on any other row, or a plain folder, `~` or
/// `(no folder)`, says why and does nothing.
fn open_sweep(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    use agentlemancer_core::domain::CryptKind;
    let header = match ui.selection() {
        Some(selection @ Selection::Crypt(crypt))
            if selection_is_on_screen(on_screen, selection) =>
        {
            Some(crypt.clone())
        }
        Some(_) | None => None,
    };
    let Some(crypt) = header.and_then(|id| view.derived.crypts.iter().find(|crypt| crypt.id == id))
    else {
        ui.flash_phrase(Phrase::SweepNeedsHeader);
        return KeyOutcome::Handled;
    };
    let refusal = match &crypt.kind {
        CryptKind::Folder => Some(Phrase::SweepInPlainFolder),
        CryptKind::Home => Some(Phrase::SweepInHome),
        CryptKind::NoFolder => Some(Phrase::SweepInNoFolder),
        CryptKind::Repository { .. } => None,
    };
    if let Some(phrase) = refusal {
        ui.flash_phrase(phrase);
        return KeyOutcome::Handled;
    }
    let reveal = view.tracking.is_folded(&Fold::Crypt(crypt.id.clone()));
    ui.enter_sweep(
        crypt.id.clone(),
        crypt
            .chambers
            .iter()
            .map(|chamber| chamber.id.clone())
            .collect(),
        crypt.cards.iter().cloned().collect(),
        reveal,
    );
    KeyOutcome::SurveySweep {
        crypt: crypt.id.clone(),
        folders: crypt
            .chambers
            .iter()
            .filter(|chamber| sweep_hold(chamber).is_none())
            .map(|chamber| chamber.id.as_path().to_path_buf())
            .collect(),
    }
}

/// `P` (`ADR-0056`): on a repository's header, opens the prune overlay in its reading stage and
/// asks the shell to survey the stale registrations off the UI thread; on any other row, a plain
/// folder, `~` or `(no folder)`, says why and does nothing.
fn open_prune(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    use agentlemancer_core::domain::CryptKind;
    let header = match ui.selection() {
        Some(selection @ Selection::Crypt(crypt))
            if selection_is_on_screen(on_screen, selection) =>
        {
            Some(crypt.clone())
        }
        Some(_) | None => None,
    };
    let Some(crypt) = header.and_then(|id| view.derived.crypts.iter().find(|crypt| crypt.id == id))
    else {
        ui.flash_words(agentlemancer_core::prune::NEEDS_HEADER);
        return KeyOutcome::Handled;
    };
    let refusal = match &crypt.kind {
        CryptKind::Folder => Some(agentlemancer_core::prune::IN_PLAIN_FOLDER),
        CryptKind::Home => Some(agentlemancer_core::prune::IN_HOME),
        CryptKind::NoFolder => Some(agentlemancer_core::prune::IN_NO_FOLDER),
        CryptKind::Repository { .. } => None,
    };
    if let Some(words) = refusal {
        ui.flash_words(words);
        return KeyOutcome::Handled;
    }
    ui.open_prune_reading(crypt.id.clone(), crypt_title(crypt));
    KeyOutcome::SurveyPrune {
        crypt: crypt.id.clone(),
    }
}

/// Every key binding while `P`'s overlay is open (`ADR-0056`). Reading: only `esc` leaves. Preview:
/// `y` is Yes at once; `n` and `esc` close, writing nothing; `tab`, `left` and `right` move the
/// marked answer (`[No]` on opening) and write nothing; `enter` answers the marked one; the
/// scroll keys move the body. Any other key is ignored and the overlay stays.
fn handle_prune(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
    stage: PruneStage,
) -> KeyOutcome {
    let bare = is_bare(key.modifiers);
    let PruneStage::Preview { preview, answer } = stage else {
        return if key.code == KeyCode::Esc && bare {
            ui.close_overlay();
            KeyOutcome::Handled
        } else {
            KeyOutcome::Ignored
        };
    };
    if let Some(outcome) = scroll_page(key, ui, view, frame) {
        return outcome;
    }
    let yes = |ui: &mut UiState, preview: Box<PrunePreview>| {
        ui.close_overlay();
        KeyOutcome::RunPrune { preview: *preview }
    };
    match key.code {
        KeyCode::Char('y' | 'Y') if is_plain(key.modifiers) => yes(ui, preview),
        KeyCode::Char('n' | 'N') if is_plain(key.modifiers) => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        KeyCode::Esc if bare => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        KeyCode::Tab if bare => {
            ui.mark_prune_answer(match answer {
                PruneAnswer::No => PruneAnswer::Yes,
                PruneAnswer::Yes => PruneAnswer::No,
            });
            KeyOutcome::Handled
        }
        KeyCode::Left if bare => {
            ui.mark_prune_answer(PruneAnswer::Yes);
            KeyOutcome::Handled
        }
        KeyCode::Right if bare => {
            ui.mark_prune_answer(PruneAnswer::No);
            KeyOutcome::Handled
        }
        KeyCode::Enter if bare => match answer {
            PruneAnswer::Yes => yes(ui, preview),
            PruneAnswer::No => {
                ui.close_overlay();
                KeyOutcome::Handled
            }
        },
        _ => KeyOutcome::Ignored,
    }
}

/// Every key binding while the list is in sweep (`ADR-0045`): selection moves as in the list,
/// `space` toggles a box, `enter` asks the one question, `esc` leaves with nothing written, `?`
/// and `!` open their overlays over the sweep, `q` quits, and anything else says what the sweep
/// binds.
fn handle_sweep(
    key: KeyEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: Option<&FrameLayout>,
) -> KeyOutcome {
    let all_rows = ui.list_rows(view);
    let on_screen = on_screen_rows(frame, &all_rows);
    let bare = is_bare(key.modifiers);
    let plain = is_plain(key.modifiers);
    match key.code {
        KeyCode::Down if bare => navigate(&all_rows, ui, Step::Forward),
        KeyCode::Up if bare => navigate(&all_rows, ui, Step::Backward),
        KeyCode::Char('j') if plain => navigate(&all_rows, ui, Step::Forward),
        KeyCode::Char('k') if plain => navigate(&all_rows, ui, Step::Backward),
        KeyCode::Char(' ') if plain => sweep_space(ui, view, &on_screen),
        KeyCode::Enter if bare => sweep_enter(ui, view),
        KeyCode::Esc if bare => {
            ui.leave_sweep();
            KeyOutcome::Handled
        }
        KeyCode::Char('!') if plain => {
            ui.open_overlay(Overlay::Notices);
            KeyOutcome::Handled
        }
        KeyCode::Char('?') if plain => {
            ui.open_overlay(Overlay::Help);
            KeyOutcome::Handled
        }
        KeyCode::Char('q') if plain => KeyOutcome::Quit,
        _ => {
            ui.flash_phrase(Phrase::SweepKeys);
            KeyOutcome::Handled
        }
    }
}

/// A worktree row's mark and note in the sweep: `None` when the row is not a worktree of the
/// swept project.
pub(crate) fn swept_mark(
    ui: &UiState,
    view: &UiView<'_>,
    chamber: &ChamberId,
) -> Option<(SweepMark, agentlemancer_core::sweep::SweepNote)> {
    let sweep = ui.sweep()?;
    let (crypt, found) = find_chamber(view.derived, chamber)?;
    if crypt.id != sweep.crypt {
        return None;
    }
    let entry = sweep.rows.get(&found.id);
    Some(sweep_row(
        found,
        entry.is_some(),
        entry.and_then(|entry| entry.verdict.as_ref()),
        entry.is_some_and(|entry| entry.checked),
    ))
}

/// `space` in sweep: toggles the selected row's box; on a worktree row with no box says why, in
/// full; on any other row says the row is not in the sweep.
fn sweep_space(ui: &mut UiState, view: &UiView<'_>, on_screen: &[Row]) -> KeyOutcome {
    let chamber = match ui.selection() {
        Some(selection @ Selection::Chamber(chamber))
            if selection_is_on_screen(on_screen, selection) =>
        {
            Some(chamber.clone())
        }
        Some(_) | None => None,
    };
    let Some((chamber, (mark, note))) =
        chamber.and_then(|id| swept_mark(ui, view, &id).map(|found| (id, found)))
    else {
        ui.flash_phrase(Phrase::SweepNoRow);
        return KeyOutcome::Handled;
    };
    match mark {
        SweepMark::Checked | SweepMark::Unchecked => ui.toggle_sweep(&chamber),
        SweepMark::Reading | SweepMark::NoBox => ui.report(ActionOutcome::Unavailable {
            action: "Sweep".to_owned(),
            reason: note.words(ui.words()),
        }),
    }
    KeyOutcome::Handled
}

/// `enter` in sweep: waits for every box to be drawn, refuses an empty selection, and otherwise
/// asks the shell for the one question over every checked row, in the project's row order.
fn sweep_enter(ui: &mut UiState, view: &UiView<'_>) -> KeyOutcome {
    let Some(sweep) = ui.sweep() else {
        return KeyOutcome::Ignored;
    };
    let Some(crypt) = view
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == sweep.crypt)
    else {
        ui.leave_sweep();
        return KeyOutcome::Handled;
    };
    let mut picks = Vec::new();
    let mut reading = false;
    for chamber in &crypt.chambers {
        let Some((mark, _)) = swept_mark(ui, view, &chamber.id) else {
            continue;
        };
        match mark {
            SweepMark::Reading => reading = true,
            SweepMark::Checked => {
                let verdict = sweep
                    .rows
                    .get(&chamber.id)
                    .and_then(|entry| entry.verdict.as_ref());
                if let Some(SweepVerdict::Candidate(candidate)) = verdict {
                    picks.push(SweepPick {
                        folder: chamber.id.as_path().to_path_buf(),
                        choice: candidate.choice.clone(),
                        open_panes: candidate.open_panes.clone(),
                        buried: candidate.buried,
                    });
                }
            }
            SweepMark::Unchecked | SweepMark::NoBox => {}
        }
    }
    let crypt = sweep.crypt.clone();
    if reading {
        ui.flash_phrase(Phrase::SweepStillReading);
        return KeyOutcome::Handled;
    }
    if picks.is_empty() {
        ui.flash_phrase(Phrase::SweepNothingChecked);
        return KeyOutcome::Handled;
    }
    KeyOutcome::Act(Intent::Sweep {
        crypt,
        picks,
        answer: SweepAnswer::Ask,
    })
}

/// A click on a list row while the list is in sweep: it selects the row and, on a listed row whose
/// mark is a box, toggles it. It never arms, never Jumps and never folds; every other click is
/// ignored (`ADR-0045`).
fn click_sweep_row(row: &Row, ui: &mut UiState, view: &UiView<'_>, gesture: Click) -> KeyOutcome {
    if gesture != Click::Plain {
        return KeyOutcome::Ignored;
    }
    let Some(selection) = row.selection() else {
        return KeyOutcome::Ignored;
    };
    ui.select(selection);
    if let Row::ChamberRow { chamber, .. } = row
        && let Some((SweepMark::Checked | SweepMark::Unchecked, _)) = swept_mark(ui, view, chamber)
    {
        ui.toggle_sweep(chamber);
    }
    KeyOutcome::Handled
}

// ---- mouse ------------------------------------------------------------------------------------

/// Turns one mouse event into an outcome, against this frame's view and the terminal size the
/// frame was drawn into.
///
/// Returns the same [`KeyOutcome`] [`handle_key`] does: a click is not a different kind of
/// input, only a different way of naming a row, and the shell already has one `match` over the
/// four outcomes — it does not need a second. `width` and `height` must be the same terminal
/// size [`TerminalSession::draw`](crate::terminal::TerminalSession::draw) was last called with
/// (read back through [`TerminalSession::size`](crate::terminal::TerminalSession::size)): mouse
/// coordinates are terminal cells, and hit-testing against a stale size would let a click land
/// on a row it did not visually land on.
///
/// # Bindings
///
/// | Overlay | Event | Effect |
/// |---|---|---|
/// | none (list) | wheel up / down | move the selection, same as `k`/`j` — clamped at either end |
/// | none (list) | left click on a row's **fold arrow** — the arrow's cell or the cell after it ([`crate::render::PlacedRow::fold`]): a project header's, a worktree row's, an agent row's Lineage | select the row and toggle its fold, **absolutely** ([`Intent::SetFold`], Rule F — see the module docs); never arms (`ADR-0037`, Q4) |
/// | none (list) | left click on a Crypt header elsewhere | select it — nothing else (`ADR-0037`); `enter` and `space` toggle it |
/// | none (list) | left click on a worktree row elsewhere | select it; on the row that is **already selected**, **arm** it ([`ArmedSubject::Chamber`]; it replaces an armed Card); on the row that is **already armed**, go there as `enter` does (`go_to_chamber`) **and disarm** — select, arm, go (`ADR-0037` "A worktree row's clicks", amending `ADR-0031` T5). An armed worktree is disarmed by a plain click on any other row a click can select; a section header or the divider leaves it armed |
/// | none (list) | **right** click on the worktree that is **already armed** | select it and **disarm** — [`KeyOutcome::Handled`], no [`Intent`] |
/// | none (list) | any other **right** click, or a **ctrl+left** click, on a worktree row | [`KeyOutcome::Ignored`] — a worktree is never Cast and has nothing to Call |
/// | none (list) | left click on a Card row that is **not the selection** (an attention row, an agent row or a folded ancestor; either line of a grown row) | select it — nothing else: no arming, no [`Intent`], and an arming on another Card stays (`ADR-0035` Y4) |
/// | none (list) | left click on the **selected** Card, not armed | arm it (`arm_sidebar_card`, the same [`UiState::arm`] the Finder's `ctrl-t` calls) — the first half of the two-click cast (`ADR-0025` D2, as amended by `ADR-0035` Y4) |
/// | none (list) | left click on a row of the Card that is **already armed** — its attention row or its agent row, selected or not (the arming is the Card's, `ADR-0037`) | emit the same [`Intent`] `enter` would (`enter_intent_for`): [`Intent::Jump`], whatever the Card's state is — **and disarm**, so a user who changed their mind is one click from where they started |
/// | none (list) | **right** click on the Card that is **already armed**, selected or not | select it and **disarm** — [`KeyOutcome::Handled`], no [`Intent`]: the mouse's way back from an arming, the one a double click on an unselected Card ends in (Arc 17 follow-up) |
/// | none (list) | any other **right** click, or a **ctrl+left** click (armed Card included), on a Card | select it **and** do what the come-here gesture does (`arrival_intent_for`): [`Intent::Call`] at the default arrival, or [`Intent::Resurrect`] there when the Card is Dead |
/// | none (list) | right / ctrl+left click on a Crypt header | [`KeyOutcome::Ignored`] — a header names no Card, and there is nothing to Call |
/// | none (list) | click on a section header or the divider | [`KeyOutcome::Ignored`] — passive ink |
/// | none (list) | click on the footer (including the notice badge), the "… n more" leftover line, or past the last row | [`KeyOutcome::Ignored`] |
/// | none (cockpit) | any click on one of the detail pane's action labels ([`crate::render::DetailLayout::action_zones`]) | exactly what that label's key does: [`handle_key`] with the same state and view (R32) |
/// | none (cockpit) | a click anywhere else in the detail pane | [`KeyOutcome::Ignored`] |
/// | Finder | wheel up / down | move the highlighted match, same as `↑`/`↓` — clamped at either end |
/// | Finder | left click on either line of a match's two-line card | select that match — `enter` is still what Raises it |
/// | Finder | click on the query line, the overlay's chrome, or elsewhere | [`KeyOutcome::Ignored`] |
/// | rename / summon / Portal picker / confirm / notices / help | anything | [`KeyOutcome::Ignored`] — these overlays bind no mouse; a text field, a two-item picker, a yes/no answer, or a page of text has nothing for a click or a wheel to mean |
///
/// **Both spellings of "the other click" are bound deliberately.** On macOS a ctrl+left click is
/// frequently synthesised into a right click before any harness sees it, and just as frequently
/// is not — it depends on the terminal, the input device, and the user's own settings. Binding
/// only one of them would make Call work on some machines and silently do nothing on others,
/// which is a worse failure than binding both: the two mean the same thing everywhere except on
/// the armed Card, where the right click alone disarms. ctrl+left stays the Call there, so a
/// machine that synthesises one into the other loses nothing it had.
///
/// **A click retires a flash the user saw while a Card is armed**, exactly as a key does
/// ([`handle_key`]): any button press, never its release (the second half of the click that may
/// have raised the flash) and never a wheel tick.
///
/// Middle buttons, drags, and hover bind nothing anywhere ([`KeyOutcome::Ignored`]);
/// [`crate::terminal::read_event`] has already dropped bare cursor movement before it reaches
/// here.
#[must_use]
pub fn handle_mouse(
    mouse: MouseEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    width: u16,
    height: u16,
) -> KeyOutcome {
    let frame = crate::render::frame_layout(view, ui, Rect::new(0, 0, width, height));
    handle_mouse_in(mouse, ui, view, &frame, None)
}

/// [`handle_mouse`] for a mouse event that reached the shell **behind other input of the same
/// batch that changed what is drawn**: no frame has shown that change yet, so the event is
/// hit-tested against `drawn` — the layout of the last frame that actually reached the terminal,
/// which is what the user clicked on — read with `drawn_ui`, the UI state that frame was drawn
/// from, and acted on only when the target it names there is still that target now.
///
/// - A wheel step names no place: it moves from wherever the selection now is, as a queued `j` or
///   `k` does — exactly [`handle_mouse`]'s binding.
/// - A list row is named by its [`Selection`]: the click is [`handle_mouse`]'s click on the
///   current list's row with that identity, whichever line it is on now.
/// - An action label — the detail pane's, the full-screen Finder's — is its key while the pane the
///   state now draws describes the same subject and still offers that key; the Finder pane's
///   heading or overflow line opens every fact while it describes the same subject.
/// - The Finder's `✕` closes whatever Finder is open now; its sort indicator toggles while the
///   Finder lists the same query and scope in the same order; a row is selected while the Finder
///   lists the same query and scope and that row is still among them.
/// - A confirmation's Yes or No answers it while the same confirmation is open.
/// - The footer, the chrome, and every overlay that binds no click land on nothing, exactly as in
///   [`handle_mouse`].
///
/// A target whose overlay has closed or been replaced, or whose row or subject is gone, is
/// [`KeyOutcome::Ignored`]: a click is never moved onto something it did not land on, and the
/// next frame shows the user the truth. A target still there is acted on exactly as
/// [`handle_mouse`] acts on it.
///
/// `drawn`'s area is the size the event is resolved at: the caller hands in a frame drawn at the
/// size the event arrived in.
#[must_use]
pub fn handle_mouse_as_drawn(
    mouse: MouseEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    drawn: &FrameLayout,
    drawn_ui: &UiState,
) -> KeyOutcome {
    let frame = crate::render::frame_layout(view, ui, drawn.area);
    handle_mouse_in(mouse, ui, view, &frame, Some((drawn, drawn_ui)))
}

/// [`handle_mouse`] resolved against `frame`, the current state's one geometry at the size the
/// click arrived in (R22). The footer's rows, the list's row placements, the detail pane's
/// action zones and the info overlay's scroll bound are all read from it; a zone's key is
/// dispatched through [`handle_key_in`] with the same `frame`, so nothing along the way
/// recomputes a footer, a height or a row's place. With `drawn` — a frame drawn and the UI state
/// it was drawn from — a click is hit-tested against that frame instead and checked against the
/// state now ([`handle_mouse_as_drawn`]).
fn handle_mouse_in(
    mouse: MouseEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: &FrameLayout,
    drawn: Option<(&FrameLayout, &UiState)>,
) -> KeyOutcome {
    // The title screen has no hit zone and the footer none: with no overlay open every event is
    // ignored (ADR-0054); with help open, today's handling.
    if startup_held(ui) && matches!(ui.overlay(), Overlay::None) {
        return KeyOutcome::Ignored;
    }
    // A press — any button — is the user acting again; a release or a wheel tick is not.
    let raised_before = matches!(mouse.kind, MouseEventKind::Down(_)).then(|| ui.flashes_raised());
    // Captured before dispatch: the arming rule below asks which *surface* the click hit, not
    // which overlay the handler left open.
    let on_bare_sidebar = matches!(ui.overlay(), Overlay::None);
    let outcome = match mouse.kind {
        MouseEventKind::ScrollUp => scroll(ui, view, Step::Backward, frame),
        MouseEventKind::ScrollDown => scroll(ui, view, Step::Forward, frame),
        MouseEventKind::Down(MouseButton::Left)
            if mouse.modifiers.contains(KeyModifiers::CONTROL) =>
        {
            click_seen(mouse, ui, view, (frame, drawn), Click::Arrive)
        }
        MouseEventKind::Down(MouseButton::Left) => {
            click_seen(mouse, ui, view, (frame, drawn), Click::Plain)
        }
        MouseEventKind::Down(MouseButton::Right) => {
            click_seen(mouse, ui, view, (frame, drawn), Click::Right)
        }
        // Any other button is a press elsewhere: it takes an armed Spell off and binds nothing.
        MouseEventKind::Down(_) => {
            ui.disarm_spell();
            KeyOutcome::Ignored
        }
        _ => KeyOutcome::Ignored,
    };

    // D2's same rule as `handle_key`: a bare-sidebar mouse gesture that emits an `Intent` (a
    // right-click/ctrl+click Call, a Crypt header toggle, a worktree row's go) leaves nothing
    // armed. The click on the armed Card that Jumps already disarmed in `arm_sidebar_card`; this
    // is the rest of the surface.
    if on_bare_sidebar && matches!(outcome, KeyOutcome::Act(_)) {
        ui.disarm();
    }
    if let Some(raised_before) = raised_before {
        ui.retire_seen_flash(raised_before);
    }
    outcome
}

/// Which click gesture this is — the mouse's whole contribution to the "state decides the
/// action, the input decides where it lands" scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    /// A plain left click: select, arm the selected Card, or Jump when the Card is already armed
    /// (`ADR-0035` Y4).
    Plain,
    /// A ctrl+left click: whatever `c` does, on every Card.
    Arrive,
    /// A right click: on the armed Card, take the arming off (Arc 17 follow-up); on every other
    /// Card, exactly [`Click::Arrive`].
    Right,
}

/// Moves the selection one `Step` for a wheel tick: the list's selection when no overlay is
/// open, the Catalog's highlighted match when the search overlay is open, the info overlay's
/// scroll (against the `frame` the wheel arrived in). Every other overlay binds no wheel.
fn scroll(ui: &mut UiState, view: &UiView<'_>, step: Step, frame: &FrameLayout) -> KeyOutcome {
    match ui.overlay().clone() {
        Overlay::None => navigate(&ui.list_rows(view), ui, step),
        // The wheel moves the highlighted match — but not while the pane picker has the body:
        // those rows are not on screen, and scrolling a list nobody can see is a gesture with no
        // feedback (`ADR-0017`).
        Overlay::Finder {
            query,
            selected,
            scope,
        } => {
            if matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. })) {
                KeyOutcome::Ignored
            } else {
                step_finder_selection(ui, view, query, selected.as_ref(), scope, step)
            }
        }
        Overlay::Rename { .. }
        | Overlay::NewWorktree { .. }
        | Overlay::Summon { .. }
        | Overlay::Spellbook(_)
        | Overlay::PortalPicker { .. } => KeyOutcome::Ignored,
        // The wheel scrolls the confirmation, the notices and the key map, exactly as `j`/`k` do.
        Overlay::Confirm(_)
        | Overlay::ForceRemove { .. }
        | Overlay::Prune { .. }
        | Overlay::Notices
        | Overlay::Help => {
            let key = match step {
                Step::Forward => KeyCode::Down,
                Step::Backward => KeyCode::Up,
            };
            scroll_page(KeyEvent::from(key), ui, view, Some(frame)).unwrap_or(KeyOutcome::Ignored)
        }
        // The wheel scrolls the info overlay's facts, exactly as `j`/`k` do.
        Overlay::Info {
            subject,
            scroll,
            back,
        } => {
            let key = match step {
                Step::Forward => KeyCode::Down,
                Step::Backward => KeyCode::Up,
            };
            handle_info(
                KeyEvent::from(key),
                ui,
                view,
                (subject, scroll, back),
                Some(frame),
            )
        }
        // The wheel moves the go-to picker's highlight, exactly as `j`/`k` do.
        Overlay::GoToPicker { chamber, selected } => {
            step_go_selection(ui, view, chamber, selected, step)
        }
        // The wheel moves the place picker's highlight, exactly as `j`/`k` do.
        Overlay::LandingPicker {
            chamber,
            harness,
            title,
            selected,
        } => step_landing_selection(ui, view, (chamber, harness, title), selected, step),
    }
}

/// Resolves a mouse click: against `frame`, the current state's; or — with a drawn frame and the
/// state it was drawn from — as [`handle_mouse_as_drawn`] says: against what the user clicked on,
/// then checked against the state now ([`still_there`]). Either way the target is acted on by one
/// function ([`act_on_click`]), so a queued click and an unqueued one can differ only in where
/// they are judged to have landed, never in what a landing does.
fn click_seen(
    mouse: MouseEvent,
    ui: &mut UiState,
    view: &UiView<'_>,
    (frame, drawn): (&FrameLayout, Option<(&FrameLayout, &UiState)>),
    gesture: Click,
) -> KeyOutcome {
    let target = match drawn {
        None => click_target(mouse, ui, frame),
        // Hit-tested against the frame drawn alone — never the current view, whose facts may
        // have moved since — then checked against the state now.
        Some((drawn, drawn_ui)) => click_target(mouse, drawn_ui, drawn)
            .and_then(|target| still_there(target, (drawn, drawn_ui), ui, view, frame)),
    };
    // A press anywhere that is not a Bar slot or `+N` takes an armed Spell off, then is today's click
    // (ADR-0058).
    if !matches!(
        target,
        Some(ClickTarget::BarSlot(_) | ClickTarget::BarOverflow)
    ) {
        ui.disarm_spell();
    }
    match target {
        Some(target) => act_on_click(target, ui, view, frame, gesture),
        None => KeyOutcome::Ignored,
    }
}

/// What a click landed on, resolved against one frame and the UI state that laid it out
/// ([`click_target`]) — before anything is done about it, so a click queued behind other input
/// can be checked against the state now ([`still_there`]) before it acts ([`act_on_click`]).
#[derive(Debug, Clone, PartialEq, Eq)]
enum ClickTarget {
    /// A row of the bare list.
    Row(Row),
    /// A row's fold arrow, its cell or the cell after it ([`crate::render::PlacedRow::fold`]),
    /// with the fold that arrow drew and whether it drew it closed: the click asks for the
    /// opposite of what the user saw, absolutely, however many clicks were queued behind it.
    Fold(Row, RowFold),
    /// One of the detail pane's action labels: the key it advertises.
    Action(ActionKey),
    /// Something the Finder draws.
    Finder(FinderTarget),
    /// One of the confirmation's answers.
    Confirm(Answer),
    /// A Spell bar slot in the footer, as drawn (`ADR-0058`'s slice-4 amendment): its first click arms
    /// it, a second casts its digit. Never a Card's or a worktree's click.
    BarSlot(crate::spell_bar::BarSlot),
    /// The bar's `+N`: not a Spell — a click opens the Spellbook as `S` does.
    BarOverflow,
}

/// What a click landed on inside the Finder.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FinderTarget {
    /// The title line's `✕`.
    Close,
    /// The title line's sort indicator.
    Sort,
    /// One of its rows.
    Row(FinderPick),
    /// One of the full-screen Finder's detail-pane action labels: the key it advertises.
    Action(ActionKey),
    /// The full-screen Finder detail pane's heading or overflow line.
    Info,
}

/// One of a confirmation's two answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Yes: act.
    Yes,
    /// No: close without acting.
    No,
}

/// `target`, named on `drawn` as `drawn_ui` laid it out, when it is still that target in the
/// current state (`ui`, laid out as `frame`) — [`handle_mouse_as_drawn`]'s rules — and `None`
/// when its overlay has closed or been replaced, or its row or subject is gone. A list row comes
/// back as the current list's row with the same identity.
fn still_there(
    target: ClickTarget,
    (drawn, drawn_ui): (&FrameLayout, &UiState),
    ui: &UiState,
    view: &UiView<'_>,
    frame: &FrameLayout,
) -> Option<ClickTarget> {
    let bare = matches!(ui.overlay(), Overlay::None);
    match target {
        // A row is named by its identity, never by the line it was drawn on.
        ClickTarget::Fold(row, drawn_arrow) => {
            let identity = row.selection()?;
            if !bare {
                return None;
            }
            // Still a fold target only while the row still draws its arrow (its fold follows from
            // its identity); what it asks for stays what the drawn arrow showed.
            ui.list_rows(view)
                .into_iter()
                .find(|now| now.is_selected_by(&identity))
                .filter(|now| row_fold(view, now, ui.dead_agents()).is_some())
                .map(|now| ClickTarget::Fold(now, drawn_arrow))
        }
        ClickTarget::Row(row) => {
            let identity = row.selection()?;
            if !bare {
                return None;
            }
            ui.list_rows(view)
                .into_iter()
                .find(|now| now.is_selected_by(&identity))
                .map(ClickTarget::Row)
        }
        ClickTarget::Action(key) => {
            let narrow_info = matches!(ui.overlay(), Overlay::Info { .. });
            let offered = if narrow_info {
                still_offered(drawn.info_sheet.as_ref(), frame.info_sheet.as_ref(), key)
            } else {
                bare && still_offered(drawn.detail.as_ref(), frame.detail.as_ref(), key)
            };
            offered.then_some(ClickTarget::Action(key))
        }
        ClickTarget::Finder(target) => {
            finder_still_there(target, (drawn, drawn_ui), ui, frame).map(ClickTarget::Finder)
        }
        // The same confirmation, asking the same question about the same thing.
        ClickTarget::Confirm(answer) => {
            (ui.overlay() == drawn_ui.overlay()).then_some(ClickTarget::Confirm(answer))
        }
        // A slot is still there while the bar now draws a slot equal to it — same digit, same kind and
        // contents, every file's revision included; a click is never moved onto another slot.
        ClickTarget::BarSlot(slot) => frame
            .spell_bar
            .as_ref()
            .is_some_and(|bar| bar.slots.iter().any(|placed| placed.slot == slot))
            .then_some(ClickTarget::BarSlot(slot)),
        ClickTarget::BarOverflow => frame
            .spell_bar
            .as_ref()
            .is_some_and(|bar| bar.overflow.is_some())
            .then_some(ClickTarget::BarOverflow),
    }
}

/// [`still_there`] for a target inside the Finder: the `✕` closes whatever Finder is open now;
/// the sort indicator and a row need the Finder listing the same query and scope (and, for the
/// sort, in the same order), no pane picker over its rows, and — for a row — that row still among
/// what it lists; the full-screen detail pane's labels and heading need the pane describing the
/// same subject, and a label its key still offered.
fn finder_still_there(
    target: FinderTarget,
    (drawn, drawn_ui): (&FrameLayout, &UiState),
    ui: &UiState,
    frame: &FrameLayout,
) -> Option<FinderTarget> {
    // A Finder closed, or replaced by another overlay, has none of its targets left.
    let Overlay::Finder { query, scope, .. } = ui.overlay() else {
        return None;
    };
    let same_listing = matches!(
        drawn_ui.overlay(),
        Overlay::Finder { query: seen, scope: seen_scope, .. } if seen == query && seen_scope == scope
    ) && !matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. }));
    let seen_detail = drawn.finder.as_ref().and_then(|wide| wide.detail.as_ref());
    let now_detail = frame.finder.as_ref().and_then(|wide| wide.detail.as_ref());
    let there = match &target {
        FinderTarget::Close => true,
        FinderTarget::Sort => same_listing && ui.finder_sort() == drawn_ui.finder_sort(),
        // Still among what the Finder lists now — the current frame's own ranking.
        FinderTarget::Row(pick) => {
            same_listing && frame.finder_items.iter().any(|item| item.is(pick))
        }
        FinderTarget::Action(key) => still_offered(seen_detail, now_detail, *key),
        FinderTarget::Info => seen_detail
            .zip(now_detail)
            .is_some_and(|(seen, now)| seen.subject.is_some() && seen.subject == now.subject),
    };
    there.then_some(target)
}

/// Whether the detail pane drawn now (`now`) describes the subject the one `seen` described and
/// still offers an action label with `key`.
fn still_offered(
    seen: Option<&crate::render::DetailLayout>,
    now: Option<&crate::render::DetailLayout>,
    key: ActionKey,
) -> bool {
    seen.zip(now).is_some_and(|(seen, now)| {
        seen.subject == now.subject && now.action_zones.iter().any(|zone| zone.key == key)
    })
}

/// Does what a click on `target` does, in the current state and judged against its `frame`: the
/// one place each click target's effect is written.
fn act_on_click(
    target: ClickTarget,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: &FrameLayout,
    gesture: Click,
) -> KeyOutcome {
    match target {
        ClickTarget::Row(row) | ClickTarget::Fold(row, _) if ui.sweep().is_some() => {
            click_sweep_row(&row, ui, view, gesture)
        }
        ClickTarget::Row(row) => click_row(&row, ui, view, gesture),
        ClickTarget::Fold(row, drawn_arrow) => match gesture {
            Click::Plain => click_fold(&row, drawn_arrow, ui),
            Click::Arrive | Click::Right => click_row(&row, ui, view, gesture),
        },
        // The zone's key, through the same key path, judged against this same frame (R32): it
        // opens, confirms and refuses exactly what the key does.
        ClickTarget::Action(key) => handle_key_in(key.0, ui, view, Some(frame)),
        ClickTarget::Finder(target) => act_in_finder(target, ui, view, frame),
        ClickTarget::Confirm(answer) => {
            let Overlay::Confirm(confirmation) = ui.overlay().clone() else {
                return KeyOutcome::Ignored;
            };
            ui.close_overlay();
            match answer {
                Answer::Yes => KeyOutcome::Act(confirmation.confirmed()),
                Answer::No => KeyOutcome::Handled,
            }
        }
        ClickTarget::BarSlot(slot) => match gesture {
            Click::Right => {
                ui.disarm_spell();
                KeyOutcome::Handled
            }
            // The first click arms; the second, on the armed slot, disarms **before** it initiates —
            // the digit's own outcome, through the shell's one fresh read — so a third click arms again
            // and never casts twice (ADR-0058). A Card's `armed` is never read or written.
            Click::Plain | Click::Arrive => {
                if ui.spell_arming().is_some_and(|arming| arming.slot == slot) {
                    ui.disarm_spell();
                    KeyOutcome::Spellbook(crate::spellbook::SpellbookAction::CastKey {
                        key: slot.key,
                    })
                } else {
                    ui.arm_spell(slot);
                    KeyOutcome::Handled
                }
            }
        },
        ClickTarget::BarOverflow => {
            ui.disarm_spell();
            match gesture {
                Click::Right => KeyOutcome::Handled,
                // Exactly the key `S` (the detail pane's R32 rule): never a cast.
                Click::Plain | Click::Arrive => handle_key_in(
                    KeyEvent::new(KeyCode::Char('S'), KeyModifiers::NONE),
                    ui,
                    view,
                    Some(frame),
                ),
            }
        }
    }
}

/// [`act_on_click`] inside the open Finder. Only the list reads the click's gesture: inside the
/// Finder a click does one thing whichever button produced it, because there is no second thing
/// for a right click to mean there — nor on an action label, which names one key whatever the
/// button. The scope rides along unchanged — a click selects, it never widens.
fn act_in_finder(
    target: FinderTarget,
    ui: &mut UiState,
    view: &UiView<'_>,
    frame: &FrameLayout,
) -> KeyOutcome {
    let Overlay::Finder {
        query,
        selected,
        scope,
    } = ui.overlay().clone()
    else {
        return KeyOutcome::Ignored;
    };
    match target {
        // The same [`KeyOutcome::Handled`] plus [`UiState::close_overlay`] a bare `esc` produces.
        FinderTarget::Close => {
            ui.close_overlay();
            KeyOutcome::Handled
        }
        // Exactly what `ctrl-s` does, through exactly the same function — a click and a keystroke
        // that mean one thing must not be two implementations of it.
        FinderTarget::Sort => toggle_finder_sort(ui, view, query, selected.as_ref(), scope),
        // Selects the row — `enter` is still what Raises it.
        FinderTarget::Row(pick) => {
            ui.open_overlay(Overlay::Finder {
                query,
                selected: Some(pick),
                scope,
            });
            KeyOutcome::Handled
        }
        FinderTarget::Action(key) => handle_key_in(key.0, ui, view, Some(frame)),
        // Every fact of the selected row, exactly as `ctrl-o` does.
        FinderTarget::Info => open_finder_info(ui, query, selected, scope),
    }
}

/// The detail pane's action label a click at `mouse` lands on, if any.
fn zone_at(
    detail: &crate::render::DetailLayout,
    mouse: MouseEvent,
) -> Option<&crate::render::ActionZone> {
    detail.action_zones.iter().find(|zone| {
        mouse.row == zone.area.y
            && mouse.column >= zone.area.x
            && mouse.column < zone.area.x + zone.area.width
    })
}

/// The list row whose lines hold frame line `row`, from the list's own placements — the header
/// count's line, the "… n more" line and anything past the last row hold none, so a click there
/// resolves to nothing (`ADR-0029`, A8).
fn placed_at(list: &crate::render::ListLayout, row: u16) -> Option<&crate::render::PlacedRow> {
    list.placed
        .iter()
        .find(|placed| row >= placed.y && row < placed.y + placed.lines)
}

/// What a click at `mouse` lands on in `frame`, the frame `ui` lays out (R22), dispatching
/// by which overlay (if any) `ui` has open — `None` where it lands on nothing a click acts on.
/// Out-of-bounds clicks and the footer rows are gated once, here, against the frame's one
/// geometry ([`crate::render::frame_layout`]) — the value [`draw`](crate::render::draw) drew
/// from — rather than in every overlay's own hit-test.
///
/// With the detail pane drawn a click in the list column lands on the list's own placements at
/// the list's own width (whole rows, each
/// [`ListLayout::heights`](crate::render::ListLayout::heights) lines tall), and
/// a click on one of the detail pane's action labels names that label's key. Anywhere else in the
/// detail pane lands on nothing.
fn click_target(mouse: MouseEvent, ui: &UiState, frame: &FrameLayout) -> Option<ClickTarget> {
    let area = frame.area;
    if area.width == 0
        || area.height == 0
        || mouse.column < area.x
        || mouse.row < area.y
        || mouse.column >= area.x + area.width
        || mouse.row >= area.y + area.height
    {
        return None;
    }
    if mouse.row >= frame.content.y + frame.content.height {
        // The always-drawn footer, notice badge included — it is text, not a button, however
        // many lines it wrapped to. The one exception is the immersive Spell bar's slots and `+N`,
        // read from the same `FrameLayout::spell_bar` the footer was drawn from.
        let bar = frame.spell_bar.as_ref()?;
        return if let Some(placed) = bar.slot_at(mouse.column, mouse.row) {
            Some(ClickTarget::BarSlot(placed.slot.clone()))
        } else {
            bar.overflow_at(mouse.column, mouse.row)
                .then_some(ClickTarget::BarOverflow)
        };
    }
    let at = (mouse.row, mouse.column);
    match ui.overlay() {
        Overlay::None => {
            let list = frame.layout.list();
            if mouse.column < list.x + list.width {
                let placed = placed_at(&frame.list, mouse.row)?;
                let drawn_arrow = placed.arrow.as_ref().filter(|_| {
                    placed.fold.is_some_and(|zone| {
                        mouse.row == zone.y
                            && mouse.column >= zone.x
                            && mouse.column < zone.x + zone.width
                    })
                });
                return Some(match drawn_arrow {
                    Some(arrow) => ClickTarget::Fold(placed.row.clone(), arrow.clone()),
                    None => ClickTarget::Row(placed.row.clone()),
                });
            }
            frame
                .detail
                .as_ref()
                .and_then(|detail| zone_at(detail, mouse))
                .map(|zone| ClickTarget::Action(zone.key))
        }
        Overlay::Finder { .. } => {
            let target = match &frame.finder {
                Some(wide) if mouse.column >= wide.table.x + wide.table.width => {
                    finder_detail_target(at, wide)
                }
                Some(_) | None => finder_target(at, ui, frame),
            };
            target.map(ClickTarget::Finder)
        }
        Overlay::Confirm(confirmation) => {
            confirm_target(at, ui.words(), frame.content, confirmation).map(ClickTarget::Confirm)
        }
        Overlay::ForceRemove { .. }
        | Overlay::Prune { .. }
        | Overlay::Rename { .. }
        | Overlay::NewWorktree { .. }
        | Overlay::LandingPicker { .. }
        | Overlay::Summon { .. }
        | Overlay::Spellbook(_)
        | Overlay::PortalPicker { .. }
        | Overlay::Notices
        | Overlay::Help
        | Overlay::GoToPicker { .. } => None,
        // The narrow immersive `I`'s action labels: the key each advertises (`ADR-0052`).
        Overlay::Info { .. } => frame
            .info_sheet
            .as_ref()
            .and_then(|sheet| zone_at(sheet, mouse))
            .map(|zone| ClickTarget::Action(zone.key)),
    }
}

/// Which answer of the confirm dialog a click at `at` = `(row, column)` lands on — the mouse's
/// own path to what `y`/`n` already do ([`handle_confirm`]), through
/// [`crate::render::confirm_key_zones`] so a click can never name a zone the screen did not draw
/// (module doc, "Shared with mouse hit-testing"). `enter`'s own default-answer routing (D8) has no
/// mouse equivalent: a click names an answer explicitly, so there is nothing for a click to
/// default.
///
/// `None`, not Yes-by-proximity or any other guess, when the dialog is too short to draw a keys
/// row at all, or the click lands on neither zone (the title or body rows).
fn confirm_target(
    at: (u16, u16),
    words: Words,
    content_area: Rect,
    confirmation: &Confirmation,
) -> Option<Answer> {
    let (row, column) = at;
    let (yes_zone, no_zone) =
        crate::render::confirm_key_zones(content_area, confirmation.default, words)?;
    let hits = |zone: Rect| row == zone.y && column >= zone.x && column < zone.x + zone.width;
    if hits(yes_zone) {
        Some(Answer::Yes)
    } else if hits(no_zone) {
        Some(Answer::No)
    } else {
        None
    }
}

/// A click on `clicked`, a row of the current list (`ADR-0035` Y4). A left click on an
/// agent row selects the Card it names when that row is not the selection; arms it
/// ([`arm_sidebar_card`]) when it is; and — when that same Card is the one already armed,
/// wherever the selection is — emits the [`Intent`] `enter` would, through the same
/// [`enter_intent_for`], and disarms. A worktree row clicks the same way ([`click_chamber`],
/// `ADR-0037`, Arc 18): select, arm, go there. On a Crypt header it only selects
/// (`ADR-0037`: its arrow toggles it, [`click_fold`]).
/// Ignored on a section header and on the
/// divider. Which row a click names is the list's own
/// [`ListLayout`](crate::render::ListLayout)'s answer ([`click_target`]), shared with what
/// [`draw`](crate::render::draw) actually drew: a click on either line of a grown attention row
/// names that row, a click on the line below it names the row drawn there, and the "… n more"
/// line and anything past the last row name none.
///
/// A first click only selecting is a deliberate choice, not an oversight (`ADR-0035` Y4, amending
/// `ADR-0025` D2): looking costs nothing — a click to read an agent's row (its second line, the
/// detail pane) never arms or acts — and casting by mouse costs one click more. The arming is
/// still the first half of a cast (the Card, then the pane it should go to), and the one-click
/// Jump sits on the Card that is already armed. Reusing [`enter_intent_for`] for that click means
/// a click and `enter` can never answer "what does activating this Card do" differently — and
/// reusing [`arrival_intent_for`] for [`Click::Arrive`] and [`Click::Right`] gives the right
/// button and `c` the same guarantee.
///
/// **A right click on the armed row disarms it instead** (Arc 17 follow-up; a worktree's,
/// Arc 18): it selects that row and takes the arming off, emitting nothing — the way back from
/// a double click on an unselected row, which ends armed. ctrl+left on an agent row is still the
/// Call; any other right click or ctrl+left on a worktree row does nothing.
///
/// **A plain click on any other row a click selects ends a worktree's arming** (Q9 (b)) before
/// it does what it does there; a section header and the divider are passive ink, and a click on
/// them changes nothing. An armed Card's arming survives a click that only selects (`ADR-0035`
/// Y4): its target is a pane, not a row, while a worktree's arming has no target to wait for.
///
/// No click acts on a Card or a project beyond that: the `b x` and `f` strips are gone
/// (`ADR-0035`, R8) — Bury, Slay and "Finder here" are their keys, and the detail pane's
/// clickable actions.
///
/// A [`Click::Arrive`] or [`Click::Right`] on a Crypt header is [`KeyOutcome::Ignored`] and does
/// **not** toggle it: the gesture means "bring that Card here", a header is not a Card, and
/// quietly doing the nearest other thing is how a user learns to distrust their own mouse.
fn click_row(clicked: &Row, ui: &mut UiState, view: &UiView<'_>, gesture: Click) -> KeyOutcome {
    if gesture == Click::Plain && clicked.selection().is_some() {
        let on_the_armed_worktree = matches!(
            (clicked, ui.armed().and_then(Armed::chamber)),
            (Row::ChamberRow { chamber, .. }, Some(armed)) if chamber == armed
        );
        if ui.armed().and_then(Armed::chamber).is_some() && !on_the_armed_worktree {
            ui.disarm();
        }
    }
    match (clicked, gesture) {
        (Row::CryptHeader { group, .. }, Click::Plain) => {
            ui.select(Selection::Crypt(group.clone()));
            KeyOutcome::Handled
        }
        (Row::ChamberRow { chamber, .. }, Click::Plain | Click::Right) => {
            click_chamber(ui, view, chamber.clone(), gesture)
        }
        // A section header and the divider are passive ink: a click on either does nothing.
        (Row::CryptHeader { .. }, Click::Arrive | Click::Right)
        | (Row::ChamberRow { .. }, Click::Arrive)
        | (Row::SectionHeader { .. } | Row::Divider, _) => KeyOutcome::Ignored,
        (
            row @ (Row::Card { .. } | Row::FoldedCard { .. } | Row::AttentionCard { .. }),
            gesture,
        ) => {
            let (Some(selection), Some(card)) = (row.selection(), row.card().cloned()) else {
                return KeyOutcome::Ignored;
            };
            let was_selected = ui.selection() == Some(&selection);
            ui.select(selection);
            // A plain left click on either of a Card's rows reads it (`ADR-0041`): the click
            // that selects, the one that arms and the one that Jumps alike.
            if gesture == Click::Plain {
                ui.read(&card);
            }
            let armed_here = ui.armed().and_then(Armed::card) == Some(&card);
            match gesture {
                Click::Plain => arm_sidebar_card(ui, view, card, was_selected),
                Click::Right if armed_here => {
                    ui.disarm();
                    KeyOutcome::Handled
                }
                Click::Arrive | Click::Right => {
                    KeyOutcome::Act(arrival_intent_for(view, card, DEFAULT_PLACEMENT))
                }
            }
        }
    }
}

/// A plain or right click on the worktree row `chamber` (`ADR-0037`, Arc 18): on the
/// armed worktree a plain click goes there — [`go_to_chamber`], exactly what `enter` does — and
/// disarms, and a right click disarms and keeps it selected; otherwise a plain click selects the
/// row, or arms it when it is already the selection (arming replaces an armed Card), and a right
/// click does nothing. A click meant to select never opens a tab: going there is the third click.
fn click_chamber(
    ui: &mut UiState,
    view: &UiView<'_>,
    chamber: ChamberId,
    gesture: Click,
) -> KeyOutcome {
    let selection = Selection::Chamber(chamber.clone());
    let armed_here = ui.armed().and_then(Armed::chamber) == Some(&chamber);
    match gesture {
        Click::Plain if armed_here => {
            ui.select(selection);
            ui.disarm();
            go_to_chamber(ui, view, chamber)
        }
        Click::Right if armed_here => {
            ui.select(selection);
            ui.disarm();
            KeyOutcome::Handled
        }
        Click::Plain if ui.selection() == Some(&selection) => {
            let Some((crypt, found)) = find_chamber(view.derived, &chamber) else {
                return KeyOutcome::Ignored;
            };
            let label = crate::render::armed_chamber_label(ui.design().glyphs(), crypt, found);
            ui.arm(ArmedSubject::Chamber(chamber), &label, view.panes);
            KeyOutcome::Handled
        }
        Click::Plain => {
            ui.select(selection);
            KeyOutcome::Handled
        }
        Click::Right | Click::Arrive => KeyOutcome::Ignored,
    }
}

/// A plain left click on `clicked`'s fold arrow ([`ClickTarget::Fold`], `ADR-0037` "One fold",
/// Q4): selects the row and emits the absolute [`Intent::SetFold`] the `drawn` arrow
/// offered — its fold, opened when it was drawn closed and closed when it was drawn open. Read off
/// the frame the user clicked on, never the tracking now: a second click queued against the same
/// frame, after the first one's fold was adopted, asks for the same fold again (`plan`'s Rule F
/// refuses it as unchanged) rather than undoing it. With no queue between it is exactly what
/// `space` emits with that row selected. It never arms; like every action emitted from the bare
/// sidebar, its `SetFold` ends an existing arming (the mouse finalizer disarms).
fn click_fold(clicked: &Row, drawn: RowFold, ui: &mut UiState) -> KeyOutcome {
    let Some(selection) = clicked.selection() else {
        return KeyOutcome::Ignored;
    };
    ui.select(selection);
    KeyOutcome::Act(Intent::SetFold {
        fold: drawn.fold,
        folded: !drawn.folded,
    })
}

/// A plain left click on a Card row, after [`click_row`] selected it (`ADR-0035` Y4): when that
/// Card is already armed, emits the Jump `enter` would (`ADR-0005`'s `enter_intent_for`),
/// state-blind, and disarms — a user who changed their mind is one click from where they started;
/// otherwise arms it when its row `was_selected` before the click, and when it was not, the
/// selection was the whole click and any arming elsewhere stays, as navigation leaves it.
fn arm_sidebar_card(
    ui: &mut UiState,
    view: &UiView<'_>,
    card: CardId,
    was_selected: bool,
) -> KeyOutcome {
    if ui.armed().and_then(Armed::card) == Some(&card) {
        ui.disarm();
        return KeyOutcome::Act(enter_intent_for(card));
    }
    if was_selected {
        let title = sidebar_card_title(view, &card);
        ui.arm(ArmedSubject::Card(card), &title, view.panes);
    }
    KeyOutcome::Handled
}

/// What a click at `at` = `(row, column)` lands on inside the Finder `frame` lays out from `ui`:
/// its title line's own `✕` ([`finder_close_at`], checked **before** anything else so the button
/// always wins the row it is drawn on), its sort indicator
/// ([`FrameLayout::finder_sort`]), or the row the line names, if any. `None` on the query line, on
/// the overlay's chrome (the blank separators, the key line), and wherever no row is drawn
/// (Catalog not loaded, no matches, or past the last drawn one).
///
/// Every answer is read from `frame`, the click's one geometry (R22), never recomputed
/// from the Catalog: the Finder's chrome is laid out in its content area, or — at or above the
/// cockpit width — in the full-screen Finder's table; the rows are where the frame drew them,
/// the full-screen Finder's one-line rows ([`crate::render::FinderLayout::rows`]) or the narrow
/// Finder's two-line ones ([`FrameLayout::finder_cards`]). So a click resolved against a frame
/// drawn before facts were published names what that frame showed.
fn finder_target(at: (u16, u16), ui: &UiState, frame: &FrameLayout) -> Option<FinderTarget> {
    let (row, column) = at;
    let content_area = frame
        .finder
        .as_ref()
        .map_or(frame.content, |wide| wide.table);
    // The `✕` is live in every state, including the picker: it is drawn there (`draw_finder_title`
    // never withholds it) and closing is the one thing it means. Checked before the picker's own
    // bail-out below, so a button on screen is a button that works (`ADR-0017`, R9).
    if row == content_area.y && finder_close_at(content_area.width, column) {
        return Some(FinderTarget::Close);
    }
    // **The picker binds no other mouse** (`ADR-0017`), exactly as the Portal picker binds none: a
    // two-line pane list has nothing for a click to mean that `j`/`k` and `enter` do not already
    // say. This is also what keeps hit-testing honest — while the picker is drawn there are no
    // Finder rows on screen at all, and no sort indicator either, so every answer below would name
    // something the frame did not draw.
    if matches!(ui.armed().map(Armed::mode), Some(TargetMode::Picker { .. })) {
        return None;
    }
    if frame
        .finder_sort
        .is_some_and(|zone| row == zone.y && column >= zone.x && column < zone.x + zone.width)
    {
        return Some(FinderTarget::Sort);
    }
    let (whole_body, _keys_row) = overlay_layout(content_area);
    // The armed banner shortens the card list from the bottom, through the same function
    // `draw_finder` uses (`ADR-0017`): a click can never select a card the screen drew elsewhere.
    let (body, _banner_row) = finder_banner_row(whole_body, ui.armed().is_some());
    if row < body.y || row >= body.y + body.height {
        return None;
    }
    let hit = match &frame.finder {
        Some(wide) => wide.rows.iter().find(|(_, y)| *y == row),
        None => frame
            .finder_cards
            .iter()
            .find(|(_, y)| row >= *y && row < y.saturating_add(2)),
    };
    hit.map(|(pick, _)| FinderTarget::Row(pick.clone()))
}

/// What a click at `at` = `(row, column)` lands on in the full-screen Finder's detail pane
/// (R31, R32, R33): an action label (its key), or the heading or the overflow line (every
/// fact of the selected row, as `ctrl-o`). `None` anywhere else — the facts, the note, the
/// preview.
fn finder_detail_target(
    at: (u16, u16),
    wide: &crate::render::FinderLayout,
) -> Option<FinderTarget> {
    let (row, column) = at;
    let detail = wide.detail.as_ref()?;
    let hits = |area: Rect| {
        area.height > 0 && row == area.y && column >= area.x && column < area.x + area.width
    };
    if let Some(zone) = detail.action_zones.iter().find(|zone| hits(zone.area)) {
        return Some(FinderTarget::Action(zone.key));
    }
    let facts = detail.facts;
    let overflow_line = (detail.overflow.is_some() && facts.height > 0)
        .then(|| Rect::new(facts.x, facts.y + facts.height - 1, facts.width, 1));
    (hits(detail.heading) || overflow_line.is_some_and(hits)).then_some(FinderTarget::Info)
}

#[cfg(test)]
mod removal_key_tests {
    //! `ADR-0043`'s two keys: `d` on a worktree row, and `space` in its dialog.

    use super::{KeyOutcome, Overlay, Row, Selection, UiState, handle_confirm, remove_selected};
    use agentlemancer_core::domain::{CardId, ChamberId, CryptId, HarnessKind, SessionId};
    use agentlemancer_core::git_facts::{BranchName, Oid};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::plan::{Confirmation, ConfirmationDefault, ConfirmationReason, Intent};
    use agentlemancer_core::worktree_remove::{
        BranchChoice, BranchLine, MergeEvidence, RemoveAnswer,
    };
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::path::PathBuf;

    fn chamber() -> ChamberId {
        ChamberId::new(PathBuf::from("/w/repo-feat"))
    }

    fn row() -> Row {
        Row::ChamberRow {
            group: CryptId::new(PathBuf::from("/w/repo")),
            chamber: chamber(),
        }
    }

    #[test]
    fn d_on_a_drawn_worktree_row_asks_plan_and_anywhere_else_says_why() {
        let mut ui = UiState::new();
        ui.select(Selection::Chamber(chamber()));
        assert_eq!(
            remove_selected(&mut ui, &[row()]),
            KeyOutcome::Act(Intent::RemoveWorktree {
                folder: PathBuf::from("/w/repo-feat"),
                facts: None,
                answer: RemoveAnswer::Ask,
            })
        );
        assert!(ui.flash().is_none());
        let card = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s".to_owned()),
        };
        for (selection, rows) in [
            (Some(Selection::Card(card)), vec![row()]),
            (
                Some(Selection::Crypt(CryptId::new(PathBuf::from("/w/repo")))),
                vec![row()],
            ),
            (Some(Selection::Chamber(chamber())), Vec::new()),
            (None, vec![row()]),
        ] {
            let mut ui = UiState::new();
            ui.set_mode(crate::ThemeMode::Immersive);
            if let Some(selection) = selection {
                ui.select(selection);
            }
            assert_eq!(remove_selected(&mut ui, &rows), KeyOutcome::Handled);
            let said = ui.flash().map(|flash| flash.text.full.clone());
            assert_eq!(
                said.as_deref(),
                Some("d removes a worktree — select its row first")
            );
        }
    }

    fn dialog(checked: bool) -> Confirmation {
        let tip = Oid::parse(&"a".repeat(40)).unwrap_or_else(|| panic!("a full id"));
        let branch = BranchName::new("feat".to_owned());
        let choice = if checked {
            BranchChoice::Checked {
                branch: branch.clone(),
                tip,
            }
        } else {
            BranchChoice::Unchecked {
                branch: branch.clone(),
                tip,
            }
        };
        Confirmation {
            on_confirm: Intent::RemoveWorktree {
                folder: PathBuf::from("/w/repo-feat"),
                facts: None,
                answer: RemoveAnswer::Dialog(choice),
            },
            reason: ConfirmationReason::RemoveWorktree {
                worktree: "repo-feat".to_owned(),
                branch: Some(BranchLine::Proven {
                    branch,
                    evidence: MergeEvidence::Landed {
                        base: BranchName::new("main".to_owned()),
                    },
                    checked,
                }),
                open_panes: (0, Vec::new()),
                buried: 0,
            },
            default: ConfirmationDefault::No,
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn space_flips_the_branch_box_and_the_answer_and_enter_answers_no() {
        let mut ui = UiState::new();
        ui.arm_confirmation(dialog(true));
        assert_eq!(
            handle_confirm(key(KeyCode::Char(' ')), &mut ui, &dialog(true)),
            KeyOutcome::Handled
        );
        assert_eq!(ui.overlay(), &Overlay::Confirm(dialog(false)));
        assert!(
            dialog(false)
                .reason
                .full_in(Words::Necromancer)
                .contains("[ ] also delete branch feat")
        );
        assert_eq!(
            handle_confirm(key(KeyCode::Char(' ')), &mut ui, &dialog(false)),
            KeyOutcome::Handled
        );
        assert_eq!(ui.overlay(), &Overlay::Confirm(dialog(true)));
        assert_eq!(
            handle_confirm(key(KeyCode::Enter), &mut ui, &dialog(true)),
            KeyOutcome::Handled,
            "default No: enter acts on nothing"
        );
        assert_eq!(ui.overlay(), &Overlay::None);
    }

    #[test]
    fn space_in_a_dialog_with_no_box_is_ignored() {
        let card = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s".to_owned()),
        };
        let resurrect = Confirmation {
            on_confirm: Intent::Resurrect {
                card: card.clone(),
                placement: agentlemancer_core::domain::Placement::SplitRight,
                confirmed: true,
            },
            reason: ConfirmationReason::ResurrectSuperseded {
                card,
                title: String::new(),
            },
            default: ConfirmationDefault::Yes,
        };
        let mut ui = UiState::new();
        ui.arm_confirmation(resurrect.clone());
        assert_eq!(
            handle_confirm(key(KeyCode::Char(' ')), &mut ui, &resurrect),
            KeyOutcome::Ignored
        );
        assert_eq!(ui.overlay(), &Overlay::Confirm(resurrect));
    }
}

#[cfg(test)]
mod key_map_tests {
    use super::{HelpEntry, key_help, key_map};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::spell::catalog::{
        CatalogFile, CatalogGeneration, FallbackWhy, GlyphSlot, KeyClaim, SpellCatalog, SpellKey,
    };
    use agentlemancer_core::spell::check::{Finding, Problem};
    use agentlemancer_core::spell::document::SourceLine;
    use agentlemancer_core::spell::{
        DiagnosticDetail, SpellEntry, SpellFolder, SpellHeader, SpellId, SpellName, SpellRefusal,
        SpellbookSnapshot,
    };
    use std::path::{Path, PathBuf};

    fn file(name: &str, digit: i64) -> CatalogFile {
        CatalogFile {
            id: SpellId::new(PathBuf::from("/spells").join(name)),
            file: name.to_owned(),
            name: Some(SpellName::from_authored(name)),
            claim: KeyClaim::Claims {
                key: SpellKey::new(digit).unwrap_or_else(|| panic!("a key")),
                line: SourceLine::new(3),
            },
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
            inputs: 0,
            findings: Vec::new(),
        }
    }

    fn catalog(files: Vec<CatalogFile>) -> SpellCatalog {
        let entries = files
            .iter()
            .map(|file| SpellEntry {
                id: file.id.clone(),
                name: SpellName::from_authored(&file.file),
                castable: true,
                refusal: None,
                header: SpellHeader::File,
            })
            .collect();
        SpellCatalog::assemble(
            CatalogGeneration::ZERO.next(),
            SpellbookSnapshot::Present {
                folder: SpellFolder::from_untrusted(Path::new("/spells")),
                entries,
            },
            files,
        )
    }

    #[test]
    fn with_no_catalog_the_map_is_the_ordinary_keys_and_nothing_more() {
        for words in [Words::Necromancer, Words::Plain] {
            assert_eq!(key_map(words, None).len(), key_help(words).len());
        }
    }

    #[test]
    fn each_bound_digit_is_listed_once_in_digit_order_and_a_claim_twice_names_its_files() {
        let map = key_map(
            Words::Necromancer,
            Some(&catalog(vec![
                file("a.toml", 9),
                file("b.toml", 2),
                file("c.toml", 9),
            ])),
        );
        let spells: Vec<_> = map
            .iter()
            .filter_map(|entry| match entry {
                HelpEntry::Spell(spell) => Some(spell),
                HelpEntry::Key(_) | HelpEntry::Unreadable(_) => None,
            })
            .collect();
        assert_eq!(
            spells
                .iter()
                .map(|spell| spell.key.get())
                .collect::<Vec<_>>(),
            vec![2, 9]
        );
        assert_eq!(spells[0].name, "b.toml");
        assert_eq!(spells[1].name, "claimed by a.toml, c.toml");
        assert!(spells[1].mark.is_none(), "a blank slot");
        assert_eq!(spells[1].note.as_deref(), Some("neither is cast"));
    }

    #[test]
    fn a_fatal_entry_is_noted_refused_and_a_clean_one_is_not_in_both_vocabularies() {
        let mut broken = file("b.toml", 3);
        broken.findings.push(Finding {
            line: Some(SourceLine::new(5)),
            problem: Problem::NoSteps,
        });
        for (words, refused) in [
            (Words::Necromancer, "cannot be cast; S shows why"),
            (Words::Plain, "can't be sent; S shows why"),
        ] {
            let map = key_map(
                words,
                Some(&catalog(vec![file("a.toml", 2), broken.clone()])),
            );
            let notes: Vec<_> = map
                .iter()
                .filter_map(|entry| match entry {
                    HelpEntry::Spell(spell) => Some((spell.key.get(), spell.note.clone())),
                    HelpEntry::Key(_) | HelpEntry::Unreadable(_) => None,
                })
                .collect();
            assert_eq!(notes, vec![(2, None), (3, Some(refused.to_owned()))]);
        }
    }

    #[test]
    fn an_unreadable_folder_lists_one_line_and_no_digit() {
        let refusal = SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(Path::new("/spells")),
            detail: DiagnosticDetail::from_untrusted("denied"),
        };
        let unreadable = SpellCatalog::assemble(
            CatalogGeneration::ZERO.next(),
            SpellbookSnapshot::Refused(refusal),
            Vec::new(),
        );
        let map = key_map(Words::Plain, Some(&unreadable));
        assert_eq!(
            map.last(),
            Some(&HelpEntry::Unreadable(
                "the scripts folder could not be read — S says why".to_owned()
            ))
        );
        assert!(!map.iter().any(|entry| matches!(entry, HelpEntry::Spell(_))));
    }
}

/// `ADR-0017`: the arming's focus touch is a **transition** between consecutive `Known` readings from a
/// gather requested after the arming, consumed once — never a level.
#[cfg(test)]
mod focus_touch_tests {
    use std::path::PathBuf;

    use agentlemancer_core::domain::{
        CardId, ChamberId, HarnessKind, PaneId, SessionId, TabId, TickId, WindowId,
    };
    use agentlemancer_core::ports::{DEFAULT_WORKSPACE, FocusReading, PaneObservation};
    use agentlemancer_core::reconcile::Derived;
    use agentlemancer_core::tick_schedule::GatherRequestId;

    use crate::catalog::CatalogView;
    use crate::notice::Notices;
    use crate::state::{ArmedSubject, UiState};
    use crate::view::{CockpitFacts, StateSince, UiView};

    fn pane(id: u64, workspace: &str) -> PaneObservation {
        PaneObservation {
            pane: PaneId::new(id),
            tab: TabId::new(id),
            window: WindowId::new(1),
            workspace: workspace.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            is_active: false,
            is_zoomed: false,
            pane_title: None,
        }
    }

    fn request(id: u64) -> GatherRequestId {
        GatherRequestId::new(id)
    }

    struct World {
        derived: Derived,
        tracking: agentlemancer_core::domain::TrackingState,
        catalog: CatalogView,
        notices: Notices,
        since: StateSince,
        panes: Vec<PaneObservation>,
        own_pane: Option<PaneId>,
    }

    impl World {
        /// Panes 5 and 8 listed (the cockpit is pane 1); pane 9 appears only in `later`.
        fn new() -> Self {
            Self {
                derived: Derived {
                    tick: TickId::new(1),
                    crypts: Vec::new(),
                    cards: Vec::new(),
                    hidden_crypts: Vec::new(),
                },
                tracking: agentlemancer_core::domain::TrackingState::default(),
                catalog: CatalogView::unloaded(),
                notices: Notices::none(),
                since: StateSince::default(),
                panes: vec![
                    pane(1, DEFAULT_WORKSPACE),
                    pane(5, DEFAULT_WORKSPACE),
                    pane(8, DEFAULT_WORKSPACE),
                ],
                own_pane: Some(PaneId::new(1)),
            }
        }

        fn view(&self) -> UiView<'_> {
            UiView {
                derived: &self.derived,
                tracking: &self.tracking,
                catalog: &self.catalog,
                notices: &self.notices,
                panes: &self.panes,
                own_pane: self.own_pane,
                occupants: &[],
                since: &self.since,
                now: None,
                cockpit: &CockpitFacts::EMPTY,
            }
        }

        /// An armed Card, stamped under `reading` with gather request 3 the highest posted.
        fn armed(&self, reading: FocusReading) -> UiState {
            let mut ui = UiState::new();
            ui.arm(
                ArmedSubject::Card(CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new("s".to_owned()),
                }),
                "a card",
                &self.panes,
            );
            ui.stamp_focus(reading, Some(request(3)));
            ui
        }
    }

    #[test]
    fn a_fresh_known_to_another_known_is_the_touch_and_is_consumed_once() {
        let world = World::new();
        let mut ui = world.armed(FocusReading::Known(PaneId::new(1)));
        assert_eq!(
            ui.touch_by_focus(
                FocusReading::Known(PaneId::new(8)),
                request(4),
                &world.view()
            ),
            Some(PaneId::new(8))
        );
        // A refused Cast leaves the arming standing; the same level is no new transition.
        assert_eq!(
            ui.touch_by_focus(
                FocusReading::Known(PaneId::new(8)),
                request(5),
                &world.view()
            ),
            None,
            "a level is not a gesture: a refused target that becomes eligible casts nothing"
        );
        assert_eq!(
            ui.touch_by_focus(
                FocusReading::Known(PaneId::new(5)),
                request(6),
                &world.view()
            ),
            Some(PaneId::new(5)),
            "a further focus change is a new transition"
        );
    }

    #[test]
    fn a_reading_whose_gather_was_requested_before_the_arming_is_history_and_is_absorbed() {
        let world = World::new();
        let mut ui = world.armed(FocusReading::Known(PaneId::new(1)));
        for stale in [2, 3] {
            assert_eq!(
                ui.touch_by_focus(
                    FocusReading::Known(PaneId::new(8)),
                    request(stale),
                    &world.view()
                ),
                None,
                "request {stale} was posted at or before the arming's barrier"
            );
        }
        assert_eq!(
            ui.touch_by_focus(
                FocusReading::Known(PaneId::new(8)),
                request(4),
                &world.view()
            ),
            None,
            "the level the history left is the baseline now"
        );
    }

    #[test]
    fn nothing_but_two_known_readings_admits_a_touch() {
        let world = World::new();
        for quiet in [
            FocusReading::NoClients,
            FocusReading::NoFocusField,
            FocusReading::Ambiguous,
            FocusReading::Unreachable,
        ] {
            let mut before = world.armed(quiet);
            assert_eq!(
                before.touch_by_focus(
                    FocusReading::Known(PaneId::new(8)),
                    request(4),
                    &world.view()
                ),
                None,
                "{quiet:?} is no baseline"
            );
            let mut after = world.armed(FocusReading::Known(PaneId::new(1)));
            assert_eq!(
                after.touch_by_focus(quiet, request(4), &world.view()),
                None,
                "{quiet:?} is no reading of a pane"
            );
            assert_eq!(
                after.touch_by_focus(
                    FocusReading::Known(PaneId::new(8)),
                    request(5),
                    &world.view()
                ),
                None,
                "and it left no baseline behind"
            );
        }
    }

    #[test]
    fn the_pane_must_have_existed_at_arming_be_listed_and_be_pickable() {
        let mut world = World::new();
        let mut ui = world.armed(FocusReading::Known(PaneId::new(5)));
        let touch = |ui: &mut UiState, world: &World, pane: u64, id: u64| {
            ui.touch_by_focus(
                FocusReading::Known(PaneId::new(pane)),
                request(id),
                &world.view(),
            )
        };
        assert_eq!(
            touch(&mut ui, &world, 9, 4),
            None,
            "pane 9 is in no listing"
        );
        world.panes.push(pane(9, DEFAULT_WORKSPACE));
        assert_eq!(
            touch(&mut ui, &world, 9, 5),
            None,
            "no transition: the baseline already named 9"
        );
        assert_eq!(
            touch(&mut ui, &world, 1, 6),
            None,
            "the cockpit's own pane is never a target"
        );
        assert_eq!(
            touch(&mut ui, &world, 9, 7),
            None,
            "pane 9 was born after the arming"
        );
        assert_eq!(
            touch(&mut ui, &world, 5, 8),
            Some(PaneId::new(5)),
            "the control: a pane of the arming's own world, listed and pickable"
        );
        world.panes[2].workspace = agentlemancer_core::ports::SHADOWREALM_WORKSPACE.to_owned();
        assert_eq!(
            touch(&mut ui, &world, 8, 9),
            None,
            "a parked pane is not one the user can have focused"
        );
    }

    #[test]
    fn an_unstamped_arming_and_a_worktrees_arming_admit_nothing() {
        let world = World::new();
        let mut unstamped = UiState::new();
        unstamped.arm(
            ArmedSubject::Card(CardId {
                harness: HarnessKind::ClaudeCode,
                session: SessionId::new("s".to_owned()),
            }),
            "a card",
            &world.panes,
        );
        for (reading, id) in [
            (FocusReading::Known(PaneId::new(5)), 4),
            (FocusReading::Known(PaneId::new(8)), 5),
        ] {
            assert_eq!(
                unstamped.touch_by_focus(reading, request(id), &world.view()),
                None
            );
        }
        let mut worktree = UiState::new();
        worktree.arm(
            ArmedSubject::Chamber(ChamberId::new(PathBuf::from("/w/repo"))),
            "a worktree",
            &world.panes,
        );
        worktree.stamp_focus(FocusReading::Known(PaneId::new(1)), Some(request(3)));
        assert_eq!(
            worktree.touch_by_focus(
                FocusReading::Known(PaneId::new(8)),
                request(4),
                &world.view()
            ),
            None,
            "a worktree is never Cast (ADR-0037 Q9 (b))"
        );
    }
}
