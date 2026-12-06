//! The `Opencode` contract, against real `SQLite` databases and a real plugin directory.
//!
//! Local substitution rather than a mock (ARCHITECTURE.md "Dependency strategy"): every test
//! builds a database with the same `SQLite` the adapter reads, because the hostile input — a
//! reshaped table, a locked file, a file that is not a database at all — *is* what is under
//! test. The interface is the test surface: nothing here reaches past `Opencode`'s public API.
//!
//! Isolation (PRINCIPLES.md "Testing"): each test owns a fresh temp directory and every root is
//! injected, so no test can read the developer's real opencode database or write into their
//! real plugin directory. Nothing here waits on time — the lock test provokes a real
//! `SQLite` conflict rather than sleeping on one.
//!
//! **Owned by the opencode implementer.** `tests/claude_code.rs` is the other implementer's;
//! shared helpers belong in `src/lib.rs`, `src/hook.rs`, or `src/install.rs`, which are
//! finished and not to be edited here.

use agentlemancer_agents::hook;
use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::domain::{HarnessKind, SessionId, Timestamp};
use agentlemancer_core::ports::{
    Evidence, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan, IntegrationError,
    PlannedWrite, SignalSource,
};
use rusqlite::{Connection, params};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

// ---------------------------------------------------------------------------------------
// Helpers. `unwrap`/`expect` are lint-denied workspace-wide, so results are unpacked here.
// ---------------------------------------------------------------------------------------

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what} must succeed, got Err({error:?})"),
    }
}

fn failure<T: Debug, E>(result: Result<T, E>, what: &str) -> E {
    match result {
        Ok(value) => panic!("{what} must fail, got Ok({value:?})"),
        Err(error) => error,
    }
}

fn some<T>(value: Option<T>, what: &str) -> T {
    match value {
        Some(value) => value,
        None => panic!("{what} must be Some"),
    }
}

/// The `now` every test stamps its observation with; freshness arithmetic is `reconcile`'s, so
/// the value only has to be stable.
const NOW: Timestamp = Timestamp::new(1_754_400_000_000);

/// The `session` table as opencode shapes it (documented assumption, researched 2026-08;
/// `parent_id` confirmed 2026-08-11, `ADR-0012`).
const CREATE_SESSION_TABLE: &str = "CREATE TABLE session (\
     id TEXT PRIMARY KEY, \
     parent_id TEXT, \
     directory TEXT, \
     slug TEXT, \
     title TEXT, \
     time_created INTEGER, \
     time_updated INTEGER)";

/// The same table before opencode had `parent_id` — the shape the adapter must still read, with
/// no filter, rather than emptying the Catalog over a column that is not there.
const CREATE_SESSION_TABLE_WITHOUT_PARENT: &str = "CREATE TABLE session (\
     id TEXT PRIMARY KEY, \
     directory TEXT, \
     slug TEXT, \
     title TEXT, \
     time_created INTEGER, \
     time_updated INTEGER)";

/// One row of that table, as a test writes it.
struct Row {
    id: Option<&'static str>,
    directory: Option<&'static str>,
    title: Option<&'static str>,
    updated: Option<i64>,
}

impl Row {
    fn new(id: &'static str, directory: &'static str, title: &'static str) -> Self {
        Self {
            id: Some(id),
            directory: Some(directory),
            title: Some(title),
            updated: Some(1_754_399_000_000),
        }
    }
}

/// A temp tree holding an opencode data dir and a plugin dir, plus the two injected agentlemancer
/// roots.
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

    fn plugin_dir(&self) -> PathBuf {
        self.config_dir().join("plugins")
    }

    fn config_dir(&self) -> PathBuf {
        self.path().join("config/opencode")
    }

    fn tui_package_dir(&self) -> PathBuf {
        self.path()
            .join("data/agentlemancer/integrations/opencode-tui")
    }

    fn agentlemancer_bin(&self) -> PathBuf {
        self.path().join("bin/agentlemancer")
    }

    fn events_root(&self) -> PathBuf {
        self.path().join("data/events")
    }

    fn adapter(&self) -> Opencode {
        Opencode::new(
            self.data_dir(),
            self.plugin_dir(),
            self.config_dir(),
            self.tui_package_dir(),
            self.agentlemancer_bin(),
            self.events_root(),
        )
    }

    /// The argv the generated plugin spawns — built through the crate's own one-way-door
    /// owner, so the expectation cannot drift from the implementation.
    fn hook_argv(&self) -> Vec<String> {
        some(
            hook::argv(
                &self.agentlemancer_bin(),
                HarnessKind::Opencode,
                &self.events_root(),
            ),
            "a hook argv for UTF-8 temp paths",
        )
    }

    fn database_path(&self) -> PathBuf {
        self.adapter().database_path()
    }

    /// A database with the expected schema and the given rows.
    fn database(&self, rows: &[Row]) -> Connection {
        self.database_with_schema(CREATE_SESSION_TABLE, rows)
    }

    /// A database whose `session` table is created by `schema` — for the drifted-shape tests.
    fn database_with_schema(&self, schema: &str, rows: &[Row]) -> Connection {
        ok(
            std::fs::create_dir_all(self.data_dir()),
            "creating the data dir",
        );
        let connection = ok(
            Connection::open(self.database_path()),
            "creating a fixture database",
        );
        ok(connection.execute_batch(schema), "creating the schema");
        for row in rows {
            ok(
                connection.execute(
                    "INSERT INTO session (id, directory, title, time_updated) \
                     VALUES (?1, ?2, ?3, ?4)",
                    params![row.id, row.directory, row.title, row.updated],
                ),
                "inserting a fixture row",
            );
        }
        connection
    }

    fn write_plugin_dir_file(&self, name: &str, contents: &str) -> PathBuf {
        ok(
            std::fs::create_dir_all(self.plugin_dir()),
            "creating the plugin dir",
        );
        let path = self.plugin_dir().join(name);
        ok(std::fs::write(&path, contents), "writing a fixture file");
        path
    }

    fn read_plugin(&self) -> Option<String> {
        std::fs::read_to_string(self.adapter().plugin_path()).ok()
    }

    fn read_tui_manifest(&self) -> Option<String> {
        std::fs::read_to_string(self.adapter().tui_manifest_path()).ok()
    }

    fn read_tui_entry(&self) -> Option<String> {
        std::fs::read_to_string(self.adapter().tui_entry_path()).ok()
    }

    fn tui_config_path(&self) -> PathBuf {
        self.config_dir().join("tui.json")
    }

    fn tui_config_alt_path(&self) -> PathBuf {
        self.config_dir().join("tui.jsonc")
    }

    fn read_tui_config(&self) -> Option<String> {
        std::fs::read_to_string(self.tui_config_path()).ok()
    }

    fn write_config_dir_file(&self, name: &str, contents: &str) -> PathBuf {
        ok(
            std::fs::create_dir_all(self.config_dir()),
            "creating the config dir",
        );
        let path = self.config_dir().join(name);
        ok(std::fs::write(&path, contents), "writing a fixture file");
        path
    }
}

/// The one planned write in `plan` whose path is `path`, or `None` — a plan holds more than one
/// target since `ADR-0011`, so a caller that wants a specific target's write names it by path.
fn write_for<'a>(plan: &'a InstallPlan, path: &Path) -> Option<&'a PlannedWrite> {
    plan.writes.iter().find(|write| write.path == path)
}

fn listing<'a>(
    observation: &'a HarnessObservation,
    id: &str,
) -> Option<&'a agentlemancer_core::domain::SessionListing> {
    let wanted = SessionId::new(id.to_owned());
    observation
        .sessions
        .iter()
        .find(|listing| listing.id.session == wanted)
}

// ---------------------------------------------------------------------------------------
// observe: the Catalog
// ---------------------------------------------------------------------------------------

#[test]
fn every_session_row_becomes_a_listing_in_a_deterministic_order() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[
        Row::new("ses_b", "/Users/u/git/proj", "rewrite auth"),
        Row::new("ses_a", "/Users/u/git/other", "fix the parser"),
    ]);

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(observation.harness, HarnessKind::Opencode);
    assert_eq!(observation.at, NOW);
    assert_eq!(observation.reach, HarnessReach::Read);
    let ids: Vec<&str> = observation
        .sessions
        .iter()
        .map(|listing| listing.id.session.as_str())
        .collect();
    assert_eq!(
        ids,
        vec!["ses_a", "ses_b"],
        "ordered by id, so the listing does not shuffle between ticks"
    );
    let first = some(listing(&observation, "ses_a"), "the listing for ses_a");
    assert_eq!(first.id.harness, HarnessKind::Opencode);
    assert_eq!(first.folder, PathBuf::from("/Users/u/git/other"));
    assert_eq!(first.title, "fix the parser");
    assert!(
        !first.title_is_derived,
        "opencode's own title column is native — this adapter never derives one"
    );
    assert_eq!(first.last_active, Some(Timestamp::new(1_754_399_000_000)));
    assert!(observation.skipped.is_empty(), "{:?}", observation.skipped);
}

#[test]
fn a_row_with_no_title_lists_an_empty_one_rather_than_an_invented_one() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row {
        title: None,
        ..Row::new("ses_a", "/Users/u/git/proj", "")
    }]);

    let observation = sandbox.adapter().observe(NOW);

    let only = some(listing(&observation, "ses_a"), "the listing for ses_a");
    assert_eq!(
        only.title, "",
        "no folder name pressed into service: absence is recorded"
    );
}

#[test]
fn a_row_with_no_update_stamp_records_the_absence_instead_of_substituting_now() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row {
        updated: None,
        ..Row::new("ses_a", "/Users/u/git/proj", "t")
    }]);

    let observation = sandbox.adapter().observe(NOW);

    let only = some(listing(&observation, "ses_a"), "the listing for ses_a");
    assert_eq!(only.last_active, None);
    for signal in &observation.signals {
        assert_eq!(
            signal.observed_at, None,
            "a signal whose age is unknown must not be stamped with the tick's clock"
        );
    }
}

#[test]
fn each_listed_session_carries_a_session_store_touch_signal_and_claims_nothing_more() {
    // opencode's state lives in its running server, not in this table: a row can only ever
    // say the Session exists and was touched.
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row::new("ses_a", "/Users/u/git/proj", "t")]);

    let observation = sandbox.adapter().observe(NOW);

    match observation.signals.as_slice() {
        [signal] => {
            assert_eq!(signal.session, SessionId::new("ses_a".to_owned()));
            assert_eq!(signal.source, SignalSource::SessionStore);
            assert_eq!(signal.evidence, Evidence::Touched);
            assert_eq!(signal.observed_at, Some(Timestamp::new(1_754_399_000_000)));
        }
        other => panic!("expected exactly one signal, got {other:?}"),
    }
}

#[test]
fn a_row_that_cannot_be_resumed_or_grouped_is_skipped_not_fabricated() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[
        Row::new("ses_ok", "/Users/u/git/proj", "fine"),
        Row {
            id: None,
            ..Row::new("ignored", "/Users/u/git/proj", "no id")
        },
        Row {
            id: Some("ses_empty"),
            directory: None,
            ..Row::new("ses_empty", "/Users/u/git/proj", "no directory")
        },
    ]);

    let observation = sandbox.adapter().observe(NOW);

    assert!(listing(&observation, "ses_ok").is_some());
    assert_eq!(
        observation.sessions.len(),
        1,
        "an unresumable id and an ungroupable folder are not Sessions to show: {:?}",
        observation.sessions
    );
    assert_eq!(observation.skipped.len(), 2, "{:?}", observation.skipped);
    for skipped in &observation.skipped {
        assert_eq!(skipped.harness, HarnessKind::Opencode);
        assert_eq!(skipped.path, sandbox.database_path());
        assert!(
            !skipped.expected.is_empty(),
            "`skipped.expected` must not be empty"
        );
        assert!(
            !skipped.found.is_empty(),
            "`skipped.found` must not be empty"
        );
    }
}

// ---------------------------------------------------------------------------------------
// observe: hostile stores
// ---------------------------------------------------------------------------------------

#[test]
fn a_missing_database_is_absent_and_is_never_created() {
    let sandbox = Sandbox::new();

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(
        observation.reach,
        HarnessReach::Absent {
            path: sandbox.database_path(),
        }
    );
    assert!(
        observation.sessions.is_empty(),
        "expected `observation.sessions` to be empty, got {:?}",
        observation.sessions
    );
    assert!(
        !sandbox.database_path().exists(),
        "observe is read-only: opening must never bring a database into existence"
    );
}

#[test]
fn a_file_that_is_not_a_database_is_unreadable_not_empty() {
    let sandbox = Sandbox::new();
    ok(
        std::fs::create_dir_all(sandbox.data_dir()),
        "creating the data dir",
    );
    ok(
        std::fs::write(sandbox.database_path(), "not a database at all"),
        "writing a fixture file",
    );

    let observation = sandbox.adapter().observe(NOW);

    match observation.reach {
        HarnessReach::Unreadable {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, sandbox.database_path());
            assert!(!expected.is_empty(), "`expected` must not be empty");
            assert!(!found.is_empty(), "`found` must not be empty");
        }
        other => panic!("expected Unreadable, got {other:?}"),
    }
    assert!(
        observation.sessions.is_empty(),
        "an unreadable store must not be reported as a program with no Sessions"
    );
}

#[test]
fn a_database_without_the_session_table_is_unreadable() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database_with_schema("CREATE TABLE something_else (id TEXT)", &[]);

    let observation = sandbox.adapter().observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Unreadable { .. }),
        "{:?}",
        observation.reach
    );
}

#[test]
fn a_session_table_missing_a_required_column_is_unreadable_rather_than_partially_read() {
    // A Catalog built from a table whose shape we misunderstood is worse than no Catalog:
    // the whole store degrades, and the report names what was expected.
    let sandbox = Sandbox::new();
    let _db = sandbox.database_with_schema("CREATE TABLE session (id TEXT, slug TEXT)", &[]);

    let observation = sandbox.adapter().observe(NOW);

    match observation.reach {
        HarnessReach::Unreadable { expected, .. } => assert!(
            expected.contains("directory") || expected.contains("title"),
            "the report must name the column that was missing: {expected}"
        ),
        other => panic!("expected Unreadable, got {other:?}"),
    }
}

#[test]
fn a_session_table_without_the_optional_update_column_still_lists_its_sessions() {
    let sandbox = Sandbox::new();
    let connection = sandbox.database_with_schema(
        "CREATE TABLE session (id TEXT, directory TEXT, title TEXT)",
        &[],
    );
    ok(
        connection.execute(
            "INSERT INTO session (id, directory, title) VALUES ('ses_a', '/p', 't')",
            [],
        ),
        "inserting a row into the reduced table",
    );

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(observation.reach, HarnessReach::Read);
    let only = some(listing(&observation, "ses_a"), "the listing for ses_a");
    assert_eq!(
        only.last_active, None,
        "losing an optional timestamp must not cost the whole Catalog"
    );
}

#[test]
fn a_locked_database_is_unreadable_and_never_declares_the_sessions_gone() {
    let sandbox = Sandbox::new();
    let writer = sandbox.database(&[Row::new("ses_a", "/Users/u/git/proj", "t")]);
    // A real conflict, not a sleep: opencode holding an exclusive transaction open is exactly
    // the contention this must degrade honestly around.
    ok(
        writer.execute_batch("BEGIN EXCLUSIVE; INSERT INTO session (id) VALUES ('ses_b');"),
        "taking an exclusive lock",
    );

    let observation = sandbox.adapter().observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Unreadable { .. }),
        "a locked store says nothing about its Sessions: {:?}",
        observation.reach
    );
    assert!(
        observation.sessions.is_empty(),
        "expected `observation.sessions` to be empty, got {:?}",
        observation.sessions
    );
    ok(writer.execute_batch("ROLLBACK;"), "releasing the lock");
}

#[test]
fn observing_never_writes_to_the_database() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row::new("ses_a", "/Users/u/git/proj", "t")]);
    let before = ok(
        std::fs::read(sandbox.database_path()),
        "reading the fixture database",
    );

    let _ = sandbox.adapter().observe(NOW);

    assert_eq!(
        ok(
            std::fs::read(sandbox.database_path()),
            "re-reading the fixture database"
        ),
        before,
        "do no harm to the observed: not one byte of another program's database"
    );
}

// ---------------------------------------------------------------------------------------
// Integration: the server plugin, the TUI package, and tui.json — one plan (ADR-0011)
// ---------------------------------------------------------------------------------------

#[test]
fn planning_writes_nothing_and_shows_the_whole_plugin_it_would_write() {
    let sandbox = Sandbox::new();

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning a plugin install",
    );

    let write = some(
        write_for(&plan, &sandbox.adapter().plugin_path()),
        "the server plugin's own write",
    );
    assert_eq!(plan.harness, HarnessKind::Opencode);
    assert_eq!(write.before, None);
    assert_eq!(
        Some(write.after.as_str()),
        sandbox.adapter().plugin_source().as_deref(),
        "the plan holds the exact JavaScript, not a description of it"
    );
    assert_eq!(sandbox.read_plugin(), None, "planning wrote nothing");
    let after = write.after.clone();
    for argument in sandbox.hook_argv() {
        assert!(
            after.contains(&argument),
            "the plugin must spawn the injected reporter: {argument} missing"
        );
    }
}

#[test]
fn a_fresh_install_plans_all_three_targets_package_before_tui_json() {
    // ADR-0011's ordering invariant, pinned directly on the plan's own write order: the TUI
    // package tree (both files) must appear before tui.json, because `crate::install::apply`
    // performs pending writes in this exact order and "install writes what nothing points at
    // yet" is what keeps a partially-applied install from ever leaving tui.json naming a
    // missing or half-written package.
    let sandbox = Sandbox::new();
    let adapter = sandbox.adapter();

    let plan = ok(
        adapter.plan_integration_install(),
        "planning a fresh install",
    );

    let manifest_index = plan
        .writes
        .iter()
        .position(|write| write.path == adapter.tui_manifest_path());
    let entry_index = plan
        .writes
        .iter()
        .position(|write| write.path == adapter.tui_entry_path());
    let config_index = plan
        .writes
        .iter()
        .position(|write| write.path == sandbox.tui_config_path());

    let manifest_index = some(manifest_index, "the manifest must be planned");
    let entry_index = some(entry_index, "the entry file must be planned");
    let config_index = some(config_index, "the tui.json write must be planned");

    assert!(
        manifest_index < config_index && entry_index < config_index,
        "the whole package tree must precede tui.json: manifest={manifest_index} \
         entry={entry_index} tui.json={config_index}, writes={:?}",
        plan.writes.iter().map(|w| &w.path).collect::<Vec<_>>()
    );
    assert_eq!(
        plan.writes.len(),
        4,
        "a fresh install plans exactly four files across the three targets: {:?}",
        plan.writes.iter().map(|w| &w.path).collect::<Vec<_>>()
    );
}

#[test]
fn applying_writes_every_target_and_creates_every_directory() {
    let sandbox = Sandbox::new();
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");

    ok(sandbox.adapter().apply_integration(&plan), "applying");

    assert_eq!(
        sandbox.read_plugin(),
        Some(some(sandbox.adapter().plugin_source(), "the plugin source"))
    );
    assert_eq!(
        sandbox.read_tui_manifest(),
        Some(sandbox.adapter().tui_manifest_source())
    );
    assert_eq!(
        sandbox.read_tui_entry(),
        Some(some(
            sandbox.adapter().tui_entry_source(),
            "the tui entry source"
        ))
    );
    let config = some(sandbox.read_tui_config(), "tui.json must be created");
    let parsed: serde_json::Value = match serde_json::from_str(&config) {
        Ok(value) => value,
        Err(error) => panic!("tui.json must be strict JSON, got {error:?}: {config}"),
    };
    let package = some(
        sandbox.tui_package_dir().to_str().map(str::to_owned),
        "a UTF-8 package path",
    );
    let plugin_array = some(
        parsed.get("plugin").and_then(serde_json::Value::as_array),
        "the plugin key must be an array",
    );
    assert!(
        plugin_array
            .iter()
            .any(|entry| entry.as_str() == Some(package.as_str())),
        "tui.json must name this exact package: {config}"
    );
}

#[test]
fn an_already_installed_plugin_plans_no_writes() {
    let sandbox = Sandbox::new();
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");
    ok(sandbox.adapter().apply_integration(&plan), "applying");

    let again = ok(
        sandbox.adapter().plan_integration_install(),
        "planning an already-installed plugin",
    );

    assert!(again.is_already_installed(), "{:?}", again.writes);
}

// -- The tui.json merge --------------------------------------------------------------------

#[test]
fn tui_json_merge_preserves_the_users_own_settings_byte_faithfully() {
    let sandbox = Sandbox::new();
    sandbox.write_config_dir_file(
        "tui.json",
        "{\n  \"$schema\": \"https://opencode.ai/tui.json\",\n  \"theme\": \"opencode\",\n  \
         \"keybinds\": { \"app_exit\": \"ctrl+c\" }\n}\n",
    );

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning over a hand-maintained tui.json",
    );
    ok(sandbox.adapter().apply_integration(&plan), "applying");

    let config = some(sandbox.read_tui_config(), "tui.json must still exist");
    let parsed: serde_json::Value = match serde_json::from_str(&config) {
        Ok(value) => value,
        Err(error) => panic!("must still be strict JSON, got {error:?}: {config}"),
    };
    assert_eq!(
        parsed.get("theme").and_then(serde_json::Value::as_str),
        Some("opencode"),
        "the user's own theme must survive the merge: {config}"
    );
    assert_eq!(
        parsed
            .pointer("/keybinds/app_exit")
            .and_then(serde_json::Value::as_str),
        Some("ctrl+c"),
        "the user's own keybinds must survive the merge: {config}"
    );
    let package = some(
        sandbox.tui_package_dir().to_str().map(str::to_owned),
        "a UTF-8 package path",
    );
    let plugin_array = some(
        parsed.get("plugin").and_then(serde_json::Value::as_array),
        "the plugin key must be an array",
    );
    assert!(
        plugin_array
            .iter()
            .any(|entry| entry.as_str() == Some(package.as_str())),
        "agentlemancer's own package must be added alongside the user's settings: {config}"
    );
}

#[test]
fn tui_json_target_selection_prefers_an_already_existing_tui_jsonc() {
    // ADR-0011: "target selection mirrors opencode's own: first existing of tui.json/tui.jsonc,
    // else create tui.json". A user who already has a `.jsonc` file must not get a second,
    // competing `tui.json` created beside it.
    let sandbox = Sandbox::new();
    sandbox.write_config_dir_file("tui.jsonc", "{\n  \"theme\": \"mine\"\n}\n");

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning with only tui.jsonc present",
    );
    ok(sandbox.adapter().apply_integration(&plan), "applying");

    assert_eq!(
        sandbox.read_tui_config(),
        None,
        "tui.json must not be created when tui.jsonc already exists"
    );
    let jsonc = some(
        std::fs::read_to_string(sandbox.tui_config_alt_path()).ok(),
        "tui.jsonc must hold the merged content",
    );
    assert!(jsonc.contains("\"theme\": \"mine\""), "{jsonc}");
    assert!(jsonc.contains("plugin"), "{jsonc}");
}

#[test]
fn an_unparseable_tui_json_aborts_the_whole_install_untouched() {
    let sandbox = Sandbox::new();
    sandbox.write_config_dir_file("tui.json", "{ not json");

    let error = failure(
        sandbox.adapter().plan_integration_install(),
        "planning over an unparseable tui.json",
    );

    assert!(
        matches!(error, IntegrationError::ConfigUnparseable { .. }),
        "{error:?}"
    );
    assert_eq!(sandbox.read_tui_config(), Some("{ not json".to_owned()));
    assert_eq!(
        sandbox.read_plugin(),
        None,
        "nothing else was written either"
    );
    assert_eq!(sandbox.read_tui_manifest(), None);
    assert_eq!(sandbox.read_tui_entry(), None);
}

#[test]
fn a_non_array_plugin_key_in_tui_json_is_refused_rather_than_overwritten() {
    let sandbox = Sandbox::new();
    sandbox.write_config_dir_file("tui.json", "{ \"plugin\": \"not-an-array\" }\n");

    let error = failure(
        sandbox.adapter().plan_integration_install(),
        "planning over a tui.json whose plugin key is not an array",
    );

    match error {
        IntegrationError::ConfigUnexpected { path, .. } => {
            assert_eq!(path, sandbox.tui_config_path());
        }
        other => panic!("expected ConfigUnexpected, got {other:?}"),
    }
}

#[test]
fn a_foreign_file_at_the_tui_manifest_path_aborts_the_install_untouched() {
    let sandbox = Sandbox::new();
    ok(
        std::fs::create_dir_all(sandbox.tui_package_dir()),
        "creating the tui package dir",
    );
    let foreign_path = sandbox.tui_package_dir().join("package.json");
    ok(
        std::fs::write(&foreign_path, "{\"name\":\"someone-elses\"}\n"),
        "writing a stranger's manifest",
    );

    let error = failure(
        sandbox.adapter().plan_integration_install(),
        "planning over a foreign package.json",
    );

    match error {
        IntegrationError::ConfigUnexpected { path, .. } => assert_eq!(path, foreign_path),
        other => panic!("expected ConfigUnexpected, got {other:?}"),
    }
    assert_eq!(
        ok(std::fs::read_to_string(&foreign_path), "re-reading it"),
        "{\"name\":\"someone-elses\"}\n"
    );
    assert_eq!(sandbox.read_plugin(), None, "nothing was written at all");
    assert_eq!(sandbox.read_tui_config(), None);
}

#[test]
fn a_plugin_written_by_an_earlier_marker_version_is_still_agentlemancers_own() {
    // The generated-file marker carries a version that moves whenever the plugin's content
    // contract changes. Recognition must key on the version-*independent* prefix, or the day it
    // moves every installed plugin becomes a stranger's file: install would abort and uninstall
    // would strand it, in the field, on every machine.
    let sandbox = Sandbox::new();
    let older = "// agentlemancer-integration v1 — generated by \
                 `agentlemancer integration install opencode`.\n\
                 export const agentlemancer = async () => ({});\n";
    sandbox.write_plugin_dir_file("agentlemancer.js", older);

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning over a v1 plugin",
    );
    ok(sandbox.adapter().apply_integration(&plan), "applying");

    assert_eq!(
        sandbox.read_plugin(),
        Some(some(sandbox.adapter().plugin_source(), "the plugin source")),
        "an older agentlemancer's plugin is upgraded in place, not refused"
    );

    ok(sandbox.adapter().uninstall_integration(), "uninstalling");
    assert_eq!(sandbox.read_plugin(), None);
}

#[test]
fn a_v2_plugin_in_the_field_is_upgraded_in_place_and_then_uninstalls_cleanly() {
    // The upgrade path a long-installed field copy takes. `v2` is generation 2 as it is spelled
    // under the current name — the real four-field source, reporting only `permission.asked`
    // and `session.idle` — and `v3` added `session.created` to that allow-list; `v4` is the
    // rename. The upgrade-in-place mechanics are what is tested, not shipped bytes: install over
    // it must recognize it as agentlemancer's own through the version-independent marker prefix,
    // rewrite it whole, and leave a plugin that reports the new event; uninstall must still
    // take it away.
    let sandbox = Sandbox::new();
    let installed = some(sandbox.adapter().plugin_source(), "the plugin source");
    // These two substitutions are enough to stand in for a real v2 plugin, even though they
    // touch only the marker and the allow-list: recognition keys solely on the marker prefix
    // (version-independent), and install always rewrites the file whole rather than patching
    // it, so no other payload-body delta between a real v2 and this synthesized one could
    // change what this test observes.
    let v2 = installed
        .replacen(
            "agentlemancer-integration v4",
            "agentlemancer-integration v2",
            1,
        )
        .replacen(
            "new Set([\"session.created\",\"permission.asked\",\"session.idle\"])",
            "new Set([\"permission.asked\",\"session.idle\"])",
            1,
        );
    assert_ne!(v2, installed, "the fixture must differ from what v4 writes");
    assert!(
        v2.starts_with("// agentlemancer-integration v2"),
        "the stand-in carries the v2 marker: {v2}"
    );
    assert!(
        v2.contains("new Set([\"permission.asked\",\"session.idle\"])"),
        "a v2 plugin's allow-list held no start event — that is the whole bug being fixed: {v2}"
    );
    sandbox.write_plugin_dir_file("agentlemancer.js", &v2);

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning over a v2 plugin",
    );

    let write = some(
        write_for(&plan, &sandbox.adapter().plugin_path()),
        "the server plugin's own write",
    );
    assert_eq!(
        write.before,
        Some(v2),
        "the plan shows the v2 file it is replacing, not an absence"
    );
    assert_eq!(write.after, installed);

    ok(sandbox.adapter().apply_integration(&plan), "applying");

    let written = some(sandbox.read_plugin(), "the upgraded plugin");
    assert_eq!(written, installed, "rewritten whole, not merged");
    assert!(
        written.contains("agentlemancer-integration v4"),
        "the file on disk must say which contract produced it: {written}"
    );
    assert!(
        written.contains("new Set([\"session.created\",\"permission.asked\",\"session.idle\"])"),
        "and its allow-list must now hold the start event: {written}"
    );
    let entries: Vec<String> = ok(std::fs::read_dir(sandbox.plugin_dir()), "listing plugins")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        entries,
        vec!["agentlemancer.js".to_owned()],
        "no second plugin, no temp litter"
    );

    // And re-planning sees nothing left to do, so the upgrade is not offered twice.
    let again = ok(
        sandbox.adapter().plan_integration_install(),
        "re-planning after the upgrade",
    );
    assert!(again.is_already_installed(), "{:?}", again.writes);

    ok(sandbox.adapter().uninstall_integration(), "uninstalling");
    assert_eq!(sandbox.read_plugin(), None);
}

#[test]
fn a_plugin_from_an_older_agentlemancer_is_replaced_not_duplicated() {
    let sandbox = Sandbox::new();
    let mut older = some(sandbox.adapter().plugin_source(), "the plugin source");
    older.push_str("// an older agentlemancer wrote this\n");
    sandbox.write_plugin_dir_file("agentlemancer.js", &older);

    let plan = ok(
        sandbox.adapter().plan_integration_install(),
        "planning over an older plugin",
    );
    ok(sandbox.adapter().apply_integration(&plan), "applying");

    assert_eq!(
        sandbox.read_plugin(),
        Some(some(sandbox.adapter().plugin_source(), "the plugin source"))
    );
    let entries: Vec<String> = ok(std::fs::read_dir(sandbox.plugin_dir()), "listing plugins")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["agentlemancer.js".to_owned()]);
}

#[test]
fn a_foreign_file_at_the_plugin_path_aborts_the_install_untouched() {
    let sandbox = Sandbox::new();
    let foreign = "export const mine = async () => ({});\n";
    sandbox.write_plugin_dir_file("agentlemancer.js", foreign);

    let error = failure(
        sandbox.adapter().plan_integration_install(),
        "planning over somebody else's plugin",
    );

    match error {
        IntegrationError::ConfigUnexpected {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, sandbox.adapter().plugin_path());
            assert!(!expected.is_empty(), "`expected` must not be empty");
            assert!(!found.is_empty(), "`found` must not be empty");
        }
        other => panic!("expected ConfigUnexpected, got {other:?}"),
    }
    assert_eq!(sandbox.read_plugin(), Some(foreign.to_owned()));
}

#[test]
fn a_plugin_edited_between_plan_and_apply_aborts_untouched() {
    let sandbox = Sandbox::new();
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");
    let mut content = some(sandbox.adapter().plugin_source(), "the plugin source");
    content.push_str("// touched after the plan was shown\n");
    sandbox.write_plugin_dir_file("agentlemancer.js", &content);

    let error = failure(
        sandbox.adapter().apply_integration(&plan),
        "applying a plan the file drifted from",
    );

    assert!(
        matches!(error, IntegrationError::PlanStale { .. }),
        "{error:?}"
    );
    assert_eq!(sandbox.read_plugin(), Some(content));
}

#[test]
fn uninstall_removes_every_generated_artifact_and_the_tui_json_entry() {
    let sandbox = Sandbox::new();
    let neighbour = sandbox.write_plugin_dir_file("someone-elses.js", "export const x = 1;\n");
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");
    ok(sandbox.adapter().apply_integration(&plan), "applying");
    assert!(
        sandbox.read_tui_config().is_some(),
        "tui.json must exist first"
    );

    ok(sandbox.adapter().uninstall_integration(), "uninstalling");

    assert_eq!(sandbox.read_plugin(), None);
    assert_eq!(sandbox.read_tui_manifest(), None);
    assert_eq!(sandbox.read_tui_entry(), None);
    assert!(neighbour.exists(), "another plugin must be left alone");

    // tui.json itself is left in place (module docs: only the entry is removed), and now names
    // no plugin at all, so its own `plugin` key is gone rather than an empty array.
    let config = some(sandbox.read_tui_config(), "tui.json must still exist");
    let parsed: serde_json::Value = match serde_json::from_str(&config) {
        Ok(value) => value,
        Err(error) => panic!("must still be strict JSON, got {error:?}: {config}"),
    };
    assert!(
        parsed.get("plugin").is_none(),
        "the emptied plugin array is removed, exactly like an emptied hooks object: {config}"
    );
}

#[test]
fn uninstalling_twice_and_uninstalling_nothing_both_succeed() {
    let sandbox = Sandbox::new();

    ok(
        sandbox.adapter().uninstall_integration(),
        "uninstalling an absent plugin",
    );
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");
    ok(sandbox.adapter().apply_integration(&plan), "applying");
    ok(sandbox.adapter().uninstall_integration(), "uninstalling");
    ok(
        sandbox.adapter().uninstall_integration(),
        "uninstalling again",
    );

    assert_eq!(sandbox.read_plugin(), None);
}

#[test]
fn a_tui_json_holding_no_agentlemancer_entry_is_never_rewritten_on_uninstall() {
    // The same idempotence `ClaudeCode::uninstall_integration`'s hook removal has: a file with
    // nothing of agentlemancer's in it is not even reformatted.
    let sandbox = Sandbox::new();
    let untouched = "{\n  \"theme\": \"mine\"\n}\n";
    sandbox.write_config_dir_file("tui.json", untouched);

    ok(
        sandbox.adapter().uninstall_integration(),
        "uninstalling with nothing of agentlemancer's installed",
    );

    assert_eq!(
        sandbox.read_tui_config(),
        Some(untouched.to_owned()),
        "byte-for-byte unchanged — not even reformatted"
    );
}

#[test]
fn uninstall_stops_at_an_unparseable_tui_json_and_removes_nothing() {
    // ADR-0011's ordering invariant read in reverse: "tui.json is removed before the package
    // tree". If the config edit cannot even be attempted safely, the package must not be
    // removed either — the dangerous state (a config that might still name a now-missing
    // package) is unreachable by construction only if this holds.
    let sandbox = Sandbox::new();
    let plan = ok(sandbox.adapter().plan_integration_install(), "planning");
    ok(sandbox.adapter().apply_integration(&plan), "applying");
    // Corrupt tui.json after the fact — the file the entry actually lives in.
    ok(
        std::fs::write(sandbox.tui_config_path(), "{ not json"),
        "corrupting tui.json",
    );

    let error = failure(
        sandbox.adapter().uninstall_integration(),
        "uninstalling with an unparseable tui.json",
    );

    assert!(
        matches!(error, IntegrationError::ConfigUnparseable { .. }),
        "{error:?}"
    );
    assert!(
        sandbox.read_tui_manifest().is_some(),
        "the package must survive: nothing may point at a hole where it used to be"
    );
    assert!(sandbox.read_tui_entry().is_some());
    assert!(
        sandbox.read_plugin().is_some(),
        "the server plugin is untouched by a failure in the tui.json half"
    );
}

#[test]
fn uninstall_leaves_a_file_agentlemancer_did_not_generate_exactly_where_it_is() {
    let sandbox = Sandbox::new();
    let foreign = "export const mine = async () => ({});\n";
    sandbox.write_plugin_dir_file("agentlemancer.js", foreign);

    ok(
        sandbox.adapter().uninstall_integration(),
        "uninstalling with a stranger's file in the way",
    );

    assert_eq!(
        sandbox.read_plugin(),
        Some(foreign.to_owned()),
        "there is nothing of agentlemancer's to remove, and deleting this would be the harm"
    );
}

// ---------------------------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------------------------

#[test]
fn rename_is_refused_honestly_rather_than_reported_as_done() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row::new("ses_a", "/Users/u/git/proj", "old title")]);

    let error = failure(
        sandbox
            .adapter()
            .rename_session(&SessionId::new("ses_a".to_owned()), "new title"),
        "renaming an opencode session natively",
    );

    let message = error.to_string();
    assert!(message.contains("opencode"), "{message}");
    assert!(
        message.contains("alias"),
        "the user must learn the local alias still applies: {message}"
    );
    assert!(
        !message.contains("no native rename"),
        "opencode does have a native rename; agentlemancer just hasn't wired up the write-through \
         yet, and the message must not claim otherwise: {message}"
    );
}

#[test]
fn a_refused_rename_never_touches_the_database() {
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row::new("ses_a", "/Users/u/git/proj", "old title")]);
    let before = ok(
        std::fs::read(sandbox.database_path()),
        "reading the fixture database",
    );

    let _ = sandbox
        .adapter()
        .rename_session(&SessionId::new("ses_a".to_owned()), "new title");

    assert_eq!(
        ok(
            std::fs::read(sandbox.database_path()),
            "re-reading the fixture database"
        ),
        before
    );
}

// ---- The argv channel: this harness's own resume invocation, read back ------------------------
//
// `ADR-0002`'s 2026-08-09 addendum. opencode fires no plugin event on a resume and its store names
// no pid, so a process's own command line is the one place a resumed Session's identity survives —
// and it is another harness's surface, so every one of these pins a *refusal* as hard as it pins a
// recognition.

/// The parse under test, reached the way `agentlemancer::gather` reaches it: through the port trait,
/// never through the free function, so the wiring is part of what is asserted.
fn session_in_argv(args: &str) -> Option<SessionId> {
    Sandbox::new().adapter().session_in_argv(args)
}

#[test]
fn the_command_line_resume_argv_writes_is_read_back_as_the_same_session() {
    let session = SessionId::new("ses_01dc78c5".to_owned());
    let argv = Sandbox::new().adapter().resume_argv(&session).to_vec();

    assert_eq!(
        session_in_argv(&argv.join(" ")),
        Some(session),
        "the flag is spelled once, in the adapter that execs it, and read back by the same one"
    );
}

#[test]
fn a_real_process_line_with_an_absolute_program_path_still_names_its_session() {
    // What `ps` actually printed during the incident: argv[0] is whatever the shell resolved.
    assert_eq!(
        session_in_argv("/opt/homebrew/bin/opencode --session ses_01dc78c5"),
        Some(SessionId::new("ses_01dc78c5".to_owned()))
    );
}

#[test]
fn the_equals_spelling_a_user_might_type_is_recognized_exactly() {
    assert_eq!(
        session_in_argv("opencode --session=ses_01dc78c5"),
        Some(SessionId::new("ses_01dc78c5".to_owned()))
    );
}

#[test]
fn nothing_that_merely_mentions_a_session_is_ever_recognized() {
    // Positive recognition only: no substring search, no "the last argument that looks like an
    // id", no guessing from a shape the adapter does not know (Hyrum's Law — this is somebody
    // else's command line).
    for line in [
        "opencode",
        "opencode run --help",
        "opencode --sessions ses_01dc78c5",
        "opencode --session",
        "opencode --session=",
        "opencode --session --continue",
        "grep --color ses_01dc78c5 /var/log/x",
        "vim notes-about---session-ses_01dc78c5.md",
    ] {
        assert_eq!(
            session_in_argv(line),
            None,
            "must not recognize a Session in {line:?}"
        );
    }
}

#[test]
fn a_command_line_naming_two_sessions_names_none() {
    // Ambiguity mints nothing, the same discipline `core::reconcile` applies wherever a doubt
    // could aim something.
    assert_eq!(
        session_in_argv("opencode --session ses_a --session ses_b"),
        None
    );
}

#[test]
fn claude_code_declines_to_read_its_own_resume_flag_and_that_is_the_decision() {
    // `claude --resume <id>` does carry an id — of the *predecessor*, because a resumed Claude
    // Code Session forks a new one. Reading it would hand a live process's liveness to a Session
    // that ended (`ADR-0002`'s addendum, guard 4).
    let claude = agentlemancer_agents::claude_code::ClaudeCode::new(
        PathBuf::from("/nonexistent/claude-home"),
        PathBuf::from("/nonexistent/ag"),
        PathBuf::from("/nonexistent/events"),
    );
    let session = SessionId::new("11111111-2222-3333-4444-555555555555".to_owned());
    let argv = claude.resume_argv(&session).to_vec();

    assert_eq!(claude.session_in_argv(&argv.join(" ")), None);
}

// ---------------------------------------------------------------------------------------
// Subagent rows (`ADR-0012`, module assumption 4a)
// ---------------------------------------------------------------------------------------

/// Inserts a row carrying a `parent_id` — what opencode's task tool writes for a subagent run.
fn insert_subagent(connection: &Connection, id: &str, parent: &str, directory: &str) {
    ok(
        connection.execute(
            "INSERT INTO session (id, parent_id, directory, title, time_updated) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                parent,
                directory,
                "a subagent run",
                1_754_399_000_000_i64
            ],
        ),
        "inserting a subagent row",
    );
}

#[test]
fn a_task_tool_subagent_row_is_reported_as_a_non_session_and_never_listed() {
    // opencode stores subagent conversations in this same table, marked only by `parent_id`.
    // Its own picker, `--continue` and API all filter them out; without the filter agentlemancer mints
    // a Card for a conversation no human can resume. Leaving the row out is not enough either
    // (issue #1): the plugin forwards the subagent's own events from its parent's pane, so the id
    // must be named positively for `reconcile` to tell it from a root Session not yet written.
    let sandbox = Sandbox::new();
    let db = sandbox.database(&[
        Row::new("oc-real", "/home/u/proj", "the user's session"),
        // A fork is an independent root Session: no `parent_id`, its own Card.
        Row::new("oc-fork", "/home/u/proj", "the user's session (fork #1)"),
    ]);
    insert_subagent(&db, "oc-subagent-1", "oc-real", "/home/u/proj");
    insert_subagent(&db, "oc-subagent-2", "oc-real", "/home/u/proj");

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(observation.reach, HarnessReach::Read);
    let ids: Vec<&str> = observation
        .sessions
        .iter()
        .map(|listing| listing.id.session.as_str())
        .collect();
    assert_eq!(ids, ["oc-fork", "oc-real"]);
    let non_sessions: Vec<&str> = observation
        .non_sessions
        .iter()
        .map(SessionId::as_str)
        .collect();
    assert_eq!(non_sessions, ["oc-subagent-1", "oc-subagent-2"]);
    assert!(
        observation.skipped.is_empty(),
        "a subagent row is not a *failure* to read — it is a row that is not a Session: {:?}",
        observation.skipped
    );
    assert!(
        observation
            .signals
            .iter()
            .all(|signal| !signal.session.as_str().starts_with("oc-subagent")),
        "no signal may name a non-Session: {:?}",
        observation.signals
    );
}

#[test]
fn a_store_without_the_parent_column_lists_everything_it_always_did() {
    // The column is optional by contract. A schema that moved must degrade to yesterday's
    // behaviour, never to an empty Catalog (prime directive: do no harm to the observed).
    let sandbox = Sandbox::new();
    let _db = sandbox.database_with_schema(
        CREATE_SESSION_TABLE_WITHOUT_PARENT,
        &[
            Row::new("oc-1", "/home/u/proj", "one"),
            Row::new("oc-2", "/home/u/proj", "two"),
        ],
    );

    let observation = sandbox.adapter().observe(NOW);

    assert_eq!(observation.reach, HarnessReach::Read);
    assert_eq!(observation.sessions.len(), 2);
    assert!(
        observation.non_sessions.is_empty(),
        "without the column nothing can be classified, so nothing is: {:?}",
        observation.non_sessions
    );
}

#[test]
fn opencode_reports_no_lineage_at_all_and_says_so_positively() {
    // opencode's compaction is strictly in place: the summary is an appended message in the same
    // Session and the id never changes, so there is no Lineage to resolve (`ADR-0012`).
    let sandbox = Sandbox::new();
    let _db = sandbox.database(&[Row::new("oc-1", "/home/u/proj", "one")]);

    let observation = sandbox.adapter().observe(NOW);

    assert!(
        observation.lineage.is_empty(),
        "expected `observation.lineage` to be empty, got {:?}",
        observation.lineage
    );
}
