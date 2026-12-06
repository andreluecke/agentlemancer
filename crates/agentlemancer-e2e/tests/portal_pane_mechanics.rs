//! **Mechanics spike for the "Portal" design.**
//!
//! Not a feature and not a journey: this file exists to answer five questions about raw
//! `wezterm cli` pane/tab mechanics, gathered by driving a real private headless `WezTerm`
//! through [`agentlemancer_e2e::Harness`] exactly as `tests/journeys.rs` does. The design in question
//! — not yet built — is a mode where Call/Resurrect replace the agent shown in one designated
//! pane ("the Portal"), displacing whatever was there into a dedicated parking tab ("Limbo")
//! where it keeps running rather than being disturbed.
//!
//! Every question here is about `WezTerm` itself, not about agentlemancer, so the panes in these tests
//! are plain long-lived `/bin/sh` processes rather than the stub Harness — nothing here
//! needs a transcript, a hook event, or `state.json`, only pane and tab geometry.
//!
//! Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored spike_ --test-threads=1
//! ```
//!
//! Each test's doc comment states its question and its **verified** answer — that is the point
//! of a spike: the test is the executable proof, the comment is the readable one. Where
//! `WezTerm` did not behave the way the question's hypothesis assumed, the test documents what
//! it actually does instead of forcing a pass.

use std::collections::BTreeSet;

use agentlemancer_e2e::{Harness, Placement, SameTabMove};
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

/// A plain, long-lived pane: `/bin/sh` sitting at its prompt, never asked to do anything.
///
/// The journeys spawn the stub Harness because they are testing agentlemancer's observation of
/// it; this file is testing `WezTerm`'s own pane/tab mechanics, so any process that keeps a pane
/// alive without agentlemancer's involvement will do, and a shell is the simplest one already on every
/// machine this harness requires.
fn shell_pane(harness: &Harness, placement: Placement) -> Result<u64> {
    harness.spawn_pane(placement, &harness.work_dir(), &["/bin/sh"])
}

/// A pane id parsed off one line of `wezterm cli` stdout — what `split-pane`, `spawn`, and
/// `move-pane-to-new-tab`'s partner commands all answer with on success.
fn parse_pane_id(output: &str) -> Result<u64> {
    output
        .trim()
        .parse()
        .with_context(|| format!("expected a pane id on stdout, found {output:?}"))
}

/// One pane's geometry, activity, and tab title, read straight from
/// `wezterm cli list --format json`.
///
/// A superset of `agentlemancer_e2e::Pane`, kept local to this file: the questions here need
/// `size.cols` (to check whether a region's *width* was inherited, not just its left edge) and
/// `tab_title` (Q2's "how do we re-find limbo"), neither of which any journey asserts on, so the
/// shared `Pane` type deliberately omits them.
#[derive(Debug, Clone)]
struct RawPane {
    pane_id: u64,
    tab_id: u64,
    left_col: u64,
    cols: u64,
    is_active: bool,
    tab_title: String,
}

/// Every pane the private mux currently holds, with the fuller geometry [`RawPane`] needs.
fn raw_panes(harness: &Harness) -> Result<Vec<RawPane>> {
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
            let cols = object
                .get("size")
                .and_then(|size| size.get("cols"))
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow!("expected `size.cols` in {entry}"))?;
            Ok(RawPane {
                pane_id: number("pane_id")?,
                tab_id: number("tab_id")?,
                left_col: number("left_col")?,
                cols,
                is_active: object
                    .get("is_active")
                    .and_then(Value::as_bool)
                    .unwrap_or_default(),
                tab_title: object
                    .get("tab_title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            })
        })
        .collect()
}

/// One pane by id, with the fuller geometry [`RawPane`] needs.
fn raw_pane(harness: &Harness, pane_id: u64) -> Result<RawPane> {
    raw_panes(harness)?
        .into_iter()
        .find(|pane| pane.pane_id == pane_id)
        .ok_or_else(|| anyhow!("no pane {pane_id} in the private mux"))
}

// ============================================================================================
// Q1 — region inheritance
// ============================================================================================

/// **Q1a — split the Portal pane first, then move the old occupant away (`--right`).**
///
/// VERIFIED: the pane left behind by the split ends up at exactly the old Portal pane's
/// `left_col` **and** column width once the old occupant is moved out with
/// `move-pane-to-new-tab` — `WezTerm` hands the departing pane's whole frame over to whatever
/// remains in its place, nothing lost, nothing left over. This is the choreography to use for
/// "park": split first, move away second.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q1a_split_then_move_away_inherits_the_whole_portal_region() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;
    let original = raw_pane(&harness, portal)?;

    let incoming = parse_pane_id(&harness.cli(&[
        "split-pane",
        "--pane-id",
        &portal.to_string(),
        "--right",
    ])?)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;

    let after = raw_pane(&harness, incoming)?;
    if after.left_col != original.left_col || after.cols != original.cols {
        bail!(
            "expected the incoming pane to inherit the whole Portal region {original:?}, found \
             {after:?}"
        );
    }
    Ok(())
}

/// **Q1b — the same choreography with `--left` instead of `--right`.**
///
/// VERIFIED: direction does not matter to the inheritance property. The new pane lands on the
/// *left* half of the Portal pane's region this time, but once the old occupant (now on the
/// right half) is moved away, the surviving pane still ends up owning the exact original
/// `left_col`/width — the same "hand over the whole frame" behaviour as Q1a, just entered from
/// the other side.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q1b_split_then_move_away_left_variant_also_inherits() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;
    let original = raw_pane(&harness, portal)?;

    let incoming = parse_pane_id(&harness.cli(&[
        "split-pane",
        "--pane-id",
        &portal.to_string(),
        "--left",
    ])?)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;

    let after = raw_pane(&harness, incoming)?;
    if after.left_col != original.left_col || after.cols != original.cols {
        bail!(
            "expected --left to inherit the whole Portal region just as --right did, expected \
             {original:?}, found {after:?}"
        );
    }
    Ok(())
}

/// **Q1c — the `--move-pane-id` variant: moving an EXISTING pane in, not spawning a new one.**
///
/// This is the shape Call actually needs (the incoming pane is a living Session's pane sitting
/// somewhere else, not a freshly spawned command).
///
/// VERIFIED: `split-pane --move-pane-id <elsewhere> --pane-id <portal> --right` followed by
/// `move-pane-to-new-tab --pane-id <portal>` inherits the region identically to Q1a — the
/// mechanism does not care whether the pane that lands in the split is new or relocated, and the
/// relocated pane also ends up active (see Q3).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q1c_move_pane_id_variant_also_inherits() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;
    let original = raw_pane(&harness, portal)?;
    let elsewhere = shell_pane(&harness, Placement::NewTab)?;

    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &elsewhere.to_string(),
        "--pane-id",
        &portal.to_string(),
        "--right",
    ])?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;

    let after = raw_pane(&harness, elsewhere)?;
    if after.left_col != original.left_col || after.cols != original.cols {
        bail!(
            "expected the relocated pane to inherit the whole Portal region {original:?}, found \
             {after:?}"
        );
    }
    if !after.is_active {
        bail!("expected the relocated pane to also land active, found {after:?}");
    }
    Ok(())
}

/// **Q1d — the reverse order: move the old occupant away FIRST, then split.**
///
/// VERIFIED: moving the Portal pane away before splitting leaves the sidebar owning the entire
/// tab width — there is no "Portal region" left to hand over, so nothing is inherited
/// automatically. A later `split-pane --percent N`/`--cells N` only reproduces the original
/// proportions if the design already knows and reapplies the same `N` (exercised properly under
/// Q4, where the pane is killed rather than moved). No artifact is left behind by this order
/// either — the tab closes cleanly and the sidebar's takeover is immediate — so the honest
/// verdict is not "reverse order is broken", it is "reverse order is not self-describing": Q1a's
/// split-first choreography is preferable for park specifically because it needs no stored
/// state to reproduce the result, while this order does.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q1d_move_away_then_split_does_not_auto_inherit() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;
    let original_sidebar = raw_pane(&harness, sidebar)?;

    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;

    let absorbed = raw_pane(&harness, sidebar)?;
    if absorbed.left_col != 0 || absorbed.cols <= original_sidebar.cols {
        bail!(
            "expected the sidebar to absorb the entire vacated tab, was {original_sidebar:?}, \
             found {absorbed:?}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q2 — limbo creation + reuse
// ============================================================================================

/// **Q2a — a second pane joins the SAME existing limbo tab, rather than getting one of its own.**
///
/// VERIFIED: `split-pane --move-pane-id <second> --pane-id <a pane already in limbo> --right`
/// lands both panes in the one tab `move-pane-to-new-tab` created, and the title set on it by
/// `set-tab-title` survives gaining the second occupant — the title belongs to the tab, not to
/// whichever pane happened to be there when it was set.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q2a_second_pane_joins_the_existing_limbo_tab() -> Result<()> {
    let harness = harness!();

    let first = shell_pane(&harness, Placement::NewTab)?;
    let second = shell_pane(&harness, Placement::NewTab)?;

    harness.cli(&["move-pane-to-new-tab", "--pane-id", &first.to_string()])?;
    let limbo_tab = raw_pane(&harness, first)?.tab_id;
    harness.cli(&["set-tab-title", "--pane-id", &first.to_string(), "limbo"])?;

    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &second.to_string(),
        "--pane-id",
        &first.to_string(),
        "--right",
    ])?;

    let first_after = raw_pane(&harness, first)?;
    let second_after = raw_pane(&harness, second)?;
    if first_after.tab_id != limbo_tab || second_after.tab_id != limbo_tab {
        bail!(
            "expected both panes in the one limbo tab {limbo_tab}, found {first_after:?} and \
             {second_after:?}"
        );
    }
    if first_after.tab_title != "limbo" || second_after.tab_title != "limbo" {
        bail!(
            "expected the title to survive gaining a second occupant, found {first_after:?} / \
             {second_after:?}"
        );
    }
    Ok(())
}

/// **Q2b — re-finding limbo later: `tab_id` stability, and `tab_title` as the field to search.**
///
/// VERIFIED: `wezterm cli list --format json` exposes `tab_title` per pane (`RawPane` reads it;
/// `agentlemancer_e2e::Pane` deliberately does not, since no journey needs it) — that is how a limbo
/// tab is identifiable if its id was never persisted. `tab_id` itself is stable across panes
/// joining and leaving the tab, for as long as the tab holds at least one pane — the field to
/// persist for O(1) re-entry instead of a full-list scan by title. It is not eternal, though:
/// see Q5a for what happens once the last pane leaves.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q2b_tab_id_is_stable_while_the_tab_has_at_least_one_pane() -> Result<()> {
    let harness = harness!();

    let first = shell_pane(&harness, Placement::NewTab)?;
    let second = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &first.to_string()])?;
    let limbo_tab = raw_pane(&harness, first)?.tab_id;
    harness.cli(&["set-tab-title", "--pane-id", &first.to_string(), "limbo"])?;

    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &second.to_string(),
        "--pane-id",
        &first.to_string(),
        "--right",
    ])?;
    if raw_pane(&harness, first)?.tab_id != limbo_tab
        || raw_pane(&harness, second)?.tab_id != limbo_tab
    {
        bail!("expected tab_id {limbo_tab} to survive the second pane's arrival");
    }

    // Un-park `first` again: `second`, left alone in the tab, must still carry the same id and
    // title.
    let elsewhere = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &first.to_string(),
        "--pane-id",
        &elsewhere.to_string(),
        "--right",
    ])?;

    let second_after = raw_pane(&harness, second)?;
    if second_after.tab_id != limbo_tab || second_after.tab_title != "limbo" {
        bail!(
            "expected the sole remaining pane to keep the limbo tab's id and title, found \
             {second_after:?}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q3 — which pane is active after the dance
// ============================================================================================

/// **Q3a — which pane is active once the dance is done.**
///
/// VERIFIED: `split-pane` — spawning a fresh command or relocating one via `--move-pane-id`
/// alike — always leaves the arriving pane as its tab's active pane immediately, and it stays
/// active once the old occupant is moved out by `move-pane-to-new-tab`. `activate-pane` was
/// never observed to be necessary for this choreography specifically.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q3a_incoming_pane_lands_active_without_activate_pane() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;

    let incoming = parse_pane_id(&harness.cli(&[
        "split-pane",
        "--pane-id",
        &portal.to_string(),
        "--right",
    ])?)?;
    if !raw_pane(&harness, incoming)?.is_active {
        bail!("expected split-pane's new pane to already be its tab's active pane");
    }

    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;
    if !raw_pane(&harness, incoming)?.is_active {
        bail!("expected the incoming pane to stay active once the old occupant left");
    }
    Ok(())
}

/// **Q3b — `activate-pane` is scoped to its own tab and a safe forcing tool if ever needed.**
///
/// VERIFIED: `activate-pane --pane-id <p>` flips `is_active` for `<p>`'s own tab only; every
/// other tab's own active pane is untouched. Confirms it is safe to call defensively as a final
/// step of a park/un-park even though Q3a found it unnecessary for the choreography tried here.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q3b_activate_pane_only_changes_its_own_tab() -> Result<()> {
    let harness = harness!();

    let a = shell_pane(&harness, Placement::NewTab)?;
    let b = shell_pane(&harness, Placement::SplitOf(a))?;
    let c = shell_pane(&harness, Placement::NewTab)?;

    let c_active_before = raw_pane(&harness, c)?.is_active;

    harness.cli(&["activate-pane", "--pane-id", &a.to_string()])?;
    let a_after = raw_pane(&harness, a)?;
    let b_after = raw_pane(&harness, b)?;
    let c_after = raw_pane(&harness, c)?;

    if !a_after.is_active || b_after.is_active {
        bail!("expected activate-pane to flip only its own tab: {a_after:?} / {b_after:?}");
    }
    if c_after.is_active != c_active_before {
        bail!(
            "expected an unrelated tab's active pane to be untouched, was {c_active_before}, \
             found {c_after:?}"
        );
    }
    Ok(())
}

/// **Q3c — a negative result: no `wezterm cli` field names the window's active/front tab.**
///
/// `is_active` (per Q3a/Q3b, and per `journeys.rs`'s own `j3_jump` doc comment) means "the
/// active pane *of its own tab*", tracked independently per tab — not "the one pane the user is
/// currently looking at". Proof: after parking two Sessions into two different tabs, BOTH tabs
/// report an `is_active: true` pane simultaneously, which could only happen if `is_active` is
/// not a single, window-wide idea of focus. And the pane JSON's field set (enumerated below) has
/// no `active_tab_id`/`is_active_tab`/anything comparable.
///
/// CONSEQUENCE FOR THE DESIGN: "the active tab never changes during a park" — the property the
/// user actually cares about ("I must stay looking at the Portal.s own tab while panes shuffle behind
/// the scenes") — cannot be asserted directly through this harness, because there is no headless
/// GUI client attached to observe which tab is drawn up front (`wezterm cli list-clients`
/// answers `[]` against this private mux). The defensible design given this gap: never call
/// anything the CLI itself documents as tab-activating (only `activate-tab` claims to; neither
/// `split-pane`, `move-pane-to-new-tab`, nor `kill-pane`'s `--help` mentions changing which tab
/// is active), and treat this as a real, permanent testing gap rather than a false "verified" —
/// closing it needs a real GUI client, which is out of scope for this harness by design (see
/// `agentlemancer_e2e`'s own module doc on why the mux is headless).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q3c_no_cli_field_names_the_windows_active_tab() -> Result<()> {
    let harness = harness!();

    let a = shell_pane(&harness, Placement::NewTab)?;
    let b = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &a.to_string()])?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &b.to_string()])?;

    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
    let entries = value
        .as_array()
        .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
    // Every field this version of `wezterm cli list --format json` was observed to report, while
    // this spike was written. An unknown key means the schema changed since — worth a fresh look
    // at whether it now exposes the window's active tab.
    let known_fields = [
        "window_id",
        "tab_id",
        "pane_id",
        "workspace",
        "size",
        "title",
        "cwd",
        "cursor_x",
        "cursor_y",
        "cursor_shape",
        "cursor_visibility",
        "left_col",
        "top_row",
        "tab_title",
        "window_title",
        "is_active",
        "is_zoomed",
        "tty_name",
    ];
    for entry in entries {
        let object = entry
            .as_object()
            .ok_or_else(|| anyhow!("expected a pane object, found {entry}"))?;
        for key in object.keys() {
            if !known_fields.contains(&key.as_str()) {
                bail!(
                    "a field this spike did not expect appeared in `wezterm cli list \
                     --format json`: {key:?} in {entry}; re-check whether it now exposes the \
                     window's active tab"
                );
            }
        }
    }

    let panes = raw_panes(&harness)?;
    let active_tabs: BTreeSet<u64> = panes
        .iter()
        .filter(|pane| pane.is_active)
        .map(|pane| pane.tab_id)
        .collect();
    if active_tabs.len() < 2 {
        bail!(
            "expected at least two different tabs to each report their own active pane \
             simultaneously (proving is_active is per-tab, not window-wide), found {panes:?}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q4 — Portal death
// ============================================================================================

/// **Q4 — killing the Portal pane, and reproducing the layout afterward.**
///
/// VERIFIED: `kill-pane` on the Portal pane (standing in for the agent process exiting on its
/// own, which is exactly what closes a real pane) leaves the sidebar owning the *entire* tab
/// width — no dead space. `WezTerm` remembers nothing about the vacated proportions anywhere this
/// CLI can see, so reproducing them later is on the design: both `--percent N` and `--cells N`
/// reliably reproduce byte-identical column counts, tested here with `--cells` (the value to
/// persist, since it is a plain count rather than something that has to be recomputed against
/// whatever the tab's current width happens to be) — and reproducing it needed no
/// `adjust-pane-size` afterward, because the total tab width had not changed. If the terminal
/// itself gets resized between the kill and the recreate, a stored `--cells` value would no
/// longer reproduce the same *proportions* (only the same absolute column count) — this spike
/// has no way to resize a headless mux server's virtual terminal to exercise that case, so it is
/// reported as an open question for the design rather than a verified fact either way.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q4_kill_pane_then_same_cells_resplit_reproduces_the_layout() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal_id = parse_pane_id(&harness.cli(&[
        "split-pane",
        "--pane-id",
        &sidebar.to_string(),
        "--right",
        "--percent",
        "70",
    ])?)?;
    let portal = raw_pane(&harness, portal_id)?;
    let original_sidebar = raw_pane(&harness, sidebar)?;

    harness.cli(&["kill-pane", "--pane-id", &portal_id.to_string()])?;
    let absorbed = raw_pane(&harness, sidebar)?;
    if absorbed.left_col != 0 || absorbed.cols <= original_sidebar.cols {
        bail!(
            "expected the sidebar to absorb the vacated space after the Portal pane died, was \
             {original_sidebar:?}, found {absorbed:?}"
        );
    }

    let recreated_id = parse_pane_id(&harness.cli(&[
        "split-pane",
        "--pane-id",
        &sidebar.to_string(),
        "--right",
        "--cells",
        &portal.cols.to_string(),
    ])?)?;
    let recreated = raw_pane(&harness, recreated_id)?;
    let recreated_sidebar = raw_pane(&harness, sidebar)?;
    if recreated.cols != portal.cols || recreated_sidebar.cols != original_sidebar.cols {
        bail!(
            "expected --cells {} to reproduce the original layout exactly (sidebar {} / Portal \
             {}), found sidebar {} / Portal {}",
            portal.cols,
            original_sidebar.cols,
            portal.cols,
            recreated_sidebar.cols,
            recreated.cols
        );
    }
    Ok(())
}

// ============================================================================================
// Q5 — move-out edge cases
// ============================================================================================

/// **Q5a — moving the LAST pane of a tab: does the source tab close cleanly?**
///
/// VERIFIED: once a tab's only pane is moved out (`split-pane --move-pane-id` into another
/// tab), the now-empty tab disappears entirely from `wezterm cli list --format json` — no
/// zero-pane ghost entry, and (a second check below) the same clean disappearance happens when
/// the sole occupant is killed outright rather than moved.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q5a_the_tabs_last_pane_leaving_closes_the_tab() -> Result<()> {
    let harness = harness!();

    let lone = shell_pane(&harness, Placement::NewTab)?;
    let lone_tab = raw_pane(&harness, lone)?.tab_id;
    let elsewhere = shell_pane(&harness, Placement::NewTab)?;

    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &lone.to_string(),
        "--pane-id",
        &elsewhere.to_string(),
        "--right",
    ])?;
    if raw_panes(&harness)?.iter().any(|p| p.tab_id == lone_tab) {
        bail!(
            "expected the emptied tab {lone_tab} to disappear from the listing after moving out its last pane"
        );
    }

    // Same check, but the last pane dies instead of moving: killing it must also close its tab
    // cleanly rather than leaving a pane-less tab behind.
    let solo = shell_pane(&harness, Placement::NewTab)?;
    let solo_tab = raw_pane(&harness, solo)?.tab_id;
    harness.cli(&["kill-pane", "--pane-id", &solo.to_string()])?;
    if raw_panes(&harness)?.iter().any(|p| p.tab_id == solo_tab) {
        bail!("expected the tab {solo_tab} to disappear after its last pane was killed");
    }
    Ok(())
}

/// **Q5b — `split-pane --move-pane-id` when the source pane is ALREADY in the destination's tab.**
///
/// VERIFIED — and **the answer depends on which `WezTerm` is installed**, which is the reason a
/// spike is a test and not a sentence in a document. This one accepts either measured generation,
/// prints which it saw, and fails on a third (`Harness::same_tab_move` is where the two known
/// answers are enumerated):
///
/// - **wezterm 20240203-110809-5046fc22** (this spike's original recording, 2026-08): a genuine
///   hazard, not a hypothesis that panned out. `wezterm cli` exits non-zero reporting "invalid
///   `pane_index` …; cannot split!" *and* the source pane is torn out of its tab as a side effect
///   of the **failed** attempt anyway. The pane keeps running and stays addressable by id
///   (`get-text` and `kill-pane` both still work on it) but it vanishes from `wezterm cli list`
///   entirely — a real, observable orphan with no tab.
/// - **wezterm 20260810-043511-e723cf50 (nightly)**, measured 2026-08-11 on the same shape: the
///   call *succeeds*, exit 0, answering the moved pane's own id, and performs a real move inside
///   the tab — the two panes swap places, both stay listed, no orphan and no error. The dated
///   field report, with the transcript, is in `docs/wezterm-notes.md`.
///
/// CONSEQUENCE FOR THE DESIGN — **unchanged by the newer mux**: never call `split-pane
/// --move-pane-id <p>` where `<p>` is already in the destination pane's tab (e.g. never try to
/// "reshuffle within limbo" this way — there is no need to, since panes already share a tab).
/// agentlemancer cannot know which generation a user runs, the older one is still out there, and a
/// mux that orphans a live agent's pane is precisely the state the prime directive forbids
/// creating — so `agentlemancer_system::wezterm`'s `GuardedMove` stays exactly as it is, making the
/// invocation unspellable rather than merely avoided. Where the hazard does exist, `kill-pane` on
/// the orphan is a working, if blunt, recovery — confirmed here, not merely assumed.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q5b_move_pane_id_already_in_destination_tab_orphans_on_2024_and_moves_on_nightly()
-> Result<()> {
    let harness = harness!();

    let a = shell_pane(&harness, Placement::NewTab)?;
    let b = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &a.to_string()])?;
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &b.to_string(),
        "--pane-id",
        &a.to_string(),
        "--right",
    ])?;
    // `a` and `b` now share one tab. Ask to move `a` — already in it — beside `b`, also already
    // in it: source and destination tab are the same.
    let observed = harness.same_tab_move(
        &[
            "split-pane",
            "--move-pane-id",
            &a.to_string(),
            "--pane-id",
            &b.to_string(),
            "--right",
        ],
        a,
        b,
    )?;
    let version = harness.wezterm_version();
    // Exhaustive, no `_` arm: a third answer never reaches here — `same_tab_move` refuses it.
    match observed {
        SameTabMove::ErrorsAndOrphans => {
            eprintln!(
                "spike q5b: {version} refused the same-tab move with 'cannot split' and orphaned \
                 pane {a} — the 20240203 hazard, still real on this machine"
            );
            // The orphan is gone from the listing...
            if raw_panes(&harness)?.iter().any(|p| p.pane_id == a) {
                bail!(
                    "expected {a} to have been torn out of the listing by the failed move, but it is still there"
                );
            }
            // ...yet still a real, addressable pane: both of these must succeed despite the pane
            // appearing nowhere in `list`.
            harness.text(a)?;
            harness.cli(&["kill-pane", "--pane-id", &a.to_string()])?;
        }
        SameTabMove::MovesWithinTheTab => {
            eprintln!(
                "spike q5b: {version} performed the same-tab move cleanly — no error, no orphan. \
                 The 20240203 hazard is absent on this mux generation; the production guard stays \
                 (docs/wezterm-notes.md, field report 2026-08-11)"
            );
            // What a clean move must mean, checked rather than assumed: both panes still listed,
            // still in one tab, and their columns disjoint — a move, never a corrupted layout.
            let panes = raw_panes(&harness)?;
            let moved = panes
                .iter()
                .find(|p| p.pane_id == a)
                .ok_or_else(|| anyhow!("the moved pane {a} left the listing after a clean move"))?;
            let anchor = panes.iter().find(|p| p.pane_id == b).ok_or_else(|| {
                anyhow!("the anchor pane {b} left the listing after a clean move")
            })?;
            if moved.tab_id != anchor.tab_id {
                bail!("expected {a} and {b} to stay in one tab, found {moved:?} and {anchor:?}");
            }
            if moved.left_col < anchor.left_col + anchor.cols
                && anchor.left_col < moved.left_col + moved.cols
            {
                bail!(
                    "expected the moved pane's region to be disjoint from the anchor's, found {moved:?} and {anchor:?}"
                );
            }
        }
    }
    Ok(())
}

/// **Q5c — the un-park direction (limbo → Portal): is it symmetric to park?**
///
/// VERIFIED: pulling a pane OUT of limbo and INTO the Portal region uses the exact same
/// choreography as Q1c's park — `split-pane --move-pane-id <limbo-pane> --pane-id <current
/// Portal> --right`, then `move-pane-to-new-tab` on the pane that used to occupy the Portal (sending
/// it to its own new tab, ready to become limbo in turn). No special-casing needed for either
/// direction: "park" and "un-park" are the same operation with the two panes' roles swapped, and
/// the un-parked pane both inherits the exact Portal region and lands active, just as Q1/Q3 found
/// for park.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn spike_q5c_un_park_is_the_same_choreography_with_roles_swapped() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    let portal = shell_pane(&harness, Placement::SplitOf(sidebar))?;
    let portal_region = raw_pane(&harness, portal)?;

    let limbo_occupant = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&[
        "move-pane-to-new-tab",
        "--pane-id",
        &limbo_occupant.to_string(),
    ])?;
    harness.cli(&[
        "set-tab-title",
        "--pane-id",
        &limbo_occupant.to_string(),
        "limbo",
    ])?;

    // Un-park: pull the limbo occupant into the Portal region, send the old Portal pane to limbo.
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &limbo_occupant.to_string(),
        "--pane-id",
        &portal.to_string(),
        "--right",
    ])?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &portal.to_string()])?;

    let now_in_portal = raw_pane(&harness, limbo_occupant)?;
    if now_in_portal.left_col != portal_region.left_col || now_in_portal.cols != portal_region.cols
    {
        bail!(
            "expected the un-parked pane to inherit the exact Portal region {portal_region:?}, \
             found {now_in_portal:?}"
        );
    }
    if !now_in_portal.is_active {
        bail!(
            "expected the un-parked pane to land active in the Portal.s own tab, found {now_in_portal:?}"
        );
    }
    Ok(())
}
