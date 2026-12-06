//! Shared helpers of the Arc 22 slice 4 journeys (J72–J75):
//! the presentations, the bar's geometry, a screen line read by display column, styled
//! cells read by display column, and SGR clicks on a cell. Included with `#[path]` beside `spell_cast.rs` and
//! `spell_keys.rs`; not every journey uses every helper.

#![expect(
    dead_code,
    reason = "included with `#[path]` by several tests, and none of them uses every helper"
)]

use std::time::{Duration, Instant};

use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{Harness, Placement, StyledChar, styled_chars};
use agentlemancer_ui::render::display_cells;
use agentlemancer_ui::theme::Rgb;
use anyhow::Result;

/// The immersive presentation, animation on — spelled, so the run's presentation is never injected over it.
pub const IMMERSIVE: &str = "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"on\"\n";

/// The immersive presentation with animation off.
pub const IMMERSIVE_STILL: &str = "[theme]\nmode = \"immersive\"\n[list]\nanimation = \"off\"\n";

/// The plain presentation.
pub const PLAIN: &str = "[theme]\nmode = \"plain\"\n";

/// The keycap line's words (immersive, Unicode tier).
pub const KEYS: &str = "j/k move  ? keys  q quit";

/// What the bar draws at `width` for `slots` slots: `None` below 80, else (slot cells, rows, drawn, hidden).
#[must_use]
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
        let mut total = cells * k16 + k16.saturating_sub(1);
        if k < slots {
            total += u16::from(k > 0) + 2;
        }
        total
    };
    let mut k = slots;
    while k > 0 && need(k) > budget {
        k -= 1;
    }
    Some((cells, rows, k, slots - k))
}

/// The bar's first column at `width` (right-aligned, a one-cell right margin).
#[must_use]
pub fn bar_start(width: u16, slots: usize) -> u16 {
    let (cells, _, k, hidden) = fit(width, slots).unwrap_or((0, 0, 0, 0));
    let k16 = u16::try_from(k).unwrap_or(0);
    let mut drawn = cells * k16 + k16.saturating_sub(1);
    if hidden > 0 {
        drawn += u16::from(k > 0) + 2;
    }
    width - 1 - drawn
}

/// Slot `index`'s first column (0-based).
#[must_use]
pub fn slot_x(width: u16, slots: usize, index: usize) -> u16 {
    let (cells, _, _, _) = fit(width, slots).unwrap_or((0, 0, 0, 0));
    bar_start(width, slots) + (cells + 1) * u16::try_from(index).unwrap_or(0)
}

/// The display column `needle` starts at in `line`, if it is there.
#[must_use]
pub fn column(line: &str, needle: &str) -> Option<u16> {
    line.find(needle).map(|at| display_cells(&line[..at]))
}

/// Whether `text` starts at display column `x` of `line`. Trailing blanks of `text` are not compared: a screen row
/// read through `get-text` has none (see [`screen`]), so a slot whose written cells end in a blank is the row's end.
#[must_use]
pub fn drawn_at(line: &str, x: u16, text: &str) -> bool {
    let mut at = 0_u16;
    let mut rest = line;
    while at < x {
        let Some(ch) = rest.chars().next() else {
            return false;
        };
        at += display_cells(&ch.to_string()).max(1);
        rest = &rest[ch.len_utf8()..];
    }
    at == x && rest.starts_with(text.trim_end())
}

/// The screen's rows, trailing blanks dropped, and the index of the keycap row (the last row holding [`KEYS`]).
///
/// # Errors
///
/// A failed `get-text`.
pub fn screen(harness: &Harness, pane: u64) -> Result<(Vec<String>, Option<usize>)> {
    let lines: Vec<String> = harness
        .text(pane)?
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect();
    let keys = lines.iter().rposition(|line| line.starts_with(KEYS));
    Ok((lines, keys))
}

/// Starts the cockpit as the left sidebar of a shell pane in the harness's window (which MUST be wider than every width
/// the journey resizes to) and resizes it to exactly `cols`: a lone `Placement::NewTab` pane has no neighbour, so
/// `Harness::resize_to` cannot change its width. The caller then waits for the first accepted world.
///
/// # Errors
///
/// A failed spawn, start or resize.
pub fn start_sidebar_resizable(harness: &Harness, cols: u16) -> Result<u64> {
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    harness.resize_to(pane, u64::from(cols))?;
    Ok(pane)
}

/// One left or right click on cell `(col, row)` (0-based), press and release, as a terminal reports it.
///
/// # Errors
///
/// A failed `send-text`.
pub fn click(harness: &Harness, pane: u64, col: u16, row: usize, right: bool) -> Result<()> {
    let button = if right {
        ClickButton::Right
    } else {
        ClickButton::Left
    };
    let row = u16::try_from(row).unwrap_or(u16::MAX);
    harness.send(pane, &mouse_report(row, col, button, false))
}

/// The terminal's focus-out and focus-in reports.
pub const FOCUS_OUT: &str = "\u{1b}[O";
pub const FOCUS_IN: &str = "\u{1b}[I";

/// One styled capture of a pane: when, and its lines.
pub struct Capture {
    pub at: Duration,
    pub lines: Vec<Vec<StyledChar>>,
}

impl Capture {
    /// Line `y` as text.
    #[must_use]
    pub fn text(&self, y: usize) -> String {
        self.lines
            .get(y)
            .map(|line| line.iter().map(|c| c.ch).collect())
            .unwrap_or_default()
    }

    /// The background of the cell at display column `x` of line `y`.
    #[must_use]
    pub fn bg_at(&self, y: usize, x: u16) -> Option<Rgb> {
        let line = self.lines.get(y)?;
        let mut at = 0_u16;
        for styled in line {
            if at == x {
                return styled.bg;
            }
            at += display_cells(&styled.ch.to_string()).max(1);
            if at > x {
                // The continuation cell of a wide glyph carries the glyph's own background.
                return styled.bg;
            }
        }
        None
    }

    /// The whole capture's text, flattened.
    #[must_use]
    pub fn flat(&self) -> String {
        (0..self.lines.len())
            .map(|y| self.text(y))
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Captures `pane` with its colours for `window`, as fast as the mux answers — a measurement window, never a sleep
/// standing in for a state.
///
/// # Errors
///
/// A failed `get-text`.
pub fn record(harness: &Harness, pane: u64, window: Duration) -> Result<Vec<Capture>> {
    let began = Instant::now();
    let mut captures = Vec::new();
    while began.elapsed() < window {
        let escaped = harness.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])?;
        captures.push(Capture {
            at: began.elapsed(),
            lines: styled_chars(&escaped),
        });
    }
    Ok(captures)
}

/// Like [`record`], but runs `act` right after the first capture and returns when it ran (on the recording's clock), so
/// a test can tell the captures that cannot show the action's effect from those that can.
///
/// # Errors
///
/// A failed `get-text`, or `act`'s own error.
pub fn record_around(
    harness: &Harness,
    pane: u64,
    window: Duration,
    act: impl FnOnce() -> Result<()>,
) -> Result<(Vec<Capture>, Duration)> {
    let began = Instant::now();
    let mut act = Some(act);
    let mut acted = Duration::ZERO;
    let mut captures = Vec::new();
    while began.elapsed() < window {
        let escaped = harness.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])?;
        captures.push(Capture {
            at: began.elapsed(),
            lines: styled_chars(&escaped),
        });
        if let Some(act) = act.take() {
            acted = began.elapsed();
            act()?;
        }
    }
    Ok((captures, acted))
}

/// Every background of the rectangle of `rows` × columns `x .. x + width` in `capture`, row by row.
#[must_use]
pub fn rect_bgs(capture: &Capture, rows: &[usize], x: u16, width: u16) -> Vec<Option<Rgb>> {
    rows.iter()
        .flat_map(|row| (x..x + width).map(move |col| capture.bg_at(*row, col)))
        .collect()
}

/// How far `a` is from `b`: the sum of the channels' absolute differences (`u32::MAX` when either is unknown).
#[must_use]
pub fn distance(a: Option<Rgb>, b: Option<Rgb>) -> u32 {
    match (a, b) {
        (Some(a), Some(b)) => {
            u32::from(a.red.abs_diff(b.red))
                + u32::from(a.green.abs_diff(b.green))
                + u32::from(a.blue.abs_diff(b.blue))
        }
        _ => u32::MAX,
    }
}
