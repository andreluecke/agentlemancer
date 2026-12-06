//! The `Wake` channel and the two threads that feed it: the ticker and the input reader.
//!
//! No async runtime (Boring Tech First): threads and an `mpsc` channel. The run loop blocks on
//! one receiver and never polls anything in a spin — every wait in this module is either a
//! blocking receive or a *bounded* one, so a thread costs nothing while it waits and still
//! notices a shutdown promptly.
//!
//! # Shutdown without a flag
//!
//! Each thread holds the receiving end of a private channel and the loop holds the sender,
//! wrapped in a [`Stopper`]. Dropping the `Stopper` disconnects the channel, which a bounded
//! `recv_timeout` reports immediately — so a thread stops within one wait, with no shared
//! atomic to reason about and no chance of a missed flag. A thread also stops when the *wake*
//! channel disconnects, i.e. when the loop is gone: it has nobody left to tell.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use agentlemancer_core::tick_schedule::GatherEnvelope;
use agentlemancer_ui::{KeyEvent, MouseEvent, PaneFocus, TerminalEvent, terminal};

/// How often the sidebar re-derives the world.
///
/// ~1s, the whole basis of the polling design (ADR-0001): fast enough that a state change is
/// noticed while the user still cares, slow enough to stay unnoticeable on a machine doing real
/// work (prime directive: raw performance is a non-goal, but the cost must not be felt).
pub const TICK_INTERVAL: Duration = Duration::from_secs(1);

/// How long the input reader waits for a key press or mouse action before checking whether it
/// should stop.
///
/// Short enough that quitting feels immediate, long enough that the thread is asleep
/// essentially all the time.
pub const KEY_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// How many consecutive input failures end the input reader.
///
/// A retriable failure is retried — one failed poll is not a closed terminal — but a terminal
/// whose input is *permanently* broken would otherwise have this thread reporting the same
/// error thousands of times a second. After this many in a row the thread sends
/// [`Wake::InputEnded`] and stops.
///
/// The consequence is severe and therefore has its own wake variant rather than a distinguishing
/// string: **once input ends, no key or mouse event reaches agentlemancer again** — not `q`, not
/// `ctrl+c`, not a click — and the only way out is to kill the process from elsewhere. The shell
/// must say so (`crate::run` composes this into a notice); a loop that quietly stopped listening
/// would be the worst kind of silent failure, because the user would keep pressing keys.
pub const MAX_CONSECUTIVE_INPUT_FAILURES: u8 = 3;

/// Why the run loop woke up.
///
/// Closed and matched exhaustively: a new source of work must be given a place in the loop
/// rather than folded into an existing one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wake {
    /// The worker delivered every fact of one gather as one indivisible value.
    Gathered(Box<GatherEnvelope<crate::gather::Gathered>>),
    /// The ticker fired: re-derive the world.
    Tick,
    /// Something changed under the event-log root: read the new lines and re-derive.
    Events,
    /// `state.json` changed on disk — another agentlemancer instance wrote it. Reload it, then
    /// re-derive (last-write-wins, `agentlemancer_store`).
    State,
    /// The user pressed a key.
    Key(KeyEvent),
    /// The user clicked or scrolled the wheel.
    Mouse(MouseEvent),
    /// agentlemancer's own pane gained or lost the terminal's focus (`ADR-0014`).
    ///
    /// Its own variant rather than an input event: it drives no `Intent`, changes nothing the
    /// user can act on, and only decides which of two tints the selected Card is drawn with. A
    /// burst of them coalesces to the last one, because focus is a level and not an edge.
    Focus(PaneFocus),
    /// Input could not be read *this time*. Retriable — one failed poll is not a closed
    /// terminal — and the input reader keeps trying. Carries the terminal's own message.
    InputFailed(String),
    /// Input has ended: [`MAX_CONSECUTIVE_INPUT_FAILURES`] failures in a row, and the input
    /// reader has stopped. **Terminal.** No further key or mouse event will ever arrive, so the
    /// sidebar can still draw but can no longer be driven at all. The last message the input
    /// reader ever sends.
    InputEnded(String),
    /// A file watcher failed or stopped. Carries the watcher's own message. Not fatal — the
    /// ticker still re-derives everything every [`TICK_INTERVAL`], so the sidebar degrades from
    /// "instant" to "within a second", which is worth saying out loud but not worth stopping
    /// for.
    WatchFailed(String),
    /// Advance the refusal shake by one frame ([`spawn_shake`]).
    ///
    /// Carries nothing: *which* Card is shaking and how far along it is live in
    /// [`UiState`](agentlemancer_ui::UiState), and this is only the beat. A `Shake` that arrives after
    /// the animation has already ended is ignored, which is what makes the whole mechanism
    /// safe to fire and forget.
    Shake,
    /// Draw the next animation frame (`ADR-0041`, [`spawn_frames`]): the `NEEDS YOU` shimmer and a
    /// row's entry sweep are functions of the clock, so the frame only needs drawing — nothing is
    /// re-derived and nothing is gathered.
    Frame,
    /// The preview lane finished one read (`ADR-0034`): the rows, or a fixed failure.
    /// The shell keeps it only when it names the target it last asked for.
    Previewed(agentlemancer_core::preview::PreviewReading),
    /// The `gh` lane finished one step (`ADR-0034`): a failed push resolution's
    /// answer, or one call's answers and rate reading, each under the key and epoch it was asked
    /// under. The shell keeps an answer only for its worktree's current epoch and branch (R46).
    Github(agentlemancer_core::github::GhRound),
    /// A creation the `n` key started finished (`ADR-0044`).
    Created(Box<crate::creation::Finished>),
    /// A sweep job answered (`ADR-0045`): one surveyed row, one row's facts, removal or branch
    /// step, or a job that ended without an answer.
    Swept(Box<crate::sweep::SweepWake>),
    /// A prune thread answered (`ADR-0056`): the survey's git facts, the run's outcome, or a
    /// thread that ended without an answer.
    Pruned(Box<crate::prune::PruneWake>),
    /// A Spell file's cast has something to say: a worker answered (`ADR-0057`).
    Spell(Box<crate::spell_steps::SpellWake>),
    /// A catalog scan answered (`ADR-0058`): the visible Spell catalog's refresh or an initiation's.
    SpellCatalog(Box<crate::spell_catalog::CatalogAnswer>),
    /// The executable Spell's repository ask answered (`ADR-0058`).
    SpellRepo(Box<crate::spell_repo::RepoAnswer>),
    /// The ledger lane told the shell something (ADR-0050): a settled read, a source change it
    /// heard, a rebuild that began, or a watcher that cannot watch. Applied to the book exactly
    /// as the lane produced it; never a state, a Card or attendance.
    Ledger(Box<agentlemancer_core::ledger_driver::LedgerWake>),
}

/// A running helper thread. Dropping this stops it.
///
/// The whole shutdown protocol, in one value: the loop keeps a `Stopper` per thread and lets
/// them drop when it leaves. Deliberately holds no `JoinHandle` — the loop must not block on a
/// thread that is mid-wait, and neither thread owns anything whose cleanup matters (the
/// terminal is restored by the loop itself, on the path that can report a failure).
#[derive(Debug)]
pub struct Stopper {
    /// The connected end of the thread's private channel. Its *existence* is the signal —
    /// nothing is ever sent on it.
    connected: Sender<()>,
    /// The thread itself, so [`Self::stop`] can wait for it to actually be gone.
    thread: JoinHandle<()>,
}

impl Stopper {
    /// Stops the thread and **waits for it to finish**.
    ///
    /// Two steps, and the second one matters: disconnecting the channel only *asks*, and the
    /// thread may be up to one bounded wait away from noticing. The input reader is the reason
    /// this joins rather than merely dropping — a read still in flight while the shell hands
    /// the terminal back would either swallow a keystroke or click the user's own shell should
    /// get, or read from a half-restored terminal. The wait is bounded by that thread's own wait
    /// (`KEY_POLL_INTERVAL` for the reader, one tick for the ticker), so this can delay an exit
    /// but cannot hang it.
    ///
    /// A thread that panicked is joined all the same and its panic ignored: it is already gone,
    /// which is what the caller needs, and re-panicking here would take the terminal restore
    /// down with it.
    pub fn stop(self) {
        drop(self.connected);
        let _ = self.thread.join();
    }
}

/// Starts a **bounded** run of shake frames and returns the [`Stopper`] that ends it.
///
/// The refusal shake is cancellable motion (Rule C, `ADR-0054`): an overlay, a resize, a lost
/// focus or a hidden row clears the shake's *state*, and the shell stops this producer with it, so
/// no beat outlives what it moved. The thread ends on its own within `frames × interval`, and it
/// also ends the moment the run loop is gone (its send fails) or its [`Stopper`] is dropped. A
/// shake already in flight when another refusal starts a second one is stopped by the shell, which
/// holds one producer at a time; a coalesced over-long run ends *sooner*, never later
/// ([`UiState::advance_shake`](agentlemancer_ui::UiState::advance_shake)).
///
/// Its beats are the shake's **only** wakes: the frame clock is not held for a shake alone.
///
/// This is one of the two places in agentlemancer that waits on purpose (the other is the frame
/// clock): bounded, holding nothing, driving no decision — if every wake is dropped, the Card
/// simply stops moving (`ADR-0005`: terminal-honest).
#[must_use]
pub fn spawn_shake(wake: Sender<Wake>, frames: u8, interval: Duration) -> Stopper {
    let (stop, stopped) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || shake(&wake, &stopped, frames, interval));
    Stopper {
        connected: stop,
        thread,
    }
}

/// The body [`spawn_shake`] runs on its thread — pulled out so a test can call it directly,
/// synchronously, exactly as [`ticker`] is to [`spawn_ticker`].
///
/// Waits `interval` and sends [`Wake::Shake`], `frames` times, stopping the moment a send fails
/// (the run loop is gone) or the stopper is dropped, rather than sleeping through every remaining
/// frame with nowhere to put them.
fn shake(wake: &Sender<Wake>, stopped: &Receiver<()>, frames: u8, interval: Duration) {
    for _ in 0..frames {
        match stopped.recv_timeout(interval) {
            Err(RecvTimeoutError::Timeout) => {
                if wake.send(Wake::Shake).is_err() {
                    return;
                }
            }
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// How long one shake frame is drawn for.
///
/// Fast enough to read as a single motion rather than a sequence, slow enough that a ~1s poll
/// loop can actually draw each frame. With [`agentlemancer_ui::SHAKE_FRAMES`] frames the whole effect
/// is done in about a fifth of a second.
pub const SHAKE_FRAME_INTERVAL: Duration = Duration::from_millis(50);

/// Starts the ~1s ticker.
///
/// Sends [`Wake::Tick`] every `interval` until the returned [`Stopper`] is dropped, or until
/// the run loop is gone.
#[must_use]
pub fn spawn_ticker(wake: Sender<Wake>, interval: Duration) -> Stopper {
    let (stop, stopped) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || ticker(&wake, &stopped, interval));
    Stopper {
        connected: stop,
        thread,
    }
}

/// The ticker's whole body: wait, or stop.
fn ticker(wake: &Sender<Wake>, stopped: &Receiver<()>, interval: Duration) {
    loop {
        match stopped.recv_timeout(interval) {
            // The wait elapsed with no shutdown: that is a tick.
            Err(RecvTimeoutError::Timeout) => {
                if wake.send(Wake::Tick).is_err() {
                    return;
                }
            }
            // Either the loop dropped our `Stopper`, or it is gone entirely.
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Starts the **animation frame clock** (`ADR-0041`): [`Wake::Frame`] every `interval` until the
/// returned [`Stopper`] is dropped, or until the run loop is gone. The loop holds one only while
/// something on screen moves ([`agentlemancer_ui::UiState::animating`]), so a still list costs no
/// wake at all.
#[must_use]
pub fn spawn_frames(wake: Sender<Wake>, interval: Duration) -> Stopper {
    let (stop, stopped) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || frames(&wake, &stopped, interval));
    Stopper {
        connected: stop,
        thread,
    }
}

/// The frame clock's whole body — the ticker's, with [`Wake::Frame`]: wait, or stop.
fn frames(wake: &Sender<Wake>, stopped: &Receiver<()>, interval: Duration) {
    loop {
        match stopped.recv_timeout(interval) {
            Err(RecvTimeoutError::Timeout) => {
                if wake.send(Wake::Frame).is_err() {
                    return;
                }
            }
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Starts the input reader.
///
/// Reads keys and mouse events on its own thread so an input never waits for a tick and a tick
/// never waits for an input. Every read is bounded by `poll_for`, so the thread notices a
/// dropped [`Stopper`] within that window.
#[must_use]
pub fn spawn_input_reader(wake: Sender<Wake>, poll_for: Duration) -> Stopper {
    let (stop, stopped) = std::sync::mpsc::channel();
    let thread = thread::spawn(move || input_reader(&wake, &stopped, poll_for));
    Stopper {
        connected: stop,
        thread,
    }
}

/// The input reader's whole body: read, report, or stop.
fn input_reader(wake: &Sender<Wake>, stopped: &Receiver<()>, poll_for: Duration) {
    let mut failures: u8 = 0;
    loop {
        if matches!(stopped.try_recv(), Ok(()) | Err(TryRecvError::Disconnected)) {
            return;
        }
        let message = match terminal::read_event(poll_for) {
            Ok(Some(TerminalEvent::Key(key))) => {
                failures = 0;
                Wake::Key(key)
            }
            Ok(Some(TerminalEvent::Mouse(mouse))) => {
                failures = 0;
                Wake::Mouse(mouse)
            }
            Ok(Some(TerminalEvent::Focus(focus))) => {
                failures = 0;
                Wake::Focus(focus)
            }
            // Nothing worth reporting happened in that window — the normal case, and what makes
            // the bounded wait a shutdown check rather than a busy loop.
            Ok(None) => continue,
            Err(error) => {
                failures = failures.saturating_add(1);
                if failures >= MAX_CONSECUTIVE_INPUT_FAILURES {
                    let _ = wake.send(Wake::InputEnded(format!(
                        "{failures} consecutive failures, the last: {error}"
                    )));
                    return;
                }
                Wake::InputFailed(error.to_string())
            }
        };
        if wake.send(message).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{TICK_INTERVAL, Wake, shake, ticker};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn the_ticker_stops_when_its_stopper_is_dropped() {
        // Waits on state, never on time: the stopper is dropped *before* the ticker runs, so
        // its first bounded wait returns `Disconnected` and the call returns. A test that
        // failed this would hang rather than flake, which is the honest failure mode.
        let (wake, woken) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        drop(stop);

        ticker(&wake, &stopped, TICK_INTERVAL);

        assert!(
            woken.try_iter().next().is_none(),
            "a ticker told to stop before its first wait must not tick"
        );
    }

    #[test]
    fn the_ticker_stops_when_the_run_loop_is_gone() {
        // No receiver for the wake channel means nobody is listening; the thread has nothing
        // left to do and must not keep waking up forever.
        let (wake, woken) = mpsc::channel::<Wake>();
        let (_stop, stopped) = mpsc::channel();
        drop(woken);

        ticker(&wake, &stopped, Duration::from_millis(1));
    }

    #[test]
    fn spawn_shake_sends_exactly_frames_wakes_and_then_stops() {
        // NIT 22: `frames` wakes, `interval` apart, and then the run is done — no animation
        // loop, nothing left running. Calling `shake` directly (`spawn_shake`'s own thread body)
        // rather than through `spawn_shake` keeps this synchronous and provable, exactly as
        // `ticker`'s own tests call `ticker` rather than `spawn_ticker`.
        let (wake, woken) = mpsc::channel();
        let frames = 3;

        let (_stop, stopped) = mpsc::channel();
        shake(&wake, &stopped, frames, Duration::from_millis(1));

        let received: Vec<Wake> = woken.try_iter().collect();
        assert_eq!(
            received,
            vec![Wake::Shake; frames as usize],
            "exactly `frames` beats, never fewer and never more, and nothing queued behind them"
        );
    }

    #[test]
    fn shake_stops_early_when_the_run_loop_is_gone() {
        // No receiver means nobody is listening; the send fails and the call returns instead of
        // sleeping through every remaining frame with nowhere to put them. Bounded by `u8::MAX`
        // frames: a run that failed to stop early would take roughly `u8::MAX` times as long as
        // one that does, so this test finishing quickly at all is the proof, not just that it
        // finishes eventually.
        let (wake, woken) = mpsc::channel();
        drop(woken);
        let (_stop, stopped) = mpsc::channel();

        shake(&wake, &stopped, u8::MAX, Duration::from_millis(1));
    }

    #[test]
    fn a_stopped_shake_thread_ends_and_sends_nothing_more() {
        // Waits on state: the stopper is dropped before the body runs, so its first bounded wait
        // returns `Disconnected` and the call returns without a single beat.
        let (wake, woken) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        drop(stop);

        shake(&wake, &stopped, u8::MAX, Duration::from_secs(3600));

        assert!(woken.try_iter().next().is_none());
    }
}
