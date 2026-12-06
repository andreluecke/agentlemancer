//! The pure half of Arc 20 slice 6's motion (`ADR-0054`): the six own-row effects' envelopes, the
//! mascot's bout (its poses, blink and speech window), the tips and the mascot's sayings.
//!
//! No I/O and no clock read: every function takes the milliseconds elapsed since the motion began,
//! and `UiState` (time as data) decides when that is. Every number is `ADR-0054`'s; the toy's
//! timings are a demonstration.

/// One effect step: the frame clock's period, [`crate::state::FRAME_MILLIS`].
pub const EFFECT_STEP_MILLIS: i64 = 100;
/// How long local input must be absent before the mascot's first bout (`ADR-0054`: 1 minute).
pub const IDLE_MILLIS: i64 = 60_000;
/// The least time between two bout starts (`ADR-0054`: 2 minutes).
pub const BOUT_GAP_MILLIS: i64 = 120_000;
/// How long a bout lasts, exactly (`ADR-0054`: 6 s).
pub const BOUT_MILLIS: i64 = 6_000;
/// How long one pose lasts (`ADR-0054`: 400 ms).
pub const POSE_MILLIS: i64 = 400;
/// The blink's first instant in a bout (`ADR-0054`: one 200 ms blink at 3.2 s).
pub const BLINK_FROM_MILLIS: i64 = 3_200;
/// The blink's end (exclusive).
pub const BLINK_UNTIL_MILLIS: i64 = 3_400;
/// The first instant of a bout at which the mascot may speak (`ADR-0054`: 0.4 s).
pub const SPEECH_FROM_MILLIS: i64 = 400;
/// The end (exclusive) of the window in which the mascot may speak (`ADR-0054`: 5.4 s).
pub const SPEECH_UNTIL_MILLIS: i64 = 5_400;
/// How long one tip stays before the next (`ADR-0054`: 15 s).
pub const TIP_MILLIS: i64 = 15_000;
/// How long one letter of the title stays unlit: one letter lights per frame.
pub const TITLE_LETTER_MILLIS: i64 = 100;

/// The six own-row effects (`ADR-0054`). Each is style only, on the Card's own rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EffectKind {
    /// A new Session's pane arrived.
    Summon,
    /// A Dead Session's pane arrived again.
    Resurrect,
    /// A Session's agent was asked to end and did.
    Slay,
    /// A Session was untracked and saved: its row departs.
    Bury,
    /// A Card entered Waiting from a known other state.
    NeedsYou,
    /// A Card entered Done from a known other state.
    Done,
}

impl EffectKind {
    /// How long the effect runs: 800 ms (Summon, Resurrect), 700 (Slay, Bury), 600 (Needs you, Done).
    #[must_use]
    pub const fn millis(self) -> i64 {
        match self {
            Self::Summon | Self::Resurrect => 800,
            Self::Slay | Self::Bury => 700,
            Self::NeedsYou | Self::Done => 600,
        }
    }
}

/// The effect's brightness, percent, `elapsed` ms after it began; `None` outside `[0, millis)`.
///
/// Step `k = elapsed / 100` and `half = millis / 2`: rising while `100·k < half` as
/// `min(100, (k + 1)·100·100 / half)`, then fading as `min(100, (millis − 100·k)·100 / (millis −
/// half))`. Integer arithmetic: Summon reads 25 50 75 100 100 75 50 25, Slay 28 57 85 100 85 57 28,
/// Needs you 33 66 100 100 66 33.
#[must_use]
pub fn effect_level(kind: EffectKind, elapsed: i64) -> Option<u8> {
    let millis = kind.millis();
    if !(0..millis).contains(&elapsed) {
        return None;
    }
    let step = elapsed / EFFECT_STEP_MILLIS;
    let half = millis / 2;
    let level = if EFFECT_STEP_MILLIS * step < half {
        (step + 1) * EFFECT_STEP_MILLIS * 100 / half
    } else {
        (millis - EFFECT_STEP_MILLIS * step) * 100 / (millis - half)
    };
    u8::try_from(level.min(100)).ok()
}

/// Whether `elapsed` is in the effect's first (brightening) half: `100·(elapsed/100) < millis/2`.
#[must_use]
pub fn effect_rising(kind: EffectKind, elapsed: i64) -> bool {
    elapsed >= 0 && EFFECT_STEP_MILLIS * (elapsed / EFFECT_STEP_MILLIS) < kind.millis() / 2
}

/// The elapsed ms at which [`effect_rising`] turns false: the first step boundary at or after
/// `millis / 2` (Slay, 700 ms, turns at 400, not 350).
#[must_use]
pub fn effect_rising_until(kind: EffectKind) -> i64 {
    (kind.millis() / 2 + EFFECT_STEP_MILLIS - 1) / EFFECT_STEP_MILLIS * EFFECT_STEP_MILLIS
}

/// How long the Spell bar's cast slot fades (Q46, ADR-0054's slice-4 note): a finite 1 500 ms.
pub const BAR_FADE_MILLIS: i64 = 1_500;

/// The bar fade's level, percent, `elapsed` ms after it began; `None` outside `[0, 1500)`.
///
/// Step `k = elapsed / 100`, level `(1500 − 100·k)·100 / 1500` in integer arithmetic: 100 93 86 80 73
/// 66 60 53 46 40 33 26 20 13 6, one frame per 100 ms, then the slot is idle again.
#[must_use]
pub fn bar_fade_level(elapsed: i64) -> Option<u8> {
    if !(0..BAR_FADE_MILLIS).contains(&elapsed) {
        return None;
    }
    let step = elapsed / EFFECT_STEP_MILLIS;
    u8::try_from((BAR_FADE_MILLIS - EFFECT_STEP_MILLIS * step) * 100 / BAR_FADE_MILLIS).ok()
}

/// What the mascot's sprite does at one instant of a bout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pose {
    /// Eyes front, the orb dim.
    Rest,
    /// Eyes to the side.
    LookAside,
    /// The orb half lit.
    OrbLow,
    /// The orb fully lit.
    OrbHigh,
    /// Eyes shut.
    Blink,
}

/// One pose per 400 ms of a bout.
pub const POSES: [Pose; 15] = [
    Pose::Rest,
    Pose::LookAside,
    Pose::LookAside,
    Pose::Rest,
    Pose::OrbLow,
    Pose::OrbHigh,
    Pose::OrbLow,
    Pose::Rest,
    Pose::Rest,
    Pose::LookAside,
    Pose::Rest,
    Pose::OrbLow,
    Pose::OrbHigh,
    Pose::OrbLow,
    Pose::Rest,
];

/// The pose `elapsed` ms into a bout: `None` outside `[0, BOUT_MILLIS)`, [`Pose::Blink`] in
/// `[BLINK_FROM_MILLIS, BLINK_UNTIL_MILLIS)`, otherwise `POSES[elapsed / POSE_MILLIS]`.
#[must_use]
pub fn pose_at(elapsed: i64) -> Option<Pose> {
    if !(0..BOUT_MILLIS).contains(&elapsed) {
        return None;
    }
    if (BLINK_FROM_MILLIS..BLINK_UNTIL_MILLIS).contains(&elapsed) {
        return Some(Pose::Blink);
    }
    let index = usize::try_from(elapsed / POSE_MILLIS).ok()?;
    POSES.get(index).copied()
}

/// Whether `elapsed` is inside the speech window `[SPEECH_FROM_MILLIS, SPEECH_UNTIL_MILLIS)`.
#[must_use]
pub const fn speaking_at(elapsed: i64) -> bool {
    elapsed >= SPEECH_FROM_MILLIS && elapsed < SPEECH_UNTIL_MILLIS
}

/// The step every change instant of a bout is a multiple of (the pose, the blink's edges, the
/// speech's edges and the end are all multiples of 200 ms).
const CHANGE_GRID_MILLIS: i64 = 200;

/// The first instant after `elapsed` (on the change grid, up to the bout's end) at which `key`
/// answers differently from how it does at `elapsed`.
fn next_change<K: PartialEq>(elapsed: i64, key: impl Fn(i64) -> K) -> Option<i64> {
    let here = key(elapsed);
    let mut at = (elapsed.max(-1) / CHANGE_GRID_MILLIS + 1) * CHANGE_GRID_MILLIS;
    while at <= BOUT_MILLIS {
        if key(at) != here {
            return Some(at);
        }
        at += CHANGE_GRID_MILLIS;
    }
    None
}

/// The next instant (elapsed ms) after `elapsed` at which [`pose_at`] or [`speaking_at`] answers
/// differently, or [`BOUT_MILLIS`] (the bout's end); `None` at or after [`BOUT_MILLIS`].
#[must_use]
pub fn next_bout_change(elapsed: i64) -> Option<i64> {
    if elapsed >= BOUT_MILLIS {
        return None;
    }
    next_change(elapsed, |t| (pose_at(t), speaking_at(t)))
}

/// What the sprite's cells depend on. Half-block poses and the orb's blend differ by *colour*
/// only, so under `NO_COLOR` they draw alike; ascii has no half step for the orb ([`Pose::OrbLow`]
/// draws as [`Pose::Rest`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookClass {
    /// Colour: every pose draws differently.
    Colour,
    /// `NO_COLOR`: every pose draws alike.
    Flat,
    /// The ascii tier: five distinct drawings.
    Ascii,
}

impl LookClass {
    /// `Ascii` for the ascii tier (colour or not), else `Flat` when `monochrome`, else `Colour`.
    #[must_use]
    pub const fn of(ascii: bool, monochrome: bool) -> Self {
        if ascii {
            Self::Ascii
        } else if monochrome {
            Self::Flat
        } else {
            Self::Colour
        }
    }

    /// How the pose *draws*; equal numbers draw equal cells. `Colour`: `Rest` 0, `LookAside` 1,
    /// `OrbLow` 2, `OrbHigh` 3, `Blink` 4. `Flat`: every pose 0. `Ascii`: `Rest` and `OrbLow` 0,
    /// `LookAside` 1, `OrbHigh` 2 (the bold orb), `Blink` 3.
    #[must_use]
    pub const fn variant(self, pose: Pose) -> u8 {
        match self {
            Self::Colour => match pose {
                Pose::Rest => 0,
                Pose::LookAside => 1,
                Pose::OrbLow => 2,
                Pose::OrbHigh => 3,
                Pose::Blink => 4,
            },
            Self::Flat => 0,
            Self::Ascii => match pose {
                Pose::Rest | Pose::OrbLow => 0,
                Pose::LookAside => 1,
                Pose::OrbHigh => 2,
                Pose::Blink => 3,
            },
        }
    }
}

/// [`next_bout_change`] for what is *drawn*: the first instant after `elapsed` at which
/// `(class.variant(pose_at), speaking_at && speech)` differs from what it is at `elapsed` —
/// `speech` says whether a bubble can be drawn at all — or `None` when it never differs again.
///
/// **The bout's end is not a change**: a bout ends on `Rest`, unspoken, which is what the sprite
/// draws outside one, so nothing is drawn differently at 6 000. `elapsed = 0` is that same resting
/// state, so `next_visible_bout_change(0, …)` is the bout's first drawn change.
#[must_use]
pub fn next_visible_bout_change(elapsed: i64, class: LookClass, speech: bool) -> Option<i64> {
    let drawn = |t: i64| {
        (
            class.variant(pose_at(t).unwrap_or(Pose::Rest)),
            speech && speaking_at(t),
        )
    };
    if elapsed >= BOUT_MILLIS {
        return None;
    }
    next_change(elapsed, drawn)
}

/// A tip the footer's second line can show: a key worth knowing in the context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tip {
    /// `space` folds the selected row.
    Fold,
    /// `enter` jumps to the selected Session.
    Jump,
    /// `I` shows every fact.
    Info,
}

impl Tip {
    /// Every tip, in the order they rotate.
    pub const ALL: [Tip; 3] = [Tip::Fold, Tip::Jump, Tip::Info];

    /// The tip's words.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Fold => "Space folds this row",
            Self::Jump => "Enter jumps to this Session",
            Self::Info => "I shows all facts",
        }
    }
}

/// What the mascot says in a bubble: only what is true of the tracked world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Saying {
    /// One Waiting Card with its cause word; both already inert and cut.
    Awaits {
        /// The Card's title.
        title: String,
        /// The cause word.
        cause: String,
    },
    /// Two or more Cards are Waiting.
    AwaitCount(usize),
    /// Cards are Done and unread.
    DoneCount(usize),
    /// Cards are Busy.
    AtWork(usize),
    /// A linked worktree's PR merged; the label is already inert.
    Merged {
        /// The worktree row's label.
        worktree: String,
    },
    /// The party's complete spend; the amount is already worded.
    PartySpent {
        /// `$1.23`, `~$1.23`, `<$0.01` or `~<$0.01`.
        amount: String,
    },
    /// Nothing is Waiting, Done or Busy.
    AllQuiet,
    /// Always true.
    RestEyes,
    /// Always true.
    LostKey,
}

impl Saying {
    /// The exact sentence the bubble shows in the unicode and nerdfont tiers.
    #[must_use]
    pub fn words(&self) -> String {
        self.words_in(false)
    }

    /// The exact sentence the bubble shows; `ascii` spells the Awaits title's quotes `"` (the
    /// ascii tier is 7-bit, `design/glyphs.toml`) instead of `“` and `”`. The one spelling the
    /// fit check and the paint share.
    #[must_use]
    pub fn words_in(&self, ascii: bool) -> String {
        match self {
            Self::Awaits { title, cause } if ascii => format!("\"{title}\" awaits your {cause}."),
            Self::Awaits { title, cause } => format!("“{title}” awaits your {cause}."),
            Self::AwaitCount(count) => format!("{count} of yours await you."),
            Self::DoneCount(1) => "1 finished turn waits to be read.".to_owned(),
            Self::DoneCount(count) => format!("{count} finished turns wait to be read."),
            Self::AtWork(count) => format!("{count} at work. I'll keep watch."),
            Self::Merged { worktree } => format!("{worktree} is merged. Sweep it with R?"),
            Self::PartySpent { amount } => format!("Your party has spent {amount}."),
            Self::AllQuiet => "All quiet in the crypt.".to_owned(),
            Self::RestEyes => "Rest your eyes. I'll keep an eye on them.".to_owned(),
            Self::LostKey => "Lost a key? Press ? and I'll remind you.".to_owned(),
        }
    }

    /// The rotation key `(order, index)`: sayings of one order rotate by their index.
    #[must_use]
    pub const fn order(&self, index: u32) -> (u8, u32) {
        match self {
            Self::Awaits { .. } | Self::AwaitCount(_) => (0, 0),
            Self::DoneCount(_) => (1, 0),
            Self::AtWork(_) => (2, 0),
            Self::Merged { .. } => (3, index),
            Self::PartySpent { .. } => (4, 0),
            Self::AllQuiet => (5, 0),
            Self::RestEyes => (6, 0),
            Self::LostKey => (7, 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_fade_is_fifteen_100_ms_levels_inside_1500_ms() {
        let table = [100, 93, 86, 80, 73, 66, 60, 53, 46, 40, 33, 26, 20, 13, 6];
        for (step, level) in (0_i64..).zip(table) {
            for offset in [0, 50, 99] {
                assert_eq!(bar_fade_level(step * 100 + offset), Some(level));
            }
        }
        assert_eq!(bar_fade_level(-1), None);
        assert_eq!(bar_fade_level(BAR_FADE_MILLIS), None);
    }

    #[test]
    fn every_effect_is_a_whole_number_of_100_ms_steps_under_a_second() {
        for kind in [
            EffectKind::Summon,
            EffectKind::Resurrect,
            EffectKind::Slay,
            EffectKind::Bury,
            EffectKind::NeedsYou,
            EffectKind::Done,
        ] {
            assert!(kind.millis() < 1_000);
            assert_eq!(effect_level(kind, kind.millis()), None);
            assert_eq!(effect_level(kind, -1), None);
            assert!(effect_level(kind, kind.millis() - 1).is_some());
        }
    }

    #[test]
    fn the_rising_edge_is_the_first_step_boundary_at_or_after_half() {
        for kind in [
            EffectKind::Summon,
            EffectKind::Resurrect,
            EffectKind::Slay,
            EffectKind::Bury,
            EffectKind::NeedsYou,
            EffectKind::Done,
        ] {
            let edge = effect_rising_until(kind);
            assert!(
                effect_rising(kind, edge - 1),
                "{kind:?} rises just before {edge}"
            );
            assert!(
                !effect_rising(kind, edge),
                "{kind:?} no longer rises at {edge}"
            );
            assert_eq!(
                edge % EFFECT_STEP_MILLIS,
                0,
                "{kind:?}: bold changes only on a step"
            );
        }
        assert_eq!(
            effect_rising_until(EffectKind::Slay),
            400,
            "700 ms: not 350"
        );
    }

    #[test]
    fn the_ascii_tier_speaks_seven_bit() {
        let says = Saying::Awaits {
            title: "build".to_owned(),
            cause: "approval".to_owned(),
        };
        assert!(says.words_in(true).is_ascii(), "{}", says.words_in(true));
        assert_eq!(says.words_in(true), "\"build\" awaits your approval.");
        assert_eq!(says.words(), says.words_in(false));
        for saying in [
            Saying::AwaitCount(2),
            Saying::DoneCount(1),
            Saying::DoneCount(3),
            Saying::AtWork(2),
            Saying::PartySpent {
                amount: "~<$0.01".to_owned(),
            },
            Saying::AllQuiet,
            Saying::RestEyes,
            Saying::LostKey,
        ] {
            assert!(saying.words_in(true).is_ascii(), "{saying:?}");
        }
    }

    #[test]
    fn the_visible_change_table_leaves_out_what_draws_alike() {
        let every = |class, speech| {
            let mut at = 0;
            let mut out = Vec::new();
            while let Some(next) = next_visible_bout_change(at, class, speech) {
                out.push(next);
                at = next;
            }
            out
        };
        assert_eq!(
            every(LookClass::Ascii, true),
            [
                400, 1200, 2000, 2400, 3200, 3400, 3600, 4000, 4800, 5200, 5400
            ]
        );
        assert_eq!(every(LookClass::Flat, true), [400, 5400]);
        assert_eq!(every(LookClass::Flat, false), Vec::<i64>::new());
    }

    #[test]
    fn a_bout_ends_where_the_raw_table_says_and_not_after() {
        assert_eq!(next_bout_change(5_800), Some(6_000));
        assert_eq!(next_bout_change(6_000), None);
    }
}
