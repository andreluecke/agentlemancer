//! **J69 — a Glyph is one character in a fixed two-cell slot, at six widths, in every surface** (Arc 22 slice 3,
//! S3-A4; ADR-0058).
//!
//! The built cockpit as a sidebar split of a 200-column private mux, resized to 40, 80, 92, 105, 125 and 187 columns:
//! in the Spellbook every Spell file's name starts at column 7 whatever its Glyph (🔥, raw ❄️ drawn as ❄ and a
//! written space, ⎈, ✧ for none and for a refused one); in `?` and in the running footer the name starts three
//! cells after the slot; no U+FE0F is ever drawn. The same matrix runs in the Unicode, `NerdFont` and ASCII tiers and
//! under `NO_COLOR`; the ASCII tier draws the digit or `*` and its Spell lines are 7-bit. A Spell whose Glyph is
//! refused is still cast by its digit and draws ✧. A Glyph redrawn from 🔥 to ⎈ leaves a written space in the
//! slot's second cell. The mux's own cell model is read (`get-text`); the GUI's cells are C3's, the desk's.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    close_spellbook, fifo, open_list, release, spell_file, wait_accepted_world, wait_footer,
    witness,
};
use spell_keys::{
    NAME_COLUMN, column_of, help_to_end, keyed, lines, sh, spell_noun, touch, wait_exists,
};

const WINDOW_COLS: u16 = 200;
const WIDTHS: [u16; 6] = [40, 80, 92, 105, 125, 187];

/// One Spell file of the world: (file, name, key, glyph as TOML, glyph as drawn).
type Row = (
    &'static str,
    &'static str,
    Option<u8>,
    Option<&'static str>,
    &'static str,
);

const SPELLS: [Row; 6] = [
    ("fire.toml", "Build", Some(1), Some("🔥"), "🔥"),
    ("freeze.toml", "Freeze", Some(2), Some("❄\\uFE0F"), "❄"),
    ("cluster.toml", "Cluster", Some(3), Some("⎈"), "⎈"),
    ("four.toml", "Plain", Some(4), None, "✧"),
    ("notes.toml", "Notes", None, None, "✧"),
    ("odd.toml", "Odd", Some(7), Some("👍🏽"), "✧"),
];

/// Which tier's slot a run expects.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    /// The Unicode and `NerdFont` tiers (colour or `NO_COLOR`): the glyph, then a written space when it is one cell.
    Unicode,
    /// The ASCII tier: the digit, or `*`, then a written space.
    Ascii,
}

/// The slot's two cells as text.
fn slot(look: Look, key: Option<u8>, drawn: &str) -> String {
    match look {
        Look::Ascii => key.map_or_else(|| "* ".to_owned(), |key| format!("{key} ")),
        Look::Unicode if drawn == "🔥" => drawn.to_owned(),
        Look::Unicode => format!("{drawn} "),
    }
}

/// The world, the sidebar split of a shell, its first snapshot accepted; `config` written first, and the sidebar
/// started with `NO_COLOR=1` when `no_color`.
fn cockpit(
    config: &str,
    no_color: bool,
    gate: &std::path::Path,
    seen: &std::path::Path,
) -> Result<Option<(Harness, u64)>> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? else {
        return Ok(None);
    };
    if !config.is_empty() {
        harness.write_config(config)?;
    }
    for (file, name, key, glyph, _) in SPELLS {
        let command = if key == Some(1) {
            format!("cat {} > /dev/null", sh(&spell_cast::text(gate)))
        } else {
            touch(&seen.join(file))
        };
        spell_file(&harness, file, &keyed(name, key, glyph, "", &command))?;
    }
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = if no_color {
        let bin = harness.agentlemancer_bin().to_string_lossy().into_owned();
        let pane = harness.spawn_pane(
            Placement::SidebarOf(shell),
            &harness.work_dir(),
            &["/usr/bin/env", "NO_COLOR=1", &bin],
        )?;
        harness.wait_for_text(pane, "agentlemancer's first frame (its footer)", |text| {
            text.contains("q quit") || text.contains("[q] quit")
        })?;
        pane
    } else {
        harness.start_agentlemancer(Placement::SidebarOf(shell))?
    };
    wait_accepted_world(&harness, pane)?;
    Ok(Some((harness, pane)))
}

/// The Spellbook at `cols`: every Spell file's name at column 7, its key and slot before it, no U+FE0F.
fn check_spellbook(harness: &Harness, pane: u64, look: Look, cols: u16) -> Result<()> {
    open_list(harness, pane)?;
    let screen = harness.wait_for("every Spell file listed", |h| {
        let screen = lines(h, pane)?;
        Ok(SPELLS
            .iter()
            .all(|(_, name, ..)| screen.iter().any(|line| line.contains(name)))
            .then_some(screen))
    })?;
    for (file, name, key, _, drawn) in SPELLS {
        let line = screen
            .iter()
            .find(|line| line.contains(&format!(" {name}")))
            .with_context(|| format!("{cols}: {file}'s row"))?;
        ensure!(
            column_of(line, name)? == NAME_COLUMN,
            "{cols}: {file}'s name starts at column {NAME_COLUMN}: {line:?}"
        );
        let digit = key.map_or(' ', |key| char::from(b'0' + key));
        let slot = slot(look, key, drawn);
        ensure!(
            line.starts_with(&format!("  {digit} {slot} {name}"))
                || line.starts_with(&format!("! {digit} {slot} {name}")),
            "{cols}: {file}'s key, slot (two cells, the second written) and name: {line:?}"
        );
        ensure!(!line.contains('\u{FE0F}'), "{cols}: no U+FE0F: {line:?}");
        if look == Look::Ascii {
            ensure!(line.is_ascii(), "{cols}: a 7-bit row: {line:?}");
        }
    }
    close_spellbook(harness, pane)
}

/// The key map at `cols`, scrolled to its end: every keyed Spell's slot and name, three cells apart; no unkeyed one.
fn check_help(harness: &Harness, pane: u64, look: Look, cols: u16) -> Result<()> {
    harness.send(pane, "?")?;
    harness.wait_for_text(pane, "the key map", |screen| screen.contains("esc close"))?;
    let screen = help_to_end(harness, pane)?;
    ensure!(
        screen.contains("NUMBER KEYS"),
        "{cols}: the Spell section:\n{screen}"
    );
    for (_, name, key, _, drawn) in SPELLS.iter().filter(|spell| spell.2.is_some()) {
        let slot = slot(look, *key, drawn);
        let line = screen
            .lines()
            .find(|line| line.contains(&format!("{slot} {name}")))
            .with_context(|| format!("{cols}: {name}'s help entry ({key:?}):\n{screen}"))?;
        if look == Look::Unicode {
            ensure!(
                column_of(line, name)? == column_of(line, drawn)? + 3,
                "{cols}: the name three cells after the slot: {line:?}"
            );
        } else {
            // The Spell entry's own words are 7-bit (`—` is `-`); a screen line also holds the
            // neighbouring columns' static entries, whose `—` stays today's. No ✧ is drawn in this tier's slot.
            ensure!(
                !line.contains('✧'),
                "{cols}: no ✧ in the ASCII tier: {line:?}"
            );
        }
        ensure!(!line.contains('\u{FE0F}'), "{cols}: no U+FE0F: {line:?}");
    }
    ensure!(
        !screen.lines().any(|line| line.contains(" Notes")),
        "{cols}: an unkeyed Spell is not in the key map"
    );
    harness.send(pane, "\x1b")?;
    harness.wait_for_text(pane, "the key map closed", |screen| {
        !screen.contains("NUMBER KEYS")
    })?;
    Ok(())
}

/// The three surfaces at the six widths, then the running footer's slot at the six widths back down.
fn surfaces(harness: &Harness, pane: u64, look: Look, gate: &std::path::Path) -> Result<()> {
    for cols in WIDTHS {
        harness.resize_to(pane, u64::from(cols))?;
        check_spellbook(harness, pane, look, cols)?;
        check_help(harness, pane, look, cols)?;
    }
    // The footer: Build held at its one `run` Step, read at every width.
    harness.send(pane, "1")?;
    // The ASCII tier writes the separator as `-` (one cell, like `·`).
    let separator = if look == Look::Ascii { "-" } else { "·" };
    let step = format!("{} 'Build' {separator} step 1/1: run", spell_noun());
    wait_footer(harness, pane, "Build running", &step)?;
    let wanted = format!("{} {step}", slot(look, Some(1), "🔥"));
    for cols in WIDTHS.iter().rev() {
        harness.resize_to(pane, u64::from(*cols))?;
        let line = harness.wait_for("the footer's Spell line", |h| {
            Ok(lines(h, pane)?
                .into_iter()
                .find(|line| line.contains(&step)))
        })?;
        ensure!(line.starts_with(&wanted), "{cols}: {line:?}");
        if look == Look::Ascii {
            ensure!(line.is_ascii(), "{cols}: a 7-bit footer line: {line:?}");
        }
    }
    release(gate)
}

/// One tier's matrix: `config` (the tier), `NO_COLOR` or not, the look its slot has.
fn matrix(config: &str, no_color: bool, look: Look) -> Result<()> {
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let Some((harness, pane)) = cockpit(config, no_color, &gate, seen.path())? else {
        return Ok(());
    };
    surfaces(&harness, pane, look, &gate)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_the_slot_holds_at_six_widths_in_the_spellbook_the_help_and_the_footer() -> Result<()> {
    matrix("", false, Look::Unicode)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_the_nerdfont_tier_holds_the_same_slot() -> Result<()> {
    matrix("[theme]\ntier = \"nerdfont\"\n", false, Look::Unicode)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_no_color_holds_the_same_slot() -> Result<()> {
    matrix("", true, Look::Unicode)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_the_ascii_tier_draws_the_key_or_a_star_and_seven_bit_only() -> Result<()> {
    matrix("[theme]\ntier = \"ascii\"\n", false, Look::Ascii)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_a_spell_with_a_refused_glyph_is_still_cast_and_draws_the_fallback() -> Result<()> {
    // Q13, Q40: `odd.toml` claims key 7 with a skin-tone glyph (F68, not fatal): its digit casts it, and the
    // Spellbook's row and the footer draw ✧ in the slot.
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let Some((harness, pane)) = cockpit("", false, &gate, seen.path())? else {
        return Ok(());
    };
    harness.resize_to(pane, 92)?;
    harness.send(pane, "7")?;
    wait_exists(
        &harness,
        &seen.path().join("odd.toml"),
        "the refused-glyph Spell's witness",
    )?;
    let line = harness.wait_for("Odd's footer line", |h| {
        Ok(lines(h, pane)?
            .into_iter()
            .find(|line| line.contains(&format!("{} 'Odd' ", spell_noun()))))
    })?;
    ensure!(
        line.starts_with(&format!("✧  {} 'Odd' ", spell_noun())),
        "the footer draws the fallback in the slot: {line:?}"
    );
    open_list(&harness, pane)?;
    let screen = harness.wait_for_text(pane, "Odd's row", |screen| screen.contains(" Odd"))?;
    let row = screen
        .lines()
        .find(|line| line.contains(" Odd"))
        .context("Odd's row")?;
    ensure!(
        row.starts_with("  7 ✧  Odd") && row.contains("glyph refused"),
        "castable, ✧, annotated: {row:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j69_a_wide_glyph_redrawn_narrow_leaves_a_written_space() -> Result<()> {
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let Some((harness, pane)) = cockpit("", false, &gate, seen.path())? else {
        return Ok(());
    };
    harness.resize_to(pane, 92)?;
    open_list(&harness, pane)?;
    harness.wait_for_text(pane, "🔥 drawn", |screen| {
        screen.lines().any(|line| line.starts_with("  1 🔥 Build"))
    })?;
    spell_file(
        &harness,
        "fire.toml",
        &keyed(
            "Build",
            Some(1),
            Some("⎈"),
            "",
            &touch(&seen.path().join("fire")),
        ),
    )?;
    let screen = harness.wait_for_text(pane, "⎈ redrawn in 🔥's place", |screen| {
        screen.lines().any(|line| line.starts_with("  1 ⎈  Build"))
    })?;
    ensure!(!screen.contains('🔥'), "no stale half of 🔥:\n{screen}");
    Ok(())
}
