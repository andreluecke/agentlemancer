//! Arc 16 (step0-r3, R34): **a lane that ends while nothing changes** is observed on the
//! shell's next wake of any kind — not only when a send to it fails — and its facts turn Unknown
//! with exactly one notice for the life of the process. This file holds both lanes' halves: the
//! preview lane's (slice 4) and the `gh` lane's (slice 6). The send-failure paths are
//! `preview_lane_tests.rs` (i) and `github_lane_tests.rs` (f).
//!
//! Inline under `run` because it drives `Shell`'s private fields; built on
//! [`super::preview_lane_tests::Rig`] (the real shell, gather worker and lane over a `FakeMux`) and
//! [`super::github_lane_tests::GhRig`] (the real shell, gather worker over a `git_fixture`
//! repository, and lane over a counting stand-in `gh`).

use std::sync::Arc;

use agentlemancer_core::domain::PaneId;
use agentlemancer_core::ports::fakes::FakeMux;
use agentlemancer_core::preview::PreviewCommand;
use agentlemancer_ui::Selection;
use tempfile::TempDir;

use super::github_lane_tests::{Estate, GhRig, Setup, answered_rig, ok, one_worktree, until};
use super::preview_lane_tests::{Agent, Rig, card};
use crate::github_lane::{GhCommand, GhInput, GithubLane};
use crate::preview_lane::{LaneInput, PreviewLane};

/// How many standing notices say the preview stopped.
fn stopped_notices(rig: &Rig) -> usize {
    rig.shell
        .standing
        .iter()
        .filter(|notice| notice.summary == "preview stopped")
        .count()
}

/// Waits for the lane's thread to have ended — a definite event, yielded for rather than slept,
/// bounded only by the rigs' hang guard.
fn until_finished(rig: &Rig) {
    until("the preview lane to end", || {
        rig.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.preview.as_ref())
            .is_some_and(PreviewLane::is_finished)
    });
}

/// The target the shell last sent the preview lane, if any.
fn sent_target(rig: &Rig) -> Option<agentlemancer_core::preview::PreviewTarget> {
    rig.shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.sent.clone())
}

/// After the lane has ended behind the shell's back: first one **neutral** wake — the selection,
/// the frame, the clock and the accepted tick all unchanged, so the shell has nothing to send and
/// only the thread check can see the lane gone (R34) — then three accepted ticks with the same
/// agents, selection and frame. From that first wake on: `preview stopped`, never the last rows,
/// with one notice in all.
fn the_shell_sees_the_lane_gone_on_its_next_wake(rig: &mut Rig) {
    let reads = rig.reads().len();
    let sent_before = sent_target(rig);
    assert!(sent_before.is_some(), "the shell was watching the agent");
    rig.nudge();
    assert_eq!(
        sent_target(rig),
        sent_before,
        "the neutral wake had nothing new to send"
    );
    let text = rig.text();
    assert!(
        text.contains("preview stopped — restart agentlemancer"),
        "the neutral wake: {text}"
    );
    assert!(!text.contains("alpha"), "the neutral wake: no rows: {text}");
    assert_eq!(stopped_notices(rig), 1, "the neutral wake: one notice");
    for tick in 1..=3_u64 {
        rig.at(tick * 100);
        rig.tick();
        let text = rig.text();
        assert!(
            text.contains("preview stopped — restart agentlemancer"),
            "tick {tick}: {text}"
        );
        assert!(!text.contains("alpha"), "tick {tick}: no rows: {text}");
        assert_eq!(stopped_notices(rig), 1, "tick {tick}: one notice in all");
    }
    assert_eq!(rig.reads().len(), reads, "an ended lane reads nothing");
}

#[test]
fn a_preview_lane_shut_down_behind_the_shells_back_reads_stopped_at_the_next_wake() {
    let mut rig = Rig::new(&[Agent::live("a", 5)]);
    rig.mux
        .set_preview(PaneId::new(5), "alpha last row\n".to_owned());
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick();
    rig.settle();
    assert!(rig.text().contains("alpha last row"), "{}", rig.text());

    let Some(sender) = rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.preview.as_ref())
        .map(PreviewLane::sender)
    else {
        panic!("the rig runs a preview lane");
    };
    assert!(
        sender
            .send(LaneInput::command(PreviewCommand::Shutdown))
            .is_ok()
    );
    until_finished(&rig);
    the_shell_sees_the_lane_gone_on_its_next_wake(&mut rig);
}

#[test]
fn a_preview_lane_that_panics_reads_stopped_at_the_next_wake() {
    let mux = Arc::new(FakeMux::new());
    let (crash, crashed) = std::sync::mpsc::channel::<()>();
    let mut rig = Rig::with_lane(&[Agent::live("a", 5)], &mux, |_, _| {
        PreviewLane::spawn_with(move |_inputs| {
            let _ = crashed.recv();
            panic!("a defect inside the preview lane");
        })
    });
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick();
    assert!(
        !rig.text().contains("preview stopped"),
        "a running lane is not reported gone"
    );
    assert!(crash.send(()).is_ok());
    until_finished(&rig);
    the_shell_sees_the_lane_gone_on_its_next_wake(&mut rig);
}

// ---------------------------------------------------------------------------------------------
// The `gh` lane's half (slice 6)
// ---------------------------------------------------------------------------------------------

/// Waits for the `gh` lane's thread to have ended — a definite event, yielded for rather than
/// slept, bounded only by the rigs' hang guard.
fn until_gh_finished(rig: &GhRig) {
    until("the gh lane to end", || {
        rig.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.github.as_ref())
            .is_some_and(GithubLane::is_finished)
    });
}

/// After the `gh` lane has ended behind the shell's back: three accepted ticks with the same
/// branches, tips and frame — so the ask is unchanged and no send happens — read `Unknown — the
/// GitHub lane stopped` from the first wake on, with one notice in all and no further call.
fn the_shell_sees_the_gh_lane_gone_on_its_next_wake(
    rig: &mut GhRig,
    w: &std::path::Path,
    calls: usize,
) {
    let sent = rig.sent();
    for tick in 1..=3_u64 {
        let at = rig.now() + 100;
        rig.at(at);
        rig.tick();
        assert_eq!(
            rig.pr_line(w),
            "PR: Unknown — the GitHub lane stopped",
            "tick {tick}"
        );
        assert_eq!(rig.stopped_notices(), 1, "tick {tick}: one notice in all");
        assert_eq!(
            rig.sent(),
            sent,
            "tick {tick}: the ask is unchanged, nothing is sent"
        );
    }
    assert_eq!(rig.gh.calls().len(), calls, "an ended lane calls nothing");
}

#[test]
fn a_github_lane_shut_down_behind_the_shells_back_reads_stopped_at_the_next_wake() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let Some(sender) = rig.sender() else {
        panic!("the rig runs a gh lane");
    };
    assert!(sender.send(GhInput::command(GhCommand::Shutdown)).is_ok());
    until_gh_finished(&rig);
    the_shell_sees_the_gh_lane_gone_on_its_next_wake(&mut rig, &w, 1);
}

#[test]
fn a_github_lane_that_panics_reads_stopped_at_the_next_wake() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    let w = estate.worktree("w", "a");
    let (crash, crashed) = std::sync::mpsc::channel::<()>();
    let driver: Box<dyn FnOnce(std::sync::mpsc::Receiver<GhInput>) + Send> =
        Box::new(move |_inputs| {
            let _ = crashed.recv();
            panic!("a defect inside the gh lane");
        });
    let mut rig = GhRig::with_lane(&estate, Setup::default(), Some(driver));
    rig.select_worktree(&w);
    rig.tick();
    assert_eq!(
        rig.pr_line(&w),
        "PR: not asked yet",
        "a running lane is not reported gone"
    );
    assert!(crash.send(()).is_ok());
    until_gh_finished(&rig);
    the_shell_sees_the_gh_lane_gone_on_its_next_wake(&mut rig, &w, 0);
}
