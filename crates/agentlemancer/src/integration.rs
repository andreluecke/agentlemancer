//! `agentlemancer integration install|uninstall <harness>` — plan, show, confirm, apply.
//!
//! **Fail at Install Time, Not Session Time.** This is the only command that writes into a file
//! another harness owns and the user hand-maintains, so the whole flow is built around showing
//! before writing (`docs/acceptance/integration.feature`):
//!
//! 1. **Plan.** `plan_integration_install` validates the user's config and returns exactly what
//!    would be written — with no side effects at all. Anything it does not recognize aborts
//!    here, naming the file, what was expected, and what was found, with the config byte-for-byte
//!    unchanged.
//! 2. **Show an honest projection.** Every [`PlannedWrite`] is printed whole: the path, the file's
//!    current content (or that it does not exist), and the content that would replace it. Bytes
//!    that could control the terminal are visibly encoded and counted, with an explicit warning
//!    that the preview is not the file's bytes.
//! 3. **Confirm.** `y` proceeds; anything else, including a bare newline, does not.
//!    `--yes` answers in advance, and still prints the plan: non-interactive must not mean
//!    invisible.
//! 4. **Apply.** `apply_integration` re-checks that nothing drifted since the plan was shown and
//!    aborts untouched if it did.
//!
//! An already-installed Integration is not an error: it is a plan with no writes, reported as
//! "already installed" (idempotence).
//!
//! # Uninstall shows less, and says so
//!
//! There is no "uninstall plan" on the `HarnessAdapter` seam — `uninstall_integration`
//! removes exactly what install wrote and nothing else, and it alone knows what that is. So the
//! confirmation names what will happen in prose rather than in bytes. That asymmetry is real
//! and stated here rather than hidden behind a fabricated preview: the safe direction is the one
//! that *removes* agentlemancer's own entries and leaves every stranger's content intact, which is
//! the guarantee the adapters carry (`agentlemancer_agents::claude_code`, "Uninstall removes exactly
//! what install wrote").
//!
//! # One Integration, several artifacts, several markers
//!
//! opencode's Integration is **three** writes with **two** markers — the server plugin
//! (`agentlemancer-integration v4`), the TUI plugin package (`agentlemancer-integration tui-v4`, whose
//! two files carry it together), and the `tui.json`/`tui.jsonc` entry that names that package.
//! Every generation before those — `v3` and `tui-v2` — reads `outdated` in `gentle doctor`
//! (`== Integration (opencode) ==`) naming this command, which rewrites both halves.
//!
//! Nothing here infers a version from mtime, a package version, or which files happen to exist.
//! Recognition is one predicate — whether a file carries an agentlemancer marker at all
//! ([`agentlemancer_agents::generated_marker`], the same reading install applies) — not byte
//! equality: `plan_integration_install` rewrites **any** file at a generated path that carries
//! one, of any generation, hand-edited or not (a comment appended to this build's `tui.js` is
//! replaced by this build's exact bytes, exit 0), and refuses untouched only a file that carries
//! none — a stranger's. That is why `differs` promises no command of its own: whether install
//! rewrites or refuses such a file depends on that marker, which the plan reports.

use std::io::{self, BufRead, Write};

use agentlemancer_core::domain::scrub_title_text;
use agentlemancer_core::ports::{HarnessAdapter, PlannedWrite};

use crate::terminal::scrub_path_prose;

/// What one run of the command did.
///
/// Reported to the user and returned so the caller can pick an exit code — and matched
/// exhaustively, so a new outcome must be given both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The Integration was already installed exactly as this agentlemancer writes it. Nothing was
    /// written.
    AlreadyInstalled,
    /// The plan was applied.
    Applied,
    /// The user declined at the prompt. Nothing was written.
    Cancelled,
    /// The Integration was removed, or was not there to begin with (uninstall is idempotent).
    Removed,
}

/// Asks the user a yes/no question.
///
/// A trait so the flow can be exercised without a terminal: the whole point of this command is
/// that it does not write until somebody agrees, and a test must be able to say "no".
pub trait Confirm {
    /// Asks `question` and reports whether the user agreed.
    ///
    /// # Errors
    ///
    /// The OS error when the question could not be asked or the answer could not be read.
    /// Treated as "no" by the caller: an install that cannot ask must not proceed.
    fn ask(&mut self, question: &str) -> io::Result<bool>;
}

/// Asks on the terminal, reading one line from stdin.
///
/// Only a leading `y` or `Y` agrees. A bare newline, `n`, end-of-input (a closed stdin, i.e. a
/// non-interactive run with no `--yes`), and anything else all decline — the default answer to
/// "may I write into your config?" is no.
#[derive(Debug, Default)]
pub struct AskOnTerminal;

impl Confirm for AskOnTerminal {
    fn ask(&mut self, question: &str) -> io::Result<bool> {
        let mut out = crate::terminal::stdout();
        write!(out, "{question} [y/N] ")?;
        out.flush()?;

        let mut answer = String::new();
        if io::stdin().lock().read_line(&mut answer)? == 0 {
            // End of input: nobody is there to answer.
            writeln!(out)?;
            return Ok(false);
        }
        Ok(matches!(answer.trim(), "y" | "Y"))
    }
}

/// Agrees without asking — `--yes`.
#[derive(Debug, Default)]
pub struct AlreadyAnswered;

impl Confirm for AlreadyAnswered {
    fn ask(&mut self, question: &str) -> io::Result<bool> {
        // Still printed: the user asked not to be *prompted*, not to be kept in the dark about
        // what is happening in their config.
        writeln!(crate::terminal::stdout(), "{question} [y/N] y (--yes)")?;
        Ok(true)
    }
}

/// Plans the install, prints it whole, asks, and applies.
///
/// # Errors
///
/// `IntegrationError` from the adapter — every terminal variant of which means the user's config
/// is byte-for-byte unchanged — or an I/O error from printing or prompting. Nothing is written
/// before the confirmation.
pub fn install(
    adapter: &dyn HarnessAdapter,
    out: &mut dyn Write,
    confirm: &mut dyn Confirm,
) -> anyhow::Result<Outcome> {
    let harness = adapter.harness().wire_name();
    let plan = adapter.plan_integration_install()?;
    install_planned(harness, &plan.writes, out, confirm, || {
        adapter.apply_integration(&plan)?;
        Ok(())
    })
}

/// Asks, then removes exactly what install wrote.
///
/// # Errors
///
/// `IntegrationError` from the adapter — nothing is written on a terminal one, so a partial
/// uninstall is never left behind — or an I/O error from printing or prompting.
pub fn uninstall(
    adapter: &dyn HarnessAdapter,
    out: &mut dyn Write,
    confirm: &mut dyn Confirm,
) -> anyhow::Result<Outcome> {
    let harness = adapter.harness().wire_name();
    writeln!(
        out,
        "Uninstalling removes exactly what `agentlemancer integration install {harness}` wrote, and \
         nothing else: every entry agentlemancer recognizes as its own, and no content of yours or of \
         any other tool. A config holding no agentlemancer entry is not rewritten at all."
    )?;

    if !confirm.ask(&format!("Remove the {harness} Integration?"))? {
        writeln!(out, "Cancelled. Nothing was written.")?;
        return Ok(Outcome::Cancelled);
    }

    adapter.uninstall_integration()?;
    // Swallowed for the same reason as install's confirmation line: the removal has happened,
    // so the exit code must not claim otherwise because stdout would not take a sentence.
    let _ = writeln!(
        out,
        "Removed the {harness} Integration. Sessions already running keep their old hooks until \
         they restart."
    );
    Ok(Outcome::Removed)
}

/// Runs the common install flow for the `WezTerm` bridge's independent one-file plan.
///
/// `on_niri` is whether `NIRI_SOCKET` was set and non-empty in the installing environment — passed
/// in, never read here, so a test says which world it means. It changes only the printed
/// instructions, never the plan or the file (`ADR-0038` C4). A fresh install's focus token comes
/// from `/dev/urandom`, the source a Spell's boundary nonce is drawn from (`ADR-0025`'s 2026-12-03
/// amendment).
pub fn install_bridge(
    bridge: &agentlemancer_system::bridge::BridgeIntegration,
    on_niri: bool,
    out: &mut dyn Write,
    confirm: &mut dyn Confirm,
) -> anyhow::Result<Outcome> {
    let plan = bridge
        .plan_install(&mut agentlemancer_system::spell::Urandom)
        .map_err(|error| reject_bridge(&error))?;
    let outcome = install_planned("wezterm", &plan.writes, out, confirm, || {
        bridge.apply(&plan).map_err(|error| reject_bridge(&error))
    })?;
    // Only an applied install prints the user-facing load instructions: the plan's `dofile`/`apply`
    // lines, on niri their niri form, and the latency-bound hint. A declined, cancelled, or
    // already-installed run offers nothing the user did not accept (D9).
    if outcome == Outcome::Applied {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Add these two lines to your .wezterm.lua, then reload:\n  {}\n  {}",
            plan.dofile_line, plan.apply_line
        );
        if on_niri {
            let _ = writeln!(out, "{}", niri_instructions());
        }
        let _ = writeln!(out, "{}", plan.interval_hint);
    }
    Ok(outcome)
}

/// The niri form of the second line and the helper call for a config that already has its own
/// `format-window-title` handler (`ADR-0038` C1): either marks the window titles a Jump's niri
/// raise looks for.
fn niri_instructions() -> String {
    format!(
        "On niri, use this as the second line instead, so a Jump can raise another window:\n  \
         {}\nor, if your config already registers its own format-window-title handler (WezTerm \
         runs only the first one), keep the second line as it is and end that handler with:\n  {}",
        agentlemancer_system::bridge::NIRI_APPLY_LINE,
        agentlemancer_system::bridge::WINDOW_TITLE_CALL
    )
}

/// Shared plan/show/confirm/apply sequence for Harness and host-terminal Integrations.
fn install_planned(
    target: &str,
    writes: &[PlannedWrite],
    out: &mut dyn Write,
    confirm: &mut dyn Confirm,
    apply: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<Outcome> {
    if writes.is_empty() {
        writeln!(
            out,
            "The {target} Integration is already installed exactly as this agentlemancer writes it. \
             Nothing to do."
        )?;
        return Ok(Outcome::AlreadyInstalled);
    }

    show(writes, out)?;
    if !confirm.ask(&format!(
        "Install the {target} Integration ({})?",
        files(writes)
    ))? {
        writeln!(out, "Cancelled. Nothing was written.")?;
        return Ok(Outcome::Cancelled);
    }

    apply()?;
    // The write has happened; an unprintable courtesy must not turn success into a failure.
    let _ = writeln!(out, "Installed the {target} Integration.");
    Ok(Outcome::Applied)
}

/// Confirms and removes only the marked `WezTerm` bridge module.
///
/// Uninstall shows less and says so, exactly like the harness uninstalls: `bridge::BridgeIntegration`
/// has no uninstall plan, only a marker-only removal of the one file install wrote (`D9`). The
/// confirmation names that guarantee in prose; nothing is removed before it is given.
pub fn uninstall_bridge(
    bridge: &agentlemancer_system::bridge::BridgeIntegration,
    out: &mut dyn Write,
    confirm: &mut dyn Confirm,
) -> anyhow::Result<Outcome> {
    writeln!(
        out,
        "Uninstalling removes exactly the one file `agentlemancer integration install wezterm` wrote \
         and nothing else: the bridge module at {}. No line of your .wezterm.lua is touched.",
        scrub_path_prose(&bridge.module_path())
    )?;

    if !confirm.ask("Remove the wezterm Integration?")? {
        writeln!(out, "Cancelled. Nothing was written.")?;
        return Ok(Outcome::Cancelled);
    }

    bridge.uninstall().map_err(|error| reject_bridge(&error))?;
    // Swallowed for the same reason as install's courtesy lines: the removal has happened, so the
    // exit code must not claim otherwise because stdout would not take a sentence.
    let _ = writeln!(out, "Removed the wezterm Integration.");
    Ok(Outcome::Removed)
}

/// Maps a [`agentlemancer_system::bridge::BridgeError`] to an [`anyhow::Error`] whose prose has crossed
/// the one central scrub.
///
/// The bridge's typed refusals carry the destination path in their `Display` (`ForeignEntry`,
/// `PlanStale`, `Io`), and that path is another program's bytes: a valid-UTF-8 path holding a raw
/// `ESC` or bidi-format character must never reach stdout or stderr through a refusal (`D10`). The
/// one escaper the Lua literal uses is for Lua source; prose goes through `scrub_title_text`, the
/// same boundary every other program's bytes already cross.
fn reject_bridge(error: &agentlemancer_system::bridge::BridgeError) -> anyhow::Error {
    let message = error.to_string();
    let scrubbed =
        scrub_title_text(&message).unwrap_or_else(|| "an unprintable bridge error".to_owned());
    anyhow::anyhow!(scrubbed)
}

/// Prints every planned write whole — the step that makes the confirmation meaningful.
///
/// # Errors
///
/// The I/O error from writing to `out`.
fn show(writes: &[PlannedWrite], out: &mut dyn Write) -> io::Result<()> {
    writeln!(
        out,
        "This would {}, and nothing else. Nothing has been written yet.\n",
        files(writes)
    )?;
    for write in writes {
        show_one(write, out)?;
    }
    Ok(())
}

/// One planned write: where it goes, what is there now, and what would replace it.
///
/// The path is rendered through [`scrub_path_prose`], never `Path::display()` raw: an
/// otherwise valid plan's destination may hold another program's bytes (a hostile config
/// directory name), and the shown plan is prose (`D10`).
fn show_one(write: &PlannedWrite, out: &mut dyn Write) -> io::Result<()> {
    writeln!(out, "--- {} ---", scrub_path_prose(&write.path))?;
    match &write.before {
        Some(before) => {
            writeln!(out, "current content:")?;
            write_block(before, out)?;
        }
        None => writeln!(out, "this file does not exist yet.")?,
    }
    writeln!(out, "new content:")?;
    write_block(&write.after, out)?;
    writeln!(out)
}

/// A file's content, indented so it cannot be mistaken for agentlemancer's own prose, and terminated
/// even when the content is not.
fn write_block(content: &str, out: &mut dyn Write) -> io::Result<()> {
    if content.is_empty() {
        return writeln!(out, "  (empty)");
    }
    let encoded_bytes = {
        let mut terminal = crate::terminal::TerminalWriter::new(&mut *out);
        for line in content.split_terminator('\n') {
            writeln!(terminal, "  {line}")?;
        }
        terminal.take_encoded_bytes()
    };
    if encoded_bytes > 0 {
        writeln!(
            out,
            "  warning: {encoded_bytes} bytes were rendered inert; this preview is not the file's bytes."
        )?;
    }
    Ok(())
}

/// "write 1 file" / "write 3 files", for a prompt that says how much is at stake.
fn files(writes: &[PlannedWrite]) -> String {
    match writes.len() {
        1 => "write 1 file".to_owned(),
        other => format!("write {other} files"),
    }
}

#[cfg(test)]
mod tests {
    use super::{AlreadyAnswered, Confirm, Outcome, install, uninstall, write_block};
    use crate::test_doubles::{PlanAnswer, StubAdapter};
    use agentlemancer_core::domain::HarnessKind;
    use agentlemancer_core::ports::PlannedWrite;
    use std::io;
    use std::path::PathBuf;

    /// A confirmation that always answers the same way, and records what it was asked.
    struct Answer {
        agree: bool,
        asked: Vec<String>,
    }

    impl Answer {
        fn saying(agree: bool) -> Self {
            Self {
                agree,
                asked: Vec::new(),
            }
        }
    }

    impl Confirm for Answer {
        fn ask(&mut self, question: &str) -> io::Result<bool> {
            self.asked.push(question.to_owned());
            Ok(self.agree)
        }
    }

    fn adapter(plan: PlanAnswer) -> StubAdapter {
        StubAdapter::new(HarnessKind::ClaudeCode).with_plan(plan)
    }

    #[test]
    fn hostile_preview_bytes_are_visible_inert_and_counted_as_utf8_bytes() {
        let hostile = "raw \u{1b} and \u{1b}]0;pwned\u{7} \u{202e}";
        let mut output = Vec::new();

        if let Err(error) = write_block(hostile, &mut output) {
            panic!("the in-memory preview must write, got {error:?}");
        }
        let output = String::from_utf8_lossy(&output);

        assert!(
            !output.contains('\u{1b}'),
            "an active ESC survived: {output:?}"
        );
        assert!(
            output.contains("<U+001B>"),
            "the encoding must stay visible: {output:?}"
        );
        assert!(
            output.contains("warning: 6 bytes were rendered inert"),
            "two ESC bytes, BEL, and three UTF-8 bytes for U+202E must be counted: {output:?}"
        );
    }

    #[test]
    fn tab_indentation_survives_an_integration_preview() {
        let mut output = Vec::new();
        if let Err(error) = write_block("\tindented", &mut output) {
            panic!("the in-memory preview must write, got {error:?}");
        }
        assert!(
            String::from_utf8_lossy(&output).contains("  \tindented"),
            "the value-policy and writer-policy tab carve-out is literal"
        );
    }

    fn one_write() -> PlanAnswer {
        PlanAnswer::Writes(vec![PlannedWrite {
            path: PathBuf::from("/home/u/.claude/settings.json"),
            before: Some("{\n  \"theme\": \"dark\"\n}\n".to_owned()),
            after: "{\n  \"hooks\": {},\n  \"theme\": \"dark\"\n}\n".to_owned(),
        }])
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    #[test]
    fn the_plan_is_printed_whole_before_anything_is_written() {
        let adapter = adapter(one_write());
        let mut out = Vec::new();
        let mut confirm = Answer::saying(false);

        let outcome = install(&adapter, &mut out, &mut confirm);

        let printed = text(&out);
        assert!(
            printed.contains("/home/u/.claude/settings.json"),
            "{printed}"
        );
        assert!(
            printed.contains("\"theme\": \"dark\""),
            "current content: {printed}"
        );
        assert!(printed.contains("\"hooks\": {}"), "new content: {printed}");
        assert!(
            printed.contains("Nothing has been written yet"),
            "{printed}"
        );
        assert_eq!(
            outcome.ok(),
            Some(Outcome::Cancelled),
            "declining must not write"
        );
        assert_eq!(adapter.applied(), 0, "nothing may be applied on a `no`");
        assert_eq!(confirm.asked.len(), 1, "asked exactly once");
    }

    #[test]
    fn agreeing_applies_the_plan_that_was_shown() {
        let adapter = adapter(one_write());
        let mut out = Vec::new();
        let mut confirm = Answer::saying(true);

        assert_eq!(
            install(&adapter, &mut out, &mut confirm).ok(),
            Some(Outcome::Applied)
        );
        assert_eq!(adapter.applied(), 1);
    }

    #[test]
    fn an_already_installed_integration_writes_nothing_and_asks_nothing() {
        // Idempotence: re-installing over a config that already says what agentlemancer would say
        // reports it and stops, rather than prompting for a rewrite of identical bytes.
        let adapter = adapter(PlanAnswer::AlreadyInstalled);
        let mut out = Vec::new();
        let mut confirm = Answer::saying(true);

        let outcome = install(&adapter, &mut out, &mut confirm);

        assert_eq!(outcome.ok(), Some(Outcome::AlreadyInstalled));
        assert!(text(&out).contains("already installed"), "{}", text(&out));
        assert!(confirm.asked.is_empty(), "nothing to confirm");
        assert_eq!(adapter.applied(), 0);
    }

    #[test]
    fn an_unrecognized_config_aborts_before_the_prompt() {
        let adapter = adapter(PlanAnswer::Refuses {
            path: PathBuf::from("/home/u/.claude/settings.json"),
            expected: "hooks to be an object".to_owned(),
            found: "an array".to_owned(),
        });
        let mut out = Vec::new();
        let mut confirm = Answer::saying(true);

        let error = match install(&adapter, &mut out, &mut confirm) {
            Ok(outcome) => panic!("an unrecognized config must abort, got {outcome:?}"),
            Err(error) => error.to_string(),
        };

        assert!(error.contains("settings.json"), "position: {error}");
        assert!(error.contains("hooks to be an object"), "expected: {error}");
        assert!(error.contains("an array"), "found: {error}");
        assert!(error.contains("nothing was written"), "{error}");
        assert!(
            confirm.asked.is_empty(),
            "the user is never asked about a config we refused"
        );
    }

    #[test]
    fn uninstall_asks_first_and_says_what_it_will_and_will_not_touch() {
        let adapter = adapter(one_write());
        let mut out = Vec::new();
        let mut confirm = Answer::saying(false);

        assert_eq!(
            uninstall(&adapter, &mut out, &mut confirm).ok(),
            Some(Outcome::Cancelled)
        );
        assert_eq!(adapter.removed(), 0);
        let printed = text(&out);
        assert!(printed.contains("nothing else"), "{printed}");
        assert!(printed.contains("Nothing was written"), "{printed}");
    }

    #[test]
    fn agreeing_to_uninstall_removes_exactly_what_install_wrote() {
        let adapter = adapter(one_write());
        let mut out = Vec::new();
        let mut confirm = Answer::saying(true);

        assert_eq!(
            uninstall(&adapter, &mut out, &mut confirm).ok(),
            Some(Outcome::Removed)
        );
        assert_eq!(adapter.removed(), 1);
    }

    #[test]
    fn yes_answers_in_advance_but_still_prints_the_plan() {
        let adapter = adapter(one_write());
        let mut out = Vec::new();
        let mut confirm = AlreadyAnswered;

        assert_eq!(
            install(&adapter, &mut out, &mut confirm).ok(),
            Some(Outcome::Applied)
        );
        assert!(
            text(&out).contains("\"hooks\": {}"),
            "non-interactive must not mean invisible: {}",
            text(&out)
        );
    }

    /// `gentle integration install wezterm` against the real bridge in a temp config dir: the printed
    /// instructions with and without `NIRI_SOCKET` at install time (`ADR-0038` C4). The plan and
    /// the file are the same either way; only the words after the two lines differ.
    mod wezterm_bridge {
        use super::super::{AlreadyAnswered, Outcome, install_bridge};
        use agentlemancer_system::bridge::{
            BridgeIntegration, NIRI_APPLY_LINE, WINDOW_TITLE_CALL, is_current_module,
        };
        use tempfile::TempDir;

        /// One fresh install's printed text; the module it wrote is this build's rendering for its
        /// token, written the same way with or without niri.
        fn install_printing(on_niri: bool) -> String {
            let dir = match TempDir::new() {
                Ok(dir) => dir,
                Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
            };
            let bridge = BridgeIntegration::new(dir.path().join("config"));
            let plan = match bridge.plan_install(&mut agentlemancer_system::spell::Urandom) {
                Ok(plan) => plan,
                Err(error) => panic!("a fresh temp config must plan, got {error:?}"),
            };
            assert_eq!(
                plan.apply_line,
                "agentlemancer_bridge.apply_to_config(config)"
            );
            let mut out = Vec::new();
            let outcome = install_bridge(&bridge, on_niri, &mut out, &mut AlreadyAnswered);
            assert_eq!(outcome.ok(), Some(Outcome::Applied));
            let module = match std::fs::read(bridge.module_path()) {
                Ok(module) => module,
                Err(error) => panic!("install must have written the module, got {error:?}"),
            };
            assert!(
                is_current_module(&module),
                "the written module is this build's whether or not NIRI_SOCKET is set"
            );
            String::from_utf8_lossy(&out).into_owned()
        }

        /// The printed text from the two lines' heading to the end.
        fn instructions(printed: &str) -> &str {
            match printed.find("Add these two lines") {
                Some(start) => &printed[start..],
                None => panic!("no load instructions in:\n{printed}"),
            }
        }

        #[test]
        fn without_niri_the_instructions_are_the_two_lines_and_the_hint_only() {
            let printed = install_printing(false);
            let words = instructions(&printed);
            assert!(
                words.contains("  agentlemancer_bridge.apply_to_config(config)\n"),
                "{words}"
            );
            assert!(!words.contains("niri"), "{words}");
            assert!(!words.contains(NIRI_APPLY_LINE), "{words}");
            assert!(!words.contains("window_title"), "{words}");
            assert!(words.contains("status_update_interval"), "{words}");
        }

        #[test]
        fn on_niri_the_instructions_add_the_niri_line_and_the_helper_after_the_two_lines() {
            let printed = install_printing(true);
            let words = instructions(&printed);
            assert!(
                words.contains("  agentlemancer_bridge.apply_to_config(config)\n"),
                "the two lines are unchanged: {words}"
            );
            let expected = format!(
                "  agentlemancer_bridge.apply_to_config(config)\n\
                 On niri, use this as the second line instead, so a Jump can raise another \
                 window:\n  {NIRI_APPLY_LINE}\n\
                 or, if your config already registers its own format-window-title handler \
                 (WezTerm runs only the first one), keep the second line as it is and end that \
                 handler with:\n  {WINDOW_TITLE_CALL}\n"
            );
            assert!(words.contains(&expected), "{words}");
            assert!(
                words.find(WINDOW_TITLE_CALL) < words.find("status_update_interval"),
                "the interval hint still closes the instructions: {words}"
            );
        }
    }

    /// `gentle integration install claude-code` against the **real** `ClaudeCode` adapter, not
    /// `StubAdapter` — ADR-0006's three new hooks, and the questionnaire matcher specifically,
    /// are `agentlemancer-agents`' contract; what belongs here is that this CLI layer shows them to
    /// the user exactly, and refuses drift the same way `agentlemancer-agents`' own tests already
    /// pin at the adapter level (`crates/agentlemancer-agents/tests/claude_code.rs`,
    /// `an_agentlemancer_pre_tool_use_entry_under_the_wrong_matcher_aborts_untouched`).
    mod claude_code_cli {
        use super::super::{Confirm, Outcome, install};
        use agentlemancer_agents::claude_code::ClaudeCode;
        use agentlemancer_core::domain::HarnessKind;
        use serde_json::Value;
        use std::io;
        use std::path::PathBuf;
        use tempfile::TempDir;

        /// Never agrees — every test here is about what gets *shown* and *refused*, not what
        /// gets written, so nothing needs to actually land on disk.
        struct Declines;

        impl Confirm for Declines {
            fn ask(&mut self, _question: &str) -> io::Result<bool> {
                Ok(false)
            }
        }

        fn temp() -> TempDir {
            match TempDir::new() {
                Ok(dir) => dir,
                Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
            }
        }

        fn claude_home(dir: &TempDir) -> PathBuf {
            dir.path().join("claude")
        }

        fn agentlemancer_bin(dir: &TempDir) -> PathBuf {
            dir.path().join("bin/agentlemancer")
        }

        fn events_root(dir: &TempDir) -> PathBuf {
            dir.path().join("data/events")
        }

        fn adapter(dir: &TempDir) -> ClaudeCode {
            ClaudeCode::new(claude_home(dir), agentlemancer_bin(dir), events_root(dir))
        }

        /// The command line this fixture's Integration installs, built through the crate's own
        /// one-way-door owner (`agentlemancer_agents::hook::command_line`) so the expectation cannot
        /// drift from what `ClaudeCode` itself writes.
        fn hook_command(dir: &TempDir) -> String {
            match agentlemancer_agents::hook::command_line(
                &agentlemancer_bin(dir),
                HarnessKind::ClaudeCode,
                &events_root(dir),
            ) {
                Some(command) => command,
                None => panic!("a UTF-8 temp path must build a hook command line"),
            }
        }

        fn json_string(raw: &str) -> String {
            Value::String(raw.to_owned()).to_string()
        }

        fn text(bytes: &[u8]) -> String {
            String::from_utf8_lossy(bytes).into_owned()
        }

        #[test]
        fn a_fresh_install_shows_every_adr_0006_hook_and_the_questionnaire_matcher_verbatim() {
            let dir = temp();
            let adapter = adapter(&dir);
            let mut out = Vec::new();
            let mut confirm = Declines;

            let outcome = install(&adapter, &mut out, &mut confirm);

            let printed = text(&out);
            assert_eq!(
                outcome.ok(),
                Some(Outcome::Cancelled),
                "declining must not write: {printed}"
            );
            for hook in ["\"PostToolUse\"", "\"PreToolUse\"", "\"PermissionRequest\""] {
                assert!(
                    printed.contains(hook),
                    "the new content must show {hook} by name, not summarize it: {printed}"
                );
            }
            assert!(
                printed.contains("\"matcher\": \"AskUserQuestion\""),
                "the questionnaire narrowing must be shown exactly as it will be written, on \
                 the PreToolUse group and worded precisely, not paraphrased: {printed}"
            );
            assert!(
                printed.contains("Nothing has been written yet"),
                "{printed}"
            );
            assert!(
                printed.contains(&hook_command(&dir)),
                "the exact command line agentlemancer would install must be shown, not a placeholder: \
                 {printed}"
            );
        }

        #[test]
        fn a_pre_tool_use_entry_under_the_wrong_matcher_is_refused_never_migrated() {
            // ADR-0006: an agentlemancer `PreToolUse` entry found under a matcher group whose matcher
            // is absent or different is a refusal naming the remedy (uninstall, then install) —
            // plan finds it, so `plan → show → apply` never reaches a second, silent re-plan
            // step, and this CLI layer must surface exactly that error rather than swallowing it
            // or attempting a fix of its own.
            let dir = temp();
            if let Err(error) = std::fs::create_dir_all(claude_home(&dir)) {
                panic!("creating the fixture home must succeed, got {error:?}");
            }
            let command = hook_command(&dir);
            let original = format!(
                "{{\"hooks\":{{\"PreToolUse\":[{{\"matcher\":\"Bash\",\"hooks\":[\
                 {{\"type\":\"command\",\"command\":{}}}]}}]}}}}",
                json_string(&command)
            );
            if let Err(error) = std::fs::write(claude_home(&dir).join("settings.json"), &original) {
                panic!("writing the fixture settings file must succeed, got {error:?}");
            }
            let adapter = adapter(&dir);
            let mut out = Vec::new();
            let mut confirm = Declines;

            let error = match install(&adapter, &mut out, &mut confirm) {
                Ok(outcome) => panic!("a wrong-matcher entry must abort install, got {outcome:?}"),
                Err(error) => error.to_string(),
            };

            assert!(
                error.contains("AskUserQuestion"),
                "the refusal must name the matcher agentlemancer actually requires: {error}"
            );
            assert!(
                error.contains("uninstall"),
                "the refusal must name its remedy, never a re-plan: {error}"
            );
            assert!(error.contains("nothing was written"), "{error}");
            assert_eq!(
                text(&out),
                "",
                "an aborted plan prints nothing — there is no plan to show"
            );
            match std::fs::read_to_string(claude_home(&dir).join("settings.json")) {
                Ok(after) => assert_eq!(
                    after, original,
                    "the config must be byte-for-byte unchanged, never migrated"
                ),
                Err(error) => panic!("re-reading the fixture must succeed, got {error:?}"),
            }
        }
    }
}
