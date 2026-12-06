//! The `gh` lane (`ADR-0034`, R15): one thread beside the gather worker that asks
//! git where each drawn worktree branch pushes (R44) and asks the user's `gh` about its pull
//! request — only for the branches the shell says a `PR:` line is drawn for.
//!
//! A thin driver of the pure [`GhSchedule`]: **before every step it drains its channel** into
//! [`GhSchedule::on_ask`] (the latest ask wins; a queued `Shutdown` ends the thread before any
//! further step), then asks [`GhSchedule::next_call`] — `Resolve` → R44's two guarded git calls
//! inside the key's worktree, then `on_resolved`; `Call` → one [`GhCli::pull_requests`], then
//! `answered`; `WaitUntil` → a bounded receive; `Idle` → a blocking one. One step at a time, so
//! one call is ever in flight.
//!
//! Every answer reaches the shell as [`Wake::Github`] under the key and [`BranchEpoch`] it was
//! asked under; git's and gh's own text never leaves the adapters (fixed reasons only). Never
//! spawned when `[github] pull_requests = false`.
//!
//! A lane that has ended — however — is a fact the shell observes on its next wake
//! ([`GithubLane::is_finished`], R34); nothing restarts it.
//!
//! [`BranchEpoch`]: agentlemancer_core::github::BranchEpoch

use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;

use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::git_facts::BranchName;
use agentlemancer_core::github::{
    GH_RESOLVE_BUDGET_MILLIS, GhAsk, GhRound, GhSchedule, GhStep, GhUnknown, GithubHosts,
    ResolvedPush,
};
use agentlemancer_system::github::GhCli;
use agentlemancer_system::worktree_probe::{GitRunner, WorktreeProbe};

use crate::poll::Wake;
use crate::preview_lane::LaneClock;

/// What the shell tells the lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GhCommand {
    /// The branches whose `PR:` line this frame draws, with their tips and epochs (R23, R46).
    Ask(GhAsk),
    /// End the thread: no further step starts.
    Shutdown,
}

/// One message to the lane: a [`GhCommand`], and/or a request answered once the lane has
/// applied everything before it and has nothing left to do at this instant. Only tests ask for
/// the answer — the shell never does — which is how they synchronise without sleeping.
#[derive(Debug)]
pub(crate) struct GhInput {
    /// What the shell decided, if anything.
    pub(crate) command: Option<GhCommand>,
    /// Answered when the lane is about to wait: every message before it applied, and every
    /// step due at this instant done and delivered.
    pub(crate) settle: Option<Sender<()>>,
}

impl GhInput {
    /// One command, nothing to answer.
    pub(crate) const fn command(command: GhCommand) -> Self {
        Self {
            command: Some(command),
            settle: None,
        }
    }
}

/// R44: where a local branch pushes, as git says when asked inside its worktree.
pub(crate) trait PushResolver: Send {
    /// git's answer, or the fixed reason (`GhUnknown::PushUnresolved` when git could not run).
    fn resolve_push(&self, worktree: &Path, branch: &BranchName)
    -> Result<ResolvedPush, GhUnknown>;
}

/// The production resolver: the guarded git probe, reading a push URL as GitHub only on the
/// hosts `config.toml` makes GitHub hosts (`[github] hosts`, `ADR-0048`), read once at start.
pub(crate) struct ProbeResolver<R> {
    /// The guarded, read-only git probe.
    pub(crate) probe: WorktreeProbe<R>,
    /// github.com and every configured Enterprise host.
    pub(crate) hosts: GithubHosts,
}

impl<R: GitRunner + Send> PushResolver for ProbeResolver<R> {
    fn resolve_push(
        &self,
        worktree: &Path,
        branch: &BranchName,
    ) -> Result<ResolvedPush, GhUnknown> {
        self.probe.resolve_push(worktree, branch, &self.hosts)
    }
}

/// Everything the production driver runs with.
pub(crate) struct GhLaneParts {
    /// Asks git for a branch's push destination.
    pub(crate) resolver: Box<dyn PushResolver>,
    /// The user's `gh` (a stand-in in tests).
    pub(crate) gh: GhCli,
    /// The shell's monotonic clock.
    pub(crate) clock: Box<dyn LaneClock>,
    /// The wall clock, for the rate-limit window.
    pub(crate) wall: fn() -> Timestamp,
    /// Where rounds are delivered.
    pub(crate) wake: Sender<Wake>,
}

/// The shell's handle on the running lane: its command sender and its thread.
#[derive(Debug)]
pub(crate) struct GithubLane {
    commands: Sender<GhInput>,
    thread: JoinHandle<()>,
}

impl GithubLane {
    /// Starts the production driver over `parts`.
    pub(crate) fn spawn(parts: GhLaneParts) -> Self {
        Self::spawn_with(move |inputs| drive(&parts, &inputs))
    }

    /// Starts `driver` on the lane's thread with the receiving end of its channel — the
    /// production [`drive`], or a test's own body for a lane that ends by a panic (R34).
    pub(crate) fn spawn_with(driver: impl FnOnce(Receiver<GhInput>) + Send + 'static) -> Self {
        let (commands, inputs) = mpsc::channel();
        let thread = std::thread::spawn(move || driver(inputs));
        Self { commands, thread }
    }

    /// Hands the lane one ask. `false` when the lane can no longer receive it — it has ended,
    /// or dropped its receiver — which the shell treats as the lane being gone (R34).
    pub(crate) fn send(&self, ask: GhAsk) -> bool {
        self.commands
            .send(GhInput::command(GhCommand::Ask(ask)))
            .is_ok()
    }

    /// Whether the lane's thread has ended, by any exit: a return, a `Shutdown` the shell did not
    /// send, or a panic (R34).
    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// A clone of the command sender, so a test can reach the lane as the shell does — or end it
    /// behind the shell's back.
    #[cfg(test)]
    pub(crate) fn sender(&self) -> Sender<GhInput> {
        self.commands.clone()
    }
}

impl Drop for GithubLane {
    /// Ends the lane with the shell: it asks nothing for a shell that is gone.
    fn drop(&mut self) {
        let _ = self.commands.send(GhInput::command(GhCommand::Shutdown));
    }
}

/// The production driver: drains, decides, resolves, calls or waits, until `Shutdown` or until
/// nobody is left to tell.
fn drive(parts: &GhLaneParts, inputs: &Receiver<GhInput>) {
    let mut schedule = GhSchedule::new();
    // Settle requests waiting for the lane's next quiet moment; only tests send one.
    let mut settles: Vec<Sender<()>> = Vec::new();
    loop {
        loop {
            match inputs.try_recv() {
                Ok(input) => {
                    if apply(&mut schedule, input, &mut settles) == Flow::Exit {
                        answer(&mut settles);
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let now = parts.clock.now();
        let received = match schedule.next_call(now, (parts.wall)()) {
            GhStep::Resolve(keys) => {
                // Local git only, no gap between them; bounded by count (the schedule's) and by
                // the step's clock bound — the rest are resolved by the next step.
                let started = parts.clock.now();
                for key in keys {
                    let spent = parts.clock.now().as_u64().saturating_sub(started.as_u64());
                    if spent >= GH_RESOLVE_BUDGET_MILLIS {
                        break;
                    }
                    let resolved = parts
                        .resolver
                        .resolve_push(key.chamber.as_path(), &key.branch);
                    let round = schedule.on_resolved(&key, resolved, parts.clock.now());
                    if let Some(round) = round
                        && parts.wake.send(Wake::Github(round)).is_err()
                    {
                        return;
                    }
                }
                schedule.resolutions_ended();
                continue;
            }
            GhStep::Call(call) => {
                let pushed: Vec<BranchName> = call
                    .branches
                    .iter()
                    .map(|(_, pushed, _, _)| pushed.clone())
                    .collect();
                let outcome = parts.gh.pull_requests(&call.repo, &pushed);
                let at = parts.clock.now();
                let round = GhRound::of_call(&call, &outcome, at);
                schedule.answered(call, &round, at);
                if parts.wake.send(Wake::Github(round)).is_err() {
                    return;
                }
                continue;
            }
            GhStep::WaitUntil(deadline) => {
                answer(&mut settles);
                match parts.clock.wait_for(deadline) {
                    Some(timeout) => match inputs.recv_timeout(timeout) {
                        Ok(input) => Some(input),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    },
                    None => match inputs.recv() {
                        Ok(input) => Some(input),
                        Err(mpsc::RecvError) => return,
                    },
                }
            }
            GhStep::Idle => {
                answer(&mut settles);
                match inputs.recv() {
                    Ok(input) => Some(input),
                    Err(mpsc::RecvError) => return,
                }
            }
        };
        if let Some(input) = received
            && apply(&mut schedule, input, &mut settles) == Flow::Exit
        {
            answer(&mut settles);
            return;
        }
    }
}

/// Whether the driver goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Keep driving.
    Continue,
    /// `Shutdown` arrived: no further step.
    Exit,
}

/// Applies one message: an ask to the schedule, a settle request kept for the lane's next quiet
/// moment, a `Shutdown` as the end.
fn apply(schedule: &mut GhSchedule, input: GhInput, settles: &mut Vec<Sender<()>>) -> Flow {
    settles.extend(input.settle);
    match input.command {
        Some(GhCommand::Ask(ask)) => {
            schedule.on_ask(ask);
            Flow::Continue
        }
        Some(GhCommand::Shutdown) => Flow::Exit,
        None => Flow::Continue,
    }
}

/// Answers every waiting settle request: the lane is about to wait.
fn answer(settles: &mut Vec<Sender<()>>) {
    for answer in settles.drain(..) {
        let _ = answer.send(());
    }
}
