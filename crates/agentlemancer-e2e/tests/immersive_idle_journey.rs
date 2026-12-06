//! **J52 — the held first gather and the idle mascot** (Arc 20 slice 6, acceptance P6.4, ADR-0054
//! decisions 3 and 5).
//!
//! 1. **The held first gather.** A `wezterm` wrapper on agentlemancer's `PATH` holds each `wezterm cli
//!    list` / `cli list-clients` call until the journey opens its gate (a file the wrapper waits for — the
//!    fixture's wait, not the test's) **or** `frame_record::GATE_HOLD_MS` has passed — inside agentlemancer's
//!    own 2 s call deadline, because a call it had to kill would end the title by timing and not by the
//!    journey's release (D19). Immersive draws the title screen (`Waiting for the first observation`) with
//!    the footer under it; help opens and closes over it, a resize keeps it, a world action (`s`, Summon)
//!    says `Still reading Sessions` and is not queued; opening the gate dismisses the title at once and
//!    nothing was spawned. The wrapper's log must then show the call in progress at the release hearing
//!    **that** release, none outliving the deadline. Plain, over the same hold, draws today's `observing the
//!    first tick...` and no title.
//! 2. **The mascot speaks the truth.** Over Claude Code's native fixture C7 (tracked, Dead, its cost
//!    in `I`), immersive at 92 columns: after a minute without input the necromancer's first bout
//!    says `Your party has spent <amount>.` with exactly `I`'s cost; tracking a second Session whose
//!    cost is not yet known removes the sentence at once, while the bout still runs.
//!
//! `#[ignore]`d like every journey; the first bout takes the protocol's minute of idle (a wait on
//! the screen, bounded, never a sleep).

#[path = "../../agentlemancer-agents/tests/support/claude_oracle.rs"]
mod claude_oracle;
#[path = "support/frame_record.rs"]
mod frame_record;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agentlemancer_e2e::{Harness, Placement, info_overlay_open, window_cols_lua};
use anyhow::{Context as _, Result, anyhow, ensure};

const COLS: u16 = 92;
const WAIT: &str = "Waiting for the first observation";
const P91: &str = "/work/project-91d248fb";
const C7: &str = "8aa25d28-12c8-489c-99e2-f827388352a6";
const C7A: &str = "agent-83e82020927e543d7";

/// The wrapper that holds `wezterm cli list` and `list-clients` until `gate` exists or the bound passes,
/// then runs the real one and logs `<start> <end> <gate> <argv>` (`frame_record::wrapper_script`).
fn hold_list(shims: &Path, gate: &Path, log: &Path) -> Result<()> {
    let real = Harness::wezterm_dir()
        .context("the run's wezterm directory")?
        .join("wezterm");
    let path = shims.join("wezterm");
    agentlemancer_testkit::write_executable(
        &path,
        &frame_record::wrapper_script(&real, gate, log),
    )?;
    Ok(())
}

/// Opens the gate and answers the wall nanoseconds it was opened at, taken first so the call in progress at
/// that instant is the one that must hear it.
fn open_gate(gate: &Path) -> Result<u128> {
    let at = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    fs::write(gate, "")?;
    Ok(at)
}

/// D19: the title ended by **this** release — the call in progress at it heard it (`released`), and no held
/// call outlived agentlemancer's own call deadline (it would have been killed and its snapshot accepted).
fn release_was_heard(log: &Path, released_at: u128) -> Result<()> {
    let invocations = frame_record::parse_wrapper_log(&fs::read_to_string(log)?)?;
    frame_record::check_held(&frame_record::leading_calls(&invocations), released_at)
        .context("the first gather's hold")
}

fn held(look: &str) -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let shims = scratch.path().join("shims");
    fs::create_dir_all(&shims)?;
    let (gate, log) = (
        scratch.path().join("gate"),
        scratch.path().join("wezterm.log"),
    );
    hold_list(&shims, &gate, &log)?;
    let Some(harness) = Harness::start_with_mux_lua_and_path_shims(&window_cols_lua(COLS), &shims)?
    else {
        return Ok(());
    };
    harness.write_config_verbatim(&format!("[theme]\nmode = \"{look}\"\n"))?;
    // A shell pane beside it: the sidebar has a neighbour to resize against.
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let sidebar = harness.start_agentlemancer(Placement::SidebarOf(shell))?;
    // Every step below must finish while the first gather is still held (about 3 s: two calls of at most
    // `GATE_HOLD_MS`); a step that finds the title gone says what the wrapper's log shows.
    let steps = || -> Result<()> {
        let screen = harness.text(sidebar)?;
        if look == "plain" {
            ensure!(
                screen.contains("observing the first tick..."),
                "plain's startup is today's:\n{screen}"
            );
            ensure!(!screen.contains(WAIT), "plain draws no title:\n{screen}");
            return Ok(());
        }
        ensure!(
            screen.contains(WAIT),
            "the title screen while the gather is held:\n{screen}"
        );
        // Help works over it.
        harness.send(sidebar, "?")?;
        harness.wait_for_text(sidebar, "the key map over the title", |text| {
            text.contains("NAVIGATE")
        })?;
        harness.send(sidebar, "\u{1b}")?;
        harness.wait_for_text(sidebar, "the title again", |text| text.contains(WAIT))?;
        // A resize keeps it.
        harness.resize_to(sidebar, 60)?;
        harness.wait_for_text(sidebar, "the title after a resize", |text| {
            text.contains(WAIT)
        })?;
        // A world action is refused, not queued.
        harness.send(sidebar, "s")?;
        harness.wait_for_text(sidebar, "the refusal", |text| {
            text.contains("Still reading Sessions")
        })?;
        ensure!(
            !harness.text(sidebar)?.contains("j/k pick"),
            "no Summon picker opened"
        );
        Ok(())
    };
    steps().with_context(|| {
        format!(
            "the journey's steps outlived the hold? the wrapper's log:\n{}",
            fs::read_to_string(&log).unwrap_or_default()
        )
    })?;
    // The gate opens: the title goes at once — and by this release, not by the gate's own end.
    let opened = Instant::now();
    let released_at = open_gate(&gate)?;
    let gone = if look == "plain" {
        "observing the first tick..."
    } else {
        WAIT
    };
    harness.wait_for_text(sidebar, "the title dismissed by the first gather", |text| {
        !text.contains(gone)
    })?;
    let dismissed = opened.elapsed();
    ensure!(
        dismissed < Duration::from_secs(5),
        "the title outstayed the first gather by {dismissed:?}"
    );
    release_was_heard(&log, released_at)?;
    if look == "plain" {
        return Ok(());
    }
    let screen = harness.text(sidebar)?;
    ensure!(
        !screen.contains("j/k pick"),
        "nothing queued opened later:\n{screen}"
    );
    ensure!(
        harness.stub_invocations()?.is_empty(),
        "nothing was spawned: {:?}",
        harness.stub_invocations()?
    );
    // Quit works.
    harness.send(sidebar, "q")?;
    harness.wait_for("agentlemancer to quit", |h| {
        Ok((!h.panes()?.iter().any(|pane| pane.pane_id == sidebar)).then_some(()))
    })?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j52_a_held_first_gather_draws_the_title_and_refuses_world_actions() -> Result<()> {
    held("immersive")?;
    held("plain")
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger/projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(
            Path::new(P91),
        ))
}

fn relocated(bytes: &[u8], folder: &Path) -> Result<Vec<u8>> {
    Ok(String::from_utf8(bytes.to_vec())?
        .replace(P91, &folder.to_string_lossy())
        .into_bytes())
}

/// Lays C7, its subagent and a survivor for every Session it names (J50's `lay_c7`), and tracks C7.
fn lay_c7(harness: &Harness) -> Result<()> {
    let work = harness.work_dir();
    let dir = harness
        .claude_home()
        .join("projects")
        .join(agentlemancer_agents::claude_code::project_dir_name(&work));
    fs::create_dir_all(&dir)?;
    let main = relocated(&fs::read(fixtures().join(format!("{C7}.jsonl")))?, &work)?;
    let path = dir.join(format!("{C7}.jsonl"));
    fs::write(&path, &main)?;
    for id in claude_oracle::named_ids(&main, C7)
        .map_err(|at| anyhow!("line {} of C7 is not a record", at.0))?
    {
        let survivor = dir.join(format!("{id}.jsonl"));
        if !survivor.exists() {
            fs::write(&survivor, claude_oracle::survivor(&id))?;
        }
    }
    let subagents = path.with_extension("").join("subagents");
    fs::create_dir_all(&subagents)?;
    for name in [format!("{C7A}.jsonl"), format!("{C7A}.meta.json")] {
        let bytes = fs::read(fixtures().join(C7).join("subagents").join(&name))?;
        fs::write(subagents.join(&name), relocated(&bytes, &work)?)?;
    }
    harness.track(&[C7])
}

/// The dollar amount on `I`'s cost line (`~$107.42`, `$0.00`, `<$0.01`).
fn cost_of(info: &str) -> Option<String> {
    let line = info
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("cost"))?;
    let at = line.find('$')?;
    let start = line[..at].rfind([' ', ':']).map_or(0, |space| space + 1);
    let amount: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    Some(amount.trim_end_matches([',', '·']).to_owned())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j52_the_mascot_speaks_the_partys_true_spend_and_falls_silent_when_it_stops_being_true()
-> Result<()> {
    let Some(harness) = Harness::start_with_mux_lua(&window_cols_lua(COLS))? else {
        return Ok(());
    };
    harness.write_config_verbatim("[theme]\nmode = \"immersive\"\n[list]\nanimation = \"on\"\n")?;
    lay_c7(&harness)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    // C7's cost as `I` shows it, once its first read is held.
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    harness.wait_for_text(sidebar, "the info overlay", info_overlay_open)?;
    let amount = harness.wait_for("C7's cost in `I`", |h| {
        let info = h.read_info(sidebar)?;
        Ok(cost_of(&info).filter(|amount| !amount.contains('?')))
    })?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the overlay closed", |text| {
        !info_overlay_open(text)
    })?;
    // A minute idle: the first bout speaks the first true sentence — the party's spend.
    let screen = harness.wait_for_within(
        "the mascot's first bout to speak",
        Duration::from_secs(95),
        |h| {
            let text = h.text(sidebar)?;
            Ok(text.contains("Your party has spent").then_some(text))
        },
    )?;
    let spoke = Instant::now();
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.contains("Your party has spent"))
        .context("the bubble's line")?;
    let bubble: String = lines[at..lines.len().min(at + 3)].join(" ");
    ensure!(
        bubble.contains(&format!("{amount}.")),
        "the bubble says I's own cost {amount}: {bubble:?}\n{screen}"
    );
    // A second Session, its cost not yet known: the sentence goes at once, not replaced.
    harness.write_transcript("j52-newcomer", "a new member")?;
    harness.track(&[C7, "j52-newcomer"])?;
    let tracked = spoke.elapsed();
    harness.wait_for_text(sidebar, "the spend sentence removed", |text| {
        !text.contains("Your party has spent")
    })?;
    let removed = spoke.elapsed();
    ensure!(
        tracked < Duration::from_millis(2_500) && removed < Duration::from_millis(4_500),
        "the removal must be seen while the bout still speaks (tracked at {tracked:?}, removed at \
         {removed:?} after the sentence appeared; speech ends 5 s after it began)"
    );
    // The party is every tracked Card (D12): the sentence goes at the reload of the
    // tracking, and the newcomer's Card is listed by the next gather — after it.
    let listed = harness.wait_for_text(sidebar, "the new member listed", |text| {
        text.contains("a new member")
    })?;
    ensure!(
        !listed.contains("Your party has spent"),
        "the sentence does not return while a member's cost is unknown:\n{listed}"
    );
    Ok(())
}
