//! **J27 — zoom** (Arc 16, `ADR-0033`; Arc 17, `ADR-0035`).
//!
//! agentlemancer as the plain `--left --cells 40` sidebar of a tab (`Placement::SidebarOf`, the
//! toggle's plain-split branch): `z` zooms its own pane to the whole 100-column tab, where it
//! draws **M** — the list across the width, no detail pane (`ADR-0035`; before Arc 17, 100
//! columns drew the cockpit's detail pane, which since Arc 18 is revealed beside the capped list
//! only from 105, `ADR-0037`); `z` again gives the sidebar back. Every implicit unzoom — a Summon
//! into the tab, a Call of a pane from another tab, a Jump within the tab, a split by hand —
//! brings the sidebar back with no keystroke, and the next `z` zooms again: nothing is
//! remembered, the layout follows the width. Last, agentlemancer alone in a tab of its own: `z` is no
//! error (the mux reports it zoomed, Q3's premise), and a Summon then lands beside it through the
//! anchor fallback (Q3 (a)).
//!
//! Every step waits on `cli list` and agentlemancer's screen, never on time. Before each `z` the
//! journey waits for agentlemancer's ticks to have listed the mux after the last change (counted by
//! the recording `wezterm`): the direction of a zoom is the latest tick's `is_zoomed`, by design.
//!
//! `#[ignore]`d like every journey.

use agentlemancer_e2e::{
    Harness, MUX_COLS, Marked, Placement, WeztermCrossings, list_column, row_state, worktree_row,
};
use anyhow::{Result, bail};

/// The skip guard, with the recording `wezterm` installed.
macro_rules! harness {
    () => {
        match Harness::start_counting_wezterm_crossings()? {
            Some(found) => found,
            None => return Ok(()),
        }
    };
}

/// The window's width (`initial_cols` of the private mux): M.
const WINDOW_COLS: u16 = MUX_COLS;

/// The sidebar split's width (`Placement::SidebarOf`): S.
const SIDEBAR_COLS: u16 = 40;

/// The corner the detail pane's box opens with, at the default glyph tier:
/// drawn by nothing else, so it is never on screen while the list is drawn alone (S, or M below
/// 105).
const PANE_CORNER: char = '╭';

/// How many `cli list` crossings agentlemancer must start after a change before the change counts as
/// observed: the first may have started before it, the second's answer is installed by the time
/// the third starts.
const TICKS_TO_OBSERVE: usize = 3;

/// Whether `screen`, drawn `cols` wide, is the list alone — S or M (`ADR-0035`): the project's
/// row in the list, and nothing of a detail pane anywhere on the screen — neither its box nor an
/// action line. Read off the whole screen: below 105, where no pane is revealed,
/// `agentlemancer_e2e::detail_column` is empty by construction, so it could not see a detail pane
/// drawn by mistake.
fn list_alone(screen: &str, cols: u16) -> bool {
    worktree_row(&list_column(screen, cols), "⌂ proj").is_some()
        && !screen.contains(PANE_CORNER)
        && screen.lines().all(|line| !line.starts_with("enter "))
}

/// The agent rows drawn under the project's worktree row (`⌂ proj`) in the list drawn `cols`
/// wide, top to bottom — the order `Harness::select_tree_card` counts in: each agent's line,
/// `     g title … age` (`ADR-0037`, R4), up to the next row that is not one.
fn quiet_rows_under_project(screen: &str, cols: u16) -> Vec<String> {
    let list = list_column(screen, cols);
    let lines: Vec<&str> = list.lines().collect();
    let Some(row) = lines
        .iter()
        .position(|line| worktree_row(line, "⌂ proj").is_some())
    else {
        return Vec::new();
    };
    lines[row + 1..]
        .iter()
        .take_while(|line| row_state(line).is_some() && line.starts_with("   "))
        .map(|line| (*line).to_owned())
        .collect()
}

/// How many `cli list` calls agentlemancer's children have started so far.
fn lists(crossings: &WeztermCrossings) -> Result<usize> {
    Ok(crossings
        .all()?
        .iter()
        .filter(|crossing| crossing.class == "wezterm_list")
        .count())
}

/// Waits until agentlemancer has listed the mux [`TICKS_TO_OBSERVE`] more times.
fn observed(harness: &Harness, crossings: &WeztermCrossings) -> Result<()> {
    let from = lists(crossings)?;
    harness.wait_for("agentlemancer's ticks to list the mux again", |_| {
        Ok((lists(crossings)? >= from + TICKS_TO_OBSERVE).then_some(()))
    })
}

/// `z`, after the latest change has been observed, then waits until the mux reports `pane`
/// zoomed at the window's width and its screen draws M with the selection still on a row of the
/// kind `selected` (a Crypt header, or a Card's row).
///
/// Before Arc 17 the zoomed screen was the cockpit, whose detail heading named the selected row
/// itself; M draws no detail pane (`ADR-0035`) and a selected row is told from the others by its
/// tint alone (EDITED Arc 18 slice 4, R3: read through `agentlemancer_e2e::SidebarScreen`), so
/// what the screen still proves is the row kind the selection is on.
fn zoom_in(
    harness: &Harness,
    crossings: &WeztermCrossings,
    pane: u64,
    selected: Marked,
) -> Result<String> {
    observed(harness, crossings)?;
    harness.send(pane, "z")?;
    harness.wait_for(
        "the mux to report agentlemancer zoomed and full width",
        |h| {
            let shape = h.shape(pane)?;
            Ok((shape.is_zoomed && shape.cols == u64::from(WINDOW_COLS)).then_some(()))
        },
    )?;
    let screen = harness.wait_for_sidebar(pane, "M, the list across the zoomed tab", |screen| {
        list_alone(screen.text(), WINDOW_COLS) && screen.marked() == selected
    })?;
    let screen = screen.text().to_owned();
    if screen.contains("cannot zoom") {
        bail!("a zoom that worked must not also say it could not:\n{screen}");
    }
    Ok(screen)
}

/// Waits until the mux reports no zoomed pane in `pane`'s tab, `pane` narrower than M (80
/// columns), and its screen the sidebar at the width the mux reports — with no keystroke sent.
fn implicitly_unzoomed(harness: &Harness, pane: u64) -> Result<()> {
    let cols = harness.wait_for("the tab unzoomed and agentlemancer narrow again", |h| {
        let shapes = h.shapes()?;
        let Some(own) = shapes.iter().find(|shape| shape.pane_id == pane) else {
            return Ok(None);
        };
        let unzoomed = shapes
            .iter()
            .filter(|shape| shape.tab_id == own.tab_id)
            .all(|shape| !shape.is_zoomed);
        Ok((unzoomed && own.cols < 80).then_some(own.cols))
    })?;
    let cols = u16::try_from(cols)?;
    harness.wait_for_text(pane, "the sidebar back with no keystroke", |screen| {
        list_alone(screen, cols)
    })?;
    Ok(())
}

/// A Summon from the selected project (the default arrival): `s`, the chooser, `enter`; waits for
/// one more pane in `pane`'s tab and answers it.
fn summon(harness: &Harness, pane: u64) -> Result<u64> {
    let tab = harness.pane(pane)?.tab_id;
    let before: Vec<u64> = harness.panes()?.iter().map(|p| p.pane_id).collect();
    harness.send(pane, "s")?;
    harness.wait_for_text(pane, "the Summon chooser", |text| {
        text.contains("cc (claude-code)")
    })?;
    harness.send(pane, "\r")?;
    let arrived = harness.wait_for_pane("the Summoned pane in agentlemancer's tab", |found| {
        found.tab_id == tab && !before.contains(&found.pane_id)
    })?;
    Ok(arrived.pane_id)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j27_z_zooms_and_every_implicit_unzoom_gives_the_sidebar_back() -> Result<()> {
    let (harness, crossings) = harness!();
    // A Card whose pane lives in another tab, for the Call.
    let caller = harness.start_fixture(Placement::NewTab, "j27-call")?;
    harness.send_line(caller, "prompt call target")?;
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let sidebar = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    harness.wait_for("agentlemancer as the 40-column sidebar", |h| {
        let shape = h.shape(sidebar)?;
        Ok((shape.cols == u64::from(SIDEBAR_COLS) && !shape.is_zoomed).then_some(()))
    })?;
    harness.wait_for_text(sidebar, "the Call target's Card", |text| {
        list_column(text, SIDEBAR_COLS).contains("call target")
    })?;
    harness.select_first_crypt_header(sidebar)?;

    // (1) `z` zooms, `z` again gives the sidebar back.
    zoom_in(&harness, &crossings, sidebar, Marked::CryptHeader)?;
    observed(&harness, &crossings)?;
    harness.send(sidebar, "z")?;
    harness.wait_for("the mux to report agentlemancer unzoomed at 40", |h| {
        let shape = h.shape(sidebar)?;
        Ok((!shape.is_zoomed && shape.cols == u64::from(SIDEBAR_COLS)).then_some(()))
    })?;
    harness.wait_for_text(sidebar, "the sidebar after the second z", |text| {
        list_alone(text, SIDEBAR_COLS)
    })?;
    // The receipt says what was done, on one line of the 40-column footer (desk check,
    // 2026-10-16): the old "…is back beside the others" wrapped, and stated a state.
    harness.wait_for_text(sidebar, "the unzoom receipt on one line", |text| {
        text.lines()
            .any(|line| line.contains("Zoom: unzoomed agentlemancer's pane"))
    })?;

    // (2) A Summon into the tab unzooms it; nothing is remembered.
    zoom_in(&harness, &crossings, sidebar, Marked::CryptHeader)?;
    summon(&harness, sidebar)?;
    implicitly_unzoomed(&harness, sidebar)?;
    if harness.shape(sidebar)?.cols != u64::from(SIDEBAR_COLS) {
        bail!(
            "a Summon appended right of the shell must leave the sidebar at 40: {:?}",
            harness.shape(sidebar)?
        );
    }
    zoom_in(&harness, &crossings, sidebar, Marked::CryptHeader)?;

    // (3) A Call of a pane from another tab unzooms it. The Call target's row is selected in the
    // zoomed M list. Before Arc 17 the walk was confirmed by the detail heading naming the Card;
    // M has none (`ADR-0035`) and a selected agent row is told by colour alone, so the walk takes
    // the quiet row at the call target's drawn position among the project's two (it, Idle, and
    // the Summoned Session's, Unknown), and the Call's own effect below (the caller's pane
    // arriving in agentlemancer's tab, which a Call of a pane already in the tab could never produce)
    // confirms the row it was.
    let screen = harness.wait_for_text(sidebar, "both quiet rows under the project", |text| {
        quiet_rows_under_project(text, WINDOW_COLS).len() == 2
    })?;
    let Some(index) = quiet_rows_under_project(&screen, WINDOW_COLS)
        .iter()
        .position(|line| line.contains("call target"))
    else {
        bail!("the call target's quiet row is not under the project:\n{screen}");
    };
    harness.select_tree_card(sidebar, index)?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane("the Called pane in agentlemancer's tab", |found| {
        found.pane_id == caller
            && harness
                .pane(sidebar)
                .is_ok_and(|own| own.tab_id == found.tab_id)
    })?;
    implicitly_unzoomed(&harness, sidebar)?;
    zoom_in(&harness, &crossings, sidebar, Marked::Card)?;

    // (4) A Jump to a pane within the tab unzooms it.
    harness.send(sidebar, "\r")?;
    harness.wait_for_pane("the Jump to activate the Called pane", |found| {
        found.pane_id == caller && found.is_active
    })?;
    implicitly_unzoomed(&harness, sidebar)?;
    zoom_in(&harness, &crossings, sidebar, Marked::Card)?;

    // (5) A split by hand unzooms it.
    harness.cli(&[
        "split-pane",
        "--pane-id",
        &shell.to_string(),
        "--bottom",
        "--",
        "/bin/sh",
    ])?;
    implicitly_unzoomed(&harness, sidebar)?;
    zoom_in(&harness, &crossings, sidebar, Marked::Card)?;

    // (6) Alone in its tab: `z` is no error, the mux reports it zoomed, and a Summon lands beside
    // it through the anchor fallback (Q3 (a)).
    let alone = harness.start_agentlemancer(Placement::NewTab)?;
    harness.select_first_crypt_header(alone)?;
    let screen = zoom_in(&harness, &crossings, alone, Marked::CryptHeader)?;
    if !screen.contains("Zoom: zoomed agentlemancer's pane") {
        bail!("a zoom alone in its tab reports what it did:\n{screen}");
    }
    let tab = harness.pane(alone)?.tab_id;
    if harness.panes()?.iter().filter(|p| p.tab_id == tab).count() != 1 {
        bail!(
            "agentlemancer must be alone in its tab:\n{}",
            harness.diagnostics()
        );
    }
    let arrived = summon(&harness, alone)?;
    implicitly_unzoomed(&harness, alone)?;
    if harness.pane(arrived)?.left_col <= harness.pane(alone)?.left_col {
        bail!(
            "the Summoned pane lands right of agentlemancer: {:?}",
            harness.pane(arrived)?
        );
    }
    Ok(())
}
