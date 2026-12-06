//! J14 — A1's proof through a **running** agentlemancer (`ADR-0022`, D7/D8).
//!
//! `crates/agentlemancer-ui/tests/finder_raised_gone_folder.rs` proves `raised_folder_facts` and
//! `Enrichment` compose correctly, but it performs that composition itself — calling the same
//! functions `run.rs` calls, in the same order it calls them. D7 names exactly the hole that
//! leaves open: a test built that way still passes if `run.rs`'s own wiring (the
//! `Enrichment::replace_raised` call in `run::Shell::install_snapshot`) is deleted, because
//! nothing forces the *production* tick loop to run at all. D8 is why this journey exists rather
//! than a second unit test: `crates/agentlemancer` is a `[lib]` whose module tree is private
//! behind one entry point (`real_main`), so `run.rs` can be reached by nothing in this workspace
//! except the **built binary** — which is what every `#[ignore]`d journey in this crate drives.
//!
//! This journey is deliberately not red on arrival: `run.rs`'s wiring already exists in this tree
//! (run 1 implemented it for real, not as a `todo!()`), so passing here is expected. Its contract
//! is the one D7 asks for — "does this go red if the production call is deleted?" — verified by
//! hand during design (`ADR-0022` records the experiment: the wiring removed, this journey run,
//! the observed failure quoted, the wiring restored) rather than by the test itself, which cannot
//! delete production code as part of running.
//!
//! Built on the same seam Arc 3 built for J12/J13 (`ADR-0021`): [`GitFixture`] for a real
//! repository and linked worktree, [`Playground::spawn_agent_in`] to seed a Session at a chosen
//! folder. Unlike J12/J13, this journey never drives agentlemancer's own archive path — the worktree is
//! removed directly from disk (`std::fs::remove_dir_all`), the same "folder vanished out from
//! under a still-Raised Session" scenario A1 itself describes (external removal, a
//! stale NFS mount, a sibling tool's `rm -rf`), and distinct from Arc 2's Bury-triggered archive.
//!
//! ```text
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```

use std::ops::{Deref, DerefMut};

use agentlemancer_e2e::git_fixture::GitFixture;
use agentlemancer_e2e::playground::{Playground, StubHarness, UpOptions};
use agentlemancer_e2e::{finder_row, finder_table};
use anyhow::Result;

/// Runs `Playground::down` even when the journey panics mid-assertion — see
/// `git_archive.rs`'s own copy of this type for why `Playground` itself does not do this for its
/// caller (built to outlive the process that made it, for `gentle-qa`). Duplicated here rather than
/// shared, matching this crate's existing convention: every journey file that needs `Playground`
/// keeps its own small `AutoDown`/`playground!` pair rather than a shared test-only dependency.
struct AutoDown(Option<Playground>);

impl AutoDown {
    fn new(playground: Playground) -> Self {
        Self(Some(playground))
    }
}

impl Deref for AutoDown {
    type Target = Playground;

    fn deref(&self) -> &Playground {
        match &self.0 {
            Some(playground) => playground,
            None => unreachable!("AutoDown's Playground is only ever taken in Drop"),
        }
    }
}

impl DerefMut for AutoDown {
    fn deref_mut(&mut self) -> &mut Playground {
        match &mut self.0 {
            Some(playground) => playground,
            None => unreachable!("AutoDown's Playground is only ever taken in Drop"),
        }
    }
}

impl Drop for AutoDown {
    fn drop(&mut self) {
        if let Some(playground) = self.0.take() {
            let _ = playground.down();
        }
    }
}

/// The skip guard every journey in this crate opens with — see `git_archive.rs`'s own copy for
/// what `Playground::up_or_skip`'s `Ok(None)` means and how `AGENTLEMANCER_E2E_REQUIRE` turns it into
/// a failure instead.
macro_rules! playground {
    ($options:expr) => {
        match Playground::up_or_skip($options)? {
            Some(playground) => AutoDown::new(playground),
            None => return Ok(()),
        }
    };
}

/// Whether the **Finder overlay** is on screen — copied from `journeys.rs`'s own predicate
/// (its own doc explains why the key-line text is not a safe substitute): `draw_finder_title` is
/// the only line in agentlemancer that begins with `find`, and it is drawn in every Finder state.
fn finder_open(text: &str) -> bool {
    text.lines().any(|line| line.starts_with("find"))
}

/// Whether the Finder table row titled `title` carries the `no crypt` marker on its own line;
/// `None` while no such row is drawn — never the detail pane to its right.
fn marked(text: &str, title: &str) -> Option<bool> {
    let table = finder_table(text);
    finder_row(&table, title).map(|(_, line)| {
        line.contains(
            agentlemancer_core::lexicon::Phrase::FinderGoneFolder
                .display(agentlemancer_e2e::run_words()),
        )
    })
}

/// A1: a Raised Card whose folder is gone earns the Finder's `no crypt` marker (`Phrase::
/// FinderGoneFolder`, necromancer column — this journey runs the default lexicon), and does not
/// wear it while the folder still exists.
#[test]
#[ignore = "needs a real wezterm; run with --ignored"]
fn j14_a_raised_cards_gone_folder_earns_the_finder_marker_in_production() -> Result<()> {
    let mut playground = playground!(&UpOptions::default());

    let git_root = playground.work_dir().join("j14-git");
    let fixture = GitFixture::build(&git_root)?;

    let report = playground.spawn_agent_in(StubHarness::Claude, false, &fixture.worktree)?;
    // `spawn_agent_in`'s own contract: a live Claude Card's report names its title verbatim, so
    // the exact substring to look for on screen is read from the seam's own answer rather than
    // reconstructed by guessing the session counter this playground assigned.
    let title_marker = report
        .split("its Card is titled \"")
        .nth(1)
        .and_then(|rest| rest.strip_suffix('"'))
        .map_or_else(
            || panic!("spawn_agent_in's own report did not name a title:\n{report}"),
            str::to_owned,
        );

    let sidebar = playground.sidebar()?;

    playground.send_to_sidebar("f")?;
    playground.wait_for_text(
        sidebar,
        "the Finder open over the Catalog, this Raised row's folder still on disk and unmarked",
        |text| finder_open(text) && marked(text, &title_marker) == Some(false),
    )?;

    std::fs::remove_dir_all(&fixture.worktree)?;

    playground.wait_for_text(
        sidebar,
        "the same Raised row to earn the Finder's gone-folder marker, once the running tick loop \
         re-resolves its folder and finds it gone",
        |text| finder_open(text) && marked(text, &title_marker) == Some(true),
    )?;

    Ok(())
}
