//! **J45 — the Spell's input** (Arc 19 slice 4, `ADR-0045`; A7–A10; rulings L12, L18).
//!
//! A real agentlemancer in a private mux window [`COLS`] wide, its Spellbook over real Spells in the
//! sandbox's config dir. Through the real Spellbook:
//! - a Spell whose header reads `# agentlemancer: input "Ticket or URL"` is listed with its label;
//!   `enter` opens a field labelled with it and runs nothing; `esc` goes back and runs nothing;
//!   `enter`, a line and `enter` cast it, and the Spell — which runs `gentle worktree add
//!   "$AGENTLEMANCER_INPUT"` in a real repository — receives the line and creates the worktree (A7, A10);
//! - a Spell without the header casts in one key, and its environment holds no `AGENTLEMANCER_INPUT`
//!   even though agentlemancer's own environment has one (A8);
//! - a malformed header is a diagnostic on the Spell's row, never a cast; a label holding ESC and
//!   U+202E and a typed U+202E are drawn inert, and the Spell receives the characters as typed (A9).
//!
//! Every witness a Spell writes lives outside the spells folder (J15's lesson: a file there is a
//! Spellbook row). `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, window_cols_lua};
use anyhow::{Context as _, Result, bail, ensure};

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// M at the list's cap: the Spellbook's rows and the field fit unwrapped.
const COLS: u16 = 92;

/// The Spellbook list's own key row (J15's `SPELLBOOK_LIST_KEYS`).
const LIST_KEYS: &str = "enter choose  esc close";

/// The input field's key row.
fn field_keys() -> &'static str {
    agentlemancer_e2e::per_words("enter cast  esc back", "enter send  esc back")
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A path quoted for `sh`.
fn quoted(path: &Path) -> String {
    format!("'{}'", text(path).replace('\'', r"'\''"))
}

/// A screen as one line, every run of whitespace one space.
fn flat(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Opens the Spellbook on its list (peeling a retained transcript back, as J15 does).
fn open_list(harness: &Harness, sidebar: u64) -> Result<()> {
    harness.send(sidebar, "S")?;
    let screen = harness.wait_for_text(sidebar, "the Spellbook to open", |screen| {
        screen.contains(LIST_KEYS) || screen.contains("esc back")
    })?;
    if !screen.contains(LIST_KEYS) {
        harness.send(sidebar, "\x1b")?;
        harness.wait_for_text(sidebar, "the Spellbook's list", |screen| {
            screen.contains(LIST_KEYS)
        })?;
    }
    Ok(())
}

/// Moves the Spellbook's selection, one `j` at a time, until the row naming `name` is selected.
fn select_spell(harness: &Harness, sidebar: u64, name: &str) -> Result<String> {
    const MAX_ROWS: usize = 12;
    for _ in 0..MAX_ROWS {
        let screen = harness.sidebar(sidebar)?;
        if let Some((_, line)) = screen.selected_line()
            && line.split_whitespace().any(|word| word == name)
        {
            return Ok(line.to_owned());
        }
        let before = screen.selected_line().map(|(at, _)| at);
        harness.send(sidebar, "j")?;
        harness.wait_for(&format!("j to move toward {name}"), |h| {
            let now = h.sidebar(sidebar)?;
            Ok((now.selected_line().map(|(at, _)| at) != before).then_some(()))
        })?;
    }
    bail!("the Spellbook row {name} was never selected within {MAX_ROWS} rows")
}

/// A temp folder for what the Spells record, outside the spells folder.
fn witness() -> Result<tempfile::TempDir> {
    tempfile::TempDir::new().context("a temp dir for the Spells' witnesses")
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j45_an_input_spell_prompts_with_its_label_and_receives_the_line() -> Result<()> {
    // A7 and A10: L18 (the header comment makes the Spellbook prompt with its label), L12 (the
    // line is `$AGENTLEMANCER_INPUT`; the ticket Spell composes `gentle worktree add`).
    let harness = harness!();
    let sandbox = GitSandbox::new(&harness.work_dir().with_file_name("j45"))?;
    let repo = sandbox.root().join("proj");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    let seen = witness()?;
    let input = seen.path().join("input");
    let printed = seen.path().join("printed");
    harness.write_spell(
        "ticket",
        &format!(
            "#!/bin/sh\n\
             # agentlemancer: input \"Ticket or URL\"\n\
             printf '%s' \"$AGENTLEMANCER_INPUT\" > {input}\n\
             cd {repo} && {ag} worktree add \"$AGENTLEMANCER_INPUT\" > {printed}\n\
             echo ticket-done\n",
            input = quoted(&input),
            repo = quoted(&repo),
            ag = quoted(harness.agentlemancer_bin()),
            printed = quoted(&printed),
        ),
    )?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    open_list(&harness, sidebar)?;
    let row = select_spell(&harness, sidebar, "ticket")?;
    ensure!(
        row.contains("[input: Ticket or URL]"),
        "the Spellbook's row says the Spell takes input, with its label: {row:?}"
    );

    harness.send(sidebar, "\r")?;
    let field = harness.wait_for_text(sidebar, "the field labelled by the header", |screen| {
        screen.contains(field_keys()) && screen.contains("Ticket or URL")
    })?;
    ensure!(!input.exists(), "opening the field ran nothing:\n{field}");

    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "esc back to the list", |screen| {
        screen.contains(LIST_KEYS) && !screen.contains(field_keys())
    })?;
    ensure!(!input.exists(), "esc in the field casts nothing");

    select_spell(&harness, sidebar, "ticket")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the field again", |screen| {
        screen.contains(field_keys())
    })?;
    harness.send(sidebar, "PROJ-123")?;
    harness.wait_for_text(sidebar, "the typed line in the field", |screen| {
        screen.contains("> PROJ-123")
    })?;
    ensure!(!input.exists(), "typing runs nothing");
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the Spell's run", |screen| {
        screen.contains("ticket-done")
    })?;
    let received = std::fs::read_to_string(&input).context("reading what the Spell received")?;
    ensure!(
        received == "PROJ-123",
        "the Spell receives the typed line in AGENTLEMANCER_INPUT: {received:?}"
    );
    let printed =
        std::fs::read_to_string(&printed).context("reading gentle worktree add's path")?;
    let worktree = PathBuf::from(printed.trim());
    ensure!(
        worktree.is_dir(),
        "`gentle worktree add \"$AGENTLEMANCER_INPUT\"` made the worktree it printed: {printed:?}"
    );
    let listing = sandbox.git(&repo, &["worktree", "list", "--porcelain"])?;
    ensure!(
        listing.contains(&format!("worktree {}", text(&worktree))),
        "git lists it: {listing}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j45_a_spell_without_the_header_casts_in_one_key_and_never_receives_agentlemancer_input()
-> Result<()> {
    // A8: L18 ("a Spell without one casts in one key as today"), ADR-0023's closed removal set
    // now holding `AGENTLEMANCER_INPUT`.
    let harness = harness!();
    let seen = witness()?;
    let env = seen.path().join("env");
    harness.write_spell(
        "plain",
        &format!(
            "#!/bin/sh\n/usr/bin/env > {}\necho plain-done\n",
            quoted(&env)
        ),
    )?;

    // agentlemancer itself runs with the input variable in its environment: it may not reach a
    // Spell without the header.
    let bin = text(harness.agentlemancer_bin());
    let sidebar = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[
            "/usr/bin/env",
            "AGENTLEMANCER_INPUT=inherited-from-agentlemancer",
            &bin,
        ],
    )?;
    harness.wait_for_text(sidebar, "agentlemancer's first frame", |screen| {
        screen.contains("q quit")
    })?;
    open_list(&harness, sidebar)?;
    select_spell(&harness, sidebar, "plain")?;
    harness.send(sidebar, "\r")?;
    let screen = harness.wait_for_text(sidebar, "the Spell's run in one key", |screen| {
        screen.contains("plain-done")
    })?;
    ensure!(
        !screen.contains(field_keys()),
        "no field for a Spell without the header:\n{screen}"
    );
    let environment = std::fs::read_to_string(&env).context("reading the Spell's environment")?;
    ensure!(
        environment.lines().any(|line| line.starts_with("PATH=")),
        "control: the witness is the Spell's environment: {environment}"
    );
    ensure!(
        !environment
            .lines()
            .any(|line| line.starts_with("AGENTLEMANCER_INPUT=")),
        "the input variable never reaches a Spell without the header, even one agentlemancer \
         inherited:\n{environment}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j45_a_malformed_header_is_a_diagnostic_and_foreign_text_is_inert() -> Result<()> {
    // A9: the header is read without executing the Spell; a malformed one is a diagnostic on its
    // row, never a cast; the label and the typed line are foreign text drawn inert (ADR-0026),
    // H0, H3.
    let harness = harness!();
    let seen = witness()?;
    let bad_ran = seen.path().join("bad-ran");
    let odd_input = seen.path().join("odd-input");
    harness.write_spell(
        "bad",
        &format!(
            "#!/bin/sh\n# agentlemancer: input Ticket\ntouch {}\n",
            quoted(&bad_ran)
        ),
    )?;
    harness.write_spell(
        "odd",
        &format!(
            "#!/bin/sh\n# agentlemancer: input \"x\u{1b}[31my\u{202e}z\"\nprintf '%s' \"$AGENTLEMANCER_INPUT\" > {}\necho odd-done\n",
            quoted(&odd_input)
        ),
    )?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    open_list(&harness, sidebar)?;
    let row = select_spell(&harness, sidebar, "bad")?;
    ensure!(
        row.contains("[bad header]"),
        "a malformed header is said on the Spell's row: {row:?}"
    );
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the header's diagnostic", |screen| {
        flat(screen).contains("cannot start: line 2 is not")
    })?;
    ensure!(!bad_ran.exists(), "a malformed header is never a cast");

    let row = select_spell(&harness, sidebar, "odd")?;
    ensure!(
        row.contains("[input: x<U+001B>[31my<U+202E>z]"),
        "the label is drawn inert on the row: {row:?}"
    );
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the field, its label inert", |screen| {
        screen.contains(field_keys()) && screen.contains("x<U+001B>[31my<U+202E>z")
    })?;
    harness.send(sidebar, "a\u{202e}b")?;
    let screen = harness.wait_for_text(sidebar, "the typed control drawn inert", |screen| {
        screen.contains("> a<U+202E>b")
    })?;
    ensure!(
        !screen.contains('\u{202e}') && !screen.contains('\u{1b}'),
        "no raw control or bidi character reaches the screen: {screen:?}"
    );
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(sidebar, "the odd Spell's run", |screen| {
        screen.contains("odd-done")
    })?;
    let received =
        std::fs::read_to_string(&odd_input).context("reading what the odd Spell received")?;
    ensure!(
        received == "a\u{202e}b",
        "the Spell receives the characters as typed, not their inert drawing: {received:?}"
    );
    Ok(())
}
