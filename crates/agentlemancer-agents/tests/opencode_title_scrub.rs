//! ADR-0022: a raw `ESC` in opencode's own `session.title` column never reaches a
//! `SessionListing.title` unscrubbed.
//!
//! R4's own correction: `claude_code.rs` already routes both its title-record and derived-prompt
//! paths through `scrub_title_text`; `opencode.rs` routes neither of its own — this is the gap,
//! proven directly against `Opencode`'s public `observe` contract with a hostile row, the same
//! way `tests/opencode.rs` (owned by the opencode implementer, not edited here) proves every
//! other fact about that contract.
//!
//! Self-contained rather than sharing `tests/opencode.rs`'s `Sandbox`/`Row`: Rust integration
//! test binaries do not share modules across files without a `tests/common/mod.rs` this crate
//! does not have, and that pre-existing file is not this arc's to add a module boundary to.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::domain::{HarnessKind, Timestamp, scrub_title_text};
use agentlemancer_core::ports::HarnessAdapter;
use rusqlite::{Connection, params};
use tempfile::TempDir;

/// `unwrap`/`expect` are lint-denied workspace-wide even in tests (see `tests/opencode.rs`'s own
/// `ok`/`some` helpers, which this mirrors rather than shares — see this file's own doc comment
/// for why it cannot import them).
fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what} must succeed, got Err({error:?})"),
    }
}

fn some<T>(value: Option<T>, what: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("{what} must be Some"),
    }
}

const NOW: Timestamp = Timestamp::new(1_754_400_000_000);

const CREATE_SESSION_TABLE: &str = "CREATE TABLE session (\
     id TEXT PRIMARY KEY, \
     parent_id TEXT, \
     directory TEXT, \
     slug TEXT, \
     title TEXT, \
     time_created INTEGER, \
     time_updated INTEGER)";

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Self {
            dir: ok(TempDir::new(), "creating a temp dir"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn data_dir(&self) -> PathBuf {
        self.path().join("share/opencode")
    }

    fn adapter(&self) -> Opencode {
        Opencode::new(
            self.data_dir(),
            self.path().join("config/opencode/plugins"),
            self.path().join("config/opencode"),
            self.path()
                .join("data/agentlemancer/integrations/opencode-tui"),
            self.path().join("bin/agentlemancer"),
            self.path().join("data/events"),
        )
    }

    fn database_with_hostile_title(&self, id: &str, directory: &str, title: &str) {
        ok(
            std::fs::create_dir_all(self.data_dir()),
            "creating the data dir",
        );
        let connection = ok(
            Connection::open(self.adapter().database_path()),
            "creating a fixture database",
        );
        ok(
            connection.execute_batch(CREATE_SESSION_TABLE),
            "creating the schema",
        );
        ok(
            connection.execute(
                "INSERT INTO session (id, directory, title, time_updated) VALUES (?1, ?2, ?3, ?4)",
                params![id, directory, title, 1_754_399_000_000_i64],
            ),
            "inserting a fixture row",
        );
    }
}

#[test]
fn a_raw_escape_in_opencodes_own_title_column_reaches_the_listing_scrubbed() {
    const HOSTILE_TITLE: &str = "renamed\u{1b}]0;pwned\u{07} pane";

    let sandbox = Sandbox::new();
    sandbox.database_with_hostile_title("ses_a", "/Users/u/git/proj", HOSTILE_TITLE);

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(observation.harness, HarnessKind::Opencode);
    let listing = some(
        observation
            .sessions
            .iter()
            .find(|listing| listing.id.session.as_str() == "ses_a"),
        "the fixture row must produce a listing",
    );

    // The exact scrubbed value, not merely "no control characters survived": a `bool`-shaped
    // check also passes if the implementation dropped the title entirely or substituted
    // unrelated safe text, neither of which is the fix (review finding R3 on the first design
    // round).
    let expected = some(
        scrub_title_text(HOSTILE_TITLE),
        "the hostile title must scrub to non-empty text, or this fixture proves nothing",
    );
    assert_eq!(
        listing.title, expected,
        "a title reaching a SessionListing must equal `scrub_title_text`'s own answer for the \
         raw column, not merely contain no control characters"
    );
}

/// The griller's own R5 ruling, opencode's half: a `title` column that is non-`NULL` but scrubs
/// to nothing (here, pure Unicode control bytes — `ESC`, `BEL`, backspace, form feed — with no
/// printable payload, unlike an OSC *sequence* whose digits and text are ordinary printable
/// characters once its `ESC`/`BEL` bytes are gone) must become the **already-modelled** empty
/// native title — the same `String::new()` `SessionListing::title` already carries for a `NULL`
/// column (this adapter's own doc, `<Opencode as HarnessAdapter>::observe`: "opencode storing no
/// title is an honest absence"), not a distinct blank-but-not-quite-absent case.
#[test]
fn an_opencode_title_that_scrubs_to_nothing_becomes_the_modelled_empty_title() {
    const ALL_CONTROL_TITLE: &str = "\u{1b}\u{07}\u{1b}\u{9d}\u{08}\u{0c}";
    assert_eq!(
        scrub_title_text(ALL_CONTROL_TITLE),
        None,
        "this fixture's title must scrub to nothing, or it is not testing the case it claims to"
    );

    let sandbox = Sandbox::new();
    sandbox.database_with_hostile_title("ses_b", "/Users/u/git/proj", ALL_CONTROL_TITLE);

    let observation = sandbox.adapter().observe(NOW);

    let listing = some(
        observation
            .sessions
            .iter()
            .find(|listing| listing.id.session.as_str() == "ses_b"),
        "the fixture row must produce a listing",
    );
    assert_eq!(
        listing.title,
        String::new(),
        "a title column that scrubs to nothing must read back exactly like a NULL column does — \
         the empty string, never a distinct value"
    );
}
