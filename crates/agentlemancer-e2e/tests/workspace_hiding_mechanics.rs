//! **Mechanics spike: can a `WezTerm` *workspace* hide the Shadowrealm?**
//!
//! Not a feature and not a journey. Today the Shadowrealm is a **tab**
//! (`agentlemancer_system::wezterm::SHADOWREALM_TAB_TITLE`, `ADR-0005`), which means every parked pane
//! leaves a visible entry at the end of the user's tab bar — "alive, still working, out of sight"
//! is true of the pane and false of its tab. `WezTerm` has a second grouping above the window: a
//! **workspace**, of which the GUI draws exactly one at a time. A window in another workspace is
//! not merely a tab the user must ignore; it is not drawn at all.
//!
//! This file drives a real private headless `WezTerm` through five questions about that idea, in
//! the style of `tests/portal_pane_mechanics.rs`: plain `/bin/sh` panes, no agentlemancer, no
//! transcripts — only `wezterm cli` and what it reports. Each test's doc comment states its
//! question and its **verified** answer; where `WezTerm` did not do what the question assumed, the
//! comment says what it does instead rather than the test being bent into a pass.
//!
//! Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored spike_ws_ --test-threads=1
//! ```
//!
//! # The standing limitation, stated once
//!
//! A workspace is a **GUI** concept in the half that matters most to the user: which workspace is
//! *drawn* is a property of a connected GUI client, and this harness deliberately has none (see
//! `agentlemancer_e2e`'s own module doc, and `portal_pane_mechanics.rs`'s `Q3c`, which found the same
//! wall for "which tab is in front"). Everything below establishes what the **mux** does — window
//! membership, the `workspace` field, moves in and out, what survives an emptied workspace. What a
//! *person looking at `WezTerm`* sees is marked, per test, as a **GUI-VERIFICATION ITEM** and is
//! never asserted here. `spike_ws_q3b` pins that gap with an executable proof rather than a
//! promise.

use std::collections::BTreeSet;

use agentlemancer_e2e::{Harness, Placement};
use agentlemancer_system::wezterm::SHADOWREALM_TAB_TITLE;
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

/// The skip guard every spike opens with — identical to `journeys.rs`'s own.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The workspace name every test here parks into.
///
/// Deliberately the same word as [`SHADOWREALM_TAB_TITLE`], and deliberately *not* that constant:
/// a workspace name is a different one-way door from a tab title (it is what a `SwitchToWorkspace`
/// keybinding in the user's own `wezterm.lua` would have to spell), and this file must be able to
/// exercise the two identities against each other in `spike_ws_q5`.
const SHADOWREALM_WORKSPACE: &str = "shadowrealm";

/// The name `WezTerm` gives the workspace every window starts in — `wezterm cli spawn --help`
/// states it outright ("The default name is \"default\"") and `spike_ws_q1b` verifies it.
const DEFAULT_WORKSPACE: &str = "default";

/// A plain, long-lived pane: `/bin/sh` sitting at its prompt, never asked to do anything — the
/// same stand-in `portal_pane_mechanics.rs` uses, and for the same reason: every question here is
/// about `WezTerm` itself, not about agentlemancer.
fn shell_pane(harness: &Harness, placement: Placement) -> Result<u64> {
    harness.spawn_pane(placement, &harness.work_dir(), &["/bin/sh"])
}

/// A pane id parsed off one line of `wezterm cli` stdout.
fn parse_pane_id(output: &str) -> Result<u64> {
    output
        .trim()
        .parse()
        .with_context(|| format!("expected a pane id on stdout, found {output:?}"))
}

/// One pane's window, tab, workspace, tab title, and activity, read straight from
/// `wezterm cli list --format json`.
///
/// `workspace` is the field this whole spike is about, and it is why neither `agentlemancer_e2e::Pane`
/// nor `portal_pane_mechanics.rs`'s `RawPane` can be reused: neither reads it, because until this
/// question was asked nothing in agentlemancer had a use for it.
#[derive(Debug, Clone)]
struct WsPane {
    /// The pane's own id.
    pane_id: u64,
    /// The window it belongs to — what a park into another workspace changes.
    window_id: u64,
    /// The tab it belongs to.
    tab_id: u64,
    /// The workspace of the *window* it belongs to.
    workspace: String,
    /// Its tab's title — today's Shadowrealm identity, kept here to test the two side by side.
    tab_title: String,
    /// Whether it is the active pane **of its own tab** (`portal_pane_mechanics.rs` `Q3c`: this
    /// is per-tab, never a window-wide or mux-wide idea of focus).
    is_active: bool,
}

/// Every pane the private mux currently holds, with the fields [`WsPane`] names.
///
/// Strict about `workspace` on purpose: a missing field would be the interesting answer to
/// `spike_ws_q1b`, so it is an error here rather than a silent default that could make a later
/// assertion pass for the wrong reason.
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
                tab_id: number("tab_id")?,
                workspace,
                tab_title: object
                    .get("tab_title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                is_active: object
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or_default(),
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

/// Waits until `pane_id` reports `workspace`, and answers the observation that did.
///
/// Waiting rather than reading once, even though every `wezterm cli` mutation here returns only
/// after the mux has applied it: this crate's rule is that a state assertion waits on the state
/// (`Harness::wait_for`), never on a sleep, and a spike that established its findings through a
/// race would be worse than no spike.
fn await_workspace(harness: &Harness, pane_id: u64, workspace: &str) -> Result<WsPane> {
    harness.wait_for(
        &format!("pane {pane_id} to report workspace {workspace:?}"),
        |harness| {
            let found = ws_pane(harness, pane_id)?;
            Ok((found.workspace == workspace).then_some(found))
        },
    )
}

/// Parks `pane` into a brand-new window of [`SHADOWREALM_WORKSPACE`], and answers that window's
/// id — the "first park" half of what a workspace-based Shadowrealm would do.
fn park_into_new_shadowrealm_window(harness: &Harness, pane: u64) -> Result<u64> {
    harness.cli(&[
        "move-pane-to-new-tab",
        "--pane-id",
        &pane.to_string(),
        "--new-window",
        "--workspace",
        SHADOWREALM_WORKSPACE,
    ])?;
    Ok(await_workspace(harness, pane, SHADOWREALM_WORKSPACE)?.window_id)
}

// ============================================================================================
// Q1 — does a named workspace exist headlessly, and is it observable?
// ============================================================================================

/// **Q1a — `wezterm cli spawn --new-window --workspace shadowrealm` in a headless mux.**
///
/// VERIFIED: it succeeds, prints a pane id like any other spawn, and the new pane's window carries
/// the workspace name. `--workspace` **requires `--new-window`** (`wezterm cli spawn --help`:
/// "Requires `--new-window`", and it "Cannot be used with `--window-id`"), so a workspace is only
/// ever entered by *creating a window* — there is no "put this existing window into that
/// workspace" CLI verb. The panes that were already there stay in [`DEFAULT_WORKSPACE`], and —
/// this is the load-bearing half — the parked pane **is still listed**: `wezterm cli list` is
/// mux-wide, so a workspace hides a window from the GUI without hiding it from agentlemancer's
/// observation.
///
/// GUI-VERIFICATION ITEM: that the new window is not *drawn* (no tab bar entry, no raised window,
/// no focus stolen) is exactly the property the design wants and the one this harness cannot see.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q1a_spawn_creates_a_window_in_a_named_workspace_headlessly() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let cwd = harness.work_dir().to_string_lossy().into_owned();
    let parked = parse_pane_id(&harness.cli(&[
        "spawn",
        "--pane-id",
        "0",
        "--new-window",
        "--workspace",
        SHADOWREALM_WORKSPACE,
        "--cwd",
        &cwd,
        "--",
        "/bin/sh",
    ])?)?;

    let parked = await_workspace(&harness, parked, SHADOWREALM_WORKSPACE)?;
    let sidebar = ws_pane(&harness, sidebar)?;
    if sidebar.workspace != DEFAULT_WORKSPACE {
        bail!("expected the pre-existing pane to stay in the default workspace, found {sidebar:?}");
    }
    if parked.window_id == sidebar.window_id {
        bail!(
            "expected the parked pane in its own window, found it sharing {} with the sidebar: \
             {parked:?}",
            sidebar.window_id
        );
    }
    Ok(())
}

/// **Q1b — is `workspace` reported per pane, so parked-ness is *structural* rather than a title?**
///
/// VERIFIED: every entry of `wezterm cli list --format json` carries a `workspace` string —
/// `ws_panes` requires it, so this test failing to parse *is* the negative answer — and it is
/// literally `"default"` for a window nobody placed anywhere. So a `reconcile` rule could read
/// parked-ness the way it reads a pane's tab: from an observation, with no remembered id and no
/// title to match on. It was already visible: `portal_pane_mechanics.rs`'s `Q3c` lists
/// `workspace` among the fields this `wezterm` reports, and nothing in agentlemancer has ever read it.
///
/// Also verified here: the field is a property of the **window**, not the pane — two panes in one
/// window always agree, whichever tab they sit in (`spike_ws_q5` pushes on that with a second tab).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q1b_every_pane_reports_a_workspace_and_the_default_is_named_default() -> Result<()> {
    let harness = harness!();

    let first = shell_pane(&harness, Placement::NewTab)?;
    let second = shell_pane(&harness, Placement::SplitOf(first))?;
    let elsewhere = shell_pane(&harness, Placement::NewTab)?;

    let panes = ws_panes(&harness)?;
    let stray: Vec<&WsPane> = panes
        .iter()
        .filter(|pane| pane.workspace != DEFAULT_WORKSPACE)
        .collect();
    if !stray.is_empty() {
        bail!("expected every untouched pane in {DEFAULT_WORKSPACE:?}, found {stray:?}");
    }

    let windows: BTreeSet<u64> = [first, second, elsewhere]
        .into_iter()
        .map(|pane| ws_pane(&harness, pane).map(|found| found.window_id))
        .collect::<Result<_>>()?;
    if windows.len() != 1 {
        bail!(
            "this harness's panes are expected to share the mux's single window, so \
             `workspace` being a window property is what makes them agree; found {windows:?}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q2 — can an EXISTING pane be moved in, and back out again?
// ============================================================================================

/// **Q2a — parking a living pane: `move-pane-to-new-tab --new-window --workspace shadowrealm`.**
///
/// VERIFIED: an already-running pane moves into a new window of the named workspace in one call,
/// keeping its pty, its process, and its scrollback exactly as every other `move-pane-*` in this
/// workspace does (`ADR-0004`: a move, never a restart). Its `window_id` changes and its
/// `workspace` becomes `shadowrealm`. This is the direct replacement for today's
/// `move-pane-to-new-tab` + `set-tab-title shadowrealm` pair — one call instead of two, and the
/// label lands on the *window* rather than on a tab.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q2a_an_existing_pane_moves_into_the_shadowrealm_workspace() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let occupant = shell_pane(&harness, Placement::SplitOf(portal))?;
    let before = ws_pane(&harness, occupant)?;

    let shadowrealm = park_into_new_shadowrealm_window(&harness, occupant)?;

    let after = ws_pane(&harness, occupant)?;
    if after.window_id == before.window_id {
        bail!(
            "expected the parked pane to leave window {}, found {after:?}",
            before.window_id
        );
    }
    if after.window_id != shadowrealm {
        bail!("expected the parked pane in the shadowrealm window {shadowrealm}, found {after:?}");
    }
    if ws_pane(&harness, portal)?.workspace != DEFAULT_WORKSPACE {
        bail!("expected the pane left behind to stay in the default workspace");
    }
    Ok(())
}

/// **Q2b — a second pane joins the SAME shadowrealm window, two ways.**
///
/// VERIFIED, and the second way is the more interesting one:
///
/// - `split-pane --move-pane-id <p> --pane-id <a resident>` moves the pane across a *window* and a
///   *workspace* boundary in one call, exactly as it moves one across a tab boundary today. The
///   arrival inherits the window's workspace.
/// - `move-pane-to-new-tab --pane-id <p> --window-id <the shadowrealm window>` also works, and
///   gives the parked pane a **tab of its own** inside the hidden window — full size, no split
///   geometry to reason about, and (see `spike_ws_q5`) no tab title to maintain, because the
///   workspace label belongs to the window and every tab in it inherits it.
///
/// The second shape is not available to today's tab-based Shadowrealm at all: a tab cannot contain
/// a tab, so parking there *must* split, which is why `banish_to_shadowrealm` carries a
/// [`GuardedMove`](agentlemancer_system::wezterm) and its orphan hazard
/// (`portal_pane_mechanics.rs` `Q5b`). A hidden **window** can hold tabs, so that whole hazard is
/// avoidable rather than merely guarded.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q2b_more_panes_join_the_same_shadowrealm_window() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let first = shell_pane(&harness, Placement::SplitOf(portal))?;
    let second = shell_pane(&harness, Placement::NewTab)?;
    let third = shell_pane(&harness, Placement::NewTab)?;

    let shadowrealm = park_into_new_shadowrealm_window(&harness, first)?;

    // Way one: split beside a resident, the shape `banish_to_shadowrealm` uses today.
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &second.to_string(),
        "--pane-id",
        &first.to_string(),
        "--right",
    ])?;
    let second_after = await_workspace(&harness, second, SHADOWREALM_WORKSPACE)?;
    if second_after.window_id != shadowrealm {
        bail!("expected the split arrival in window {shadowrealm}, found {second_after:?}");
    }

    // Way two: a tab of its own inside the hidden window.
    harness.cli(&[
        "move-pane-to-new-tab",
        "--pane-id",
        &third.to_string(),
        "--window-id",
        &shadowrealm.to_string(),
    ])?;
    let third_after = await_workspace(&harness, third, SHADOWREALM_WORKSPACE)?;
    if third_after.window_id != shadowrealm {
        bail!("expected the new-tab arrival in window {shadowrealm}, found {third_after:?}");
    }
    if third_after.tab_id == second_after.tab_id {
        bail!("expected `--window-id` to give the arrival its own tab, found {third_after:?}");
    }
    if ws_pane(&harness, portal)?.workspace != DEFAULT_WORKSPACE {
        bail!("expected the portal pane to be untouched by either park");
    }
    Ok(())
}

/// **Q2c — the round trip: back out of the workspace, into the Portal (the Call/unbanish path).**
///
/// VERIFIED: `split-pane --move-pane-id <parked> --pane-id <a pane in the default workspace>
/// --right` brings the pane back, and its `workspace` reverts to `default` because it is now in a
/// window that is. Nothing special-cases the direction — precisely the symmetry
/// `portal_pane_mechanics.rs`'s `Q5c` found for the tab-based Shadowrealm, still holding when the
/// boundary crossed is a workspace rather than a tab. So `rotate_portal`'s existing choreography
/// works unchanged: agentlemancer would change *where a park lands*, not how a pane comes back.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q2c_a_parked_pane_comes_back_into_the_default_workspace() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let occupant = shell_pane(&harness, Placement::SplitOf(portal))?;
    let portal_window = ws_pane(&harness, portal)?.window_id;

    park_into_new_shadowrealm_window(&harness, occupant)?;

    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &occupant.to_string(),
        "--pane-id",
        &portal.to_string(),
        "--right",
    ])?;

    let back = await_workspace(&harness, occupant, DEFAULT_WORKSPACE)?;
    if back.window_id != portal_window {
        bail!("expected the un-parked pane back in window {portal_window}, found {back:?}");
    }
    if !back.is_active {
        bail!("expected the un-parked pane to land active in its tab, found {back:?}");
    }
    if ws_panes(&harness)?
        .iter()
        .any(|pane| pane.workspace == SHADOWREALM_WORKSPACE)
    {
        bail!("expected the emptied shadowrealm workspace to be gone from the listing");
    }
    Ok(())
}

// ============================================================================================
// Q3 — what the user sees, and what this harness may honestly say about it
// ============================================================================================

/// **Q3a — `activate-pane` on a pane that lives in another workspace.**
///
/// VERIFIED, at the mux: it succeeds and flips `is_active` for that pane **within its own tab**,
/// and it changes no pane's `workspace` — nothing is pulled out of the shadowrealm and nothing is
/// re-labelled. The default workspace's own active pane is untouched, exactly as
/// `portal_pane_mechanics.rs`'s `Q3b` found across tabs.
///
/// ALSO VERIFIED, as a negative: `wezterm cli` in this version (20240203-110809-5046fc22) has **no
/// verb that changes which workspace is active**. `spawn` and `move-pane-to-new-tab` take
/// `--workspace` only while *creating a window*; `rename-workspace` renames one (see
/// `spike_ws_q4c`); there is no `activate-workspace`, which this test pins by invoking it and
/// requiring the refusal. Switching workspaces is a GUI action
/// (`SwitchToWorkspace`/`SwitchWorkspaceRelative`, or the launcher overlay's "Switch to
/// workspace:" list), reachable only from the user's own `wezterm.lua` or the launcher.
///
/// GUI-VERIFICATION ITEM, and the sharpest risk in the whole idea: **does `activate-pane` on a
/// parked pane switch the GUI's workspace, or silently do nothing visible?** If it does nothing,
/// Jump-into-the-Shadowrealm would be a keystroke that changes the mux and not the screen — which
/// is the shape of lie the prime directive forbids. `ADR-0005` already refuses that gesture
/// (`RefusalReason::JumpIntoShadowrealm`, whose remedy names the come-here key), so the design is
/// *already* safe under either answer; but the answer must be known before any future wave
/// considers relaxing that refusal.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q3a_activate_pane_across_workspaces_moves_nothing_between_them() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let occupant = shell_pane(&harness, Placement::SplitOf(portal))?;
    park_into_new_shadowrealm_window(&harness, occupant)?;
    harness.cli(&["activate-pane", "--pane-id", &portal.to_string()])?;

    harness.cli(&["activate-pane", "--pane-id", &occupant.to_string()])?;
    let parked = ws_pane(&harness, occupant)?;
    if !parked.is_active || parked.workspace != SHADOWREALM_WORKSPACE {
        bail!("expected the parked pane active *and* still parked, found {parked:?}");
    }
    let home = ws_pane(&harness, portal)?;
    if !home.is_active || home.workspace != DEFAULT_WORKSPACE {
        bail!("expected the default workspace's own active pane untouched, found {home:?}");
    }

    // The negative: no CLI verb switches workspaces. A future `wezterm` that grows one would make
    // this test fail loudly, which is the point of pinning it.
    if harness
        .cli(&["activate-workspace", "--workspace", SHADOWREALM_WORKSPACE])
        .is_ok()
    {
        bail!(
            "`wezterm cli activate-workspace` succeeded: this wezterm CAN switch workspaces from \
             the CLI, which reopens Jump-into-the-Shadowrealm as a design option"
        );
    }
    Ok(())
}

/// **Q3b — the standing gap, made executable: no GUI client, so no active workspace to observe.**
///
/// VERIFIED (a negative result, and a permanent one for this harness): `wezterm cli list-clients
/// --format json` answers with an empty array against a private headless mux — the same wall
/// `portal_pane_mechanics.rs`'s `Q3c` hit for "which tab is drawn". "Which workspace is active"
/// is a property of a *connected client*, so with no client there is no honest answer, and none is
/// invented here.
///
/// CONSEQUENCE: every claim about what the user *sees* — the tab bar losing its shadowrealm entry,
/// a hidden window not stealing focus, whether `activate-pane` switches the drawn workspace — is a
/// GUI-VERIFICATION ITEM for the user, not something any test in this crate can promise. That is
/// not a reason to reject the idea; it is a reason for the recommendation to be
/// *adopt-with-GUI-verification* rather than *adopt*.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q3b_no_gui_client_means_the_active_workspace_is_unobservable() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let occupant = shell_pane(&harness, Placement::SplitOf(portal))?;
    park_into_new_shadowrealm_window(&harness, occupant)?;

    let stdout = harness.cli(&["list-clients", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list-clients --format json`: {stdout}"))?;
    let clients = value
        .as_array()
        .ok_or_else(|| anyhow!("expected a JSON array of clients, found {stdout}"))?;
    if !clients.is_empty() {
        bail!(
            "a client is attached to this private mux, so the GUI gap this test pins may have \
             closed — re-check whether the active workspace is now observable: {stdout}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q4 — failure modes and lifetime
// ============================================================================================

/// **Q4a — what happens to the workspace when its last pane goes.**
///
/// VERIFIED: killing the last pane of the only window in `shadowrealm` closes that window, and the
/// workspace **stops existing** as far as `wezterm cli list` is concerned — no pane reports it, no
/// empty window lingers. This is the same clean disappearance `portal_pane_mechanics.rs`'s `Q5a`
/// found for an emptied tab.
///
/// And the finding that matters for identity: creating it again under the same name simply works,
/// and the *name* means the same thing it meant before. That is a strictly better identity than
/// today's remembered `TabId`, which after a `WezTerm` restart can name a tab the user is using for
/// something else entirely — the hazard `banish_to_shadowrealm`'s title-confirmation (FIX 4) exists
/// to catch. A name cannot be silently re-issued to someone else's window by the mux.
///
/// GUI-VERIFICATION ITEM, the mirror image of this test and the one worth checking first: what the
/// GUI does when the **active** workspace becomes empty. `wezterm-gui`'s binary carries the message
/// fragments "workspace … is …", "using … instead, as it is not empty", and "reconcile: windows →",
/// which read as a front end that refuses to sit on an empty workspace and switches to a non-empty
/// one — i.e. parking the *last* visible pane could drag the user into the Shadowrealm, the exact
/// opposite of what parking means. One structural fact makes that unreachable in practice, and it
/// belongs in whatever ADR adopts this: agentlemancer's own sidebar pane lives in the default workspace
/// and is never parked, so the default workspace holds at least that one pane for as long as
/// agentlemancer is running to park anything at all.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q4a_the_workspace_ends_with_its_last_pane_and_the_name_is_reusable() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let occupant = shell_pane(&harness, Placement::SplitOf(portal))?;
    let shadowrealm = park_into_new_shadowrealm_window(&harness, occupant)?;

    harness.cli(&["kill-pane", "--pane-id", &occupant.to_string()])?;
    harness.wait_for("the emptied shadowrealm window to disappear", |harness| {
        let panes = ws_panes(harness)?;
        Ok((!panes
            .iter()
            .any(|pane| pane.window_id == shadowrealm || pane.workspace == SHADOWREALM_WORKSPACE))
        .then_some(()))
    })?;

    // The name is reusable, and means the same thing again.
    let again = shell_pane(&harness, Placement::NewTab)?;
    let recreated = park_into_new_shadowrealm_window(&harness, again)?;
    if recreated == shadowrealm {
        // Not a failure — window ids may or may not be recycled — but worth recording either way.
        eprintln!("note: wezterm reused window id {shadowrealm} for the recreated shadowrealm");
    }
    Ok(())
}

/// **Q4b — two parks must not make two shadowrealms.**
///
/// VERIFIED (a hazard, not a hypothesis that panned out): `spawn --new-window --workspace
/// shadowrealm` called twice creates **two distinct windows both labelled `shadowrealm`**. A
/// workspace is a many-window label, not a singleton, so "park by creating a window in the
/// shadowrealm workspace" every time would scatter parked agents across a growing pile of hidden
/// windows.
///
/// CONSEQUENCE FOR THE DESIGN: the join-or-create discipline `banish_to_shadowrealm` already has
/// stays exactly as it is; only the *lookup* changes — instead of a remembered `TabId` confirmed by
/// tab title, the resident window is found by filtering this tick's listing for
/// `workspace == "shadowrealm"`, which needs nothing remembered at all.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q4b_a_workspace_holds_many_windows_so_parks_must_join() -> Result<()> {
    let harness = harness!();

    let first = shell_pane(&harness, Placement::NewTab)?;
    let second = shell_pane(&harness, Placement::NewTab)?;
    let one = park_into_new_shadowrealm_window(&harness, first)?;
    let two = park_into_new_shadowrealm_window(&harness, second)?;

    if one == two {
        bail!(
            "expected two `--new-window --workspace` parks to land in two windows (the hazard \
             this test pins); found both in window {one}"
        );
    }
    let labelled: BTreeSet<u64> = ws_panes(&harness)?
        .iter()
        .filter(|pane| pane.workspace == SHADOWREALM_WORKSPACE)
        .map(|pane| pane.window_id)
        .collect();
    if labelled != BTreeSet::from([one, two]) {
        bail!("expected both windows to carry the workspace name, found {labelled:?}");
    }
    Ok(())
}

/// **Q4c — the escape hatch: can the user reach parked panes without a keybinding?**
///
/// The question this answers is the prime directive's: a pane the user cannot reach is a pane
/// agentlemancer took away from them. With today's tab-based Shadowrealm the answer is trivial — the tab
/// is right there, which is exactly the thing the user dislikes. With a workspace, reaching it
/// needs either a `SwitchToWorkspace` binding in the user's own `wezterm.lua`, the launcher
/// overlay (which has **no default keybinding** in this `wezterm` — verified by reading
/// `wezterm --config-file /dev/null show-keys`, whose default table contains no launcher, no
/// `SwitchToWorkspace`, and no workspace entry of any kind), or the CLI path this test measures.
///
/// VERIFIED: `wezterm cli rename-workspace --workspace shadowrealm default` succeeds and **merges**
/// — every parked window is relabelled into the default workspace, becoming ordinary visible
/// windows again, with their panes untouched. That is a complete, CLI-only "release the
/// shadowrealm" recovery: no Lua, no keybinding, no GUI. It is the mechanism a future `gentle
/// shadowrealm release` would be built on, and it is what makes "the panes are never unreachable"
/// something agentlemancer can *guarantee* rather than document.
///
/// ALSO VERIFIED, and this one is a hazard rather than a convenience: renaming a workspace that
/// **does not exist** is not refused. `wezterm cli rename-workspace --workspace <nothing here>
/// default` exits zero and changes nothing at all. So a release command built on it cannot learn
/// from `wezterm` whether anything was parked — it must decide that from its own fresh listing
/// (`workspace == "shadowrealm"` present or not) before reporting to the user, or it will announce
/// a release that never happened (No Silent Failures, applied to somebody else's silence).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q4c_rename_workspace_releases_every_parked_window() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let first = shell_pane(&harness, Placement::SplitOf(portal))?;
    let second = shell_pane(&harness, Placement::NewTab)?;
    park_into_new_shadowrealm_window(&harness, first)?;
    park_into_new_shadowrealm_window(&harness, second)?;

    harness.cli(&[
        "rename-workspace",
        "--workspace",
        SHADOWREALM_WORKSPACE,
        DEFAULT_WORKSPACE,
    ])?;

    for pane in [first, second] {
        await_workspace(&harness, pane, DEFAULT_WORKSPACE)?;
    }
    if ws_panes(&harness)?
        .iter()
        .any(|pane| pane.workspace == SHADOWREALM_WORKSPACE)
    {
        bail!("expected no pane left in the shadowrealm workspace after the rename");
    }

    // The hypothesis that did NOT pan out, recorded rather than dropped: renaming a workspace that
    // does not exist is **not** refused. It exits zero and changes nothing.
    let before = ws_panes(&harness)?.len();
    harness.cli(&[
        "rename-workspace",
        "--workspace",
        SHADOWREALM_WORKSPACE,
        DEFAULT_WORKSPACE,
    ])?;
    if ws_panes(&harness)?.len() != before {
        bail!("expected the no-op rename to change nothing at all, but the pane count moved");
    }
    Ok(())
}

// ============================================================================================
// Q5 — how workspace identity interacts with the tab title identity in use today
// ============================================================================================

/// **Q5 — do the two identities coexist, and which one survives more?**
///
/// VERIFIED, three facts that together decide the migration shape:
///
/// 1. They are **independent and simultaneously observable**: a parked pane can report
///    `workspace == "shadowrealm"` and `tab_title == SHADOWREALM_TAB_TITLE` at once, so an
///    add-only migration can set both and read either.
/// 2. The workspace label is **inherited by construction**: a pane moved into a *new tab* of the
///    shadowrealm window reports the workspace immediately, while that new tab's title is empty
///    until somebody sets it. Window-scoped identity needs no maintenance per tab; title-scoped
///    identity needs a `set-tab-title` on every tab that is ever created.
/// 3. A title is **someone else's to write**: nothing stops a user (or another tool) from titling a
///    tab `shadowrealm`, which is why `banish_to_shadowrealm` only ever uses the title to *confirm*
///    an id it already remembered, never to find the tab. A workspace name has the same
///    theoretical collision and a much narrower practical one — a user has to have created a
///    workspace by that name — but the same rule should hold: prefer observing, and never adopt a
///    window agentlemancer did not park into without the user saying so.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_ws_q5_workspace_and_tab_title_identities_are_independent() -> Result<()> {
    let harness = harness!();

    let portal = shell_pane(&harness, Placement::NewTab)?;
    let first = shell_pane(&harness, Placement::SplitOf(portal))?;
    let second = shell_pane(&harness, Placement::NewTab)?;
    let shadowrealm = park_into_new_shadowrealm_window(&harness, first)?;

    // Today's identity, set on top of tomorrow's.
    harness.cli(&[
        "set-tab-title",
        "--pane-id",
        &first.to_string(),
        SHADOWREALM_TAB_TITLE,
    ])?;
    let parked = ws_pane(&harness, first)?;
    if parked.workspace != SHADOWREALM_WORKSPACE || parked.tab_title != SHADOWREALM_TAB_TITLE {
        bail!("expected both identities on the parked pane at once, found {parked:?}");
    }

    // A second parked pane in a tab of its own: the workspace comes free, the title does not.
    harness.cli(&[
        "move-pane-to-new-tab",
        "--pane-id",
        &second.to_string(),
        "--window-id",
        &shadowrealm.to_string(),
    ])?;
    let sibling = await_workspace(&harness, second, SHADOWREALM_WORKSPACE)?;
    if sibling.tab_id == parked.tab_id {
        bail!("expected the second park in its own tab, found {sibling:?}");
    }
    if sibling.tab_title == SHADOWREALM_TAB_TITLE {
        bail!(
            "expected the new tab to start untitled — a title that came free would make the two \
             identities equivalent, which this test exists to check; found {sibling:?}"
        );
    }
    Ok(())
}
