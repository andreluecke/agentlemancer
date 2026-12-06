//! The three glyph tiers, and which glyph each thing on screen gets.
//!
//! # Why this table is code and the themes are files
//!
//! A theme is a table of values a user picks between, so it is data and it is parsed. A **tier**
//! is not: it is a closed set of three, each of which had to be checked against real fonts before
//! it could be shipped (`design/glyphs.toml`'s header records that check, font by font). There is
//! nothing for a user to retune here — only a tier to pick, when their font cannot draw the
//! default one.
//!
//! So the table lives here, and `design/glyphs.toml` is the reviewable document beside it. A test
//! parses that file and asserts every cell matches this module, which is what stops the two from
//! drifting; the file is where a change is argued, this is where it is enforced.
//!
//! # The tier is never auto-detected
//!
//! Font probing lies — a font can carry a codepoint and draw it at the wrong width, and a
//! terminal can substitute a font agentlemancer never asked about. A wrong guess shifts every column
//! in a fixed-width pane. So the tier is a setting (`[theme] tier`), it defaults to
//! [`GlyphTier::Unicode`], and `gentle doctor` prints one probe row per tier so a user can see what
//! their own font actually draws rather than being told.
//!
//! # Known limitation: East-Asian Ambiguous width
//!
//! Every state glyph — and most badges — has East-Asian Width **Ambiguous**. `unicode-width`
//! answers 1, which is what ratatui's layout assumes and what `WezTerm` draws by default, but a
//! terminal configured with `treat_east_asian_ambiguous_width_as_wide` renders them in two cells
//! and every column right of the glyph shifts. There is no query-free way to find that setting
//! out, so it is recorded rather than "fixed", and [`GlyphTier::Ascii`] is the escape hatch.

use std::borrow::Cow;

use agentlemancer_core::domain::CardState;
use agentlemancer_core::spell::catalog::{FALLBACK_GLYPH, GlyphCells, GlyphSlot, SpellMark};

/// Which set of glyphs is drawn.
///
/// Closed, and never auto-detected (module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub enum GlyphTier {
    /// Shapes every mainstream monospace font carries — verified present in `Menlo` *and*
    /// `MesloLGS NF`. The default: it assumes no patched font.
    #[default]
    Unicode,
    /// Font Awesome 4 codepoints from a Nerd Font, plus the powerline segment separator. Opt-in,
    /// because these live in the Private Use Area and a font without them draws boxes.
    NerdFont,
    /// 7-bit throughout — the escape hatch for a broken font stack, and what keeps a piped
    /// capture diff-able.
    Ascii,
}

impl GlyphTier {
    /// Every tier, in the order `gentle doctor` prints them.
    pub const ALL: [Self; 3] = [Self::Unicode, Self::NerdFont, Self::Ascii];

    /// The value a user writes in `config.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Unicode => "unicode",
            Self::NerdFont => "nerdfont",
            Self::Ascii => "ascii",
        }
    }

    /// The tier a config value names, or `None` for a word no tier answers to.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tier| tier.key() == key)
    }

    /// Every accepted value, for the config refusal and for `gentle doctor`.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["unicode", "nerdfont", "ascii"]
    }

    /// This tier's glyph for a Card state.
    #[must_use]
    pub const fn state(self, state: CardState) -> &'static str {
        match (self, state) {
            (Self::Unicode, CardState::Dead) => "○",
            (Self::Unicode, CardState::Busy) => "◐",
            (Self::Unicode, CardState::Waiting) => "◆",
            (Self::Unicode, CardState::Idle) => "●",
            (Self::NerdFont, CardState::Dead) => "\u{f011}",
            (Self::NerdFont, CardState::Busy) => "\u{f110}",
            (Self::NerdFont, CardState::Waiting) => "\u{f0f3}",
            (Self::NerdFont, CardState::Idle) => "\u{f111}",
            (Self::Unicode | Self::NerdFont, CardState::Unknown) => "\u{25cc}",
            (Self::Ascii, CardState::Dead) => ".",
            (Self::Ascii, CardState::Busy) => "*",
            (Self::Ascii, CardState::Waiting) => "!",
            (Self::Ascii, CardState::Idle) => "o",
            (Self::Ascii, CardState::Unknown) => "-",
            // `✓` (U+2713), the mark `Structure::NoticeFailed`'s `✗` answers: the tier's own
            // check, one cell, present in Menlo and MesloLGS NF. Not `●`-with-a-tick and not a
            // filled circle: Done is the one state whose shape says *completed*, and the ascii
            // tier spells it `+` — 7-bit, and free in this slot (`!` is Waiting's, `*` Busy's).
            (Self::Unicode, CardState::Done) => "\u{2713}",
            // Font Awesome 4 `fa-check` — the same icon set this tier's other five come from.
            (Self::NerdFont, CardState::Done) => "\u{f00c}",
            (Self::Ascii, CardState::Done) => "+",
        }
    }

    /// The frames this tier's Busy glyph turns through while the list animates (`[list]
    /// animation`), one per [`BUSY_STEP_FRAMES`](crate::state::BUSY_STEP_FRAMES) animation frames:
    /// a half-filled circle turning clockwise in `unicode` (its first frame is the still `◐`), the
    /// Fira Code spinner arcs every Nerd Font ≥ 3.0 carries in `nerdfont`, and the still `*` alone
    /// in `ascii` — one frame, so it never moves and a piped capture stays diff-able.
    #[must_use]
    pub const fn busy_frames(self) -> &'static [&'static str] {
        match self {
            Self::Unicode => &["◐", "◓", "◑", "◒"],
            Self::NerdFont => &[
                "\u{ee06}", "\u{ee07}", "\u{ee08}", "\u{ee09}", "\u{ee0a}", "\u{ee0b}",
            ],
            Self::Ascii => &["*"],
        }
    }

    /// This tier's glyph for a badge.
    #[must_use]
    pub const fn badge(self, badge: Badge) -> &'static str {
        match (self, badge) {
            // ψ, not the handover's ⋔ (U+22D4): that codepoint is in no monospace font installed
            // on the machine this was audited on — not Menlo, not SFNSMono, not MesloLGS NF, not
            // SymbolsNerdFontMono — and a badge nobody's font can draw is a box.
            (Self::Unicode, Badge::Worktree) => "ψ",
            (Self::Unicode, Badge::Shadowrealm) => "☾",
            (Self::Unicode, Badge::Detached) => "∅",
            (Self::Unicode, Badge::Contested) => "!",
            (Self::Unicode, Badge::Superseded) => "»",
            (Self::Unicode, Badge::Lineage) => "≡",
            (Self::Unicode, Badge::Raised) => "↑",
            (Self::Unicode, Badge::Buried) => "↓",
            (Self::NerdFont, Badge::Worktree) => "\u{f126}",
            (Self::NerdFont, Badge::Shadowrealm) => "\u{f186}",
            (Self::NerdFont, Badge::Detached) => "\u{f127}",
            (Self::NerdFont, Badge::Contested) => "\u{f071}",
            (Self::NerdFont, Badge::Superseded) => "\u{f101}",
            (Self::NerdFont, Badge::Lineage) => "\u{f24d}",
            (Self::NerdFont, Badge::Raised) => "\u{f062}",
            (Self::NerdFont, Badge::Buried) => "\u{f063}",
            (Self::Ascii, Badge::Worktree) => "y",
            (Self::Ascii, Badge::Shadowrealm) => "~",
            (Self::Ascii, Badge::Detached) => "-",
            // `X`, not `!`: in this tier `!` is already the Waiting state, and the state column
            // is the first thing a reader's eye lands on. `X` is 7-bit, so contested is exactly
            // as font-independent as it was meant to be.
            (Self::Ascii, Badge::Contested) => "X",
            (Self::Ascii, Badge::Superseded) => ">",
            (Self::Ascii, Badge::Lineage) => "=",
            (Self::Ascii, Badge::Raised) => "^",
            (Self::Ascii, Badge::Buried) => "v",
        }
    }

    /// This tier's spelling of a structural marker.
    #[must_use]
    pub const fn structure(self, part: Structure) -> &'static str {
        match (self, part) {
            (Self::Unicode | Self::NerdFont, Structure::FoldOpen) => "▾",
            (Self::Unicode | Self::NerdFont, Structure::FoldClosed) => "▸",
            // The powerline separator U+E0B0 lives in the Private Use Area, so it belongs to the
            // nerdfont tier and nowhere else. The unicode tier closes a tag with `❯` instead.
            (Self::Unicode, Structure::CryptTagEdge) => "❯",
            (Self::NerdFont, Structure::CryptTagEdge) => "\u{e0b0}",
            (Self::Unicode | Self::NerdFont, Structure::LineageRow) => "└ ",
            (Self::Unicode | Self::NerdFont, Structure::Separator) => " · ",
            (Self::Unicode | Self::NerdFont, Structure::Truncate) => "…",
            (Self::Unicode | Self::NerdFont, Structure::ScrolledAbove) => "↑",
            (Self::Unicode | Self::NerdFont, Structure::FinderClose) => "✕",
            // ⌂ (U+2302 HOUSE, not an emoji) marks a project's own folder — its main checkout or a
            // plain folder's one row; ψ marks a linked worktree, the shape the `worktree` badge
            // already taught (`ADR-0031`).
            (Self::Unicode, Structure::ChamberMain) => "⌂",
            (Self::Unicode, Structure::ChamberLinked) => "ψ",
            (Self::NerdFont, Structure::ChamberMain) => "\u{f015}",
            (Self::NerdFont, Structure::ChamberLinked) => "\u{f126}",
            // The divider between the sections and the projects (`ADR-0035`, R5): a box
            // drawing light horizontal, repeated across the list; `_` in 7-bit (`-` is the empty
            // cell's, Y9).
            (Self::Unicode | Self::NerdFont, Structure::Divider) => "─",
            // The three worktree cells (`ADR-0035`): fill is the stage reached — an
            // empty square, a half-filled one (U+2B13), a full one — so the shape alone tells the
            // stages apart with colour switched off (Q4). `- = #` in 7-bit, thinnest to heaviest.
            (Self::Unicode | Self::NerdFont, Structure::CellEmpty) => "□",
            (Self::Unicode | Self::NerdFont, Structure::CellHalf) => "⬓",
            (Self::Unicode | Self::NerdFont, Structure::CellFull) => "■",
            // Uncommitted changes in a worktree (Q4): a pencil; `%` in 7-bit, a
            // character no list glyph of that tier uses.
            (Self::Unicode | Self::NerdFont, Structure::Dirty) => "✎",
            (Self::Ascii, Structure::FoldOpen) => "v",
            (Self::Ascii, Structure::FoldClosed) => ">",
            (Self::Ascii, Structure::CryptTagEdge) => ":",
            (Self::Ascii, Structure::LineageRow) => "`-",
            (Self::Ascii, Structure::Separator) => " - ",
            (Self::Ascii, Structure::Truncate) => "~",
            (Self::Ascii, Structure::ScrolledAbove) => "^",
            (Self::Ascii, Structure::FinderClose) => "x",
            (Self::Ascii, Structure::ChamberMain) => "@",
            (Self::Ascii, Structure::ChamberLinked) => "y",
            (Self::Ascii, Structure::Divider) => "_",
            (Self::Ascii, Structure::CellEmpty) => "-",
            (Self::Ascii, Structure::CellHalf) => "=",
            (Self::Ascii, Structure::CellFull) => "#",
            (Self::Ascii, Structure::Dirty) => "%",
            // `!` in every tier, deliberately: it is already 7-bit, already one cell, and
            // already what `render.rs` drew before this table existed — there is nothing here
            // for a tier to change.
            (Self::Unicode | Self::NerdFont | Self::Ascii, Structure::NoticeDegraded) => "!",
            (Self::Unicode | Self::NerdFont, Structure::NoticeFailed) => "\u{2717}",
            // Not `!`: that is already `NoticeDegraded`'s glyph in this same tier (and the
            // Waiting state's). `X` is free in the *structure* slot — `Badge::Contested` uses
            // the same letter for the same reason, "something is wrong", but badges and
            // structural markers are different slots, so the repeat is not the kind this file's
            // uniqueness rule (design/glyphs.toml, "within a slot") forbids.
            (Self::Ascii, Structure::NoticeFailed) => "X",
            // The armed row's mark (Arc 17 follow-up): the arrowhead an armed agent is aimed
            // with, U+27A4 — text presentation, East-Asian-width Neutral, one cell. `&` in 7-bit:
            // `>` is the collapsed header's and `*`/`+` are Busy's and Done's beside it.
            (Self::Unicode | Self::NerdFont, Structure::Armed) => "\u{27a4}",
            (Self::Ascii, Structure::Armed) => "&",
            // The armed **worktree** row's mark (Arc 18, R9): U+21E8 RIGHTWARDS WHITE ARROW
            // — an outline arrow beside the agent's solid one, so the two armings are told apart
            // in a shape. Text presentation, East-Asian-width Neutral, one cell. `$` in 7-bit, a
            // character no state, badge, structure, cell or mark glyph uses.
            (Self::Unicode | Self::NerdFont, Structure::ArmedChamber) => "\u{21e8}",
            (Self::Ascii, Structure::ArmedChamber) => "$",
            // The glowing row's edge (ADR-0051): U+258C LEFT HALF BLOCK, one cell, the toy's
            // selection bar. `|` in 7-bit, a character no other structural marker uses.
            (Self::Unicode | Self::NerdFont, Structure::GlowEdge) => "\u{258c}",
            (Self::Ascii, Structure::GlowEdge) => "|",
        }
    }

    /// This tier's spelling of a mark inside agentlemancer's own words.
    #[must_use]
    pub const fn mark(self, mark: Mark) -> &'static str {
        match (self, mark) {
            (Self::Unicode | Self::NerdFont, Mark::Ahead) => "↑",
            (Self::Unicode | Self::NerdFont, Mark::Behind) => "↓",
            // U+2212 MINUS SIGN, not the hyphen: it lines up with `+` in a lines count.
            (Self::Unicode | Self::NerdFont, Mark::Minus) => "\u{2212}",
            (Self::Unicode | Self::NerdFont, Mark::Dash) => " \u{2014} ",
            (Self::Ascii, Mark::Ahead) => "^",
            (Self::Ascii, Mark::Behind) => "v",
            (Self::Ascii, Mark::Minus) => "-",
            // The same three cells as the separator's ` - ` in this tier: a different slot, so
            // the repeat is not one the slot rule forbids, and 7-bit has no second dash.
            (Self::Ascii, Mark::Dash) => " - ",
        }
    }

    /// This tier's spelling of the immersive quest marker (ADR-0052, I23): `!` for a Waiting
    /// agent, the same in every tier (7-bit and one cell).
    #[must_use]
    pub const fn quest(self, quest: Quest) -> &'static str {
        match (self, quest) {
            (Self::Unicode | Self::NerdFont | Self::Ascii, Quest::Waiting) => "!",
        }
    }

    /// This tier's spelling of one cell of the immersive health bar (ADR-0052, I24).
    #[must_use]
    pub const fn vital(self, vital: Vital) -> &'static str {
        match (self, vital) {
            (Self::Unicode | Self::NerdFont, Vital::Heart) => "\u{2665}",
            (Self::Unicode | Self::NerdFont, Vital::Full) => "\u{25b0}",
            (Self::Unicode | Self::NerdFont, Vital::Empty) => "\u{25b1}",
            (Self::Ascii, Vital::Heart) => "[",
            (Self::Ascii, Vital::Full) => "#",
            (Self::Ascii, Vital::Empty) => ".",
        }
    }

    /// This tier's spelling of one glyph of the immersive motion (ADR-0054): the footer's tip mark,
    /// the mascot's speech pointer and the paint of a buried row's departing rectangle.
    #[must_use]
    pub const fn motion(self, motion: Motion) -> &'static str {
        match (self, motion) {
            (Self::Unicode | Self::NerdFont, Motion::Tip) => "\u{2726}",
            (Self::Unicode | Self::NerdFont, Motion::Pointer) => "\u{25c2}",
            (Self::Unicode | Self::NerdFont, Motion::Departing) => "\u{2581}",
            (Self::Ascii, Motion::Tip) => "*",
            (Self::Ascii, Motion::Pointer) => "<",
            (Self::Ascii, Motion::Departing) => "_",
        }
    }
}

/// A glyph of the immersive motion (ADR-0054): never a state and never a meaning, so a slot of its
/// own (its ascii `*`, `<` and `_` repeat characters other slots use, which the per-slot
/// uniqueness rule allows).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Motion {
    /// The mark before a footer tip (`✦`, ascii `*`).
    Tip,
    /// The mascot's speech pointer (`◂`, ascii `<`).
    Pointer,
    /// What a buried row's departing rectangle is painted with (`▁`, ascii `_`).
    Departing,
}

impl Motion {
    /// Every motion glyph, for a test.
    pub const ALL: [Self; 3] = [Self::Tip, Self::Pointer, Self::Departing];

    /// This glyph's key in `design/glyphs.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Tip => "tip",
            Self::Pointer => "pointer",
            Self::Departing => "departing",
        }
    }
}

/// The immersive quest marker: a Waiting agent's state glyph on its attention row and agent row
/// (ADR-0052, I23), in the glyph's own cell. A slot of its own, like [`Mark`]: its `!` is
/// `Structure::NoticeDegraded`'s spelling in every tier and a slot holds each shape once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quest {
    /// A Waiting agent: a human is wanted (`!`).
    Waiting,
}

impl Quest {
    /// Every quest marker, for a test.
    pub const ALL: [Self; 1] = [Self::Waiting];

    /// This marker's key in `design/glyphs.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
        }
    }
}

/// One cell of the immersive health bar (ADR-0052, I24): the heart, a cell of the context window
/// left and a cell of it used. A slot of its own: its ascii `[`, `#` and `.` repeat characters
/// other slots use, which the per-slot uniqueness rule allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Vital {
    /// The heart that opens the bar (ascii `[`, which the bar closes with `]`).
    Heart,
    /// A filled cell: window left.
    Full,
    /// An empty cell: window used.
    Empty,
}

impl Vital {
    /// Every bar cell, for a test.
    pub const ALL: [Self; 3] = [Self::Heart, Self::Full, Self::Empty];

    /// This cell's key in `design/glyphs.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Heart => "heart",
            Self::Full => "full",
            Self::Empty => "empty",
        }
    }
}

/// A mark inside agentlemancer's own words rather than a glyph of its own column: ahead/behind and a
/// lines count's minus (`↑3 ↓1`, `+12 −4`) and the dash before a reason (`Unknown — why`). A slot
/// of its own, because their 7-bit spellings `^ v -` are already structural markers (`Structure`'s
/// `scrolled_above`, `fold_open`, `cell_empty`) and a slot holds each character once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mark {
    /// Commits only on the local branch (`↑3`).
    Ahead,
    /// Commits only on the remote-tracking ref (`↓1`).
    Behind,
    /// The removed half of a lines count (`−4`).
    Minus,
    /// The dash between a fact and its reason, spaces included (` — `).
    Dash,
}

impl Mark {
    /// Every mark, for a test and for `gentle doctor`.
    pub const ALL: [Self; 4] = [Self::Ahead, Self::Behind, Self::Minus, Self::Dash];

    /// This mark's key in `design/glyphs.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Ahead => "ahead",
            Self::Behind => "behind",
            Self::Minus => "minus",
            Self::Dash => "dash",
        }
    }

    /// How many cells this mark occupies: one, except the dash with its two spaces.
    #[must_use]
    pub const fn cells(self) -> usize {
        match self {
            Self::Dash => 3,
            Self::Ahead | Self::Behind | Self::Minus => 1,
        }
    }
}

/// A badge a Card or a Finder row can wear — a fact about *where* a Session is, *how many bodies*
/// it has, or *what happened to the conversation*, never a state (CONTEXT.md).
///
/// Closed and exhaustive: a new badge is a variant here, and every tier has to be given a glyph
/// for it before the crate compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Badge {
    /// The Session's folder is a worktree of its Crypt's repository.
    Worktree,
    /// Its pane is currently parked in the **Shadowrealm**.
    Shadowrealm,
    /// It is alive with no terminal of its own.
    Detached,
    /// More than one running process is running it. The one badge drawn in `role.alert`.
    Contested,
    /// Another Session was proven to continue it.
    Superseded,
    /// It is a lineage head with ancestors folded behind it.
    Lineage,
    /// Finder only: it has a Card in the sidebar.
    Raised,
    /// Finder only: the user buried it.
    Buried,
}

impl Badge {
    /// Every badge, for a test and for `gentle doctor`'s probe rows.
    pub const ALL: [Self; 8] = [
        Self::Worktree,
        Self::Shadowrealm,
        Self::Detached,
        Self::Contested,
        Self::Superseded,
        Self::Lineage,
        Self::Raised,
        Self::Buried,
    ];

    /// This badge's key in `design/glyphs.toml`, which is also the word it is spelled with on a
    /// Card — one string, so the file, the badge, and the glyph table cannot drift.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::Shadowrealm => "shadowrealm",
            Self::Detached => "detached",
            Self::Contested => "contested",
            Self::Superseded => "superseded",
            Self::Lineage => "lineage",
            Self::Raised => "raised",
            Self::Buried => "buried",
        }
    }
}

/// A structural marker: the chrome the sidebar draws around Cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Structure {
    /// The arrow of an open **Fold** — a project header's, a worktree row's, or an agent row's
    /// Lineage (`ADR-0037` "One fold": one arrow for every kind of fold).
    FoldOpen,
    /// The arrow of a closed fold — a different glyph, not a different colour.
    FoldClosed,
    /// The cell that closes a Crypt's tag.
    CryptTagEdge,
    /// The two cells that open a folded ancestor's row.
    LineageRow,
    /// The only inline separator anywhere.
    Separator,
    /// What a truncation ends with — always the *last* cell, so "there is more here" is never
    /// itself cut off.
    Truncate,
    /// The query line's "there is more above" marker.
    ScrolledAbove,
    /// The Finder's close affordance.
    FinderClose,
    /// The glyph opening a project's own-folder worktree row: its main checkout, or a plain
    /// folder's single row (`ADR-0031`).
    ChamberMain,
    /// The glyph opening a linked worktree's row (`ADR-0031`).
    ChamberLinked,
    /// The cell the divider between the sections and the projects repeats across the list
    /// (`ADR-0035`, R5).
    Divider,
    /// A worktree cell that has reached no stage (`ADR-0035`).
    CellEmpty,
    /// A worktree cell halfway: pushed, a draft, changes requested, queued.
    CellHalf,
    /// A worktree cell at its last stage: a ready pull request, approved, merged.
    CellFull,
    /// A worktree with uncommitted changes.
    Dirty,
    /// The footer notice badge for [`agentlemancer_core`]'s degraded severity — `!`, unchanged in
    /// every tier (QA round 2: this one was never the leak; it moves into the table anyway so
    /// the footer's two notice markers live in exactly one place between them, and so this glyph
    /// gets the same width/uniqueness/ascii-7-bit tests every other one does).
    NoticeDegraded,
    /// The footer notice badge for the failed severity — the one QA round 2 caught drawing
    /// `"\u{2717}"` straight past every tier, verified on screen under `tier = "ascii"`.
    NoticeFailed,
    /// The cell an **armed** agent row opens with (Arc 17 follow-up), so the arming is said in a
    /// shape as well as in `surface.armed` — never in colour alone.
    Armed,
    /// The cell an **armed worktree** row opens with (Arc 18, R9), drawn in `state.idle`:
    /// the worktree's arming said in a shape of its own, apart from an armed agent's.
    ArmedChamber,
    /// The cell 0 edge of a glowing (selected, focused, not armed) row in the immersive mode
    /// (ADR-0051): the selection said in a shape of its own, in `role.facet`.
    GlowEdge,
}

impl Structure {
    /// Every marker, for a test and for `gentle doctor`.
    pub const ALL: [Self; 20] = [
        Self::FoldOpen,
        Self::FoldClosed,
        Self::CryptTagEdge,
        Self::LineageRow,
        Self::Separator,
        Self::Truncate,
        Self::ScrolledAbove,
        Self::FinderClose,
        Self::ChamberMain,
        Self::ChamberLinked,
        Self::Divider,
        Self::CellEmpty,
        Self::CellHalf,
        Self::CellFull,
        Self::Dirty,
        Self::NoticeDegraded,
        Self::NoticeFailed,
        Self::Armed,
        Self::ArmedChamber,
        Self::GlowEdge,
    ];

    /// This marker's key in `design/glyphs.toml`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::FoldOpen => "fold_open",
            Self::FoldClosed => "fold_closed",
            Self::CryptTagEdge => "crypt_tag_edge",
            Self::LineageRow => "lineage_row",
            Self::Separator => "separator",
            Self::Truncate => "truncate",
            Self::ScrolledAbove => "scrolled_above",
            Self::FinderClose => "finder_close",
            Self::ChamberMain => "chamber_main",
            Self::ChamberLinked => "chamber_linked",
            Self::Divider => "divider",
            Self::CellEmpty => "cell_empty",
            Self::CellHalf => "cell_half",
            Self::CellFull => "cell_full",
            Self::Dirty => "dirty",
            Self::NoticeDegraded => "notice_degraded",
            Self::NoticeFailed => "notice_failed",
            Self::Armed => "armed",
            Self::ArmedChamber => "armed_chamber",
            Self::GlowEdge => "glow_edge",
        }
    }

    /// This marker as the **default tier** draws it — for a caller that needs the shape but has
    /// no [`Glyphs`] in hand: the test that pins `design/density.toml`'s column numbers against
    /// the layout `render.rs` actually draws, and `render.rs`'s own `truncate`/`more_indicator`
    /// (`ADR-0014`'s theming sweep — their callers are too numerous and too often glyph-free to
    /// thread a live tier through without a signature change the wave's tests do not license).
    #[must_use]
    pub const fn tier_default(self) -> &'static str {
        GlyphTier::Unicode.structure(self)
    }

    /// How many cells this marker occupies. One, except the two that are deliberately wider.
    #[must_use]
    pub const fn cells(self) -> usize {
        match self {
            Self::LineageRow => 2,
            Self::Separator => 3,
            Self::FoldOpen
            | Self::FoldClosed
            | Self::CryptTagEdge
            | Self::Truncate
            | Self::ScrolledAbove
            | Self::FinderClose
            | Self::ChamberMain
            | Self::ChamberLinked
            | Self::Divider
            | Self::CellEmpty
            | Self::CellHalf
            | Self::CellFull
            | Self::Dirty
            | Self::NoticeDegraded
            | Self::NoticeFailed
            | Self::Armed
            | Self::ArmedChamber
            | Self::GlowEdge => 1,
        }
    }
}

/// The glyphs in force: a tier, plus whether each state gets its own shape.
///
/// `per_state` is `true` by default and that is the decision, not an oversight (`ADR-0014`). The
/// *word* on a Card's second line is what guarantees a state is readable; the glyph is redundancy
/// on top of it — but with one shape for every state, that redundancy was zero, and the measured
/// collapse of `state.waiting` against `state.unknown` (1.00–1.05:1 in luminance) meant a
/// monochrome terminal, a `NO_COLOR` session, or a colour-blind reader had the word and nothing
/// else. `false` restores the single `●`, unchanged, for a user who prefers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Glyphs {
    /// Which tier is drawn.
    tier: GlyphTier,
    /// Whether each state gets its own shape.
    per_state: PerState,
}

/// Whether each Card state draws its own shape, or every state shares `Idle`'s.
///
/// An enum rather than a `bool` so the shipped default is a named variant and every match on it
/// has to say which behaviour it means (PRINCIPLES.md: enums for every closed set).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub enum PerState {
    /// Every state its own shape — the shipped default.
    #[default]
    Distinct,
    /// One shape for every state, coloured by state: `theme.rs`'s rule before `ADR-0014`.
    OneShape,
}

impl Glyphs {
    /// The glyphs a tier and a per-state choice produce.
    #[must_use]
    pub const fn new(tier: GlyphTier, per_state: PerState) -> Self {
        Self { tier, per_state }
    }

    /// Which tier these are drawn from.
    #[must_use]
    pub const fn tier(self) -> GlyphTier {
        self.tier
    }

    /// Whether each state draws its own shape.
    #[must_use]
    pub const fn per_state(self) -> PerState {
        self.per_state
    }

    /// The glyph a Card state draws — the one call every dot on screen goes through.
    ///
    /// Under [`PerState::OneShape`] every state answers `Idle`'s glyph, which is exactly the
    /// single `●` the sidebar drew before this wave.
    #[must_use]
    pub const fn state(self, state: CardState) -> &'static str {
        match self.per_state {
            PerState::Distinct => self.tier.state(state),
            PerState::OneShape => self.tier.state(CardState::Idle),
        }
    }

    /// Whether a Busy glyph turns at all: the tier has more than one Busy frame and each state
    /// has its own shape — under [`PerState::OneShape`] Busy is Idle's still `●`.
    #[must_use]
    pub const fn spins(self) -> bool {
        matches!(self.per_state, PerState::Distinct) && self.tier.busy_frames().len() > 1
    }

    /// The glyph a list row's state draws at Busy `step` ([`UiState::busy_step`]): a Busy Card's
    /// frame of [`GlyphTier::busy_frames`] while it [`spins`](Self::spins) and a step is given,
    /// else [`Self::state`] — every other state, and every still list, unchanged.
    ///
    /// [`UiState::busy_step`]: crate::state::UiState::busy_step
    #[must_use]
    pub fn state_at(self, state: CardState, step: Option<u64>) -> &'static str {
        let frames = self.tier.busy_frames();
        if matches!(state, CardState::Busy)
            && self.spins()
            && let Some(step) = step
            && let Ok(count) = u64::try_from(frames.len())
            && let Ok(at) = usize::try_from(step % count)
            && let Some(frame) = frames.get(at)
        {
            return frame;
        }
        self.state(state)
    }

    /// The glyph a badge draws when the pane is too narrow for its word.
    #[must_use]
    pub const fn badge(self, badge: Badge) -> &'static str {
        self.tier.badge(badge)
    }

    /// A structural marker in this tier.
    #[must_use]
    pub const fn structure(self, part: Structure) -> &'static str {
        self.tier.structure(part)
    }

    /// A mark inside agentlemancer's own words in this tier (`↑`, `↓`, `−`, ` — `).
    #[must_use]
    pub const fn mark(self, mark: Mark) -> &'static str {
        self.tier.mark(mark)
    }

    /// The immersive quest marker in this tier (`!`, a Waiting agent's glyph).
    #[must_use]
    pub const fn quest(self, quest: Quest) -> &'static str {
        self.tier.quest(quest)
    }

    /// One cell of the immersive health bar in this tier.
    #[must_use]
    pub const fn vital(self, vital: Vital) -> &'static str {
        self.tier.vital(vital)
    }

    /// One glyph of the immersive motion in this tier.
    #[must_use]
    pub const fn motion(self, motion: Motion) -> &'static str {
        self.tier.motion(motion)
    }

    /// The inline separator agentlemancer's own words are joined with (` · `, ascii ` - `):
    /// [`Structure::Separator`] in this tier.
    #[must_use]
    pub const fn separator(self) -> &'static str {
        self.tier.structure(Structure::Separator)
    }

    /// The dash between a fact and its reason (` — `, ascii ` - `): [`Mark::Dash`] in this tier.
    #[must_use]
    pub const fn dash(self) -> &'static str {
        self.tier.mark(Mark::Dash)
    }

    /// The Glyph slot of a Spell (ADR-0058): **exactly two cells** of text. A one-cell glyph is
    /// followed by a written space, a two-cell glyph is itself; the fallback ✧ is a one-cell glyph;
    /// the ASCII tier draws the key's digit (`*` with none) and a space; `None` — an executable
    /// Spell, which has neither key nor glyph — is two spaces. No width helper ever measures a glyph.
    #[must_use]
    pub fn spell_slot(self, mark: Option<&SpellMark>) -> String {
        let Some(mark) = mark else {
            return "  ".to_owned();
        };
        match self.tier {
            GlyphTier::Ascii => match mark.key {
                Some(key) => format!("{} ", key.digit()),
                None => "* ".to_owned(),
            },
            GlyphTier::Unicode | GlyphTier::NerdFont => match &mark.glyph {
                GlyphSlot::Own(glyph) => match glyph.cells() {
                    GlyphCells::Two => glyph.as_str().to_owned(),
                    GlyphCells::One => format!("{} ", glyph.as_str()),
                },
                GlyphSlot::Fallback(_) => format!("{FALLBACK_GLYPH} "),
            },
        }
    }

    /// A whole sentence of agentlemancer's own words as the tier draws it: the identity in the
    /// `Unicode` and `NerdFont` tiers; in the ASCII tier `·` and `—` become `-` and `…` becomes `...`
    /// (ADR-0058). Authored text inside the sentence is substituted too: the tier promises
    /// 7-bit words, not 7-bit authors.
    #[must_use]
    pub fn tier_prose(self, text: &str) -> Cow<'_, str> {
        match self.tier {
            GlyphTier::Unicode | GlyphTier::NerdFont => Cow::Borrowed(text),
            GlyphTier::Ascii => {
                if !text.contains(['\u{b7}', '\u{2014}', '\u{2026}']) {
                    return Cow::Borrowed(text);
                }
                Cow::Owned(
                    text.replace(['\u{b7}', '\u{2014}'], "-")
                        .replace('\u{2026}', "..."),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Badge, GlyphTier, Glyphs, Mark, Motion, PerState, Quest, Structure, Vital};
    use agentlemancer_core::domain::CardState;
    use ratatui::text::Span;

    /// Every Card state, so a new one breaks the width and distinctness tests below rather than
    /// slipping through with whatever glyph it was given.
    const STATES: [CardState; 6] = [
        CardState::Dead,
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
        CardState::Done,
    ];

    fn every_glyph(tier: GlyphTier) -> Vec<(String, &'static str)> {
        let mut all: Vec<(String, &'static str)> = STATES
            .into_iter()
            .map(|state| (format!("state.{state:?}"), tier.state(state)))
            .collect();
        all.extend(
            Badge::ALL
                .into_iter()
                .map(|badge| (format!("badge.{}", badge.key()), tier.badge(badge))),
        );
        all.extend(
            Structure::ALL
                .into_iter()
                .map(|part| (format!("structure.{}", part.key()), tier.structure(part))),
        );
        all.extend(
            Mark::ALL
                .into_iter()
                .map(|mark| (format!("mark.{}", mark.key()), tier.mark(mark))),
        );
        all.extend(
            Quest::ALL
                .into_iter()
                .map(|quest| (format!("quest.{}", quest.key()), tier.quest(quest))),
        );
        all.extend(
            Vital::ALL
                .into_iter()
                .map(|vital| (format!("vitals.{}", vital.key()), tier.vital(vital))),
        );
        all.extend(
            Motion::ALL
                .into_iter()
                .map(|motion| (format!("motion.{}", motion.key()), tier.motion(motion))),
        );
        all.extend(
            tier.busy_frames()
                .iter()
                .enumerate()
                .map(|(at, frame)| (format!("busy_frames.{at}"), *frame)),
        );
        all
    }

    #[test]
    fn a_turning_busy_glyph_is_never_another_states_shape_and_starts_where_it_rests() {
        // The turning frames sit in the state column, so a frame drawing another state's shape
        // would say that state for 200 ms; two equal frames would stall the turn.
        for tier in GlyphTier::ALL {
            let frames = tier.busy_frames();
            for (at, frame) in frames.iter().enumerate() {
                assert!(
                    !frames[at + 1..].contains(frame),
                    "{}: {frame:?}",
                    tier.key()
                );
                for state in STATES.into_iter().filter(|s| *s != CardState::Busy) {
                    assert_ne!(*frame, tier.state(state), "{}: {state:?}", tier.key());
                }
            }
        }
        assert_eq!(GlyphTier::Unicode.busy_frames()[0], "◐");
        assert_eq!(GlyphTier::Ascii.busy_frames(), ["*"]);
    }

    #[test]
    fn only_a_busy_glyph_turns_and_only_with_distinct_shapes_and_a_step() {
        let distinct = Glyphs::new(GlyphTier::Unicode, PerState::Distinct);
        let turned: Vec<&str> = (0..5)
            .map(|step| distinct.state_at(CardState::Busy, Some(step)))
            .collect();
        assert_eq!(turned, ["◐", "◓", "◑", "◒", "◐"]);
        assert_eq!(distinct.state_at(CardState::Busy, None), "◐");
        for state in STATES.into_iter().filter(|s| *s != CardState::Busy) {
            assert_eq!(distinct.state_at(state, Some(1)), distinct.state(state));
        }
        let one = Glyphs::new(GlyphTier::Unicode, PerState::OneShape);
        assert!(!one.spins());
        assert_eq!(one.state_at(CardState::Busy, Some(1)), "●");
        let ascii = Glyphs::new(GlyphTier::Ascii, PerState::Distinct);
        assert!(!ascii.spins());
        assert_eq!(ascii.state_at(CardState::Busy, Some(1)), "*");
        assert!(Glyphs::new(GlyphTier::NerdFont, PerState::Distinct).spins());
    }

    #[test]
    fn every_glyph_is_the_width_the_fixed_column_was_laid_out_for() {
        // A double-width glyph shifts every column right of it in a fixed-width pane, so this is
        // the test that keeps the sidebar's arithmetic true. (Ambiguous-width characters resolve
        // to 1 here, which is what ratatui's own layout assumes — and the module doc records the
        // terminal setting that would disagree.)
        for tier in GlyphTier::ALL {
            for (name, glyph) in every_glyph(tier) {
                let expected = Structure::ALL
                    .into_iter()
                    .find(|part| name == format!("structure.{}", part.key()))
                    .map(Structure::cells)
                    .or_else(|| {
                        Mark::ALL
                            .into_iter()
                            .find(|mark| name == format!("mark.{}", mark.key()))
                            .map(Mark::cells)
                    })
                    .unwrap_or(1);
                assert_eq!(
                    Span::raw(glyph).width(),
                    expected,
                    "{}: {name} = {glyph:?}",
                    tier.key()
                );
            }
        }
    }

    #[test]
    fn no_glyph_carries_an_emoji_presentation() {
        // An emoji cell is two columns wide whatever `unicode-width` says about the base
        // character, so a variation selector would silently break the layout above.
        for tier in GlyphTier::ALL {
            for (name, glyph) in every_glyph(tier) {
                assert!(
                    !glyph.contains('\u{fe0f}') && !glyph.contains('\u{fe0e}'),
                    "{}: {name} carries a variation selector",
                    tier.key()
                );
            }
        }
    }

    #[test]
    fn the_private_use_area_belongs_to_the_nerdfont_tier_alone() {
        // The handover put the powerline separator U+E0B0 in an untiered structural table while
        // claiming no tier but nerdfont used the Private Use Area. It did.
        for tier in [GlyphTier::Unicode, GlyphTier::Ascii] {
            for (name, glyph) in every_glyph(tier) {
                assert!(
                    !glyph
                        .chars()
                        .any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)),
                    "{}: {name} = {glyph:?} needs a patched font",
                    tier.key()
                );
            }
        }
        assert_eq!(
            GlyphTier::NerdFont.structure(Structure::CryptTagEdge),
            "\u{e0b0}"
        );
        assert_eq!(GlyphTier::Unicode.structure(Structure::CryptTagEdge), "❯");
    }

    #[test]
    fn the_ascii_tier_is_seven_bit_throughout() {
        // So a piped capture stays diff-able, and so the escape hatch really is one.
        for (name, glyph) in every_glyph(GlyphTier::Ascii) {
            assert!(glyph.is_ascii(), "ascii: {name} = {glyph:?} is not 7-bit");
        }
    }

    #[test]
    fn no_two_glyphs_that_share_a_slot_are_the_same_character() {
        // Within one tier the six state glyphs occupy one column and the eight badge glyphs
        // another, so a repeat *inside* either group is a distinction silently deleted. Repeats
        // *across* groups are unavoidable in 7-bit and are recorded in design/glyphs.toml.
        for tier in GlyphTier::ALL {
            let states: Vec<&str> = STATES.into_iter().map(|s| tier.state(s)).collect();
            for (at, one) in states.iter().enumerate() {
                assert!(
                    !states[at + 1..].contains(one),
                    "{}: two states draw {one:?}",
                    tier.key()
                );
            }
            let badges: Vec<&str> = Badge::ALL.into_iter().map(|b| tier.badge(b)).collect();
            for (at, one) in badges.iter().enumerate() {
                assert!(
                    !badges[at + 1..].contains(one),
                    "{}: two badges draw {one:?}",
                    tier.key()
                );
            }
            let parts: Vec<&str> = Structure::ALL
                .into_iter()
                .map(|p| tier.structure(p))
                .collect();
            for (at, one) in parts.iter().enumerate() {
                assert!(
                    !parts[at + 1..].contains(one),
                    "{}: two structural markers draw {one:?}",
                    tier.key()
                );
            }
            let vitals: Vec<&str> = Vital::ALL.into_iter().map(|v| tier.vital(v)).collect();
            for (at, one) in vitals.iter().enumerate() {
                assert!(
                    !vitals[at + 1..].contains(one),
                    "{}: two bar cells draw {one:?}",
                    tier.key()
                );
            }
            let motions: Vec<&str> = Motion::ALL.into_iter().map(|m| tier.motion(m)).collect();
            for (at, one) in motions.iter().enumerate() {
                assert!(
                    !motions[at + 1..].contains(one),
                    "{}: two motion glyphs draw {one:?}",
                    tier.key()
                );
            }
            let marks: Vec<&str> = Mark::ALL.into_iter().map(|m| tier.mark(m)).collect();
            for (at, one) in marks.iter().enumerate() {
                assert!(
                    !marks[at + 1..].contains(one),
                    "{}: two marks draw {one:?}",
                    tier.key()
                );
            }
        }
    }

    #[test]
    fn the_cells_and_the_dirty_mark_are_four_distinct_glyphs_and_dirty_is_no_other_glyph() {
        // Fill alone carries a cell's stage (Q4): the three fills must differ in every
        // tier, and `✎`/`%` must be no state, badge, other structure or cell glyph of its tier,
        // so a worktree row's `%` can never read as anything else in the list.
        for tier in GlyphTier::ALL {
            let cells = [
                tier.structure(Structure::CellEmpty),
                tier.structure(Structure::CellHalf),
                tier.structure(Structure::CellFull),
                tier.structure(Structure::Dirty),
            ];
            for (at, one) in cells.iter().enumerate() {
                assert!(
                    !cells[at + 1..].contains(one),
                    "{}: two of the cells and dirty draw {one:?}",
                    tier.key()
                );
            }
            let dirty = tier.structure(Structure::Dirty);
            for (name, glyph) in every_glyph(tier) {
                if name != "structure.dirty" {
                    assert_ne!(
                        glyph,
                        dirty,
                        "{}: {name} draws dirty's {dirty:?}",
                        tier.key()
                    );
                }
            }
        }
        assert_eq!(
            [
                GlyphTier::Ascii.structure(Structure::CellEmpty),
                GlyphTier::Ascii.structure(Structure::CellHalf),
                GlyphTier::Ascii.structure(Structure::CellFull),
                GlyphTier::Ascii.structure(Structure::Dirty),
            ],
            ["-", "=", "#", "%"]
        );
    }

    #[test]
    fn per_state_distinct_gives_six_shapes_and_one_shape_gives_the_dot_back() {
        let distinct = Glyphs::new(GlyphTier::Unicode, PerState::Distinct);
        let drawn: Vec<&str> = STATES.into_iter().map(|s| distinct.state(s)).collect();
        assert_eq!(drawn, vec!["○", "◐", "◆", "●", "◌", "✓"]);

        let one = Glyphs::new(GlyphTier::Unicode, PerState::OneShape);
        for state in STATES {
            assert_eq!(
                one.state(state),
                "●",
                "one-shape mode draws the pre-ADR-0014 dot"
            );
        }
        // The shipped default is the distinct set — the decision this wave took.
        assert_eq!(Glyphs::default().per_state(), PerState::Distinct);
        assert_eq!(Glyphs::default().tier(), GlyphTier::Unicode);
    }

    #[test]
    fn every_tier_round_trips_through_its_config_word() {
        for tier in GlyphTier::ALL {
            assert_eq!(GlyphTier::from_key(tier.key()), Some(tier));
            assert!(GlyphTier::accepted().contains(&tier.key()));
        }
        assert_eq!(GlyphTier::accepted().len(), GlyphTier::ALL.len());
        assert_eq!(GlyphTier::from_key("Unicode"), None);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one walk over every slot of the shipped file"
    )]
    fn the_shipped_glyph_file_and_this_table_are_the_same_table() {
        // `design/glyphs.toml` is the document a change is argued in; this module is what the
        // sidebar draws. The file is parsed here so the two cannot drift — a glyph edited in one
        // and not the other fails this test, naming the cell.
        let source = include_str!("../../design/glyphs.toml");
        let root: toml::Table = match toml::from_str(source) {
            Ok(root) => root,
            Err(error) => panic!("design/glyphs.toml must parse, got {error}"),
        };
        let Some(glyphs) = root.get("glyphs").and_then(toml::Value::as_table) else {
            panic!("design/glyphs.toml must hold a [glyphs] table");
        };

        let cell = |section: &str, key: &str, tier: GlyphTier| -> String {
            glyphs
                .get(section)
                .and_then(toml::Value::as_table)
                .and_then(|table| table.get(key))
                .and_then(toml::Value::as_table)
                .and_then(|entry| entry.get(tier.key()))
                .and_then(toml::Value::as_str)
                .unwrap_or_else(|| panic!("glyphs.{section}.{key}.{}", tier.key()))
                .to_owned()
        };

        for tier in GlyphTier::ALL {
            for state in STATES {
                let key = format!("{state:?}").to_lowercase();
                assert_eq!(cell("state", &key, tier), tier.state(state), "state.{key}");
            }
            for badge in Badge::ALL {
                assert_eq!(
                    cell("badge", badge.key(), tier),
                    tier.badge(badge),
                    "badge.{}",
                    badge.key()
                );
            }
            for part in Structure::ALL {
                assert_eq!(
                    cell("structure", part.key(), tier),
                    tier.structure(part),
                    "structure.{}",
                    part.key()
                );
            }
            for mark in Mark::ALL {
                assert_eq!(
                    cell("mark", mark.key(), tier),
                    tier.mark(mark),
                    "mark.{}",
                    mark.key()
                );
            }
            for quest in Quest::ALL {
                assert_eq!(
                    glyphs
                        .get("quest")
                        .and_then(toml::Value::as_table)
                        .and_then(|table| table.get(quest.key()))
                        .and_then(toml::Value::as_table)
                        .and_then(|entry| entry.get(tier.key()))
                        .and_then(toml::Value::as_str),
                    Some(tier.quest(quest)),
                    "quest.{}",
                    quest.key()
                );
            }
            for vital in Vital::ALL {
                assert_eq!(
                    glyphs
                        .get("vitals")
                        .and_then(toml::Value::as_table)
                        .and_then(|table| table.get(vital.key()))
                        .and_then(toml::Value::as_table)
                        .and_then(|entry| entry.get(tier.key()))
                        .and_then(toml::Value::as_str),
                    Some(tier.vital(vital)),
                    "vitals.{}",
                    vital.key()
                );
            }
            for motion in Motion::ALL {
                assert_eq!(
                    glyphs
                        .get("motion")
                        .and_then(toml::Value::as_table)
                        .and_then(|table| table.get(motion.key()))
                        .and_then(toml::Value::as_table)
                        .and_then(|entry| entry.get(tier.key()))
                        .and_then(toml::Value::as_str),
                    Some(tier.motion(motion)),
                    "motion.{}",
                    motion.key()
                );
            }
            let frames: Vec<&str> = glyphs
                .get("busy_frames")
                .and_then(toml::Value::as_table)
                .and_then(|table| table.get(tier.key()))
                .and_then(toml::Value::as_array)
                .unwrap_or_else(|| panic!("glyphs.busy_frames.{}", tier.key()))
                .iter()
                .filter_map(toml::Value::as_str)
                .collect();
            assert_eq!(frames, tier.busy_frames(), "busy_frames.{}", tier.key());
        }

        // The two settings the file also carries.
        assert_eq!(
            glyphs.get("tier").and_then(toml::Value::as_str),
            Some(GlyphTier::default().key())
        );
        assert_eq!(
            glyphs.get("per_state").and_then(toml::Value::as_bool),
            Some(Glyphs::default().per_state() == PerState::Distinct)
        );
    }

    #[test]
    fn every_badge_variant_is_in_all() {
        // Exhaustive, no `_` arm: a `Badge` added anywhere fails to compile here until it is
        // named in this match, even though `GlyphTier::badge`'s own `(tier, badge)` match already
        // forces the three glyphs to be decided. That match says nothing about whether the new
        // variant was also added to `Badge::ALL` — this is the test that would catch it missing
        // (the review's H4).
        for value in [
            Badge::Worktree,
            Badge::Shadowrealm,
            Badge::Detached,
            Badge::Contested,
            Badge::Superseded,
            Badge::Lineage,
            Badge::Raised,
            Badge::Buried,
        ] {
            match value {
                Badge::Worktree
                | Badge::Shadowrealm
                | Badge::Detached
                | Badge::Contested
                | Badge::Superseded
                | Badge::Lineage
                | Badge::Raised
                | Badge::Buried => {}
            }
            assert!(
                Badge::ALL.contains(&value),
                "{value:?} is missing from Badge::ALL"
            );
        }
    }

    #[test]
    fn every_structure_variant_is_in_all() {
        // Same discipline as `every_badge_variant_is_in_all`, for `Structure`.
        for value in [
            Structure::FoldOpen,
            Structure::FoldClosed,
            Structure::CryptTagEdge,
            Structure::LineageRow,
            Structure::Separator,
            Structure::Truncate,
            Structure::ScrolledAbove,
            Structure::FinderClose,
            Structure::ChamberMain,
            Structure::ChamberLinked,
            Structure::Divider,
            Structure::CellEmpty,
            Structure::CellHalf,
            Structure::CellFull,
            Structure::Dirty,
            Structure::NoticeDegraded,
            Structure::NoticeFailed,
            Structure::Armed,
            Structure::ArmedChamber,
            Structure::GlowEdge,
        ] {
            match value {
                Structure::FoldOpen
                | Structure::FoldClosed
                | Structure::CryptTagEdge
                | Structure::LineageRow
                | Structure::Separator
                | Structure::Truncate
                | Structure::ScrolledAbove
                | Structure::FinderClose
                | Structure::ChamberMain
                | Structure::ChamberLinked
                | Structure::Divider
                | Structure::CellEmpty
                | Structure::CellHalf
                | Structure::CellFull
                | Structure::Dirty
                | Structure::NoticeDegraded
                | Structure::NoticeFailed
                | Structure::Armed
                | Structure::ArmedChamber
                | Structure::GlowEdge => {}
            }
            assert!(
                Structure::ALL.contains(&value),
                "{value:?} is missing from Structure::ALL"
            );
        }
    }

    #[test]
    fn every_mark_variant_is_in_all() {
        // Same discipline as `every_structure_variant_is_in_all`, for `Mark`.
        for value in [Mark::Ahead, Mark::Behind, Mark::Minus, Mark::Dash] {
            match value {
                Mark::Ahead | Mark::Behind | Mark::Minus | Mark::Dash => {}
            }
            assert!(
                Mark::ALL.contains(&value),
                "{value:?} is missing from Mark::ALL"
            );
        }
    }

    #[test]
    fn every_glyph_tier_variant_is_in_all() {
        // Same discipline again, for `GlyphTier`. `every_tier_round_trips_through_its_config_word`
        // above only loops over `GlyphTier::ALL` itself, so it cannot see a tier `ALL` omits.
        for value in [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii] {
            match value {
                GlyphTier::Unicode | GlyphTier::NerdFont | GlyphTier::Ascii => {}
            }
            assert!(
                GlyphTier::ALL.contains(&value),
                "{value:?} is missing from GlyphTier::ALL"
            );
        }
    }
}

#[cfg(test)]
mod slot_tests {
    use super::{GlyphTier, Glyphs, PerState};
    use agentlemancer_core::spell::catalog::{
        FallbackWhy, GlyphCells, GlyphSlot, SpellGlyph, SpellKey, SpellMark,
    };
    use ratatui::text::Span;

    fn glyphs(tier: GlyphTier) -> Glyphs {
        Glyphs::new(tier, PerState::Distinct)
    }

    fn mark(text: &str, cells: GlyphCells, key: Option<i64>) -> SpellMark {
        SpellMark {
            key: key.and_then(SpellKey::new),
            glyph: GlyphSlot::Own(SpellGlyph::judged(text.to_owned(), cells)),
        }
    }

    #[test]
    fn the_slot_is_exactly_two_cells_with_the_second_written() {
        let fire = mark("🔥", GlyphCells::Two, Some(1));
        let helm = mark("⎈", GlyphCells::One, None);
        let fallback = SpellMark {
            key: None,
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
        };
        for tier in [GlyphTier::Unicode, GlyphTier::NerdFont] {
            for (mark, slot) in [
                (Some(&fire), "🔥"),
                (Some(&helm), "⎈ "),
                (Some(&fallback), "✧ "),
                (None, "  "),
            ] {
                let drawn = glyphs(tier).spell_slot(mark);
                assert_eq!(drawn, slot, "{tier:?}");
                assert_eq!(Span::raw(drawn.as_str()).width(), 2, "{tier:?}: {slot:?}");
            }
        }
    }

    #[test]
    fn the_ascii_slot_is_the_digit_or_a_star_and_seven_bit() {
        let ascii = glyphs(GlyphTier::Ascii);
        let keyed = mark("🔥", GlyphCells::Two, Some(4));
        let unkeyed = mark("🔥", GlyphCells::Two, None);
        assert_eq!(ascii.spell_slot(Some(&keyed)), "4 ");
        assert_eq!(ascii.spell_slot(Some(&unkeyed)), "* ");
        assert_eq!(ascii.spell_slot(None), "  ");
    }

    #[test]
    fn only_the_ascii_tier_rewrites_prose_and_it_keeps_every_cell() {
        let text = "Spell 'Build' · step 2/3 — S shows what was left…";
        assert_eq!(glyphs(GlyphTier::Unicode).tier_prose(text), text);
        assert_eq!(glyphs(GlyphTier::NerdFont).tier_prose(text), text);
        let ascii = glyphs(GlyphTier::Ascii).tier_prose(text);
        assert_eq!(ascii, "Spell 'Build' - step 2/3 - S shows what was left...");
        assert!(ascii.is_ascii());
    }
}
