//! ADR-0011's `agentlemancer.session.attached` path, closed the same way
//! `opencode_detached_fidelity.rs` closed the wave-17 pane-claim regression: driven end to end
//! through a real `agentlemancer hook opencode`, never through a hand-assembled event file.
//!
//! **What this journey cannot do, said plainly rather than left implicit: this harness has no
//! real opencode.** ADR-0011's TUI plugin — `tui: async (api) => { … }`, polling
//! `api.route.current` on the user's render thread — is JavaScript that only a real opencode
//! binary's plugin runtime can load and run; `agentlemancer_agents::opencode::Opencode::tui_entry_source`
//! is content-pinned at the unit level (`crates/agentlemancer-agents/src/opencode.rs`'s `tui_door`
//! tests) and was driven against a *real* opencode under a private pty for `ADR-0011`'s own
//! install-path probe, but neither of those is this crate, and this crate does not attempt
//! either — there is no opencode binary anywhere in this suite's dependency graph, hermetic or
//! otherwise. What this journey *can* exercise, and does, is everything downstream of the plugin
//! having fired: the same `agentlemancer_e2e::opencode_stub_source`'s scripted `hook <kind>` command
//! `opencode_detached_fidelity.rs` uses dispatches a real, **detached** `agentlemancer hook opencode`
//! carrying the four-field payload the plugin would have sent —
//! `{"type":"agentlemancer.session.attached","session":…,"directory":…,"pane":…}` — through the exact
//! reporter every real installation shares. From the reporter's stdin onward (parse → event file
//! → fold → `reconcile`) the bytes are indistinguishable from a real plugin's, so this is the
//! honest boundary: real reporter, real event file, real fold, real `reconcile` — stand-in
//! plugin.
//!
//! The fold/reconcile shape under test is `ADR-0011`'s own: `HookEventKind::SessionAttached` →
//! `TransitionKind::Started`, and `reconcile` maps `Started` to **no `Claim` at all** — liveness
//! at that instant, a pane, an identity, and a Card that reads `Unknown` until a real transition
//! speaks. That is the one thing `session.idle` (`opencode_detached_fidelity.rs`'s own event)
//! could never pin, because `Idle` *is* a Claim. The dedupe-on-value behaviour the real plugin's
//! `last` variable implements (one event per (Session, arrival); `A -> B -> A` reports three
//! times) lives entirely inside the JavaScript this crate never runs, so it is pinned at the unit
//! level instead (`crates/agentlemancer-agents/src/opencode.rs`'s
//! `one_session_named_or_nothing_at_all_and_never_a_truncated_identity` and its neighbours) —
//! reproducing it here would mean scripting a second `hook`-in-place-of-the-first case into the
//! stub for a behaviour this journey has no way to verify came from a `last === session` check
//! rather than from luck.
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test opencode_tui_attached -- --ignored --test-threads=1
//! ```

use agentlemancer_e2e::{Harness, Placement, REQUIRE_VAR, resolve_detacher};
use anyhow::{Result, bail};

/// The skip guard every journey opens with (see `tests/journeys.rs`), doubled exactly as
/// `opencode_detached_fidelity.rs`'s own: a detacher must resolve before a harness is even built.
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

/// **TA1 — a stub-emitted `agentlemancer.session.attached` mints a Card with a verified pane and
/// state `Unknown`, never a state above it.**
///
/// The Session is never pre-tracked and no prior hook event is laid down: the only reason a Card
/// ever exists for it is this one event, watched from the outside through `gentle doctor`'s own
/// report (never the sidecar's raw bytes) —
///
/// 1. the opencode stub, a real process in a real pane, is told `hook agentlemancer.session.attached`;
/// 2. it dispatches `agentlemancer hook opencode` **detached**, forwarding its own (real)
///    `$WEZTERM_PANE` in the payload's `pane` field, through the *same* reporter the real TUI
///    plugin's generated `report()` function spawns
///    (`agentlemancer_agents::opencode::Opencode::tui_entry_source`);
/// 3. the reporter parses the event, appends it, and exits — the fire-and-forget contract
///    unchanged by which plugin sent it;
/// 4. the fold recognizes `agentlemancer.session.attached` (`HookEventKind::SessionAttached`) and
///    folds it to `TransitionKind::Started`;
/// 5. `reconcile`'s Rule V mints a verified pane from that fresh hook claim (a lone C-hook,
///    fresh, `cwd` agreeing) and Rule L2 grants liveness from the stub's own process sitting on
///    that pane's tty, attributed to opencode; `reconcile` maps `Started` to **no `Claim`**, so
///    the Card's state stays `Unknown` — never guessed into `Idle` or anything else;
/// 6. Rule T auto-Tracks it — the Card the sidebar would show was never asked for by name.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn ta1_a_stub_emitted_session_attached_mints_a_card_with_a_pane_and_state_unknown() -> Result<()> {
    let harness = harness!();

    let session = "oc-tui-attached-1";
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
    // never heard of this Session at all. The control that proves the Card below is minted by
    // the event under test, not by some pre-existing state.
    let before = harness.run_agentlemancer(&["doctor", "--explain", session])?;
    if !before.contains("no known session id starts with") {
        bail!(
            "the Session must be genuinely unknown before the attached hook lands — doctor \
             said:\n{before}"
        );
    }

    // The scripted command: the stub dispatches a detached `agentlemancer hook opencode` carrying
    // `agentlemancer.session.attached`, forwarding its own (real) $WEZTERM_PANE — the same mechanism
    // `opencode_detached_fidelity.rs` uses for `session.idle`, generalized to the new kind.
    harness.send_line(pane, "hook agentlemancer.session.attached")?;
    harness.wait_for_text(
        pane,
        "the stub's own confirmation that it dispatched the hook detached",
        |text| text.contains("hook agentlemancer.session.attached for "),
    )?;

    let report = harness.wait_for(
        "doctor to report a verified pane for the attached Session, at the pane it was really \
         started in",
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", session])?;
            let needle = format!("pane {pane} (verified tick");
            Ok(report.contains(&needle).then_some(report))
        },
    )?;

    if !report.contains(&format!("opencode / {session}: state=Unknown")) {
        bail!(
            "the Card must be attributed to opencode and read Unknown — `Started` bears no \
             Claim (ADR-0011), so an attached-but-otherwise-silent Session must never read as \
             Idle, Busy, or Waiting — doctor said:\n{report}"
        );
    }
    if !report.contains("agentlemancer.session.attached") {
        bail!(
            "the event itself must be visible in the Events section, under its own wire \
             spelling, not translated away — doctor said:\n{report}"
        );
    }

    Ok(())
}

/// **TA2 — an in-TUI picker switch moves the pane to the Session now on screen** (`ADR-0011`'s
/// 2026-08-11 addendum: "a birth certificate is not a current address").
///
/// The QA repro that this journey exists to keep fixed, driven end to end against a real
/// `WezTerm`: one pane, launched as `opencode --session A`, whose user then switches to `B` in
/// opencode's own session picker. The stub's `argv` still says `A` — it always will, because
/// that is what the process was *started* as and the kernel's record of an `exec` is not
/// rewritable — while the TUI plugin reports `B` attached to that same pane.
///
/// Before the fix, `A`'s argv-derived pane candidate and `B`'s attached-event one contradicted,
/// "one pane, one claimant" took the pane from **both**, and no future tick could ever break the
/// tie. What is asserted here is the whole of the repair, in the order the user experiences it:
///
/// 1. `A` alone in the pane — argv liveness, verified pane, exactly as before this wave;
/// 2. the switch to `B` — `B` holds the pane, and `A` is alive-but-paneless rather than Dead
///    (opencode keeps every Session of a window in one process, so `A` really is still there);
/// 3. the switch **back** to `A` — the pane returns to `A`, which is the promise
///    `RefusalReason::PaneNotVerified`'s prose makes and could not previously keep.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn ta2_a_picker_switch_moves_the_pane_and_switching_back_returns_it() -> Result<()> {
    let harness = harness!();

    let first = "oc-tui-switch-A";
    let second = "oc-tui-switch-B";
    let stub = harness.opencode_stub_bin().to_string_lossy().into_owned();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&stub, "--session", first],
    )?;
    harness.wait_for_text(pane, "the opencode stub to be ready", |text| {
        text.contains("opencode fixture ready")
    })?;

    // 1. The resume itself: the TUI plugin reports the Session the command line named, and the
    //    two chains — the process's own `argv` and its own attached event — agree on this pane.
    //    That is the ordinary Resurrect this door was built for, and the control for what follows.
    let pane_is = |session: &str| format!("opencode / {session}");
    harness.send_line(pane, "hook agentlemancer.session.attached")?;
    harness.wait_for_text(pane, "the resume's own attached event", |text| {
        text.contains(&format!("for {first} dispatched detached"))
    })?;
    harness.wait_for(
        "doctor to place the resumed Session in the pane it was started in",
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", first])?;
            Ok(report
                .contains(&format!("pane {pane} (verified tick"))
                .then_some(report))
        },
    )?;

    // 2. The picker switch: the plugin reports *another* Session attached to this same pane.
    harness.send_line(
        pane,
        &format!("hook agentlemancer.session.attached {second}"),
    )?;
    harness.wait_for_text(pane, "the switch to be dispatched", |text| {
        text.contains(&format!("for {second} dispatched detached"))
    })?;

    let after_switch = harness.wait_for(
        "doctor to hand the pane to the Session now on screen",
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", second])?;
            Ok(report
                .contains(&format!("pane {pane} (verified tick"))
                .then_some(report))
        },
    )?;
    if !after_switch.contains(&pane_is(second)) {
        bail!("the switched-to Session must be an opencode Card:\n{after_switch}");
    }

    let predecessor = harness.run_agentlemancer(&["doctor", "--explain", first])?;
    if predecessor.contains(&format!("pane {pane} (verified tick")) {
        bail!(
            "the Session the pane was *started* as must not still hold it — a birth certificate \
             is not a current address, and two claimants on one pane is what used to leave it \
             with neither:\n{predecessor}"
        );
    }
    if predecessor.contains("state=Dead") {
        bail!(
            "and it must not be declared Dead either: opencode holds every Session of a window \
             in one process, so A is alive and merely off screen — this rule takes away a \
             place, never a life:\n{predecessor}"
        );
    }

    // 3. The switch back: the newest statement about this pane wins, in both directions.
    harness.send_line(
        pane,
        &format!("hook agentlemancer.session.attached {first}"),
    )?;
    harness.wait_for_text(pane, "the switch back to be dispatched", |text| {
        text.contains(&format!("for {first} dispatched detached"))
    })?;

    harness.wait_for(
        "doctor to return the pane to the Session the user switched back to",
        |harness| {
            let report = harness.run_agentlemancer(&["doctor", "--explain", first])?;
            Ok(report
                .contains(&format!("pane {pane} (verified tick"))
                .then_some(report))
        },
    )?;

    let yielded = harness.run_agentlemancer(&["doctor", "--explain", second])?;
    if yielded.contains(&format!("pane {pane} (verified tick")) {
        bail!(
            "and the Session switched away from must yield the pane rather than contest it into \
             nobody's hands — the older claim is not the pane's truth:\n{yielded}"
        );
    }

    Ok(())
}
