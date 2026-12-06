//! Arc 13 rework (sabotage S09), criterion 3's regression half and the intent's Q5 door: omp's
//! negative markers (`-p`, `--print`, `--mode`, `--no-session`, `__omp_worker_*`, a subcommand)
//! demote only an **omp**-comm row. A Claude Code or opencode row that reaches the `ucomm`
//! fallback because its argv rules did not match keeps its own comm's Harness even when its
//! arguments mention `omp` beside one of those markers — the process-recognition change may not
//! move a Claude Code or opencode row that split correctly before.
//!
//! Regression-only: green on the tree it was written against.

use agentlemancer_agents::recognition::recognize_agent_process;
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

/// Argument shapes no argv rule reads as Claude Code or opencode, each carrying `omp` and one of
/// omp's own negative markers.
const MARKED_ARGS: [&str; 5] = [
    "wrapper omp -p text",
    "wrapper omp --print text",
    "wrapper omp --mode rpc",
    "wrapper omp --no-session",
    "wrapper omp __omp_worker_mnemopi_embed",
];

#[test]
fn a_claude_code_comm_row_is_never_demoted_by_omp_markers() {
    for args in MARKED_ARGS {
        assert_eq!(
            recognize_agent_process(&row("claude", args)),
            Some(HarnessKind::ClaudeCode),
            "comm=claude args={args:?} must stay Claude Code"
        );
    }
}

#[test]
fn an_opencode_comm_row_is_never_demoted_by_omp_markers() {
    for args in MARKED_ARGS {
        assert_eq!(
            recognize_agent_process(&row("opencode", args)),
            Some(HarnessKind::Opencode),
            "comm=opencode args={args:?} must stay opencode"
        );
    }
}

/// The same markers on an omp-comm row DO demote it — the guard the two pins above scope.
#[test]
fn the_same_markers_on_an_omp_comm_row_demote_it() {
    for args in MARKED_ARGS {
        assert_eq!(
            recognize_agent_process(&row("omp", args)),
            None,
            "comm=omp args={args:?} is not an interactive omp Session process"
        );
    }
}
