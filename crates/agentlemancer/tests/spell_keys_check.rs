//! Arc 22 slice 3 through the built binary (ADR-0058, ADR-0057's slice 3 amendment): `gentle spell
//! check` judges `key` (F66), a key claimed
//! by two Spell files (F67, in each file at its own `key` line) and `glyph` (F68, never fatal) with approved
//! words; doctor names each Spell file's key and its normalized glyph or the ✧ fallback with its reason; the
//! reference documents both and its worked examples carry keys 1 and 2. S3-A2's check/doctor half and S3-A4's
//! validation half.
//!
//! Hermetic (`support/spell_desk.rs`): every root a temp dir, `PATH` holding only recording stand-ins; no Spell's
//! command ever runs (no marker; `check` alone also asks `WezTerm` and `gh` nothing). No test sleeps.

#![cfg(unix)]

#[path = "support/spell_desk.rs"]
mod spell_desk;

use std::fs;
use std::path::Path;

use spell_desk::{Desk, example, must, stderr, stdout};

/// F68's remedy, the same in both presentations.
const GLYPH_REMEDY: &str =
    "use one character of one or two cells, such as 🔥, ❄ or ⎈; until then ✧ is drawn";

/// A one-step Spell file: `name`, then `extra` envelope lines (from line 3), then a `run` Step whose command would
/// leave the desk's marker.
fn spell(desk: &Desk, name: &str, extra: &str) -> String {
    format!(
        "version = 1\nname = \"{name}\"\n{extra}\n[[steps]]\nkind = \"run\"\ncommand = \"{}\"\n",
        desk.mark()
    )
}

/// `gentle spell check <path>`.
fn check_path(desk: &Desk, path: &Path) -> (Option<i32>, String) {
    let output = desk.run(&["spell", "check", &path.to_string_lossy()]);
    (output.status.code(), stdout(&output))
}

/// `gentle spell check` over the spells folder.
fn check_folder(desk: &Desk) -> (Option<i32>, String) {
    let output = desk.run(&["spell", "check"]);
    (output.status.code(), stdout(&output))
}

/// Doctor's `== Spellbook ==` (or plain `== Scripts ==`) lines.
fn spellbook_section(desk: &Desk) -> Vec<String> {
    let output = desk.run(&["doctor"]);
    stdout(&output)
        .lines()
        .skip_while(|line| line.trim() != "== Spellbook ==" && line.trim() != "== Scripts ==")
        .skip(1)
        .take_while(|line| !line.starts_with("=="))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn row_index(lines: &[String], prefix: &str) -> usize {
    lines
        .iter()
        .position(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("a row {prefix:?}: {lines:#?}"))
}

#[test]
fn s3_a4_one_drawable_character_of_one_or_two_cells_checks_silently() {
    // Q41: one grapheme of one or two cells after U+FE0E/U+FE0F removal, combining graphemes included; no whitelist.
    let desk = Desk::new();
    for (case, glyph) in [
        ("fire", "🔥"),
        ("snowflake-vs16", "❄\\uFE0F"),
        ("snowflake-text", "❄"),
        ("helm", "⎈"),
        ("star", "✧"),
        ("combining", "e\\u0301"),
        ("wide-han", "漢"),
        ("text-selector", "⎈\\uFE0E"),
    ] {
        let (path, body) = (
            desk.root().join("drafts").join(format!("{case}.toml")),
            spell(&desk, "Ok", &format!("glyph = \"{glyph}\"\n")),
        );
        desk.file(&desk.root().join("drafts"), &format!("{case}.toml"), &body);
        let (code, out) = check_path(&desk, &path);
        assert_eq!(
            (code, out.as_str()),
            (Some(0), ""),
            "{case}: an accepted glyph is no finding"
        );
    }
    desk.assert_nothing_ran("check");
}

#[test]
fn s3_a4_every_refused_glyph_is_f68_at_its_line_with_its_reason_and_remedy() {
    // G17, Q41: each refusal named; grapheme count and width alone would accept the ZWJ family,
    // the flag, the skin tone and the tab (as measured), so each is refused by its own reason.
    let desk = Desk::new();
    let cases: [(&str, &str, &str); 10] = [
        ("empty", "", "glyph is empty"),
        (
            "selector-only",
            "\\uFE0F",
            "draws nothing (it has no width)",
        ),
        ("space", " ", "is or holds whitespace"),
        (
            "zero-width-space",
            "\\u200B",
            "draws nothing (it has no width)",
        ),
        ("tab", "\\t", "holds a control character"),
        (
            "zwj-family",
            "👨\\u200D👩\\u200D👧",
            "joins several emoji (a ZWJ sequence)",
        ),
        ("flag", "🇩🇪", "is a flag"),
        ("skin-tone", "👍🏽", "carries a skin-tone modifier"),
        ("two", "ab", "is 2 characters, not one"),
        ("words", "a b", "is or holds whitespace"),
    ];
    for (case, glyph, reason) in cases {
        let file = format!("{case}.toml");
        let body = spell(&desk, "Odd", &format!("glyph = \"{glyph}\"\n"));
        let path = desk.file(&desk.root().join("drafts"), &file, &body);
        let shown = path.to_string_lossy().into_owned();
        let (code, out) = check_path(&desk, &path);
        assert_eq!(code, Some(1), "{case}: a refused glyph is a finding: {out}");
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 1, "{case}: one finding: {out}");
        let line = lines[0];
        assert!(
            line.starts_with(&format!("{shown}:3: ")),
            "{case}: at the glyph's own line 3: {line}"
        );
        assert!(
            line.contains(reason),
            "{case}: the reason {reason:?}: {line}"
        );
        assert!(
            line.ends_with(&format!(" — {GLYPH_REMEDY}")),
            "{case}: the remedy: {line}"
        );
        if case != "empty" {
            assert!(
                line.contains(&format!("{shown}:3: glyph \"")),
                "{case}: the refused glyph is quoted: {line}"
            );
        }
    }
    desk.assert_nothing_ran("check");
}

#[test]
fn s3_a4_doctor_names_the_key_and_the_normalized_glyph_or_the_fallback_and_its_reason() {
    // G22, Q32: key and glyph in each Spell file's row; ❄️ normalized to ❄; ✧ for none (no finding) and for
    // a refused glyph (castable, its F68 below the row); executable rows unchanged.
    let desk = Desk::new();
    let spells = desk.spells();
    desk.file(
        &spells,
        "fire.toml",
        &spell(&desk, "Build", "key = 1\nglyph = \"🔥\"\n"),
    );
    desk.file(
        &spells,
        "freeze.toml",
        &spell(&desk, "Freeze", "key = 2\nglyph = \"❄\\uFE0F\"\n"),
    );
    desk.file(&spells, "plain.toml", &spell(&desk, "Plain", ""));
    desk.file(
        &spells,
        "odd.toml",
        &spell(&desk, "Odd", "glyph = \"👍🏽\"\n"),
    );
    let lines = spellbook_section(&desk);
    assert_eq!(
        lines[row_index(&lines, "Spell: fire.toml ")],
        "Spell: fire.toml (Build) — castable, key 1, glyph 🔥, 1 step"
    );
    let freeze = &lines[row_index(&lines, "Spell: freeze.toml ")];
    assert_eq!(
        freeze, "Spell: freeze.toml (Freeze) — castable, key 2, glyph ❄, 1 step",
        "the glyph as drawn: U+FE0F removed"
    );
    assert!(!freeze.contains('\u{FE0F}'));
    assert_eq!(
        lines[row_index(&lines, "Spell: plain.toml ")],
        "Spell: plain.toml (Plain) — castable, no key, glyph ✧ (none set), 1 step"
    );
    let odd = row_index(&lines, "Spell: odd.toml ");
    assert_eq!(
        lines[odd],
        "Spell: odd.toml (Odd) — castable, no key, glyph ✧ (its own is refused), 1 step — 1 problem"
    );
    assert!(
        lines[odd + 1].starts_with("  odd.toml:3: glyph \"")
            && lines[odd + 1].contains("carries a skin-tone modifier")
            && lines[odd + 1].ends_with(GLYPH_REMEDY),
        "the reason under the row: {lines:#?}"
    );
    assert!(!desk.marker().exists(), "doctor executed a Spell's command");
}

#[test]
fn s3_a4_doctor_speaks_the_plain_presentation() {
    let desk = Desk::new();
    desk.config_toml("[theme]\nmode = \"plain\"\n");
    desk.file(
        &desk.spells(),
        "fire.toml",
        &spell(&desk, "Build", "key = 1\nglyph = \"🔥\"\n"),
    );
    desk.file(&desk.spells(), "plain.toml", &spell(&desk, "Plain", ""));
    let lines = spellbook_section(&desk);
    assert!(
        lines.contains(
            &"script: fire.toml (Build) — ready to send, key 1, glyph 🔥, 1 step".to_owned()
        ),
        "{lines:#?}"
    );
    assert!(
        lines.contains(
            &"script: plain.toml (Plain) — ready to send, no key, glyph ✧ (none set), 1 step"
                .to_owned()
        ),
        "{lines:#?}"
    );
}

#[test]
fn s3_a2_a_key_outside_one_to_nine_is_f66_at_its_line_and_not_castable() {
    // F66: fatal; doctor lists the Spell as not castable.
    let desk = Desk::new();
    for (case, value) in [("zero", "0"), ("ten", "10"), ("negative", "-1")] {
        let path = desk.file(
            &desk.root().join("drafts"),
            &format!("{case}.toml"),
            &spell(&desk, "K", &format!("key = {value}\n")),
        );
        let shown = path.to_string_lossy().into_owned();
        let (code, out) = check_path(&desk, &path);
        assert_eq!(code, Some(1), "{case}: {out}");
        assert_eq!(
            out,
            format!(
                "{shown}:3: `key` {value} is not one of 1-9 — use 1 to 9, or leave key out to cast it from S only\n"
            ),
            "{case}"
        );
    }
    desk.file(&desk.spells(), "ten.toml", &spell(&desk, "K", "key = 10\n"));
    let lines = spellbook_section(&desk);
    assert_eq!(
        lines[row_index(&lines, "Spell: ten.toml ")],
        "Spell: ten.toml (K) — not castable: 1 problem; key 10 (not 1-9), glyph ✧ (none set)"
    );
    assert!(!desk.marker().exists(), "a Spell's command ran");
}

#[test]
fn s3_a2_a_key_claimed_twice_is_f67_in_each_file_at_its_own_key_line_and_both_are_refused() {
    // G15, Q30: every claimant gets F67 at its own `key` line naming the others; `check <file>` finds
    // it too; doctor lists both as not castable; a file that does not parse claims nothing; removing one claim
    // leaves the other clean.
    let desk = Desk::new();
    let spells = desk.spells();
    let remedy = "keep key = 3 in one Spell file; while two claim it, neither is cast";
    let a = desk.file(&spells, "a.toml", &spell(&desk, "Alpha", "key = 3\n"));
    let b = desk.file(
        &spells,
        "b.toml",
        &spell(&desk, "Beta", "# second\nkey = 3\n"),
    );
    // Not TOML: its `key = 3` claims nothing (its own F4 says why).
    desk.file(
        &spells,
        "broken.toml",
        "version = 1\nname = \"Broken\"\nkey = 3\n[[steps\n",
    );

    let (code, out) = check_folder(&desk);
    assert_eq!(code, Some(1), "{out}");
    let a_line = format!("a.toml:3: key 3 is also claimed by b.toml — {remedy}");
    let b_line = format!("b.toml:4: key 3 is also claimed by a.toml — {remedy}");
    assert!(
        out.lines().any(|line| line.ends_with(&a_line)),
        "F67 in a.toml at its key line: {out}"
    );
    assert!(
        out.lines().any(|line| line.ends_with(&b_line)),
        "F67 in b.toml at its key line: {out}"
    );
    assert!(
        !out.contains("claimed by broken.toml") && !out.contains("broken.toml:3: key"),
        "an unparsed file claims nothing: {out}"
    );

    let (code, out) = check_path(&desk, &a);
    assert_eq!(code, Some(1), "{out}");
    assert_eq!(
        out,
        format!(
            "{}:3: key 3 is also claimed by b.toml — {remedy}\n",
            a.to_string_lossy()
        ),
        "`check <file>` compares the file with the spells folder"
    );
    let draft = desk.file(
        &desk.root().join("drafts"),
        "c.toml",
        &spell(&desk, "Gamma", "key = 3\n"),
    );
    let (code, out) = check_path(&desk, &draft);
    assert_eq!(code, Some(1), "{out}");
    assert_eq!(
        out,
        format!(
            "{}:3: key 3 is also claimed by a.toml, b.toml — {remedy}\n",
            draft.to_string_lossy()
        ),
        "a draft outside the folder is checked against the folder's claims"
    );

    let lines = spellbook_section(&desk);
    for (file, name, line) in [("a.toml", "Alpha", &a_line), ("b.toml", "Beta", &b_line)] {
        let row = row_index(&lines, &format!("Spell: {file} "));
        assert_eq!(
            lines[row],
            format!(
                "Spell: {file} ({name}) — not castable: 1 problem; key 3 (claimed twice), glyph ✧ (none set)"
            ),
            "the fatal row keeps the key and the glyph"
        );
        assert_eq!(lines[row + 1], format!("  {line}"), "{lines:#?}");
    }

    must(fs::remove_file(&b), "removing b.toml");
    let (code, out) = check_path(&desk, &a);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "one claim left: a.toml is clean again"
    );
    assert!(!desk.marker().exists(), "a Spell's command ran");
}

#[test]
fn s3_a2_a_key_claimed_by_three_files_is_f67_in_every_one_naming_the_other_two() {
    // G15: "two or more" claimants — every claimant is refused, whatever their count, and each names
    // every other claimant; `check <file>` and doctor agree; a fourth file with another key stays clean.
    let desk = Desk::new();
    let spells = desk.spells();
    let remedy = "keep key = 5 in one Spell file; while two claim it, neither is cast";
    let a = desk.file(&spells, "a.toml", &spell(&desk, "Alpha", "key = 5\n"));
    desk.file(&spells, "b.toml", &spell(&desk, "Beta", "key = 5\n"));
    desk.file(&spells, "c.toml", &spell(&desk, "Gamma", "key = 5\n"));
    desk.file(&spells, "d.toml", &spell(&desk, "Delta", "key = 6\n"));

    let (code, out) = check_folder(&desk);
    assert_eq!(code, Some(1), "{out}");
    let a_line = format!("a.toml:3: key 5 is also claimed by b.toml, c.toml — {remedy}");
    let b_line = format!("b.toml:3: key 5 is also claimed by a.toml, c.toml — {remedy}");
    let c_line = format!("c.toml:3: key 5 is also claimed by a.toml, b.toml — {remedy}");
    for line in [&a_line, &b_line, &c_line] {
        assert!(
            out.lines().any(|found| found.ends_with(line.as_str())),
            "F67 for every one of three claimants: {line}\n{out}"
        );
    }
    assert!(!out.contains("d.toml"), "the key-6 file is clean: {out}");

    let (code, out) = check_path(&desk, &a);
    assert_eq!(code, Some(1), "{out}");
    assert_eq!(
        out,
        format!(
            "{}:3: key 5 is also claimed by b.toml, c.toml — {remedy}\n",
            a.to_string_lossy()
        )
    );

    let lines = spellbook_section(&desk);
    for (file, name, line) in [
        ("a.toml", "Alpha", &a_line),
        ("b.toml", "Beta", &b_line),
        ("c.toml", "Gamma", &c_line),
    ] {
        let row = row_index(&lines, &format!("Spell: {file} "));
        assert_eq!(
            lines[row],
            format!(
                "Spell: {file} ({name}) — not castable: 1 problem; key 5 (claimed twice), glyph ✧ (none set)"
            ),
            "{lines:#?}"
        );
        assert_eq!(lines[row + 1], format!("  {line}"), "{lines:#?}");
    }
    assert!(!desk.marker().exists(), "a Spell's command ran");
}

#[test]
fn s3_a2_a_symlinked_alias_claims_the_key_twice_in_every_reader() {
    // D-15 (design review D1): a claimant is its raw entry. `b.toml` -> `a.toml` is a second entry with the
    // same bytes, so the pair claims key 3 twice and both are refused — in the folder check, in `check <a>` and
    // `check <b>` (each excludes only the entry it was asked about, never the alias that resolves to the same
    // file) and in doctor.
    let desk = Desk::new();
    let spells = desk.spells();
    let remedy = "keep key = 3 in one Spell file; while two claim it, neither is cast";
    let a = desk.file(&spells, "a.toml", &spell(&desk, "Alpha", "key = 3\n"));
    let b = spells.join("b.toml");
    must(
        std::os::unix::fs::symlink(&a, &b),
        "linking b.toml to a.toml",
    );
    let a_line = format!("a.toml:3: key 3 is also claimed by b.toml — {remedy}");
    let b_line = format!("b.toml:3: key 3 is also claimed by a.toml — {remedy}");

    let (code, out) = check_folder(&desk);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.lines().any(|line| line.ends_with(&a_line)),
        "F67 in a.toml: {out}"
    );
    assert!(
        out.lines().any(|line| line.ends_with(&b_line)),
        "F67 in b.toml: {out}"
    );

    for (path, line) in [(&a, &a_line), (&b, &b_line)] {
        let (code, out) = check_path(&desk, path);
        assert_eq!(code, Some(1), "{}: {out}", path.display());
        assert_eq!(
            out,
            format!(
                "{}:{}\n",
                path.to_string_lossy(),
                line.split_once(':').map_or("", |(_, rest)| rest)
            ),
            "`check <entry>` names the other entry although both resolve to one file"
        );
    }

    let lines = spellbook_section(&desk);
    for (file, line) in [("a.toml", &a_line), ("b.toml", &b_line)] {
        let row = row_index(&lines, &format!("Spell: {file} "));
        assert_eq!(
            lines[row],
            format!(
                "Spell: {file} (Alpha) — not castable: 1 problem; key 3 (claimed twice), glyph ✧ (none set)"
            ),
            "doctor lists the alias pair as not castable"
        );
        assert_eq!(lines[row + 1], format!("  {line}"), "{lines:#?}");
    }

    must(fs::remove_file(&b), "removing the alias");
    let (code, out) = check_path(&desk, &a);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "the alias gone, a.toml is clean again"
    );
    assert!(!desk.marker().exists(), "a Spell's command ran");
}

#[test]
fn s3_a4_a_fatal_doctor_row_names_every_field_it_could_read() {
    // G22, Q32 (design review D4): a not-castable row carries the key and the glyph as far as the file
    // read — `key unread` and `glyph ✧ (unread)` where it did not parse, `key invalid` for a wrong type, the name
    // omitted when none read.
    let desk = Desk::new();
    let spells = desk.spells();
    desk.file(
        &spells,
        "broken.toml",
        "version = 1\nname = \"Broken\"\nkey = 3\n[[steps\n",
    );
    desk.file(
        &spells,
        "typed.toml",
        &spell(&desk, "Typed", "key = \"x\"\nglyph = \"🔥\"\n"),
    );
    let lines = spellbook_section(&desk);
    let broken = &lines[row_index(&lines, "Spell: broken.toml ")];
    assert!(
        broken.starts_with("Spell: broken.toml — not castable: ")
            && broken.ends_with("; key unread, glyph ✧ (unread)"),
        "{broken:?}"
    );
    let typed = &lines[row_index(&lines, "Spell: typed.toml ")];
    assert!(
        typed.starts_with("Spell: typed.toml (Typed) — not castable: ")
            && typed.ends_with("; key invalid, glyph 🔥"),
        "{typed:?}"
    );
    assert!(!desk.marker().exists(), "a Spell's command ran");
}

#[test]
fn s3_a2_a_claim_made_twice_speaks_the_plain_presentation() {
    let desk = Desk::new();
    desk.config_toml("[theme]\nmode = \"plain\"\n");
    desk.file(
        &desk.spells(),
        "a.toml",
        &spell(&desk, "Alpha", "key = 5\n"),
    );
    desk.file(&desk.spells(), "b.toml", &spell(&desk, "Beta", "key = 5\n"));
    let (code, out) = check_folder(&desk);
    assert_eq!(code, Some(1), "{out}");
    assert!(
        out.lines().any(|line| line.ends_with(
            "a.toml:3: key 5 is also claimed by b.toml — keep key = 5 in one script file; while two claim it, neither is sent"
        )),
        "{out}"
    );
}

#[test]
fn s3_a2_the_plain_fatal_doctor_row_keeps_the_key_and_the_glyph() {
    let desk = Desk::new();
    desk.config_toml("[theme]\nmode = \"plain\"\n");
    desk.file(
        &desk.spells(),
        "a.toml",
        &spell(&desk, "Alpha", "key = 5\n"),
    );
    desk.file(&desk.spells(), "b.toml", &spell(&desk, "Beta", "key = 5\n"));
    let lines = spellbook_section(&desk);
    assert!(
        lines.contains(
            &"script: a.toml (Alpha) — can't be sent: 1 problem; key 5 (claimed twice), glyph ✧ (none set)"
                .to_owned()
        ),
        "{lines:#?}"
    );
}

#[test]
fn s3_a4_the_reference_documents_key_and_glyph_and_its_examples_carry_keys_one_and_two() {
    // G22: the reference's key and glyph lines and palette; examples (a) and (b) carry 1 🌿 and 2 🔍 and,
    // installed side by side, check clean (no claim made twice).
    let desk = Desk::new();
    let output = desk.run(&["spell", "new", "ref"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let reference = must(
        fs::read_to_string(desk.spells().join("ref.toml")),
        "the reference",
    );
    for line in [
        "# key = 1                  optional: 1-9; pressing that digit on the main",
        "#                          screen or in the Spellbook casts it (a key that",
        "#                          two Spells claim casts neither)",
        "# glyph = \"🔥\"             optional: one character of one or two cells,",
        "#                          drawn before the name; without one, or with one",
        "#                          that is refused, ✧ is drawn",
        "# A glyph is one character, drawn in a two-cell slot: one that is one cell",
        "# wide (⎈) is followed by a space, and ❄️ is drawn as ❄. Refused, and drawn",
        "#   glyphs   ◆ ✦ ❖ ⚑ ⚙ ☾ ⎈ ❄",
        "#   emoji    🧪 🔧 🚀 🔍 📝 🌿 🧹 🔮 🔥",
    ] {
        assert!(
            reference.lines().any(|found| found == line),
            "the reference lacks {line:?}:\n{reference}"
        );
    }
    assert!(!reference.contains("not yet used by this version"));
    assert!(!reference.contains("not drawn by this version"));
    let a = example(&reference, "# ── Example (a)");
    let b = example(&reference, "# ── Example (b)");
    assert!(a.contains("\nkey = 1\nglyph = \"🌿\"\n"), "{a}");
    assert!(b.contains("\nkey = 2\nglyph = \"🔍\"\n"), "{b}");
    must(
        fs::remove_file(desk.spells().join("ref.toml")),
        "removing the reference",
    );
    desk.file(&desk.spells(), "worked-a.toml", &a);
    desk.file(&desk.spells(), "worked-b.toml", &b);
    let (code, out) = check_folder(&desk);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "both examples check clean"
    );
}

#[test]
fn s3_a2_a_keyed_file_is_never_certified_clean_against_a_folder_that_could_not_be_read() {
    // F-1 (round-1 synthesis): `check <file>` for a file that claims a key compares
    // it with every other entry of the spells folder; when the folder cannot be listed (a regular file where the folder
    // should be: ENOTDIR, not "not found") the competing claims are UNKNOWN, so the check says so and exits 1 — the
    // same line the folder form prints — instead of the silent 0 an empty catalog would give. An absent folder is the
    // successful observation of no competitor (control), a readable one without a competitor is clean (control), and
    // a file that claims no key has nothing to compare (control). No Spell's command runs.
    let desk = Desk::new();
    let spells = desk.spells();
    let drafts = desk.root().join("drafts");
    let keyed = desk.file(&drafts, "keyed.toml", &spell(&desk, "Keyed", "key = 3\n"));
    let keyless = desk.file(&drafts, "keyless.toml", &spell(&desk, "Keyless", ""));

    let (code, out) = check_path(&desk, &keyed);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "control: a readable folder with no competitor"
    );

    must(fs::remove_dir(&spells), "removing the spells folder");
    let (code, out) = check_path(&desk, &keyed);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "control: an absent folder is no competitor"
    );

    must(
        fs::write(&spells, "not a folder"),
        "a regular file where the folder belongs",
    );
    let (folder_code, folder_out) = check_folder(&desk);
    assert_eq!(folder_code, Some(1), "{folder_out}");
    let refusal = folder_out.trim_end_matches('\n');
    assert!(
        !refusal.is_empty() && !refusal.contains('\n'),
        "the folder form's one refusal line: {folder_out:?}"
    );

    let (code, out) = check_path(&desk, &keyed);
    assert_eq!(
        code,
        Some(1),
        "an unobserved catalog is never a clean check: {out:?}"
    );
    assert!(
        out.lines().any(|line| line == refusal),
        "the explicit-file check prints the folder form's refusal line {refusal:?}: {out:?}"
    );

    let (code, out) = check_path(&desk, &keyless);
    assert_eq!(
        (code, out.as_str()),
        (Some(0), ""),
        "control: a file with no key has no claim to compare"
    );
    assert!(!desk.marker().exists(), "a Spell's command ran");
}
