//! The Spell bar in the footer (Arc 22 slice 4, ADR-0058's amendment): the footer plan that
//! reserves the bar's rows as the footer's last, and the paint of the bar's slots. The geometry, the
//! words and the slots are [`crate::spell_bar`]'s; the plan this module composes is the one value paint
//! and hit-testing both read ([`super::FooterPlan::bar`]).
//!
//! **The roles live here and nowhere else** ([`BAR_ROLES`]): the operator's C5 pick of
//! existing semantic roles. A different pick is a change of this one constant.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::{
    CapWords, FOOTER_HINT, FOOTER_HINT_ASCII, FOOTER_MAX_LINES, FooterPlan, HINT_CAPS,
    TIP_MIN_WIDTH, armed_clause_shown, cap_ranges, eligible_tips, footer_clauses, truncate_in,
    wrap_footer_message_to, wrap_words,
};
use crate::spell_bar::{
    BAR_GAP, BarForm, BarSlot, MIN_CONTENT_ROWS, SpellBar, armed_lines, bar_slots, compact_cells,
    hotbar_bottom, hotbar_top, place_bar,
};
use crate::state::{Overlay, UiState};
use crate::theme::{GlyphTier, Motion, RoleName, Structure};
use crate::view::UiView;

/// The semantic roles each drawn state of a Bar slot uses (the operator's C5 pre-check
/// pick "Set A"). Existing roles only: no new role, no new config key.
struct BarRoles {
    /// An idle castable slot's background (the keycap's own pair).
    idle_bg: RoleName,
    /// The text on every filled slot.
    fill_fg: RoleName,
    /// The armed slot's background.
    armed_bg: RoleName,
    /// What the cast slot's flash fades *from*: `role.confirm`, the theme files' alias of `state.idle`.
    fade_from: RoleName,
    /// A disabled slot's text (no background).
    disabled_fg: RoleName,
    /// The `!` of a disabled slot: `role.alert`, the theme files' alias of `role.danger`.
    disabled_mark: RoleName,
    /// `+N`'s text (no background).
    overflow_fg: RoleName,
}

/// The one place the roles of the bar are chosen.
const BAR_ROLES: BarRoles = BarRoles {
    idle_bg: RoleName::TextDim,
    fill_fg: RoleName::TextInverse,
    armed_bg: RoleName::RoleMatch,
    fade_from: RoleName::StateIdle,
    disabled_fg: RoleName::TextDim,
    disabled_mark: RoleName::RoleDanger,
    overflow_fg: RoleName::TextDim,
};

/// The immersive footer with the Spell bar, or `None` when no bar is drawn: not immersive, below 80
/// columns, an overlay open, the title screen up, no slot, or no room (ADR-0058).
///
/// The bar's rows are the footer's **last**; the left column is the frame minus the bar, its gap and the
/// margin, and keeps the immersive stack in today's order with the keycap line always last and a tip
/// above it when that line would otherwise stand alone. While a Spell is armed the armed block
/// follows the clauses.
pub(super) fn spell_bar_plan(
    view: &UiView<'_>,
    ui: &UiState,
    width: u16,
    rows: Option<u16>,
    bare: bool,
) -> Option<FooterPlan> {
    let open = bare || matches!(ui.overlay(), Overlay::None);
    if !open || ui.waiting_for_first_snapshot() {
        return None;
    }
    let widest = BarForm::at(width)?;
    let slots = bar_slots(ui.spell_catalog()?);
    if slots.is_empty() {
        return None;
    }
    let forms: &[BarForm] = match widest {
        BarForm::Compact => &[BarForm::Compact],
        BarForm::Hotbar { .. } => &[widest, BarForm::Compact],
    };
    for &form in forms {
        let left = place_bar(&slots, form, width, 0)
            .area
            .x
            .saturating_sub(BAR_GAP);
        let at_rest = Stack::of(view, ui, left, width, bare, None);
        let height = u16::try_from(at_rest.lines.len())
            .unwrap_or(u16::MAX)
            .max(form.rows());
        let max_footer = rows.map(|rows| rows.saturating_sub(MIN_CONTENT_ROWS));
        if rows.is_some_and(|rows| rows.saturating_sub(height) < MIN_CONTENT_ROWS) {
            continue;
        }
        let bar = place_bar(&slots, form, width, 0);
        let armed = ui
            .spell_arming()
            .filter(|_| matches!(ui.overlay(), Overlay::None))
            .map(|arming| &arming.slot)
            .filter(|slot| bar.slots.iter().any(|placed| &placed.slot == *slot));
        let (stack, height) = match armed {
            Some(slot) => {
                let stack = Stack::of(
                    view,
                    ui,
                    left,
                    width,
                    bare,
                    Some((slot, max_footer.unwrap_or(u16::MAX / 4), form.rows())),
                );
                let height = stack.height;
                (stack, height)
            }
            None => (at_rest, height),
        };
        let mut lines = stack.lines;
        let mut caps = stack.caps;
        while lines.len() < usize::from(height) {
            lines.insert(0, String::new());
            caps.insert(0, Vec::new());
        }
        let placed = place_bar(&slots, form, width, height.saturating_sub(1));
        return Some(FooterPlan {
            lines,
            caps,
            left,
            bar: Some(placed),
        });
    }
    None
}

/// One clause's wrapped lines and the cells of its keycaps, line by line.
type ClauseLines = (Vec<String>, Vec<Vec<std::ops::Range<u16>>>);

/// The left column's lines with the keycap line reserved last.
struct Stack {
    lines: Vec<String>,
    caps: Vec<Vec<std::ops::Range<u16>>>,
    /// The footer's height: the lines, or — armed — what rule 2a grants.
    height: u16,
}

impl Stack {
    /// The stack at `left` cells. `armed` is the armed slot with the footer-height ceiling and the
    /// bar's rows, which together size the armed block and the footer.
    fn of(
        view: &UiView<'_>,
        ui: &UiState,
        left: u16,
        width: u16,
        bare: bool,
        armed: Option<(&BarSlot, u16, u16)>,
    ) -> Self {
        let glyphs = ui.design().glyphs();
        let ascii = glyphs.tier() == GlyphTier::Ascii;
        let clauses = footer_clauses(view, ui);
        let flash_last = usize::from(ui.flash().is_some());
        let spell = if armed_clause_shown(ui) {
            None
        } else {
            crate::spellbook::spell_footer_line(ui.spell_footer(), ui.words(), glyphs, left)
        };
        let clause_count = clauses.len();
        let budget = usize::from(FOOTER_MAX_LINES)
            .saturating_sub(usize::from(spell.is_some()) + 1)
            .max(clause_count);
        let mut spare = budget - clause_count;
        let mut stacked: Vec<ClauseLines> = vec![(Vec::new(), Vec::new()); clause_count];
        for index in (0..clause_count).rev() {
            let room = 1 + spare;
            let wrapped = wrap_footer_message_to(
                &clauses[index].0,
                left,
                u16::try_from(room).unwrap_or(FOOTER_MAX_LINES),
            );
            let compact = wrap_words(&clauses[index].0.full, left).len() > room;
            spare = spare.saturating_sub(wrapped.len().saturating_sub(1));
            let caps = cap_ranges(&wrapped, clauses[index].1, compact);
            stacked[index] = (wrapped, caps);
        }
        let ordinary: usize = stacked.iter().map(|(lines, _)| lines.len()).sum();
        let l0 = ordinary + usize::from(spell.is_some());
        let mut lines: Vec<String> = Vec::new();
        let mut caps: Vec<Vec<std::ops::Range<u16>>> = Vec::new();
        let mut block_rows = 0_usize;
        let insert_at = clause_count - flash_last;
        let mut block: Vec<String> = Vec::new();
        let mut height = 0_u16;
        if let Some((slot, max_footer, bar_rows)) = armed {
            let l0_rows = u16::try_from(l0).unwrap_or(u16::MAX);
            let granted = max_footer.saturating_sub(l0_rows).clamp(1, 2);
            block = armed_lines(slot, glyphs, left, granted);
            block_rows = block.len();
            let wanted = u16::try_from(l0 + block_rows + 1).unwrap_or(u16::MAX);
            height = max_footer.min(bar_rows.max(wanted));
        }
        for (index, (clause_lines, clause_caps)) in stacked.into_iter().enumerate() {
            if index == insert_at {
                caps.extend(block.iter().map(|_| Vec::new()));
                lines.append(&mut block);
            }
            lines.extend(clause_lines);
            caps.extend(clause_caps);
        }
        if insert_at == clause_count {
            caps.extend(block.iter().map(|_| Vec::new()));
            lines.append(&mut block);
        }
        if let Some(spell) = spell {
            lines.push(spell);
            caps.push(Vec::new());
        }
        let hint = if ascii {
            FOOTER_HINT_ASCII
        } else {
            FOOTER_HINT
        };
        let keys = match armed {
            // The keycap line follows the block only when a row is left (rule 2a, D-15).
            Some(_) => l0 + block_rows < usize::from(height),
            None => true,
        };
        if keys {
            if armed.is_none()
                && lines.is_empty()
                && width >= TIP_MIN_WIDTH
                && (bare || matches!(ui.overlay(), Overlay::None))
            {
                let tips = eligible_tips(view, ui);
                if !tips.is_empty() {
                    let tip = tips[usize::try_from(ui.tip_turns()).unwrap_or(0) % tips.len()];
                    let text = format!("{} tip: {}", glyphs.motion(Motion::Tip), tip.words());
                    lines.push(truncate_in(&text, left, glyphs));
                    caps.push(Vec::new());
                }
            }
            caps.extend(cap_ranges(
                &[hint.to_owned()],
                CapWords::FromStart(HINT_CAPS),
                false,
            ));
            lines.push(hint.to_owned());
        }
        if armed.is_none() {
            height = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        }
        Self {
            lines,
            caps,
            height,
        }
    }
}

// ---- paint -----------------------------------------------------------------------------------------

/// Draws the bar's slots and `+N` into `buf` at their placed cells (ADR-0058).
pub(super) fn draw_spell_bar(buf: &mut Buffer, ui: &UiState, bar: &SpellBar) {
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let mono = ui.monochrome();
    let armed = ui.spell_arming().map(|arming| &arming.slot);
    let color = |role: RoleName| theme.color(role);
    for placed in &bar.slots {
        let zone = placed.zone;
        let slot = &placed.slot;
        let is_armed = armed == Some(slot);
        let fade = if is_armed { None } else { ui.bar_fade_of(slot) };
        let disabled = slot.disabled();
        // The slot's own style: a filled cap, or none for a disabled slot that is not armed or fading.
        let filled = is_armed || fade.is_some() || !disabled;
        let mut style = Style::default();
        if filled {
            let bg = if is_armed {
                color(BAR_ROLES.armed_bg)
            } else if let Some(level) = fade {
                theme
                    .rgb(BAR_ROLES.idle_bg)
                    .blend(theme.rgb(BAR_ROLES.fade_from), f64::from(level) / 100.0)
                    .color()
            } else {
                color(BAR_ROLES.idle_bg)
            };
            style = Style::default().fg(color(BAR_ROLES.fill_fg)).bg(bg);
            if is_armed || fade.is_some() {
                style = style.add_modifier(Modifier::BOLD);
            }
        } else {
            style = style.fg(color(BAR_ROLES.disabled_fg));
        }
        for row in 0..zone.height {
            buf.set_string(
                zone.x,
                zone.y + row,
                " ".repeat(usize::from(zone.width)),
                style,
            );
        }
        match bar.form {
            BarForm::Compact => {
                buf.set_string(zone.x, zone.y, compact_cells(slot, glyphs), style);
            }
            BarForm::Hotbar { cells } => {
                buf.set_string(zone.x, zone.y, hotbar_top(slot, glyphs), style);
                buf.set_string(
                    zone.x,
                    zone.y + 1,
                    hotbar_bottom(slot, cells, glyphs),
                    style,
                );
            }
        }
        // The key cell: bold on an idle cap in colour; NO_COLOR draws no attribute on an idle slot.
        let key_x = match bar.form {
            BarForm::Compact => zone.x,
            BarForm::Hotbar { .. } => zone.x + 1,
        };
        if filled && !is_armed && fade.is_none() && !mono {
            buf.set_style(
                Rect::new(key_x, zone.y, 1, 1),
                style.add_modifier(Modifier::BOLD),
            );
        }
        if disabled && !is_armed && fade.is_none() {
            let mark_x = match bar.form {
                BarForm::Compact => zone.x + 1,
                BarForm::Hotbar { .. } => zone.x + 3,
            };
            buf.set_style(
                Rect::new(mark_x, zone.y, 1, 1),
                Style::default().fg(color(BAR_ROLES.disabled_mark)),
            );
        }
        if mono {
            if let Some(_level) = fade {
                buf.set_style(zone, Style::default().add_modifier(Modifier::BOLD));
            }
            if is_armed {
                buf.set_style(zone, Style::default().add_modifier(Modifier::BOLD));
                // The Card's armed mark replaces the slot's first cell (D-19): nothing shifts.
                buf.set_string(
                    zone.x,
                    zone.y,
                    glyphs.structure(Structure::Armed),
                    style.add_modifier(Modifier::BOLD),
                );
            }
        }
    }
    if let Some(overflow) = &bar.overflow {
        let style = Style::default().fg(color(BAR_ROLES.overflow_fg));
        buf.set_string(
            overflow.zone.x,
            overflow.zone.y,
            format!("+{}", overflow.hidden),
            style,
        );
    }
}
