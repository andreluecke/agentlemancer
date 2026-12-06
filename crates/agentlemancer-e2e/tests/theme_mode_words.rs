//! **Regression: the words chosen by the config reach the rendered frame through `Shell::open`.**
//!
//! Wave B (`ADR-0015`) gave agentlemancer a **lexicon** — `UiState::words`, threaded through
//! `plan`'s renderings and every routed surface — but the one line that hands the configured
//! vocabulary to the running sidebar (`crate::run::Shell::open`) was never itself under test: every
//! unit test in `agentlemancer-ui`/`agentlemancer-core` builds a `UiState` and sets the vocabulary
//! directly, which cannot see a shell that forgot to. That gap was real — `Shell::open` did forget,
//! for one commit, and it was caught by review rather than by a test (`ADR-0015`'s "Caught late"
//! honest negative). This journey is the regression: a real agentlemancer, started against a real
//! private headless `WezTerm`, whose first rendered frame must already read in the configured
//! vocabulary — proving the wiring end to end rather than at the `UiState` seam alone.
//!
//! The vocabulary is chosen by `[theme] mode` (`ADR-0051`); `mode = "plain"` must reach the first
//! frame. The config is written verbatim — its spelling is the subject.
//!
//! Run with:
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test theme_mode_words -- --ignored --test-threads=1
//! ```

use agentlemancer_e2e::{Harness, Placement};
use anyhow::Result;

/// The skip guard every journey and spike in this crate opens with.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// `[theme] mode = "plain"`, written before `start_agentlemancer` (`Harness::write_config`'s own
/// contract: the config is read once at startup and never reloaded), must be the vocabulary the
/// very first frame renders — the empty-sidebar [`agentlemancer_core::lexicon::Phrase::EmptySidebar`]
/// reads "no sessions shown" in `Words::Plain`, against "no Raised Sessions" in the necromancer
/// words. No Session is raised or started here on purpose: the empty state is the one screen every
/// fresh sidebar reaches without a fixture, a hook, or a stub agent in the way, so this journey's
/// only variable is the config file.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn plain_theme_mode_words_reach_the_rendered_sidebar() -> Result<()> {
    let harness = harness!();
    harness.write_config_verbatim("[theme]\nmode = \"plain\"\n")?;

    let sidebar = harness.start_agentlemancer(Placement::NewTab)?;

    harness.wait_for_text(
        sidebar,
        "the plain-vocabulary empty sidebar (\"no sessions shown\", not \"no Raised Sessions\")",
        |text| text.contains("no sessions shown"),
    )?;

    Ok(())
}
