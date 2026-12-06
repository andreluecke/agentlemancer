//! The `ClaudeCode` contract, against fixture trees shaped like `~/.claude`.
//!
//! Local substitution rather than a mock (ARCHITECTURE.md "Dependency strategy"): every test
//! builds a real directory tree in its own temp dir — real transcripts, real status files, a
//! real `settings.json` — because the hostile input *is* the thing under test and a mock would
//! only restate what we already believe. The interface is the test surface: nothing here
//! reaches past `ClaudeCode`'s public API.
//!
//! Isolation (PRINCIPLES.md "Testing"): each test owns a fresh temp directory and every root is
//! injected into the adapter, so no test can read or write the developer's real `~/.claude`.
//! Nothing here waits on time — the only clock involved is the `Timestamp` a test hands to
//! `observe`, which is data.
//!
//! **Owned by the claude-code implementer.** `tests/opencode.rs` is the other implementer's;
//! shared helpers belong in `src/lib.rs`, `src/hook.rs`, or `src/install.rs`, which are
//! finished and not to be edited here.

use agentlemancer_agents::claude_code::{
    ASK_USER_QUESTION_MATCHER, ClaudeCode, HOOK_EVENTS, POST_TOOL_USE_MATCHER,
    TRANSCRIPT_SCAN_LIMIT_BYTES, events_off_their_matcher, matcher_for, project_dir_name,
};
use agentlemancer_agents::{hook, mtime_millis};
use agentlemancer_core::domain::{CardId, HarnessKind, SessionId, SessionListing, Timestamp};
use agentlemancer_core::ports::{
    ActivityHint, Evidence, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan,
    IntegrationError, PlannedWrite, SessionSignal, SignalSource,
};
use agentlemancer_core::text::briefly;
use serde_json::Value;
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

/// A temp tree shaped like `~/.claude`, plus the two other injected roots.
struct Home {
    dir: TempDir,
}

impl Home {
    fn new() -> Self {
        Self {
            dir: ok(TempDir::new(), "creating a temp dir"),
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn claude_home(&self) -> PathBuf {
        self.path().join("claude")
    }

    fn agentlemancer_bin(&self) -> PathBuf {
        self.path().join("bin/agentlemancer")
    }

    fn events_root(&self) -> PathBuf {
        self.path().join("data/events")
    }

    fn adapter(&self) -> ClaudeCode {
        ClaudeCode::new(
            self.claude_home(),
            self.agentlemancer_bin(),
            self.events_root(),
        )
    }

    /// The command line this home's Integration installs — built through the crate's own
    /// one-way-door owner, so the expectation cannot drift from the implementation.
    fn hook_command(&self) -> String {
        some(
            hook::command_line(
                &self.agentlemancer_bin(),
                HarnessKind::ClaudeCode,
                &self.events_root(),
            ),
            "a hook command line for UTF-8 temp paths",
        )
    }

    fn write(&self, relative: &str, contents: &str) -> PathBuf {
        let path = self.claude_home().join(relative);
        if let Some(parent) = path.parent() {
            ok(std::fs::create_dir_all(parent), "creating a fixture dir");
        }
        ok(std::fs::write(&path, contents), "writing a fixture file");
        path
    }

    /// A transcript as Claude Code writes one: one JSON object per line, in the project
    /// directory whose name is derived from `folder`.
    fn transcript(&self, folder: &str, session: &str, lines: &[String]) -> PathBuf {
        let dir = project_dir_name(Path::new(folder));
        self.write(
            &format!("projects/{dir}/{session}.jsonl"),
            &format!("{}\n", lines.join("\n")),
        )
    }

    /// A transcript written byte for byte, for the fixtures whose *lengths* are the point: the
    /// scan reads one window from each end of a file, so where a record falls relative to those
    /// windows — and what a byte-offset cut does to the line it lands in — is something only
    /// exact bytes can state.
    fn raw_transcript(&self, folder: &str, session: &str, content: &str) -> PathBuf {
        let dir = project_dir_name(Path::new(folder));
        self.write(&format!("projects/{dir}/{session}.jsonl"), content)
    }

    fn settings(&self, contents: &str) -> PathBuf {
        self.write("settings.json", contents)
    }

    fn read_settings(&self) -> Option<String> {
        std::fs::read_to_string(self.claude_home().join("settings.json")).ok()
    }
}

fn summary_line(summary: &str) -> String {
    format!(
        "{{\"type\":\"summary\",\"summary\":{},\"leafUuid\":\"1e\"}}",
        json_string(summary)
    )
}

/// `{"type":"ai-title","aiTitle":"…"}` — the name Claude Code generated for the Session, in the
/// shape observed in real 2026-08 transcripts.
fn ai_title_line(session: &str, title: &str) -> String {
    format!(
        "{{\"type\":\"ai-title\",\"aiTitle\":{},\"sessionId\":{}}}",
        json_string(title),
        json_string(session)
    )
}

/// `{"type":"custom-title","customTitle":"…"}` — the name the user gave the Session with
/// `/rename`.
fn custom_title_line(session: &str, title: &str) -> String {
    format!(
        "{{\"type\":\"custom-title\",\"customTitle\":{},\"sessionId\":{}}}",
        json_string(title),
        json_string(session)
    )
}

/// `{"type":"agent-name","agentName":"…"}` — the record Claude Code writes immediately after
/// either of the other two, echoing it verbatim, and the one the adapter deliberately does **not**
/// read (ADR-0002 addendum, 2026-08-11). Kept as a fixture precisely so the tests can prove it is
/// ignored.
fn agent_name_line(session: &str, name: &str) -> String {
    format!(
        "{{\"type\":\"agent-name\",\"agentName\":{},\"sessionId\":{}}}",
        json_string(name),
        json_string(session)
    )
}

/// The carry-over a compaction injects at the top of a continued session: an ordinary
/// `"type":"user"` line — not `isMeta`, not tagged, indistinguishable from a real prompt except
/// for the `isCompactSummary` flag — whose text is Claude Code's own boilerplate.
fn compact_summary_line(session: &str, cwd: &str) -> String {
    format!(
        "{{\"parentUuid\":null,\"sessionId\":{},\"cwd\":{},\"type\":\"user\",\
         \"isCompactSummary\":true,\"message\":{{\"role\":\"user\",\"content\":{}}},\
         \"uuid\":\"aa\",\"timestamp\":\"2026-08-05T09:00:00.000Z\"}}",
        json_string(session),
        json_string(cwd),
        json_string(
            "This session is being continued from a previous conversation that ran out of \
             context. The conversation is summarized below:"
        )
    )
}

/// Bytes read from each end of a transcript. Restated from
/// [`TRANSCRIPT_SCAN_LIMIT_BYTES`](agentlemancer_agents::claude_code::TRANSCRIPT_SCAN_LIMIT_BYTES) as a
/// `usize` — the window fixtures below are built *around* it, and the arithmetic has to be
/// visible to be checkable.
fn window() -> usize {
    ok(
        usize::try_from(TRANSCRIPT_SCAN_LIMIT_BYTES),
        "the scan window as a usize",
    )
}

/// Exactly `bytes` bytes of filler, trailing newline included: one JSON line carrying no field
/// this adapter reads, sized to order so a fixture can put a record at a chosen byte offset.
fn filler_exactly(bytes: usize) -> String {
    const SHELL: &str = "{\"type\":\"noise\",\"pad\":\"\"}\n";
    assert!(
        bytes >= SHELL.len(),
        "a filler line is at least {} bytes",
        SHELL.len()
    );
    format!(
        "{{\"type\":\"noise\",\"pad\":\"{}\"}}\n",
        "x".repeat(bytes - SHELL.len())
    )
}

fn user_line(session: &str, cwd: &str) -> String {
    format!(
        "{{\"parentUuid\":null,\"sessionId\":{},\"cwd\":{},\"type\":\"user\",\
         \"message\":{{\"role\":\"user\",\"content\":\"hello\"}},\"uuid\":\"aa\",\
         \"timestamp\":\"2026-08-05T09:00:00.000Z\"}}",
        json_string(session),
        json_string(cwd)
    )
}

fn assistant_line(session: &str, cwd: &str) -> String {
    format!(
        "{{\"parentUuid\":\"aa\",\"sessionId\":{},\"cwd\":{},\"type\":\"assistant\",\
         \"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}},\
         \"uuid\":\"bb\",\"timestamp\":\"2026-08-05T09:00:01.000Z\"}}",
        json_string(session),
        json_string(cwd)
    )
}

/// A `"type":"user"` line whose `message.content` is the given raw string — the shape a real
/// prompt takes, and (with a synthetic-tag-prefixed `text`) the shape a slash-command wrapper
/// takes too, since Claude Code writes both as ordinary user-role lines.
fn user_prompt_line(session: &str, cwd: &str, text: &str) -> String {
    format!(
        "{{\"parentUuid\":null,\"sessionId\":{},\"cwd\":{},\"type\":\"user\",\
         \"message\":{{\"role\":\"user\",\"content\":{}}},\"uuid\":\"aa\",\
         \"timestamp\":\"2026-08-05T09:00:00.000Z\"}}",
        json_string(session),
        json_string(cwd),
        json_string(text)
    )
}

/// A slash-command invocation exactly as Claude Code writes one: an ordinary `"type":"user"`
/// line (not `isMeta`) whose content opens with the literal `<command-name>` tag — the shape
/// observed in a real `~/.claude` transcript (module docs research, 2026-08).
fn command_wrapper_line(session: &str, cwd: &str) -> String {
    user_prompt_line(
        session,
        cwd,
        "<command-message>model</command-message>\n<command-name>/model</command-name>\n\
         <command-args></command-args>",
    )
}

/// A `"type":"user"` line whose `message.content` is the newer array-of-blocks shape: a
/// `tool_result` block (a tool result riding back in as a user-role message) followed by the
/// `text` block that carries the actual prompt — both observed in a real transcript.
fn user_blocks_line(session: &str, cwd: &str, tool_result: &str, text: &str) -> String {
    format!(
        "{{\"parentUuid\":null,\"sessionId\":{},\"cwd\":{},\"type\":\"user\",\
         \"message\":{{\"role\":\"user\",\"content\":[\
         {{\"tool_use_id\":\"t1\",\"type\":\"tool_result\",\"content\":{},\"is_error\":false}},\
         {{\"type\":\"text\",\"text\":{}}}]}},\"uuid\":\"aa\",\
         \"timestamp\":\"2026-08-05T09:00:00.000Z\"}}",
        json_string(session),
        json_string(cwd),
        json_string(tool_result),
        json_string(text)
    )
}

/// A `"type":"system"` line carrying only `cwd` — enough to give a transcript a folder without
/// contributing anything a title could be derived from.
fn system_cwd_line(session: &str, cwd: &str) -> String {
    format!(
        "{{\"type\":\"system\",\"sessionId\":{},\"cwd\":{},\"subtype\":\"init\"}}",
        json_string(session),
        json_string(cwd)
    )
}

fn json_string(raw: &str) -> String {
    Value::String(raw.to_owned()).to_string()
}

fn listed(observation: &HarnessObservation, session: &str) -> bool {
    observation
        .sessions
        .iter()
        .any(|listing| listing.id.session == SessionId::new(session.to_owned()))
}

/// The one listing an observation is expected to hold — for the title fixtures, where a second
/// listing would mean the fixture, not the adapter, is what is being read.
fn one_listing(observation: HarnessObservation) -> SessionListing {
    match <[SessionListing; 1]>::try_from(observation.sessions) {
        Ok([listing]) => listing,
        Err(other) => panic!("expected one listing, got {other:?}"),
    }
}

/// The listing for one named Session, for the fixtures that write more than one transcript.
fn listing_for<'a>(observation: &'a HarnessObservation, session: &str) -> &'a SessionListing {
    let wanted = SessionId::new(session.to_owned());
    match observation
        .sessions
        .iter()
        .find(|listing| listing.id.session == wanted)
    {
        Some(listing) => listing,
        None => panic!("no listing for {session}, got {:?}", observation.sessions),
    }
}

fn signals_for<'a>(observation: &'a HarnessObservation, session: &str) -> Vec<&'a SessionSignal> {
    let wanted = SessionId::new(session.to_owned());
    observation
        .signals
        .iter()
        .filter(|signal| signal.session == wanted)
        .collect()
}

/// The command strings of every hook entry configured for `event` in a settings document.
fn commands_for(settings: &Value, event: &str) -> Vec<String> {
    let Some(groups) = settings.get("hooks").and_then(|hooks| hooks.get(event)) else {
        return Vec::new();
    };
    let Some(groups) = groups.as_array() else {
        return Vec::new();
    };
    groups
        .iter()
        .filter_map(|group| group.get("hooks")?.as_array())
        .flatten()
        .filter_map(|entry| Some(entry.get("command")?.as_str()?.to_owned()))
        .collect()
}

fn parsed(text: &str) -> Value {
    ok(
        serde_json::from_str(text),
        "parsing planned settings content",
    )
}

fn single_write(plan: &InstallPlan) -> (PathBuf, Option<String>, String) {
    match plan.writes.as_slice() {
        [
            PlannedWrite {
                path,
                before,
                after,
            },
        ] => (path.clone(), before.clone(), after.clone()),
        other => panic!("expected exactly one planned write, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// observe: the Catalog
// ---------------------------------------------------------------------------------------

#[test]
fn a_transcript_is_a_session_whose_folder_comes_from_its_own_cwd() {
    let home = Home::new();
    let path = home.transcript(
        "/Users/u/git/proj",
        "11111111-2222-3333-4444-555555555555",
        &[
            summary_line("rewrite auth"),
            user_line("11111111-2222-3333-4444-555555555555", "/Users/u/git/proj"),
            assistant_line("11111111-2222-3333-4444-555555555555", "/Users/u/git/proj"),
        ],
    );

    let observation = home.adapter().observe(NOW);

    assert_eq!(observation.harness, HarnessKind::ClaudeCode);
    assert_eq!(observation.at, NOW);
    assert_eq!(observation.reach, HarnessReach::Read);
    match observation.sessions.as_slice() {
        [listing] => {
            assert_eq!(
                listing.id.session,
                SessionId::new("11111111-2222-3333-4444-555555555555".to_owned()),
                "the id is the file stem — the string `claude --resume` takes"
            );
            assert_eq!(listing.id.harness, HarnessKind::ClaudeCode);
            assert_eq!(listing.folder, PathBuf::from("/Users/u/git/proj"));
            assert_eq!(listing.title, "rewrite auth");
            assert!(
                !listing.title_is_derived,
                "a transcript's own summary line is native, not derived"
            );
            let metadata = ok(std::fs::metadata(&path), "stat of the fixture transcript");
            assert_eq!(
                listing.last_active,
                mtime_millis(&metadata),
                "last activity is the transcript's own mtime, read the crate's one way"
            );
        }
        other => panic!("expected one listing, got {other:?}"),
    }
    assert!(observation.skipped.is_empty(), "{:?}", observation.skipped);
}

#[test]
fn the_folder_is_read_from_the_transcript_not_un_dashed_from_the_directory_name() {
    // The directory name is lossy: `-Users-u-my-proj` could be `/Users/u/my-proj` or
    // `/Users/u/my.proj` or `/Users/u/my/proj`. Only the transcript knows which.
    let home = Home::new();
    home.transcript(
        "/Users/u/my.proj",
        "aaaa",
        &[user_line("aaaa", "/Users/u/my.proj")],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => assert_eq!(listing.folder, PathBuf::from("/Users/u/my.proj")),
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn a_transcript_with_no_cwd_is_skipped_rather_than_filed_under_a_guessed_folder() {
    let home = Home::new();
    let path = home.transcript(
        "/Users/u/git/proj",
        "no-cwd",
        &[summary_line("a session that never says where it ran")],
    );

    let observation = home.adapter().observe(NOW);

    assert!(!listed(&observation, "no-cwd"));
    match observation.skipped.as_slice() {
        [skipped] => {
            assert_eq!(skipped.harness, HarnessKind::ClaudeCode);
            assert_eq!(skipped.path, path, "the report names the file");
            assert!(
                !skipped.expected.is_empty(),
                "`skipped.expected` must not be empty"
            );
            assert!(
                !skipped.found.is_empty(),
                "`skipped.found` must not be empty"
            );
        }
        other => panic!("expected one skipped entry, got {other:?}"),
    }
}

#[test]
fn a_session_with_no_summary_derives_its_title_from_the_first_real_user_prompt() {
    // Claude Code writes its own summary lazily — often not at all early in a session — so
    // this is the fallback that keeps a fresh Session from showing the generic folder-name
    // title for that whole stretch. It is still not invented text: it is the transcript's own
    // first prompt, just sanitized.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "untitled",
        &[user_line("untitled", "/Users/u/git/proj")],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => {
            assert_eq!(listing.title, "hello", "derived from the first user prompt");
            assert!(
                listing.title_is_derived,
                "a title built from the first user prompt is derived, not native"
            );
        }
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn a_native_summary_wins_over_a_derived_title_even_when_a_real_prompt_is_present() {
    // `a_transcript_is_a_session_whose_folder_comes_from_its_own_cwd` already covers this via
    // its own fixture (a summary line ahead of a real user prompt); this test names the
    // guarantee explicitly and independently of that one.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "titled",
        &[
            user_line("titled", "/Users/u/git/proj"),
            summary_line("rewrite auth"),
        ],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => {
            assert_eq!(
                listing.title, "rewrite auth",
                "the native summary is never displaced by a derived title"
            );
            assert!(
                !listing.title_is_derived,
                "the winning title is the native summary, so the flag must say so too"
            );
        }
        other => panic!("expected one listing, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// observe: the native title records, their precedence, and last-wins (module docs, assumption 3)
// ---------------------------------------------------------------------------------------

#[test]
fn an_ai_title_record_is_a_native_title() {
    // The record real 2026-08 transcripts actually carry: `summary` is no longer written, and a
    // Session named only by `ai-title` used to fall all the way through to the folder name.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "ai",
        &[
            ai_title_line("ai", "Rewrite the auth flow"),
            user_line("ai", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "Rewrite the auth flow");
    assert!(
        !listing.title_is_derived,
        "Claude Code's own generated name is native, not derived"
    );
}

#[test]
fn a_rename_after_a_generated_title_wins_because_the_last_record_is_the_current_name() {
    // The file is append-only and the name is re-emitted on change, so "later" *is* "current".
    // This is the case the old first-wins rule got backwards: a user's `/rename` sat behind the
    // generated title forever.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "renamed",
        &[
            user_line("renamed", "/Users/u/git/proj"),
            ai_title_line("renamed", "Rewrite the auth flow"),
            custom_title_line("renamed", "auth, take three"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "auth, take three");
    assert!(
        !listing.title_is_derived,
        "the user's own name for the Session is native too"
    );
}

#[test]
fn an_agent_name_record_is_ignored_even_when_it_is_the_last_word_in_the_file() {
    // `agent-name` is dropped from the native set on purpose (ADR-0002 addendum, 2026-08-11):
    // every one of the 220 records on the census machine was an immediate echo of the title
    // record on the line before it, so it never carried information — and reading it last-wins
    // would let a *subagent's* name, if Claude Code ever wrote one under that type, rename the
    // Card after something that is not the Session. The fixture makes the echo disagree, which a
    // real one never does, precisely so the assertion can only pass by ignoring it.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "echoed",
        &[
            user_line("echoed", "/Users/u/git/proj"),
            custom_title_line("echoed", "auth, take three"),
            agent_name_line("echoed", "some subagent"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "auth, take three",
        "the Session's own title stands; the agent name is not read at all"
    );
    assert!(!listing.title_is_derived);
}

#[test]
fn a_lone_agent_name_record_is_not_a_title_at_all() {
    // Not merely outranked — unread. With nothing else naming the Session, the derived fallback
    // is what is left, exactly as if the record were not in the file.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "only-agent-name",
        &[
            agent_name_line("only-agent-name", "a name nobody asked for"),
            user_line("only-agent-name", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "hello");
    assert!(
        listing.title_is_derived,
        "an ignored record leaves the title as absent as it was before"
    );
}

#[test]
fn a_modern_title_beats_a_legacy_summary_before_it_and_after_it_alike() {
    // A `summary` names a conversation *branch leaf* — it carries a `leafUuid` — not the
    // Session's current name, so it is a fallback and not a competitor: position cannot make it
    // win. Both directions in one fixture, because "last wins" is exactly the rule that would
    // hand the second file to the wrong record.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "summary-first",
        &[
            user_line("summary-first", "/Users/u/git/proj"),
            summary_line("an old summary"),
            ai_title_line("summary-first", "the current name"),
        ],
    );
    home.transcript(
        "/Users/u/git/other",
        "summary-last",
        &[
            user_line("summary-last", "/Users/u/git/other"),
            ai_title_line("summary-last", "the current name"),
            summary_line("a branch leaf, written later"),
        ],
    );

    let observation = home.adapter().observe(NOW);

    let before = listing_for(&observation, "summary-first");
    assert_eq!(before.title, "the current name");
    assert!(!before.title_is_derived);
    let after = listing_for(&observation, "summary-last");
    assert_eq!(
        after.title, "the current name",
        "a legacy record written afterwards is still legacy, and still loses"
    );
    assert!(!after.title_is_derived);
}

#[test]
fn a_lone_legacy_summary_is_still_a_native_title_and_the_first_one_wins() {
    // Where no modern record exists anywhere in either window, the legacy record is all there is
    // and it is honoured — with the *first*-wins rule these transcripts have always been read
    // under, so nothing about a legacy title changes with this wave.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "legacy-only",
        &[
            user_line("legacy-only", "/Users/u/git/proj"),
            summary_line("an old summary"),
        ],
    );
    home.transcript(
        "/Users/u/git/other",
        "two-summaries",
        &[
            user_line("two-summaries", "/Users/u/git/other"),
            summary_line("the first summary"),
            summary_line("a second branch's summary"),
        ],
    );

    let observation = home.adapter().observe(NOW);

    let lone = listing_for(&observation, "legacy-only");
    assert_eq!(lone.title, "an old summary");
    assert!(!lone.title_is_derived);
    let two = listing_for(&observation, "two-summaries");
    assert_eq!(
        two.title, "the first summary",
        "a second summary is another branch's leaf, not a newer name for the Session"
    );
    assert!(!two.title_is_derived);
}

#[test]
fn a_blank_title_record_never_blanks_out_the_name_before_it() {
    // "Empty" is not something Claude Code has been observed to *mean* by a title record, so an
    // empty or whitespace-only one states no title and is passed over — the alternative is a Card
    // that goes nameless on the strength of a guess.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "blanked",
        &[
            user_line("blanked", "/Users/u/git/proj"),
            ai_title_line("blanked", "Rewrite the auth flow"),
            ai_title_line("blanked", "   "),
            custom_title_line("blanked", ""),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "Rewrite the auth flow");
    assert!(!listing.title_is_derived);
}

#[test]
fn a_transcript_whose_only_title_record_is_blank_falls_back_as_though_it_had_none() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "blank-only",
        &[
            ai_title_line("blank-only", "  \t "),
            user_line("blank-only", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "hello",
        "a blank record is not a title, so the derived fallback is what is left"
    );
    assert!(
        listing.title_is_derived,
        "and it must be flagged as derived, not passed off as Claude Code's own word"
    );
}

// ---------------------------------------------------------------------------------------
// observe: title text is scrubbed on the way in (QA finding, 2026-08-11)
// ---------------------------------------------------------------------------------------

/// Every character of a title that a terminal would read as a command rather than as text.
fn control_characters(title: &str) -> Vec<char> {
    title.chars().filter(|ch| ch.is_control()).collect()
}

#[test]
fn a_native_title_carrying_an_escape_sequence_is_stored_without_it() {
    // The QA repro, verbatim: a title record whose text holds a raw ESC, an OSC 0 payload and a
    // BEL. Stored as-is it reached the confirmation overlay — which renders through ratatui's
    // `Paragraph`, the one widget that does not filter control characters — and renamed
    // agentlemancer's own WezTerm pane, persistently. Another harness's file must never be able to
    // speak escape sequences to our terminal, so the bytes are gone before they are ever stored;
    // what is left is the harmless text that surrounded them.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "osc",
        &[
            ai_title_line("osc", "OSCTEST\u{1b}]0;PWNED-BY-TITLE\u{7}AFTER"),
            user_line("osc", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        control_characters(&listing.title),
        Vec::<char>::new(),
        "no control character survives into a stored title"
    );
    assert_eq!(listing.title, "OSCTEST]0;PWNED-BY-TITLEAFTER");
    assert!(
        !listing.title_is_derived,
        "scrubbing does not make Claude Code's own name agentlemancer's"
    );
}

#[test]
fn a_native_title_broken_by_a_newline_reads_as_two_words_not_one() {
    // The secondary finding: dropping a control character without collapsing whitespace fused the
    // words around it ("evil titleline two"). Native titles now get the same collapse the derived
    // path always had, so the words the user wrote stay words.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "fused",
        &[
            ai_title_line("fused", "evil title\nline two"),
            user_line("fused", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "evil title line two");
}

#[test]
fn a_native_title_that_is_nothing_but_control_characters_falls_back_as_though_it_had_none() {
    // A record that scrubs down to nothing states no name — the same standing a blank record has
    // always had, because the alternative is a Card that goes suddenly nameless on the strength of
    // somebody else's stray bytes.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "all-control",
        &[
            ai_title_line("all-control", "\u{1b}\u{7}\u{2}"),
            user_line("all-control", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "hello",
        "nothing survived the scrub, so the derived fallback is what is left"
    );
    assert!(listing.title_is_derived);
}

#[test]
fn a_native_title_keeps_its_emoji_including_the_joiner_that_holds_one_together() {
    // The scrub removes the Unicode format characters that *reorder or hide* text, and the bidi
    // override in this fixture is one of them. The zero-width joiner is not: it is what makes a
    // multi-codepoint emoji a single glyph, and dropping it would silently rewrite a name the user
    // chose into three separate faces.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "emoji",
        &[
            ai_title_line(
                "emoji",
                "ship it \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{202e}",
            ),
            user_line("emoji", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "ship it \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        "the joined family survives whole; the right-to-left override does not, and the word it \
         was is dropped rather than left as a dangling space"
    );
}

#[test]
fn a_very_long_native_title_is_kept_whole() {
    // The scrub is not a cap. The Finder searches the full title, and a QA pass found a Session by
    // typing the last seven characters of a 10,001-character one — which only works if every
    // character is still there. Only the *derived* fallback is capped, because that text is
    // agentlemancer's approximation rather than the harness's own word.
    let home = Home::new();
    let long: String = std::iter::repeat_n('x', 10_000).chain(['z']).collect();
    home.transcript(
        "/Users/u/git/proj",
        "long",
        &[
            ai_title_line("long", &long),
            user_line("long", "/Users/u/git/proj"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title.chars().count(), 10_001);
    assert_eq!(listing.title, long);
}

// ---------------------------------------------------------------------------------------
// observe: the head and tail scan windows
// ---------------------------------------------------------------------------------------

#[test]
fn a_title_past_the_head_window_is_recovered_from_the_tail() {
    // The record that names a long-running Session is written when the name changes, which is
    // wherever the conversation happened to be — routinely hundreds of kilobytes in. Head-only
    // scanning left every such Session showing its folder name.
    let home = Home::new();
    let content = format!(
        "{}\n{}{}\n",
        user_line("far", "/Users/u/git/proj"),
        filler_exactly(window()),
        ai_title_line("far", "a name written late")
    );
    home.raw_transcript("/Users/u/git/proj", "far", &content);

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "a name written late");
    assert!(!listing.title_is_derived);
    assert_eq!(
        listing.folder,
        PathBuf::from("/Users/u/git/proj"),
        "the folder still comes from the head, which is where a Session states its cwd"
    );
}

#[test]
fn the_tail_supersedes_the_head_because_it_is_later() {
    // Last-wins has to hold *across* the two windows, not merely inside each: the head's
    // generated title is the older record, and the tail's rename is the current name.
    let home = Home::new();
    let content = format!(
        "{}\n{}\n{}{}\n",
        user_line("both", "/Users/u/git/proj"),
        ai_title_line("both", "the older name"),
        filler_exactly(window()),
        custom_title_line("both", "the newer name")
    );
    home.raw_transcript("/Users/u/git/proj", "both", &content);

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "the newer name");
}

#[test]
fn the_tails_first_line_is_dropped_even_when_the_cut_leaves_valid_json_behind() {
    // The nasty one. The tail window opens at a byte offset, which lands inside a line; the
    // fixture is built so that the second half of that line is *itself* a well-formed
    // `custom-title` record. Parsing would accept it, and agentlemancer would have named the Session
    // out of the middle of somebody else's string. So the first line of a tail window is dropped
    // on principle, not on failing to parse.
    let home = Home::new();
    let decoy = custom_title_line("decoy", "CUT-DECOY");
    // Nothing in the tail but the decoy names the Session, so the *only* thing standing between
    // the user and a title read out of a severed line is the drop: if the decoy were honoured it
    // would supersede the head's real record, which is the whole hazard.
    let trailer_filler = filler_exactly(window() - decoy.len() - 1);
    let content = format!(
        // The space before the decoy is deliberate: every scanned line is trimmed before it is
        // parsed, so a cut that leaves *whitespace* in front of a well-formed object is a line
        // that parses no matter which byte the window opened on.
        "{}\n{}\n{}garbage-prefix- {decoy}\n{trailer_filler}",
        user_line("decoy", "/Users/u/git/proj"),
        ai_title_line("decoy", "the real current name"),
        filler_exactly(window()),
    );
    home.raw_transcript("/Users/u/git/proj", "decoy", &content);
    // The fixture's own arithmetic, checked rather than assumed: the tail window opens exactly on
    // the decoy's first byte.
    let cut = some(content.find(&decoy), "the decoy in the fixture");
    assert_eq!(
        content.len() - cut,
        window(),
        "the fixture must put the cut on the decoy's first byte"
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "the real current name",
        "half a record is not a record, however well it parses"
    );
}

#[test]
fn a_record_landing_exactly_on_the_window_boundary_is_not_lost() {
    // The other side of the same coin: when the cut happens to fall on a line boundary, the line
    // is whole and dropping it would throw away a perfectly good record. Same fixture arithmetic
    // as above, with the title record's own first byte on the boundary.
    let home = Home::new();
    let boundary = format!("{}\n", custom_title_line("boundary", "exactly on the line"));
    let trailer_filler = filler_exactly(window() - boundary.len());
    let content = format!(
        "{}\n{}{boundary}{trailer_filler}",
        user_line("boundary", "/Users/u/git/proj"),
        filler_exactly(window()),
    );
    home.raw_transcript("/Users/u/git/proj", "boundary", &content);
    let cut = some(content.find(&boundary), "the boundary line in the fixture");
    assert_eq!(
        content.len() - cut,
        window(),
        "the fixture must put the cut on the record's own first byte"
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "exactly on the line");
}

#[test]
fn one_line_longer_than_the_whole_window_is_read_around_not_crashed_on() {
    // A pasted file or a megabyte of tool output arrives as a single line. Neither window can
    // hold it: the head sees its beginning, the tail its end, and both halves are unparseable
    // fragments. What is on either side of it still reads.
    let home = Home::new();
    let content = format!(
        "{}\n{}\n{}\n",
        user_line("giant", "/Users/u/git/proj"),
        "z".repeat(window() * 2),
        ai_title_line("giant", "after the giant line")
    );
    home.raw_transcript("/Users/u/git/proj", "giant", &content);

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.folder, PathBuf::from("/Users/u/git/proj"));
    assert_eq!(listing.title, "after the giant line");
}

#[test]
fn a_giant_line_with_no_record_on_either_side_leaves_the_title_empty() {
    // The honest end of the same edge: nothing derivable in the head, nothing native in either
    // window, so the title stays empty and the UI's folder-name fallback is what shows. Not the
    // fragment, and not the folder name written in here as though Claude Code had said it.
    let home = Home::new();
    let content = format!(
        "{}\n{}\n",
        system_cwd_line("giant-mute", "/Users/u/git/proj"),
        "z".repeat(window() * 2),
    );
    home.raw_transcript("/Users/u/git/proj", "giant-mute", &content);

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.folder, PathBuf::from("/Users/u/git/proj"));
    assert_eq!(listing.title, "");
    assert!(!listing.title_is_derived);
}

// ---------------------------------------------------------------------------------------
// observe: what a derived title refuses to be built from
// ---------------------------------------------------------------------------------------

#[test]
fn a_compaction_carry_over_is_never_the_title() {
    // Claude Code injects its own "This session is being continued…" text as an ordinary user
    // line when a conversation is compacted. Deriving from it named every compacted Session the
    // same wrong thing — the most common wrong title on a real machine.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "compacted",
        &[compact_summary_line("compacted", "/Users/u/git/proj")],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(
        listing.title, "",
        "the boilerplate is the program talking about a previous conversation, not a prompt"
    );
    assert!(!listing.title_is_derived);
}

#[test]
fn the_first_real_prompt_after_a_compaction_carry_over_is_what_is_derived() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "resumed",
        &[
            compact_summary_line("resumed", "/Users/u/git/proj"),
            user_prompt_line("resumed", "/Users/u/git/proj", "carry on with the parser"),
        ],
    );

    let listing = one_listing(home.adapter().observe(NOW));

    assert_eq!(listing.title, "carry on with the parser");
    assert!(listing.title_is_derived);
}

#[test]
fn a_leading_command_wrapper_is_skipped_and_the_next_real_prompt_is_derived_sanitized_and_truncated()
 {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "wrapped",
        &[
            command_wrapper_line("wrapped", "/Users/u/git/proj"),
            user_prompt_line(
                "wrapped",
                "/Users/u/git/proj",
                "  This session   should\n\nget a fairly long derived title because  it \
                 exceeds the sixty character cap for sure  ",
            ),
        ],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => assert_eq!(
            listing.title, "This session should get a fairly long derived title because …",
            "whitespace collapsed to single spaces, capped at 60 chars, ellipsis on cut"
        ),
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn a_prompt_in_the_array_of_blocks_shape_is_derived_past_a_leading_tool_result_block() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "blocks",
        &[user_blocks_line(
            "blocks",
            "/Users/u/git/proj",
            "some earlier tool output",
            "add a dark mode toggle to the settings page",
        )],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => assert_eq!(
            listing.title, "add a dark mode toggle to the settings page",
            "the first `text` block is used, not the tool_result block ahead of it"
        ),
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn nothing_extractable_still_leaves_the_title_empty_rather_than_invented() {
    // A folder from a plain system line, a synthetic command wrapper, and an unparseable
    // line: no summary and no genuine user prompt anywhere in the scan window.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "nothing-here",
        &[
            system_cwd_line("nothing-here", "/Users/u/git/proj"),
            command_wrapper_line("nothing-here", "/Users/u/git/proj"),
            "not valid json at all".to_owned(),
        ],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => {
            assert_eq!(
                listing.title, "",
                "no summary, no real prompt to derive from — absence stays absence"
            );
            assert!(
                !listing.title_is_derived,
                "nothing was derived, so the flag must not claim otherwise"
            );
        }
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn truncation_of_multi_byte_text_lands_on_a_char_boundary() {
    let long_prompt = "🚀".repeat(70);
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "multibyte",
        &[user_prompt_line(
            "multibyte",
            "/Users/u/git/proj",
            &long_prompt,
        )],
    );

    let observation = home.adapter().observe(NOW);

    match observation.sessions.as_slice() {
        [listing] => {
            let expected = format!("{}{}", "🚀".repeat(60), "…");
            assert_eq!(
                listing.title, expected,
                "60 whole `char`s, never a byte sliced out of a multi-byte codepoint"
            );
        }
        other => panic!("expected one listing, got {other:?}"),
    }
}

#[test]
fn every_listed_session_carries_a_transcript_touch_signal_and_claims_nothing_more() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "touched",
        &[user_line("touched", "/Users/u/git/proj")],
    );

    let observation = home.adapter().observe(NOW);

    match signals_for(&observation, "touched").as_slice() {
        [signal] => {
            assert_eq!(signal.source, SignalSource::Transcript);
            assert_eq!(signal.evidence, Evidence::Touched);
            assert!(
                signal.observed_at.is_some(),
                "the mtime is the stamp; no clock is substituted"
            );
        }
        other => panic!("expected one transcript signal, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// observe: corroboration from sessions/<pid>.json
// ---------------------------------------------------------------------------------------

#[test]
fn a_status_file_contributes_a_pid_and_an_activity_signal() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "live",
        &[user_line("live", "/Users/u/git/proj")],
    );
    home.write(
        "sessions/4321.json",
        "{\"sessionId\":\"live\",\"cwd\":\"/Users/u/git/proj\",\"status\":\"busy\"}",
    );

    let observation = home.adapter().observe(NOW);
    let signals = signals_for(&observation, "live");

    let from_status: Vec<&&SessionSignal> = signals
        .iter()
        .filter(|signal| signal.source == SignalSource::StatusFile)
        .collect();
    assert_eq!(
        from_status.len(),
        2,
        "the pid and the reported activity are separate claims: {signals:?}"
    );
    assert!(
        from_status
            .iter()
            .any(|signal| matches!(signal.evidence, Evidence::Process { .. })),
        "{signals:?}"
    );
    assert!(
        from_status
            .iter()
            .any(|signal| signal.evidence == Evidence::Activity(ActivityHint::Working)),
        "`busy` is the one status this agentlemancer has been taught: {signals:?}"
    );
}

#[test]
fn an_unrecognized_status_value_is_kept_verbatim_instead_of_mapped_to_a_state() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "odd",
        &[user_line("odd", "/Users/u/git/proj")],
    );
    home.write(
        "sessions/99.json",
        "{\"sessionId\":\"odd\",\"cwd\":\"/Users/u/git/proj\",\"status\":\"compacting\"}",
    );

    let observation = home.adapter().observe(NOW);

    assert!(
        signals_for(&observation, "odd").iter().any(|signal| {
            signal.evidence
                == Evidence::Activity(ActivityHint::Unrecognized {
                    found: "compacting".to_owned(),
                })
        }),
        "a status agentlemancer has not been taught must be visible, never mapped: {:?}",
        observation.signals
    );
}

#[test]
fn a_status_file_for_an_unknown_session_still_reports_its_signals() {
    // The pid file may name a Session whose transcript has not been flushed yet. Dropping the
    // signal would lose the only liveness evidence there is; reconcile decides what to make of
    // a signal with no listing.
    let home = Home::new();
    home.write("projects/-Users-u-git-proj/.keep", "");
    home.write(
        "sessions/17.json",
        "{\"sessionId\":\"unlisted\",\"cwd\":\"/Users/u/git/proj\",\"status\":\"busy\"}",
    );

    let observation = home.adapter().observe(NOW);

    assert!(!listed(&observation, "unlisted"));
    assert!(
        !signals_for(&observation, "unlisted").is_empty(),
        "expected a non-empty result"
    );
}

#[test]
fn an_unreadable_status_file_is_skipped_and_the_catalog_survives() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "fine",
        &[user_line("fine", "/Users/u/git/proj")],
    );
    let broken = home.write("sessions/7.json", "{not json at all");

    let observation = home.adapter().observe(NOW);

    assert!(
        listed(&observation, "fine"),
        "one bad file must not blank the sidebar"
    );
    assert!(
        observation
            .skipped
            .iter()
            .any(|skipped| skipped.path == broken),
        "{:?}",
        observation.skipped
    );
}

#[test]
fn a_status_file_whose_name_is_not_a_pid_is_skipped_with_what_was_expected() {
    let home = Home::new();
    home.write("projects/-Users-u-git-proj/.keep", "");
    let odd = home.write(
        "sessions/not-a-pid.json",
        "{\"sessionId\":\"x\",\"status\":\"busy\"}",
    );

    let observation = home.adapter().observe(NOW);

    match observation
        .skipped
        .iter()
        .find(|skipped| skipped.path == odd)
    {
        Some(skipped) => assert!(!skipped.expected.is_empty(), "{skipped:?}"),
        None => panic!(
            "a claimed `sessions/*.json` that cannot be read must be recorded: {:?}",
            observation.skipped
        ),
    }
}

// ---------------------------------------------------------------------------------------
// observe: hostile input
// ---------------------------------------------------------------------------------------

#[test]
fn a_garbage_transcript_is_skipped_never_fabricated_into_a_session() {
    let home = Home::new();
    let garbage = home.write(
        "projects/-Users-u-git-proj/broken.jsonl",
        &format!("\u{0}\u{1}not json {}\n", "x".repeat(4_000)),
    );

    let observation = home.adapter().observe(NOW);

    assert_eq!(observation.reach, HarnessReach::Read);
    assert!(!listed(&observation, "broken"));
    match observation
        .skipped
        .iter()
        .find(|skipped| skipped.path == garbage)
    {
        Some(skipped) => assert_eq!(
            skipped.found,
            briefly(&skipped.found),
            "a finding is capped through the crate's own truncation, never dumped whole"
        ),
        None => panic!("a claimed transcript that cannot be read must be recorded"),
    }
}

#[test]
fn an_empty_transcript_is_skipped() {
    let home = Home::new();
    home.write("projects/-Users-u-git-proj/empty.jsonl", "");

    let observation = home.adapter().observe(NOW);

    assert!(!listed(&observation, "empty"));
    assert_eq!(observation.skipped.len(), 1, "{:?}", observation.skipped);
}

#[test]
fn foreign_files_are_ignored_rather_than_reported_as_skipped_sessions() {
    // The rule the module documents: only `projects/*/*.jsonl` and `sessions/*.json` are
    // *claimed*, so an editor's leftovers are not a degradation to report — while anything
    // claimed and unreadable always is.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "real",
        &[user_line("real", "/Users/u/git/proj")],
    );
    home.write("projects/-Users-u-git-proj/README.md", "notes");
    home.write("projects/-Users-u-git-proj/.DS_Store", "junk");
    home.write("projects/-Users-u-git-proj/nested/deeper.jsonl", "{}");
    home.write("sessions/README.txt", "notes");

    let observation = home.adapter().observe(NOW);

    assert!(listed(&observation, "real"));
    assert!(
        observation.skipped.is_empty(),
        "unclaimed files are ignored, not reported: {:?}",
        observation.skipped
    );
}

#[test]
fn a_missing_projects_directory_is_absent_not_an_empty_catalog() {
    let home = Home::new();

    let observation = home.adapter().observe(NOW);

    assert_eq!(
        observation.reach,
        HarnessReach::Absent {
            path: home.adapter().transcripts_root(),
        },
        "\"Claude Code has never run\" and \"we could not look\" are different claims"
    );
    assert!(
        observation.sessions.is_empty(),
        "expected `observation.sessions` to be empty, got {:?}",
        observation.sessions
    );
}

#[test]
fn a_projects_path_that_is_not_a_directory_is_unreadable_not_absent() {
    let home = Home::new();
    home.write("projects", "someone put a file here");

    let observation = home.adapter().observe(NOW);

    match observation.reach {
        HarnessReach::Unreadable {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, home.adapter().transcripts_root());
            assert!(!expected.is_empty(), "`expected` must not be empty");
            assert!(!found.is_empty(), "`found` must not be empty");
        }
        other => panic!("expected Unreadable, got {other:?}"),
    }
}

#[test]
fn a_missing_sessions_directory_is_not_a_reach_problem() {
    // Corroboration only: no running Claude Code means no status files, which says nothing at
    // all about the Catalog.
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "only-one",
        &[user_line("only-one", "/Users/u/git/proj")],
    );

    let observation = home.adapter().observe(NOW);

    assert_eq!(observation.reach, HarnessReach::Read);
    assert!(listed(&observation, "only-one"));
}

#[test]
fn observing_creates_nothing_in_the_observed_tree() {
    let home = Home::new();

    let _ = home.adapter().observe(NOW);

    assert!(
        !home.claude_home().exists(),
        "observe is read-only: it must not bring another program's directories into existence"
    );
}

// ---------------------------------------------------------------------------------------
// Integration: planning
// ---------------------------------------------------------------------------------------

#[test]
fn planning_writes_nothing_and_shows_the_whole_file_it_would_write() {
    let home = Home::new();

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning an install with no settings file",
    );

    let (path, before, after) = single_write(&plan);
    assert_eq!(plan.harness, HarnessKind::ClaudeCode);
    assert_eq!(path, home.adapter().settings_path());
    assert_eq!(before, None, "there was no settings file");
    assert_eq!(
        home.read_settings(),
        None,
        "planning must not have written anything"
    );

    let settings = parsed(&after);
    for event in HOOK_EVENTS {
        assert_eq!(
            commands_for(&settings, event),
            vec![home.hook_command()],
            "{event} must be configured exactly once"
        );
    }
    assert!(after.ends_with('\n'), "written files end with a newline");
}

#[test]
fn planning_preserves_every_field_the_installer_does_not_know() {
    let home = Home::new();
    home.settings(
        "{\n  \"model\": \"opus\",\n  \"env\": {\"FOO\": \"bar\"},\n  \
         \"somethingNew\": [1, 2, {\"deep\": true}]\n}\n",
    );

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning into a config with unknown fields",
    );

    let (_, _, after) = single_write(&plan);
    let settings = parsed(&after);
    assert_eq!(
        settings.get("model"),
        Some(&Value::String("opus".to_owned()))
    );
    assert_eq!(
        settings.get("env"),
        Some(&parsed("{\"FOO\":\"bar\"}")),
        "a struct-shaped parse would have dropped this"
    );
    assert_eq!(
        settings.get("somethingNew"),
        Some(&parsed("[1,2,{\"deep\":true}]"))
    );
}

#[test]
fn planning_leaves_another_tools_hooks_exactly_where_they_are() {
    let home = Home::new();
    home.settings(
        "{\"hooks\":{\
           \"PreToolUse\":[{\"matcher\":\"Bash\",\"hooks\":[{\"type\":\"command\",\
             \"command\":\"my-linter\"}]}],\
           \"Stop\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"notify-send done\"}]}]\
         }}",
    );

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning next to foreign hooks",
    );

    let (_, _, after) = single_write(&plan);
    let settings = parsed(&after);
    assert_eq!(
        commands_for(&settings, "PreToolUse"),
        vec!["my-linter".to_owned(), home.hook_command()],
        "a stranger's `Bash` matcher group is left exactly as it is, and agentlemancer's own          `AskUserQuestion` group is appended after it (ADR-0006)"
    );
    assert_eq!(
        commands_for(&settings, "Stop"),
        vec!["notify-send done".to_owned(), home.hook_command()],
        "a stranger's hook is preserved, in place, and ours is added"
    );
}

#[test]
fn an_already_installed_integration_plans_no_writes_at_all() {
    let home = Home::new();
    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning the first install",
    );
    ok(
        home.adapter().apply_integration(&plan),
        "applying the first install",
    );
    let installed = some(home.read_settings(), "the settings file after install");

    let again = ok(
        home.adapter().plan_integration_install(),
        "planning an already-installed integration",
    );

    assert!(
        again.is_already_installed(),
        "the user must be told it was already installed, not shown a no-op diff: {:?}",
        again.writes
    );
    assert_eq!(home.read_settings(), Some(installed));
}

#[test]
fn an_installed_integration_is_recognized_across_a_moved_agentlemancer_binary() {
    // The upgrade case: the same hook, installed by an agentlemancer that lived elsewhere. It must
    // be replaced in place, never duplicated.
    let home = Home::new();
    home.settings(&format!(
        "{{\"hooks\":{{\"Stop\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}}]}}}}",
        json_string("'/an/older/agentlemancer' 'hook' 'claude' '--events-root' '/old/events'")
    ));

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning over an older installation",
    );

    let (_, _, after) = single_write(&plan);
    assert_eq!(
        commands_for(&parsed(&after), "Stop"),
        vec![home.hook_command()],
        "the old entry is replaced, not joined by a second one"
    );
}

#[test]
fn re_installing_over_an_equivalent_config_writes_nothing_whatever_its_formatting() {
    // Idempotence is semantic: the same document, four-space indented, with the keys in the
    // user's order, is already installed. Rewriting it to say the same thing differently is
    // churn the user never asked for.
    let home = Home::new();
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "applying");
    let installed = parsed(&some(home.read_settings(), "settings after install"));
    let reformatted = format!(
        "{}\n",
        ok(
            serde_json::to_string_pretty(&installed),
            "re-serializing the installed config"
        )
        .replace("\n  ", "\n    ")
    );
    home.settings(&reformatted);

    let again = ok(
        home.adapter().plan_integration_install(),
        "planning over an equivalent but differently formatted config",
    );

    assert!(
        again.is_already_installed(),
        "a config that already says this is installed, however it is spelled: {:?}",
        again.writes
    );
    assert_eq!(
        home.read_settings(),
        Some(reformatted),
        "and the user's own formatting survives untouched"
    );
}

#[test]
fn an_agentlemancer_entry_under_an_event_agentlemancer_never_installs_aborts_the_install() {
    // Drift, not a stranger's content: agentlemancer only writes HOOK_EVENTS, so this entry was
    // moved. Merging around it would leave it firing forever while install reported success.
    let home = Home::new();
    let original = format!(
        "{{\"hooks\":{{\"PreCompact\":[{{\"matcher\":\"manual\",\"hooks\":[{{\"type\":\"command\",\
         \"command\":{}}}]}}]}}}}",
        json_string(&home.hook_command())
    );
    home.settings(&original);

    let error = failure(
        home.adapter().plan_integration_install(),
        "planning with an agentlemancer entry under a foreign event",
    );

    match error {
        IntegrationError::ConfigUnexpected {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, home.adapter().settings_path());
            assert!(expected.contains("SessionStart"), "{expected}");
            assert!(found.contains("PreCompact"), "position: {found}");
            assert!(found.contains("uninstall claude"), "remedy: {found}");
        }
        other => panic!("expected ConfigUnexpected, got {other:?}"),
    }
    assert_eq!(
        home.read_settings(),
        Some(original),
        "the user's config must be byte-for-byte unchanged"
    );
}

#[test]
fn the_remedy_for_a_moved_entry_works_uninstall_then_install() {
    let home = Home::new();
    home.settings(&format!(
        "{{\"hooks\":{{\"PreCompact\":[{{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}}]}}}}",
        json_string(&home.hook_command())
    ));

    ok(home.adapter().uninstall_integration(), "uninstalling");
    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning after the sweep",
    );
    ok(home.adapter().apply_integration(&plan), "applying");

    let settings = parsed(&some(home.read_settings(), "settings after re-install"));
    assert_eq!(
        commands_for(&settings, "PreCompact"),
        Vec::<String>::new(),
        "uninstall sweeps agentlemancer entries under every event, which is what makes the \
         remedy honest"
    );
    for event in HOOK_EVENTS {
        assert_eq!(commands_for(&settings, event), vec![home.hook_command()]);
    }
}

#[test]
fn an_unparseable_config_aborts_untouched() {
    let home = Home::new();
    let original = "{\"model\": \"opus\",}\n";
    home.settings(original);

    let error = failure(
        home.adapter().plan_integration_install(),
        "planning against invalid JSON",
    );

    match error {
        IntegrationError::ConfigUnparseable {
            path,
            expected,
            found,
        } => {
            assert_eq!(path, home.adapter().settings_path());
            assert!(!expected.is_empty(), "`expected` must not be empty");
            assert!(!found.is_empty(), "`found` must not be empty");
        }
        other => panic!("expected ConfigUnparseable, got {other:?}"),
    }
    assert_eq!(home.read_settings(), Some(original.to_owned()));
}

#[test]
fn a_config_shape_the_installer_will_not_edit_aborts_untouched() {
    for original in [
        "[]",
        "{\"hooks\": 42}",
        "{\"hooks\": {\"Stop\": \"not an array\"}}",
        "{\"hooks\": {\"Stop\": [\"not an object\"]}}",
        "{\"hooks\": {\"Stop\": [{\"hooks\": \"not an array\"}]}}",
        "{\"hooks\": {\"Stop\": [{\"hooks\": [{\"type\":\"command\",\"command\":7}]}]}}",
    ] {
        let home = Home::new();
        home.settings(original);

        let error = failure(
            home.adapter().plan_integration_install(),
            &format!("planning against {original}"),
        );

        assert!(
            matches!(error, IntegrationError::ConfigUnexpected { .. }),
            "{original} must abort as unexpected, got {error:?}"
        );
        assert_eq!(
            home.read_settings(),
            Some(original.to_owned()),
            "the user's config must be byte-for-byte unchanged"
        );
    }
}

#[test]
fn two_agentlemancer_entries_for_one_event_are_refused_rather_than_guessed_between() {
    let home = Home::new();
    let original = format!(
        "{{\"hooks\":{{\"Stop\":[\
           {{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}},\
           {{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}}\
         ]}}}}",
        json_string("'/a/agentlemancer' 'hook' 'claude' '--events-root' '/one'"),
        json_string("'/b/agentlemancer' 'hook' 'claude' '--events-root' '/two'")
    );
    home.settings(&original);

    let error = failure(
        home.adapter().plan_integration_install(),
        "planning over a doubled installation",
    );

    assert!(
        matches!(error, IntegrationError::ConfigUnexpected { .. }),
        "{error:?}"
    );
    assert_eq!(home.read_settings(), Some(original));
}

// ---------------------------------------------------------------------------------------
// Integration: applying
// ---------------------------------------------------------------------------------------

#[test]
fn applying_writes_exactly_the_content_the_user_was_shown() {
    let home = Home::new();
    home.settings("{\"model\":\"opus\"}\n");
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    let (_, _, after) = single_write(&plan);

    ok(home.adapter().apply_integration(&plan), "applying the plan");

    assert_eq!(home.read_settings(), Some(after));
}

#[test]
fn applying_twice_is_a_no_op() {
    let home = Home::new();
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "first apply");
    let installed = some(home.read_settings(), "settings after the first apply");

    ok(home.adapter().apply_integration(&plan), "second apply");

    assert_eq!(home.read_settings(), Some(installed));
}

#[test]
fn a_config_edited_between_plan_and_apply_aborts_untouched() {
    let home = Home::new();
    home.settings("{\"model\":\"opus\"}\n");
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    let edited = "{\"model\":\"opus\",\"env\":{\"NEW\":\"1\"}}\n";
    home.settings(edited);

    let error = failure(
        home.adapter().apply_integration(&plan),
        "applying a plan the user's edit invalidated",
    );

    assert!(
        matches!(error, IntegrationError::PlanStale { .. }),
        "{error:?}"
    );
    assert_eq!(
        home.read_settings(),
        Some(edited.to_owned()),
        "nothing written — the user re-runs install"
    );
}

// ---------------------------------------------------------------------------------------
// Integration: uninstalling
// ---------------------------------------------------------------------------------------

#[test]
fn uninstall_removes_exactly_what_install_wrote_and_leaves_prior_content_intact() {
    let home = Home::new();
    home.settings(
        "{\"model\":\"opus\",\"hooks\":{\"Stop\":[{\"hooks\":[{\"type\":\"command\",\
         \"command\":\"notify-send done\"}]}]}}",
    );
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "applying");

    ok(home.adapter().uninstall_integration(), "uninstalling");

    let settings = parsed(&some(home.read_settings(), "settings after uninstall"));
    assert_eq!(
        settings.get("model"),
        Some(&Value::String("opus".to_owned()))
    );
    assert_eq!(
        commands_for(&settings, "Stop"),
        vec!["notify-send done"],
        "the user's own hook survives"
    );
    for event in HOOK_EVENTS {
        assert!(
            !commands_for(&settings, event).contains(&home.hook_command()),
            "{event} still holds an agentlemancer entry"
        );
    }
}

#[test]
fn uninstall_leaves_no_empty_containers_behind() {
    let home = Home::new();
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "applying");

    ok(home.adapter().uninstall_integration(), "uninstalling");

    let settings = parsed(&some(home.read_settings(), "settings after uninstall"));
    assert_eq!(
        settings.get("hooks"),
        None,
        "an empty `hooks` object left behind is residue install created"
    );
}

#[test]
fn uninstall_leaves_containers_the_user_emptied_themselves_alone() {
    // "Removes exactly what install wrote": an empty array and an empty matcher group the user
    // wrote are not install's residue, so they survive an uninstall that does remove agentlemancer's
    // entries from the events around them.
    let home = Home::new();
    home.settings("{\"hooks\":{\"PreCompact\":[],\"SubagentStop\":[{\"hooks\":[]}]}}");
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "applying");

    ok(home.adapter().uninstall_integration(), "uninstalling");

    let settings = parsed(&some(home.read_settings(), "settings after uninstall"));
    let hooks = some(settings.get("hooks"), "the surviving `hooks` object");
    assert_eq!(
        hooks.get("PreCompact"),
        Some(&parsed("[]")),
        "the user's own empty array is not agentlemancer's to tidy"
    );
    assert_eq!(
        hooks.get("SubagentStop"),
        Some(&parsed("[{\"hooks\":[]}]")),
        "nor is the user's own empty matcher group"
    );
    for event in HOOK_EVENTS {
        assert_eq!(
            commands_for(&settings, event),
            Vec::<String>::new(),
            "{event} still holds a hook entry"
        );
    }
}

#[test]
fn uninstalling_what_was_never_installed_changes_nothing_at_all() {
    let home = Home::new();
    let original = "{\n    \"model\": \"opus\"\n}\n";
    home.settings(original);

    ok(
        home.adapter().uninstall_integration(),
        "uninstalling an absent integration",
    );
    ok(home.adapter().uninstall_integration(), "uninstalling again");

    assert_eq!(
        home.read_settings(),
        Some(original.to_owned()),
        "not even the user's indentation may be rewritten by a no-op uninstall"
    );
}

#[test]
fn uninstalling_with_no_settings_file_succeeds() {
    let home = Home::new();

    ok(
        home.adapter().uninstall_integration(),
        "uninstalling with no config at all",
    );

    assert_eq!(home.read_settings(), None, "no file is conjured");
}

#[test]
fn uninstall_reports_a_config_it_cannot_read_rather_than_rewriting_it() {
    let home = Home::new();
    let original = "{\"hooks\": }";
    home.settings(original);

    let error = failure(
        home.adapter().uninstall_integration(),
        "uninstalling from invalid JSON",
    );

    assert!(
        matches!(error, IntegrationError::ConfigUnparseable { .. }),
        "{error:?}"
    );
    assert_eq!(home.read_settings(), Some(original.to_owned()));
}

// ---------------------------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------------------------

#[test]
fn rename_is_refused_honestly_rather_than_reported_as_done() {
    let home = Home::new();

    let error = failure(
        home.adapter()
            .rename_session(&SessionId::new("abc".to_owned()), "new title"),
        "renaming a Claude Code session natively",
    );

    assert!(!error.retriable(), "there is nothing to retry: {error}");
    let message = error.to_string();
    assert!(message.contains("claude-code"), "{message}");
    assert!(
        message.contains("alias"),
        "the user must learn the local alias still applies: {message}"
    );
}

// ---------------------------------------------------------------------------------------
// ADR-0006: the three added hooks, and the matcher one of them carries.
// ---------------------------------------------------------------------------------------

#[test]
fn the_installed_event_set_is_add_only_and_holds_the_three_adr_0006_hooks() {
    // ONE-WAY DOOR by consequence: these names are written into users' `settings.json` and keep
    // firing forever. Removing one is uninstalling it, not forgetting it — so this test is
    // where a shrinking set is noticed.
    for event in [
        "SessionStart",
        "UserPromptSubmit",
        "Stop",
        "SessionEnd",
        "Notification",
    ] {
        assert!(
            HOOK_EVENTS.contains(&event),
            "{event} has been installed in the field since ADR-0002"
        );
    }
    for event in ["PostToolUse", "PreToolUse", "PermissionRequest"] {
        assert!(HOOK_EVENTS.contains(&event), "ADR-0006 installs {event}");
    }
    assert_eq!(
        HOOK_EVENTS.len(),
        8,
        "a ninth event is a one-way-door decision, not an edit"
    );
}

#[test]
fn pre_tool_use_is_matched_to_the_questionnaire_and_post_tool_use_to_every_tool_but_the_two_that_detach()
 {
    // The matcher is a narrowing spent inside the user's own session: `PreToolUse` unmatched
    // would invoke the reporter on every tool call for a signal the fold discards; `PostToolUse`
    // matching `WebFetch` or `WebSearch` keeps Claude Code from detaching them (Arc 21 D5).
    for event in HOOK_EVENTS {
        let expected = match event {
            "PreToolUse" => Some(ASK_USER_QUESTION_MATCHER),
            "PostToolUse" => Some(POST_TOOL_USE_MATCHER),
            _ => None,
        };
        assert_eq!(matcher_for(event), expected, "{event}");
    }
    assert_eq!(
        ASK_USER_QUESTION_MATCHER, "AskUserQuestion",
        "the settings file and `events_fold`'s own comparison have to say the same word"
    );
}

/// A `settings.json` whose `PostToolUse` holds `groups` (JSON text with `ENTRY` standing for
/// agentlemancer's own entry) and nothing else.
fn post_tool_use_settings(home: &Home, groups: &str) -> String {
    let entry = format!(
        "{{\"type\":\"command\",\"command\":{}}}",
        json_string(&home.hook_command())
    );
    format!(
        "{{\"hooks\":{{\"PostToolUse\":[{}]}}}}",
        groups.replace("ENTRY", &entry)
    )
}

#[test]
fn an_older_unmatched_post_tool_use_group_is_narrowed_in_place_and_a_users_group_is_untouched() {
    // The shape every install before the narrowing wrote: agentlemancer's entry alone in a group
    // with no matcher. Re-running install sets the matcher on that group where it stands; the
    // user's own unmatched group before it keeps firing for every tool, as they wrote it.
    let home = Home::new();
    home.settings(&post_tool_use_settings(
        &home,
        "{\"hooks\":[{\"type\":\"command\",\"command\":\"log-tool\"}]},{\"hooks\":[ENTRY]}",
    ));
    assert_eq!(
        events_off_their_matcher(
            &parsed(&some(home.read_settings(), "the older settings")),
            HarnessKind::ClaudeCode
        ),
        vec!["PostToolUse"],
        "doctor's reading of the older install"
    );

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning over it",
    );
    ok(home.adapter().apply_integration(&plan), "applying");

    let settings = parsed(&some(home.read_settings(), "settings after the upgrade"));
    let groups = some(
        settings
            .get("hooks")
            .and_then(|hooks| hooks.get("PostToolUse"))
            .and_then(Value::as_array),
        "the PostToolUse groups",
    );
    assert_eq!(
        groups.len(),
        2,
        "narrowed in place, not appended: {groups:?}"
    );
    assert_eq!(
        groups[0].get("matcher"),
        None,
        "the user's own group keeps no matcher"
    );
    assert_eq!(
        groups[1].get("matcher").and_then(Value::as_str),
        Some(POST_TOOL_USE_MATCHER)
    );
    assert_eq!(
        commands_for(&settings, "PostToolUse"),
        vec!["log-tool".to_owned(), home.hook_command()]
    );
    assert!(
        events_off_their_matcher(&settings, HarnessKind::ClaudeCode).is_empty(),
        "nothing left for doctor to report"
    );

    let again = ok(home.adapter().plan_integration_install(), "planning again");
    ok(home.adapter().apply_integration(&again), "applying again");
    assert_eq!(
        parsed(&some(
            home.read_settings(),
            "settings after a second install"
        )),
        settings,
        "a second install changes nothing"
    );
}

#[test]
fn a_post_tool_use_entry_sharing_an_unmatched_group_or_under_another_matcher_aborts_untouched() {
    // Narrowing a group that also holds a user's hook would narrow theirs, and an entry under a
    // matcher agentlemancer never wrote is drift: both are refused with the remedy, byte-for-byte
    // unchanged.
    for groups in [
        "{\"hooks\":[{\"type\":\"command\",\"command\":\"log-tool\"},ENTRY]}",
        "{\"matcher\":\"Bash\",\"hooks\":[ENTRY]}",
        "{\"matcher\":\"\",\"hooks\":[ENTRY]}",
    ] {
        let home = Home::new();
        let original = post_tool_use_settings(&home, groups);
        home.settings(&original);

        let error = failure(
            home.adapter().plan_integration_install(),
            "planning over a PostToolUse entry it will not narrow",
        );
        match error {
            IntegrationError::ConfigUnexpected {
                expected, found, ..
            } => {
                assert!(
                    expected.contains(POST_TOOL_USE_MATCHER),
                    "{groups}: {expected}"
                );
                assert!(
                    found.contains("uninstall claude"),
                    "{groups}: remedy: {found}"
                );
            }
            other => panic!("{groups}: expected ConfigUnexpected, got {other:?}"),
        }
        assert_eq!(home.read_settings(), Some(original), "{groups}: unchanged");
        assert_eq!(
            events_off_their_matcher(
                &parsed(&some(home.read_settings(), "the settings")),
                HarnessKind::ClaudeCode
            ),
            vec!["PostToolUse"],
            "{groups}: doctor names it"
        );
    }
}

#[test]
fn installing_writes_each_events_matcher_on_its_group_and_on_no_other() {
    let home = Home::new();

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning a fresh install",
    );
    ok(home.adapter().apply_integration(&plan), "applying");

    let settings = parsed(&some(home.read_settings(), "settings after install"));
    let hooks = some(settings.get("hooks"), "the hooks object");
    for event in HOOK_EVENTS {
        assert_eq!(
            commands_for(&settings, event),
            vec![home.hook_command()],
            "{event} holds exactly agentlemancer's reporter"
        );
        let matcher = hooks
            .get(event)
            .and_then(|groups| groups.as_array())
            .and_then(|groups| groups.first())
            .and_then(|group| group.get("matcher"))
            .and_then(Value::as_str);
        assert_eq!(
            matcher,
            matcher_for(event),
            "{event}: agentlemancer writes a matcher key only where it means one"
        );
    }
}

#[test]
fn re_running_install_over_the_five_older_hooks_adds_the_three_new_ones_in_place() {
    // The migration every user performs: an installation from before ADR-0006 is recognized as
    // agentlemancer's own (across binary paths and versions), kept exactly where it sits among the
    // user's other hooks, and joined by the three new events.
    let home = Home::new();
    let older = format!(
        "{{\"hooks\":{{\
           \"Stop\":[\
             {{\"hooks\":[{{\"type\":\"command\",\"command\":\"notify-send done\"}}]}},\
             {{\"hooks\":[{{\"type\":\"command\",\"command\":{}}}]}}\
           ]\
         }}}}",
        json_string("/somewhere/else/agentlemancer hook claude")
    );
    home.settings(&older);

    let plan = ok(
        home.adapter().plan_integration_install(),
        "planning over an older installation",
    );
    ok(home.adapter().apply_integration(&plan), "applying");

    let settings = parsed(&some(home.read_settings(), "settings after migration"));
    assert_eq!(
        commands_for(&settings, "Stop"),
        vec!["notify-send done".to_owned(), home.hook_command()],
        "the old entry is replaced in place, after the user's own hook, not appended again"
    );
    for event in ["PostToolUse", "PreToolUse", "PermissionRequest"] {
        assert_eq!(
            commands_for(&settings, event),
            vec![home.hook_command()],
            "{event} is added by re-running install"
        );
    }
}

#[test]
fn an_agentlemancer_pre_tool_use_entry_under_the_wrong_matcher_aborts_untouched() {
    // Drift agentlemancer will not migrate around: an entry of ours under `PreToolUse` in a group
    // agentlemancer did not write is firing on a narrowing we did not choose — an unmatched one
    // fires on *every* tool call. Moving it would be a multi-step edit of another harness's
    // file decided from a shape we never wrote, so install refuses with the remedy.
    for group in [
        "{\"hooks\":[ENTRY]}",
        "{\"matcher\":\"Bash\",\"hooks\":[ENTRY]}",
    ] {
        let home = Home::new();
        let entry = format!(
            "{{\"type\":\"command\",\"command\":{}}}",
            json_string(&home.hook_command())
        );
        let original = format!(
            "{{\"hooks\":{{\"PreToolUse\":[{}]}}}}",
            group.replace("ENTRY", &entry)
        );
        home.settings(&original);

        let error = failure(
            home.adapter().plan_integration_install(),
            "planning over a mismatched matcher",
        );

        match error {
            IntegrationError::ConfigUnexpected {
                expected, found, ..
            } => {
                assert!(expected.contains("AskUserQuestion"), "{expected}");
                assert!(found.contains("uninstall claude"), "remedy: {found}");
            }
            other => panic!("expected ConfigUnexpected, got {other:?}"),
        }
        assert_eq!(
            home.read_settings(),
            Some(original),
            "and the user's config is byte-for-byte unchanged"
        );
    }
}

#[test]
fn uninstall_removes_the_matcher_group_it_wrote_along_with_the_entry_inside_it() {
    let home = Home::new();
    let plan = ok(home.adapter().plan_integration_install(), "planning");
    ok(home.adapter().apply_integration(&plan), "applying");

    ok(home.adapter().uninstall_integration(), "uninstalling");

    let settings = parsed(&some(home.read_settings(), "settings after uninstall"));
    assert_eq!(
        settings.get("hooks"),
        None,
        "the matcher group is install's own residue, and goes with it"
    );
}

// ---------------------------------------------------------------------------------------
// Lineage (`ADR-0012`) — what this adapter *observes*; the predicate itself is
// `agentlemancer_core::lineage`'s, and is proven against these facts there.
// ---------------------------------------------------------------------------------------

/// A record uuid of the real shape — 36 characters of hex and dashes — derived from a short
/// label so the fixtures stay readable.
///
/// Shape matters: the adapter refuses a uuid that is not 36 hex-or-dash characters, because the
/// confirmation probe is a substring search and a one-character "uuid" would be found inside every
/// transcript on the machine (`ADR-0012`, and this file's degenerate-uuid test). Every label maps
/// to a distinct string of the same length, so no fixture uuid can be a substring of another.
fn uuid_shaped(label: &str) -> String {
    let hash = |salt: u8| -> u64 {
        let mut acc: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in label.as_bytes().iter().chain(std::iter::once(&salt)) {
            acc ^= u64::from(*byte);
            acc = acc.wrapping_mul(0x0000_0100_0000_01b3);
        }
        acc
    };
    let (high, low) = (hash(0), hash(1));
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        high >> 32,
        (high >> 16) & 0xffff,
        high & 0xffff,
        low >> 48,
        low & 0xffff_ffff_ffff,
    )
}

/// One record of a transcript: its own `uuid` (spelled as a short label, written out in the real
/// 36-character shape by [`uuid_shaped`]), and — for the records a fork copies — the
/// `snake_case` `session_id` of the file they were copied *from*.
///
/// `sessionId` (camelCase) is always the file's own id, because that is the field a copy
/// rewrites. Both being present, with different values, is exactly the shape the probe found.
fn record(session: &str, cwd: &str, uuid: &str, copied_from: Option<&str>) -> String {
    record_with_raw_uuid(session, cwd, &uuid_shaped(uuid), copied_from)
}

/// [`record`], with the `uuid` field written **verbatim** — for the fixtures whose whole point is
/// a uuid of the wrong shape.
fn record_with_raw_uuid(session: &str, cwd: &str, uuid: &str, copied_from: Option<&str>) -> String {
    let carried = match copied_from {
        Some(origin) => format!(",\"session_id\":{}", json_string(origin)),
        None => String::new(),
    };
    format!(
        "{{\"parentUuid\":null,\"sessionId\":{},\"cwd\":{},\"type\":\"user\",\
         \"message\":{{\"role\":\"user\",\"content\":\"hello\"}},\"uuid\":{}{carried},\
         \"timestamp\":\"2026-08-05T09:00:00.000Z\"}}",
        json_string(session),
        json_string(cwd),
        json_string(uuid),
    )
}

fn facts_for<'a>(
    observation: &'a HarnessObservation,
    session: &str,
) -> &'a agentlemancer_core::lineage::LineageFacts {
    match observation
        .lineage
        .iter()
        .find(|facts| facts.id.session.as_str() == session)
    {
        Some(facts) => facts,
        None => panic!("no lineage facts for {session}"),
    }
}

/// The folder every lineage fixture lives in.
const LINEAGE_CWD: &str = "/home/u/proj";

fn claude_card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// The predecessor's file and the successor's file — the fork-with-copy shape the whole feature
/// exists for — written but not yet observed. Returns the predecessor's path.
fn write_fork_pair(home: &Home) -> PathBuf {
    let cwd = LINEAGE_CWD;
    let predecessor = home.transcript(
        cwd,
        "parent",
        &[
            record("parent", cwd, "u-1", None),
            record("parent", cwd, "u-2", None),
            record("parent", cwd, "u-3", None),
        ],
    );
    // The child opens with a verbatim copy of the parent's live context window — the copied
    // records keep their uuids and carry the parent's id in `session_id` — and then grows.
    home.transcript(
        cwd,
        "child",
        &[
            record("child", cwd, "u-2", Some("parent")),
            record("child", cwd, "u-3", Some("parent")),
            record("child", cwd, "u-4", None),
        ],
    );
    predecessor
}

/// [`write_fork_pair`], resolved.
fn fork_pair(home: &Home) -> agentlemancer_core::lineage::LineageResolution {
    write_fork_pair(home);
    agentlemancer_core::lineage::resolve(&home.adapter().observe(Timestamp::new(1_000)).lineage)
}

/// A predecessor of exactly the same **length** as [`write_fork_pair`]'s, sharing not one uuid
/// with the successor — every fixture uuid is 36 characters, so swapping the labels swaps no
/// bytes' worth of length.
///
/// The point of the length: written through [`overwrite_preserving_stamp`] it is invisible to a
/// cache keyed on length and mtime, so any answer that changes after it is written is an answer
/// that was read again — and any answer that does not is one served from memory.
fn forged_predecessor() -> String {
    let lines = [
        record("parent", LINEAGE_CWD, "z-1", None),
        record("parent", LINEAGE_CWD, "z-2", None),
        record("parent", LINEAGE_CWD, "z-3", None),
    ];
    format!("{}\n", lines.join("\n"))
}

/// Replaces `path`'s bytes and puts its modification time back, so its [length, mtime] stamp is
/// exactly what it was. Asserts the length really did not move, so the test cannot quietly stop
/// testing what it claims to.
fn overwrite_preserving_stamp(path: &Path, contents: &str) {
    let before = ok(std::fs::metadata(path), "reading a fixture's metadata");
    let modified = ok(before.modified(), "a fixture's modification time");
    ok(std::fs::write(path, contents), "rewriting a fixture");
    let file = ok(
        std::fs::OpenOptions::new().write(true).open(path),
        "opening a fixture to restore its times",
    );
    ok(
        file.set_times(std::fs::FileTimes::new().set_modified(modified)),
        "restoring a fixture's modification time",
    );
    assert_eq!(
        ok(std::fs::metadata(path), "re-reading a fixture's metadata").len(),
        before.len(),
        "the replacement must be the same length, or the stamp moved and the test proves nothing"
    );
}

#[test]
fn a_fork_with_copy_is_observed_as_the_child_continuing_the_parent() {
    let home = Home::new();

    let resolved = fork_pair(&home);

    let parent = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("parent".to_owned()),
    };
    let child = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("child".to_owned()),
    };
    assert_eq!(resolved.ancestors(&child), std::slice::from_ref(&parent));
    assert!(
        resolved.is_superseded(&parent),
        "the ancestor is Superseded — a relation, not a state"
    );
    assert!(!resolved.is_superseded(&child));
}

#[test]
fn a_clear_sibling_stamps_the_old_id_and_shares_no_history_so_it_links_nothing() {
    // The verified false positive: `/clear` opens a new file whose first records carry the OLD
    // session id while sharing ZERO record uuids with it. `session_id` alone would have folded a
    // live sibling away.
    let home = Home::new();
    let cwd = "/home/u/proj";
    home.transcript(
        cwd,
        "original",
        &[
            record("original", cwd, "o-1", None),
            record("original", cwd, "o-2", None),
        ],
    );
    home.transcript(
        cwd,
        "cleared",
        &[
            record("cleared", cwd, "c-1", Some("original")),
            record("cleared", cwd, "c-2", None),
        ],
    );

    let observation = home.adapter().observe(Timestamp::new(1_000));
    let facts = facts_for(&observation, "cleared");
    assert_eq!(
        facts.candidates.len(),
        1,
        "the id is generated as a candidate — it really is stated in the file"
    );
    assert_eq!(
        facts.candidates[0].first_uuid,
        agentlemancer_core::lineage::Presence::Absent,
        "and refuted by the only authority there is: uuid overlap"
    );

    let resolved = agentlemancer_core::lineage::resolve(&observation.lineage);
    let original = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("original".to_owned()),
    };
    assert!(
        !resolved.is_superseded(&original),
        "a sibling supersedes nothing, and the live Card keeps its own row"
    );
}

#[test]
fn a_named_predecessor_whose_transcript_was_reaped_roots_the_line_here() {
    // Claude Code reaps old transcripts, so this is the normal case and never an error.
    let home = Home::new();
    let cwd = "/home/u/proj";
    home.transcript(
        cwd,
        "child",
        &[
            record("child", cwd, "u-1", Some("long-gone")),
            record("child", cwd, "u-2", None),
        ],
    );

    let observation = home.adapter().observe(Timestamp::new(1_000));
    let facts = facts_for(&observation, "child");

    assert!(
        facts.rooted_here,
        "the ancestor is unavailable, not missing"
    );
    assert!(
        facts.candidates.is_empty(),
        "there is no file to probe, so no candidate is generated"
    );
}

#[test]
fn a_transcript_that_names_nobody_reports_no_candidates_and_no_root() {
    let home = Home::new();
    let cwd = "/home/u/proj";
    home.transcript(cwd, "solo", &[record("solo", cwd, "u-1", None)]);

    let facts = {
        let observation = home.adapter().observe(Timestamp::new(1_000));
        facts_for(&observation, "solo").clone()
    };

    assert!(
        facts.candidates.is_empty(),
        "expected `facts.candidates` to be empty, got {:?}",
        facts.candidates
    );
    assert!(!facts.rooted_here);
}

#[test]
fn a_child_copied_from_a_predecessor_in_another_project_folder_still_links() {
    // A fork keeps the conversation but the folder is the Session's own fact; the probe is over
    // ids and uuids, and it must not be confined to one project directory.
    let home = Home::new();
    home.transcript(
        "/home/u/one",
        "parent",
        &[
            record("parent", "/home/u/one", "u-1", None),
            record("parent", "/home/u/one", "u-2", None),
        ],
    );
    home.transcript(
        "/home/u/two",
        "child",
        &[
            record("child", "/home/u/two", "u-2", Some("parent")),
            record("child", "/home/u/two", "u-9", None),
        ],
    );

    let resolved = agentlemancer_core::lineage::resolve(
        &home.adapter().observe(Timestamp::new(1_000)).lineage,
    );

    let child = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("child".to_owned()),
    };
    assert_eq!(resolved.ancestors(&child).len(), 1);
}

#[test]
fn one_adapter_answers_the_same_thing_on_every_pass_over_an_unchanged_tree() {
    // The memoization's whole contract: an append-only file that has not changed cannot change
    // its answer, so a cached pass and an uncached one are indistinguishable from outside. The
    // *same* adapter is asked twice, because the cache lives in it.
    let home = Home::new();
    let claude = home.adapter();

    let first = fork_pair(&home);
    let second =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(2_000)).lineage);
    let third =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(3_000)).lineage);

    assert_eq!(first, second);
    assert_eq!(second, third);
}

#[test]
fn a_predecessor_whose_bytes_have_not_changed_is_never_searched_again() {
    // The memoization's cost contract, stated as an observation rather than a timing: the answer
    // is filed under the bytes it was read from, so an unchanged predecessor is answered from
    // memory. The fixture proves it by replacing those bytes with same-length ones sharing no
    // uuid at all and putting the mtime back — a re-read would find nothing and drop the link.
    let home = Home::new();
    let claude = home.adapter();
    let predecessor = write_fork_pair(&home);

    let before =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(1_000)).lineage);
    assert!(before.is_superseded(&claude_card("parent")));

    overwrite_preserving_stamp(&predecessor, &forged_predecessor());
    let after =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(2_000)).lineage);

    assert_eq!(
        after, before,
        "nothing the cache can see moved, so nothing was read again"
    );
    // The control: an adapter with an empty cache reads the bytes that are actually there now, and
    // they really do say something different. Without this the test above could pass for the wrong
    // reason.
    let fresh = agentlemancer_core::lineage::resolve(
        &home.adapter().observe(Timestamp::new(3_000)).lineage,
    );
    assert!(
        !fresh.is_superseded(&claude_card("parent")),
        "the replacement shares no uuid, so a genuine read finds no link"
    );
}

#[test]
fn a_predecessor_whose_stamp_moved_is_searched_again_rather_than_remembered() {
    // The other half: a file that changed in any way an append can change it misses the cache. The
    // stamped length moves, so the verdict is re-derived from the bytes that are there now.
    let home = Home::new();
    let claude = home.adapter();
    let predecessor = write_fork_pair(&home);

    let before =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(1_000)).lineage);
    assert!(before.is_superseded(&claude_card("parent")));

    let mut replaced = forged_predecessor();
    replaced.push_str(&record("parent", LINEAGE_CWD, "z-4", None));
    replaced.push('\n');
    ok(
        std::fs::write(&predecessor, &replaced),
        "rewriting the predecessor at a new length",
    );
    let after =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(2_000)).lineage);

    assert!(
        !after.is_superseded(&claude_card("parent")),
        "a stamp that moved invalidates the verdict — these are different bytes"
    );
}

#[test]
fn a_successor_that_grows_keeps_the_answer_its_predecessor_already_gave() {
    // A live Session appends a record every few seconds, so its *last* uuid is new on every tick
    // while the predecessor it forked from never changes again. The first-uuid answer — the
    // expensive one, and the one that decides the link — is filed under the predecessor's bytes,
    // so it survives every one of those appends. The forged predecessor makes that visible: if the
    // new last uuid dragged the first uuid back through a re-read, the link would vanish.
    let home = Home::new();
    let claude = home.adapter();
    let predecessor = write_fork_pair(&home);

    assert!(
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(1_000)).lineage)
            .is_superseded(&claude_card("parent"))
    );

    overwrite_preserving_stamp(&predecessor, &forged_predecessor());
    home.transcript(
        LINEAGE_CWD,
        "child",
        &[
            record("child", LINEAGE_CWD, "u-2", Some("parent")),
            record("child", LINEAGE_CWD, "u-3", Some("parent")),
            record("child", LINEAGE_CWD, "u-4", None),
            record("child", LINEAGE_CWD, "u-5", None),
        ],
    );

    let after =
        agentlemancer_core::lineage::resolve(&claude.observe(Timestamp::new(2_000)).lineage);
    assert_eq!(
        after.ancestors(&claude_card("child")),
        [claude_card("parent")],
        "the successor grew; the predecessor did not, and neither did what is known about it"
    );
}

#[test]
fn a_foreign_session_id_past_the_candidate_window_is_not_even_generated() {
    // The injection trap at adapter level. A fork copies its predecessor's records to the very
    // top of the file, so only the opening records can name one; an id planted deeper is not a
    // candidate at all. This fixture makes the refusal load-bearing: the planted id names a real
    // transcript that shares the successor's first uuid and not its last, so a candidate generated
    // from it would be *confirmed* and would fold a stranger's Session away.
    let home = Home::new();
    let cwd = LINEAGE_CWD;
    home.transcript(
        cwd,
        "stranger",
        &[
            record("stranger", cwd, "u-1", None),
            record("stranger", cwd, "u-2", None),
        ],
    );
    let mut lines: Vec<String> = (0..40)
        .map(|index| record("victim", cwd, &format!("u-{index}"), None))
        .collect();
    // Deep in the middle, well past the window the opening records occupy.
    lines[35] = record("victim", cwd, "u-35", Some("stranger"));
    home.transcript(cwd, "victim", &lines);

    let observation = home.adapter().observe(Timestamp::new(1_000));
    let facts = facts_for(&observation, "victim");

    assert!(
        facts.candidates.is_empty(),
        "the id is past the candidate window, so no candidate is generated"
    );
    assert!(!facts.rooted_here);
    let resolved = agentlemancer_core::lineage::resolve(&observation.lineage);
    assert!(!resolved.is_superseded(&claude_card("stranger")));
}

#[test]
fn a_uuid_that_is_not_uuid_shaped_is_no_fact_at_all_and_links_nothing() {
    // The probe is a substring search, so a record stating `"uuid":"a"` would be "found" inside
    // every transcript on the machine and forge a confirmation out of nothing. A uuid of the wrong
    // shape is therefore treated as absent — the question is never asked, and Undetermined links
    // nothing (`ADR-0012`: proven or absent).
    let home = Home::new();
    let cwd = LINEAGE_CWD;
    home.transcript(
        cwd,
        "parent",
        &[
            record("parent", cwd, "u-1", None),
            record("parent", cwd, "u-2", None),
        ],
    );
    home.transcript(
        cwd,
        "child",
        &[
            record_with_raw_uuid("child", cwd, "a", Some("parent")),
            record_with_raw_uuid("child", cwd, "b", None),
        ],
    );

    let observation = home.adapter().observe(Timestamp::new(1_000));
    let facts = facts_for(&observation, "child");
    assert_eq!(facts.candidates.len(), 1, "the id really is stated");
    assert_eq!(
        facts.candidates[0].first_uuid,
        agentlemancer_core::lineage::Presence::Undetermined,
        "a degenerate uuid is an absent fact, never a needle"
    );

    let resolved = agentlemancer_core::lineage::resolve(&observation.lineage);
    assert!(
        !resolved.is_superseded(&claude_card("parent")),
        "and an unasked question folds nothing"
    );
}

#[test]
fn a_transcript_that_grows_is_read_again_rather_than_served_from_the_cache() {
    // The cache is keyed on length and mtime, so an append can never be served a stale answer —
    // which is what makes caching another harness's live file honest at all.
    let home = Home::new();
    let claude = home.adapter();
    let cwd = "/home/u/proj";
    home.transcript(cwd, "s1", &[user_prompt_line("s1", cwd, "first prompt")]);

    let before = one_listing(claude.observe(Timestamp::new(1_000)));
    home.transcript(
        cwd,
        "s1",
        &[
            user_prompt_line("s1", cwd, "first prompt"),
            ai_title_line("s1", "renamed after the first pass"),
        ],
    );
    let after = one_listing(claude.observe(Timestamp::new(2_000)));

    assert_eq!(
        before.title, "first prompt",
        "derived from the first prompt"
    );
    assert!(before.title_is_derived);
    assert_eq!(
        after.title, "renamed after the first pass",
        "the file's length moved, so the cache missed and the file was read again"
    );
    assert!(!after.title_is_derived, "and this one is native");
}

// ---------------------------------------------------------------------------------------
// observe: Rule Tr's two literal readings (`ADR-0040`)
// ---------------------------------------------------------------------------------------

/// The refusal's transcript tail measured on Claude Code 2.1.303 (D7 run 1): the rejected
/// `tool_result`, a 103 KB `prompt_snapshot` attachment (its prompt text redacted to filler of the
/// same length), the marker, `turn_duration`, then `last-prompt`, `mode`, `permission-mode` and
/// `atis-latch`. Longer than one scan window, so the ending is read from the tail.
const REFUSAL_TAIL: &str =
    include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-refusal-transcript-tail.jsonl");

/// The capture's own Session id and its marker record's stamp, `2026-10-20T16:53:43.374Z`.
const CAPTURED_SESSION: &str = "8e59949e-a2f5-4cc6-8a60-cc553f0061fc";
const CAPTURED_MARKER_AT: Timestamp = Timestamp::new(1_792_515_223_374);

/// The 2.1.303 status-file states around a refusal (D7 run 5): busy, waiting, idle — one JSON
/// object per line after the capture's header.
const STATUS_FILES: &str =
    include_str!("../../../docs/captures/2026-10-20-claude-2.1.303-status-files.txt");

fn captured_status(status: &str) -> String {
    let found = STATUS_FILES
        .lines()
        .filter(|line| line.starts_with('{'))
        .find(|line| line.contains(&format!("\"status\":\"{status}\"")));
    some(found, "a captured status line").to_owned()
}

const MARKER_AT: &str = "2026-08-05T09:00:05.000Z";
const MARKER_MILLIS: Timestamp = Timestamp::new(1_785_920_405_000);

fn refusal_marker_line(text: &str, sidechain: bool) -> String {
    format!(
        "{{\"parentUuid\":\"bb\",\"isSidechain\":{sidechain},\"type\":\"user\",\"message\":\
         {{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":{}}}]}},\"uuid\":\"cc\",\
         \"timestamp\":\"{MARKER_AT}\",\"sessionId\":\"s\"}}",
        json_string(text)
    )
}

fn system_line(subtype: &str, sidechain: bool) -> String {
    format!(
        "{{\"parentUuid\":\"cc\",\"isSidechain\":{sidechain},\"type\":\"system\",\
         \"subtype\":\"{subtype}\",\"timestamp\":\"2026-08-05T09:00:05.010Z\",\"uuid\":\"dd\"}}"
    )
}

const MARKER: &str = "[Request interrupted by user for tool use]";

fn refusals(observation: &HarnessObservation, session: &str) -> Vec<Option<Timestamp>> {
    signals_for(observation, session)
        .iter()
        .filter(|signal| signal.evidence == Evidence::RefusalEndedTurn)
        .map(|signal| {
            assert_eq!(signal.source, SignalSource::Transcript);
            signal.observed_at
        })
        .collect()
}

#[test]
fn a_refusal_ending_yields_one_refusal_signal_stamped_by_the_marker() {
    let home = Home::new();
    let path = home.raw_transcript(
        "/tmp/D7DeniedPermission/sb/work",
        CAPTURED_SESSION,
        REFUSAL_TAIL,
    );
    assert!(
        REFUSAL_TAIL.len() > window(),
        "the capture is longer than one window"
    );

    let observation = home.adapter().observe(NOW);

    assert!(listed(&observation, CAPTURED_SESSION), "{observation:?}");
    assert_eq!(
        refusals(&observation, CAPTURED_SESSION),
        vec![Some(CAPTURED_MARKER_AT)],
        "one signal, stamped by the marker record and not by the file's mtime"
    );
    let mtime = std::fs::metadata(&path).ok().and_then(|m| mtime_millis(&m));
    assert_ne!(mtime, Some(CAPTURED_MARKER_AT));
}

#[test]
fn a_short_transcript_is_read_for_its_ending_from_the_head() {
    let home = Home::new();
    home.transcript(
        "/Users/u/git/proj",
        "short",
        &[
            user_line("short", "/Users/u/git/proj"),
            assistant_line("short", "/Users/u/git/proj"),
            refusal_marker_line(MARKER, false),
            system_line("turn_duration", false),
            "{\"type\":\"last-prompt\",\"lastPrompt\":\"x\"}".to_owned(),
            "{\"type\":\"mode\",\"mode\":\"normal\"}".to_owned(),
        ],
    );

    let observation = home.adapter().observe(NOW);

    assert_eq!(refusals(&observation, "short"), vec![Some(MARKER_MILLIS)]);
}

#[test]
fn no_refusal_signal_for_any_other_ending() {
    let cwd = "/Users/u/git/proj";
    let cases: Vec<(&str, Vec<String>)> = vec![
        (
            "a normal end",
            vec![
                assistant_line("s", cwd),
                system_line("stop_hook_summary", false),
                system_line("turn_duration", false),
            ],
        ),
        (
            "the API-error end",
            vec![
                "{\"type\":\"assistant\",\"isSidechain\":false,\"isApiErrorMessage\":true,\
                 \"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\
                 \"text\":\"API Error: 400\"}]},\"timestamp\":\"2026-08-05T09:00:04.000Z\"}"
                    .to_owned(),
                system_line("turn_duration", false),
            ],
        ),
        (
            "a refusal followed by a new prompt",
            vec![
                refusal_marker_line(MARKER, false),
                system_line("turn_duration", false),
                user_prompt_line("s", cwd, "try again"),
            ],
        ),
        (
            "the marker without turn_duration",
            vec![refusal_marker_line(MARKER, false)],
        ),
        (
            "a different marker text",
            vec![
                refusal_marker_line("[Request interrupted by a hook]", false),
                system_line("turn_duration", false),
            ],
        ),
        (
            "the marker's text with a trailing full stop",
            vec![
                refusal_marker_line("[Request interrupted by user for tool use.]", false),
                system_line("turn_duration", false),
            ],
        ),
        (
            "a sidechain-only refusal",
            vec![
                assistant_line("s", cwd),
                refusal_marker_line(MARKER, true),
                system_line("turn_duration", true),
            ],
        ),
    ];
    for (what, ending) in cases {
        let home = Home::new();
        let mut lines = vec![user_line("s", cwd)];
        lines.extend(ending);
        home.transcript(cwd, "s", &lines);
        let observation = home.adapter().observe(NOW);
        assert!(listed(&observation, "s"), "{what}: {observation:?}");
        assert!(
            refusals(&observation, "s").is_empty(),
            "{what}: {observation:?}"
        );
    }

    // A tail cut inside the marker: the newest bytes are half a record, and the walk never steps
    // over bytes it cannot read.
    let home = Home::new();
    let marker = refusal_marker_line(MARKER, false);
    let cut = format!(
        "{}\n{}\n{}",
        user_line("s", cwd),
        system_line("turn_duration", false),
        &marker[..marker.len() / 2]
    );
    home.raw_transcript(cwd, "s", &cut);
    let observation = home.adapter().observe(NOW);
    assert!(refusals(&observation, "s").is_empty(), "{observation:?}");
}

#[test]
fn a_prompt_quoting_the_refusal_marker_is_no_refusal() {
    // ADR-0040 decision 2(a): the user content must *be* the marker. A prompt that quotes or
    // discusses it — the marker inside a longer text block — is an ordinary prompt, and must never
    // mint refusal evidence even with a `turn_duration` after it.
    let cwd = "/Users/u/git/proj";
    let cases = [
        ("a prefix", format!("quoted: {MARKER}")),
        ("a suffix", format!("{MARKER} — what does this mean?")),
        ("both", format!("why do I see {MARKER} here?")),
    ];
    for (what, text) in cases {
        let home = Home::new();
        home.transcript(
            cwd,
            "s",
            &[
                user_line("s", cwd),
                refusal_marker_line(&text, false),
                system_line("turn_duration", false),
            ],
        );
        let observation = home.adapter().observe(NOW);
        assert!(listed(&observation, "s"), "{what}: {observation:?}");
        assert!(
            refusals(&observation, "s").is_empty(),
            "{what}: a quotation of the marker is not the marker: {observation:?}"
        );
    }

    // The control: the exact marker in the same shape is a refusal.
    let home = Home::new();
    home.transcript(
        cwd,
        "s",
        &[
            user_line("s", cwd),
            refusal_marker_line(MARKER, false),
            system_line("turn_duration", false),
        ],
    );
    let observation = home.adapter().observe(NOW);
    assert_eq!(refusals(&observation, "s"), vec![Some(MARKER_MILLIS)]);
}

// ---------------------------------------------------------------------------------------
// observe: the bare interrupt ending (Arc 22 slice 2, ADR-0040's 2026-11-12 note, C7's F-C)
// ---------------------------------------------------------------------------------------

/// Claude Code 2.1.312's tail after a permission dialog the operator dismissed with Escape while
/// the assistant message still carried a trailing text block (C7's cc2F6, measured 2026-11-12):
/// the rejected `tool_result`, the user text block `[Request interrupted by user]` — **without**
/// ` for tool use` — and `system` `turn_duration`, then `cost-state`, `last-prompt`, `cost-state`.
/// Sanitized: the sandbox path replaced, the 33 records between the prompt and the tail dropped.
const INTERRUPT_TAIL: &str =
    include_str!("fixtures/claude-2.1.312-interrupt/denied-interrupt-tail.jsonl");

/// The capture's Session and the bare marker record's stamp, `2026-11-12T04:00:51.581Z`.
const INTERRUPT_SESSION: &str = "05e6619e-aaa3-48d5-b2f9-874a3a12db5d";
const INTERRUPT_FOLDER: &str = "/work/c7-cc2f6";
const INTERRUPT_MARKER_AT: Timestamp = Timestamp::new(1_794_456_051_581);

/// The user's own interrupt record, bare: the whole text of the block is this and nothing else.
const BARE_MARKER: &str = "[Request interrupted by user]";

#[test]
fn the_measured_bare_interrupt_ending_yields_one_refusal_signal_stamped_by_its_record() {
    let home = Home::new();
    home.raw_transcript(INTERRUPT_FOLDER, INTERRUPT_SESSION, INTERRUPT_TAIL);

    let observation = home.adapter().observe(NOW);

    assert!(listed(&observation, INTERRUPT_SESSION), "{observation:?}");
    assert_eq!(
        refusals(&observation, INTERRUPT_SESSION),
        vec![Some(INTERRUPT_MARKER_AT)],
        "the measured cc2F6 ending is a refusal, stamped by the marker record and not by the file"
    );
}

#[test]
fn a_bare_interrupt_after_the_rejected_tool_result_is_a_refusal_like_the_for_tool_use_one() {
    let cwd = "/Users/u/git/proj";
    for (what, marker) in [("bare", BARE_MARKER), ("for tool use", MARKER)] {
        let home = Home::new();
        home.transcript(
            cwd,
            "s",
            &[
                user_line("s", cwd),
                assistant_line("s", cwd),
                refusal_marker_line(marker, false),
                system_line("turn_duration", false),
                "{\"type\":\"cost-state\",\"sessionId\":\"s\"}".to_owned(),
                "{\"type\":\"last-prompt\",\"lastPrompt\":\"x\"}".to_owned(),
            ],
        );
        let observation = home.adapter().observe(NOW);
        assert_eq!(
            refusals(&observation, "s"),
            vec![Some(MARKER_MILLIS)],
            "{what}: {observation:?}"
        );
    }
}

#[test]
fn a_bare_interrupt_in_any_other_shape_is_no_refusal() {
    // The same bounds as the `for tool use` ending (ADR-0040 decision 2): the marker record then
    // `turn_duration` as the newest conversational records, the whole text, the main thread.
    let cwd = "/Users/u/git/proj";
    let cases: Vec<(&str, Vec<String>)> = vec![
        (
            "the bare marker without turn_duration",
            vec![refusal_marker_line(BARE_MARKER, false)],
        ),
        (
            "the bare marker followed by a new prompt",
            vec![
                refusal_marker_line(BARE_MARKER, false),
                system_line("turn_duration", false),
                user_prompt_line("s", cwd, "try again"),
            ],
        ),
        (
            "a sidechain-only bare marker",
            vec![
                assistant_line("s", cwd),
                refusal_marker_line(BARE_MARKER, true),
                system_line("turn_duration", true),
            ],
        ),
        (
            "the bare marker's text with a trailing full stop",
            vec![
                refusal_marker_line("[Request interrupted by user.]", false),
                system_line("turn_duration", false),
            ],
        ),
        (
            "a ledger-style prefix of the marker",
            vec![
                refusal_marker_line("[Request interrupted by user", false),
                system_line("turn_duration", false),
            ],
        ),
    ];
    for (what, ending) in cases {
        let home = Home::new();
        let mut lines = vec![user_line("s", cwd)];
        lines.extend(ending);
        home.transcript(cwd, "s", &lines);
        let observation = home.adapter().observe(NOW);
        assert!(listed(&observation, "s"), "{what}: {observation:?}");
        assert!(
            refusals(&observation, "s").is_empty(),
            "{what}: {observation:?}"
        );
    }

    // A tail cut inside the bare marker: half a record is never read.
    let home = Home::new();
    let marker = refusal_marker_line(BARE_MARKER, false);
    let cut = format!(
        "{}\n{}\n{}",
        user_line("s", cwd),
        system_line("turn_duration", false),
        &marker[..marker.len() / 2]
    );
    home.raw_transcript(cwd, "s", &cut);
    let observation = home.adapter().observe(NOW);
    assert!(refusals(&observation, "s").is_empty(), "{observation:?}");
}

#[test]
fn a_prompt_quoting_the_bare_interrupt_marker_is_no_refusal() {
    // The user content must *be* the marker (ADR-0040 decision 2(a)); the bare marker inside a
    // longer text block is an ordinary prompt.
    let cwd = "/Users/u/git/proj";
    for (what, text) in [
        ("a prefix", format!("quoted: {BARE_MARKER}")),
        ("a suffix", format!("{BARE_MARKER} — what does this mean?")),
        ("both", format!("why do I see {BARE_MARKER} here?")),
    ] {
        let home = Home::new();
        home.transcript(
            cwd,
            "s",
            &[
                user_line("s", cwd),
                refusal_marker_line(&text, false),
                system_line("turn_duration", false),
            ],
        );
        let observation = home.adapter().observe(NOW);
        assert!(listed(&observation, "s"), "{what}: {observation:?}");
        assert!(
            refusals(&observation, "s").is_empty(),
            "{what}: {observation:?}"
        );
    }
}

fn idle_since(
    observation: &HarnessObservation,
    session: &str,
) -> Vec<(Evidence, Option<Timestamp>)> {
    signals_for(observation, session)
        .iter()
        .filter(|signal| matches!(signal.evidence, Evidence::IdleSince { .. }))
        .map(|signal| {
            assert_eq!(signal.source, SignalSource::StatusFile);
            (signal.evidence.clone(), signal.observed_at)
        })
        .collect()
}

#[test]
fn an_idle_status_with_its_stamp_yields_idle_since_the_stamp() {
    let home = Home::new();
    home.write("sessions/4242.json", &captured_status("idle"));

    let observation = home.adapter().observe(NOW);

    assert_eq!(
        idle_since(&observation, CAPTURED_SESSION),
        vec![(
            Evidence::IdleSince {
                pid: agentlemancer_core::ports::Pid::new(4242)
            },
            Some(Timestamp::new(1_792_515_897_598))
        )],
        "stamped by `statusUpdatedAt`, not the mtime"
    );
}

#[test]
fn no_idle_since_for_any_other_status_file() {
    let cases = [
        ("waiting, with waitingFor", captured_status("waiting")),
        ("busy", captured_status("busy")),
        (
            "a missing statusUpdatedAt",
            format!("{{\"sessionId\":\"{CAPTURED_SESSION}\",\"status\":\"idle\"}}"),
        ),
        (
            "a non-integer statusUpdatedAt",
            format!(
                "{{\"sessionId\":\"{CAPTURED_SESSION}\",\"status\":\"idle\",\
                 \"statusUpdatedAt\":\"2026-10-20T17:00:00Z\"}}"
            ),
        ),
    ];
    for (what, contents) in cases {
        let home = Home::new();
        home.write("sessions/4242.json", &contents);
        let observation = home.adapter().observe(NOW);
        assert!(
            idle_since(&observation, CAPTURED_SESSION).is_empty(),
            "{what}: {observation:?}"
        );
    }
}

#[test]
fn the_unrecognized_activity_hint_is_unchanged() {
    // No behaviour change for Rule S: `idle` still arrives as the unrecognized hint it always was,
    // stamped with the file's mtime, beside the pid's `Process` claim.
    let home = Home::new();
    let path = home.write("sessions/4242.json", &captured_status("idle"));
    let mtime = std::fs::metadata(&path).ok().and_then(|m| mtime_millis(&m));

    let observation = home.adapter().observe(NOW);
    let signals = signals_for(&observation, CAPTURED_SESSION);

    assert!(
        signals.iter().any(|signal| {
            signal.evidence
                == Evidence::Activity(ActivityHint::Unrecognized {
                    found: "idle".to_owned(),
                })
                && signal.observed_at == mtime
        }),
        "{signals:?}"
    );
    assert!(
        signals
            .iter()
            .all(|signal| signal.evidence != Evidence::Activity(ActivityHint::AtPrompt)),
        "`idle` is not mapped to AtPrompt: {signals:?}"
    );
}
