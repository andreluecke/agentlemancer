//! **J78 — a cross-window Final focus asks for the raise, and the transcript says only what the cockpit's own client
//! readings show** (Arc 22 slice 4's desk, finding D-2 / F-2, ruling OP-12; A19–A24;
//! ADR-0036's, ADR-0038's and ADR-0025's amendments of 2026-11-13; review findings D2
//! and D4). It replaces J65's `j65_a_cross_window_raise_is_asked_and_only_the_matching_focus_record_confirms_it`, whose
//! oracle — a record in the bridge's focus feed — no longer exists: the feed is retired, its ids were the GUI's own and
//! untrue for a client domain.
//!
//! `wezterm cli list-clients` names the pane the GUI client last focused, and **keeps naming it when the OS window loses
//! or never gains focus** (`agentlemancer_core::ports::FocusReading`): a reading can show that the client reports a pane
//! focused, never that its window was raised. So the cockpit says "reports", never "raised".
//!
//! The `WezTerm` bridge (v6) is installed in the sandbox, the cockpit's terminal is recorded byte for byte by util-linux
//! `script`, and a recording `wezterm` on the `PATH` answers `wezterm cli list-clients` from a file the test writes —
//! what the cockpit reads as the focused pane. A Spell's Final focus is a pane in a window of its own; the client
//! reports **the cockpit's own pane throughout the Final focus's read-back** (the GUI shows the cockpit's window until
//! the OS raises the other one), and the request must be written all the same (D4: the raise is requested after a
//! `Focused` read-back whose mux-side facts hold, never conditioned on the client already showing the target):
//!
//! * one request names the target; a record appended to the retired feed confirms nothing (it is never read), and
//!   readings that alternate between the target and the cockpit's own pane never make two in a row: the transcript says
//!   *asked*, then, at the deadline (4 000 ms), `focus: WezTerm's client did not report pane <n> focused — agentlemancer
//!   cannot raise a window itself`, never *raised*;
//! * a steady reading naming the target reports after the second: `focus: WezTerm's client reports pane <n> focused —
//!   whether its window was raised is not observed`, writing no further request;
//! * with no client at all (the headless mux answers `[]`) the deadline's words are the same.
//!
//! `#[ignore]`d like every journey.

#[path = "support/focus_shim.rs"]
mod focus_shim;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use std::path::Path;

use agentlemancer_core::domain::PaneId;
use agentlemancer_e2e::{Harness, Placement, per_words};
use agentlemancer_system::bridge::{BridgeIntegration, FocusToken, focus_request_escape};
use anyhow::{Context as _, Result, ensure};
use focus_shim::{calls, client_on, timed_wezterm};
use spell_cast::{
    begin, close_spellbook, spell_file, start_with_shims, text, transcript_with,
    wait_accepted_world, wait_footer, witness,
};
use spell_layout::{geo, pane_in, recorders, sh_word};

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

fn now_ns() -> Result<u128> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the clock")?
        .as_nanos())
}

/// The cockpit in a new tab under util-linux `script`, whose `--log-out` file receives, flushed, every byte the
/// cockpit writes to its terminal — the focus requests among them — while the pane shows the same frames.
/// `SHELL=/bin/sh` is the shell `script` runs `--command` with.
fn start_recorded_sidebar(harness: &Harness, log: &Path) -> Result<u64> {
    let script = ["/usr/bin/script", "/bin/script"]
        .into_iter()
        .find(|candidate| Path::new(candidate).is_file())
        .context("util-linux `script` (records the cockpit's terminal bytes) is not installed")?;
    let command = sh_word(&text(harness.agentlemancer_bin()));
    let log = text(log);
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[
            "/usr/bin/env",
            "SHELL=/bin/sh",
            script,
            "--quiet",
            "--flush",
            "--log-out",
            &log,
            "--command",
            &command,
        ],
    )?;
    harness.wait_for_text(
        pane,
        "the recorded cockpit's first frame (its footer)",
        |screen| screen.contains("q quit") || screen.contains("[q] quit"),
    )?;
    wait_accepted_world(harness, pane)?;
    Ok(pane)
}

/// Every OSC 1337 `SetUserVar` escape in the cockpit's recorded terminal bytes, in order, each through its `BEL`.
fn focus_requests(log: &Path) -> Result<Vec<String>> {
    let bytes = match std::fs::read(log) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", log.display())),
    };
    let printed = String::from_utf8_lossy(&bytes);
    let opener = "\u{1b}]1337;SetUserVar=";
    Ok(printed
        .match_indices(opener)
        .map(|(at, _)| {
            let rest = &printed[at..];
            rest.find('\u{7}')
                .map_or(rest, |end| &rest[..=end])
                .to_owned()
        })
        .collect())
}

/// Waits until the cockpit's terminal holds at least `count` focus requests and answers them.
fn await_requests(harness: &Harness, log: &Path, count: usize, what: &str) -> Result<Vec<String>> {
    harness.wait_for(
        &format!("{count} focus request(s) written to the cockpit's own terminal ({what})"),
        |_| {
            let found = focus_requests(log)?;
            Ok((found.len() >= count).then_some(found))
        },
    )
}

/// What the retired bridge would have written for `pane` in `window`: one line in the focus feed's old wire shape.
/// Nothing reads it any more; the control proves it.
fn append_to_the_retired_feed(harness: &Harness, pane: u64, tab: u64, window: u64) -> Result<()> {
    use std::io::Write as _;
    let dir = harness.data_dir().join("bridge");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the clock")?
        .as_millis();
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("focus.jsonl"))
        .context("opening the retired focus feed")?
        .write_all(
            format!(
                "{{\"v\":1,\"kind\":\"focus\",\"pane\":{pane},\"tab\":{tab},\"window\":{window},\"at\":{at}}}\n"
            )
            .as_bytes(),
        )
        .context("appending a record to the retired focus feed")
}

/// The deadline's words: the client never reported the pane focused twice in a row.
fn unreported(pane: u64) -> String {
    format!(
        "focus: WezTerm's client did not report pane {pane} focused — agentlemancer cannot raise a window itself"
    )
}

/// Two fresh readings in a row named the pane: all the cockpit can say, and what it cannot.
fn reported(pane: u64) -> String {
    format!(
        "focus: WezTerm's client reports pane {pane} focused — whether its window was raised is not observed"
    )
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
#[expect(
    clippy::too_many_lines,
    reason = "two casts: the unreported one with its controls, and the reported one"
)]
fn j78_a_spells_cross_window_final_focus_asks_for_the_raise_and_reports_only_what_the_client_shows()
-> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    let (log, clients) = (w.join("wezterm.log"), w.join("clients"));
    timed_wezterm(shims.path(), &log, &clients)?;
    recorders(&harness, &w.join("argv"), "")?;
    folders(w, &["lost", "away-first", "away-claim", "away-newest"])?;
    let summon = |id: &str, folder: &str, extra: &str| {
        format!(
            "[[steps]]\nkind = \"summon\"\nid = \"{id}\"\nharness = \"claude\"\ncwd = \"{}\"\nat = \"window\"\n{extra}\n\n",
            text(&w.join(folder))
        )
    };
    spell_file(
        &harness,
        "lost.toml",
        &[
            "version = 1\nname = \"Lost\"\n\n".to_owned(),
            summon("lost", "lost", ""),
        ]
        .concat(),
    )?;
    // The Final focus is the claim (step 2): an earlier agent arrival (step 1) and a newer pane (step 3), each in a
    // window of its own, are never the request's pane.
    spell_file(
        &harness,
        "away.toml",
        &[
            "version = 1\nname = \"Away\"\n\n".to_owned(),
            summon("first", "away-first", ""),
            summon("claim", "away-claim", "focus = true"),
            format!(
                "[[steps]]\nkind = \"pane\"\nid = \"newest\"\ncommand = \"true\"\ncwd = \"{}\"\nat = \"window\"\n\n",
                text(&w.join("away-newest"))
            ),
        ]
        .concat(),
    )?;
    harness.run_agentlemancer(&["integration", "install", "wezterm", "--yes"])?;
    let token = installed_token(&harness)?;
    let terminal = w.join("cockpit-terminal.log");
    let sidebar = start_recorded_sidebar(&harness, &terminal)?;
    let sidebar_pane = geo(&harness, sidebar)?;
    ensure!(
        focus_requests(&terminal)?.is_empty(),
        "no focus request before any Spell"
    );
    let asked = "asked WezTerm to raise that window";
    // The GUI shows the cockpit's window until the OS raises another one: the client reports the cockpit's own pane
    // throughout the Final focus's read-back, and the request is written all the same (review finding D4).
    std::fs::write(&clients, client_on(sidebar_pane.pane))
        .context("scripting the client on the cockpit")?;

    // Cast 1: one request naming the arrival; a record in the retired feed and readings that never agree twice in a
    // row report nothing; at the deadline the transcript says the client did not report the pane focused.
    begin(&harness, sidebar, "lost.toml")?;
    let found = await_requests(&harness, &terminal, 1, "Lost's Final focus")?;
    let lost = pane_in(&harness, &w.join("lost"))?;
    ensure!(
        lost.window != sidebar_pane.window,
        "the arrival is in a window of its own: {lost:?} vs {sidebar_pane:?}"
    );
    let mut expected = vec![focus_request_escape(&token, PaneId::new(lost.pane))];
    ensure!(
        found == expected,
        "exactly one focus request, naming Lost's arrival (pane {}), not the cockpit's pane {sidebar}: expected {expected:?}, wrote {found:?}",
        lost.pane
    );
    append_to_the_retired_feed(&harness, lost.pane, lost.tab, lost.window)?;
    let scripted_at = now_ns()?;
    std::fs::write(&clients, client_on(lost.pane)).context("scripting the reading")?;
    std::fs::write(w.join("clients.other"), client_on(sidebar_pane.pane))
        .context("scripting the other reading")?;
    wait_footer(&harness, sidebar, "Lost finished", &finished("Lost"))?;
    let line = format!("focus: pane {} (step 1, the last agent)", lost.pane);
    let shown = transcript_with(&harness, sidebar, &[&line, asked, &unreported(lost.pane)])?;
    ensure!(
        !spell_cast::flat(&shown).contains("raised the window")
            && !spell_cast::flat(&shown).contains("client reports"),
        "a feed record and readings that never agree twice report nothing: {shown}"
    );
    let readings = calls(&log)?
        .iter()
        .filter(|call| call.is("list-clients") && call.at_ns > scripted_at)
        .count();
    ensure!(
        readings >= 3,
        "the cockpit really read the scripted answers (at least three ticks): {readings}"
    );
    ensure!(
        focus_requests(&terminal)? == expected,
        "no further request was written"
    );

    // Cast 2: one request naming the claim — not the earlier agent, not the newest pane — and a steady reading
    // naming it is reported after the second, in words that stop at what the client shows.
    for stale in ["clients", "clients.other", "clients.count"] {
        let _ = std::fs::remove_file(w.join(stale));
    }
    std::fs::write(&clients, client_on(sidebar_pane.pane))
        .context("scripting the client on the cockpit")?;
    close_spellbook(&harness, sidebar)?;
    begin(&harness, sidebar, "away.toml")?;
    wait_footer(&harness, sidebar, "Away finished", &finished("Away"))?;
    let first = pane_in(&harness, &w.join("away-first"))?;
    let claim = pane_in(&harness, &w.join("away-claim"))?;
    let newest = pane_in(&harness, &w.join("away-newest"))?;
    ensure!(
        [first.window, claim.window, newest.window]
            .iter()
            .all(|window| *window != sidebar_pane.window)
            && first.window != claim.window
            && claim.window != newest.window,
        "control: three arrivals, each in a window of its own: {first:?} {claim:?} {newest:?}"
    );
    expected.push(focus_request_escape(&token, PaneId::new(claim.pane)));
    let found = await_requests(&harness, &terminal, expected.len(), "Away's Final focus")?;
    ensure!(
        found == expected,
        "exactly one request for Away, naming the claim {} (not the earlier arrival {} nor the newest {}): expected {expected:?}, wrote {found:?}",
        claim.pane,
        first.pane,
        newest.pane
    );
    std::fs::write(&clients, client_on(claim.pane)).context("scripting the steady reading")?;
    let shown = transcript_with(&harness, sidebar, &[&reported(claim.pane)])?;
    ensure!(
        !spell_cast::flat(&shown).contains("raised the window")
            && !spell_cast::flat(&shown).contains("WezTerm raised"),
        "a client's report of a focused pane is never said to be a raised window: {shown}"
    );
    ensure!(
        focus_requests(&terminal)? == expected,
        "a confirmation writes no further request"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j78_with_no_client_at_all_the_deadline_says_no_client_report() -> Result<()> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(());
    };
    let seen = witness()?;
    let w = seen.path();
    timed_wezterm(shims.path(), &w.join("wezterm.log"), &w.join("clients"))?;
    recorders(&harness, &w.join("argv"), "")?;
    folders(w, &["quiet"])?;
    spell_file(
        &harness,
        "quiet.toml",
        &format!(
            "version = 1\nname = \"Quiet\"\n\n[[steps]]\nkind = \"summon\"\nid = \"quiet\"\nharness = \"claude\"\ncwd = \"{}\"\nat = \"window\"\n",
            text(&w.join("quiet"))
        ),
    )?;
    harness.run_agentlemancer(&["integration", "install", "wezterm", "--yes"])?;
    let terminal = w.join("cockpit-terminal.log");
    let sidebar = start_recorded_sidebar(&harness, &terminal)?;
    begin(&harness, sidebar, "quiet.toml")?;
    await_requests(&harness, &terminal, 1, "Quiet's Final focus")?;
    let quiet = pane_in(&harness, &w.join("quiet"))?;
    let shown = transcript_with(&harness, sidebar, &[&unreported(quiet.pane)])?;
    ensure!(
        !spell_cast::flat(&shown).contains("raised the window")
            && !spell_cast::flat(&shown).contains("client reports"),
        "the headless mux lists no client: nothing is reported: {shown}"
    );
    Ok(())
}

/// The focus token the sandbox's installed bridge carries: every request the cockpit writes carries it.
fn installed_token(harness: &Harness) -> Result<FocusToken> {
    let module =
        BridgeIntegration::new(harness.xdg_config_dir().join("agentlemancer")).module_path();
    agentlemancer_system::bridge::installed_focus_token(&module).with_context(|| {
        format!(
            "the installed bridge at {} carries no focus token",
            module.display()
        )
    })
}
