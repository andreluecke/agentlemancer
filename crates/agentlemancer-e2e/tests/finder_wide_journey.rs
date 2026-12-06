//! **J31 — the full-screen Finder** (Arc 16, `ADR-0033`, W5, Q4 (a)).
//!
//! At 140 columns `f` opens the Finder as a table — the title line starting `find`, one line per
//! Session with its state and harness — and the selected Session's detail (with its preview, the
//! Session being alive) in the right half. `↓` then `↑` move the selection, and the detail pane
//! follows each time; a typed `j` lands in the query line, the Finder's keys unchanged; `ctrl-o`
//! (the byte `\x0f`, through the real terminal) opens the info overlay on the selected row, and
//! `esc` gives the Finder back with the same query and the same selected row; a last `esc` returns
//! to the cockpit as it was.
//!
//! The Finder is a table from 80 columns (R12, unchanged by `ADR-0035`), but the cockpit
//! the journey leaves and comes back to is read off the detail pane's curated detail, which only
//! 125 columns and up draw (`ADR-0037`: the pane is revealed beside the capped list from 105, in
//! its short form below 125): so, like J29 and J30 (Q7 (a)), the mux window is opened
//! 140 wide and agentlemancer runs alone in a tab of it, rather than at the default 100 (M, no detail
//! pane).
//!
//! `#[ignore]`d like every journey.

use agentlemancer_e2e::{
    Harness, Placement, detail_column, finder_row, finder_table, list_column, window_cols_lua,
};
use anyhow::{Result, bail};

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The width agentlemancer runs at, alone in a tab of the window: M with the detail pane revealed in
/// its curated form, which holds the cockpit's heading (`ADR-0037`). Confirmed on `cli list`
/// before anything is read.
const COLS: u16 = 140;

/// The two Sessions' titles; both hold a `j`, so the typed `j` keeps both rows.
const FIRST: &str = "job alpha";
const SECOND: &str = "job beta";

/// The right half of the full-screen Finder: each line past the table's edge (the cell of the
/// title line's close button `✕`), blanks trimmed. Empty when no Finder title line is drawn.
fn finder_detail(screen: &str) -> Vec<String> {
    let Some(edge) = screen
        .lines()
        .find(|line| line.starts_with("find"))
        .and_then(|line| line.find('✕').map(|byte| line[..byte].chars().count() + 1))
    else {
        return Vec::new();
    };
    screen
        .lines()
        .map(|line| {
            line.chars()
                .skip(edge)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .collect()
}

/// The Finder detail pane's heading: its first line.
fn finder_heading(screen: &str) -> String {
    finder_detail(screen).into_iter().next().unwrap_or_default()
}

/// Whether the Finder's detail pane is on the Session titled `title`.
fn finder_on(screen: &str, title: &str) -> bool {
    finder_heading(screen).ends_with(&format!(" {title}"))
}

/// The Finder's query line (the one starting `>`), trimmed.
fn query_line(screen: &str) -> Option<String> {
    finder_table(screen)
        .lines()
        .find(|line| line.starts_with('>'))
        .map(|line| line.trim_end().to_owned())
}

/// Whether the Finder is open: its title line is drawn.
fn finder_open(screen: &str) -> bool {
    screen.lines().any(|line| line.starts_with("find"))
}

/// The cockpit's detail heading: the first line right of the list column.
fn cockpit_heading(screen: &str) -> String {
    detail_column(screen, COLS)
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j31_the_finder_is_a_table_with_the_selected_sessions_detail() -> Result<()> {
    let harness = harness!();
    let first = harness.start_fixture(Placement::NewTab, "j31-first")?;
    harness.send_line(first, &format!("prompt {FIRST}"))?;
    let second = harness.start_fixture(Placement::NewTab, "j31-second")?;
    harness.send_line(second, &format!("prompt {SECOND}"))?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for(
        "agentlemancer at the width the window was opened with",
        |h| Ok((h.shape(sidebar)?.cols == u64::from(COLS)).then_some(())),
    )?;
    harness.wait_for_text(sidebar, "both Sessions' Cards", |screen| {
        let list = list_column(screen, COLS);
        list.contains(FIRST) && list.contains(SECOND)
    })?;
    // The cockpit as it stands before the Finder: the first Card selected.
    harness.select_first_crypt_header(sidebar)?;
    harness.step_to_next_tree_card(sidebar)?;
    let before = harness.wait_for_text(sidebar, "a Card in the cockpit's detail pane", |s| {
        let heading = cockpit_heading(s);
        heading.ends_with(FIRST) || heading.ends_with(SECOND)
    })?;
    let cockpit_before = cockpit_heading(&before);

    // `f`: the table, one line per Session with its state and harness, and the detail beside it.
    harness.send(sidebar, "f")?;
    let screen = harness.wait_for_text(sidebar, "the full-screen Finder", |screen| {
        let table = finder_table(screen);
        finder_open(screen)
            && [FIRST, SECOND].iter().all(|title| {
                finder_row(&table, title)
                    .is_some_and(|(_, row)| row.contains("Idle") && row.contains(" cc "))
            })
            && (finder_on(screen, FIRST) || finder_on(screen, SECOND))
    })?;
    let (top, other, top_pane) = if finder_on(&screen, FIRST) {
        (FIRST, SECOND, first)
    } else {
        (SECOND, FIRST, second)
    };
    harness.wait_for_text(sidebar, "the selected Session's preview", |screen| {
        finder_on(screen, top)
            && finder_detail(screen)
                .iter()
                .any(|line| line.starts_with(&format!("Preview · pane {top_pane} ·")))
    })?;

    // `↓` then `↑`: the selection moves and the detail pane follows each time.
    harness.send(sidebar, "\u{1b}[B")?;
    harness.wait_for_text(sidebar, "the detail on the row below", |screen| {
        finder_on(screen, other)
    })?;
    harness.send(sidebar, "\u{1b}[A")?;
    harness.wait_for_text(sidebar, "the detail back on the top row", |screen| {
        finder_on(screen, top)
    })?;

    // A typed `j` lands in the query line: the Finder's keys are unchanged (W5).
    harness.send(sidebar, "j")?;
    let screen = harness.wait_for_text(sidebar, "the typed j in the query", |screen| {
        query_line(screen).as_deref() == Some("> j")
    })?;
    let query = query_line(&screen);
    let selected = finder_heading(&screen);
    if !finder_on(&screen, FIRST) && !finder_on(&screen, SECOND) {
        bail!("the query `j` keeps a Session selected:\n{screen}");
    }

    // `ctrl-o`: the info overlay on the selected row; `esc`: the Finder as it was.
    harness.send(sidebar, "\u{f}")?;
    harness.wait_for_text(sidebar, "the info overlay on the selected row", |screen| {
        !finder_open(screen)
            && screen.lines().next().map(str::trim_end) == Some(selected.as_str())
            && screen.contains("esc close")
    })?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the Finder back, same query and row", |screen| {
        finder_open(screen) && query_line(screen) == query && finder_heading(screen) == selected
    })?;

    // `esc`: the cockpit, as it was before `f`.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the cockpit as before the Finder", |screen| {
        !finder_open(screen) && cockpit_heading(screen) == cockpit_before
    })?;
    Ok(())
}
