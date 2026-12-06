//! Two journeys for `ADR-0007`'s arrival-integrity wave, driven against the **opencode** stub
//! (`agentlemancer_e2e::OPENCODE_STUB_BIN_NAME`) rather than the Claude Code one every other journey
//! in this crate uses.
//!
//! The opencode stub is the point: it emits **no hook events at all**, which is exactly the
//! incident `docs/adr/0002-hooks-on-disk-state-detection.md`'s 2026-08-09 addendum records — a
//! resumed opencode Session whose plugin fires nothing, so the only evidence of it is the
//! process table (`ps`) and the command line it was started with (`argv`). Every Card here is
//! made "Dead" the same honest way: tracked in `state.json`, with one *stale* `session.created`
//! event laid down ahead of time (for a folder to display), and no live pane, no live process,
//! and no fresh state signal at all — precisely what a resumed opencode Session that predates a
//! `WezTerm` restart looks like from agentlemancer's side before this wave's fix.
//!
//! Both journeys need a real `wezterm` and are `#[ignore]`d for the same reason every other
//! journey in this crate is — see `agentlemancer_e2e`'s module docs. Run them with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, Placement, agent_rows, detail_state, list_column, quiet_count};
use anyhow::{Result, bail};

/// The skip guard every journey opens with — see `journeys.rs`'s own copy.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// How many times `needle` occurs in `haystack`.
fn occurrences(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// Asserts `screen`'s first Crypt header reads exactly `header` (trailing blanks aside),
/// printing the whole screen when it does not.
fn assert_crypt_header(screen: &str, header: &str) -> Result<()> {
    if screen.lines().any(|line| line.trim_end() == header) {
        return Ok(());
    }
    bail!("expected the Crypt header {header:?} on screen, found:\n{screen}")
}

/// The exact count of `session`'s resume invocations in the stub's own argv log.
fn resume_count(harness: &Harness, session: &str) -> Result<usize> {
    Ok(occurrences(
        &harness.stub_invocations()?.join("\n"),
        &format!("--session {session}"),
    ))
}

/// Waits until `session`'s resume invocation has actually reached the argv log.
///
/// A pane existing (`Harness::wait_for_pane`) proves the mux placed it; it says nothing about
/// whether the stub script inside it has run its own first line yet — that is a second, later
/// event, and reading the log before it lands is exactly the race this waits out.
///
/// # Errors
///
/// See [`Harness::wait_for`].
fn wait_for_resume(harness: &Harness, session: &str) -> Result<()> {
    harness.wait_for(
        &format!("{session}'s resume to reach the stub's argv log"),
        |harness| Ok((resume_count(harness, session)? >= 1).then_some(())),
    )
}

/// **OC1 — argv attribution keeps the duplicate spawn from ever happening.** The exact incident
/// `ADR-0002`'s 2026-08-09 addendum reconstructs: a Dead opencode-style Card, resurrected into a
/// designated Portal, and a second come-here press that must never start a second
/// `opencode --session <id>` on top of the first.
///
/// **The load-bearing assertion, checked twice (before and after the second press), is that
/// exactly one stub invocation ever reaches the argv log for this Session** — everything else
/// here exists to make the second press land on a deterministic outcome rather than racing it.
/// This journey waits for the Card to actually leave `Dead` (real liveness, from the process
/// table and its own `argv` — not merely a fresh receipt) before pressing again, so the second
/// press is never a race between "the receipt is still fresh" and "the pane has linked": once
/// the Card is alive, `c`/backspace is Call, not Resurrect (the same gesture, keyed off the
/// Card's own state, `ADR-0005`), and this Card's own verified pane already *is* the designated
/// Portal — the first press's own rotation adopted it. Calling a pane into the tab it
/// already occupies is a same-tab move, which `WezTerm` refuses outright
/// (`MuxError::MoveWithinOneTab`, verified against a real `wezterm` in `portal_pane_mechanics.rs`'s
/// own Q5b) — a deterministic, terminal failure, and the second half of this journey's proof:
/// not just "no second process", but "no second attempt to place one" either.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn oc1_argv_attribution_refuses_the_duplicate_spawn() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;

    // A Dead opencode-style Card: tracked, with one stale event for its folder, no live evidence
    // at all — never a pane, never a process, never a fresh signal.
    harness.track_opencode(&["oc-argv-a"])?;
    harness.hook_opencode("oc-argv-a", "session.created")?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    harness.wait_for_text(sidebar, "the opencode Card to read Dead", |text| {
        quiet_count(text, CardState::Dead) == 1
    })?;

    // The Portal, designated ahead of time exactly as `docs/wezterm.md`'s keybinding would —
    // a plain shell beside the sidebar.
    let portal = harness.spawn_pane(
        Placement::SplitOf(sidebar),
        &harness.work_dir(),
        &["/bin/sh"],
    )?;
    let said = harness.run_agentlemancer(&["portal", &portal.to_string()])?;
    if !said.contains(&portal.to_string()) {
        bail!("`gentle portal {portal}` must say which pane it recorded, said: {said}");
    }

    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "c")?;

    let resurrected = harness.wait_for_pane("a resurrected pane to take the Portal", |pane| {
        pane.pane_id != sidebar && pane.pane_id != portal && pane.tab_id == sidebar_tab
    })?;

    // What was started there: the adapter's own resume command line, and only there.
    let invocations = harness.wait_for(
        "the opencode stub to record its resume invocation",
        |harness| {
            Ok(harness
                .stub_invocations()?
                .into_iter()
                .find(|line| line.contains("args=--session oc-argv-a")))
        },
    )?;
    if !invocations.contains(&format!("pane={}", resurrected.pane_id)) {
        bail!("the resume ran in some other pane than the Portal's new occupant: {invocations}");
    }
    if resume_count(&harness, "oc-argv-a")? != 1 {
        bail!(
            "exactly one resume of oc-argv-a must have been started before the second press, \
             found: {:?}",
            harness.stub_invocations()?
        );
    }

    // The Card is no longer Dead — the process table, and its own argv, now say otherwise.
    // agentlemancer shares its tab with the Portal (`SplitOf`), so it is read at the width the mux
    // reports for it, narrower than `MUX_COLS` (S or M — the list alone, `ADR-0035`).
    let sidebar_cols = u16::try_from(harness.shape(sidebar)?.cols)?;
    harness.wait_for_text(
        sidebar,
        "the Card to leave Dead once the resumed process is observed",
        // The Card's row in the list column — still listed, no longer a Dead quiet row — and the
        // detail pane's own state line when it describes the Card (R20: split, never
        // narrowed).
        |text| {
            let list = list_column(text, sidebar_cols);
            quiet_count(&list, CardState::Dead) == 0
                && !agent_rows(&list).is_empty()
                && detail_state(text, sidebar_cols).admits(|state| state != "Dead")
        },
    )?;

    // The second press: now a Call (the Card is alive), targeting the pane it is already in —
    // a same-tab move, which `WezTerm` refuses deterministically, by its own pane and tab ids.
    // Checked as two shorter, independent substrings rather than one long one: the footer wraps
    // word-by-word at the sidebar's width, and a single long needle could itself straddle the
    // wrap point depending on exactly where the pane/tab numbers happen to land.
    harness.send(sidebar, "c")?;
    let expected_pane_and_tab = format!(
        "pane {} is already in tab {sidebar_tab}",
        resurrected.pane_id
    );
    harness.wait_for_text(
        sidebar,
        "the second press to fail as a same-tab move, never a second spawn",
        |text| text.contains(&expected_pane_and_tab) && text.contains("orphans the pane"),
    )?;

    // And, the concrete guarantee: still exactly one process on this Session, never two.
    let count = resume_count(&harness, "oc-argv-a")?;
    if count != 1 {
        bail!(
            "the second press must not have started a second process, found {count} \
             invocations: {:?}",
            harness.stub_invocations()?
        );
    }
    Ok(())
}

/// **OC2 — no Portal yet, so the first arrival becomes it.** `ADR-0007`'s other new behaviour:
/// under `arrivals.mode = "portal"` with nothing designated, an arrival that cannot rotate
/// **becomes** the Portal — witnessed and recorded through the same sidecar `gentle portal` writes — so
/// the very next arrival rotates through it rather than appending beside it.
///
/// Read back through `gentle doctor`'s own validated report (`ADR-0007`'s doctor-honesty half,
/// exercised here against a real agentlemancer rather than a fabricated tick), which is the whole
/// point of sharing one `validate_portal` between the sidebar and the report: what this journey
/// reads from `doctor` is what the sidebar itself is acting on.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn oc2_the_first_arrival_with_no_portal_becomes_it() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;

    // Two Dead opencode-style Cards, same shape as OC1, pinned in this order — quiet rows under
    // their worktree.
    harness.track_opencode(&["oc-noportal-1", "oc-noportal-2"])?;
    harness.hook_opencode("oc-noportal-1", "session.created")?;
    harness.hook_opencode("oc-noportal-2", "session.created")?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    let screen = harness.wait_for_text(sidebar, "both opencode Cards to read Dead", |text| {
        quiet_count(text, CardState::Dead) == 2
    })?;
    // The header renders `▾ proj{edge}` from column 0 (Arc 18's R3: no selection prefix) —
    // the neon tag's closing edge at its default (unicode) tier, `❯` (`ADR-0014`) — and no state
    // count after it: it counts only Waiting, Done and Busy agents (`ADR-0035`), and both of its
    // agents are Dead.
    assert_crypt_header(&screen, "▾ proj❯")?;

    // Arrival 1 — no Portal designated yet: the come-here gesture appends at the right edge, same
    // as `arrivals.mode = "append-right"` would, and (unlike that mode) the pane it lands in
    // becomes the Portal from this moment on.
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "c")?;

    let first_portal = harness
        .wait_for_pane("the first arrival to land beside the sidebar", |pane| {
            pane.pane_id != sidebar && pane.tab_id == sidebar_tab
        })?;
    wait_for_resume(&harness, "oc-noportal-1")?;
    if resume_count(&harness, "oc-noportal-1")? != 1 {
        bail!(
            "exactly one resume of oc-noportal-1, found: {:?}",
            harness.stub_invocations()?
        );
    }

    // Read back through `gentle doctor`'s own validated report — never the sidecar's raw bytes by
    // hand, which is precisely the honesty `ADR-0007` added to this report.
    let doctor_report = harness.wait_for(
        "`gentle doctor` to report the newly auto-designated Portal",
        {
            let first_portal = first_portal.pane_id;
            move |harness| {
                let report = harness.run_agentlemancer(&["doctor"])?;
                Ok((report.contains("portal:           validated")
                    && report.contains(&format!("pane {first_portal}")))
                .then_some(report))
            }
        },
    )?;
    if !doctor_report.contains("portal:           remembered") {
        bail!("doctor must still show the raw sidecar value, labelled: {doctor_report}");
    }

    // The running sidebar's own `self.panes` only advances once a tick — `gentle doctor` above ran
    // its own, separate, brand-new tick and so cannot say anything about *this* process's own
    // view. Waiting for the first Card to leave `Dead` is the same proxy `OC1` uses: it can only
    // be true once a poll tick has crossed the process table *and* the mux **together**
    // (`gather::gather` reads both in one pass), which is exactly the freshness the next arrival's
    // own `validate_portal` needs to see pane 2 as a real candidate to rotate into.
    harness.wait_for_text(
        sidebar,
        "the first Card to leave Dead once its own tick has observed the new pane",
        |text| quiet_count(text, CardState::Dead) < 2,
    )?;

    // Arrival 2 — a Portal now exists, so the second Session rotates into it: the first Session's
    // pane is banished to the Shadowrealm workspace (`ADR-0009`'s 2026-08-10 addendum). Both
    // Cards stay quiet rows (the first, alive, reads Unknown — no event to say more); their titles
    // tie (the folder), so `CardId` orders them (`ADR-0031`, R6).
    harness.select_tree_card(sidebar, 1)?;
    harness.send(sidebar, "c")?;

    let second_portal = harness.wait_for_pane("the second arrival to take the Portal", |pane| {
        pane.pane_id != sidebar
            && pane.pane_id != first_portal.pane_id
            && pane.tab_id == sidebar_tab
    })?;
    wait_for_resume(&harness, "oc-noportal-2")?;
    if resume_count(&harness, "oc-noportal-2")? != 1 {
        bail!(
            "exactly one resume of oc-noportal-2, found: {:?}",
            harness.stub_invocations()?
        );
    }

    let banished = harness.wait_for_pane(
        "the first arrival to be banished out of the Portal's tab",
        |pane| pane.pane_id == first_portal.pane_id && pane.tab_id != sidebar_tab,
    )?;
    if banished.tab_id == second_portal.tab_id && banished.pane_id == second_portal.pane_id {
        bail!("the banished pane and the new occupant cannot be the same pane: {banished:?}");
    }

    // First arrival's process, still alive and untouched — Banish signals nothing.
    if resume_count(&harness, "oc-noportal-1")? != 1 {
        bail!("the banished Session must not have been re-spawned by the rotation");
    }
    Ok(())
}
