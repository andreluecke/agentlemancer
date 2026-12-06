//! Arc 22 slice 2, the fixed gate of S2's fields through the built binary (ADR-0057's slice 2 amendment;
//! S2-A2's check half, G6, G10, G12, G13):
//! every invalid layout, `then`, `focus`, `title` and `prompt` value is one finding at its actual line, `check`
//! exits 1 and nothing runs; a Spell file using every S2 field correctly checks silently — so `pane` steps and
//! the S2 `summon` fields are runnable, never "cannot run in this version".
//!
//! Hermetic (`support/spell_desk.rs`).

#![cfg(unix)]

#[path = "support/spell_desk.rs"]
mod spell_desk;

use spell_desk::{Desk, line_of, stderr, stdout, steps_line};

/// A summon in a new tab and a pane split right of it — the shape every case below breaks once.
fn base(summon_extra: &str, pane_extra: &str) -> String {
    format!(
        "version = 1\nname = \"Layout\"\n\n\
         [[steps]]\nkind = \"summon\"\nid = \"agent\"\nharness = \"claude\"\ncwd = \"/tmp\"\nat = \"tab\"\n{summon_extra}\n\
         [[steps]]\nkind = \"pane\"\nid = \"build\"\ncommand = \"make build\"\ncwd = \"/tmp\"\nat = \"split\"\nanchor = \"agent\"\ndirection = \"right\"\n{pane_extra}"
    )
}

struct Case {
    name: &'static str,
    body: String,
    /// The line the finding must name.
    line: usize,
    words: &'static str,
}

fn case(name: &'static str, body: String, needle: &str, words: &'static str) -> Case {
    let line = line_of(&body, needle);
    Case {
        name,
        body,
        line,
        words,
    }
}

#[expect(clippy::too_many_lines, reason = "one entry per finding")]
fn cases() -> Vec<Case> {
    let mut cases = vec![
        case(
            "bad-at",
            base("", "").replacen("at = \"tab\"", "at = \"pain\"", 1),
            "at = \"pain\"",
            "`at` must be \"tab\", \"window\" or \"split\", not \"pain\"",
        ),
        case(
            "bad-direction",
            base("", "").replace("direction = \"right\"", "direction = \"north\""),
            "direction = \"north\"",
            "`direction` must be \"right\", \"down\", \"left\" or \"up\", not \"north\"",
        ),
        case(
            "percent-high",
            base("", "percent = 95\n"),
            "percent = 95",
            "`percent` must be from 10 to 90, not 95",
        ),
        case(
            "percent-low",
            base("", "percent = 9\n"),
            "percent = 9",
            "`percent` must be from 10 to 90, not 9",
        ),
        case(
            "split-field-on-a-tab",
            base("direction = \"right\"\n", ""),
            "direction = \"right\"",
            "`direction` needs at = \"split\"",
        ),
        case(
            "percent-on-a-tab",
            base("percent = 40\n", ""),
            "percent = 40",
            "`percent` needs at = \"split\"",
        ),
        case(
            "title-on-a-split",
            base("", "title = \"Build\"\n"),
            "title = \"Build\"",
            "`title` needs at = \"tab\" or \"window\"",
        ),
        case(
            "anchor-names-no-step",
            base("", "").replace("anchor = \"agent\"", "anchor = \"nope\""),
            "anchor = \"nope\"",
            "`anchor` \"nope\" names no step",
        ),
        case(
            "anchor-is-this-step",
            base("", "").replace("anchor = \"agent\"", "anchor = \"build\""),
            "anchor = \"build\"",
            "`anchor` \"build\" is this step",
        ),
        case(
            "bad-then",
            base("", "then = \"keep\"\n"),
            "then = \"keep\"",
            "`then` must be \"close\", not \"keep\"",
        ),
        case(
            "focus-false",
            base("focus = false\n", ""),
            "focus = false",
            "`focus` is false",
        ),
        case(
            "title-too-long",
            base(&format!("title = \"{}\"\n", "t".repeat(65)), ""),
            "title = ",
            "`title` is longer than 64 characters",
        ),
        case(
            "title-control",
            base("title = \"a\\u0007b\"\n", ""),
            "title = ",
            "`title` holds a control character",
        ),
        case(
            "prompt-empty",
            base("prompt = \"\"\n", ""),
            "prompt = ",
            "`prompt` is empty",
        ),
    ];
    let later = "version = 1\nname = \"Later\"\n\n\
         [[steps]]\nkind = \"pane\"\ncommand = \"true\"\nat = \"split\"\nanchor = \"after\"\ndirection = \"down\"\n\n\
         [[steps]]\nkind = \"pane\"\nid = \"after\"\ncommand = \"true\"\nat = \"tab\"\n"
        .to_owned();
    cases.push(case(
        "anchor-is-a-later-step",
        later,
        "anchor = \"after\"",
        "`anchor` \"after\" is a later step",
    ));
    let no_pane = "version = 1\nname = \"NoPane\"\n\n\
         [[steps]]\nkind = \"run\"\nid = \"lookup\"\ncommand = \"true\"\n\n\
         [[steps]]\nkind = \"pane\"\ncommand = \"true\"\nat = \"split\"\nanchor = \"lookup\"\ndirection = \"up\"\n"
        .to_owned();
    cases.push(case(
        "anchor-opens-no-pane",
        no_pane,
        "anchor = \"lookup\"",
        "`anchor` \"lookup\" is a run step, which opens no pane",
    ));
    // F10 sits at the `[[steps]]` line (S1's rule).
    let no_at = "version = 1\nname = \"NoAt\"\n\n[[steps]]\nkind = \"pane\"\ncommand = \"true\"\n"
        .to_owned();
    cases.push(Case {
        name: "pane-without-at",
        line: steps_line(&no_at, 1),
        body: no_at,
        words: "step 1 (pane) needs `at`",
    });
    let no_direction = base("", "").replace("direction = \"right\"\n", "");
    cases.push(Case {
        name: "split-without-direction",
        line: steps_line(&no_direction, 2),
        body: no_direction,
        words: "step 2 (pane) needs `direction`",
    });
    let no_anchor = base("", "").replace("anchor = \"agent\"\n", "");
    cases.push(Case {
        name: "split-without-anchor",
        line: steps_line(&no_anchor, 2),
        body: no_anchor,
        words: "step 2 (pane) needs `anchor`",
    });
    cases
}

#[test]
fn s2_every_layout_finding_names_its_line_and_nothing_runs() {
    // S2-A2's check half: each defect is a finding at its actual line, check exits 1,
    // and nothing is executed, written or asked of WezTerm.
    let desk = Desk::new();
    let mut failures = Vec::new();
    for case in cases() {
        let (output, shown) = desk.check(&format!("{}.toml", case.name), &case.body);
        let printed = stdout(&output);
        let prefix = format!("{shown}:{}: ", case.line);
        let found = printed
            .lines()
            .any(|line| line.starts_with(&prefix) && line.contains(case.words));
        let retired = printed.contains("cannot run in this version");
        if output.status.code() != Some(1) || !found || retired || !stderr(&output).is_empty() {
            failures.push(format!(
                "{}: exit {:?}, expected a line starting {prefix:?} with {:?}; stdout {printed:?}; stderr {:?}",
                case.name,
                output.status.code(),
                case.words,
                stderr(&output)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    desk.assert_nothing_ran("check of broken layouts");
}

#[test]
fn s2_a_complete_layout_spell_checks_clean() {
    // Every field, each value at its bounds: tab, window and split; the four directions; percent 10
    // and 90; then = "close"; focus = true; a title from an Input; a prompt with placeholders, a quote,
    // `$` and `;` on each Harness through choices. `check` is silent and exits 0; doctor calls it castable.
    let desk = Desk::new();
    let body = "version = 1\nname = \"Everything\"\n\n\
        [[inputs]]\nid = \"who\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"opencode\", \"omp\"]\n\n\
        [[inputs]]\nid = \"label\"\nlabel = \"Tab title\"\n\n\
        [[steps]]\nkind = \"summon\"\nid = \"agent\"\nharness = \"{input.who}\"\ncwd = \"/tmp\"\nat = \"tab\"\ntitle = \"{input.label}\"\n\
        prompt = \"/pr-walkthrough {input.label} — it's $HOME; {{literal}}\"\n\n\
        [[steps]]\nkind = \"pane\"\nid = \"right\"\ncommand = \"make build\"\ncwd = \"/tmp\"\nat = \"split\"\nanchor = \"agent\"\ndirection = \"right\"\npercent = 10\n\n\
        [[steps]]\nkind = \"pane\"\nid = \"down\"\ncommand = \"echo 'down'\"\nat = \"split\"\nanchor = \"right\"\ndirection = \"down\"\npercent = 90\nthen = \"close\"\n\n\
        [[steps]]\nkind = \"pane\"\nid = \"left\"\ncommand = \"true\"\nat = \"split\"\nanchor = \"agent\"\ndirection = \"left\"\n\n\
        [[steps]]\nkind = \"pane\"\ncommand = \"true\"\nat = \"split\"\nanchor = \"left\"\ndirection = \"up\"\nfocus = true\n\n\
        [[steps]]\nkind = \"pane\"\ncommand = \"true\"\nat = \"window\"\ntitle = \"Logs\"\n\n\
        [[steps]]\nkind = \"summon\"\nharness = \"omp\"\ncwd = \"/tmp\"\nprompt = \"hello\"\n\n\
        [[steps]]\nkind = \"summon\"\nharness = \"opencode\"\ncwd = \"/tmp\"\nat = \"split\"\nanchor = \"agent\"\ndirection = \"down\"\nfocus = true\n";
    let (output, _) = desk.check("everything.toml", body);
    assert_eq!(
        (output.status.code(), stdout(&output), stderr(&output)),
        (Some(0), String::new(), String::new()),
        "{body}"
    );
    desk.assert_nothing_ran("check of a complete layout");
    desk.file(&desk.spells(), "everything.toml", body);
    let doctor = stdout(&desk.run(&["doctor"]));
    assert!(
        doctor.lines().any(|line| line
            == "Spell: everything.toml (Everything) — castable, no key, glyph ✧ (none set), 8 steps, takes 2 inputs"),
        "doctor calls it castable: {doctor}"
    );
    assert!(!desk.marker().exists(), "doctor executed nothing");
}

/// The 21 command names of Claude Code 2.1.312's `claude --help` "Commands:" section (C1, N1).
const CLAUDE_COMMANDS: [&str; 21] = [
    "agents",
    "attach",
    "auth",
    "auto-mode",
    "doctor",
    "gateway",
    "import",
    "install",
    "logs",
    "mcp",
    "plugin",
    "plugins",
    "purge",
    "respawn",
    "rm",
    "setup-token",
    "stop",
    "kill",
    "ultrareview",
    "update",
    "upgrade",
];

/// A choices Input `id` offering `list`, as the TOML block that precedes the steps.
fn choices(id: &str, list: &[&str]) -> String {
    let quoted: Vec<String> = list.iter().map(|choice| format!("\"{choice}\"")).collect();
    format!(
        "[[inputs]]\nid = \"{id}\"\nlabel = \"{id}\"\nchoices = [{}]\n\n",
        quoted.join(", ")
    )
}

/// One `summon` whose prompt is a TOML literal string (a newline and `{input.x}` pass through).
fn ask(inputs: &str, harness: &str, prompt: &str) -> String {
    format!(
        "version = 1\nname = \"Ask\"\n\n{inputs}[[steps]]\nkind = \"summon\"\nharness = \"{harness}\"\ncwd = \"/tmp\"\nprompt = '''{prompt}'''\n"
    )
}

fn command_words(harness: &str, name: &str) -> String {
    format!(
        "`prompt` \"{name}\" is the name of a {harness} command, which {harness} would run instead of starting a session"
    )
}

fn slash_words(harness: &str) -> String {
    format!(
        "`prompt` starts with \"/\", which {harness} leaves in its input box without sending it"
    )
}

const COMMAND_REMEDY: &str = "write more than that name, or remove prompt";
const SLASH_REMEDY: &str = "start the prompt with other text, or remove prompt";

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One judging table over every measured prompt, judged by one closure; splitting it would repeat the closure."
)]
fn s2_a5_a_prompt_a_harness_cannot_start_with_is_a_finding_at_the_fixed_gate() {
    // OP-2/OP-3, F64: C1 measured that Claude Code runs a prompt that is exactly one of
    // its command names (even after `--`) and that opencode leaves a prompt starting with `/` unsent. Each is
    // one located finding at the prompt's line, check exits 1, and nothing runs. Everything C1 measured as
    // literal — the neighbours below — is not refused, and a text-fed prompt waits for the answered gate.
    let desk = Desk::new();
    let mut failures = Vec::new();
    let mut n = 0;
    let mut judge = |inputs: &str,
                     harness: &str,
                     prompt: &str,
                     found: Option<String>,
                     needle: &str| {
        n += 1;
        let body = ask(inputs, harness, prompt);
        let (output, shown) = desk.check(&format!("prompt-{n}.toml"), &body);
        let printed = stdout(&output);
        let ok = match &found {
            Some(words) => {
                let line = format!("{shown}:{}: {words}", line_of(&body, needle));
                output.status.code() == Some(1)
                    && printed.lines().count() == 1
                    && printed.lines().any(|found| found == line)
            }
            None => output.status.code() == Some(0) && printed.is_empty(),
        };
        if !ok || !stderr(&output).is_empty() {
            failures.push(format!(
                "{harness} {prompt:?}: exit {:?}, expected {found:?}; stdout {printed:?}; stderr {:?}",
                output.status.code(),
                stderr(&output)
            ));
        }
    };

    for name in CLAUDE_COMMANDS {
        let words = format!("{} — {COMMAND_REMEDY}", command_words("claude", name));
        judge("", "claude", name, Some(words), "prompt = ");
    }
    // The whole prompt is matched: a message that begins with a name is literal (C1, N1), as is everything
    // C1 measured as a literal first message (leading dash, `@`, a leading `/` for claude, a newline).
    for prompt in [
        "update please",
        "mcp list",
        "-x",
        "--version",
        "--print this sentence please",
        "/help",
        "@notes.txt summarize this file",
        "Fix the bug",
        "line one\nline two",
    ] {
        judge("", "claude", prompt, None, "prompt = ");
    }
    for prompt in ["/help", "/"] {
        let words = format!("{} — {SLASH_REMEDY}", slash_words("opencode"));
        judge("", "opencode", prompt, Some(words), "prompt = ");
    }
    for prompt in [
        "help/",
        "-x",
        "update",
        "@notes.txt x",
        "--session ses_abc explain",
        "mcp",
    ] {
        judge("", "opencode", prompt, None, "prompt = ");
    }
    for prompt in [
        "update",
        "commit",
        "/help",
        "@notes.txt x",
        "-x",
        "--version",
    ] {
        judge("", "omp", prompt, None, "prompt = ");
    }

    // Choices: the pair is judged for every combination; the finding names the choices that make it.
    let who = choices("who", &["claude", "opencode", "omp"]);
    judge(
        &who,
        "{input.who}",
        "/help",
        Some(format!(
            "{} (choice 2 of input who) — {SLASH_REMEDY}",
            slash_words("opencode")
        )),
        "prompt = ",
    );
    let asked = choices("p", &["fine", "update"]);
    judge(
        &asked,
        "claude",
        "{input.p}",
        Some(format!(
            "{} (choice 2 of input p) — {COMMAND_REMEDY}",
            command_words("claude", "update")
        )),
        "prompt = ",
    );
    let both = format!(
        "{}{}",
        choices("who", &["claude", "opencode"]),
        choices("p", &["hello", "/go"])
    );
    judge(
        &both,
        "{input.who}",
        "{input.p}",
        Some(format!(
            "{} (choice 2 of input who and choice 2 of input p) — {SLASH_REMEDY}",
            slash_words("opencode")
        )),
        "prompt = ",
    );
    // A text-fed prompt is not decidable here: the answered gate judges it (J64).
    judge(&asked, "opencode", "{input.p}", None, "prompt = ");
    let text = "[[inputs]]\nid = \"q\"\nlabel = \"Question\"\n\n";
    judge(text, "claude", "{input.q}", None, "prompt = ");
    // A Harness that is not one is F24 alone: the pair is not judged and nothing is stacked.
    judge(
        "",
        "emacs",
        "update",
        Some("\"emacs\" is not a Harness — use claude, opencode or omp".to_owned()),
        "harness = ",
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    desk.assert_nothing_ran("check of prompts a Harness cannot start with");
}
