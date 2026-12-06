//! J19: a fresh omp — started with no `--resume` — is alive by its terminal breadcrumb between
//! its first reply and its second (Arc 13 criterion 43, QA-OMP-FRESH-FIRST-REPLY-DEAD, operator
//! ruling Q14; operator-written 2026-10-06).
//!
//! A real fresh omp, after its first reply, has its Session file written but not open, no argv
//! hint and — with no Integration installed — no hook claim (measured on Linux
//! and macOS). The one record naming its Session is the crumb omp keeps per terminal,
//! `<agentDir>/terminal-sessions/<tty id>`. In a private headless `WezTerm`, with no Integration:
//!
//! - the stub runs with no `--resume`, its depth-2 file written but not open, and has written no
//!   crumb yet: nothing ties the process to the Session, and the Card reads `Dead` (the control
//!   that proves the crumb, and nothing else, is what changes next);
//! - the stub writes its crumb, as a real omp does at startup: the Card reads `Unknown` — alive,
//!   identity unproven, never a state;
//! - the stub exits with its crumb still on disk: the Card reads `Dead` — a crumb is not liveness.
//!
//! **The live arm** (bugfix-1), run only when `AGENTLEMANCER_E2E_LOCAL_MODEL=host:port`
//! names the LOCAL model (unset: it says it is skipped): a REAL fresh omp, no prompt, holding no
//! session file (`/proc/<pid>/fd`); the journey tracks the Session its real crumb names. No event
//! file exists at any step. The crumb alone reads `Unknown`; moved aside, `Dead`; back,
//! `Unknown`; after `/exit`, with the crumb left behind, `Dead`.
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e -- --ignored omp_fresh_journey --test-threads=1
//! ```

use std::fs;
use std::path::Path;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::live_omp::{self, Control};
use agentlemancer_e2e::live_sandbox;
use agentlemancer_e2e::{Harness, PLAIN_LOOK, Placement, agent_row};
use anyhow::Result;

/// The fresh Session's id — the uuid in its file name and the Catalog's id. Never on argv.
const SESSION_ID: &str = "01a107c3-78d2-706b-991e-cc4d842ea131";

/// The Card's title, from the file's line-1 title slot.
const CARD_TITLE: &str = "J19 Fresh Session";

/// The six states a Card can be in.
const STATES: [CardState; 6] = [
    CardState::Dead,
    CardState::Busy,
    CardState::Waiting,
    CardState::Idle,
    CardState::Unknown,
    CardState::Done,
];

/// Writes the depth-2 file omp leaves after a fresh Session's first reply: line 1 the 256-byte
/// title slot, line 2 the `session` header.
fn write_omp_session(agent_dir: &Path, cwd: &str) -> Result<()> {
    let sessions_dir = agent_dir.join("sessions").join("-j19-project-");
    fs::create_dir_all(&sessions_dir)?;
    let bare = format!(
        r#"{{"type":"title","v":1,"title":"{CARD_TITLE}","source":"auto","updatedAt":"2026-01-01T00:00:00Z","pad":""}}"#
    );
    let title_slot = format!(
        "{}{}}}",
        &bare[..bare.len() - 1],
        " ".repeat(256usize.saturating_sub(bare.len()))
    );
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{SESSION_ID}","timestamp":"2026-01-01T00:00:00.000Z","cwd":"{cwd}"}}"#
    );
    fs::write(
        sessions_dir.join(format!("2026-01-01T00-00-00-000Z_{SESSION_ID}.jsonl")),
        format!("{title_slot}\n{header}\n"),
    )?;
    Ok(())
}

/// The state the J19 Card is drawn in: the state whose glyph opens the Card's row in that
/// state's place (`ADR-0035`) — Busy in Working, Waiting and Done in Needs you, Idle,
/// Unknown and Dead a quiet row under its worktree. `None` while the Card is not on screen.
fn card_state(text: &str) -> Option<CardState> {
    STATES
        .into_iter()
        .find(|state| agent_row(text, *state, CARD_TITLE).is_some())
}

/// Waits until the J19 Card is drawn in `state`.
fn wait_state(harness: &Harness, ag: u64, state: CardState) -> Result<()> {
    harness
        .wait_for_text(ag, &format!("the J19 Card to read {state:?}"), |text| {
            card_state(text) == Some(state)
        })
        .map(|_| ())
}

#[test]
#[ignore = "J19 needs a real private WezTerm mux"]
fn j19_a_fresh_omp_is_alive_by_its_terminal_breadcrumb() -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    let agent_dir = harness.omp_agent_dir();
    write_omp_session(&agent_dir, &harness.work_dir().to_string_lossy())?;
    harness.track_omp(&[SESSION_ID])?;

    let omp_pane = harness.start_fresh_omp_fixture(Placement::NewTab, SESSION_ID)?;
    // The stub is running: its start is not later than this instant (see the crumb's gate below).
    let stub_up = std::time::SystemTime::now();
    let ag = harness.start_agentlemancer(Placement::NewTab)?;

    // Control — no crumb, no argv, no open file: nothing names this process's Session.
    wait_state(&harness, ag, CardState::Dead)?;

    // The crumb omp writes for its terminal: alive, identity unproven — Unknown. A crumb names its Session only when
    // its mtime is after the process's start (ADR-0028's 2026-11-16 amendment: after `latest` for a fine start,
    // after `earliest` for a whole-second one), so the stub writes it once the clock has cleared the widest start
    // interval (a wait on the clock, never a sleep): the journey's assertions are unchanged, and the boundary
    // cases are pinned by the gather's inline tests.
    harness.wait_past_process_start(stub_up)?;
    harness.send_line(omp_pane, "crumb")?;
    harness.wait_for_text(omp_pane, "the stub to write its crumb", |text| {
        text.contains("e2e: crumb ")
    })?;
    wait_state(&harness, ag, CardState::Unknown)?;

    // The process is gone and its crumb stays behind: Dead.
    harness.send_line(omp_pane, "end")?;
    harness.wait_for("the stub's pane to close", |h| {
        Ok(h.panes()?
            .iter()
            .all(|pane| pane.pane_id != omp_pane)
            .then_some(()))
    })?;
    let crumbs = fs::read_dir(agent_dir.join("terminal-sessions"))?.count();
    anyhow::ensure!(
        crumbs == 1,
        "the crumb outlives its process ({crumbs} crumbs)"
    );
    wait_state(&harness, ag, CardState::Dead)?;
    Ok(())
}

/// J19's live arm (bugfix-1): a REAL fresh omp, no prompt, no Integration. Its
/// breadcrumb is the only channel: the data dir holds no event file for the Session at any step,
/// and omp holds no session file open (`/proc/<pid>/fd`), so no fd identity can exist.
#[test]
#[ignore = "J19's live arm needs a real private WezTerm mux, a real omp and the LOCAL model"]
fn j19_live_a_real_fresh_omp_is_alive_by_its_real_breadcrumb() -> Result<()> {
    let Some(arm) = live_omp::live_arm("J19")? else {
        return Ok(());
    };
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    live_omp::configure(&harness, &arm.host, true)?;
    // `live_omp::omp_card_state` reads the harness word, which only plain's M row draws.
    harness.write_config(PLAIN_LOOK)?;
    let canary = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("live-omp-sandbox-canary-{}", std::process::id()));
    live_sandbox::prove_sandbox(&harness, &arm.bwrap, &canary)?;
    let omp_pane = live_omp::spawn_omp(&harness, &arm, &harness.work_dir())?;
    let (crumb, session) =
        harness.wait_for("omp's fresh breadcrumb", |h| Ok(live_omp::breadcrumb(h)))?;
    let pid = harness.wait_for("the real omp's pid", |h| Ok(live_omp::omp_pid(h)))?;
    // One complete observation of the live omp's fds; a failed read is retried, never absence.
    let held = harness.wait_for("a complete observation of omp's fds", |_| {
        live_omp::session_fds(pid).map(Some)
    })?;
    anyhow::ensure!(
        held.is_empty(),
        "a fresh, unprompted omp holds no session file, but pid {pid} holds {held:?}"
    );
    harness.track_omp(&[&session])?;
    let ag = harness.start_agentlemancer(Placement::NewTab)?;
    let control = |h: &Harness| -> Result<Control> {
        if let Control::Unobserved(error) = live_omp::no_event_file(h, &session)? {
            return Ok(Control::Unobserved(error));
        }
        match live_omp::session_fds(pid) {
            Ok(held) if held.is_empty() => Ok(Control::Held),
            Ok(held) => anyhow::bail!("omp opened a session file: {held:?}"),
            Err(error) => Ok(Control::Unobserved(error)),
        }
    };

    // The crumb alone: alive, identity unproven — Unknown.
    live_omp::wait_card(
        &harness,
        ag,
        CardState::Unknown,
        live_omp::MODEL_WAIT,
        control,
    )?;

    // The removal control: the crumb moved aside, nothing names the Session — Dead; moved
    // back, alive again. omp does not rewrite its crumb while idle.
    let aside = harness.omp_agent_dir().join("crumb-aside");
    fs::rename(&crumb, &aside)?;
    live_omp::wait_card(&harness, ag, CardState::Dead, live_omp::MODEL_WAIT, control)?;
    fs::rename(&aside, &crumb)?;
    live_omp::wait_card(
        &harness,
        ag,
        CardState::Unknown,
        live_omp::MODEL_WAIT,
        control,
    )?;

    // omp exits; its stale crumb stays and reads Dead.
    harness.send(omp_pane, "/exit")?;
    harness.send(omp_pane, "\r")?;
    harness.wait_for_within("the real omp's pane to close", live_omp::MODEL_WAIT, |h| {
        Ok(h.panes()?
            .iter()
            .all(|pane| pane.pane_id != omp_pane)
            .then_some(()))
    })?;
    anyhow::ensure!(crumb.is_file(), "omp's crumb outlives its process");
    live_omp::wait_card(&harness, ag, CardState::Dead, live_omp::MODEL_WAIT, |h| {
        live_omp::no_event_file(h, &session)
    })?;
    Ok(())
}
