//! ADR-0028 (the exclusion filter is omp-only): omp's negative
//! markers (`-p`, `--print`, `--mode`, `--no-session`, `__omp_worker_*`, a TUI subcommand) demote
//! only an **omp** argv. A Claude Code or opencode argv that some argv rule recognizes — a
//! runtime-fronted install (`node …/claude`, `bun …/opencode`, Rule 2) or a direct one whose
//! `ucomm` is not its harness name (Claude Code's measured version-string `ucomm`, Rule 1) — keeps
//! its own Harness even when its arguments mention `omp` beside one of those markers.
//!
//! `omp_exclusion_scope.rs` pins the same scope for the `ucomm` fallback; this file pins it for the
//! argv rules themselves, where the fallback cannot rescue a wrongly-dropped row (the `ucomm` here
//! is `node`, `bun`, or a version string, none of which is a harness name).
//!
//! Regression-only: green on the tree it was written against.

use agentlemancer_agents::recognition::recognize_agent_process;
use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::ports::{Pid, ProcessObservation, TtyName};

fn row(command: &str, args: &str) -> ProcessObservation {
    ProcessObservation {
        pid: Pid::new(4343),
        tty: Some(TtyName::new("pts/9".to_owned())),
        command: command.to_owned(),
        args: args.to_owned(),
        harness: None,
        forwards_sessions: false,
        names_session: None,
    }
}

/// The arguments after a harness's own binary: each mentions `omp` and carries one of omp's own
/// negative markers — in flag position, as a helper name, or as the first argument (where omp
/// reads a TUI subcommand).
const MARKED_TAILS: [&str; 7] = [
    "omp -p text",
    "omp --print text",
    "omp --mode rpc",
    "omp --no-session",
    "omp __omp_worker_mnemopi_embed",
    "git omp",
    "ps omp",
];

#[test]
fn a_runtime_fronted_claude_code_row_is_never_demoted_by_omp_markers() {
    for runtime in ["node", "bun"] {
        for tail in MARKED_TAILS {
            let args = format!("{runtime} /opt/tools/claude {tail}");
            assert_eq!(
                recognize_agent_process(&row(runtime, &args)),
                Some(HarnessKind::ClaudeCode),
                "comm={runtime} args={args:?} must stay Claude Code"
            );
        }
    }
}

#[test]
fn a_runtime_fronted_opencode_row_is_never_demoted_by_omp_markers() {
    for runtime in ["node", "bun"] {
        for tail in MARKED_TAILS {
            let args = format!("{runtime} /opt/tools/opencode {tail}");
            assert_eq!(
                recognize_agent_process(&row(runtime, &args)),
                Some(HarnessKind::Opencode),
                "comm={runtime} args={args:?} must stay opencode"
            );
        }
    }
}

/// Claude Code's measured `ucomm` is its versioned binary's own filename (`2.1.223`), so a direct
/// `claude` argv reaches its Harness through Rule 1 alone.
#[test]
fn a_direct_claude_code_row_under_its_version_comm_is_never_demoted_by_omp_markers() {
    for tail in MARKED_TAILS {
        let args = format!("/home/u/.local/bin/claude {tail}");
        assert_eq!(
            recognize_agent_process(&row("2.1.223", &args)),
            Some(HarnessKind::ClaudeCode),
            "comm=2.1.223 args={args:?} must stay Claude Code"
        );
    }
}

/// The same tails behind a runtime-fronted **omp** DO demote it — the guard the pins above scope.
#[test]
fn the_same_tails_behind_a_runtime_fronted_omp_demote_it() {
    for runtime in ["node", "bun"] {
        for tail in MARKED_TAILS {
            let tail = tail.trim_start_matches("omp ");
            let args = format!("{runtime} /opt/tools/omp {tail}");
            assert_eq!(
                recognize_agent_process(&row(runtime, &args)),
                None,
                "comm={runtime} args={args:?} is not an omp Session process"
            );
        }
    }
}
