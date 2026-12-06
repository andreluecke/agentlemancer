//! **J73 — a first click arms a Bar slot, a second casts it once** (Arc 22 slice 4, S4-A2 and the run's smoke;
//! ADR-0058's and ADR-0023's 2026-11-13 amendments).
//!
//! The built cockpit, immersive, in a private mux 92 columns wide (and resized to 187 for the hotbar), each click sent
//! as the SGR report a terminal writes (J34's path; the desk's G3 adds real pointer input):
//!
//! 1. a click on the slot's key, glyph or edge cell arms it — the footer names its Step kinds and how to cast — a gap
//!    arms nothing; the second click casts once (one witness line), a third arms again; the hotbar's name row is the
//!    slot too;
//! 2. `esc`, a right click, a click elsewhere and another key each disarm, and nothing is cast;
//! 3. an edited and a deleted file, `?`, a focus loss and a resize each clear the arming;
//! 4. an input Spell's second click reaches the real text field; a cast click while a Spell runs gets the digit's
//!    `already running`; a Card armed with `ctrl-t` and a worktree row armed by two clicks each stay armed through a
//!    bar cast; below 80 columns and in plain no click there casts.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_bar.rs"]
mod spell_bar;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use std::path::Path;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::playground::{ClickButton, mouse_report};
use agentlemancer_e2e::{
    Harness, Placement, agent_row, window_cols_lua, worktree_armed, worktree_row,
};
use anyhow::{Context as _, Result, ensure};
use spell_bar::{FOCUS_IN, FOCUS_OUT, IMMERSIVE, PLAIN, click, screen, slot_x};
use spell_cast::{
    close_spellbook, fifo, flat, release, spell_file, text, wait_accepted_world, wait_footer,
    witness,
};
use spell_keys::{keyed, record, sh};

/// The mux window's width: wider than every width a journey here resizes the cockpit to.
const WINDOW_COLS: u16 = 200;

/// The four keyed Spells of these journeys, in digit order.
const SLOTS: usize = 4;

/// `printf x >> <count>`: one byte per cast.
fn count_command(count: &Path) -> String {
    format!("printf x >> {}", sh(&text(count)))
}

fn casts(count: &Path) -> usize {
    std::fs::read(count).map_or(0, |bytes| bytes.len())
}

/// A cockpit `cols` wide over the four Spells: 1 Build (counts), 2 Freeze (counts into its own file), 3 Ask (one text
/// Input, records the answer), 4 Held (waits on `gate`).
struct Rig {
    harness: Harness,
    pane: u64,
    build: std::path::PathBuf,
    freeze: std::path::PathBuf,
    answer: std::path::PathBuf,
    gate: std::path::PathBuf,
    _seen: tempfile::TempDir,
}

fn rig(cols: u16, config: &str) -> Result<Option<Rig>> {
    rig_with(cols, config, |_| Ok(()))
}

/// [`rig`], with `setup` run on the harness before the cockpit starts (a project added, a fixture laid).
fn rig_with(
    cols: u16,
    config: &str,
    setup: impl FnOnce(&Harness) -> Result<()>,
) -> Result<Option<Rig>> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? else {
        return Ok(None);
    };
    harness.write_config(config)?;
    setup(&harness)?;
    let seen = witness()?;
    let (build, freeze, answer, gate) = (
        seen.path().join("build"),
        seen.path().join("freeze"),
        seen.path().join("answer"),
        seen.path().join("gate"),
    );
    fifo(&gate)?;
    spell_file(
        &harness,
        "build.toml",
        &keyed("Build", Some(1), Some("🔥"), "", &count_command(&build)),
    )?;
    spell_file(
        &harness,
        "freeze.toml",
        &keyed(
            "Freeze",
            Some(2),
            Some("❄\\uFE0F"),
            "",
            &count_command(&freeze),
        ),
    )?;
    spell_file(
        &harness,
        "ask.toml",
        &keyed(
            "Ask",
            Some(3),
            Some("⎈"),
            "\n[[inputs]]\nid = \"x\"\nlabel = \"Value\"\n",
            &record("\"$AGENTLEMANCER_INPUT_X\"", &answer),
        ),
    )?;
    spell_file(
        &harness,
        "held.toml",
        &keyed(
            "Held",
            Some(4),
            None,
            "",
            &format!("cat {} > /dev/null", sh(&text(&gate))),
        ),
    )?;
    let pane = spell_bar::start_sidebar_resizable(&harness, cols)?;
    wait_accepted_world(&harness, pane)?;
    Ok(Some(Rig {
        harness,
        pane,
        build,
        freeze,
        answer,
        gate,
        _seen: seen,
    }))
}

impl Rig {
    /// The keycap row once the compact bar (`cols` < 125) or the hotbar is drawn with slot 1.
    fn keys_row(&self, cols: u16) -> Result<usize> {
        let x = slot_x(cols, SLOTS, 0);
        let first = if cols >= 125 { " 1 🔥" } else { "1🔥" };
        self.harness
            .wait_for(&format!("the bar at {cols} columns"), |h| {
                let (lines, keys) = screen(h, self.pane)?;
                Ok(keys.filter(|keys| {
                    let row = if cols >= 125 { keys - 1 } else { *keys };
                    spell_bar::drawn_at(&lines[row], x, first)
                }))
            })
    }

    fn click(&self, col: u16, row: usize, right: bool) -> Result<()> {
        click(&self.harness, self.pane, col, row, right)
    }

    fn footer(&self) -> Result<String> {
        Ok(flat(&self.harness.text(self.pane)?))
    }

    fn wait_armed(&self, words: &str) -> Result<()> {
        wait_footer(&self.harness, self.pane, "the armed clause", words).map(|_| ())
    }

    fn wait_unarmed(&self, what: &str) -> Result<()> {
        self.harness
            .wait_for_text(self.pane, what, |screen| {
                !flat(screen).contains("click again or press")
            })
            .map(|_| ())
    }
}

const ARMED_BUILD: &str = "armed 🔥 Build · run · click again or press 1 to cast";

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_a_first_click_arms_and_a_second_casts_once() -> Result<()> {
    let Some(rig) = rig(92, IMMERSIVE)? else {
        return Ok(());
    };
    let keys = rig.keys_row(92)?;
    let x = slot_x(92, SLOTS, 0);
    // A gap arms nothing.
    rig.click(x + 3, keys, false)?;
    rig.click(x + 3, keys, false)?;
    ensure!(
        !rig.footer()?.contains("click again or press"),
        "a gap arms nothing"
    );
    ensure!(casts(&rig.build) == 0, "a gap casts nothing");
    for (cell, expected) in [(x, 1_usize), (x + 1, 2), (x + 2, 3)] {
        rig.click(cell, keys, false)?;
        rig.wait_armed(ARMED_BUILD)?;
        ensure!(
            casts(&rig.build) == expected - 1,
            "the first click on cell {cell} cast nothing"
        );
        rig.click(cell, keys, false)?;
        rig.harness.wait_for("the second click's cast", |_| {
            Ok((casts(&rig.build) == expected).then_some(()))
        })?;
        wait_footer(&rig.harness, rig.pane, "Build finished", "'Build' finished")?;
        rig.wait_unarmed("the cast disarmed")?;
        ensure!(
            casts(&rig.build) == expected,
            "cell {cell}: one cast per two clicks"
        );
    }
    // The hotbar: the name row arms, the top row casts.
    rig.harness.resize_to(rig.pane, 187)?;
    let keys = rig.keys_row(187)?;
    let x = slot_x(187, SLOTS, 0);
    rig.click(x + 3, keys, false)?;
    rig.wait_armed(ARMED_BUILD)?;
    rig.click(x + 9, keys - 1, false)?;
    rig.harness.wait_for("the hotbar's cast", |_| {
        Ok((casts(&rig.build) == 4).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_esc_a_right_click_a_click_elsewhere_and_another_key_disarm() -> Result<()> {
    let Some(rig) = rig(92, IMMERSIVE)? else {
        return Ok(());
    };
    let keys = rig.keys_row(92)?;
    let x = slot_x(92, SLOTS, 0);
    let arm = |rig: &Rig| -> Result<()> {
        rig.click(x, keys, false)?;
        rig.wait_armed(ARMED_BUILD)
    };
    arm(&rig)?;
    rig.harness.send(rig.pane, "\u{1b}")?;
    rig.wait_unarmed("esc disarms")?;
    arm(&rig)?;
    rig.click(x, keys, true)?;
    rig.wait_unarmed("a right click disarms")?;
    arm(&rig)?;
    rig.click(2, 0, false)?;
    rig.wait_unarmed("a click elsewhere disarms")?;
    arm(&rig)?;
    rig.harness.send(rig.pane, "j")?;
    rig.wait_unarmed("another key disarms")?;
    // After every disarm the next click arms again, never casts.
    arm(&rig)?;
    ensure!(
        casts(&rig.build) == 0,
        "nothing was cast by a disarmed slot"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_a_change_an_overlay_a_focus_loss_and_a_resize_clear_the_arming() -> Result<()> {
    let Some(rig) = rig(92, IMMERSIVE)? else {
        return Ok(());
    };
    let keys = rig.keys_row(92)?;
    let (x1, x2) = (slot_x(92, SLOTS, 0), slot_x(92, SLOTS, 1));
    // D1: a slot's identity includes its file's content. Rewriting a file with its own bytes — and a scan that then
    // read another file's edit (the bar shows it) — keeps the arming.
    rig.click(x1, keys, false)?;
    rig.wait_armed(ARMED_BUILD)?;
    let build = rig.harness.spells_dir().join("build.toml");
    let body = std::fs::read_to_string(&build)?;
    std::fs::write(&build, &body)?;
    let held = rig.harness.spells_dir().join("held.toml");
    let held_body = std::fs::read_to_string(&held)?;
    std::fs::write(
        &held,
        held_body.replace("key = 4\n", "key = 4\nglyph = \"◆\"\n"),
    )?;
    rig.harness.wait_for("a scan that read both files", |h| {
        let (lines, keys) = screen(h, rig.pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], slot_x(92, SLOTS, 3), "4◆ ")))
    })?;
    ensure!(
        rig.footer()?.contains("click again or press 1 to cast"),
        "unchanged bytes keep the arming"
    );
    // An edit of only what the cast runs — the command; the name, key and glyph the bar draws stay — clears it.
    std::fs::write(&build, body.replace("printf x", "printf y"))?;
    rig.wait_unarmed("an execution-only edit clears its arming")?;
    // So does an edit of the glyph.
    rig.click(x1, keys, false)?;
    rig.wait_armed(ARMED_BUILD)?;
    std::fs::write(&build, std::fs::read_to_string(&build)?.replace("🔥", "⎈"))?;
    rig.wait_unarmed("an edited glyph clears its arming")?;
    // A deleted file.
    rig.click(x2, keys, false)?;
    rig.wait_armed("armed ❄ Freeze · run · click again or press 2 to cast")?;
    std::fs::remove_file(rig.harness.spells_dir().join("freeze.toml"))?;
    rig.wait_unarmed("a deleted file clears its arming")?;
    let keys = rig.harness.wait_for("three slots", |h| {
        let (lines, keys) = screen(h, rig.pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], slot_x(92, 3, 0), "1⎈ ")))
    })?;
    let x1 = slot_x(92, 3, 0);
    // D1, a broken file's slot: it arms like any other, and an edit that keeps its one finding (a comment) clears it.
    let broken = rig.harness.spells_dir().join("broken.toml");
    let broken_body = "version = 1\nname = \"Broken\"\nkey = 5\n";
    std::fs::write(&broken, broken_body)?;
    rig.harness.wait_for("the broken file's slot", |h| {
        let (lines, keys) = screen(h, rig.pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], slot_x(92, 4, 3), "5! ")))
    })?;
    rig.click(slot_x(92, 4, 3), keys, false)?;
    rig.wait_armed("broken.toml cannot be cast")?;
    std::fs::write(&broken, format!("{broken_body}# a comment\n"))?;
    rig.wait_unarmed("an edit of a broken file that keeps its finding count clears its arming")?;
    std::fs::remove_file(&broken)?;
    rig.harness.wait_for("three slots again", |h| {
        let (lines, keys) = screen(h, rig.pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], slot_x(92, 3, 0), "1⎈ ")))
    })?;
    for (what, act) in [
        ("an overlay", &|rig: &Rig| -> Result<()> {
            rig.harness.send(rig.pane, "?")?;
            rig.harness
                .wait_for_text(rig.pane, "the key map", |t| t.contains("NAVIGATE"))?;
            rig.harness.send(rig.pane, "\u{1b}")
        } as &dyn Fn(&Rig) -> Result<()>),
        ("a focus loss", &|rig: &Rig| -> Result<()> {
            rig.harness.send(rig.pane, FOCUS_OUT)?;
            rig.harness.send(rig.pane, FOCUS_IN)
        }),
    ] {
        rig.click(x1, keys, false)?;
        rig.wait_armed("click again or press 1 to cast")?;
        act(&rig)?;
        rig.wait_unarmed(what)?;
    }
    rig.click(x1, keys, false)?;
    rig.wait_armed("click again or press 1 to cast")?;
    rig.harness.resize_to(rig.pane, 100)?;
    rig.wait_unarmed("a resize clears the arming")?;
    ensure!(
        casts(&rig.build) == 0 && casts(&rig.freeze) == 0,
        "nothing was cast"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_the_field_a_run_a_cards_arming_and_no_bar_without_a_bar() -> Result<()> {
    let Some(rig) = rig(92, IMMERSIVE)? else {
        return Ok(());
    };
    let keys = rig.keys_row(92)?;
    let x = |index: usize| slot_x(92, SLOTS, index);
    // An input Spell: the second click reaches the real field.
    rig.click(x(2), keys, false)?;
    rig.wait_armed("armed ⎈ Ask · 1 input, then run · click again or press 3 to cast")?;
    rig.click(x(2), keys, false)?;
    wait_footer(
        &rig.harness,
        rig.pane,
        "the text field",
        "type the answer enter cast esc cancel",
    )?;
    rig.harness.send(rig.pane, "abc\r")?;
    rig.harness.wait_for("the answer", |_| {
        Ok(std::fs::read_to_string(&rig.answer)
            .ok()
            .filter(|answer| answer == "abc"))
    })?;
    // The Spellbook the answered field left open is peeled with witnessed keys before the bar returns (D4); the
    // Spell's settlement is on the footer before the next section casts.
    close_spellbook(&rig.harness, rig.pane)?;
    wait_footer(&rig.harness, rig.pane, "Ask finished", "'Ask' finished")?;
    // A cast click while a Spell runs gets the digit's refusal.
    let keys = rig.keys_row(92)?;
    rig.click(x(3), keys, false)?;
    rig.click(x(3), keys, false)?;
    wait_footer(
        &rig.harness,
        rig.pane,
        "Held running",
        "'Held' · step 1/1: run",
    )?;
    rig.click(x(1), keys, false)?;
    rig.click(x(1), keys, false)?;
    wait_footer(
        &rig.harness,
        rig.pane,
        "the running refusal",
        "Spell 'Held' is already running",
    )?;
    ensure!(
        casts(&rig.freeze) == 0,
        "nothing ran beside the running Spell"
    );
    release(&rig.gate)?;
    wait_footer(&rig.harness, rig.pane, "Held finished", "'Held' finished")?;

    // A Card armed with ctrl-t stays armed through a bar cast.
    let agent = rig.harness.start_fixture(Placement::NewTab, "j73-card")?;
    rig.harness.send_line(agent, "prompt keep me armed")?;
    rig.harness
        .wait_for_text(rig.pane, "the agent's row", |screen| {
            agent_row(screen, CardState::Done, "keep me armed").is_some()
        })?;
    rig.harness
        .select_attention_titled(rig.pane, "keep me armed")?;
    rig.harness.send(rig.pane, "\u{14}")?;
    wait_footer(
        &rig.harness,
        rig.pane,
        "the Card armed",
        "armed keep me armed",
    )?;
    let keys = rig.keys_row(92)?;
    rig.click(x(0), keys, false)?;
    rig.wait_armed(ARMED_BUILD)?;
    rig.click(x(0), keys, false)?;
    rig.harness.wait_for("the bar's cast", |_| {
        Ok((casts(&rig.build) == 1).then_some(()))
    })?;
    let footer = rig.footer()?;
    ensure!(
        footer.contains("armed keep me armed"),
        "the Card is still armed: {footer}"
    );
    drop(rig);

    // Below 80 columns and in plain, no click casts or arms.
    for (cols, config) in [(79_u16, IMMERSIVE), (92, PLAIN)] {
        let Some(bare) = crate::rig(cols, config)? else {
            return Ok(());
        };
        let (lines, keys) = screen(&bare.harness, bare.pane)?;
        let row = keys.unwrap_or(lines.len().saturating_sub(1));
        for col in [cols - 4, cols - 8, cols - 16] {
            bare.click(col, row, false)?;
            bare.click(col, row, false)?;
        }
        ensure!(
            !bare.footer()?.contains("click again or press"),
            "{cols}: nothing armed"
        );
        // The digit after the clicks is served after them: once its cast finished, any cast a click made would have
        // run first (one Spell at a time).
        bare.harness.send(bare.pane, "2")?;
        bare.harness.wait_for("the digit's cast", |_| {
            Ok((casts(&bare.freeze) == 1).then_some(()))
        })?;
        wait_footer(
            &bare.harness,
            bare.pane,
            "Freeze finished",
            "'Freeze' finished",
        )?;
        ensure!(casts(&bare.build) == 0, "{cols}: nothing cast by a click");
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_the_armed_clause_keeps_its_steps_and_how_to_cast() -> Result<()> {
    // D3, G20: nine slots at 80 columns leave the narrowest left column (42 cells); slot 5 has a long name and sixteen
    // Steps. The armed clause keeps the Step description (the count when the kinds do not fit) and the cast
    // instruction beside a competing flash, and at 187 columns the kinds themselves.
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? else {
        return Ok(());
    };
    harness.write_config(IMMERSIVE)?;
    for digit in 1..=9_u8 {
        let (name, glyph, steps) = if digit == 5 {
            ("Rebuild the world tonight".to_owned(), "🌿", 16)
        } else {
            (format!("Spell {digit}"), "", 1)
        };
        let mut body = format!("version = 1\nname = \"{name}\"\nkey = {digit}\n");
        if !glyph.is_empty() {
            body.push_str(&["glyph = \"", glyph, "\"\n"].concat());
        }
        for _ in 0..steps {
            body += "\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\n";
        }
        spell_file(&harness, &format!("s{digit}.toml"), &body)?;
    }
    let pane = spell_bar::start_sidebar_resizable(&harness, 80)?;
    wait_accepted_world(&harness, pane)?;
    let keys = harness.wait_for("the compact bar with nine slots", |h| {
        let (lines, keys) = screen(h, pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys], slot_x(80, 9, 0), "1✧ ")))
    })?;
    let x5 = slot_x(80, 9, 4);
    click(&harness, pane, x5, keys, false)?;
    let narrow = wait_footer(
        &harness,
        pane,
        "the armed block at the narrowest left column",
        "16 steps · click again or press 5 to cast",
    )?;
    ensure!(
        flat(&narrow).contains("armed 🌿 Rebuild the world tonight"),
        "the name and the arming: {}",
        flat(&narrow)
    );
    // A competing clause: a flash raised first keeps its row; the block still has both facts.
    harness.send(pane, "\u{1b}")?;
    harness.wait_for_text(pane, "esc disarms", |t| {
        !flat(t).contains("click again or press")
    })?;
    harness.send(pane, "0")?;
    wait_footer(
        &harness,
        pane,
        "the zero refusal",
        &flat("0 casts nothing — a Spell's key is 1-9"),
    )?;
    click(&harness, pane, x5, keys, false)?;
    let competing = wait_footer(
        &harness,
        pane,
        "the armed block beside a flash",
        "click again or press 5 to cast",
    )?;
    let competing = flat(&competing);
    ensure!(
        competing.contains("armed 🌿") && competing.contains("16 steps"),
        "the slot and the Step count beside a flash: {competing}"
    );
    // Wide: the hotbar's left column holds the kinds themselves (two rows wrapped, nothing cut).
    harness.resize_to(pane, 187)?;
    let keys = harness.wait_for("the hotbar", |h| {
        let (lines, keys) = screen(h, pane)?;
        Ok(keys.filter(|keys| spell_bar::drawn_at(&lines[*keys - 1], slot_x(187, 9, 0), " 1 ✧")))
    })?;
    click(&harness, pane, slot_x(187, 9, 4) + 3, keys, false)?;
    let wide = wait_footer(
        &harness,
        pane,
        "the armed block at 187 columns",
        "click again or press 5 to cast",
    )?;
    ensure!(
        flat(&wide).contains("run → run → run"),
        "the kinds themselves: {}",
        flat(&wide)
    );
    Ok(())
}

/// The linked worktree's row the arming test arms: its short name, the shared `bar-` prefix removed.
const FEAT: &str = "ψ feat";

/// One plain left click on `ψ feat`'s name, wherever the sidebar draws it now.
fn click_feat(harness: &Harness, pane: u64) -> Result<()> {
    let screen = harness.text(pane)?;
    let row = screen
        .lines()
        .position(|line| worktree_row(line, FEAT).is_some())
        .with_context(|| format!("{FEAT} is drawn:\n{screen}"))?;
    let row = u16::try_from(row).context("a screen row fits u16")?;
    harness.send(pane, &mouse_report(row, 5, ClickButton::Left, false))
}

/// A worktree row armed with two clicks stays armed through the bar's arming click and its casting click: a bar cast is
/// the digit, never a go-there, and Spell arming is separate from a worktree's (S4-A2). A Card
/// armed with `ctrl-t` is the other subject, in `j73_the_field_a_run_a_cards_arming_and_no_bar_without_a_bar`.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j73_a_worktree_row_stays_armed_through_a_bar_arming_and_a_bar_cast() -> Result<()> {
    let Some(rig) = rig_with(92, IMMERSIVE, |harness| {
        let sandbox = GitSandbox::new(&harness.work_dir().with_file_name("j73-worktree"))?;
        let repo = sandbox.root().join("bar");
        let feat = sandbox.root().join("bar-feat");
        sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
        sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "feat",
                &text(&feat),
                "HEAD",
            ],
        )?;
        harness.run_agentlemancer(&["project", "add", &text(&repo)])?;
        Ok(())
    })?
    else {
        return Ok(());
    };
    let feat_armed = |screen: &str| worktree_row(screen, FEAT).is_some_and(worktree_armed);
    rig.harness
        .wait_for_text(rig.pane, "ψ feat drawn", |screen| {
            worktree_row(screen, FEAT).is_some()
        })?;
    click_feat(&rig.harness, rig.pane)?;
    rig.harness
        .wait_for_sidebar(rig.pane, "the first click to select ψ feat", |s| {
            s.worktree_selected(FEAT)
        })?;
    click_feat(&rig.harness, rig.pane)?;
    rig.harness
        .wait_for_text(rig.pane, "the second click to arm ψ feat", |screen| {
            feat_armed(screen)
        })?;
    let keys = rig.keys_row(92)?;
    let x = slot_x(92, SLOTS, 0);
    rig.click(x, keys, false)?;
    rig.wait_armed(ARMED_BUILD)?;
    ensure!(
        feat_armed(&rig.harness.text(rig.pane)?),
        "the bar's arming click left ψ feat armed:\n{}",
        rig.harness.text(rig.pane)?
    );
    rig.click(x, keys, false)?;
    rig.harness.wait_for("the bar's cast", |_| {
        Ok((casts(&rig.build) == 1).then_some(()))
    })?;
    rig.wait_unarmed("the Spell arming gone after the cast")?;
    let screen = rig.harness.text(rig.pane)?;
    ensure!(
        feat_armed(&screen),
        "the bar's cast left ψ feat armed — it went nowhere:\n{screen}"
    );
    ensure!(
        casts(&rig.build) == 1,
        "exactly one cast, and no go-there: {}",
        casts(&rig.build)
    );
    Ok(())
}
