//! **J74 — an accepted cast flashes its own slot and fades in 1500 ms** (Arc 22 slice 4, S4-A3 and the run's smoke;
//! ADR-0054's 2026-11-13 note).
//!
//! The built cockpit, immersive, in a private mux 92 columns wide (the compact bar) and 187 (the hotbar, both rows of
//! the slot), four keyed Spells and a key claimed twice. Styled frames (`wezterm cli get-text --escapes`, recorded as
//! fast as the mux answers — J51's instrument) prove the motion. Only captures taken **after the cast's first Step is on
//! screen** can show its fade; an earlier frame — the armed slot, say — proves nothing about it:
//!
//! 1. a cast through the bar: from the capture that shows the first Step, the whole cast slot flashes (every cell of
//!    its rectangle one background, away from rest), shows at least one intermediate colour, fades monotonically toward
//!    rest, is back at rest no later than 1.5 s plus one recording period after, and stays — and lasts: its last tinted
//!    capture is within the sampling tolerance (three recording periods, itself bounded so an 800 ms expiry fails) of
//!    1.5 s after its first; no other slot ever changes;
//! 2. a refused cast (the claimed key) and a cast with animation off change no slot's background;
//! 3. a cast refused at its first Step — a `summon` into a folder that is not there, an error the coordinator reports
//!    *after* it showed the Step — changes no slot's background (D2: the Step footer is not acceptance);
//! 4. a focus loss sent only once a live fade was seen ends it at once, and focus regained does not replay it (Rule C);
//! 5. a click that arms a slot during its live fade clears the fade (D8): the armed slot is one constant colour
//!    and `esc` leaves the idle bar at once, with no remainder and no replay.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_bar.rs"]
mod spell_bar;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use agentlemancer_e2e::{Harness, styled_chars, window_cols_lua};
use agentlemancer_ui::theme::Rgb;
use anyhow::{Context as _, Result, ensure};
use spell_bar::{
    Capture, FOCUS_IN, FOCUS_OUT, IMMERSIVE, IMMERSIVE_STILL, click, distance, fit, record,
    record_around, rect_bgs, screen, slot_x,
};
use spell_cast::{spell_file, start_sidebar, witness};
use spell_keys::{keyed, touch};

const RECORD: Duration = Duration::from_millis(3_000);

struct Rig {
    harness: Harness,
    pane: u64,
    keys: usize,
    cols: u16,
    slots: usize,
    seen: tempfile::TempDir,
}

/// A cockpit `cols` wide over: 1 Build, 2 Freeze, 3 claimed twice, 4 Plain and, with `gone`, 5 Gone — a `summon`
/// into a folder that does not exist.
fn rig(config: &str, cols: u16, gone: bool) -> Result<Option<Rig>> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(cols))? else {
        return Ok(None);
    };
    harness.write_config(config)?;
    let seen = witness()?;
    let path = |name: &str| -> PathBuf { seen.path().join(name) };
    spell_file(
        &harness,
        "build.toml",
        &keyed("Build", Some(1), Some("🔥"), "", &touch(&path("build"))),
    )?;
    spell_file(
        &harness,
        "freeze.toml",
        &keyed(
            "Freeze",
            Some(2),
            Some("❄\\uFE0F"),
            "",
            &touch(&path("freeze")),
        ),
    )?;
    let claim = keyed("Same", Some(3), None, "", &touch(&path("same")));
    spell_file(&harness, "a.toml", &claim)?;
    spell_file(&harness, "b.toml", &claim)?;
    spell_file(
        &harness,
        "plain.toml",
        &keyed("Plain", Some(4), None, "", &touch(&path("plain"))),
    )?;
    if gone {
        spell_file(
            &harness,
            "gone.toml",
            "version = 1\nname = \"Gone\"\nkey = 5\n\n[[steps]]\nkind = \"summon\"\n\
             harness = \"claude\"\ncwd = \"/nonexistent-j74/dir\"\nat = \"tab\"\n",
        )?;
    }
    let slots = 4 + usize::from(gone);
    let pane = start_sidebar(&harness)?;
    let hotbar = cols >= 125;
    let keys = harness.wait_for("the bar", |h| {
        let (lines, keys) = screen(h, pane)?;
        Ok(keys.filter(|keys| {
            let (row, first) = if hotbar {
                (keys - 1, " 1 🔥")
            } else {
                (*keys, "1🔥")
            };
            spell_bar::drawn_at(&lines[row], slot_x(cols, slots, 0), first)
        }))
    })?;
    Ok(Some(Rig {
        harness,
        pane,
        keys,
        cols,
        slots,
        seen,
    }))
}

impl Rig {
    fn hotbar(&self) -> bool {
        self.cols >= 125
    }

    /// The rows slot `index`'s rectangle spans, its first column and its width.
    fn zone(&self, index: usize) -> (Vec<usize>, u16, u16) {
        let (cells, rows, _, _) = fit(self.cols, self.slots).unwrap_or((3, 1, 0, 0));
        let rows = if rows == 2 {
            vec![self.keys - 1, self.keys]
        } else {
            vec![self.keys]
        };
        (rows, slot_x(self.cols, self.slots, index), cells)
    }

    /// The cell a click on slot `index` lands on: its key cell, or in the hotbar a cell of its name row.
    fn cell(&self, index: usize) -> u16 {
        slot_x(self.cols, self.slots, index) + if self.hotbar() { 3 } else { 0 }
    }

    /// The key-cell background of slot `index` in `capture`.
    fn bg(&self, capture: &Capture, index: usize) -> Option<Rgb> {
        let (rows, x, _) = self.zone(index);
        capture.bg_at(rows[0], x)
    }

    /// Arms slot `index`, then records for [`RECORD`] with the second click sent right after the first capture.
    /// Returns the captures, when the second click was *delivered* (on the recording's clock — delivery is not
    /// consumption: `wezterm cli send-text` returns before the cockpit has read the bytes) and the slot's background
    /// while armed (`never_fades` requires it to differ from rest, or the arming drew nothing).
    fn cast_and_record(&self, index: usize) -> Result<(Vec<Capture>, Duration, Option<Rgb>)> {
        click(&self.harness, self.pane, self.cell(index), self.keys, false)?;
        self.harness
            .wait_for_text(self.pane, "the slot armed", |t| {
                spell_cast::flat(t).contains("click again or press")
            })?;
        let armed = self.bg(&self.capture()?, index);
        let (captures, acted) = record_around(&self.harness, self.pane, RECORD, || {
            click(&self.harness, self.pane, self.cell(index), self.keys, false)
        })?;
        Ok((captures, acted, armed))
    }

    /// The negative oracle of a cast that must not fade (D1, the class of D5: a negative claim anchored to what the
    /// cockpit consumed, never to what the test delivered). A capture taken after the click was delivered but before
    /// the cockpit processed it still shows the armed slot and its clause; that is not a fade and not a violation. The
    /// witness of consumption is the first capture at or after `acted` whose footer has lost the armed clause — the
    /// second click disarms *before* it initiates, so the same frame that shows the arming gone is the first
    /// that could show a fade. Before it, the cast slot wears rest or the armed colour, never a third one (an early
    /// flash is caught); from it on, every slot is at rest. Returns the witness frame's index.
    fn never_fades(
        &self,
        captures: &[Capture],
        acted: Duration,
        (index, armed): (usize, Option<Rgb>),
        rest: &[Option<Rgb>],
        label: &str,
    ) -> Result<usize> {
        let consumed = captures
            .iter()
            .position(|capture| {
                capture.at >= acted && !capture.flat().contains("click again or press")
            })
            .with_context(|| {
                format!("{label}: the second click was consumed (the armed clause left)")
            })?;
        ensure!(
            armed != rest[index],
            "{label}: slot {index} was drawn armed, off its rest, before the second click"
        );
        for (n, capture) in captures.iter().enumerate() {
            for (slot, resting) in rest.iter().enumerate() {
                let bg = self.bg(capture, slot);
                let ok = if n < consumed && slot == index {
                    bg == *resting || bg == armed
                } else {
                    bg == *resting
                };
                ensure!(
                    ok,
                    "{label}: slot {slot} wears neither rest nor (before the click was consumed) the armed colour at {:?}",
                    capture.at
                );
            }
        }
        Ok(consumed)
    }

    /// Every slot's key-cell background at rest.
    fn rest(&self) -> Result<Vec<Option<Rgb>>> {
        let captures = record(&self.harness, self.pane, Duration::from_millis(1))?;
        let capture = captures.first().context("one capture")?;
        Ok((0..self.slots).map(|i| self.bg(capture, i)).collect())
    }

    fn witness(&self, name: &str) -> bool {
        self.seen.path().join(name).exists()
    }

    /// One styled capture, now.
    fn capture(&self) -> Result<Capture> {
        let escaped =
            self.harness
                .cli(&["get-text", "--pane-id", &self.pane.to_string(), "--escapes"])?;
        Ok(Capture {
            at: Duration::ZERO,
            lines: styled_chars(&escaped),
        })
    }
}

/// The first capture, at or after `from`, whose footer shows the cast's first Step or its outcome: the earliest frame
/// that can show the fade.
fn accepted_at(captures: &[Capture], from: Duration, name: &str) -> Option<Duration> {
    captures
        .iter()
        .filter(|capture| capture.at >= from)
        .find(|capture| {
            let flat = capture.flat();
            flat.contains(&format!("'{name}' · step 1/1"))
                || flat.contains(&format!("'{name}' finished"))
        })
        .map(|capture| capture.at)
}

/// The lower bound (Q46, D9): 1.5 s is how long the fade lasts as much as how soon it is over. The first tinted capture
/// (`first`) is the fade's first frame to within the recording's period, the last tinted one its last. A `get-text`
/// round trip is the period; the sampling error is at most three of them (one before the first frame is seen, one for
/// the capture itself, one before the last), and it must be too small to excuse an 800 ms expiry — otherwise this check
/// could not fail and says so.
fn fade_lasts(
    cols: u16,
    post: &[&Capture],
    first: Duration,
    zone: (&[usize], u16, u16),
    rest: Option<Rgb>,
    period: Duration,
) -> Result<()> {
    let (rows, x, width) = zone;
    let last_tinted = post
        .iter()
        .rev()
        .find(|capture| {
            rect_bgs(capture, rows, x, width)
                .iter()
                .any(|cell| *cell != rest)
        })
        .context("a tinted capture")?;
    let tolerance = period * 3;
    ensure!(
        tolerance <= Duration::from_millis(600),
        "{cols}: the recording is too coarse to tell 1.5 s from 0.8 s: its period is {period:?}"
    );
    ensure!(
        last_tinted.at + tolerance >= first + Duration::from_millis(1_500),
        "{cols}: the fade lasts 1.5 s: tinted from {first:?} to {:?} (sampling tolerance {tolerance:?})",
        last_tinted.at
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j74_an_accepted_cast_fades_its_own_slot_and_settles() -> Result<()> {
    for cols in [92_u16, 187] {
        let Some(rig) = rig(IMMERSIVE, cols, false)? else {
            return Ok(());
        };
        let rest = rig.rest()?;
        ensure!(
            rest[0].is_some(),
            "{cols}: the resting slot paints its own background: {rest:?}"
        );
        let (captures, acted, _) = rig.cast_and_record(0)?;
        ensure!(rig.witness("build"), "{cols}: the cast ran");
        let accepted = accepted_at(&captures, acted, "Build")
            .context("the cast's first Step was drawn after the second click")?;
        let (rows, x, width) = rig.zone(0);
        let post: Vec<&Capture> = captures
            .iter()
            .filter(|capture| capture.at >= accepted)
            .collect();
        // Only post-acceptance frames count: the flash, an intermediate colour, a monotone fade.
        let flash = post
            .iter()
            .find(|capture| rig.bg(capture, 0) != rest[0])
            .with_context(|| {
                format!("{cols}: no frame after acceptance left the resting background")
            })?;
        ensure!(
            flash.at <= accepted + Duration::from_secs(1),
            "{cols}: the flash comes within a second of acceptance ({:?} against {accepted:?})",
            flash.at
        );
        let mut colours: Vec<Option<Rgb>> = Vec::new();
        for capture in &post {
            let colour = rig.bg(capture, 0);
            if colour != rest[0] && !colours.contains(&colour) {
                colours.push(colour);
            }
            let cells = rect_bgs(capture, &rows, x, width);
            ensure!(
                cells.iter().all(|cell| *cell == cells[0]),
                "{cols}: the whole slot rectangle is one colour at {:?}: {cells:?}",
                capture.at
            );
        }
        ensure!(
            colours.len() >= 2,
            "{cols}: the flash and at least one intermediate colour were drawn: {colours:?}"
        );
        // From the frame that flashes on (the Step line and the fade's first frame may be a frame apart), the
        // distance from rest only shrinks.
        let mut farthest = u32::MAX;
        for capture in post
            .iter()
            .skip_while(|capture| rig.bg(capture, 0) == rest[0])
        {
            let away = distance(rig.bg(capture, 0), rest[0]);
            ensure!(
                away <= farthest,
                "{cols}: the fade only moves toward rest ({away} after {farthest}) at {:?}",
                capture.at
            );
            farthest = away;
        }
        let period = captures
            .windows(2)
            .map(|pair| pair[1].at.saturating_sub(pair[0].at))
            .max()
            .unwrap_or_default();
        let settled = accepted + Duration::from_millis(1_500) + period;
        for capture in captures.iter().filter(|capture| capture.at > settled) {
            ensure!(
                rect_bgs(capture, &rows, x, width)
                    .iter()
                    .all(|cell| *cell == rest[0]),
                "{cols}: at {:?} (acceptance {accepted:?}) the slot is at rest again",
                capture.at
            );
        }
        ensure!(
            captures.last().is_some_and(|last| last.at > settled),
            "{cols}: the recording outlasted the fade"
        );
        fade_lasts(cols, &post, flash.at, (&rows, x, width), rest[0], period)?;
        for capture in captures.iter().filter(|capture| capture.at >= acted) {
            for (index, resting) in rest.iter().enumerate().skip(1) {
                ensure!(
                    rig.bg(capture, index) == *resting,
                    "{cols}: slot {index} never changes at {:?}",
                    capture.at
                );
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j74_a_refused_cast_and_animation_off_tint_nothing() -> Result<()> {
    for (config, index, witness) in [(IMMERSIVE, 2_usize, "same"), (IMMERSIVE_STILL, 0, "build")] {
        let Some(rig) = rig(config, 92, false)? else {
            return Ok(());
        };
        let rest = rig.rest()?;
        let (captures, acted, armed) = rig.cast_and_record(index)?;
        let consumed = rig.never_fades(&captures, acted, (index, armed), &rest, witness)?;
        if witness == "same" {
            ensure!(!rig.witness("same"), "the claimed key cast nothing");
            ensure!(
                captures[consumed..]
                    .iter()
                    .any(|capture| capture.flat().contains("key 3 is claimed")),
                "the refusal is the ordinary diagnostic, drawn after the click was consumed"
            );
        } else {
            ensure!(rig.witness("build"), "animation off still casts");
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j74_a_cast_refused_at_its_first_step_tints_nothing() -> Result<()> {
    // D2: the coordinator shows `step 1/1` before the summon's folder check refuses it; that footer is a projection,
    // not an acceptance, and the slot must not flash.
    for cols in [92_u16, 187] {
        let Some(rig) = rig(IMMERSIVE, cols, true)? else {
            return Ok(());
        };
        let rest = rig.rest()?;
        let (captures, acted, armed) = rig.cast_and_record(4)?;
        let consumed = rig.never_fades(&captures, acted, (4, armed), &rest, &format!("{cols}"))?;
        ensure!(
            captures[consumed..].iter().any(|capture| capture
                .flat()
                .contains("did not start: step 1/1 (summon) was refused")),
            "{cols}: the cast was refused at its first Step — the oracle reached the refusal after the click was consumed"
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j74_a_focus_loss_ends_the_fade_and_nothing_replays() -> Result<()> {
    let Some(rig) = rig(IMMERSIVE, 92, false)? else {
        return Ok(());
    };
    let rest = rig.rest()?;
    // Cast, and wait for a frame that is the fade: the footer shows the cast and the slot is off its rest. Only then
    // is the focus loss a cancellation of something.
    click(&rig.harness, rig.pane, rig.cell(1), rig.keys, false)?;
    rig.harness.wait_for_text(rig.pane, "the slot armed", |t| {
        spell_cast::flat(t).contains("click again or press")
    })?;
    click(&rig.harness, rig.pane, rig.cell(1), rig.keys, false)?;
    rig.harness.wait_for("a live fade", |_| {
        let capture = rig.capture()?;
        let casting = capture.flat().contains("'Freeze'");
        Ok((casting && rig.bg(&capture, 1) != rest[1]).then_some(()))
    })?;
    rig.harness.send(rig.pane, FOCUS_OUT)?;
    let captures = record(&rig.harness, rig.pane, Duration::from_millis(1_500))?;
    let first_rest = captures
        .iter()
        .position(|capture| rig.bg(capture, 1) == rest[1])
        .context("the fade ended at the focus loss")?;
    ensure!(
        captures[first_rest].at < Duration::from_millis(700),
        "the focus loss ends it at once: {:?}",
        captures[first_rest].at
    );
    for capture in &captures[first_rest..] {
        ensure!(
            rig.bg(capture, 1) == rest[1],
            "unfocused: at rest from then on, at {:?}",
            capture.at
        );
    }
    ensure!(rig.witness("freeze"), "the cast ran");
    rig.harness.send(rig.pane, FOCUS_IN)?;
    for capture in record(&rig.harness, rig.pane, Duration::from_millis(1_000))? {
        ensure!(
            rig.bg(&capture, 1) == rest[1],
            "refocused: no replay at {:?}",
            capture.at
        );
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j74_arming_a_fading_slot_ends_its_fade_and_a_disarm_replays_nothing() -> Result<()> {
    // D8: a click that arms a slot while its fade is still live clears the fade — the armed slot is
    // one constant colour, and `esc` leaves the idle bar at once instead of the fade's remainder.
    let Some(rig) = rig(IMMERSIVE, 92, false)? else {
        return Ok(());
    };
    let rest = rig.rest()?;
    click(&rig.harness, rig.pane, rig.cell(0), rig.keys, false)?;
    rig.harness.wait_for_text(rig.pane, "the slot armed", |t| {
        spell_cast::flat(t).contains("click again or press")
    })?;
    let cast = Instant::now();
    click(&rig.harness, rig.pane, rig.cell(0), rig.keys, false)?;
    rig.harness.wait_for("a live fade", |_| {
        let capture = rig.capture()?;
        let casting = capture.flat().contains("'Build'");
        Ok((casting && rig.bg(&capture, 0) != rest[0]).then_some(()))
    })?;
    click(&rig.harness, rig.pane, rig.cell(0), rig.keys, false)?;
    rig.harness
        .wait_for_text(rig.pane, "the slot armed again", |t| {
            spell_cast::flat(t).contains("click again or press")
        })?;
    let armed = record(&rig.harness, rig.pane, Duration::from_millis(300))?;
    let colour = rig.bg(&armed[0], 0);
    ensure!(colour != rest[0], "the armed slot is off its rest");
    for capture in &armed {
        ensure!(
            rig.bg(capture, 0) == colour,
            "armed: one constant colour, no fade beneath it, at {:?}",
            capture.at
        );
    }
    ensure!(
        cast.elapsed() < Duration::from_millis(900),
        "too slow to witness the fade's remainder: {:?}",
        cast.elapsed()
    );
    rig.harness.send(rig.pane, "\x1b")?;
    let after = record(&rig.harness, rig.pane, Duration::from_millis(1_500))?;
    let first_rest = after
        .iter()
        .position(|capture| rig.bg(capture, 0) == rest[0])
        .context("esc left the idle bar")?;
    ensure!(
        after[first_rest].at < Duration::from_millis(250),
        "esc leaves the idle bar at once, not after the fade's remainder: {:?}",
        after[first_rest].at
    );
    for capture in &after[first_rest..] {
        ensure!(
            rig.bg(capture, 0) == rest[0],
            "disarmed: at rest from then on, nothing replays, at {:?}",
            capture.at
        );
    }
    ensure!(rig.witness("build"), "the cast ran");
    Ok(())
}
