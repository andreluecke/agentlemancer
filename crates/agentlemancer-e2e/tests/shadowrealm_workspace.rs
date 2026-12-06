//! **Journey: the Shadowrealm is a `WezTerm` workspace, and `gentle shadowrealm release` is the
//! guaranteed way back.**
//!
//! `ADR-0009`'s 2026-08-10 addendum activated the successor to the wave-24 tab-based Shadowrealm:
//! being banished is now an **observation** — `PaneObservation::workspace == "shadowrealm"` — read
//! fresh every tick, nothing remembered, nothing adopted. This journey drives that end to end
//! through a real agentlemancer against a real private headless `WezTerm`, exactly like
//! `journeys.rs`'s J6 drives the tab-based rotation, plus the facts that are new in this wave:
//!
//! - a Banish leaves **no new tab in the window the user is looking at** — the whole point of a
//!   workspace over a tab, and the thing `journeys.rs`'s J6 could not observe because a
//!   `PaneObservation`'s `tab_id` alone cannot tell a hidden window's tab from a visible one;
//! - the banished pane's own `workspace` field reads `"shadowrealm"`, observed directly against
//!   `wezterm cli list --format json` (`agentlemancer_e2e::Pane` carries no `workspace` field, so this
//!   file reads it itself — see [`ws_pane`], adapted from `workspace_hiding_mechanics.rs`'s own helper);
//! - Jump refuses a banished Card, naming the come-here remedy;
//! - the come-here gesture brings it back and its workspace reverts to `default`;
//! - `gentle shadowrealm release` reports what it released when something was banished, and reports
//!   "nothing was banished" — running no rename at all — when nothing was.
//!
//! Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored shadowrealm_workspace --test-threads=1
//! ```

use std::collections::BTreeSet;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, NEEDS_YOU, Placement, agent_rows, quiet_count, section_row};
use agentlemancer_ui::{Badge, GlyphTier};
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

/// The skip guard every journey and spike in this crate opens with.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The workspace name a Banish parks into, and the one `gentle shadowrealm release` renames away —
/// deliberately the same literal `agentlemancer_core::ports::SHADOWREALM_WORKSPACE` names, spelled here
/// rather than imported, exactly as `workspace_hiding_mechanics.rs` already does: this file asserts on the
/// wire value a real `wezterm cli` reports, not on whichever constant production code happens to
/// use internally.
const SHADOWREALM_WORKSPACE: &str = "shadowrealm";

/// The name every window starts in — `wezterm cli spawn --help`'s own words, verified in
/// `workspace_hiding_mechanics.rs`'s `Q1b`.
const DEFAULT_WORKSPACE: &str = "default";

/// The glyph a Shadowrealm-badged agent row draws at the right end of its title column, at the
/// default (unicode) glyph tier every journey draws in (`ADR-0035`: a row shows its badges as
/// glyphs; their words only on a selected row's grown second line).
const SHADOWREALM_GLYPH: &str = GlyphTier::Unicode.badge(Badge::Shadowrealm);

/// One pane's window, tab, and workspace, read straight from `wezterm cli list --format json` —
/// the one field (`workspace`) `agentlemancer_e2e::Pane` does not carry, so this journey reads it
/// itself rather than asking `agentlemancer-e2e/src/lib.rs` to grow the field.
///
/// Adapted from `workspace_hiding_mechanics.rs`'s own `WsPane`/`ws_panes`/`ws_pane`, local to that file for
/// the same reason it is local to this one: `tests/*.rs` are independent binaries and cannot share
/// a private helper across files. **Two files now need this field**, not one (the 2026-08
/// architectural review's L12) — `agentlemancer_e2e::Pane` growing it would serve both, at the cost of
/// a shared field the production parser's own struct does not otherwise carry; left duplicated for
/// now rather than folded into a docs-only pass.
#[derive(Debug, Clone)]
struct WsPane {
    pane_id: u64,
    window_id: u64,
    workspace: String,
}

/// Every pane the private mux currently holds, with [`WsPane`]'s fields.
///
/// Strict about `workspace`, like the production parser (`agentlemancer_system::wezterm::parse_pane`)
/// and like `workspace_hiding_mechanics.rs`'s own reader: a listing missing it is an error here, never a
/// silent default that could make a later assertion pass for the wrong reason.
fn ws_panes(harness: &Harness) -> Result<Vec<WsPane>> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    let entries = value
        .as_array()
        .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
    entries
        .iter()
        .map(|entry| {
            let object = entry
                .as_object()
                .ok_or_else(|| anyhow!("expected a pane object, found {entry}"))?;
            let number = |key: &str| -> Result<u64> {
                object
                    .get(key)
                    .and_then(Value::as_u64)
                    .ok_or_else(|| anyhow!("expected a number at `{key}` in {entry}"))
            };
            let workspace = object
                .get("workspace")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("expected a string `workspace` in {entry}"))?
                .to_owned();
            Ok(WsPane {
                pane_id: number("pane_id")?,
                window_id: number("window_id")?,
                workspace,
            })
        })
        .collect()
}

/// One pane by id, with [`WsPane`]'s fields.
fn ws_pane(harness: &Harness, pane_id: u64) -> Result<WsPane> {
    ws_panes(harness)?
        .into_iter()
        .find(|pane| pane.pane_id == pane_id)
        .ok_or_else(|| anyhow!("no pane {pane_id} in the private mux"))
}

/// Waits until `pane_id` reports `workspace`, and answers the observation that did — the same
/// wait-on-state discipline every assertion in this crate follows (never a `sleep`).
fn await_workspace(harness: &Harness, pane_id: u64, workspace: &str) -> Result<WsPane> {
    harness.wait_for(
        &format!("pane {pane_id} to report workspace {workspace:?}"),
        |harness| {
            let found = ws_pane(harness, pane_id)?;
            Ok((found.workspace == workspace).then_some(found))
        },
    )
}

/// Every distinct tab id currently in `window_id`, over every pane the mux reports — the same
/// tab-per-window census `agentlemancer_system::wezterm::ShadowrealmCensus` performs on windows, turned
/// around here onto tabs so this journey can say "no new tab appeared" rather than merely "the
/// pane left".
fn tabs_in_window(harness: &Harness, window_id: u64) -> Result<BTreeSet<u64>> {
    Ok(harness
        .panes()?
        .into_iter()
        .filter(|pane| pane.window_id == window_id)
        .map(|pane| pane.tab_id)
        .collect())
}

/// The sidebar's own pane, and the tab and window it sits in — threaded through every phase
/// below rather than re-read, so every assertion agrees about what "the window the user is
/// looking at" means.
struct Sidebar {
    pane: u64,
    tab: u64,
    window: u64,
}

/// Phase 1: designates the Portal (a plain shell) and starts two tracked Sessions beside it,
/// both settled at `Done` (Arc 14, A1/A2: their turns end after agentlemancer started, in a headless
/// mux, so only a Jump would clear them) — the shared setup every phase after this one builds on.
fn spawn_portal_and_two_sessions(harness: &Harness, sidebar: &Sidebar) -> Result<(u64, u64, u64)> {
    let portal = harness.spawn_pane(
        Placement::SplitOf(sidebar.pane),
        &harness.work_dir(),
        &["/bin/sh"],
    )?;
    harness.run_agentlemancer(&["portal", &portal.to_string()])?;

    // Every pane starts in the default workspace — verified rather than assumed, so a later
    // "reverted to default" assertion is a real change, not a value that was already there.
    let portal_before = ws_pane(harness, portal)?;
    if portal_before.workspace != DEFAULT_WORKSPACE {
        bail!("expected the Portal to start in the default workspace, found {portal_before:?}");
    }

    let first = harness.start_fixture(Placement::NewTab, "ws-first")?;
    harness.send_line(first, "prompt take the Portal")?;
    let second = harness.start_fixture(Placement::NewTab, "ws-second")?;
    harness.send_line(second, "prompt take it back")?;
    // A Done agent has an attention row in the Needs you section, a copy of its agent row under
    // its worktree (`ADR-0037`); the section's rows are the ones read here.
    harness.wait_for_text(sidebar.pane, "both Cards to settle Done", |text| {
        section_row(text, NEEDS_YOU, CardState::Done, "take the Portal").is_some()
            && section_row(text, NEEDS_YOU, CardState::Done, "take it back").is_some()
    })?;
    Ok((portal, first, second))
}

/// Phases 2 and 3: two rotations in a row — the first Session takes the Portal (banishing the
/// plain shell), then the second takes it in turn (banishing the first) — asserting after each
/// one that no tab was added to the window the user is looking at, and that the second Banish
/// joins the same hidden window the first one made rather than making another. Answers the
/// first Session's own badge screen, for the caller to check its title on.
fn two_rotations_banish_the_shell_then_the_first_session(
    harness: &Harness,
    sidebar: &Sidebar,
    portal: u64,
    first: u64,
    second: u64,
) -> Result<String> {
    // --- Arrival 1: the first Session takes the Portal, banishing the plain shell -----------
    // Both Sessions are attention rows in the Needs you section (`ADR-0035`), ordered by oldest
    // change, so each is selected by its title read off the screen.
    let tabs_before_first_call = tabs_in_window(harness, sidebar.window)?;
    harness.select_attention_titled(sidebar.pane, "take the Portal")?;
    harness.send(sidebar.pane, "c")?;
    harness.wait_for_pane("the first Session's pane to take the Portal", |pane| {
        pane.pane_id == first && pane.tab_id == sidebar.tab
    })?;

    // The new fact this wave adds: the displaced pane's own `workspace` reads "shadowrealm" —
    // an observation, nothing remembered — and the window the user is looking at gained no tab
    // doing it. `WezTerm` draws exactly one workspace at a time (ADR-0009's 2026-08-10 addendum,
    // workspace_hiding_mechanics.rs's Q1a): the hidden window that now holds the shell is a *different*
    // window, so it cannot appear as a tab of `sidebar.window` at all.
    let banished_shell = await_workspace(harness, portal, SHADOWREALM_WORKSPACE)?;
    if banished_shell.window_id == sidebar.window {
        bail!(
            "expected the banished shell in a window other than the sidebar's own, found \
             {banished_shell:?}"
        );
    }
    assert_no_new_tab(harness, sidebar.window, &tabs_before_first_call, "a Banish")?;

    // --- Arrival 2: the second Session takes the Portal, banishing the first Session in turn -
    // This is the rotation that puts a *tracked Card's* pane in the Shadowrealm, which is the
    // only way one ever gets there (Banish is implicit, CONTEXT.md).
    let tabs_before_second_call = tabs_in_window(harness, sidebar.window)?;
    harness.select_attention_titled(sidebar.pane, "take it back")?;
    harness.send(sidebar.pane, "c")?;
    harness.wait_for_pane("the second Session's pane to take the Portal", |pane| {
        pane.pane_id == second && pane.tab_id == sidebar.tab
    })?;
    let banished_first = await_workspace(harness, first, SHADOWREALM_WORKSPACE)?;
    assert_no_new_tab(
        harness,
        sidebar.window,
        &tabs_before_second_call,
        "a second Banish",
    )?;
    if banished_first.window_id != banished_shell.window_id {
        bail!(
            "a second Banish joins the same hidden window rather than making another \
             (ADR-0009's \"never a third realm\"): {banished_first:?} vs {banished_shell:?}"
        );
    }

    // The badge: a Card whose pane is in the Shadowrealm workspace wears the `shadowrealm` badge's
    // glyph on its row, beside its own state — still drawn Done in the Needs you section, never
    // replaced by the badge.
    harness.wait_for_text(
        sidebar.pane,
        "the shadowrealm badge on the first Card",
        |text| {
            section_row(text, NEEDS_YOU, CardState::Done, "take the Portal")
                .is_some_and(|row| row.contains(SHADOWREALM_GLYPH))
        },
    )
}

/// Fails unless `window`'s own tabs, read fresh, are exactly `before` — the assertion both
/// rotations in [`two_rotations_banish_the_shell_then_the_first_session`] share, named by
/// `what` for the failure message.
fn assert_no_new_tab(
    harness: &Harness,
    window: u64,
    before: &BTreeSet<u64>,
    what: &str,
) -> Result<()> {
    let after = tabs_in_window(harness, window)?;
    let new_tabs: Vec<&u64> = after.difference(before).collect();
    if !new_tabs.is_empty() {
        bail!(
            "{what} must never add a tab to the window the user is looking at, found new tabs \
             {new_tabs:?} (before: {before:?}, after: {after:?})"
        );
    }
    Ok(())
}

/// Phase 4: Jump refuses the first Session's now-banished Card, naming the come-here remedy;
/// the come-here gesture brings it back, its workspace reverting to `default`, and the second
/// Session is displaced into the Shadowrealm in its place.
fn jump_refuses_then_come_here_brings_it_back(
    harness: &Harness,
    sidebar: &Sidebar,
    first: u64,
    second: u64,
) -> Result<()> {
    harness.select_attention_titled(sidebar.pane, "take the Portal")?;
    // Enter is the byte a terminal actually delivers (`\r`), not the literal word — the same
    // convention `Harness::send_line` already uses.
    harness.send(sidebar.pane, "\r")?;
    harness.wait_for_text(sidebar.pane, "the Jump refusal", |text| {
        // The footer wraps: read the refusal as one line of words.
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        flat.contains(agentlemancer_core::lexicon::Term::ShadowrealmBadge.display(harness.words()))
            && flat.contains("backspace to bring it here")
    })?;

    harness.send(sidebar.pane, "c")?;
    harness.wait_for_pane("the first Session's pane to retake the Portal", |pane| {
        pane.pane_id == first && pane.tab_id == sidebar.tab
    })?;
    let first_back = await_workspace(harness, first, DEFAULT_WORKSPACE)?;
    if first_back.window_id != sidebar.window {
        bail!("expected the come-here pane back in the sidebar's own window, found {first_back:?}");
    }
    // And the second Session, displaced in its place, is what is banished now.
    await_workspace(harness, second, SHADOWREALM_WORKSPACE)?;
    Ok(())
}

/// Phase 5: `gentle shadowrealm release` with something banished reports it and the workspace
/// reverts; run again with nothing left banished, it says so plainly and never names a pane.
fn release_reports_then_says_nothing_left(
    harness: &Harness,
    first: u64,
    second: u64,
) -> Result<()> {
    let released = harness.run_agentlemancer(&["shadowrealm", "release"])?;
    if !released.contains(&format!("pane {second}")) {
        bail!("expected the release report to name pane {second}, said: {released}");
    }
    // `rename-workspace` *merges* every hidden window into the default workspace as its own
    // window (workspace_hiding_mechanics.rs's Q4c) — it does not re-parent the pane into the sidebar's own
    // window, so its window id is deliberately not compared to the sidebar's here. The fact this
    // journey can observe headlessly, and the fact that matters, is exactly what `await_workspace`
    // below already confirms: the workspace reverted to `default`.
    await_workspace(harness, second, DEFAULT_WORKSPACE)?;

    let empty = harness.run_agentlemancer(&["shadowrealm", "release"])?;
    if !empty.contains("nothing was banished") {
        bail!("expected the empty-release report to say so plainly, said: {empty}");
    }
    if empty.contains(&format!("pane {second}")) || empty.contains(&format!("pane {first}")) {
        bail!("an empty release must never name a pane, said: {empty}");
    }
    Ok(())
}

/// **The Shadowrealm workspace journey.**
///
/// Mirrors `journeys.rs`'s J6 shape (a Portal, two Sessions Called through it in turn) because
/// that is the only way a *tracked Card's* pane ever lands in the Shadowrealm — Banish is
/// implicit, only ever the displaced half of a Portal rotation (CONTEXT.md "Banish") — and then
/// asks the new questions ADR-0009's addendum raises, one per phase above.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn the_shadowrealm_is_a_workspace_and_release_is_the_way_back() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;
    harness.track(&["ws-first", "ws-second"])?;

    let sidebar_pane = harness.start_agentlemancer(Placement::NewTab)?;
    let observed = harness.pane(sidebar_pane)?;
    let sidebar = Sidebar {
        pane: sidebar_pane,
        tab: observed.tab_id,
        window: observed.window_id,
    };

    let (portal, first, second) = spawn_portal_and_two_sessions(&harness, &sidebar)?;
    let screen = two_rotations_banish_the_shell_then_the_first_session(
        &harness, &sidebar, portal, first, second,
    )?;
    if !screen.contains("take the Portal") {
        bail!("expected the first Card's own title on screen, found:\n{screen}");
    }
    jump_refuses_then_come_here_brings_it_back(&harness, &sidebar, first, second)?;
    release_reports_then_says_nothing_left(&harness, first, second)?;

    Ok(())
}

/// The byte a terminal delivers for the Backspace key (`DEL`), which `agentlemancer-ui` reads as the
/// come-here gesture's second spelling (`ADR-0005`: "`backspace`/`c` bring a Session here").
///
/// Spelled here because no other journey in this crate has ever sent it — every one of them
/// presses `c` — and the Card this one brings back must be brought back through the key the user
/// actually reached for when the bug below left them stranded.
const BACKSPACE: &str = "\u{7f}";

/// **The banished Card whose only evidence is its own command line.**
///
/// The shape the journey above cannot reach, and the shape the 2026-08-10 incident happened in.
/// Every Card in that journey is a Claude Code stub that *reports* — its hook events carry pane
/// ids, and those survive a Banish untouched, so its badge and its way back were never really at
/// risk. An opencode Session resumed through `--session` reports **nothing at all** (`ADR-0002`'s
/// 2026-08-09 addendum: a resume fires no plugin event, and there is no exit event either), so
/// the only thing that ever places it is `reconcile`'s Rule V C-tty: this tick's process table,
/// this tick's pane list. Live, that Card came back from a Banish with no pane verified at all —
/// no `shadowrealm` badge (Rule W has nothing to badge), and Jump, Call and Slay all refusing a
/// Session the user could see was alive, leaving `gentle shadowrealm release` as the only way back.
///
/// So: banish one, and check the two things a user needs from the Shadowrealm — being *told* the
/// agent is parked, and being able to bring it back with one key.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn an_argv_only_session_is_badged_in_the_shadowrealm_and_backspace_brings_it_back() -> Result<()> {
    let harness = harness!();
    harness.write_config("[arrivals]\nmode = \"portal\"\n")?;
    // Two Dead opencode Cards: one stale `session.created` each, for a folder to group by, and no
    // live evidence of any kind (`opencode_portal.rs`'s own setup). Dead agents are quiet rows
    // under their worktree; their titles tie (the folder), so they are ordered by `CardId`
    // (`ADR-0031`, R6): `oc-banished`, then `oc-usurper`.
    harness.track_opencode(&["oc-banished", "oc-usurper"])?;
    harness.hook_opencode("oc-banished", "session.created")?;
    harness.hook_opencode("oc-usurper", "session.created")?;

    let sidebar_pane = harness.start_agentlemancer(Placement::NewTab)?;
    let observed = harness.pane(sidebar_pane)?;
    let sidebar = Sidebar {
        pane: sidebar_pane,
        tab: observed.tab_id,
        window: observed.window_id,
    };
    harness.wait_for_text(sidebar.pane, "both opencode Cards to read Dead", |text| {
        quiet_count(text, CardState::Dead) >= 2
    })?;

    let portal = harness.spawn_pane(
        Placement::SplitOf(sidebar.pane),
        &harness.work_dir(),
        &["/bin/sh"],
    )?;
    harness.run_agentlemancer(&["portal", &portal.to_string()])?;

    // Resurrect the first Card through the Portal. From here on, the only evidence this Session
    // exists is `opencode --session oc-banished` in the process table — which is exactly what
    // must survive the Banish.
    harness.select_tree_card(sidebar.pane, 0)?;
    harness.send(sidebar.pane, "c")?;
    let resumed = harness.wait_for_pane("the resumed pane to take the Portal", |pane| {
        pane.pane_id != sidebar.pane && pane.pane_id != portal && pane.tab_id == sidebar.tab
    })?;
    harness.wait_for_text(
        sidebar.pane,
        "the argv-only Card to leave Dead once its process is observed",
        |text| quiet_count(text, CardState::Dead) <= 1,
    )?;

    // The Banish: the second Card takes the Portal in its turn, displacing the first into the
    // Shadowrealm — the only way a tracked Card's pane ever gets there (CONTEXT.md "Banish").
    harness.select_tree_card(sidebar.pane, 1)?;
    harness.send(sidebar.pane, "c")?;
    harness.wait_for_pane("the second Session's pane to take the Portal", |pane| {
        pane.pane_id != sidebar.pane
            && pane.pane_id != portal
            && pane.pane_id != resumed.pane_id
            && pane.tab_id == sidebar.tab
    })?;
    await_workspace(&harness, resumed.pane_id, SHADOWREALM_WORKSPACE)?;

    // The first thing the incident cost: the badge. A Card with no pane verified has nothing to
    // badge, so this line failing is the user's "where did it go?" reproduced. The badge is a
    // glyph on the agent's own row, wherever its state lists it (`ADR-0035`); every agent here is
    // an opencode one, and the sidebar shares its tab with the Portal, so it draws S — no harness
    // column to read.
    harness.wait_for_text(
        sidebar.pane,
        "the shadowrealm badge on the argv-only Card",
        |text| {
            agent_rows(text)
                .into_iter()
                .any(|row| row.contains(SHADOWREALM_GLYPH))
        },
    )?;

    // The second thing it cost: the way back. One key, and the agent is here again.
    harness.select_tree_card(sidebar.pane, 0)?;
    harness.send(sidebar.pane, BACKSPACE)?;
    harness.wait_for_pane(
        "the banished pane to come back to the sidebar's tab",
        |pane| pane.pane_id == resumed.pane_id && pane.tab_id == sidebar.tab,
    )?;
    let back = await_workspace(&harness, resumed.pane_id, DEFAULT_WORKSPACE)?;
    if back.window_id != sidebar.window {
        bail!("expected the returned pane in the sidebar's own window, found {back:?}");
    }
    Ok(())
}
