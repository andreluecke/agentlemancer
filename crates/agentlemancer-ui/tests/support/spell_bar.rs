//! Shared helpers of `tests/spell_bar.rs` (Arc 22 slice 4, ADR-0058's amendment): the
//! sample Spell catalog built through today's public catalog API, the bar's geometry as ADR-0058 states it,
//! and cell-exact reads of a drawn frame. Not a test target.
//!
//! Test seam: the slice adds `CatalogFile::steps`; [`file`] then gains `steps: Vec::new()` in the same
//! change, and nothing else here moves.

use std::path::{Path, PathBuf};

use agentlemancer_core::spell::catalog::{
    CatalogFile, CatalogGeneration, FallbackWhy, GlyphSlot, KeyClaim, SpellCatalog, SpellKey,
    SpellMark,
};
use agentlemancer_core::spell::check::{Finding, Problem};
use agentlemancer_core::spell::document::SourceLine;
use agentlemancer_core::spell::{
    SpellEntry, SpellFolder, SpellHeader, SpellId, SpellName, SpellbookSnapshot,
};
use agentlemancer_ui::judge_glyph;
use agentlemancer_ui::render::display_cells;
use ratatui::buffer::Buffer;

/// One Spell file of a sample world.
#[derive(Clone, Copy)]
pub struct Spec {
    pub file: &'static str,
    pub name: &'static str,
    pub key: Option<i64>,
    pub glyph: Option<&'static str>,
    pub inputs: usize,
    /// A fatal finding at line 5.
    pub broken: bool,
}

const fn spec(
    file: &'static str,
    name: &'static str,
    key: i64,
    glyph: Option<&'static str>,
) -> Spec {
    Spec {
        file,
        name,
        key: Some(key),
        glyph,
        inputs: 0,
        broken: false,
    }
}

/// The sample world: five keyed Spells and one unkeyed.
pub const FIVE: [Spec; 6] = [
    spec("build.toml", "Build", 1, Some("🔥")),
    spec("freeze.toml", "Freeze", 2, Some("\u{2744}\u{FE0F}")),
    Spec {
        inputs: 1,
        ..spec("cluster.toml", "Cluster", 3, Some("⎈"))
    },
    spec("plain.toml", "Plain", 4, None),
    Spec {
        inputs: 1,
        ..spec("branch.toml", "Rebuild the world tonight", 5, Some("🌿"))
    },
    Spec {
        key: None,
        ..spec("notes.toml", "Notes", 0, None)
    },
];

/// The overflow world: nine keyed Spells.
pub const NINE: [Spec; 9] = [
    spec("build.toml", "Build", 1, Some("🔥")),
    spec("freeze.toml", "Freeze", 2, Some("\u{2744}\u{FE0F}")),
    spec("cluster.toml", "Cluster", 3, Some("⎈")),
    spec("plain.toml", "Plain", 4, None),
    spec("branch.toml", "Rebuild the world tonight", 5, Some("🌿")),
    spec("review.toml", "Review", 6, Some("🔍")),
    spec("deploy.toml", "Deploy", 7, Some("⚙")),
    spec("notes2.toml", "Notes", 8, Some("◆")),
    spec("night.toml", "Night", 9, Some("☾")),
];

/// The disabled world: 1, 3 claimed by two files, 4 broken, 5.
pub const DISABLED: [Spec; 5] = [
    spec("build.toml", "Build", 1, Some("🔥")),
    spec("a.toml", "Same", 3, None),
    spec("b.toml", "Same", 3, None),
    Spec {
        broken: true,
        ..spec("broken.toml", "Broken", 4, None)
    },
    spec("branch.toml", "Rebuild the world tonight", 5, Some("🌿")),
];

pub fn spell_id(file: &str) -> SpellId {
    SpellId::new(PathBuf::from("/spells").join(file))
}

pub fn key(digit: i64) -> SpellKey {
    SpellKey::new(digit).unwrap_or_else(|| panic!("{digit} is a key"))
}

/// The Glyph slot a spec's file reads to.
pub fn glyph_slot(spec: &Spec) -> GlyphSlot {
    match spec.glyph {
        None => GlyphSlot::Fallback(FallbackWhy::NoneSet),
        Some(raw) => match judge_glyph(raw) {
            Ok(glyph) => GlyphSlot::Own(glyph),
            Err(refusal) => GlyphSlot::Fallback(FallbackWhy::Refused(refusal)),
        },
    }
}

/// The mark the footer's Spell line carries for `spec`.
pub fn mark(spec: &Spec) -> SpellMark {
    SpellMark {
        key: spec.key.and_then(SpellKey::new),
        glyph: glyph_slot(spec),
    }
}

/// The catalog record of `spec`, as the shell's one scan would make it (ADR-0058).
pub fn file(spec: &Spec) -> CatalogFile {
    CatalogFile {
        id: spell_id(spec.file),
        file: spec.file.to_owned(),
        name: Some(SpellName::from_authored(spec.name)),
        claim: match spec.key {
            Some(digit) => KeyClaim::Claims {
                key: key(digit),
                line: SourceLine::new(3),
            },
            None => KeyClaim::NoKey,
        },
        glyph: glyph_slot(spec),
        inputs: spec.inputs,
        findings: if spec.broken {
            vec![Finding::at(SourceLine::new(5), Problem::NoSteps)]
        } else {
            Vec::new()
        },
    }
}

/// Scan number `generation` of a folder holding `specs`.
pub fn catalog(generation: u64, specs: &[Spec]) -> SpellCatalog {
    let files: Vec<CatalogFile> = specs.iter().map(file).collect();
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
    SpellCatalog::assemble(
        CatalogGeneration::from_counter(generation),
        SpellbookSnapshot::Present {
            folder: SpellFolder::from_untrusted(Path::new("/spells")),
            entries,
        },
        files,
    )
}

// ---- the geometry as ADR-0058 states it ---------------------------------------------------------

/// What the bar draws at `width` for `slots` slots: `None` below 80, else (slot cells, rows, drawn slots, hidden).
pub fn fit(width: u16, slots: usize) -> Option<(u16, u16, usize, usize)> {
    if width < 80 || slots == 0 {
        return None;
    }
    let budget = width / 2 - 3;
    let (cells, rows) = if width >= 187 {
        (10, 2)
    } else if width >= 125 {
        (8, 2)
    } else {
        (3, 1)
    };
    let need = |k: usize| -> u16 {
        let k16 = u16::try_from(k).unwrap_or(u16::MAX);
        let mut cells_needed = cells * k16 + k16.saturating_sub(1);
        if k < slots {
            cells_needed += u16::from(k > 0) + 2;
        }
        cells_needed
    };
    let mut k = slots;
    while k > 0 && need(k) > budget {
        k -= 1;
    }
    Some((cells, rows, k, slots - k))
}

/// The first column of the bar at `width` (right-aligned, one-cell right margin).
pub fn bar_start(width: u16, slots: usize) -> u16 {
    let (cells, _, k, hidden) = fit(width, slots).unwrap_or((0, 0, 0, 0));
    let k16 = u16::try_from(k).unwrap_or(0);
    let mut drawn = cells * k16 + k16.saturating_sub(1);
    if hidden > 0 {
        drawn += u16::from(k > 0) + 2;
    }
    width - 1 - drawn
}

/// The first column of slot `index` (0-based) at `width`.
pub fn slot_x(width: u16, slots: usize, index: usize) -> u16 {
    let (cells, _, _, _) = fit(width, slots).unwrap_or((0, 0, 0, 0));
    bar_start(width, slots) + (cells + 1) * u16::try_from(index).unwrap_or(0)
}

// ---- reading a frame cell by cell -----------------------------------------------------------------

/// The symbol of cell `(x, y)`.
pub fn symbol(buffer: &Buffer, x: u16, y: u16) -> String {
    buffer
        .cell((x, y))
        .map_or_else(String::new, |cell| cell.symbol().to_owned())
}

/// Whether `text` is drawn starting at `(x, y)`: every character in the cell its display width puts it in (a wide
/// one's second cell is not read).
pub fn drawn_at(buffer: &Buffer, x: u16, y: u16, text: &str) -> bool {
    let mut at = x;
    for ch in text.chars() {
        let s = ch.to_string();
        if symbol(buffer, at, y) != s {
            return false;
        }
        at += display_cells(&s).max(1);
    }
    true
}

/// Asserts [`drawn_at`], showing the row on failure.
pub fn assert_drawn_at(buffer: &Buffer, x: u16, y: u16, text: &str, what: &str) {
    assert!(
        drawn_at(buffer, x, y, text),
        "{what}: {text:?} at column {x} of row {y}; the row reads {:?}",
        row(buffer, y)
    );
}

/// Row `y`, every cell's symbol joined (a wide glyph's second cell included as the buffer holds it).
pub fn row(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| symbol(buffer, x, y))
        .collect()
}

/// Whether cells `from..to` of row `y` are all blank.
pub fn blank(buffer: &Buffer, y: u16, from: u16, to: u16) -> bool {
    (from..to).all(|x| matches!(symbol(buffer, x, y).as_str(), " " | ""))
}
