//! **J81 — a breadcrumb older than the omp now on its terminal names nothing** (bugfix-3 slice 2, S2-A5; issue #13,
//! ruling H4; ADR-0028's 2026-11-16 amendment, ADR-0059).
//!
//! In a private headless `WezTerm`, with no Integration, three omp Sessions are in the Catalog and tracked: the
//! **predecessor** P, the **newcomer** N and a **marker** M, all Dead. A long-lived shell pane learns its own tty, and
//! the journey writes omp's per-terminal breadcrumb for that tty naming P — the crumb a P that ran there would have left
//! (omp never rewrites it at exit, desk capture D2). Only then is the fresh omp stub started **as a child of that
//! shell** (a new process, started after the crumb was written), standing for N: no `--resume`, no session file open,
//! no crumb of its own yet.
//!
//! - Every sidebar frame read while the stub holds no session file and the tty's crumb is P's draws P **Dead**: a crumb
//!   older than the process now on its tty proves nothing. The marker M is then started with `--resume M` in a pane of
//!   its own; the frame that draws M alive comes from a gather that started after the stub did, so at least one gather
//!   has read the stale crumb beside the stub.
//! - The stub then writes its own crumb, as a real omp does once started — but only once the clock has cleared the
//!   stub's widest start interval (`Harness::wait_past_process_start`, a wait on the clock, never a sleep: a
//!   conservative margin on either OS; the boundary cases are pinned by the gather's inline tests): N reads
//!   `Unknown` (alive, identity unproven), and P stays Dead in every frame read meanwhile — a fresh omp's own crumb
//!   still names its Session (J19 unchanged).
//! - Every frame draws P **present and Dead**: a Card that disappears fails as a living one does.
//!
//! `#[ignore]`d like every journey.
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test stale_breadcrumb_journey -- --ignored --test-threads=1
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, Placement, agent_row};
use anyhow::{Context as _, Result, bail};

/// The predecessor — the Session the stale crumb names.
const PREDECESSOR: (&str, &str) = ("01a81c01-78d2-706b-991e-cc4d842ea131", "J81 Predecessor");

/// The newcomer — the Session the stub stands for; never on its argv.
const NEWCOMER: (&str, &str) = ("01a81c02-78d2-706b-991e-cc4d842ea132", "J81 Newcomer");

/// The marker — started with `--resume`, so its liveness is the argv's and proves a gather saw the stub.
const MARKER: (&str, &str) = ("01a81c03-78d2-706b-991e-cc4d842ea133", "J81 Marker");

/// The six states a Card can be in.
const STATES: [CardState; 6] = [
    CardState::Dead,
    CardState::Busy,
    CardState::Waiting,
    CardState::Idle,
    CardState::Unknown,
    CardState::Done,
];

/// Writes the depth-2 file omp leaves after a Session's first reply — line 1 the 256-byte title slot, line 2 the
/// `session` header — and answers its path.
fn write_omp_session(agent_dir: &Path, cwd: &str, (id, title): (&str, &str)) -> Result<PathBuf> {
    let sessions_dir = agent_dir.join("sessions").join("-j81-project-");
    fs::create_dir_all(&sessions_dir)?;
    let bare = format!(
        r#"{{"type":"title","v":1,"title":"{title}","source":"auto","updatedAt":"2026-01-01T00:00:00Z","pad":""}}"#
    );
    let title_slot = format!(
        "{}{}}}",
        &bare[..bare.len() - 1],
        " ".repeat(256usize.saturating_sub(bare.len()))
    );
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{id}","timestamp":"2026-01-01T00:00:00.000Z","cwd":"{cwd}"}}"#
    );
    let file = sessions_dir.join(format!("2026-01-01T00-00-00-000Z_{id}.jsonl"));
    fs::write(&file, format!("{title_slot}\n{header}\n"))?;
    Ok(file)
}

/// The state the Card titled `title` is drawn in, or `None` while it is not on screen.
fn card_state(text: &str, title: &str) -> Option<CardState> {
    STATES
        .into_iter()
        .find(|state| agent_row(text, *state, title).is_some())
}

/// Reads the sidebar until `done`, failing the journey on the first frame that does not draw the predecessor's Card
/// **present and Dead**: any living state fails, and so does a Card the frame does not show (the list never hides
/// a tracked Dead Card here, and the journey makes no Catalog or tracking change).
fn watch(harness: &Harness, ag: u64, what: &str, done: impl Fn(&str) -> bool) -> Result<()> {
    let mut misread: Option<(String, String)> = None;
    harness.wait_for_text(ag, what, |text| {
        match card_state(text, PREDECESSOR.1) {
            Some(CardState::Dead) => {}
            Some(
                living @ (CardState::Busy
                | CardState::Waiting
                | CardState::Idle
                | CardState::Unknown
                | CardState::Done),
            ) => {
                misread = Some((format!("drawn living ({living:?})"), text.to_owned()));
                return true;
            }
            None => {
                misread = Some(("not drawn at all".to_owned(), text.to_owned()));
                return true;
            }
        }
        done(text)
    })?;
    if let Some((how, frame)) = misread {
        bail!(
            "the predecessor's Card was {how} while {what}: a breadcrumb older than the omp now on its tty proves \
             nothing, and its Dead Card stays on screen, Dead, in every frame\n{frame}"
        );
    }
    Ok(())
}

/// The tty device a shell pane printed for `tty`: the first word of the pane that starts with `/dev/`.
fn printed_tty(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|word| word.starts_with("/dev/") && word.len() > "/dev/".len())
        .map(str::to_owned)
}

#[test]
#[ignore = "J81 needs a real private WezTerm mux"]
fn j81_a_predecessors_breadcrumb_never_draws_its_dead_card_living() -> Result<()> {
    // S2-A5, `stale_breadcrumb_journey`.
    let Some(harness) = Harness::start()? else {
        return Ok(());
    };
    let agent_dir = harness.omp_agent_dir();
    let cwd = harness.work_dir().to_string_lossy().into_owned();
    let predecessor_file = write_omp_session(&agent_dir, &cwd, PREDECESSOR)?;
    write_omp_session(&agent_dir, &cwd, NEWCOMER)?;
    write_omp_session(&agent_dir, &cwd, MARKER)?;
    harness.track_omp(&[PREDECESSOR.0, NEWCOMER.0, MARKER.0])?;

    let ag = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(ag, "the three Cards Dead", |text| {
        [PREDECESSOR.1, NEWCOMER.1, MARKER.1]
            .into_iter()
            .all(|title| card_state(text, title) == Some(CardState::Dead))
    })?;

    // A long-lived shell on a terminal of its own, and the predecessor's crumb for that terminal.
    let shell = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    harness.send_line(shell, "tty")?;
    let printed = harness.wait_for_text(shell, "the shell to print its tty", |text| {
        printed_tty(text).is_some()
    })?;
    let device = printed_tty(&printed).context("the shell's tty")?;
    let terminal_id = device.trim_start_matches("/dev/").replace('/', "-");
    let crumbs = agent_dir.join("terminal-sessions");
    fs::create_dir_all(&crumbs)?;
    fs::write(
        crumbs.join(&terminal_id),
        format!("{cwd}\n{}\n", predecessor_file.display()),
    )
    .with_context(|| format!("writing the predecessor's crumb for {device}"))?;

    // A fresh omp, started after the crumb was written, as the shell's child: no argv hint, no file open.
    let stub = harness.omp_stub_bin().to_string_lossy().into_owned();
    harness.send_line(shell, &format!("'{stub}' --e2e-session {}", NEWCOMER.0))?;
    harness.wait_for_text(shell, "the fresh omp stub to start", |text| {
        text.contains("e2e omp fixture ready")
    })?;
    // The stub is running now: its start is not later than this instant (the clock gate below is taken from it).
    let stub_up = std::time::SystemTime::now();
    // The marker, started after the stub: the frame that draws it alive comes from a gather that saw the stub.
    harness.start_omp_fixture(Placement::NewTab, MARKER.0)?;
    watch(
        &harness,
        ag,
        "the fresh stub ran beside the predecessor's crumb (the marker alive)",
        |text| card_state(text, MARKER.1) == Some(CardState::Unknown),
    )?;

    // The stub's own crumb, written after it started: it names the newcomer. The rule (ADR-0028's 2026-11-16
    // amendment) accepts a crumb whose mtime is after the start's `latest` (fine start, Linux) or after its
    // `earliest` (whole-second start, macOS). The write waits conservatively, on the clock and not by sleeping,
    // until the clock is past the widest interval, so the positive case is decidable on either OS by a margin.
    // The assertions below are not weakened.
    harness.wait_past_process_start(stub_up)?;
    harness.send_line(shell, "crumb")?;
    harness.wait_for_text(shell, "the stub to write its crumb", |text| {
        text.contains("e2e: crumb ")
    })?;
    let crumb = fs::read_to_string(crumbs.join(&terminal_id))?;
    if !crumb.contains(NEWCOMER.0) {
        bail!("the stub's crumb names the newcomer:\n{crumb}");
    }
    watch(
        &harness,
        ag,
        "the stub's own crumb is read (until the newcomer is alive)",
        |text| card_state(text, NEWCOMER.1) == Some(CardState::Unknown),
    )?;

    harness.send_line(shell, "end")?;
    Ok(())
}
