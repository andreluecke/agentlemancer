//! J18: an omp Session becomes a Card and its state follows the pane title — but only while
//! the pane's process provably owns the Session (criteria 11 and 16c; ADR-0028).
//!
//! In a private headless `WezTerm`, with no Integration installed:
//!
//! - the omp stub runs as `omp --resume <id>` (the argv hint `session_in_argv` accepts) with
//!   its depth-2 session file written but NOT open: the Card is alive and reads `Unknown`, even
//!   under an idle `π >` title (hint-only identity never takes a title's word);
//! - the stub append-opens the file (the identity-proven shape): the same title now reads
//!   `Idle`, and the title's CHANGES drive the state across polls — spinner frames `Busy`,
//!   `π !` `Waiting`; `π:` (titleState off), a title without `π`, an unknown `π ?` and a
//!   bidi-hostile one read `Unknown`, never `Idle`;
//! - the stub closes the file: an idle title falls back to `Unknown` (Idle → Unknown observed);
//! - a REAL `omp` started with no prompt (its idle `π >` title needs no model call, M7) and a
//!   plain shell pane titled `π > idle` never mint or claim an omp Card;
//! - the stub exits: the Card reads `Dead` whatever the pane's last title said.
//!
//! **The live arm** (bugfix-1), run only when `AGENTLEMANCER_E2E_LOCAL_MODEL=host:port`
//! names the LOCAL model (unset: it says it is skipped): a REAL fresh omp, its private agent dir
//! naming only that model, is prompted for one `bash` call `cat gate` on a private FIFO. With no
//! Integration (no event file at any step) the blocked call reads `Busy` by the spinner title
//! and, after release, `Idle` by the `π >` title. Then, in a fresh harness with the Integration
//! installed and `tui.titleState` off (the title `π:` throughout), the same blocked call reads
//! `Busy` on events alone — on a frame known to include the delivery, the Session's newest
//! delivery by the event log's order key (ADR-0039's pid order, not the physical last line) its
//! bash `tool_execution_start` — the turn's end `Done`, and a Jump to the pane `Idle`.
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e -- --ignored omp_title_journey --test-threads=1
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::live_omp::{self, Control, LiveArm};
use agentlemancer_e2e::live_sandbox;
use agentlemancer_e2e::{Harness, PLAIN_LOOK, Placement, agent_row, agent_rows};
use anyhow::{Result, anyhow};

/// The session id — the uuid in the file name, the Catalog's id, and the stub's `--resume`.
const SESSION_ID: &str = "a1b2c3d4-e5f6-4890-8bcd-ef1234567890";

/// The Card's title, from the file's line-1 title slot — what the sidebar renders.
const CARD_TITLE: &str = "J18 Test Session";

/// The six states a Card can be in.
const STATES: [CardState; 6] = [
    CardState::Dead,
    CardState::Busy,
    CardState::Waiting,
    CardState::Idle,
    CardState::Unknown,
    CardState::Done,
];

/// Writes a depth-2 omp session file under `agent_dir`: line 1 the measured 256-byte title
/// slot (padded inside the object with spaces), line 2 the `session` header whose
/// own (stale) `title` the slot overrides.
fn write_omp_session(agent_dir: &Path, slug: &str, session_id: &str, cwd: &str) -> Result<()> {
    let sessions_dir = agent_dir.join("sessions").join(slug);
    fs::create_dir_all(&sessions_dir)?;
    let filename = format!("2026-01-01T00-00-00-000Z_{session_id}.jsonl");
    let bare = format!(
        r#"{{"type":"title","v":1,"title":"{CARD_TITLE}","source":"user","updatedAt":"2026-01-01T00:00:00Z","pad":""}}"#
    );
    let title_slot = format!(
        "{}{}}}",
        &bare[..bare.len() - 1],
        " ".repeat(256usize.saturating_sub(bare.len()))
    );
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{session_id}","timestamp":"2026-01-01T00:00:00.000Z","cwd":"{cwd}","title":"stale header title"}}"#
    );
    fs::write(
        sessions_dir.join(filename),
        format!("{title_slot}\n{header}\n"),
    )?;
    Ok(())
}

/// The state the J18 Card is drawn in: the state whose glyph opens the Card's row in that
/// state's place (`ADR-0035`) — Busy in Working, Waiting and Done in Needs you, Idle,
/// Unknown and Dead a quiet row under its worktree. agentlemancer is alone in its tab, `MUX_COLS`
/// wide: M, the list alone. `None` while the Card is not on screen.
fn card_state(text: &str) -> Option<CardState> {
    STATES
        .into_iter()
        .find(|state| agent_row(text, *state, CARD_TITLE).is_some())
}

/// How many omp Cards the sidebar shows: agent rows — attention and quiet alike — whose harness
/// column reads `om` (M draws it on both).
fn omp_cards(text: &str) -> usize {
    agent_rows(text)
        .into_iter()
        .filter(|row| row.split_whitespace().any(|word| word == "om"))
        .count()
}

/// Sets the stub pane's title and waits until the mux reports exactly that title.
fn set_title(harness: &Harness, pane: u64, title: &str) -> Result<()> {
    harness.send_line(pane, &format!("title {title}"))?;
    harness.wait_for(&format!("pane {pane} titled {title:?}"), |h| {
        Ok((h.pane(pane)?.title == title).then_some(()))
    })
}

/// Waits until the J18 Card is drawn in `state`.
fn wait_state(harness: &Harness, ag: u64, state: CardState) -> Result<()> {
    harness
        .wait_for_text(ag, &format!("the J18 Card to read {state:?}"), |text| {
            card_state(text) == Some(state)
        })
        .map(|_| ())
}

#[test]
#[ignore = "J18 needs a real private WezTerm mux"]
fn j18_the_omp_pane_title_follows_the_session_state() -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    // `omp_cards` counts the harness word, which only plain's M row draws on its first line.
    harness.write_config(PLAIN_LOOK)?;
    let work_dir = harness.work_dir().join("j18");
    fs::create_dir_all(&work_dir)?;
    let agent_dir = harness.omp_agent_dir();
    write_omp_session(
        &agent_dir,
        "-j18-project-",
        SESSION_ID,
        &work_dir.to_string_lossy(),
    )?;
    harness.track_omp(&[SESSION_ID])?;

    let omp_pane = harness.start_omp_fixture(Placement::NewTab, SESSION_ID)?;
    let ag = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(ag, "the J18 Card", |text| text.contains(CARD_TITLE))?;

    // Phase 1 — hint only (argv `--resume <id>`, no file open): alive, Unknown, and an idle
    // title does not make it Idle.
    wait_state(&harness, ag, CardState::Unknown)?;
    set_title(&harness, omp_pane, "π > j18")?;

    // Phase 2 — the file is open: the SAME title now reads Idle. Observing Idle only after
    // `open` is what proves phase 1's Unknown was the gate, not a slow poll.
    harness.send_line(omp_pane, "open")?;
    harness.wait_for_text(omp_pane, "the stub to open its file", |t| {
        t.contains("e2e: opened")
    })?;
    wait_state(&harness, ag, CardState::Idle)?;

    // Title CHANGES across polls drive the state.
    set_title(&harness, omp_pane, "π ⠋ j18")?;
    wait_state(&harness, ag, CardState::Busy)?;
    set_title(&harness, omp_pane, "π ! j18")?;
    wait_state(&harness, ag, CardState::Waiting)?;
    set_title(&harness, omp_pane, "π ⠙ j18")?;
    wait_state(&harness, ag, CardState::Busy)?;
    for unknown in ["π: j18", "plain title", "π ? j18", "\u{202e}π > j18"] {
        set_title(&harness, omp_pane, "π > j18")?;
        wait_state(&harness, ag, CardState::Idle)?;
        set_title(&harness, omp_pane, unknown)?;
        wait_state(&harness, ag, CardState::Unknown)?;
    }

    // Phase 3 — the file is closed again: identity is back to the hint, Idle falls to Unknown.
    set_title(&harness, omp_pane, "π > j18")?;
    wait_state(&harness, ag, CardState::Idle)?;
    harness.send_line(omp_pane, "close")?;
    harness.wait_for_text(omp_pane, "the stub to close its file", |t| {
        t.contains("e2e: closed")
    })?;
    wait_state(&harness, ag, CardState::Unknown)?;

    // Phase 4 — a plain shell pane wearing omp's idle title is not omp.
    let shell = harness.spawn_pane(
        Placement::NewTab,
        &work_dir,
        &["/bin/sh", "-c", "printf '\\033]0;π > idle\\007'; exec cat"],
    )?;
    harness.wait_for("the shell pane's π title", |h| {
        Ok((h.pane(shell)?.title == "π > idle").then_some(()))
    })?;

    // Phase 5 — a REAL omp with no prompt: idle title, no Session file, so no Card.
    match live_omp::real_omp() {
        Some(omp) => {
            fs::write(
                agent_dir.join("config.yml"),
                "setupVersion: 2\nmemory:\n  backend: off\n",
            )?;
            let omp = omp.to_string_lossy().into_owned();
            let real = harness.spawn_pane(
                Placement::NewTab,
                &work_dir,
                &["/usr/bin/env", "OMP_SKIP_SETUP=1", &omp],
            )?;
            harness.wait_for("the real omp's idle title", |h| {
                Ok(h.pane(real)?.title.starts_with("π >").then_some(()))
            })?;
        }
        None if std::env::var_os("AGENTLEMANCER_E2E_REQUIRE").is_some() => {
            return Err(anyhow!("J18 phase 5 needs a real `omp` on PATH"));
        }
        None => eprintln!("J18: no real `omp` on PATH — phase 5 skipped"),
    }
    // Neither foreign pane minted or claimed an omp Card; ours still reads hint-only Unknown.
    harness.wait_for_text(ag, "one omp Card, still Unknown", |text| {
        omp_cards(text) == 1 && card_state(text) == Some(CardState::Unknown)
    })?;

    // Phase 6 — the process is gone: Dead, whatever the pane's last title said. The stub exits
    // and the mux closes its pane, so the wait is on the pane's absence from the listing (its
    // screen text is gone with it), then on the Card.
    harness.send_line(omp_pane, "open")?;
    wait_state(&harness, ag, CardState::Idle)?;
    harness.send_line(omp_pane, "end")?;
    harness.wait_for("the stub's pane to close", |h| {
        Ok(h.panes()?
            .iter()
            .all(|pane| pane.pane_id != omp_pane)
            .then_some(()))
    })?;
    wait_state(&harness, ag, CardState::Dead)?;
    Ok(())
}

/// J18's live arm (bugfix-1): a REAL omp, one FIFO-blocked `bash` turn, each channel
/// proven alone — first the title with no Integration (no event file at any step), then the
/// Integration's events with `tui.titleState` off (no title state at all).
#[test]
#[ignore = "J18's live arm needs a real private WezTerm mux, a real omp and the LOCAL model"]
fn j18_live_a_real_omp_turn_reads_busy_by_title_then_by_events_alone() -> Result<()> {
    let Some(arm) = live_omp::live_arm("J18")? else {
        return Ok(());
    };
    live_title_phase(&arm)?;
    live_events_phase(&arm)
}

/// A started real omp in a fresh harness: its pane, the FIFO its turn will read, the Session its
/// breadcrumb names (tracked), and the sidebar started after the tracking, with its tick trace.
struct Live {
    harness: Harness,
    omp_pane: u64,
    fifo: PathBuf,
    session: String,
    sidebar: u64,
    trace: PathBuf,
}

fn start_live(harness: Harness, arm: &LiveArm) -> Result<Live> {
    let fifo = live_omp::make_fifo(&harness.work_dir())?;
    live_sandbox::prove_sandbox(&harness, &arm.bwrap, &sandbox_canary())?;
    let omp_pane = live_omp::spawn_omp(&harness, arm, &harness.work_dir())?;
    let (_, session) =
        harness.wait_for("omp's fresh breadcrumb", |h| Ok(live_omp::breadcrumb(h)))?;
    harness.track_omp(&[&session])?;
    let trace = harness.data_dir().join("j18-tick-trace.jsonl");
    let sidebar = live_omp::start_traced_agentlemancer(&harness, &trace)?;
    Ok(Live {
        harness,
        omp_pane,
        fifo,
        session,
        sidebar,
        trace,
    })
}

/// The sandbox canary's path: under `CARGO_TARGET_TMPDIR`, outside every harness root.
fn sandbox_canary() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("live-omp-sandbox-canary-{}", std::process::id()))
}

/// The one omp Card's state on a screen read after [`live_omp::wait_fresh_frame`] since
/// `since`: a reading known to include everything delivered by `since`.
fn fresh_state(
    live: &Live,
    since: i64,
    control: impl FnMut(&Harness) -> Result<Control>,
) -> Result<(Option<CardState>, String)> {
    live_omp::wait_fresh_frame(
        &live.harness,
        live.sidebar,
        &live.trace,
        since,
        BACKGROUND_AFTER,
        control,
    )?;
    let screen = live.harness.sidebar(live.sidebar)?.text().to_owned();
    Ok((live_omp::omp_card_state(&screen), screen))
}

/// Sends the FIFO prompt and waits until omp's own session file shows the read of THIS FIFO
/// started, checking `control` at every probe; answers when that was seen.
fn prompt_until_blocked(
    live: &Live,
    control: impl FnMut(&Harness) -> Result<Control>,
) -> Result<Instant> {
    live.harness.send(live.omp_pane, live_omp::FIFO_PROMPT)?;
    live.harness.send(live.omp_pane, "\r")?;
    let cwd = live.harness.work_dir();
    live_omp::wait_controlled(
        &live.harness,
        "omp's session file to record the `cat gate` bash call starting",
        live_omp::MODEL_WAIT,
        control,
        |h| {
            Ok(live_omp::fifo_read_started(
                h,
                &live.session,
                &cwd,
                &live.fifo,
            ))
        },
    )?;
    Ok(Instant::now())
}

/// Releases the FIFO inside what is left of the window, which must lie well inside the 60 s at
/// which omp's `bash` tool backgrounds itself; a FIFO nobody reads fails at the
/// window's end rather than hanging.
fn release_in_window(live: &Live, started: Instant) -> Result<()> {
    let held = started.elapsed();
    let Some(left) = BACKGROUND_AFTER.checked_sub(held) else {
        anyhow::bail!(
            "the blocked window ran {held:?}, past omp's {BACKGROUND_AFTER:?} backgrounding margin"
        );
    };
    live_omp::release_fifo(&live.fifo, left)
}

/// Well inside omp's 60 s `bash` backgrounding.
const BACKGROUND_AFTER: Duration = Duration::from_secs(45);

/// A control whose observation is the whole check: `Held` is success, `Unobserved` an error.
fn observed(control: Result<Control>) -> Result<()> {
    match control? {
        Control::Held => Ok(()),
        Control::Unobserved(error) => Err(error),
    }
}

fn live_title_phase(arm: &LiveArm) -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    live_omp::configure(&harness, &arm.host, true)?;
    // `live_omp::omp_card_state` reads the harness word, which only plain's M row draws.
    harness.write_config(PLAIN_LOOK)?;
    let live = start_live(harness, arm)?;
    let control = |h: &Harness| live_omp::no_event_file(h, &live.session);
    let started = prompt_until_blocked(&live, control)?;
    // The bash call is still blocked on the FIFO (nothing has written it): Busy, by the title,
    // on a frame drawn from a gather begun after the tool start was on disk.
    let since = live_omp::unix_millis_now()?;
    let (state, screen) = fresh_state(&live, since, control)?;
    let title = live.harness.pane(live.omp_pane)?.title;
    anyhow::ensure!(
        state == Some(CardState::Busy) && live_omp::busy_title(&title),
        "while the bash call is blocked, Busy by the busy title; found {state:?} under \
         {title:?}:\n{screen}"
    );
    observed(control(&live.harness))?;
    release_in_window(&live, started)?;
    live_omp::wait_card(
        &live.harness,
        live.sidebar,
        CardState::Idle,
        live_omp::MODEL_WAIT,
        control,
    )?;
    let title = live.harness.pane(live.omp_pane)?.title;
    anyhow::ensure!(
        title.starts_with("π >"),
        "Idle by the idle title, found {title:?}"
    );
    observed(control(&live.harness))
}

fn live_events_phase(arm: &LiveArm) -> Result<()> {
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    live_omp::configure(&harness, &arm.host, false)?;
    // `live_omp::omp_card_state` reads the harness word, which only plain's M row draws.
    harness.write_config(PLAIN_LOOK)?;
    harness.run_agentlemancer(&["integration", "install", "omp", "--yes"])?;
    let live = start_live(harness, arm)?;
    let stateless = |h: &Harness| -> Result<Control> {
        let title = match h.pane(live.omp_pane) {
            Ok(pane) => pane.title,
            Err(error) => return Ok(Control::Unobserved(error)),
        };
        anyhow::ensure!(
            title.starts_with("π:"),
            "tui.titleState off: omp's title carries no state, found {title:?}"
        );
        Ok(Control::Held)
    };
    let started = prompt_until_blocked(&live, stateless)?;
    live_omp::wait_controlled(
        &live.harness,
        "the newest delivery by the event log's order key to be the bash tool_execution_start",
        BACKGROUND_AFTER,
        stateless,
        |h| live_omp::newest_event_is_bash_start(h, &live.session),
    )
    .map_err(|error| {
        let events = live_omp::event_file(&live.harness, &live.session)
            .ok()
            .flatten()
            .and_then(|file| std::fs::read_to_string(file).ok())
            .unwrap_or_default();
        let turn = live_omp::session_file(&live.harness, &live.session)
            .and_then(|file| std::fs::read_to_string(file).ok())
            .unwrap_or_default();
        error.context(format!(
            "the event file:\n{events}\nomp's session file:\n{turn}"
        ))
    })?;
    // Busy on events alone, on a frame drawn from a gather begun after that delivery was on
    // disk, and still the newest delivery (by the order key the sidebar folds by) after the
    // screen was read.
    let since = live_omp::unix_millis_now()?;
    let (state, screen) = fresh_state(&live, since, stateless)?;
    anyhow::ensure!(
        state == Some(CardState::Busy),
        "the blocked bash call reads Busy on events alone; found {state:?}:\n{screen}"
    );
    anyhow::ensure!(
        live_omp::newest_event_is_bash_start(&live.harness, &live.session)?,
        "the bash tool_execution_start is still the newest delivery when Busy was read"
    );
    observed(stateless(&live.harness))?;
    release_in_window(&live, started)?;
    live_omp::wait_card(
        &live.harness,
        live.sidebar,
        CardState::Done,
        live_omp::MODEL_WAIT,
        stateless,
    )?;
    // A completed Jump to the pane is attendance (J22, ADR-0029): Done turns Idle.
    live.harness.select_only_card(live.sidebar)?;
    live.harness.send(live.sidebar, "\r")?;
    live_omp::wait_card(
        &live.harness,
        live.sidebar,
        CardState::Idle,
        live_omp::MODEL_WAIT,
        stateless,
    )
}
