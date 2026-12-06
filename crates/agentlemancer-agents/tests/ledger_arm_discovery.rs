//! Arc 20 slice 3, round-1 redraft (F-1), acceptance A2/A3: **Rule Ar** through the REAL readers.
//!
//! Class: *a source the reader discovers while reading is watched before its bytes can justify a
//! published reading* (Rule Ar, ADR-0050; the driver's "no gap" contract). A fork's
//! ancestor is named by the fork's own records, so a cold plan cannot hold it. The synthesis probe
//! (round 1, F-1): both forks completed in one driver step, with the parent absent from the plan
//! armed before the read and present in the plan asked after it. This file drives the real
//! `LedgerDriver` over the real Claude Code and omp readers on the native forks and asserts, for each,
//! that no reading is published by a step whose first arming lacked the ancestor's file.
//!
//! Nothing sleeps; the roots are private temp directories.

use std::fs;
use std::path::{Path, PathBuf};

use agentlemancer_agents::claude_code::{ClaudeLedgerReader, project_dir_name};
use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};
use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    LaneCommand, LedgerBook, LedgerDemand, LedgerRequestId, LedgerTarget,
};
use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver, LedgerWake};
use agentlemancer_core::ports::{LedgerReader, LedgerWatchPlan};
use agentlemancer_core::tick_schedule::ElapsedMillis;

/// Unwraps a step of a fixture or a read, failing the test with what the step answered.
trait Must<T> {
    fn must(self) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("a step of the test failed: {error:?}"),
        }
    }
}

/// What one driver step did: the plans it armed, in order, and whether it published a reading.
struct StepRecord {
    armed: Vec<LedgerWatchPlan>,
    published_reading: bool,
}

/// Drives `reader` cold over `card` until the driver is idle; returns every step.
fn drive<R: LedgerReader>(reader: &mut R, card: CardId, folder: PathBuf) -> Vec<StepRecord> {
    let mut driver = LedgerDriver::new();
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    let mut wakes = Vec::new();
    driver.command(
        LaneCommand::Demand(LedgerDemand {
            request: LedgerRequestId::new(1),
            selected: Some(LedgerTarget { card, folder }),
            shown: Vec::new(),
        }),
        ElapsedMillis::new(0),
        &mut wakes,
    );
    let mut now = 0_u64;
    let mut steps = Vec::new();
    for _ in 0..200_000 {
        let mut armed = Vec::new();
        let mut wakes = Vec::new();
        let at = ElapsedMillis::new(now);
        let decision = driver.step(
            reader,
            &mut || at,
            &mut |_harness, _request, plan| armed.push(plan),
            &mut wakes,
        );
        let published_reading = wakes
            .iter()
            .any(|w| matches!(w, LedgerWake::Answer(a) if a.outcome.is_ok()));
        for wake in wakes {
            match wake {
                LedgerWake::Answer(answer) => {
                    book.install(answer);
                }
                LedgerWake::Dirty { card, at, epoch } => book.dirty(&card, at, epoch),
                LedgerWake::Building { card, at } => book.building(&card, at),
                // Arc 20 slice 6 (I29, ADR-0054): applied as the shell's `on_ledger` does.
                LedgerWake::Progress {
                    card,
                    generation,
                    read,
                    total,
                } => book.note_progress(
                    &card,
                    agentlemancer_core::ledger::ReadProgress {
                        generation,
                        read,
                        total,
                    },
                ),
                LedgerWake::WatchUnavailable(_) => {}
            }
        }
        match decision {
            Driven::Read => steps.push(StepRecord {
                armed,
                published_reading,
            }),
            Driven::Idle(Idle::Until(until)) => now = until.as_u64(),
            Driven::Idle(Idle::Blocked) => return steps,
            Driven::Idle(Idle::Exit) => panic!("the lane exited"),
        }
    }
    panic!("the driver never went idle");
}

/// Asserts the rule over `steps`: a reading was published, and every step that published one armed,
/// first, a plan whose `sources` name `ancestor`.
fn assert_rule_ar(steps: &[StepRecord], ancestor: &Path, what: &str) {
    let publishing: Vec<&StepRecord> = steps.iter().filter(|s| s.published_reading).collect();
    assert_eq!(publishing.len(), 1, "{what}: one reading is published");
    let first = publishing[0]
        .armed
        .first()
        .unwrap_or_else(|| panic!("{what}: the publishing step armed nothing"));
    assert!(
        first.sources.iter().any(|s| s == ancestor),
        "{what}: the reading was published by a step armed before the ancestor {} was in the plan \
         (armed sources: {:?})",
        ancestor.display(),
        first.sources
    );
    // And the cycle's first step, which read cold and found the ancestor, published nothing.
    assert!(
        !steps[0].published_reading,
        "{what}: the cold read that discovered the ancestor was published"
    );
}

fn live_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude-ledger-live/projects")
}

#[test]
fn rule_ar_a_cold_claude_fork_is_published_only_once_its_parent_is_in_the_armed_plan() {
    const FOLDER: &str = "/work/project-c570b666";
    const PARENT: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
    const FORK: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";
    let home = tempfile::tempdir().must();
    let slug = project_dir_name(Path::new(FOLDER));
    let project = home.path().join("projects").join(&slug);
    fs::create_dir_all(&project).must();
    for stem in [PARENT, FORK] {
        fs::copy(
            live_fixtures().join(&slug).join(format!("{stem}.jsonl")),
            project.join(format!("{stem}.jsonl")),
        )
        .must();
    }
    let mut reader = ClaudeLedgerReader::new(home.path().to_path_buf());
    let steps = drive(
        &mut reader,
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(FORK.to_owned()),
        },
        PathBuf::from(FOLDER),
    );
    assert_rule_ar(
        &steps,
        &project.join(format!("{PARENT}.jsonl")),
        "Claude Code's live fork",
    );
}

#[test]
fn rule_ar_a_cold_omp_fork_is_published_only_once_its_parent_is_in_the_armed_plan() {
    const SLUG: &str = "-work-project-59cf08a9";
    const O1_FILE: &str = "2026-01-25T09-44-04-755Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl";
    const O2: &str = "019bf833-3ed3-77ff-895f-6e4562ecbb36";
    const O2_FILE: &str = "2026-01-26T02-47-46-643Z_019bf833-3ed3-77ff-895f-6e4562ecbb36.jsonl";
    let native = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/omp-ledger/sessions");
    let dir = tempfile::tempdir().must();
    let agent = dir.path().join("agent");
    let slug = agent.join("sessions").join(SLUG);
    fs::create_dir_all(&slug).must();
    // Small cuts, so one chunk reads each whole: a fork whose cold read ends in one step is the
    // case a multi-step build hides (the plan it arms for step 2 already holds the parent).
    for (file, lines) in [(O1_FILE, 20), (O2_FILE, 12)] {
        let bytes = fs::read(native.join(SLUG).join(file)).must();
        let cut: Vec<u8> = bytes
            .split_inclusive(|b| *b == b'\n')
            .take(lines)
            .flatten()
            .copied()
            .collect();
        fs::write(slug.join(file), cut).must();
    }
    let mut reader = OmpLedgerReader::new(OmpLedgerRoots {
        agent_dir: agent.clone(),
    });
    let steps = drive(
        &mut reader,
        CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new(O2.to_owned()),
        },
        PathBuf::from("/work/project-59cf08a9"),
    );
    assert_rule_ar(&steps, &slug.join(O1_FILE), "omp's native fork O2");
}
