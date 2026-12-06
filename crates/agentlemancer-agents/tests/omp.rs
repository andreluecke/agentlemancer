//! The `Omp` contract, against fixture trees shaped like `~/.omp/agent`.
//!
//! Local substitution rather than a mock: every test builds a real directory tree in its own
//! temp dir — real session files with measured title-slot and header shapes — because the
//! hostile input *is* the thing under test and a mock would only restate what we already
//! believe. The interface is the test surface: nothing here reaches past `Omp`'s public API.
//!
//! Isolation (PRINCIPLES.md "Testing"): each test owns a fresh temp directory and the agent
//! root is injected into the adapter, so no test can read or write the developer's real
//! `~/.omp/agent`.
//!
//! Owned by the omp implementer. `tests/claude_code.rs` and `tests/opencode.rs` are the other
//! implementers'; shared helpers belong in `src/lib.rs`, `src/hook.rs`, or `src/install.rs`.

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::{
    OMP_EXTENSION_MARKER, Omp, SESSION_HEAD_LIMIT_BYTES, omp_session_in_argv,
};
use agentlemancer_core::domain::{HarnessKind, SessionId, SessionListing, Timestamp};
use agentlemancer_core::ports::HarnessAdapter;
use agentlemancer_core::ports::{
    Evidence, HarnessObservation, HarnessReach, InstallPlan, IntegrationError, RenameError,
    SessionSignal,
};
use tempfile::TempDir;

// ---------------------------------------------------------------------------------------
// Helpers. `unwrap`/`expect` are lint-denied workspace-wide, so results are unpacked here.
// ---------------------------------------------------------------------------------------

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

const NOW: Timestamp = Timestamp::new(1_754_400_000_000);

/// The adapter over `root`, with a reporter that does not exist and an events root inside
/// the temp tree — the catalog and install tests never run the reporter.
fn omp_at(root: &Path) -> Omp {
    Omp::new(
        root,
        root.join("no-such-agentlemancer"),
        root.join("agentlemancer-events"),
    )
}

/// A temp tree shaped like `~/.omp/agent`.
struct AgentRoot {
    dir: TempDir,
}

impl AgentRoot {
    fn new() -> Self {
        Self {
            dir: ok(TempDir::new(), "creating a temp dir"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn sessions(&self) -> PathBuf {
        self.path().join("sessions")
    }

    /// Creates a depth-2 session file: `<sessions>/<slug>/<ts>_<uuid>.jsonl`.
    fn write_session(
        &self,
        slug: &str,
        ts: &str,
        uuid: &str,
        title_slot: &str,
        header: &str,
    ) -> PathBuf {
        let slug_dir = self.sessions().join(slug);
        ok(
            std::fs::create_dir_all(&slug_dir),
            &format!("creating slug dir {slug}"),
        );
        let path = slug_dir.join(format!("{ts}_{uuid}.jsonl"));
        ok(
            std::fs::write(&path, format!("{title_slot}\n{header}\n")),
            "writing session file",
        );
        path
    }

    /// Creates a depth-3 subagent file under `<sessions>/<slug>/<stem>/<name>.jsonl`.
    fn write_subagent(&self, slug: &str, stem: &str, name: &str, content: &str) -> PathBuf {
        let sub_dir = self.sessions().join(slug).join(stem);
        ok(
            std::fs::create_dir_all(&sub_dir),
            &format!("creating subagent dir {slug}/{stem}"),
        );
        let path = sub_dir.join(format!("{name}.jsonl"));
        ok(std::fs::write(&path, content), "writing subagent file");
        path
    }
}

/// A 256-byte title slot JSON with the given title.
fn title_slot(title: &str) -> String {
    let json = format!(
        r#"{{"type":"title","v":1,"title":"{title}","source":"auto","updatedAt":"2026-09-01T00:00:00Z","pad":""}}"#
    );
    let pad_len = 256usize.saturating_sub(json.len());
    let pad = " ".repeat(pad_len);
    if pad_len > 0 {
        let mut json = json;
        json.pop();
        json.push_str(&pad);
        json.push('}');
        json
    } else {
        json
    }
}

/// A session header JSON with the given cwd and session id.
fn session_header(cwd: &str, session_id: &str) -> String {
    format!(
        r#"{{"type":"session","version":3,"id":"{session_id}","timestamp":"2026-09-01T00:00:00Z","cwd":"{cwd}"}}"#
    )
}

/// A session header with a parentSession field.
fn session_header_with_parent(cwd: &str, session_id: &str, parent: &str) -> String {
    format!(
        r#"{{"type":"session","version":3,"id":"{session_id}","timestamp":"2026-09-01T00:00:00Z","cwd":"{cwd}","parentSession":"{parent}"}}"#
    )
}

fn listing_for<'a>(observation: &'a HarnessObservation, session: &str) -> &'a SessionListing {
    observation
        .sessions
        .iter()
        .find(|listing| listing.id.session.as_str() == session)
        .unwrap_or_else(|| panic!("no listing for session {session}"))
}

fn signals_for<'a>(observation: &'a HarnessObservation, session: &str) -> Vec<&'a SessionSignal> {
    observation
        .signals
        .iter()
        .filter(|signal| signal.session.as_str() == session)
        .collect()
}

// ---------------------------------------------------------------------------------------
// Criterion 1: Catalog observe
// ---------------------------------------------------------------------------------------

#[test]
fn a_depth_two_session_is_listed_with_title_from_slot_and_folder_from_header() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    root.write_session(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Build agentlemancer"),
        &session_header("/home/u/git/agentlemancer", uuid),
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Read),
        "expected Read, got {:?}",
        observation.reach
    );
    let listing = listing_for(&observation, uuid);
    assert_eq!(listing.title, "Build agentlemancer");
    assert_eq!(listing.folder, PathBuf::from("/home/u/git/agentlemancer"));
    assert!(!listing.title_is_derived);
}

#[test]
fn a_missing_agent_dir_is_absent_not_an_error() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    match &observation.reach {
        HarnessReach::Absent { path } => {
            assert!(
                path.ends_with("sessions"),
                "expected sessions path, got {}",
                path.display()
            );
        }
        other => panic!("expected Absent, got {other:?}"),
    }
    assert!(
        observation.sessions.is_empty(),
        "expected `observation.sessions` to be empty, got {:?}",
        observation.sessions
    );
}

/// Arc 13 QA-OMP-UNREADABLE-AS-ABSENT: a store that exists but cannot be reached is
/// `Unreadable`, never `Absent` — "absent" would be a lie about the user's Sessions. Only a
/// missing store is absent (pinned above). Built exactly as QA's smoke: the agent root's parent
/// is mode 000, so even `metadata` of `sessions/` is denied. (Root bypasses permission bits, so
/// this test says nothing when run as root, and says so instead of passing vacuously.)
#[cfg(unix)]
#[test]
fn an_unreachable_store_is_unreadable_not_absent() {
    use std::os::unix::fs::PermissionsExt;

    let root = AgentRoot::new();
    let locked = root.path().join("locked-parent");
    let agent = locked.join("omp");
    ok(
        std::fs::create_dir_all(agent.join("sessions")),
        "creating the store",
    );
    ok(
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)),
        "locking the parent",
    );
    let denied = std::fs::metadata(agent.join("sessions")).is_err();
    let observation = omp_at(&agent).observe(NOW);
    ok(
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)),
        "unlocking the parent so the temp dir can be removed",
    );
    assert!(
        denied,
        "permission bits were not enforced (running as root?): this test cannot observe denial"
    );
    match &observation.reach {
        HarnessReach::Unreadable { path, .. } => assert!(path.ends_with("sessions")),
        other => panic!("an existing but unreachable store must be Unreadable, got {other:?}"),
    }
}

#[test]
fn a_depth_three_file_is_never_a_session() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    root.write_session(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Parent session"),
        &session_header("/home/u/git/agentlemancer", uuid),
    );
    root.write_subagent(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z-a1b2c3d4-e5f6-7890-abcd-ef1234567890",
        "subagent-1",
        r#"{"type":"user","message":"hello"}
"#,
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Read),
        "expected Read, got {:?}",
        observation.reach
    );
    assert_eq!(
        observation.sessions.len(),
        1,
        "only depth-2 files are Sessions, got {:?}",
        observation.sessions
    );
    assert_eq!(observation.sessions[0].id.session.as_str(), uuid);
}

#[test]
fn a_malformed_session_file_is_skipped_not_crashed() {
    let root = AgentRoot::new();
    let sessions = root.sessions();
    let slug_dir = sessions.join("-git-agentlemancer");
    ok(std::fs::create_dir_all(&slug_dir), "creating slug dir");

    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let path = slug_dir.join(format!("2026-09-01T12:00:00.000Z_{uuid}.jsonl"));
    ok(
        std::fs::write(&path, "not json at all\n"),
        "writing malformed file",
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Read),
        "expected Read, got {:?}",
        observation.reach
    );
    assert!(
        observation.sessions.is_empty(),
        "malformed file must not be listed, got {:?}",
        observation.sessions
    );
    assert!(
        !observation.skipped.is_empty(),
        "malformed file must be recorded as skipped"
    );
}

/// Appends `bytes` to an existing session file — the transcript omp writes after line 2.
fn append(path: &Path, bytes: &[u8]) {
    use std::io::Write as _;
    let mut file = ok(
        std::fs::OpenOptions::new().append(true).open(path),
        "opening session file to append",
    );
    ok(file.write_all(bytes), "appending to session file");
}

/// A session header padded so that the title slot, its newline and this header together span
/// exactly `lines_len` bytes — placing the header's own newline at byte offset `lines_len`.
fn header_spanning(title_slot: &str, uuid: &str, lines_len: u64) -> String {
    let bare = format!(
        r#"{{"type":"session","version":3,"id":"{uuid}","timestamp":"2026-09-01T00:00:00Z","cwd":"/home/u/git/agentlemancer","pad":""}}"#
    );
    let used = title_slot.len() + 1 + bare.len();
    let pad = usize::try_from(lines_len).map_or(0, |len| len.saturating_sub(used));
    let header = bare.replace(r#""pad":"""#, &format!(r#""pad":"{}""#, " ".repeat(pad)));
    assert_eq!(
        (title_slot.len() + 1 + header.len()) as u64,
        lines_len,
        "header padding arithmetic"
    );
    header
}

/// The catalog walk parses only the two record lines: a file whose conversation runs far past the
/// read window, with bytes that are not UTF-8 right after line 2 (inside the window) and past
/// it, is still listed with its title and folder.
#[test]
fn a_session_is_listed_from_its_head_whatever_follows_it() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let path = root.write_session(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Build agentlemancer"),
        &session_header("/home/u/git/agentlemancer", uuid),
    );
    let mut transcript = vec![0xff, 0xfe, b'\n'];
    transcript.resize(
        usize::try_from(SESSION_HEAD_LIMIT_BYTES * 4).unwrap_or(0),
        b'x',
    );
    transcript.extend_from_slice(&[0xff, 0xfe, b'\n']);
    append(&path, &transcript);

    let observation = omp_at(root.path()).observe(NOW);

    let listing = listing_for(&observation, uuid);
    assert_eq!(listing.title, "Build agentlemancer");
    assert_eq!(listing.folder, PathBuf::from("/home/u/git/agentlemancer"));
    assert!(
        observation.skipped.is_empty(),
        "nothing skipped, got {:?}",
        observation.skipped
    );
}

/// The head window's boundary, from both sides: lines that end exactly at the limit are read
/// whole, and lines one byte longer are skipped with a finding naming the limit — never cut
/// and parsed, never listed.
#[test]
fn record_lines_are_read_up_to_the_head_limit_and_skipped_past_it() {
    let title = title_slot("At the edge");

    let fits = AgentRoot::new();
    let fits_uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let path = fits.write_session(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z",
        fits_uuid,
        &title,
        &header_spanning(&title, fits_uuid, SESSION_HEAD_LIMIT_BYTES),
    );
    append(&path, b"{\"type\":\"message\"}\n");
    let observation = omp_at(fits.path()).observe(NOW);
    let listing = listing_for(&observation, fits_uuid);
    assert_eq!(listing.title, "At the edge");
    assert_eq!(listing.folder, PathBuf::from("/home/u/git/agentlemancer"));

    let over = AgentRoot::new();
    let over_uuid = "b1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let path = over.write_session(
        "-git-agentlemancer",
        "2026-09-01T12:00:00.000Z",
        over_uuid,
        &title,
        &header_spanning(&title, over_uuid, SESSION_HEAD_LIMIT_BYTES + 1),
    );
    append(&path, b"{\"type\":\"message\"}\n");
    let observation = omp_at(over.path()).observe(NOW);
    assert!(
        observation.sessions.is_empty(),
        "a header past the limit is not a Session, got {:?}",
        observation.sessions
    );
    let [skipped] = observation.skipped.as_slice() else {
        panic!("exactly one skipped entry, got {:?}", observation.skipped);
    };
    assert_eq!(skipped.path, path);
    assert!(
        skipped
            .found
            .contains(&SESSION_HEAD_LIMIT_BYTES.to_string()),
        "the finding names the limit: {}",
        skipped.found
    );
}

#[test]
fn an_unreadable_sessions_path_is_unreadable() {
    let root = AgentRoot::new();
    let sessions = root.sessions();
    ok(std::fs::create_dir_all(root.path()), "creating agent dir");
    ok(
        std::fs::write(&sessions, "not a directory"),
        "writing sessions as file",
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    match &observation.reach {
        HarnessReach::Unreadable { path, .. } => {
            assert!(
                path.ends_with("sessions"),
                "expected sessions path, got {}",
                path.display()
            );
        }
        other => panic!("expected Unreadable, got {other:?}"),
    }
}

#[test]
fn an_empty_sessions_dir_is_read_with_no_sessions() {
    let root = AgentRoot::new();
    ok(
        std::fs::create_dir_all(root.sessions()),
        "creating sessions dir",
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    assert!(
        matches!(observation.reach, HarnessReach::Read),
        "expected Read, got {:?}",
        observation.reach
    );
    assert!(
        observation.sessions.is_empty(),
        "expected `observation.sessions` to be empty, got {:?}",
        observation.sessions
    );
    assert!(
        observation.skipped.is_empty(),
        "expected `observation.skipped` to be empty, got {:?}",
        observation.skipped
    );
}

// ---------------------------------------------------------------------------------------
// Criterion 4: session_in_argv
// ---------------------------------------------------------------------------------------

#[test]
fn session_in_argv_full_id() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!("omp --resume {id}"));
    assert_eq!(result, Some(SessionId::new(id.to_owned())));
}

#[test]
fn session_in_argv_short_flag() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!("omp -r {id}"));
    assert_eq!(result, Some(SessionId::new(id.to_owned())));
}

#[test]
fn session_in_argv_equal_sign_flag() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!("omp --resume={id}"));
    assert_eq!(result, Some(SessionId::new(id.to_owned())));
}

#[test]
fn session_in_argv_ts_uuid_jsonl_path() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!("omp --resume 2026-09-01T12:00:00.000Z_{id}.jsonl"));
    assert_eq!(result, Some(SessionId::new(id.to_owned())));
}

#[test]
fn session_in_argv_ts_uuid_jsonl_absolute_path() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!(
        "omp --resume /home/u/.omp/agent/sessions/-git-agentlemancer/2026-09-01T12:00:00.000Z_{id}.jsonl"
    ));
    assert_eq!(result, Some(SessionId::new(id.to_owned())));
}

#[test]
fn session_in_argv_prefix_is_none() {
    let result = omp_session_in_argv("omp --resume a1b2c3d4");
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_bare_resume_is_none() {
    let result = omp_session_in_argv("omp --resume");
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_bare_short_resume_is_none() {
    let result = omp_session_in_argv("omp -r");
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_continue_is_none() {
    let result = omp_session_in_argv("omp -c");
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_no_session_is_none() {
    let result = omp_session_in_argv("omp --no-session");
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_non_omp_argv0_is_none() {
    let id = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let result = omp_session_in_argv(&format!("claude --resume {id}"));
    assert_eq!(result, None);
}

#[test]
fn session_in_argv_empty_is_none() {
    let result = omp_session_in_argv("");
    assert_eq!(result, None);
}

/// omp 19.4.7's `/restart` and terminal restore relaunch as `omp --restore <abs file> <kept flags>`
/// (`utils/program-resume.ts`); `--session` is `--resume`'s alias. Both name their Session as
/// `--resume` does.
#[test]
fn session_in_argv_restore_and_session_aliases_name_the_session() {
    let id = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
    let file =
        format!("/home/u/.omp/agent/sessions/-work-proj/2026-12-06T10-00-00-000Z_{id}.jsonl");
    for args in [
        format!("omp --restore {file} --model local/LOCAL"),
        format!("omp --restore={file}"),
        format!("omp --session {id}"),
        format!("omp --session={id}"),
    ] {
        assert_eq!(
            omp_session_in_argv(&args),
            Some(SessionId::new(id.to_owned())),
            "{args:?}"
        );
    }
    assert_eq!(
        omp_session_in_argv("omp --session-dir /tmp/s"),
        None,
        "--session-dir is not --session"
    );
}

/// omp reads its selectors left to right: the last one wins, and only a bare `--restore` keeps
/// what an earlier selector named (`cli/flag-tables.ts`).
#[test]
fn session_in_argv_last_selector_wins_and_bare_restore_keeps() {
    let old = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let new = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume {old} --session {new}")),
        Some(SessionId::new(new.to_owned()))
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume {old} --restore")),
        Some(SessionId::new(old.to_owned())),
        "a bare --restore keeps the Session --resume named"
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --restore --resume {old}")),
        Some(SessionId::new(old.to_owned()))
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume {old} -r")),
        None,
        "a later bare --resume opens the picker"
    );
}

/// `--session-id <uuid>` (omp 19.4.2) opens that Session or starts one under it; either way the
/// process's Session carries the id. Not a lowercase uuid, or sessionless: nothing.
#[test]
fn session_in_argv_session_id_names_the_session() {
    let id = "019bf48a-0593-72b1-867d-b3cf18bdbd00";
    for args in [
        format!("omp --session-id {id}"),
        format!("omp --session-id={id} -- hello"),
        format!("omp --fork /tmp/x.jsonl --session-id {id}"),
    ] {
        assert_eq!(
            omp_session_in_argv(&args),
            Some(SessionId::new(id.to_owned())),
            "{args:?}"
        );
    }
    assert_eq!(
        omp_session_in_argv(&format!("omp --session-id {}", id.to_uppercase())),
        None
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --session-id {id} --no-session")),
        None
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp -- --session-id {id}")),
        None,
        "a prompt's words are not a flag"
    );
}

/// Arc 13 QA-OMP-RESUME-ATTRIBUTION: every process shape recognition accepts as an interactive
/// omp — a runtime in front, a spaced executable path — names its resumed Session too; the
/// resume flag is read after the omp executable, wherever that token sits.
#[test]
fn session_in_argv_reads_every_recognized_omp_shape() {
    let id = "11111111-1111-4111-8111-111111111111";
    for args in [
        format!("bun /tmp/omp --resume {id}"),
        format!("node /tmp/omp -r {id}"),
        format!("/tmp/Application Support/omp --resume {id}"),
        format!("node /tmp/Application Support/omp --resume={id}"),
    ] {
        assert_eq!(
            omp_session_in_argv(&args),
            Some(SessionId::new(id.to_owned())),
            "{args:?} resumes {id}"
        );
    }
    assert_eq!(
        omp_session_in_argv(&format!("bun /tmp/omp --resume {id} --no-session")),
        None,
        "a session-less invocation names no Session in any shape"
    );
    assert_eq!(
        omp_session_in_argv(&format!("bun /tmp/claude --resume {id}")),
        None,
        "no omp executable, no omp Session"
    );
}

/// Arc 13 QA-OMP-SPACED-RESUME-VALUE: the process table joins argv with spaces, so a
/// `--resume <path>` whose path holds a space arrives as several tokens. The value is the path up
/// to the token ending in `.jsonl`, and it names its Session; a flag before that ends the value.
#[test]
fn session_in_argv_reads_a_resume_path_that_holds_a_space() {
    let id = "a1b2c3d4-e5f6-4890-8bcd-ef1234567890";
    let path = format!(
        "/tmp/Application Support/omp/agent/sessions/-proj/2026-10-04T16-28-11-151Z_{id}.jsonl"
    );
    for args in [
        format!("omp --resume {path}"),
        format!("omp -r {path} --model local/LOCAL"),
        format!("omp --resume={path}"),
    ] {
        assert_eq!(
            omp_session_in_argv(&args),
            Some(SessionId::new(id.to_owned())),
            "{args:?} resumes {id}"
        );
    }
    assert_eq!(
        omp_session_in_argv(&format!(
            "omp --resume /tmp/Application --model x Support/2026-10-04T16-28-11-151Z_{id}.jsonl"
        )),
        None,
        "a flag between the pieces ends the value: nothing is stitched across it"
    );
}

// ---------------------------------------------------------------------------------------
// Criterion 7 (partial): slug collision, title slot vs header
// ---------------------------------------------------------------------------------------

#[test]
fn two_sessions_in_folders_with_colliding_slugs_land_in_their_true_folders() {
    let root = AgentRoot::new();
    let uuid1 = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let uuid2 = "b2c3d4e5-f6a7-8901-bcde-f12345678901";
    root.write_session(
        "-git-agentlemancer-omp",
        "2026-09-01T12:00:00.000Z",
        uuid1,
        &title_slot("Session one"),
        &session_header("/home/u/git/agentlemancer-omp", uuid1),
    );
    root.write_session(
        "-git-agentlemancer-omp",
        "2026-09-02T12:00:00.000Z",
        uuid2,
        &title_slot("Session two"),
        &session_header("/home/u/git/agentlemancer/omp", uuid2),
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    let l1 = listing_for(&observation, uuid1);
    let l2 = listing_for(&observation, uuid2);
    assert_eq!(l1.folder, PathBuf::from("/home/u/git/agentlemancer-omp"));
    assert_eq!(l2.folder, PathBuf::from("/home/u/git/agentlemancer/omp"));
}

#[test]
fn title_slot_wins_over_header_title() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{uuid}","timestamp":"2026-09-01T00:00:00Z","cwd":"/home/u/proj","title":"STALE HEADER TITLE"}}"#
    );
    root.write_session(
        "-proj",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("CURRENT SLOT TITLE"),
        &header,
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    let listing = listing_for(&observation, uuid);
    assert_eq!(
        listing.title, "CURRENT SLOT TITLE",
        "the title slot (line 1) is the title; the header's title is stale"
    );
}

// ---------------------------------------------------------------------------------------
// Criterion 8: Integration install / uninstall
// ---------------------------------------------------------------------------------------

#[test]
fn plan_integration_install_returns_one_write() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );

    assert_eq!(plan.harness, HarnessKind::Omp);
    assert_eq!(plan.writes.len(), 1, "exactly one write");
    let write = &plan.writes[0];
    assert!(
        write.path.ends_with("extensions/agentlemancer.js"),
        "expected extensions/agentlemancer.js, got {}",
        write.path.display()
    );
    assert!(write.before.is_none(), "first install has no prior content");
    assert!(
        write.after.contains(OMP_EXTENSION_MARKER),
        "generated file must contain the marker"
    );
}

#[test]
fn apply_integration_writes_the_file() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );
    ok(adapter.apply_integration(&plan), "applying integration");

    let path = root.path().join("extensions/agentlemancer.js");
    let content = ok(std::fs::read_to_string(&path), "reading extension file");
    assert!(content.contains(OMP_EXTENSION_MARKER));
}

#[test]
fn apply_integration_twice_is_a_no_op() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );
    ok(adapter.apply_integration(&plan), "first apply");

    let plan2 = ok(
        adapter.plan_integration_install(),
        "re-planning integration install",
    );
    assert!(
        plan2.is_already_installed(),
        "second plan should be empty (already installed)"
    );

    ok(adapter.apply_integration(&plan2), "second apply");
}

#[test]
fn uninstall_integration_removes_the_file() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );
    ok(adapter.apply_integration(&plan), "applying integration");

    let path = root.path().join("extensions/agentlemancer.js");
    assert!(path.exists());

    ok(adapter.uninstall_integration(), "uninstalling integration");
    assert!(!path.exists(), "file must be gone after uninstall");
}

#[test]
fn uninstall_integration_twice_is_a_no_op() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );
    ok(adapter.apply_integration(&plan), "applying integration");
    ok(adapter.uninstall_integration(), "first uninstall");
    ok(adapter.uninstall_integration(), "second uninstall");
}

#[test]
fn a_strangers_file_at_the_extension_path_is_refused() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());

    let ext_dir = root.path().join("extensions");
    ok(std::fs::create_dir_all(&ext_dir), "creating extensions dir");
    let ext_path = ext_dir.join("agentlemancer.js");
    ok(
        std::fs::write(&ext_path, "// stranger's code\n"),
        "writing stranger's file",
    );

    let plan_result = adapter.plan_integration_install();
    match plan_result {
        Err(IntegrationError::ConfigUnexpected { .. }) => {
            // Expected: a stranger's file is refused.
        }
        Err(e) => panic!("expected ConfigUnexpected, got {e:?}"),
        Ok(_) => panic!("expected refusal of stranger's file"),
    }
}

// ---------------------------------------------------------------------------------------
// An older generation's extension is rewritten in place
// ---------------------------------------------------------------------------------------

/// Generation `omp-v2` as it is spelled under the current name; the upgrade-in-place mechanics
/// are what is tested, not shipped bytes. Recognition keys on the first line alone.
const V2_EXTENSION: &str = "// agentlemancer-integration omp-v2\n\
    const ARGV = [\"/opt/agentlemancer/bin/agentlemancer\",\"hook\",\"omp\",\"--events-root\",\"/e\"];\n\
    export default function (pi) {}\n";

#[test]
fn an_older_generation_extension_is_rewritten_in_place() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let path = adapter.extension_path();
    ok(
        std::fs::create_dir_all(root.path().join("extensions")),
        "creating extensions dir",
    );
    ok(std::fs::write(&path, V2_EXTENSION), "planting the v2 file");

    let plan = ok(
        adapter.plan_integration_install(),
        "planning over an older generation",
    );
    let paths: Vec<PathBuf> = plan.writes.iter().map(|write| write.path.clone()).collect();
    assert_eq!(paths, vec![path.clone()], "one write, in place");
    assert_eq!(plan.writes[0].before.as_deref(), Some(V2_EXTENSION));
    assert_eq!(
        std::fs::read_to_string(&path).ok().as_deref(),
        Some(V2_EXTENSION),
        "planning writes nothing"
    );

    ok(adapter.apply_integration(&plan), "applying");
    assert_eq!(
        std::fs::read_to_string(&path).ok(),
        adapter.extension_source()
    );
    let again = ok(adapter.plan_integration_install(), "re-planning");
    assert!(again.is_already_installed(), "{:?}", again.writes);

    ok(adapter.uninstall_integration(), "uninstalling");
    assert!(!path.exists());
}

/// QA-OMP-STRANGER-MARKER: a user's own `extensions/agentlemancer.js` that merely mentions the
/// marker in a comment is still a stranger's file — install refuses it, uninstall keeps it.
#[test]
fn a_strangers_file_that_mentions_the_marker_is_neither_replaced_nor_removed() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let ext_dir = root.path().join("extensions");
    ok(std::fs::create_dir_all(&ext_dir), "creating extensions dir");
    let ext_path = ext_dir.join("agentlemancer.js");
    let stranger = "// my own extension; notes mention agentlemancer-integration omp-v1\n\
                    export default function(pi) {}\n";
    ok(
        std::fs::write(&ext_path, stranger),
        "writing stranger's file",
    );

    match adapter.plan_integration_install() {
        Err(IntegrationError::ConfigUnexpected { .. }) => {}
        Err(e) => panic!("expected ConfigUnexpected, got {e:?}"),
        Ok(plan) => panic!("install would overwrite the user's file: {plan:?}"),
    }
    ok(adapter.uninstall_integration(), "uninstalling");
    assert_eq!(
        ok(
            std::fs::read_to_string(&ext_path),
            "reading the stranger's file back"
        ),
        stranger,
        "uninstall must leave a stranger's file exactly as it was"
    );
}

#[test]
fn a_plan_for_a_different_harness_is_refused() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let plan = ok(
        adapter.plan_integration_install(),
        "planning integration install",
    );

    let wrong_plan = InstallPlan {
        harness: HarnessKind::ClaudeCode,
        writes: plan.writes,
    };
    match adapter.apply_integration(&wrong_plan) {
        Err(IntegrationError::ProgramMismatch { .. }) => {
            // Expected.
        }
        Err(e) => panic!("expected ProgramMismatch, got {e:?}"),
        Ok(()) => panic!("expected ProgramMismatch"),
    }
}

// ---------------------------------------------------------------------------------------
// Criterion 14: No lineage, unsupported rename
// ---------------------------------------------------------------------------------------

#[test]
fn omp_lineage_facts_are_empty_even_with_parent_session() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let parent_uuid = "b2c3d4e5-f6a7-8901-bcde-f12345678901";
    root.write_session(
        "-proj",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Child session"),
        &session_header_with_parent("/home/u/proj", uuid, parent_uuid),
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    assert!(
        observation.lineage.is_empty(),
        "omp does not report lineage facts, got {:?}",
        observation.lineage
    );
}

#[test]
fn rename_session_returns_unsupported() {
    let root = AgentRoot::new();
    let adapter = omp_at(root.path());
    let session = SessionId::new("a1b2c3d4-e5f6-7890-abcd-ef1234567890".to_owned());

    let result = adapter.rename_session(&session, "new title");
    assert!(
        matches!(
            result,
            Err(RenameError::Unsupported {
                harness: HarnessKind::Omp
            })
        ),
        "rename must be Unsupported for omp"
    );
}

#[test]
fn rename_session_does_not_touch_the_store() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    let path = root.write_session(
        "-proj",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Original"),
        &session_header("/home/u/proj", uuid),
    );

    let before_mtime = ok(
        std::fs::metadata(&path).and_then(|m| m.modified()),
        "reading mtime",
    );

    let adapter = omp_at(root.path());
    let session = SessionId::new(uuid.to_owned());
    let _ = adapter.rename_session(&session, "New title");

    let after_mtime = ok(
        std::fs::metadata(&path).and_then(|m| m.modified()),
        "reading mtime after",
    );

    assert_eq!(
        before_mtime, after_mtime,
        "rename_session must not touch the store"
    );
}

// ---------------------------------------------------------------------------------------
// observe: signals
// ---------------------------------------------------------------------------------------

#[test]
fn every_listed_session_carries_a_touch_signal() {
    let root = AgentRoot::new();
    let uuid = "a1b2c3d4-e5f6-7890-abcd-ef1234567890";
    root.write_session(
        "-proj",
        "2026-09-01T12:00:00.000Z",
        uuid,
        &title_slot("Test session"),
        &session_header("/home/u/proj", uuid),
    );

    let adapter = omp_at(root.path());
    let observation = adapter.observe(NOW);

    let signals = signals_for(&observation, uuid);
    assert!(
        !signals.is_empty(),
        "every listed session must carry at least one signal"
    );
    let has_touch = signals
        .iter()
        .any(|signal| matches!(&signal.evidence, Evidence::Touched));
    assert!(has_touch, "expected a Touched signal, got {signals:?}");
}
