//! ADR-0028: omp's exclusion holds on
//! **every** recognition arm. Only an interactive omp is an omp Session process; a
//! runtime-fronted omp (`node …/omp`, `bun …/omp`) carrying a helper marker, a
//! non-interactive flag or a TUI subcommand is no more a Session process than the same argv run
//! directly, which `recognize_agent_process` already answers `None` for.
//!
//! For a runtime-fronted omp the "first argument" a subcommand is read from is the one after the
//! omp script, exactly as for a direct `omp` it is the one after argv0.
//!
//! The pins bound the fix: an interactive runtime-fronted omp is still omp, and the exclusion is
//! omp's alone — a runtime-fronted Claude Code `-p` stays Claude Code (intent Q5: Claude Code and
//! opencode rows do not move).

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

/// QA's two smokes, and the rest of omp's negative markers, behind each runtime.
#[test]
fn a_runtime_fronted_omp_helper_or_non_interactive_run_is_not_an_omp_session_process() {
    for runtime in ["node", "bun"] {
        for tail in [
            "--mode rpc",
            "--mode=rpc",
            "__omp_worker_mnemopi_embed",
            "-p hello",
            "--print hello",
            "--no-session",
            "git",
            "ps",
        ] {
            let args = format!("{runtime} /tmp/omp {tail}");
            assert_eq!(
                recognize_agent_process(&row(runtime, &args)),
                None,
                "{args:?} is not an interactive omp Session process"
            );
        }
    }
}

/// QA-OMP-SPACED-PATH-EXCLUSION: a runtime-fronted omp at a spaced path still has its
/// subcommand excluded — the subcommand is the argument after the executable.
#[test]
fn a_runtime_fronted_subcommand_after_a_spaced_omp_path_is_not_an_omp_session_process() {
    for args in [
        "node /tmp/Application Support/omp git",
        "node /tmp/Application Support/omp ps",
        "bun /tmp/Application Support/omp shell",
    ] {
        let runtime = args.split(' ').next().unwrap_or_default();
        assert_eq!(
            recognize_agent_process(&row(runtime, args)),
            None,
            "{args:?} is an omp subcommand, not a Session"
        );
    }
}

/// Regression pin: an interactive runtime-fronted omp is still recognised.
#[test]
fn an_interactive_runtime_fronted_omp_is_still_omp() {
    for args in [
        "node /tmp/omp",
        "bun /tmp/omp",
        "bun /tmp/omp --resume 11111111-1111-4111-8111-111111111111",
    ] {
        let runtime = args.split(' ').next().unwrap_or_default();
        assert_eq!(
            recognize_agent_process(&row(runtime, args)),
            Some(HarnessKind::Omp),
            "{args:?} is an interactive omp"
        );
    }
}

/// Regression pin: the exclusion is omp's — a runtime-fronted Claude Code print run keeps its
/// Harness exactly as before the arc.
#[test]
fn a_runtime_fronted_claude_code_print_run_keeps_its_harness() {
    assert_eq!(
        recognize_agent_process(&row("node", "node /opt/bin/claude -p hello")),
        Some(HarnessKind::ClaudeCode)
    );
}
