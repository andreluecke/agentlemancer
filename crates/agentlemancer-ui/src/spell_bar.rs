//! The immersive footer's Spell bar, the pure half (Arc 22 slice 4, ADR-0058's 2026-11-13 amendment):
//! which **Bar slots** the visible catalog makes, where the
//! **compact bar** (80–124 columns) and the **hotbar** (from 125) put them, what each slot says and
//! what the armed footer block says of one. Nothing here draws a cell, reads a clock or touches the
//! UI's state: the footer plan ([`crate::render`]) lays the bar out from these, paint and hit-testing
//! read the one resulting [`SpellBar`], and the fade's colours are the render module's.
//!
//! Vocabulary (CONTEXT.md): a **Bar slot** per digit some Spell file claims, in digit order; the
//! **Overflow** (`+N`) for the slots the width has no room for; **Spell arming** is the memory of the
//! one slot the first click picked — never a Card's **Armed**.

use agentlemancer_core::domain::InertText;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::spell::SpellId;
use agentlemancer_core::spell::catalog::{
    KeyBinding, SpellCatalog, SpellKey, SpellMark, SpellRevision,
};
use agentlemancer_core::spell::definition::StepKind;
use ratatui::layout::Rect;

use crate::render::{truncate_graphemes_in, wrap_words};
use crate::theme::{GlyphTier, Glyphs};

/// Below this many columns no bar is drawn.
pub const BAR_MIN_WIDTH: u16 = 80;
/// From this many columns the bar is the two-row hotbar; below it, the compact bar.
pub const HOTBAR_MIN_WIDTH: u16 = 125;
/// From this many columns a hotbar slot is [`WIDE_SLOT_CELLS`] wide; below it, [`SLOT_CELLS`].
pub const WIDE_SLOT_MIN_WIDTH: u16 = 187;
/// A hotbar slot's width below [`WIDE_SLOT_MIN_WIDTH`].
pub const SLOT_CELLS: u16 = 8;
/// A hotbar slot's width from [`WIDE_SLOT_MIN_WIDTH`].
pub const WIDE_SLOT_CELLS: u16 = 10;
/// The frame's last column is never the bar's.
pub const BAR_RIGHT_MARGIN: u16 = 1;
/// The cells between the left column's last cell and the bar's first: in no zone.
pub const BAR_GAP: u16 = 2;
/// The content rows a frame must keep for the bar to be drawn (the list's count line and four rows).
pub const MIN_CONTENT_ROWS: u16 = 5;
/// A compact slot: the digit's cell and the two-cell Glyph slot.
const COMPACT_CELLS: u16 = 3;
/// The cells `+N` takes.
const OVERFLOW_CELLS: u16 = 2;

/// One digit's slot of the bar, as the visible catalog makes it (ADR-0058). Compared whole:
/// arming, the click queue's `still_there` and the settled frame's drawn slots all hold a `BarSlot`,
/// so it changes whenever the file behind it changes in a way a cast would notice (each variant
/// carries the scan's [`SpellRevision`] of every file it stands for).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarSlot {
    /// The digit.
    pub key: SpellKey,
    /// What the digit stands for.
    pub kind: BarSlotKind,
}

/// What a Bar slot stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BarSlotKind {
    /// Exactly one file claims the digit and no finding keeps it from being cast.
    Castable {
        /// The file.
        spell: SpellId,
        /// Its key and Glyph slot.
        mark: SpellMark,
        /// The authored name (already inert).
        name: String,
        /// How many Inputs it declares.
        inputs: usize,
        /// Its Step kinds in order; empty when the catalog carries none.
        steps: Vec<StepKind>,
        /// The scan's content revision of the file.
        revision: SpellRevision,
    },
    /// Two or more files claim the digit: neither is cast, neither is rebound.
    Claimed {
        /// Each claimant's file name (doctor-escaped) and revision, raw path order.
        files: Vec<(String, SpellRevision)>,
    },
    /// Exactly one file claims the digit and a fatal finding keeps it from being cast.
    Broken {
        /// The file.
        spell: SpellId,
        /// Its file name (doctor-escaped).
        file: String,
        /// How many fatal findings it has.
        problems: usize,
        /// The scan's content revision of the file.
        revision: SpellRevision,
    },
}

impl BarSlot {
    /// Whether the slot is drawn disabled (`k! `): a claim made twice or a broken file.
    #[must_use]
    pub const fn disabled(&self) -> bool {
        !matches!(self.kind, BarSlotKind::Castable { .. })
    }
}

/// The Bar slots of `catalog`: one per digit some Spell file claims, in digit order. A file with no
/// valid key, an executable and Summon are never a slot (Q42); no slot is ever bound to a digit its
/// file does not claim.
#[must_use]
pub fn bar_slots(catalog: &SpellCatalog) -> Vec<BarSlot> {
    catalog
        .bound_keys()
        .into_iter()
        .filter_map(|(key, binding)| {
            let kind = match binding {
                KeyBinding::Unbound => return None,
                KeyBinding::One(id) => {
                    let file = catalog.files.get(&id)?;
                    let revision = catalog.revision_of(&id);
                    if file.fatal() {
                        BarSlotKind::Broken {
                            problems: file
                                .findings
                                .iter()
                                .filter(|finding| finding.problem.fatal())
                                .count(),
                            file: file.file.clone(),
                            spell: id,
                            revision,
                        }
                    } else {
                        BarSlotKind::Castable {
                            mark: file.mark(),
                            name: file.name.as_ref().map_or_else(
                                // The file name is doctor-escaped already; an authored name is
                                // minted inert here, at the interpolation (ADR-0026).
                                || file.file.clone(),
                                |name| InertText::from_untrusted(name.as_str()).as_str().to_owned(),
                            ),
                            inputs: file.inputs,
                            steps: catalog.steps_of(&id).to_vec(),
                            spell: id,
                            revision,
                        }
                    }
                }
                KeyBinding::Claimed(ids) => BarSlotKind::Claimed {
                    files: ids
                        .iter()
                        .filter_map(|id| {
                            catalog
                                .files
                                .get(id)
                                .map(|file| (file.file.clone(), catalog.revision_of(id)))
                        })
                        .collect(),
                },
            };
            Some(BarSlot { key, kind })
        })
        .collect()
}

/// The memory of the one Bar slot the first click picked (ADR-0058): the slot **as drawn**, its
/// revisions included. Memory only; separate from a Card's or worktree's `Armed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellArming {
    /// The armed slot.
    pub slot: BarSlot,
}

/// Which bar the width draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarForm {
    /// One row on the keycap line: each slot three cells.
    Compact,
    /// Two rows: each slot `cells` wide.
    Hotbar {
        /// A slot's width: [`SLOT_CELLS`] or [`WIDE_SLOT_CELLS`].
        cells: u16,
    },
}

impl BarForm {
    /// The form `width` columns draw, when the frame is wide enough for any.
    #[must_use]
    pub const fn at(width: u16) -> Option<Self> {
        if width < BAR_MIN_WIDTH {
            None
        } else if width < HOTBAR_MIN_WIDTH {
            Some(Self::Compact)
        } else if width < WIDE_SLOT_MIN_WIDTH {
            Some(Self::Hotbar { cells: SLOT_CELLS })
        } else {
            Some(Self::Hotbar {
                cells: WIDE_SLOT_CELLS,
            })
        }
    }

    /// The footer rows the bar occupies.
    #[must_use]
    pub const fn rows(self) -> u16 {
        match self {
            Self::Compact => 1,
            Self::Hotbar { .. } => 2,
        }
    }

    /// One slot's width.
    #[must_use]
    pub const fn slot_cells(self) -> u16 {
        match self {
            Self::Compact => COMPACT_CELLS,
            Self::Hotbar { cells } => cells,
        }
    }
}

/// A slot and the rectangle of cells a click on it lands in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedSlot {
    /// The slot.
    pub slot: BarSlot,
    /// Every cell of the slot: compact `3 × 1`, hotbar `S × 2`, blank margins inside it included.
    pub zone: Rect,
}

/// The `+N` entry: what the width had no room for. Not a Spell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarOverflow {
    /// How many slots are hidden.
    pub hidden: usize,
    /// The two cells of `+N` (hotbar: both rows of that column).
    pub zone: Rect,
}

/// The bar as the footer plan lays it out: the one value paint and hit-testing both read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellBar {
    /// Compact or hotbar.
    pub form: BarForm,
    /// The block the bar occupies (first slot to `+N`).
    pub area: Rect,
    /// The drawn slots, in digit order.
    pub slots: Vec<PlacedSlot>,
    /// `+N`, when some slot did not fit.
    pub overflow: Option<BarOverflow>,
}

/// The cells the bar may take at `width`: `⌊W/2⌋ − 3`. The left column keeps `⌈W/2⌉` at least, then the
/// two-cell gap and the one-cell right margin (ADR-0058).
#[must_use]
pub const fn bar_budget(width: u16) -> u16 {
    (width - width.div_ceil(2)).saturating_sub(BAR_GAP + BAR_RIGHT_MARGIN)
}

/// The cells `k` of `n` slots of `cells` width take with their gaps, plus the gap and `+N` when `k < n`.
const fn block_width(k: u16, n: u16, cells: u16) -> u16 {
    let slots = if k == 0 { 0 } else { cells * k + (k - 1) };
    if k < n {
        slots + if k == 0 { 0 } else { 1 } + OVERFLOW_CELLS
    } else {
        slots
    }
}

/// Places `slots` in `form` at `width` columns, `bottom` being the footer's last row (ADR-0058):
/// the first `k` slots in digit order for the largest `k` that fits [`bar_budget`], the rest counted in
/// `+N`; the block right-aligned so its last cell is column `width − 2`.
#[must_use]
pub fn place_bar(slots: &[BarSlot], form: BarForm, width: u16, bottom: u16) -> SpellBar {
    let n = u16::try_from(slots.len()).unwrap_or(u16::MAX);
    let cells = form.slot_cells();
    let budget = bar_budget(width);
    let k = (0..=n)
        .rev()
        .find(|&k| block_width(k, n, cells) <= budget)
        .unwrap_or(0);
    let total = block_width(k, n, cells);
    let rows = form.rows();
    let top = bottom.saturating_sub(rows - 1);
    let x0 = width.saturating_sub(BAR_RIGHT_MARGIN + total);
    let placed: Vec<PlacedSlot> = slots
        .iter()
        .take(usize::from(k))
        .zip(0_u16..)
        .map(|(slot, index)| PlacedSlot {
            slot: slot.clone(),
            zone: Rect::new(x0 + index * (cells + 1), top, cells, rows),
        })
        .collect();
    let overflow = (k < n).then(|| BarOverflow {
        hidden: usize::from(n - k),
        zone: Rect::new(x0 + total - OVERFLOW_CELLS, top, OVERFLOW_CELLS, rows),
    });
    SpellBar {
        form,
        area: Rect::new(x0, top, total, rows),
        slots: placed,
        overflow,
    }
}

impl SpellBar {
    /// The bar moved `dx` columns and `dy` rows: the footer plan lays it out from the footer's first
    /// row, the frame's layout puts it in frame coordinates.
    #[must_use]
    pub fn shifted(mut self, dx: u16, dy: u16) -> Self {
        let shift = |rect: &mut Rect| {
            rect.x += dx;
            rect.y += dy;
        };
        shift(&mut self.area);
        for placed in &mut self.slots {
            shift(&mut placed.zone);
        }
        if let Some(overflow) = &mut self.overflow {
            shift(&mut overflow.zone);
        }
        self
    }

    /// The slot whose zone holds cell `(column, row)`.
    #[must_use]
    pub fn slot_at(&self, column: u16, row: u16) -> Option<&PlacedSlot> {
        self.slots
            .iter()
            .find(|placed| contains(placed.zone, column, row))
    }

    /// Whether cell `(column, row)` is `+N`'s.
    #[must_use]
    pub fn overflow_at(&self, column: u16, row: u16) -> bool {
        self.overflow
            .as_ref()
            .is_some_and(|overflow| contains(overflow.zone, column, row))
    }

    /// The drawn slots, in digit order.
    #[must_use]
    pub fn drawn(&self) -> Vec<BarSlot> {
        self.slots
            .iter()
            .map(|placed| placed.slot.clone())
            .collect()
    }
}

const fn contains(zone: Rect, column: u16, row: u16) -> bool {
    column >= zone.x && column < zone.x + zone.width && row >= zone.y && row < zone.y + zone.height
}

// ---- what a slot says --------------------------------------------------------------------------------

/// The three cells of a compact slot: the digit and the Glyph slot (`1🔥`, `2❄ `), the ASCII tier's
/// `[1]` for a castable one (the Glyph slot's ASCII form repeats the digit), `3! ` for a disabled one.
#[must_use]
pub fn compact_cells(slot: &BarSlot, glyphs: Glyphs) -> String {
    let digit = slot.key.digit();
    match &slot.kind {
        BarSlotKind::Castable { mark, .. } => {
            if glyphs.tier() == GlyphTier::Ascii {
                format!("[{digit}]")
            } else {
                format!("{digit}{}", glyphs.spell_slot(Some(mark)))
            }
        }
        BarSlotKind::Claimed { .. } | BarSlotKind::Broken { .. } => format!("{digit}! "),
    }
}

/// A hotbar slot's top row, five cells: ` 1 🔥`, ASCII ` [1] `, disabled ` 3 ! `.
#[must_use]
pub fn hotbar_top(slot: &BarSlot, glyphs: Glyphs) -> String {
    let digit = slot.key.digit();
    match &slot.kind {
        BarSlotKind::Castable { mark, .. } => {
            if glyphs.tier() == GlyphTier::Ascii {
                format!(" [{digit}] ")
            } else {
                format!(" {digit} {}", glyphs.spell_slot(Some(mark)))
            }
        }
        BarSlotKind::Claimed { .. } | BarSlotKind::Broken { .. } => format!(" {digit} ! "),
    }
}

/// A hotbar slot's bottom row: a blank, then the name cut to `cells − 1` by whole graphemes with the
/// tier's mark; `twice` for a claim made twice, `broken` for a broken file.
#[must_use]
pub fn hotbar_bottom(slot: &BarSlot, cells: u16, glyphs: Glyphs) -> String {
    match &slot.kind {
        BarSlotKind::Castable { name, .. } => {
            format!(
                " {}",
                truncate_graphemes_in(name, cells.saturating_sub(1), glyphs)
            )
        }
        BarSlotKind::Claimed { .. } => " twice".to_owned(),
        BarSlotKind::Broken { .. } => " broken".to_owned(),
    }
}

// ---- the armed footer block ---------------------------------------------------------------------------

/// The armed block's lines for `slot` at `width` (the left column's width), within `rows` ∈ {1, 2}
/// (ADR-0058): the whole sentence word-wrapped when it fits; else, with two rows, the name and the
/// Step count and how to cast; else one row with the count and how to cast. The instruction to cast is
/// never cut, and neither is a Step description: the kind list when it wraps within the rows, else the
/// count — the explicit overflow.
#[must_use]
pub fn armed_lines(slot: &BarSlot, glyphs: Glyphs, width: u16, rows: u16) -> Vec<String> {
    let rows = rows.clamp(1, 2);
    let digit = slot.key.digit();
    let armed = Term::Armed.display(Words::Necromancer);
    let cast = format!("click again or press {digit}");
    let (whole, two, one) = match &slot.kind {
        BarSlotKind::Castable {
            mark,
            name,
            inputs,
            steps,
            ..
        } => {
            let cells = glyphs.spell_slot(Some(mark));
            let head = format!("{armed} {cells} ");
            let steps_text = steps_words(*inputs, steps);
            let count = steps_count(steps.len());
            let whole = match (&steps_text, steps.is_empty()) {
                (Some(text), false) => format!("{head}{name} · {text} · {cast} to cast"),
                _ => format!("{head}{name} · {cast} to cast"),
            };
            let name_room = width.saturating_sub(display_head(&head));
            let first = format!("{head}{}", truncate_graphemes_in(name, name_room, glyphs));
            let second = if steps.is_empty() {
                format!("{cast} to cast")
            } else {
                format!("{count} · {cast} to cast")
            };
            let single = if steps.is_empty() {
                format!("{armed} {cells} {cast}")
            } else {
                format!("{armed} {cells} {count} · {cast}")
            };
            (whole, (first, second), single)
        }
        BarSlotKind::Claimed { .. } => (
            format!("{armed}: key {digit} is claimed twice · {cast} to try again"),
            (
                format!("{armed}: key {digit} is claimed twice"),
                format!("{cast} to try again"),
            ),
            format!("{armed}: {digit} twice · {cast}"),
        ),
        BarSlotKind::Broken { file, .. } => {
            let room = width.saturating_sub(display_head(&format!("{armed}:  cannot be cast")));
            (
                format!("{armed}: {file} cannot be cast · {cast} to see why"),
                (
                    format!(
                        "{armed}: {} cannot be cast",
                        truncate_graphemes_in(file, room, glyphs)
                    ),
                    format!("{cast} to see why"),
                ),
                format!("{armed}: {digit} broken · {cast}"),
            )
        }
    };
    let lines = {
        let wrapped = wrap_words(&whole, width);
        if wrapped.len() <= usize::from(rows) {
            wrapped
        } else if rows == 2 {
            vec![two.0, two.1]
        } else {
            vec![one]
        }
    };
    lines
        .into_iter()
        .map(|line| ascii_prose(&line, glyphs))
        .map(|line| truncate_graphemes_in(&line, width, glyphs))
        .collect()
}

/// The cells of a clause head such as `armed 🌿 ` (measured as the buffer measures).
fn display_head(head: &str) -> u16 {
    crate::render::display_cells(head)
}

/// `1 input, then ` / `{n} inputs, then ` and the Step kinds joined ` → `; `None` with no Steps.
fn steps_words(inputs: usize, steps: &[StepKind]) -> Option<String> {
    if steps.is_empty() {
        return None;
    }
    let kinds = steps
        .iter()
        .map(|kind| kind.spelling())
        .collect::<Vec<_>>()
        .join(" → ");
    Some(match inputs {
        0 => kinds,
        1 => format!("1 input, then {kinds}"),
        many => format!("{many} inputs, then {kinds}"),
    })
}

/// `1 step` or `{n} steps`.
fn steps_count(steps: usize) -> String {
    if steps == 1 {
        "1 step".to_owned()
    } else {
        format!("{steps} steps")
    }
}

/// The tier's spelling of the block's own words: `·` and `—` → `-`, `→` → `>` in the ASCII tier.
fn ascii_prose(line: &str, glyphs: Glyphs) -> String {
    let text = glyphs.tier_prose(line);
    if glyphs.tier() == GlyphTier::Ascii {
        text.replace('\u{2192}', ">")
    } else {
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use agentlemancer_core::spell::catalog::{
        CatalogFile, CatalogGeneration, FallbackWhy, FileDetail, GlyphSlot, KeyClaim,
    };
    use agentlemancer_core::spell::check::{Finding, Problem};
    use agentlemancer_core::spell::document::SourceLine;
    use agentlemancer_core::spell::{
        SpellEntry, SpellFolder, SpellHeader, SpellName, SpellbookSnapshot,
    };

    use super::*;
    use crate::theme::{GlyphTier, PerState};

    fn id(name: &str) -> SpellId {
        SpellId::new(PathBuf::from("/spells").join(name))
    }

    fn key(digit: i64) -> SpellKey {
        SpellKey::new(digit).unwrap_or_else(|| panic!("{digit} is a key"))
    }

    fn file(name: &str, digit: i64, fatal: bool) -> CatalogFile {
        CatalogFile {
            id: id(name),
            file: name.to_owned(),
            name: Some(SpellName::from_authored(name.trim_end_matches(".toml"))),
            claim: KeyClaim::Claims {
                key: key(digit),
                line: SourceLine::new(3),
            },
            glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
            inputs: 0,
            findings: if fatal {
                vec![Finding::at(SourceLine::new(5), Problem::NoSteps)]
            } else {
                Vec::new()
            },
        }
    }

    fn catalog(
        generation: u64,
        files: Vec<CatalogFile>,
        details: &[(&str, &[u8])],
    ) -> SpellCatalog {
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
        let details: BTreeMap<SpellId, FileDetail> = details
            .iter()
            .map(|(name, bytes)| {
                (
                    id(name),
                    FileDetail {
                        steps: vec![StepKind::Run],
                        revision: SpellRevision::of(bytes, true, None),
                    },
                )
            })
            .collect();
        SpellCatalog::assemble(
            CatalogGeneration::from_counter(generation),
            SpellbookSnapshot::Present {
                folder: SpellFolder::from_untrusted(std::path::Path::new("/spells")),
                entries,
            },
            files,
        )
        .with_details(details)
    }

    #[test]
    fn an_authored_name_reaches_every_surface_inert() {
        let mut hostile = file("evil.toml", 4, false);
        hostile.name = Some(SpellName::from_authored("\u{202e}"));
        let slots = bar_slots(&catalog(1, vec![hostile], &[]));
        let glyphs = Glyphs::default();
        let bottom = hotbar_bottom(&slots[0], 20, glyphs);
        let armed = armed_lines(&slots[0], glyphs, 80, 2).join("\n");
        for drawn in [bottom, armed] {
            assert!(
                !drawn.contains('\u{202e}'),
                "raw bidi override in {drawn:?}"
            );
            assert!(
                drawn.contains("<U+202E>"),
                "the escape is visible in {drawn:?}"
            );
        }
    }

    #[test]
    fn slots_follow_the_digits_and_never_rebind() {
        let slots = bar_slots(&catalog(
            1,
            vec![
                file("b.toml", 3, false),
                file("a.toml", 3, false),
                file("broken.toml", 4, true),
                file("one.toml", 1, false),
            ],
            &[("one.toml", b"one")],
        ));
        let digits: Vec<u8> = slots.iter().map(|slot| slot.key.get()).collect();
        assert_eq!(digits, [1, 3, 4]);
        assert!(matches!(slots[0].kind, BarSlotKind::Castable { .. }));
        assert!(matches!(&slots[1].kind, BarSlotKind::Claimed { files } if files.len() == 2));
        assert!(matches!(
            slots[2].kind,
            BarSlotKind::Broken { problems: 1, .. }
        ));
        assert!(slots[1].disabled() && slots[2].disabled() && !slots[0].disabled());
    }

    #[test]
    fn a_slot_changes_with_the_revision_of_its_file_and_not_with_the_generation() {
        let make = |generation, bytes: &[u8]| {
            bar_slots(&catalog(
                generation,
                vec![file("one.toml", 1, false)],
                &[("one.toml", bytes)],
            ))
        };
        assert_eq!(
            make(1, b"same"),
            make(9, b"same"),
            "a newer generation alone"
        );
        assert_ne!(make(1, b"same"), make(1, b"edited"), "an edit of the file");
        let broken = |bytes: &[u8]| {
            bar_slots(&catalog(
                1,
                vec![file("b.toml", 2, true)],
                &[("b.toml", bytes)],
            ))
        };
        assert_ne!(
            broken(b"x"),
            broken(b"y"),
            "a broken file keeping its finding count"
        );
    }

    fn nine() -> Vec<BarSlot> {
        let files = (1..=9)
            .map(|digit| file(&format!("s{digit}.toml"), digit, false))
            .collect();
        bar_slots(&catalog(1, files, &[]))
    }

    #[test]
    fn the_bar_fits_the_first_slots_and_counts_the_rest() {
        let slots = nine();
        for (width, form, shown, hidden, start) in [
            (80_u16, BarForm::Compact, 9_usize, 0_usize, 44_u16),
            (124, BarForm::Compact, 9, 0, 88),
            (125, BarForm::Hotbar { cells: 8 }, 6, 3, 68),
            (150, BarForm::Hotbar { cells: 8 }, 7, 2, 84),
            (186, BarForm::Hotbar { cells: 8 }, 9, 0, 105),
            (187, BarForm::Hotbar { cells: 10 }, 8, 1, 96),
        ] {
            assert_eq!(BarForm::at(width), Some(form), "{width}");
            let bar = place_bar(&slots, form, width, 19);
            assert_eq!(bar.slots.len(), shown, "{width}: drawn");
            assert_eq!(
                bar.overflow.as_ref().map_or(0, |o| o.hidden),
                hidden,
                "{width}"
            );
            assert_eq!(bar.area.x, start, "{width}: first cell");
            assert_eq!(
                bar.area.x + bar.area.width,
                width - 1,
                "{width}: one-cell margin"
            );
            assert_eq!(
                bar.area.y + bar.area.height,
                20,
                "{width}: the footer's last row"
            );
        }
        assert_eq!(BarForm::at(79), None);
    }

    #[test]
    fn zones_hold_every_cell_of_a_slot_and_none_of_a_gap() {
        let slots = nine();
        let bar = place_bar(&slots[..2], BarForm::Hotbar { cells: 8 }, 125, 19);
        let first = bar.slots[0].zone;
        assert_eq!((first.width, first.height), (8, 2));
        assert!(bar.slot_at(first.x, 18).is_some() && bar.slot_at(first.x + 7, 19).is_some());
        assert!(bar.slot_at(first.x + 8, 18).is_none(), "the gap");
        assert!(bar.slot_at(first.x + 9, 19).is_some());
        assert!(!bar.overflow_at(first.x, 18));
        let over = place_bar(&slots, BarForm::Compact, 80, 0);
        assert!(over.overflow.is_none());
        assert_eq!(over.slots[0].zone, Rect::new(44, 0, 3, 1));
    }

    fn castable(steps: usize, inputs: usize, name: &str) -> BarSlot {
        BarSlot {
            key: key(5),
            kind: BarSlotKind::Castable {
                spell: id("branch.toml"),
                mark: file("x.toml", 5, false).mark(),
                name: name.to_owned(),
                inputs,
                steps: vec![StepKind::Summon; steps],
                revision: SpellRevision::default(),
            },
        }
    }

    fn cells(line: &str) -> u16 {
        crate::render::display_cells(line)
    }

    #[test]
    fn the_armed_block_never_cuts_how_to_cast_and_counts_what_does_not_wrap() {
        let long = "Rebuild the world tonight";
        for glyphs in [
            Glyphs::default(),
            Glyphs::new(GlyphTier::Ascii, PerState::default()),
        ] {
            for width in [42_u16, 63, 130] {
                for steps in [0_usize, 1, 3, 16] {
                    for rows in [1_u16, 2] {
                        let slot = castable(steps, 1, long);
                        let lines = armed_lines(&slot, glyphs, width, rows);
                        assert!(lines.len() <= usize::from(rows), "{width}/{steps}/{rows}");
                        for line in &lines {
                            assert!(cells(line) <= width, "{line:?} within {width}");
                            if glyphs.tier() == GlyphTier::Ascii {
                                assert!(line.is_ascii(), "{line:?}");
                            }
                        }
                        let text = lines.join(" ");
                        assert!(text.contains("click again or press 5"), "{text:?}");
                        let kinds_wrapped = text.contains("summon");
                        if steps > 0 && !kinds_wrapped {
                            assert!(text.contains(&format!("{steps} step")), "{text:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_castable_block_reads_as_the_design_words() {
        let glyphs = Glyphs::default();
        let slot = BarSlot {
            key: key(2),
            kind: BarSlotKind::Castable {
                spell: id("freeze.toml"),
                mark: file("x.toml", 2, false).mark(),
                name: "Freeze".to_owned(),
                inputs: 0,
                steps: vec![StepKind::Run],
                revision: SpellRevision::default(),
            },
        };
        assert_eq!(
            armed_lines(&slot, glyphs, 78, 2),
            ["armed ✧  Freeze · run · click again or press 2 to cast"]
        );
        let slot = castable(3, 1, "Rebuild");
        assert_eq!(
            armed_lines(&slot, glyphs, 70, 2),
            [
                "armed ✧ Rebuild · 1 input, then summon → summon → summon · click again",
                "or press 5 to cast"
            ]
        );
        assert_eq!(
            armed_lines(&slot, glyphs, 42, 2),
            [
                "armed ✧  Rebuild",
                "3 steps · click again or press 5 to cast"
            ]
        );
        assert_eq!(
            armed_lines(&slot, glyphs, 42, 1),
            ["armed ✧  3 steps · click again or press 5"]
        );
    }

    #[test]
    fn a_disabled_block_says_why_in_its_three_forms() {
        let glyphs = Glyphs::default();
        let claimed = BarSlot {
            key: key(3),
            kind: BarSlotKind::Claimed {
                files: vec![("a.toml".to_owned(), SpellRevision::default())],
            },
        };
        assert_eq!(
            armed_lines(&claimed, glyphs, 74, 1),
            ["armed: key 3 is claimed twice · click again or press 3 to try again"]
        );
        // Rule 1 wins while the whole sentence wraps within the rows granted: nothing is cut.
        assert_eq!(
            armed_lines(&claimed, glyphs, 40, 2),
            [
                "armed: key 3 is claimed twice · click",
                "again or press 3 to try again"
            ]
        );
        assert_eq!(
            armed_lines(&claimed, glyphs, 40, 1),
            ["armed: 3 twice · click again or press 3"]
        );
        let broken = BarSlot {
            key: key(4),
            kind: BarSlotKind::Broken {
                spell: id("broken.toml"),
                file: "broken.toml".to_owned(),
                problems: 1,
                revision: SpellRevision::default(),
            },
        };
        assert_eq!(
            armed_lines(&broken, glyphs, 70, 1),
            ["armed: broken.toml cannot be cast · click again or press 4 to see why"]
        );
        assert_eq!(
            armed_lines(&broken, glyphs, 40, 1),
            ["armed: 4 broken · click again or press 4"]
        );
    }

    #[test]
    fn slot_cells_in_every_tier() {
        let unicode = Glyphs::default();
        let ascii = Glyphs::new(GlyphTier::Ascii, PerState::default());
        let slot = castable(1, 0, "Build");
        assert_eq!(compact_cells(&slot, unicode), "5✧ ");
        assert_eq!(compact_cells(&slot, ascii), "[5]");
        assert_eq!(hotbar_top(&slot, unicode), " 5 ✧ ");
        assert_eq!(hotbar_top(&slot, ascii), " [5] ");
        assert_eq!(hotbar_bottom(&slot, 8, unicode), " Build");
        assert_eq!(
            hotbar_bottom(&castable(1, 0, "Rebuild the world tonight"), 8, ascii),
            " Rebuil~"
        );
        let broken = BarSlot {
            key: key(4),
            kind: BarSlotKind::Broken {
                spell: id("b.toml"),
                file: "b.toml".to_owned(),
                problems: 1,
                revision: SpellRevision::default(),
            },
        };
        assert_eq!(compact_cells(&broken, ascii), "4! ");
        assert_eq!(hotbar_top(&broken, unicode), " 4 ! ");
        assert_eq!(hotbar_bottom(&broken, 10, unicode), " broken");
    }

    #[test]
    fn the_catalog_demand_follows_the_overlay_and_whether_a_bar_could_be_drawn() {
        use crate::state::{Overlay, UiState};
        use crate::theme::ThemeMode;
        use agentlemancer_core::spell::catalog::CatalogDemand;
        let mut ui = UiState::new();
        ui.set_mode(ThemeMode::Immersive);
        assert_eq!(
            ui.catalog_demand(),
            CatalogDemand::None,
            "no frame size yet"
        );
        ui.set_frame_size(79, 20);
        assert_eq!(ui.catalog_demand(), CatalogDemand::None, "below 80 columns");
        ui.set_frame_size(80, 20);
        assert_eq!(ui.catalog_demand(), CatalogDemand::Bar);
        ui.open_overlay(Overlay::Help);
        assert_eq!(
            ui.catalog_demand(),
            CatalogDemand::Full,
            "`?` shows every file"
        );
        ui.open_overlay(Overlay::Notices);
        assert_eq!(
            ui.catalog_demand(),
            CatalogDemand::None,
            "another overlay hides the bar"
        );
        ui.close_overlay();
        ui.set_mode(ThemeMode::Plain);
        assert_eq!(
            ui.catalog_demand(),
            CatalogDemand::None,
            "plain draws no bar"
        );
        ui.open_overlay(Overlay::Help);
        assert_eq!(
            ui.catalog_demand(),
            CatalogDemand::Full,
            "plain's `?` still wants the catalog"
        );
    }
}
