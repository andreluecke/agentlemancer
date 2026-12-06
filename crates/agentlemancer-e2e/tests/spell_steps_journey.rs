//! **J57 — a Spell file's steps: data, not code; one at a time; stop at the first failure** (Arc 22
//! slice 1, ADR-0057; S1-A2, S1-A3).
//!
//! A real agentlemancer in a private mux window 92 columns wide casts Spell files from its Spellbook:
//! - S1-A2: an Answer and a choice holding spaces, `'`, `$`, `;`, a newline and ESC reach a `run`
//!   command as `AGENTLEMANCER_INPUT_<ID>` byte for byte and are never evaluated (the injected markers
//!   stay absent); the command's result file — not its command-shaped stdout — feeds the next Step's
//!   typed `name`, and the published Results reach the last command as `AGENTLEMANCER_STEP_<ID>_<R>`;
//!   a malformed, duplicate, undeclared, oversized, replaced, deleted or unreadable result file fails its
//!   Step and the consumer never runs;
//! - S1-A3: while a `run` Step is held the cockpit answers keys, help and a new gather; a second cast,
//!   executable or Spell file, is refused naming the running Spell; `esc` stops the held Step, the
//!   later Step never runs, and the transcript says what ran, stopped and was skipped; a failing Step
//!   reads failed, its later Step skipped; a `run` that cannot even start fails its Step with the OS's
//!   words and frees the slot; the slot is free again after settlement.
//!
//! Every witness lives outside the spells folder. `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant};

use agentlemancer_e2e::per_words;
use anyhow::{Context as _, Result, ensure};
use spell_cast::{
    O_NONBLOCK, Project, answer_choice, answer_text, begin, close_spellbook, fifo, fifo_with, flat,
    hand_over, listed, open_gate, read_witness, release_within, script, spell_file, start,
    start_sidebar, step_clause, text, transcript_with, wait_footer, witness,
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

/// The finished footer clause of the Spell named `name` (FT4, both forms contain it).
fn finished(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' finished"),
        &format!("script '{name}' finished"),
    )
    .to_owned()
}

/// `printf '%s' "${VAR-<unset>}" > file` for each name: a run Step records exact values.
fn record(names: &[&str], dir: &Path) -> String {
    names
        .iter()
        .map(|name| {
            format!(
                "printf '%s' \"${{{name}-<unset>}}\" > '{}'",
                text(&dir.join(name))
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn read_text(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}

#[test]
fn fifo_helper_runs_in_a_sealed_environment() -> Result<()> {
    // D8 (slice 1's review): the helper every held-Step journey makes its gate with starts `mkfifo`
    // with a cleared environment — this test's own roots and credentials, all present here, must
    // not reach it. A recording stand-in `mkfifo` dumps the environment it is started with.
    let seen = witness()?;
    let w = seen.path();
    let dump = w.join("env.dump");
    let stand_in = w.join("mkfifo-stand-in");
    script(
        &stand_in,
        &format!("/usr/bin/env > '{}'\n: > \"$1\"", text(&dump)),
    )?;
    ensure!(
        std::env::var_os("HOME").is_some() || std::env::var_os("PATH").is_some(),
        "the test process has an environment of its own to leak"
    );
    fifo_with(&stand_in, &w.join("gate"))?;
    let names: Vec<String> = read_text(&dump)?
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
        .filter(|name| name != "PWD" && name != "SHLVL" && name != "_" && name != "OLDPWD")
        .collect();
    ensure!(
        names == ["PATH"],
        "the helper's child holds only a fixed PATH, not the caller's roots: {names:?}"
    );
    Ok(())
}

#[test]
fn release_hands_one_line_to_a_waiting_reader() -> Result<()> {
    // D19 (slice 1's review, round 4): the shared release is a witnessed hand-over. A real reader
    // blocked on the FIFO (as a held command's `read line < gate` is) gets exactly the line.
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let reader_gate = gate.clone();
    let reader = std::thread::spawn(move || std::fs::read_to_string(reader_gate));
    release_within(&gate, Duration::from_secs(10))?;
    let heard = reader
        .join()
        .map_err(|_| anyhow::anyhow!("the reader thread panicked"))?
        .context("the reader's read")?;
    ensure!(heard == "go\n", "the reader was handed one line: {heard:?}");
    Ok(())
}

#[test]
fn release_without_a_reader_fails_at_its_deadline_naming_the_missing_reader() -> Result<()> {
    // D19: nobody reads the FIFO — as when a held git call was killed at its 2 000 ms bound — so the
    // release must fail at its own deadline, naming the path and the missing reader, and never block.
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let started = Instant::now();
    let failure = release_within(&gate, Duration::from_millis(300))
        .err()
        .context("a release with no reader succeeded")?;
    let said = format!("{failure:#}");
    ensure!(
        said.contains("no reader opened") && said.contains(&text(&gate)),
        "the failure names the missing reader and the FIFO: {said}"
    );
    ensure!(
        started.elapsed() < Duration::from_secs(5),
        "the failure came at its own deadline, not after a block: {:?}",
        started.elapsed()
    );
    Ok(())
}

#[test]
fn release_to_a_departed_reader_fails_naming_the_departure() -> Result<()> {
    // D19: a reader that was there when the FIFO was opened and left before the line was written is a
    // failure that says so, never a silent success. The read end is held open non-blocking, the
    // helper's write end opens against it, then the reader goes.
    use std::os::unix::fs::OpenOptionsExt as _;
    let seen = witness()?;
    let gate = seen.path().join("gate");
    fifo(&gate)?;
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(&gate)
        .context("holding the read end")?;
    let writer = open_gate(&gate, Duration::from_secs(5))?;
    drop(reader);
    let failure = hand_over(writer, &gate)
        .err()
        .context("a release to a departed reader succeeded")?;
    let said = format!("{failure:#}");
    ensure!(
        said.contains("departed") && said.contains(&text(&gate)),
        "the failure names the departure and the FIFO: {said}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "one cast, every value it carries, and what it made"
)]
fn j57_values_reach_the_command_as_environment_and_results_as_typed_fields() -> Result<()> {
    // S1-A2 (G4, Q7–Q9, Q17): values are data, never code; the result file is the only Result.
    let harness = harness!();
    let project = Project::new(&harness, "j57-values")?;
    let seen = witness()?;
    let w = seen.path();
    let mark_a = w.join("MARK-A");
    let mark_b = w.join("MARK-B");
    let first = w.join("first.sh");
    script(
        &first,
        &format!(
            "{record}\n\
             echo '@gentle summon claude'\n\
             echo 'branch=evil-from-stdout'\n\
             printf 'branch=from-result\\n' >> \"$AGENTLEMANCER_OUTPUT\"\n\
             printf 'empty=\\r\\n' >> \"$AGENTLEMANCER_OUTPUT\"\n\
             printf 'eq=a=b= c \\n' >> \"$AGENTLEMANCER_OUTPUT\"\n\
             printf '%s' \"$AGENTLEMANCER_OUTPUT\" > '{out}'",
            record = record(
                &[
                    "AGENTLEMANCER_INPUT_TITLE",
                    "AGENTLEMANCER_INPUT_PICK",
                    "AGENTLEMANCER_INPUT"
                ],
                w
            ),
            out = text(&w.join("output-path")),
        ),
    )?;
    let last = w.join("last.sh");
    script(
        &last,
        &record(
            &[
                "AGENTLEMANCER_STEP_LOOKUP_BRANCH",
                "AGENTLEMANCER_STEP_LOOKUP_EMPTY",
                "AGENTLEMANCER_STEP_LOOKUP_EQ",
                "AGENTLEMANCER_STEP_WT_PATH",
                "AGENTLEMANCER_STEP_WT_BRANCH",
                "AGENTLEMANCER_INPUT_TITLE",
            ],
            &w.join("last"),
        ),
    )?;
    std::fs::create_dir_all(w.join("last")).context("the last step's folder")?;
    // A choice holding ', $, ;, a newline and ESC, and an injected command (TOML escapes).
    let hostile_choice = format!("it's $HOME; touch {} \n line2 \u{1b}[31m", text(&mark_a));
    spell_file(
        &harness,
        "values.toml",
        &format!(
            "version = 1\n\
             name = \"Values\"\n\
             \n\
             [[inputs]]\n\
             id = \"title\"\n\
             label = \"Title\"\n\
             \n\
             [[inputs]]\n\
             id = \"pick\"\n\
             label = \"Pick\"\n\
             choices = [\"plain\", \"it's $HOME; touch {mark} \\n line2 \\u001b[31m\"]\n\
             \n\
             [[steps]]\n\
             kind = \"run\"\n\
             id = \"lookup\"\n\
             command = \"{first}\"\n\
             outputs = [\"branch\", \"empty\", \"eq\"]\n\
             \n\
             [[steps]]\n\
             kind = \"worktree.add\"\n\
             id = \"wt\"\n\
             repo = \"{repo}\"\n\
             name = \"{{steps.lookup.branch}}\"\n\
             \n\
             [[steps]]\n\
             kind = \"run\"\n\
             command = \"{last}\"\n",
            mark = text(&mark_a),
            first = text(&first),
            repo = text(&project.repo),
            last = text(&last),
        ),
    )?;
    let typed = format!("my title; touch {} $HOME 'x' ψ", text(&mark_b));

    let sidebar = start_sidebar(&harness)?;
    let panes_before = listed(&harness)?.len();
    begin(&harness, sidebar, "values.toml")?;
    answer_text(&harness, sidebar, ("Title", 1, 2), &typed)?;
    answer_choice(&harness, sidebar, ("Pick", 2, 2), 1)?;
    wait_footer(
        &harness,
        sidebar,
        "the Spell to finish",
        &finished("Values"),
    )?;

    ensure!(
        read_text(&w.join("AGENTLEMANCER_INPUT_TITLE"))? == typed,
        "the typed Answer reaches the command byte for byte"
    );
    ensure!(
        read_text(&w.join("AGENTLEMANCER_INPUT_PICK"))? == hostile_choice,
        "the chosen value reaches the command byte for byte, newline and ESC included"
    );
    ensure!(
        read_text(&w.join("AGENTLEMANCER_INPUT"))? == "<unset>",
        "the legacy AGENTLEMANCER_INPUT is never set for a Spell file"
    );
    ensure!(
        !mark_a.exists() && !mark_b.exists(),
        "no value was ever evaluated as shell source"
    );
    ensure!(
        project.has_branch("from-result")? && !project.has_branch("evil-from-stdout")?,
        "the result file, not the stdout, named the branch"
    );
    let path = project.sibling("from-result");
    ensure!(
        project.worktrees()?.contains(&path),
        "the typed consumer created the worktree for the Result: {:?}",
        project.worktrees()?
    );
    let last_dir = w.join("last");
    for (name, want) in [
        ("AGENTLEMANCER_STEP_LOOKUP_BRANCH", "from-result".to_owned()),
        ("AGENTLEMANCER_STEP_LOOKUP_EMPTY", String::new()),
        ("AGENTLEMANCER_STEP_LOOKUP_EQ", "a=b= c ".to_owned()),
        ("AGENTLEMANCER_STEP_WT_PATH", text(&path)),
        ("AGENTLEMANCER_STEP_WT_BRANCH", "from-result".to_owned()),
        ("AGENTLEMANCER_INPUT_TITLE", typed.clone()),
    ] {
        let got = read_text(&last_dir.join(name))?;
        ensure!(got == want, "{name}: {got:?}, expected {want:?}");
    }
    let output = read_text(&w.join("output-path"))?;
    ensure!(
        !output.is_empty() && !Path::new(&output).exists(),
        "the result file was removed after its Step: {output:?}"
    );
    ensure!(
        listed(&harness)?.len() == panes_before,
        "a command-shaped stdout line opened no pane"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j57_a_malformed_result_file_never_advances() -> Result<()> {
    // S1-A2 (Q9): a malformed, duplicate, undeclared, oversized or replaced result file fails its
    // Step; nothing is published; the consumer and every later Step never run.
    let harness = harness!();
    let project = Project::new(&harness, "j57-malformed")?;
    let seen = witness()?;
    let w = seen.path();
    let mut cases: Vec<(&str, String, &str)> = vec![
        (
            "undeclared",
            "printf 'branch=ok\\nother=x\\n' >> \"$AGENTLEMANCER_OUTPUT\"".to_owned(),
            "which is not in outputs",
        ),
        (
            "duplicate",
            "printf 'branch=a\\nbranch=b\\n' >> \"$AGENTLEMANCER_OUTPUT\"".to_owned(),
            "twice",
        ),
        (
            "notkv",
            "printf 'branch=ok\\nnonsense\\n' >> \"$AGENTLEMANCER_OUTPUT\"".to_owned(),
            "is not key=value",
        ),
        (
            "oversized",
            "printf 'branch=' >> \"$AGENTLEMANCER_OUTPUT\"; \
             head -c 70000 /dev/zero | tr '\\0' a >> \"$AGENTLEMANCER_OUTPUT\""
                .to_owned(),
            "larger than 65536 bytes",
        ),
        (
            "replaced",
            "rm -f \"$AGENTLEMANCER_OUTPUT\" && ln -s /etc/hostname \"$AGENTLEMANCER_OUTPUT\""
                .to_owned(),
            "was replaced or is not a regular file",
        ),
    ];
    cases.push((
        "deleted",
        "rm -f \"$AGENTLEMANCER_OUTPUT\"".to_owned(),
        "was replaced or is not a regular file",
    ));
    // A root-owned test process reads a mode-000 file; the case only exists for an unprivileged one.
    if std::fs::metadata("/proc/self")?.uid() == 0 {
        eprintln!(
            "j57: running as root, the unreadable-output case is not exercisable; skipped loudly"
        );
    } else {
        cases.push((
            "unreadable",
            "chmod 000 \"$AGENTLEMANCER_OUTPUT\"".to_owned(),
            "its result file could not be read",
        ));
    }
    for (case, body, _) in &cases {
        script(&w.join(format!("{case}.sh")), body)?;
        spell_file(
            &harness,
            &format!("{case}.toml"),
            &format!(
                "version = 1\nname = \"{case}\"\n\n\
                 [[steps]]\nkind = \"run\"\nid = \"lookup\"\ncommand = \"{script}\"\noutputs = [\"branch\"]\n\n\
                 [[steps]]\nkind = \"worktree.add\"\nrepo = \"{repo}\"\nname = \"{{steps.lookup.branch}}\"\n\n\
                 [[steps]]\nkind = \"run\"\ncommand = \"touch {after}\"\n",
                script = text(&w.join(format!("{case}.sh"))),
                repo = text(&project.repo),
                after = text(&w.join(format!("{case}-after"))),
            ),
        )?;
    }

    let sidebar = start_sidebar(&harness)?;
    for (case, _, words) in &cases {
        let worktrees_before = project.worktrees()?;
        begin(&harness, sidebar, &format!("{case}.toml"))?;
        wait_footer(
            &harness,
            sidebar,
            &format!("{case}: failed at its run step"),
            "failed at step 1/3",
        )?;
        transcript_with(
            &harness,
            sidebar,
            &[words, "skipped: 2 worktree.add", "skipped: 3 run"],
        )?;
        ensure!(
            project.worktrees()? == worktrees_before,
            "{case}: no worktree was created from an unpublished Result"
        );
        ensure!(
            !w.join(format!("{case}-after")).exists(),
            "{case}: no later Step ran"
        );
        ensure!(
            !project.has_branch("ok")? && !project.has_branch("a")? && !project.has_branch("b")?,
            "{case}: no branch from a refused result file"
        );
        close_spellbook(&harness, sidebar)?;
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "the held Step, everything the cockpit does meanwhile, the stop"
)]
fn j57_a_held_run_keeps_the_cockpit_answering_and_esc_stops_it_with_the_account() -> Result<()> {
    // S1-A3 (G3, G19, Q20): sequential Steps, a held one, the cockpit responsive, one at a time,
    // esc stops, the account; then a failing Step; then the slot free again.
    let harness = harness!();
    let seen = witness()?;
    let w = seen.path();
    let gate = w.join("gate");
    fifo(&gate)?;
    let held = w.join("held.sh");
    script(
        &held,
        &format!(
            "touch '{started}'\nread line < '{gate}'\ntouch '{after}'",
            started = text(&w.join("started2")),
            gate = text(&gate),
            after = text(&w.join("after2")),
        ),
    )?;
    spell_file(
        &harness,
        "held.toml",
        &format!(
            "version = 1\nname = \"Held\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {one}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"{held}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {three}\"\n",
            one = text(&w.join("first1")),
            held = text(&held),
            three = text(&w.join("third3")),
        ),
    )?;
    spell_file(
        &harness,
        "fails.toml",
        &format!(
            "version = 1\nname = \"Fails\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {one}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"exit 3\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {three}\"\n",
            one = text(&w.join("fails1")),
            three = text(&w.join("fails3")),
        ),
    )?;
    harness.write_spell(
        "exe",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho exe-done\n",
            text(&w.join("exe-ran"))
        ),
    )?;

    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "held.toml")?;
    harness.wait_for("the second Step to be held", |_| {
        Ok(w.join("started2").exists().then_some(()))
    })?;
    ensure!(w.join("first1").exists(), "Step 1 ran before Step 2");
    wait_footer(
        &harness,
        sidebar,
        "the running footer",
        &step_clause(2, 3, "run"),
    )?;

    // The cockpit answers while the Step is held: help, the list, a new gather.
    close_spellbook(&harness, sidebar)?;
    harness.send(sidebar, "?")?;
    harness.wait_for_text(sidebar, "the key map", |screen| {
        screen.lines().any(|line| line.trim() == "keys")
    })?;
    harness.send(sidebar, "\x1b")?;
    harness.wait_for_text(sidebar, "the key map to close", |screen| {
        !screen.lines().any(|line| line.trim() == "keys")
    })?;
    harness.write_transcript("j57-newcomer", "a session gathered while the step is held")?;
    harness.track(&["j57-newcomer"])?;
    harness.wait_for_text(sidebar, "a gather while the step is held", |screen| {
        screen.contains("a session gathered while")
    })?;

    // One at a time: an executable and a Spell file are both refused, naming the running Spell.
    for row in ["exe", "fails.toml"] {
        begin(&harness, sidebar, row)?;
        wait_footer(
            &harness,
            sidebar,
            &format!("{row} refused while Held runs"),
            "'Held' is already running",
        )?;
        close_spellbook(&harness, sidebar)?;
    }
    ensure!(
        !w.join("exe-ran").exists() && !w.join("fails1").exists(),
        "no second Spell ran"
    );

    // esc on the bare sidebar stops the held Step; Step 3 never runs.
    harness.send(sidebar, "\x1b")?;
    wait_footer(
        &harness,
        sidebar,
        "the stopped outcome",
        "stopped at step 2/3",
    )?;
    harness.wait_for("the held command's group to be gone", |h| {
        Ok(h.processes_matching(&text(&held))?.is_empty().then_some(()))
    })?;
    ensure!(
        !w.join("after2").exists() && !w.join("third3").exists(),
        "nothing after the stop ran"
    );
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 run",
            "stopped: 2 run",
            "skipped: 3 run",
            "left behind: nothing",
        ],
    )?;
    ensure!(
        flat(&account).contains("step 2/3 run: stopped by esc"),
        "the Step line says it was stopped: {account}"
    );
    close_spellbook(&harness, sidebar)?;

    // A failing Step: failed, the later one skipped.
    begin(&harness, sidebar, "fails.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the failed outcome",
        "failed at step 2/3",
    )?;
    transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 run",
            "failed: 2 run — exited with status 3",
            "skipped: 3 run",
        ],
    )?;
    ensure!(
        w.join("fails1").exists() && !w.join("fails3").exists(),
        "Step 1 ran, Step 3 did not"
    );
    close_spellbook(&harness, sidebar)?;

    // The slot is free after settlement.
    begin(&harness, sidebar, "exe")?;
    harness.wait_for("the executable Spell to run", |_| {
        Ok(w.join("exe-ran").exists().then_some(()))
    })?;
    ensure!(
        read_witness(&w.join("after2"))?.is_none(),
        "the stopped Step stayed stopped"
    );
    // The gate is never released: nothing reads it any more.
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j57_a_run_that_cannot_start_fails_its_step_and_frees_the_slot() -> Result<()> {
    // S1-A3 (G3, G19, Q20): a spawn the OS refuses — a working folder that is not there — is a failed
    // Step with the OS's words and nothing ran in it; the Step before it ran, the Step after it is
    // skipped; the slot is free at settlement (and only then).
    let harness = harness!();
    let seen = witness()?;
    let w = seen.path();
    spell_file(
        &harness,
        "nostart.toml",
        &format!(
            "version = 1\nname = \"NoStart\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {first}\"\n\n\
             [[steps]]\nkind = \"run\"\ncwd = \"{gone}\"\ncommand = \"touch {never}\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {third}\"\n",
            first = text(&w.join("first")),
            gone = text(&w.join("no-such-folder")),
            never = text(&w.join("never")),
            third = text(&w.join("third")),
        ),
    )?;
    spell_file(
        &harness,
        "after.toml",
        &format!(
            "version = 1\nname = \"After\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"touch {}\"\n",
            text(&w.join("after")),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "nostart.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the failed outcome",
        "failed at step 2/3",
    )?;
    let account = transcript_with(
        &harness,
        sidebar,
        &[
            "ran: 1 run",
            "failed: 2 run — could not start",
            "skipped: 3 run",
            "left behind: nothing",
        ],
    )?;
    ensure!(
        flat(&account).contains("no-such-folder") || flat(&account).contains("No such file"),
        "the OS's own words are in the account: {account}"
    );
    ensure!(
        w.join("first").exists() && !w.join("never").exists() && !w.join("third").exists(),
        "Step 1 ran; the Step that could not start and the one after it did not"
    );
    close_spellbook(&harness, sidebar)?;

    // Settled: the slot is free.
    begin(&harness, sidebar, "after.toml")?;
    harness.wait_for("the next Spell to run", |_| {
        Ok(w.join("after").exists().then_some(()))
    })?;
    Ok(())
}
