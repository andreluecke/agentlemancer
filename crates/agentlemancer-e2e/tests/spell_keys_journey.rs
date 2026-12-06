//! **J67 — digits cast Spells from the main screen and the Spellbook, and nowhere else** (Arc 22 slice 3, S3-A1 and
//! S3-A3; ADR-0058).
//!
//! The built cockpit in a private headless mux, stand-in Harnesses, every witness outside the spells folder:
//! a digit on the main screen casts its Spell without opening the Spellbook and the footer carries its Glyph; a
//! digit in the Spellbook's list casts too; `0`, an unclaimed digit and alt+digit cast nothing and say so; a digit
//! while a Spell runs names it; digits typed into a Spell's answer field and an executable Spell's header field are
//! text; `esc` at an answer and an invalid final answer leave every witness absent; worked (a) and (b) run by their
//! digits through S1's real field.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_keys.rs"]
mod spell_keys;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    LIST_KEYS, Project, answer_text, cannot_cast, close_spellbook, fifo, flat, label_line,
    not_cast, open_list, picker_keys, release, select_row_containing, select_spell, sidebar_over,
    spell_file, start, start_sidebar, start_with_shims, text, wait_footer, witness,
};
use spell_keys::{
    ensure_key, keyed, lines, modified_words, origin_with_feature, pr_branch, record,
    running_words, sh, spell_noun, touch, unbound_words, wait_exists, zero_words,
};
use spell_layout::{held_make, recorders, recording_hx, reference_example, wait_recorded};

/// M at the list's cap.
const COLS: u16 = 92;

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_a_digit_casts_from_the_main_screen_and_from_the_spellbook() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (one, two) = (seen.path().join("one"), seen.path().join("two"));
    spell_file(
        &harness,
        "fire.toml",
        &keyed("Fire", Some(1), Some("🔥"), "", &touch(&one)),
    )?;
    spell_file(
        &harness,
        "freeze.toml",
        &keyed("Freeze", Some(2), Some("❄\\uFE0F"), "", &touch(&two)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "1")?;
    wait_exists(&harness, &one, "key 1's witness")?;
    let footer = wait_footer(
        &harness,
        sidebar,
        "Fire's outcome",
        &format!("{} 'Fire' finished", spell_noun()),
    )?;
    ensure!(
        !footer.contains(LIST_KEYS),
        "a main-screen digit opened no Spellbook:\n{footer}"
    );
    let screen = lines(&harness, sidebar)?;
    let outcome = screen
        .iter()
        .find(|line| line.contains(&format!("{} 'Fire' finished", spell_noun())))
        .context("the footer's Spell line")?;
    ensure!(
        outcome.starts_with(&format!("🔥 {} 'Fire' finished", spell_noun())),
        "the footer line begins with the Glyph slot: {outcome:?}"
    );
    ensure!(!two.exists(), "only key 1 was cast");

    open_list(&harness, sidebar)?;
    harness.send(sidebar, "2")?;
    wait_exists(&harness, &two, "key 2's witness, cast from the Spellbook")?;
    let line = harness.wait_for("Freeze's footer line", |h| {
        Ok(lines(h, sidebar)?
            .into_iter()
            .find(|line| line.contains(&format!("{} 'Freeze' ", spell_noun()))))
    })?;
    ensure!(
        line.starts_with(&format!("❄  {} 'Freeze' ", spell_noun())),
        "❄️ is drawn as ❄ and a written space: {line:?}"
    );
    ensure!(!line.contains('\u{FE0F}'), "no U+FE0F is drawn");
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_zero_unbound_and_modified_digits_cast_nothing_and_say_so() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let one = seen.path().join("one");
    spell_file(
        &harness,
        "fire.toml",
        &keyed("Fire", Some(1), Some("🔥"), "", &touch(&one)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "0")?;
    wait_footer(&harness, sidebar, "zero's words", zero_words())?;
    harness.send(sidebar, "4")?;
    wait_footer(
        &harness,
        sidebar,
        "an unclaimed key's words",
        &unbound_words(4),
    )?;
    // alt+1: ESC then 1, as a terminal sends it.
    harness.send(sidebar, "\x1b1")?;
    wait_footer(
        &harness,
        sidebar,
        "a modified digit's words",
        &modified_words("alt", 1),
    )?;
    ensure!(!one.exists(), "nothing was cast");

    // The control: the unmodified digit casts.
    harness.send(sidebar, "1")?;
    wait_exists(&harness, &one, "key 1's witness")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_a_digit_during_a_run_names_the_running_spell() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let (held, two) = (seen.path().join("held"), seen.path().join("two"));
    spell_file(
        &harness,
        "held.toml",
        &keyed(
            "Held",
            Some(1),
            Some("⎈"),
            "",
            &format!("cat {} > /dev/null; {}", sh(&text(&gate)), touch(&held)),
        ),
    )?;
    spell_file(
        &harness,
        "two.toml",
        &keyed("Two", Some(2), None, "", &touch(&two)),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "1")?;
    wait_footer(
        &harness,
        sidebar,
        "Held running",
        &format!("{} 'Held' · step 1/1: run", spell_noun()),
    )?;
    harness.send(sidebar, "2")?;
    wait_footer(
        &harness,
        sidebar,
        "the refusal naming Held",
        &running_words("Held"),
    )?;
    release(&gate)?;
    wait_exists(&harness, &held, "Held's end")?;
    wait_footer(
        &harness,
        sidebar,
        "Held's outcome",
        &format!("{} 'Held' finished", spell_noun()),
    )?;
    ensure!(!two.exists(), "the refused digit cast nothing");
    harness.send(sidebar, "2")?;
    wait_exists(&harness, &two, "key 2 once the slot is free")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_digits_typed_into_fields_are_text_never_a_cast() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (one, three) = (seen.path().join("one"), seen.path().join("three"));
    let (answer, typed) = (seen.path().join("answer"), seen.path().join("typed"));
    spell_file(
        &harness,
        "one.toml",
        &keyed("One", Some(1), None, "", &touch(&one)),
    )?;
    spell_file(
        &harness,
        "three.toml",
        &keyed("Three", Some(3), None, "", &touch(&three)),
    )?;
    spell_file(
        &harness,
        "ask.toml",
        &keyed(
            "Ask",
            Some(2),
            Some("🔍"),
            "\n[[inputs]]\nid = \"x\"\nlabel = \"Value\"\n",
            &record("\"$AGENTLEMANCER_INPUT_X\"", &answer),
        ),
    )?;
    // An executable Spell with today's header: its field is reached from `S` only (ADR-0045's note).
    let exe = harness.spells_dir().join("legacy");
    spell_cast::script(
        &exe,
        &format!(
            "# agentlemancer: input \"Ticket\"\n{}",
            record("\"$AGENTLEMANCER_INPUT\"", &typed)
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "2")?;
    answer_text(&harness, sidebar, ("Value", 1, 1), "13")?;
    wait_exists(&harness, &answer, "the answer's witness")?;
    let got = std::fs::read_to_string(&answer).context("the answer")?;
    ensure!(got == "13", "the typed digits are the answer: {got:?}");
    ensure!(
        !one.exists() && !three.exists(),
        "no digit in the field was cast"
    );

    spell_cast::close_spellbook(&harness, sidebar)?;
    open_list(&harness, sidebar)?;
    select_spell(&harness, sidebar, "legacy")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the header's field", |screen| {
        screen.contains("Ticket")
    })?;
    harness.send(sidebar, "1")?;
    harness.send(sidebar, "\r")?;
    wait_exists(&harness, &typed, "the executable's witness")?;
    let got = std::fs::read_to_string(&typed).context("the line")?;
    ensure!(got == "1", "the digit is the executable's line: {got:?}");
    ensure!(
        !one.exists(),
        "the digit in the header's field cast nothing"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_esc_and_an_invalid_final_answer_leave_every_witness_absent() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j67-answers")?;
    let seen = witness()?;
    let marker = seen.path().join("marker");
    let name = "Two answers";
    spell_file(
        &harness,
        "two.toml",
        &format!(
            "version = 1\nname = \"{name}\"\nkey = 3\n\n[[inputs]]\nid = \"a\"\nlabel = \"First\"\n\n\
             [[inputs]]\nid = \"b\"\nlabel = \"Branch\"\n\n[[steps]]\nkind = \"run\"\ncommand = '''{}'''\n\n\
             [[steps]]\nkind = \"worktree.add\"\nname = \"{{input.b}}\"\nrepo = \"{}\"\n",
            touch(&marker),
            text(&project.repo)
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "3")?;
    answer_text(&harness, sidebar, ("First", 1, 2), "x")?;
    harness.wait_for_text(sidebar, "the second field", |screen| {
        screen.contains("Branch (2 of 2)")
    })?;
    harness.send(sidebar, "\x1b")?;
    wait_footer(&harness, sidebar, "the cast cancelled", &not_cast(name))?;
    ensure!(!marker.exists(), "esc before execution: no witness");

    spell_cast::close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "3")?;
    answer_text(&harness, sidebar, ("First", 1, 2), "x")?;
    answer_text(&harness, sidebar, ("Branch", 2, 2), "bad..x")?;
    wait_footer(
        &harness,
        sidebar,
        "the answered gate's refusal",
        cannot_cast(),
    )?;
    ensure!(
        !marker.exists(),
        "an invalid final answer is refused before step 1's marker"
    );
    ensure!(project.worktrees()?.len() == 1, "no worktree was made");
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_worked_a_by_its_digit() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    recorders(&harness, &w.join("argv"), "")?;
    held_make(shims.path(), w)?;
    reference_example(&harness, "# ── Example (a)", "worked-a.toml")?;
    ensure_key(&harness.spells_dir().join("worked-a.toml"), 1, "🌿")?;
    let name = "Branch with agent and build";
    let project = Project::new(&harness, "j67-worked-a")?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;

    harness.send(sidebar, "1")?;
    answer_text(&harness, sidebar, ("Branch name", 1, 1), "fix-login")?;
    harness.wait_for("the build to be held", |_| {
        Ok(w.join("make-held").exists().then_some(()))
    })?;
    wait_footer(
        &harness,
        sidebar,
        "worked (a) finished",
        per_words(
            &format!("Spell '{name}' finished"),
            &format!("script '{name}' finished"),
        ),
    )?;
    let worktree = project.sibling("fix-login");
    ensure!(
        project.worktrees()?.contains(&worktree) && project.has_branch("fix-login")?,
        "the worktree exists on its branch"
    );
    let calls = wait_recorded(&harness, &w.join("argv"), "claude", 1)?;
    ensure!(calls.len() == 1, "one agent: {calls:?}");
    release(&w.join("make-gate"))?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_worked_b_by_its_digit() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    recording_hx(shims.path(), w)?;
    recorders(&harness, &w.join("argv"), "")?;
    let project = Project::new(&harness, "j67-worked-b")?;
    origin_with_feature(&project)?;
    let home = spell_layout::quiet_zsh(&harness)?;
    pr_branch(&home, &project.repo)?;
    reference_example(&harness, "# ── Example (b)", "worked-b.toml")?;
    ensure_key(&harness.spells_dir().join("worked-b.toml"), 2, "🔍")?;
    let name = "Review a pull request";
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;

    open_list(&harness, sidebar)?;
    harness.send(sidebar, "2")?;
    answer_text(&harness, sidebar, ("PR number", 1, 1), "42")?;
    wait_footer(
        &harness,
        sidebar,
        "worked (b) finished",
        per_words(
            &format!("Spell '{name}' finished"),
            &format!("script '{name}' finished"),
        ),
    )?;
    let worktree = project.sibling("feature-x");
    ensure!(
        project.worktrees()?.contains(&worktree) && project.has_branch("feature-x")?,
        "the worktree checks out feature-x"
    );
    let calls = wait_recorded(&harness, &w.join("argv"), "claude", 1)?;
    ensure!(
        calls.len() == 1 && calls[0][1..] == [b"--".to_vec(), b"/pr-walkthrough 42".to_vec()],
        "the agent's prompt is one argument: {calls:?}"
    );
    let flat_screen = flat(&harness.text(sidebar)?);
    ensure!(!flat_screen.is_empty(), "the cockpit still draws");
    Ok(())
}

/// Waits until the picker shows `needle` selected: its `> <value>` row and the inspectable `value: <value>` line
/// (J59's witness).
fn wait_selected(harness: &agentlemancer_e2e::Harness, sidebar: u64, needle: &str) -> Result<()> {
    harness.wait_for_text(
        sidebar,
        &format!("{needle} selected in the picker"),
        |screen| {
            screen.contains(&format!("> {needle}")) && screen.contains(&format!("value: {needle}"))
        },
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j67_a_digit_reaches_the_picker_and_its_selected_value_is_the_answer() -> Result<()> {
    // S3-A3: a digit asks the real choices picker exactly as `S` does — `j`/`k` move the
    // selection, a digit in the picker is ignored (S1: no numeric shortcut), `enter` answers and the Step receives
    // exactly the selected value, and `esc` casts nothing.
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    let seen = witness()?;
    let (one, answer) = (seen.path().join("one"), seen.path().join("answer"));
    spell_file(
        &harness,
        "one.toml",
        &keyed("One", Some(1), None, "", &touch(&one)),
    )?;
    spell_file(
        &harness,
        "pick.toml",
        &keyed(
            "Pick",
            Some(4),
            Some("🔍"),
            "\n[[inputs]]\nid = \"c\"\nlabel = \"Colour\"\nchoices = [\"red\", \"green\", \"blue\"]\n",
            &record("\"$AGENTLEMANCER_INPUT_C\"", &answer),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;

    harness.send(sidebar, "4")?;
    harness.wait_for_text(sidebar, "the picker, asked by the digit", |screen| {
        screen.contains(&label_line("Colour", 1, 1)) && screen.contains(picker_keys(true))
    })?;
    wait_selected(&harness, sidebar, "red")?;
    for (key, selected) in [("j", "green"), ("j", "blue"), ("k", "green")] {
        harness.send(sidebar, key)?;
        wait_selected(&harness, sidebar, selected)?;
    }
    // A digit in the picker is ignored: it neither answers nor casts the Spell with that key.
    harness.send(sidebar, "1")?;
    harness.send(sidebar, "j")?;
    wait_selected(&harness, sidebar, "blue")?;
    harness.send(sidebar, "k")?;
    wait_selected(&harness, sidebar, "green")?;
    ensure!(
        harness.text(sidebar)?.contains(&label_line("Colour", 1, 1)),
        "the picker is still open after a digit"
    );
    ensure!(!one.exists(), "a digit in the picker cast nothing");
    harness.send(sidebar, "\r")?;
    wait_exists(&harness, &answer, "the answer's witness")?;
    let got = std::fs::read_to_string(&answer).context("the answer")?;
    ensure!(got == "green", "the selected value is the answer: {got:?}");
    ensure!(!one.exists(), "key 1 was never cast");

    // `esc` at the picker casts nothing and leaves no witness.
    wait_footer(
        &harness,
        sidebar,
        "Pick's outcome",
        &format!("{} 'Pick' finished", spell_noun()),
    )?;
    std::fs::remove_file(&answer).context("clearing the witness")?;
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "4")?;
    harness.wait_for_text(sidebar, "the picker again", |screen| {
        screen.contains(&label_line("Colour", 1, 1)) && screen.contains(picker_keys(true))
    })?;
    harness.send(sidebar, "j")?;
    wait_selected(&harness, sidebar, "green")?;
    harness.send(sidebar, "\x1b")?;
    wait_footer(&harness, sidebar, "R6", &not_cast("Pick"))?;
    ensure!(!answer.exists(), "esc at the picker cast nothing");
    Ok(())
}
