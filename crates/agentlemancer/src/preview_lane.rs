//! The preview lane (`ADR-0034`, R9): one thread beside the gather worker that reads
//! the selected agent's pane for the cockpit's preview, about twice a second, and only while the
//! shell says the preview is drawn.
//!
//! A thin driver of the pure [`PreviewSchedule`] (R24): **before every decision it drains its
//! channel** into [`PreviewSchedule::on_command`], then asks [`PreviewSchedule::next`] — `Read` →
//! one [`Mux::read_preview`], then `finished`; `WaitUntil` → a bounded receive; `Idle` → a blocking
//! one; `Exit` → return. A queued `Stop` or a newer `Watch` is therefore applied before the next
//! read starts, however slow the previous read was, and at most the one read whose start was
//! already decided can run for a target the shell has left (R40).
//!
//! Every reading reaches the shell as [`Wake::Previewed`]: rows minted one by one
//! ([`rows_of`]), or a fixed [`PreviewFailure`] — the mux's own text never leaves this module.
//! Nothing here touches a Card, a reason, a log line, the tick trace or `state.json`.
//!
//! A lane that has ended — however — is a fact the shell observes on its next wake
//! ([`PreviewLane::is_finished`], R34); nothing restarts it.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::Duration;

use agentlemancer_core::ports::Mux;
use agentlemancer_core::preview::{
    PanePreview, PreviewCommand, PreviewFailure, PreviewReading, PreviewSchedule, PreviewStep,
    rows_of,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;

use crate::poll::Wake;

/// The lane's monotonic clock: the shell's own (`ADR-0024`), so a reading's `read_at` and a
/// target's `verified_at` are on one time line.
pub(crate) trait LaneClock: Send {
    /// This instant.
    fn now(&self) -> ElapsedMillis;

    /// How long to wait for a message before `deadline` is due, or `None` to wait for a message
    /// only — a clock whose time moves only when a message says so (a test's).
    fn wait_for(&self, deadline: ElapsedMillis) -> Option<Duration>;
}

/// One message to the lane: a [`PreviewCommand`], and/or a request to be answered once the lane
/// has applied everything before it and has nothing left to do at this instant. Only tests ask
/// for the answer — the shell never does — which is how they synchronise without sleeping.
#[derive(Debug)]
pub(crate) struct LaneInput {
    /// What the shell decided, if anything.
    pub(crate) command: Option<PreviewCommand>,
    /// Answered when the lane is about to wait: every message before it applied, and every read
    /// due at this instant done and delivered.
    pub(crate) settle: Option<Sender<()>>,
}

impl LaneInput {
    /// One command, nothing to answer.
    pub(crate) const fn command(command: PreviewCommand) -> Self {
        Self {
            command: Some(command),
            settle: None,
        }
    }
}

/// The shell's handle on the running lane: its command sender and its thread.
#[derive(Debug)]
pub(crate) struct PreviewLane {
    commands: Sender<LaneInput>,
    thread: JoinHandle<()>,
}

impl PreviewLane {
    /// Starts the production driver over `mux`, delivering readings on `wake`.
    pub(crate) fn spawn(mux: Box<dyn Mux>, clock: Box<dyn LaneClock>, wake: Sender<Wake>) -> Self {
        Self::spawn_with(move |inputs| drive(mux.as_ref(), clock.as_ref(), &inputs, &wake))
    }

    /// Starts `driver` on the lane's thread with the receiving end of its channel — the
    /// production [`drive`], or a test's own body for a lane that ends by a panic (R34).
    pub(crate) fn spawn_with(driver: impl FnOnce(Receiver<LaneInput>) + Send + 'static) -> Self {
        let (commands, inputs) = mpsc::channel();
        let thread = std::thread::spawn(move || driver(inputs));
        Self { commands, thread }
    }

    /// Hands the lane one command. `false` when the lane can no longer receive it — it has
    /// ended, or dropped its receiver — which the shell treats as the lane being gone (R34).
    pub(crate) fn send(&self, command: PreviewCommand) -> bool {
        self.commands.send(LaneInput::command(command)).is_ok()
    }

    /// Whether the lane's thread has ended, by any exit: a return, a `Shutdown` the shell did not
    /// send, or a panic (R34).
    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// A clone of the command sender, so a test can reach the lane as the shell does — or end it
    /// behind the shell's back.
    #[cfg(test)]
    pub(crate) fn sender(&self) -> Sender<LaneInput> {
        self.commands.clone()
    }
}

impl Drop for PreviewLane {
    /// Ends the lane with the shell: it reads nothing for a shell that is gone.
    fn drop(&mut self) {
        let _ = self
            .commands
            .send(LaneInput::command(PreviewCommand::Shutdown));
    }
}

/// The production driver: drains, decides, reads or waits, until `Exit` or until nobody is left
/// to tell.
fn drive(mux: &dyn Mux, clock: &dyn LaneClock, inputs: &Receiver<LaneInput>, wake: &Sender<Wake>) {
    let mut schedule = PreviewSchedule::new();
    // Settle requests waiting for the lane's next quiet moment; only tests send one.
    let mut settles: Vec<Sender<()>> = Vec::new();
    loop {
        loop {
            match inputs.try_recv() {
                Ok(input) => settles.extend(apply(&mut schedule, input)),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    schedule.on_command(PreviewCommand::Shutdown);
                    break;
                }
            }
        }
        let now = clock.now();
        match schedule.next(now) {
            PreviewStep::Read(target) => {
                let pane = target.pane.pane();
                let reading = match mux.read_preview(&target.pane) {
                    Ok(text) => PreviewReading::Read(PanePreview {
                        card: target.card,
                        pane,
                        read_at: now,
                        rows: rows_of(&text),
                    }),
                    Err(error) => PreviewReading::Failed {
                        card: target.card,
                        pane,
                        at: now,
                        why: PreviewFailure::of(&error),
                    },
                };
                schedule.finished();
                if wake.send(Wake::Previewed(reading)).is_err() {
                    return;
                }
            }
            PreviewStep::WaitUntil(deadline) => {
                answer(&mut settles);
                let received = match clock.wait_for(deadline) {
                    Some(timeout) => match inputs.recv_timeout(timeout) {
                        Ok(input) => Some(input),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    },
                    None => match inputs.recv() {
                        Ok(input) => Some(input),
                        Err(mpsc::RecvError) => return,
                    },
                };
                if let Some(input) = received {
                    settles.extend(apply(&mut schedule, input));
                }
            }
            PreviewStep::Idle => {
                answer(&mut settles);
                match inputs.recv() {
                    Ok(input) => settles.extend(apply(&mut schedule, input)),
                    Err(mpsc::RecvError) => return,
                }
            }
            PreviewStep::Exit => {
                answer(&mut settles);
                return;
            }
        }
    }
}

/// Applies one message: a command to the schedule; a settle request is handed back to wait for
/// the lane's next quiet moment.
fn apply(schedule: &mut PreviewSchedule, input: LaneInput) -> Option<Sender<()>> {
    if let Some(command) = input.command {
        schedule.on_command(command);
    }
    input.settle
}

/// Answers every waiting settle request: the lane is about to wait.
fn answer(settles: &mut Vec<Sender<()>>) {
    for answer in settles.drain(..) {
        let _ = answer.send(());
    }
}
