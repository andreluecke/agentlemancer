//! Arc 13 acceptance criterion 43 (QA-OMP-FRESH-FIRST-REPLY-DEAD, operator ruling Q14): omp's
//! per-terminal breadcrumb, `<agentDir>/terminal-sessions/<terminalId>`, names the Session the omp
//! on that tty last adopted — the one record that names a fresh Session between its first reply
//! and the second, when no file is open yet and argv names nothing.
//!
//! `terminalId` is omp's own spelling (`packages/tui/src/ttyid.ts`): the tty device path without
//! `/dev/`, every `/` replaced by `-` — `pts-7` on Linux, `ttys005` on macOS, both measured
//! (M2 row a). The crumb's line 2 is the Session file;
//! it counts only when it is a depth-2 `<ts>_<uuid>.jsonl` under this agent dir's `sessions/`,
//! the same rule the open-file channel applies.
//!
//! Operator-written (Arc 13, criterion 43).

use std::path::{Path, PathBuf};

use agentlemancer_agents::omp::breadcrumb;
use agentlemancer_core::domain::SessionId;
use agentlemancer_core::ports::TtyName;
use tempfile::TempDir;

const ID: &str = "01a10373-ec0f-75c4-b6d3-3b0ac3f71c4b";
const FILE_NAME: &str = "2026-10-04T16-28-11-151Z_01a10373-ec0f-75c4-b6d3-3b0ac3f71c4b.jsonl";

fn temp() -> TempDir {
    match TempDir::new() {
        Ok(dir) => dir,
        Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
    }
}

fn mkdir(path: &Path) {
    if let Err(error) = std::fs::create_dir_all(path) {
        panic!("{} must be creatable, got {error:?}", path.display());
    }
}

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        mkdir(parent);
    }
    if let Err(error) = std::fs::write(path, content) {
        panic!("{} must be writable, got {error:?}", path.display());
    }
}

/// The depth-2 Session file this agent dir's `sessions/` would hold for [`ID`].
fn session_file(agent_dir: &Path) -> PathBuf {
    agent_dir.join("sessions").join("-git-proj").join(FILE_NAME)
}

/// Writes the crumb omp would write for `terminal_id`, with `body` as its whole content.
fn crumb(agent_dir: &Path, terminal_id: &str, body: &str) {
    write(&agent_dir.join("terminal-sessions").join(terminal_id), body);
}

fn tty(name: &str) -> TtyName {
    TtyName::new(name.to_owned())
}

fn named() -> SessionId {
    SessionId::new(ID.to_owned())
}

/// The Session the crumb for `tty` names, without its time.
fn breadcrumb_session(agent_dir: &Path, tty: &TtyName) -> Option<SessionId> {
    breadcrumb(agent_dir, tty).map(|crumb| crumb.session)
}

#[test]
fn a_linux_tty_reads_the_crumb_omp_keyed_by_its_device_path() {
    let temp = temp();
    let agent = temp.path();
    let file = session_file(agent);
    write(&file, "");
    crumb(agent, "pts-7", &format!("/git/proj\n{}\n", file.display()));

    assert_eq!(breadcrumb_session(agent, &tty("/dev/pts/7")), Some(named()));
    assert_eq!(
        breadcrumb_session(agent, &tty("pts/7")),
        Some(named()),
        "the mux's relative spelling names the same device"
    );
    assert_eq!(
        breadcrumb_session(agent, &tty("/dev/pts/8")),
        None,
        "another tty's crumb is not this one's"
    );
}

#[test]
fn a_macos_tty_reads_the_crumb_omp_keyed_by_its_device_name() {
    let temp = temp();
    let agent = temp.path();
    let file = session_file(agent);
    write(&file, "");
    crumb(
        agent,
        "ttys005",
        &format!("/git/proj\n{}\n", file.display()),
    );

    assert_eq!(
        breadcrumb_session(agent, &tty("/dev/ttys005")),
        Some(named())
    );
    assert_eq!(breadcrumb_session(agent, &tty("ttys005")), Some(named()));
}

#[test]
fn the_fresh_and_cwdstat_lines_do_not_change_which_session_is_named() {
    let temp = temp();
    let agent = temp.path();
    let file = session_file(agent);
    // `fresh`: the Session file is not materialized yet — the crumb still names it.
    crumb(
        agent,
        "pts-3",
        &format!("/git/proj\n{}\nfresh\ncwdstat 54 4284533\n", file.display()),
    );

    assert_eq!(breadcrumb_session(agent, &tty("/dev/pts/3")), Some(named()));
}

#[test]
fn a_relative_session_path_resolves_against_the_crumbs_cwd_as_omp_resolves_it() {
    let temp = temp();
    let agent = temp.path();
    let file = session_file(agent);
    write(&file, "");
    let cwd = agent.join("sessions");
    crumb(
        agent,
        "pts-4",
        &format!("{}\n-git-proj/{FILE_NAME}\n", cwd.display()),
    );

    assert_eq!(breadcrumb_session(agent, &tty("/dev/pts/4")), Some(named()));
}

#[test]
fn a_symlinked_spelling_of_the_agent_dir_names_the_same_session() {
    let temp = temp();
    let real = temp.path().join("real");
    let file = session_file(&real);
    write(&file, "");
    let link = temp.path().join("link");
    if let Err(error) = std::os::unix::fs::symlink(&real, &link) {
        panic!("the symlink must be creatable, got {error:?}");
    }
    // omp spells the path through the link (`/tmp/…`); agentlemancer was handed the physical root
    // (`/private/tmp/…`), as on macOS.
    crumb(
        &real,
        "ttys009",
        &format!("/git/proj\n{}\n", session_file(&link).display()),
    );

    assert_eq!(
        breadcrumb_session(&real, &tty("/dev/ttys009")),
        Some(named())
    );
}

#[test]
fn a_session_file_outside_this_agent_dirs_sessions_names_nothing() {
    let temp = temp();
    let agent = temp.path().join("agent");
    let other = temp.path().join("other-agent");
    let foreign = session_file(&other);
    write(&foreign, "");
    crumb(
        &agent,
        "pts-1",
        &format!("/git/proj\n{}\n", foreign.display()),
    );

    assert_eq!(breadcrumb_session(&agent, &tty("/dev/pts/1")), None);
}

#[test]
fn a_subagent_record_at_depth_three_names_nothing() {
    let temp = temp();
    let agent = temp.path();
    let sub = agent
        .join("sessions")
        .join("-git-proj")
        .join(FILE_NAME.trim_end_matches(".jsonl"))
        .join(FILE_NAME);
    write(&sub, "");
    crumb(agent, "pts-2", &format!("/git/proj\n{}\n", sub.display()));

    assert_eq!(breadcrumb_session(agent, &tty("/dev/pts/2")), None);
}

#[test]
fn a_missing_or_malformed_crumb_names_nothing() {
    let temp = temp();
    let agent = temp.path();
    assert_eq!(
        breadcrumb_session(agent, &tty("/dev/pts/5")),
        None,
        "no crumb"
    );

    crumb(agent, "pts-5", "/git/proj\n");
    assert_eq!(
        breadcrumb_session(agent, &tty("/dev/pts/5")),
        None,
        "a crumb with no session line"
    );

    crumb(agent, "pts-6", "/git/proj\nnot-a-session.jsonl\n");
    assert_eq!(
        breadcrumb_session(agent, &tty("/dev/pts/6")),
        None,
        "a session line that is not `<ts>_<uuid>.jsonl`"
    );
}

#[test]
fn a_tty_spelling_that_is_no_device_name_reads_no_crumb() {
    let temp = temp();
    let agent = temp.path();
    let file = session_file(agent);
    write(&file, "");
    // A crumb sitting where a traversal would land must never be read through one.
    write(
        &agent.join("terminal-sessions"),
        &format!("/git/proj\n{}\n", file.display()),
    );
    for name in ["", "/dev/", "/dev/..", "..", "."] {
        assert_eq!(breadcrumb_session(agent, &tty(name)), None, "tty {name:?}");
    }
}
