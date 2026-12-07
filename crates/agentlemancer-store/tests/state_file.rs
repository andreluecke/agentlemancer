//! The `agentlemancer-store` contract: the data-dir layout, the v1 `state.json` schema, and the
//! honesty guarantees around them. These tests are the specification — the interface is the
//! test surface (PRINCIPLES.md "Testing"), so nothing here reaches past `Store`'s public API,
//! and the on-disk schema is pinned only through fixture strings in and written bytes out
//! (the DTO is private on purpose).
//!
//! ONE-WAY DOOR (PRINCIPLES.md "Reversibility", "Hyrum's Law"): the JSON shape pinned below is
//! written by one agentlemancer and read by every later one. Renaming, retyping, or removing a v1
//! field must fail these tests; *adding* a field must not, because add-only is the whole
//! escape hatch. Changing a pinned expectation is a reviewed schema decision, not a test fix.
//!
//! Every test owns a fresh temp dir and never touches a real data dir; nothing waits on time.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use agentlemancer_core::domain::{
    CardId, ChamberId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_store::{IoAction, SCHEMA_VERSION, STATE_FILE_NAME, Store, StoreError};
use serde_json::{Value, json};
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

fn temp() -> TempDir {
    ok(TempDir::new(), "creating a temp dir")
}

fn store_at(data_dir: &Path) -> Store {
    ok(Store::open(data_dir.to_path_buf()), "Store::open")
}

fn plant(data_dir: &Path, contents: &str) {
    ok(
        std::fs::write(data_dir.join(STATE_FILE_NAME), contents),
        "planting a state file fixture",
    );
}

fn raw_bytes(data_dir: &Path) -> Vec<u8> {
    ok(
        std::fs::read(data_dir.join(STATE_FILE_NAME)),
        "reading the state file back",
    )
}

fn written_json(data_dir: &Path) -> Value {
    ok(
        serde_json::from_slice(&raw_bytes(data_dir)),
        "the written state file must be JSON",
    )
}

fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = ok(std::fs::read_dir(dir), "listing the data dir")
        .map(|entry| ok(entry, "a data dir entry").file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn card(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
        session: SessionId::new(session.to_owned()),
    }
}

fn group(path: &str) -> CryptId {
    CryptId::new(PathBuf::from(path))
}

/// Asserts a `Corrupt` error that names the file and says what was expected and found.
fn assert_corrupt(error: StoreError, state_file: &Path, found_hint: &str) {
    match error {
        StoreError::Corrupt {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, state_file, "Corrupt must carry the file it read");
            assert!(
                !expected.is_empty(),
                "Corrupt must say what was expected (Errors Are Written for Agents)"
            );
            assert!(
                found.contains(found_hint),
                "Corrupt.found must show the offending content: expected it to contain \
                 {found_hint:?}, got {found:?}"
            );
        }
        other => panic!("expected StoreError::Corrupt, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// The pinned v1 fixture. Card ids are objects and every collection is an array of entries,
// so an opaque session id containing a separator survives; group paths keep their order.
// ---------------------------------------------------------------------------------------

const PINNED_V1: &str = r#"{
  "v": 1,
  "tracked": [
    { "program": "claude-code", "session": "cc-1" },
    { "program": "opencode", "session": "oc/1 with space" }
  ],
  "buried": [
    { "program": "claude-code", "session": "cc-buried" },
    { "program": "opencode", "session": "oc-adopted" }
  ],
  "adopted": [
    { "program": "opencode", "session": "oc-adopted" }
  ],
  "aliases": [
    { "program": "claude-code", "session": "cc-1", "alias": "rewrite auth ✨" }
  ],
  "group_order": ["/home/u/zeta", "/home/u/alpha"],
  "collapsed": ["/home/u/alpha"],
  "card_order": [
    { "group": "/home/u/zeta", "cards": [{ "program": "claude-code", "session": "cc-1" }] },
    { "group": "/home/u/alpha", "cards": [
      { "program": "opencode", "session": "oc/1 with space" },
      { "program": "claude-code", "session": "cc-buried" }
    ] }
  ],
  "lineage_expanded": [
    { "program": "claude-code", "session": "cc-1" }
  ],
  "projects_added": ["/home/u/notes"],
  "projects_hidden": ["/home/u/old-thing", "/home/u/zeta"]
}"#;

/// Exactly what `PINNED_V1` means. All eight parts populated, and deliberately asymmetric so a
/// transposed mapping (tracked for buried, adopted for buried, group key for card list) cannot
/// pass — `adopted` is a strict, non-empty *subset* of `buried`, which is the shape that tells a
/// correct mapping from one that merely copies the whole set across.
fn pinned_state() -> TrackingState {
    let tracked = card(HarnessKind::ClaudeCode, "cc-1");
    let tracked_head = tracked.clone();
    let odd = card(HarnessKind::Opencode, "oc/1 with space");
    let buried = card(HarnessKind::ClaudeCode, "cc-buried");
    let adopted = card(HarnessKind::Opencode, "oc-adopted");
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([tracked.clone(), odd.clone()]),
        buried: BTreeSet::from([buried.clone(), adopted.clone()]),
        adopted: BTreeSet::from([adopted]),
        aliases: BTreeMap::from([(tracked.clone(), "rewrite auth ✨".to_owned())]),
        group_order: vec![group("/home/u/zeta"), group("/home/u/alpha")],
        collapsed: BTreeSet::from([group("/home/u/alpha")]),
        card_order: BTreeMap::from([
            (group("/home/u/zeta"), vec![tracked]),
            (group("/home/u/alpha"), vec![odd, buried]),
        ]),
        lineage_expanded: BTreeSet::from([tracked_head]),
        seen: std::collections::BTreeMap::new(),
        crypts_added: BTreeSet::from([group("/home/u/notes")]),
        crypts_hidden: BTreeSet::from([group("/home/u/old-thing"), group("/home/u/zeta")]),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

const EMPTY_V1_TEMPLATE: &str = r#"{"v": VERSION, "tracked": [], "buried": [], "aliases": [],
  "group_order": [], "collapsed": [], "card_order": []}"#;

fn v1_body_with_version(version: &str) -> String {
    EMPTY_V1_TEMPLATE.replace("VERSION", version)
}

/// A small state used where only "some non-default value" is needed.
fn small_state(session: &str, folder: &str) -> TrackingState {
    let only = card(HarnessKind::ClaudeCode, session);
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([only.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(only.clone(), format!("alias for {session}"))]),
        group_order: vec![group(folder)],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(group(folder), vec![only])]),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

// ---------------------------------------------------------------------------------------
// Data-dir layout and `open`
// ---------------------------------------------------------------------------------------

#[test]
fn the_state_file_sits_directly_under_the_injected_root() {
    // ONE-WAY DOOR: <data_dir>/state.json, and nothing about $HOME or XDG is resolved here.
    let dir = temp();
    let store = store_at(dir.path());

    assert_eq!(store.state_path(), dir.path().join(STATE_FILE_NAME));
    assert_eq!(STATE_FILE_NAME, "state.json");
    assert_eq!(
        store.state_path().parent(),
        Some(dir.path()),
        "the state file's parent is the injected data dir: the save temp file goes there too, \
         so the rename stays on one filesystem"
    );
}

#[test]
fn open_creates_a_missing_data_dir_and_reports_a_fresh_install() {
    let dir = temp();
    let data_dir = dir.path().join("nested").join("agentlemancer");
    let store = store_at(&data_dir);

    assert!(
        data_dir.is_dir(),
        "open must create the data dir it is given"
    );
    assert_eq!(
        ok(store.load(), "load on a fresh install"),
        TrackingState::default()
    );
    ok(store.save(&small_state("s1", "/home/u/p")), "first save");
    assert_eq!(entry_names(&data_dir), vec![STATE_FILE_NAME.to_owned()]);
}

/// The data dir names the user's projects and Sessions: a dir `open` creates (parents included)
/// is `0700`, and `state.json` is `0600` after every save, even over a file planted wider.
#[test]
fn a_created_data_dir_and_the_saved_state_file_are_private() {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = |path: &Path| ok(std::fs::metadata(path), "metadata").permissions().mode() & 0o777;
    let dir = temp();
    let parent = dir.path().join("nested");
    let data_dir = parent.join("agentlemancer");
    let store = store_at(&data_dir);
    assert_eq!(mode(&parent), 0o700);
    assert_eq!(mode(&data_dir), 0o700);

    plant(&data_dir, PINNED_V1);
    ok(
        std::fs::set_permissions(store.state_path(), std::fs::Permissions::from_mode(0o644)),
        "widening the planted file",
    );
    ok(store.save(&small_state("s1", "/home/u/p")), "save");
    assert_eq!(mode(store.state_path()), 0o600);
}

#[test]
fn open_is_idempotent_and_leaves_an_existing_state_file_alone() {
    let dir = temp();
    plant(dir.path(), PINNED_V1);
    let before = raw_bytes(dir.path());

    let first = store_at(dir.path());
    let second = store_at(dir.path());

    assert_eq!(first.state_path(), second.state_path());
    assert_eq!(
        raw_bytes(dir.path()),
        before,
        "open must not write anything"
    );
    assert_eq!(ok(second.load(), "load after re-open"), pinned_state());
}

#[test]
fn open_on_a_path_that_is_not_a_directory_is_a_retriable_io_error() {
    let dir = temp();
    let not_a_dir = dir.path().join("occupied");
    ok(std::fs::write(&not_a_dir, "i am a file"), "planting a file");

    let error = failure(Store::open(not_a_dir.clone()), "open on a file path");

    match error {
        StoreError::Io {
            path,
            action,
            source: _,
        } => {
            assert_eq!(path, not_a_dir);
            assert_eq!(action, IoAction::CreateDataDir);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }
}

#[test]
fn open_does_not_read_the_state_file_so_the_watcher_can_still_start() {
    // A corrupt file must not stop the shell from obtaining state_path and watching it;
    // the corruption surfaces from load, which is where it can be reported per attempt.
    let dir = temp();
    plant(dir.path(), "not json at all");

    let store = store_at(dir.path());

    assert_eq!(store.state_path(), dir.path().join(STATE_FILE_NAME));
    assert_corrupt(
        failure(store.load(), "load of a corrupt file"),
        store.state_path(),
        "not json",
    );
}

#[test]
fn a_store_is_shareable_across_the_shells_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Store>();
    assert_send_sync::<StoreError>();
}

// ---------------------------------------------------------------------------------------
// Round-trip: all six parts, identity, determinism
// ---------------------------------------------------------------------------------------

#[test]
fn a_round_trip_preserves_all_six_tracking_parts() {
    let dir = temp();
    let store = store_at(dir.path());
    let saved = pinned_state();

    ok(store.save(&saved), "save");
    let loaded = ok(store.load(), "load");

    // Part by part, so a mapping that drops or transposes one names itself in the failure.
    assert_eq!(loaded.tracked(), saved.tracked(), "tracked");
    assert_eq!(loaded.buried(), saved.buried(), "buried");
    assert_eq!(loaded.adopted(), saved.adopted(), "adopted");
    assert_eq!(loaded.aliases(), saved.aliases(), "aliases");
    assert_eq!(loaded.group_order(), saved.group_order(), "group_order");
    assert_eq!(loaded.collapsed(), saved.collapsed(), "collapsed");
    assert_eq!(loaded.card_order(), saved.card_order(), "card_order");
    assert_eq!(loaded, saved, "save then load is identity");
}

#[test]
fn a_round_trip_keeps_the_users_order_unsorted() {
    let dir = temp();
    let store = store_at(dir.path());
    // group_order is the user's stable creation order: zeta before alpha must survive, and
    // so must a per-Crypt card order that is not the Cards' own sort order.
    let saved = pinned_state();

    ok(store.save(&saved), "save");
    let loaded = ok(store.load(), "load");

    assert_eq!(
        loaded.group_order(),
        [group("/home/u/zeta"), group("/home/u/alpha")],
        "group_order must never be sorted"
    );
    assert_eq!(
        loaded.card_order().get(&group("/home/u/alpha")),
        Some(&vec![
            card(HarnessKind::Opencode, "oc/1 with space"),
            card(HarnessKind::ClaudeCode, "cc-buried"),
        ]),
        "a Group's card order must survive verbatim"
    );
}

#[test]
fn the_default_state_round_trips_as_itself() {
    let dir = temp();
    let store = store_at(dir.path());

    ok(store.save(&TrackingState::default()), "save of default");
    assert_eq!(ok(store.load(), "load"), TrackingState::default());
}

#[test]
fn the_last_save_wins() {
    let dir = temp();
    let store = store_at(dir.path());
    let second = small_state("second", "/home/u/second");

    ok(store.save(&small_state("first", "/home/u/first")), "save 1");
    ok(store.save(&second), "save 2");

    assert_eq!(ok(store.load(), "load"), second);
}

#[test]
fn saving_the_same_state_twice_writes_identical_bytes() {
    // The shell saves iff changed; a non-deterministic writer would churn the file and wake
    // every watcher for nothing.
    let dir = temp();
    let store = store_at(dir.path());
    let state = pinned_state();

    ok(store.save(&state), "first save");
    let first = raw_bytes(dir.path());
    ok(store.save(&state), "second save");
    assert_eq!(raw_bytes(dir.path()), first);

    let reloaded = ok(store.load(), "load");
    ok(store.save(&reloaded), "save of the reloaded state");
    assert_eq!(
        raw_bytes(dir.path()),
        first,
        "load then save must reproduce the same bytes"
    );
}

// ---------------------------------------------------------------------------------------
// The v1 schema, read side (one-way door)
// ---------------------------------------------------------------------------------------

#[test]
fn the_pinned_v1_fixture_loads_exactly() {
    // Renaming, retyping, or removing any v1 field breaks this test. Note the fixture lists
    // card_order groups in an order the domain does not sort by: read order is irrelevant.
    let dir = temp();
    plant(dir.path(), PINNED_V1);
    let store = store_at(dir.path());

    assert_eq!(ok(store.load(), "load of the pinned v1 fixture"), {
        pinned_state()
    });
}

#[test]
fn unknown_extra_fields_are_ignored_at_every_level() {
    // Add-only means a file written by a newer agentlemancer still loads here.
    let dir = temp();
    plant(
        dir.path(),
        r#"{
  "v": 1,
  "tracked": [{ "program": "claude-code", "session": "cc-1", "pinned_by_future_agentlemancer": 7 }],
  "buried": [],
  "aliases": [{ "program": "claude-code", "session": "cc-1", "alias": "a", "colour": "red" }],
  "group_order": ["/home/u/p"],
  "collapsed": [],
  "card_order": [{ "group": "/home/u/p", "cards": [], "sort_mode": "recency" }],
  "future_section": { "anything": [1, 2, 3] }
}"#,
    );
    let store = store_at(dir.path());

    let only = card(HarnessKind::ClaudeCode, "cc-1");
    let expected = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([only.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(only, "a".to_owned())]),
        group_order: vec![group("/home/u/p")],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(group("/home/u/p"), Vec::new())]),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    assert_eq!(ok(store.load(), "load with unknown fields"), expected);
}

#[test]
fn a_newer_schema_is_refused_with_both_versions_and_a_remedy() {
    let dir = temp();
    plant(dir.path(), &v1_body_with_version("2"));
    let store = store_at(dir.path());

    let error = failure(store.load(), "load of a v2 file");

    match error {
        StoreError::SchemaTooNew {
            path,
            found,
            supported,
        } => {
            assert_eq!(path, store.state_path());
            assert_eq!(found, 2);
            assert_eq!(supported, SCHEMA_VERSION);
            assert_eq!(SCHEMA_VERSION, 1, "this build writes and reads v1");
        }
        other => panic!("expected StoreError::SchemaTooNew, got {other:?}"),
    }
    assert_eq!(
        raw_bytes(dir.path()),
        v1_body_with_version("2").into_bytes(),
        "a refused file is left untouched"
    );
}

#[test]
fn the_version_is_read_before_the_body_so_a_real_v2_file_is_not_called_corrupt() {
    // A future version may restructure everything below "v"; classifying that as Corrupt
    // would send the user hunting for corruption instead of upgrading.
    let dir = temp();
    plant(dir.path(), r#"{"v": 2, "cards": {"totally": "different"}}"#);
    let store = store_at(dir.path());

    match failure(store.load(), "load of an alien v2 file") {
        StoreError::SchemaTooNew { found, .. } => assert_eq!(found, 2),
        other => panic!("expected StoreError::SchemaTooNew, got {other:?}"),
    }
}

#[test]
fn a_version_this_build_cannot_place_is_corrupt() {
    let dir = temp();
    let store = store_at(dir.path());

    for version in ["0", "-1", "\"1\"", "1.5", "4294967296", "null"] {
        plant(dir.path(), &v1_body_with_version(version));
        assert_corrupt(
            failure(store.load(), &format!("load with version {version}")),
            store.state_path(),
            "",
        );
    }

    plant(dir.path(), &v1_body_with_version("1"));
    assert_eq!(
        ok(store.load(), "load with version 1"),
        TrackingState::default(),
        "an explicitly empty v1 file is empty tracking data, not an error"
    );
}

#[test]
fn a_missing_or_renamed_v1_field_is_corrupt_never_a_partial_default() {
    // Defaulting an absent field is how a truncated file silently unburies Cards.
    let dir = temp();
    let store = store_at(dir.path());

    plant(dir.path(), r#"{"v": 1}"#);
    assert_corrupt(
        failure(store.load(), "load of {v:1}"),
        store.state_path(),
        "",
    );

    plant(
        dir.path(),
        &v1_body_with_version("1").replace("v\": 1", "V\": 1"),
    );
    assert_corrupt(
        failure(store.load(), "load with the version key renamed"),
        store.state_path(),
        "",
    );

    plant(
        dir.path(),
        &v1_body_with_version("1").replace("group_order", "groupOrder"),
    );
    assert_corrupt(
        failure(store.load(), "load with a camelCased field"),
        store.state_path(),
        "",
    );
}

#[test]
fn a_retyped_v1_field_is_corrupt() {
    let dir = temp();
    let store = store_at(dir.path());

    // Card collections are arrays of entry objects — never maps, never joined strings.
    for body in [
        r#"{"v":1,"tracked":{},"buried":[],"aliases":[],"group_order":[],"collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":["claude-code/cc-1"],"buried":[],"aliases":[],"group_order":[],"collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":[],"buried":[],"aliases":{"cc-1":"a"},"group_order":[],"collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":[],"buried":[],"aliases":[],"group_order":"/home/u/p","collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":[],"buried":[],"aliases":[],"group_order":[],"collapsed":[],"card_order":{"/home/u/p":[]}}"#,
    ] {
        plant(dir.path(), body);
        assert_corrupt(
            failure(store.load(), &format!("load of {body}")),
            store.state_path(),
            "",
        );
    }
}

#[test]
fn an_unrecognized_agent_program_is_corrupt_never_guessed_or_dropped() {
    // Dropping the entry would silently unbury a Card on the next save; guessing a harness
    // would attach the user's alias to the wrong Session. Refuse honestly instead.
    let dir = temp();
    let body = r#"{"v":1,"tracked":[{"program":"aider","session":"x"}],"buried":[],"aliases":[],
            "group_order":[],"collapsed":[],"card_order":[]}"#;
    plant(dir.path(), body);
    let store = store_at(dir.path());

    assert_corrupt(
        failure(store.load(), "load with an unknown program"),
        store.state_path(),
        "aider",
    );
    assert_eq!(
        raw_bytes(dir.path()),
        body.as_bytes(),
        "the file is left in place for a newer agentlemancer to read"
    );
}

#[test]
fn an_empty_session_id_is_corrupt() {
    // An empty id can never identify a Session; accepting one would put a phantom Card in the
    // sidebar (domain: an empty SessionId is never minted to stand in for an unread id).
    let dir = temp();
    plant(
        dir.path(),
        r#"{"v":1,"tracked":[{"program":"opencode","session":""}],"buried":[],"aliases":[],
            "group_order":[],"collapsed":[],"card_order":[]}"#,
    );
    let store = store_at(dir.path());

    assert_corrupt(
        failure(store.load(), "load with an empty session id"),
        store.state_path(),
        "",
    );
}

#[test]
fn the_same_identity_listed_twice_is_corrupt() {
    // Silently keeping "the last one" would pick one of two conflicting aliases; silently
    // deduplicating would hide a file that no agentlemancer could have written.
    let dir = temp();
    let store = store_at(dir.path());

    for body in [
        r#"{"v":1,"tracked":[{"program":"opencode","session":"dup"},
             {"program":"opencode","session":"dup"}],"buried":[],"aliases":[],
             "group_order":[],"collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":[],"buried":[],"aliases":[
             {"program":"opencode","session":"dup","alias":"one"},
             {"program":"opencode","session":"dup","alias":"two"}],
             "group_order":[],"collapsed":[],"card_order":[]}"#,
        r#"{"v":1,"tracked":[],"buried":[],"aliases":[],"group_order":[],"collapsed":[],
             "card_order":[{"group":"/home/u/p","cards":[]},{"group":"/home/u/p","cards":[]}]}"#,
    ] {
        plant(dir.path(), body);
        assert_corrupt(
            failure(store.load(), "load with a duplicated identity"),
            store.state_path(),
            "dup",
        );
    }
}

#[test]
fn cross_field_contradictions_resolve_to_buried_at_load() {
    // An id recorded in both `tracked` and `buried` is folded into one `Standing` by
    // `TrackingState::from_parts` at load time, buried winning — the same precedence
    // `reconcile`'s own Rule T already gave such an id every tick (the core twin,
    // `reconcile.rs`'s `a_card_recorded_as_both_tracked_and_buried_resolves_to_buried_at_load`).
    // Cross-field tidying that is *not* this fold — an alias for an unknown Card, a
    // `card_order` entry for a vanished Crypt — is still reconcile's business, against the
    // tick's observations, never guessed at load time.
    let dir = temp();
    plant(
        dir.path(),
        r#"{
  "v": 1,
  "tracked": [{ "program": "opencode", "session": "both" }],
  "buried": [{ "program": "opencode", "session": "both" }],
  "aliases": [{ "program": "claude-code", "session": "untracked", "alias": "orphan" }],
  "group_order": [],
  "collapsed": ["/gone"],
  "card_order": [{ "group": "/gone", "cards": [{ "program": "opencode", "session": "both" }] }]
}"#,
    );
    let store = store_at(dir.path());

    let both = card(HarnessKind::Opencode, "both");
    let loaded = ok(store.load(), "load of a contradictory file");

    assert!(
        !loaded.tracked().contains(&both),
        "buried wins the contradiction"
    );
    assert!(loaded.buried().contains(&both));
    assert_eq!(
        loaded
            .aliases()
            .get(&card(HarnessKind::ClaudeCode, "untracked"))
            .map(String::as_str),
        Some("orphan")
    );
    assert!(loaded.collapsed().contains(&group("/gone")));
    assert_eq!(loaded.card_order().get(&group("/gone")), Some(&vec![both]));
    assert!(
        loaded.group_order().is_empty(),
        "an empty group_order is not backfilled from the other fields"
    );
}

// ---------------------------------------------------------------------------------------
// The v1 schema, write side (one-way door)
// ---------------------------------------------------------------------------------------

#[test]
fn the_written_file_pins_the_v1_card_collections() {
    let dir = temp();
    let store = store_at(dir.path());
    ok(store.save(&pinned_state()), "save");
    let written = written_json(dir.path());

    assert_eq!(
        written.get("v"),
        Some(&json!(1)),
        "the version is an integer named `v`"
    );
    assert_eq!(
        written.get("tracked"),
        Some(&json!([
            { "program": "claude-code", "session": "cc-1" },
            { "program": "opencode", "session": "oc/1 with space" }
        ])),
        "cards are program+session objects, in the domain's BTreeSet order"
    );
    assert_eq!(
        written.get("buried"),
        Some(&json!([
            { "program": "claude-code", "session": "cc-buried" },
            { "program": "opencode", "session": "oc-adopted" }
        ]))
    );
    assert_eq!(
        written.get("adopted"),
        Some(&json!([{ "program": "opencode", "session": "oc-adopted" }])),
        "burial provenance is a *subset* of `buried`, written as its own array of the same card \
         objects — a Card is buried iff it is in `buried`, exactly as before (ADR-0011)"
    );
    assert_eq!(
        written.get("aliases"),
        Some(&json!([
            { "program": "claude-code", "session": "cc-1", "alias": "rewrite auth ✨" }
        ])),
        "an alias entry is a card object plus `alias`, never a map keyed by a joined id"
    );
}

#[test]
fn a_file_written_before_adopted_existed_reads_every_burial_as_the_users_own() {
    // ONE-WAY DOOR, the compatibility direction (ADR-0011). Every `state.json` in the field was
    // written without this key, and the empty default it reads as is the *most conservative*
    // meaning there is: nothing here was buried by the first-start pass, so nothing here is ever
    // auto-Raised. It is also exactly what an agentlemancer that has never heard of the key already
    // does with a file that has one — the safe default and the old-reader behaviour are the same
    // rule, which is what makes the field add-only in substance and not merely in name.
    let dir = temp();
    let store = store_at(dir.path());
    let older = r#"{
      "v": 1,
      "tracked": [],
      "buried": [{ "program": "claude-code", "session": "cc-buried" }],
      "aliases": [],
      "group_order": [],
      "collapsed": [],
      "card_order": []
    }"#;
    ok(
        std::fs::write(store.state_path(), older),
        "writing a pre-adopted state file",
    );

    let loaded = ok(
        store.load(),
        "loading a file written before `adopted` existed",
    );

    assert!(
        loaded
            .buried()
            .contains(&card(HarnessKind::ClaudeCode, "cc-buried")),
        "the burial itself is unchanged — nothing about this key decides whether a Card is buried"
    );
    assert!(
        loaded.adopted().is_empty(),
        "and it carries no adoption provenance, so an explicit Raise is the only thing that \
         lifts it: reading an old burial as an adoption would silently reverse a real choice"
    );
}

#[test]
fn a_missing_adopted_key_is_the_one_v1_field_that_is_not_corrupt_when_absent() {
    // The rest of the schema is strict on purpose: a missing field is `Corrupt`, because "some
    // fields defaulted" is how a truncated file silently unburies Cards. This field is the single
    // exception, and it is safe in the one direction that matters — defaulting it can only ever
    // keep a Card buried, never unbury one.
    let dir = temp();
    let store = store_at(dir.path());
    ok(
        std::fs::write(store.state_path(), v1_body_with_version("1")),
        "writing a v1 body with no `adopted` key at all",
    );

    let loaded = ok(store.load(), "an absent `adopted` must not be Corrupt");

    assert_eq!(loaded, TrackingState::default());
}

#[test]
fn a_file_written_before_lineage_expanded_existed_reads_every_fold_as_collapsed() {
    // ONE-WAY DOOR, the compatibility direction (ADR-0012). The same rule `adopted` established:
    // the empty default is what an agentlemancer that has never heard of the key already does with a
    // file that has one, so the safe default and the old-reader behaviour coincide. The worst
    // that can happen is a fold the user had opened comes back closed — one keystroke away from
    // repaired, and it hides nothing that was not already folded, because `reconcile` Rule Ln
    // decides *what* folds and this key decides only whether the fold is open.
    let dir = temp();
    let store = store_at(dir.path());
    let older = r#"{
      "v": 1,
      "tracked": [{ "program": "claude-code", "session": "cc-head" }],
      "buried": [],
      "aliases": [],
      "group_order": [],
      "collapsed": [],
      "card_order": []
    }"#;
    ok(
        std::fs::write(store.state_path(), older),
        "writing a pre-lineage state file",
    );

    let loaded = ok(
        store.load(),
        "loading a file written before `lineage_expanded` existed",
    );

    assert!(
        loaded
            .tracked()
            .contains(&card(HarnessKind::ClaudeCode, "cc-head")),
        "the rest of the file is unaffected"
    );
    assert!(
        loaded.lineage_expanded().is_empty(),
        "an absent key means every fold is collapsed — the default a fold must have"
    );
}

#[test]
fn the_written_file_pins_the_v1_lineage_fold() {
    let dir = temp();
    let store = store_at(dir.path());
    ok(store.save(&pinned_state()), "save");
    let written = written_json(dir.path());

    assert_eq!(
        written["lineage_expanded"],
        serde_json::json!([{ "program": "claude-code", "session": "cc-1" }]),
        "the fold is written as card entries, the same shape every other card collection uses"
    );
}

#[test]
fn the_written_file_pins_the_v1_group_collections() {
    let dir = temp();
    let store = store_at(dir.path());
    ok(store.save(&pinned_state()), "save");
    let written = written_json(dir.path());

    assert_eq!(
        written.get("group_order"),
        Some(&json!(["/home/u/zeta", "/home/u/alpha"])),
        "group_order is written verbatim, never sorted"
    );
    assert_eq!(
        written.get("collapsed"),
        Some(&json!(["/home/u/alpha"])),
        "collapsed is a path array in BTreeSet order"
    );
    assert_eq!(
        written.get("card_order"),
        Some(&json!([
            { "group": "/home/u/alpha", "cards": [
                { "program": "opencode", "session": "oc/1 with space" },
                { "program": "claude-code", "session": "cc-buried" }
            ] },
            { "group": "/home/u/zeta", "cards": [
                { "program": "claude-code", "session": "cc-1" }
            ] }
        ])),
        "card_order entries are `group` + `cards`, keys in BTreeMap order, lists verbatim"
    );
}

#[test]
fn what_this_build_writes_is_what_it_reads() {
    // Belt and braces on the one-way door: the written bytes must parse as a v1 file by the
    // same rules the fixture tests pin, so writer and reader cannot drift apart.
    let dir = temp();
    let store = store_at(dir.path());
    ok(store.save(&pinned_state()), "save");

    let written = String::from_utf8(raw_bytes(dir.path()));
    let written = ok(written, "the state file must be UTF-8");
    let other = temp();
    plant(other.path(), &written);

    assert_eq!(
        ok(store_at(other.path()).load(), "load of the written bytes"),
        pinned_state()
    );
}

// ---------------------------------------------------------------------------------------
// Honesty: nothing is silently reset, nothing partial is ever visible
// ---------------------------------------------------------------------------------------

#[test]
fn a_missing_state_file_is_a_fresh_install() {
    let dir = temp();
    let store = store_at(dir.path());

    assert!(!store.state_path().exists());
    assert_eq!(ok(store.load(), "load"), TrackingState::default());
    assert!(
        !store.state_path().exists(),
        "load must not create the file it did not find"
    );
}

#[test]
fn an_empty_state_file_is_corrupt_not_a_fresh_install() {
    // A fresh install and a truncated file must never look alike.
    let dir = temp();
    let store = store_at(dir.path());

    for body in ["", "   \n\t", "{", "[]", "\"\"", "null", "17"] {
        plant(dir.path(), body);
        assert_corrupt(
            failure(store.load(), &format!("load of {body:?}")),
            store.state_path(),
            "",
        );
    }
}

#[test]
fn bytes_that_are_not_utf8_are_corrupt_and_terminal_not_io() {
    // Our own file holding non-UTF-8 bytes is a content fault, not a filesystem fault:
    // classifying it as Io would have the shell retry it forever.
    let dir = temp();
    ok(
        std::fs::write(dir.path().join(STATE_FILE_NAME), [b'{', 0xff, b'}']),
        "planting non-UTF-8 bytes",
    );
    let store = store_at(dir.path());

    let error = failure(store.load(), "load of non-UTF-8 bytes");
    assert!(!error.retriable(), "content faults are terminal");
    match error {
        StoreError::Corrupt { path, .. } => assert_eq!(path, store.state_path()),
        other => panic!("expected StoreError::Corrupt, got {other:?}"),
    }
}

#[test]
fn a_directory_where_the_state_file_belongs_is_an_io_error() {
    let dir = temp();
    ok(
        std::fs::create_dir(dir.path().join(STATE_FILE_NAME)),
        "planting a directory",
    );
    let store = store_at(dir.path());

    match failure(store.load(), "load of a directory") {
        StoreError::Io {
            path,
            action,
            source: _,
        } => {
            assert_eq!(path, store.state_path());
            assert_eq!(action, IoAction::ReadStateFile);
        }
        other => panic!("expected StoreError::Io, got {other:?}"),
    }
}

#[test]
fn a_corrupt_file_is_reported_and_never_overwritten() {
    // docs/acceptance/persistence.feature: "A corrupt state file is an error, never a silent
    // reset" — it must survive both the failed load and everything that follows it.
    let dir = temp();
    let garbage = "{ \"v\": 1, \"tracked\": [ truncated";
    plant(dir.path(), garbage);
    let store = store_at(dir.path());

    assert_corrupt(
        failure(store.load(), "first load"),
        store.state_path(),
        "truncated",
    );
    assert_eq!(raw_bytes(dir.path()), garbage.as_bytes());
    assert_corrupt(
        failure(store.load(), "second load"),
        store.state_path(),
        "truncated",
    );
    assert_eq!(
        entry_names(dir.path()),
        vec![STATE_FILE_NAME.to_owned()],
        "a failed load leaves no temp file behind either"
    );
}

#[test]
fn error_messages_carry_position_expected_found_and_a_remedy() {
    let path = PathBuf::from("/data/agentlemancer/state.json");

    let corrupt = StoreError::Corrupt {
        path: path.clone(),
        expected: "an object with a `v` field".to_owned(),
        found: "a JSON array".to_owned(),
    };
    let message = corrupt.to_string();
    assert!(
        message.contains("/data/agentlemancer/state.json"),
        "{message}"
    );
    assert!(message.contains("an object with a `v` field"), "{message}");
    assert!(message.contains("a JSON array"), "{message}");

    let too_new = StoreError::SchemaTooNew {
        path,
        found: 7,
        supported: SCHEMA_VERSION,
    };
    let message = too_new.to_string();
    assert!(message.contains('7'), "the found version: {message}");
    assert!(message.contains("upgrad"), "the remedy: {message}");
    assert!(
        message.contains(&SCHEMA_VERSION.to_string()),
        "the supported version: {message}"
    );
}

#[test]
fn io_is_retriable_and_content_faults_are_terminal() {
    let path = PathBuf::from("/data/agentlemancer/state.json");
    let io = StoreError::Io {
        path: path.clone(),
        action: IoAction::ReplaceStateFile,
        source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    };
    assert!(io.retriable(), "filesystem conditions change on their own");
    assert!(io.to_string().contains("replace the state file"), "{io}");

    for terminal in [
        StoreError::Corrupt {
            path: path.clone(),
            expected: "e".to_owned(),
            found: "f".to_owned(),
        },
        StoreError::SchemaTooNew {
            path: path.clone(),
            found: 2,
            supported: SCHEMA_VERSION,
        },
        StoreError::Unrepresentable {
            path,
            expected: "e".to_owned(),
            found: "f".to_owned(),
        },
    ] {
        assert!(!terminal.retriable(), "{terminal:?} must be terminal");
    }
}

// ---------------------------------------------------------------------------------------
// Atomicity of `save`
// ---------------------------------------------------------------------------------------

#[test]
fn a_successful_save_leaves_no_temp_file_behind() {
    let dir = temp();
    let store = store_at(dir.path());

    ok(store.save(&pinned_state()), "save");
    assert_eq!(entry_names(dir.path()), vec![STATE_FILE_NAME.to_owned()]);

    ok(store.save(&pinned_state()), "second save");
    assert_eq!(entry_names(dir.path()), vec![STATE_FILE_NAME.to_owned()]);
}

#[test]
fn leftover_files_in_the_data_dir_do_not_affect_a_load() {
    // A save interrupted by a crash can leave a temp file; the events dir belongs to
    // agentlemancer-event-log and shares the same root. Neither may influence what load returns.
    let dir = temp();
    plant(dir.path(), PINNED_V1);
    ok(
        std::fs::write(dir.path().join("state.json.tmp-stale"), "{ half"),
        "planting a stale temp file",
    );
    ok(
        std::fs::write(dir.path().join(".state.json.swp"), "junk"),
        "planting an editor swap file",
    );
    ok(
        std::fs::create_dir(dir.path().join("events")),
        "planting the event log's dir",
    );
    let store = store_at(dir.path());

    assert_eq!(ok(store.load(), "load"), pinned_state());
}

#[test]
fn loads_racing_saves_never_see_a_partial_file() {
    // The teeth of temp+rename: two writers hammer the same file while the main thread reads
    // it. Every read must yield a whole state — the fresh install, or one of the two saved
    // states — never a truncated or interleaved document. A writer using a fixed temp name
    // fails here too, because the other writer's bytes get renamed into place.
    let dir = temp();
    let store = Arc::new(store_at(dir.path()));
    let first = small_state("first", "/home/u/first");
    let second = pinned_state();
    let gate = Arc::new(Barrier::new(3));

    let mut writers = Vec::new();
    for state in [first.clone(), second.clone()] {
        let store = Arc::clone(&store);
        let gate = Arc::clone(&gate);
        writers.push(std::thread::spawn(move || {
            gate.wait();
            for _ in 0..64 {
                ok(store.save(&state), "concurrent save");
            }
        }));
    }

    gate.wait();
    let fresh = TrackingState::default();
    for _ in 0..256 {
        let loaded = ok(store.load(), "a load racing saves must never fail");
        assert!(
            loaded == fresh || loaded == first || loaded == second,
            "a load saw a state nobody saved: {loaded:?}"
        );
    }

    for writer in writers {
        ok(writer.join(), "a writer thread");
    }
    assert_eq!(entry_names(dir.path()), vec![STATE_FILE_NAME.to_owned()]);
}

#[cfg(unix)]
#[test]
fn a_save_that_cannot_be_represented_writes_nothing() {
    // A non-UTF-8 group path is the one value the schema cannot express. Serializing before
    // touching the file means the previous state survives instead of being replaced by a
    // lossy or half-written one.
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = temp();
    let store = store_at(dir.path());
    let good = pinned_state();
    ok(store.save(&good), "the good save");
    let before = raw_bytes(dir.path());

    let unrepresentable = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(OsStr::from_bytes(
            b"/home/u/\xff",
        )))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    let error = failure(store.save(&unrepresentable), "save of a non-UTF-8 path");
    match error {
        StoreError::Unrepresentable {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, store.state_path());
            assert!(!expected.is_empty(), "must say what can be represented");
            assert!(!found.is_empty(), "must show the offending value");
        }
        other => panic!("expected StoreError::Unrepresentable, got {other:?}"),
    }

    assert_eq!(raw_bytes(dir.path()), before, "the previous file is intact");
    assert_eq!(ok(store.load(), "load after the failed save"), good);
    assert_eq!(entry_names(dir.path()), vec![STATE_FILE_NAME.to_owned()]);
}

// ---------------------------------------------------------------------------------------
// Arc 14: the add-only `seen` field (criterion 19) and the restart arms (criterion 18)
// ---------------------------------------------------------------------------------------

/// `pinned_state` plus one seen mark per tracked Card — the shape the `seen` key pins.
fn seen_state(marks: &[(CardId, i64)]) -> TrackingState {
    let ids: BTreeSet<CardId> = marks.iter().map(|(id, _)| id.clone()).collect();
    TrackingState::from_parts(TrackingStateParts {
        tracked: ids,
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: marks
            .iter()
            .map(|(id, at)| (id.clone(), agentlemancer_core::domain::Timestamp::new(*at)))
            .collect(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

#[test]
fn a_seen_mark_round_trips_through_the_state_file() {
    let dir = temp();
    let store = store_at(dir.path());
    let id = card(HarnessKind::ClaudeCode, "cc-1");
    let state = seen_state(&[(id.clone(), 1_760_000_000_123)]);
    ok(store.save(&state), "save");
    let loaded = ok(store.load(), "load");
    assert_eq!(
        loaded.seen(&id),
        Some(agentlemancer_core::domain::Timestamp::new(
            1_760_000_000_123
        ))
    );
    assert_eq!(loaded, state);
}

#[test]
fn the_seen_key_is_written_as_an_add_only_array_of_program_session_at() {
    let dir = temp();
    let store = store_at(dir.path());
    let id = card(HarnessKind::Opencode, "oc/1 with space");
    ok(store.save(&seen_state(&[(id, 42)])), "save");
    let written = written_json(dir.path());
    assert_eq!(
        written["seen"],
        json!([{ "program": "opencode", "session": "oc/1 with space", "at": 42 }])
    );
    assert_eq!(
        written["v"],
        json!(SCHEMA_VERSION),
        "an add, never a version bump"
    );
}

#[test]
fn a_file_with_no_seen_key_loads_with_no_mark_which_reads_seen() {
    let dir = temp();
    plant(dir.path(), &v1_body_with_version("1"));
    let loaded = ok(store_at(dir.path()).load(), "load");
    assert!(loaded.seen_marks().is_empty());
    assert_eq!(loaded.seen(&card(HarnessKind::ClaudeCode, "cc-1")), None);
}

#[test]
fn a_file_carrying_seen_still_parses_under_the_strict_v1_rules_and_ignores_unknown_keys() {
    let dir = temp();
    let body = r#"{"v": 1, "tracked": [{ "program": "claude-code", "session": "cc-1" }],
      "buried": [], "aliases": [], "group_order": [], "collapsed": [], "card_order": [],
      "seen": [{ "program": "claude-code", "session": "cc-1", "at": 7, "future": true }],
      "future_top_level": {"x": 1}}"#;
    plant(dir.path(), body);
    let loaded = ok(store_at(dir.path()).load(), "load");
    assert_eq!(
        loaded.seen(&card(HarnessKind::ClaudeCode, "cc-1")),
        Some(agentlemancer_core::domain::Timestamp::new(7))
    );
}

#[test]
fn a_wrong_typed_seen_entry_is_refused_like_every_other_wrong_type() {
    let dir = temp();
    let body = r#"{"v": 1, "tracked": [], "buried": [], "aliases": [], "group_order": [],
      "collapsed": [], "card_order": [], "seen": [{ "program": "claude-code", "session": "cc-1", "at": "noon" }]}"#;
    plant(dir.path(), body);
    let error = failure(store_at(dir.path()).load(), "a wrong-typed seen mark");
    assert!(matches!(error, StoreError::Corrupt { .. }), "{error:?}");
}

#[test]
fn a_later_mark_persists_and_reloads_at_that_later_value_and_never_earlier() {
    let dir = temp();
    let store = store_at(dir.path());
    let id = card(HarnessKind::ClaudeCode, "cc-1");
    for mark in [100, 200, 10_500] {
        ok(store.save(&seen_state(&[(id.clone(), mark)])), "save");
        let loaded = ok(store.load(), "load");
        assert_eq!(
            loaded.seen(&id),
            Some(agentlemancer_core::domain::Timestamp::new(mark)),
            "a mark written at {mark} reloads at {mark}, the cleared edge's own stamp included"
        );
    }
}

// ---- criterion 18: first start shows no flood, and a later turn still shows Done ------------------

mod restart {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    use agentlemancer_core::domain::{
        CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId,
        Timestamp, TrackingState, WindowId,
    };
    use agentlemancer_core::events_fold::{
        DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
    };
    use agentlemancer_core::lineage::LineageResolution;
    use agentlemancer_core::ports::{
        DEFAULT_WORKSPACE, Evidence, FocusReading, HarnessObservation, HarnessReach,
        PaneObservation, Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
    };
    use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
    use agentlemancer_core::rules::RuleSet;
    use agentlemancer_core::tick_schedule::SampleReach;

    pub(super) const NOW: i64 = 1_760_000_000_000;

    pub(super) fn claude(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    pub(super) fn event(id: &CardId, kind: &str, at: i64, line: u64) -> HookEvent {
        HookEvent {
            harness: HookHarness::Known(id.harness),
            session: id.session.clone(),
            kind: HookEventKind::from_wire(kind),
            cwd: PathBuf::from("/w/proj"),
            pane: Some(PaneId::new(1)),
            at: Timestamp::new(at),
            position: DeliveryIndex::new(line),
            note: None,
            tool: None,
            aborted: false,
            level: None,
        }
    }

    /// One live Claude Session on pane 1, reconciled once at `now`.
    pub(super) fn state(
        id: &CardId,
        events: &FoldedEvents,
        tracking: TrackingState,
        watermark: Option<BTreeMap<CardId, DeliveryIndex>>,
        now: i64,
    ) -> (Option<CardState>, TrackingState) {
        let snapshot = TickSnapshot {
            tick: TickId::new(1),
            now: Timestamp::new(now),
            panes: vec![PaneObservation {
                pane: PaneId::new(1),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from("/w/proj")),
                tty: Some(TtyName::new("ttys001".to_owned())),
                tab_title: None,
                is_active: false,
                is_zoomed: false,
                pane_title: None,
            }],
            panes_reach: PortReach::Read,
            processes: vec![ProcessObservation {
                pid: Pid::new(4242),
                tty: Some(TtyName::new("ttys001".to_owned())),
                command: "claude".to_owned(),
                args: "claude".to_owned(),
                harness: Some(HarnessKind::ClaudeCode),
                forwards_sessions: false,
                names_session: None,
            }],
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: vec![HarnessObservation {
                harness: HarnessKind::ClaudeCode,
                at: Timestamp::new(now),
                reach: HarnessReach::Read,
                sessions: vec![SessionListing {
                    id: id.clone(),
                    title: "t".to_owned(),
                    title_is_derived: false,
                    folder: PathBuf::from("/w/proj"),
                    last_active: Some(Timestamp::new(now)),
                }],
                signals: vec![SessionSignal {
                    session: id.session.clone(),
                    source: SignalSource::StatusFile,
                    observed_at: Some(Timestamp::new(now - 1_000)),
                    evidence: Evidence::Process {
                        pid: Pid::new(4242),
                    },
                }],
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            }],
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: LineageResolution::default(),
            screens: Vec::new(),
            focus: FocusReading::NoClients,
            attended: Vec::new(),
            delivery_watermark: watermark,
            plain_folders: std::collections::BTreeMap::new(),
            crypts: Vec::new(),
        };
        let outcome = reconcile(&snapshot, events, tracking, &RuleSet::new(Vec::new()));
        let found = outcome
            .derived
            .cards
            .iter()
            .find(|card| &card.id == id)
            .map(|card| card.state);
        (found, outcome.tracking)
    }

    pub(super) fn tracked(id: &CardId) -> BTreeSet<CardId> {
        BTreeSet::from([id.clone()])
    }
}

#[test]
fn an_upgrade_backfill_with_no_marks_raises_no_done_and_a_later_turn_does() {
    let dir = temp();
    let store = store_at(dir.path());
    plant(dir.path(), &v1_body_with_version("1"));
    let id = restart::claude("cc-1");

    // The backfill: recent turn ends already on disk when this build first starts.
    let mut events = agentlemancer_core::events_fold::FoldedEvents::new();
    events.absorb(restart::event(
        &id,
        "UserPromptSubmit",
        restart::NOW - 600_000,
        1,
    ));
    events.absorb(restart::event(&id, "Stop", restart::NOW - 500_000, 2));
    let watermark = Some(events.delivery_watermark());
    let loaded = ok(store.load(), "load");
    let (first, tracking) = restart::state(&id, &events, loaded, watermark.clone(), restart::NOW);
    assert_eq!(
        first,
        Some(agentlemancer_core::domain::CardState::Idle),
        "no flood on first start"
    );

    // A live turn end delivered after the watermark is Done.
    events.absorb(restart::event(
        &id,
        "UserPromptSubmit",
        restart::NOW - 20_000,
        3,
    ));
    events.absorb(restart::event(&id, "Stop", restart::NOW - 1_000, 4));
    let (later, _) = restart::state(&id, &events, tracking, watermark, restart::NOW);
    assert_eq!(later, Some(agentlemancer_core::domain::CardState::Done));
}

#[test]
fn with_no_watermark_captured_no_unmarked_edge_raises_done() {
    let id = restart::claude("cc-1");
    let mut events = agentlemancer_core::events_fold::FoldedEvents::new();
    events.absorb(restart::event(
        &id,
        "UserPromptSubmit",
        restart::NOW - 20_000,
        1,
    ));
    events.absorb(restart::event(&id, "Stop", restart::NOW - 1_000, 2));
    let (state, _) = restart::state(&id, &events, TrackingState::default(), None, restart::NOW);
    assert_eq!(state, Some(agentlemancer_core::domain::CardState::Idle));
}

#[test]
fn a_marked_card_keeps_the_stamp_test_across_a_restart() {
    let dir = temp();
    let store = store_at(dir.path());
    let id = restart::claude("cc-1");
    let mut events = agentlemancer_core::events_fold::FoldedEvents::new();
    events.absorb(restart::event(
        &id,
        "UserPromptSubmit",
        restart::NOW - 20_000,
        1,
    ));
    events.absorb(restart::event(&id, "Stop", restart::NOW - 10_000, 2));
    for (mark, expected) in [
        (
            restart::NOW - 60_000,
            agentlemancer_core::domain::CardState::Done,
        ),
        (
            restart::NOW - 10_000,
            agentlemancer_core::domain::CardState::Idle,
        ),
        (
            restart::NOW - 5_000,
            agentlemancer_core::domain::CardState::Idle,
        ),
    ] {
        ok(store.save(&seen_state(&[(id.clone(), mark)])), "save");
        let reloaded = ok(store.load(), "reload");
        let watermark = Some(events.delivery_watermark());
        let (state, _) = restart::state(&id, &events, reloaded, watermark, restart::NOW);
        assert_eq!(state, Some(expected), "mark {mark}");
    }
    let _ = restart::tracked(&id);
}

#[test]
fn an_unmarked_pending_done_reads_seen_after_a_restart_the_accepted_limit() {
    let id = restart::claude("cc-1");
    let mut events = agentlemancer_core::events_fold::FoldedEvents::new();
    // Before the restart: the backfill was empty, so this live edge is Done.
    let before_watermark = Some(BTreeMap::new());
    events.absorb(restart::event(
        &id,
        "UserPromptSubmit",
        restart::NOW - 20_000,
        1,
    ));
    events.absorb(restart::event(&id, "Stop", restart::NOW - 1_000, 2));
    let (before, tracking) = restart::state(
        &id,
        &events,
        TrackingState::default(),
        before_watermark,
        restart::NOW,
    );
    assert_eq!(before, Some(agentlemancer_core::domain::CardState::Done));
    assert!(
        tracking.seen_marks().is_empty(),
        "deriving Done writes no mark"
    );

    // After it: the new instance's watermark covers that edge, so it under-shows — and never
    // re-shows a cleared one.
    let after_watermark = Some(events.delivery_watermark());
    let (after, _) = restart::state(&id, &events, tracking, after_watermark, restart::NOW);
    assert_eq!(after, Some(agentlemancer_core::domain::CardState::Idle));
}

// ---------------------------------------------------------------------------------------
// Arc 15 (`ADR-0031`): the added and hidden projects, two add-only keys.
// ---------------------------------------------------------------------------------------

fn projects_state(added: &[&str], hidden: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![group("/home/u/zeta"), group("/home/u/alpha")],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: added.iter().map(|path| group(path)).collect(),
        crypts_hidden: hidden.iter().map(|path| group(path)).collect(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

#[test]
fn added_and_hidden_projects_round_trip_as_two_add_only_path_arrays() {
    let dir = temp();
    let store = store_at(dir.path());
    let state = projects_state(&["/home/u/notes"], &["/home/u/old-thing"]);
    ok(store.save(&state), "save");
    let written = written_json(dir.path());
    assert_eq!(written["projects_added"], json!(["/home/u/notes"]));
    assert_eq!(written["projects_hidden"], json!(["/home/u/old-thing"]));
    assert_eq!(
        written["v"],
        json!(SCHEMA_VERSION),
        "an add, never a version bump"
    );
    assert_eq!(
        written["group_order"],
        json!(["/home/u/zeta", "/home/u/alpha"]),
        "the old order field is carried unchanged beside them"
    );
    assert_eq!(ok(store.load(), "load"), state);
}

#[test]
fn a_file_written_before_the_project_keys_loads_with_none_and_saves_without_them() {
    let dir = temp();
    let old = r#"{"v": 1, "tracked": [], "buried": [], "aliases": [],
      "group_order": ["/home/u/zeta", "/home/u/alpha"], "collapsed": [], "card_order": []}"#;
    plant(dir.path(), old);
    let store = store_at(dir.path());
    let loaded = ok(store.load(), "load of an old file");
    assert!(loaded.crypts_added().is_empty() && loaded.crypts_hidden().is_empty());
    assert_eq!(
        loaded.group_order(),
        &[group("/home/u/zeta"), group("/home/u/alpha")]
    );
    ok(store.save(&loaded), "save");
    let written = written_json(dir.path());
    assert!(
        written.get("projects_added").is_none(),
        "no empty key is written: {written}"
    );
    assert!(
        written.get("projects_hidden").is_none(),
        "no empty key is written: {written}"
    );
}

#[test]
fn a_project_listed_twice_is_corrupt() {
    for key in ["projects_added", "projects_hidden"] {
        let dir = temp();
        let body = format!(
            r#"{{"v": 1, "tracked": [], "buried": [], "aliases": [], "group_order": [],
              "collapsed": [], "card_order": [], "{key}": ["/home/u/a", "/home/u/a"]}}"#
        );
        plant(dir.path(), &body);
        let state_file = dir.path().join("state.json");
        assert_corrupt(
            failure(store_at(dir.path()).load(), "a duplicate project"),
            &state_file,
            "/home/u/a",
        );
    }
}

// ---------------------------------------------------------------------------------------
// Arc 18 (`ADR-0037`, design R7): the worktree fold, one add-only key.
// ---------------------------------------------------------------------------------------

/// An Arc 17 build's `state.json`, byte for byte as it wrote one: every key that build knew,
/// pretty-printed, no `folded_chambers`.
const ARC17_FILE: &str = r#"{
  "v": 1,
  "tracked": [
    {
      "program": "claude-code",
      "session": "abc"
    }
  ],
  "buried": [
    {
      "program": "opencode",
      "session": "def"
    }
  ],
  "adopted": [],
  "aliases": [
    {
      "program": "claude-code",
      "session": "abc",
      "alias": "rewrite auth"
    }
  ],
  "group_order": [
    "/home/u/proj"
  ],
  "collapsed": [
    "/home/u/other"
  ],
  "card_order": [
    {
      "group": "/home/u/proj",
      "cards": [
        {
          "program": "claude-code",
          "session": "abc"
        }
      ]
    }
  ],
  "lineage_expanded": [
    {
      "program": "claude-code",
      "session": "abc"
    }
  ],
  "seen": [
    {
      "program": "claude-code",
      "session": "abc",
      "at": 1760000000123
    }
  ],
  "projects_added": [
    "/home/u/notes"
  ],
  "projects_hidden": [
    "/home/u/old"
  ]
}"#;

fn chamber(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

/// `state` with `folded` as its worktree folds and every other field unchanged.
fn with_folds(state: &TrackingState, folded: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: state.tracked(),
        buried: state.buried(),
        adopted: state.adopted(),
        aliases: state.aliases().clone(),
        group_order: state.group_order().to_vec(),
        collapsed: state.collapsed().clone(),
        card_order: state.card_order().clone(),
        lineage_expanded: state.lineage_expanded().clone(),
        seen: state.seen_marks().clone(),
        crypts_added: state.crypts_added().clone(),
        crypts_hidden: state.crypts_hidden().clone(),
        folded_chambers: folded.iter().map(|path| chamber(path)).collect(),
    })
}

#[test]
fn an_arc17_file_reads_every_worktree_open_and_a_save_that_folds_nothing_keeps_its_bytes() {
    let dir = temp();
    plant(dir.path(), ARC17_FILE);
    let store = store_at(dir.path());
    let loaded = ok(store.load(), "load of an Arc 17 file");
    assert!(
        loaded.folded_chambers().is_empty(),
        "no key reads every worktree open"
    );
    ok(store.save(&loaded), "save");
    assert_eq!(
        String::from_utf8_lossy(&raw_bytes(dir.path())),
        ARC17_FILE,
        "a save that folds nothing leaves the Arc 17 bytes as they were"
    );
}

#[test]
fn folding_one_worktree_adds_the_key_and_changes_nothing_else_byte_for_byte() {
    let dir = temp();
    plant(dir.path(), ARC17_FILE);
    let store = store_at(dir.path());
    let loaded = ok(store.load(), "load of an Arc 17 file");
    ok(
        store.save(&with_folds(&loaded, &["/home/u/proj-fix"])),
        "save",
    );
    let expected = format!(
        "{},\n  \"folded_chambers\": [\n    \"/home/u/proj-fix\"\n  ]\n}}",
        ARC17_FILE.trim_end_matches("\n}")
    );
    assert_eq!(String::from_utf8_lossy(&raw_bytes(dir.path())), expected);
}

#[test]
fn the_worktree_folds_round_trip_sorted_under_an_add_only_key() {
    let dir = temp();
    let store = store_at(dir.path());
    let state = with_folds(
        &projects_state(&[], &[]),
        &["/home/u/zeta-fix", "/home/u/alpha-fix"],
    );
    ok(store.save(&state), "save");
    let written = written_json(dir.path());
    assert_eq!(
        written["folded_chambers"],
        json!(["/home/u/alpha-fix", "/home/u/zeta-fix"]),
        "written sorted, as an array of paths"
    );
    assert_eq!(
        written["v"],
        json!(SCHEMA_VERSION),
        "an add, never a version bump"
    );
    assert_eq!(ok(store.load(), "load"), state);
}

#[test]
fn no_folded_worktree_writes_no_key() {
    let dir = temp();
    let store = store_at(dir.path());
    ok(
        store.save(&with_folds(&projects_state(&[], &[]), &[])),
        "save",
    );
    let written = written_json(dir.path());
    assert!(
        written.get("folded_chambers").is_none(),
        "omitted when empty: {written}"
    );
}

#[test]
fn a_folded_path_that_names_no_worktree_today_is_kept_never_pruned() {
    // The store reads and writes what the user chose; a path no worktree has today folds
    // nothing and stays, so a worktree recreated there comes back folded (R7).
    let dir = temp();
    let store = store_at(dir.path());
    let state = with_folds(&TrackingState::default(), &["/gone/worktree"]);
    ok(store.save(&state), "save");
    let loaded = ok(store.load(), "load");
    ok(store.save(&loaded), "save again");
    assert_eq!(
        ok(store.load(), "load again").folded_chambers(),
        &BTreeSet::from([chamber("/gone/worktree")])
    );
}

// The never-prune promise across observations (R7; `reconcile` reads none of the
// fold keys): a fold outlives a tick that does not list its worktree, a save and a load, and
// folds the worktree again when it returns at the same path. Reaches `reconcile` through
// `agentlemancer-core`'s public API; nothing past `Store`'s on this side.

const LIFECYCLE_ROOT: &str = "/w/proj";
const LIFECYCLE_FIX: &str = "/w/proj-fix";

/// One tick's observation: `cards` catalogued in their folders, `repos` their folders' git
/// resolutions, and `PROJ`'s worktree listing naming `listed` — the minimum `reconcile` needs to
/// draw a worktree row.
fn lifecycle_tick(
    cards: &[(CardId, &str)],
    repos: Vec<agentlemancer_core::reconcile::RepoResolution>,
    listed: &[&str],
) -> agentlemancer_core::reconcile::TickSnapshot {
    use agentlemancer_core::domain::{SessionListing, TickId, Timestamp};
    use agentlemancer_core::git_facts::{ChamberEntry, CryptObservation, GitAnswer, Listing};
    use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
    use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach};
    use agentlemancer_core::tick_schedule::{ElapsedMillis, SampleReach};
    const NOW: i64 = 1_700_000_000_000;
    let sessions = cards
        .iter()
        .map(|(id, folder)| SessionListing {
            id: id.clone(),
            title: "session".to_owned(),
            title_is_derived: false,
            folder: PathBuf::from(folder),
            last_active: Some(Timestamp::new(NOW - 1_000)),
        })
        .collect();
    TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions,
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos,
        spawns: Vec::new(),
        home: None,
        lineage: agentlemancer_core::lineage::LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: BTreeMap::new(),
        crypts: vec![CryptObservation {
            root: group(LIFECYCLE_ROOT),
            listing: Listing::Fresh {
                entries: listed
                    .iter()
                    .map(|path| ChamberEntry {
                        path: PathBuf::from(path),
                        head: None,
                        branch: None,
                        bare: false,
                        locked: false,
                        prunable: false,
                    })
                    .collect(),
                sampled: ElapsedMillis::new(1),
            },
            chambers: BTreeMap::new(),
            base: GitAnswer::NotAsked,
            branches: GitAnswer::NotAsked,
        }],
    }
}

/// `folder`'s git resolution: the main checkout of [`LIFECYCLE_ROOT`], or its linked worktree
/// `name` when `name` is given.
fn lifecycle_repo(
    folder: &str,
    name: Option<&str>,
) -> agentlemancer_core::reconcile::RepoResolution {
    use agentlemancer_core::domain::WorktreeBadge;
    use agentlemancer_core::reconcile::{RepoOutcome, RepoResolution};
    RepoResolution {
        folder: PathBuf::from(folder),
        outcome: RepoOutcome::Repository {
            root: PathBuf::from(LIFECYCLE_ROOT),
            toplevel: PathBuf::from(folder),
            worktree: name.map(|name| WorktreeBadge::from_untrusted(name, "fix")),
        },
    }
}

/// Whether this tick draws a worktree row at `path`.
fn draws_worktree(reconciled: &agentlemancer_core::reconcile::Reconciled, path: &str) -> bool {
    reconciled
        .derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.chambers.iter())
        .any(|row| row.id == chamber(path))
}

#[test]
fn a_folded_worktree_that_vanishes_survives_reconcile_and_a_reload_and_returns_folded() {
    use agentlemancer_core::domain::Fold;
    use agentlemancer_core::events_fold::FoldedEvents;
    use agentlemancer_core::reconcile::reconcile;
    use agentlemancer_core::rules::RuleSet;
    let main = card(HarnessKind::ClaudeCode, "main-1");
    let fix = card(HarnessKind::ClaudeCode, "fix-1");
    let folded = BTreeSet::from([chamber(LIFECYCLE_FIX)]);
    let before = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([main.clone(), fix.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![group(LIFECYCLE_ROOT)],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(group(LIFECYCLE_ROOT), vec![main.clone(), fix.clone()])]),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: folded.clone(),
    });

    // The worktree is gone: git lists only the main checkout, and its agent's Session is no
    // longer catalogued.
    let gone = reconcile(
        &lifecycle_tick(
            &[(main.clone(), LIFECYCLE_ROOT)],
            vec![lifecycle_repo(LIFECYCLE_ROOT, None)],
            &[LIFECYCLE_ROOT],
        ),
        &FoldedEvents::new(),
        before,
        &RuleSet::new(Vec::new()),
    );
    assert!(
        !draws_worktree(&gone, LIFECYCLE_FIX),
        "the vanished worktree draws no row this tick"
    );
    assert_eq!(
        gone.tracking.folded_chambers(),
        &folded,
        "a tick without the worktree keeps its fold"
    );

    let dir = temp();
    let store = store_at(dir.path());
    ok(store.save(&gone.tracking), "save");
    let loaded = ok(store.load(), "load");
    assert_eq!(loaded.folded_chambers(), &folded, "the fold is saved");

    // The worktree is back at the same path, its agent with it.
    let returned = reconcile(
        &lifecycle_tick(
            &[(main, LIFECYCLE_ROOT), (fix, LIFECYCLE_FIX)],
            vec![
                lifecycle_repo(LIFECYCLE_ROOT, None),
                lifecycle_repo(LIFECYCLE_FIX, Some("proj-fix")),
            ],
            &[LIFECYCLE_ROOT, LIFECYCLE_FIX],
        ),
        &FoldedEvents::new(),
        loaded,
        &RuleSet::new(Vec::new()),
    );
    assert!(
        draws_worktree(&returned, LIFECYCLE_FIX),
        "the returned worktree draws its row again"
    );
    assert_eq!(returned.tracking.folded_chambers(), &folded);
    assert!(
        returned
            .tracking
            .is_folded(&Fold::Chamber(chamber(LIFECYCLE_FIX))),
        "the returned worktree comes back folded (R7)"
    );
}

#[test]
fn a_worktree_folded_twice_is_corrupt() {
    let dir = temp();
    plant(
        dir.path(),
        r#"{"v": 1, "tracked": [], "buried": [], "aliases": [], "group_order": [],
          "collapsed": [], "card_order": [], "folded_chambers": ["/home/u/a", "/home/u/a"]}"#,
    );
    let state_file = dir.path().join("state.json");
    assert_corrupt(
        failure(store_at(dir.path()).load(), "a duplicate worktree fold"),
        &state_file,
        "/home/u/a",
    );
}
