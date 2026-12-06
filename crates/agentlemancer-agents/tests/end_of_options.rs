//! ADR-0057 (options end at the first `--`): a Summon prompt's words are never a flag, a marker
//! or a Session id.
//!
//! The observer reads a process's argv from `ps … args=`, which joins the argv with spaces, so a
//! prompt placed on a Harness's command line is indistinguishable from the Harness's own options.
//! The ruling: **options end** after the first standalone `--` word (Claude Code, omp) and from the
//! first `--prompt=` word on (opencode). Every adapter's argv reader stops there.
//!
//! The strings below are the `ps` args C7 measured (cases
//! oc2X1, oc2X2, om2X1), with the controls that every honest reading before the boundary is
//! unchanged. Public parsers only: `opencode::session_in_argv` and `omp::omp_session_in_argv`.
//!
//! The boundary is searched only AFTER the Harness's own executable (omp: the first token whose
//! final path component is `omp`; opencode: the first whose is `opencode`), so a `--` or a
//! `--prompt=` word that sits before it — in a runtime's options or in a configured spaced path —
//! ends nothing and every ordinary resume is read as it always was. Controls below pin that.
//!
//! Residual, said and not pinned: a hand-launched `opencode --prompt <p>` in its two-word form
//! has no boundary word, so a `--session` inside such a prompt is still read.

use agentlemancer_agents::omp::omp_session_in_argv;
use agentlemancer_agents::opencode::session_in_argv;
use agentlemancer_core::domain::SessionId;

const OC_OLD: &str = "ses_e32131823ffeN13Rqi4fz3UM5R";
const OC_OTHER: &str = "ses_e320fe873ffegtWeewEZ4Hwdg4";
const OMP_OLD: &str = "01a1cdf1-0d34-7066-bea2-139df866af84";
const OMP_OTHER: &str = "01a1cdfc-acf0-7739-8b81-70236432ffbf";

fn session(id: &str) -> Option<SessionId> {
    SessionId::new(id.to_owned()).into()
}

// ---- opencode: from the first `--prompt=` word on, nothing is read (F-B) --------------------

/// oc2X1 and oc2X2 as measured: the prompt names an existing, Dead Session after `--session`.
#[test]
fn an_opencode_prompt_naming_a_session_names_none() {
    for args in [
        format!("/home/u/.opencode/bin/opencode --prompt=explain --session {OC_OLD} please"),
        format!("/home/u/.opencode/bin/opencode --prompt=explain --session {OC_OTHER} please"),
        // Leading, and with the equals spelling inside the prompt.
        format!("opencode --prompt=--session {OC_OLD}"),
        format!("opencode --prompt=--session={OC_OLD}"),
        format!("opencode --prompt=explain --session={OC_OLD} please"),
        // The prompt twice naming two Sessions is no ambiguity at all: it names none.
        format!("opencode --prompt=a --session {OC_OLD} then --session {OC_OTHER}"),
        // A spaced install path (the matrix's `cc2P`/`oc2P` shape).
        format!("/tmp/capture/bin dir/opencode --prompt=explain --session {OC_OLD} please"),
    ] {
        assert_eq!(
            session_in_argv(&args),
            None,
            "{args:?}: a prompt's words name no Session"
        );
    }
}

/// The options before the prompt word are still read: the boundary moves the end of the options,
/// not their start.
#[test]
fn an_opencode_session_flag_before_the_prompt_word_is_still_read() {
    assert_eq!(
        session_in_argv(&format!("opencode --session {OC_OLD}")),
        session(OC_OLD)
    );
    assert_eq!(
        session_in_argv(&format!("opencode --session={OC_OLD}")),
        session(OC_OLD)
    );
    assert_eq!(
        session_in_argv(&format!("/opt/homebrew/bin/opencode --session {OC_OLD}")),
        session(OC_OLD)
    );
    // A resume that also carries a prompt: the Session before the prompt word is the Session, and
    // the prompt's own `--session` word is not a second one (it made this `None` before).
    assert_eq!(
        session_in_argv(&format!(
            "opencode --session {OC_OLD} --prompt=explain --session {OC_OTHER} please"
        )),
        session(OC_OLD)
    );
    assert_eq!(
        session_in_argv(&format!("opencode --session={OC_OLD} --prompt=hello world")),
        session(OC_OLD)
    );
    // Two Sessions named before any prompt word is still ambiguity, as today.
    assert_eq!(
        session_in_argv(&format!("opencode --session {OC_OLD} --session {OC_OTHER}")),
        None
    );
    // And a prompt alone, with no Session flag anywhere, names none.
    assert_eq!(
        session_in_argv("opencode --prompt=Reply with the single word PONG."),
        None
    );
    assert_eq!(session_in_argv("opencode"), None);
}

// ---- omp: after the first standalone `--`, nothing is read (F-D) ----------------------------

/// om2X1 as measured, in every spelling omp reads a resume in.
#[test]
fn an_omp_prompt_naming_a_session_names_none() {
    for args in [
        format!("/home/u/.local/bin/omp -- explain --resume {OMP_OLD} please"),
        format!("omp -- --resume {OMP_OLD}"),
        format!("omp -- explain -r {OMP_OLD} please"),
        format!("omp -- explain --resume={OMP_OLD} please"),
        format!("omp -- explain --resume 2026-09-01T12:00:00.000Z_{OMP_OLD}.jsonl please"),
        // A runtime in front and a spaced executable path: recognition accepts both shapes.
        format!("bun /tmp/omp -- explain --resume {OMP_OLD} please"),
        format!("/tmp/Application Support/omp -- explain --resume {OMP_OLD} please"),
        format!("/tmp/capture/bin dir/omp -- explain --resume {OMP_OLD} please"),
    ] {
        assert_eq!(
            omp_session_in_argv(&args),
            None,
            "{args:?}: a prompt's words name no Session"
        );
    }
}

/// `--no-session` is a marker too: after `--` it is prompt text, and it must not void a resume
/// that came before the prompt.
#[test]
fn an_omp_prompt_holding_no_session_does_not_void_a_resume_before_it() {
    assert_eq!(
        omp_session_in_argv(&format!(
            "omp --resume {OMP_OLD} -- explain --no-session please"
        )),
        session(OMP_OLD)
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp -r {OMP_OLD} -- --no-session")),
        session(OMP_OLD)
    );
    // The resume before `--` and a prompt naming another one: the first, not ambiguity.
    assert_eq!(
        omp_session_in_argv(&format!(
            "omp --resume {OMP_OLD} -- explain --resume {OMP_OTHER} please"
        )),
        session(OMP_OLD)
    );
}

/// Every honest reading before the boundary is unchanged.
#[test]
fn omp_resume_and_no_session_before_any_double_dash_read_as_they_did() {
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume {OMP_OLD}")),
        session(OMP_OLD)
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp -r {OMP_OLD}")),
        session(OMP_OLD)
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume={OMP_OLD}")),
        session(OMP_OLD)
    );
    assert_eq!(
        omp_session_in_argv(&format!("bun /tmp/omp --resume {OMP_OLD}")),
        session(OMP_OLD)
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --resume {OMP_OLD} --no-session")),
        None
    );
    assert_eq!(
        omp_session_in_argv(&format!("omp --no-session --resume {OMP_OLD} -- hi")),
        None
    );
    // A prompt alone names nothing; a bare `--` with nothing after it names nothing.
    assert_eq!(
        omp_session_in_argv("omp -- Reply with the single word PONG."),
        None
    );
    assert_eq!(omp_session_in_argv("omp --"), None);
}

// ---- the boundary is searched after the executable only (D9) -----------------------------------

/// A `--prompt=` word before the opencode executable (a spaced install path, a runtime's option) is
/// not the boundary: an ordinary resume through such a path is still read. After the executable the
/// boundary still ends the options.
#[test]
fn an_opencode_boundary_word_before_the_executable_ends_nothing() {
    for args in [
        format!("/tmp/install --prompt=directory /opencode --session {OC_OLD}"),
        format!("/tmp/in --prompt=x stall/opencode --session={OC_OLD}"),
        format!("node /tmp/in --prompt=x/opencode --session {OC_OLD}"),
    ] {
        assert_eq!(session_in_argv(&args), session(OC_OLD), "{args:?}");
    }
    // Two real options before the executable's boundary are still ambiguity.
    assert_eq!(
        session_in_argv(&format!(
            "/tmp/install --prompt=directory /opencode --session {OC_OLD} --session {OC_OTHER}"
        )),
        None
    );
}

/// The boundary AFTER the executable of such a spaced path still ends the options (failing first:
/// today the prompt's own words are read).
#[test]
fn an_opencode_boundary_word_after_a_spaced_executable_still_ends_the_options() {
    assert_eq!(
        session_in_argv(&format!(
            "/tmp/install --prompt=directory /opencode --session {OC_OLD} --prompt=a --session {OC_OTHER} b"
        )),
        session(OC_OLD)
    );
    for args in [
        format!("/tmp/install --prompt=directory /opencode --prompt=hi --session {OC_OLD} x"),
        format!("/tmp/in --prompt=x stall/opencode --prompt=hi --session={OC_OLD}"),
    ] {
        assert_eq!(session_in_argv(&args), None, "{args:?}");
    }
}

/// A standalone `--` before the omp executable (a runtime's own, a spaced path's) is not the
/// boundary: a real resume or `--no-session` after the executable is read as always.
#[test]
fn an_omp_double_dash_before_the_executable_ends_nothing() {
    for args in [
        format!("/tmp/in -- stall/omp --resume {OMP_OLD}"),
        format!("bun -- /tmp/omp --resume {OMP_OLD}"),
        format!("bun -- /tmp/omp -r {OMP_OLD}"),
        format!("bun -- /tmp/omp --resume={OMP_OLD}"),
    ] {
        assert_eq!(omp_session_in_argv(&args), session(OMP_OLD), "{args:?}");
    }
    for args in [
        format!("/tmp/in -- stall/omp --no-session --resume {OMP_OLD}"),
        format!("bun -- /tmp/omp --resume {OMP_OLD} --no-session"),
    ] {
        assert_eq!(omp_session_in_argv(&args), None, "{args:?}");
    }
}

/// After the executable the boundary ends the options, spaced path or not (failing first).
#[test]
fn an_omp_double_dash_after_a_spaced_executable_still_ends_the_options() {
    assert_eq!(
        omp_session_in_argv(&format!("/tmp/in -- stall/omp -- --resume {OMP_OLD}")),
        None
    );
}
