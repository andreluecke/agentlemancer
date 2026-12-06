//! The cosmetic state of Arc 20 slice 6 (`ADR-0054`): the six own-row effects, the
//! mascot's bouts and sayings, the footer's tips, the title screen's letters and the one rule that
//! cancels them all — **cancelling a motion clears its state, never only the clock that draws it**
//! (Rule C), so nothing replays and no producer is left waiting.
//!
//! Everything here is memory only and ephemeral. Time is data: the shell sets the clock
//! ([`UiState::set_clock`]) before each draw and every method reads it from there, so a test drives
//! the whole thing without waiting. Nothing here decides a Card's state, attendance, liveness or a
//! pane; a motion only ever paints over what the model already drew.

use std::collections::BTreeMap;

use agentlemancer_core::domain::{CardId, CardState, Timestamp};
use agentlemancer_core::reconcile::Derived;
use ratatui::layout::Rect;

use super::{ActionOutcome, Animation, Flash, Overlay, PaneFocus, ShakeTarget, UiState};
use crate::animation::{
    BAR_FADE_MILLIS, BOUT_GAP_MILLIS, BOUT_MILLIS, EffectKind, IDLE_MILLIS, LookClass, Pose,
    SPEECH_FROM_MILLIS, SPEECH_UNTIL_MILLIS, Saying, TIP_MILLIS, TITLE_LETTER_MILLIS,
    bar_fade_level, effect_level, next_visible_bout_change, pose_at, speaking_at,
};
use crate::render::{FrameLayout, PlacedRow, mascot};
use crate::spell_bar::{BarSlot, BarSlotKind};
use crate::theme::GlyphTier;
use crate::view::{Row, Section, UiView};

/// How many letters the title's name has (`agentlemancer`): one lights per [`TITLE_LETTER_MILLIS`].
pub const TITLE_LETTERS: usize = 13;

/// One effect in flight: which, since when, and — for a Bury, whose row is gone by definition —
/// the rectangles the row occupied in the frame that was on screen (a *departure*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RunningEffect {
    kind: EffectKind,
    from: Timestamp,
    departing: Vec<Rect>,
}

/// One idle bout of the mascot: when it began (its due instant, whichever wake found it), what it
/// says and whether that was taken back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bout {
    from: Timestamp,
    saying: Option<Saying>,
    silenced: bool,
    picked: bool,
}

/// The finite flash an accepted cast's Bar slot draws (ADR-0058): which slot, and since when —
/// `None` while the fade is *pending*, its start not yet stamped by a settled frame (time as data: the
/// UI keeps no clock of its own, the frame that first shows the Step line stamps it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BarFade {
    slot: BarSlot,
    from: Option<Timestamp>,
}

/// What a cancellation clears (Rule C, ADR-0054).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    /// An overlay is open, the frame was resized or focus was lost: every finite motion.
    Surface,
}

/// Every cosmetic fact the UI remembers between frames.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the last settled frame, not a state machine"
)]
pub(super) struct Cosmetics {
    effects: BTreeMap<CardId, RunningEffect>,
    drawn_cards: BTreeMap<CardId, Vec<Rect>>,
    settled_size: Option<(u16, u16)>,
    idle_since: Option<Timestamp>,
    last_bout: Option<Timestamp>,
    bout: Option<Bout>,
    last_said: Option<(u8, u32)>,
    mascot_room: bool,
    speech_fits: bool,
    next_saying: Option<Saying>,
    progress_flash: Option<Flash>,
    tip_turns: u32,
    tip_due: Option<Timestamp>,
    tips_eligible: usize,
    tip_drawn: bool,
    title_from: Option<Timestamp>,
    seen_states: BTreeMap<CardId, CardState>,
    monochrome: bool,
    needs_you_header_drawn: bool,
    settled: bool,
    title_cancelled: bool,
    title_blocks_drawn: Option<bool>,
    bar_fade: Option<BarFade>,
    drawn_bar: Vec<BarSlot>,
}

/// Two cosmetic states are equal when they would draw alike: *when* the user last pressed a key
/// (`idle_since`) is bookkeeping for the mascot's wait, not something a frame shows, so a key that
/// changed nothing else leaves a state equal to the one before it (the shell's "did this input
/// change what is drawn?" comparison reads this).
impl PartialEq for Cosmetics {
    fn eq(&self, other: &Self) -> bool {
        self.effects == other.effects
            && self.drawn_cards == other.drawn_cards
            && self.settled_size == other.settled_size
            && self.last_bout == other.last_bout
            && self.bout == other.bout
            && self.last_said == other.last_said
            && self.mascot_room == other.mascot_room
            && self.speech_fits == other.speech_fits
            && self.next_saying == other.next_saying
            && self.progress_flash == other.progress_flash
            && self.tip_turns == other.tip_turns
            && self.tip_due == other.tip_due
            && self.tips_eligible == other.tips_eligible
            && self.tip_drawn == other.tip_drawn
            && self.title_from == other.title_from
            && self.seen_states == other.seen_states
            && self.monochrome == other.monochrome
            && self.needs_you_header_drawn == other.needs_you_header_drawn
            && self.settled == other.settled
            && self.title_cancelled == other.title_cancelled
            && self.title_blocks_drawn == other.title_blocks_drawn
            && self.bar_fade == other.bar_fade
            && self.drawn_bar == other.drawn_bar
    }
}

impl Eq for Cosmetics {}

impl UiState {
    /// Whether the terminal draws no colour (`NO_COLOR`). The shell sets it once at
    /// startup; a colour-only change is then no visible change and wakes nothing.
    pub const fn set_monochrome(&mut self, monochrome: bool) {
        self.cosmetics.monochrome = monochrome;
    }

    /// Whether the terminal draws no colour ([`Self::set_monochrome`]).
    #[must_use]
    pub const fn monochrome(&self) -> bool {
        self.cosmetics.monochrome
    }

    /// The one gate every motion starts behind: the list animates, the pane has the terminal's
    /// focus and no overlay covers it. A closed gate starts nothing and leaves no state.
    #[must_use]
    pub(super) fn motion_open(&self) -> bool {
        self.animation == Animation::On
            && self.focus == PaneFocus::Focused
            && matches!(self.overlay, Overlay::None)
    }

    /// Whether a refusal's shake may start: the motion gate, except that the Finder — whose rows and
    /// armed banner the shake nudges (`ADR-0017`) — is the surface the shake is drawn on, not a
    /// cover over it.
    #[must_use]
    pub(super) fn shake_open(&self) -> bool {
        self.animation == Animation::On
            && self.focus == PaneFocus::Focused
            && matches!(self.overlay, Overlay::None | Overlay::Finder { .. })
    }

    // ---- effects ------------------------------------------------------------------------------

    /// Starts `kind`'s effect on `card` at `at`, replacing any earlier one of that Card. Immersive
    /// only, and only while the surface is open (the list animates, the pane has focus, no overlay): an outcome that lands
    /// unfocused, covered or with animation off draws nothing, and nothing waits to be replayed. A
    /// Bury is a *departure*: it takes the rectangles `card`'s rows had in the last settled frame —
    /// none, no effect.
    pub fn start_effect(&mut self, card: CardId, kind: EffectKind, at: Timestamp) {
        if !self.immersive() || !self.motion_open() {
            return;
        }
        let departing = if kind == EffectKind::Bury {
            match self.cosmetics.drawn_cards.get(&card) {
                Some(rects) if !rects.is_empty() => rects.clone(),
                _ => return,
            }
        } else {
            Vec::new()
        };
        self.cosmetics.effects.insert(
            card,
            RunningEffect {
                kind,
                from: at,
                departing,
            },
        );
    }

    /// `card`'s effect and its brightness (percent) at the clock; `None` without a clock, past its
    /// end, or with none.
    #[must_use]
    pub fn effect_of(&self, card: &CardId) -> Option<(EffectKind, u8)> {
        let now = self.clock?;
        let effect = self.cosmetics.effects.get(card)?;
        let elapsed = now.as_millis().checked_sub(effect.from.as_millis())?;
        Some((effect.kind, effect_level(effect.kind, elapsed)?))
    }

    /// Whether `card`'s effect is *rising* (its brightening half) at the clock.
    #[must_use]
    pub(crate) fn effect_rising_of(&self, card: &CardId) -> bool {
        let (Some(now), Some(effect)) = (self.clock, self.cosmetics.effects.get(card)) else {
            return false;
        };
        crate::animation::effect_rising(
            effect.kind,
            now.as_millis().saturating_sub(effect.from.as_millis()),
        )
    }

    /// `card`'s effect when it paints over the Card's own rows — a live-row effect, not a departure —
    /// with its brightness and whether it is in its brightening half.
    #[must_use]
    pub(crate) fn live_effect(&self, card: &CardId) -> Option<(EffectKind, u8, bool)> {
        let effect = self.cosmetics.effects.get(card)?;
        if !effect.departing.is_empty() {
            return None;
        }
        let (kind, level) = self.effect_of(card)?;
        Some((kind, level, self.effect_rising_of(card)))
    }

    /// The rectangles of every live departure and its brightness at the clock.
    pub(crate) fn departures(&self) -> Vec<(&[Rect], u8)> {
        self.cosmetics
            .effects
            .keys()
            .filter_map(|card| {
                let (_, level) = self.effect_of(card)?;
                let effect = self.cosmetics.effects.get(card)?;
                (!effect.departing.is_empty()).then_some((effect.departing.as_slice(), level))
            })
            .collect()
    }

    /// Records the Cards of `derived` at the install at `now`, and starts the effects of the
    /// transitions the install shows: a Card present at the previous install in a known state other
    /// than the one it is in now, entering Waiting (`NeedsYou`) or Done (`Done`). The first install,
    /// a Card with no prior state (a backfill, a reappearance) and one coming from `Unknown` start
    /// nothing.
    pub(super) fn note_states(&mut self, derived: &Derived, now: Timestamp) {
        let mut started = Vec::new();
        for card in &derived.cards {
            let Some(before) = self.cosmetics.seen_states.get(&card.id) else {
                continue;
            };
            if *before == CardState::Unknown || *before == card.state {
                continue;
            }
            match card.state {
                CardState::Waiting => started.push((card.id.clone(), EffectKind::NeedsYou)),
                CardState::Done => started.push((card.id.clone(), EffectKind::Done)),
                CardState::Dead | CardState::Busy | CardState::Idle | CardState::Unknown => {}
            }
        }
        for (card, kind) in started {
            self.start_effect(card, kind, now);
        }
        self.cosmetics.seen_states = derived
            .cards
            .iter()
            .map(|card| (card.id.clone(), card.state))
            .collect();
    }

    // ---- input, focus and the clock -----------------------------------------------------------

    /// A local key, button or wheel (never mouse motion) at `at`: idle restarts, a running bout
    /// ends now (`last_bout` stays: it still counts for the gap), and the tip's wait starts afresh.
    /// An effect is not cancelled by input.
    pub fn note_input(&mut self, at: Timestamp) {
        if self.focus == PaneFocus::Focused {
            self.cosmetics.idle_since = Some(at);
        }
        self.cosmetics.bout = None;
        if self.cosmetics.tip_due.is_some() {
            self.cosmetics.tip_due = Some(Timestamp::new(at.as_millis() + TIP_MILLIS));
        }
    }

    /// The terminal reported `focus` at `at` ([`Self::set_focus`] and the cosmetics' half): losing
    /// it cancels every finite motion at once, gaining it restarts the idle wait and the tip's wait
    /// afresh, replaying nothing.
    pub fn focus_changed(&mut self, focus: PaneFocus, at: Timestamp) {
        self.set_focus(focus);
        match focus {
            PaneFocus::Unfocused => {
                self.cancel_motion(Cancel::Surface);
                self.spell_arming = None;
                self.cosmetics.idle_since = None;
            }
            PaneFocus::Focused => {
                self.cosmetics.idle_since = Some(at);
                if self.cosmetics.tip_drawn && self.cosmetics.tips_eligible >= 2 {
                    self.cosmetics.tip_due = Some(Timestamp::new(at.as_millis() + TIP_MILLIS));
                }
            }
        }
    }

    /// Clears the state of every finite motion `why` applies to (Rule C): the effects and
    /// departures, the bout and its saying, every entry-sweep timestamp (the Card stays unread and
    /// bold), the refusal shake, the tip's wait and the title's letters (lit now and for good). Idle
    /// restarts; `last_bout` and `last_said` stay, so a cancelled bout counts for the gap.
    fn cancel_motion(&mut self, why: Cancel) {
        match why {
            Cancel::Surface => {
                self.cosmetics.effects.clear();
                self.cosmetics.bar_fade = None;
                self.cosmetics.bout = None;
                for stamp in self.unread.values_mut() {
                    *stamp = None;
                }
                self.end_shake();
                self.cosmetics.tip_due = None;
                if self.waiting_for_first_snapshot {
                    self.cosmetics.title_from = None;
                    self.cosmetics.title_cancelled = true;
                }
                self.cosmetics.idle_since = if self.focus == PaneFocus::Focused {
                    self.clock
                } else {
                    None
                };
            }
        }
    }

    /// Settles the frame about to be drawn — `layout` is the one the buffer is painted from, so
    /// every cancellation that depends on the frame is decided *before* a cell is painted. In
    /// order: the surface (an overlay, a resize, a lost focus); what the frame
    /// does not show (a Card with no placed row loses its effect and sweep, a shake whose target is
    /// not placed ends, a departure's rectangle that a row now occupies is dropped); and what the
    /// frame did draw (each Card's rectangles, the header, the sprite's room, the tip line).
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the layout about to be painted: cancel, drop, record"
    )]
    pub fn settle_frame(&mut self, layout: &FrameLayout) {
        let size = (layout.area.width, layout.area.height);
        let resized = self
            .cosmetics
            .settled_size
            .is_some_and(|settled| settled != size);
        let surface =
            !matches!(self.overlay, Overlay::None) || self.focus == PaneFocus::Unfocused || resized;
        self.cosmetics.settled = true;
        self.cosmetics.settled_size = Some(size);
        if surface {
            // The Spell arming belongs to the surface it was made on: an overlay or a resize ends it
            // (ADR-0058); a lost focus ends it in [`Self::focus_changed`], the event itself, so a
            // pane that merely *is* unfocused (input sent to it) keeps what a click armed.
            if !matches!(self.overlay, Overlay::None) || resized {
                self.spell_arming = None;
            }
            // A refusal's shake under the Finder is drawn *by* the Finder: only a resize or a lost
            // focus ends it (and its own beats).
            let finder_shake = (matches!(self.overlay, Overlay::Finder { .. })
                && self.focus == PaneFocus::Focused
                && !resized)
                .then(|| self.shake.take())
                .flatten();
            self.cancel_motion(Cancel::Surface);
            self.shake = finder_shake;
        }
        let bar_drawn = layout
            .spell_bar
            .as_ref()
            .map(crate::spell_bar::SpellBar::drawn)
            .unwrap_or_default();
        // A slot the settled frame does not draw (hidden: no bar, `+N`, a tiny frame, below 80) cannot stay
        // armed or fading; a pending fade's start is stamped by the frame that shows it.
        if self
            .spell_arming
            .as_ref()
            .is_some_and(|arming| !bar_drawn.contains(&arming.slot))
        {
            self.spell_arming = None;
        }
        let clock = self.clock;
        if let Some(fade) = &mut self.cosmetics.bar_fade {
            if bar_drawn.contains(&fade.slot) {
                if fade.from.is_none() {
                    fade.from = clock;
                }
            } else {
                self.cosmetics.bar_fade = None;
            }
        }
        self.cosmetics.drawn_bar = bar_drawn;
        let list = &layout.list;
        let rect_of =
            |placed: &PlacedRow| Rect::new(list.area.x, placed.y, list.area.width, placed.lines);
        let mut drawn: BTreeMap<CardId, Vec<Rect>> = BTreeMap::new();
        for placed in &list.placed {
            if let Some(card) = placed.row.card() {
                drawn.entry(card.clone()).or_default().push(rect_of(placed));
            }
        }
        if !surface {
            // A live-row effect whose Card has no placed row goes; a departure goes where a row of
            // any other Card now stands, and with its last rectangle.
            self.cosmetics.effects.retain(|card, effect| {
                if effect.departing.is_empty() {
                    return drawn.contains_key(card);
                }
                effect.departing.retain(|rect| {
                    !list.placed.iter().any(|placed| {
                        placed.row.card() != Some(card) && rect_of(placed).intersects(*rect)
                    })
                });
                !effect.departing.is_empty()
            });
            for (card, stamp) in &mut self.unread {
                if stamp.is_some() && !drawn.contains_key(card) {
                    *stamp = None;
                }
            }
            let target_shown = match self.shake.as_ref().map(|shake| &shake.target) {
                Some(ShakeTarget::Card(card)) => drawn.contains_key(card),
                Some(ShakeTarget::Crypt(crypt)) => list.placed.iter().any(|placed| {
                    matches!(&placed.row, Row::CryptHeader { group, .. } if group == crypt)
                }),
                None => true,
            };
            if !target_shown {
                self.end_shake();
            }
        }
        // A started shake's held words are not decided here: a frame laid out for settling is a plan
        // the paint may contradict. [`UiState::acknowledge_painted`] decides, after the paint, on the
        // layout the draw returned (`ADR-0005`, bugfix-3 amendment).
        self.cosmetics.drawn_cards = drawn;
        self.cosmetics.needs_you_header_drawn = list.placed.iter().any(|placed| {
            matches!(
                placed.row,
                Row::SectionHeader {
                    section: Section::NeedsYou,
                    ..
                }
            )
        });
        let room = self.immersive()
            && matches!(self.overlay, Overlay::None)
            && !self.waiting_for_first_snapshot
            && mascot::mascot_room(list).is_some();
        self.cosmetics.mascot_room = room;
        if !room {
            self.cosmetics.bout = None;
        }
        let ascii = self.design().glyphs().tier() == GlyphTier::Ascii;
        let words = self
            .cosmetics
            .bout
            .as_ref()
            .filter(|bout| !bout.silenced)
            .and_then(|bout| bout.saying.as_ref())
            .or(self.cosmetics.next_saying.as_ref())
            .map(|saying| saying.words_in(ascii));
        self.cosmetics.speech_fits = room
            && words
                .as_deref()
                .is_some_and(|words| mascot::bubble_box(list, words).is_some());
        let tip_mark = self
            .design()
            .glyphs()
            .motion(crate::theme::Motion::Tip)
            .to_owned();
        self.cosmetics.tip_drawn = self.immersive()
            && layout
                .footer_lines
                .iter()
                .any(|line| line.starts_with(&format!("{tip_mark} tip: ")));
        self.cosmetics.title_blocks_drawn = Some(layout.title_blocks);
        if self.cosmetics.tip_drawn
            && self.cosmetics.tips_eligible >= 2
            && self.cosmetics.tip_due.is_none()
            && self.motion_open()
            && let Some(now) = self.clock
        {
            self.cosmetics.tip_due = Some(Timestamp::new(now.as_millis() + TIP_MILLIS));
        }
    }

    /// The one decision of a started shake's held words, taken **after** a successful draw with
    /// `drawn`, the layout that draw returned (laid out inside the draw from the area actually
    /// handed to it, never a plan; `ADR-0005`, bugfix-3 amendment). A no-op when no shake remains or
    /// it holds no words. Otherwise the shake is acknowledged when `drawn` displaces its target
    /// (`render::shake_displaced`) and the held words are taken: dropped when displaced,
    /// stored for [`Self::take_unpainted_words`] when not. Only the first painted frame decides.
    /// Answers `true` exactly when words are now owed, so the shell reports them and draws again.
    /// A failed draw never calls this, so it can never swallow a refusal. Touches no other cosmetic
    /// state: Rule C stays [`Self::settle_frame`]'s.
    pub fn acknowledge_painted(&mut self, drawn: &FrameLayout) -> bool {
        if self.shake.as_ref().is_none_or(|shake| shake.held.is_none()) {
            return false;
        }
        let displaced = crate::render::shake_displaced(self, drawn);
        let Some(shake) = &mut self.shake else {
            return false;
        };
        shake.acknowledged |= displaced;
        if let Some(refusal) = shake.held.take()
            && !displaced
        {
            self.unpainted_words = Some(refusal);
        }
        self.unpainted_words.is_some()
    }

    /// Brings the cosmetics to the clock before a layout (call after [`Self::set_clock`]): drops
    /// what ended, starts the title's letters and the idle wait on their first call, turns the tips,
    /// starts a bout when its rule holds and keeps what it may say true. Pure in `view`: it decides
    /// nothing that depends on the layout.
    pub fn advance_cosmetics(&mut self, view: &UiView<'_>) {
        let Some(now) = self.clock else {
            return;
        };
        let ms = now.as_millis();
        self.cosmetics
            .effects
            .retain(|_, effect| ms.saturating_sub(effect.from.as_millis()) < effect.kind.millis());
        if self.cosmetics.bar_fade.as_ref().is_some_and(|fade| {
            fade.from
                .is_some_and(|from| ms.saturating_sub(from.as_millis()) >= BAR_FADE_MILLIS)
        }) {
            self.cosmetics.bar_fade = None;
        }
        if self
            .cosmetics
            .bout
            .as_ref()
            .is_some_and(|bout| ms.saturating_sub(bout.from.as_millis()) >= BOUT_MILLIS)
        {
            self.cosmetics.bout = None;
        }
        if self.immersive()
            && self.waiting_for_first_snapshot
            && !self.cosmetics.title_cancelled
            && self.cosmetics.title_from.is_none()
        {
            if self.motion_open() {
                self.cosmetics.title_from = Some(now);
            } else {
                self.cosmetics.title_cancelled = true;
            }
        }
        if self.cosmetics.idle_since.is_none() && self.focus == PaneFocus::Focused {
            self.cosmetics.idle_since = Some(now);
        }
        self.advance_tips(view, ms);
        let mascot_live =
            self.immersive() && self.motion_open() && !self.waiting_for_first_snapshot;
        if mascot_live && self.cosmetics.mascot_room && self.cosmetics.bout.is_none() {
            self.start_bout(ms);
        }
        let sayings = if mascot_live {
            mascot::eligible_sayings(view, self)
        } else {
            Vec::new()
        };
        self.cosmetics.next_saying =
            pick_saying(&sayings, self.cosmetics.last_said).map(|(s, _)| s);
        let mut said = None;
        if let Some(bout) = &mut self.cosmetics.bout {
            let elapsed = ms.saturating_sub(bout.from.as_millis());
            if !bout.picked && elapsed >= SPEECH_FROM_MILLIS {
                bout.picked = true;
                if elapsed < SPEECH_UNTIL_MILLIS
                    && let Some((saying, key)) = pick_saying(&sayings, self.cosmetics.last_said)
                {
                    bout.saying = Some(saying);
                    said = Some(key);
                }
            } else if let Some(saying) = &bout.saying
                && !bout.silenced
                && !sayings.iter().any(|(eligible, _)| eligible == saying)
            {
                bout.silenced = true;
            }
        }
        if said.is_some() {
            self.cosmetics.last_said = said;
        }
    }

    /// Turns the tips: while the tip line was drawn and two or more tips are eligible, every
    /// [`TIP_MILLIS`] past `tip_due` is a turn. One tip turning draws the same words, so nothing
    /// waits for it.
    fn advance_tips(&mut self, view: &UiView<'_>, ms: i64) {
        let wide = self
            .cosmetics
            .settled_size
            .or(self.frame_size)
            .is_none_or(|(width, _)| width >= crate::render::TIP_MIN_WIDTH);
        self.cosmetics.tips_eligible =
            if self.immersive() && self.animation == Animation::On && wide {
                crate::render::eligible_tips(view, self).len()
            } else {
                0
            };
        if !(self.motion_open() && self.cosmetics.tip_drawn && self.cosmetics.tips_eligible >= 2) {
            return;
        }
        if let Some(due) = self.cosmetics.tip_due
            && ms >= due.as_millis()
        {
            let turns = (ms - due.as_millis()) / TIP_MILLIS + 1;
            self.cosmetics.tip_turns = self
                .cosmetics
                .tip_turns
                .wrapping_add(u32::try_from(turns).unwrap_or(u32::MAX));
            self.cosmetics.tip_due = Some(Timestamp::new(due.as_millis() + turns * TIP_MILLIS));
        }
    }

    /// Starts the bout whose due instant is at or before `ms` (ADR-0054): the one that began
    /// at its due instant, whichever wake finds it; a pass a whole bout late starts none and holds
    /// the gap from itself.
    fn start_bout(&mut self, ms: i64) {
        let Some(idle) = self.cosmetics.idle_since else {
            return;
        };
        let due = self.bout_due(idle);
        if ms < due {
            return;
        }
        if ms - due < BOUT_MILLIS {
            let from = Timestamp::new(due);
            self.cosmetics.bout = Some(Bout {
                from,
                saying: None,
                silenced: false,
                picked: false,
            });
            self.cosmetics.last_bout = Some(from);
        } else {
            self.cosmetics.last_bout = Some(Timestamp::new(ms));
        }
    }

    /// The instant the next bout is due: a minute after the last input, two minutes after the last
    /// bout began.
    fn bout_due(&self, idle: Timestamp) -> i64 {
        let after_idle = idle.as_millis() + IDLE_MILLIS;
        self.cosmetics.last_bout.map_or(after_idle, |last| {
            after_idle.max(last.as_millis() + BOUT_GAP_MILLIS)
        })
    }

    // ---- what is drawn, and what to wake for --------------------------------------------------

    /// The running bout's pose at the clock.
    #[must_use]
    pub fn bout_pose(&self) -> Option<Pose> {
        let (now, bout) = (self.clock?, self.cosmetics.bout.as_ref()?);
        pose_at(now.as_millis().checked_sub(bout.from.as_millis())?)
    }

    /// The saying the bubble shows at the clock: `None` outside the speech window, once taken back,
    /// or with none eligible.
    #[must_use]
    pub fn saying(&self) -> Option<&Saying> {
        let (now, bout) = (self.clock?, self.cosmetics.bout.as_ref()?);
        let elapsed = now.as_millis().checked_sub(bout.from.as_millis())?;
        (!bout.silenced && speaking_at(elapsed))
            .then_some(bout.saying.as_ref())
            .flatten()
    }

    /// How many tips turned so far: the footer shows `eligible[turns % eligible.len()]`.
    #[must_use]
    pub(crate) const fn tip_turns(&self) -> u32 {
        self.cosmetics.tip_turns
    }

    /// The earliest future instant at which a drawn cell changes by time alone and not on the frame
    /// clock (Rule V, ADR-0054): the next tip turn while two or more tips are eligible, the
    /// mascot's next *drawn* change (never a bout's start and never its end), and, under `NO_COLOR`
    /// only, an effect's colourless change. `None` while the surface is closed or nothing waits.
    #[must_use]
    pub fn next_deadline(&self) -> Option<Timestamp> {
        let now = self.clock?;
        if !self.motion_open() {
            return None;
        }
        let mut earliest: Option<i64> = None;
        let mut offer = |at: i64| {
            earliest = Some(earliest.map_or(at, |best| best.min(at)));
        };
        if self.immersive() {
            if self.cosmetics.tip_drawn
                && self.cosmetics.tips_eligible >= 2
                && let Some(due) = self.cosmetics.tip_due
            {
                offer(due.as_millis());
            }
            if self.cosmetics.mascot_room && !self.waiting_for_first_snapshot {
                let class = LookClass::of(
                    self.design().glyphs().tier() == GlyphTier::Ascii,
                    self.cosmetics.monochrome,
                );
                let speech = self.cosmetics.speech_fits;
                let running = self.cosmetics.bout.as_ref().and_then(|bout| {
                    let elapsed = now.as_millis().checked_sub(bout.from.as_millis())?;
                    next_visible_bout_change(elapsed, class, speech)
                        .map(|change| bout.from.as_millis() + change)
                });
                let next = running.or_else(|| {
                    let due = self.bout_due(self.cosmetics.idle_since?);
                    next_visible_bout_change(0, class, speech).map(|change| due + change)
                });
                if let Some(at) = next {
                    offer(at);
                }
            }
            if self.cosmetics.monochrome {
                if let Some(fade) = &self.cosmetics.bar_fade
                    && let Some(from) = fade.from
                    && self.cosmetics.drawn_bar.contains(&fade.slot)
                {
                    let at = from.as_millis() + BAR_FADE_MILLIS;
                    if at > now.as_millis() {
                        offer(at);
                    }
                }
                for effect in self.cosmetics.effects.values() {
                    let from = effect.from.as_millis();
                    let at = if effect.departing.is_empty() {
                        from + crate::animation::effect_rising_until(effect.kind)
                    } else {
                        from + effect.kind.millis()
                    };
                    if at > now.as_millis() {
                        offer(at);
                    }
                }
            }
        }
        earliest.map(Timestamp::new)
    }

    /// How many letters of the title's name are lit at the clock; 13 or more when
    /// every letter is (animation off, `NO_COLOR`, a cancellation, or no clock).
    #[must_use]
    pub fn title_letters_lit(&self) -> usize {
        let c = &self.cosmetics;
        match (
            self.animation,
            c.monochrome,
            c.title_cancelled,
            c.title_from,
            self.clock,
        ) {
            (Animation::On, false, false, Some(from), Some(now)) => {
                let elapsed = now.as_millis().saturating_sub(from.as_millis()).max(0);
                usize::try_from(elapsed / TITLE_LETTER_MILLIS + 1).unwrap_or(usize::MAX)
            }
            _ => usize::MAX,
        }
    }

    /// Whether the frame clock must run for any cosmetic motion this frame draws: an effect on a
    /// drawn Card (or a live departure), and the title's letters while one is unlit — none of them
    /// under `NO_COLOR`, which draws no colour change.
    pub(super) fn cosmetics_animate(&self, rows: &[Row]) -> bool {
        if !self.immersive() {
            return false;
        }
        let c = &self.cosmetics;
        let effects = !c.monochrome
            && c.effects.iter().any(|(card, effect)| {
                // Alive until it ends, even before its start instant: the frame clock is for
                // what is yet to be drawn.
                self.clock.is_some_and(|now| {
                    now.as_millis() < effect.from.as_millis() + effect.kind.millis()
                }) && (!effect.departing.is_empty()
                    || rows.iter().filter_map(Row::card).any(|row| row == card))
            });
        let letters = self.waiting_for_first_snapshot
            && !c.monochrome
            && !c.title_cancelled
            && c.title_from.is_some()
            && c.title_blocks_drawn != Some(false)
            && self.title_letters_lit() < TITLE_LETTERS;
        // The bar's fade rides the frame clock — fifteen 100 ms frames — while its slot is drawn.
        let fade = !c.monochrome
            && c.bar_fade.as_ref().is_some_and(|fade| {
                c.drawn_bar.contains(&fade.slot)
                    && fade.from.is_none_or(|from| {
                        self.clock
                            .is_some_and(|now| now.as_millis() < from.as_millis() + BAR_FADE_MILLIS)
                    })
            });
        effects || letters || fade
    }

    /// Whether the last settled frame placed the `NEEDS YOU` header; `None` before any settle.
    pub(super) const fn header_evidence(&self) -> Option<bool> {
        if self.cosmetics.settled {
            Some(self.cosmetics.needs_you_header_drawn)
        } else {
            None
        }
    }

    /// Whether the last settled frame placed a row of `card`; `None` before any settle.
    pub(super) fn drawn_evidence(&self, card: &CardId) -> Option<bool> {
        self.cosmetics
            .settled
            .then(|| self.cosmetics.drawn_cards.contains_key(card))
    }

    // ---- the Spell bar's fade (ADR-0058) ------------------------------------------------------

    /// Starts the fade of the cast slot when the commit of history reports the cast accepted
    /// ([`Self::settle_spellbook_cast`]'s `Spawned`): only with a `Step` footer whose Spell has a key, the
    /// motion gate open, and the last settled frame having drawn a castable slot for that key. Pending
    /// until the next settled frame stamps its start. One at a time: a new fade replaces an old one.
    pub(super) fn start_bar_fade(&mut self) {
        let crate::spellbook::SpellFooter::Step { mark, .. } = &self.spell_footer else {
            return;
        };
        let Some(key) = mark.key else {
            return;
        };
        if !self.immersive() || !self.motion_open() {
            return;
        }
        if let Some(slot) = self
            .cosmetics
            .drawn_bar
            .iter()
            .find(|slot| slot.key == key && matches!(slot.kind, BarSlotKind::Castable { .. }))
            .cloned()
        {
            self.cosmetics.bar_fade = Some(BarFade { slot, from: None });
        }
    }

    /// Ends any fade, a pending one included (arming a slot, an overlay, Rule C).
    pub(super) fn clear_bar_fade(&mut self) {
        self.cosmetics.bar_fade = None;
    }

    /// Ends the fade of a slot the installed catalog no longer makes.
    pub(super) fn drop_bar_fade_unless(&mut self, slots: &[BarSlot]) {
        if self
            .cosmetics
            .bar_fade
            .as_ref()
            .is_some_and(|fade| !slots.contains(&fade.slot))
        {
            self.cosmetics.bar_fade = None;
        }
    }

    /// The fade level, percent, of `slot` at the clock: `Some` only while the fade of exactly this slot
    /// lives (a pending one reads 100: its start is stamped by the frame about to show it).
    #[must_use]
    pub fn bar_fade_of(&self, slot: &BarSlot) -> Option<u8> {
        let fade = self
            .cosmetics
            .bar_fade
            .as_ref()
            .filter(|fade| &fade.slot == slot)?;
        match (fade.from, self.clock) {
            (None, _) => Some(100),
            (Some(from), Some(now)) => bar_fade_level(now.as_millis() - from.as_millis()),
            (Some(_), None) => None,
        }
    }

    // ---- flashes ------------------------------------------------------------------------------

    /// Records what a creation or a removal turned out to be (ADR-0054): in immersive a
    /// second slot that ranks as Progress above armed guidance and an ordinary flash, which an
    /// ordinary [`Self::report`] neither replaces nor is replaced by; in plain it *is* `report`.
    pub fn report_progress(&mut self, outcome: ActionOutcome) {
        if self.immersive() {
            self.cosmetics.progress_flash = Some(self.flash_of(outcome));
        } else {
            self.report(outcome);
        }
    }

    /// The progress report up now, if any.
    #[must_use]
    pub const fn progress_flash(&self) -> Option<&Flash> {
        self.cosmetics.progress_flash.as_ref()
    }

    /// Retires every flash — the ordinary one and the progress one — wherever a flash retires.
    pub(super) fn clear_flashes(&mut self) {
        self.flash = None;
        self.cosmetics.progress_flash = None;
    }

    /// Ends the title: the first snapshot was accepted, so the letters' state goes with it.
    pub(super) const fn end_title(&mut self) {
        self.cosmetics.title_from = None;
        self.cosmetics.title_cancelled = false;
        self.cosmetics.title_blocks_drawn = None;
    }
}

/// The saying a bout takes, by the rotation of ADR-0054: the first eligible whose order key is
/// after `last` (cyclically), the first of all when none is; `None` with none eligible.
fn pick_saying(
    sayings: &[(Saying, (u8, u32))],
    last: Option<(u8, u32)>,
) -> Option<(Saying, (u8, u32))> {
    let first = sayings.first()?;
    let after = last.and_then(|last| sayings.iter().find(|(_, key)| *key > last));
    Some(after.unwrap_or(first).clone())
}
