//! **Recognition spike for screen-text corroboration** (working name `Evidence::Screen`).
//!
//! Not a feature and not a journey. This file answers one question: is reading an agent's TUI
//! *screen* — `wezterm cli get-text --pane-id N` — a viable extra evidence channel for
//! Busy/Waiting/Idle, one that degrades honestly when a Harness's UI changes?
//!
//! It has two halves, deliberately separated:
//!
//! - **Pure recognition**, over captures checked in under `crates/agentlemancer-e2e/fixtures/screens/`.
//!   [`recognize`] is a pure function from a screenful of text to `Option<ScreenSignal>`; every
//!   capture is pinned by a test. These tests are ordinary `#[test]`s — they touch nothing.
//! - **Mechanics**, `#[ignore]`d and driven through [`agentlemancer_e2e::Harness`] exactly as
//!   `tests/journeys.rs` and `tests/portal_pane_mechanics.rs` do: what `get-text` actually returns for
//!   a pane nobody is looking at, what it returns for an alternate-screen program, and what it
//!   costs per call.
//!
//! Run with:
//!
//! ```text
//! cargo test -p agentlemancer-e2e --test screen_text_recognition       # the pure half
//! cargo build --workspace
//! cargo test -p agentlemancer-e2e --test screen_text_recognition -- --ignored --test-threads=1
//! ```
//!
//! # Provenance of every marker (this is the whole point of the spike)
//!
//! The recognizers below were derived **clean-room**, only from screens captured off this
//! machine's own running panes with `wezterm cli get-text`. No other project's source or assets
//! were read. Each marker therefore carries a [`Provenance`]:
//!
//! - [`Provenance::Captured`] — the marker appears verbatim in a checked-in capture, and a test
//!   pins it.
//! - [`Provenance::Unpinned`] — a marker we *believe* exists but never photographed. It stays in
//!   the table so the shape of the eventual rule is visible, and
//!   [`unpinned_markers_fire_on_nothing_we_have_actually_seen`] holds it to contributing exactly
//!   nothing today. Shipping an unpinned marker as if it were evidence is the guess the prime
//!   directive forbids.
//!
//! # What could not be captured, and why (recorded honestly, not worked around)
//!
//! A screen can only be photographed while it is on screen. During the capture window
//! (2026-08-09, Claude Code 2.1.226, `wezterm 20240203-110809-5046fc22`) the machine hosted two
//! live Claude Code panes and no opencode pane at all, so:
//!
//! - **Waiting (permission prompt)** — never on screen. Not captured, not implemented.
//! - **Waiting (questionnaire / `AskUserQuestion`)** — never on screen. Not captured, not
//!   implemented.
//! - **Busy with the interrupt hint** — the in-flight status line was never caught mid-turn; only
//!   a *background-agents* form of Busy was. The interrupt hint lives in the table as
//!   [`Provenance::Unpinned`].
//! - **opencode, every state** — no opencode process was running, so [`Program::Opencode`] has no
//!   markers and [`recognize`] answers `None` for it unconditionally. That is not a stub to fill
//!   in later on a hunch: it is the honest state of the evidence.
//!
//! Scrollback is not a way around this. `get-text` never returned a row that was not on the
//! visible screen — see [`spike_screen_alternate_screen_hides_everything_behind_it`]. A dialog
//! that has been dismissed is gone; screen evidence is strictly "what is visible right now".
//!
//! # An adjacent, cheaper channel found while capturing
//!
//! Claude Code 2.1.226 also writes its state into the pane *title*, which
//! `wezterm cli list --format json` already carries in every tick agentlemancer already runs — no
//! second process, no per-pane cost. Across 40 listings taken three seconds apart, the working
//! pane's title was `⠂|⠐ <derived title>` (a rotating braille glyph) and the finished pane's was
//! `✳ <derived title>`, never once the other way round. agentlemancer parses `tab_title` today
//! (`core::ports::PaneObservation`) but not the pane's own `title`.
//!
//! This is not screen scraping and is not prototyped here, but it belongs in the same decision:
//! it is the same class of evidence (the harness's own chrome, undocumented, version-fragile)
//! at a fraction of the cost, and it would rot the same way — silently, into `None`.
//!
//! # Stability, as measured rather than asserted
//!
//! Over those same 40 samples spanning two minutes, the classified status line of each pane was
//! byte-identical every single time: 40/40 `✻ Waiting for 2 background agents to finish` on the
//! working pane, 40/40 `✻ Brewed for 1m 20s` on the finished one. Settled status lines do not
//! flap. The animated in-flight line was never sampled, so nothing here says whether *that* one
//! is stable tick to tick — one more reason the interrupt-hint marker stays
//! [`Provenance::Unpinned`].

use std::time::Instant;

use agentlemancer_e2e::{Harness, Placement};
use anyhow::{Result, bail};

/// The skip guard every spike opens with — identical to `journeys.rs`'s own.
macro_rules! harness {
    () => {
        match Harness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

// -- the prototype -----------------------------------------------------------------------

/// Which Harness's chrome to look for.
///
/// Screen recognition is per-harness by construction: the markers are one harness's UI, and a
/// marker that fired for the wrong harness would be a state claim about a screen we never
/// understood.
///
/// Named `Program`, not `Harness`, only to avoid shadowing [`agentlemancer_e2e::Harness`] (the test
/// driver this whole file already imports under that name) — the concept is the Harness either
/// way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Program {
    /// Claude Code's TUI.
    ClaudeCode,
    /// opencode's TUI. No markers exist — see the module docs.
    Opencode,
}

/// What one screenful of text positively says about the Session in that pane.
///
/// Deliberately *not* a `CardState`, for the same reason `ActivityHint` is not one: this is one
/// input among several and only `reconcile` decides what a Card says. The two `Waiting` variants
/// are kept apart because they would come from different chrome and would rot independently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenSignal {
    /// Work is in flight in this pane.
    Busy,
    /// A permission prompt is on screen. **Never produced today** — no capture exists.
    WaitingPermission,
    /// A questionnaire is on screen. **Never produced today** — no capture exists.
    WaitingQuestion,
    /// The agent's turn has ended and the input box is waiting for a human.
    IdlePrompt,
}

/// Whether a marker was photographed or merely believed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Provenance {
    /// Appears verbatim in a checked-in capture, and a test pins it.
    Captured,
    /// Believed to exist, never observed on this machine. Contributes nothing until captured.
    Unpinned,
}

/// One recognition: what was concluded, from which marker, on what evidence.
///
/// The marker and its provenance travel with the answer because that is what a reviewer — and a
/// bug report from a user on a newer Claude Code — needs in order to say *which* rule rotted.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Recognition {
    /// What the screen positively said.
    signal: ScreenSignal,
    /// The literal marker line that said it, verbatim and trimmed.
    marker: String,
    /// Whether that marker was ever photographed.
    provenance: Provenance,
}

/// The one entry point: a screenful of text in, at most one positive conclusion out.
///
/// Positive recognition only. Anything this does not affirmatively recognize — a shell, a file
/// manager, agentlemancer's own sidebar, a Claude Code screen whose chrome moved, any opencode screen
/// — yields `None`, which a caller must treat as "this channel said nothing", never as a state.
///
/// `screen` is the whole visible pane exactly as `wezterm cli get-text` prints it: one line per
/// terminal row, right-padded with spaces, no escape sequences.
fn recognize(program: Program, screen: &str) -> Option<Recognition> {
    match program {
        Program::ClaudeCode => recognize_claude_code(screen),
        // No capture, so no marker, so no claim. See the module docs.
        Program::Opencode => None,
    }
}

/// Rows of the Claude Code input box, as `get-text` renders them.
///
/// The box is drawn with a long run of `─`; the top rule carries the Session's derived title
/// inside it, the bottom rule is bare. `MIN_RULE` is well under the narrower Claude Code capture
/// (77 columns) and well over any incidental box-drawing in a shell prompt — the zsh capture's
/// Powerlevel-style frame uses one `─` per segment. A pane narrower than 20 columns would lose
/// the frame gate and fall silent, which is the correct direction to fail in.
const MIN_RULE: usize = 20;

/// The prompt glyph Claude Code draws at the left of its input box.
const PROMPT_GLYPH: char = '❯';

/// The glyphs Claude Code puts at the head of a status line.
///
/// Only `✻` is [`Provenance::Captured`]: it is what both live panes showed, unchanged across 40
/// samples three seconds apart, for *settled* status lines. The others are the animated forms of
/// the same position, believed but never photographed. Widening the set only widens which line is
/// *selected*; the line's own text still has to match a marker, so an over-wide set cannot
/// fabricate a signal — it can only fail to find one.
const STATUS_GLYPHS: [char; 5] = ['✻', '✽', '✳', '·', '*'];

/// Claude Code's recognizer.
///
/// Two stages, and the order is the safety property:
///
/// 1. **Frame.** Find the input box — a line whose first non-space character is [`PROMPT_GLYPH`],
///    with a rule of at least [`MIN_RULE`] `─` directly above *and* directly below it. Without
///    that, this is not a Claude Code screen and nothing further is read. Anchoring on the box
///    rather than on the footer hint matters: the footer text changes with permission mode
///    (`⏵⏵ auto mode on …` in both captures), the box does not.
/// 2. **Status line.** Scan *upwards* from the box for the newest line headed by a
///    [`STATUS_GLYPHS`] glyph, and classify that one line. Upwards, because a finished turn's
///    line stays on screen above a later one — the Busy capture still shows an earlier
///    `✻ Cogitated for 2m 22s` twenty lines up, and reading downwards would answer `IdlePrompt`
///    for a pane that is plainly working.
fn recognize_claude_code(screen: &str) -> Option<Recognition> {
    let lines: Vec<&str> = screen.lines().collect();
    let box_row = claude_input_box(&lines)?;
    let status = newest_status_line(&lines[..box_row])?;
    claude_status_marker(status).map(|(signal, provenance)| Recognition {
        signal,
        marker: status.trim().to_string(),
        provenance,
    })
}

/// The row index of the input box's prompt line, or `None` when this screen has no such box.
fn claude_input_box(lines: &[&str]) -> Option<usize> {
    lines.iter().enumerate().position(|(row, line)| {
        row > 0
            && line.trim_start().starts_with(PROMPT_GLYPH)
            && is_rule(lines[row - 1])
            && lines.get(row + 1).is_some_and(|below| is_rule(below))
    })
}

/// Whether a line is one of the input box's horizontal rules.
///
/// The top rule embeds the Session title (`──── wezterm-layout-save-restore ──`), so this counts
/// `─` rather than requiring the whole line to be made of them.
fn is_rule(line: &str) -> bool {
    line.chars().filter(|found| *found == '─').count() >= MIN_RULE
}

/// The newest status line above the input box, searching upwards.
fn newest_status_line<'a>(above: &[&'a str]) -> Option<&'a str> {
    above.iter().rev().copied().find(|line| {
        line.trim_start()
            .chars()
            .next()
            .is_some_and(|head| STATUS_GLYPHS.contains(&head))
    })
}

/// Classify one Claude Code status line, or answer `None` for anything unrecognized.
///
/// Every arm is a *positive* statement about that line's own text. The `for <duration>` split is
/// what separates the two captured forms, which are otherwise the same shape under the same
/// glyph: a finished turn reads `✻ Brewed for 1m 20s` (a wall-clock duration, end of line), while
/// work in flight reads `✻ Waiting for 2 background agents to finish` (no duration at all).
fn claude_status_marker(line: &str) -> Option<(ScreenSignal, Provenance)> {
    let body = line.trim();
    let body = body.strip_prefix(STATUS_GLYPHS)?.trim_start();

    // Captured: work in flight, with sub-agents outstanding. Note that this line's own first word
    // is "Waiting" — in CONTEXT.md's vocabulary the Card is Busy, not Waiting: nothing is asking
    // the human anything. A marker table that keyed off the word alone would invert the one state
    // the prime directive cares most about.
    if body.starts_with("Waiting for") && body.ends_with("background agents to finish") {
        return Some((ScreenSignal::Busy, Provenance::Captured));
    }
    // Unpinned: the interrupt hint. Believed to accompany every in-flight turn, never
    // photographed here.
    if body.contains("esc to interrupt") {
        return Some((ScreenSignal::Busy, Provenance::Unpinned));
    }
    // Captured: a turn that ended, with the time it took. `Brewed`/`Cogitated`/… is a randomized
    // verb, so the verb is deliberately not part of the marker; the trailing duration is.
    if let Some((_verb, tail)) = body.split_once(" for ")
        && is_duration(tail)
    {
        return Some((ScreenSignal::IdlePrompt, Provenance::Captured));
    }
    None
}

/// Whether `text` is a Claude Code turn duration and nothing else — `1m 20s`, `2m 22s`, `45s`.
fn is_duration(text: &str) -> bool {
    let parts: Vec<&str> = text.split_whitespace().collect();
    !parts.is_empty()
        && parts.iter().all(|part| {
            part.strip_suffix(['h', 'm', 's']).is_some_and(|digits| {
                !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
            })
        })
}

// -- the captures ------------------------------------------------------------------------

/// A Claude Code 2.1.226 pane whose turn has ended, sitting at its input box (77 columns).
const CLAUDE_IDLE: &str =
    include_str!("../fixtures/screens/claude-code-2.1.226-idle-after-turn.screen.txt");

/// The same pane, captured with `--escapes`. Kept to show what the styled form costs and carries;
/// no recognizer reads it.
const CLAUDE_IDLE_ESCAPES: &str =
    include_str!("../fixtures/screens/claude-code-2.1.226-idle-after-turn.escapes.txt");

/// A Claude Code 2.1.226 pane working with two background agents outstanding (179 columns).
const CLAUDE_BUSY: &str =
    include_str!("../fixtures/screens/claude-code-2.1.226-busy-background-agents.screen.txt");

/// A plain zsh prompt — the commonest pane that is not an agent at all.
const SHELL: &str = include_str!("../fixtures/screens/none-zsh-prompt.screen.txt");

/// A full-screen file manager (yazi) — a busy alternate-screen TUI that is not an agent.
const YAZI: &str = include_str!("../fixtures/screens/none-yazi-file-manager.screen.txt");

/// agentlemancer's own sidebar, which renders Card states as text and must never be read as one.
const SIDEBAR: &str = include_str!("../fixtures/screens/none-agentlemancer-sidebar.screen.txt");

/// Every capture, with the answer it must produce.
fn captures() -> Vec<(&'static str, &'static str, Option<ScreenSignal>)> {
    vec![
        (
            "claude idle after turn",
            CLAUDE_IDLE,
            Some(ScreenSignal::IdlePrompt),
        ),
        (
            "claude busy, background agents",
            CLAUDE_BUSY,
            Some(ScreenSignal::Busy),
        ),
        ("zsh prompt", SHELL, None),
        ("yazi", YAZI, None),
        ("agentlemancer sidebar", SIDEBAR, None),
    ]
}

// -- pure tests: every capture is pinned --------------------------------------------------

/// The headline result: both real agent captures are recognized, and nothing else is.
#[test]
fn every_capture_recognizes_exactly_what_it_shows() {
    for (name, screen, expected) in captures() {
        let found = recognize(Program::ClaudeCode, screen).map(|recognition| recognition.signal);
        assert_eq!(found, expected, "{name}");
    }
}

/// Both captured markers really are captured — the provenance claim is itself pinned.
#[test]
fn the_captured_markers_are_the_lines_the_screens_actually_show() {
    let idle = recognize(Program::ClaudeCode, CLAUDE_IDLE);
    assert_eq!(
        idle,
        Some(Recognition {
            signal: ScreenSignal::IdlePrompt,
            marker: "✻ Brewed for 1m 20s".to_string(),
            provenance: Provenance::Captured,
        })
    );

    let busy = recognize(Program::ClaudeCode, CLAUDE_BUSY);
    assert_eq!(
        busy,
        Some(Recognition {
            signal: ScreenSignal::Busy,
            marker: "✻ Waiting for 2 background agents to finish".to_string(),
            provenance: Provenance::Captured,
        })
    );
}

/// The upward scan is load-bearing, not incidental.
///
/// The Busy capture *also* contains a finished-turn line (`✻ Cogitated for 2m 22s`) further up.
/// Reading the screen top-down would call a working pane `IdlePrompt` — the cardinal sin, from a
/// signal that is otherwise the freshest one available.
#[test]
fn a_finished_turn_line_above_a_working_one_does_not_win() {
    assert!(CLAUDE_BUSY.contains("✻ Cogitated for 2m 22s"));
    let found = recognize(Program::ClaudeCode, CLAUDE_BUSY).map(|recognition| recognition.signal);
    assert_eq!(found, Some(ScreenSignal::Busy));
}

/// Neither `Waiting` variant can be produced today, by construction.
///
/// This is the spike's most important negative result, so it is asserted rather than only
/// written down: the states screen evidence was *wanted* for are exactly the ones no capture
/// exists for. Deleting this test is the tell that someone shipped a permission-dialog regex
/// nobody ever photographed.
#[test]
fn waiting_is_never_claimed_because_no_waiting_screen_was_ever_captured() {
    for (name, screen, _) in captures() {
        let found = recognize(Program::ClaudeCode, screen).map(|recognition| recognition.signal);
        assert!(
            found != Some(ScreenSignal::WaitingPermission)
                && found != Some(ScreenSignal::WaitingQuestion),
            "{name} claimed Waiting"
        );
    }
}

/// The unpinned marker contributes nothing to anything we have actually seen.
///
/// It is in the table to show the shape of the rule and to be cheap to promote once someone
/// photographs a mid-turn screen. Until then it must be inert on every real capture — otherwise
/// it is not a hypothesis, it is an unreviewed state claim.
#[test]
fn unpinned_markers_fire_on_nothing_we_have_actually_seen() {
    for (name, screen, _) in captures() {
        if let Some(recognition) = recognize(Program::ClaudeCode, screen) {
            assert_eq!(recognition.provenance, Provenance::Captured, "{name}");
        }
    }
}

/// opencode is honestly blank, not optimistically guessed.
#[test]
fn opencode_recognizes_nothing_at_all() {
    for (name, screen, _) in captures() {
        assert_eq!(recognize(Program::Opencode, screen), None, "{name}");
    }
}

/// A Claude Code screen whose chrome moved degrades to silence, not to a wrong state.
///
/// The simulated break is the one a UI refresh most plausibly causes: the input box's rules are
/// restyled (`─` to `━`). The status line is untouched and still says `Brewed for 1m 20s` — and
/// the recognizer still answers `None`, because the frame gate ran first. That is the failure
/// mode this channel has to have: an agent update costs us the channel, never a wrong Card.
#[test]
fn a_restyled_input_box_degrades_to_none_rather_than_to_a_guess() {
    let restyled = CLAUDE_IDLE.replace('─', "━");
    assert!(restyled.contains("Brewed for 1m 20s"));
    assert_eq!(recognize(Program::ClaudeCode, &restyled), None);
}

/// The status line's own text is what decides, so a title that quotes a marker cannot lie.
///
/// A Session titled "esc to interrupt" — or a conversation that discusses one — puts the marker's
/// text on screen outside the status line. The Busy capture is not a contrived case: its
/// transcript text already contains `Waiting` twice, `Idle` once and `Unknown` three times, in
/// prose about this very design, and none of it is read.
#[test]
fn prose_that_quotes_a_marker_is_not_a_marker() {
    assert!(CLAUDE_BUSY.contains("Waiting"));
    let poisoned = CLAUDE_IDLE.replace(
        "Reload with CMD+SHIFT+R to pick it up.",
        "esc to interrupt                     ",
    );
    let found = recognize(Program::ClaudeCode, &poisoned).map(|recognition| recognition.signal);
    assert_eq!(found, Some(ScreenSignal::IdlePrompt));
}

/// What `--escapes` buys, measured rather than assumed.
///
/// The styled capture is the same 45 rows carrying SGR colour, `\r` line endings and OSC 8
/// hyperlinks. Colour is exactly the kind of cosmetic the next release changes, so every marker
/// above reads the plain form; this test exists to record that the escape form was examined and
/// deliberately not used.
#[test]
fn the_escapes_capture_adds_styling_and_no_recognizable_content() {
    assert!(CLAUDE_IDLE_ESCAPES.contains("\u{1b}["));
    assert!(CLAUDE_IDLE_ESCAPES.contains("Brewed for 1m 20s"));
    assert!(CLAUDE_IDLE_ESCAPES.len() > CLAUDE_IDLE.len() * 9 / 10);
}

// -- mechanics, against a real (private) mux ----------------------------------------------

/// A pane that keeps printing, so "is this text current?" has an answer that cannot be faked.
fn counter_pane(harness: &Harness, placement: Placement) -> Result<u64> {
    harness.spawn_pane(
        placement,
        &harness.work_dir(),
        &[
            "/bin/sh",
            "-c",
            "i=0; while :; do i=$((i+1)); echo \"tick $i\"; sleep 1; done",
        ],
    )
}

/// **Q1 — is `get-text` current for a pane nobody is looking at?**
///
/// Answer, from read-only observation of the developer's real `WezTerm` on 2026-08-09: **yes.** A
/// pane in a different tab from the active one, and a non-active pane inside a tab, both returned
/// full screens; and forty captures of an unfocused pane taken three seconds apart tracked a
/// counter that was still advancing. The mechanism is that the mux parses every pane's output
/// into its own terminal model regardless of what any GUI renders, so the text is a property of
/// the pane, not of the view.
///
/// This test pins that hermetically and, being headless, under a *stronger* condition than
/// "unfocused": the harness's mux has no GUI attached at all, so nothing here is being looked at.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_screen_get_text_is_current_for_an_unwatched_pane() -> Result<()> {
    let harness = harness!();
    let watched = counter_pane(&harness, Placement::NewTab)?;
    // A second tab, spawned after it, so `watched` is by construction not the newest thing here.
    let _later = counter_pane(&harness, Placement::NewTab)?;

    let first = harness.wait_for_text(watched, "the counter's first tick", |text| {
        text.contains("tick 1")
    })?;
    let advanced = harness.wait_for_text(watched, "the counter to advance", |text| {
        text.contains("tick 3")
    })?;
    if first == advanced {
        bail!("get-text returned identical screens for a pane that is provably still printing");
    }
    Ok(())
}

/// **Q2 — what does `get-text` return for an alternate-screen program, and can we see behind it?**
///
/// Verified answer: **the alternate screen only, and nothing behind it.** The pane below prints
/// 100 lines into the primary buffer, switches to the alternate screen, and prints one marker.
/// `get-text` returns the marker and not the 100 lines, and `--start-line -400` does not change
/// that — a negative start line cannot reach past an alternate screen.
///
/// Observed read-only against the developer's real `WezTerm` the same day, consistently:
/// `--start-line -6000` on both live Claude Code panes returned exactly their 45 visible rows.
///
/// This is the most consequential mechanic for the design. Both Harnesses' TUIs are
/// alternate-screen programs, so **screen evidence is exactly "what is visible now"**: a
/// permission dialog that has been answered leaves no trace to find later, and a pane the user has
/// scrolled shows what they scrolled to, not what the agent last drew.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_screen_alternate_screen_hides_everything_behind_it() -> Result<()> {
    let harness = harness!();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[
            "/bin/sh",
            "-c",
            "i=0; while [ $i -lt 100 ]; do echo primary-line-$i; i=$((i+1)); done; \
             printf '\\033[?1049h'; echo ALTERNATE-SCREEN-MARKER; while :; do sleep 5; done",
        ],
    )?;

    let screen = harness.wait_for_text(pane, "the alternate screen's marker", |text| {
        text.contains("ALTERNATE-SCREEN-MARKER")
    })?;
    if screen.contains("primary-line-99") {
        bail!("the primary buffer was still visible behind the alternate screen");
    }

    let with_scrollback = harness.cli(&[
        "get-text",
        "--pane-id",
        &pane.to_string(),
        "--start-line",
        "-400",
    ])?;
    if with_scrollback.contains("primary-line-99") {
        bail!("--start-line reached behind the alternate screen after all");
    }
    Ok(())
}

/// **Q3 — what does one `get-text` cost?**
///
/// Answer: **it is a socket round trip, dominated by process spawn.** Measured
/// read-only against the developer's real `WezTerm` (2026-08-09, warm): 20 sequential
/// `wezterm cli get-text` calls on a 179x45 pane took 258 ms and on a 77x45 pane 203 ms — about
/// **10-13 ms per pane per poll**, against 7 ms for the `wezterm cli list` agentlemancer already runs
/// every tick. Pane size barely matters; the constant is the CLI process.
///
/// That is per *pane*, serially. Ten agent panes would add roughly 130 ms to a ~1 s tick — real
/// but not disqualifying, and parallelisable. This test re-measures inside the private headless
/// mux and prints the number; its only assertion is a hang guard, because the interesting output
/// is the measurement (Observability Before Optimization: the number is recorded, not claimed).
/// It measured **8.35 ms per call** there on 2026-08-09 — the same order, slightly cheaper without
/// a GUI attached, which confirms the cost is the CLI process and not the rendering.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_screen_get_text_costs_a_process_spawn() -> Result<()> {
    const CALLS: u32 = 20;

    let harness = harness!();
    let pane = counter_pane(&harness, Placement::NewTab)?;
    harness.wait_for_text(pane, "the counter's first tick", |text| {
        text.contains("tick 1")
    })?;

    let started = Instant::now();
    for _ in 0..CALLS {
        let _ = harness.text(pane)?;
    }
    let elapsed = started.elapsed();
    println!(
        "get-text x{CALLS}: {elapsed:?} total, {:?} per call",
        elapsed / CALLS
    );
    if elapsed.as_secs() > 30 {
        bail!("{CALLS} get-text calls took {elapsed:?} — that is not a socket round trip");
    }
    Ok(())
}

/// **Q4 — does the recognizer work on a screen it has never been shown, end to end?**
///
/// Required answer: **it stays silent.** A plain shell in a real pane is the commonest non-agent
/// screen there is, and the whole channel's safety rests on unrecognized screens producing
/// nothing. The pure tests pin this against a captured shell screen; this one pins it against a
/// live pane, whose text carries whatever the running shell's prompt happens to print rather than
/// what a capture froze.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_screen_a_live_shell_pane_is_recognized_as_nothing() -> Result<()> {
    let harness = harness!();
    let pane = harness.spawn_pane(Placement::NewTab, &harness.work_dir(), &["/bin/sh"])?;
    let screen = harness.wait_for("the shell pane to render something", |harness: &Harness| {
        Ok(Some(harness.text(pane)?))
    })?;
    assert_eq!(recognize(Program::ClaudeCode, &screen), None);
    assert_eq!(recognize(Program::Opencode, &screen), None);
    Ok(())
}

/// **ADR-0034's quiet-pane check** (slice 4 r1 F-3): the cockpit preview reads `get-text
/// --start-line 0` where the engine reads plain `get-text`, on the claim that line 0 is the top of
/// the visible screen — `get-text`'s own default range — so the two forms return the same bytes.
/// Measured here on a pane that has printed more than a screen and then stays still, so nothing
/// changes between the two reads: the forms must agree exactly, and both must hold the last
/// line printed and none of the scrolled-off ones.
#[test]
#[ignore = "drives a real wezterm mux; run with --ignored"]
fn spike_screen_start_line_zero_reads_exactly_the_plain_visible_screen() -> Result<()> {
    let harness = harness!();
    let pane = harness.spawn_pane(
        Placement::NewTab,
        &harness.work_dir(),
        &[
            "/bin/sh",
            "-c",
            "i=0; while [ $i -lt 200 ]; do echo quiet-line-$i; i=$((i+1)); done; \
             echo QUIET-END; while :; do sleep 5; done",
        ],
    )?;
    harness.wait_for_text(pane, "the quiet pane's last line", |text| {
        text.contains("QUIET-END")
    })?;

    let id = pane.to_string();
    let plain = harness.cli(&["get-text", "--pane-id", &id])?;
    let preview = harness.cli(&["get-text", "--pane-id", &id, "--start-line", "0"])?;
    if plain != preview {
        bail!(
            "the two forms differ on a quiet pane:\n--- plain\n{plain}\n--- start-line 0\n{preview}"
        );
    }
    if !preview.contains("QUIET-END") || preview.contains("quiet-line-0\n") {
        bail!("`--start-line 0` is not the visible screen:\n{preview}");
    }
    Ok(())
}
