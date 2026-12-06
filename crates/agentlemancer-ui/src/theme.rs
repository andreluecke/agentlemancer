//! Glyphs, labels, and colours: the necromancer theme lives here and **only** here.
//!
//! CONTEXT.md draws the line: "State labels stay plain; the necromancer theme lives in
//! iconography and action names." So [`state_label`] returns `Dead`, `Busy`, `Waiting`, `Idle`,
//! `Unknown`, `Done` — the exact words the core uses, never a flavoured synonym — and
//! [`glyphs::Glyphs`] plus [`roles::Theme::state_color`] carry the flavour. Nothing else in the
//! crate spells a state, so the sidebar, the Catalog overlay, and the confirmation modal cannot
//! drift into three
//! vocabularies.
//!
//! # Six shapes, because one dot was not redundancy
//!
//! Every Card state gets its own glyph again ([`glyphs::Glyphs::state`], `ADR-0014`). For two
//! waves it did not: a single dot was the same `●` for Dead, Busy, Waiting, Idle and Unknown
//! alike, coloured by state, and this module argued that the dot was "decoration on top of" the
//! state *word*.
//!
//! **The word is still the guarantee.** What changed is the honest reckoning of what the dot was
//! worth beside it. One shape for every state is not redundancy at all — it is a cell that
//! carries meaning through colour and nothing else, which is precisely what render.rs's
//! "no colour-only meaning" promise forbids of anything but decoration. And the colours it leans
//! on are measurably close: across all three shipped themes `state.waiting` against
//! `state.unknown` is 1.00–1.05:1 in luminance (indistinguishable on a monochrome terminal), and
//! green `state.idle` against amber `state.busy` is the classic deuteranopic pair, simulated at
//! between 1.01 and 1.24:1. Under `NO_COLOR`, or on a colour-blind eye, one dot left the word
//! carrying the whole meaning alone.
//!
//! So the shape is now a **tested** second carrier rather than an asserted one: six silhouettes
//! that differ by fill (`○ ◐ ●`), by outline (`◆`), by texture (`◌`) and by stroke (`✓`), each
//! measured one cell wide in three tiers, and none of it allowed to replace the word.
//! [`glyphs::PerState::OneShape`] restores the single dot for a user who prefers it, unchanged.
//!
//! # Why these glyphs
//!
//! Every icon is one cell wide by `unicode-width`'s reckoning (ambiguous-width characters
//! resolve to 1, which is what ratatui's own layout assumes), because the sidebar is
//! fixed-width and a double-width glyph would shift a whole column. That constraint, not
//! prettiness, picked the set.
//!
//! Program symbols are two plain letters rather than a logo: they must be unmistakable at 30
//! cells, and no vendor mark is safe to assume is installed.
//!
//! # Colours: roles, not values
//!
//! All truecolour (`Color::Rgb`) — `WezTerm` renders 24-bit colour natively, and a fixed palette
//! is what keeps the sidebar's six states visually distinct without leaning on a terminal
//! theme's own (unpredictable) ANSI palette.
//!
//! Since `ADR-0014` the values live in **themes** ([`roles`], [`load`]) and render code names a
//! **role**, never a colour. The bundle in force for a frame is [`Design`], held by
//! [`UiState`](crate::state::UiState) and read through
//! [`UiState::design`](crate::state::UiState::design) — [`crate::render`] draws every colour and
//! every tiered glyph through it now; the pre-role constants this module used to carry
//! (`COLOR_IDLE`, `DIM_TEXT`, `TITLE_SELECTED`, the Crypt tag's `GROUP_TAG_*`/`NEON_*` palette,
//! `state_color`, `group_tag`, and the untiered `GROUP_EXPANDED`/`TRUNCATION_MARK`/
//! `LINEAGE_ROW_MARKER` glyphs) are gone rather than kept as a second spelling of what the theme
//! and [`glyphs::Structure`] now own. What is left here — badge words, age formatting, state
//! labels, reason text — is exactly the vocabulary CONTEXT.md fixes in words, never in colour.

use std::path::Path;

use agentlemancer_core::domain::{CardState, DegradedSurface, HarnessKind, InertText, StateReason};
use agentlemancer_core::lexicon::{Term, Words};

pub mod decoration;
pub mod glyphs;
pub mod load;
pub mod roles;

pub use decoration::{
    Avatar, CLASS_MAX_SCALARS, ClassRefusal, Decorations, HarnessDecoration, class_of,
};
pub use glyphs::{Badge, GlyphTier, Glyphs, Mark, Motion, PerState, Quest, Structure, Vital};
pub use load::{ThemeChoice, ThemeError, ThemeFault};
pub use roles::{Rgb, RoleName, TagIndex, Theme, ThemeId};

/// `[theme] mode` (ADR-0051): which presentation the cockpit draws and which words every surface
/// speaks. Deliberately no `Default`: "absent means immersive" is `config.rs`'s one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    /// Today's look and the boring words, plus the ledger's facts in plain words.
    Plain,
    /// The immersive look and the necromancer words.
    Immersive,
}

impl ThemeMode {
    /// The value a user writes in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Immersive => "immersive",
        }
    }

    /// The mode a config value names: exact and case-sensitive.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "plain" => Some(Self::Plain),
            "immersive" => Some(Self::Immersive),
            _ => None,
        }
    }

    /// Every accepted value, for a refusal's words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["plain", "immersive"]
    }

    /// The words this mode speaks: the one place the mode chooses them (Q4).
    #[must_use]
    pub const fn words(self) -> Words {
        match self {
            Self::Plain => Words::Plain,
            Self::Immersive => Words::Necromancer,
        }
    }
}

/// The design system in force for a frame: one [`Theme`] and one [`Glyphs`].
///
/// Held by [`UiState`](crate::state::UiState) rather than by [`UiView`](crate::view::UiView),
/// because it is exactly what the UI *does* remember between keystrokes: it is chosen once, at
/// startup, from `config.toml`, and never changes while agentlemancer runs. A theme change is a
/// restart, deliberately — a palette that could shift mid-session would make every screenshot in
/// a bug report ambiguous about which one it was taken under.
///
/// [`Design::default`] is the built-in default theme and the default tier, so a test needs no
/// setup and the fallback path needs no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    /// The colours.
    theme: Theme,
    /// The shapes.
    glyphs: Glyphs,
}

impl Design {
    /// The design a chosen theme and tier produce.
    #[must_use]
    pub const fn new(theme: Theme, glyphs: Glyphs) -> Self {
        Self { theme, glyphs }
    }

    /// The colours in force.
    #[must_use]
    pub const fn theme(&self) -> &Theme {
        &self.theme
    }

    /// The shapes in force.
    #[must_use]
    pub const fn glyphs(&self) -> Glyphs {
        self.glyphs
    }
}

impl Default for Design {
    /// The built-in default theme and the default tier — the value that needs no file and cannot
    /// fail (`load::built_in`).
    fn default() -> Self {
        Self::new(load::built_in(), Glyphs::default())
    }
}

/// What [`load_design`] produced: the design to draw with, and the refusal it fell back from.
///
/// Shaped like `agentlemancer::config::Loaded` on purpose — a caller reports the second field and
/// draws with the first, and neither file's loader can leave a failure unspoken.
#[derive(Debug)]
pub struct LoadedDesign {
    /// What to draw with. The chosen theme when it passed every check, the built-in default
    /// otherwise — never nothing, and never a theme that failed.
    pub design: Design,
    /// Why the chosen theme was refused, when it was. `None` is a positive claim that the design
    /// is the one the user asked for.
    pub refusal: Option<ThemeError>,
}

/// Loads the chosen theme at the chosen tier, falling back to the built-in default on any
/// refusal and handing the reason back to be surfaced.
///
/// Never returns an error: a sidebar that will not start because a colour is out of contract is
/// worse than one drawn in the default palette, and the reason is carried rather than swallowed
/// (No Silent Failures — `crate::run` raises it as a notice, `gentle doctor` prints it).
#[must_use]
pub fn load_design(choice: ThemeChoice, glyphs: Glyphs) -> LoadedDesign {
    match load::theme(choice) {
        Ok(theme) => LoadedDesign {
            design: Design::new(theme, glyphs),
            refusal: None,
        },
        Err(refusal) => LoadedDesign {
            design: Design::new(load::built_in(), glyphs),
            refusal: Some(refusal),
        },
    }
}

/// What to show for a Session whose own title may be empty — the **one** never-blank fallback,
/// shared by the sidebar and the Catalog overlay.
///
/// Precedence: the title as given, else the folder's own name, else the whole folder path, else
/// [`UNTITLED`]. A harness that stores no title is common (`Card::title` and
/// `SessionListing::title` are both documented as possibly empty, and core refuses to invent
/// one), and a blank line in a list of Sessions is unusable: the user cannot tell a nameless
/// Session from a rendering bug.
///
/// Lives here, once, because the sidebar and the Catalog showing *different* text for the same
/// Session is exactly the drift this module exists to prevent — a user who searched for a Card by
/// what the sidebar called it must find it under that name.
///
/// The fallbacks are facts (a path is a real thing about the Session), never an invented title.
#[must_use]
pub fn display_title(title: &str, folder: &Path) -> String {
    if !title.is_empty() {
        return title.to_owned();
    }
    if let Some(name) = folder.file_name() {
        let name = name.to_string_lossy();
        if !name.is_empty() {
            return InertText::from_untrusted(&name).as_str().to_owned();
        }
    }
    let path = folder.display().to_string();
    if path.is_empty() {
        return UNTITLED.to_owned();
    }
    InertText::from_untrusted(&path).as_str().to_owned()
}

/// The last resort of [`display_title`]: no title, and no folder to fall back on either.
///
/// Visibly a placeholder — it says the title is missing, which is true, rather than naming the
/// Session something it is not.
pub const UNTITLED: &str = "(no title)";

/// The plain label for a Card state — the core's own word, verbatim.
///
/// Never abbreviated, never themed, and never dropped when space is short: the state line
/// truncates the badge before it touches this (see [`render`](crate::render)). Shortening
/// "Waiting" to "Wait" would be the cheapest possible lie about the one state that demands a
/// human.
#[must_use]
pub const fn state_label(state: CardState) -> &'static str {
    match state {
        CardState::Dead => "Dead",
        CardState::Busy => "Busy",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Unknown => "Unknown",
        CardState::Done => "Done",
    }
}

/// [`state_label`], in `words`.
///
/// A pass-through today: the six Card state words are plain English in both vocabularies
/// (`ADR-0015`'s honest negative — a divergence was looked for and not invented), so this and
/// [`state_label`] currently answer identically. Built anyway, so a future divergence is one
/// table edit in [`agentlemancer_core::lexicon::Term::pair`] rather than a hunt for every call site.
#[must_use]
pub const fn state_label_in(state: CardState, words: Words) -> &'static str {
    let term = match state {
        CardState::Dead => Term::Dead,
        CardState::Busy => Term::Busy,
        CardState::Waiting => Term::Waiting,
        CardState::Idle => Term::Idle,
        CardState::Unknown => Term::Unknown,
        CardState::Done => Term::Done,
    };
    term.display(words)
}

/// A [`Badge`]'s own word, in `words`.
///
/// [`Badge::Worktree`] does not translate — `worktree`/`branch` name a fact about the folder
/// structure, not a CONTEXT.md entry the lexicon holds a row for, so it is the same word in both
/// vocabularies. Every other badge names a [`Term`], via [`Term::pair`].
#[must_use]
pub const fn badge_word(badge: Badge, words: Words) -> &'static str {
    match badge {
        Badge::Worktree => "worktree",
        Badge::Shadowrealm => Term::ShadowrealmBadge.display(words),
        Badge::Detached => Term::Detached.display(words),
        Badge::Contested => Term::Contested.display(words),
        Badge::Superseded => Term::Superseded.display(words),
        Badge::Lineage => Term::Lineage.display(words),
        Badge::Raised => Term::RaisedBadge.display(words),
        Badge::Buried => Term::BuriedBadge.display(words),
    }
}

/// The two-letter symbol identifying which Harness owns a Session.
///
/// detection.feature requires it on every Card ("the Card shows the Claude Code harness
/// symbol"), because a `SessionId` is only unique per harness — two Cards can otherwise look
/// identical while being different Sessions.
#[must_use]
///
/// Delegates to [`HarnessKind::short_name`] (`ADR-0016`) rather than repeating the table: the
/// Finder's `harness:` facet accepts the same two letters, and a user who reads `cc` on a row must
/// be able to type `h:cc` and find it. One spelling, one place.
pub const fn harness_symbol(harness: HarnessKind) -> &'static str {
    harness.short_name()
}

/// The two-cell prefix on the selected row. Two cells so selecting something never reflows the
/// text beside it.
pub const SELECTION_MARKER: &str = "> ";

/// The two-cell prefix on every unselected row.
pub const SELECTION_BLANK: &str = "  ";

/// The badge on a Card whose pane currently sits in the **Shadowrealm** — the hidden `WezTerm`
/// workspace agentlemancer banishes living Sessions' panes into (CONTEXT.md "Shadowrealm").
///
/// The spelling CONTEXT.md fixes, in one place, so the badge, the tab title agentlemancer sets
/// (`agentlemancer_system::wezterm::SHADOWREALM_TAB_TITLE`), and every mention in the key map agree.
/// Lower case like the worktree badge, because it is the same kind of thing: a fact about *where*
/// a Session is, sitting beside the state label and never replacing it.
pub const SHADOWREALM_BADGE: &str = "shadowrealm";

/// The badge on a Card whose Session is alive with no terminal of its own — a background,
/// scripted, or headless run found by the pid its own harness named (`reconcile`'s Rule Dt,
/// ADR-0006).
///
/// The same kind of thing as [`SHADOWREALM_BADGE`] and rendered beside it: a fact about *where* a
/// Session's process is — in no terminal, therefore in no pane — sitting next to the state label
/// and never replacing it. A detached Session that is Waiting still reads `Waiting · cc ·
/// detached`, because where it runs does not change whether it needs a human.
pub const DETACHED_BADGE: &str = "detached";

/// The badge on a Card whose Session more than one running process is currently running —
/// `reconcile`'s Rule C, the **Contested** badge (CONTEXT.md "Contested").
///
/// The same kind of thing as [`SHADOWREALM_BADGE`] and [`DETACHED_BADGE`]: a fact about *how many
/// bodies* a Session has, sitting beside the state label and never replacing it — a contested
/// Session that is Waiting still reads `Waiting · cc · contested`. Unlike the other two this one
/// carries data (`agentlemancer_ui::render`'s own composite string names the panes, CONTEXT.md "badged
/// `contested` with the panes named"); this constant is only the fixed word the composite starts
/// with, so the three badges' base wording stays in one place.
pub const CONTESTED_BADGE: &str = "contested";

/// The badge on a Card another Session was proven to continue — **Superseded** (CONTEXT.md
/// "Superseded", `ADR-0012`).
///
/// The same kind of thing as [`SHADOWREALM_BADGE`] and [`DETACHED_BADGE`]: lower case, sitting
/// beside the state label and never replacing it — a Superseded Session that is Waiting still
/// reads `Waiting · cc · superseded`, and one that is alive still reads alive. It says what
/// *happened to the conversation*, not what the agent is doing.
pub const SUPERSEDED_BADGE: &str = "superseded";

/// The badge on a head Card with a **Lineage** folded behind it, followed by how many rows the
/// fold holds — `lineage: 3` (`ADR-0012`).
///
/// Carries data like [`CONTESTED_BADGE`], and this constant is only the fixed word the composite
/// starts with. The number is **exactly the rows hidden behind this Card** and never a count of
/// "known ancestors": an ancestor that is alive keeps its own Card on screen and a buried one is
/// out of sight by the user's own choice, so counting either would be a badge claiming to hide
/// something it is not hiding.
pub const LINEAGE_BADGE: &str = "lineage";

/// The badge on a Finder card whose Session has a Card in the sidebar — **Raised** (CONTEXT.md
/// "Raised"), the counterpart of [`BURIED_BADGE`].
///
/// The same kind of thing as [`SHADOWREALM_BADGE`] and rendered the same way: lower case, beside
/// the state label and never replacing it — a Raised Session that is Waiting still reads
/// `Waiting · raised · cc`. It is the one word CONTEXT.md's Track/Raised line fixes for the
/// *state*, so the Finder cannot drift back into calling it "tracked".
pub const RAISED_BADGE: &str = "raised";

/// The badge on a Finder card whose Session the user buried (CONTEXT.md "Bury") — the counterpart
/// of [`RAISED_BADGE`], and the badge that says Track is the action which brings this Session
/// back.
///
/// Wins over [`RAISED_BADGE`] when a store records a Session as both, because that is the one
/// contradiction `reconcile` repairs, and it repairs it to buried: the Finder must not be the one
/// surface that reads the corrupt record the other way.
pub const BURIED_BADGE: &str = "buried";

/// An age as the **coarsest single unit** that is not zero: `42s`, `5m`, `1h`, `2d`, `4w` — or
/// `?` when there is no age to state at all.
///
/// The Finder's own age indicator (CONTEXT.md "Finder"), where one Session's line has room for
/// two or three cells and a reader wants "recent or ancient", not a duration.
///
/// - **Rounds down**, like `compact_age`, so the age shown is never a larger claim than the age
///   measured: 6 d 23 h reads `6d`, and 13 h 59 m reads `13h`.
/// - **Weeks are the largest unit**, and a week is exactly seven days. Nothing here says months
///   or years: a month is not a fixed number of days, and inventing one to save two cells would
///   be arithmetic pretending to be a calendar. A year-old Session reads `52w`.
/// - `None` renders [`AGE_UNKNOWN`] — the honest answer for a Session whose harness records no
///   trustworthy stamp, and for a Catalog nobody has refreshed yet. Never `0s`, which would claim
///   the Session was active this second.
/// - A **negative** age — a stamp from the future — renders `future`, the same word
///   `compact_age` already uses for it. Not `?`: the stamp is known, it simply cannot be an
///   age, and calling a broken clock "unknown" would hide it.
///
/// Deliberately *not* `compact_age`, which the Card's own `no signal 13h` reason uses: that one
/// stops at days on purpose (a signal age is a reason to distrust a state, and days are the unit
/// that reads as alarming), while this one must stay two or three cells for ages measured in
/// months. Two callers, two contracts, both written down.
#[must_use]
pub fn age_tag(millis: Option<i64>) -> String {
    let Some(millis) = millis else {
        return AGE_UNKNOWN.to_owned();
    };
    if millis < 0 {
        return "future".to_owned();
    }
    let seconds = millis / 1_000;
    match seconds {
        ..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        86_400..604_800 => format!("{}d", seconds / 86_400),
        _ => format!("{}w", seconds / 604_800),
    }
}

/// What [`age_tag`] renders when there is no age: one cell, visibly a question rather than a
/// number, so "nobody recorded when this Session last ran" can never be read as "just now".
pub const AGE_UNKNOWN: &str = "?";

/// The compact form of a [`StateReason`], for the Card's own second line — or `None` when the
/// reason adds nothing to the state label beside it.
///
/// `None` for [`StateReason::SignalsAgree`] and [`StateReason::NoLiveProcess`], deliberately:
/// those are what `Busy`/`Waiting`/`Idle` and `Dead` already say, and repeating them in the one
/// place a Card has no cells to spare would push a real badge off the line. Every other reason
/// is a distinction the label alone cannot draw — six different things read `Unknown` — and is
/// worth its cells (ADR-0006).
///
/// Kept short enough to sit in a 40-column sidebar beside `Unknown · cc`, and phrased as the
/// *finding* rather than as advice: `no signal 13h`, not "check your hooks". Exhaustive, no `_`
/// arm.
#[must_use]
pub fn reason_label(reason: StateReason) -> Option<String> {
    match reason {
        // `ReportOutranksCorroboration` joins these two, and for the same reason rather than a
        // similar one: the state it produced is exactly as certain as `SignalsAgree`'s, and
        // there is nothing for the user to do about a corroborating claim that was overruled.
        // The distinction is kept for `gentle doctor`, which prints the reason whole.
        StateReason::SignalsAgree
        | StateReason::ReportOutranksCorroboration
        | StateReason::NoLiveProcess => None,
        // Present tense, and a fact rather than a promise: agentlemancer started a pane and nothing has
        // reported back yet. It is the shortest-lived reason there is
        // (`SPAWN_RECEIPT_VALIDITY_MILLIS`), so it needs no age — by the time an age would be
        // interesting the reason is gone.
        StateReason::JustSpawned { millis: _ } => Some("starting".to_owned()),
        StateReason::NeverSignalled => Some("no signal ever".to_owned()),
        StateReason::NoSignal { millis } => Some(format!("no signal {}", compact_age(millis))),
        StateReason::SupersededByUnreadableEvent => Some("event unreadable".to_owned()),
        StateReason::SourcesDisagree => Some("sources disagree".to_owned()),
        StateReason::AttentionUncorroborated => Some("attention unconfirmed".to_owned()),
        StateReason::ReachDegraded { surface } => {
            Some(format!("{} unreadable", surface_label(surface)))
        }
        // Not "store unreadable": nothing was unreadable, nothing was even looked at, and a
        // wiring defect reported as a permissions problem sends the user to the wrong file.
        //
        // "harness", not "program" (`ADR-0014`): this is one of exactly two strings the rename
        // reaches, because it is one of exactly two places the old word was ever *printed*.
        StateReason::HarnessNotObserved => Some("harness not observed".to_owned()),
        // `Waiting · screen`. One word, and it is the one the user can check by hand: it says
        // *where the claim came from* — the pane's own visible dialog, not a hook — so a Card
        // that summons a human on this evidence names its evidence (ADR-0013).
        StateReason::ScreenCorroborated => Some("screen".to_owned()),
        // One word, and the word `ScreenCorroborated`'s sibling: it names *where the claim came
        // from* — the pane's own title, read off the surface, not a hook (`ADR-0030`). The state
        // beside it is `Idle`, and this is the reason a `✳` title with no hook since ends a stale
        // Busy rather than a fresh one; it never says Done, because a title can testify to a turn
        // having stopped and never to a turn having finished (`ADR-0029`).
        StateReason::TitleEndsStaleBusy => Some("title".to_owned()),
        // `Idle · refused` (G6): what the operator did — dismissed a permission dialog — so
        // it is checkable from memory. The claim stands on two of Claude Code's own records, the
        // transcript and the status file, so naming one source the way `screen`/`title` do would
        // name half of it (`ADR-0040`). Never Done: a refused turn was interrupted, not finished.
        StateReason::RequestRefused => Some("refused".to_owned()),
    }
}

/// What a [`DegradedSurface`] is called on a Card. One word each, matching the notice scopes the
/// footer uses for the same three surfaces, so the Card and the notice never name one thing two
/// ways.
#[must_use]
pub const fn surface_label(surface: DegradedSurface) -> &'static str {
    match surface {
        DegradedSurface::HarnessStore => "store",
        DegradedSurface::Mux => "mux",
        DegradedSurface::ProcessTable => "processes",
    }
}

/// An age in milliseconds as the shortest honest thing that fits on a Card: `42s`, `9m`, `13h`,
/// `4d`.
///
/// Rounds **down** to the unit shown, so the age displayed is never larger than the age measured
/// — "no signal 13h" for something 13 h 59 min old is a smaller claim than the truth, and the
/// direction matters: this number is a reason to distrust the state, and overstating it would
/// make a Card look worse than the evidence says.
///
/// A **negative** age — a stamp from the future, which `reconcile`'s Rule F treats as a
/// contradiction rather than as freshness — renders as `future`, because "-3h ago" is not a
/// sentence and clamping it to `0s` would present a broken clock as a fresh signal.
fn compact_age(millis: i64) -> String {
    if millis < 0 {
        return "future".to_owned();
    }
    let seconds = millis / 1_000;
    match seconds {
        ..60 => format!("{seconds}s"),
        60..3_600 => format!("{}m", seconds / 60),
        3_600..86_400 => format!("{}h", seconds / 3_600),
        _ => format!("{}d", seconds / 86_400),
    }
}

#[cfg(test)]
mod design_files {
    //! The two design documents nothing loads at runtime — pinned here so a corrected document
    //! cannot drift back out of true, which is the promise `design/density.toml`'s own header
    //! makes.

    use super::{SELECTION_BLANK, SELECTION_MARKER, glyphs::Structure};
    use ratatui::text::Span;

    /// One design file's parsed table, or a test failure naming the file.
    fn parsed(name: &str, source: &str) -> toml::Table {
        match toml::from_str(source) {
            Ok(table) => table,
            Err(error) => panic!("design/{name} must be valid TOML, got {error}"),
        }
    }

    /// One cell width as the document spells it — an integer, so the two can be compared.
    fn cells(text: &str) -> i64 {
        match i64::try_from(Span::raw(text).width()) {
            Ok(width) => width,
            Err(error) => panic!("a cell width must fit an i64, got {error}"),
        }
    }

    /// One integer at a dotted path, or a test failure naming it.
    fn number(table: &toml::Table, section: &str, key: &str) -> i64 {
        match table
            .get(section)
            .and_then(toml::Value::as_table)
            .and_then(|inner| inner.get(key))
            .and_then(toml::Value::as_integer)
        {
            Some(found) => found,
            None => panic!("[{section}] {key} must be an integer"),
        }
    }

    #[test]
    fn every_design_file_is_valid_toml() {
        // A document that claims to be TOML and is not is a document nobody can check. The
        // handover's `density.toml` and `finder.toml` both put a table header and its keys on
        // one line, which no parser accepts; they were reformatted, and this is what keeps them
        // parseable.
        let _ = parsed("density.toml", include_str!("../design/density.toml"));
        let _ = parsed("finder.toml", include_str!("../design/finder.toml"));
        let _ = parsed("glyphs.toml", include_str!("../design/glyphs.toml"));
    }

    #[test]
    fn the_density_document_matches_the_layout_the_code_actually_draws() {
        // Every number here was wrong in the handover in one direction or another (`ADR-0014`):
        // `line2_indent` was 4, the lineage row was two lines, its marker was placed a level
        // deeper than the code puts it, and `folded` was false — the inverse of the shipped
        // default, since `lineage_expanded` starts empty and an empty set means every fold is
        // closed.
        let density = parsed("density.toml", include_str!("../design/density.toml"));

        assert_eq!(
            number(&density, "gutter", "left"),
            cells(SELECTION_MARKER),
            "the gutter is the selection marker's own two cells"
        );
        assert_eq!(
            number(&density, "gutter", "line2_indent"),
            cells(crate::render::SECOND_LINE_INDENT),
            "a grown attention row's second line is indented by exactly the prefix render.rs writes"
        );
        assert_eq!(
            number(&density, "rhythm", "blank_rows"),
            0,
            "no row leaves a blank line after itself (ADR-0035)"
        );

        // A folded lineage row: two gutter cells, then the marker, then the title.
        let marker = cells(SELECTION_BLANK);
        assert_eq!(number(&density, "lineage", "row_marker_col"), marker);
        assert_eq!(
            number(&density, "lineage", "row_title_col"),
            marker + cells(Structure::LineageRow.tier_default()),
        );
        assert_eq!(
            number(&density, "lineage", "row_lines"),
            1,
            "a folded ancestor is one line, not the two a Card gets"
        );
        assert_eq!(number(&density, "lineage", "blank_rows"), 0);

        let folded = density
            .get("lineage")
            .and_then(toml::Value::as_table)
            .and_then(|lineage| lineage.get("folded"))
            .and_then(toml::Value::as_bool);
        assert_eq!(
            folded,
            Some(true),
            "the shipped default is folded: `lineage_expanded` starts empty"
        );
        // The row grammar's widths (`[worktree_row]`, the reason column, the bands) are not
        // compared here any more (Arc 18, step0-r3 F-4): this parses a document nothing
        // loads and draws no frame, so `tests/rows.rs` and `tests/cells.rs` assert the drawn
        // columns' distances from the right edge instead.
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AGE_UNKNOWN, BURIED_BADGE, CONTESTED_BADGE, DETACHED_BADGE, RAISED_BADGE,
        SHADOWREALM_BADGE, age_tag, compact_age, reason_label, surface_label,
    };
    use agentlemancer_core::domain::{DegradedSurface, StateReason};

    #[test]
    fn a_theme_mode_is_exact_and_chooses_the_words() {
        use super::ThemeMode;
        use agentlemancer_core::lexicon::Words;
        for mode in [ThemeMode::Plain, ThemeMode::Immersive] {
            assert_eq!(ThemeMode::from_key(mode.key()), Some(mode));
            assert!(ThemeMode::accepted().contains(&mode.key()));
        }
        for wrong in ["Plain", " plain", "immersive ", "", "necromancer"] {
            assert_eq!(ThemeMode::from_key(wrong), None, "{wrong:?}");
        }
        assert_eq!(ThemeMode::Plain.words(), Words::Plain);
        assert_eq!(ThemeMode::Immersive.words(), Words::Necromancer);
    }

    #[test]
    fn the_reasons_a_state_label_already_carries_render_nothing() {
        // The Card's second line is the one place with no cells to spare: repeating what
        // `Busy`/`Dead` already say would push a real badge off the line. An overruled
        // corroborating claim joins them — the state is exactly as certain either way, and the
        // distinction is kept for `gentle doctor`, which prints the reason whole.
        assert_eq!(reason_label(StateReason::SignalsAgree), None);
        assert_eq!(reason_label(StateReason::NoLiveProcess), None);
        assert_eq!(reason_label(StateReason::ReportOutranksCorroboration), None);
    }

    #[test]
    fn every_other_reason_renders_a_distinction_the_state_label_cannot_draw() {
        // Six things read `Unknown`; a user who cannot tell them apart learns to distrust the
        // whole sidebar (ADR-0006).
        for (reason, expected) in [
            (StateReason::NeverSignalled, "no signal ever"),
            (
                StateReason::NoSignal { millis: 46_800_000 },
                "no signal 13h",
            ),
            (StateReason::SupersededByUnreadableEvent, "event unreadable"),
            (StateReason::SourcesDisagree, "sources disagree"),
            (
                StateReason::AttentionUncorroborated,
                "attention unconfirmed",
            ),
            (
                StateReason::ReachDegraded {
                    surface: DegradedSurface::Mux,
                },
                "mux unreadable",
            ),
            // Not "store unreadable": nothing was read *or* refused, and sending the user to
            // check a file's permissions would be a report that is wrong on exactly the day it
            // matters. "harness" since `ADR-0014` — the word CONTEXT.md now uses for what the
            // Session runs inside.
            (StateReason::HarnessNotObserved, "harness not observed"),
            // The one reason a *known* state carries, and it must: `Waiting` on a hook report and
            // `Waiting` on a dialog read off the screen are the same summons resting on very
            // different evidence, and only one of them can be checked by looking (ADR-0013).
            (StateReason::ScreenCorroborated, "screen"),
            // `Idle · refused` (G6, `ADR-0040`): what the operator did, checkable from
            // memory, on a state the label alone would not explain.
            (StateReason::RequestRefused, "refused"),
        ] {
            assert_eq!(
                reason_label(reason).as_deref(),
                Some(expected),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn an_age_rounds_down_and_a_stamp_from_the_future_is_not_a_fresh_signal() {
        // Rounding down keeps the rendered age a *smaller* claim than the measured one: this
        // number is a reason to distrust a state, and overstating it would make a Card look
        // worse than the evidence says.
        for (millis, expected) in [
            (0, "0s"),
            (59_999, "59s"),
            (60_000, "1m"),
            (3_599_999, "59m"),
            (3_600_000, "1h"),
            (46_800_000, "13h"),
            (86_400_000, "1d"),
        ] {
            assert_eq!(compact_age(millis), expected, "{millis} ms");
        }
        assert_eq!(
            compact_age(-3_600_000),
            "future",
            "a broken clock is never rendered as a fresh signal"
        );
    }

    #[test]
    fn the_surface_words_are_one_each_and_the_badges_are_lower_case_facts_about_where() {
        for surface in [
            DegradedSurface::HarnessStore,
            DegradedSurface::Mux,
            DegradedSurface::ProcessTable,
        ] {
            let label = surface_label(surface);
            assert!(!label.contains(' '), "{label} must be one word");
        }
        for badge in [SHADOWREALM_BADGE, DETACHED_BADGE, CONTESTED_BADGE] {
            assert_eq!(badge, badge.to_lowercase(), "badges are lower case");
        }
        assert_eq!(DETACHED_BADGE, "detached");
        assert_eq!(CONTESTED_BADGE, "contested");
    }

    #[test]
    fn the_standing_badges_are_lower_case_facts_beside_a_state_never_a_state() {
        // CONTEXT.md "Raised": a Session's standing is not a Card state, so its badge is spelled
        // like the other badges — lower case, one word, sitting next to the state label. And it
        // is never the word "tracked": that spelling names the *action*, and the state is Raised.
        for badge in [RAISED_BADGE, BURIED_BADGE] {
            assert_eq!(badge, badge.to_lowercase(), "badges are lower case");
            assert!(!badge.contains(' '), "{badge} must be one word");
        }
        assert_eq!(RAISED_BADGE, "raised");
        assert_eq!(BURIED_BADGE, "buried");
        assert_ne!(RAISED_BADGE, "tracked");
    }

    #[test]
    fn the_finder_age_tag_is_the_coarsest_whole_unit_and_rounds_down() {
        // The Finder's line 1 has two or three cells for "recent or ancient". Rounding down keeps
        // the claim smaller than the measurement, exactly like `compact_age`: 6 d 23 h is `6d`,
        // never `7d`, and certainly never `1w`.
        for (millis, expected) in [
            (0_i64, "0s"),
            (59_999, "59s"),
            (60_000, "1m"),
            (300_000, "5m"),
            (3_599_999, "59m"),
            (3_600_000, "1h"),
            (86_399_999, "23h"),
            (86_400_000, "1d"),
            (172_800_000, "2d"),
            (604_799_999, "6d"),
            (604_800_000, "1w"),
            (2_419_200_000, "4w"),
            (31_449_600_000, "52w"),
        ] {
            assert_eq!(age_tag(Some(millis)), expected, "{millis} ms");
        }
    }

    #[test]
    fn an_age_nobody_recorded_is_a_question_mark_and_a_future_stamp_says_so() {
        // Two different absences, two different words. `?` is "no harness recorded when this
        // Session last ran" — never `0s`, which would claim it ran this second. `future` is the
        // opposite problem: the stamp is known and cannot be an age, and `compact_age` already
        // spells that case, so the Finder does not invent a second word for it.
        assert_eq!(age_tag(None), AGE_UNKNOWN);
        assert_eq!(AGE_UNKNOWN, "?");
        assert_eq!(age_tag(Some(-1)), "future");
        assert_eq!(age_tag(Some(-3_600_000)), "future");
    }
}
