//! The six own-row effects, painted (`ADR-0054`): style over the cells a Card's rows
//! already drew — never a glyph on a live row, never a row, hit or selection of its own.
//!
//! Each cell's foreground moves toward the kind's accent by the effect's level, and the cell turns
//! bold while the effect brightens. Under `NO_COLOR` only the bold is drawn (the blend would be
//! bytes that look like nothing). A Bury's departure paints the tier's `departing` glyph over the
//! rectangles its row left, wherever no row of the frame stands.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

use super::cockpit::FrameLayout;
use crate::animation::EffectKind;
use crate::state::UiState;
use crate::theme::roles::Rgb;
use crate::theme::{Motion, RoleName};

/// The role an effect brightens its cells toward.
const fn accent(kind: EffectKind) -> RoleName {
    match kind {
        EffectKind::Summon | EffectKind::Resurrect => RoleName::TextSelected,
        EffectKind::Slay => RoleName::RoleDanger,
        EffectKind::Bury => RoleName::StateDead,
        EffectKind::NeedsYou => RoleName::StateWaiting,
        EffectKind::Done => RoleName::StateDone,
    }
}

/// Paints every running effect over the frame just drawn into `buf`.
pub(super) fn paint_effects(buf: &mut Buffer, ui: &UiState, layout: &FrameLayout) {
    let theme = ui.design().theme();
    let list = &layout.list;
    let monochrome = ui.monochrome();
    for placed in &list.placed {
        let Some(card) = placed.row.card() else {
            continue;
        };
        let Some((kind, level, rising)) = ui.live_effect(card) else {
            continue;
        };
        let target = theme.rgb(accent(kind));
        let primary = theme.rgb(RoleName::TextPrimary);
        for y in placed.y..placed.y.saturating_add(placed.lines) {
            for x in list.area.x..list.area.x.saturating_add(list.area.width) {
                let Some(cell) = buf.cell_mut((x, y)) else {
                    continue;
                };
                if !monochrome {
                    let base = match cell.fg {
                        Color::Rgb(red, green, blue) => Rgb::new(red, green, blue),
                        _ => primary,
                    };
                    cell.set_fg(base.blend(target, f64::from(level) / 100.0).color());
                }
                if rising {
                    cell.modifier.insert(Modifier::BOLD);
                }
            }
        }
    }
    let glyph = ui.design().glyphs().motion(Motion::Departing);
    let base = theme.rgb(RoleName::SurfaceBase);
    let dead = theme.rgb(RoleName::StateDead);
    for (rects, level) in ui.departures() {
        let colour = if monochrome {
            dead
        } else {
            base.blend(dead, f64::from(level) / 100.0)
        };
        for rect in rects {
            for y in rect.y..rect.y.saturating_add(rect.height) {
                for x in rect.x..rect.x.saturating_add(rect.width) {
                    let covered = list.placed.iter().any(|placed| {
                        Rect::new(list.area.x, placed.y, list.area.width, placed.lines)
                            .contains((x, y).into())
                    });
                    if covered {
                        continue;
                    }
                    if let Some(cell) = buf.cell_mut((x, y)) {
                        cell.set_symbol(glyph).set_fg(colour.color());
                    }
                }
            }
        }
    }
}
