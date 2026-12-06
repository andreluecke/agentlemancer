//! **RP1 — `gentle raise <pane-id>`, wave 28's manual half of Raise, against a real pane.**
//!
//! `agentlemancer_core::pane_identity::session_in_pane` answers "who is in this pane, right now" from
//! one fresh tick and nothing remembered; `crate::raise` (in the `agentlemancer` binary) turns that
//! answer into at most one write. This journey drives the whole thing end to end: a real opencode
//! stub, resumed with `--session <id>` in a real pane, whose Catalog row this journey seeds ahead
//! of time (`ADR-0002`'s 2026-08-10 addendum: a resume touches nothing about that row, so seeding
//! it is standing in for the first message that would really have written it) — then `gentle raise`
//! against that pane, and against the two ways it must refuse instead.
//!
//! **Deliberately no sidebar is running for any of the byte-comparison assertions.** A live
//! agentlemancer polls and saves `state.json` on its own tick whenever `reconcile` finds anything
//! changed, entirely independently of what this journey's own `gentle raise` calls are doing to the
//! same file; racing that against "state.json is byte-identical after a refusal" would be a
//! coincidence, not a proof. The sidebar is started only at the very end, once every
//! byte-sensitive assertion is already behind us, to confirm the one thing only a sidebar can show:
//! that the Card `gentle raise` wrote is what the Finder actually renders.
//!
//! `#[ignore]`d for the reason every journey in this crate is — see `agentlemancer_e2e`'s module docs.
//! Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test raise_pane_identity -- --ignored --test-threads=1
//! ```

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_e2e::{Harness, Placement};
use agentlemancer_store::Store;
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

/// `gentle raise <pane>`'s own stdout on a refusal is never seen: a refusal is a non-zero exit, and
/// `Harness::run_agentlemancer` surfaces that as an `Err` carrying stderr. This unwraps that shape, so
/// every refusal assertion below reads the same way a success one does.
fn raise_refusal(harness: &Harness, pane: u64) -> Result<String> {
    match harness.run_agentlemancer(&["raise", &pane.to_string()]) {
        Ok(said) => bail!("`gentle raise {pane}` was expected to refuse, but succeeded: {said}"),
        Err(error) => Ok(error.to_string()),
    }
}

/// The exact `CardId` a real, seeded opencode Session resolves to — built once so every assertion
/// below names the same value rather than re-spelling it.
fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new(session.to_owned()),
    }
}

#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn rp1_raise_gives_a_card_to_what_a_pane_holds_and_refuses_everything_else() -> Result<()> {
    let harness = harness!();

    let session = "oc-raise-1";
    // Standing in for the first message that would really have written this row (ADR-0002's
    // 2026-08-10 addendum: `opencode --session <id>` touches nothing about it) — without it,
    // `session_in_pane`'s Catalog guard (ADR-0002 guard 2) refuses even a perfectly-named Session.
    harness.seed_opencode_catalog(session)?;

    let before = harness.state_bytes()?;

    // -- (a) a plain shell: no agent process in the pane at all. -----------------------------
    let shell_pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let refusal = raise_refusal(&harness, shell_pane)?;
    if !refusal.contains(&format!("no agent process in pane {shell_pane}")) {
        bail!("expected the no-agent-process refusal, got: {refusal}");
    }
    if harness.state_bytes()? != before {
        bail!("a refusal must never touch state.json (plain shell case)");
    }

    // -- (b) an opencode stub with no --session: Unnamed, naming both remedies. --------------
    let stub = harness.opencode_stub_bin().to_string_lossy().into_owned();
    let bare_pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &[&stub])?;
    harness.wait_for_text(bare_pane, "the bare opencode stub to be ready", |text| {
        text.contains("opencode fixture ready")
    })?;
    let refusal = raise_refusal(&harness, bare_pane)?;
    if !refusal.contains(&format!(
        "has not named its {}",
        agentlemancer_core::lexicon::Term::Session.display(harness.words())
    )) || !refusal.contains("--session")
    {
        bail!("expected the Unnamed refusal naming the remedy, got: {refusal}");
    }
    if !refusal.contains(&format!("pane {bare_pane}")) {
        bail!("the refusal must name the pane the user pointed at: {refusal}");
    }
    if harness.state_bytes()? != before {
        bail!("a refusal must never touch state.json (unnamed opencode case)");
    }

    // -- the success case: resumed with --session <id>, whose Catalog row was seeded above. --
    let resumed_pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[&stub, "--session", session],
    )?;
    harness.wait_for_text(
        resumed_pane,
        "the resumed opencode stub to be ready",
        |text| text.contains("opencode fixture ready"),
    )?;

    let said = harness.run_agentlemancer(&["raise", &resumed_pane.to_string()])?;
    if !said.contains(&format!("pane {resumed_pane}"))
        || !said.contains(&format!(
            "opencode {} oc-raise-1",
            agentlemancer_core::lexicon::Term::Session.display(harness.words())
        ))
        || !said.contains(agentlemancer_e2e::per_words("raised it", "showed it"))
    {
        bail!(
            "the CLI's one-line report must name the pane, the Session, and confirm the write, got: {said}"
        );
    }

    let after_raise = harness.state_bytes()?;
    if after_raise == before {
        bail!("state.json must have changed once the Card was added");
    }
    let store = Store::open(harness.data_dir())?;
    let tracked_after_raise = store.load()?;
    if !tracked_after_raise.tracked().contains(&card(session)) {
        bail!("the Session raised must have a Card in the tracked set");
    }
    if tracked_after_raise.tracked().len() != 1 {
        bail!(
            "exactly one Card must exist after the one successful raise, found {}",
            tracked_after_raise.tracked().len()
        );
    }

    // -- (c) raising the same, now-Raised pane again: AlreadyRaised, exit 0, nothing added. --
    let said_again = harness.run_agentlemancer(&["raise", &resumed_pane.to_string()])?;
    if !said_again.contains(agentlemancer_e2e::per_words(
        "already has a Card",
        "already has a row",
    )) {
        bail!("the second raise must report AlreadyRaised, got: {said_again}");
    }
    let after_second_raise = harness.state_bytes()?;
    if after_second_raise != after_raise {
        bail!("AlreadyRaised must add nothing — state.json must stay byte-identical");
    }

    // -- Only now: a sidebar, to confirm what was written is what the Finder actually shows. --
    // A Card's own row never prints the raw session id (`agentlemancer_ui::theme`'s `oc` harness
    // symbol is what stands in for it) — it prints the Catalog's own title, which is exactly
    // what `Harness::seed_opencode_catalog` wrote, so that is what this looks for.
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;
    harness.wait_for_text(
        sidebar,
        "the raised Card to appear in the sidebar",
        |text| text.contains("a raise fixture session"),
    )?;

    Ok(())
}
