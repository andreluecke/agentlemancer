//! **J70 — the Spellbook's order and rows, the dynamic key map and the footer with its Glyph** (Arc 22 slice 3,
//! S3-A5; ADR-0058).
//!
//! The built cockpit in a private headless mux: the Spellbook lists Summon, then the keyed Spell files in digit
//! order, then everything else in raw filename byte order, adding the file name where two names collide and an
//! annotation for inputs, a refused glyph, a fatal problem and a claim made twice; `?` lists each bound digit after
//! the ordinary keys, notes the refused ones, lists no unbound digit and scrolls to its last entry; the running
//! footer carries the Glyph, and a failed Spell's outcome is the compact form at 40 columns and the full form at 187
//! with its account under `S`.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use agentlemancer_e2e::{Harness, Placement, per_words, window_cols_lua};
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    close_spellbook, open_list, select_spell, spell_file, start, start_sidebar, transcript_with,
    wait_accepted_world, wait_footer, witness,
};
use spell_keys::{help_to_end, keyed, lines, spell_noun, touch, wait_exists};

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "one world, every row kind read in order"
)]
fn j70_the_spellbook_order_and_rows() -> Result<()> {
    let Some(harness) = start(125)? else {
        return Ok(());
    };
    let seen = witness()?;
    let mark = |file: &str| touch(&seen.path().join(file));
    spell_file(
        &harness,
        "z.toml",
        &keyed("Zed", Some(1), Some("🔥"), "", &mark("z")),
    )?;
    spell_file(
        &harness,
        "m.toml",
        &keyed(
            "Em",
            Some(2),
            None,
            "\n[[inputs]]\nid = \"a\"\nlabel = \"A\"\n\n[[inputs]]\nid = \"b\"\nlabel = \"B\"\n",
            &mark("m"),
        ),
    )?;
    spell_file(
        &harness,
        "a.toml",
        &keyed("Ay", Some(3), Some("⎈"), "", &mark("a")),
    )?;
    spell_file(
        &harness,
        "same1.toml",
        &keyed("Same", None, None, "", &mark("s1")),
    )?;
    spell_file(
        &harness,
        "same2.toml",
        &keyed("Same", None, None, "", &mark("s2")),
    )?;
    spell_file(
        &harness,
        "B.toml",
        &keyed("Bee", None, Some("👍🏽"), "", &mark("bee")),
    )?;
    spell_file(
        &harness,
        "k.toml",
        &keyed("Kay", Some(4), None, "", &mark("k")),
    )?;
    spell_file(
        &harness,
        "kk.toml",
        &keyed("Kay too", Some(4), None, "", &mark("kk")),
    )?;
    spell_file(
        &harness,
        "bad.toml",
        "version = 1\nname = \"Bad\"\n\n[[steps]]\nkind = \"pain\"\n",
    )?;
    spell_cast::script(&harness.spells_dir().join("c-exe"), &mark("c"))?;
    let sidebar = start_sidebar(&harness)?;
    open_list(&harness, sidebar)?;
    let screen = harness.wait_for("every row", |h| {
        let screen = lines(h, sidebar)?;
        Ok(screen
            .iter()
            .any(|line| line.contains("c-exe"))
            .then_some(screen))
    })?;
    let order: Vec<&str> = [
        per_words("+ Summon", "+ Start"),
        "Zed",
        "Em",
        "Ay",
        "Kay  ",
        "Kay too",
        "Bee",
        "Bad",
        "c-exe",
        "Same (same1.toml)",
        "Same (same2.toml)",
    ]
    .to_vec();
    let mut at = 0;
    for wanted in &order {
        let found = screen[at..]
            .iter()
            .position(|line| line.contains(wanted))
            .with_context(|| format!("{wanted:?} after row {at}:\n{}", screen.join("\n")))?;
        at += found + 1;
    }
    let row = |needle: &str| {
        screen
            .iter()
            .find(|line| line.contains(needle))
            .cloned()
            .unwrap_or_default()
    };
    let checked = per_words("checked at cast", "checked when sent");
    ensure!(
        row("Zed").starts_with("  1 🔥 Zed  [") && row("Zed").contains(checked),
        "{}",
        row("Zed")
    );
    ensure!(
        row("Em").contains(per_words(
            "[takes 2 inputs, checked at cast]",
            "[asks for 2 inputs, checked when sent]"
        )),
        "{}",
        row("Em")
    );
    ensure!(row("Bee").contains("[glyph refused, "), "{}", row("Bee"));
    ensure!(
        row("Bad").starts_with("! ")
            && row("Bad").contains(per_words(
                "[cannot be cast: 1 problem]",
                "[can't be sent: 1 problem]"
            )),
        "{}",
        row("Bad")
    );
    ensure!(
        row("Kay  ").starts_with("! 4 ")
            && row("Kay  ").contains("[key 4 also claimed by kk.toml]")
    );
    ensure!(
        row("c-exe").starts_with("       c-exe"),
        "an executable: blank key and slot: {}",
        row("c-exe")
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j70_the_help_lists_bound_digits_and_scrolls_to_the_last() -> Result<()> {
    let Some(harness) = start(40)? else {
        return Ok(());
    };
    let seen = witness()?;
    for key in [1_u8, 2, 3, 5, 6, 7, 9] {
        spell_file(
            &harness,
            &format!("k{key}.toml"),
            &keyed(
                &format!("Spell{key}"),
                Some(key),
                Some("⎈"),
                "",
                &touch(&seen.path().join(format!("k{key}"))),
            ),
        )?;
    }
    spell_file(
        &harness,
        "k9b.toml",
        &keyed(
            "Other9",
            Some(9),
            None,
            "",
            &touch(&seen.path().join("k9b")),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    harness.send(sidebar, "?")?;
    harness.wait_for_text(sidebar, "the key map", |screen| {
        screen.contains("esc close")
    })?;
    let screen = help_to_end(&harness, sidebar)?;
    let body: Vec<&str> = screen.lines().collect();
    let joined = spell_cast::flat(&screen);
    ensure!(
        joined.contains(&format!(
            "9 claimed by k9.toml, k9b.toml — {}",
            per_words("neither is cast", "neither is sent")
        )),
        "the last entry, 9, noted as claimed twice, on the last page:\n{screen}"
    );
    let place = |needle: &str| joined.find(needle);
    let (at_5, at_6, at_7, at_9) = (
        place("⎈ Spell5"),
        place("⎈ Spell6"),
        place("⎈ Spell7"),
        place("9 claimed by"),
    );
    ensure!(
        at_7.is_some()
            && at_7 < at_9
            && (at_6.is_none() || at_6 < at_7)
            && (at_5.is_none() || at_5 < at_6),
        "digit order on the last page:\n{screen}"
    );
    for unbound in ['4', '8'] {
        ensure!(
            !body
                .iter()
                .any(|line| line.trim_start().starts_with(&format!("{unbound} "))
                    && line.contains('⎈')),
            "no phantom {unbound}:\n{screen}"
        );
    }
    ensure!(
        !joined.contains("Other9") && !joined.contains("Spell9"),
        "a digit claimed twice lists no name of its own, only the files:\n{screen}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j70_the_footer_carries_the_glyph_and_the_outcome_narrow_and_wide() -> Result<()> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(200))? else {
        return Ok(());
    };
    let seen = witness()?;
    let gate = seen.path().join("gate");
    spell_cast::fifo(&gate)?;
    spell_file(
        &harness,
        "three.toml",
        &format!(
            "version = 1\nname = \"Three\"\nkey = 1\nglyph = \"🔥\"\n\n[[steps]]\nkind = \"run\"\ncommand = '''cat {} > /dev/null'''\n\n[[steps]]\nkind = \"run\"\ncommand = \"exit 3\"\n\n[[steps]]\nkind = \"run\"\ncommand = '''{}'''\n",
            spell_keys::sh(&spell_cast::text(&gate)),
            touch(&seen.path().join("never"))
        ),
    )?;
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    wait_accepted_world(&harness, pane)?;
    harness.resize_to(pane, 40)?;
    let noun = spell_noun();

    harness.send(pane, "1")?;
    let running = harness.wait_for("the running line", |h| {
        Ok(lines(h, pane)?
            .into_iter()
            .find(|line| line.contains(&format!("{noun} 'Three' · step 1/3: run"))))
    })?;
    ensure!(
        running.starts_with(&format!("🔥 {noun} 'Three' · step 1/3: run")),
        "{running:?}"
    );
    spell_cast::release(&gate)?;

    // The compact form cut to the 37 cells after the slot by the tier's mark.
    let compact = format!(
        "🔥 {}",
        agentlemancer_ui::render::truncate(
            &format!("{noun} 'Three' failed at step 2/3 — S shows what was left"),
            37
        )
    );
    let line = harness.wait_for("the compact outcome at 40", |h| {
        Ok(lines(h, pane)?
            .into_iter()
            .find(|line| line.contains(&format!("{noun} 'Three' failed"))))
    })?;
    ensure!(line == compact, "40 columns: {line:?}");

    harness.resize_to(pane, 187)?;
    let full = format!(
        "🔥 {noun} 'Three' failed at step 2/3 (run): exited with status 3; 1 skipped; left behind: nothing — S shows the transcript"
    );
    let line = harness.wait_for("the full outcome at 187", |h| {
        Ok(lines(h, pane)?
            .into_iter()
            .find(|line| line.starts_with(&full)))
    })?;
    // Immersive: the hotbar's top row shares this screen row, right-anchored, so the status line is whole and only the
    // Spell's slot follows it. Plain draws no bar: the line is today's, byte for byte (the S3 pin).
    ensure!(
        line[full.len()..].trim() == per_words("1 🔥", ""),
        "187 columns: {line:?}"
    );
    ensure!(
        !seen.path().join("never").exists(),
        "the third step was skipped"
    );

    harness.resize_to(pane, 40)?;
    transcript_with(
        &harness,
        pane,
        &[
            "ran: 1 run",
            "failed: 2 run — exited with status 3",
            "skipped: 3 run",
        ],
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j70_two_spells_named_alike_are_told_apart_and_the_second_casts_by_its_own_witness() -> Result<()>
{
    // Q36 and review finding D6: two Spell files named `Same` show `(<file>)`; selecting the second by its file
    // name selects *its* row — `Same (a.toml)` never satisfies `b.toml` — and casting it leaves its witness only.
    let Some(harness) = start(92)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (a, b) = (seen.path().join("a"), seen.path().join("b"));
    spell_file(
        &harness,
        "a.toml",
        &keyed("Same", None, None, "", &touch(&a)),
    )?;
    spell_file(
        &harness,
        "b.toml",
        &keyed("Same", None, None, "", &touch(&b)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    open_list(&harness, sidebar)?;
    let row = select_spell(&harness, sidebar, "b.toml")?;
    ensure!(
        row.contains("Same (b.toml)") && !row.contains("a.toml"),
        "the selected row is b.toml's: {row:?}"
    );
    harness.send(sidebar, "\r")?;
    wait_exists(&harness, &b, "b.toml's witness")?;
    ensure!(!a.exists(), "a.toml was not cast");

    close_spellbook(&harness, sidebar)?;
    wait_footer(
        &harness,
        sidebar,
        "Same's outcome",
        &format!("{} 'Same' finished", spell_noun()),
    )?;
    open_list(&harness, sidebar)?;
    let row = select_spell(&harness, sidebar, "a.toml")?;
    ensure!(
        row.contains("Same (a.toml)"),
        "the control selects a.toml's row: {row:?}"
    );
    harness.send(sidebar, "\r")?;
    wait_exists(&harness, &a, "a.toml's witness")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j70_a_spellbook_opened_before_the_catalog_lists_the_row_and_selects_it_by_identity() -> Result<()>
{
    // Review finding D6: a Spell file written after the cockpit started is not in the visible catalog when
    // `S` opens (Summon alone, SB7); the row is listed when the opening's refresh lands, it is then selected, and a
    // file that sorts above it, listed by the next refresh, leaves the selection on its row (identity, not index).
    let Some(harness) = start(92)? else {
        return Ok(());
    };
    let seen = witness()?;
    let late = seen.path().join("late");
    spell_file(
        &harness,
        "alpha.toml",
        &keyed(
            "Alpha",
            Some(2),
            None,
            "",
            &touch(&seen.path().join("alpha")),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    spell_file(
        &harness,
        "late.toml",
        &keyed("Late", Some(5), Some("⎈"), "", &touch(&late)),
    )?;

    open_list(&harness, sidebar)?;
    let row = select_spell(&harness, sidebar, "late.toml")?;
    ensure!(row.contains("Late"), "the selected row is Late's: {row:?}");
    spell_file(
        &harness,
        "first.toml",
        &keyed(
            "First",
            Some(1),
            None,
            "",
            &touch(&seen.path().join("first")),
        ),
    )?;
    harness.wait_for_text(sidebar, "First listed by the next refresh", |screen| {
        screen.contains("First")
    })?;
    let selected = harness.sidebar(sidebar)?;
    ensure!(
        selected
            .selected_line()
            .is_some_and(|(_, line)| line.contains("Late")),
        "the selection followed Late's row, not its index:\n{}",
        selected.text()
    );
    harness.send(sidebar, "\r")?;
    wait_exists(&harness, &late, "Late's witness")?;
    Ok(())
}
