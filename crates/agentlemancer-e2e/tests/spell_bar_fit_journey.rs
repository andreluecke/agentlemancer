//! **J72 — the Spell bar fits the footer at every width** (Arc 22 slice 4, S4-A1;
//! ADR-0058's 2026-11-13 amendment).
//!
//! The built cockpit as the sidebar of a 200-column private mux, immersive, resized wide to narrow through 187, 186,
//! 125, 124, 105, 104, 92, 80, 79 and 40 columns (so 125 → 124 and 80 → 79 are each a redraw of the wider frame):
//! from 125 the hotbar's two rows end the footer, ` k glyph` above and the name cut to the slot below; from 80 the
//! compact bar ends the keycap row; below 80 no slot is drawn anywhere; the keycaps keep the left; one cell of right
//! margin. Nine keyed Spells overflow into `+N` at 125 and 187, and a click on `+N` opens the Spellbook. A key claimed
//! twice and a broken file each keep their digit's slot, drawn disabled with the reason. Plain draws no bar at 92 or
//! 187. The mux's own cell model is read (`get-text`); the GUI's cells are the desk's (C5, G3).
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_bar.rs"]
mod spell_bar;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, ensure};
use spell_bar::{IMMERSIVE, KEYS, PLAIN, click, column, drawn_at, fit, screen, slot_x};
use spell_cast::{spell_file, wait_accepted_world};
use spell_keys::keyed;

const WINDOW_COLS: u16 = 200;

/// (file, name, key, glyph as TOML, the slot's two cells as drawn).
type Row = (
    &'static str,
    &'static str,
    u8,
    Option<&'static str>,
    &'static str,
);

const FIVE: [Row; 5] = [
    ("build.toml", "Build", 1, Some("🔥"), "🔥"),
    ("freeze.toml", "Freeze", 2, Some("❄\\uFE0F"), "❄ "),
    ("cluster.toml", "Cluster", 3, Some("⎈"), "⎈ "),
    ("plain.toml", "Plain", 4, None, "✧ "),
    (
        "branch.toml",
        "Rebuild the world tonight",
        5,
        Some("🌿"),
        "🌿",
    ),
];

const MORE: [Row; 4] = [
    ("review.toml", "Review", 6, Some("🔍"), "🔍"),
    ("deploy.toml", "Deploy", 7, Some("⚙"), "⚙ "),
    ("notes2.toml", "Notes", 8, Some("◆"), "◆ "),
    ("night.toml", "Night", 9, Some("☾"), "☾ "),
];

/// The cockpit as the sidebar of a [`WINDOW_COLS`]-column mux, `config` written, `rows` laid as Spell files (plus one
/// unkeyed `notes.toml`, which the bar never draws).
fn cockpit(config: &str, rows: &[Row], extra: &[(&str, &str)]) -> Result<Option<(Harness, u64)>> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(WINDOW_COLS))? else {
        return Ok(None);
    };
    harness.write_config(config)?;
    for (file, name, key, glyph, _) in rows {
        spell_file(&harness, file, &keyed(name, Some(*key), *glyph, "", "true"))?;
    }
    spell_file(
        &harness,
        "notes.toml",
        &keyed("Notes", None, None, "", "true"),
    )?;
    for (file, body) in extra {
        spell_file(&harness, file, body)?;
    }
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let pane = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    wait_accepted_world(&harness, pane)?;
    Ok(Some((harness, pane)))
}

/// Resizes `pane` to `cols` and waits until its keycap row is drawn at that width with `expect` true of the screen.
fn at_width(
    harness: &Harness,
    pane: u64,
    cols: u16,
    what: &str,
    expect: &dyn Fn(&[String], Option<usize>) -> bool,
) -> Result<(Vec<String>, usize)> {
    harness.resize_to(pane, u64::from(cols))?;
    harness.wait_for(&format!("{what} at {cols} columns"), |h| {
        let (lines, keys) = screen(h, pane)?;
        Ok(keys
            .filter(|_| expect(&lines, keys))
            .map(|keys| (lines.clone(), keys)))
    })
}

/// The hotbar's bottom-row text for `name` in a slot of `cells` (the name cut to `cells − 1` with `…`).
fn name_cells(name: &str, cells: u16) -> String {
    let room = usize::from(cells - 1);
    if name.chars().count() <= room {
        format!(" {name}")
    } else {
        format!(" {}…", name.chars().take(room - 1).collect::<String>())
    }
}

/// Whether the screen draws `rows` as the bar at `cols` (the compact bar on the keycap row, the hotbar on the last
/// two rows).
fn bar_drawn(lines: &[String], keys: Option<usize>, cols: u16, rows: &[Row]) -> bool {
    let Some(keys) = keys else {
        return false;
    };
    let Some((cells, height, shown, _)) = fit(cols, rows.len()) else {
        return false;
    };
    rows.iter()
        .take(shown)
        .enumerate()
        .all(|(index, (_, name, key, _, slot))| {
            let x = slot_x(cols, rows.len(), index);
            if height == 1 {
                drawn_at(&lines[keys], x, &format!("{key}{slot}"))
            } else {
                keys >= 1
                    && drawn_at(&lines[keys - 1], x, &format!(" {key} {slot}"))
                    && drawn_at(&lines[keys], x, &name_cells(name, cells))
            }
        })
}

/// Whether any slot of `rows` is drawn anywhere on the screen, in either form.
fn any_slot(lines: &[String], rows: &[Row]) -> bool {
    lines.iter().any(|line| {
        rows.iter().any(|(_, _, key, _, slot)| {
            line.contains(&format!("{key}{slot}")) || line.contains(&format!(" {key} {slot}"))
        })
    })
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j72_the_bar_at_every_width_in_immersive_and_none_in_plain() -> Result<()> {
    let Some((harness, pane)) = cockpit(IMMERSIVE, &FIVE, &[])? else {
        return Ok(());
    };
    for cols in [187_u16, 186, 125, 124, 105, 104, 92, 80, 79, 40] {
        let (lines, keys) = if cols >= 80 {
            at_width(&harness, pane, cols, "the bar", &|lines, keys| {
                bar_drawn(lines, keys, cols, &FIVE)
            })?
        } else {
            at_width(&harness, pane, cols, "no bar", &|lines, _| {
                !any_slot(lines, &FIVE)
            })?
        };
        let shown = lines.join("\n");
        ensure!(
            lines[keys].starts_with(KEYS),
            "{cols}: the keycaps keep the left:\n{shown}"
        );
        ensure!(
            !any_slot(&lines[..keys.saturating_sub(1)], &FIVE),
            "{cols}: no slot above the footer's bar rows:\n{shown}"
        );
        if cols >= 80 {
            ensure!(
                display_width(&lines[keys]) < usize::from(cols),
                "{cols}: the frame's last column is the bar's margin:\n{shown}"
            );
            ensure!(
                !lines
                    .iter()
                    .any(|line| line.contains("Notes") && line.contains("✧ Notes")),
                "{cols}: the unkeyed Spell is never on the bar:\n{shown}"
            );
        }
    }
    drop(harness);

    // Plain: no bar at any width.
    let Some((harness, pane)) = cockpit(PLAIN, &FIVE, &[])? else {
        return Ok(());
    };
    for cols in [187_u16, 92] {
        let (lines, _) = at_width(&harness, pane, cols, "plain's footer", &|lines, _| {
            !any_slot(lines, &FIVE)
        })?;
        ensure!(
            !any_slot(&lines, &FIVE),
            "plain at {cols}: no bar:\n{}",
            lines.join("\n")
        );
    }
    Ok(())
}

fn display_width(line: &str) -> usize {
    usize::from(agentlemancer_ui::render::display_cells(line))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j72_overflow_counts_what_does_not_fit_and_a_click_on_it_opens_the_spellbook() -> Result<()> {
    let nine: Vec<Row> = FIVE.iter().chain(MORE.iter()).copied().collect();
    let Some((harness, pane)) = cockpit(IMMERSIVE, &nine, &[])? else {
        return Ok(());
    };
    for (cols, shown, plus) in [(187_u16, 8_usize, "+1"), (125, 6, "+3")] {
        let (lines, keys) = at_width(&harness, pane, cols, "the overflow", &|lines, keys| {
            keys.is_some_and(|keys| keys >= 1 && drawn_at(&lines[keys - 1], cols - 3, plus))
        })?;
        let shown_text = lines.join("\n");
        for (index, (_, _, key, _, slot)) in nine.iter().enumerate().take(shown) {
            ensure!(
                drawn_at(
                    &lines[keys - 1],
                    slot_x(cols, 9, index),
                    &format!(" {key} {slot}")
                ),
                "{cols}: slot {key}:\n{shown_text}"
            );
        }
        let hidden = nine[shown].2;
        ensure!(
            !lines[keys - 1].contains(&format!(" {hidden} ")),
            "{cols}: slot {hidden} is counted, not drawn:\n{shown_text}"
        );
    }
    // The compact bar holds all nine.
    let (lines, keys) = at_width(&harness, pane, 124, "nine compact slots", &|lines, keys| {
        bar_drawn(lines, keys, 124, &nine)
    })?;
    ensure!(
        !lines[keys].contains('+'),
        "124: no overflow:\n{}",
        lines.join("\n")
    );
    // A click on `+N` is `S`.
    let (_, keys) = at_width(&harness, pane, 125, "the overflow again", &|lines, keys| {
        keys.is_some_and(|keys| keys >= 1 && drawn_at(&lines[keys - 1], 122, "+3"))
    })?;
    click(&harness, pane, 122, keys - 1, false)?;
    harness
        .wait_for_text(pane, "the Spellbook", |text| text.contains("Spellbook"))
        .context("a click on +3 opens the Spellbook")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j72_a_claimed_key_and_a_broken_file_keep_their_slot_disabled_with_the_reason() -> Result<()> {
    let rows: [Row; 2] = [FIVE[0], FIVE[4]];
    let broken = "version = 1\nname = \"Broken\"\nkey = 4\n\n[[steps]]\nkind = \"nonesuch\"\n";
    let claim = keyed("Same", Some(3), None, "", "true");
    let Some((harness, pane)) = cockpit(
        IMMERSIVE,
        &rows,
        &[
            ("a.toml", &claim),
            ("b.toml", &claim),
            ("broken.toml", broken),
        ],
    )?
    else {
        return Ok(());
    };
    // Slots in digit order: 1, 3 (claimed), 4 (broken), 5.
    let (lines, keys) = at_width(&harness, pane, 92, "the disabled slots", &|lines, keys| {
        keys.is_some_and(|keys| drawn_at(&lines[keys], slot_x(92, 4, 1), "3! "))
    })?;
    let shown = lines.join("\n");
    for (index, text) in ["1🔥", "3! ", "4! ", "5🌿"].iter().enumerate() {
        ensure!(
            drawn_at(&lines[keys], slot_x(92, 4, index), text),
            "92: {text}:\n{shown}"
        );
    }
    let (lines, keys) = at_width(&harness, pane, 187, "the reasons", &|lines, keys| {
        keys.is_some_and(|keys| drawn_at(&lines[keys], slot_x(187, 4, 1), " twice"))
    })?;
    let shown = lines.join("\n");
    ensure!(
        drawn_at(&lines[keys - 1], slot_x(187, 4, 1), " 3 ! "),
        "187: claimed:\n{shown}"
    );
    ensure!(
        drawn_at(&lines[keys - 1], slot_x(187, 4, 2), " 4 ! "),
        "187: broken:\n{shown}"
    );
    ensure!(
        drawn_at(&lines[keys], slot_x(187, 4, 2), " broken"),
        "187: its reason:\n{shown}"
    );
    ensure!(
        column(&lines[keys], "Same").is_none(),
        "187: never rebound to a claimant's name:\n{shown}"
    );
    Ok(())
}

/// The text of `line` from display column `from` for `width` columns.
fn columns(line: &str, from: u16, width: u16) -> String {
    let mut at = 0_u16;
    let mut text = String::new();
    for ch in line.chars() {
        let w = agentlemancer_ui::render::display_cells(&ch.to_string());
        if at >= from && at + w <= from + width {
            text.push(ch);
        }
        at += w;
    }
    text
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j72_a_name_is_cut_by_whole_graphemes_and_a_rename_redraws_clean() -> Result<()> {
    // D6: the hotbar's name is cut by whole graphemes — a base keeps its combining mark, a flag is never halved — at
    // eight cells (125) and ten (187); then a rename from a wide name to a short one leaves no stale cell behind.
    let cases: [(&str, &str, &str); 2] = [
        (
            "Cafe\u{301} au lait noir",
            " Cafe\u{301} a…",
            " Cafe\u{301} au …",
        ),
        ("A🇩🇪🇫🇷🇮🇹 flags", " A🇩🇪🇫🇷…", " A🇩🇪🇫🇷🇮🇹 …"),
    ];
    let first = keyed(cases[0].0, Some(1), Some("🔥"), "", "true");
    let Some((harness, pane)) = cockpit(IMMERSIVE, &[], &[("g.toml", first.as_str())])? else {
        return Ok(());
    };
    let path = harness.spells_dir().join("g.toml");
    for (name, at_125, at_187) in cases {
        std::fs::write(&path, keyed(name, Some(1), Some("🔥"), "", "true"))?;
        for (cols, expected) in [(125_u16, at_125), (187, at_187)] {
            let (_, _) = at_width(
                &harness,
                pane,
                cols,
                &format!("{name:?} cut"),
                &|lines, keys| {
                    keys.is_some_and(|keys| drawn_at(&lines[keys], slot_x(cols, 1, 0), expected))
                },
            )?;
        }
    }
    // The rename: a wide name, then `Ab`; the rest of the slot's bottom row is blank again.
    std::fs::write(
        &path,
        keyed("A🇩🇪🇫🇷🇮🇹 flags", Some(1), Some("🔥"), "", "true"),
    )?;
    at_width(&harness, pane, 187, "the wide name", &|lines, keys| {
        keys.is_some_and(|keys| drawn_at(&lines[keys], slot_x(187, 1, 0), " A🇩🇪🇫🇷🇮🇹 …"))
    })?;
    std::fs::write(&path, keyed("Ab", Some(1), Some("🔥"), "", "true"))?;
    let (lines, keys) = at_width(&harness, pane, 187, "the short name", &|lines, keys| {
        keys.is_some_and(|keys| drawn_at(&lines[keys], slot_x(187, 1, 0), " Ab"))
    })?;
    let x = slot_x(187, 1, 0);
    ensure!(
        columns(&lines[keys], x + 3, 7).trim().is_empty(),
        "the rest of the slot's name row is blank after the rename: {:?}",
        lines[keys]
    );
    Ok(())
}
