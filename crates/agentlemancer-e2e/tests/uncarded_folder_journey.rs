//! **J80 — an uncarded agent is placed by its process's working folder** (bugfix-3 slice 2, S2-A5; issue #12 (b),
//! ruling H3; ADR-0043's 2026-11-16 amendment, ADR-0059).
//!
//! A real agentlemancer alone in a tab of a private mux window [`COLS`] wide, over one repository with two linked
//! worktrees, `j80-idle` (the target) and `j80-other`. A living stand-in Claude Code process — attributed to Claude Code
//! by its interpreter's name, exactly as the harness's own stub is — has **no Catalog entry** (no transcript under
//! `projects/`, no hook event, so no folder is recorded) and is **Buried** in `state.json`, so it has no Card: the issue's
//! world. Its only record is Claude Code's own status record `<claude home>/sessions/<pid>.json`, which names its pid
//! (Rule L1) and whose `cwd` is its launch folder and never changes (desk capture D1).
//!
//! - Launched inside `j80-idle`, `d` on `ψ idle` is refused as **working in it**, naming the Session in the notices —
//!   never the old "could not tell whether an agent is working in it", which is what the base says for an empty folder.
//! - The stand-in then moves its own working folder into `j80-other` (the record's `cwd` still says `j80-idle`): `d` on
//!   `ψ idle` opens the removal's dialog, read at the key from the live process, never from the record and never from
//!   a tick-old reading. `esc` answers No; nothing is removed.
//!
//! The stand-in exists before the cockpit starts, so the first gather that draws the worktree rows already holds it.
//! `#[ignore]`d like every journey.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_e2e::{Harness, Placement, per_words, window_cols_lua};
use agentlemancer_store::Store;
use anyhow::{Context as _, Result, bail};

/// M at the list's cap: the refusal's flash, the dialog and the notices fit unwrapped enough to read.
const COLS: u16 = 92;

/// The stand-in's Session id — the status record's `sessionId`, in no Catalog.
const SESSION: &str = "0e80c1aa-5b2e-4c1d-9a7f-3d0c8e1b2a40";

/// How the removal names a Session with no title (`domain::session_reference`).
const REFERENCE: &str = "session 0e80c1aa…";

/// The removal's full sentence's tail (`worktree_remove.rs`' `NOTHING`).
const NOTHING: &str = "nothing was removed";

/// The base's answer for a living Session with no recorded folder (`RemovalRefusal::OccupancyUnresolved`).
const UNRESOLVED: &str = "could not tell whether an agent is working in it";

/// The dialog `d` opens on the target (`worktree_remove::Confirmation`'s first line, both vocabularies).
const DIALOG: &str = "Delete the worktree \"j80-idle\"? Yes / No";

/// The skip guard every journey opens with, the mux window [`COLS`] wide.
macro_rules! harness {
    () => {
        match Harness::start_with_mux_lua(&window_cols_lua(COLS))? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A screen's words with every run of blanks and line ends made one blank: a sentence the notices overlay wraps reads
/// whole.
fn unwrapped(screen: &str) -> String {
    screen.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The scope refusal's compact sentence for a living Session in the target (`RemovalRefusal::LivingUncarded`).
fn working_words() -> &'static str {
    per_words(
        "an agent is still working in it — Slay it first",
        "an agent is still working in it — Quit it first",
    )
}

/// What `d` showed: the dialog, the refusal this slice wants, or the base's unresolved refusal.
#[derive(Debug, PartialEq, Eq)]
enum Answer {
    Dialog,
    Working,
    Unresolved,
}

fn answer_of(screen: &str) -> Option<Answer> {
    let flat = unwrapped(screen);
    if flat.contains(DIALOG) {
        Some(Answer::Dialog)
    } else if flat.contains(working_words()) {
        Some(Answer::Working)
    } else if flat.contains(UNRESOLVED) {
        Some(Answer::Unresolved)
    } else {
        None
    }
}

/// The repository `j80` on `main` with the linked worktrees `j80-idle` and `j80-other`, under `root`.
fn project(root: &Path) -> Result<(GitSandbox, PathBuf, PathBuf, PathBuf)> {
    let sandbox = GitSandbox::new(root)?;
    let repo = sandbox.root().join("j80");
    sandbox.git(sandbox.root(), &["init", "--quiet", &text(&repo)])?;
    sandbox.commit_file(&repo, "base.txt", "base\n", "base")?;
    let idle = sandbox.root().join("j80-idle");
    let other = sandbox.root().join("j80-other");
    for (branch, folder) in [("idle", &idle), ("other", &other)] {
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &text(folder),
                "main",
            ],
        )?;
    }
    Ok((sandbox, repo, idle, other))
}

/// Writes the stand-in under `dir` and answers the script's path.
///
/// The interpreter is a symlink to the system shell **named `claude`**, so the kernel puts a path ending in `claude` in
/// `argv[0]` and `agentlemancer_system::ps` attributes the process to Claude Code, as it does the harness's own stub.
/// The script writes Claude Code's status record for its own pid (`$$`) with `sessionId` and `cwd` — its launch folder —
/// and nothing else: no transcript, no hook. Then it reads control lines: `cd <folder>` moves the process's own working
/// folder (the record is left as it is), `end` removes the record and exits.
fn stand_in(dir: &Path) -> Result<PathBuf> {
    let libexec = dir.join("libexec");
    let bin = dir.join("bin");
    std::fs::create_dir_all(&libexec).with_context(|| format!("creating {}", libexec.display()))?;
    std::fs::create_dir_all(&bin).with_context(|| format!("creating {}", bin.display()))?;
    let interpreter = libexec.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &interpreter)
        .with_context(|| format!("linking {}", interpreter.display()))?;
    let script = bin.join("claude");
    let source = format!(
        r#"#!{interpreter}
# J80's stand-in Claude Code: a status record, no transcript, no hook.
session="$1"
sessions="$2"
mkdir -p "$sessions"
record="$sessions/$$.json"
printf '{{"pid":%s,"sessionId":"%s","cwd":"%s"}}\n' "$$" "$session" "$PWD" > "$record"
printf 'j80: ready\n'
while IFS= read -r line; do
  case "$line" in
    cd\ *)
      if cd "${{line#cd }}"; then printf 'j80: moved\n'; else printf 'j80: cd failed\n'; fi
      ;;
    end)
      rm -f "$record"
      printf 'j80: ended\n'
      exit 0
      ;;
    *) printf 'j80: ignored a line\n' ;;
  esac
done
"#,
        interpreter = interpreter.display()
    );
    agentlemancer_testkit::write_executable(&script, &source)
        .with_context(|| format!("writing {}", script.display()))?;
    Ok(script)
}

/// `state.json` with the stand-in's Session Buried by the user, nothing else: it has no Card while it runs.
fn bury_the_stand_in(harness: &Harness) -> Result<()> {
    let id = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(SESSION.to_owned()),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: std::collections::BTreeSet::new(),
        buried: std::collections::BTreeSet::from([id]),
        adopted: std::collections::BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let store = Store::open(harness.data_dir()).context("opening the temp tracking store")?;
    store.save(&tracking).context("saving the temp state.json")
}

/// Whether any file under `root` names `SESSION` — a transcript would put the stand-in in the Catalog.
fn names_the_session(root: &Path) -> Result<bool> {
    if !root.exists() {
        return Ok(false);
    }
    for entry in std::fs::read_dir(root).with_context(|| format!("listing {}", root.display()))? {
        let path = entry?.path();
        if path.to_string_lossy().contains(SESSION) || (path.is_dir() && names_the_session(&path)?)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j80_an_uncarded_agent_is_placed_by_its_working_folder_at_each_d() -> Result<()> {
    // S2-A5, `uncarded_folder_journey`.
    let harness = harness!();
    let (_sandbox, repo, idle, other) = project(&harness.work_dir().with_file_name("j80"))?;
    // Buried before the project is added, so `project add` keeps the standing it reads.
    bury_the_stand_in(&harness)?;
    harness.run_agentlemancer(&["project", "add", &text(&repo)])?;

    let script = stand_in(&harness.work_dir().with_file_name("j80-standin"))?;
    let sessions = harness.claude_home().join("sessions");
    let agent = harness.spawn_pane(
        Placement::NewTab,
        &idle,
        &[&text(&script), SESSION, &text(&sessions)],
    )?;
    harness.wait_for_text(agent, "the stand-in's ready line", |screen| {
        screen.contains("j80: ready")
    })?;
    if names_the_session(&harness.claude_home().join("projects"))? {
        bail!("the stand-in must have no Catalog entry: a file under projects/ names {SESSION}");
    }

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let rows = harness.wait_for_text(sidebar, "both worktree rows", |screen| {
        screen.contains("ψ idle") && screen.contains("ψ other")
    })?;
    if rows.contains("0e80c1aa") {
        bail!("a Buried Session has no Card and is never drawn:\n{rows}");
    }
    harness.select_worktree_row(sidebar, "ψ idle")?;

    // Launched inside the target: refused as working in it.
    harness.send(sidebar, "d")?;
    let screen =
        harness.wait_for_text(sidebar, "`d`'s answer with the stand-in inside", |screen| {
            answer_of(screen).is_some()
        })?;
    match answer_of(&screen) {
        Some(Answer::Working) => {}
        Some(Answer::Unresolved) => bail!(
            "a living Session whose process works inside the target is In by its working folder, not unresolved:\n{screen}"
        ),
        Some(Answer::Dialog) | None => {
            bail!("a living agent working in the target must refuse before any dialog:\n{screen}")
        }
    }
    harness.send(sidebar, "!")?;
    let notices = harness
        .wait_for_text(sidebar, "the refusal's full sentence under `!`", |screen| {
            let flat = unwrapped(screen);
            flat.contains(&format!("{}: {REFERENCE}", working_words())) && flat.contains(NOTHING)
        })
        .context("the refusal names the Session it found in the target")?;
    let flat = unwrapped(&notices);
    if !flat.contains(per_words("Buried", "hidden")) || !flat.contains("still running") {
        bail!("the refusal says the Session is Buried and still running:\n{notices}");
    }
    // The first `esc` closes the notices; the refusal's flash stays on the footer in its full
    // sentence, so a second `esc` with no overlay open clears it and the next answer is the next
    // `d`'s own. Keys are handled in order, so both are sent before the one wait.
    harness.send(sidebar, "\u{1b}")?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(
        sidebar,
        "the notices closed and the flash cleared",
        |screen| answer_of(screen).is_none(),
    )?;

    // The process moves into another worktree; its status record still says the target.
    harness.send_line(agent, &format!("cd {}", text(&other)))?;
    harness.wait_for_text(agent, "the stand-in to move", |screen| {
        screen.contains("j80: moved")
    })?;
    let record = std::fs::read_dir(&sessions)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.extension().is_some_and(|ext| ext == "json"))
        .context("the stand-in's status record")?;
    let recorded = std::fs::read_to_string(&record)?;
    if !recorded.contains(&format!("\"cwd\":\"{}\"", text(&idle))) {
        bail!("the record keeps its launch folder, the target:\n{recorded}");
    }

    harness.send(sidebar, "d")?;
    let screen = harness.wait_for_text(
        sidebar,
        "`d`'s answer with the stand-in elsewhere",
        |screen| answer_of(screen).is_some(),
    )?;
    match answer_of(&screen) {
        Some(Answer::Dialog) => {}
        Some(Answer::Working) => bail!(
            "the working folder is read at the key: a process now working in another worktree is Out, \
             whatever its status record says:\n{screen}"
        ),
        Some(Answer::Unresolved) | None => bail!(
            "a living Session whose process works in another worktree is Out by its working folder:\n{screen}"
        ),
    }
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the dialog closed on No", |screen| {
        !unwrapped(screen).contains(DIALOG)
    })?;
    if !idle.is_dir() {
        bail!("No removes nothing");
    }

    harness.send_line(agent, "end")?;
    Ok(())
}
