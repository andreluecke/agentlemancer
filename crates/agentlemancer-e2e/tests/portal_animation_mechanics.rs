//! **Mechanics spike: the "portal"** — can agentlemancer draw a 1.5-second purple ellipse *inside*
//! a pane it has just designated as the Portal, without harming the harness living there?
//!
//! **The recommendation below was accepted**: the renderer shipped as
//! `agentlemancer_system::portal`, opt-in behind `[portal] animation` in `config.toml` (default false),
//! fired from both designation paths — `gentle portal <pane-id>` and the sidebar's picker. This file
//! stays what it always was, the *measurement*, and it now measures the shipped module rather
//! than a prototype: what remains here is the **mechanics** half, `#[ignore]`d and driven
//! through [`Harness`] against a private headless `WezTerm`. Every one of these tests writes
//! escape sequences into a real pane, and every one of those panes was created by this file
//! inside its own mux server.
//!
//! Precisely what of the shipped effect path these tests execute, since "it is tested" is the
//! kind of claim this file exists not to make loosely:
//!
//! - `portal::play_on_tty` — every residue and input-safety test below plays through it (see
//!   [`play_into`]); there is no second copy of that loop in this crate any more. The one test
//!   that still writes frames by hand is Q8, deliberately: it times the *device write* with the
//!   animation's sleeps removed, which is a measurement of the pty, not of the shipped loop.
//! - `portal::pane_size` — Q9, against a real pty, compared to `wezterm cli list`'s own numbers.
//! - `portal::fire` — Q10, and only through the real `gentle portal` binary. `fire` re-reads
//!   `wezterm cli list` on its own thread, and this test process has no `$WEZTERM_UNIX_SOCKET`
//!   of its own: calling `fire` in-process would list the *developer's* mux, which is the one
//!   thing this suite may never touch. Running the binary through [`Harness::run_agentlemancer`]
//!   gives it the private socket, so the re-validation, the device check, the sizing and the
//!   writer all run against panes this file created.
//!
//! The other half — the pure invariants over the renderer's bytes — moved into
//! `agentlemancer_system::portal::frames` with the code it describes, and runs under a plain
//! `cargo test --workspace`.
//!
//! ```text
//! cargo test -p agentlemancer-system --lib portal    # the pure half, where the renderer lives now
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test portal_animation_mechanics -- --ignored --test-threads=1
//! ```
//!
//! # The question, precisely
//!
//! `gentle portal <pane-id>` (and `CMD+.`) designates one pane. The user wants that designation
//! confirmed *where they are looking* — in the pane itself — not only in agentlemancer's sidebar.
//! Three mechanisms could put pixels there.
//!
//! # Mechanism 1 — write escape sequences to the pane's tty **device**
//!
//! agentlemancer already knows the device: `core::ports::PaneObservation::tty`, straight out of the
//! `wezterm cli list --format json` it runs every tick, and `PortalArrived::portal_tty` already
//! carries it for the Portal. Opening `/dev/ttysNNN` for writing and printing to it puts
//! bytes on the *output* side of the pty — the mux renders them — and **not** on the input side,
//! so the host harness never sees them. [`spike_portal_tty_write_renders_and_never_reaches_the_program`]
//! is the proof.
//!
//! # Mechanism 2 — `pane:inject_output` from `WezTerm`'s own Lua
//!
//! Present in the installed `wezterm 20240203-110809-5046fc22`. It would live in the user's
//! `wezterm.lua`, in the `CMD+.` key binding, rather than in agentlemancer.
//! [`spike_portal_lua_inject_output_draws_the_portal_from_the_config_side`] drives it inside
//! the private mux (via [`Harness::start_with_mux_lua`]) and compares the result to mechanism 1's.
//!
//! # Mechanism 3 — don't inject at all
//!
//! Animate in agentlemancer's *own* sidebar pane, pointing at the target. Needs no injection, no tty,
//! no Lua, and cannot harm anything; it also fails the actual requirement, which is confirmation
//! *where the user's eyes are*. Ranked in the report, not prototyped here.
//!
//! # Verdicts, as measured on 2026-08-09 (`wezterm 20240203-110809-5046fc22`, macOS 26.5.2)
//!
//! | | mechanism 1: tty write | mechanism 2: `inject_output` | mechanism 3: sidebar only |
//! |---|---|---|---|
//! | renders in the target pane | yes | yes | no — wrong pane by construction |
//! | reaches the harness's input | **never** (Q2) | **never** (Q7) | n/a |
//! | over a plain shell | draws; leaves the box blank until a redraw (Q3) | same | n/a |
//! | over an alternate-screen TUI | draws; the harness's own next repaint erases it fully (Q4) | same | n/a |
//! | cost | ~10 µs per frame, 0.37 ms for the whole animation (Q8) | same bytes, one Lua call | free |
//! | who has to install it | nobody — agentlemancer already knows the tty | **the user**, in their own `wezterm.lua` | nobody |
//! | can this suite regression-test it | yes | only the call, never the trigger (Q7b) | yes |
//!
//! Per host harness, mechanism 1 (Q2/Q3/Q4, plus the shape of both agents' TUIs established in
//! `screen_text_recognition.rs`):
//!
//! | host | renders | garbling | erased by |
//! |---|---|---|---|
//! | plain `sh`/`zsh` prompt | yes | none — exactly the box's cells become blank | `Ctrl-L`, or the next full-screen harness |
//! | alternate-screen TUI (the shape of Claude Code and opencode) | yes | none outside the box | the harness's own next repaint — no signal, no resize, no keystroke agentlemancer sends |
//! | the harness's own agent stubs | same as `sh` — they are line-oriented shells | none | as above |
//!
//! # Recommendation
//!
//! **Ship mechanism 1 inside `gentle portal` (and the picker's designation), off by default behind one
//! config flag, and do not ship mechanism 2.** — accepted and implemented; the flag is
//! `[portal] animation`, and the Blast Radius census (`docs/blast-radius.md`) was amended in the same
//! change, as the third bullet below demanded.
//!
//! - Mechanism 1 is the only one that is *agentlemancer's* to ship: the tty is already in
//!   `PaneObservation::tty` and `PortalArrived::portal_tty`, no user has to edit a config, and every
//!   safety property above is enforceable by tests in this repository.
//! - It is a **fourth place agentlemancer reaches into a pane it does not own**, after
//!   integration install/uninstall, Slay's single `SIGTERM`, and the pane moves. It is much the
//!   mildest of them — it writes to a display, signals nothing, and cannot be read as input — but
//!   the Blast Radius census (`docs/blast-radius.md`) enumerates those places by name, so shipping
//!   this means amending that enumeration in the same change. Not an afterthought: that paragraph
//!   has already been reworded twice rather than left standing as a comfortable lie.
//! - Default **off**, because the one residue we cannot avoid (Q3's blank box over a shell) is
//!   visible harm to someone who did not ask for a flourish, and because the prime directive puts
//!   the burden of proof on the side that writes.
//! - Refuse rather than degrade: under `MIN_COLS` x `MIN_ROWS`, or with no `tty_name` for the
//!   designated pane, there is simply no portal — never a half-drawn one. As shipped, the
//!   missing-tty case is the one the designation surfaces in words (it is known synchronously);
//!   a pane that turns out to be too small is skipped on the portal's own thread and says
//!   nothing, because by then the designation has been reported and a decoration's silence
//!   changes nothing about state.
//! - Mechanism 2's only viable trigger is a key binding in the user's own `wezterm.lua` (Q7b).
//!   That is a fine thing for a user to write and a bad thing for agentlemancer to depend on: it cannot
//!   be installed by `agentlemancer integration install` (a key binding is not the hook contract), and
//!   nothing in this suite could ever hold it to the properties above. Document it in the README
//!   as a thing a user may do; do not build on it.
//! - Mechanism 3 (animate in agentlemancer's own sidebar, pointing at the target) stays as the
//!   zero-risk fallback and is what the flag being off leaves you with. It is genuinely worse at
//!   the job — the whole point is confirmation where the user is looking — but it harms nothing,
//!   needs no tty, and works when the pane has no `tty_name` at all.
//!
//! Each test's doc comment states its question and its **measured** answer. Where `WezTerm` or a
//! host harness did not behave the way the hypothesis assumed, the test records what it actually
//! does rather than being bent until it passes.
//!
//! # Known hazards this spike did not eliminate
//!
//! - **The cursor save slot is shared.** `DECSC`/`DECRC` is one slot per screen. A host harness
//!   that saved its cursor just before the portal and restored it just after would get the
//!   portal's idea of "just before" — a 1.5-second window. There is no query-free way to avoid it
//!   (reading the cursor position means `CSI 6 n`, which answers into the harness's input), so it
//!   is recorded rather than solved.
//! - **Scroll regions.** `DECSTBM` is not saved by `DECSC`. The portal turns origin mode off so
//!   its own addressing is absolute and lets `DECRC` put origin mode back, but a host with a
//!   scroll region still has one afterwards — unchanged, because the portal never sets one.
//! - **Wide characters.** Blanking half of a double-width cell leaves the terminal to decide what
//!   the other half is. Not measured; a real implementation should be reviewed against it.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use agentlemancer_e2e::{Harness, Placement};
use agentlemancer_system::portal::{FRAME_INTERVAL, Palette, Portal, pane_size, play_on_tty};
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

/// The skip guard every spike opens with — identical to `journeys.rs`'s own.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// [`harness`], for the one test that needs extra Lua in the private mux's own config.
macro_rules! harness_with_lua {
    ($lua:expr) => {
        match Harness::start_with_mux_lua($lua)? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

// -- pure invariants: moved to the crate that ships them -----------------------------------
//
// The rules the bytes obey — no reply-provoking escape, no scroll, three sequences, every frame
// self-contained, every address inside the pane, skip-rather-than-garble under the minimum — are
// unit tests of `agentlemancer_system::portal::frames` now, next to the renderer they describe. They
// were never about this suite's mux; they are pure, they run under a plain `cargo test
// --workspace`, and duplicating them here would only let the two copies drift.
//
// -- mechanics, against a real (private) mux ----------------------------------------------

/// What `wezterm cli list --format json` says about one pane, for the fields this spike needs.
#[derive(Debug, Clone)]
struct PaneFacts {
    /// The pane's terminal device — mechanism 1's whole address.
    tty: Option<PathBuf>,
    /// The pane's width in cells.
    cols: u16,
    /// The pane's height in rows.
    rows: u16,
}

/// Reads [`PaneFacts`] for one pane out of a fresh listing.
fn pane_facts(harness: &Harness, pane: u64) -> Result<PaneFacts> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    let entries = value
        .as_array()
        .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
    for entry in entries {
        if entry.get("pane_id").and_then(Value::as_u64) != Some(pane) {
            continue;
        }
        let tty = entry
            .get("tty_name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(PathBuf::from);
        let size = entry
            .get("size")
            .ok_or_else(|| anyhow!("pane {pane} has no size in {entry}"))?;
        let cols = u16::try_from(size.get("cols").and_then(Value::as_u64).unwrap_or(0))
            .unwrap_or(u16::MAX);
        let rows = u16::try_from(size.get("rows").and_then(Value::as_u64).unwrap_or(0))
            .unwrap_or(u16::MAX);
        return Ok(PaneFacts { tty, cols, rows });
    }
    bail!("no pane {pane} in the private mux")
}

/// A pane whose harness **echoes everything it reads**, so "did anything reach its input?" has an
/// answer that cannot be faked.
///
/// Each row it prints first is padded out to 90 columns with `#`, which matters: the portal is
/// drawn in the *middle* of the pane, and rows of short text would leave that region blank
/// already, so a residue test over them would pass without measuring anything.
fn echoing_pane(harness: &Harness, rows: u16) -> Result<u64> {
    let script = echoing_script(rows);
    harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/sh", "-c", &script],
    )
}

/// [`echoing_pane`]'s harness, as source, so the Lua half of the spike can spawn the same thing.
fn echoing_script(rows: u16) -> String {
    format!(
        "fill=$(printf '%078d' 0 | tr '0' '#'); \
         i=1; while [ $i -le {rows} ]; do printf 'HOST-ROW-%03d%s\\n' $i \"$fill\"; i=$((i+1)); done; \
         printf 'PORTAL-HOST-READY\\n'; \
         while IFS= read -r line; do printf 'INPUT-GOT:%s\\n' \"$line\"; done"
    )
}

/// The pane size the harness's private mux is configured with (`Harness`'s own `wezterm.lua`).
///
/// Only the Lua half needs it: that pane is spawned by the mux itself, before any test code can
/// measure it, so its portal has to be drawn ahead of time — and the test refuses rather than
/// reports if the pane turns out to be another size.
const MUX_COLS: u16 = 100;

/// See [`MUX_COLS`].
const MUX_ROWS: u16 = 50;

/// Whether a path's metadata describes a character device — what a pty slave is.
fn is_char_device(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt as _;
    meta.file_type().is_char_device()
}

/// Plays one portal into a pane's tty **through the shipped writer**, and answers how long the
/// writes themselves took.
///
/// This used to be a second copy of `play_on_tty`'s loop, written when the renderer was a
/// prototype in this crate. A test that re-implements the thing it is measuring measures the copy
/// — including, here, the drop guard and the partial-write behaviour the shipped one has and the
/// copy did not — so the loop was emptied and every mechanics test below now drives
/// `agentlemancer_system::portal::play_on_tty` itself.
///
/// The cost figure is coarser as a result and honestly so: total wall time minus the animation's
/// own sleeps, rather than a stopwatch around each `write_all`. That is still an upper bound on
/// the writing, which is what Q8 needs.
fn play_into(tty: &Path, portal: &Portal) -> Result<std::time::Duration> {
    let started = Instant::now();
    play_on_tty(tty, portal).with_context(|| format!("playing a portal into {}", tty.display()))?;
    Ok(started.elapsed().saturating_sub(portal.duration()))
}

/// **Q1 — does `wezterm cli list` name a pane's tty device, and can another process write to it?**
///
/// **Verified answer: yes.** Every pane in the private mux reported a `tty_name`
/// (`/dev/ttys019` on the 2026-08-09 run), a character device the running user could open for
/// writing.
///
/// This is mechanism 1's entire premise: agentlemancer already parses `tty_name` into
/// `core::ports::PaneObservation::tty` on every poll tick, and `PortalArrived::portal_tty` already
/// carries the Portal's. If that name is not a writable character device belonging to the
/// user, mechanism 1 does not exist.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_a_panes_tty_is_a_writable_device() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 8)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;

    let facts = pane_facts(&harness, pane)?;
    println!(
        "pane {pane}: tty={:?} size={}x{}",
        facts.tty, facts.cols, facts.rows
    );
    let tty = facts
        .tty
        .ok_or_else(|| anyhow!("wezterm reported no tty_name for pane {pane}"))?;
    let meta = std::fs::metadata(&tty).with_context(|| format!("stat {}", tty.display()))?;
    if !is_char_device(&meta) {
        bail!("{} is not a character device", tty.display());
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&tty)
        .with_context(|| format!("opening {} for writing", tty.display()))?;
    Ok(())
}

/// **Q2 — does a tty-device write render, and does any of it reach the harness's input?**
///
/// **Verified answer: it renders, and nothing reaches the harness.** Writing to the *slave* side
/// of the pty puts bytes on the output path — the mux parses them into the pane's terminal model
/// exactly as if the host harness had printed them — while the harness's own `read(2)` sits on
/// the other direction entirely and never sees a byte of it.
///
/// The load-bearing question of the whole spike, so the proof is a harness that would tell on us:
/// the pane runs a shell echoing every line it reads as `INPUT-GOT:…`. A whole portal is played
/// into its tty device, the screen is watched for the portal's own purple mid-animation, and the
/// screen afterwards contains no echo at all.
///
/// Measured on 2026-08-09: the 37 frames cost **~5-6 ms of writing in total** for the whole
/// animation, and a mid-animation `get-text --escapes` carried about a kilobyte of styling.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_tty_write_renders_and_never_reaches_the_program() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 8)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts
        .tty
        .clone()
        .ok_or_else(|| anyhow!("no tty for pane {pane}"))?;
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane {pane} is {}x{}, too small", facts.cols, facts.rows))?;

    // Play in a thread so the screen can be sampled while the animation is running.
    let playing = std::thread::spawn(move || play_into(&tty, &portal));
    let mid = harness.wait_for("the portal's purple to appear on screen", |harness| {
        let text = harness.cli(&["get-text", "--escapes", "--pane-id", &pane.to_string()])?;
        Ok(carries_portal_purple(&text).then_some(text))
    });
    let writing = playing
        .join()
        .map_err(|_| anyhow!("the portal-playing thread panicked"))??;
    let mid = mid?;
    println!("frame writes took {writing:?} in total for the whole animation");
    println!(
        "a mid-animation capture carried {} bytes of escapes",
        mid.len()
    );

    let after = harness.text(pane)?;
    if after.contains("INPUT-GOT:") {
        bail!(
            "the portal reached the program's INPUT — this is the line the design may never \
             cross. Screen:\n{after}"
        );
    }
    Ok(())
}

/// **Q3 — what residue does a portal leave over a plain shell pane, and is it exactly the box?**
///
/// **Verified answer: exactly the box, blanked, and nothing else.** On a 100x50 pane whose rows
/// were filled to 90 columns, the portal changed rows 16..=34 and only within columns 44..=56 —
/// its own bounding box, to the cell — every changed cell became a space, the pane's row count
/// did not move (so nothing scrolled), and no colour was left on screen afterwards.
///
/// Mechanism 1 cannot restore what it covered: it never read those cells. What it *can* promise
/// is that the damage is bounded to the bounding box and is plain blank cells — nothing a redraw
/// cannot clear, no stray colour, no shifted rows. In a shell that box survives until the next
/// `Ctrl-L` or the next full-screen harness; it is the honest cost of mechanism 1, and the reason
/// the recommendation in this file's report is what it is.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_over_a_shell_leaves_exactly_the_bounding_box_blank() -> Result<()> {
    let harness = harness!();
    let facts_pane = echoing_pane(&harness, 40)?;
    harness.wait_for_text(facts_pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, facts_pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane too small"))?;
    let (top, bottom) = portal.box_rows();

    let before: Vec<String> = harness
        .text(facts_pane)?
        .lines()
        .map(str::to_owned)
        .collect();
    play_into(&tty, &portal)?;
    let after: Vec<String> = harness
        .text(facts_pane)?
        .lines()
        .map(str::to_owned)
        .collect();

    if before.len() != after.len() {
        bail!(
            "the pane's row count changed from {} to {} — the portal scrolled something",
            before.len(),
            after.len()
        );
    }
    let (left, right) = portal.box_cols();
    let mut damaged = Vec::new();
    for (index, (was, now)) in before.iter().zip(after.iter()).enumerate() {
        if was.trim_end() == now.trim_end() {
            continue;
        }
        let row = u16::try_from(index + 1).unwrap_or(u16::MAX);
        damaged.push(row);
        // Every differing cell must be inside the box's columns, and must now be a blank.
        for (column, (old, new)) in was.chars().zip(now.chars()).enumerate() {
            if old == new {
                continue;
            }
            let column = u16::try_from(column + 1).unwrap_or(u16::MAX);
            if !(left..=right).contains(&column) {
                bail!(
                    "row {row} column {column} changed, outside the box's columns {left}..={right}"
                );
            }
            if new != ' ' {
                bail!("row {row} column {column} was left as {new:?} rather than blanked");
            }
        }
    }
    println!(
        "rows changed: {damaged:?}; the portal's box is rows {top}..={bottom}, cols {left}..={right}"
    );
    if damaged.is_empty() {
        bail!("nothing changed at all — the portal did not render, so this proved nothing");
    }
    for row in &damaged {
        if !(top..=bottom).contains(row) {
            bail!("row {row} changed but is outside the portal's box {top}..={bottom}");
        }
    }
    let after_escapes = harness.cli(&[
        "get-text",
        "--escapes",
        "--pane-id",
        &facts_pane.to_string(),
    ])?;
    if after_escapes.contains("48;2;") {
        bail!("colour was left on screen after the animation finished:\n{after_escapes}");
    }
    Ok(())
}

/// The characters of one one-based screen row between two one-based columns, inclusive.
///
/// `get-text` right-pads every row, so a row shorter than `right` yields whatever is there and
/// the comparison still means "these two captures agree over the portal's columns".
fn row_slice(screen: &str, row: u16, left: u16, right: u16) -> String {
    screen
        .lines()
        .nth(usize::from(row) - 1)
        .unwrap_or_default()
        .chars()
        .skip(usize::from(left) - 1)
        .take(usize::from(right - left + 1))
        .collect()
}

/// A pane running a full-screen alternate-screen harness that repaints on demand and on
/// `SIGWINCH` — the shape both Harnesses' TUIs have (`screen_text_recognition.rs` Q2).
fn alt_screen_pane(harness: &Harness) -> Result<u64> {
    let script = "\
        fill=$(printf '%078d' 0 | tr '0' '#'); \
        paint() { i=1; while [ $i -le 40 ]; do printf '\\033[%d;1HTUI-ROW-%03d%s' $i $i \"$fill\"; i=$((i+1)); done; }; \
        printf '\\033[?1049h'; paint; printf '\\033[45;1HALT-READY'; \
        trap 'paint; printf \"\\033[46;1HREPAINTED-BY-WINCH\"' WINCH; \
        while IFS= read -r line; do case \"$line\" in paint) paint; printf '\\033[47;1HREPAINTED-ON-REQUEST';; esac; done";
    harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &["/bin/bash", "-c", script],
    )
}

/// **Q4 — over an alternate-screen TUI, does the host's own next repaint clear the portal?**
///
/// **Verified answer: the portal renders on the alternate screen, and the harness's own next
/// repaint erases it completely.** The portal scarred all 19 rows of its box within its own 13
/// columns; one ordinary keystroke's worth of repaint later, every one of those cells matched the
/// capture taken before the portal was ever drawn.
///
/// This is the case that matters: both Harnesses live on the alternate screen. Nothing here
/// signals the harness, resizes anything, or touches its input — the pane is simply *asked* to
/// repaint the way a user's next keystroke would, and the question is whether that is enough to
/// erase the portal completely.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_an_alt_screen_tui_repaints_the_portal_away() -> Result<()> {
    let harness = harness!();
    let pane = alt_screen_pane(&harness)?;
    harness.wait_for_text(pane, "the alt-screen program's first paint", |text| {
        text.contains("ALT-READY") && text.contains("TUI-ROW-040")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane too small"))?;
    let (top, bottom) = portal.box_rows();

    let (left, right) = portal.box_cols();
    let intact = harness.text(pane)?;
    play_into(&tty, &portal)?;
    let scarred = harness.text(pane)?;
    let scarred_rows: Vec<u16> = (top..=bottom)
        .filter(|row| {
            row_slice(&scarred, *row, left, right) != row_slice(&intact, *row, left, right)
        })
        .collect();
    println!(
        "after the portal, rows scarred inside cols {left}..={right}: {scarred_rows:?} (box is \
         {top}..={bottom})"
    );
    if scarred_rows.is_empty() {
        bail!("the portal left no mark at all on the alternate screen — it did not render");
    }

    // The repaint a user's own next keystroke would cause — not a signal, not a resize.
    harness.send(pane, "paint\r")?;
    let healed = harness.wait_for_text(
        pane,
        "the program's own repaint to restore its rows",
        |text| {
            text.contains("REPAINTED-ON-REQUEST")
                && (top..=bottom).all(|row| {
                    row_slice(text, row, left, right) == row_slice(&intact, row, left, right)
                })
        },
    )?;
    assert!(healed.contains("TUI-ROW-001"));
    Ok(())
}

/// **Q5 — can a repaint be *forced* without signalling the harness, and should it be?**
///
/// **Verified answer: it can (`adjust-pane-size` reached the harness as `SIGWINCH` and it
/// repainted), and it should not be done.**
///
/// `wezterm cli adjust-pane-size` resizes a pane through the mux; the kernel then delivers
/// `SIGWINCH` to the pty's foreground process group, and a TUI repaints. That is a pane operation
/// like Call and Banish rather than agentlemancer signalling a process, so it does not add a place
/// where agentlemancer reaches into a Harness's domain (`docs/blast-radius.md`).
///
/// It is measured here so the report can rank it, **not** recommended: a resize makes the harness
/// reflow its entire layout, which for an agent mid-turn is a visible jolt for a cosmetic reason.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_a_pane_resize_forces_a_repaint_without_touching_the_process() -> Result<()> {
    let harness = harness!();
    let anchor = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = {
        let script = "\
            paint() { i=1; while [ $i -le 30 ]; do printf '\\033[%d;1HTUI-ROW-%03d' $i $i; i=$((i+1)); done; }; \
            printf '\\033[?1049h'; paint; printf '\\033[40;1HALT-READY'; \
            trap 'paint; printf \"\\033[41;1HREPAINTED-BY-WINCH\"' WINCH; \
            while :; do sleep 1; done";
        let stdout = harness.cli(&[
            "split-pane",
            "--pane-id",
            &anchor.to_string(),
            "--top-level",
            "--right",
            "--cwd",
            &harness.work_dir().to_string_lossy(),
            "--",
            "/bin/bash",
            "-c",
            script,
        ])?;
        stdout.trim().parse::<u64>()?
    };
    harness.wait_for_text(pane, "the split's first paint", |text| {
        text.contains("ALT-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;
    let Some(portal) = Portal::new(facts.cols, facts.rows, Palette::TrueColor) else {
        println!(
            "the split pane is {}x{} — under the minimum, so no portal",
            facts.cols, facts.rows
        );
        return Ok(());
    };
    play_into(&tty, &portal)?;

    harness.cli(&[
        "adjust-pane-size",
        "--pane-id",
        &pane.to_string(),
        "--amount",
        "2",
        "left",
    ])?;
    let repainted = harness.wait_for_text(pane, "SIGWINCH to reach the program", |text| {
        text.contains("REPAINTED-BY-WINCH")
    })?;
    println!(
        "a resize did reach the program: {}",
        repainted.lines().count()
    );
    harness.cli(&[
        "adjust-pane-size",
        "--pane-id",
        &pane.to_string(),
        "--amount",
        "2",
        "right",
    ])?;
    Ok(())
}

/// **Q6 — does `TOSTOP` on the target tty stop the portal (or worse, stop agentlemancer)?**
///
/// **Verified answer: no.** With `tostop` set on the target device the whole animation still
/// wrote through in about 4 ms and the writing process was never stopped.
///
/// A process that writes to a terminal it is not the foreground process group of is sent
/// `SIGTTOU` when `TOSTOP` is set. agentlemancer is in a *different session entirely* — it has no
/// controlling-terminal relationship with the target pane at all — so the rule should not apply
/// to it. That is a claim about job control worth checking rather than believing.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_tostop_on_the_target_does_not_stop_the_writer() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 8)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;

    let set = std::process::Command::new("stty")
        .arg("-f")
        .arg(&tty)
        .arg("tostop")
        .output()
        .with_context(|| format!("stty -f {} tostop", tty.display()))?;
    if !set.status.success() {
        println!(
            "could not set tostop on {}: {} — recorded, not worked around",
            tty.display(),
            String::from_utf8_lossy(&set.stderr).trim()
        );
        return Ok(());
    }
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane too small"))?;
    let writing = play_into(&tty, &portal)?;
    println!("with tostop set, the whole animation still wrote in {writing:?}");
    let _ = std::process::Command::new("stty")
        .arg("-f")
        .arg(&tty)
        .arg("-tostop")
        .output();
    Ok(())
}

/// Whether a `get-text --escapes` capture carries one of the portal's truecolor backgrounds.
///
/// Two spellings, because `WezTerm` re-emits SGR in the **colon** sub-parameter form
/// (`CSI 48:2::r:g:b m`) that ITU-T T.416 defines, not the semicolon form the portal writes. A
/// matcher that only knew the form it sent would have silently answered "nothing rendered".
fn carries_portal_purple(escapes: &str) -> bool {
    escapes.contains("48;2;") || escapes.contains("48:2:")
}

/// The Lua the private mux runs for
/// [`spike_portal_lua_inject_output_draws_the_portal_from_the_config_side`].
///
/// `mux-startup` is the **only** hook this spike found that a headless mux server actually fires
/// (see [`spike_portal_a_headless_mux_fires_no_trigger_the_config_side_could_use`]), so the test's
/// host pane is spawned from inside it and injected into on the spot. In production the same call
/// would sit in the `CMD+.` key binding with the pane already in hand; the *call* is what is
/// under test here, not the way this test reaches it.
fn inject_lua(script: &str, payload: &str, receipt: &str) -> String {
    format!(
        "wezterm.on('mux-startup', function()\n\
         \x20 local note = 'never ran'\n\
         \x20 local ok, err = pcall(function()\n\
         \x20   local _tab, pane = wezterm.mux.spawn_window{{ args = {{ '/bin/sh', '{script}' }} }}\n\
         \x20   local handle = io.open('{payload}', 'rb')\n\
         \x20   local body = handle:read('a')\n\
         \x20   handle:close()\n\
         \x20   pane:inject_output(body)\n\
         \x20   note = 'injected into pane ' .. tostring(pane:pane_id())\n\
         \x20 end)\n\
         \x20 if not ok then note = 'failed: ' .. tostring(err) end\n\
         \x20 local out = io.open('{receipt}', 'w')\n\
         \x20 if out then out:write(note) out:close() end\n\
         end)"
    )
}

/// **Q7 — mechanism 2: does `pane:inject_output` exist, work headless, and draw the same picture?**
///
/// **Verified answer: yes, on all three counts**, in `wezterm 20240203-110809-5046fc22`. The
/// alternative home for this feature is the user's own `wezterm.lua`, inside the `CMD+.` binding,
/// with agentlemancer never writing to anybody's tty. The exact same frame bytes mechanism 1 writes to
/// a device are handed to `pane:inject_output` here, and they are held to the same two properties:
/// the portal renders, and nothing reaches the host harness's input.
///
/// What this does **not** show is a way to *drive* it — see
/// [`spike_portal_a_headless_mux_fires_no_trigger_the_config_side_could_use`].
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_lua_inject_output_draws_the_portal_from_the_config_side() -> Result<()> {
    let scratch = tempfile::TempDir::new()?;
    let script = scratch.path().join("host.sh");
    let payload = scratch.path().join("payload");
    let receipt = scratch.path().join("receipt");
    std::fs::write(&script, echoing_script(8))?;

    // The pane the Lua spawns takes the mux's configured size, which is what the harness pins.
    let portal = Portal::new(MUX_COLS, MUX_ROWS, Palette::TrueColor)
        .ok_or_else(|| anyhow!("the mux's own pane size is under the minimum"))?;
    let frames = portal.frames();
    let held = frames
        .get(frames.len() / 2)
        .ok_or_else(|| anyhow!("a portal with no frames"))?;
    std::fs::write(&payload, held)?;

    let lua = inject_lua(
        &script.to_string_lossy(),
        &payload.to_string_lossy(),
        &receipt.to_string_lossy(),
    );
    let harness = harness_with_lua!(&lua);

    let note = harness.wait_for("the mux's Lua to report on inject_output", |_| {
        Ok(std::fs::read_to_string(&receipt).ok())
    })?;
    println!("pane:inject_output reported: {note}");
    if !note.starts_with("injected") {
        bail!("pane:inject_output could not be called: {note}");
    }
    let pane = harness
        .panes()?
        .first()
        .map(|pane| pane.pane_id)
        .ok_or_else(|| anyhow!("the mux has no panes"))?;
    harness.wait_for_text(
        pane,
        "the injected pane's own program to be ready",
        |text| text.contains("PORTAL-HOST-READY"),
    )?;

    let facts = pane_facts(&harness, pane)?;
    if (facts.cols, facts.rows) != (MUX_COLS, MUX_ROWS) {
        bail!(
            "the Lua-spawned pane is {}x{}, not the {MUX_COLS}x{MUX_ROWS} the payload was drawn \
             for, so this measured nothing",
            facts.cols,
            facts.rows
        );
    }
    let escapes = harness.cli(&["get-text", "--escapes", "--pane-id", &pane.to_string()])?;
    if !carries_portal_purple(&escapes) {
        bail!("inject_output reported success but nothing purple reached the screen:\n{escapes}");
    }
    let text = harness.text(pane)?;
    if text.contains("INPUT-GOT:") {
        bail!("inject_output reached the program's INPUT:\n{text}");
    }
    Ok(())
}

/// The Lua that records which config-side events a headless mux server actually delivers.
fn trigger_probe_lua(notes: &str) -> String {
    format!(
        "local function note(what)\n\
         \x20 local out = io.open('{notes}', 'a')\n\
         \x20 if out then out:write(tostring(what) .. '\\n') out:close() end\n\
         end\n\
         wezterm.on('user-var-changed', function(_window, _pane, name, value)\n\
         \x20 note('user-var-changed ' .. tostring(name) .. '=' .. tostring(value))\n\
         end)\n\
         wezterm.on('mux-startup', function()\n\
         \x20 note('mux-startup')\n\
         \x20 local ticks = 0\n\
         \x20 local function tick()\n\
         \x20   ticks = ticks + 1\n\
         \x20   note('tick ' .. ticks)\n\
         \x20   if ticks < 5 then wezterm.time.call_after(0.05, tick) end\n\
         \x20 end\n\
         \x20 tick()\n\
         end)"
    )
}

/// **Q7b — which config-side channels could ever *drive* an injection?**
///
/// Measured in `wezterm 20240203-110809-5046fc22`, headless:
///
/// | channel | result |
/// |---|---|
/// | `wezterm.on('mux-startup')` | **fires**, exactly once, before any pane exists |
/// | `wezterm.time.call_after` | **fires and reschedules** — a mux server does run Lua timers |
/// | `wezterm.on('user-var-changed')` | **never fires**, even after the pane's OSC 1337 `SetUserVar` has provably been parsed |
///
/// The synchronisation is the interesting part, because the last row is a negative claim: the
/// probe pane emits the user-var OSC and *then* prints `AFTER-USER-VAR`. Once that text is on
/// screen the mux has parsed past the OSC, so a handler that was ever going to run has had its
/// chance, and its absence is a fact rather than a race.
///
/// The consequence for the design. `user-var-changed` — the one channel a *harness* can trigger
/// from inside its own pane — is GUI-only, so agentlemancer cannot signal the config side that way. A
/// timer polling a file would work, but that means asking every user to run a poll loop inside
/// their terminal emulator's config for a cosmetic flourish. What is left is the honest home for
/// mechanism 2: a **key binding in the user's own `wezterm.lua`**, where the pane is already in
/// hand — a place agentlemancer cannot install into (a key binding is not the hook contract; it is the
/// user's config) and this suite can never regression-test.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_a_headless_mux_fires_no_trigger_the_config_side_could_use() -> Result<()> {
    let scratch = tempfile::TempDir::new()?;
    let notes = scratch.path().join("notes");
    let harness = harness_with_lua!(&trigger_probe_lua(&notes.to_string_lossy()));

    let read_notes = || std::fs::read_to_string(&notes).unwrap_or_default();
    harness.wait_for("the mux's Lua to run at all", |_| {
        Ok(read_notes().contains("mux-startup").then_some(()))
    })?;

    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[
            "/bin/sh",
            "-c",
            "printf '\\033]1337;SetUserVar=portal=%s\\007' \"$(printf portal-go | base64)\"; \
             printf 'AFTER-USER-VAR\\n'; while :; do sleep 1; done",
        ],
    )?;
    harness.wait_for_text(pane, "the mux to parse past the SetUserVar OSC", |text| {
        text.contains("AFTER-USER-VAR")
    })?;

    let notes = read_notes();
    println!("what a headless mux delivered:\n{notes}");
    if notes.contains("user-var-changed") {
        bail!("user-var-changed DID fire headless — this spike's conclusion is out of date");
    }
    if !notes.contains("tick 2") {
        bail!(
            "wezterm.time.call_after did not reschedule — this conclusion is out of date:\n{notes}"
        );
    }
    Ok(())
}

/// **Q8 — what does one frame cost to write, and can 25 fps be sustained?**
///
/// **Measured answer: ~10 µs per frame against a 40 ms budget** — 37 frames, 65 KB in total,
/// 0.37 ms of writing for the whole 1.5-second animation. The frame rate is set entirely by the
/// sleeps; the writes are four orders of magnitude cheaper than the interval, and the whole
/// animation costs less than a twentieth of the single `wezterm cli get-text` call
/// `screen_text_recognition.rs` measured at 8-13 ms.
///
/// Mechanism 1's cost is a `write(2)` to a character device plus whatever the mux does with it.
/// The number is printed rather than asserted (Observability Before Optimization); the only
/// assertion is a hang guard.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_a_frame_costs_a_write_to_a_device() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 8)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane too small"))?;
    let frames = portal.frames();
    let bytes: usize = frames.iter().map(String::len).sum();

    let mut device = std::fs::OpenOptions::new().write(true).open(&tty)?;
    let started = Instant::now();
    for frame in &frames {
        device.write_all(frame.as_bytes())?;
        device.flush()?;
    }
    let elapsed = started.elapsed();
    device.write_all(portal.blanked().as_bytes())?;
    device.flush()?;
    println!(
        "{} frames, {bytes} bytes total: {elapsed:?} of writing, {:?} per frame (budget {FRAME_INTERVAL:?})",
        frames.len(),
        elapsed / u32::try_from(frames.len()).unwrap_or(1),
    );
    if elapsed.as_secs() > 5 {
        bail!(
            "writing {} frames took {elapsed:?} — that is not a device write",
            frames.len()
        );
    }
    Ok(())
}

/// **Q9 — does the *shipped* sizing read a real pty, and refuse everything else?**
///
/// `agentlemancer_system::portal::pane_size` shells out to `stty` for an `ioctl` on the device — the
/// one input the portal's geometry depends on, and the one this suite is uniquely able to check,
/// because it is the only place in the workspace with real ptys that are not the developer's own.
/// A wrong answer here is not a failure but a *silently transposed or mis-sized* portal, which no
/// later check would catch: `Portal::new` would happily build for the size it was handed.
///
/// Also the platform's own spelling of `stty`'s device flag: macOS takes `-f`, GNU coreutils
/// takes `-F`, and the shipped function tries both in turn. Whichever this machine is, the
/// assertion below only passes if the surviving spelling worked — and `docker/README.md` runs
/// this same suite on the other one.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_the_shipped_sizing_reads_a_real_pty_and_refuses_anything_else() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 4)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let tty = facts.tty.clone().ok_or_else(|| anyhow!("no tty"))?;

    let sized = pane_size(&tty).ok_or_else(|| {
        anyhow!(
            "the shipped pane_size could not read {} — with no size there is no portal at all",
            tty.display()
        )
    })?;
    println!(
        "pane_size({}) = {sized:?}; the mux reports {}x{}",
        tty.display(),
        facts.cols,
        facts.rows
    );
    if sized != (facts.cols, facts.rows) {
        bail!(
            "the shipped sizing says {sized:?} where the mux says ({}, {}) — a portal would be \
             drawn for the wrong geometry",
            facts.cols,
            facts.rows
        );
    }

    // The other half: anything that is not a device is an honest `None`, never a default size.
    let not_a_device = harness.work_dir().join("not-a-device");
    std::fs::write(&not_a_device, "host content").with_context(|| "writing the fixture")?;
    if pane_size(&not_a_device).is_some() {
        bail!("a regular file must not report a pane size");
    }
    if pane_size(&harness.work_dir().join("nothing-here")).is_some() {
        bail!("a path that does not exist must not report a pane size");
    }
    Ok(())
}

/// **Q10 — does the shipped `gentle portal` actually draw one, and only when the user asked?**
///
/// The whole effect path, exercised the way a user reaches it: the real binary, its real
/// `config.toml`, `agentlemancer_system::portal::fire` — the thread, the mux re-validation, the
/// device check, the sizing, the writer — all inside this suite's private mux, because
/// `fire` lists `wezterm cli` itself and that listing must never be the developer's own.
///
/// Two runs, one config apart, and the two things that must both be true:
///
/// - with `portal = false` the pane is **byte-for-byte untouched**, which is the shipped default
///   and the entire opt-in argument;
/// - with `portal = true` the pane carries the portal's residue — the bounding box, blanked —
///   and nothing reached the harness's input either way.
///
/// And the **one-outcome** rule: `gentle portal` prints the same stdout and exits 0 in both runs, so
/// the flag can add an animation and can never add or remove a designation.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_portal_ag_portal_draws_the_shipped_portal_only_when_the_flag_is_on() -> Result<()> {
    let harness = harness!();
    let pane = echoing_pane(&harness, 40)?;
    harness.wait_for_text(pane, "the host pane to be ready", |text| {
        text.contains("PORTAL-HOST-READY")
    })?;
    let facts = pane_facts(&harness, pane)?;
    let portal = Portal::new(facts.cols, facts.rows, Palette::TrueColor)
        .ok_or_else(|| anyhow!("pane too small"))?;
    let (top, bottom) = portal.box_rows();
    let (left, right) = portal.box_cols();

    harness.write_config("[portal]\nanimation = false\n")?;
    let before = harness.text(pane)?;
    let said_off = harness.run_agentlemancer(&["portal", &pane.to_string()])?;
    let after_off = harness.text(pane)?;
    if before != after_off {
        bail!(
            "the default config drew into the pane anyway:\n--- before\n{before}\n--- after\n\
             {after_off}"
        );
    }

    harness.write_config("[portal]\nanimation = true\n")?;
    let said_on = harness.run_agentlemancer(&["portal", &pane.to_string()])?;
    let after_on = harness.text(pane)?;

    if said_off != said_on {
        bail!(
            "the designation itself differed with the flag on:\n--- off\n{said_off}\n--- on\n\
             {said_on}"
        );
    }
    if after_on.contains("INPUT-GOT:") {
        bail!("the portal reached the host program's input: {after_on}");
    }

    // The residue, and only it: every row of the box is blank across the box's columns, and the
    // rows outside it still carry the host's own `#` fill.
    for row in top..=bottom {
        let slice = row_slice(&after_on, row, left, right);
        if !slice.trim().is_empty() {
            bail!("row {row} of the box was left as {slice:?} rather than blanked");
        }
    }
    let above = row_slice(&after_on, top - 1, left, right);
    if above.trim().is_empty() {
        bail!("the row above the box was blanked too — the damage is not bounded to the box");
    }
    println!(
        "`gentle portal` drew a portal in rows {top}..={bottom}, cols {left}..={right}; \
         the row above still reads {above:?}"
    );
    Ok(())
}
