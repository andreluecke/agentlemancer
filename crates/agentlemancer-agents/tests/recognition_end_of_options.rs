//! ADR-0028's 2026-11-12 addendum: an omp whose Summon prompt holds one of omp's own marker words
//! is still an interactive omp Session.
//!
//! `ps … args=` joins argv with spaces, so `omp -- explain --print in the manual` reads exactly
//! like `omp explain --print in the manual`. `is_excluded_process` read the prompt's `--print` as
//! omp's print mode, `recognize_agent_process` demoted the row, and the living omp had no Card for
//! the 15–115 s it held a Session, a pending approval and hook events (C7, om2F1–om2F6).
//!
//! The ruling: options end after the first standalone `--` word after the Harness's executable.
//! What follows is the prompt, never a flag or a marker. Every marker before it, every broker and
//! helper and every `omp <subcommand>` row is still excluded.
//!
//! The boundary is searched only AFTER the omp executable (the first token whose final path
//! component is `omp`): a `--` before it — a runtime's own, a configured spaced path's — ends
//! nothing, and every marker after that executable is read as it always was.

use agentlemancer_agents::recognition::{is_excluded_process, recognize_agent_process};
use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::ports::{Pid, ProcessObservation, TtyName};

fn row(command: &str, args: &str) -> ProcessObservation {
    ProcessObservation {
        pid: Pid::new(4242),
        tty: Some(TtyName::new("pts/7".to_owned())),
        command: command.to_owned(),
        args: args.to_owned(),
        harness: None,
        forwards_sessions: false,
        names_session: None,
    }
}

/// The argv0 spellings recognition accepts for an omp (the measured install path, a bare name, a
/// spaced path — C7's `cc2P`/`om2P` shape — and a runtime in front).
const LAUNCHERS: [&str; 4] = [
    "omp",
    "/home/u/.local/bin/omp",
    "/tmp/capture/bin dir/omp",
    "bun /tmp/omp",
];

/// Every marker word `is_excluded_process` reads, as C7 measured them (om2F1–om2F6), leading and
/// in the middle of a sentence, plus the other spellings of the same words.
const PROMPTS: [&str; 12] = [
    "--print this sentence please",
    "explain --print in the manual",
    "--mode=rpc explain",
    "explain --mode=rpc in the manual",
    "--no-session explain",
    "explain --no-session in the manual",
    "-p explain",
    "explain -p in the manual",
    "--mode rpc explain",
    "explain --mode rpc in the manual",
    "explain __omp_worker_daemon_broker in the manual",
    "--print --mode=rpc --no-session -p",
];

#[test]
fn an_omp_prompt_holding_a_marker_word_is_still_an_interactive_omp() {
    for launcher in LAUNCHERS {
        for prompt in PROMPTS {
            let args = format!("{launcher} -- {prompt}");
            assert!(
                !is_excluded_process(&args),
                "{args:?}: a prompt's words are never a marker"
            );
            assert_eq!(
                recognize_agent_process(&row("omp", &args)),
                Some(HarnessKind::Omp),
                "{args:?}: the living omp keeps its Card (comm omp)"
            );
        }
    }
}

/// The same rows reached through `recognize_from_args` alone, by a `ucomm` that is not omp's.
#[test]
fn the_boundary_holds_with_no_ucomm_help() {
    for prompt in PROMPTS {
        let args = format!("/home/u/.local/bin/omp -- {prompt}");
        assert_eq!(
            recognize_agent_process(&row("node", &args)),
            Some(HarnessKind::Omp),
            "{args:?}"
        );
    }
}

/// A prompt equal to an omp subcommand's name is the first message after `--`, not the command
/// (C1's supported form carried `commit` and `git` as plain text).
#[test]
fn an_omp_prompt_that_is_a_subcommand_name_is_not_a_subcommand() {
    for prompt in ["git", "commit", "ps please", "serve", "commit --print"] {
        let args = format!("omp -- {prompt}");
        assert!(!is_excluded_process(&args), "{args:?}");
        assert_eq!(
            recognize_agent_process(&row("omp", &args)),
            Some(HarnessKind::Omp),
            "{args:?}"
        );
    }
}

/// Controls: everything the exclusion read before the boundary is read as it was.
#[test]
fn omp_markers_before_the_boundary_and_helpers_are_still_excluded() {
    for args in [
        "omp -p",
        "omp --print",
        "omp --mode rpc",
        "omp --mode=rpc",
        "omp --no-session",
        "/home/u/.local/bin/omp __omp_worker_daemon_broker",
        "omp git",
        "omp ps",
        "omp serve",
        // A marker before the boundary wins; the prompt after it changes nothing.
        "omp -p -- hello",
        "omp --print -- explain the manual",
        "omp --mode=rpc -- hi",
        "omp --mode rpc -- hi",
        "omp --no-session -- hi",
        "/tmp/capture/bin dir/omp --no-session -- hi",
        "bun /tmp/omp --print -- hi",
        // A helper stays a helper whatever follows.
        "/home/u/.local/bin/omp __omp_worker_mnemopi_embed -- x",
        // Options end at the FIRST `--`; the second is prompt text.
        "omp -p -- explain -- --resume x",
    ] {
        assert!(
            is_excluded_process(args),
            "{args:?} is not a Session process"
        );
        assert_eq!(
            recognize_agent_process(&row("omp", args)),
            None,
            "{args:?} is demoted"
        );
    }
}

/// Controls: an interactive omp before the boundary reads as it did.
#[test]
fn an_interactive_omp_is_still_recognised_with_and_without_a_prompt() {
    for args in [
        "omp",
        "omp --resume abc",
        "omp -r abc",
        "omp --resume abc -- hi",
        "omp -- Reply with the single word PONG.",
        "/home/u/.local/bin/omp -- hi",
        "/tmp/capture/bin dir/omp -- Reply with the single word PONG.",
        "bun /tmp/omp -- Reply with the single word PONG.",
    ] {
        assert!(!is_excluded_process(args), "{args:?}");
        assert_eq!(
            recognize_agent_process(&row("omp", args)),
            Some(HarnessKind::Omp),
            "{args:?}"
        );
    }
}

/// The predicate never excluded a Claude Code or opencode row; the boundary does not change that
/// and does not move their recognition (C7's matrix: `cc2*` and `oc2*` were honest).
#[test]
fn claude_code_and_opencode_rows_with_the_same_words_keep_their_harness() {
    for prompt in PROMPTS {
        let claude = format!("/home/u/.local/share/claude/versions/2.1.312 -- {prompt}");
        assert!(!is_excluded_process(&claude), "{claude:?}");
        assert_eq!(
            recognize_agent_process(&row("2.1.312", &claude)),
            Some(HarnessKind::ClaudeCode),
            "{claude:?}"
        );
        let opencode = format!("/home/u/.opencode/bin/opencode --prompt={prompt}");
        assert!(!is_excluded_process(&opencode), "{opencode:?}");
        assert_eq!(
            recognize_agent_process(&row("opencode", &opencode)),
            Some(HarnessKind::Opencode),
            "{opencode:?}"
        );
    }
}

/// A standalone `--` before the omp executable is not the boundary: the markers after the
/// executable still exclude the row.
#[test]
fn a_double_dash_before_the_executable_ends_nothing() {
    for args in [
        "/tmp/in -- stall/omp -p explain",
        "/tmp/in -- stall/omp --print explain",
        "/tmp/in -- stall/omp --mode=rpc",
        "/tmp/in -- stall/omp --no-session",
        "/tmp/in -- stall/omp git",
        "bun -- /tmp/omp --print hi",
        "bun -- /tmp/omp -p hi",
    ] {
        assert!(is_excluded_process(args), "{args:?}");
    }
}

/// After the executable of such a spaced path the boundary still frees the prompt (failing first).
#[test]
fn a_double_dash_after_a_spaced_executable_still_frees_the_prompt() {
    for args in [
        "/tmp/in -- stall/omp -- --print hi",
        "bun -- /tmp/omp -- explain -p in the manual",
    ] {
        assert!(!is_excluded_process(args), "{args:?}");
        assert_eq!(
            recognize_agent_process(&row("omp", args)),
            Some(HarnessKind::Omp),
            "{args:?}"
        );
    }
}
