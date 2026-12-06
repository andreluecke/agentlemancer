//! **Roles**: the names render code is allowed to say, and the table a theme fills in.
//!
//! The one rule the whole design system rests on (`design/README.md`): render code names a
//! **role** — "the colour a state label is drawn in" — and never a colour. A **theme** is a table
//! of values for exactly this set of role names. A theme may retune a role; it may not add one,
//! drop one, or give two of them the same value.
//!
//! That is why [`RoleName`] is a closed enum rather than a string key: a role a theme does not
//! set, or sets twice, is a load error naming the key ([`crate::theme::load`]), and a role render
//! code asks for always exists. The dotted spellings ([`RoleName::key`]) are the theme files' own
//! keys, and they are written here once so the file and the enum cannot drift.
//!
//! # Colours are [`Rgb`], not [`Color`]
//!
//! A theme stores channels, not ratatui's [`Color`], for one reason: the contrast gate has to be
//! **total**. `Color` can be `Reset`, an ANSI index, or a named colour, none of which has a
//! luminance this crate could compute — so a table of `Color` would force the gate to either
//! panic or silently skip a row. Parsing hex into [`Rgb`] at the boundary makes the gate a plain
//! function over numbers (Parse, Don't Validate), and [`Theme::color`] converts on the way out.

use std::fmt;

use agentlemancer_core::domain::CardState;
use ratatui::style::Color;

/// One sRGB colour, as three channels — what a theme actually stores.
///
/// Exists so [`contrast`] cannot be handed a colour with no luminance (see the module doc).
/// Convert to ratatui's own type with [`Rgb::color`] at the point of drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rgb {
    /// Red channel.
    pub red: u8,
    /// Green channel.
    pub green: u8,
    /// Blue channel.
    pub blue: u8,
}

impl Rgb {
    /// A colour from its three channels.
    #[must_use]
    pub const fn new(red: u8, green: u8, blue: u8) -> Self {
        Self { red, green, blue }
    }

    /// Parses `#RRGGBB`, case-insensitively. `None` for anything else — a shorthand `#RGB`, a
    /// named colour, a missing `#`, or trailing text — because a theme file that meant a colour
    /// and wrote something else must be refused by name rather than coerced into black.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.strip_prefix('#')?;
        if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |from: usize| u8::from_str_radix(digits.get(from..from + 2)?, 16).ok();
        Some(Self::new(channel(0)?, channel(2)?, channel(4)?))
    }

    /// This colour as ratatui draws it. Always truecolour: `WezTerm` renders 24-bit colour
    /// natively, and ratatui's crossterm backend never downsamples an `Rgb`.
    #[must_use]
    pub const fn color(self) -> Color {
        Color::Rgb(self.red, self.green, self.blue)
    }

    /// The `#RRGGBB` spelling, upper case — for an error message that has to name a value the
    /// user can find in the file.
    #[must_use]
    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.red, self.green, self.blue)
    }

    /// This colour moved `factor` of the way toward `other`, each channel rounded
    /// (`round(a + (b - a) * t)`); `factor` is clamped to `0.0..=1.0`. How the immersive bars and
    /// the glow are made out of existing roles (ADR-0051): no new role.
    #[must_use]
    pub fn blend(self, other: Self, factor: f64) -> Self {
        let factor = factor.clamp(0.0, 1.0);
        let channel = |from: u8, to: u8| -> u8 {
            let from = f64::from(from);
            let mixed = (f64::from(to) - from).mul_add(factor, from).round();
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "`mixed` lies between two `u8`s, so the cast cannot truncate or change sign"
            )]
            let byte = mixed.clamp(0.0, 255.0) as u8;
            byte
        };
        Self::new(
            channel(self.red, other.red),
            channel(self.green, other.green),
            channel(self.blue, other.blue),
        )
    }

    /// WCAG 2.1 relative luminance.
    #[must_use]
    pub fn luminance(self) -> f64 {
        /// One channel, linearized — the inner step of WCAG 2.1's relative luminance.
        fn linearize(channel: u8) -> f64 {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linearize(self.red)
            + 0.7152 * linearize(self.green)
            + 0.0722 * linearize(self.blue)
    }

    /// This colour in CIE L\*a\*b\* (D65 white): what [`delta_e`] measures distance in.
    fn lab(self) -> (f64, f64, f64) {
        /// One channel, linearized — the same sRGB step [`Rgb::luminance`] takes.
        fn linearize(channel: u8) -> f64 {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        }
        /// CIE's companding of one normalized tristimulus value.
        fn compand(value: f64) -> f64 {
            const EPSILON: f64 = 216.0 / 24_389.0;
            const KAPPA: f64 = 24_389.0 / 27.0;
            if value > EPSILON {
                value.cbrt()
            } else {
                KAPPA.mul_add(value, 16.0) / 116.0
            }
        }
        let (red, green, blue) = (
            linearize(self.red),
            linearize(self.green),
            linearize(self.blue),
        );
        let x = 0.1805_f64.mul_add(blue, 0.4124_f64.mul_add(red, 0.3576 * green));
        let y = 0.0722_f64.mul_add(blue, 0.2126_f64.mul_add(red, 0.7152 * green));
        let z = 0.9505_f64.mul_add(blue, 0.0193_f64.mul_add(red, 0.1192 * green));
        let (fx, fy, fz) = (compand(x / 0.950_47), compand(y), compand(z / 1.088_83));
        (
            116.0f64.mul_add(fy, -16.0),
            500.0 * (fx - fy),
            200.0 * (fy - fz),
        )
    }
}

/// WCAG 2.1 contrast ratio between two colours, lighter over darker. Always >= 1.0, and total —
/// there is no colour pair this cannot answer for.
#[must_use]
pub fn contrast(one: Rgb, other: Rgb) -> f64 {
    let (one, other) = (one.luminance(), other.luminance());
    let (lighter, darker) = if one >= other {
        (one, other)
    } else {
        (other, one)
    };
    (lighter + 0.05) / (darker + 0.05)
}

/// CIE76 colour difference (ΔE\*ab) between two colours: their straight-line distance in
/// L\*a\*b\*. Symmetric, zero only for the same colour — the measure `design/README.md`'s
/// "ΔE from selection / `selection_idle`" column is written in.
#[must_use]
pub fn delta_e(one: Rgb, other: Rgb) -> f64 {
    let (one, other) = (one.lab(), other.lab());
    (one.0 - other.0)
        .hypot(one.1 - other.1)
        .hypot(one.2 - other.2)
}

/// How many entries [`Theme::tag`] holds. Eight, because a colour a user cannot tell from its
/// neighbour teaches nothing, and eight is about as many as stay distinguishable side by side.
pub const TAG_COUNT: usize = 8;

/// Which entry of the Crypt-tag palette — `0 .. TAG_COUNT`.
///
/// A newtype rather than a bare `usize` so an out-of-range index cannot be spelled: every value
/// of this type indexes a colour that exists, which is what lets [`Theme::tag`] be infallible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TagIndex(u8);

impl TagIndex {
    /// The entry at `index`, or `None` when there is none. The only way to build one.
    #[must_use]
    pub fn new(index: usize) -> Option<Self> {
        u8::try_from(index)
            .ok()
            .filter(|index| usize::from(*index) < TAG_COUNT)
            .map(Self)
    }

    /// This index as a slice position.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0 as usize
    }

    /// Every index, in order — for the gate, for the uniqueness check, and for a report.
    #[must_use]
    pub fn all() -> Vec<Self> {
        (0..TAG_COUNT).filter_map(Self::new).collect()
    }
}

/// Every colour a theme names, as the render code names it.
///
/// Closed and exhaustive on purpose: a new surface that needs a colour adds a variant here, which
/// breaks every theme's key check until all three themes set it — which is exactly the
/// "added to all three at once or not at all" rule, enforced by the compiler and the loader
/// rather than by a review.
///
/// The two **aliases** — `role.confirm` and `role.alert` — are deliberately *not* variants. They
/// name another role rather than carrying a value of their own (`Theme::confirm`), so giving
/// them a variant would make them look like values that could differ from what they alias, and
/// would fire the no-two-roles-share-a-value check on every theme by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoleName {
    /// The background the theme assumes — **never painted** (`design/README.md`).
    SurfaceBase,
    /// The selected Card's full-width tint, both content lines.
    SurfaceSelection,
    /// The same Card's tint while agentlemancer's own pane is unfocused.
    SurfaceSelectionIdle,
    /// The **armed** Card's full-width tint, every line of its row, focused or not — a warm hue
    /// visibly apart from both selection tints, so an armed row never reads as merely selected.
    /// It wins over the selection tint on a row that is both.
    SurfaceArmed,
    /// The **armed worktree** row's full-width tint (Arc 18, R10), focused or not — a hue of
    /// its own, held [`DISTINCT_FLOOR`] away from `surface.armed` and both selection tints, so an
    /// armed worktree is never mistaken for an armed agent or a selected row.
    SurfaceArmedChamber,
    /// Box drawing. Large mode only; the sidebar draws no frame.
    SurfaceRule,
    /// The selected Card's title.
    TextSelected,
    /// Body text on a surface agentlemancer itself paints — the overlays. An *unselected* Card title
    /// is deliberately not this: it renders in the terminal's own foreground (`theme`'s module
    /// doc), which is why it has no role.
    TextPrimary,
    /// The harness symbol, a state reason, counts.
    TextSecondary,
    /// Separators, badges, key hints, ages.
    TextDim,
    /// The colour drawn **on** a filled cell — a Crypt tag, the danger bar. Exempt from the
    /// foreground rows of the contrast gate, and held instead by the two rows that name it
    /// (`design/README.md`).
    TextInverse,
    /// `Idle`'s glyph and label.
    StateIdle,
    /// `Busy`'s glyph and label.
    StateBusy,
    /// `Waiting`'s glyph and label — the one state that summons a human.
    StateWaiting,
    /// `Dead`'s glyph and label.
    StateDead,
    /// `Unknown`'s glyph and label.
    StateUnknown,
    /// `Done`'s glyph and label (`ADR-0029`) — a colour of its own in every theme, held by the
    /// load-time contrast gate like every other state colour.
    StateDone,
    /// What the user is about to do, or what is already wrong. Never a state colour.
    RoleDanger,
    /// A Finder query hit.
    RoleMatch,
    /// A Finder facet key.
    RoleFacet,
    /// One entry of the Crypt tag palette.
    AccentTag(TagIndex),
}

impl RoleName {
    /// Every role that carries a value of its own, excluding the tag palette — in the theme
    /// file's own order.
    pub const SCALARS: [Self; 20] = [
        Self::SurfaceBase,
        Self::SurfaceSelection,
        Self::SurfaceSelectionIdle,
        Self::SurfaceArmed,
        Self::SurfaceArmedChamber,
        Self::SurfaceRule,
        Self::TextSelected,
        Self::TextPrimary,
        Self::TextSecondary,
        Self::TextDim,
        Self::TextInverse,
        Self::StateIdle,
        Self::StateBusy,
        Self::StateWaiting,
        Self::StateDead,
        Self::StateUnknown,
        Self::StateDone,
        Self::RoleDanger,
        Self::RoleMatch,
        Self::RoleFacet,
    ];

    /// Every role a theme sets: [`Self::SCALARS`] followed by the eight tag entries.
    #[must_use]
    pub fn all() -> Vec<Self> {
        Self::SCALARS
            .into_iter()
            .chain(TagIndex::all().into_iter().map(Self::AccentTag))
            .collect()
    }

    /// This role's key in a theme file — `surface.base`, `accent.tag[6]`.
    ///
    /// The one spelling of it, so an error message, the file, and this enum cannot drift into
    /// three vocabularies.
    #[must_use]
    pub fn key(self) -> String {
        match self {
            Self::SurfaceBase => "surface.base".to_owned(),
            Self::SurfaceSelection => "surface.selection".to_owned(),
            Self::SurfaceSelectionIdle => "surface.selection_idle".to_owned(),
            Self::SurfaceArmed => "surface.armed".to_owned(),
            Self::SurfaceArmedChamber => "surface.armed_chamber".to_owned(),
            Self::SurfaceRule => "surface.rule".to_owned(),
            Self::TextSelected => "text.selected".to_owned(),
            Self::TextPrimary => "text.primary".to_owned(),
            Self::TextSecondary => "text.secondary".to_owned(),
            Self::TextDim => "text.dim".to_owned(),
            Self::TextInverse => "text.inverse".to_owned(),
            Self::StateIdle => "state.idle".to_owned(),
            Self::StateBusy => "state.busy".to_owned(),
            Self::StateWaiting => "state.waiting".to_owned(),
            Self::StateDead => "state.dead".to_owned(),
            Self::StateUnknown => "state.unknown".to_owned(),
            Self::StateDone => "state.done".to_owned(),
            Self::RoleDanger => "role.danger".to_owned(),
            Self::RoleMatch => "role.match".to_owned(),
            Self::RoleFacet => "role.facet".to_owned(),
            Self::AccentTag(index) => format!("accent.tag[{}]", index.get()),
        }
    }

    /// The role a key names, or `None` for a key no role has.
    ///
    /// Exact match, no trimming and no case folding: an alias target spelled `State.Idle` is a
    /// mistake worth naming, not a spelling to accept quietly (No Silent Failures).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::all().into_iter().find(|role| role.key() == key)
    }

    /// Whether this role is held to the foreground rows of the contrast gate.
    ///
    /// False for the six surfaces (they *are* grounds), for [`Self::TextInverse`] (it is drawn
    /// only on filled cells — `design/README.md`'s exemption), and for the tag palette (whose
    /// own row is against `text.inverse`).
    #[must_use]
    pub const fn is_foreground(self) -> bool {
        match self {
            Self::TextSelected
            | Self::TextPrimary
            | Self::TextSecondary
            | Self::TextDim
            | Self::StateIdle
            | Self::StateBusy
            | Self::StateWaiting
            | Self::StateDead
            | Self::StateUnknown
            | Self::StateDone
            | Self::RoleDanger
            | Self::RoleMatch
            | Self::RoleFacet => true,
            Self::SurfaceBase
            | Self::SurfaceSelection
            | Self::SurfaceSelectionIdle
            | Self::SurfaceArmed
            | Self::SurfaceArmedChamber
            | Self::SurfaceRule
            | Self::TextInverse
            | Self::AccentTag(_) => false,
        }
    }
}

impl fmt::Display for RoleName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.key())
    }
}

/// A theme's own id, as written in its `[theme] id` — `cold_crypt`, `votive`, `seance`.
///
/// A newtype because it is an identifier that appears in a config file, in an error message, and
/// in `gentle doctor`, and those three must be one string.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThemeId(String);

impl ThemeId {
    /// Wraps an id exactly as the file spells it.
    #[must_use]
    pub fn new(id: String) -> Self {
        Self(id)
    }

    /// The id as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ThemeId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The background a contrast row measures against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// One of the theme's own roles — a surface it paints, or `text.inverse` for the rows that
    /// measure what is drawn on a filled cell.
    Role(RoleName),
    /// [`ENVELOPE`]: the lightest terminal background these themes are promised on, which is not
    /// a colour any theme owns.
    Envelope,
}

impl fmt::Display for Ground {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Role(role) => write!(formatter, "{role}"),
            Self::Envelope => write!(formatter, "the envelope {}", ENVELOPE.hex()),
        }
    }
}

/// The lightest terminal background the shipped themes are guaranteed on: `#1D252A`, measured
/// from the author's own `WezTerm`.
///
/// It exists because `surface.base` is never painted (`design/README.md`). Contrast against a
/// *lighter* ground is worse, and every real terminal background is lighter than any of the three
/// bases — so a gate anchored to base alone would pass values a user cannot read. Stated as a
/// limit rather than implied: on a ground lighter than this, the guarantee is void.
pub const ENVELOPE: Rgb = Rgb::new(0x1D, 0x25, 0x2A);

/// WCAG AA for body text: the floor every foreground row is held to.
pub const AA_FLOOR: f64 = 4.5;

/// WCAG AAA: the floor every `accent.tag` entry is held to against `text.inverse`.
///
/// AAA rather than AA because a Crypt tag can be one character wide (`~`, for the home
/// directory), which has none of the shape redundancy a word would, and it is drawn on the
/// loudest palette in the crate.
pub const AAA_FLOOR: f64 = 7.0;

/// WCAG's floor for non-text contrast: what `surface.rule` is held to.
pub const RULE_FLOOR: f64 = 3.0;

/// One row of the contrast gate: a foreground, a ground, and the ratio they must clear.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastRow {
    /// What is drawn.
    pub foreground: RoleName,
    /// What it is drawn on.
    pub ground: Ground,
    /// The ratio this pair must clear, inclusive.
    pub floor: f64,
}

/// Every row the loader checks, in the order it checks them — the table in `design/README.md`,
/// as data.
///
/// Written out here rather than inside the check so the gate and the document are one list, and
/// so a test can iterate it.
#[must_use]
pub fn contract_rows() -> Vec<ContrastRow> {
    // The theme files' own column order: base, both selection tints, the envelope, then the
    // armed tint (Arc 17 follow-up) and the armed worktree's (Arc 18, R10) — last, so a
    // value dim enough to fail a real terminal is still named against the envelope first.
    let grounds = [
        Ground::Role(RoleName::SurfaceBase),
        Ground::Role(RoleName::SurfaceSelection),
        Ground::Role(RoleName::SurfaceSelectionIdle),
        Ground::Envelope,
        Ground::Role(RoleName::SurfaceArmed),
        Ground::Role(RoleName::SurfaceArmedChamber),
    ];
    let mut rows = Vec::new();
    for foreground in RoleName::all() {
        if !foreground.is_foreground() {
            continue;
        }
        for ground in grounds {
            rows.push(ContrastRow {
                foreground,
                ground,
                floor: AA_FLOOR,
            });
        }
    }
    for index in TagIndex::all() {
        rows.push(ContrastRow {
            foreground: RoleName::AccentTag(index),
            ground: Ground::Role(RoleName::TextInverse),
            floor: AAA_FLOOR,
        });
    }
    // `role.danger` as a *background*, with `text.inverse` on it: the confirm bar. Written with
    // the drawn colour as the foreground, which is what it is.
    rows.push(ContrastRow {
        foreground: RoleName::TextInverse,
        ground: Ground::Role(RoleName::RoleDanger),
        floor: AA_FLOOR,
    });
    // `surface.rule` on both selection tints and both armed tints too: a worktree's no-data cell
    // is drawn in it on a selected row (`ADR-0035`, R10) and on an armed worktree's row
    // (Arc 18, R10), and every role a row draws in is held on the armed tints exactly as on
    // the selection tints (Arc 17 follow-up).
    for ground in [
        Ground::Role(RoleName::SurfaceBase),
        Ground::Role(RoleName::SurfaceSelection),
        Ground::Role(RoleName::SurfaceSelectionIdle),
        Ground::Envelope,
        Ground::Role(RoleName::SurfaceArmed),
        Ground::Role(RoleName::SurfaceArmedChamber),
    ] {
        rows.push(ContrastRow {
            foreground: RoleName::SurfaceRule,
            ground,
            floor: RULE_FLOOR,
        });
    }
    rows
}

/// The smallest ΔE ([`delta_e`]) two tints a row can be washed in must sit apart (Arc 18,
/// R10): the smallest distance a shipped `surface.armed` keeps from a selection tint (votive's,
/// 17.6 from its `surface.selection`, `design/README.md` "The armed tint rows"). The armed
/// worktree's tint is held at least that far from the armed agent's and from both selection
/// tints, so it reads as neither.
pub const DISTINCT_FLOOR: f64 = 17.6;

/// One row of the distinctness gate: two tints a row is washed in, and the ΔE they must keep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DistinctRow {
    /// The tint held apart.
    pub tint: RoleName,
    /// The tint it must not be mistaken for.
    pub from: RoleName,
    /// The [`delta_e`] the pair must reach, inclusive.
    pub floor: f64,
}

/// Every row of the distinctness gate, in the order the loader checks them — `design/README.md`'s
/// rule, as data: `surface.armed_chamber` against `surface.armed` and both selection tints.
#[must_use]
pub fn distinct_rows() -> Vec<DistinctRow> {
    [
        RoleName::SurfaceArmed,
        RoleName::SurfaceSelection,
        RoleName::SurfaceSelectionIdle,
    ]
    .into_iter()
    .map(|from| DistinctRow {
        tint: RoleName::SurfaceArmedChamber,
        from,
        floor: DISTINCT_FLOOR,
    })
    .collect()
}

/// One theme: a value for every [`RoleName`], plus the two aliases and the file's own identity.
///
/// Built only by [`load`](crate::theme::load) (which checks it) or by
/// [`load::built_in`](crate::theme::load::built_in) (which is the checked table written out in
/// Rust), so a `Theme` in hand is one that passed the gate — there is no constructor that skips
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    /// The id from `[theme] id`.
    id: ThemeId,
    /// The display name from `[theme] name` — for `gentle doctor` and nothing else.
    name: String,
    /// Whether this theme claims `[theme] default`. Exactly one shipped theme may.
    is_default: bool,
    /// Every scalar role's value, in [`RoleName::SCALARS`] order.
    scalars: [Rgb; 20],
    /// The Crypt tag palette.
    tags: [Rgb; TAG_COUNT],
    /// What `role.confirm` aliases.
    confirm: RoleName,
    /// What `role.alert` aliases.
    alert: RoleName,
}

impl Theme {
    /// Assembles a theme from an already-validated table. Crate-internal: the only two callers
    /// are the loader and [`load::built_in`](crate::theme::load::built_in), and both have run the
    /// checks.
    pub(crate) const fn assemble(
        id: ThemeId,
        name: String,
        is_default: bool,
        scalars: [Rgb; 20],
        tags: [Rgb; TAG_COUNT],
        confirm: RoleName,
        alert: RoleName,
    ) -> Self {
        Self {
            id,
            name,
            is_default,
            scalars,
            tags,
            confirm,
            alert,
        }
    }

    /// This theme's id.
    #[must_use]
    pub const fn id(&self) -> &ThemeId {
        &self.id
    }

    /// This theme's display name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether this theme claims to be the default.
    #[must_use]
    pub const fn is_default(&self) -> bool {
        self.is_default
    }

    /// What `role.confirm` resolves to, as a role name — an alias, never a copy, so a theme that
    /// retunes `state.idle` moves the confirm colour with it.
    #[must_use]
    pub const fn confirm_alias(&self) -> RoleName {
        self.confirm
    }

    /// What `role.alert` resolves to, as a role name.
    #[must_use]
    pub const fn alert_alias(&self) -> RoleName {
        self.alert
    }

    /// This theme's value for a role, as channels.
    #[must_use]
    pub fn rgb(&self, role: RoleName) -> Rgb {
        match role {
            RoleName::AccentTag(index) => self.tags[index.get()],
            scalar => {
                // Total by construction: `SCALARS` holds every non-tag variant exactly once, and
                // `scalars` is one value per entry of it. `position` cannot miss.
                let at = RoleName::SCALARS
                    .iter()
                    .position(|candidate| *candidate == scalar);
                match at {
                    Some(at) => self.scalars[at],
                    // Unreachable, and an honest value rather than a panic if the two lists ever
                    // disagree: `every_scalar_role_has_a_slot` is the test that keeps it so.
                    None => self.scalars[0],
                }
            }
        }
    }

    /// This theme's value for a role, as ratatui draws it.
    #[must_use]
    pub fn color(&self, role: RoleName) -> Color {
        self.rgb(role).color()
    }

    /// The colour a Card state is drawn in — the one place a [`CardState`] becomes a colour.
    ///
    /// Exhaustive by hand so a new state cannot fall through to a placeholder colour; the
    /// compiler breakage is the todo list.
    #[must_use]
    pub fn state_color(&self, state: CardState) -> Color {
        self.color(match state {
            CardState::Dead => RoleName::StateDead,
            CardState::Busy => RoleName::StateBusy,
            CardState::Waiting => RoleName::StateWaiting,
            CardState::Idle => RoleName::StateIdle,
            CardState::Unknown => RoleName::StateUnknown,
            CardState::Done => RoleName::StateDone,
        })
    }

    /// The Crypt tag colour at an index.
    #[must_use]
    pub fn tag(&self, index: TagIndex) -> Color {
        self.tags[index.get()].color()
    }

    /// The Crypt tag colour a **decided title** hashes to — the one place a title becomes a
    /// colour.
    ///
    /// Takes the title as decided by `reconcile`'s `crypt_title` (verbatim — `~` for the home
    /// directory, `(no folder)` for a Session whose folder was never recorded, the folder's own
    /// name otherwise), never a path.
    ///
    /// Stability is the contract, and it is why the hash is written out rather than borrowed from
    /// `std`: [`std::collections::hash_map::DefaultHasher`] is explicitly not guaranteed stable
    /// across Rust releases, and a Crypt that silently changed colour on a toolchain upgrade
    /// would break the one thing the tag is for. FNV-1a over the title's ASCII-lowercased bytes,
    /// pinned by test.
    ///
    /// Consequences, all deliberate:
    ///
    /// - **Same title, same colour**: two Crypts both titled `proj` tag identically. The tag
    ///   colours the title a user reads, not a path they do not.
    /// - **Case-insensitive**, ASCII folding only — a display convenience, documented rather than
    ///   claimed to be locale-correct.
    /// - Collisions are expected of eight buckets and are harmless: two Crypts sharing a colour
    ///   is a memory aid that helps less, never a claim that they are related.
    #[must_use]
    pub fn tag_for(&self, title: &str) -> Color {
        self.tag(tag_index_for(title))
    }
}

/// The palette entry a Crypt title hashes to — [`Theme::tag_for`]'s arithmetic, separated so a
/// test can pin the hash itself without owning a theme.
#[must_use]
pub fn tag_index_for(title: &str) -> TagIndex {
    let key = title.to_ascii_lowercase();

    // FNV-1a, 64-bit: written out because it must not change under us.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // The fold before the modulo is load-bearing, not ceremony: `% 8` reads FNV-1a's lowest three
    // bits, which for short lowercase names are barely mixed — six of sixteen realistic folder
    // names landed on one colour without it. Xor-folding the high half down first spreads them.
    hash ^= hash >> 32;
    let index = usize::try_from(hash % TAG_COUNT_U64).unwrap_or(0) % TAG_COUNT;
    // Total: `index < TAG_COUNT` by the line above, so `new` cannot answer `None`. The fallback
    // is entry 0 rather than a panic, because a colour is decoration and never worth a crash.
    TagIndex::new(index).unwrap_or(TagIndex(0))
}

/// [`TAG_COUNT`] in the hash's own width, so the palette's length and the reduction's range are
/// one fact rather than two.
const TAG_COUNT_U64: u64 = TAG_COUNT as u64;

#[cfg(test)]
mod tests {
    use super::{
        ContrastRow, Ground, RULE_FLOOR, Rgb, RoleName, TagIndex, contract_rows, contrast, delta_e,
    };

    /// One tag index, or a test failure naming the index — `expect` is not available here
    /// (`clippy::expect_used` is denied workspace-wide, tests included).
    fn tag(index: usize) -> TagIndex {
        match TagIndex::new(index) {
            Some(index) => index,
            None => panic!("{index} must be inside the palette"),
        }
    }

    #[test]
    fn a_blend_moves_each_channel_by_its_factor_rounded_and_clamps_the_factor() {
        let (black, white) = (Rgb::new(0, 0, 0), Rgb::new(255, 255, 255));
        assert_eq!(black.blend(white, 0.0), black);
        assert_eq!(black.blend(white, 1.0), white);
        assert_eq!(black.blend(white, 0.5), Rgb::new(128, 128, 128));
        assert_eq!(white.blend(black, 0.5), Rgb::new(128, 128, 128));
        assert_eq!(
            Rgb::new(10, 20, 30).blend(Rgb::new(110, 20, 0), 0.08),
            Rgb::new(18, 20, 28),
            "each channel is round(a + (b - a) t)"
        );
        assert_eq!(black.blend(white, -3.0), black, "below 0 is 0");
        assert_eq!(black.blend(white, 7.0), white, "above 1 is 1");
    }

    #[test]
    fn a_hex_colour_parses_and_anything_else_is_refused_by_name() {
        assert_eq!(Rgb::parse("#0E1114"), Some(Rgb::new(0x0E, 0x11, 0x14)));
        assert_eq!(Rgb::parse("#0e1114"), Some(Rgb::new(0x0E, 0x11, 0x14)));
        for wrong in ["0E1114", "#0E111", "#0E11144", "#GGGGGG", "", "#", "red"] {
            assert_eq!(Rgb::parse(wrong), None, "{wrong} must not parse");
        }
    }

    #[test]
    fn contrast_is_symmetric_and_bottoms_out_at_one() {
        let white = Rgb::new(255, 255, 255);
        let black = Rgb::new(0, 0, 0);
        assert!((contrast(white, black) - 21.0).abs() < 0.01);
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, white) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn every_scalar_role_has_a_slot_and_no_role_is_listed_twice() {
        // `Theme::rgb` indexes `scalars` by a role's position in `SCALARS`. A variant missing
        // from that list, or listed twice, would make the lookup answer the wrong colour — so
        // this is the test that keeps the lookup total.
        let all = RoleName::all();
        assert_eq!(all.len(), RoleName::SCALARS.len() + super::TAG_COUNT);
        for (index, role) in all.iter().enumerate() {
            assert!(
                !all[index + 1..].contains(role),
                "{role} appears twice in RoleName::all()"
            );
        }
        for role in RoleName::SCALARS {
            assert!(!matches!(role, RoleName::AccentTag(_)));
        }
    }

    #[test]
    fn a_role_key_round_trips_and_names_the_file_exactly() {
        for role in RoleName::all() {
            assert_eq!(
                RoleName::from_key(&role.key()),
                Some(role),
                "{role} must parse back from its own key"
            );
        }
        assert_eq!(RoleName::SurfaceBase.key(), "surface.base");
        assert_eq!(RoleName::AccentTag(tag(6)).key(), "accent.tag[6]");
        // Case is not folded: a mistyped alias target is worth naming, not accepting.
        assert_eq!(RoleName::from_key("Surface.Base"), None);
        assert_eq!(
            RoleName::from_key("role.confirm"),
            None,
            "aliases are not roles"
        );
    }

    #[test]
    fn a_tag_index_cannot_be_built_outside_the_palette() {
        assert!(TagIndex::new(0).is_some());
        assert!(TagIndex::new(7).is_some());
        assert_eq!(TagIndex::new(8), None);
        assert_eq!(TagIndex::new(usize::MAX), None);
        assert_eq!(TagIndex::all().len(), super::TAG_COUNT);
    }

    #[test]
    fn the_gate_holds_every_row_the_readme_names_and_exempts_text_inverse() {
        let rows = contract_rows();
        // EDITED (Arc 18, R10: the armed worktree's tint is a sixth ground): 13 foregrounds
        // x 6 grounds, 8 tag rows, the danger bar, and the six rule rows (base, both selection
        // tints — the no-data cell, `ADR-0035` R10 — both armed tints, on which an armed row's
        // rule-coloured ink and an armed worktree's no-data cell sit, and the envelope).
        assert_eq!(rows.len(), 13 * 6 + 8 + 1 + 6, "{rows:#?}");
        for ground in [
            Ground::Role(RoleName::SurfaceSelection),
            Ground::Role(RoleName::SurfaceSelectionIdle),
            Ground::Role(RoleName::SurfaceArmed),
            Ground::Role(RoleName::SurfaceArmedChamber),
        ] {
            assert!(
                rows.iter()
                    .any(|row| row.foreground == RoleName::SurfaceRule
                        && row.ground == ground
                        && (row.floor - RULE_FLOOR).abs() < f64::EPSILON),
                "surface.rule is held to 3:1 on {ground:?}"
            );
        }

        // Both armed tints are grounds every foreground is held on, exactly as the two selection
        // tints are: an armed agent's row and an armed worktree's draw the same text roles a
        // selected one does.
        for armed in [RoleName::SurfaceArmed, RoleName::SurfaceArmedChamber] {
            for foreground in RoleName::all().into_iter().filter(|r| r.is_foreground()) {
                assert!(
                    rows.iter().any(|row| row.foreground == foreground
                        && row.ground == Ground::Role(armed)
                        && (row.floor - super::AA_FLOOR).abs() < f64::EPSILON),
                    "{foreground} is never measured against {armed}"
                );
            }
        }

        // `text.inverse` is never measured *as a foreground on a background it is not drawn on* —
        // that row is what refused all three themes in the handover. Its only row is the one
        // where it sits on `role.danger`.
        let inverse: Vec<&ContrastRow> = rows
            .iter()
            .filter(|row| row.foreground == RoleName::TextInverse)
            .collect();
        assert_eq!(inverse.len(), 1);
        assert_eq!(inverse[0].ground, Ground::Role(RoleName::RoleDanger));

        // Every foreground row is measured against the envelope as well as the theme's own base.
        for foreground in RoleName::all().into_iter().filter(|r| r.is_foreground()) {
            assert!(
                rows.iter()
                    .any(|row| row.foreground == foreground && row.ground == Ground::Envelope),
                "{foreground} is never measured against the envelope"
            );
        }
    }

    #[test]
    fn delta_e_is_the_cie76_distance_the_readme_measured_in() {
        // The README's "ΔE from selection / selection_idle" column for cold_crypt's armed tint
        // (23.3 / 21.3), recomputed: the gate and the document speak one measure.
        let armed = Rgb::new(0x2E, 0x1E, 0x0A);
        let selection = Rgb::new(0x17, 0x1D, 0x27);
        let idle = Rgb::new(0x12, 0x16, 0x1C);
        assert!((delta_e(armed, selection) - 23.3).abs() < 0.05);
        assert!((delta_e(armed, idle) - 21.3).abs() < 0.05);
        assert!((delta_e(selection, armed) - delta_e(armed, selection)).abs() < f64::EPSILON);
        assert!(delta_e(armed, armed).abs() < f64::EPSILON);
        let black = Rgb::new(0, 0, 0);
        let white = Rgb::new(255, 255, 255);
        assert!((delta_e(black, white) - 100.0).abs() < 0.01);
    }

    #[test]
    fn the_crypt_tag_hash_is_pinned_so_a_crypt_never_changes_colour_under_a_user() {
        // The whole value of a colour identity is that it is the same tomorrow. This pins the
        // hash: a different hash function, fold, or modulus fails here, and that failure is the
        // review — never a silent re-shuffle of every user's sidebar. The expected indices are
        // unchanged from `theme::group_tag`, which this replaces.
        for (title, expected) in [
            ("agentlemancer", 0_usize),
            ("topocraft-rs", 5),
            ("proj", 0),
            ("api", 6),
            ("web", 0),
        ] {
            assert_eq!(super::tag_index_for(title).get(), expected, "{title}");
        }
        for spelling in ["AGENTLEMANCER", "Agentlemancer", "aGeNtLeMaNcEr"] {
            assert_eq!(
                super::tag_index_for(spelling),
                super::tag_index_for("agentlemancer"),
                "{spelling} must tag like the title it is a spelling of"
            );
        }
    }
}
