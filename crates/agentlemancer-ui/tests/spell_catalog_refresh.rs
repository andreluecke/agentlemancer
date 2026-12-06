//! The visible Spell catalog's installation and the open Spellbook's refresh (ADR-0058): a catalog is
//! installed only when its generation is strictly newer than the installed one, so a late answer from an
//! older scan never replaces a newer one; and a refresh keeps the selection on the same Spell by identity, or
//! returns it to Summon when that Spell vanished — never to whichever row now occupies its old index.

use std::path::{Path, PathBuf};

use agentlemancer_core::spell::catalog::{
    CatalogFile, CatalogGeneration, FallbackWhy, GlyphSlot, KeyClaim, SpellCatalog, SpellKey,
};
use agentlemancer_core::spell::document::SourceLine;
use agentlemancer_core::spell::{
    SpellContext, SpellEntry, SpellFolder, SpellHeader, SpellId, SpellName, SpellbookSnapshot,
};
use agentlemancer_ui::{Overlay, SpellbookRow, SpellbookState, UiState};

fn id(name: &str) -> SpellId {
    SpellId::new(PathBuf::from("/spells").join(name))
}

fn file(name: &str, digit: i64) -> CatalogFile {
    CatalogFile {
        id: id(name),
        file: name.to_owned(),
        name: Some(SpellName::from_authored(name)),
        claim: KeyClaim::Claims {
            key: SpellKey::new(digit).unwrap_or_else(|| panic!("a key")),
            line: SourceLine::new(3),
        },
        glyph: GlyphSlot::Fallback(FallbackWhy::NoneSet),
        inputs: 0,
        findings: Vec::new(),
    }
}

/// The catalog of scan number `generation` listing the Spell files `names`, `a.toml` as key 1, `b.toml` as 2…
fn catalog(generation: u64, names: &[&str]) -> SpellCatalog {
    let files: Vec<CatalogFile> = names
        .iter()
        .zip(1..)
        .map(|(name, digit)| file(name, digit))
        .collect();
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

fn installed_generation(ui: &UiState) -> u64 {
    ui.spell_catalog()
        .map_or_else(|| panic!("a catalog is installed"), |c| c.generation.get())
}

fn installed_names(ui: &UiState) -> Vec<String> {
    ui.spell_catalog().map_or_else(
        || panic!("a catalog is installed"),
        |c| c.files.values().map(|f| f.file.clone()).collect(),
    )
}

fn book(ui: &UiState) -> &SpellbookState {
    match ui.overlay() {
        Overlay::Spellbook(state) => state,
        other => panic!("the Spellbook is open: {other:?}"),
    }
}

#[test]
fn only_a_strictly_newer_generation_replaces_the_installed_catalog() {
    let mut ui = UiState::new();
    assert!(ui.spell_catalog().is_none());

    assert!(ui.set_spell_catalog(catalog(2, &["a.toml", "b.toml"])));
    assert_eq!(installed_generation(&ui), 2);

    // An older scan answering late is dropped whole: generation and facts stay the newer scan's.
    assert!(!ui.set_spell_catalog(catalog(1, &["old.toml"])));
    assert_eq!(installed_generation(&ui), 2);
    assert_eq!(installed_names(&ui), ["a.toml", "b.toml"]);

    // The same scan twice is not an installation either: the first answer stands.
    assert!(!ui.set_spell_catalog(catalog(2, &["same-generation.toml"])));
    assert_eq!(installed_names(&ui), ["a.toml", "b.toml"]);

    // A newer scan replaces it.
    assert!(ui.set_spell_catalog(catalog(3, &["c.toml"])));
    assert_eq!(installed_generation(&ui), 3);
    assert_eq!(installed_names(&ui), ["c.toml"]);
}

#[test]
fn an_older_catalog_leaves_an_open_spellbook_untouched() {
    let mut ui = UiState::new();
    assert!(ui.set_spell_catalog(catalog(2, &["a.toml", "b.toml"])));
    ui.open_spellbook(SpellbookState::from_catalog(
        ui.spell_catalog(),
        SpellContext::default(),
        None,
    ));
    let rows_before = book(&ui).rows.clone();

    assert!(!ui.set_spell_catalog(catalog(1, &["old.toml"])));
    assert_eq!(book(&ui).rows, rows_before, "a stale scan redrew the book");
}

#[test]
fn a_refresh_keeps_the_selected_spell_by_identity_when_its_row_moves() {
    let mut ui = UiState::new();
    assert!(ui.set_spell_catalog(catalog(1, &["a.toml", "b.toml"])));
    let mut state = SpellbookState::from_catalog(ui.spell_catalog(), SpellContext::default(), None);
    state.select_spell(&id("b.toml"));
    assert_eq!(state.selected, 2, "Summon, a, b");
    ui.open_spellbook(state);

    // `b` takes key 1 and `a` key 2 in the new scan: b's row moves up, the selection follows it.
    assert!(ui.set_spell_catalog(catalog(2, &["b.toml", "a.toml"])));
    let state = book(&ui);
    match &state.rows[state.selected] {
        SpellbookRow::Spell(entry) => assert_eq!(entry.id, id("b.toml")),
        SpellbookRow::Summon => panic!("the selection fell back to Summon"),
    }
}

#[test]
fn a_vanished_selected_spell_returns_the_selection_to_summon() {
    let mut ui = UiState::new();
    assert!(ui.set_spell_catalog(catalog(1, &["a.toml", "b.toml"])));
    let mut state = SpellbookState::from_catalog(ui.spell_catalog(), SpellContext::default(), None);
    state.select_spell(&id("b.toml"));
    assert_eq!(state.selected, 2, "Summon, a, b");
    ui.open_spellbook(state);

    // `b` is deleted: the old index would still be a row (`a`), but the selection is Summon, never `a`.
    assert!(ui.set_spell_catalog(catalog(2, &["a.toml"])));
    let state = book(&ui);
    assert_eq!(state.selected, 0);
    assert_eq!(state.rows[state.selected], SpellbookRow::Summon);
}
