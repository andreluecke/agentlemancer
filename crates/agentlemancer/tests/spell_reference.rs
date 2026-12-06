//! Arc 22 slice 2, S2-A7 through the built binary (ADR-0057's slice 2 amendment;
//! G22, Q29, Q31): `gentle spell new` writes the complete, passive,
//! fully commented reference — every field, kind, placeholder, layout and focus rule — and worked examples
//! (a) and (b) that extract into Spell files `gentle spell check` passes; `new` never changes an existing
//! file, also when two race. J63 and J64 cast the extracted examples in a private mux.
//!
//! Hermetic (`support/spell_desk.rs`).

#![cfg(unix)]

#[path = "support/spell_desk.rs"]
mod spell_desk;

use std::fs;

use spell_desk::{Desk, example, must, stderr, stdout};

/// `gentle spell new <name>` in a fresh desk, and the bytes it wrote.
fn reference(desk: &Desk, name: &str) -> String {
    let output = desk.run(&["spell", "new", name]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    must(
        fs::read_to_string(desk.spells().join(format!("{name}.toml"))),
        "the reference",
    )
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one list of every required and every retired spelling of the reference"
)]
fn s2_a7_the_reference_names_every_field_kind_and_placeholder_and_is_passive() {
    // Q31/G22: passive (every line a comment, no active starter), and complete: each kind, each field
    // spelling written as `# <field> = `, each `at` and `direction` value, the
    // placeholders, the Results and the environment names. The untouched file is not yet a Spell.
    let desk = Desk::new();
    let bytes = reference(&desk, "ref");
    assert!(
        bytes.lines().all(|line| line.starts_with('#')),
        "every line is a comment: {bytes}"
    );
    assert!(
        bytes.ends_with('\n') && !bytes.ends_with("\n\n"),
        "one final newline"
    );
    let mut missing = Vec::new();
    for kind in ["worktree.add", "run", "summon", "pane"] {
        let line = format!("# kind = \"{kind}\"");
        if !bytes.lines().any(|found| found.starts_with(&line)) {
            missing.push(line);
        }
    }
    for field in [
        "version",
        "name",
        "key",
        "glyph",
        "id",
        "label",
        "choices",
        "repo",
        "command",
        "cwd",
        "outputs",
        "harness",
        "prompt",
        "at",
        "title",
        "focus",
        "then",
        "anchor",
        "direction",
        "percent",
    ] {
        let line = format!("# {field} = ");
        if !bytes.lines().any(|found| found.starts_with(&line)) {
            missing.push(line);
        }
    }
    for words in [
        "\"tab\"",
        "\"window\"",
        "\"split\"",
        "\"right\", \"down\", \"left\" or \"up\"",
        "10-90",
        "{input.<id>}",
        "{steps.<id>.<result>}",
        "{{  }}",
        "results: path, branch, short",
        "results: pane",
        "AGENTLEMANCER_INPUT_<ID>",
        "AGENTLEMANCER_STEP_<ID>_<RESULT>",
        "AGENTLEMANCER_OUTPUT",
        "the last step with",
        "ψ <short>",
        "# ── Example (a)",
        "# ── Example (b)",
        "never fetches",
        // G22/Q31: the palette states the two-cell slot and the refused kinds (ADR-0058).
        "# ── Palette",
        "drawn in a two-cell slot",
        "as ✧: several emoji joined into one",
        "✧",
        "🚀",
        // a run's output is the transcript's; a pane's stays in its pane.
        "a run's output goes to the transcript",
        "a pane's output stays in its pane",
        // C1/C2 dispositions N1–N4: what a prompt reaches the agent as, and what `check` refuses.
        "a leading / runs that slash command",
        "an @path attaches that file",
        "omp takes / and @ as plain text",
        "for opencode, one that starts with /",
    ] {
        if !bytes.contains(words) {
            missing.push(words.to_owned());
        }
    }
    assert!(
        missing.is_empty(),
        "the reference lacks {missing:#?}:\n{bytes}"
    );
    for retired in [
        "may not hold a '",
        "What a command prints is only the transcript",
        "not drawn by this version",
        "not yet used by this version",
    ] {
        assert!(
            !bytes.contains(retired),
            "the reference no longer says {retired:?}: {bytes}"
        );
    }

    let path = desk.spells().join("ref.toml");
    let checked = desk.run(&["spell", "check", &path.to_string_lossy()]);
    assert_eq!(checked.status.code(), Some(1));
    assert!(
        stdout(&checked).contains("version is missing"),
        "the untouched reference is not yet a Spell: {}",
        stdout(&checked)
    );
    desk.assert_nothing_ran("spell new");
}

#[test]
fn s2b_op13_the_then_comment_states_that_a_ctrl_c_in_the_login_startup_ends_the_pane() {
    // OP-13 (ADR-0057's slice 2b amendment; the desk's C4): the measured limit of the Kept shell, in
    // the operator's approved words, inside the `pane` step's `then` comment — its field line and the continuation
    // lines under it — wherever those lines wrap; the comment still says the pane stays open as the login shell.
    let desk = Desk::new();
    let bytes = reference(&desk, "ref");
    let mut lines = bytes
        .lines()
        .skip_while(|line| !line.starts_with("# then = \"close\""));
    let Some(field) = lines.next() else {
        panic!("the reference has a `# then = \"close\"` line:\n{bytes}");
    };
    let indent = format!("#{}", " ".repeat(20));
    let comment = std::iter::once(field.trim_start_matches("# then = \"close\""))
        .chain(
            lines
                .take_while(|line| line.starts_with(&indent))
                .map(|line| line.trim_start_matches('#')),
        )
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    for words in [
        "A Ctrl-C while your login shell is still starting ends the pane before its command runs.",
        "without it the pane stays open as your login shell",
    ] {
        assert!(
            comment.contains(words),
            "the `then` comment says {words:?}: {comment:?}"
        );
    }
}

#[test]
fn s2_a7_both_examples_extract_and_check_clean() {
    // Each example, extracted, is a Spell file `check` passes silently with no context; (a) opens an
    // agent tab and a split pane, (b) adds the user's lookup `run` and a prompt — the shapes J63 and J64 cast.
    let desk = Desk::new();
    let bytes = reference(&desk, "examples");
    for (heading, needs) in [
        (
            "# ── Example (a)",
            &[
                "kind = \"worktree.add\"",
                "kind = \"summon\"",
                "kind = \"pane\"",
                "at = \"split\"",
                "anchor = \"agent\"",
            ][..],
        ),
        (
            "# ── Example (b)",
            &[
                "kind = \"run\"",
                "outputs = [\"branch\"]",
                "name = \"{steps.lookup.branch}\"",
                "prompt = ",
                "kind = \"pane\"",
            ][..],
        ),
    ] {
        let spell = example(&bytes, heading);
        for need in needs {
            assert!(spell.contains(need), "{heading} holds {need}: {spell}");
        }
        let name = if heading.ends_with("(a)") {
            "a.toml"
        } else {
            "b.toml"
        };
        let (output, _) = desk.check(name, &spell);
        assert_eq!(
            (output.status.code(), stdout(&output), stderr(&output)),
            (Some(0), String::new(), String::new()),
            "{heading} extracted checks clean:\n{spell}"
        );
    }
    desk.assert_nothing_ran("check of the extracted examples");
}

#[test]
fn s2_a7_racing_new_writes_one_file_and_never_changes_it() {
    // S2-A7 "repeated/racing new never changes existing bytes": two `new` at once — one writes, one
    // refuses; a third refuses; the bytes are the complete reference throughout.
    let desk = Desk::new();
    let spawn = || {
        must(
            desk.command(desk.root(), &["spell", "new", "race"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn(),
            "a racing new",
        )
    };
    let (first, second) = (spawn(), spawn());
    let outputs = [
        must(first.wait_with_output(), "the first new"),
        must(second.wait_with_output(), "the second new"),
    ];
    let mut codes: Vec<Option<i32>> = outputs.iter().map(|output| output.status.code()).collect();
    codes.sort_unstable();
    assert_eq!(codes, [Some(0), Some(1)], "one writes, one refuses");
    let path = desk.spells().join("race.toml");
    let bytes = must(fs::read(&path), "the raced file");
    assert!(
        String::from_utf8_lossy(&bytes).contains("# kind = \"pane\""),
        "the raced file is the complete reference"
    );
    let again = desk.run(&["spell", "new", "race"]);
    assert_eq!(again.status.code(), Some(1), "{}", stderr(&again));
    assert!(
        stderr(&again).contains("already exists — nothing was written"),
        "{}",
        stderr(&again)
    );
    assert_eq!(must(fs::read(&path), "unchanged"), bytes);
}
