//! **J9 — the dialog nobody reported** (`ADR-0013`): a live Claude Code Session with no
//! Integration at all puts a permission dialog on its own screen, and the sidebar says `Waiting`
//! because it *looked*.
//!
//! Every other signal family is deliberately absent here. The stub emits `SessionStart` (which
//! bears no state at all) and then nothing ever again: no `PermissionRequest`, no
//! `UserPromptSubmit`, no status file. That is exactly the world of a Session started before the
//! Integration was installed, or by a user who never installed one — the Card is honestly
//! `Unknown`, and the one place the truth is written is the pane itself.
//!
//! The journey drives the whole wave end to end through the real binary: the cost-bounded probe in
//! `agentlemancer::run`, the real `wezterm cli get-text`, `agentlemancer_core::screen`'s recognizer over the
//! real captured bytes, and `reconcile`'s Rule Sc. Then it takes the dialog away again and pins
//! the other half of the contract: **absence proves nothing**, so the Card falls back to `Unknown`
//! rather than keeping a `Waiting` whose only evidence has gone.
//!
//! `#[ignore]`d like every journey. Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test screen_corroboration -- --ignored --test-threads=1
//! ```

use std::path::PathBuf;

use agentlemancer_core::domain::CardState;
use agentlemancer_e2e::{Harness, Placement, agent_row, attention_reason, quiet_count};
use anyhow::{Result, bail};

/// The skip guard every journey opens with.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The empirical basis, compiled in from the capture itself — never read from a repo path at run
/// time, and never copied into a second file that could drift from it. The same `include_str!`
/// `agentlemancer_core::screen`'s own tests use.
const CAPTURE: &str =
    include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

/// The question the recognizer requires, and the two optional anchors — spelled out here rather
/// than imported, because `agentlemancer-e2e` asserts against the *rendered world*: it takes no
/// expectation from `agentlemancer-core`'s recognizer (only `CardState`, to name the glyph it reads).
const QUESTION: &str = "Do you want to proceed?";
const APPROVAL: &str = "This command requires approval";

/// The evidence the Card names for a screen-corroborated Waiting, as the agent's info overlay
/// (`I`, `agentlemancer_ui::render::cockpit`'s `card_info_lines`) spells it: the reason fact for
/// `StateReason::ScreenCorroborated`. Asserted as one string rather than as the bare word so the
/// assertion cannot be satisfied by a stray match — the fixture path contains "screen", and an
/// assertion a stray match could satisfy would pass with the whole wave deleted.
const REASON_SCREEN: &str = "reason: screen";

/// The word the Waiting row's reason column draws for this dialog in M: the screen rule's own
/// cause word (`bash_permission_prompt` in `crates/agentlemancer/src/rules/claude.toml`).
const RULE_WORD: &str = "permission";

/// The dialog itself, cut out of the capture: from the full-width rule that introduces it through
/// the key-hint footer that ends it.
///
/// **Trailing whitespace is dropped, and only that.** The capture's rows are right-padded to the
/// 179 columns the real pane had; `cat`ing them into this harness's much narrower pane would wrap
/// every single row into three and push the dialog off the top of the screen before agentlemancer could
/// read it. The bytes that matter are untouched, and the padded form is fed verbatim to the
/// recognizer by `agentlemancer_core::screen`'s own tests — this fixture is about the *pane*, not about
/// the match rule.
fn captured_dialog() -> String {
    let body: Vec<&str> = CAPTURE.lines().collect();
    let start = body
        .iter()
        .position(|line| line.trim_start().starts_with('─'))
        .unwrap_or(0);
    let end = body
        .iter()
        .position(|line| line.trim().starts_with("Esc to cancel"))
        .unwrap_or(body.len() - 1);
    let mut cut: Vec<String> = body[start..=end]
        .iter()
        .map(|line| line.trim_end().to_owned())
        .collect();
    cut.push(String::new());
    cut.join("\n")
}

/// Writes the dialog into this harness's own temp work dir and answers with its path.
fn dialog_fixture(harness: &Harness) -> Result<PathBuf> {
    let path = harness.work_dir().join("permission-dialog.txt");
    std::fs::write(&path, captured_dialog())?;
    Ok(path)
}

/// Whether `screen` draws an agent as Waiting anywhere: in Needs you, or (never, by the grammar —
/// checked so a misplaced one cannot pass) as a quiet row under its worktree.
fn any_waiting(screen: &str) -> bool {
    agent_row(screen, CardState::Waiting, "").is_some()
        || quiet_count(screen, CardState::Waiting) > 0
}

/// **J9 — the dialog nobody reported.**
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j9_a_permission_dialog_on_screen_is_waiting_and_taking_it_away_is_not() -> Result<()> {
    let harness = harness!();
    let dialog = dialog_fixture(&harness)?;

    // A live Session with a pane and no state-bearing signal anywhere: `SessionStart` is the only
    // event it will ever write.
    let agent = harness.start_fixture(Placement::NewTab, "screen-waiting")?;
    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    // This journey has exactly one agent, and the stub's transcript states no title — it is drawn
    // under its folder's name — so every row read below matches any title (`""`).
    let unknown = harness.wait_for_text(sidebar, "the Card to admit it does not know", |text| {
        agent_row(text, CardState::Unknown, "").is_some()
    })?;
    if any_waiting(&unknown) {
        bail!("nothing has asked for anything yet:\n{unknown}");
    }

    // The agent asks for permission — on its screen, and nowhere else.
    harness.send_line(agent, &format!("screen {}", dialog.display()))?;
    harness.wait_for_text(agent, "the permission dialog on the agent's pane", |text| {
        text.contains(QUESTION) && text.contains(APPROVAL)
    })?;

    // The row says Waiting in Needs you, with the screen rule's own cause word in its reason
    // column…
    harness.wait_for_text(
        sidebar,
        "the sidebar to read the dialog off the pane and say Waiting in Needs you",
        |text| {
            agent_row(text, CardState::Waiting, "")
                .and_then(attention_reason)
                .is_some_and(|reason| reason == RULE_WORD)
        },
    )?;
    // …and the reason is half the point: a summons the user can check by hand against that very
    // pane. The agent's facts name the screen as the claim's evidence.
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    harness.wait_for_info(
        sidebar,
        "the agent's facts to say Waiting by the screen",
        |text| text.contains("state: Waiting") && text.contains(REASON_SCREEN),
    )?;
    harness.send(sidebar, "\u{1b}")?;
    harness.wait_for_text(sidebar, "the info overlay to close", |text| {
        !text.contains(REASON_SCREEN) && agent_row(text, CardState::Waiting, "").is_some()
    })?;

    // And the other half of the contract: the dialog goes, and the Waiting goes with it, because
    // the corroboration was its only basis. Nothing is remembered, and nothing is sticky.
    harness.send_line(agent, "wipe")?;
    harness.wait_for_text(
        agent,
        "the agent's pane to show the dialog no longer",
        |text| text.contains("e2e: wiped") && !text.contains(QUESTION),
    )?;

    // The Card's own row is a quiet Unknown row under its worktree, no Waiting row is drawn
    // anywhere, and its facts no longer name the screen as evidence for anything.
    let after = harness.wait_for_text(sidebar, "the Card to go back to Unknown", |text| {
        agent_row(text, CardState::Unknown, "").is_some()
    })?;
    if any_waiting(&after) {
        bail!("a screen that says nothing must not leave a Waiting behind:\n{after}");
    }
    harness.select_only_card(sidebar)?;
    harness.send(sidebar, "I")?;
    let facts = harness.wait_for_info(sidebar, "the agent's facts to say Unknown", |text| {
        text.contains("state: Unknown")
    })?;
    if facts.contains(REASON_SCREEN) {
        bail!("a screen that says nothing must not stay the Card's evidence:\n{facts}");
    }
    Ok(())
}
