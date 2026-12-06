//! The first-gather title screen (`ADR-0054`): drawn instead of the list and the
//! detail pane while the immersive presentation awaits its first accepted gather.
//!
//! Top to bottom, centred, each block drawn only when the whole block fits the content: the
//! necromancer (the mascot's coloured sprite, two blank lines under it — ruling I36), the name in
//! the toy's block letters (one letter lights per frame, the newest flaring), the tagline, a
//! blank line and `Waiting for the first observation`, and — when an observation scope's notice is
//! present — `Observation failed: <summary>`. No percentage, stage or lane line is invented: the
//! first gather is one indivisible value.

use agentlemancer_core::domain::InertText;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::mascot::draw_sprite;
use super::{truncate_in, wrap_words};
use crate::animation::Pose;
use crate::notice::NoticeScope;
use crate::state::{Overlay, TITLE_LETTERS, UiState};
use crate::theme::{GlyphTier, RoleName};
use crate::view::UiView;

/// What the screen says it is waiting for.
const WAIT: &str = "Waiting for the first observation";

/// The tagline under the name.
const TAGLINE: &str = "the friendly necromancer";

/// The name in the one-line spelling.
const NAME: &str = "agentlemancer";

/// The toy's block letters: each letter's two rows.
const GLYPHS: [(char, [&str; 2]); 9] = [
    ('a', ["▄▀█", "█▀█"]),
    ('g', ["█▀▀", "█▄█"]),
    ('e', ["█▀▀", "██▄"]),
    ('n', ["█▄ █", "█ ▀█"]),
    ('t', ["▀█▀", " █ "]),
    ('l', ["█  ", "█▄▄"]),
    ('m', ["█▀▄▀█", "█ ▀ █"]),
    ('c', ["█▀▀", "█▄▄"]),
    ('r', ["█▀█", "█▀▄"]),
];

/// The blank lines between the necromancer and the name (ruling I36): the art stands apart from the
/// letters rather than on them.
const ART_GAP: u16 = 2;

/// The necromancer in the ascii tier: the toy's five lines.
const ASCII_ART: [&str; 5] = [
    "   ___  *",
    "  (o o) |",
    "  ( - ) |",
    "  /| |\\ |",
    " /_|_|_\\|",
];

/// Whether the name is drawn in block letters in a `width`-cell content area: the unicode and
/// nerdfont tiers from 30 cells (two words below 60, one line from 60).
#[must_use]
pub(crate) fn title_has_block_letters(ui: &UiState, width: u16) -> bool {
    ui.design().glyphs().tier() != GlyphTier::Ascii && width >= 30
}

/// One word in block letters: its two rows and the letter each cell belongs to.
struct Word {
    rows: [String; 2],
    /// The letter (0-based, across the whole name) of each cell column, `None` for a gap.
    letters: Vec<Option<usize>>,
}

fn big(word: &str, first_letter: usize) -> Word {
    let mut rows = [String::new(), String::new()];
    let mut letters = Vec::new();
    for (offset, ch) in word.chars().enumerate() {
        let Some((_, glyph)) = GLYPHS.iter().find(|(c, _)| *c == ch) else {
            continue;
        };
        if offset > 0 {
            for row in &mut rows {
                row.push(' ');
            }
            letters.push(None);
        }
        let width = glyph[0].chars().count();
        for (row, text) in rows.iter_mut().zip(glyph) {
            row.push_str(text);
        }
        letters.extend(std::iter::repeat_n(Some(first_letter + offset), width));
    }
    Word { rows, letters }
}

/// What the title screen draws in a content area: which blocks fit, and what they hold. Each
/// flag is one block of a fixed order of omission, so they are not a state machine.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is one block of a fixed order of omission, not a state machine"
)]
struct Fit {
    art: bool,
    tagline: bool,
    blocks: bool,
    blank: bool,
    art_rows: u16,
    wait_lines: Vec<String>,
    wait_rows: u16,
    words: Vec<Word>,
    failure: Option<String>,
    used: u16,
}

/// Whether this frame draws the title screen with the name in block letters: the immersive
/// first-gather title is the frame's content (no overlay) and its layout kept the letters at this
/// height and width once the blocks that go first had gone (the art, the tagline, then the
/// letters themselves at a short height). The one answer the draw and the frame's evidence
/// ([`crate::FrameLayout::title_blocks`]) share.
#[must_use]
pub(crate) fn title_blocks_drawn(view: &UiView<'_>, ui: &UiState, content: Rect) -> bool {
    matches!(ui.overlay(), Overlay::None)
        && ui.immersive()
        && ui.waiting_for_first_snapshot()
        && content.width != 0
        && content.height != 0
        && fit(view, ui, content).blocks
}

/// The title screen's layout in `content`: the blocks, tallest first; what does not fit goes in
/// this order: the art, the tagline, the block letters, the blank line.
fn fit(view: &UiView<'_>, ui: &UiState, content: Rect) -> Fit {
    let glyphs = ui.design().glyphs();
    let ascii = glyphs.tier() == GlyphTier::Ascii;

    // What can be said about a failed first observation: the most severe notice of an
    // observation scope, its summary inert.
    let failure = view
        .notices
        .items
        .iter()
        .filter(|notice| {
            matches!(
                notice.scope,
                NoticeScope::Mux
                    | NoticeScope::Processes
                    | NoticeScope::Harness(_)
                    | NoticeScope::Catalog
                    | NoticeScope::Repositories
                    | NoticeScope::EventLog
            )
        })
        .max_by_key(|notice| notice.severity)
        .map(|notice| {
            format!(
                "Observation failed: {}",
                InertText::from_untrusted(&notice.summary).as_str()
            )
        });

    let width = content.width;
    // The art's rows count the gap under it: the two leave together.
    let (art_rows, art_cells): (u16, u16) = if ascii {
        (5 + ART_GAP, 9)
    } else {
        (7 + ART_GAP, 14)
    };
    let wait_lines = wrap_words(WAIT, width);
    let wait_rows = u16::try_from(wait_lines.len()).unwrap_or(1).min(2);
    let failure_rows = u16::from(failure.is_some());
    let blocks_possible = title_has_block_letters(ui, width);
    let words = if blocks_possible && width >= 60 {
        vec![big(NAME, 0)]
    } else if blocks_possible {
        vec![big("agentle", 0), big("mancer", 7)]
    } else {
        Vec::new()
    };
    let block_rows = |words: &[Word]| -> u16 {
        u16::try_from(words.len() * 2 + words.len().saturating_sub(1)).unwrap_or(0)
    };
    let mut art = width >= art_cells;
    let mut tagline = width >= 24;
    let mut blocks = !words.is_empty();
    let mut blank = true;
    let total = |art: bool, tagline: bool, blocks: bool, blank: bool| -> u16 {
        u16::from(art) * art_rows
            + if blocks { block_rows(&words) } else { 1 }
            + u16::from(tagline)
            + u16::from(blank)
            + wait_rows
            + failure_rows
    };
    for step in 0..4 {
        if total(art, tagline, blocks, blank) <= content.height {
            break;
        }
        match step {
            0 => art = false,
            1 => tagline = false,
            2 => blocks = false,
            _ => blank = false,
        }
    }
    let used = total(art, tagline, blocks, blank).min(content.height);
    Fit {
        art,
        tagline,
        blocks,
        blank,
        art_rows,
        wait_lines,
        wait_rows,
        words,
        failure,
        used,
    }
}

/// Draws the title screen into `content`.
#[expect(
    clippy::too_many_lines,
    reason = "one top-to-bottom pass over the blocks, each laid by what is left"
)]
pub(super) fn draw_title(buf: &mut Buffer, view: &UiView<'_>, ui: &UiState, content: Rect) {
    if content.width == 0 || content.height == 0 {
        return;
    }
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let ascii = glyphs.tier() == GlyphTier::Ascii;
    let color = |role: RoleName| Style::default().fg(theme.color(role));

    let Fit {
        art,
        tagline,
        blocks,
        blank,
        art_rows,
        wait_lines,
        wait_rows,
        words,
        failure,
        used,
    } = fit(view, ui, content);
    let width = content.width;
    let mut y = content.y + (content.height - used) / 2;
    let end = content.y + content.height;
    let centre = |cells: u16| content.x + width.saturating_sub(cells) / 2;

    if art {
        if ascii {
            for (offset, line) in ASCII_ART.iter().enumerate() {
                buf.set_string(
                    centre(9),
                    y + u16::try_from(offset).unwrap_or(0),
                    line,
                    color(RoleName::TextDim),
                );
            }
        } else {
            draw_sprite(buf, ui, centre(14), y, Pose::Rest);
        }
        y += art_rows;
    }
    if blocks {
        let lit = ui.title_letters_lit();
        // While the letters light, the newest one flares; once every one is lit none does, so the
        // last frame drawn is the resting one.
        let flaring = (lit < TITLE_LETTERS).then(|| lit.saturating_sub(1));
        let (facet, done, selected, unlit) = (
            theme.rgb(RoleName::RoleFacet),
            theme.rgb(RoleName::StateDone),
            theme.rgb(RoleName::TextSelected),
            theme.rgb(RoleName::TextDim),
        );
        for (index, word) in words.iter().enumerate() {
            for (row, text) in word.rows.iter().enumerate() {
                let start = centre(u16::try_from(text.chars().count()).unwrap_or(width));
                for (column, ch) in text.chars().enumerate() {
                    if ch == ' ' {
                        continue;
                    }
                    let letter = word.letters.get(column).copied().flatten();
                    let style = match letter {
                        // The newest lit letter flares in the selected colour, bold.
                        Some(letter) if Some(letter) == flaring => Style::default()
                            .fg(selected.color())
                            .add_modifier(Modifier::BOLD),
                        // A lit letter: a gradient across the name from the facet to the done
                        // colour (ruling I36), its top row lifted toward the selected colour.
                        Some(letter) if letter < lit => {
                            #[expect(clippy::cast_precision_loss, reason = "0..13")]
                            let across = letter as f64 / (TITLE_LETTERS - 1) as f64;
                            let hue = facet.blend(done, across);
                            let paint = if row == 0 {
                                hue.blend(selected, 0.25)
                            } else {
                                hue
                            };
                            Style::default().fg(paint.color())
                        }
                        _ => Style::default().fg(unlit.color()),
                    };
                    buf.set_string(
                        start + u16::try_from(column).unwrap_or(0),
                        y + u16::try_from(row).unwrap_or(0),
                        ch.to_string(),
                        style,
                    );
                }
            }
            y += 2 + u16::from(index + 1 < words.len());
        }
    } else if y < end {
        let name = truncate_in(NAME, width, glyphs);
        let cells = super::cell_width(&name);
        buf.set_string(
            centre(cells),
            y,
            name,
            color(RoleName::TextSelected).add_modifier(Modifier::BOLD),
        );
        y += 1;
    }
    if tagline && y < end {
        buf.set_string(
            centre(super::cell_width(TAGLINE)),
            y,
            TAGLINE,
            color(RoleName::TextSecondary).add_modifier(Modifier::ITALIC),
        );
        y += 1;
    }
    if blank {
        y += 1;
    }
    let shown = usize::from(wait_rows);
    for offset in 0..shown {
        let row = y + u16::try_from(offset).unwrap_or(0);
        if row >= end {
            break;
        }
        // The last line shown carries whatever the rows allotted could not, cut with the tier's mark.
        let text = if offset + 1 == shown && wait_lines.len() > shown {
            truncate_in(&wait_lines[offset..].join(" "), width, glyphs)
        } else {
            wait_lines[offset].clone()
        };
        buf.set_string(
            centre(super::cell_width(&text)),
            row,
            text,
            color(RoleName::TextPrimary),
        );
    }
    y += wait_rows;
    if let Some(failure) = failure
        && y < end
    {
        let text = truncate_in(&failure, width, glyphs);
        buf.set_string(
            centre(super::cell_width(&text)),
            y,
            text,
            color(RoleName::RoleDanger),
        );
    }
}
