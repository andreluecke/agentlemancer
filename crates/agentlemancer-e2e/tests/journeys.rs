//! The six end-to-end journeys, each one a whole user story against a real agentlemancer.
//!
//! Every test here starts a **private headless `WezTerm`** and drives agentlemancer through it —
//! keystrokes in with `wezterm cli send-text`, the sidebar read back with `wezterm cli get-text`,
//! pane geometry checked with `wezterm cli list --format json`. Nothing is faked: the poll loop,
//! the `wezterm cli` calls agentlemancer itself makes, the `ps` lookups, the hook reporter, the
//! `state.json` writes and the event log are all the production ones. What is *stubbed* is the
//! Harness — a script standing in for Claude Code that emits real hook events through the
//! real `agentlemancer hook` subcommand (`agentlemancer_e2e::stub_source`).
//!
//! They are `#[ignore]`d so `cargo test --workspace` stays fast and hermetic. Run them with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```
//!
//! With no `WezTerm` on the machine every journey prints a skip line and passes; set
//! `AGENTLEMANCER_E2E_REQUIRE=1` to make that a failure instead. The e2e Docker image sets it
//! (`docker/e2e.Dockerfile`); GitHub CI does not run the journeys at all (`.github/workflows/ci.yml`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_e2e::{
    Harness, PLAIN_LOOK, Placement, SidebarScreen, after_first_cell, agent_row, agent_rows,
    attention_index, finder_row, finder_table, is_crypt_header, keys_to_attention_row, quiet_count,
    quiet_row, row_state, state_glyph,
};
use agentlemancer_store::Store;
use anyhow::{Context as _, Result, bail};

/// The skip guard every journey opens with.
///
/// `Ok(None)` from `Harness::start` means "no `WezTerm` here", already reported on stderr.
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

/// A Crypt header's own text past its expand marker, exactly as
/// `agentlemancer_ui::render::draw_crypt_header` draws it (`ADR-0035`, R16): the
/// pill `{title}{edge}` at the left, and one ` {glyph}{n}` per attention count the journey names
/// — the project's Waiting (`◆`), Done (`✓`) and Busy (`◐`) agents, in that order, each only when
/// non-zero — as one block right-aligned against the list's edge. Idle, Unknown and Dead agents
/// are not counted on the header, and the old `({count})` of every Card is gone. The shared half
/// of [`group_header_line`]'s unselected and selected reads, as `(pill, counts)`.
///
/// The edge glyph is `Structure::CryptTagEdge` at its **default (unicode) tier** — `❯`, not the
/// nerdfont-only powerline separator U+E0B0 (`ADR-0014`) — the neon tag's own closing edge, drawn
/// immediately after the title, with no space before it. Spelled out here rather than pulled in
/// from `agentlemancer_ui`'s glyph table: one glyph is a smaller thing to keep in step than a lookup
/// whose only purpose is to make this assertion agree with the renderer by construction.
fn group_header_text(title: &str, counts: &[(CardState, usize)]) -> (String, String) {
    let mut text = String::new();
    for (state, count) in counts {
        text.push(' ');
        text.push_str(state_glyph(*state));
        text.push_str(&count.to_string());
    }
    (format!("{title}❯"), text)
}

/// The line of `screen` that is the expanded Crypt header reading exactly
/// [`group_header_text`] — `▾ ` in column 0 (R3: no selection prefix), the pill,
/// blanks, then the counts at the line's end — selected or not. Exact, so a header with a count
/// the journey did not name (or missing one it did) is not this header.
fn group_header_line<'a>(
    screen: &'a str,
    title: &str,
    counts: &[(CardState, usize)],
) -> Option<&'a str> {
    let (pill, text) = group_header_text(title, counts);
    screen.lines().find(|line| {
        line.strip_prefix("▾ ")
            .and_then(|rest| rest.strip_prefix(pill.as_str()))
            .is_some_and(|rest| rest.trim() == text.trim())
    })
}

/// Asserts the expanded Crypt header `title` with exactly `counts` is drawn, printing the whole
/// screen when it is not.
fn assert_group_header(screen: &str, title: &str, counts: &[(CardState, usize)]) -> Result<()> {
    if group_header_line(screen, title, counts).is_some() {
        return Ok(());
    }
    let text = group_header_text(title, counts);
    bail!("expected the Crypt header {text:?} on the sidebar, found:\n{screen}")
}

/// Whether `row` — an [`agent_rows`] line — is the agent titled `title`: past its lead blanks
/// and, on an agent row under its worktree, its Lineage arrow, the state glyph, one blank, then a
/// title starting with `title`.
fn row_titled(row: &str, title: &str) -> bool {
    after_first_cell(row)
        .unwrap_or(row)
        .trim_start()
        .trim_start_matches(['▾', '▸'])
        .trim_start()
        .split_once(' ')
        .is_some_and(|(_, rest)| rest.trim_start().starts_with(title))
}

/// The states `title`'s agent is drawn in on `screen`, one per agent row ([`agent_rows`]) it
/// has — empty when the list draws no row for it.
fn listed_states(screen: &str, title: &str) -> Vec<CardState> {
    agent_rows(screen)
        .into_iter()
        .filter(|row| row_titled(row, title))
        .filter_map(row_state)
        .collect()
}

/// The attention row titled `title` and the second line it grows while selected (amended
/// 2026-10-21: in every band) — the line right
/// below it, indented three blanks. `None` when no such row is drawn; `Some((row, None))` when it
/// is drawn without a second line.
fn attention_row_lines<'a>(screen: &'a str, title: &str) -> Option<(&'a str, Option<&'a str>)> {
    let lines: Vec<&str> = screen
        .lines()
        .take_while(|line| !is_crypt_header(line))
        .collect();
    let at = lines.iter().position(|line| {
        after_first_cell(line).is_some_and(|rest| !rest.starts_with(' ')) && row_titled(line, title)
    })?;
    // The grown line: two blanks past the first cell (three in all in plain; the immersive glow's
    // edge, then three), then text that is not the `… n more` overflow line.
    let second = lines.get(at + 1).copied().filter(|line| {
        after_first_cell(line).is_some_and(|rest| {
            rest.starts_with("  ") && !rest.trim().is_empty() && !rest.trim_start().starts_with('…')
        })
    });
    Some((lines[at], second))
}

/// Selects the attention row titled `title` and waits until `shows(row, second_line)` holds for
/// it — its first line and the second line it grows while selected — answering the screen that
/// showed it. The row is reached by its index counted from the screen ([`keys_to_attention_row`]);
/// a turn starting or ending reorders the sections between that read and the keys, so while the
/// condition does not hold the keys are sent again every two seconds, counted from the screen
/// then. A press on the row already selected changes nothing, so a resend can only correct.
///
/// # Errors
///
/// A failed read or send, or a condition that never held inside the deadline.
fn select_attention_row_until(
    harness: &Harness,
    sidebar: u64,
    what: &str,
    title: &str,
    shows: impl Fn(&str, &str) -> bool,
) -> Result<String> {
    const RESEND: Duration = Duration::from_secs(2);
    let mut sent: Option<Instant> = None;
    harness.wait_for(what, |harness| {
        let text = harness.text(sidebar)?;
        if let Some((row, Some(second))) = attention_row_lines(&text, title)
            && shows(row, second)
        {
            return Ok(Some(text));
        }
        if sent.is_none_or(|at| at.elapsed() >= RESEND)
            && let Some(index) = attention_index(&text, title)
        {
            harness.send(sidebar, &keys_to_attention_row(index))?;
            sent = Some(Instant::now());
        }
        Ok(None)
    })
}

/// **J1 — the morning after.** Yesterday's Sessions are on disk; agentlemancer starts and tells the
/// truth about all three of them.
///
/// The whole startup-backfill path (`docs/acceptance/persistence.feature`): two Sessions ran and
/// ended while agentlemancer was not running — their transcripts and their hook events are already on
/// disk, written by the real reporter — and one is still alive in a pane. A fresh agentlemancer must
/// reconstruct the present from the files rather than start blank, and must not guess a state for
/// any of them.
///
/// Asserts: all three titles (each derived from the Session's first prompt by the Claude Code
/// adapter), two of them `Dead` and one `Idle`, each a quiet row under its worktree (`ADR-0035`:
/// an Idle, Unknown or Dead agent is listed there alone), exactly two Dead rows, and
/// the Crypt header with no attention count — Idle and Dead agents are not counted on it.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j1_the_morning_after() -> Result<()> {
    let harness = harness!();

    // Two Sessions that ended last night: a transcript each, and the four hook events their
    // reporter appended while agentlemancer was not running. No pane — they are gone.
    for (session, prompt) in [
        ("morning-dead-one", "sort the graveyard"),
        ("morning-dead-two", "bury the evidence"),
    ] {
        harness.write_transcript(session, prompt)?;
        for kind in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
            harness.hook(session, kind, None)?;
        }
    }
    harness.track(&["morning-dead-one", "morning-dead-two", "morning-live"])?;

    // And one that survived the night, still sitting at its prompt in its own pane.
    let fixture = harness.start_fixture(Placement::NewTab, "morning-live")?;
    harness.send_line(fixture, "prompt revive the dead")?;
    harness.wait_for_text(fixture, "the live Session to finish its turn", |text| {
        text.contains("idle after revive the dead")
    })?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    let screen = harness.wait_for_text(
        sidebar,
        "the sidebar to show two Dead quiet rows and one Idle one",
        |text| {
            quiet_row(text, CardState::Dead, "sort the graveyard").is_some()
                && quiet_row(text, CardState::Dead, "bury the evidence").is_some()
                && quiet_row(text, CardState::Idle, "revive the dead").is_some()
        },
    )?;

    assert_group_header(&screen, "proj", &[])?;
    if quiet_count(&screen, CardState::Dead) != 2 {
        bail!("expected exactly two Dead quiet rows, found:\n{screen}");
    }
    Ok(())
}

/// **J2 — new arrival.** A Session that starts *while agentlemancer is watching* grows a Card, with no
/// restart of anything.
///
/// The sidebar is confirmed empty first, so the Card that appears can only have come from this
/// tick's observation. The stub emits `SessionStart`, then `UserPromptSubmit` and `Stop` for one
/// turn, all through the real reporter from inside its own pane — so the pane id on each event is
/// the one `$WEZTERM_PANE` gave it, exactly as a real agent's would be.
///
/// Asserts: the Card appears without agentlemancer being restarted (same pane, still running), the
/// Crypt is created around it (its header counting the one Done agent), the title is the one the
/// Claude Code adapter derives from the first prompt, and the state settles on `Done` — a row in
/// the Needs you section (`ADR-0035`).
///
/// Arc 14 (intent A1/A2): this turn ends after agentlemancer started (so after its delivery watermark),
/// in a pane nobody has looked at, inside a headless mux that lists no GUI client — focus is
/// unknown and only a Jump clears Done. Every journey below that starts agentlemancer *before* its
/// fixture's turn ends therefore settles on `Done`, not `Idle`; J1, whose turn ends before
/// agentlemancer starts, reads the backfilled edge as seen and stays `Idle`.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j2_new_arrival() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "an empty sidebar to start from", |text| {
        text.contains(agentlemancer_core::lexicon::Phrase::EmptySidebar.display(harness.words()))
    })?;

    let fixture = harness.start_fixture(Placement::NewTab, "new-arrival")?;
    harness.send_line(fixture, "prompt raise the parser")?;

    let screen = harness.wait_for_text(
        sidebar,
        "the new Session's row to appear in Needs you, Done, titled from its prompt",
        |text| agent_row(text, CardState::Done, "raise the parser").is_some(),
    )?;

    assert_group_header(&screen, "proj", &[(CardState::Done, 1)])?;
    // No restart: this is the same agentlemancer process, in the same pane, that was showing an empty
    // sidebar a moment ago — nothing here spawned a second one.
    let still_there = harness.pane(sidebar)?;
    if still_there.pane_id != sidebar {
        bail!("agentlemancer's own pane changed under the test: {still_there:?}");
    }
    Ok(())
}

/// **J3 — jump.** `Enter` on a live Card focuses that Session's pane.
///
/// The two panes deliberately share one tab, because `wezterm cli list` reports activity *per
/// tab* (`is_active` means "the active pane of its own tab") and there is no field naming the
/// window's active tab. Within one tab the check is exact, and the test sets the starting
/// position rather than assuming it: agentlemancer's pane is activated first, so the flip Jump
/// performs cannot be confused with the state `split-pane` left behind.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j3_jump() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::SplitOf(sidebar), "jump-target")?;
    harness.send_line(fixture, "prompt open the gate")?;
    harness.wait_for_text(
        sidebar,
        "the live agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, "open the gate").is_some(),
    )?;

    // `split-pane` leaves the *new* pane active, so start from the opposite of what Jump does.
    harness.cli(&["activate-pane", "--pane-id", &sidebar.to_string()])?;
    harness.wait_for_pane("agentlemancer's own pane to be the active one", |pane| {
        pane.pane_id == sidebar && pane.is_active
    })?;

    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "\r")?;

    let jumped = harness.wait_for_pane("the Session's pane to become the active one", |pane| {
        pane.pane_id == fixture && pane.is_active
    })?;

    let sidebar_pane = harness.pane(sidebar)?;
    if jumped.tab_id != sidebar_pane.tab_id {
        bail!("the journey's two panes must share a tab: {jumped:?} vs {sidebar_pane:?}");
    }
    if sidebar_pane.is_active {
        bail!("Jump must move the focus off agentlemancer's own pane: {sidebar_pane:?}");
    }
    Ok(())
}

/// **J4 — death and resurrection.** The agent ends; its Card goes `Dead`; the come-here gesture
/// brings the Session back in a new pane at the window's right edge.
///
/// The gesture is `c` (equivalently `backspace`), not `Enter`. That changed with `ADR-0005`, and
/// it is a design change rather than a test being loosened: `Enter` is now Jump and only Jump,
/// so on a Dead Card it is an honest refusal naming Resurrect, and "bring it back here" is the
/// come-here gesture's sentence. What this journey asserts — a real resumed pane, running the
/// adapter's own resume command line, at the right edge — is unchanged.
///
/// The signature move (CONTEXT.md "Resurrect"). Two independent things are checked, because
/// either alone would be a weaker claim: the mux really opened a pane, *and* what it started
/// there was `claude --resume <session-id>` — read back out of the stub's own argv log, which
/// only the resurrected process could have written.
///
/// Placement is checked as geometry rather than as a mux call: the new pane's `left_col` is the
/// largest in the tab, which is what "at the window's right edge" means with no GUI to look at.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j4_death_and_resurrection() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::SplitOf(sidebar), "resurrect-me")?;
    harness.send_line(fixture, "prompt walk the halls")?;
    harness.wait_for_text(
        sidebar,
        "the live agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, "walk the halls").is_some(),
    )?;

    // The agent ends of its own accord, reporting it — and its pane closes with it.
    harness.send_line(fixture, "end")?;
    harness.wait_for_text(sidebar, "the agent to go Dead, a quiet row", |text| {
        agent_row(text, CardState::Dead, "walk the halls").is_some()
    })?;

    let tab = harness.pane(sidebar)?.tab_id;
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;

    let resurrected = harness.wait_for_pane("a resurrected pane beside the sidebar", |pane| {
        pane.tab_id == tab && pane.pane_id != sidebar && pane.pane_id != fixture
    })?;

    // What was started there: the adapter's own resume command line, verbatim.
    let invocations = harness.wait_for("the stub to record its resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume resurrect-me")))
    })?;
    if !invocations.contains(&format!("pane={}", resurrected.pane_id)) {
        bail!("the resume ran in some other pane than the new one: {invocations}");
    }

    // Where it was started: the right edge of agentlemancer's own window.
    let sidebar_pane = harness.pane(sidebar)?;
    if resurrected.left_col <= sidebar_pane.left_col {
        bail!("the resurrected pane is not right of the sidebar: {resurrected:?}");
    }
    let rightmost = harness
        .panes()?
        .into_iter()
        .filter(|pane| pane.tab_id == tab)
        .map(|pane| pane.left_col)
        .max();
    if rightmost != Some(resurrected.left_col) {
        bail!("the resurrected pane is not the rightmost in its tab: {resurrected:?}");
    }
    Ok(())
}

/// **J5 — call and slay.** A living Session is fetched out of another tab, then asked to end.
///
/// Call moves the *same* pane (ADR-0004): the agent inside it keeps running and is never
/// signalled, which is why the assertion is on the pane's `tab_id` changing rather than on a new
/// pane appearing. Slay then asks — once, with `SIGTERM`, never `SIGKILL` — and the proof is
/// the marker file the stub writes from its own `TERM` trap: a process that had been killed
/// outright could not have written it.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j5_call_and_slay() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "call-me")?;
    harness.send_line(fixture, "prompt answer the summons")?;
    harness.wait_for_text(
        sidebar,
        "the live agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, "answer the summons").is_some(),
    )?;

    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    let before = harness.pane(fixture)?;
    if before.tab_id == sidebar_tab {
        bail!("this journey needs the Session in another tab, found {before:?}");
    }

    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;

    let called = harness.wait_for_pane(
        "the Session's pane to arrive in agentlemancer's tab",
        |pane| pane.pane_id == fixture && pane.tab_id == sidebar_tab,
    )?;
    if called.left_col <= harness.pane(sidebar)?.left_col {
        bail!("Call's default placement is the right edge, found {called:?}");
    }

    // Slay asks every time. The question names the Card's title, not its session id
    // (`domain::session_reference` — the id appears only when no title exists).
    harness.send(sidebar, "x")?;
    harness.wait_for_text(sidebar, "the Slay confirmation", |text| {
        text.contains(&format!(
            "{} \"",
            agentlemancer_core::lexicon::Term::Slay.display(harness.words())
        )) && text.contains("y confirm")
    })?;
    harness.send(sidebar, "y")?;

    harness.wait_for("the stub's own SIGTERM marker", |harness| {
        Ok(harness.terminated("call-me").then_some(()))
    })?;
    harness.wait_for_text(
        sidebar,
        "the agent to go Dead, a quiet row, once it left",
        |text| agent_row(text, CardState::Dead, "answer the summons").is_some(),
    )?;
    Ok(())
}

/// **J6 — the Portal.** Every arrival lands in one designated pane, and whoever was there is
/// Banished to the Shadowrealm: alive, still working, out of sight.
///
/// The whole of `ADR-0005`'s rotation, through production code rather than through raw
/// `wezterm cli` (which is what `portal_pane_mechanics.rs` proved separately): `arrivals.mode =
/// "portal"` in a real `config.toml`, a Portal designated with the real `gentle portal <pane-id>`
/// command line — the form a `WezTerm` keybinding must use — and two Sessions Called in turn.
///
/// Four independent things are asserted, because no one of them alone would be the claim:
/// the arriving pane really lands in the Portal's own tab; the previous occupant really leaves it;
/// that occupant's process is **still running** (its stub answers a prompt after being banished,
/// which a signalled one could not); and the agent whose pane is banished is badged `shadowrealm`
/// while keeping its own state: its row stays a Done row of Needs you (`ADR-0035`),
/// its reason still reads `Done`, and the badge's word sits beside it on the selected row's second
/// line.
///
/// **Amended for `ADR-0009`'s 2026-08-10 addendum.** The Shadowrealm is a `WezTerm` *workspace*
/// now, not a tab, and a hidden window can hold several tabs — a second Banish joins the first
/// hidden window **in a tab of its own** rather than reusing the first Banish's tab
/// (`agentlemancer_system::wezterm::BanishDestination::Join`). So the "both banished panes belong
/// together" assertion below now compares `window_id`, not `tab_id`; `shadowrealm_workspace.rs`
/// is the journey that exercises the workspace identity itself (the `workspace` field, no new
/// visible tab, `gentle shadowrealm release`) end to end.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j6_the_portal() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;
    // Tracked up front so both Cards exist. Both settle Done, so both are rows of the Needs you
    // section (`ADR-0035`), ordered by which changed state first — a fact of the run,
    // not of the journey — so each is selected by its title, never by a position.
    harness.track(&["portal-first", "portal-second"])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;

    // The Portal: a plain shell beside the sidebar, designated through the real command line
    // in its explicit-pane-id form — the one a WezTerm keybinding has to use, because a Lua
    // callback runs outside any pane and has no $WEZTERM_PANE to read.
    let portal = harness.spawn_pane(
        Placement::SplitOf(sidebar),
        &harness.work_dir(),
        &["/bin/sh"],
    )?;
    let said = harness.run_agentlemancer(&["portal", &portal.to_string()])?;
    if !said.contains(&portal.to_string()) {
        bail!("`gentle portal {portal}` must say which pane it recorded, said: {said}");
    }

    // Two living Sessions, both started in their own tabs so "it arrived here" is observable.
    let first = harness.start_fixture(Placement::NewTab, "portal-first")?;
    harness.send_line(first, "prompt take the Portal")?;
    let second = harness.start_fixture(Placement::NewTab, "portal-second")?;
    harness.send_line(second, "prompt take it back")?;
    harness.wait_for_text(sidebar, "both agents to settle Done in Needs you", |text| {
        agent_row(text, CardState::Done, "take the Portal").is_some()
            && agent_row(text, CardState::Done, "take it back").is_some()
    })?;

    // Arrival 1 — the first Session takes the Portal, and the plain shell that was there is
    // Banished.
    harness.select_attention_titled(sidebar, "take the Portal")?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane("the first Session's pane to take the Portal", |pane| {
        pane.pane_id == first && pane.tab_id == sidebar_tab
    })?;
    // **Wait, never a bare read.** Banish is an asynchronous `wezterm cli` pane move, so reading
    // the pane straight after the arrival races it. Measured 2026-08-25 in the Linux e2e image:
    // this journey passed 3/3 run alone and failed in the full serial suite, where ten prior
    // journeys shift the timing enough for the read to lose. The identical assertion for the
    // *second* Banish below already waits; this one did not, which is the whole defect. The wait
    // is bounded, so an occupant that never leaves still fails.
    let banished_shell = harness
        .wait_for_pane("the Portal's previous occupant to leave the tab", |pane| {
            pane.pane_id == portal && pane.tab_id != sidebar_tab
        })?;

    // Arrival 2 — the second Session takes the Portal, and the *first Session* is Banished in turn.
    // This is the rotation proper: a living agent displaced, not a shell.
    harness.select_attention_titled(sidebar, "take it back")?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane("the second Session's pane to take the Portal", |pane| {
        pane.pane_id == second && pane.tab_id == sidebar_tab
    })?;
    let banished_agent = harness
        .wait_for_pane("the first Session's pane to be banished", |pane| {
            pane.pane_id == first && pane.tab_id != sidebar_tab
        })?;
    // A second Banish joins the same hidden *window* the first one made, in a tab of its own
    // (`ADR-0009`'s 2026-08-10 addendum) — never a tab shared with the first, and never a second
    // hidden window either.
    if banished_agent.window_id != banished_shell.window_id {
        bail!(
            "both banished panes belong in the one hidden Shadowrealm window: {banished_agent:?} \
             vs {banished_shell:?}"
        );
    }
    if banished_agent.tab_id == banished_shell.tab_id {
        bail!(
            "a second Banish joins the hidden window in a tab of its own, not the first \
             Banish's tab: {banished_agent:?} vs {banished_shell:?}"
        );
    }

    // The sidebar says where it is without saying anything different about what it is: the badge
    // sits *beside* the state, never in place of it — the row is still a Done row and its reason
    // still reads `Done`, with `shadowrealm` on the second line the selected row grows. Asserted
    // before the prompt below, so the state being asserted is the settled one rather than
    // whatever the next turn is doing.
    let badged_done = |row: &str, second: &str| {
        row_state(row) == Some(CardState::Done)
            && second.contains(
                agentlemancer_core::lexicon::Term::ShadowrealmBadge.display(harness.words()),
            )
            && (row.contains("Done") || second.contains("Done"))
    };
    select_attention_row_until(
        &harness,
        sidebar,
        "the banished agent's Done row, selected, badged shadowrealm",
        "take the Portal",
        badged_done,
    )?;

    // Alive, still working, out of sight: the banished stub answers a prompt, and the sidebar
    // follows it into Busy *while still badged*. A pane that had been signalled or closed could
    // do neither.
    harness.send_line(first, "prompt still working in the shadowrealm")?;
    harness.wait_for_text(first, "the banished agent to finish a turn", |text| {
        text.contains("idle after still working in the shadowrealm")
    })?;
    select_attention_row_until(
        &harness,
        sidebar,
        "the banished agent back at Done, still badged",
        "take the Portal",
        badged_done,
    )?;
    Ok(())
}

/// **J6b — the Portal, spawn path.** FIX 1's other half: `Mux::spawn_into_portal` (Resurrect's
/// and Summon's rotation), exercised against the real mux at least once. J6 above only drives
/// `move_pane_into_portal` (Call); before this test the double-spawn hazard the fix closed —
/// `portal_gone` mistaking a post-arrival park failure for "nothing was attempted" and spawning a
/// *second* `claude --resume` into the Portal — had zero real-`wezterm` coverage on the spawn side.
///
/// The gesture is `c`, equivalently `backspace` (see J4): on a Dead Card, come-here is Resurrect.
/// A plain shell holds the Portal; the Dead Card's Resurrect must land its fresh pane there and
/// banish the shell, exactly as J6 proves for a living Call.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j6b_the_portal_spawn_path() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;
    harness.track(&["portal-spawn-dead"])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;

    let portal = harness.spawn_pane(
        Placement::SplitOf(sidebar),
        &harness.work_dir(),
        &["/bin/sh"],
    )?;
    let said = harness.run_agentlemancer(&["portal", &portal.to_string()])?;
    if !said.contains(&portal.to_string()) {
        bail!("`gentle portal {portal}` must say which pane it recorded, said: {said}");
    }

    // A Dead Card: the Session ran and ended before the come-here gesture below, so the mux path
    // exercised is `spawn_into_portal`, not `move_pane_into_portal` (which J6 already covers).
    let fixture = harness.start_fixture(Placement::NewTab, "portal-spawn-dead")?;
    harness.send_line(fixture, "prompt about to die")?;
    harness.wait_for_text(
        sidebar,
        "the live agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, "about to die").is_some(),
    )?;
    harness.send_line(fixture, "end")?;
    harness.wait_for_text(sidebar, "the agent to go Dead, a quiet row", |text| {
        agent_row(text, CardState::Dead, "about to die").is_some()
    })?;

    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;

    let resurrected = harness.wait_for_pane("a resurrected pane to take the Portal", |pane| {
        pane.pane_id != sidebar && pane.pane_id != portal && pane.tab_id == sidebar_tab
    })?;

    // What was started there: the adapter's own resume command line, verbatim — the same proof
    // J4 uses, so a second spawn (the bug FIX 1 closes) would show up as a second matching line.
    let invocations = harness.wait_for("the stub to record its resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume portal-spawn-dead")))
    })?;
    if !invocations.contains(&format!("pane={}", resurrected.pane_id)) {
        bail!("the resume ran in some other pane than the Portal's new occupant: {invocations}");
    }
    let resume_count = occurrences(
        &harness.stub_invocations()?.join("\n"),
        "--resume portal-spawn-dead",
    );
    if resume_count != 1 {
        bail!(
            "exactly one resume of portal-spawn-dead must have been started, found {resume_count}: \
             {invocations}"
        );
    }

    // The shell that held the Portal is banished, exactly as J6 proves for the move path.
    // **Wait, never a bare read.** Banish is an asynchronous `wezterm cli` pane move, so reading
    // the pane straight after the arrival races it. Measured 2026-08-25 in the Linux e2e image:
    // this journey passed 3/3 run alone and failed in the full serial suite, where ten prior
    // journeys shift the timing enough for the read to lose. J6's own second Banish assertion
    // already waited; this one and J6's first did not, which is the whole defect. The wait is
    // bounded, so an occupant that never leaves still fails — nothing is weakened here.
    harness.wait_for_pane("the Portal's previous occupant to leave the tab", |pane| {
        pane.pane_id == portal && pane.tab_id != sidebar_tab
    })?;
    Ok(())
}

/// Writes one **static** Claude Code transcript directly into `folder`'s project directory — no
/// live process, no hook events, no pane ever. `Harness::write_transcript` always writes into
/// the harness's single project folder; J7 needs a *second* folder the Finder can scope to, so
/// this is that same file shape, aimed anywhere.
///
/// Answers the transcript's own path, so the caller can byte-compare it before and after — proof
/// that Raise (CONTEXT.md "Raise") never touches a Session's own files, only agentlemancer's tracking
/// store.
///
/// # Errors
///
/// Any filesystem failure creating the directory or writing the file.
fn write_static_transcript(
    harness: &Harness,
    folder: &Path,
    session: &str,
    prompt: &str,
) -> Result<PathBuf> {
    let dir = harness
        .claude_home()
        .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
        .join(agentlemancer_agents::claude_code::project_dir_name(folder));
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let cwd = folder.to_string_lossy().into_owned();
    let lines = format!(
        "{}\n{}\n",
        serde_json::json!({ "type": "session", "cwd": cwd }),
        serde_json::json!({
            "type": "user",
            "cwd": cwd,
            "message": { "content": prompt },
        }),
    );
    let path = dir.join(format!(
        "{session}.{}",
        agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
    ));
    std::fs::write(&path, lines).with_context(|| format!("writing {}", path.display()))?;
    Ok(path)
}

/// Sets `path`'s modification time `age` into the past.
///
/// The Catalog's age (`agentlemancer_ui::catalog::CatalogView::age_millis`, mirrored by
/// `agentlemancer_agents::claude_code`'s own `mtime_millis`) is read from a transcript's own mtime,
/// and a transcript this test just wrote is at most a few seconds old — which `theme::age_tag`
/// would render in seconds, not the `m`/`h`/`d`/`w` unit family this journey means to pin.
/// Backdating is what makes the Finder's age tag an honest, chosen value instead of a coin flip
/// on how fast the test happened to run.
///
/// # Errors
///
/// A file that could not be opened for writing, or whose mtime could not be changed.
fn backdate(path: &Path, age: Duration) -> Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .with_context(|| format!("opening {} to backdate it", path.display()))?;
    file.set_modified(SystemTime::now() - age)
        .with_context(|| format!("backdating {}", path.display()))
}

/// Whether `screen` shows a rendered age tag: an ASCII digit immediately followed by one of
/// `theme::age_tag`'s unit letters (`m`/`h`/`d`/`w`) — the CONTRACTED content this journey pins
/// (an age *unit*), deliberately not the exact string a particular rendering spells it as.
fn contains_age_unit(screen: &str) -> bool {
    let bytes = screen.as_bytes();
    bytes
        .windows(2)
        .any(|pair| pair[0].is_ascii_digit() && matches!(pair[1], b'm' | b'h' | b'd' | b'w'))
}

/// Whether the selected line of `screen` ([`SidebarScreen::selected_line`]) is the Crypt header
/// naming `title` with exactly `counts` ([`group_header_line`]): a header's selection is the
/// selection tint alone (R3).
fn group_header_selected(
    screen: &SidebarScreen,
    title: &str,
    counts: &[(CardState, usize)],
) -> bool {
    screen.selected_line().is_some_and(|(_, selected)| {
        group_header_line(screen.text(), title, counts) == Some(selected)
    })
}

/// Moves the sidebar's selection onto the first Crypt header (confirmed), then presses `j`
/// `more_presses` further times, and confirms the Crypt named `title` with exactly `counts` (see
/// [`group_header_selected`]) is the one now selected.
///
/// The same confirmation shape as `Harness::select_tree_card`, generalised past "exactly one
/// Crypt": the first header pins the selection to a known row before the remaining presses walk
/// it onward (each Crypt's rows are its header, its worktree rows, then their agent rows — every
/// agent has one, whatever its state, `ADR-0037`).
///
/// # Errors
///
/// A failed send, or a selection that never reaches the target header inside the deadline.
fn select_group_header(
    harness: &Harness,
    sidebar: u64,
    title: &str,
    counts: &[(CardState, usize)],
    more_presses: usize,
) -> Result<String> {
    harness.select_first_crypt_header(sidebar)?;
    for _ in 0..more_presses {
        harness.send(sidebar, "j")?;
    }
    let screen = harness.wait_for_sidebar(
        sidebar,
        "the target Group header to become the selection",
        |screen| group_header_selected(screen, title, counts),
    )?;
    Ok(screen.text().to_owned())
}

/// **J7 — the Finder.** A Session buried before agentlemancer ever ran is found, badged, and Raised
/// again, scoped to its own folder alone — and its own files never move.
///
/// The whole of CONTEXT.md's "Finder" and "Raised"/"Buried" pair, through the real overlay
/// rather than through `TrackingState` alone: two folders, each a Crypt of its own, one of which
/// (`proj-second`) holds both a **live**, Raised anchor Session (so its Crypt has a header to
/// select at all — a Crypt with no raised Card renders no header, `reconcile`'s Rule G) and a
/// **buried** Session that never ran (a bare transcript, persisted buried before agentlemancer's first
/// read — Raise, not the come-here gesture, is what a Session with no live-process evidence
/// needs, and it can be reached only from the Finder).
///
/// `F` scopes to the selected row's Crypt (the second one, proven second because it is the one
/// created *after* the first Crypt already had a Card — never by name or by position, which
/// `reconcile`'s Crypt ordering does not promise). The scoped listing is asserted by content —
/// the second folder's own two titles present, the first folder's title absent — never by row
/// position: `agentlemancer_ui::render`'s Finder cards are two lines, title and age on the first and
/// state, badge, and Harness on the second, and this suite was written while that landed,
/// so pinning to content rather than a row number is what keeps this journey correct on either
/// side of that change. The buried card's own `buried` badge word and a real age unit
/// (`contains_age_unit`, below) are asserted the same way — the exact age tag rather than its
/// being present at all is chosen deliberately (`backdate`'s own doc): a Session that never ran
/// would otherwise show an age in *seconds*, which `theme::age_tag` renders honestly but which is
/// not the unit this journey means to pin.
///
/// Which Finder card is selected is never read back either — a Finder card's selection is colour
/// alone, exactly like a sidebar Card's, so there is no text difference to check. Instead the
/// query is narrowed to a substring only the buried Session's title contains, which leaves
/// exactly one card for `enter` to act on regardless of the Catalog's own (unspecified) read
/// order.
///
/// `enter` emits `Intent::Raise` (Rule K, `agentlemancer_core::plan`) and closes the overlay in the
/// same keystroke (`agentlemancer_ui::input::handle_finder`); the Card reappearing in the plain
/// sidebar — with the Finder's own hint text gone — is what proves it is Raised, not merely still
/// painted on a closing frame. The transcript this journey wrote for the buried Session is
/// byte-compared before and after: Raise's only `Command` is `SaveTracking` (Rule K), so the
/// Session's own file must be untouched.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
// One journey, one story, told end to end: splitting it would mean two real muxes and two real
// agentlemancers for one narrative, and every line below is an observation or an assertion about it.
// Deliberately not shortened — no assertion here is weakened to buy the line count (v2a residue,
// closed as `ADR-0017`'s R11).
#[expect(
    clippy::too_many_lines,
    reason = "one journey told end to end; splitting it would need two real muxes for one story"
)]
fn j7_the_finder() -> Result<()> {
    let harness = harness!();

    // Two folders: `proj` (the harness's own single project folder, used by every other journey)
    // and a sibling this journey creates itself, `proj-second` — the Crypt the buried Session
    // below shares its folder with, and the one `F` is scoped to.
    let second_folder = harness
        .work_dir()
        .parent()
        .ok_or_else(|| anyhow::anyhow!("the harness's work dir must have a parent"))?
        .join("proj-second");
    std::fs::create_dir_all(&second_folder)
        .with_context(|| format!("creating {}", second_folder.display()))?;

    // The buried Session: a transcript only, never a pane, never a hook event — persisted buried
    // *before* agentlemancer's first read. This journey's own tracking store is written non-empty
    // (`buried` already holds this Session), so ADR-0008's first-start classification never runs
    // here — this is the *other* way a no-live-evidence Session becomes Buried, the one that
    // predates first start: Rule T never auto-Raises one, so the come-here gesture has no live
    // Card to act on either, and only an explicit Bury (or, on a truly untouched store, first
    // start itself) can put it there. Backdated so its Finder age reads a real unit.
    let buried_session = "finder-buried-target";
    let buried_prompt = "long buried in the second folder";
    let buried_transcript =
        write_static_transcript(&harness, &second_folder, buried_session, buried_prompt)?;
    backdate(&buried_transcript, Duration::from_hours(2))?;
    let original_bytes = std::fs::read(&buried_transcript)
        .with_context(|| format!("reading {}", buried_transcript.display()))?;

    let buried_card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(buried_session.to_owned()),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::from([buried_card]),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    Store::open(harness.data_dir())
        .context("opening the temp tracking store")?
        .save(&tracking)
        .context("persisting the buried Session ahead of agentlemancer's first read")?;

    // The journey reads the buried row's whole title in plain's title column.
    harness.write_config(PLAIN_LOOK)?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    // Folder 1's live, Raised anchor — a Crypt of its own, and (because it is registered first)
    // provably the *first* Crypt, which is what makes folder 2 provably the second one below.
    let first_prompt = "keep the first folder raised";
    let first = harness.start_fixture(Placement::NewTab, "finder-first-anchor")?;
    harness.send_line(first, &format!("prompt {first_prompt}"))?;
    harness.wait_for_text(
        sidebar,
        "the first folder's agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, first_prompt).is_some(),
    )?;
    assert_group_header(&harness.text(sidebar)?, "proj", &[(CardState::Done, 1)])?;

    // Folder 2's own live, Raised anchor — spawned directly into `second_folder` rather than
    // through `Harness::start_fixture`/`Harness::send_line` (both pinned to the harness's single
    // project folder), replicating exactly what they do for an arbitrary `cwd`.
    let stub = harness.stub_bin().to_string_lossy().into_owned();
    let second = harness.spawn_pane(
        Placement::NewTab,
        &second_folder,
        &[&stub, "--e2e-session", "finder-second-anchor"],
    )?;
    harness.wait_for_text(
        second,
        "the second folder's stub agent to be ready",
        |text| text.contains("fixture ready: finder-second-anchor"),
    )?;
    let second_prompt = "hold the second folder open";
    harness.send_line(second, &format!("prompt {second_prompt}"))?;
    let screen = harness.wait_for_text(
        sidebar,
        "the second folder's agent to settle Done in Needs you beside the first",
        |text| {
            agent_row(text, CardState::Done, second_prompt).is_some()
                && agent_row(text, CardState::Done, first_prompt).is_some()
        },
    )?;
    assert_group_header(&screen, "proj-second", &[(CardState::Done, 1)])?;

    // Highlight the SECOND Crypt — folder 2's own header, three `j` presses past the first
    // Crypt's header: its worktree row, the first agent's row under it (EDITED Arc 18 slice 3,
    // `ADR-0037`: a Done agent is listed under its worktree too, so this was two presses), then
    // the second Crypt's header.
    select_group_header(&harness, sidebar, "proj-second", &[(CardState::Done, 1)], 3)?;

    harness.send(sidebar, "F")?;
    harness.wait_for_text(
        sidebar,
        "the Finder scoped to the second folder alone, its buried Session badged and aged",
        // On the table (R20): each row by its title as the table draws it — at 100
        // columns a title wider than its column ends in `…` and its standing badge is shed first —
        // the buried row's own line carrying its age; the first folder's Session nowhere at all.
        |text| {
            let table = finder_table(text);
            finder_row(&table, second_prompt).is_some()
                && finder_row(&table, buried_prompt).is_some_and(|(_, row)| contains_age_unit(row))
                && !text.contains(first_prompt)
        },
    )?;

    // Select the buried card specifically by narrowing the query to it, rather than by reading
    // which one is selected: a Finder card's selection is colour alone, exactly like a sidebar
    // Card's (`draw_finder_card`'s own doc — the two-line cards deliberately read as "the same
    // kind of thing" the sidebar already taught, tint included), so there is no text to check.
    // "buried" is a substring of nothing else on screen — not `first_prompt`, not
    // `second_prompt` — so typing it narrows the scoped Finder to exactly one card, which
    // `reanchor_selected` (`agentlemancer_ui::input`) then cannot help but select.
    harness.send(sidebar, "buried")?;
    harness.wait_for_text(
        sidebar,
        "the query to narrow the scoped Finder to the buried Session alone",
        // The buried Session alone on the table and selected, its badge in the detail pane's
        // `standing:` fact — the table sheds the badge before the title at this width.
        |text| {
            let table = finder_table(text);
            finder_row(&table, buried_prompt).is_some()
                && finder_row(&table, second_prompt).is_none()
                && text.contains(&format!(
                    "standing: {}",
                    // The journey pins `PLAIN_LOOK`, so the binary speaks the plain words whatever
                    // `AGENTLEMANCER_E2E_PRESENTATION` says (`harness.words()` follows that).
                    agentlemancer_core::lexicon::Term::BuriedBadge
                        .display(agentlemancer_core::lexicon::Words::Plain)
                ))
                && !text.contains(second_prompt)
                && !text.contains(first_prompt)
        },
    )?;

    // ADR-0016: `enter` on an unraised row Raises it and the Finder **stays open**, selection left
    // on the row that just earned its badge — so the first thing to wait for is that badge
    // flipping from `buried` to `raised` while still inside the Finder, not the Finder closing.
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the buried Session's row to wear the `raised` badge, Finder still open",
        |text| text.contains(buried_prompt) && text.contains("raised"),
    )?;

    // Only now does the journey close the Finder itself, with `esc`.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(
        sidebar,
        "the buried Session's agent row back in the plain sidebar, Finder closed",
        // Through `finder_open`, not through a key-line literal (`ADR-0018`, F6). This site was
        // the last survivor of the outlawed class `ADR-0017`'s D2 named: `!contains("backspace
        // widens")` is true of a frame that never showed those words, so it could only ever fail
        // to notice a Finder that stayed open — and `ADR-0018` gave the key line a *fourth* state
        // (the value hint), which drops that clause with no keystroke at all.
        |text| !listed_states(text, buried_prompt).is_empty() && !finder_open(text),
    )?;

    // The signature promise: the Session's own transcript, byte for byte, is exactly what this
    // test wrote — Raise moved a `CardId` between two `BTreeSet`s in agentlemancer's own store and
    // touched nothing that belongs to the Session itself.
    let final_bytes = std::fs::read(&buried_transcript)
        .with_context(|| format!("reading {}", buried_transcript.display()))?;
    if final_bytes != original_bytes {
        bail!(
            "Raise must never touch a Session's own files, but {} changed",
            buried_transcript.display()
        );
    }
    Ok(())
}

/// **J8 — the agent is found the way the user's own shell finds it.** A Resurrect whose harness
/// is on no `PATH` the mux server ever saw.
///
/// The 2026-08-10 incident, reproduced as closely as a sandbox can (`ADR-0010`): a Resurrect
/// spawned `opencode --session …` through the mux, `wezterm` resolved it against the *mux
/// server's* inherited `PATH`, and it died on arrival — "No viable candidates found in PATH" — on
/// a machine where the same command typed into the user's own pane worked perfectly.
///
/// **What this journey reproduces, and what it cannot.** The half it reproduces is the one that
/// matters: `Harness::start_resolving_agents_through_the_login_shell` gives the mux server a
/// `PATH` that does not contain the stub Harnesses at all, and puts them on the sandbox
/// `$HOME`'s `.zshrc` instead — so the spawn can only succeed by going through a login *and
/// interactive* shell, which is exactly what agentlemancer now does. The half it cannot reproduce is
/// *why* a real user's `PATH` was bare: `WezTerm` launched from the macOS Dock inherits
/// `launchd`'s environment, and nothing inside a test can make a headless `wezterm-mux-server`
/// be started by `launchd`. Both halves come to the same thing where it counts — the mux server
/// does not know where the agents are — and this journey pins that point. It is deliberately
/// `.zshrc` and not `.zshenv`: a plain `-l` login shell reads `.zshenv` and would pass without
/// `-i`, and `-i` is precisely what the incident machine needed (its `opencode` `PATH` line lives
/// in `.zshrc`).
///
/// Three things are asserted, because any one alone would be a weaker claim: the resume really
/// ran (the stub's own argv log), the process left on the machine is the **agent** and not the
/// shell that started it (`exec`, read back out of `ps` — the attribution pin, since
/// `agentlemancer_agents::recognition::recognize_agent_process` reads `argv[0]`), and
/// agentlemancer itself reads the Card as alive again, which needs that same attribution to have
/// worked end to end.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j8_resurrect_resolves_the_agent_through_the_login_shell() -> Result<()> {
    let Some(harness) = Harness::start_resolving_agents_through_the_login_shell()? else {
        return Ok(());
    };
    let session = "login-shell-resurrect";

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::SplitOf(sidebar), session)?;
    harness.send_line(fixture, "prompt walk the halls")?;
    harness.wait_for_text(
        sidebar,
        "the live agent to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, "walk the halls").is_some(),
    )?;

    harness.send_line(fixture, "end")?;
    harness.wait_for_text(sidebar, "the agent to go Dead, a quiet row", |text| {
        agent_row(text, CardState::Dead, "walk the halls").is_some()
    })?;

    let tab = harness.pane(sidebar)?.tab_id;
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;

    let resurrected = harness.wait_for_pane("a resurrected pane beside the sidebar", |pane| {
        pane.tab_id == tab && pane.pane_id != sidebar && pane.pane_id != fixture
    })?;

    // 1. It ran at all — which, with the stub on no `PATH` the mux server has, is only possible
    //    through the login shell.
    let invocations = harness.wait_for("the stub to record its resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains(&format!("args=--resume {session}"))))
    })?;
    if !invocations.contains(&format!("pane={}", resurrected.pane_id)) {
        bail!("the resume ran in some other pane than the new one: {invocations}");
    }

    // 2. The `exec` pin: what is left running is the agent's own command line, with no shell in
    //    front of it. Without `exec`, `ps` would show `/bin/zsh -l -i -c exec …` here, which
    //    `recognize_agent_process` attributes to no Harness at all.
    let running = harness.wait_for("the resurrected agent to appear in ps", |harness| {
        let matched = harness.processes_matching(&format!("--resume {session}"))?;
        Ok(matched.into_iter().next())
    })?;
    let argv0 = running.split_whitespace().next().unwrap_or_default();
    if !argv0.ends_with("/claude") {
        bail!(
            "ps must show the agent's own argv[0] after the exec, found {running:?} \
             (argv[0] {argv0:?})"
        );
    }
    if running.contains("zsh") || running.contains(" -c ") {
        bail!("the login shell must have been replaced by the agent, found {running:?}");
    }

    // 3. agentlemancer's own reading of the same process: alive again, by the same attribution.
    harness.wait_for_text(
        sidebar,
        "the resurrected agent to read alive again",
        // Listed, and in no row drawn Dead: whatever state the resumed Session reads, by the
        // same attribution, it is not the one it was resurrected from.
        |text| {
            let states = listed_states(text, "walk the halls");
            !states.is_empty() && !states.contains(&CardState::Dead)
        },
    )?;
    Ok(())
}

/// **J10 — the query surface** (`ADR-0016`). A facet term narrows the count, the sort toggle
/// visibly reorders the survivors, and `enter` on a Raised row closes the overlay — through the
/// real Finder, the real ranking, the real sort.
///
/// Two live, Raised Sessions, prompted one after the other so the second is genuinely the more
/// recently active of the two (real wall-clock time, not a stamp this test writes by hand): their
/// titles are chosen so free text scores them *differently* under [`FinderSort::Match`] — one
/// title starts with the query word (`WEIGHT_TITLE_PREFIX`, 400), the other only contains it after
/// a word boundary (`WEIGHT_TITLE_WORD_START`, 300) — which is what makes `ctrl-s`'s switch to
/// [`FinderSort::Age`] a *visible* reordering rather than a no-op: the higher-scoring, *older*
/// Session leads under `match`, and the more recently touched one leads under `age`.
///
/// `b:worktree` (neither Session sits in a worktree) exercises a facet term that narrows the count
/// to `0` without touching the scope's own total — `finder_count_text`'s `n of m`, `m` being the
/// scope before filters. The overlay is then closed and reopened (`f` resets the query to empty on
/// every open, `ADR-0016`) rather than backspaced clean, so this journey also never needs to know
/// how many characters a facet token is.
///
/// [`FinderSort::Match`]: agentlemancer_core::finder::FinderSort::Match
/// [`FinderSort::Age`]: agentlemancer_core::finder::FinderSort::Age
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j10_the_query_surface() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    // The older of the two: "wave" leads its title, the title-prefix weight (400).
    let title_hit_title = "wave into the parser";
    let title_hit = harness.start_fixture(Placement::NewTab, "j10-title-hit")?;
    harness.send_line(title_hit, &format!("prompt {title_hit_title}"))?;
    harness.wait_for_text(
        sidebar,
        "the first Session to settle Done in Needs you",
        |text| agent_row(text, CardState::Done, title_hit_title).is_some(),
    )?;

    // The newer of the two: "wave" sits after a word boundary, the word-start weight (300) — a
    // real match, but a lower-scoring one, so `match` and `age` disagree about which leads.
    let word_start_hit_title = "second wave of changes";
    let word_start_hit = harness.start_fixture(Placement::NewTab, "j10-word-start-hit")?;
    harness.send_line(word_start_hit, &format!("prompt {word_start_hit_title}"))?;
    harness.wait_for_text(
        sidebar,
        "the second Session to settle Done beside the first",
        |text| {
            agent_row(text, CardState::Done, word_start_hit_title).is_some()
                && agent_row(text, CardState::Done, title_hit_title).is_some()
        },
    )?;

    // Open the Finder over the whole Catalog: two Raised Sessions, nothing filtered out yet.
    harness.send(sidebar, "f")?;
    harness.wait_for_text(
        sidebar,
        "the Finder open over both Sessions, unfiltered, each Done on its own table row",
        |text| {
            row_with(text, title_hit_title, "Done").is_some()
                && row_with(text, word_start_hit_title, "Done").is_some()
                && finder_table(text).contains("2 of 2")
        },
    )?;

    // A facet term that matches neither: the count narrows to `0` while the scope's own total
    // (`m`) stays `2` — `n of m` is "how much the query narrowed", not "what is left".
    harness.send(sidebar, "b:worktree")?;
    harness.wait_for_text(
        sidebar,
        "a facet term matching neither Session to narrow the count to 0 of 2",
        |text| finder_table(text).contains("0 of 2"),
    )?;

    // Close and reopen rather than backspacing: `f` resets the query to empty on every open.
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the Finder to close on esc", |text| {
        !finder_open(text)
    })?;
    harness.send(sidebar, "f")?;

    // Free text: both Sessions match, and `match` order — score, then recency — puts the
    // title-prefix hit first even though it is the *older* of the two. The reopened Finder already
    // lists both rows, newest first, before `wave` lands; so the wait also needs the query line to
    // read `> wave`, or a frame drawn before the keys arrive is read as the ranked one (EDITED:
    // the wait was for the two rows alone, which raced on a faster machine, 2026-10-19).
    harness.send(sidebar, "wave")?;
    let by_match = harness.wait_for_text(
        sidebar,
        "both Sessions kept by `wave`, ranked by match with the title-prefix hit first",
        |text| {
            finder_table(text)
                .lines()
                .any(|line| line.trim_end() == "> wave")
                && row_with(text, title_hit_title, "Done").is_some()
                && row_with(text, word_start_hit_title, "Done").is_some()
        },
    )?;
    let title_hit_first = row_with(&by_match, title_hit_title, "Done");
    let word_start_hit_first = row_with(&by_match, word_start_hit_title, "Done");
    match (title_hit_first, word_start_hit_first) {
        (Some(earlier), Some(later)) if earlier < later => {}
        _ => bail!("under `match` the title-prefix hit must lead:\n{by_match}"),
    }

    // `ctrl-s`: the same two rows, now ordered by recency alone — the newer Session leads, which
    // is only a *visible* change because the two orders disagreed in the first place.
    harness.send(sidebar, "\u{13}")?;
    let by_age = harness.wait_for_text(
        sidebar,
        "the sort to flip to age, the more recently touched Session now leading",
        |text| {
            let title_hit_at = row_with(text, title_hit_title, "Done");
            let word_start_hit_at = row_with(text, word_start_hit_title, "Done");
            matches!((title_hit_at, word_start_hit_at), (Some(later), Some(earlier)) if earlier < later)
        },
    )?;
    if !finder_table(&by_age)
        .contains(agentlemancer_core::lexicon::Phrase::FinderSortAge.display(harness.words()))
    {
        bail!("the sort indicator must name the order it switched to:\n{by_age}");
    }

    // Narrow to the title-prefix hit alone, then commit: it is already Raised, so `enter` Jumps
    // and closes rather than raising it again.
    harness.send(sidebar, " parser")?;
    harness.wait_for_text(
        sidebar,
        "the query to narrow to the title-prefix hit alone",
        |text| {
            let table = finder_table(text);
            finder_row(&table, title_hit_title).is_some()
                && finder_row(&table, word_start_hit_title).is_none()
        },
    )?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the Finder to close on enter, the Session's Card still Raised",
        |text| !finder_open(text) && text.contains(title_hit_title),
    )?;
    Ok(())
}

/// Whether the **Finder overlay** is on screen, independently of what it is doing.
///
/// Its title row is the only line in agentlemancer that begins with `find` — `draw_finder_title` writes
/// it and nothing else does — and it is drawn in *every* Finder state: unarmed, armed, and with
/// the pane picker open.
///
/// **The key lines are not a predicate** (`ADR-0017`, D2). Three journeys keyed off the literal
/// `type to filter`, which `ADR-0017`'s R5 dropped to make room for `ctrl-t cast`. Two of them
/// silently became vacuous — `!contains("type to filter")` is true of a frame that never showed
/// it, so "wait for the Finder to close" returned immediately and the next `f` could type into a
/// still-open Finder — and J11 bailed on every run, because after a landed cast the key line is
/// `FinderKeysRaised` and never said those words in the first place. A predicate that cannot tell
/// open from closed is worse than no assertion: it reads like one.
///
/// # A hazard for badge predicates, recorded before it bites (`ADR-0018`)
///
/// The Finder's key line has a fourth state since v2c: type a registered key and a colon and it is
/// replaced by that key's **value list**. `b:` therefore prints all eight badge words —
/// `shadowrealm detached contested superseded buried raised worktree lineage` — on the key line,
/// truncated at 40 cells but with the first several intact. A future journey that types `b:` and
/// then asserts `text.contains("buried")` or `contains("raised")` would be satisfied by the *hint*
/// rather than by any Card's badge, and would pass while proving nothing. No journey does this
/// today. A badge assertion taken while a `key:` hint could be on screen must key off the agent's
/// own row — a sidebar row draws its badges as glyphs, their words only on the selected attention
/// row's second line (`ADR-0035`) — and never off a bare `contains`.
fn finder_open(text: &str) -> bool {
    text.lines().any(|line| line.starts_with("find"))
}

/// The Finder table line index of the row titled `title`, when that same line carries `needle`
/// (its state, a marker): the row as the table draws it, never the detail pane to its right,
/// which repeats the selected row's title.
fn row_with(text: &str, title: &str, needle: &str) -> Option<usize> {
    let table = finder_table(text);
    finder_row(&table, title)
        .filter(|(_, line)| line.contains(needle))
        .map(|(index, _)| index)
}

/// One **pane picker** row's folder name, or `None` for a line that is not a row.
///
/// A row's first line is `{marker}t{tab} · {folder}[ · {occupant}]`
/// (`render::draw_pane_row`); its second is the folder's whole path, indented, which this
/// deliberately does not match. Parsed rather than matched loosely so that "which row is
/// highlighted" is a fact the journey reads rather than one it hopes for.
fn picker_row_name(line: &str) -> Option<String> {
    let body = line
        .strip_prefix("> ")
        .or_else(|| line.strip_prefix("  "))?;
    let (tab, rest) = body.strip_prefix('t')?.split_once(" · ")?;
    if tab.is_empty() || !tab.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(rest.split(" · ").next()?.trim_end().to_owned())
}

/// Every picker row's folder name, in screen order.
fn picker_rows(text: &str) -> Vec<String> {
    text.lines().filter_map(picker_row_name).collect()
}

/// The folder name of the **highlighted** picker row, if one is drawn.
fn picker_selected(text: &str) -> Option<String> {
    text.lines()
        .find(|line| line.starts_with("> "))
        .and_then(picker_row_name)
}

/// Steps the **pane picker** until the highlighted row names `folder`, through the real `j`/`k`
/// keys — **waiting on the selection after every press**.
///
/// The first version of this raced: it read the screen, pressed `j`, and read again immediately,
/// so a dozen presses landed before agentlemancer had redrawn once and the selection ran off the end of
/// the list. It also only ever stepped *forward*, which cannot reach a row above the one the last
/// gesture left the caret on. Both are fixed the same way — compute the distance from what is on
/// screen, then confirm each single step before taking the next (`docs/PRINCIPLES.md`: tests wait
/// on state, never on time).
///
/// Stepping to a *named* row rather than assuming a position keeps this independent of the mux's
/// listing order, which is a fact about wezterm rather than about agentlemancer.
fn step_picker_to(harness: &Harness, sidebar: u64, folder: &str) -> Result<()> {
    let text = harness.text(sidebar)?;
    let rows = picker_rows(&text);
    let Some(target) = rows.iter().position(|name| name.contains(folder)) else {
        bail!("the picker lists no row naming {folder}:\n{text}");
    };
    let Some(selected) = picker_selected(&text) else {
        bail!("the picker highlights no row at all:\n{text}");
    };
    let Some(current) = rows.iter().position(|name| *name == selected) else {
        bail!("the highlighted row {selected:?} is not one of the listed rows:\n{text}");
    };

    let (key, steps) = if target >= current {
        ("j", target - current)
    } else {
        ("k", current - target)
    };
    for step in 1..=steps {
        let want = if key == "j" {
            rows[current + step].clone()
        } else {
            rows[current - step].clone()
        };
        harness.send(sidebar, key)?;
        harness.wait_for_text(
            sidebar,
            &format!("the picker's highlight to reach {want}"),
            |text| picker_selected(text).as_deref() == Some(want.as_str()),
        )?;
    }
    Ok(())
}

/// **J11 — spell-targeting, the destination flow** (`ADR-0017`). Arm a Session in the Finder, point
/// at a pane, and watch the cast land: the Session's pane takes the target's spot, the target's
/// occupant is Banished, and the arming clears without the Finder closing.
///
/// # Why this journey uses the **picker** and not touch-to-target
///
/// It used to drive `wezterm cli activate-pane` as the pointing gesture, and it failed on every
/// serialized run. The reason is this wave's own recorded honest negative, biting a journey written
/// before the rule it depends on: touch-to-target requires an observed **inactive→active
/// transition**, and in a private headless mux every pane created by `spawn --new-tab` is **alone
/// in its own tab**, so every pane reads `is_active: true` permanently. There is no transition to
/// see, no touch fires, and the journey sat at the armed banner until it timed out. The rule was
/// working exactly as designed — under-report, never invent — and the instrument was wrong.
///
/// A genuine transition needs a tab with two panes, which the harness *can* build. It is
/// deliberately **not** built here, and the reason is a rule rather than a preference: `UiState`
/// seeds a touch's baseline from the **last tick's** pane observation, and nothing a journey can
/// read tells it that agentlemancer has observed a pane *activation* — no Card, no badge, no line of the
/// sidebar changes. So a split-based leg could only wait on a clock, and `docs/PRINCIPLES.md` is
/// explicit that tests wait on state and never on time. A flaky touch leg is worth less than none;
/// under-report is the rule's own permitted direction, and the picker is this journey's honest
/// instrument. Recorded in `ADR-0017`'s Known Gaps too.
///
/// # What it drives
///
/// Four panes, arranged so every claim is observable through `wezterm cli list` alone:
///
/// - the **sidebar**, in its own tab;
/// - a **bystander shell** in `j11-shell/`, in a tab of its own — the costless destination. Its
///   own tab, not a split of the sidebar's, because "the arrival took its spot" is `tab_id`
///   changing to *that* tab, and a split of the sidebar's tab would be indistinguishable from an
///   ordinary come-here arrival;
/// - an **ineligible pane** running `cat` in `j11-editor/` — one process, not a shell;
/// - a **living Session**, which is what gets cast.
///
/// The two folders are distinct so a picker row can be identified by name rather than by position.
///
/// The **ineligible** half is checked first, and in the same run: a cast at the `cat` pane must be
/// refused **naming the program**, must move nothing, and must leave the Session armed — so the
/// cast that follows is a second press of the same gesture, not a re-arm.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j11_spell_targeting() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;

    // Distinct folders: a picker row draws its folder's last component, and that is what makes
    // "step until the highlighted row is the one I mean" possible at all.
    let shell_dir = harness.work_dir().join("j11-shell");
    let editor_dir = harness.work_dir().join("j11-editor");
    for dir in [&shell_dir, &editor_dir] {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }

    // The destination: a bare idle shell, in a tab of its own — the costless case.
    let bystander = harness.spawn_pane(Placement::NewTab, &shell_dir, &["/bin/sh"])?;
    let bystander_tab = harness.pane(bystander)?.tab_id;

    // The ineligible pane. Its tab is captured **now**, before anything is refused, so the
    // "nothing moved" assertion below has a fact from before the gesture to compare against.
    let editor = harness.spawn_pane(Placement::NewTab, &editor_dir, &["/bin/cat"])?;
    let editor_tab_before = harness.pane(editor)?.tab_id;

    // The Session that will be cast.
    let agent = harness.start_fixture(Placement::NewTab, "j11-cast")?;
    let agent_tab = harness.pane(agent)?.tab_id;
    harness.send_line(agent, "prompt aim the spell")?;
    harness.wait_for_text(sidebar, "the Session to settle Done in Needs you", |text| {
        agent_row(text, CardState::Done, "aim the spell").is_some()
    })?;

    // Arm it from the Finder. `f` opens over the whole Catalog; the query narrows to this one
    // Session so `ctrl-t` cannot arm a neighbour, and the banner is what proves the arming landed.
    harness.send(sidebar, "f")?;
    harness.wait_for_text(
        sidebar,
        "the Finder to open over the Catalog, the Session Done on its own table row",
        |text| row_with(text, "aim the spell", "Done").is_some(),
    )?;
    harness.send(sidebar, "aim")?;
    harness.send(sidebar, "\u{14}")?; // ctrl-t
    harness.wait_for_text(sidebar, "the banner to name the armed Session", |text| {
        text.contains(agentlemancer_core::lexicon::Term::Armed.display(harness.words()))
            && text.contains("aim the spell")
    })?;

    // `enter` while armed opens pane-picking as a mode **inside** the Finder overlay.
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the pane picker to open inside the Finder",
        |text| {
            text.contains(
                agentlemancer_core::lexicon::Phrase::TargetPickerTitle.display(harness.words()),
            ) && text.contains(
                agentlemancer_core::lexicon::Phrase::TargetPickerKeys.display(harness.words()),
            )
        },
    )?;

    // Miss: cast at the pane running `cat`. Nothing may move, the refusal must name the program,
    // and the Session must stay armed.
    step_picker_to(&harness, sidebar, "j11-editor")?;
    harness.send(sidebar, "\r")?;
    harness.wait_for_text(
        sidebar,
        "the refusal to name the program in that pane",
        |text| text.contains("cat"),
    )?;
    let unmoved = harness.pane(agent)?;
    if unmoved.tab_id != agent_tab {
        bail!("a refused cast must move nothing: {unmoved:?}");
    }
    let editor_pane = harness.pane(editor)?;
    if editor_pane.tab_id != editor_tab_before {
        bail!("and must Banish nobody either: {editor_pane:?}");
    }
    let still_armed = harness.text(sidebar)?;
    if !still_armed.contains(agentlemancer_core::lexicon::Term::Armed.display(harness.words()))
        && !still_armed.contains(
            agentlemancer_core::lexicon::Phrase::TargetPickerTitle.display(harness.words()),
        )
    {
        bail!("the user missed; their intent did not change:\n{still_armed}");
    }

    // Hit: cast at the bystander shell. The Session's pane takes its spot.
    step_picker_to(&harness, sidebar, "j11-shell")?;
    harness.send(sidebar, "\r")?;
    let landed = harness.wait_for_pane("the Session's pane to take the target's spot", |pane| {
        pane.pane_id == agent && pane.tab_id == bystander_tab
    })?;
    if landed.tab_id == sidebar_tab {
        bail!(
            "a cast lands where the user pointed, not where an ordinary arrival would: {landed:?}"
        );
    }

    // The occupant is Banished — alive, out of sight, in a window of its own.
    let banished = harness.wait_for_pane("the bystander shell to be Banished", |pane| {
        pane.pane_id == bystander && pane.tab_id != bystander_tab
    })?;
    if banished.window_id == landed.window_id {
        bail!("Banished panes live in the hidden Shadowrealm window: {banished:?}");
    }

    // **Focus-follow is deliberately not asserted here.** Every pane in this topology is alone in
    // its own tab and therefore reads `is_active: true` whatever agentlemancer did — the same fact that
    // makes touch-to-target untestable here makes its mirror image vacuous. An assertion that
    // cannot fail is worse than none: it reads like coverage. `ADR-0017`'s unit suite pins the
    // `follow` call itself.

    // The arming cleared, and the Finder is still open — ready for a second cast with no reopen.
    let after = harness.wait_for_text(
        sidebar,
        "the banner to clear once the cast landed",
        |text| {
            !text.contains(agentlemancer_core::lexicon::Term::Armed.display(harness.words()))
                && !text.contains(
                    agentlemancer_core::lexicon::Phrase::TargetPickerTitle.display(harness.words()),
                )
        },
    )?;
    if !finder_open(&after) {
        bail!("the Finder stays open after a cast:\n{after}");
    }
    Ok(())
}
