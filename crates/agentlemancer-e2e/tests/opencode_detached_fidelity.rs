//! **The fidelity gap `ADR-0002`'s 2026-08-10 addendum records, closed in the same wave as the
//! bug.**
//!
//! Wave 17 wrote the controlling-terminal guard against the wrong process: it measured this
//! reporter's own environment and applied the answer to the opencode plugin's `pane` field too,
//! which is a *different* process's reading (opencode's own, forwarded by hand). Because
//! agentlemancer's real generated plugin spawns the reporter **detached** on every single event
//! (Node's `{ detached: true }`, which is `setsid(2)`), that mistake made every opencode event
//! agentlemancer has ever written carry `"pane":null` — for three waves, unnoticed, because
//! `crates/agentlemancer-e2e`'s own opencode stub ran the reporter **attached**, as an ordinary child
//! of the test process, with the pane deliberately omitted from the payload. Neither half of the
//! real shape — a detached reporter, a payload that actually carries a pane — existed anywhere in
//! this suite, so it stayed green through a regression that made every opencode event paneless in
//! production.
//!
//! This journey is the fidelity fix: it drives `agentlemancer_e2e::opencode_stub_source`'s new
//! `hook <kind>` command, which dispatches a real `agentlemancer hook opencode` **detached** — through
//! whatever `agentlemancer_e2e::resolve_detacher` found on this machine — from a stub that is itself a
//! real process in a real pane, forwarding that pane in the payload exactly as the real plugin
//! does. The regression shape this pins is the exact one production hit: event file → fold →
//! `reconcile` mints a verified pane from the fresh hook claim → the Card exists (auto-Tracked,
//! Rule T) with the pane it was really started in.
//!
//! `#[ignore]`d for the same reason every journey in this crate is:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test opencode_detached_fidelity -- --ignored --test-threads=1
//! ```
//!
//! One more skip guard than usual, ahead of the harness's own: [`agentlemancer_e2e::resolve_detacher`]
//! itself, checked **before** any harness is built. A machine with none of `setsid`, `perl`, or
//! `python3` reachable at the absolute paths that function trusts cannot run this journey at all
//! — running it anyway would silently degrade to an attached spawn and prove nothing about the
//! bug it exists to catch, which is worse than not running it. `$AGENTLEMANCER_E2E_REQUIRE=1` turns
//! that skip into a failure too, exactly as it does for a missing `wezterm`.

use agentlemancer_e2e::{Harness, Placement, REQUIRE_VAR, resolve_detacher};
use anyhow::{Result, bail};

/// The skip guard every journey opens with (see `tests/journeys.rs`), doubled: a detacher must
/// resolve before a harness is even built, or this journey could never have exercised the shape
/// it exists for.
macro_rules! harness {
    () => {{
        if detacher_or_skip()?.is_none() {
            return Ok(());
        }
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    }};
}

/// [`resolve_detacher`], turned into the same skip-or-fail shape [`Harness::start`] uses for a
/// missing `wezterm` — a loud, explained skip on stderr by default, a hard failure under
/// [`REQUIRE_VAR`].
///
/// # Errors
///
/// Only when [`REQUIRE_VAR`] is set and nothing was found.
fn detacher_or_skip() -> Result<Option<String>> {
    if let Some(detacher) = resolve_detacher() {
        return Ok(Some(detacher));
    }
    let reason = "no `setsid` binary, `perl`, or `python3` found at any of the absolute paths \
                  `agentlemancer_e2e::resolve_detacher` trusts";
    if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
        bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
    }
    eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
    eprintln!(
        "agentlemancer-e2e: install one of them; set ${REQUIRE_VAR}=1 to make this a failure instead"
    );
    Ok(None)
}

/// **DF1 — a detached reporter's own pane claim survives all the way to the Card.**
///
/// The Session is never pre-tracked and no prior hook event is laid down: the only reason a Card
/// ever exists for it is the pipeline this wave fixed, watched from the outside through
/// `gentle doctor`'s own report (never the sidecar's raw bytes) —
///
/// 1. the opencode stub, a real process in a real pane, is told `hook session.idle`;
/// 2. it dispatches `agentlemancer hook opencode` **detached** (`resolve_detacher`'s own mechanism —
///    a fresh session, no controlling terminal at all), with `${WEZTERM_PANE:-}` (its own, real,
///    inherited-from-`WezTerm` value) forwarded in the payload's `pane` field;
/// 3. the reporter, running detached, answers `Absent` to its own controlling-terminal check —
///    so the *environment's* claim is unavailable — but trusts the payload's pane regardless
///    (`crates/agentlemancer/src/reporter.rs`'s `claimed_pane(terminal, pane_from_env()).or(parsed.pane)`);
/// 4. `reconcile`'s Rule V mints a verified pane from that fresh hook claim (a lone C-hook,
///    fresh, `cwd` agreeing);
/// 5. Rule L2 grants liveness (the stub's own process sits on that pane's tty, attributed to
///    opencode);
/// 6. Rule T auto-Tracks it — the Card the sidebar would show was never asked for by name.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn df1_a_detached_reporters_pane_claim_survives_to_the_card() -> Result<()> {
    let harness = harness!();

    let session = "oc-detached-fidelity-1";
    let stub = harness.opencode_stub_bin().to_string_lossy().into_owned();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&stub, "--session", session],
    )?;
    harness.wait_for_text(pane, "the opencode stub to be ready", |text| {
        text.contains("opencode fixture ready")
    })?;

    // Before the dispatch: nothing tracked, no prior event, no Catalog listing — `doctor` has
    // never heard of this Session at all.
    let before = harness.run_agentlemancer(&["doctor", "--explain", session])?;
    if !before.contains("no known session id starts with") {
        bail!(
            "the Session must be genuinely unknown before the detached hook lands — this is the \
             journey's own control, proving the Card below is minted by the pipeline under \
             test and not by some pre-existing state. doctor said:\n{before}"
        );
    }

    // The scripted command: the stub dispatches a detached `agentlemancer hook opencode`, forwarding
    // its own (real) $WEZTERM_PANE in the payload — see
    // `agentlemancer_e2e::opencode_stub_source`'s `hook <kind>` case.
    harness.send_line(pane, "hook session.idle")?;
    harness.wait_for_text(
        pane,
        "the stub's own confirmation that it dispatched the hook detached",
        |text| text.contains("hook session.idle for "),
    )?;

    // The pipeline this wave fixed, watched from the outside: `doctor` must come to report a
    // verified pane at *this* pane's own id — the fresh-hook-claim mint (Rule V), which is only
    // reachable at all because the payload's pane survived a detached reporter.
    let report = harness.wait_for(
        "doctor to report a verified pane for the detached Session, at the pane it was really \
         started in",
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", session])?;
            let needle = format!("pane {pane} (verified tick");
            Ok(report.contains(&needle).then_some(report))
        },
    )?;

    if !report.contains(&format!("opencode / {session}: state=Idle")) {
        bail!(
            "the Card must be attributed to opencode and read Idle — session.idle folds to Idle \
             exactly as the real opencode plugin's own event does — doctor said:\n{report}"
        );
    }

    Ok(())
}
