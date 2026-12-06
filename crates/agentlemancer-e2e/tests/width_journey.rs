//! **J28 — width decides the layout** (Arc 16, `ADR-0033`, W1; Arc 17, `ADR-0035`, Y1; Arc 18,
//! `ADR-0037` "No L"; R12).
//!
//! agentlemancer as a 40-column plain sidebar (`Placement::SidebarOf`) of a 150-column window, resized
//! by hand with `adjust-pane-size` — no zoom anywhere — across every cut and back over each: at
//! exactly 80 columns **M**, at exactly 79 **S**, at 80 M again, at 104 still M with the columns
//! right of its 92-column list blank, at exactly 105 M with the detail pane's **short form** (12
//! columns), at 124 the short form 31 columns wide, at exactly 125 the **curated detail**, and
//! back down through 124, 105 and 104. S and M without the pane draw the list alone, with nothing
//! of a detail pane on the screen. What tells S from M on screen is the Finder, whose form changes
//! at the same cut (R12: a table at 80 columns and up, the narrow overlay below), so at
//! every width without a pane `f` opens it, its form is read, and `esc` closes it again. Each
//! width is read off `cli list`, never assumed, and every pane of the tab reports
//! `is_zoomed: false` throughout.
//!
//! `#[ignore]`d like every journey.

use agentlemancer_e2e::{
    Harness, Placement, detail_column, list_column, window_cols_lua, worktree_row,
};
use agentlemancer_ui::render::{LIST_CAP, display_cells, split_list_column};
use anyhow::{Result, bail};

/// The skip guard every journey opens with, the mux window [`WINDOW_COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The mux window's width: room for agentlemancer at 125 columns beside the shell it splits.
const WINDOW_COLS: u16 = 150;

/// The width the sidebar split starts at (`Placement::SidebarOf`).
const SIDEBAR_COLS: u16 = 40;

/// The detail pane's heading for the selected project: its name, the title on the pane's box
/// (Arc 17), in either form (Arc 18).
const PROJECT_HEADING: &str = "proj";

/// The corner the detail pane's box opens with, at the default glyph tier: drawn by nothing
/// else, so a screen without it draws no detail pane.
const PANE_CORNER: char = '╭';

/// What a width draws (`ADR-0035` Y1, `ADR-0037` "No L").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// Below 80 columns: the sidebar.
    S,
    /// 80 to 92 columns: the list across the whole width, no detail pane.
    M,
    /// 93 to 104 columns: the list capped at 92, the columns right of it blank.
    MBlank,
    /// 105 to 124 columns: the capped list and the detail pane's short form this many columns
    /// wide, its box included.
    Short(u16),
    /// 125 columns and up: the capped list and the curated detail.
    Facts,
}

/// Whether the curated detail is drawn on the selected project, agentlemancer drawn `cols` wide: its
/// heading right of the list column, and its action line.
fn facts_on_project(screen: &str, cols: u16) -> bool {
    let detail = detail_column(screen, cols);
    detail.lines().next() == Some(PROJECT_HEADING)
        && detail
            .lines()
            .any(|line| line.starts_with("enter collapse"))
}

/// Whether the short form is drawn on the selected project, agentlemancer drawn `cols` wide, its box
/// `pane` columns wide: the project's name in the border, its worktree count inside it, the box
/// from one column right of the capped list to the frame's edge, and no action line anywhere —
/// the short form has none.
fn short_on_project(screen: &str, cols: u16, pane: u16) -> bool {
    let detail = detail_column(screen, cols);
    let top = screen
        .lines()
        .next()
        .map(|line| split_list_column(line, LIST_CAP).1)
        .unwrap_or_default();
    detail.lines().next() == Some(PROJECT_HEADING)
        && detail
            .lines()
            .any(|line| line.ends_with(" worktree") || line.ends_with(" worktrees"))
        && top.starts_with(&format!(" {PANE_CORNER}"))
        && top.trim_end().ends_with('╮')
        && display_cells(top.trim_end()) == pane + 1
        && !screen.lines().any(|line| line.contains("enter collapse"))
}

/// Whether `screen`, drawn `cols` wide, is the list alone: the project's row in the list, and
/// nothing of the detail pane anywhere — neither its box nor its actions — read off the whole
/// screen, since without the pane [`detail_column`] is empty by construction and could not see a
/// detail pane drawn by mistake.
fn list_alone(screen: &str, cols: u16) -> bool {
    worktree_row(&list_column(screen, cols), "⌂ proj").is_some()
        && !screen.contains(PANE_CORNER)
        && !screen.lines().any(|line| line.contains("enter collapse"))
}

/// Whether every line of `screen` above its last (the footer, which spans the frame) is blank
/// right of the capped list.
fn blank_right_of_the_list(screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().collect();
    lines.split_last().is_some_and(|(_, above)| {
        above
            .iter()
            .all(|line| split_list_column(line, LIST_CAP).1.trim().is_empty())
    })
}

/// The Finder's form on `screen`, drawn `cols` wide, read off its title line (the line starting
/// `find`) by the cell its close button `✕` ends at: `Some(Drawn::M)` for the table, which draws
/// `✕` in the last cell of its left ⌈`cols`/2⌉, `Some(Drawn::S)` for the narrow
/// Finder, which draws it at the frame's own edge. `None` while no Finder title line is drawn,
/// or one drawn at another width.
fn finder_form(screen: &str, cols: u16) -> Option<Drawn> {
    let line = screen.lines().find(|line| line.starts_with("find"))?;
    let before = line.get(..line.find('✕')?)?;
    let edge = display_cells(before).saturating_add(1);
    if edge == cols.div_ceil(2) {
        Some(Drawn::M)
    } else if edge == cols {
        Some(Drawn::S)
    } else {
        None
    }
}

/// `f`, the Finder's form at `cols`, then `esc` and the list alone again.
fn finder_form_at(harness: &Harness, pane: u64, cols: u16) -> Result<Drawn> {
    harness.send(pane, "f")?;
    let screen = harness.wait_for_text(pane, "the Finder drawn at the pane's width", |text| {
        finder_form(text, cols).is_some()
    })?;
    let Some(form) = finder_form(&screen, cols) else {
        bail!("the Finder's form was read and then lost:\n{screen}");
    };
    harness.send(pane, "\u{1b}")?;
    harness.wait_for_text(pane, "the Finder closed and the list back", |text| {
        !text.lines().any(|line| line.starts_with("find")) && list_alone(text, cols)
    })?;
    Ok(form)
}

/// Fails unless no pane of `pane`'s tab is zoomed.
fn never_zoomed(harness: &Harness, pane: u64) -> Result<()> {
    let shapes = harness.shapes()?;
    let tab = harness.shape(pane)?.tab_id;
    if shapes
        .iter()
        .any(|shape| shape.tab_id == tab && shape.is_zoomed)
    {
        bail!("no pane may be zoomed in J28: {shapes:?}");
    }
    Ok(())
}

/// Resizes agentlemancer to exactly `cols` (confirmed on `cli list`), never zoomed, and fails unless
/// its screen draws `drawn`: the curated detail or the short form on the project, or the list
/// alone (blank right of its cap for [`Drawn::MBlank`]) with the Finder in the form of S or M.
/// The width is read again afterwards, so it was read at it.
fn reach(harness: &Harness, pane: u64, cols: u16, drawn: Drawn) -> Result<()> {
    harness.resize_to(pane, u64::from(cols))?;
    never_zoomed(harness, pane)?;
    let what = format!("{drawn:?} at exactly {cols} columns");
    match drawn {
        Drawn::Facts => {
            harness.wait_for_text(pane, &what, |text| facts_on_project(text, cols))?;
        }
        Drawn::Short(width) => {
            harness.wait_for_text(pane, &what, |text| short_on_project(text, cols, width))?;
        }
        Drawn::S | Drawn::M | Drawn::MBlank => {
            harness.wait_for_text(pane, &what, |text| {
                list_alone(text, cols) && (drawn != Drawn::MBlank || blank_right_of_the_list(text))
            })?;
            // The resize reached agentlemancer before `f` does: `cli list` showed the new width, so
            // the pty's size had changed before the key was written.
            let finder = finder_form_at(harness, pane, cols)?;
            let expected = if drawn == Drawn::S {
                Drawn::S
            } else {
                Drawn::M
            };
            if finder != expected {
                bail!("at {cols} columns the Finder is drawn as in {finder:?}, not {expected:?}");
            }
        }
    }
    if harness.shape(pane)?.cols != u64::from(cols) {
        bail!("{what} was read at {:?}", harness.shape(pane)?);
    }
    never_zoomed(harness, pane)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j28_79_s_80_m_104_blank_105_and_124_short_and_125_the_curated_detail() -> Result<()> {
    // REWRITTEN (Arc 18 slice 2, ADR-0037 "No L"; was `j28_79_columns_draw_s_80_to_119_m_and_
    // 120_l` at 79, 80, 119 and 120): L is gone; the widths are R12's.
    let harness = harness!();
    // One Session, so the project is drawn and can be selected.
    harness.start_fixture(Placement::NewTab, "j28-agent")?;
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    harness.wait_for("agentlemancer as the 40-column sidebar", |h| {
        Ok((h.shape(pane)?.cols == u64::from(SIDEBAR_COLS)).then_some(()))
    })?;
    harness.wait_for_text(pane, "the project drawn", |text| {
        worktree_row(&list_column(text, SIDEBAR_COLS), "⌂ proj").is_some()
    })?;
    harness.select_first_crypt_header(pane)?;
    harness.wait_for_text(pane, "the sidebar at 40", |text| {
        list_alone(text, SIDEBAR_COLS)
    })?;
    never_zoomed(&harness, pane)?;

    // Each cut crossed both ways: the layout is the width's, nothing remembered.
    for (cols, drawn) in [
        (80, Drawn::M),
        (79, Drawn::S),
        (80, Drawn::M),
        (104, Drawn::MBlank),
        (105, Drawn::Short(12)),
        (124, Drawn::Short(31)),
        (125, Drawn::Facts),
        (124, Drawn::Short(31)),
        (105, Drawn::Short(12)),
        (104, Drawn::MBlank),
    ] {
        reach(&harness, pane, cols, drawn)?;
    }
    Ok(())
}
