//! **J59 — a Spell file's inputs: the real field and picker, and every value checked where it is
//! known** (Arc 22 slice 1, ADR-0057; S1-A8, S1-A5).
//!
//! A real agentlemancer in a private mux window 92 columns wide, one stand-in per Harness:
//! - S1-A8: three ordered Inputs (text, choices, text) under the retained Spellbook list, naming the
//!   frozen context; a long multibyte Answer scrolled to its end; an empty Answer refused in place;
//!   the picker on its first value until `enter` (a key that cannot move it does not accept it); `j`
//!   moves it and its value line shows the exact value; `backspace` never reaches an earlier Answer;
//!   `esc` at every stage casts nothing; the full cast's command receives the raw Answers and the
//!   chosen Harness's stand-in lands; a hostile label and choice are drawn inert while the command
//!   receives the raw bytes;
//! - S1-A5: an invalid fixed choice refuses before any input; an Answer that makes an unknown Harness
//!   refuses before an earlier marker Step; a Result that makes an unknown Harness fails only its
//!   consumer with the complete located Finding, the earlier Step said to have run; a file edited while
//!   its Inputs are being answered refuses before any effect;
//! - S1-A3/S1-A8 (reservation, cancellation, stale completion): a held check keeps the keys answering, `esc`
//!   cancels it at once, the slot stays held until the check has answered (a cast says so), the late
//!   answer changes nothing, and a recast reads the file afresh; long choice values are inspectable whole
//!   at 92 and at 40 columns.
//!
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    LIST_KEYS, Project, answer_choice, answer_text, arrival, begin, cannot_cast, close_spellbook,
    configure_stand_ins, context_word, fifo, flat, holding_git, label_line, listed, not_cast,
    open_list, picker_keys, release, script, select_row_containing, select_spell, sidebar_over,
    spell_file, start, start_sidebar, start_with_shims, text, text_keys, transcript_with,
    wait_footer, witness,
};

/// M at the list's cap.
const COLS: u16 = 92;

macro_rules! harness {
    () => {
        match start(COLS)? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "every stage's esc, then the whole cast, then the hostile one"
)]
fn j59_several_inputs_text_and_choices_esc_at_every_stage() -> Result<()> {
    // S1-A8 (G5, G18, Q6, Q10, Q34, Q35).
    let harness = harness!();
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j59-inputs")?;
    let seen = witness()?;
    let w = seen.path();
    let record = w.join("record.sh");
    script(
        &record,
        &format!(
            "printf '%s' \"$AGENTLEMANCER_INPUT_NAME\" > '{d}/name'\n\
             printf '%s' \"$AGENTLEMANCER_INPUT_AGENT\" > '{d}/agent'\n\
             printf '%s' \"$AGENTLEMANCER_INPUT_NOTE\" > '{d}/note'",
            d = text(w),
        ),
    )?;
    spell_file(
        &harness,
        "inputs.toml",
        &format!(
            "version = 1\nname = \"Inputs\"\n\n\
             [[inputs]]\nid = \"name\"\nlabel = \"Name\"\n\n\
             [[inputs]]\nid = \"agent\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"opencode\", \"omp\"]\n\n\
             [[inputs]]\nid = \"note\"\nlabel = \"Note\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{record}\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.agent}}\"\ncwd = \"{repo}\"\n",
            record = text(&record),
            repo = text(&project.repo),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;
    let nothing_ran = || !w.join("name").exists();

    // Stage 1: the first field, under the retained list, naming the frozen context; esc.
    begin(&harness, sidebar, "inputs.toml")?;
    let field = harness.wait_for_text(sidebar, "the first field", |screen| {
        screen.contains(&label_line("Name", 1, 3)) && screen.contains(text_keys(false))
    })?;
    // The built-in row keeps today's translated word: `+ Summon  [built-in]` in immersive,
    // `+ Start  [built-in]` in plain (`Term::Summon.display`). The Spell's own row reads its file
    // name (slice 1) or, since slice 3, its authored name with its annotation.
    ensure!(
        field.contains(per_words("Summon", "Start"))
            && field
                .lines()
                .any(|line| line.contains("inputs.toml") || line.contains(" Inputs  [")),
        "the list is retained above the field: {field}"
    );
    ensure!(
        flat(&field).contains(&format!("{}repo", context_word())),
        "the field names the frozen context: {field}"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc at the first field", |screen| {
        screen.contains(LIST_KEYS) && flat(screen).contains(&not_cast("Inputs"))
    })?;
    ensure!(nothing_ran(), "esc at the first field casts nothing");

    // Stage 2: an empty Answer is refused in place; a long multibyte one scrolls to its end; the
    // picker starts on its first value and does not accept on its own; esc.
    begin(&harness, sidebar, "inputs.toml")?;
    harness.wait_for_text(sidebar, "the first field again", |screen| {
        screen.contains(&label_line("Name", 1, 3))
    })?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the empty Answer's note", |screen| {
        flat(screen).contains("type an answer first")
    })?;
    let long = format!("{}-ψ-ü-end", "x".repeat(120));
    harness.send(sidebar, &long)?;
    let scrolled = harness.wait_for_text(sidebar, "the long Answer scrolled", |screen| {
        screen.contains("> …") && screen.contains("-ψ-ü-end")
    })?;
    ensure!(
        !scrolled.contains(&"x".repeat(100)),
        "the field is one bounded line, scrolled: {scrolled}"
    );
    harness.send(sidebar, "\r")?;
    let picker = harness.wait_for_text(sidebar, "the picker", |screen| {
        screen.contains(&label_line("Agent", 2, 3)) && screen.contains(picker_keys(false))
    })?;
    ensure!(
        picker.contains("> claude") && picker.contains("value: claude"),
        "the picker starts on its first value, inspectable: {picker}"
    );
    harness.send(sidebar, "k")?;
    harness.send(sidebar, "1")?;
    let still = harness.wait_for_text(sidebar, "the picker after k and a digit", |screen| {
        screen.contains(&label_line("Agent", 2, 3))
    })?;
    ensure!(
        still.contains("> claude") && !still.contains(&label_line("Note", 3, 3)),
        "neither the clamped k nor a digit accepted a value: {still}"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc at the picker", |screen| {
        screen.contains(LIST_KEYS)
    })?;
    ensure!(nothing_ran(), "esc at the picker casts nothing");

    // Stage 3: j moves the picker and the value line follows; backspace on the third field never
    // reaches an earlier Answer; esc.
    begin(&harness, sidebar, "inputs.toml")?;
    answer_text(&harness, sidebar, ("Name", 1, 3), "n")?;
    harness.wait_for_text(sidebar, "the picker", |screen| {
        screen.contains(&label_line("Agent", 2, 3))
    })?;
    harness.send(sidebar, "j")?;
    harness.wait_for_text(sidebar, "j moves to opencode", |screen| {
        screen.contains("> opencode") && screen.contains("value: opencode")
    })?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the third field", |screen| {
        screen.contains(&label_line("Note", 3, 3)) && screen.contains(text_keys(true))
    })?;
    harness.send(sidebar, "\x7f\x7f")?;
    let third = harness.wait_for_text(sidebar, "backspace on an empty third field", |screen| {
        screen.contains(&label_line("Note", 3, 3))
    })?;
    ensure!(
        !third.contains(&label_line("Agent", 2, 3)),
        "backspace never goes back to an earlier Input: {third}"
    );
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc at the last field", |screen| {
        screen.contains(LIST_KEYS)
    })?;
    ensure!(nothing_ran(), "esc at the last field casts nothing");
    close_spellbook(&harness, sidebar)?;

    // The whole cast: raw Answers reach the command, the chosen Harness lands.
    let before = listed(&harness)?;
    let name = "ünïcode name with spaces 'and' $dollars; semi";
    begin(&harness, sidebar, "inputs.toml")?;
    answer_text(&harness, sidebar, ("Name", 1, 3), name)?;
    answer_choice(&harness, sidebar, ("Agent", 2, 3), 2)?;
    answer_text(&harness, sidebar, ("Note", 3, 3), "a note")?;
    wait_footer(
        &harness,
        sidebar,
        "the whole cast",
        per_words("Spell 'Inputs' finished", "script 'Inputs' finished"),
    )?;
    let read = |file: &str| {
        std::fs::read_to_string(w.join(file)).with_context(|| format!("the recorded {file}"))
    };
    ensure!(read("name")? == name, "the raw text Answer");
    ensure!(read("agent")? == "omp", "the chosen value");
    ensure!(read("note")? == "a note", "the last Answer");
    arrival(&harness, &before, &project.repo, "omp")?;
    close_spellbook(&harness, sidebar)?;

    // A hostile label and choice: drawn inert, received raw.
    let hostile = w.join("hostile.sh");
    script(
        &hostile,
        &format!(
            "printf '%s' \"$AGENTLEMANCER_INPUT_PICK\" > '{}'",
            text(&w.join("pick"))
        ),
    )?;
    spell_file(
        &harness,
        "hostile.toml",
        &format!(
            "version = 1\nname = \"Hostile\"\n\n\
             [[inputs]]\nid = \"pick\"\nlabel = \"Pick\\u001b]0;pwned-label\\u0007\"\n\
             choices = [\"x\\u001b]0;pwned-choice\\u0007\"]\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{}\"\n",
            text(&hostile),
        ),
    )?;
    begin(&harness, sidebar, "hostile.toml")?;
    let drawn = harness.wait_for_text(sidebar, "the hostile picker", |screen| {
        screen.contains("value: x\\u{1b}]0;pwned-choice\\u{7}")
    })?;
    ensure!(
        !drawn.contains('\u{1b}'),
        "no raw ESC reaches the screen: {drawn:?}"
    );
    harness.send(sidebar, "\r")?;
    wait_footer(
        &harness,
        sidebar,
        "the hostile cast",
        per_words("Spell 'Hostile' finished", "script 'Hostile' finished"),
    )?;
    ensure!(
        std::fs::read_to_string(w.join("pick")).context("the recorded pick")?
            == "x\u{1b}]0;pwned-choice\u{7}",
        "the command receives the raw bytes"
    );
    let titles = listed(&harness)?;
    ensure!(
        titles
            .iter()
            .all(|pane| !pane.title.contains("pwned") && !pane.tab_title.contains("pwned")),
        "no OSC from a label or choice retitled a pane: {titles:?}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "the three gates, each with its witness"
)]
fn j59_fixed_answered_and_produced_values_are_checked_where_they_are_known() -> Result<()> {
    // S1-A5 (G6, Q12, Q13).
    let harness = harness!();
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j59-gates")?;
    let seen = witness()?;
    let w = seen.path();
    let repo = text(&project.repo);
    spell_file(
        &harness,
        "fixed.toml",
        &format!(
            "version = 1\nname = \"Fixed\"\n\n\
             [[inputs]]\nid = \"agent\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"emacs\"]\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {m}\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.agent}}\"\ncwd = \"{repo}\"\n",
            m = text(&w.join("fixed-ran")),
        ),
    )?;
    spell_file(
        &harness,
        "answered.toml",
        &format!(
            "version = 1\nname = \"Answered\"\n\n\
             [[inputs]]\nid = \"agent\"\nlabel = \"Agent\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {m}\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.agent}}\"\ncwd = \"{repo}\"\n",
            m = text(&w.join("answered-ran")),
        ),
    )?;
    let produce = w.join("produce.sh");
    script(
        &produce,
        &format!(
            "touch '{}'\nprintf 'agent=bogus\\n' >> \"$AGENTLEMANCER_OUTPUT\"",
            text(&w.join("produced-ran"))
        ),
    )?;
    spell_file(
        &harness,
        "produced.toml",
        &format!(
            "version = 1\nname = \"Produced\"\n\n\
             [[steps]]\nkind = \"run\"\nid = \"pick\"\ncommand = \"{produce}\"\noutputs = [\"agent\"]\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{steps.pick.agent}}\"\ncwd = \"{repo}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {m}\"\n",
            produce = text(&produce),
            m = text(&w.join("produced-third")),
        ),
    )?;
    // D17: a fixed `worktree.add` name is checked by the fixed gate (git's `check-ref-format --branch`),
    // before any input is asked; a name an Input derives is checked by the answered gate with the same rule.
    spell_file(
        &harness,
        "literal-name.toml",
        &format!(
            "version = 1\nname = \"Literal\"\n\n[[inputs]]\nid = \"note\"\nlabel = \"Note\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"bad..name\"\n"
        ),
    )?;
    spell_file(
        &harness,
        "derived-name.toml",
        &format!(
            "version = 1\nname = \"Derived\"\n\n[[inputs]]\nid = \"branch\"\nlabel = \"Branch\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"{{input.branch}}\"\n"
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    let panes = listed(&harness)?.len();

    // The fixed gate: before any input is asked.
    begin(&harness, sidebar, "fixed.toml")?;
    let refused = harness.wait_for_text(sidebar, "the fixed refusal", |screen| {
        flat(screen).contains(cannot_cast()) && flat(screen).contains("\"emacs\" is not a Harness")
    })?;
    ensure!(
        !refused.contains(&label_line("Agent", 1, 1)),
        "no input was asked: {refused}"
    );
    ensure!(
        flat(&refused).contains("fixed.toml:7:"),
        "located at the choices line: {refused}"
    );
    ensure!(!w.join("fixed-ran").exists(), "nothing ran");
    close_spellbook(&harness, sidebar)?;

    // A fixed invalid branch name: the same refusal as a fixed Harness, before the Note is asked.
    begin(&harness, sidebar, "literal-name.toml")?;
    let refused = harness.wait_for_text(sidebar, "the fixed branch-name refusal", |screen| {
        flat(screen).contains(cannot_cast())
            && flat(screen).contains("the name \"bad..name\" is not a valid branch name")
    })?;
    ensure!(
        !refused.contains(&label_line("Note", 1, 1))
            && flat(&refused).contains("literal-name.toml:11:"),
        "no input was asked and the finding is at the name's line: {refused}"
    );
    ensure!(
        project.worktrees()?.len() == 1 && !project.has_branch("bad..name")?,
        "nothing was created"
    );
    close_spellbook(&harness, sidebar)?;

    // The answered gate: after the last Answer, before Step 1.
    begin(&harness, sidebar, "answered.toml")?;
    answer_text(&harness, sidebar, ("Agent", 1, 1), "bogus")?;
    harness.wait_for_text(sidebar, "the answered refusal", |screen| {
        let joined = flat(screen);
        joined.contains(per_words(
            "cannot be cast with these answers",
            "can't be sent with these answers",
        )) && joined.contains("\"bogus\" is not a Harness")
    })?;
    ensure!(
        !w.join("answered-ran").exists(),
        "the earlier marker Step never ran"
    );
    close_spellbook(&harness, sidebar)?;

    // An Input-derived branch name: asked first, refused by the answered gate with the same words.
    begin(&harness, sidebar, "derived-name.toml")?;
    answer_text(&harness, sidebar, ("Branch", 1, 1), "bad..name")?;
    let refused = harness.wait_for_text(sidebar, "the answered branch-name refusal", |screen| {
        let joined = flat(screen);
        joined.contains(per_words(
            "cannot be cast with these answers",
            "can't be sent with these answers",
        )) && joined.contains("the name \"bad..name\" is not a valid branch name")
    })?;
    ensure!(
        flat(&refused).contains("derived-name.toml:11:") && project.worktrees()?.len() == 1,
        "located at the name's line, nothing created: {refused}"
    );
    close_spellbook(&harness, sidebar)?;

    // The produced value: checked at its consumer; the earlier Step is said to have run.
    begin(&harness, sidebar, "produced.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the consumer's failure",
        "failed at step 2/3",
    )?;
    let account = transcript_with(
        &harness,
        sidebar,
        &["ran: 1 run pick", "failed: 2 summon", "skipped: 3 run"],
    )?;
    let joined = flat(&account);
    ensure!(
        joined.contains("failed before it started") && joined.contains("checked only now"),
        "the consumer says the value came from a Result and was checked only now: {account}"
    );
    ensure!(
        joined
            .contains("produced.toml:12: \"bogus\" is not a Harness — use claude, opencode or omp"),
        "the consumer failure is the complete located Finding (file, the field's line, reason, remedy): {account}"
    );
    ensure!(
        w.join("produced-ran").exists() && !w.join("produced-third").exists(),
        "Step 1 ran, Step 3 did not"
    );
    ensure!(
        listed(&harness)?.len() == panes,
        "no pane for an unknown Harness"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j59_the_gates_refuse_what_no_step_can_consume_before_any_effect() -> Result<()> {
    // S1-A1 / S1-A5 (D17, round 4): a value is judged by the
    // consumer's whole intrinsic rule where it is known. `check-ref-format --branch +` exits 0, but
    // `Slug::of("+")` leaves nothing, so the consumer would refuse it: a choice `+` that feeds a
    // name is refused before any question; a Harness template built from choices is judged for
    // every combination before any question; and an Answer `+` is refused after the last Answer,
    // before an earlier marker `run` — never after it.
    let harness = harness!();
    configure_stand_ins(&harness)?;
    let project = Project::new(&harness, "j59-intrinsic")?;
    let seen = witness()?;
    let w = seen.path();
    let repo = text(&project.repo);
    spell_file(
        &harness,
        "choice-name.toml",
        &format!(
            "version = 1\nname = \"ChoiceName\"\n\n\
             [[inputs]]\nid = \"kind\"\nlabel = \"Kind\"\nchoices = [\"fix\", \"+\"]\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"{{input.kind}}\"\n"
        ),
    )?;
    spell_file(
        &harness,
        "embedded-harness.toml",
        &format!(
            "version = 1\nname = \"Embedded\"\n\n\
             [[inputs]]\nid = \"h\"\nlabel = \"Tool\"\nchoices = [\"om\", \"vi\"]\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.h}}p\"\ncwd = \"{repo}\"\n"
        ),
    )?;
    spell_file(
        &harness,
        "late-slug.toml",
        &format!(
            "version = 1\nname = \"Late\"\n\n\
             [[inputs]]\nid = \"branch\"\nlabel = \"Branch\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {m}\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"{{input.branch}}\"\n",
            m = text(&w.join("late-ran")),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    let panes = listed(&harness)?.len();
    let before = project.worktrees()?;

    // A choice that leaves no folder name: refused before the picker is drawn, at the name's line.
    begin(&harness, sidebar, "choice-name.toml")?;
    let refused = harness.wait_for_text(sidebar, "the fixed choice refusal", |screen| {
        let joined = flat(screen);
        joined.contains(cannot_cast()) && joined.contains("leaves no folder name once slugged")
    })?;
    let joined = flat(&refused);
    ensure!(
        !refused.contains(&label_line("Kind", 1, 1)),
        "no question was asked: {refused}"
    );
    ensure!(
        joined.contains("choice-name.toml:12:")
            && joined.contains("the name \"+\" leaves no folder name once slugged")
            && joined.contains("(choice 2 of input kind)"),
        "located at the name's line and naming the choice: {refused}"
    );
    close_spellbook(&harness, sidebar)?;

    // A Harness template made of a choice: judged for every combination, before any question.
    begin(&harness, sidebar, "embedded-harness.toml")?;
    let refused = harness.wait_for_text(sidebar, "the embedded Harness refusal", |screen| {
        flat(screen).contains(cannot_cast()) && flat(screen).contains("\"vip\" is not a Harness")
    })?;
    let joined = flat(&refused);
    ensure!(
        !refused.contains(&label_line("Tool", 1, 1)),
        "no question was asked: {refused}"
    );
    ensure!(
        joined.contains("embedded-harness.toml:11:") && joined.contains("(choice 2 of input h)"),
        "located at the harness line and naming the choice: {refused}"
    );
    close_spellbook(&harness, sidebar)?;

    // An Answer no Step could consume: refused after the last Answer and before the earlier run.
    begin(&harness, sidebar, "late-slug.toml")?;
    answer_text(&harness, sidebar, ("Branch", 1, 1), "+")?;
    let refused = harness.wait_for_text(sidebar, "the answered slug refusal", |screen| {
        let joined = flat(screen);
        joined.contains(per_words(
            "cannot be cast with these answers",
            "can't be sent with these answers",
        )) && joined.contains("the name \"+\" leaves no folder name once slugged")
    })?;
    ensure!(
        flat(&refused).contains("late-slug.toml:15:"),
        "located at the name's line: {refused}"
    );
    close_spellbook(&harness, sidebar)?;
    ensure!(
        !w.join("late-ran").exists(),
        "the earlier marker run never ran"
    );
    ensure!(
        project.worktrees()? == before && !project.has_branch("+")?,
        "nothing was created"
    );
    ensure!(
        listed(&harness)?.len() == panes,
        "no pane for a refused Harness"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "hold, cancel, refuse, edit, release, recast, answer"
)]
fn j59_a_held_check_answers_keys_cancels_and_holds_the_slot_until_it_settles() -> Result<()> {
    // S1-A3 / S1-A8 (G19, Q20, R10): the check's git call is held; the cockpit
    // still answers keys (esc cancels at once); the slot stays held until the check has answered, so a
    // cast — a Spell file or an executable — says so and runs nothing; the file is edited meanwhile;
    // released, the late answer (of the OLD definition) changes nothing and the recast reads the NEW
    // file; reserved through answering: the form takes `S`, `q` and `?` as text, then `esc` frees it.
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let tracked = Project::new(&harness, "j59-tracked")?;
    let held = Project::named(&harness, "j59-held", "held")?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let flag = w.join("flag");
    std::fs::write(&flag, "").context("arming the hold")?;
    let started = w.join("started");
    holding_git(shims.path(), &held.repo, &flag, &gate, &started)?;
    harness.write_spell(
        "exe",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho exe-done\n",
            text(&w.join("exe-ran"))
        ),
    )?;
    let spell = |name: &str, question: &str| {
        format!(
            "version = 1\nname = \"{name}\"\n\n\
             [[inputs]]\nid = \"q\"\nlabel = \"{question}\"\n\n\
             [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"{{input.q}}\"\n",
            repo = text(&held.repo),
        )
    };
    spell_file(&harness, "a-held.toml", &spell("Old", "Old question"))?;
    let sidebar = sidebar_over(&harness, &tracked.repo)?;

    begin(&harness, sidebar, "a-held.toml")?;
    harness.wait_for("the check's git call to be held", |_| {
        Ok(started.exists().then_some(()))
    })?;
    wait_footer(
        &harness,
        sidebar,
        "the checking line",
        "checking a-held.toml…",
    )?;

    // The key is answered while the check is held: esc cancels at once.
    harness.send(sidebar, "\x1b")?;
    wait_footer(
        &harness,
        sidebar,
        "the cancellation",
        &not_cast("a-held.toml"),
    )?;
    ensure!(started.exists() && flag.exists(), "the check is still held");

    // The slot is held to the check's answer: a Spell file and an executable both say so. (The rows
    // sort Summon, a-held.toml, exe: the Spell file's row is selected, the executable's is one `j` on.)
    let still = per_words(
        "Spell 'a-held.toml' is still being checked — try again in a moment",
        "script 'a-held.toml' is still being checked — try again in a moment",
    );
    harness.send(sidebar, "\r")?;
    wait_footer(&harness, sidebar, "R10 for the Spell file", still)?;
    select_spell(&harness, sidebar, "exe")?;
    harness.send(sidebar, "\r")?;
    wait_footer(&harness, sidebar, "R10 for the executable", still)?;

    // The file is edited while the old check is held; releasing it must change nothing by itself. The
    // hold lasts at most production's 2 000 ms git call bound: the release is a bounded, witnessed
    // hand-over (D19), so a reader the bound already ended fails here, naming it, never hangs.
    spell_file(&harness, "a-held.toml", &spell("New", "New question"))?;
    std::fs::remove_file(&flag).context("disarming the hold")?;
    release(&gate).context(
        "the held check's git call had already ended: the observations above did not fit inside \
         its 2000 ms call bound",
    )?;
    harness.send(sidebar, "k")?;
    harness.wait_for("the Spell file's row selected again", |h| {
        Ok(h.sidebar(sidebar)?.selected_line().and_then(|(_, line)| {
            line.split_whitespace()
                .any(|word| word == "New")
                .then_some(())
        }))
    })?;
    let form = harness.wait_for(
        "a recast to be accepted once the cancelled check answered",
        |h| {
            let screen = h.text(sidebar)?;
            if screen.contains("(1 of 1)") {
                return Ok(Some(screen));
            }
            h.send(sidebar, "\r")?;
            Ok(None)
        },
    )?;
    ensure!(
        flat(&form).contains(&label_line("New question", 1, 1))
            && !flat(&form).contains("Old question"),
        "the late answer of the old definition opened nothing; the recast read the new file: {form}"
    );

    // Reserved through answering: other keys are text in the field, never commands.
    harness.send(sidebar, "qS?")?;
    harness.wait_for_text(sidebar, "the typed characters in the field", |screen| {
        flat(screen).contains("> qS?")
    })?;
    harness.send(sidebar, "\x1b")?;
    wait_footer(&harness, sidebar, "the cancellation", &not_cast("New"))?;
    ensure!(
        held.worktrees()?.len() == 1 && !held.has_branch("qS?")?,
        "nothing was created in the held repository"
    );
    ensure!(
        !w.join("exe-ran").exists(),
        "no executable ran under the held slot"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j59_initiation_runs_no_git_on_the_input_path_with_a_selected_card() -> Result<()> {
    // S1-A3 / G19 (D10; the input path touches no file and runs no git): a Card is
    // selected, the Spellbook is open and its row selected; only then every git call that names the
    // Card's worktree is held. `enter` freezes the context from memory — the gathered project's
    // facts and the selection's identities — so the form appears at once and `esc` is answered; a
    // `Begin` that re-derived the Card's repository root through git would hold the UI thread for at
    // least one 2 s call bound (`repo_probe.rs`' `CALL_TIMEOUT_MILLIS`) before either.
    let shims = witness()?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let project = Project::new(&harness, "j59-initiation")?;
    let feat = project.add("feat")?;
    harness.write_transcript_in("j59-card", "the initiation card", &feat)?;
    harness.track(&["j59-card"])?;
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let flag = w.join("flag");
    let started = w.join("started");
    holding_git(shims.path(), &feat, &flag, &gate, &started)?;
    // The command is an external fixture script named by a path of its own (as every other positive
    // `run` fixture): the input path under test is the form and the held check, not the shell
    // escaping of a command, which `spawn_quoting.rs` and J61 own.
    let ran_script = w.join("ran.sh");
    script(&ran_script, &format!("touch '{}'", text(&w.join("ran"))))?;
    spell_file(
        &harness,
        "init.toml",
        &format!(
            "version = 1\nname = \"Init\"\n\n\
             [[inputs]]\nid = \"q\"\nlabel = \"Question\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{}\"\n",
            text(&ran_script),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    harness.wait_for_text(sidebar, "the Card under its worktree", |screen| {
        screen.contains("the initiation card")
    })?;
    select_row_containing(&harness, sidebar, "the initiation card")?;
    open_list(&harness, sidebar)?;
    select_spell(&harness, sidebar, "init.toml")?;

    // Arm the hold only now: `S`'s own listing is today's, unchanged (S1-A7).
    std::fs::write(&flag, "").context("arming the hold")?;
    let initiated = std::time::Instant::now();
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the form, from memory", |screen| {
        flat(screen).contains(&label_line("Question", 1, 1))
    })?;
    ensure!(
        initiated.elapsed() < std::time::Duration::from_millis(1500),
        "the form took {:?}: initiation waited on a held git call",
        initiated.elapsed()
    );
    harness.send(sidebar, "\x1b")?;
    wait_footer(&harness, sidebar, "the cancellation", &not_cast("Init"))?;
    ensure!(
        initiated.elapsed() < std::time::Duration::from_millis(1500),
        "esc was answered only after {:?}: a held git call was on the input path",
        initiated.elapsed()
    );
    ensure!(!w.join("ran").exists(), "nothing ran");
    // Disarmed: every call after this passes through; a call already held ends at its own 2 s bound
    // (the gate is not opened — no reader may exist, and opening a FIFO for writing would then block).
    std::fs::remove_file(&flag).context("disarming the hold")?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j59_a_definition_edited_while_answering_refuses_before_any_effect() -> Result<()> {
    // S1-A5 (Q39, R9): old Answers are never applied to a new file. The file is rewritten
    // while its Input is on screen; the last Answer then refuses before Step 1; history keeps the
    // earlier outcome; a recast reads the new file and runs it.
    let harness = harness!();
    let seen = witness()?;
    let w = seen.path();
    let body = |marker: &str| {
        format!(
            "version = 1\nname = \"Edit\"\n\n\
             [[inputs]]\nid = \"who\"\nlabel = \"Name\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {marker}\"\n",
            marker = text(&w.join(marker)),
        )
    };
    spell_file(&harness, "edit.toml", &body("old-ran"))?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "edit.toml")?;
    harness.wait_for_text(sidebar, "the field", |screen| {
        screen.contains(&label_line("Name", 1, 1))
    })?;
    spell_file(&harness, "edit.toml", &body("new-ran"))?;
    harness.send(sidebar, "Ada")?;
    harness.send(sidebar, "\r")?;
    let refused = harness.wait_for_text(sidebar, "the changed-definition refusal", |screen| {
        flat(screen).contains(per_words(
            "Spell 'Edit' changed while it was being answered — nothing ran",
            "script 'Edit' changed while it was being answered — nothing ran",
        ))
    })?;
    ensure!(
        flat(&refused).contains("edit.toml: its contents are not the ones that were checked"),
        "the Spellbook says what differs: {refused}"
    );
    ensure!(
        !w.join("old-ran").exists() && !w.join("new-ran").exists(),
        "no effect of either definition"
    );
    close_spellbook(&harness, sidebar)?;

    // A recast reads the file afresh and runs the new definition.
    begin(&harness, sidebar, "edit.toml")?;
    answer_text(&harness, sidebar, ("Name", 1, 1), "Ada")?;
    harness.wait_for("the new definition to run", |_| {
        Ok(w.join("new-ran").exists().then_some(()))
    })?;
    ensure!(!w.join("old-ran").exists(), "the old definition never ran");
    Ok(())
}

/// One width of the long-value journey: `cols` columns wide.
fn long_values_at(cols: u16) -> Result<()> {
    let Some(harness) = start(cols)? else {
        return Ok(());
    };
    let project = Project::new(&harness, &format!("j59-long-{cols}"))?;
    let seen = witness()?;
    let w = seen.path();
    let record = w.join("record.sh");
    script(
        &record,
        &format!(
            "printf '%s' \"$AGENTLEMANCER_INPUT_PICK\" > '{}'",
            text(&w.join("picked"))
        ),
    )?;
    let prefix = "a".repeat(100);
    let tabs = "\\t".repeat(200);
    spell_file(
        &harness,
        "long.toml",
        &format!(
            "version = 1\nname = \"Long\"\n\n\
             [[inputs]]\nid = \"pick\"\nlabel = \"Pick\"\nchoices = [\"{prefix}-ALPHA\", \"{prefix}-BRAVO\", \"{tabs}END\"]\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{record}\"\n",
            record = text(&record),
        ),
    )?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    begin(&harness, sidebar, "long.toml")?;
    let first = harness.wait_for_text(sidebar, "the picker", |screen| {
        screen.contains(&label_line("Pick", 1, 1)) && screen.contains(picker_keys(true))
    })?;

    // Options that differ only beyond the visible prefix: the picker rows are cut, the value block
    // shows the whole current value.
    ensure!(
        first.matches("ALPHA").count() == 1 && !first.contains("BRAVO"),
        "only the value block carries the tail of the current value ({cols} columns): {first}"
    );
    ensure!(
        !first.contains("value rows"),
        "a value that fits shows no window note: {first}"
    );
    harness.send(sidebar, "j")?;
    let second = harness.wait_for_text(sidebar, "BRAVO's value block", |screen| {
        screen.contains("BRAVO")
    })?;
    ensure!(
        !second.contains("ALPHA") && second.matches("BRAVO").count() == 1,
        "the block follows the current value ({cols} columns): {second}"
    );

    // A value that needs more than four rows is a window onto the whole of it.
    harness.send(sidebar, "j")?;
    let window = harness.wait_for_text(sidebar, "the first window", |screen| {
        flat(screen).contains("value rows 1-4 of ")
    })?;
    ensure!(
        !window.contains("END"),
        "the end of the value is not in the first window"
    );
    let flat_window = flat(&window);
    let total: usize = flat_window
        .split("value rows 1-4 of ")
        .nth(1)
        .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok())
        .context("the window note names the row count")?;
    ensure!(total > 4, "more rows than the window: {total}");
    let last = format!("value rows {}-{total} of {total}", total - 3);
    for _ in 0..total {
        harness.send(sidebar, "\x1b[6~")?;
        let now = harness.text(sidebar)?;
        if flat(&now).contains(&last) {
            break;
        }
    }
    let end = harness.wait_for_text(sidebar, "the last window", |screen| {
        flat(screen).contains(&last)
    })?;
    ensure!(
        end.contains("END"),
        "the last window shows the end of the value: {end}"
    );
    harness.send(sidebar, "\x1b[5~")?;
    harness.wait_for_text(sidebar, "pgup to move the window back", |screen| {
        !flat(screen).contains(&last)
    })?;

    // Choosing BRAVO records the whole raw value.
    harness.send(sidebar, "k")?;
    harness.wait_for_text(sidebar, "BRAVO current again", |screen| {
        screen.contains("BRAVO") && !screen.contains("value rows")
    })?;
    harness.send(sidebar, "\r")?;
    harness
        .wait_for("the Step to record the pick", |_| {
            Ok(std::fs::read_to_string(w.join("picked")).ok())
        })
        .and_then(|picked| {
            ensure!(
                picked == format!("{prefix}-BRAVO"),
                "the raw value, whole: {picked:?}"
            );
            Ok(())
        })
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j59_long_choice_values_are_inspected_whole_at_40_and_92_columns() -> Result<()> {
    // S1-A8 (Q35, N3): values are inspectable at any width.
    long_values_at(COLS)?;
    long_values_at(40)
}
