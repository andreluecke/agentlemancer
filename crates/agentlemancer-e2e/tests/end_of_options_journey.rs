//! **J66 — a Summon prompt's words are never a flag, a marker or a Session id** (Arc 22 slice 2,
//! C7 findings F-A, F-B and F-D; the operator's ruling OP-7, 2026-11-12).
//!
//! The observer reads a process's argv from `ps … args=`, which joins argv with spaces. The Summon
//! prompt forms the adapters build put the prompt last — `[omp, --, <p>]`, `[opencode,
//! --prompt=<p>]` — so what follows the first `--` (omp) or starts at the `--prompt=` word
//! (opencode) is prompt, not options. In a private headless `WezTerm`, with the real binary, the
//! stand-in `omp` and `opencode` (their `ps` args are what C7 measured, behind the stub's own
//! interpreter path):
//!
//! - F-A: an omp holding `--print`, `-p`, `--mode…` or `--no-session` words in its prompt is an
//!   omp in its pane (`gentle raise` names its missing Session, never "no agent process"), while
//!   the same flags before the `--` still make a non-Session process;
//! - F-B: an opencode whose prompt reads `explain --session <a Dead Session's id> please`
//!   revives no Card (doctor's fresh tick reads the Session Dead; `gentle raise` refuses naming
//!   nothing and writes nothing), while a real `--session <id>` before the prompt word still names
//!   its Session;
//! - F-D: the same for omp and `--resume`.
//!
//! No model, no Integration. Run with:
//!
//! ```text
//! cargo build --workspace
//! AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test end_of_options_journey -- --ignored --test-threads=1
//! ```

use std::fs;
use std::path::Path;

use agentlemancer_e2e::{Harness, Placement};
use anyhow::{Result, bail, ensure};

/// The skip guard every journey opens with.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

/// The dead Sessions the prompts name.
const OPENCODE_SESSION: &str = "ses_j66000000000000000000old";
const OMP_SESSION: &str = "01a166c3-78d2-706b-991e-cc4d842ea166";

/// What `gentle raise` says of a pane that holds no recognised agent.
const NO_AGENT: &str = "no agent process in pane";
/// What it says of a recognised agent that has named no Session.
const UNNAMED: &str = "has not named its";

/// `gentle raise <pane>`'s refusal, as a string; a success is a failure of the journey.
fn raise_refusal(harness: &Harness, pane: u64) -> Result<String> {
    match harness.run_agentlemancer(&["raise", &pane.to_string()]) {
        Ok(said) => bail!("`gentle raise {pane}` was expected to refuse, but succeeded: {said}"),
        Err(error) => Ok(error.to_string()),
    }
}

/// A stub pane running `argv` after the stub's own path, ready.
fn stub_pane(harness: &Harness, stub: &Path, argv: &[&str], ready: &str) -> Result<u64> {
    let stub = stub.to_string_lossy().into_owned();
    let mut command = vec![stub.as_str()];
    command.extend_from_slice(argv);
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &command)?;
    harness.wait_for_text(pane, &format!("the stub for {argv:?}"), |text| {
        text.contains(ready)
    })?;
    Ok(pane)
}

const OMP_READY: &str = "e2e omp fixture ready";
const OPENCODE_READY: &str = "opencode fixture ready";

/// The depth-2 file omp leaves for a Session: line 1 the title slot, line 2 the `session` header.
fn write_omp_session(agent_dir: &Path, cwd: &str) -> Result<()> {
    let sessions_dir = agent_dir.join("sessions").join("-j66-project-");
    fs::create_dir_all(&sessions_dir)?;
    let bare = r#"{"type":"title","v":1,"title":"J66 Old Session","source":"auto","updatedAt":"2026-01-01T00:00:00Z","pad":""}"#;
    let title_slot = format!(
        "{}{}}}",
        &bare[..bare.len() - 1],
        " ".repeat(256usize.saturating_sub(bare.len()))
    );
    let header = format!(
        r#"{{"type":"session","version":3,"id":"{OMP_SESSION}","timestamp":"2026-01-01T00:00:00.000Z","cwd":"{cwd}"}}"#
    );
    fs::write(
        sessions_dir.join(format!("2026-01-01T00-00-00-000Z_{OMP_SESSION}.jsonl")),
        format!("{title_slot}\n{header}\n"),
    )?;
    Ok(())
}

#[test]
#[ignore = "J66 needs a real private WezTerm mux"]
fn j66_an_omp_prompt_holding_a_marker_word_is_still_an_omp_in_its_pane() -> Result<()> {
    let harness = harness!();
    let stub = harness.omp_stub_bin();

    // C7's om2F1–om2F6: `[omp, --, <p>]`, the prompt holding a marker word, leading or not.
    for prompt in [
        "--print this sentence please",
        "explain --print in the manual",
        "--mode=rpc explain",
        "explain --mode=rpc in the manual",
        "--no-session explain",
        "explain --no-session in the manual",
        "explain -p in the manual",
    ] {
        let pane = stub_pane(&harness, &stub, &["--", prompt], OMP_READY)?;
        let said = raise_refusal(&harness, pane)?;
        ensure!(
            !said.contains(NO_AGENT)
                && said.contains(UNNAMED)
                && said.contains(&format!("pane {pane}")),
            "omp with the prompt {prompt:?} is an omp in pane {pane}; raise said: {said}"
        );
    }

    // Controls: the same words before the `--` (or with no `--`) still make a process that is not
    // an interactive omp Session.
    for argv in [
        vec!["--print"],
        vec!["-p", "--", "explain the manual"],
        vec!["--mode", "rpc"],
        vec!["--mode=rpc", "--", "hi"],
        vec!["--no-session", "--", "hi"],
    ] {
        let pane = stub_pane(&harness, &stub, &argv, OMP_READY)?;
        let said = raise_refusal(&harness, pane)?;
        ensure!(
            said.contains(&format!("{NO_AGENT} {pane}")),
            "omp {argv:?} is not a Session process; raise said: {said}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "J66 needs a real private WezTerm mux"]
fn j66_an_opencode_prompt_naming_a_session_revives_no_card_and_a_real_resume_still_names_it()
-> Result<()> {
    let harness = harness!();
    let stub = harness.opencode_stub_bin();
    harness.seed_opencode_catalog(OPENCODE_SESSION)?;
    harness.track_opencode(&[OPENCODE_SESSION])?;
    let dead = format!("opencode / {OPENCODE_SESSION}: state=Dead");

    let quiet = harness.run_agentlemancer(&["doctor"])?;
    ensure!(
        quiet.contains(&dead),
        "the Session is Dead before anything runs:\n{quiet}"
    );
    let before = harness.state_bytes()?;

    // C7's oc2X1/oc2X2: `[opencode, --prompt=<p>]`, the prompt naming the Dead Session.
    let prompt = format!("--prompt=explain --session {OPENCODE_SESSION} please");
    let pane = stub_pane(&harness, &stub, &[&prompt], OPENCODE_READY)?;
    let said = raise_refusal(&harness, pane)?;
    ensure!(
        said.contains(UNNAMED) && !said.contains(OPENCODE_SESSION),
        "the opencode in pane {pane} has named no Session; raise said: {said}"
    );
    ensure!(
        harness.state_bytes()? == before,
        "a refusal never touches state.json"
    );
    let report = harness.run_agentlemancer(&["doctor"])?;
    ensure!(
        report.contains(&dead),
        "a prompt's `--session` revived the Dead Session's Card:\n{report}"
    );

    // Control: a real resume, with a prompt after it, names its Session.
    let resumed = stub_pane(
        &harness,
        &stub,
        &["--session", OPENCODE_SESSION, "--prompt=hello world"],
        OPENCODE_READY,
    )?;
    let said = harness.run_agentlemancer(&["raise", &resumed.to_string()])?;
    ensure!(
        said.contains(&format!("pane {resumed}")) && said.contains(OPENCODE_SESSION),
        "`--session <id>` before the prompt word names its Session; raise said: {said}"
    );
    Ok(())
}

#[test]
#[ignore = "J66 needs a real private WezTerm mux"]
fn j66_an_omp_prompt_naming_a_session_revives_no_card_and_a_real_resume_still_names_it()
-> Result<()> {
    let harness = harness!();
    let stub = harness.omp_stub_bin();
    write_omp_session(
        &harness.omp_agent_dir(),
        &harness.work_dir().to_string_lossy(),
    )?;
    harness.track_omp(&[OMP_SESSION])?;
    let dead = format!("omp / {OMP_SESSION}: state=Dead");

    let quiet = harness.run_agentlemancer(&["doctor"])?;
    ensure!(
        quiet.contains(&dead),
        "the Session is Dead before anything runs:\n{quiet}"
    );
    let before = harness.state_bytes()?;

    // C7's om2X1: `[omp, --, <p>]`, the prompt naming the Dead Session after `--resume`.
    let prompt = format!("explain --resume {OMP_SESSION} please");
    let pane = stub_pane(&harness, &stub, &["--", &prompt], OMP_READY)?;
    let said = raise_refusal(&harness, pane)?;
    ensure!(
        said.contains(UNNAMED) && !said.contains(OMP_SESSION),
        "the omp in pane {pane} has named no Session; raise said: {said}"
    );
    ensure!(
        harness.state_bytes()? == before,
        "a refusal never touches state.json"
    );
    let report = harness.run_agentlemancer(&["doctor"])?;
    ensure!(
        report.contains(&dead),
        "a prompt's `--resume` revived the Dead Session's Card:\n{report}"
    );

    // Control: a real resume, and one that carries a prompt after `--`, names its Session.
    let resumed = stub_pane(
        &harness,
        &stub,
        &["--resume", OMP_SESSION, "--", "explain --no-session please"],
        OMP_READY,
    )?;
    let said = harness.run_agentlemancer(&["raise", &resumed.to_string()])?;
    ensure!(
        said.contains(&format!("pane {resumed}")) && said.contains(OMP_SESSION),
        "`--resume <id>` before the `--` names its Session; raise said: {said}"
    );
    Ok(())
}
