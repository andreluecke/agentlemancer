//! ADR-0028: an omp argv carrying `--no-session` names no Session, wherever the flag sits and
//! whatever resume flag sits beside it. The `HarnessAdapter::session_in_argv` contract is
//! positive-recognition-or-nothing (criterion 4), and a session-less invocation persists nothing a
//! Card could be.
//!
//! Exercised through the adapter's trait method — the seam `gather` calls — and through the
//! public parser it delegates to.

use std::path::Path;

use agentlemancer_agents::omp::{Omp, omp_session_in_argv};
use agentlemancer_core::ports::HarnessAdapter;

const ID: &str = "11111111-1111-4111-8111-111111111111";

fn adapter() -> Omp {
    // A root that does not exist: `session_in_argv` reads argv only, never the store.
    let root = Path::new("/nonexistent/agentlemancer-test/agent");
    Omp::new(
        root,
        root.join("no-such-agentlemancer"),
        root.join("events"),
    )
}

fn session_less_argvs() -> Vec<String> {
    vec![
        format!("omp --resume {ID} --no-session"),
        format!("omp --no-session --resume {ID}"),
        format!("omp -r {ID} --no-session"),
        format!("omp --no-session -r {ID}"),
        format!("omp --resume={ID} --no-session"),
        format!("omp --resume 2026-09-01T12:00:00.000Z_{ID}.jsonl --no-session"),
    ]
}

#[test]
fn no_session_beside_a_resume_flag_names_no_session() {
    let omp = adapter();
    for argv in session_less_argvs() {
        assert_eq!(
            omp.session_in_argv(&argv),
            None,
            "the adapter contract: {argv:?} is session-less"
        );
        assert_eq!(
            omp_session_in_argv(&argv),
            None,
            "the public parser: {argv:?} is session-less"
        );
    }
}

/// Regression pin: the same resume spellings without `--no-session` still name the Session.
#[test]
fn the_same_resume_spellings_without_no_session_name_the_session() {
    let omp = adapter();
    for argv in session_less_argvs() {
        let resumed = argv.replace(" --no-session", "");
        assert_eq!(
            omp.session_in_argv(&resumed)
                .as_ref()
                .map(agentlemancer_core::domain::SessionId::as_str),
            Some(ID),
            "{resumed:?} names {ID}"
        );
    }
}
