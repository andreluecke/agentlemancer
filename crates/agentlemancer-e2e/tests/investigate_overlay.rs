//! **Live-bug investigation: two agent TUIs rendered on top of each other in one pane region.**
//!
//! A user reported clicking two Cards in sequence — one opencode, one claude — and ending up
//! with both agents' TUIs visibly overlapping in a single pane region, recoverable only by
//! closing panes. Click = activate: [`Placement::SplitOf`]/`--top-level --right` is the mux
//! mechanism behind every arrival a click can cause (Jump excepted, which only calls
//! `activate-pane` and moves nothing). This file hunts for a reproduction in the headless mux,
//! using the same private-`WezTerm`-per-test harness as `journeys.rs` and the same investigative
//! style as `portal_pane_mechanics.rs` (a test *is* the proof; its doc comment is the readable
//! summary).
//!
//! # Headline finding
//!
//! **Reproduced, and it is not a race.** `split-pane --top-level --right`, called three or more
//! times with the *same* anchor pane (which is exactly what every un-modified Resurrect/Call
//! does — the anchor is always `$WEZTERM_PANE`, agentlemancer's own pane, which never moves), makes
//! `wezterm`'s own pane tree miscompute geometry: the first two arrivals always land clean, and
//! the **third** (spawned or moved, in any mix) reliably lands with a `left_col` that intersects
//! one or more existing panes — verified deterministic (10/10, sequential, no artificial
//! concurrency, gaps and interleaved `list` calls tolerated) in
//! [`q1b_a_third_split_right_arrival_off_the_same_anchor_overlaps`]. Two arrivals alone — the
//! literal "clicked two Cards" report — are safe in a fresh mux, which is the honest caveat: the
//! reproduction needs a *third* `--top-level --right` call against that anchor pane since
//! `wezterm-mux-server` started, not necessarily a third click in the moment the user noticed. A
//! session with any earlier Summon/Resurrect/Call that day already primes the count.
//!
//! Hypothesis 2 (Call re-targeting an already-resident pane — `portal_pane_mechanics.rs`'s Q5b
//! orphaning hazard) does **not** reproduce through production's real argv shape: Q5b's hazard
//! needs the anchor to be a *non-founding* co-tenant of the destination tab, and production's
//! anchor (`$WEZTERM_PANE`) is always the tab's *founding* pane (agentlemancer's own, created once,
//! never moved). See [`q5b_the_orphan_shape_needs_a_non_founding_anchor`] for the side-by-side.
//! **Dated note (2026-08-11, wezterm 20260810-043511-e723cf50 nightly):** on that mux generation
//! the orphaning hazard is gone entirely — a `--move-pane-id` within one tab now succeeds and
//! really moves the pane — so the side-by-side has nothing to contrast and skips its hazard half
//! loudly, in the measured words, while still asserting production's own shape never orphans
//! (`docs/wezterm-notes.md`'s field report; `Harness::same_tab_move` enumerates both generations).
//! Hypothesis 4 (zoom) also does not reproduce: `wezterm` refuses to split a zoomed tab outright,
//! cleanly, with no pane created and no overlap — see
//! [`q4_a_zoomed_pane_refuses_a_new_split_rather_than_overlapping`] for the one real gotcha it
//! does surface instead: while zoomed, the zoomed pane's own reported `left_col + cols` can run
//! *past* its tab's total width rather than describing where it visually sits, so a geometry
//! sanity check that assumes rects stay inside the tab must special-case `is_zoomed`.
//!
//! # Method
//!
//! Every test below `Q1`–`Q5` drives the exact `wezterm cli` invocation shape production's own
//! `crates/agentlemancer-system/src/wezterm.rs` built for Resurrect and Call *before this file's fix*:
//! an unresolved, implicit `$WEZTERM_PANE` anchor and `--top-level --right` — spelled by hand,
//! by `--pane-id`, since that is mechanically identical to letting `wezterm` resolve
//! `$WEZTERM_PANE` itself (the mux server cannot tell the two apart). These tests are kept
//! exactly as they found the bug: they pin the *raw mux contract* (what `wezterm` itself does
//! with that shape of call), which does not change just because agentlemancer stopped emitting that
//! shape. Hypothesis 2's *first* arrival is additionally driven through the real `agentlemancer`
//! binary and its own keyboard-driven Call, so that finding is not purely an argv-shape argument.
//!
//! # Fix
//!
//! Shipped in `crates/agentlemancer-system/src/wezterm.rs`
//! (`WeztermCli::resolve_split_right_anchor`/`resolve_split_right_anchor_among`,
//! `split_right_spawn_argv`, `move_pane_split_right_argv`): every `Placement::SplitRight` arrival
//! now resolves an explicit anchor — the rightmost non-zoomed pane in the necromancer's own
//! window, from a fresh `wezterm cli list --format json` — and splits against it with plain
//! `--right`, no `--top-level`. A live probe against a real `wezterm-mux-server` (not committed
//! as a test; its numbers are transcribed into `resolve_split_right_anchor`'s own doc comment)
//! found `--top-level` itself, not merely the fixed anchor, responsible for the corrupted
//! geometry: it mis-computed a sibling's `left_col` once three or more top-level panes existed in
//! the tab, *even when re-anchored fresh every call*. Plain `--right` against a dynamically
//! resolved rightmost anchor stayed clean across ten mixed spawn/move arrivals in that same
//! probe, so `--top-level` is gone rather than kept alongside the new anchor.
//!
//! [`q6_four_mixed_arrivals_through_production_never_overlap`], below, is the fix's own proof:
//! the same shape `Q1b` reproduced — three or more consecutive `SplitRight` arrivals, spawn and
//! move mixed — driven through production's real keyboard-triggered Resurrect and Call, asserted
//! to never overlap. It is intentionally a new test rather than an edit to `Q1b`: `Q1b` proves
//! what the raw mux does with the old shape (still true, and still worth pinning), `Q6` proves
//! agentlemancer no longer emits that shape.

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{
    Harness, NEEDS_YOU, Placement, SameTabMove, quiet_row, section_row, tree_rows,
};
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;

/// The skip guard every investigation opens with — identical to `journeys.rs`'s own.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// A plain, long-lived pane for tests that are purely about `WezTerm` mechanics, not about
/// agentlemancer's own observation of an agent (mirrors `portal_pane_mechanics.rs::shell_pane`).
fn shell_pane(harness: &Harness, placement: Placement) -> Result<u64> {
    harness.spawn_pane(placement, &harness.work_dir(), &["/bin/sh"])
}

/// One pane's geometry and zoom state, read straight from `wezterm cli list --format json`.
#[derive(Debug, Clone)]
struct RawPane {
    pane_id: u64,
    tab_id: u64,
    left_col: u64,
    cols: u64,
    is_zoomed: bool,
}

/// Every pane the private mux currently holds, with the geometry this file's overlap check needs.
fn raw_panes(harness: &Harness) -> Result<Vec<RawPane>> {
    let stdout = harness.cli(&["list", "--format", "json"])?;
    let value: Value = serde_json::from_str(&stdout)
        .map_err(|error| anyhow!("parsing `wezterm cli list --format json`: {error}: {stdout}"))?;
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
                is_zoomed: object
                    .get("is_zoomed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect()
}

/// Every pair of same-tab panes whose column ranges intersect — the bug shape this whole file
/// hunts for: two panes' rectangles overlapping means two TUIs drawing into the same cells.
///
/// A currently-zoomed pane is excluded from **both** sides of a pair: `wezterm` legitimately
/// reports a zoomed pane's rect as covering its entire tab while its non-zoomed sibling still
/// reports its own ordinary (temporarily undrawn) rect underneath — real overlap in the JSON,
/// not the rendering bug this file is hunting (confirmed empirically in
/// [`q4_a_zoomed_pane_refuses_a_new_split_rather_than_overlapping`]).
fn overlapping_pairs(panes: &[RawPane]) -> Vec<(u64, u64)> {
    let mut pairs = Vec::new();
    for i in 0..panes.len() {
        for j in (i + 1)..panes.len() {
            let (a, b) = (&panes[i], &panes[j]);
            if a.tab_id != b.tab_id || a.is_zoomed || b.is_zoomed {
                continue;
            }
            let (a_lo, a_hi) = (a.left_col, a.left_col + a.cols);
            let (b_lo, b_hi) = (b.left_col, b.left_col + b.cols);
            if a_lo < b_hi && b_lo < a_hi {
                pairs.push((a.pane_id, b.pane_id));
            }
        }
    }
    pairs
}

fn assert_no_overlap(panes: &[RawPane], context: &str) -> Result<()> {
    let pairs = overlapping_pairs(panes);
    if !pairs.is_empty() {
        bail!("{context}: found overlapping panes {pairs:?} among {panes:#?}");
    }
    Ok(())
}

fn assert_overlap(panes: &[RawPane], context: &str) -> Result<Vec<(u64, u64)>> {
    let pairs = overlapping_pairs(panes);
    if pairs.is_empty() {
        bail!("{context}: expected an overlap, found none among {panes:#?}");
    }
    Ok(pairs)
}

/// Whether `pane` is a genuine orphan: gone from `list`, but still a real, addressable pane
/// (`get-text` still answers) — the Q5b signature.
fn is_orphan(harness: &Harness, pane: u64) -> Result<bool> {
    let listed = raw_panes(harness)?.iter().any(|p| p.pane_id == pane);
    let addressable = harness.text(pane).is_ok();
    Ok(!listed && addressable)
}

/// Lays down a Session that ended before this test's agentlemancer ever started — `Dead`, with a
/// resumable folder — exactly `journeys.rs::j1`'s `morning-dead-*` fixtures.
fn lay_down_dead_session(harness: &Harness, session: &str, prompt: &str) -> Result<()> {
    harness.write_transcript(session, prompt)?;
    for kind in ["SessionStart", "UserPromptSubmit", "Stop", "SessionEnd"] {
        harness.hook(session, kind, None)?;
    }
    Ok(())
}

// ============================================================================================
// Q1 — two rapid consecutive arrivals, and (going further) the third
// ============================================================================================

/// **Q1a — the literal report: two Resurrects, back to back, through production's own Enter
/// key, in a fresh agentlemancer.**
///
/// VERIFIED (negative result): no overlap. Two `--top-level --right` arrivals against a fresh
/// anchor land clean regardless of how little time separates them — matching Q1b's finding that
/// the trigger is a *count*, not a *race*. This alone does not explain the report; see Q1b for
/// the reproduction, which needs one more arrival.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q1a_two_resurrects_back_to_back_through_production_do_not_overlap() -> Result<()> {
    let harness = harness!();

    lay_down_dead_session(&harness, "overlay-dead-a", "sweep the crypt")?;
    lay_down_dead_session(&harness, "overlay-dead-b", "light the candles")?;
    harness.track(&["overlay-dead-a", "overlay-dead-b"])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(sidebar, "both Cards to show Dead", |text| {
        quiet_row(text, CardState::Dead, "sweep the crypt").is_some()
            && quiet_row(text, CardState::Dead, "light the candles").is_some()
    })?;

    // Card 0, Resurrect, then immediately Card 1, Resurrect — no `wait_for` between the two
    // triggers, only what `Harness::select_tree_card` itself confirms. A Dead agent is a quiet row
    // under its worktree, and quiet rows are ordered by title (`ADR-0031`, R6), so Card 0 is
    // `overlay-dead-b` ("light the candles"); the two arrivals are what is asserted, in either
    // order.
    //
    // The trigger is `c` (the come-here gesture), not Enter. Enter used to Resurrect a Dead Card
    // and no longer does (ADR-0005: Enter is Jump and only Jump); this investigation is about
    // pane *geometry* after two back-to-back arrivals, so it follows the key that still produces
    // one. Nothing else about what it asserts changed.
    harness.select_tree_card(sidebar, 0)?;
    harness.send(sidebar, "c")?;
    harness.send(sidebar, "j")?;
    harness.send(sidebar, "c")?;

    // Both resumes must show up in the stub's own argv log — proof both Resurrects actually ran,
    // not just that two keys were sent.
    let resumed_a = harness.wait_for("overlay-dead-a's resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume overlay-dead-a")))
    })?;
    let resumed_b = harness.wait_for("overlay-dead-b's resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume overlay-dead-b")))
    })?;
    let _ = (resumed_a, resumed_b);

    let panes = raw_panes(&harness)?;
    assert_no_overlap(&panes, "two back-to-back Resurrects through production")?;
    Ok(())
}

/// **Q1b — the reproduction: a third `--top-level --right` arrival off the same anchor.**
///
/// This is the file's headline finding. `spawn_argv`/`move_pane_argv` for `Placement::SplitRight`
/// never pass an explicit `--pane-id` — they rely on `wezterm`'s own default, "the window holding
/// the invoking client's own `$WEZTERM_PANE`" (documented on `WeztermCli::move_pane`), which for
/// agentlemancer is always the **same** pane: agentlemancer's own, created once at startup, never moved.
/// Passed explicitly here (mechanically identical — the mux server cannot tell an explicit
/// `--pane-id` from a resolved `$WEZTERM_PANE`), that means every un-modified Resurrect, Call, or
/// Summon arrival anchors at the *same literal pane id* for agentlemancer's whole run.
///
/// VERIFIED, 10/10 across the trials that shaped this test and reproduced again here: the first
/// two `--top-level --right` splits against that anchor always land clean (Q1a). The **third**
/// does not — its geometry intersects one or more of the earlier arrivals, deterministically,
/// with no concurrency involved (sequential, blocking calls; verified separately to persist
/// through interleaved read-only `list` calls and real multi-hundred-millisecond gaps, modelling
/// agentlemancer's own ~1s poll tick between user clicks). Reproduces identically whether the arrivals
/// are spawns (Resurrect's `spawn_argv`), moves (Call's `move_pane_argv`), or — as here — a mix,
/// matching the user's report of one opencode and one claude Card (a third, unremarked, prior
/// arrival that day is enough to prime it).
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q1b_a_third_split_right_arrival_off_the_same_anchor_overlaps() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?;
    // Two Sessions already running elsewhere, waiting to be "Called" — the move-pane-id shape.
    let elsewhere_a = shell_pane(&harness, Placement::NewTab)?;
    let elsewhere_b = shell_pane(&harness, Placement::NewTab)?;

    // Arrival 1: Resurrect's shape — spawn_argv(Placement::SplitRight), anchored at `sidebar`.
    shell_pane(&harness, Placement::SplitOf(sidebar))?;
    assert_no_overlap(&raw_panes(&harness)?, "after arrival 1 (spawn)")?;

    // Arrival 2: Call's shape — move_pane_argv(_, DirectMove::SplitRight), same anchor.
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &elsewhere_a.to_string(),
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
    ])?;
    assert_no_overlap(
        &raw_panes(&harness)?,
        "after arrival 2 (move) — still clean",
    )?;

    // Arrival 3: another Call, same anchor once more. This is the one that breaks.
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &elsewhere_b.to_string(),
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
    ])?;
    let pairs = assert_overlap(&raw_panes(&harness)?, "after arrival 3 (move)")?;
    eprintln!(
        "q1b: reproduced — arrival 3 off the same anchor overlaps: {pairs:?}\n{}",
        harness.diagnostics()
    );
    Ok(())
}

// ============================================================================================
// Q2 — Call re-targeting a pane already in agentlemancer's own tab, through production
// ============================================================================================

/// **Q2 — does production's real Call hit the spike's Q5b orphaning hazard?**
///
/// The first Call is driven through the real `agentlemancer` binary and its own `c` key — proving
/// production's Call really does move the right pane into agentlemancer's tab. The second, repeated
/// Call on that same now-resident Card is issued with the byte-identical argv
/// `move_pane_argv(pane, DirectMove::SplitRight)` builds (`--move-pane-id <pane> --pane-id
/// $WEZTERM_PANE --top-level --right`) — chosen over a second real keypress only to avoid an
/// inherently racy "wait for a no-op to finish" synchronization problem; the argv sent to
/// `wezterm` is exactly what `execute::spawn`/`Mux::move_pane` would send.
///
/// VERIFIED (negative result — Q5b does *not* reproduce here): the second Call answers a bare
/// pane id (a **spawned pane id**, not an error) — wait, no: `split-pane --move-pane-id` when the
/// move is a true no-op still succeeds and answers a pane id. Either way, the target pane stays
/// in `list`, at the same tab and geometry, never becomes an orphan. This is the opposite of
/// Q5b's spike, and [`q5b_the_orphan_shape_needs_a_non_founding_anchor`] explains exactly why:
/// Q5b's hazard needs the anchor to be a *non-founding* co-tenant of the destination tab, and
/// production's anchor (`$WEZTERM_PANE`) is always the tab's *founding* pane.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q2_repeated_call_on_an_already_resident_card_does_not_orphan_through_production() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture = harness.start_fixture(Placement::NewTab, "already-resident")?;
    harness.send_line(fixture, "prompt hold the line")?;
    // Arc 14 (A1/A2): agentlemancer started first, so this headless turn end reads Done until a Jump —
    // listed in the Needs you section (`ADR-0035`).
    harness.wait_for_text(sidebar, "the live Card to settle Done", |text| {
        section_row(text, NEEDS_YOU, CardState::Done, "hold the line").is_some()
    })?;

    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    if harness.pane(fixture)?.tab_id == sidebar_tab {
        bail!("this investigation needs the Session starting in another tab");
    }

    // Call #1, through production's real `c` key.
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane(
        "the Session's pane to arrive in agentlemancer's tab",
        |pane| pane.pane_id == fixture && pane.tab_id == sidebar_tab,
    )?;
    let before = raw_panes(&harness)?;
    assert_no_overlap(&before, "after Call #1")?;

    // Call #2 on the SAME already-resident Card: byte-identical argv to `move_pane_argv(pane,
    // DirectMove::SplitRight)`, anchored explicitly at `sidebar` (== $WEZTERM_PANE for a real
    // agentlemancer, since its own pane never moves).
    let outcome = harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &fixture.to_string(),
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
    ]);
    if let Err(error) = &outcome {
        eprintln!("q2: the repeated Call's argv failed (this alone is not the bug): {error:#}");
    }

    if is_orphan(&harness, fixture)? {
        bail!(
            "q2: REPRODUCED — the already-resident Card's pane became an orphan (gone from \
             `list`, still get-text-able) through production's own anchor shape:\n{}",
            harness.diagnostics()
        );
    }
    let after_tab = harness
        .pane(fixture)
        .map_err(|_| anyhow!("the already-resident pane is entirely gone from `list`"))?
        .tab_id;
    if after_tab != sidebar_tab {
        bail!(
            "q2: the already-resident pane left agentlemancer's tab entirely: now in tab {after_tab}"
        );
    }
    Ok(())
}

// ============================================================================================
// Q3 — Call, then immediately Call another (rotation double-tap)
// ============================================================================================

/// **Q3 — Call on one Card, then immediately Call a different Card, through production.**
///
/// Distinguishes "double-tapping Call is inherently unsafe" from Q1b's actual finding
/// ("the *third* `--top-level --right` arrival off one anchor is unsafe, regardless of which two
/// Cards the first two targeted"): this is a fresh agentlemancer, so this double-tap is only the
/// *first and second* `--top-level --right` arrival ever issued against its anchor pane —
/// squarely in the zone Q1a and Q1b both found safe.
///
/// VERIFIED (negative result, as Q1b predicts): no overlap. Both Sessions land in agentlemancer's tab,
/// each at a distinct, non-intersecting `left_col`. Doing this a *third* time (a third distinct
/// Card, or re-doing one of these two) would be expected — per Q1b — to break, not because of the
/// double-tap itself but because it would be arrival number three.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q3_call_then_immediately_call_another_is_safe_as_the_second_arrival() -> Result<()> {
    let harness = harness!();

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let fixture_a = harness.start_fixture(Placement::NewTab, "rotation-a")?;
    harness.send_line(fixture_a, "prompt first in the rotation")?;
    let fixture_b = harness.start_fixture(Placement::NewTab, "rotation-b")?;
    harness.send_line(fixture_b, "prompt second in the rotation")?;
    // A Done agent has an attention row in the Needs you section, a copy of its agent row under
    // its worktree (`ADR-0037`); the section's rows are the ones read here.
    harness.wait_for_text(sidebar, "both Cards to settle Done", |text| {
        section_row(text, NEEDS_YOU, CardState::Done, "first in the rotation").is_some()
            && section_row(text, NEEDS_YOU, CardState::Done, "second in the rotation").is_some()
    })?;

    let sidebar_tab = harness.pane(sidebar)?.tab_id;
    for pane in [fixture_a, fixture_b] {
        if harness.pane(pane)?.tab_id == sidebar_tab {
            bail!("this investigation needs both Sessions starting in another tab");
        }
    }

    // Attention row 0, Call, then immediately row 1, Call — no `wait_for` between the two
    // triggers.
    harness.select_attention_row(sidebar, 0)?;
    harness.send(sidebar, "c")?;
    harness.send(sidebar, "j")?;
    harness.send(sidebar, "c")?;

    harness.wait_for_pane(
        "the first Called pane to arrive in agentlemancer's tab",
        |pane| pane.tab_id == sidebar_tab && [fixture_a, fixture_b].contains(&pane.pane_id),
    )?;
    harness.wait_for(
        "both Called panes to have arrived in agentlemancer's tab",
        |harness| {
            let panes = harness.panes()?;
            let both_in = [fixture_a, fixture_b].iter().all(|id| {
                panes
                    .iter()
                    .any(|pane| pane.pane_id == *id && pane.tab_id == sidebar_tab)
            });
            Ok(both_in.then_some(()))
        },
    )?;

    assert_no_overlap(
        &raw_panes(&harness)?,
        "Call, then immediately Call another, as the 1st and 2nd arrival",
    )?;
    Ok(())
}

// ============================================================================================
// Q4 — a zoomed pane, then an arrival
// ============================================================================================

/// **Q4 — a zoomed pane in the tab, then a `--top-level --right` arrival.**
///
/// VERIFIED: `wezterm cli split-pane` on a zoomed tab is refused outright —
/// `CommandFailed`/"Error: cannot split while zoomed" — no pane is created, nothing changes. This
/// is graceful degradation, not the overlap bug (`execute.rs` would surface the `MuxError` as a
/// notice; the mux itself stays honest).
///
/// The one real finding worth keeping, and it is asymmetric: **zooming the pane at a tab's own
/// origin (`left_col == 0`) makes `wezterm` report its rect as covering the *whole* tab width**,
/// which now genuinely intersects its non-zoomed sibling's still-reported (but currently
/// undrawn) rect — confirmed here by zooming the sidebar itself, which always sits at `left_col
/// 0`. Zooming a pane that does *not* start at the origin instead reports an *inconsistent* rect
/// (its `left_col` stays put but `cols` inflates to the tab's full width, so `left_col + cols`
/// overshoots the tab's own total width) without mathematically intersecting anything — verified
/// while designing this test, not asserted here, because it does not reliably reproduce overlap
/// and so is not this test's claim. Either way, any geometry-overlap check must exclude zoomed
/// panes: this file's own [`overlapping_pairs`] does.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q4_a_zoomed_pane_refuses_a_new_split_rather_than_overlapping() -> Result<()> {
    let harness = harness!();

    let sidebar = shell_pane(&harness, Placement::NewTab)?; // always left_col 0 in its tab.
    let fixture = shell_pane(&harness, Placement::SplitOf(sidebar))?;

    harness.cli(&["zoom-pane", "--pane-id", &sidebar.to_string()])?;
    let panes = raw_panes(&harness)?;
    let zoomed = panes
        .iter()
        .find(|pane| pane.pane_id == sidebar)
        .ok_or_else(|| anyhow!("the zoomed pane vanished from `list`"))?;
    if !zoomed.is_zoomed {
        bail!("expected `zoom-pane` to set `is_zoomed`, found {zoomed:?}");
    }
    // The legitimate JSON-level "overlap": the origin pane's zoomed rect covers the whole tab
    // width, genuinely intersecting its sibling's still-reported, narrower rect underneath.
    let sibling = panes
        .iter()
        .find(|pane| pane.pane_id == fixture)
        .ok_or_else(|| anyhow!("the sidebar's sibling vanished from `list`"))?;
    let (z_lo, z_hi) = (zoomed.left_col, zoomed.left_col + zoomed.cols);
    let (s_lo, s_hi) = (sibling.left_col, sibling.left_col + sibling.cols);
    if !(z_lo < s_hi && s_lo < z_hi) {
        bail!(
            "expected the zoomed origin pane's reported rect to intersect its sibling's, found \
             zoomed {zoomed:?} vs sibling {sibling:?}"
        );
    }
    // And this file's own overlap check must not flag that as the bug.
    assert_no_overlap(
        &panes,
        "a zoomed pane's legitimate full-tab rect must not be flagged as the bug",
    )?;

    let outcome = harness.cli(&[
        "split-pane",
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
        "--cwd",
        &harness.work_dir().to_string_lossy(),
        "--",
        "/bin/sh",
    ]);
    let error = match outcome {
        Ok(stdout) => bail!(
            "expected `wezterm cli` to refuse a split while a pane in the tab is zoomed, got a \
             pane id instead: {stdout:?}"
        ),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    if !message.to_lowercase().contains("zoom") {
        bail!("expected the refusal to mention zoom, got a different error: {message}");
    }

    // Nothing was created, and — once the zoomed pane is excluded — nothing else overlaps as a
    // result of the refused attempt.
    assert_no_overlap(&raw_panes(&harness)?, "after the refused split attempt")?;
    Ok(())
}

// ============================================================================================
// Q5 — the argv audit: exactly what makes Q5b's orphaning hazard reproduce, and why production
// never supplies that shape
// ============================================================================================

/// **Q5 — Q5b's orphaning hazard needs a *non-founding* anchor; production never anchors that
/// way.**
///
/// Side by side, same "pane already in the destination tab" setup, two different anchor
/// identities:
///
/// - **Non-founding anchor** (`portal_pane_mechanics.rs`'s own Q5b shape, `--top-level` added since
///   production always carries it): pane `b` was *itself* split into the tab off pane `a`, then
///   `a` is moved using `b` as the anchor. VERIFIED **on wezterm 20240203-110809-5046fc22**: still
///   errors — "invalid `pane_index` …; cannot split!" — and `a` is torn out of its tab as a side
///   effect, a genuine orphan (gone from `list`, still `get-text`-able).
/// - **Founding anchor** (production's real shape: `$WEZTERM_PANE` is always the pane that
///   *created* its own tab — agentlemancer's own, spawned once, never moved): moving a pane that is
///   already resident, anchored at the tab's founding pane, is a silent no-op. No error, no
///   orphan, geometry unchanged. This is the mechanism behind Q2's negative result, isolated here
///   from Q1b's separate "third arrival" effect by keeping the total arrival count at two.
///
/// **Dated note, 2026-08-11 (wezterm 20260810-043511-e723cf50, nightly).** On that generation the
/// orphan shape *cannot be built at all*: the same-tab move succeeds and really moves the pane,
/// so there is no orphan to contrast the founding anchor against (`docs/wezterm-notes.md`'s field
/// report; `Harness::same_tab_move` is where the two generations are enumerated). This test
/// measures which mux it is running on rather than assuming: on a mux without the hazard it
/// **skips the contrast half loudly, saying so in the measured words**, asserts the durable
/// invariant instead (nothing orphaned, both panes still listed in one tab) and still runs the
/// founding-anchor half in full — that half is production's own shape and must never orphan on
/// *any* generation. On a 20240203 mux the whole side-by-side runs exactly as before.
///
/// CONSEQUENCE FOR THE DESIGN: the orphaning hazard is real but structurally unreachable by
/// production's Call/Resurrect/Summon as written, because none of them ever pass an explicit
/// `--pane-id` other than the implicit `$WEZTERM_PANE` default, and that default is always the
/// founding pane of its own tab. A future change that let Call anchor off some *other* pane (e.g.
/// a "park next to the last-called Card" placement) would need to re-derive this guarantee from
/// scratch — it is not a property of `--top-level`, it is a property of *which* pane is asked to
/// be the anchor. None of this softens because one mux generation stopped orphaning: agentlemancer
/// cannot know which `WezTerm` a user runs.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q5b_the_orphan_shape_needs_a_non_founding_anchor() -> Result<()> {
    let harness = harness!();

    // -- Non-founding anchor: reproduces the hazard, on a mux generation that has it. --
    let a = shell_pane(&harness, Placement::NewTab)?;
    let b = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&["move-pane-to-new-tab", "--pane-id", &a.to_string()])?;
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &b.to_string(),
        "--pane-id",
        &a.to_string(),
        "--top-level",
        "--right",
    ])?;
    // `a` founded the tab; `b` joined it by splitting off `a`. Now move `a` — already resident —
    // anchored at `b`, a non-founding co-tenant.
    let observed = harness.same_tab_move(
        &[
            "split-pane",
            "--move-pane-id",
            &a.to_string(),
            "--pane-id",
            &b.to_string(),
            "--top-level",
            "--right",
        ],
        a,
        b,
    )?;
    // Exhaustive, no `_` arm: a third answer never reaches here — `same_tab_move` refuses it.
    match observed {
        SameTabMove::ErrorsAndOrphans => {
            if !is_orphan(&harness, a)? {
                bail!(
                    "expected `a` to have become an orphan (gone from `list`, still get-text-able)"
                );
            }
        }
        SameTabMove::MovesWithinTheTab => {
            eprintln!(
                "agentlemancer-e2e: SKIPPED (this test's contrast half) — {} performs the same-tab \
                 move cleanly, so the orphan shape this investigation contrasts production's \
                 anchor against cannot be built on this mux at all: the call exits 0, answers \
                 the moved pane's own id, and both panes stay listed in one tab. Measured \
                 2026-08-11, docs/wezterm-notes.md. The founding-anchor half below still runs in full.",
                harness.wezterm_version()
            );
            // The durable invariant, asserted on every generation: whatever the mux chose to do,
            // it must not have left a live pane nobody can see.
            if is_orphan(&harness, a)? {
                bail!("the mux reported a clean same-tab move yet orphaned pane {a}");
            }
            assert_no_overlap(&raw_panes(&harness)?, "after the clean same-tab move")?;
        }
    }

    // -- Founding anchor: production's real shape. Fresh mux state for a clean comparison: on the
    // orphaning generation `a` is an orphan (killable, as the spike proved) and on the newer one
    // it is an ordinary tab-mate — either way both go, so neither half sees the other's panes. --
    harness.cli(&["kill-pane", "--pane-id", &a.to_string()])?;
    harness.cli(&["kill-pane", "--pane-id", &b.to_string()])?;

    let sidebar = shell_pane(&harness, Placement::NewTab)?; // founds its own tab, like agentlemancer.
    let living = shell_pane(&harness, Placement::NewTab)?;
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &living.to_string(),
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
    ])?;
    let before = harness.pane(living)?;

    // Re-move `living` — already resident — anchored at `sidebar`, the tab's founding pane.
    harness.cli(&[
        "split-pane",
        "--move-pane-id",
        &living.to_string(),
        "--pane-id",
        &sidebar.to_string(),
        "--top-level",
        "--right",
    ])?;

    if is_orphan(&harness, living)? {
        bail!(
            "expected the founding-anchor shape to be a safe no-op, but `living` became an \
             orphan"
        );
    }
    let after = harness
        .pane(living)
        .map_err(|_| anyhow!("`living` vanished from `list` entirely"))?;
    if after.tab_id != before.tab_id {
        bail!("expected `living` to stay in the same tab, moved from {before:?} to {after:?}");
    }
    Ok(())
}

// ============================================================================================
// Q6 — REGRESSION: the fix, proven against production's own argv path
// ============================================================================================

/// **Q6 — the exact failing shape from `Q1b`, driven entirely through production's real
/// Resurrect and Call, must never overlap.**
///
/// Four consecutive `Placement::SplitRight` arrivals against one agentlemancer's own window, mixed
/// spawn (Resurrect) and move (Call) exactly as `Q1b`'s doc describes the user's original
/// report — but every arrival here goes through the *real* `agentlemancer` binary and its own `Enter`
/// (Resurrect) and `c` (Call) keys, never a hand-spelled `wezterm cli` invocation. `Q1b` proved
/// the raw mux still corrupts geometry on that shape; this proves agentlemancer no longer *emits* that
/// shape, because `WeztermCli::spawn`/`WeztermCli::move_pane` now resolve an explicit,
/// freshly-computed anchor (`WeztermCli::resolve_split_right_anchor`) before every `SplitRight`
/// call instead of leaving `wezterm` to resolve `$WEZTERM_PANE` implicitly.
///
/// Two Sessions are laid down `Dead` (`lay_down_dead_session`, `journeys.rs::j1`'s own fixture
/// shape) for the two Resurrects; two more are started live, each in its own tab away from
/// agentlemancer's (`journeys.rs::j5`'s own "Call fetches a pane from elsewhere" shape), for the two
/// Calls. All four are tracked up front so each has a Card. Every agent is a row under its
/// worktree (`ADR-0037`), ordered by displayed title (`ADR-0031`, R6), so each Resurrect selects
/// its Dead agent by the index its title has among those rows, read off the screen
/// (`agentlemancer_e2e::tree_rows`, then `Harness::select_tree_card`; EDITED Arc 18 slice 3: the
/// indexes were fixed, 0 and 1, while the two Done agents were listed in Needs you alone). The
/// two live ones settle Done and are attention rows in the Needs you section (`ADR-0035`),
/// ordered by oldest change, so each Call selects its row by the title read off the screen
/// (`Harness::select_attention_titled`), from wherever the previous arrival left the selection.
///
/// Each arrival is confirmed (the stub's resume invocation for a Resurrect, the pane's `tab_id`
/// for a Call) before the next key is sent, and the tab's geometry is checked after every one —
/// including, deliberately, after the third: the exact arrival `Q1b` reproduced the bug at.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn q6_four_mixed_arrivals_through_production_never_overlap() -> Result<()> {
    let harness = harness!();

    lay_down_dead_session(&harness, "regress-dead-a", "wake the crypt")?;
    lay_down_dead_session(&harness, "regress-dead-b", "light more candles")?;
    harness.track(&[
        "regress-dead-a",
        "regress-dead-b",
        "regress-live-a",
        "regress-live-b",
    ])?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    let sidebar_tab = harness.pane(sidebar)?.tab_id;

    let live_a = harness.start_fixture(Placement::NewTab, "regress-live-a")?;
    harness.send_line(live_a, "prompt first, started elsewhere")?;
    let live_b = harness.start_fixture(Placement::NewTab, "regress-live-b")?;
    harness.send_line(live_b, "prompt second, started elsewhere")?;
    for pane in [live_a, live_b] {
        if harness.pane(pane)?.tab_id == sidebar_tab {
            bail!("this regression needs both live Sessions starting in another tab");
        }
    }

    // The Dead pair as quiet rows under their worktree, the Done pair in the Needs you section.
    harness.wait_for_text(sidebar, "all four Cards to settle", |text| {
        quiet_row(text, CardState::Dead, "wake the crypt").is_some()
            && quiet_row(text, CardState::Dead, "light more candles").is_some()
            && section_row(text, NEEDS_YOU, CardState::Done, "first, started elsewhere").is_some()
            && section_row(
                text,
                NEEDS_YOU,
                CardState::Done,
                "second, started elsewhere",
            )
            .is_some()
    })?;

    // Arrival 1 — Resurrect (spawn), `regress-dead-a`. Triggered with `c`, the come-here
    // gesture: Enter is Jump and only Jump as of ADR-0005, and this investigation is about the
    // geometry an arrival leaves behind, not about which key produces one.
    let tree_index = |title: &str| -> Result<usize> {
        let screen = harness.text(sidebar)?;
        tree_rows(&screen)
            .iter()
            .position(|row| row.contains(title))
            .with_context(|| format!("no row titled {title:?} under the worktree:\n{screen}"))
    };
    harness.select_tree_card(sidebar, tree_index("wake the crypt")?)?;
    harness.send(sidebar, "c")?;
    harness.wait_for("arrival 1's resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume regress-dead-a")))
    })?;
    assert_no_overlap(&raw_panes(&harness)?, "after arrival 1 (Resurrect, spawn)")?;

    // Arrival 2 — Resurrect (spawn), `regress-dead-b`.
    harness.select_tree_card(sidebar, tree_index("light more candles")?)?;
    harness.send(sidebar, "c")?;
    harness.wait_for("arrival 2's resume invocation", |harness| {
        Ok(harness
            .stub_invocations()?
            .into_iter()
            .find(|line| line.contains("args=--resume regress-dead-b")))
    })?;
    assert_no_overlap(&raw_panes(&harness)?, "after arrival 2 (Resurrect, spawn)")?;

    // Arrival 3 — Call (move), `regress-live-a`'s attention row. The third `SplitRight` arrival
    // off agentlemancer's own window: exactly where `Q1b` found the pre-fix overlap.
    harness.select_attention_titled(sidebar, "first, started elsewhere")?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane(
        "regress-live-a's pane to arrive in agentlemancer's tab",
        |pane| pane.pane_id == live_a && pane.tab_id == sidebar_tab,
    )?;
    assert_no_overlap(
        &raw_panes(&harness)?,
        "after arrival 3 (Call, move) — the historically-broken arrival",
    )?;

    // Arrival 4 — Call (move), `regress-live-b`'s attention row.
    harness.select_attention_titled(sidebar, "second, started elsewhere")?;
    harness.send(sidebar, "c")?;
    harness.wait_for_pane(
        "regress-live-b's pane to arrive in agentlemancer's tab",
        |pane| pane.pane_id == live_b && pane.tab_id == sidebar_tab,
    )?;
    assert_no_overlap(&raw_panes(&harness)?, "after arrival 4 (Call, move)")?;

    Ok(())
}
