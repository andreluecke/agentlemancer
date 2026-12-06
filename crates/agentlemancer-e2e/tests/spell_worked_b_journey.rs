//! **J64 — worked (b) from the reference, the prompt's bytes and each Harness's prompt form** (Arc 22 slice 2,
//! S2-A4, S2-A5 and S2-A7's casting half; ADR-0057's slice 2 amendment).
//!
//! In a private mux 92 columns wide over the repository `repo`, whose `origin` holds `feature-x` not yet
//! fetched:
//! 1. worked example (b), extracted from the built `gentle spell new` and cast unchanged with `42` typed: the
//!    user's own `~/bin/pr-branch` fetches and writes `branch=feature-x`; the worktree checks out
//!    `origin/feature-x`; agentlemancer's own git calls hold no fetch; the claude stand-in receives
//!    `/pr-walkthrough 42` as one argument; the `hx` stand-in runs on the right in the worktree; the agent is
//!    focused;
//! 2. a prompt holding `'`, `$`, `;`, a backtick, a backslash, quotes and spaces reaches the stand-in as one
//!    argument byte for byte;
//! 3. a lookup that fails, writes nothing or writes an invalid branch stops before any worktree;
//! 4. each Harness chosen through `choices` receives its own form — claude `[--, p]`, opencode `[--prompt=p]`
//!    (one argv word), omp `[--, p]` — and a `summon` without a prompt receives no argument, as Summon does today;
//! 5. C1's supported case set — a leading `-`, flag-shaped prose, an `@path`, a newline, `' $ ;` and backticks —
//!    reaches each Harness as one literal argument (claude and omp `[--, p]`, opencode `[--prompt=p]`);
//! 6. a prompt Claude Code would run as a command (exactly one of its command names) or opencode would leave
//!    unsent (a leading `/`) is refused at the fixed, answered and consumer gates before any effect.
//!
//! C1 (the Harness's own reading of a first message) and C2 (skill dispatch) were captured at the operator's desk;
//! this file pins the argv those captures decided, never a Harness's interpretation of it.
//! `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use std::path::{Path, PathBuf};

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    Project, answer_choice, answer_text, begin, cannot_cast, ensure_no_network_git, flat,
    label_line, listed, real_git, recording_git, script, select_row_containing, sidebar_over,
    spell_file, start_sidebar, start_with_shims, text, transcript_with, wait_footer, witness,
};
use spell_layout::{
    geometry, pane_in, recorded, recorders, recording_hx, reference_example, sh_word, wait_recorded,
};

/// M at the list's cap.
const COLS: u16 = 92;

fn finished(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' finished"),
        &format!("script '{name}' finished"),
    )
    .to_owned()
}

/// `repo` gets an `origin` (a bare clone) holding `feature-x`, which `repo` itself has neither as a local
/// branch nor as a remote-tracking ref: only a fetch brings it.
fn origin_with_feature(project: &Project) -> Result<PathBuf> {
    let origin = project.sandbox.root().join("origin.git");
    project
        .sandbox
        .git(&project.repo, &["checkout", "--quiet", "-b", "feature-x"])?;
    project
        .sandbox
        .commit_file(&project.repo, "feature.txt", "feature\n", "feature")?;
    project
        .sandbox
        .git(&project.repo, &["checkout", "--quiet", "main"])?;
    project.sandbox.git(
        project.sandbox.root(),
        &[
            "clone",
            "--quiet",
            "--bare",
            &text(&project.repo),
            &text(&origin),
        ],
    )?;
    project
        .sandbox
        .git(&project.repo, &["branch", "--quiet", "-D", "feature-x"])?;
    project
        .sandbox
        .git(&project.repo, &["remote", "add", "origin", &text(&origin)])?;
    Ok(origin)
}

/// The user's own lookup, `~/bin/pr-branch`: PR 42 is `feature-x`, fetched by the real git (never the
/// recording one, so agentlemancer's own calls stay apart); 1 fails, 2 writes nothing, 3 writes `bad..x`.
fn pr_branch(home: &Path, repo: &Path) -> Result<()> {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).context("~/bin")?;
    let path = bin.join("pr-branch");
    agentlemancer_testkit::write_executable(
        &path,
        &format!(
            "#!/bin/sh\nset -e\ncd {repo}\ncase \"$1\" in\n\
             42) {git} fetch --quiet origin feature-x; printf 'branch=%s\\n' feature-x >> \"$AGENTLEMANCER_OUTPUT\";;\n\
             1) echo 'no such pull request' >&2; exit 1;;\n\
             2) ;;\n\
             3) printf 'branch=%s\\n' 'bad..x' >> \"$AGENTLEMANCER_OUTPUT\";;\n\
             esac\n",
            repo = sh_word(&text(repo)),
            git = sh_word(&text(&real_git()?)),
        ),
    )
    .context("writing ~/bin/pr-branch")
}

/// A started Harness with a recording `git`, a recording `hx`, the recording stand-ins, `repo` with its
/// `origin`, the user's `~/bin/pr-branch`, and the sidebar on `repo`'s header.
struct Rig {
    harness: agentlemancer_e2e::Harness,
    shims: tempfile::TempDir,
    seen: tempfile::TempDir,
    project: Project,
    sidebar: u64,
}

fn rig(tag: &str) -> Result<Option<Rig>> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(None);
    };
    let seen = witness()?;
    recording_git(shims.path(), &seen.path().join("git.log"))?;
    recording_hx(shims.path(), seen.path())?;
    recorders(&harness, &seen.path().join("argv"), "")?;
    let project = Project::new(&harness, tag)?;
    origin_with_feature(&project)?;
    let home = spell_layout::quiet_zsh(&harness)?;
    pr_branch(&home, &project.repo)?;
    let sidebar = sidebar_over(&harness, &project.repo)?;
    select_row_containing(&harness, sidebar, "repo")?;
    Ok(Some(Rig {
        harness,
        shims,
        seen,
        project,
        sidebar,
    }))
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j64_worked_b_from_the_reference_lookup_remote_branch_prompt_and_helix() -> Result<()> {
    let Some(rig) = rig("j64-worked-b")? else {
        return Ok(());
    };
    let (harness, w) = (&rig.harness, rig.seen.path());
    let example = reference_example(harness, "# ── Example (b)", "worked-b.toml")?;
    let name = "Review a pull request";
    ensure!(example.contains(&format!("name = \"{name}\"")), "{example}");
    begin(harness, rig.sidebar, "worked-b.toml")?;
    answer_text(harness, rig.sidebar, ("PR number", 1, 1), "42")?;
    wait_footer(harness, rig.sidebar, "the worked (b) cast", &finished(name))?;

    let worktree = rig.project.sibling("feature-x");
    ensure!(
        rig.project.worktrees()?.contains(&worktree) && rig.project.has_branch("feature-x")?,
        "the worktree checks out feature-x"
    );
    let upstream = rig.project.sandbox.git(
        &worktree,
        &["rev-parse", "--abbrev-ref", "feature-x@{upstream}"],
    )?;
    ensure!(
        upstream.trim() == "origin/feature-x",
        "tracking the fetched branch: {upstream}"
    );
    ensure_no_network_git(&w.join("git.log"))?;

    let calls = wait_recorded(harness, &w.join("argv"), "claude", 1)?;
    ensure!(
        calls.len() == 1 && calls[0][1..] == [b"--".to_vec(), b"/pr-walkthrough 42".to_vec()],
        "the agent's prompt is one argument: {calls:?}"
    );
    let hx = harness.wait_for("hx to run", |_| {
        Ok(std::fs::read_to_string(w.join("hx-called")).ok())
    })?;
    ensure!(
        hx == format!("{}\n.\n", text(&worktree)),
        "hx . in the worktree: {hx:?}"
    );
    let panes: Vec<_> = geometry(harness)?
        .into_iter()
        .filter(|found| found.cwd == worktree)
        .collect();
    ensure!(
        panes.len() == 2,
        "agent and editor in the worktree: {panes:?}"
    );
    let agent = panes
        .iter()
        .find(|found| found.left == 0)
        .context("the agent on the left")?;
    let editor = panes
        .iter()
        .find(|found| found.left > 0)
        .context("hx on the right")?;
    ensure!(
        agent.tab == editor.tab && agent.tab_title == "ψ feature-x",
        "one tab titled ψ feature-x: {panes:?}"
    );
    ensure!(
        harness.text(agent.pane)?.contains("S2-UP-claude"),
        "the left pane is the agent's: {agent:?}"
    );
    ensure!(
        agent.active && !editor.active,
        "the agent is focused: {panes:?}"
    );
    transcript_with(
        harness,
        rig.sidebar,
        &[
            "ran: 1 run lookup",
            "ran: 2 worktree.add wt",
            "ran: 3 summon agent",
            "ran: 4 pane",
            "its prompt (18 characters) was passed on its command line",
        ],
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j64_the_recorder_receives_one_prompt_byte_for_byte() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    recorders(&harness, &w.join("argv"), "")?;
    std::fs::create_dir_all(w.join("agent")).context("the agent's folder")?;
    spell_file(
        &harness,
        "prompt.toml",
        &format!(
            "version = 1\nname = \"Prompt\"\n\n[[inputs]]\nid = \"pr\"\nlabel = \"PR number\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{}\"\nat = \"tab\"\n\
             prompt = '''review {{input.pr}}: it's $HOME; `touch x` \\ \"quoted\"  two spaces'''\n",
            text(&w.join("agent"))
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "prompt.toml")?;
    answer_text(&harness, sidebar, ("PR number", 1, 1), "7 'a' $b;c")?;
    wait_footer(&harness, sidebar, "the prompt cast", &finished("Prompt"))?;
    let calls = wait_recorded(&harness, &w.join("argv"), "claude", 1)?;
    let expected = b"review 7 'a' $b;c: it's $HOME; `touch x` \\ \"quoted\"  two spaces".to_vec();
    ensure!(
        calls.len() == 1 && calls[0][1..] == [b"--".to_vec(), expected.clone()],
        "one argument, byte for byte: {:?} vs {:?}",
        calls
            .iter()
            .map(|call| call
                .iter()
                .map(|word| String::from_utf8_lossy(word).into_owned())
                .collect::<Vec<_>>())
            .collect::<Vec<_>>(),
        String::from_utf8_lossy(&expected)
    );
    ensure!(
        !w.join("agent").join("x").exists(),
        "nothing in the prompt was evaluated"
    );
    let _ = pane_in(&harness, &w.join("agent"))?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j64_a_failed_absent_or_invalid_lookup_stops_before_the_worktree() -> Result<()> {
    let Some(rig) = rig("j64-lookup")? else {
        return Ok(());
    };
    let harness = &rig.harness;
    reference_example(harness, "# ── Example (b)", "worked-b.toml")?;
    let before = rig.project.worktrees()?;
    let panes_before = geometry(harness)?.len();
    for (answer, says) in [
        ("1", "step 1/4 run lookup: failed — exited with status 1"),
        (
            "2",
            "uses `{steps.lookup.branch}`, which step lookup did not produce",
        ),
        ("3", "\"bad..x\" is not a valid branch name"),
    ] {
        select_row_containing(harness, rig.sidebar, "repo")?;
        begin(harness, rig.sidebar, "worked-b.toml")?;
        answer_text(harness, rig.sidebar, ("PR number", 1, 1), answer)?;
        transcript_with(
            harness,
            rig.sidebar,
            &[says, "skipped: 3 summon agent", "skipped: 4 pane"],
        )?;
        spell_cast::close_spellbook(harness, rig.sidebar)?;
        ensure!(
            rig.project.worktrees()? == before,
            "lookup {answer}: no worktree was made"
        );
        ensure!(
            geometry(harness)?.len() == panes_before,
            "lookup {answer}: no pane was opened"
        );
    }
    ensure!(
        recorded(&rig.seen.path().join("argv"), "claude")?.is_empty(),
        "no agent was summoned"
    );
    let _ = &rig.shims;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j64_each_harness_takes_its_prompt_form_and_no_prompt_is_unchanged() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let argv = w.join("argv");
    recorders(&harness, &argv, "")?;
    std::fs::create_dir_all(w.join("agents")).context("the agents' folder")?;
    spell_file(
        &harness,
        "forms.toml",
        &format!(
            "version = 1\nname = \"Forms\"\n\n[[inputs]]\nid = \"who\"\nlabel = \"Agent\"\nchoices = [\"claude\", \"opencode\", \"omp\"]\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.who}}\"\ncwd = \"{dir}\"\nat = \"tab\"\nprompt = \"hello there\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{{input.who}}\"\ncwd = \"{dir}\"\nat = \"tab\"\n",
            dir = text(&w.join("agents"))
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    for (downs, kind, form) in [
        (0, "claude", vec![b"--".to_vec(), b"hello there".to_vec()]),
        (1, "opencode", vec![b"--prompt=hello there".to_vec()]),
        (2, "omp", vec![b"--".to_vec(), b"hello there".to_vec()]),
    ] {
        begin(&harness, sidebar, "forms.toml")?;
        answer_choice(&harness, sidebar, ("Agent", 1, 1), downs)?;
        wait_footer(
            &harness,
            sidebar,
            &format!("the {kind} cast"),
            &finished("Forms"),
        )?;
        let mut calls: Vec<Vec<Vec<u8>>> = wait_recorded(&harness, &argv, kind, 2)?
            .into_iter()
            .map(|call| call[1..].to_vec())
            .collect();
        calls.sort();
        let mut expected = vec![Vec::new(), form];
        expected.sort();
        ensure!(
            calls == expected,
            "{kind}: its prompt form and an unchanged no-prompt summon: {calls:?}"
        );
        spell_cast::close_spellbook(&harness, sidebar)?;
    }
    Ok(())
}

/// The argument words C1 measured as the supported form of `prompt` for `kind` (after the Harness's own word).
fn form(kind: &str, prompt: &str) -> Vec<Vec<u8>> {
    if kind == "opencode" {
        vec![format!("--prompt={prompt}").into_bytes()]
    } else {
        vec![b"--".to_vec(), prompt.as_bytes().to_vec()]
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j64_a_leading_dash_flag_shaped_or_at_prompt_reaches_each_harness_literally() -> Result<()> {
    // OP-1: C1's supported case set — a leading dash, flag-shaped prose, an `@path`, a newline,
    // `' $ ;` and backticks, and two prompts that merely begin with a Claude Code command name — each one
    // argument, in each Harness's own form, with `--` the last word before the prompt (claude, omp) or the
    // prompt inside `--prompt=` (opencode). `/help` and `commit` are literal for claude and omp (never for
    // opencode, which refuses a leading `/`: J64's refusal test). Nothing in a prompt is evaluated.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let argv = w.join("argv");
    recorders(&harness, &argv, "")?;
    std::fs::create_dir_all(w.join("agents")).context("the agents' folder")?;
    let common = [
        "-x",
        "--version",
        "--print this sentence please",
        "--mode=rpc explain",
        "--no-session explain",
        "--resume 8b3f1a2e-0000-4000-8000-000000000000",
        "--session ses_abc",
        "--continue explain",
        "line one\nline two",
        "it's $HOME; `touch x` \\ two  spaces",
        "@notes.txt summarize this file",
        "update please",
        "mcp list",
    ];
    let cases: [(&str, &[&str]); 3] = [
        ("claude", &["/help"]),
        ("opencode", &[]),
        ("omp", &["/help", "commit"]),
    ];
    let mut wanted = Vec::new();
    for (kind, extra) in cases {
        let prompts: Vec<&str> = common
            .iter()
            .copied()
            .chain(extra.iter().copied())
            .collect();
        let steps = prompts.iter().fold(String::new(), |mut steps, prompt| {
            use std::fmt::Write as _;
            let _ = write!(
                steps,
                "[[steps]]\nkind = \"summon\"\nharness = \"{kind}\"\ncwd = \"{}\"\nat = \"tab\"\nprompt = '''{prompt}'''\n\n",
                text(&w.join("agents"))
            );
            steps
        });
        spell_file(
            &harness,
            &format!("{kind}-literal.toml"),
            &format!("version = 1\nname = \"Literal {kind}\"\n\n{steps}"),
        )?;
        wanted.push((kind, prompts));
    }
    let sidebar = start_sidebar(&harness)?;
    for (kind, prompts) in wanted {
        begin(&harness, sidebar, &format!("{kind}-literal.toml"))?;
        wait_footer(
            &harness,
            sidebar,
            &format!("the {kind} literal cast"),
            &finished(&format!("Literal {kind}")),
        )?;
        let mut got: Vec<Vec<Vec<u8>>> = wait_recorded(&harness, &argv, kind, prompts.len())?
            .into_iter()
            .map(|call| call[1..].to_vec())
            .collect();
        got.sort();
        let mut want: Vec<Vec<Vec<u8>>> = prompts.iter().map(|prompt| form(kind, prompt)).collect();
        want.sort();
        ensure!(
            got == want,
            "{kind}: every prompt is one literal argument in its Harness's form:\n got {:?}\nwant {:?}",
            got.iter()
                .map(|words| words
                    .iter()
                    .map(|word| String::from_utf8_lossy(word).into_owned())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            want.iter()
                .map(|words| words
                    .iter()
                    .map(|word| String::from_utf8_lossy(word).into_owned())
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
        spell_cast::close_spellbook(&harness, sidebar)?;
    }
    ensure!(
        !w.join("agents").join("x").exists(),
        "nothing in a prompt was evaluated"
    );
    Ok(())
}

/// The 1-based line of the first line of `body` holding `needle`.
fn line_no(body: &str, needle: &str) -> usize {
    body.lines()
        .position(|line| line.contains(needle))
        .map_or(0, |at| at + 1)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(clippy::too_many_lines, reason = "three gates, each with its witness")]
fn j64_a_prompt_a_harness_cannot_start_with_is_refused_at_every_gate_before_any_effect()
-> Result<()> {
    // OP-2, OP-3, F64: a Claude Code prompt that IS one of its command names and an
    // opencode prompt that starts with `/` are refused where the value is known — the fixed gate (no input
    // asked), the answered gate (after the last Answer) and the consumer (a produced prompt) — with the
    // complete located Finding; at the first two no earlier Step ran, at the third the earlier Step is said
    // to have run. A prompt that merely begins with a command name is cast.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let argv = w.join("argv");
    recorders(&harness, &argv, "")?;
    std::fs::create_dir_all(w.join("agent")).context("the agent's folder")?;
    let dir = text(&w.join("agent"));
    let command = |name: &str| {
        format!(
            "`prompt` \"{name}\" is the name of a claude command, which claude would run instead of starting a session — write more than that name, or remove prompt"
        )
    };
    let slash = "`prompt` starts with \"/\", which opencode leaves in its input box without sending it — start the prompt with other text, or remove prompt";
    let answered = |name: &str, harness: &str, marker: &str| {
        format!(
            "version = 1\nname = \"{name}\"\n\n[[inputs]]\nid = \"q\"\nlabel = \"Question\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {}\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"{harness}\"\ncwd = \"{dir}\"\nprompt = \"{{input.q}}\"\n",
            text(&w.join(marker))
        )
    };
    let fixed = format!(
        "version = 1\nname = \"Fixed\"\n\n[[inputs]]\nid = \"note\"\nlabel = \"Note\"\n\n\
         [[steps]]\nkind = \"run\"\ncommand = \"touch {}\"\n\n\
         [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{dir}\"\nprompt = \"update\"\n\n\
         [[steps]]\nkind = \"summon\"\nharness = \"opencode\"\ncwd = \"{dir}\"\nprompt = \"/help\"\n",
        text(&w.join("fixed-ran"))
    );
    spell_file(&harness, "fixed.toml", &fixed)?;
    spell_file(
        &harness,
        "answered.toml",
        &answered("Answered", "claude", "answered-ran"),
    )?;
    spell_file(
        &harness,
        "answered-oc.toml",
        &answered("AnsweredOc", "opencode", "oc-ran"),
    )?;
    let prompt_line = line_no(&answered("Answered", "claude", "answered-ran"), "prompt = ");
    let produce = w.join("produce.sh");
    script(
        &produce,
        &format!(
            "touch '{}'\nprintf 'p=update\\n' >> \"$AGENTLEMANCER_OUTPUT\"",
            text(&w.join("produced-ran"))
        ),
    )?;
    let produced = format!(
        "version = 1\nname = \"Produced\"\n\n\
         [[steps]]\nkind = \"run\"\nid = \"pick\"\ncommand = \"{}\"\noutputs = [\"p\"]\n\n\
         [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{dir}\"\nprompt = \"{{steps.pick.p}}\"\n\n\
         [[steps]]\nkind = \"run\"\ncommand = \"touch {}\"\n",
        text(&produce),
        text(&w.join("produced-third"))
    );
    spell_file(&harness, "produced.toml", &produced)?;
    let sidebar = start_sidebar(&harness)?;
    let panes = listed(&harness)?.len();

    // The fixed gate: before any input is asked, every finding at its prompt's line, nothing run.
    begin(&harness, sidebar, "fixed.toml")?;
    let refused = harness.wait_for_text(sidebar, "the fixed refusal", |screen| {
        flat(screen).contains(cannot_cast()) && flat(screen).contains(&command("update"))
    })?;
    let joined = flat(&refused);
    ensure!(
        !refused.contains(&label_line("Note", 1, 1)),
        "no input was asked: {refused}"
    );
    ensure!(
        joined.contains(&format!(
            "fixed.toml:{}: {}",
            line_no(&fixed, "prompt = \"update\""),
            command("update")
        )) && joined.contains(&format!(
            "fixed.toml:{}: {slash}",
            line_no(&fixed, "prompt = \"/help\"")
        )),
        "both findings at their prompt lines, complete: {refused}"
    );
    ensure!(!w.join("fixed-ran").exists(), "nothing ran");
    spell_cast::close_spellbook(&harness, sidebar)?;

    // The answered gate: after the last Answer, before Step 1 — the earlier marker Step never ran.
    let words_after_answers = per_words(
        "cannot be cast with these answers",
        "can't be sent with these answers",
    );
    begin(&harness, sidebar, "answered.toml")?;
    answer_text(&harness, sidebar, ("Question", 1, 1), "update")?;
    let refused = harness.wait_for_text(
        sidebar,
        "the answered refusal of a command name",
        |screen| {
            flat(screen).contains(words_after_answers) && flat(screen).contains(&command("update"))
        },
    )?;
    ensure!(
        flat(&refused).contains(&format!("answered.toml:{prompt_line}:"))
            && !w.join("answered-ran").exists(),
        "located at the prompt's line, the marker Step never ran: {refused}"
    );
    spell_cast::close_spellbook(&harness, sidebar)?;
    // A prompt that merely begins with a command name is a first message: cast, one literal argument.
    begin(&harness, sidebar, "answered.toml")?;
    answer_text(&harness, sidebar, ("Question", 1, 1), "update please")?;
    wait_footer(&harness, sidebar, "the literal cast", &finished("Answered"))?;
    let calls = wait_recorded(&harness, &argv, "claude", 1)?;
    ensure!(
        calls.len() == 1 && calls[0][1..] == [b"--".to_vec(), b"update please".to_vec()],
        "`update please` is one literal argument: {calls:?}"
    );
    spell_cast::close_spellbook(&harness, sidebar)?;
    begin(&harness, sidebar, "answered-oc.toml")?;
    answer_text(&harness, sidebar, ("Question", 1, 1), "/help")?;
    let refused = harness.wait_for_text(
        sidebar,
        "the answered refusal of a leading slash",
        |screen| flat(screen).contains(words_after_answers) && flat(screen).contains(slash),
    )?;
    ensure!(
        flat(&refused).contains(&format!("answered-oc.toml:{prompt_line}:"))
            && !w.join("oc-ran").exists()
            && recorded(&argv, "opencode")?.is_empty(),
        "located at the prompt's line, nothing ran, no opencode started: {refused}"
    );
    spell_cast::close_spellbook(&harness, sidebar)?;

    // The consumer: a produced prompt is checked immediately before its Step; the earlier Step is said to have run.
    let before = listed(&harness)?.len();
    ensure!(before > panes, "the literal cast opened its tab");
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
        joined.contains(&format!(
            "produced.toml:{}: {}",
            line_no(&produced, "prompt = "),
            command("update")
        )),
        "the complete located Finding: {account}"
    );
    ensure!(
        w.join("produced-ran").exists() && !w.join("produced-third").exists(),
        "Step 1 ran, Step 3 did not"
    );
    ensure!(
        listed(&harness)?.len() == before && recorded(&argv, "claude")?.len() == 1,
        "no pane and no claude for a refused prompt"
    );
    Ok(())
}
