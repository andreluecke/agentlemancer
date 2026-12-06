//! **J65 — a pane's aftermath: the Kept shell, `then = "close"`, the Handoff and the Final focus** (Arc 22
//! slice 2, S2-A6; ADR-0057's slice 2 amendment).
//!
//! In a private mux 92 columns wide, Spell files cast from `S`:
//! 1. `pane` Steps whose commands exit 0, exit 3, call `exit`, `exec` another program and name a program that
//!    does not exist: every pane stays and answers a typed command as an interactive shell, and the Spell
//!    finishes — a Hosted command's exit is never the Spell's;
//! 2. a `then = "close"` pane is gone once its command ended, and its command read the Spell's answer from
//!    its environment byte for byte; a pane whose command is held lets the Spell finish (the Handoff, not the
//!    command's end) and stays after release;
//! 3. the Final focus goes to the last `focus = true`, else the last agent, else the last pane — three panes in
//!    one tab per Spell, so neither the first claim, the first agent nor `WezTerm`'s newest pane can pass by luck —
//!    said in the transcript, and that pane is its tab's active pane; no Step (a `summon` without `at`
//!    included) activates anything before the last Step ended;
//! 4. a Spell that failed applies no focus and reports, per arrival, the observed focus (or unknown);
//! 5. with `WezTerm`'s listing refused at the end, the focus is said not done and unknown; a target in another
//!    window is said in another window and never "raised" without the bridge's record; agentlemancer typed
//!    nothing into any pane (no `send-text`) and ran only listing, spawning, splitting, titling and
//!    activating subcommands;
//! 6. (slice 2b, OP-13) a Ctrl-C while a kept pane's Hosted command
//!    runs leaves that pane's own process as the interactive login shell holding it, and `then = "close"` still
//!    ends its pane; `wezterm cli` was asked for exactly the ruled pane argv;
//! 7. (slice 2b, F-4) a cross-window Final focus's focus request — and, since OP-12 (2026-11-13), what
//!    confirms it — moved to J78 (`raise_confirmation_journey.rs`): the cockpit's `list-clients` readings, no feed.
//!
//! C4 (the operator's desk) measures the same natively. `#[ignore]`d like every journey.

#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use std::path::Path;

use agentlemancer_e2e::{Harness, per_words};
use anyhow::{Context as _, Result, bail, ensure};
use serde_json::Value;
use spell_cast::{
    answer_text, begin, close_spellbook, fifo, release, spell_file, start, start_sidebar,
    start_with_shims, text, transcript_with, wait_footer, witness,
};
use spell_layout::{
    geo, none_in, pane_in, quiet_zsh, recorders, recording_wezterm, sh_word, shell_answers,
    wezterm_subcommands,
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

fn folders(root: &Path, names: &[&str]) -> Result<()> {
    for name in names {
        std::fs::create_dir_all(root.join(name)).with_context(|| format!("creating {name}"))?;
    }
    Ok(())
}

/// A `pane` Step in a new tab at `<root>/<folder>`.
fn tab_pane(root: &Path, folder: &str, command: &str, extra: &str) -> String {
    format!(
        "[[steps]]\nkind = \"pane\"\nid = \"{folder}\"\ncommand = '''{command}'''\ncwd = \"{}\"\nat = \"tab\"\n{extra}\n",
        text(&root.join(folder))
    )
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_the_pane_stays_a_shell_after_every_kind_of_command_end() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    let cases = [
        ("zero", "true"),
        ("nonzero", "exit 3"),
        ("exit", "exit"),
        ("exec", "exec /bin/echo exec-ran"),
        ("missing", "s2-no-such-program-anywhere"),
    ];
    folders(w, &cases.map(|(folder, _)| folder))?;
    let body: String = std::iter::once("version = 1\nname = \"Aftermath\"\n\n".to_owned())
        .chain(
            cases
                .iter()
                .map(|(folder, command)| tab_pane(w, folder, command, "")),
        )
        .collect();
    spell_file(&harness, "aftermath.toml", &body)?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "aftermath.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the Spell finished",
        &finished("Aftermath"),
    )?;
    for (folder, _) in cases {
        let pane = pane_in(&harness, &w.join(folder))?;
        shell_answers(&harness, pane.pane, "echo alive-$((6*7))", "alive-42")
            .with_context(|| format!("the {folder} pane is a shell"))?;
    }
    transcript_with(
        &harness,
        sidebar,
        &[
            "then stays open as a shell",
            "ran: 1 pane zero",
            "ran: 5 pane missing",
        ],
    )?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_then_close_ends_the_pane_and_a_held_command_holds_nothing() -> Result<()> {
    let Some(harness) = start(COLS)? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["closes", "held"])?;
    let gate = w.join("gate");
    fifo(&gate)?;
    // The closing pane's command is held too: a command that ended before WezTerm titled its tab would take
    // the pane away mid-Step, and a refused title is the Step's failure — the Handoff is the
    // title's success, never the command's end.
    let close_gate = w.join("close-gate");
    fifo(&close_gate)?;
    let env = w.join("env");
    let body = [
        "version = 1\nname = \"Handoff\"\n\n[[inputs]]\nid = \"what\"\nlabel = \"What\"\n\n"
            .to_owned(),
        tab_pane(
            w,
            "closes",
            &format!(
                "touch {flag}; read line < {close_gate}; printf '%s' \"$AGENTLEMANCER_INPUT_WHAT\" > {env}",
                flag = spell_layout::sh_word(&text(&w.join("closes-flag"))),
                close_gate = spell_layout::sh_word(&text(&close_gate)),
                env = spell_layout::sh_word(&text(&env)),
            ),
            "then = \"close\"",
        ),
        tab_pane(
            w,
            "held",
            &format!(
                "touch {held}; read line < {gate}; echo released",
                held = spell_layout::sh_word(&text(&w.join("held-flag"))),
                gate = spell_layout::sh_word(&text(&gate)),
            ),
            "",
        ),
    ]
    .concat();
    spell_file(&harness, "handoff.toml", &body)?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "handoff.toml")?;
    answer_text(&harness, sidebar, ("What", 1, 1), "it's $x; `y`")?;
    harness.wait_for("the held commands to start", |_| {
        Ok((w.join("held-flag").exists() && w.join("closes-flag").exists()).then_some(()))
    })?;
    // The Handoff, not the command's end: finished while the second pane's command is held.
    wait_footer(
        &harness,
        sidebar,
        "the Spell finished while held",
        &finished("Handoff"),
    )?;
    release(&close_gate)?;
    none_in(&harness, &w.join("closes"))?;
    let written = std::fs::read(&env).context("the closing pane's environment witness")?;
    ensure!(
        written == b"it's $x; `y`",
        "the answer reached the pane's command through its environment: {:?}",
        String::from_utf8_lossy(&written)
    );
    let held = pane_in(&harness, &w.join("held"))?;
    release(&gate)?;
    harness.wait_for_text(held.pane, "the held command to end", |screen| {
        screen.contains("released")
    })?;
    shell_answers(&harness, held.pane, "echo after-$((1+1))", "after-2")?;
    transcript_with(
        &harness,
        sidebar,
        &["then its shell ends", "then stays open as a shell"],
    )?;
    Ok(())
}

/// The words after `--` of the one `spawn` or `split-pane` the recording shim saw with `--cwd <folder>`: the
/// program `wezterm cli` was asked to run in that pane, word for word (a word holds no TAB here).
fn spawned_program(log: &Path, folder: &Path) -> Result<Vec<String>> {
    let lines =
        std::fs::read_to_string(log).with_context(|| format!("reading {}", log.display()))?;
    let folder = text(folder);
    let programs: Vec<Vec<String>> = lines
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line
                .split('\t')
                .skip_while(|word| *word != "cli")
                .skip(1)
                .collect();
            let end = words.iter().position(|word| *word == "--")?;
            let (options, program) = words.split_at(end);
            let subcommand = options.iter().find(|word| !word.starts_with('-'))?;
            let here = options
                .windows(2)
                .any(|pair| pair[0] == "--cwd" && pair[1] == folder);
            (matches!(*subcommand, "spawn" | "split-pane") && here)
                .then(|| program[1..].iter().map(|word| (*word).to_owned()).collect())
        })
        .collect();
    match programs.as_slice() {
        [one] => Ok(one.clone()),
        other => bail!("exactly one spawn or split at {folder}, found {other:?}"),
    }
}

/// The terminal `WezTerm` gave `pane` (`tty_name` of the listing).
fn pane_tty(harness: &Harness, pane: u64) -> Result<String> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let listed: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    listed
        .as_array()
        .and_then(|panes| {
            panes
                .iter()
                .find(|found| found.get("pane_id").and_then(Value::as_u64) == Some(pane))
        })
        .and_then(|found| found.get("tty_name"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .with_context(|| format!("pane {pane}'s tty in {stdout}"))
}

/// The deadline of one `ps -t` child: the polling deadline cannot be checked while a child runs, so the child itself
/// is bounded (killed and reaped, and the timeout reported by `run_bounded`).
const PS_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// `(pid, args)` of every process on `tty`, as `ps -t` lists them. No process is an answer (procps then exits 1
/// and says nothing), never a failure.
fn on_tty(harness: &Harness, tty: &str) -> Result<Vec<(u64, String)>> {
    let mut command = std::process::Command::new("ps");
    harness.seal_env(&mut command);
    command.args(["-t", tty.trim_start_matches("/dev/"), "-o", "pid=,args="]);
    let output =
        agentlemancer_e2e::bounded::run_bounded(command, &format!("`ps -t {tty}`"), PS_DEADLINE)?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    ensure!(
        stderr.trim().is_empty(),
        "`ps -t {tty}` said {stderr:?} ({})",
        output.status
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (pid, args) = line
                .trim()
                .split_once(char::is_whitespace)
                .with_context(|| format!("a `pid args` row: {line:?}"))?;
            Ok((
                pid.parse().with_context(|| format!("a pid in {line:?}"))?,
                args.trim().to_owned(),
            ))
        })
        .collect()
}

/// OP-13 (C4): a Ctrl-C while a kept pane's Hosted command runs ends the command, and the pane's
/// own process — the same pid, through the `always` block's `exec` — becomes the interactive login shell that holds
/// the pane, where a typed command runs; a `then = "close"` pane's Ctrl-C still ends its pane. `wezterm cli` was
/// asked for exactly the ruled words: the kept form's five, the close form unchanged. With slice 2's kept bytes the
/// outer `zsh -l -i -c` exits 130 before its `exec` and the kept pane is gone: the failing-first half.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_a_ctrl_c_in_a_kept_panes_command_leaves_its_login_shell_and_then_close_still_ends()
-> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    // A login startup that is over at once: the Ctrl-C below lands on the command, never on the first startup
    // (a known limit).
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    folders(w, &["kept", "closes"])?;
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &w.join("never"))?;
    let held = |flag: &str| {
        format!(
            "touch {}; sleep 30; echo after-sleep",
            sh_word(&text(&w.join(flag)))
        )
    };
    let kept_command = held("kept-flag");
    let close_command = held("closes-flag");
    let body = [
        "version = 1\nname = \"Interrupted\"\n\n".to_owned(),
        tab_pane(w, "kept", &kept_command, ""),
        tab_pane(w, "closes", &close_command, "then = \"close\""),
    ]
    .concat();
    spell_file(&harness, "interrupted.toml", &body)?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "interrupted.toml")?;
    wait_footer(
        &harness,
        sidebar,
        "the Spell finished while both commands run",
        &finished("Interrupted"),
    )?;
    let kept = pane_in(&harness, &w.join("kept"))?;
    let closes = pane_in(&harness, &w.join("closes"))?;

    // The kept pane: its command runs under the pane's own process, then one Ctrl-C.
    let tty = pane_tty(&harness, kept.pane)?;
    let (outer, _) = harness.wait_for(
        "the kept pane's command to run under the pane's outer login shell",
        |h| {
            let found = on_tty(h, &tty)?;
            let running = w.join("kept-flag").exists()
                && found.iter().any(|(_, args)| args.starts_with("sleep 30"));
            Ok(running
                .then(|| {
                    found
                        .iter()
                        .find(|(_, args)| args.starts_with("/bin/zsh -l -i -c "))
                        .cloned()
                })
                .flatten())
        },
    )?;
    harness.send(kept.pane, "\x03")?;
    harness.wait_for(
        "after the Ctrl-C, exactly one process on the kept pane's terminal: the interactive login shell \
         `/bin/zsh -l -i`, with the pane's own pid (the outer shell exec'd in place, never exited)",
        |h| {
            let found = on_tty(h, &tty)?;
            Ok((found == [(outer, "/bin/zsh -l -i".to_owned())]).then_some(()))
        },
    )?;
    shell_answers(
        &harness,
        kept.pane,
        "[[ -o login && -o interactive ]] && echo kept-login-$((6*7))",
        "kept-login-42",
    )
    .context("a typed command runs in the kept login shell")?;
    let still = pane_in(&harness, &w.join("kept"))?;
    ensure!(
        still.pane == kept.pane,
        "the same pane holds the kept shell: {kept:?} then {still:?}"
    );

    // `then = "close"`: the same Ctrl-C ends the pane's process, and the pane with it.
    let close_tty = pane_tty(&harness, closes.pane)?;
    harness.wait_for("the closing pane's command to run", |h| {
        Ok((w.join("closes-flag").exists()
            && on_tty(h, &close_tty)?
                .iter()
                .any(|(_, args)| args.starts_with("sleep 30")))
        .then_some(()))
    })?;
    harness.send(closes.pane, "\x03")?;
    none_in(&harness, &w.join("closes"))?;

    // The ruled bytes: `<command>` single-quoted by ADR-0010's rule.
    let kept_script = format!(
        "{{ '/bin/zsh' '-c' {} }} always {{ exec '/bin/zsh' '-l' '-i' }}",
        sh_word(&kept_command)
    );
    let kept_argv = spawned_program(&log, &w.join("kept"))?;
    ensure!(
        kept_argv == ["/bin/zsh", "-l", "-i", "-c", kept_script.as_str()],
        "the kept pane's program is the ruled five words: {kept_argv:?}, expected the fifth {kept_script:?}"
    );
    let close_script = format!("exec '/bin/zsh' '-c' {}", sh_word(&close_command));
    let close_argv = spawned_program(&log, &w.join("closes"))?;
    ensure!(
        close_argv == ["/bin/zsh", "-l", "-i", "-c", close_script.as_str()],
        "the close form is unchanged: {close_argv:?}, expected the fifth {close_script:?}"
    );
    Ok(())
}

/// The pane ids `wezterm cli activate-pane` was asked for, in order (the recording shim's log).
fn activated_panes(log: &Path) -> Result<Vec<u64>> {
    let lines = match std::fs::read_to_string(log) {
        Ok(lines) => lines,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", log.display())),
    };
    Ok(lines
        .lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split('\t').collect();
            words.contains(&"activate-pane").then(|| {
                words
                    .iter()
                    .position(|word| *word == "--pane-id")
                    .and_then(|at| words.get(at + 1))
                    .and_then(|id| id.parse().ok())
            })?
        })
        .collect())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(clippy::too_many_lines, reason = "three Spells, one rule each")]
fn j65_final_focus_follows_the_claim_then_the_agent_then_the_pane() -> Result<()> {
    // Each Spell opens several panes in ONE tab, where `is_active` is per tab and WezTerm itself leaves the
    // newest pane active: the intended target is never the first claim, the first agent or the newest pane,
    // so only the last claim, the last agent and (by the recorded activation) the last pane pass (S2-A6).
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &w.join("never"))?;
    recorders(&harness, &w.join("argv"), "")?;
    folders(
        w,
        &[
            "c-first", "c-claim", "c-newest", "c-late", "l-first", "l-last", "l-pane", "n-first",
            "n-mid", "n-last",
        ],
    )?;
    let summon = |id: &str, folder: &str, layout: &str, extra: &str| {
        format!(
            "[[steps]]\nkind = \"summon\"\nid = \"{id}\"\nharness = \"claude\"\ncwd = \"{}\"\n{layout}\n{extra}\n\n",
            text(&w.join(folder))
        )
    };
    let tab = "at = \"tab\"";
    let beside =
        |anchor: &str| format!("at = \"split\"\nanchor = \"{anchor}\"\ndirection = \"right\"");
    let pane = |id: &str, folder: &str, layout: &str, extra: &str| {
        format!(
            "[[steps]]\nkind = \"pane\"\nid = \"{id}\"\ncommand = \"true\"\ncwd = \"{}\"\n{layout}\n{extra}\n\n",
            text(&w.join(folder))
        )
    };
    spell_file(
        &harness,
        "claim.toml",
        &[
            "version = 1\nname = \"Claim\"\n\n".to_owned(),
            summon("first", "c-first", tab, "focus = true"),
            pane("claim", "c-claim", &beside("first"), "focus = true"),
            pane("newest", "c-newest", &beside("first"), ""),
            summon("late", "c-late", tab, ""),
        ]
        .concat(),
    )?;
    spell_file(
        &harness,
        "agent.toml",
        &[
            "version = 1\nname = \"Agent\"\n\n".to_owned(),
            summon("first", "l-first", tab, ""),
            summon("last", "l-last", &beside("first"), ""),
            pane("pane", "l-pane", &beside("first"), ""),
        ]
        .concat(),
    )?;
    spell_file(
        &harness,
        "panes.toml",
        &[
            "version = 1\nname = \"Panes\"\n\n".to_owned(),
            pane("first", "n-first", tab, ""),
            pane("mid", "n-mid", &beside("first"), ""),
            pane("last", "n-last", &beside("first"), ""),
        ]
        .concat(),
    )?;
    let sidebar = start_sidebar(&harness)?;

    begin(&harness, sidebar, "claim.toml")?;
    wait_footer(&harness, sidebar, "Claim finished", &finished("Claim"))?;
    let first = pane_in(&harness, &w.join("c-first"))?;
    let claimed = pane_in(&harness, &w.join("c-claim"))?;
    let newest = pane_in(&harness, &w.join("c-newest"))?;
    ensure!(
        first.tab == claimed.tab && claimed.tab == newest.tab,
        "control: three panes in one tab: {first:?} {claimed:?} {newest:?}"
    );
    ensure!(
        claimed.active && !first.active && !newest.active,
        "the last claim wins over the first claim and the newest pane: {first:?} {claimed:?} {newest:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[&format!(
            "focus: pane {} (step 2, focus = true) is its tab's active pane",
            claimed.pane
        )],
    )?;
    ensure!(
        activated_panes(&log)?.last() == Some(&claimed.pane),
        "the last activation asked for the claimed pane: {:?}",
        activated_panes(&log)?
    );
    close_spellbook(&harness, sidebar)?;

    begin(&harness, sidebar, "agent.toml")?;
    wait_footer(&harness, sidebar, "Agent finished", &finished("Agent"))?;
    let first = pane_in(&harness, &w.join("l-first"))?;
    let last = pane_in(&harness, &w.join("l-last"))?;
    let newest = pane_in(&harness, &w.join("l-pane"))?;
    ensure!(
        first.tab == last.tab && last.tab == newest.tab,
        "control: three panes in one tab: {first:?} {last:?} {newest:?}"
    );
    ensure!(
        last.active && !first.active && !newest.active,
        "the last agent, not the first agent nor the pane WezTerm left active: {first:?} {last:?} {newest:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[&format!(
            "focus: pane {} (step 2, the last agent) is its tab's active pane",
            last.pane
        )],
    )?;
    close_spellbook(&harness, sidebar)?;

    begin(&harness, sidebar, "panes.toml")?;
    wait_footer(&harness, sidebar, "Panes finished", &finished("Panes"))?;
    let first = pane_in(&harness, &w.join("n-first"))?;
    let last = pane_in(&harness, &w.join("n-last"))?;
    ensure!(
        first.tab == last.tab && last.active && !first.active,
        "the last pane of a Spell with no agent: {first:?} {last:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[&format!(
            "focus: pane {} (step 3, the last pane) is its tab's active pane",
            last.pane
        )],
    )?;
    ensure!(
        activated_panes(&log)?.last() == Some(&last.pane),
        "WezTerm was asked to activate the last pane (it is also the newest, so the listing alone cannot tell): {:?}",
        activated_panes(&log)?
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_no_step_activates_or_raises_before_the_last_step_ends() -> Result<()> {
    // A Spell's Steps — a `summon` without `at` (the landing route) included — only
    // open panes; the one activation is the Final focus, after the last Step. A later Step is held on a
    // FIFO while the shim's log of WezTerm calls is read.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &w.join("never"))?;
    recorders(&harness, &w.join("argv"), "")?;
    folders(w, &["landed", "tabbed", "held"])?;
    let gate = w.join("gate");
    fifo(&gate)?;
    spell_file(
        &harness,
        "quiet.toml",
        &format!(
            "version = 1\nname = \"Quiet\"\n\n\
             [[steps]]\nkind = \"summon\"\nid = \"landed\"\nharness = \"claude\"\ncwd = \"{landed}\"\n\n\
             [[steps]]\nkind = \"summon\"\nid = \"tabbed\"\nharness = \"claude\"\ncwd = \"{tabbed}\"\nat = \"tab\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch '{held}'; read line < '{gate}'\"\n",
            landed = text(&w.join("landed")),
            tabbed = text(&w.join("tabbed")),
            held = text(&w.join("held-flag")),
            gate = text(&gate),
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;
    begin(&harness, sidebar, "quiet.toml")?;
    harness.wait_for("the last Step to be held", |_| {
        Ok(w.join("held-flag").exists().then_some(()))
    })?;
    let landed = pane_in(&harness, &w.join("landed"))?;
    let tabbed = pane_in(&harness, &w.join("tabbed"))?;
    let before = wezterm_subcommands(&log)?;
    ensure!(
        !before.iter().any(|call| call.starts_with("activate-")),
        "no Step activated a tab or pane while the last Step ran: {before:?}"
    );
    release(&gate)?;
    wait_footer(&harness, sidebar, "Quiet finished", &finished("Quiet"))?;
    ensure!(
        activated_panes(&log)?.last() == Some(&tabbed.pane),
        "after the last Step the Final focus (the last agent) was activated, {landed:?}: {:?}",
        activated_panes(&log)?
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_a_failed_spell_reports_the_observed_focus_and_arrivals_and_applies_none() -> Result<()> {
    // Q23 ("a failure reports the observed focus and arrivals"): after a failed Spell the
    // settlement's one read-only listing says, per arrival, whether it is its tab's active pane — and
    // nothing is activated; with the listing refused the focus is said unknown.
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    let log = w.join("wezterm.log");
    let fail_list = w.join("fail-list");
    recording_wezterm(shims.path(), &log, None, &fail_list)?;
    folders(w, &["f_first", "f_second", "b_first"])?;
    let fail = |touch: bool| {
        if touch {
            format!("touch '{}'; exit 1", text(&fail_list))
        } else {
            "exit 1".to_owned()
        }
    };
    let body = |name: &str, first: &str, command: &str, second: bool| {
        format!(
            "version = 1\nname = \"{name}\"\n\n{}{}[[steps]]\nkind = \"run\"\ncommand = \"{command}\"\n",
            tab_pane(w, first, "true", "focus = true"),
            if second {
                format!(
                    "[[steps]]\nkind = \"pane\"\nid = \"second\"\ncommand = \"true\"\ncwd = \"{}\"\nat = \"split\"\nanchor = \"{first}\"\ndirection = \"right\"\n\n",
                    text(&w.join("f_second"))
                )
            } else {
                String::new()
            },
        )
    };
    spell_file(
        &harness,
        "fails.toml",
        &body("Fails", "f_first", &fail(false), true),
    )?;
    spell_file(
        &harness,
        "blind.toml",
        &body("Blind", "b_first", &fail(true), false),
    )?;
    let sidebar = start_sidebar(&harness)?;

    begin(&harness, sidebar, "fails.toml")?;
    let first = pane_in(&harness, &w.join("f_first"))?;
    let second = pane_in(&harness, &w.join("f_second"))?;
    ensure!(
        first.tab == second.tab && second.active && !first.active,
        "control: WezTerm left the newest pane active: {first:?} {second:?}"
    );
    transcript_with(
        &harness,
        sidebar,
        &[
            &format!("left behind: pane {} (its command in", first.pane),
            &format!(
                "focus: not applied — the Spell did not finish; pane {} (step 1) is not its tab's active pane",
                first.pane
            ),
            &format!(
                "focus: not applied — the Spell did not finish; pane {} (step 2) is its tab's active pane",
                second.pane
            ),
        ],
    )?;
    ensure!(
        activated_panes(&log)?.is_empty() && geo(&harness, second.pane)?.active,
        "a failed Spell activates nothing: {:?}",
        activated_panes(&log)?
    );
    close_spellbook(&harness, sidebar)?;

    begin(&harness, sidebar, "blind.toml")?;
    let blind = pane_in(&harness, &w.join("b_first"))?;
    transcript_with(
        &harness,
        sidebar,
        &[&format!(
            "focus: not applied — the Spell did not finish; pane {} (step 1) — which pane is active is unknown:",
            blind.pane
        )],
    )?;
    Ok(())
}

/// The outcome matrix: `Focused` needs every activation command accepted AND the read-back
/// showing the pane active. `is_active` is per tab and cannot show a tab in front (`PaneGeometry::is_active`),
/// so a refused `activate-pane` is `not focused` even though the new pane is locally
/// active — and the arrival stays. The control with no fault is `Focused`.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j65_a_refused_activation_is_never_focused_even_when_the_pane_is_locally_active() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path();
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &w.join("never"))?;
    let pane_fault = w.join("wezterm.log.fail-activate-pane");
    let cases = [("Control", "c_only"), ("PaneRefused", "p_only")];
    folders(w, &cases.map(|(_, folder)| folder))?;
    for (name, folder) in cases {
        spell_file(
            &harness,
            &format!("{}.toml", name.to_lowercase()),
            &format!(
                "version = 1\nname = \"{name}\"\n\n{}",
                tab_pane(w, folder, "true", "")
            ),
        )?;
    }
    let sidebar = start_sidebar(&harness)?;
    let refusal = "was not focused: WezTerm refused to bring the pane to the front";
    let locally_active = "which does not show its tab in front";

    for (name, folder) in cases {
        if name == "PaneRefused" {
            std::fs::write(&pane_fault, b"").context("refusing activate-pane")?;
        }
        begin(&harness, sidebar, &format!("{}.toml", name.to_lowercase()))?;
        let arrival = pane_in(&harness, &w.join(folder))?;
        ensure!(
            arrival.active,
            "control: WezTerm calls the only pane of its new tab active, whatever was activated: {arrival:?}"
        );
        if name == "Control" {
            wait_footer(&harness, sidebar, "Control finished", &finished("Control"))?;
            let screen = transcript_with(
                &harness,
                sidebar,
                &[&format!(
                    "focus: pane {} (step 1, the last pane) is its tab's active pane",
                    arrival.pane
                )],
            )?;
            ensure!(
                !spell_cast::flat(&screen).contains("was not focused"),
                "no fault: the pane is focused: {screen}"
            );
        } else {
            let outcome = per_words(
                &format!(
                    "Spell '{name}' finished: its one step ran, but pane {} was not focused",
                    arrival.pane
                ),
                &format!(
                    "script '{name}' finished: its one step ran, but pane {} was not focused",
                    arrival.pane
                ),
            )
            .to_owned();
            let compact = per_words(
                &format!(
                    "Spell '{name}' finished — pane {} not focused",
                    arrival.pane
                ),
                &format!(
                    "script '{name}' finished — pane {} not focused",
                    arrival.pane
                ),
            )
            .to_owned();
            harness.wait_for_text(sidebar, "the focus said not done", |screen| {
                let joined = spell_cast::flat(screen);
                joined.contains(&outcome) || joined.contains(&compact)
            })?;
            transcript_with(
                &harness,
                sidebar,
                &[
                    &format!(
                        "focus: pane {} (step 1, the last pane) {refusal}",
                        arrival.pane
                    ),
                    locally_active,
                    &format!("opened pane {} in", arrival.pane),
                ],
            )?;
            ensure!(
                geo(&harness, arrival.pane).is_ok(),
                "the arrival is retained after the refused activation"
            );
        }
        close_spellbook(&harness, sidebar)?;
        let _ = std::fs::remove_file(&pane_fault);
    }
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "two Spells and the subcommand census"
)]
fn j65_an_unreadable_listing_and_another_window_are_said_never_claimed() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    recorders(&harness, &w.join("argv"), "")?;
    folders(w, &["blind", "away"])?;
    let fail_list = w.join("fail-list");
    let log = w.join("wezterm.log");
    recording_wezterm(shims.path(), &log, None, &fail_list)?;
    spell_file(
        &harness,
        "blind.toml",
        &format!(
            "version = 1\nname = \"Blind\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{}\"\nat = \"tab\"\n\n\
             [[steps]]\nkind = \"run\"\ncommand = \"touch {}\"\n",
            text(&w.join("blind")),
            spell_layout::sh_word(&text(&fail_list)),
        ),
    )?;
    spell_file(
        &harness,
        "away.toml",
        &format!(
            "version = 1\nname = \"Away\"\n\n\
             [[steps]]\nkind = \"summon\"\nharness = \"claude\"\ncwd = \"{}\"\nat = \"window\"\n",
            text(&w.join("away"))
        ),
    )?;
    let sidebar = start_sidebar(&harness)?;

    begin(&harness, sidebar, "blind.toml")?;
    let blind = pane_in(&harness, &w.join("blind"))?;
    let outcome = per_words(
        &format!(
            "Spell 'Blind' finished: all 2 steps ran, but pane {} was not focused",
            blind.pane
        ),
        &format!(
            "script 'Blind' finished: all 2 steps ran, but pane {} was not focused",
            blind.pane
        ),
    )
    .to_owned();
    let compact = per_words(
        &format!("Spell 'Blind' finished — pane {} not focused", blind.pane),
        &format!("script 'Blind' finished — pane {} not focused", blind.pane),
    )
    .to_owned();
    harness.wait_for_text(sidebar, "the focus said not done", |screen| {
        let joined = spell_cast::flat(screen);
        joined.contains(&outcome) || joined.contains(&compact)
    })?;
    std::fs::remove_file(&fail_list).context("readmitting the listing")?;
    transcript_with(
        &harness,
        sidebar,
        &[
            &format!(
                "focus: pane {} (step 1, the last agent) was not focused",
                blind.pane
            ),
            "which pane is active is unknown",
        ],
    )?;
    close_spellbook(&harness, sidebar)?;

    begin(&harness, sidebar, "away.toml")?;
    wait_footer(&harness, sidebar, "Away finished", &finished("Away"))?;
    let away = pane_in(&harness, &w.join("away"))?;
    let screen = transcript_with(
        &harness,
        sidebar,
        &[
            &format!("focus: pane {} (step 1, the last agent)", away.pane),
            "in another window",
        ],
    )?;
    ensure!(
        !spell_cast::flat(&screen).contains("WezTerm raised"),
        "no raise is claimed without the bridge's record: {screen}"
    );

    let subcommands = wezterm_subcommands(&log)?;
    let allowed = [
        "list",
        "list-clients",
        "get-text",
        "spawn",
        "split-pane",
        "set-tab-title",
        "activate-pane",
    ];
    let odd: Vec<&String> = subcommands
        .iter()
        .filter(|sub| !allowed.contains(&sub.as_str()))
        .collect();
    ensure!(
        odd.is_empty(),
        "agentlemancer ran only listing, spawning, splitting, titling and activating (no send-text, no config change): {odd:?}"
    );
    ensure!(
        subcommands.iter().any(|sub| sub == "activate-pane"),
        "the Final focus activated a pane: {subcommands:?}"
    );
    Ok(())
}
