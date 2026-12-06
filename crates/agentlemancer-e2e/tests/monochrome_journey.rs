//! **J76 — under `NO_COLOR` a modifier reaches the terminal** (Arc 22 slice 4's desk, finding D-1, ruling OP-11;
//! acceptance A18; ADR-0054's note of 2026-11-13).
//!
//! crossterm 0.29 writes an empty-parameter SGR (`ESC [ m`, a reset of every attribute) for a colour command when
//! `NO_COLOR` is set, and ratatui queues a cell's colours after its modifiers: a bold cell whose colours differ from its
//! left neighbour's was written bold and reset before its text. Every `NO_COLOR` form that is a modifier alone — the
//! armed slot's bold, the Bar fade, unread Cards — was invisible. The rule is that under monochrome **no cell of any
//! frame carries a colour other than `Color::Reset`**.
//!
//! The built cockpit, immersive, 92 columns, one Spell file keyed 1, its slot armed by a click; the mux's own cell model
//! (`get-text --escapes`) is what the terminal made of the bytes. Under `NO_COLOR=1` the armed slot's two cells (the mark
//! `➤` and the glyph) must be bold; the same run without `NO_COLOR` is the control that proves the instrument can see
//! bold at all (it passes today).
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_bar.rs"]
mod spell_bar;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use agentlemancer_ui::render::display_cells;
use anyhow::{Context as _, Result, ensure};
use spell_bar::{IMMERSIVE, click, screen, slot_x};
use spell_cast::{spell_file, wait_accepted_world, wait_footer};
use spell_keys::keyed;

const WINDOW_COLS: u16 = 200;
const COLS: u16 = 92;
const ARMED_BUILD: &str = "armed 🔥 Build · run · click again or press 1 to cast";

/// One cell of a `get-text --escapes` capture and whether SGR 1 (bold) is in force at it.
type Cell = (char, bool);

/// Each line of an escaped capture as cells with their bold state. SGR `1` sets bold, `22` and `0` (and an empty
/// parameter list, which is `0`) clear it; every other CSI, OSC and escape with intermediates is dropped.
fn bold_cells(escaped: &str) -> Vec<Vec<Cell>> {
    let mut lines = vec![Vec::new()];
    let mut bold = false;
    let mut chars = escaped.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut body = String::new();
                    let mut last = None;
                    for next in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            last = Some(next);
                            break;
                        }
                        body.push(next);
                    }
                    if last == Some('m') {
                        if body.is_empty() {
                            bold = false;
                        }
                        // Parameters in order; a colon sub-parameter list (`38:2::r:g:b`) never holds a bare 1 or 22
                        // as its own parameter, so splitting on `;` and comparing whole parameters is exact.
                        for parameter in body.split(';') {
                            match parameter {
                                "1" => bold = true,
                                "22" | "0" | "" => bold = false,
                                _ => {}
                            }
                        }
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(intermediate) if ('\u{20}'..='\u{2f}').contains(&intermediate) => {
                    for next in chars.by_ref() {
                        if !('\u{20}'..='\u{2f}').contains(&next) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => lines.push(Vec::new()),
            '\r' => {}
            other => {
                if let Some(line) = lines.last_mut() {
                    line.push((other, bold));
                }
            }
        }
    }
    lines
}

/// The display column of each cell of `line` (a wide glyph occupies two columns; the cell sits at the first).
fn columns(line: &[Cell]) -> Vec<(u16, Cell)> {
    let mut at = 0_u16;
    line.iter()
        .map(|cell| {
            let here = at;
            at += display_cells(&cell.0.to_string()).max(1);
            (here, *cell)
        })
        .collect()
}

/// The cockpit `COLS` wide over one Spell file keyed 1, started with `NO_COLOR=1` when `no_color`, its slot armed by a
/// click and the armed clause on screen; the escaped capture's cells of the bar's row at the slot's two cells.
fn armed_slot(no_color: bool) -> Result<Option<Vec<(u16, Cell)>>> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? else {
        return Ok(None);
    };
    harness.write_config(IMMERSIVE)?;
    spell_file(
        &harness,
        "build.toml",
        &keyed("Build", Some(1), Some("🔥"), "", "true"),
    )?;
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
    harness.resize_to(pane, u64::from(COLS))?;
    wait_accepted_world(&harness, pane)?;

    let x = slot_x(COLS, 1, 0);
    let keys = harness.wait_for("the compact bar's slot 1", |h| {
        let (lines, keys) = screen(h, pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], x, "1🔥")))
    })?;
    click(&harness, pane, x, keys, false)?;
    wait_footer(&harness, pane, "the armed clause", ARMED_BUILD)?;

    let escaped = harness.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])?;
    let lines = bold_cells(&escaped);
    // The bar's row is the line whose cell at column x + 1 is the glyph; the armed clause line has it elsewhere.
    let row = lines
        .iter()
        .rev()
        .map(|line| columns(line))
        .find(|cells| {
            cells
                .iter()
                .any(|(at, (ch, _))| *at == x + 1 && *ch == '🔥')
        })
        .context(
            "the escaped capture holds the bar's row with the glyph at the slot's second column",
        )?;
    Ok(Some(
        row.into_iter()
            .filter(|(at, _)| *at == x || *at == x + 1)
            .collect(),
    ))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j76_under_no_color_the_armed_slots_bold_reaches_the_terminal() -> Result<()> {
    let Some(cells) = armed_slot(true)? else {
        return Ok(());
    };
    ensure!(
        cells.len() == 2 && cells.iter().all(|(_, (_, bold))| *bold),
        "under NO_COLOR the armed slot's mark and glyph are bold in the terminal's own cell model (a colour command \
         writes an empty SGR that resets bold before the text): {cells:?}"
    );
    ensure!(
        cells[0].1.0 == '➤',
        "the NO_COLOR armed mark is in the slot's first cell: {cells:?}"
    );
    Ok(())
}

/// The control: with colour, the same slot is bold in the same instrument, so a red `NO_COLOR` run is the cockpit's
/// and not the instrument's.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j76_with_colour_the_armed_slots_bold_is_the_instruments_control() -> Result<()> {
    let Some(cells) = armed_slot(false)? else {
        return Ok(());
    };
    ensure!(
        cells.len() == 2 && cells.iter().all(|(_, (_, bold))| *bold),
        "with colour the armed slot is bold in the terminal's cell model: {cells:?}"
    );
    Ok(())
}
