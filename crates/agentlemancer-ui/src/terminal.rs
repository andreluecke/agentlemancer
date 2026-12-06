//! The terminal itself: raw mode, the alternate screen, drawing, and reading keys.
//!
//! This module exists so the "nothing outside `agentlemancer-ui` imports ratatui or crossterm" rule
//! can actually hold. Without it the binary would have to open the terminal, and the seam would
//! be a comment rather than a compiler-checked boundary. The shell's whole vocabulary is
//! [`TerminalSession::init`], [`TerminalSession::draw`], [`read_event`],
//! [`TerminalSession::restore`], and [`TerminalEvent`] — no ratatui type crosses the crate line.
//!
//! Thin on purpose: every function here is a couple of crossterm calls with an error type. There
//! is no state machine and no retry policy; a terminal that will not answer is an error the
//! shell reports, not something to paper over.
//!
//! # Restoring, honestly
//!
//! Entering raw mode + the alternate screen changes the user's terminal. Leaving it as we found
//! it is not optional (Do No Harm — the observed here is the user's shell). Three layers, and
//! their limits stated rather than implied:
//!
//! 1. **[`TerminalSession::restore`] — the real one.** Takes `self`, undoes both changes in
//!    reverse order, and *returns a `Result`*. This is the path the shell must take on a normal
//!    exit, because it is the only one that can report a failure.
//! 2. **`Drop` — the backstop.** A dropped session restores best-effort and **cannot report**:
//!    `Drop` returns nothing, and panicking there during unwinding would abort the process. So a
//!    failure in `Drop` is silent — the one silence in this crate, named here instead of hidden,
//!    and the reason `restore` exists at all. Relying on `Drop` is a bug, not a shortcut.
//! 3. **A panic hook — the shell's job.** Rust runs `Drop` while unwinding, but a panic message
//!    printed onto the alternate screen vanishes with it. The shell should install a hook that
//!    calls [`restore_terminal`] *before* the default hook prints, so a crash leaves a usable
//!    terminal and a readable backtrace. That is why `restore_terminal` is a free function:
//!    a panic hook cannot hold the session.
//!
//! `agentlemancer` dying must affect nothing it observed (prime directive). None of this touches an
//! observed agent — only our own pane.

use std::io::{self, Stdout};
use std::time::Duration;

use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;

use crate::state::{PaneFocus, UiState};
use crate::view::UiView;

/// Boundary error for everything this module does.
///
/// Retriable-vs-terminal is structural, matched on the variant and never on a message
/// (PRINCIPLES.md "Errors"): a failed key poll is worth another tick, a terminal we could not
/// enter is not.
#[derive(Debug, thiserror::Error)]
pub enum TerminalError {
    /// Raw mode or the alternate screen could not be entered — agentlemancer cannot draw at all.
    /// Terminal: the shell reports it and exits. `step` says whether anything may have changed:
    /// see [`SetupStep`].
    #[error("could not take over the terminal: {source}; expected a tty agentlemancer can draw on")]
    Setup {
        /// Which of [`TerminalSession::init`]'s steps refused.
        step: SetupStep,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The terminal could not be handed back as we found it. Terminal, and the loudest thing
    /// this crate can say: the user's shell may be left in raw mode.
    #[error("could not restore the terminal: {source}; run `reset` if the shell misbehaves")]
    Restore {
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// A frame could not be written. Retriable — the next tick draws again.
    #[error("could not draw a frame: {source}")]
    Draw {
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// Input could not be read. Retriable: one failed poll is not a closed terminal, and the
    /// input thread must not wedge on it.
    #[error("could not read input: {source}")]
    Input {
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
}

impl TerminalError {
    /// Whether trying again next tick could plausibly work.
    ///
    /// Exhaustive match, no `_` arm: a new variant must be classified deliberately.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Draw { .. } | Self::Input { .. } => true,
            Self::Setup { .. } | Self::Restore { .. } => false,
        }
    }
}

/// Which of [`TerminalSession::init`]'s steps a [`TerminalError::Setup`] came from — the one fact
/// the shell needs to say whether a refused start left the terminal in the user's hands (bugfix-1:
/// an error exit of the cockpit stays readable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupStep {
    /// Raw mode itself was refused, so nothing was changed.
    RawMode,
    /// Raw mode was entered and a later step (the alternate screen, mouse capture, focus
    /// reports, the hidden cursor, or the ratatui terminal) refused. `init` rolled back what it
    /// knew it had done, but the failed step may still have written some of its bytes, so only
    /// the full [`restore_terminal`] counts as handing the terminal back.
    AfterRawMode,
}

/// A terminal agentlemancer has taken over, and the only thing that can draw a frame.
///
/// Owns the ratatui `Terminal` privately, so the type never escapes this crate. Not `Clone`:
/// there is exactly one terminal, and two handles to it would interleave frames.
#[derive(Debug)]
pub struct TerminalSession {
    /// The ratatui terminal over stdout. Private — the shell draws through [`Self::draw`].
    terminal: Terminal<CrosstermBackend<Stdout>>,
    /// Whether [`Self::restore`] already handed the terminal back, so `Drop` does not undo
    /// settings a second time (and cannot turn a reported success into a silent failure).
    restored: bool,
}

impl TerminalSession {
    /// Takes over the terminal: raw mode on, alternate screen entered, mouse capture on, cursor
    /// hidden.
    ///
    /// Leaves nothing half-done: raw mode, the alternate screen, mouse capture, and the hidden
    /// cursor are taken in that order and unwound in reverse from whichever step failed, so a
    /// failed `init` has changed nothing the user can notice (the same abort-untouched discipline
    /// as an Integration install).
    ///
    /// **Verification status, honestly:** the rollback paths are not covered by an automated test.
    /// They need a real tty *and* a way to make one of the five calls fail, and the substitute
    /// that would make it testable — a trait over crossterm's free functions — is a one-adapter
    /// hypothetical seam this crate refuses on principle (ARCHITECTURE.md "Dependency strategy":
    /// the terminal is concrete over ratatui's own backend seam). Manual verification, to redo if
    /// this function changes: run under a non-tty stdin/stdout and confirm the shell is left
    /// unchanged. Recorded rather than quietly untested.
    ///
    /// Raw mode is what makes single-key navigation possible; the alternate screen is what makes
    /// quitting leave the user's scrollback exactly as it was; mouse capture is what turns clicks
    /// and wheel ticks into events this process reads instead of the terminal's own selection and
    /// scrollback handling.
    ///
    /// That last trade-off also takes over the terminal's own drag-to-select: with mouse capture
    /// on, an ordinary click-drag reports a stream of mouse events to this process rather than
    /// highlighting text for the terminal to copy. `WezTerm`'s own Shift-drag bypasses capture for
    /// exactly this reason, and is the way to select and copy text out of the sidebar pane.
    ///
    /// # Errors
    ///
    /// [`TerminalError::Setup`] when raw mode or the alternate screen is refused — stdout is not
    /// a tty, or the terminal will not answer — with [`SetupStep::RawMode`] when raw mode itself
    /// was refused and [`SetupStep::AfterRawMode`] when a later step was.
    pub fn init() -> Result<Self, TerminalError> {
        // One step per statement, so the rollback below can undo exactly what succeeded. A single
        // `execute!(EnterAlternateScreen, Hide)` cannot say which half failed, and unwinding it as
        // if nothing had happened would strand the user on the alternate screen.
        enable_raw_mode().map_err(|source| TerminalError::Setup {
            step: SetupStep::RawMode,
            source,
        })?;
        let later = |source| TerminalError::Setup {
            step: SetupStep::AfterRawMode,
            source,
        };

        if let Err(source) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = disable_raw_mode();
            return Err(later(source));
        }

        if let Err(source) = execute!(io::stdout(), EnableMouseCapture) {
            let _ = execute!(io::stdout(), LeaveAlternateScreen);
            let _ = disable_raw_mode();
            return Err(later(source));
        }

        if let Err(source) = execute!(io::stdout(), EnableFocusChange) {
            let _ = execute!(io::stdout(), DisableMouseCapture, LeaveAlternateScreen);
            let _ = disable_raw_mode();
            return Err(later(source));
        }

        if let Err(source) = execute!(io::stdout(), Hide) {
            let _ = execute!(
                io::stdout(),
                DisableFocusChange,
                DisableMouseCapture,
                LeaveAlternateScreen
            );
            let _ = disable_raw_mode();
            return Err(later(source));
        }

        match Terminal::new(CrosstermBackend::new(io::stdout())) {
            Ok(terminal) => Ok(Self {
                terminal,
                restored: false,
            }),
            Err(source) => {
                let _ = execute!(
                    io::stdout(),
                    Show,
                    DisableFocusChange,
                    DisableMouseCapture,
                    LeaveAlternateScreen
                );
                let _ = disable_raw_mode();
                Err(later(source))
            }
        }
    }

    /// Draws one frame from this tick's view and the ephemeral UI state.
    ///
    /// The whole reason `draw` is not `pub` to the shell as a ratatui closure: the shell hands
    /// over data and gets a `Result`, and never names a `Frame`.
    ///
    /// # Errors
    ///
    /// [`TerminalError::Draw`] when the frame could not be written. Retriable: the next tick
    /// draws the world again from scratch, so a dropped frame costs nothing but a redraw.
    pub fn draw(&mut self, view: &UiView<'_>, ui: &UiState) -> Result<(), TerminalError> {
        self.draw_within(None, view, ui).map(|_layout| ())
    }

    /// [`Self::draw`], at most `columns` wide when a limit is given: the frame's area is clamped
    /// to `columns` before anything is laid out, so a pane the mux reports wider than its room
    /// draws only its room (`crate::render::draw_in`). `None` draws the whole frame.
    ///
    /// The frame is laid out **inside** the draw, from the area ratatui actually hands it — never
    /// from a size measured earlier, which a resize can have made stale. Returns that layout, the
    /// frame's one geometry as drawn (R22), so the shell plans the lanes from exactly what
    /// was drawn.
    ///
    /// # Errors
    ///
    /// [`Self::draw`]'s.
    pub fn draw_within(
        &mut self,
        columns: Option<u16>,
        view: &UiView<'_>,
        ui: &UiState,
    ) -> Result<crate::render::FrameLayout, TerminalError> {
        let mut drawn = None;
        self.terminal
            .draw(|frame| {
                let mut area = frame.area();
                if let Some(columns) = columns {
                    area.width = area.width.min(columns);
                }
                drawn = Some(crate::render::draw_in(frame, area, view, ui));
            })
            .map_err(|source| TerminalError::Draw { source })?;
        // `Terminal::draw` runs its closure exactly once before it returns `Ok`.
        Ok(drawn.unwrap_or_else(|| crate::render::frame_at(view, ui, 0, 0)))
    }

    /// The current terminal size in cells, for deciding nothing and reporting honestly.
    ///
    /// Exposed because a sidebar narrower than
    /// [`MIN_WIDTH`](crate::render::MIN_WIDTH) is worth telling the user about once, and the
    /// shell cannot ask crossterm itself.
    ///
    /// # Errors
    ///
    /// [`TerminalError::Draw`] when the terminal will not report its size. The honest answer is
    /// the error — a guessed 80x24 would silently mis-lay-out the whole sidebar.
    pub fn size(&self) -> Result<(u16, u16), TerminalError> {
        self.terminal
            .size()
            .map(|size| (size.width, size.height))
            .map_err(|source| TerminalError::Draw { source })
    }

    /// Hands the terminal back exactly as it was found, and says whether that worked.
    ///
    /// Consumes the session so it cannot be drawn on afterwards, and is idempotent against
    /// `Drop`: a restored session's `Drop` does nothing. **The path the shell must take** — see
    /// the module documentation for why `Drop` alone is not enough.
    ///
    /// # Errors
    ///
    /// [`TerminalError::Restore`] when the terminal could not be handed back — the user's shell
    /// may be left in raw mode, so this is the one error the shell must print loudly and never
    /// swallow.
    pub fn restore(mut self) -> Result<(), TerminalError> {
        let result = restore_screen_and_raw_mode();
        self.restored = result.is_ok();
        result
    }
}

impl Drop for TerminalSession {
    /// Best-effort restore, silently. See the module documentation: `Drop` cannot report, which
    /// is exactly why [`TerminalSession::restore`] exists and why this is a backstop only.
    fn drop(&mut self) {
        if !self.restored {
            let _ = restore_screen_and_raw_mode();
        }
    }
}

/// Restores the terminal without holding a session — for a panic hook, and for the shell after a
/// [`TerminalSession::init`] refused past raw mode ([`SetupStep::AfterRawMode`]), where no session
/// exists to restore.
///
/// Idempotent and safe to call when the terminal was never taken over: leaving raw mode we never
/// entered is a no-op, not an error. Written to be callable from a hook that cannot own anything.
///
/// # Errors
///
/// [`TerminalError::Restore`], as [`TerminalSession::restore`]. A panic hook can do little with
/// it beyond printing it, which is still better than a terminal that is silently unusable.
pub fn restore_terminal() -> Result<(), TerminalError> {
    restore_screen_and_raw_mode()
}

/// Leaves the alternate screen, shows the cursor, turns mouse capture off, and turns raw mode
/// off — the one place this module performs the restore, shared by [`TerminalSession::restore`],
/// its `Drop` backstop, and [`restore_terminal`] so the three paths cannot drift into different
/// sequences.
fn restore_screen_and_raw_mode() -> Result<(), TerminalError> {
    execute!(
        io::stdout(),
        DisableFocusChange,
        DisableMouseCapture,
        LeaveAlternateScreen,
        Show
    )
    .map_err(|source| TerminalError::Restore { source })?;
    disable_raw_mode().map_err(|source| TerminalError::Restore { source })
}

/// One input event agentlemancer reads from the terminal: a key press, a mouse action, or the pane
/// gaining or losing focus.
///
/// The only three kinds [`read_event`] ever produces — see its own docs for exactly what is
/// filtered out before any variant is built, and why. Matched exhaustively by the shell, so a
/// fourth kind cannot be quietly folded into an existing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalEvent {
    /// A key press. Repeats and releases never reach here (see [`read_event`]).
    Key(KeyEvent),
    /// A mouse action: a click, a released button, a drag, or a wheel tick. Bare cursor movement
    /// (no button held) never reaches here (see [`read_event`]).
    Mouse(MouseEvent),
    /// agentlemancer's own pane gained or lost the terminal's focus (`ADR-0014`).
    ///
    /// Reported only because [`TerminalSession::init`] asked for it with `EnableFocusChange`. A
    /// terminal that does not implement the protocol simply never sends one, which is why
    /// [`PaneFocus::Focused`] is the default: unfocused is claimed **only** on an explicit
    /// report, never inferred from silence.
    ///
    /// **This arrives early and often — measured live, not assumed (QA round 2, "make focus
    /// falsifiable").** A `WezTerm` mux genuinely sends `FocusLost` the moment another pane
    /// becomes the active one in the window, which is exactly what happens the instant a Summon,
    /// Resurrect, or Call moves the user's attention off agentlemancer's own pane — so a Card's
    /// selected row reading `surface.selection_idle` on the very first frame a user actually
    /// *looks* at is expected behaviour, not a bug that raced the render loop. `gentle doctor`'s
    /// `focus:` row and [`UiState::focus_reported`](crate::state::UiState::focus_reported) exist
    /// so that claim can be checked rather than merely believed.
    Focus(PaneFocus),
}

/// Waits up to `timeout` for one key press or mouse action.
///
/// `Ok(None)` is the honest "nothing worth reporting happened in that window" — the input
/// thread's normal case, and what lets it wake for shutdown instead of blocking forever. A
/// bounded wait rather than a blocking read for exactly that reason (the poll loop must never
/// wedge).
///
/// Filters to **key presses**: repeats and releases are dropped, because terminals disagree
/// about whether they send them and one keystroke must never be one Bury and one confirm.
/// Filters mouse events to everything **except plain movement** (`MouseEventKind::Moved`, no
/// button held): agentlemancer has no use for cursor position and mouse capture reports it on every
/// cell the cursor crosses, which would otherwise wake the loop many times a second for nothing.
/// Clicks, releases, drags, and wheel ticks all pass through — [`crate::input::handle_mouse`]
/// is where the rest of the filtering (which of those agentlemancer actually binds) belongs, not
/// here.
///
/// **Focus changes pass through** since `ADR-0014`: the selected Card's tint steps down to
/// `surface.selection_idle` while agentlemancer's own pane is unfocused, so the sidebar shows where
/// the user was without pretending they are still there. The remaining event kinds (resize,
/// paste) are dropped — a resize redraws on the next tick anyway.
///
/// Every key press leaves through [`key_as_typed`], so a letter reaches the key map in the case
/// the user typed it whatever spelling the terminal chose.
///
/// # Errors
///
/// [`TerminalError::Input`] when the poll or the read fails. Retriable by construction: the
/// input thread logs it and waits again rather than treating one failure as end-of-input.
pub fn read_event(timeout: Duration) -> Result<Option<TerminalEvent>, TerminalError> {
    if !event::poll(timeout).map_err(|source| TerminalError::Input { source })? {
        return Ok(None);
    }
    match event::read().map_err(|source| TerminalError::Input { source })? {
        Event::Key(key) if key.kind == KeyEventKind::Press => {
            Ok(Some(TerminalEvent::Key(key_as_typed(key))))
        }
        Event::Mouse(mouse) if mouse.kind != MouseEventKind::Moved => {
            Ok(Some(TerminalEvent::Mouse(mouse)))
        }
        Event::FocusGained => Ok(Some(TerminalEvent::Focus(PaneFocus::Focused))),
        Event::FocusLost => Ok(Some(TerminalEvent::Focus(PaneFocus::Unfocused))),
        _ => Ok(None),
    }
}

/// The key press with a letter in the case the user typed: a lowercase letter reported with
/// Shift, or with the Caps Lock state, becomes its uppercase letter (both together cancel, as
/// they do when typing).
///
/// A terminal speaking the CSI-u keyboard protocol may report Shift+d as the base key `d` plus
/// the Shift modifier, or Caps Lock + d as `d` plus the Caps Lock state (issue #11), while a
/// legacy terminal sends `D`. Every `Char` binding and text field reads the character itself, so
/// without this `S`, `R`, `P`, `I` and `F` would answer as `s`, `r`, `p`, `i` and `f`, and a
/// name field would receive lowercase letters. A letter the terminal already reported in
/// uppercase, every non-letter and every letter whose uppercase is not one character are
/// returned unchanged; the modifiers and state are never altered.
#[must_use]
pub fn key_as_typed(key: KeyEvent) -> KeyEvent {
    let KeyCode::Char(letter) = key.code else {
        return key;
    };
    if !letter.is_lowercase() {
        return key;
    }
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let caps = key.state.contains(KeyEventState::CAPS_LOCK);
    if shift == caps {
        return key;
    }
    let mut upper = letter.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) => KeyEvent {
            code: KeyCode::Char(single),
            ..key
        },
        _ => key,
    }
}

#[cfg(test)]
mod key_as_typed_tests {
    use super::*;

    fn key(letter: char, modifiers: KeyModifiers, state: KeyEventState) -> KeyEvent {
        KeyEvent::new_with_kind_and_state(
            KeyCode::Char(letter),
            modifiers,
            KeyEventKind::Press,
            state,
        )
    }

    #[test]
    fn a_lowercase_letter_with_shift_is_its_uppercase_letter() {
        let typed = key_as_typed(key('d', KeyModifiers::SHIFT, KeyEventState::NONE));
        assert_eq!(typed.code, KeyCode::Char('D'));
        assert_eq!(typed.modifiers, KeyModifiers::SHIFT);
    }

    #[test]
    fn a_lowercase_letter_with_caps_lock_is_its_uppercase_letter() {
        let typed = key_as_typed(key('s', KeyModifiers::NONE, KeyEventState::CAPS_LOCK));
        assert_eq!(typed.code, KeyCode::Char('S'));
    }

    #[test]
    fn shift_and_caps_lock_together_type_the_lowercase_letter() {
        let typed = key_as_typed(key('r', KeyModifiers::SHIFT, KeyEventState::CAPS_LOCK));
        assert_eq!(typed.code, KeyCode::Char('r'));
    }

    #[test]
    fn an_unshifted_letter_stays_lowercase() {
        let typed = key_as_typed(key('d', KeyModifiers::NONE, KeyEventState::NONE));
        assert_eq!(typed.code, KeyCode::Char('d'));
    }

    #[test]
    fn a_letter_the_terminal_already_uppercased_is_unchanged() {
        for (modifiers, state) in [
            (KeyModifiers::NONE, KeyEventState::NONE),
            (KeyModifiers::SHIFT, KeyEventState::NONE),
            (KeyModifiers::NONE, KeyEventState::CAPS_LOCK),
        ] {
            assert_eq!(
                key_as_typed(key('P', modifiers, state)).code,
                KeyCode::Char('P')
            );
        }
    }

    #[test]
    fn a_control_chord_keeps_its_modifiers_and_is_uppercased_only_with_shift() {
        let chord = KeyModifiers::CONTROL | KeyModifiers::SHIFT;
        let typed = key_as_typed(key('t', chord, KeyEventState::NONE));
        assert_eq!(typed.code, KeyCode::Char('T'));
        assert_eq!(typed.modifiers, chord);
        let plain_ctrl = key_as_typed(key('t', KeyModifiers::CONTROL, KeyEventState::NONE));
        assert_eq!(plain_ctrl.code, KeyCode::Char('t'));
    }

    #[test]
    fn non_letters_and_multi_character_uppercases_are_unchanged() {
        for letter in ['.', '1', '?', ' ', 'ß'] {
            let typed = key_as_typed(key(letter, KeyModifiers::SHIFT, KeyEventState::NONE));
            assert_eq!(typed.code, KeyCode::Char(letter));
        }
        let typed = key_as_typed(key('ä', KeyModifiers::SHIFT, KeyEventState::NONE));
        assert_eq!(typed.code, KeyCode::Char('Ä'));
    }
}
