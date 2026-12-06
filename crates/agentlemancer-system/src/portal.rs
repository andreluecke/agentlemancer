//! The **portal**: a purple vertical ellipse drawn *into* the pane the user has just designated
//! as the Portal, as confirmation where their eyes already are.
//!
//! This module is the effectful half — it opens a tty device and writes to it. The bytes it
//! writes come from `frames`, which is pure and where the do-no-harm argument is made and
//! tested. Promoted here from the mechanics spike (`agentlemancer-e2e/tests/portal_animation_mechanics.rs`,
//! measured 2026-08-09 against `wezterm 20240203-110809-5046fc22`), whose `#[ignore]`d half still
//! drives *this* module against a real, private `WezTerm`: [`play_on_tty`] and [`pane_size`]
//! directly, and [`fire`] through the real `gentle portal` binary — that one has to go through the
//! binary, because `fire` lists `wezterm cli` itself and a test process calling it in-process
//! would list the developer's own mux. That file's module docs enumerate exactly which of these
//! functions each test executes.
//!
//! # The mechanism, and why it is safe
//!
//! `path` is a pane's terminal **device** (`/dev/ttys015`), the same string
//! `agentlemancer_core::ports::PaneObservation::tty` already carries out of `wezterm cli list`, opened
//! for **writing only**. Bytes written there reach the terminal's display exactly as if the
//! harness in the pane had printed them; they do **not** reach that harness's standard input,
//! which is the property the whole design rests on and which the spike pins live.
//!
//! # Opt-in, and one outcome either way
//!
//! Nothing here runs unless the user set `[portal] animation = true` in `config.toml` (default
//! **false**: the residue below is visible harm to somebody who did not ask for a flourish). And
//! whether the flag is on or off, the *designation* is bit-identical — [`fire`] is called only
//! after the designation has already succeeded and been reported, it runs on its own thread, and
//! every failure inside it is dropped. A portal is a flourish, not state: there is no `None` to
//! record honestly, because nothing about what agentlemancer knows or shows depends on whether the
//! animation drew. That is the prime directive's "agentlemancer dying must affect nothing" in
//! miniature, and it is the one place in this workspace where an error is deliberately not
//! surfaced — the alternative, a notice about a decoration, would be noise on the one surface
//! that must stay trustworthy for state.
//!
//! # Recorded hazards — not solved, recorded
//!
//! - **The cursor save slot is shared.** `DECSC`/`DECRC` is one slot per screen. A host harness
//!   that saved its cursor just before a portal and restored it just after would get the
//!   portal's idea of "just before" — a 1.5-second window. There is no query-free way to avoid
//!   it (reading the cursor position means `CSI 6 n`, which answers into the harness's input).
//! - **Double-width cells.** Blanking half of a double-width cell leaves the terminal to decide
//!   what the other half is. A pane showing CJK or emoji across the box's columns can therefore
//!   be left with a cell the host harness did not write and does not know about, until its next
//!   repaint.
//! - **The residue itself.** The animation ends with the bounding box blanked
//!   ([`Portal::blanked`]), not restored: over a full-screen TUI the harness's own next repaint
//!   erases it completely, but over a plain shell prompt the blank box stays until something
//!   repaints (`Ctrl-L`).
//! - **The sliver between checking and writing.** [`fire`] re-reads `wezterm cli list` on its own
//!   thread and refuses unless the designated pane still reports the tty it was designated with
//!   — but the device is opened *after* that answer comes back. A pane that closes inside that
//!   window (milliseconds) can, in principle, have had its device number recycled by the kernel
//!   onto another pane, which would then be drawn into. There is no atomic "open this pane's
//!   device" to be had from outside `WezTerm`; the window is made as small as the check can make
//!   it, and recorded here rather than argued away.
//! - **An interrupted animation restores what it can, not everything.** Every frame turns origin
//!   mode off and relies on its own trailing `DECRC` to put it back, so an exit between the two
//!   would leave a pane agentlemancer does not own with origin mode off. [`play_on_tty`] therefore
//!   carries a drop guard that writes `ESC [ 0 m ESC 8` on *any* early exit — a failed write, a
//!   panic on the portal's thread. It does **not** cover a signal that kills the process without
//!   unwinding (`Ctrl-C` during `gentle portal`'s wait), because nothing that runs no code can restore
//!   anything, and a signal handler that wrote to somebody's tty would be a worse idea than the
//!   residue it fixed. The guard's own `ESC 8` is itself a `DECRC` into the shared save slot
//!   above: if the portal died before its own `ESC 7` ever landed, that restores whatever the
//!   *host* saved. That is the same shared-slot hazard, deliberately preferred over leaving
//!   origin mode off — and it is why the real state of `DECOM` after an interrupted portal is
//!   not knowable, only best-effort restored: reading it back means `CSI ? 6 $ p`, a question
//!   the terminal answers into the host harness's input.
//!
//! Every hazard above is enumerated in the Blast Radius census, `docs/blast-radius.md`, in its
//! "Writes into a pane's display" row.

mod frames;

pub use frames::{FRAME_INTERVAL, MIN_COLS, MIN_ROWS, Palette, Portal};

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::PaneId;
use agentlemancer_core::ports::{Mux as _, PaneObservation, TtyName};

use crate::run_with_timeout;

/// The binary asked how big a pane is.
///
/// `stty -f <device> size` is an `ioctl` on the device — it never writes a byte to the pane and
/// never asks the terminal a question the host harness could see answered in its input, which
/// rules out the two ways this could have been done from inside the pane instead.
const STTY_BIN: &str = "stty";

/// How long [`pane_size`] waits for `stty` before giving up on the whole portal.
///
/// Short: a portal that has not started drawing within this is already late as confirmation, and
/// there is nothing to report if it never draws at all.
const SIZE_TIMEOUT_MILLIS: u64 = 500;

/// A portal playing on its own thread — the value [`fire`] hands back.
///
/// **Dropping it detaches**: the animation keeps running and the caller carries on, which is what
/// the long-lived sidebar wants. [`Self::wait`] is for a caller whose *process* is about to exit
/// — `gentle portal` — where detaching would simply cut the animation off mid-frame.
///
/// Either way the thread cannot affect its caller: it holds no lock the caller takes, and a panic
/// inside it stays inside it (`wait` discards the join result along with everything else).
#[derive(Debug)]
pub struct Flourish(std::thread::JoinHandle<()>);

impl Flourish {
    /// Waits for the animation to finish, discarding everything about how it went.
    ///
    /// Takes about [`Portal::duration`] when a portal actually drew, and returns nearly at once
    /// when the target turned out to be undrawable. Never panics, never fails: a caller that
    /// waits here has already decided and reported its designation.
    pub fn wait(self) {
        let _ = self.0.join();
    }
}

/// Plays one portal into the pane behind `tty`, on a thread of its own.
///
/// `pane` is the id that was designated and `tty` the device that pane reported *then*; both are
/// needed because the thread re-establishes that they still belong together before it writes
/// anything (see below). Returns as soon as the thread is spawned — **before** anything has been
/// listed, opened, sized, or written — so no caller can be blocked, delayed, or failed by it.
/// `None` means the thread could not be spawned and there is no portal; like every other way this
/// can come to nothing, it is not an error anybody is told about (see the module docs).
///
/// **The pane is re-validated on that thread**, immediately before the device is opened: a fresh
/// `wezterm cli list` must still report `tty` for `pane`, or there is no portal. The thread is
/// allowed to be slow, and this is what it buys — the sidebar's picker designates from a pane
/// list up to a poll tick old and then detaches, and `WezTerm` recycles both pane ids (across a
/// mux restart) and tty device names (as the kernel reuses pty slots). Neither the id nor the
/// device alone is evidence; the pair, observed again just now, is. A listing that fails, or a
/// pane that answers with a different device, is skipped in silence.
///
/// Everything else that could go wrong happens on that thread and stays there too: a `tty` that
/// is not a terminal device at all, a size that could not be read, a pane under [`MIN_COLS`] x
/// [`MIN_ROWS`] (skipped, never garbled), a device that has closed since the listing, a failed
/// write. The pane is left with a blanked box at the end, never a restore ([`Portal::blanked`]).
///
/// Call this **only** after the designation it confirms has already been decided, and only for a
/// pane the user pointed at deliberately.
#[must_use]
pub fn fire(pane: PaneId, tty: &TtyName, palette: Palette) -> Option<Flourish> {
    let tty = tty.clone();
    std::thread::Builder::new()
        .name("agentlemancer-portal".to_owned())
        .spawn(move || draw(pane, &tty, palette))
        .ok()
        .map(Flourish)
}

/// The whole of a portal's life, on [`fire`]'s thread: check, size, re-validate, play — and give
/// up silently at the first step that cannot be taken.
///
/// The re-validation is deliberately the **last** check before the device is opened, not the
/// first: sizing shells out to `stty` and can take a moment, and every millisecond between the
/// listing and the `open` is the sliver the module docs record as a hazard. Sizing first only
/// touches the device with an `ioctl`, which is harmless whichever pane it turns out to be.
fn draw(pane: PaneId, tty: &TtyName, palette: Palette) {
    let path = PathBuf::from(tty.as_str());
    if !is_terminal_device(&path) {
        return;
    }
    let Some((cols, rows)) = pane_size(&path) else {
        return;
    };
    let Some(portal) = Portal::new(cols, rows, palette) else {
        return;
    };
    if !still_designated(pane, tty) {
        return;
    }
    let _ = play_on_tty(&path, &portal);
}

/// Whether a fresh `wezterm cli list` still reports `tty` for `pane` — [`fire`]'s last question
/// before it writes.
///
/// `false` for a mux that could not be reached or whose listing could not be parsed, exactly as
/// for a pane that answered with a different device: this is a decoration, so the only safe
/// answer to "I cannot tell" is "then do not write". The `wezterm` binary is found the same way
/// every other one-off in this workspace finds it — `PATH` first, then the well-known name.
fn still_designated(pane: PaneId, tty: &TtyName) -> bool {
    let mux = match crate::wezterm::WeztermCli::on_path() {
        Ok(found) => found,
        Err(_not_found) => {
            crate::wezterm::WeztermCli::at(PathBuf::from(crate::wezterm::WEZTERM_BIN))
        }
    };
    match mux.list_panes() {
        Ok(panes) => pane_still_reports(pane, tty, &panes),
        Err(_unreachable) => false,
    }
}

/// [`still_designated`]'s decision, over a listing somebody else fetched — the pure half, so the
/// rule can be tested without a mux.
///
/// Both halves of the pair must match: the id must be in the listing *and* the device it reports
/// must be the one that was designated. A pane that reports no tty at all matches nothing, which
/// is the honest reading of an absence, never "probably still the same one".
fn pane_still_reports(pane: PaneId, tty: &TtyName, panes: &[PaneObservation]) -> bool {
    panes
        .iter()
        .any(|observed| observed.pane == pane && observed.tty.as_ref() == Some(tty))
}

/// What every early exit writes back into the pane: reset the graphic rendition, then `DECRC`.
///
/// The same two sequences frames already end with, and nothing else — the vocabulary in
/// [`frames`]' docs covers this payload too.
const RESTORE: &str = "\u{1b}[0m\u{1b}8";

/// An open tty device that puts the pane's rendition and cursor back **however** it is dropped.
///
/// The invariant a portal frame relies on is that its trailing `DECRC` runs: origin mode is off
/// and an SGR is active between a frame's first and last bytes. A `?` return in the middle of the
/// loop below, or a panic on the portal's thread, would skip it — so the restore lives in `Drop`,
/// where neither can get past it. Writing it a second time after a clean finish is harmless: both
/// sequences are idempotent, and the last frame's own `ESC 8` already put the same state back.
struct Restoring(std::fs::File);

impl Drop for Restoring {
    fn drop(&mut self) {
        // Best effort, and deliberately unreported: this runs while something has already gone
        // wrong (or while nothing has), and a device that cannot take these six bytes cannot be
        // told about it either.
        let _ = self.0.write_all(RESTORE.as_bytes());
        let _ = self.0.flush();
    }
}

/// Plays one portal into an already-existing tty device, synchronously.
///
/// **What is and is not atomic.** Each frame is handed to one `write_all`, but `write_all` loops
/// over partial writes and a frame is a couple of kilobytes, so a frame *can* straddle the pty
/// buffer and be rendered in pieces — the "one write, one frame" reading of this loop would be
/// wrong. What actually holds is weaker and sufficient: every frame is self-contained and
/// idempotent (it repaints the whole box and restores the cursor), so a frame torn across two
/// renders shows a half-painted ellipse for one 40 ms tick and the next frame repairs it. No
/// intermediate state of this loop leaves the terminal wrongly configured, because the only exit
/// that skips a frame's own `DECRC` is the one `Restoring` covers.
///
/// The sleeps between frames are the animation itself, not synchronisation.
///
/// Public for the demo binary and the mechanics spike, which target a device a human named
/// outright. Production code goes through [`fire`] instead — this function blocks its caller for
/// [`Portal::duration`], does not check that `path` is a terminal, and does not re-validate the
/// pane.
///
/// # Errors
///
/// The first write or flush that failed, or a device that could not be opened for writing. A
/// caller in agentlemancer's position must treat that as "no portal", never as a failed Portal
/// designation: the pane may simply have closed between the listing and the write, which is
/// normal and not an error about the user's intent.
pub fn play_on_tty(path: &Path, portal: &Portal) -> std::io::Result<()> {
    let mut device = Restoring(std::fs::OpenOptions::new().write(true).open(path)?);
    for frame in portal.frames() {
        device.0.write_all(frame.as_bytes())?;
        device.0.flush()?;
        std::thread::sleep(FRAME_INTERVAL);
    }
    device.0.write_all(portal.blanked().as_bytes())?;
    device.0.flush()
}

/// Whether `path` is a character device — the one check standing between this module and writing
/// escape sequences into whatever else a path might name.
///
/// Belt and braces: the only caller passes a `tty_name` that `wezterm cli list` reported for a
/// pane the user designated by hand. But this module's whole job is writing bytes somewhere it
/// does not own, and "the mux would never say something odd" is not an argument that belongs in
/// front of a `write`. A regular file, a directory, a socket, or a path that does not exist is
/// simply not a pane, and gets no portal.
fn is_terminal_device(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt as _;
    std::fs::metadata(path).is_ok_and(|meta| meta.file_type().is_char_device())
}

/// The pane's size behind `path`, as `(cols, rows)`, or `None` when it could not be read.
///
/// `pub` as a reviewed decision, for one reason: this is the only input the portal's geometry
/// depends on, a wrong answer here draws a mis-sized portal rather than failing, and the only
/// place in this workspace with real ptys that are not a developer's own is the e2e harness —
/// so `agentlemancer-e2e/tests/portal_animation_mechanics.rs` measures it against `wezterm cli list`'s own numbers
/// on a real pane. A function that could only be checked against a fake would be checked against
/// the wrong thing.
///
/// `stty` spells the device flag `-f` on macOS and `-F` under GNU coreutils, and each rejects the
/// other's spelling; both are tried in turn rather than branching on the platform, which is what
/// keeps this working on the Linux container the e2e suite also runs in. A flag the local `stty`
/// does not accept simply exits non-zero, which is indistinguishable here from every other
/// failure and falls through to the next attempt — that is the whole fallback.
///
/// Anything unexpected — a missing binary, a timeout (`SIZE_TIMEOUT_MILLIS`, enforced by the
/// same `run_with_timeout` every adapter in this crate uses), output that is not two numbers — is
/// `None`, which the caller turns into "no portal" rather than into a guessed size: drawing for
/// the wrong geometry would address cells outside the pane, which is exactly what `frames`'
/// bounds rules exist to prevent.
#[must_use]
pub fn pane_size(path: &Path) -> Option<(u16, u16)> {
    for flag in ["-f", "-F"] {
        let mut command = Command::new(STTY_BIN);
        command.arg(flag).arg(path).arg("size");
        let Ok(Some(output)) =
            run_with_timeout(&mut command, Duration::from_millis(SIZE_TIMEOUT_MILLIS))
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        if let Some(size) = parse_stty_size(&String::from_utf8_lossy(&output.stdout)) {
            return Some(size);
        }
    }
    None
}

/// `stty size`'s one line — `rows cols`, in that order — as `(cols, rows)`, in *this* module's
/// order.
///
/// Separated from the shell-out so the one place the two orders are swapped is a pure function
/// with tests: getting it backwards would build a portal for a transposed pane, which is a
/// silently wrong drawing rather than a failure. Whitespace-tolerant, and `None` for anything
/// that is not two non-negative numbers that fit a `u16` — a terminal 65 536 columns wide is not
/// a thing this refuses to draw for so much as a thing that did not come from `stty`.
fn parse_stty_size(text: &str) -> Option<(u16, u16)> {
    let mut parts = text.split_whitespace();
    let rows: u16 = parts.next()?.parse().ok()?;
    let cols: u16 = parts.next()?.parse().ok()?;
    Some((cols, rows))
}

#[cfg(test)]
mod tests {
    //! The effect half's own do-no-harm tests. They never name a real tty: every one of them
    //! points the portal at something that is *not* a terminal and asserts that nothing
    //! happened. The bytes themselves are pinned by `frames`' tests, and the live mechanics by
    //! `agentlemancer-e2e/tests/portal_animation_mechanics.rs` inside its private mux.

    use super::{
        Palette, Portal, RESTORE, fire, is_terminal_device, pane_size, pane_still_reports,
        parse_stty_size,
    };
    use agentlemancer_core::domain::{PaneId, TabId, WindowId};
    use agentlemancer_core::ports::{PaneObservation, TtyName};
    use tempfile::TempDir;

    /// The pane id every test here designates, and the one `fire` is told about.
    const PANE: u64 = 7;

    /// One pane as `wezterm cli list` would have reported it, for the re-validation rule.
    fn observed(pane: u64, tty: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(0),
            window: WindowId::new(0),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: tty.map(|name| TtyName::new(name.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    #[test]
    fn a_regular_file_a_directory_and_a_missing_path_are_not_terminals() {
        let dir = temp();
        let file = dir.path().join("not-a-tty");
        if let Err(error) = std::fs::write(&file, "host content") {
            panic!("writing the fixture must succeed, got {error:?}");
        }
        assert!(!is_terminal_device(&file));
        assert!(!is_terminal_device(dir.path()));
        assert!(!is_terminal_device(&dir.path().join("nothing-here")));
    }

    #[test]
    fn firing_at_something_that_is_not_a_terminal_writes_nothing_at_all() {
        // The check that stands in front of every write in this module: a path that is not a
        // character device is left byte-for-byte alone, and the caller is told nothing, because
        // there is nothing about agentlemancer's state that this changed.
        let dir = temp();
        let file = dir.path().join("host-content");
        if let Err(error) = std::fs::write(&file, "keep me") {
            panic!("writing the fixture must succeed, got {error:?}");
        }
        let missing = dir.path().join("never-created");

        for target in [&file, &missing] {
            let tty = TtyName::new(target.to_string_lossy().into_owned());
            match fire(PaneId::new(PANE), &tty, Palette::TrueColor) {
                Some(flourish) => flourish.wait(),
                None => panic!("spawning the portal thread must succeed"),
            }
        }

        match std::fs::read_to_string(&file) {
            Ok(content) => assert_eq!(content, "keep me", "the portal wrote into a regular file"),
            Err(error) => panic!("the fixture must still be readable, got {error:?}"),
        }
        assert!(
            !missing.exists(),
            "the portal created a file at a path that was not a device"
        );
    }

    #[test]
    fn a_fired_portal_never_blocks_its_caller() {
        // `fire` returns before anything is opened; the animation's own ~1.5s lives entirely on
        // the thread. Measured against a wall-clock *failure* deadline only (PRINCIPLES,
        // "Tests wait on state, never on time"): the assertion is "returned promptly", and one
        // frame interval is already an order of magnitude more than spawning a thread takes.
        let dir = temp();
        let tty = TtyName::new(dir.path().join("nowhere").to_string_lossy().into_owned());

        let started = std::time::Instant::now();
        let flourish = fire(PaneId::new(PANE), &tty, Palette::TrueColor);
        let returned_after = started.elapsed();
        if let Some(flourish) = flourish {
            flourish.wait();
        }

        assert!(
            returned_after < super::FRAME_INTERVAL,
            "fire blocked its caller for {returned_after:?}"
        );
    }

    #[test]
    fn a_designated_pane_must_still_report_the_same_device_to_be_drawn_into() {
        // The recycling rule, as a decision over one listing. Both halves must match: an id that
        // came back on another device is another pane, and an id that is gone is gone.
        let tty = TtyName::new("/dev/ttys015".to_owned());
        let designated = PaneId::new(PANE);

        assert!(pane_still_reports(
            designated,
            &tty,
            &[
                observed(1, Some("/dev/ttys001")),
                observed(PANE, Some("/dev/ttys015"))
            ]
        ));
        assert!(
            !pane_still_reports(designated, &tty, &[observed(PANE, Some("/dev/ttys099"))]),
            "the same id on a different device is a recycled id, not the designated pane"
        );
        assert!(
            !pane_still_reports(designated, &tty, &[observed(PANE, None)]),
            "a pane that reports no device matches nothing — an absence is never a match"
        );
        assert!(
            !pane_still_reports(designated, &tty, &[observed(9, Some("/dev/ttys015"))]),
            "the right device under another id is another pane's device"
        );
        assert!(
            !pane_still_reports(designated, &tty, &[]),
            "an empty listing is not evidence of anything"
        );
    }

    #[test]
    fn stty_size_is_read_as_rows_then_cols_and_handed_back_as_cols_then_rows() {
        // The one swap in this module, pinned: `stty size` prints rows first, every other
        // signature here takes `(cols, rows)`. Getting it backwards draws a transposed portal,
        // which no later check would catch.
        assert_eq!(parse_stty_size("50 100\n"), Some((100, 50)));
        assert_eq!(parse_stty_size("  24\t80  "), Some((80, 24)));
        for wrong in [
            "",
            "\n",
            "80",
            "eighty 24",
            "24 eighty",
            "-1 80",
            "70000 80",
        ] {
            assert_eq!(parse_stty_size(wrong), None, "{wrong:?} must not parse");
        }
    }

    #[test]
    fn the_size_of_a_path_that_is_not_a_terminal_is_an_honest_none() {
        // `stty` exits non-zero for both spellings of the device flag, and neither answer is
        // guessed around: the caller turns this into "no portal", never into a default size.
        let dir = temp();
        assert_eq!(pane_size(&dir.path().join("nothing-here")), None);
    }

    #[test]
    fn the_restore_payload_is_two_sequences_and_asks_nothing() {
        // The drop guard writes into a pane agentlemancer does not own, so its bytes are held to the
        // same vocabulary rule as the frames: an SGR reset and a DECRC, and nothing that the
        // terminal answers into the host harness's input.
        assert_eq!(RESTORE, "\u{1b}[0m\u{1b}8");
        for question in ["\u{1b}[6n", "\u{1b}[c", "\u{1b}]", "$p", "$q"] {
            assert!(!RESTORE.contains(question), "{question:?} is a question");
        }
    }

    #[test]
    fn the_pure_renderer_is_re_exported_from_here() {
        // The seam this module presents: callers name `agentlemancer_system::portal::Portal`, not the
        // private module it is defined in.
        assert!(Portal::new(80, 24, Palette::TrueColor).is_some());
    }
}
