//! **J68 — a key claimed twice refuses both; every press reads the folder afresh** (Arc 22 slice 3, S3-A2;
//! ADR-0058).
//!
//! The built cockpit in a private headless mux, no restart between edits: two files claiming one key refuse from
//! the digit and from the Spellbook and appear in `check` and doctor, and the digit casts once one is removed; an
//! edit casts at the next press; a broken file is refused with its file and line; an edit during the answers is
//! refused before any effect with no answer applied to the new file; the open Spellbook follows a new file within
//! the refresh cadence.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    LIST_KEYS, answer_text, flat, open_list, select_spell, spell_file, start, start_sidebar,
    wait_footer, witness,
};
use spell_keys::{
    cannot_cast_file, claimed_compact, claimed_words, keyed, record, spell_noun, touch,
    unbound_words, wait_exists,
};

const COLS: u16 = 92;

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_key_claimed_twice_refuses_both_and_works_again_once_one_is_removed() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (alpha, beta) = (seen.path().join("alpha"), seen.path().join("beta"));
    spell_file(
        &harness,
        "a.toml",
        &keyed("Alpha", Some(3), Some("🔥"), "", &touch(&alpha)),
    )?;
    let b = spell_file(
        &harness,
        "b.toml",
        &keyed("Beta", Some(3), Some("⎈"), "", &touch(&beta)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "3")?;
    wait_footer(
        &harness,
        sidebar,
        "the claim refused from the digit",
        &claimed_words(3, &["a.toml", "b.toml"]),
    )?;
    ensure!(!alpha.exists() && !beta.exists(), "neither is cast");

    open_list(&harness, sidebar)?;
    let screen = harness.wait_for_text(sidebar, "both rows marked", |screen| {
        screen.contains("[key 3 also claimed by b.toml]")
            && screen.contains("[key 3 also claimed by a.toml]")
    })?;
    for line in screen
        .lines()
        .filter(|line| line.contains("also claimed by"))
    {
        ensure!(
            line.starts_with("! 3 "),
            "a claimant is a disabled row with its digit: {line:?}"
        );
    }
    select_spell(&harness, sidebar, "a.toml")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the claim refused from the Spellbook", |screen| {
        flat(screen).contains(&claimed_words(3, &["a.toml", "b.toml"]))
            && screen.contains("esc back")
    })?;
    ensure!(
        !alpha.exists() && !beta.exists(),
        "neither is cast from the Spellbook"
    );

    let check = harness.run_agentlemancer_output(&["spell", "check"])?;
    let out = String::from_utf8_lossy(&check.stdout).into_owned();
    ensure!(check.status.code() == Some(1), "check exits 1: {out}");
    ensure!(
        out.contains("a.toml:3: key 3 is also claimed by b.toml")
            && out.contains("b.toml:3: key 3 is also claimed by a.toml"),
        "F67 in both files: {out}"
    );
    let doctor = String::from_utf8_lossy(&harness.run_agentlemancer_output(&["doctor"])?.stdout)
        .into_owned();
    ensure!(
        doctor.contains(&format!("{}: a.toml (Alpha) — ", spell_noun()))
            && doctor.contains("  a.toml:3: key 3 is also claimed by b.toml"),
        "doctor lists the claim: {doctor}"
    );

    harness.send(sidebar, "\x1b")?;
    spell_cast::close_spellbook(&harness, sidebar)?;
    std::fs::remove_file(&b).context("removing b.toml")?;
    harness.send(sidebar, "3")?;
    wait_exists(&harness, &alpha, "a.toml cast once b.toml is gone")?;
    ensure!(!beta.exists());
    Ok(())
}

/// Desk D-1 (R12): the duplicate-key refusal is a compact flash — it carries both
/// forms like N6's — so at 40 columns, with a Spell's status line already in the footer, the footer shows
/// the compact words and never the full sentence cut mid-way; at 187 columns the full words fit and show.
fn j68_duplicate_key_flash(cols: u16, compact: bool) -> Result<()> {
    let Some(harness) = start(cols)? else {
        return Ok(());
    };
    let seen = witness()?;
    let one = seen.path().join("one");
    spell_file(
        &harness,
        "one.toml",
        &keyed("One", Some(1), None, "", &touch(&one)),
    )?;
    spell_file(
        &harness,
        "a.toml",
        &keyed(
            "Alpha",
            Some(3),
            None,
            "",
            &touch(&seen.path().join("alpha")),
        ),
    )?;
    spell_file(
        &harness,
        "b.toml",
        &keyed("Beta", Some(3), None, "", &touch(&seen.path().join("beta"))),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "1")?;
    wait_exists(&harness, &one, "the first Spell's witness")?;
    wait_footer(
        &harness,
        sidebar,
        "a Spell's status line in the footer",
        per_words("Spell 'One' finished", "script 'One' finished"),
    )?;
    harness.send(sidebar, "3")?;
    let (shown, absent) = if compact {
        (claimed_compact(3), "claimed by")
    } else {
        (claimed_words(3, &["a.toml", "b.toml"]), "claimed twice")
    };
    let screen = wait_footer(&harness, sidebar, "R12 in the footer", &shown)?;
    ensure!(
        !flat(&screen).contains(absent),
        "the other form is not on screen at {cols} columns: {screen}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_duplicate_key_flashes_its_compact_form_at_40_columns() -> Result<()> {
    j68_duplicate_key_flash(40, true)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_duplicate_key_flashes_its_full_words_at_187_columns() -> Result<()> {
    j68_duplicate_key_flash(187, false)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_symlinked_alias_claims_the_key_twice_and_refuses_both() -> Result<()> {
    // D-15 (review finding D1): a claimant is its raw entry, so `b.toml` -> `a.toml` claims key 3 twice with
    // it: refused from the digit and from the Spellbook's row, in `check <a>` and `check <b>`, and listed as not
    // castable by doctor; the claim ends when the alias does.
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let alpha = seen.path().join("alpha");
    let a = spell_file(
        &harness,
        "a.toml",
        &keyed("Alpha", Some(3), Some("🔥"), "", &touch(&alpha)),
    )?;
    let b = harness.spells_dir().join("b.toml");
    std::os::unix::fs::symlink(&a, &b).context("linking b.toml to a.toml")?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "3")?;
    wait_footer(
        &harness,
        sidebar,
        "the alias pair refused from the digit",
        &claimed_words(3, &["a.toml", "b.toml"]),
    )?;
    ensure!(!alpha.exists(), "neither name casts the one file");

    open_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "both rows marked", |screen| {
        screen.contains("[key 3 also claimed by b.toml]")
            && screen.contains("[key 3 also claimed by a.toml]")
    })?;
    select_spell(&harness, sidebar, "b.toml")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the claim refused from the alias's row",
        |screen| {
            flat(screen).contains(&claimed_words(3, &["a.toml", "b.toml"]))
                && screen.contains("esc back")
        },
    )?;
    ensure!(!alpha.exists(), "the alias's row cast nothing");

    for path in [&a, &b] {
        let shown = path.to_string_lossy().into_owned();
        let check = harness.run_agentlemancer_output(&["spell", "check", &shown])?;
        let out = String::from_utf8_lossy(&check.stdout).into_owned();
        let other = if path == &a { "b.toml" } else { "a.toml" };
        ensure!(
            check.status.code() == Some(1)
                && out.contains(&format!("key 3 is also claimed by {other}")),
            "check {shown}: {out}"
        );
    }
    let doctor = String::from_utf8_lossy(&harness.run_agentlemancer_output(&["doctor"])?.stdout)
        .into_owned();
    for file in ["a.toml", "b.toml"] {
        ensure!(
            doctor.contains(&format!("{}: {file} (Alpha) — ", spell_noun())),
            "doctor lists {file}: {doctor}"
        );
    }

    harness.send(sidebar, "\x1b")?;
    spell_cast::close_spellbook(&harness, sidebar)?;
    std::fs::remove_file(&b).context("removing the alias")?;
    harness.send(sidebar, "3")?;
    wait_exists(&harness, &alpha, "a.toml cast once its alias is gone")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_an_edit_casts_at_the_next_digit_without_a_restart() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (first, second, moved) = (
        seen.path().join("first"),
        seen.path().join("second"),
        seen.path().join("moved"),
    );
    let path = spell_file(
        &harness,
        "x.toml",
        &keyed("First", Some(1), None, "", &touch(&first)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "1")?;
    wait_exists(&harness, &first, "the first definition cast")?;
    wait_footer(
        &harness,
        sidebar,
        "First finished",
        &format!("{} 'First' finished", spell_noun()),
    )?;

    spell_file(
        &harness,
        "x.toml",
        &keyed("Second", Some(1), Some("🔥"), "", &touch(&second)),
    )?;
    harness.send(sidebar, "1")?;
    wait_exists(&harness, &second, "the edit cast at once")?;
    wait_footer(
        &harness,
        sidebar,
        "Second finished",
        &format!("{} 'Second' finished", spell_noun()),
    )?;

    spell_file(
        &harness,
        "x.toml",
        &keyed("Moved", Some(2), None, "", &touch(&moved)),
    )?;
    harness.send(sidebar, "1")?;
    wait_footer(
        &harness,
        sidebar,
        "key 1 no longer claimed",
        &unbound_words(1),
    )?;
    harness.send(sidebar, "2")?;
    wait_exists(&harness, &moved, "the new key casts it")?;
    ensure!(path.exists());
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_broken_file_refuses_with_its_file_and_line() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let fired = seen.path().join("fired");
    let path = spell_file(
        &harness,
        "x.toml",
        &keyed("Fire", Some(1), None, "", &touch(&fired)),
    )?;
    let sidebar = start_sidebar(&harness)?;
    // The catalog the operator sees binds 1 to x.toml (the startup scan, made visible).
    open_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the row with key 1", |screen| {
        screen
            .lines()
            .any(|line| line.starts_with("  1 ") && line.contains("Fire"))
    })?;
    spell_cast::close_spellbook(&harness, sidebar)?;

    std::fs::write(
        &path,
        format!("version = 1\nname = \"Fire\"\nkey = 1\n\n[[steps\nkind = \"run\"\ncommand = '''{}'''\n", touch(&fired)),
    )
    .context("breaking x.toml at line 5")?;
    harness.send(sidebar, "1")?;
    let screen = wait_footer(
        &harness,
        sidebar,
        "the broken file refused",
        &cannot_cast_file("x.toml"),
    )?;
    ensure!(
        flat(&screen).contains("x.toml:5"),
        "the refusal names the file and its line 5: {screen}"
    );
    ensure!(!fired.exists());

    std::fs::remove_file(&path).context("deleting x.toml")?;
    harness.send(sidebar, "1")?;
    wait_footer(
        &harness,
        sidebar,
        "a deleted claimant frees its digit",
        &unbound_words(1),
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_file_a_refresh_saw_broken_is_refused_with_its_file_and_line() -> Result<()> {
    // G21 and review finding D2: the attribution is `BindingMemory`'s, not the visible catalog's. A refresh that
    // saw the file broken before any press, and a second press after the first, still name the file and its line;
    // a deleted file frees the digit.
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let fired = seen.path().join("fired");
    let path = spell_file(
        &harness,
        "x.toml",
        &keyed("Fire", Some(1), None, "", &touch(&fired)),
    )?;
    let sidebar = start_sidebar(&harness)?;
    open_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the row with key 1", |screen| {
        screen
            .lines()
            .any(|line| line.starts_with("  1 ") && line.contains("Fire"))
    })?;

    let broken_at = |padding: usize| {
        format!(
            "version = 1\nname = \"Fire\"\nkey = 1\n{}\n[[steps\nkind = \"run\"\ncommand = '''{}'''\n",
            "# padding\n".repeat(padding),
            touch(&fired)
        )
    };
    // The corruption is seen by the open Spellbook's refresh — no press has happened.
    std::fs::write(&path, broken_at(0)).context("breaking x.toml")?;
    harness.wait_for_text(sidebar, "a refresh seeing x.toml broken", |screen| {
        screen
            .lines()
            .any(|line| line.starts_with("! ") && line.contains("x.toml"))
    })?;
    spell_cast::close_spellbook(&harness, sidebar)?;

    harness.send(sidebar, "1")?;
    let first = wait_footer(
        &harness,
        sidebar,
        "the first press refused",
        &cannot_cast_file("x.toml"),
    )?;
    ensure!(
        flat(&first).contains("x.toml:5"),
        "the refusal names the file and its line 5: {first}"
    );
    // A second press, the error now at line 7: the attribution survived the first press.
    std::fs::write(&path, broken_at(2)).context("moving the error to line 7")?;
    harness.send(sidebar, "1")?;
    let second = wait_footer(
        &harness,
        sidebar,
        "the second press refused with the new line",
        "x.toml:7",
    )?;
    ensure!(
        flat(&second).contains(&cannot_cast_file("x.toml")),
        "the second refusal is the broken file's, not an unbound digit's: {second}"
    );
    ensure!(!fired.exists());

    std::fs::remove_file(&path).context("deleting x.toml")?;
    harness.send(sidebar, "1")?;
    wait_footer(
        &harness,
        sidebar,
        "a deleted claimant frees its digit",
        &unbound_words(1),
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_an_unreadable_folder_is_not_a_deleted_one_and_its_binding_is_remembered() -> Result<()> {
    // Review finding D11 (R13, H4): a listing that FAILS is an observation, not
    // an absence. A regular file stands where the spells folder was: the digit says the Spellbook is unreadable —
    // never "no Spell has key 1" — the open Spellbook draws the refusal, `?` its note, and the binding a broken
    // file had (remembered from the catalog the operator saw) survives: once the folder reads again the next digit
    // names the broken file and its line. A deletion that WAS observed frees the digit (N6), as before.
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let fired = seen.path().join("fired");
    let path = spell_file(
        &harness,
        "x.toml",
        &keyed("Fire", Some(1), None, "", &touch(&fired)),
    )?;
    let sidebar = start_sidebar(&harness)?;
    open_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "the row with key 1", |screen| {
        screen
            .lines()
            .any(|line| line.starts_with("  1 ") && line.contains("Fire"))
    })?;
    // The refresh sees the file broken: the memory keeps `1 -> x.toml` (the file is still in the folder).
    std::fs::write(
        &path,
        format!(
            "version = 1\nname = \"Fire\"\nkey = 1\n\n[[steps\nkind = \"run\"\ncommand = '''{}'''\n",
            touch(&fired)
        ),
    )
    .context("breaking x.toml at line 5")?;
    harness.wait_for_text(sidebar, "a refresh seeing x.toml broken", |screen| {
        screen
            .lines()
            .any(|line| line.starts_with("! ") && line.contains("x.toml"))
    })?;
    spell_cast::close_spellbook(&harness, sidebar)?;

    // The folder becomes unreadable: a regular file stands in its place (read_dir fails with ENOTDIR, which is not
    // not-found, and does so for a process that ignores permission bits).
    let folder = harness.spells_dir();
    let away = folder.with_file_name("spells.away");
    std::fs::rename(&folder, &away).context("moving the spells folder aside")?;
    std::fs::write(&folder, "not a folder").context("a file where the folder was")?;
    let words = agentlemancer_e2e::run_words();
    let overlay = agentlemancer_core::lexicon::Term::Spellbook.display(words);

    open_list(&harness, sidebar)?;
    harness.wait_for_text(
        sidebar,
        "the open Spellbook drawing the refusal",
        |screen| flat(screen).contains(&format!("{overlay} could not be read at")),
    )?;
    spell_cast::close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "?")?;
    let help = spell_keys::help_to_end(&harness, sidebar)?;
    ensure!(
        help.contains("S says why")
            && help.contains(per_words("the spells folder", "the scripts folder")),
        "`?` notes the unreadable folder under NUMBER KEYS (H4):\n{help}"
    );
    ensure!(
        !help.lines().any(|line| line.starts_with("1 ")),
        "no bound digit is listed from a listing that failed:\n{help}"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the key map closed", |screen| {
        !screen.contains("NUMBER KEYS")
    })?;

    harness.send(sidebar, "1")?;
    let refused = wait_footer(
        &harness,
        sidebar,
        "the unreadable folder refused (R13)",
        &format!("{overlay} unreadable at"),
    )?;
    ensure!(
        !flat(&refused).contains(&unbound_words(1)),
        "an unreadable folder is never an unbound digit: {refused}"
    );
    ensure!(!fired.exists(), "nothing was cast");

    // The folder reads again: the memory kept through the failed observations names the broken file and its line.
    std::fs::remove_file(&folder).context("removing the stand-in file")?;
    std::fs::rename(&away, &folder).context("restoring the spells folder")?;
    harness.send(sidebar, "1")?;
    let recovered = wait_footer(
        &harness,
        sidebar,
        "the broken file refused again",
        &cannot_cast_file("x.toml"),
    )?;
    ensure!(
        flat(&recovered).contains("x.toml:5"),
        "the remembered binding names the file and its line 5: {recovered}"
    );
    ensure!(!fired.exists());

    // The control: a deletion that IS observed frees the digit.
    std::fs::remove_file(&path).context("deleting x.toml")?;
    harness.send(sidebar, "1")?;
    wait_footer(
        &harness,
        sidebar,
        "an observed deletion frees the digit",
        &unbound_words(1),
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_an_edit_during_the_answers_refuses_before_any_effect() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (old, new) = (seen.path().join("old"), seen.path().join("new"));
    let input = "\n[[inputs]]\nid = \"v\"\nlabel = \"Value\"\n";
    let body = |name: &str, key: u8, mark: &std::path::Path| {
        keyed(
            name,
            Some(key),
            None,
            input,
            &record("\"$AGENTLEMANCER_INPUT_V\"", mark),
        )
    };
    spell_file(&harness, "x.toml", &body("Asked", 1, &old))?;
    let sidebar = start_sidebar(&harness)?;

    let broken = "version = 1\nname = \"Asked\"\nkey = 1\n[[steps\n".to_owned();
    let changed = "its contents are not the ones that were checked";
    let rounds: [(&str, Option<String>, &str); 4] = [
        ("the body", Some(body("Asked", 1, &new)), changed),
        ("the key", Some(body("Asked", 4, &old)), changed),
        ("the TOML syntax", Some(broken), changed),
        ("a deletion", None, "cannot be read now"),
    ];
    let path = harness.spells_dir().join("x.toml");
    for (round, edited, detail) in rounds {
        harness.send(sidebar, "1")?;
        harness.wait_for_text(sidebar, "the field", |screen| {
            screen.contains("Value (1 of 1)")
        })?;
        match &edited {
            Some(content) => {
                spell_file(&harness, "x.toml", content)?;
            }
            None => std::fs::remove_file(&path).context("deleting x.toml")?,
        }
        answer_text(&harness, sidebar, ("Value", 1, 1), "v")?;
        let screen = harness.wait_for_text(sidebar, "R9", |screen| {
            flat(screen).contains(&format!(
                "{} 'Asked' changed while it was being answered — nothing ran",
                spell_noun()
            ))
        })?;
        ensure!(
            screen.contains("esc back"),
            "{round}: the refusal under the list"
        );
        harness.wait_for_text(sidebar, "R9's detail", |screen| {
            flat(screen).contains(detail)
        })?;
        ensure!(
            !old.exists() && !new.exists(),
            "{round}: no answer reached either definition"
        );
        harness.send(sidebar, "\x1b")?;
        spell_cast::close_spellbook(&harness, sidebar)?;
        spell_file(&harness, "x.toml", &body("Asked", 1, &old))?;
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_a_competing_claim_during_the_answers_refuses_before_any_effect() -> Result<()> {
    // D-9 (review finding D3): another file starts claiming the cast's key while its Input is being answered.
    // The answered gate re-scans the folder and refuses with the claim's words before the first Step — from a digit
    // and from the Spellbook's row alike; no answer reaches either file.
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (asked, rival) = (seen.path().join("asked"), seen.path().join("rival"));
    spell_file(
        &harness,
        "x.toml",
        &keyed(
            "Asked",
            Some(1),
            None,
            "\n[[inputs]]\nid = \"v\"\nlabel = \"Value\"\n",
            &record("\"$AGENTLEMANCER_INPUT_V\"", &asked),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    let rival_path = harness.spells_dir().join("rival.toml");

    for (round, from_row) in [("a digit", false), ("a Spellbook row", true)] {
        if from_row {
            open_list(&harness, sidebar)?;
            select_spell(&harness, sidebar, "x.toml")?;
            harness.send(sidebar, "\r")?;
        } else {
            harness.send(sidebar, "1")?;
        }
        harness.wait_for_text(sidebar, "the field", |screen| {
            screen.contains("Value (1 of 1)")
        })?;
        spell_file(
            &harness,
            "rival.toml",
            &keyed("Rival", Some(1), None, "", &touch(&rival)),
        )?;
        answer_text(&harness, sidebar, ("Value", 1, 1), "v")?;
        let screen = harness.wait_for_text(sidebar, "R12 at the answered gate", |screen| {
            flat(screen).contains(&claimed_words(1, &["rival.toml", "x.toml"]))
        })?;
        ensure!(
            screen.contains("esc back"),
            "{round}: the refusal under the list"
        );
        ensure!(
            !asked.exists() && !rival.exists(),
            "{round}: nothing ran for either file"
        );
        harness.send(sidebar, "\x1b")?;
        spell_cast::close_spellbook(&harness, sidebar)?;
        std::fs::remove_file(&rival_path).context("removing rival.toml")?;
    }

    // Control: with the rival gone, the digit's cast completes with its answer.
    harness.send(sidebar, "1")?;
    answer_text(&harness, sidebar, ("Value", 1, 1), "w")?;
    wait_exists(&harness, &asked, "the claim gone, the answer is applied")?;
    ensure!(std::fs::read_to_string(&asked).context("the answer")? == "w");
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j68_the_open_spellbook_follows_an_edit() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    spell_file(
        &harness,
        "a.toml",
        &keyed("Alpha", Some(1), None, "", &touch(&seen.path().join("a"))),
    )?;
    let sidebar = start_sidebar(&harness)?;
    open_list(&harness, sidebar)?;
    harness.wait_for_text(sidebar, "Alpha listed", |screen| screen.contains("Alpha"))?;

    spell_file(
        &harness,
        "late.toml",
        &keyed(
            "Late",
            Some(5),
            Some("⎈"),
            "",
            &touch(&seen.path().join("late")),
        ),
    )?;
    let screen =
        harness.wait_for_text(sidebar, "the new file listed without a restart", |screen| {
            screen.contains("5 ⎈  Late")
        })?;
    ensure!(screen.contains(LIST_KEYS), "still the list: {screen}");
    let alpha = screen
        .lines()
        .position(|line| line.contains("Alpha"))
        .context("Alpha's row")?;
    let late = screen
        .lines()
        .position(|line| line.contains("Late"))
        .context("Late's row")?;
    ensure!(alpha < late, "digit order: 1 before 5:\n{screen}");
    Ok(())
}
