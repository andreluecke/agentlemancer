//! The friendly necromancer in the list's empty bottom-left corner (`ADR-0054`): its
//! room, its art, its speech bubble and what it may say.
//!
//! It is drawn only where no row is and never over one; it has no hit zone. Outside a bout, and
//! always with animation off, it rests. Every saying is a fact the model already holds — nothing
//! is invented — and is taken back, not replaced, when it stops being true.

use std::collections::BTreeSet;

use agentlemancer_core::domain::{Card, CardId, CardState};
use agentlemancer_core::github::{PrAnswer, PrFacts, PrState};
use agentlemancer_core::ledger::words::usd;
use agentlemancer_core::ledger::{Fact, LedgerShown, Usd};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::cockpit::ListLayout;
use super::immersive::{half_block, pixel_colour};
use super::{armed_chamber_label, inert, is_own_folder, reason_word, truncate_in, wrap_words};
use crate::animation::{Pose, Saying};
use crate::state::UiState;
use crate::theme::{GlyphTier, Motion, RoleName, Structure, state_label_in};
use crate::view::UiView;

/// The sprite's box: 14 cells wide, 7 lines tall (the toy's 14 × 14 pixels as half blocks).
const SPRITE_WIDTH: u16 = 14;
const SPRITE_HEIGHT: u16 = 7;

/// The least list width that has room for the sprite (and one clear column each side of it).
const SPRITE_MIN_LIST: u16 = 16;

/// The widest the speech bubble is.
const BUBBLE_MAX: u16 = 30;

/// The narrowest bubble that holds anything.
const BUBBLE_MIN: u16 = 12;

/// The most text lines a bubble holds; more and the sprite is drawn alone.
const BUBBLE_LINES: usize = 5;

/// The toy's `MASCOT_ART`: `h`/`H` hood, `k` face, `e` eyes
/// (row 4, swapped per pose), `w` smile, `r` robe trim, `b` staff, `s` hand, `o` the orb.
const ART: [&str; 14] = [
    ".....hhhh..oo.",
    "....hHHHHh.oo.",
    "...hHHHHHHh.b.",
    "...hHkkkkHh.b.",
    "...hkekkekh.b.",
    "...hkkwwkkh.b.",
    "....hkkkkh..b.",
    "...rhhhhhhr.b.",
    "..rHHhHHhHHrb.",
    "..rHHhHHhHHsb.",
    ".rHHHhHHhHHHb.",
    ".rHHHhHHhHHHb.",
    "rHHHHhHHhHHHHr",
    "rrrrrrrrrrrrrr",
];

/// Row 4 (the eyes) per pose.
const fn eyes(pose: Pose) -> &'static str {
    match pose {
        Pose::LookAside => "...hkkekkeh.b.",
        Pose::Blink => "...hkkkkkkh.b.",
        Pose::Rest | Pose::OrbLow | Pose::OrbHigh => "...hkekkekh.b.",
    }
}

/// The ascii sprite's five lines, drawn at lines 2–6 of the box; the eyes line is the second.
const fn ascii_lines(pose: Pose) -> [&'static str; 5] {
    let eyes = match pose {
        Pose::LookAside => "  ( oo) |",
        Pose::Blink => "  (- -) |",
        Pose::Rest | Pose::OrbLow | Pose::OrbHigh => "  (o o) |",
    };
    ["   ___  *", eyes, "  ( - ) |", "  /| |\\ |", " /_|_|_\\|"]
}

/// Where the sprite is drawn: the list column's empty bottom-left corner, `None` when it does not
/// fit — the list is under 16 columns wide, or a row, the header count or the `… n more` line uses
/// the room (the sprite is never over a row and keeps one clear line above it).
#[must_use]
pub(crate) fn mascot_room(list: &ListLayout) -> Option<Rect> {
    let area = list.area;
    if area.width < SPRITE_MIN_LIST || area.height == 0 {
        return None;
    }
    let bottom = area.y.saturating_add(area.height);
    let mut free_from = list.rows_area.y;
    if list.empty {
        free_from = free_from.max(area.y.saturating_add(2));
    }
    for placed in &list.placed {
        free_from = free_from.max(placed.y.saturating_add(placed.lines));
    }
    if let Some(more) = &list.more {
        free_from = free_from.max(more.y.saturating_add(1));
    }
    (free_from.saturating_add(1 + SPRITE_HEIGHT) <= bottom).then(|| {
        Rect::new(
            area.x.saturating_add(1),
            bottom - SPRITE_HEIGHT,
            SPRITE_WIDTH,
            SPRITE_HEIGHT,
        )
    })
}

/// The speech bubble's box beside the sprite's head for `words`: `bw = min(list width − 17, 30)`
/// cells wide, the words wrapped to `bw − 2` and at most five lines of them between two rules —
/// `None` where it does not fit (the sprite alone then). One pure function the draw and the settle
/// share.
#[must_use]
pub(crate) fn bubble_box(list: &ListLayout, words: &str) -> Option<Rect> {
    let sprite = mascot_room(list)?;
    let width = list.area.width.saturating_sub(17).min(BUBBLE_MAX);
    if width < BUBBLE_MIN {
        return None;
    }
    let lines = wrap_words(words, width - 2);
    if lines.len() > BUBBLE_LINES {
        return None;
    }
    let height = u16::try_from(lines.len()).ok()?.saturating_add(2);
    Some(Rect::new(sprite.x + 15, sprite.y, width, height))
}

/// Draws the sprite and, in a bout's speech window, its bubble. A no-op where there is no room.
pub(super) fn draw_mascot(buf: &mut Buffer, ui: &UiState, list: &ListLayout) {
    let Some(sprite) = mascot_room(list) else {
        return;
    };
    // Under NO_COLOR the half-block poses and the orb's blend differ by colour only
    // (`LookClass::Flat`): the sprite rests, so what is drawn is what the schedule says.
    let ascii = ui.design().glyphs().tier() == GlyphTier::Ascii;
    let pose = if ui.monochrome() && !ascii {
        Pose::Rest
    } else {
        ui.bout_pose().unwrap_or(Pose::Rest)
    };
    let theme = ui.design().theme();
    if ascii {
        let dim = Style::default().fg(theme.color(RoleName::TextDim));
        for (offset, text) in ascii_lines(pose).into_iter().enumerate() {
            let y = sprite.y + 2 + u16::try_from(offset).unwrap_or(0);
            buf.set_string(sprite.x, y, text, dim);
        }
        // The orb: a facet-coloured `*`, bold and lit at its highest.
        let orb = if pose == Pose::OrbHigh {
            Style::default()
                .fg(theme.color(RoleName::TextSelected))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.color(RoleName::RoleFacet))
        };
        buf.set_string(sprite.x + 8, sprite.y + 2, "*", orb);
    } else {
        draw_sprite(buf, ui, sprite.x, sprite.y, pose);
    }
    if let Some(saying) = ui.saying() {
        draw_bubble(buf, ui, list, &saying.words_in(ascii));
    }
}

/// Draws the half-block sprite (the unicode and nerdfont tiers) in `pose` with its top-left cell at
/// (`x`, `y`): 14 cells by 7 lines, a blank pixel pair leaving its cell as it was. The mascot and
/// the title screen draw it alike (ADR-0054, ruling I36).
///
/// Under `NO_COLOR` every colour is dropped, so a pixel can only be drawn or not: the face (`k`)
/// is left out — a hole in the hood — and the eyes and the smile drawn inside it, so the
/// silhouette keeps a face (ruling I37). Every other pixel is drawn as it is in colour.
pub(super) fn draw_sprite(buf: &mut Buffer, ui: &UiState, x: u16, y: u16, pose: Pose) {
    let theme = ui.design().theme();
    let monochrome = ui.monochrome();
    let orb_blend = match pose {
        Pose::OrbLow => 0.5,
        Pose::OrbHigh => 1.0,
        Pose::Rest | Pose::LookAside | Pose::Blink => 0.0,
    };
    let colour = |pixel: u8| {
        let rgb = |role: RoleName| theme.rgb(role);
        let base = rgb(RoleName::SurfaceBase);
        match pixel {
            b'k' if monochrome => None,
            b'o' => Some(
                rgb(RoleName::RoleFacet)
                    .blend(rgb(RoleName::TextSelected), orb_blend)
                    .color(),
            ),
            b'e' => Some(rgb(RoleName::RoleFacet).color()),
            b'w' => Some(rgb(RoleName::TextSecondary).blend(base, 0.2).color()),
            b's' => Some(rgb(RoleName::TextPrimary).color()),
            other => pixel_colour(theme, other, CardState::Idle),
        }
    };
    for line in 0..7_usize {
        let top = if 2 * line == 4 {
            eyes(pose)
        } else {
            ART[2 * line]
        };
        let bottom = ART[2 * line + 1];
        for (column, (upper, lower)) in top.bytes().zip(bottom.bytes()).enumerate() {
            let span = half_block(colour(upper), colour(lower));
            let Ok(column) = u16::try_from(column) else {
                continue;
            };
            if span.content.trim().is_empty() {
                continue;
            }
            buf.set_string(
                x + column,
                y + u16::try_from(line).unwrap_or(0),
                span.content.as_ref(),
                span.style,
            );
        }
    }
}

/// The bubble: a rule above and below, the words between, the pointer at the sprite's head.
fn draw_bubble(buf: &mut Buffer, ui: &UiState, list: &ListLayout, words: &str) {
    let Some(rect) = bubble_box(list, words) else {
        return;
    };
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let rule = glyphs
        .structure(Structure::Divider)
        .repeat(usize::from(rect.width));
    let edge = Style::default().fg(theme.color(RoleName::TextSecondary));
    buf.set_string(rect.x, rect.y, &rule, edge);
    buf.set_string(rect.x, rect.y + rect.height - 1, &rule, edge);
    buf.set_string(rect.x - 1, rect.y + 1, glyphs.motion(Motion::Pointer), edge);
    let text = Style::default().fg(theme.color(RoleName::TextPrimary));
    for (offset, line) in wrap_words(words, rect.width - 2).into_iter().enumerate() {
        let y = rect.y + 1 + u16::try_from(offset).unwrap_or(0);
        buf.set_string(rect.x + 1, y, line, text);
    }
}

/// Every saying that is true of the tracked world, each with its rotation key `(order, index)`
/// (ADR-0054), in key order.
#[must_use]
pub(crate) fn eligible_sayings(view: &UiView<'_>, ui: &UiState) -> Vec<(Saying, (u8, u32))> {
    let glyphs = ui.design().glyphs();
    let cards = &view.derived.cards;
    let in_state = |state: CardState| cards.iter().filter(|card| card.state == state).count();
    let (waiting, done, busy) = (
        in_state(CardState::Waiting),
        in_state(CardState::Done),
        in_state(CardState::Busy),
    );
    let mut out: Vec<Saying> = Vec::new();
    if waiting == 1 {
        if let Some(card) = cards.iter().find(|card| card.state == CardState::Waiting)
            && let Some(cause) = cause_word(card, ui)
        {
            out.push(Saying::Awaits {
                title: truncate_in(&super::card_title(card), 24, glyphs),
                cause,
            });
        }
    } else if waiting >= 2 {
        out.push(Saying::AwaitCount(waiting));
    }
    if done >= 1 {
        out.push(Saying::DoneCount(done));
    }
    if busy >= 1 {
        out.push(Saying::AtWork(busy));
    }
    for crypt in &view.derived.crypts {
        for chamber in &crypt.chambers {
            if is_own_folder(chamber) {
                continue;
            }
            if let PrAnswer::Known {
                value: PrFacts::PullRequest(pr),
                ..
            } = view.cockpit.github().answer(&crypt.id, chamber)
                && matches!(pr.state, PrState::Merged { .. })
            {
                out.push(Saying::Merged {
                    worktree: armed_chamber_label(glyphs, crypt, chamber),
                });
            }
        }
    }
    if let Some(spent) = party_spend(view) {
        out.push(Saying::PartySpent { amount: spent });
    }
    if waiting + done + busy == 0 {
        out.push(Saying::AllQuiet);
    }
    out.push(Saying::RestEyes);
    out.push(Saying::LostKey);
    let mut keyed: Vec<(Saying, (u8, u32))> = Vec::with_capacity(out.len());
    let mut merged_index = 0_u32;
    for saying in out {
        let index = if matches!(saying, Saying::Merged { .. }) {
            merged_index += 1;
            merged_index - 1
        } else {
            0
        };
        let key = saying.order(index);
        keyed.push((saying, key));
    }
    keyed.sort_by_key(|(_, key)| *key);
    keyed
}

/// The word a Waiting Card's reason has beyond its state: its cause, never a guess.
fn cause_word(card: &Card, ui: &UiState) -> Option<String> {
    let words = ui.words();
    let reason = reason_word(card, words);
    (reason != state_label_in(card.state, words)).then(|| inert(&reason))
}

/// The party's spend in words — only when every member is known: the tracked Sessions united with
/// every Card the list lists, once each, each with a current reading whose cost is exact or
/// estimated; an incomplete or empty party, or an overflow, says nothing of money.
fn party_spend(view: &UiView<'_>) -> Option<String> {
    let mut members: BTreeSet<CardId> = view.tracking.tracked();
    members.extend(view.derived.cards.iter().map(|card| card.id.clone()));
    if members.is_empty() {
        return None;
    }
    let mut sum = Usd::from_nanos(0);
    let mut estimated = false;
    for member in &members {
        let LedgerShown::Read { reading, .. } = view.cockpit.ledger().shown(member) else {
            return None;
        };
        let amount = match &reading.facts.cost.fact {
            Fact::Exact(amount) => *amount,
            Fact::Estimated(amount) => {
                estimated = true;
                *amount
            }
            Fact::Assumed(_)
            | Fact::Partial(_)
            | Fact::Unknown(_)
            | Fact::Pending
            | Fact::Stale
            | Fact::NotApplicable
            | Fact::NotYetObserved => return None,
        };
        sum = sum.checked_add(amount)?;
    }
    Some(format!("{}{}", if estimated { "~" } else { "" }, usd(sum)))
}
