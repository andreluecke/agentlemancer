//! **J77 — the Final focus is one `activate-pane`, and the pane is called focused only when 15 read-backs agree**
//! (Arc 22 slice 4's desk, finding D-3 / F-1, ruling OP-13; A25–A27;
//! ADR-0057's amendment of 2026-11-13).
//!
//! Slice 2's Final focus ran `activate-tab` then `activate-pane` and read one listing back. With a GUI client attached
//! that pair lost the focus in 20 of 20 desk runs while the single listing said the pane was active (upstream `WezTerm`
//! #4390, #4693); without a client the defect never shows. Two halves:
//!
//! * the **shim half** runs anywhere with a private mux: a recording `wezterm` on the cockpit's `PATH` logs every call
//!   with a timestamp. The Final focus makes exactly one `activate-pane` naming the target and no `activate-tab`; at
//!   least 15 `list` (and 15 `list-clients`) calls follow it, spread over at least 1.3 s; a pane that holds is
//!   `focused`; a pane the test moves focus from, about half a second in, is reported lost (`in the first <k> of 15
//!   read-backs, then pane <o> was`), a pane the test moves away and back flickering (`changed 2 times`). The test's own
//!   `activate-pane` calls go to the real binary, never through the shim, so the shim's count is the cockpit's;
//! * the **GUI half** (`j77_with_a_gui_client_attached_the_final_focus_holds`) needs a display: a `wezterm connect unix`
//!   client of the private mux (`Harness::start_gui_client`) makes twenty consecutive casts, each begun only after
//!   `list-clients` has shown the cockpit's pane focused in ten consecutive readings (the client's own focus report
//!   settles after it attaches; a cast begun before then is honestly read back as `ClientStayed`, desk D-2). It is the desk's G3
//!   instrument and is skipped loudly without a display (a failure under `AGENTLEMANCER_E2E_REQUIRE_GUI=1`).
//!
//! `#[ignore]`d like every journey.

#[path = "support/focus_shim.rs"]
mod focus_shim;
#[path = "support/spell_cast.rs"]
mod spell_cast;
#[path = "support/spell_layout.rs"]
mod spell_layout;

use std::path::Path;

use agentlemancer_e2e::{Harness, per_words};
use anyhow::{Context as _, Result, bail, ensure};
use focus_shim::{Call, calls, timed_wezterm};
use serde_json::Value;
use spell_cast::{
    begin, close_spellbook, spell_file, start_sidebar, start_with_shims, text, transcript_with,
    wait_footer, witness,
};
use spell_layout::{geo, pane_in, quiet_zsh};

const COLS: u16 = 92;

fn finished(name: &str) -> String {
    per_words(
        &format!("Spell '{name}' finished"),
        &format!("script '{name}' finished"),
    )
    .to_owned()
}

/// A Spell of two kept panes in one tab (the second split beside the first): the last pane is the Final focus and
/// the first is the neighbour a test can move the tab's focus to.
fn two_panes(w: &Path, name: &str) -> String {
    let pane = |id: &str, layout: &str| {
        format!(
            "[[steps]]\nkind = \"pane\"\nid = \"{id}\"\ncommand = \"true\"\ncwd = \"{}\"\n{layout}\n\n",
            text(&w.join(id))
        )
    };
    format!(
        "version = 1\nname = \"{name}\"\n\n{}{}",
        pane("first", "at = \"tab\""),
        pane(
            "second",
            "at = \"split\"\nanchor = \"first\"\ndirection = \"right\""
        ),
    )
}

/// The world: a private mux with the recording shim, a quiet zsh, the Spells' folders, the sidebar.
struct Rig {
    harness: Harness,
    sidebar: u64,
    log: std::path::PathBuf,
    w: std::path::PathBuf,
    _shims: tempfile::TempDir,
    _seen: tempfile::TempDir,
}

fn rig(names: &[&str]) -> Result<Option<Rig>> {
    let shims = tempfile::TempDir::new().context("a temp dir for the PATH shims")?;
    let Some(harness) = start_with_shims(COLS, shims.path())? else {
        return Ok(None);
    };
    quiet_zsh(&harness)?;
    let seen = witness()?;
    let w = seen.path().to_path_buf();
    let log = w.join("wezterm.log");
    timed_wezterm(shims.path(), &log, &w.join("clients"))?;
    for folder in ["first", "second"] {
        std::fs::create_dir_all(w.join(folder)).with_context(|| format!("creating {folder}"))?;
    }
    for name in names {
        spell_file(
            &harness,
            &format!("{}.toml", name.to_lowercase()),
            &two_panes(&w, name),
        )?;
    }
    let sidebar = start_sidebar(&harness)?;
    Ok(Some(Rig {
        harness,
        sidebar,
        log,
        w,
        _shims: shims,
        _seen: seen,
    }))
}

impl Rig {
    /// Casts `name` from the Spellbook and returns its two panes (first, second) once both are listed.
    fn cast(&self, name: &str) -> Result<(u64, u64)> {
        begin(
            &self.harness,
            self.sidebar,
            &format!("{}.toml", name.to_lowercase()),
        )?;
        let first = pane_in(&self.harness, &self.w.join("first"))?.pane;
        let second = pane_in(&self.harness, &self.w.join("second"))?.pane;
        Ok((first, second))
    }

    /// The cockpit's calls since the activation of `target`, in order (the activation itself excluded).
    fn after_activation(&self, target: u64) -> Result<Option<(Call, Vec<Call>)>> {
        let all = calls(&self.log)?;
        let Some(at) = all
            .iter()
            .position(|call| call.is("activate-pane") && call.pane() == Some(target))
        else {
            return Ok(None);
        };
        Ok(Some((all[at].clone(), all[at + 1..].to_vec())))
    }

    /// Waits until `count` `list` calls were logged after the activation of `target`.
    fn wait_lists(&self, what: &str, target: u64, count: usize) -> Result<()> {
        self.harness.wait_for(what, |_| {
            Ok(self.after_activation(target)?.and_then(|(_, after)| {
                (after.iter().filter(|call| call.is("list")).count() >= count).then_some(())
            }))
        })
    }

    /// Moves the tab's focus with the real binary (never the shim: the shim's log stays the cockpit's).
    fn activate(&self, pane: u64) -> Result<()> {
        self.harness
            .cli(&["activate-pane", "--pane-id", &pane.to_string()])?;
        self.harness
            .wait_for(&format!("pane {pane} to be active"), |h| {
                Ok((geo(h, pane)?.active).then_some(()))
            })
    }

    fn transcript(&self, lines: &[&str]) -> Result<String> {
        transcript_with(&self.harness, self.sidebar, lines)
    }
}

/// Readings in a row (one per `POLL_INTERVAL`, so about a second) a GUI client must show the cockpit's pane before a
/// cast starts: its own focus report settles after it attaches, and a cast begun before then is read back against a
/// client that still names the window's first pane (the desk's D-2: `ClientStayed`, an honest reading of a stale client).
const SETTLED_READINGS: usize = 10;

impl Rig {
    /// Waits until every attached client's `list-clients` reading names the cockpit's pane focused in
    /// [`SETTLED_READINGS`] consecutive readings. A reading that names another pane restarts the count and is answered
    /// with the test's own `activate-pane` of the cockpit (the real binary, never the shim) — state, never a sleep.
    fn settle_client(&self) -> Result<()> {
        let mut agreeing = 0_usize;
        self.harness.wait_for(
            &format!(
                "the GUI client to show pane {} focused in {SETTLED_READINGS} consecutive list-clients readings",
                self.sidebar
            ),
            |h| {
                let listed = h.cli(&["list-clients", "--format", "json"])?;
                let value: Value = serde_json::from_str(&listed)
                    .with_context(|| format!("parsing `wezterm cli list-clients`: {listed}"))?;
                let clients = value.as_array().context("the client list is an array")?;
                let shown = !clients.is_empty()
                    && clients
                        .iter()
                        .all(|client| client["focused_pane_id"].as_u64() == Some(self.sidebar));
                if shown {
                    agreeing += 1;
                } else {
                    agreeing = 0;
                    h.cli(&["activate-pane", "--pane-id", &self.sidebar.to_string()])?;
                }
                Ok((agreeing >= SETTLED_READINGS).then_some(()))
            },
        )
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_the_final_focus_is_one_activate_pane_never_an_activate_tab_and_fifteen_read_backs()
-> Result<()> {
    let Some(rig) = rig(&["Hold"])? else {
        return Ok(());
    };
    let (_, second) = rig.cast("Hold")?;
    wait_footer(
        &rig.harness,
        rig.sidebar,
        "Hold finished",
        &finished("Hold"),
    )?;
    let all = calls(&rig.log)?;
    ensure!(
        !all.iter().any(|call| call.is("activate-tab")),
        "no `activate-tab` is ever asked of WezTerm (WezTerm #4390, #4693): {all:?}"
    );
    let activations: Vec<&Call> = all.iter().filter(|call| call.is("activate-pane")).collect();
    ensure!(
        activations.len() == 1 && activations[0].pane() == Some(second),
        "exactly one `activate-pane`, naming the Final focus (pane {second}): {activations:?}"
    );
    let (activation, after) = rig
        .after_activation(second)?
        .context("the activation was logged")?;
    // The cockpit's own 1 s ticks also call `list` and `list-clients` (about one pair per second); the 15 samples are
    // what puts 15 of each inside 4 s, and the 15th `list` cannot come before about 1.2 s (14 intervals of 100 ms,
    // at most two of them a tick's).
    let window = 4_000_000_000_u128;
    let within = |name: &str| -> Vec<&Call> {
        after
            .iter()
            .filter(|call| call.is(name) && call.at_ns.saturating_sub(activation.at_ns) <= window)
            .collect()
    };
    let (lists, clients) = (within("list"), within("list-clients"));
    ensure!(
        lists.len() >= 15 && clients.len() >= 15,
        "15 samples, each one `list` and one `list-clients`, follow the activation inside 4 s: {} lists, {} clients",
        lists.len(),
        clients.len()
    );
    let fifteenth = lists[14].at_ns.saturating_sub(activation.at_ns);
    ensure!(
        fifteenth >= 1_100_000_000,
        "the samples are spread 100 ms apart, about 1.5 s in all: the 15th `list` came {} ms after the activation",
        fifteenth / 1_000_000
    );
    rig.transcript(&[&format!(
        "focus: pane {second} (step 2, the last pane) is its tab's active pane"
    )])?;
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_a_pane_that_loses_the_focus_after_the_activation_is_reported_lost_never_focused()
-> Result<()> {
    let Some(rig) = rig(&["Lose"])? else {
        return Ok(());
    };
    let (first, second) = rig.cast("Lose")?;
    rig.wait_lists("five samples after the activation", second, 5)?;
    rig.activate(first)?;
    wait_footer(
        &rig.harness,
        rig.sidebar,
        "Lose finished",
        &finished("Lose"),
    )?;
    let screen = rig.transcript(&[&format!(
        "focus: pane {second} (step 2, the last pane) was not focused"
    )])?;
    let flat = spell_cast::flat(&screen);
    ensure!(
        flat.contains("WezTerm accepted the request, but the read-back does not show it done; it was its tab's active pane in the first ")
            && flat.contains(&format!(" of 15 read-backs, then pane {first} was")),
        "the loss is named, with the pane that took the focus: {flat}"
    );
    Ok(())
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_a_pane_that_flickers_is_reported_flickering() -> Result<()> {
    let Some(rig) = rig(&["Flick"])? else {
        return Ok(());
    };
    let (first, second) = rig.cast("Flick")?;
    rig.wait_lists("three samples after the activation", second, 3)?;
    rig.activate(first)?;
    rig.wait_lists("six samples after the activation", second, 6)?;
    rig.activate(second)?;
    wait_footer(
        &rig.harness,
        rig.sidebar,
        "Flick finished",
        &finished("Flick"),
    )?;
    let screen = rig.transcript(&[&format!(
        "focus: pane {second} (step 2, the last pane) was not focused"
    )])?;
    let flat = spell_cast::flat(&screen);
    ensure!(
        flat.contains("it was its tab's active pane in ")
            && flat.contains(" of 15 read-backs and changed 2 times"),
        "an oscillation is reported as what it is: {flat}"
    );
    close_spellbook(&rig.harness, rig.sidebar)
}

fn now_ns() -> Result<u128> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .context("the clock")?
        .as_nanos())
}

/// The worker's contract (review finding D5): no sample *begins* after 4 000 ms, and each sample's
/// two reads keep the adapter's own 2 000 ms deadline, so the Final focus ends within 4 000 + 2 × 2 000 ms of its
/// activation whatever the mux does. A `list` that never answers (a hung mux) ends as `Unreadable` samples, and the
/// transcript says what was taken: every readable sample showed the pane active, and the unread ones are counted and
/// named (`Readback::Partial`, never a `Lost` and never "unknown" after samples that held).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_a_read_back_that_hangs_ends_within_the_adapters_own_deadlines() -> Result<()> {
    let Some(rig) = rig(&["Hang"])? else {
        return Ok(());
    };
    let (_, second) = rig.cast("Hang")?;
    rig.wait_lists("three samples after the activation", second, 3)?;
    let hold = rig.w.join("clients.hold-list");
    std::fs::write(&hold, "").context("hanging every `list`")?;
    wait_footer(
        &rig.harness,
        rig.sidebar,
        "Hang finished",
        &finished("Hang"),
    )?;
    let ended = now_ns()?;
    let _ = std::fs::remove_file(&hold);
    let (activation, _) = rig
        .after_activation(second)?
        .context("the activation was logged")?;
    let took = ended.saturating_sub(activation.at_ns);
    ensure!(
        took <= 10_000_000_000,
        "the Final focus ended {} ms after its activation: more than 4 000 ms of sample starts and two 2 000 ms reads (and \
         2 s of slack for the polling)",
        took / 1_000_000
    );
    // The focus line wraps; the wait is satisfied only when every row of the Partial clause is drawn, not on the
    // first wrapped row alone.
    let screen = rig.transcript(&[
        &format!("focus: pane {second} (step 2, the last pane) was not focused"),
        "read-backs that could be read showed it its tab's active pane, but",
        "could not be read:",
    ])?;
    let flat = spell_cast::flat(&screen);
    ensure!(
        flat.contains("read-backs that could be read showed it its tab's active pane, but ")
            && flat.contains(" could not be read: "),
        "a read that never answered observed nothing: the readable samples are aggregated alone and the unread ones are \
         counted and named (D11): {flat}"
    );
    Ok(())
}

/// `esc` is a stop between a Spell's Steps; the Final focus is after the last: the sampling is not
/// cancellable and an `esc` during it changes nothing — all 15 samples are taken and the pane is called focused.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_esc_during_the_read_back_does_not_cut_it_short() -> Result<()> {
    let Some(rig) = rig(&["Esc"])? else {
        return Ok(());
    };
    let (_, second) = rig.cast("Esc")?;
    rig.wait_lists("three samples after the activation", second, 3)?;
    rig.harness.send(rig.sidebar, "\x1b")?;
    wait_footer(&rig.harness, rig.sidebar, "Esc finished", &finished("Esc"))?;
    rig.transcript(&[&format!(
        "focus: pane {second} (step 2, the last pane) is its tab's active pane"
    )])?;
    Ok(())
}

/// `ctrl+c` ends the cockpit at once: the sampling worker holds no state of the world's (its one write, the
/// activation, is behind it), so quitting never waits for a read in flight — the cockpit's pane is gone inside 1.5 s,
/// less than the 2 s a joined, hung `list` would cost.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j77_quitting_during_a_hung_read_back_does_not_wait_for_it() -> Result<()> {
    let Some(rig) = rig(&["Quit"])? else {
        return Ok(());
    };
    let (_, second) = rig.cast("Quit")?;
    rig.wait_lists("three samples after the activation", second, 3)?;
    let hold = rig.w.join("clients.hold-list");
    let held_at = now_ns()?;
    std::fs::write(&hold, "").context("hanging every `list`")?;
    rig.harness.wait_for("a `list` to be in flight", |_| {
        Ok(calls(&rig.log)?
            .iter()
            .any(|call| call.is("list") && call.at_ns > held_at)
            .then_some(()))
    })?;
    let quit = std::time::Instant::now();
    rig.harness.send(rig.sidebar, "\x03")?;
    rig.harness.wait_for("the cockpit's pane to be gone", |h| {
        Ok(h.pane(rig.sidebar).is_err().then_some(()))
    })?;
    let _ = std::fs::remove_file(&hold);
    ensure!(
        quit.elapsed() < std::time::Duration::from_millis(1_500),
        "the cockpit took {:?} to exit with a read in flight: it waited for the worker",
        quit.elapsed()
    );
    Ok(())
}

/// The desk's G3 falsifier: with a GUI client attached, twenty consecutive Final focuses leave the pane focused.
#[test]
#[ignore = "needs a real wezterm and a display; run with --ignored"]
fn j77_with_a_gui_client_attached_the_final_focus_holds() -> Result<()> {
    let Some(rig) = rig(&["Hold"])? else {
        return Ok(());
    };
    let Some(_client) = rig.harness.start_gui_client()? else {
        if std::env::var_os("AGENTLEMANCER_E2E_REQUIRE_GUI").is_some() {
            bail!("a GUI client needs a display ($WAYLAND_DISPLAY or $DISPLAY): none is set");
        }
        eprintln!(
            "j77: skipped — no display, so no GUI client can attach (the desk's G3 instrument)"
        );
        return Ok(());
    };
    for run in 1..=20 {
        // Before every cast, not only the first: closing the last cast's panes re-points the client too.
        rig.settle_client()?;
        let (first, second) = rig.cast("Hold")?;
        // The transcript of THIS cast names this cast's pane, so a stale line of an earlier cast can never pass.
        rig.transcript(&[&format!(
            "focus: pane {second} (step 2, the last pane) is its tab's active pane"
        )])
        .with_context(|| {
            format!("cast {run} of 20 left pane {second} focused with a GUI client attached")
        })?;
        close_spellbook(&rig.harness, rig.sidebar)?;
        // The next cast needs a fresh world: both panes are closed so `pane_in` finds one pane per folder.
        for pane in [first, second] {
            rig.harness
                .cli(&["kill-pane", "--pane-id", &pane.to_string()])?;
        }
    }
    Ok(())
}
