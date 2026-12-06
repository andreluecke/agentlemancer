//! Terminal-writer boundary and its source-level accidental-bypass detector.

use std::io::{self, Write};
use std::path::Path;

use agentlemancer_core::domain::{PaneId, is_title_text, scrub_title_text};

/// A writer that applies the terminal writer policy and counts encoded UTF-8 bytes.
///
/// The writer policy encodes characters rejected by `agentlemancer_core::domain::is_title_text`,
/// except tab and newline. Tab is inert structure and newline is preserved because `writeln!`
/// sends agentlemancer-authored line endings through this wrapper. Foreign values in one-line prose
/// must separately be minted with `InertText::from_untrusted`, whose value policy encodes newline.
///
pub(crate) struct TerminalWriter<W> {
    inner: W,
    encoded_bytes: usize,
    pending: Vec<u8>,
    pending_offset: usize,
    incomplete_utf8: Vec<u8>,
}

impl<W> TerminalWriter<W> {
    /// Wraps a writer at a terminal-facing boundary; it cannot make a non-terminal sink terminal.
    pub(crate) const fn new(inner: W) -> Self {
        Self {
            inner,
            encoded_bytes: 0,
            pending: Vec::new(),
            pending_offset: 0,
            incomplete_utf8: Vec::new(),
        }
    }

    /// Returns and clears the number of untrusted UTF-8 bytes encoded since the previous take.
    pub(crate) fn take_encoded_bytes(&mut self) -> usize {
        std::mem::take(&mut self.encoded_bytes)
    }

    /// Returns the wrapped sink; it cannot recover bytes already replaced by the writer policy.
    #[cfg(test)]
    pub(crate) fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for TerminalWriter<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        while self.pending_offset < self.pending.len() {
            match self.inner.write(&self.pending[self.pending_offset..])? {
                0 => return Ok(0),
                written => self.pending_offset += written,
            }
        }
        self.pending.clear();
        self.pending_offset = 0;

        let mut input = Vec::with_capacity(self.incomplete_utf8.len() + buffer.len());
        input.extend_from_slice(&self.incomplete_utf8);
        input.extend_from_slice(buffer);

        let mut rendered = Vec::with_capacity(input.len());
        let mut encoded_bytes = 0usize;
        let mut offset = 0;
        let incomplete_at = loop {
            match std::str::from_utf8(&input[offset..]) {
                Ok(text) => {
                    for ch in text.chars() {
                        if !is_title_text(ch) && ch != '\t' && ch != '\n' {
                            rendered
                                .extend_from_slice(format!("<U+{:04X}>", u32::from(ch)).as_bytes());
                            encoded_bytes = encoded_bytes.saturating_add(ch.len_utf8());
                        } else {
                            let mut bytes = [0; 4];
                            rendered.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
                        }
                    }
                    break input.len();
                }
                Err(error) => {
                    let valid_end = offset + error.valid_up_to();
                    let valid = &input[offset..valid_end];
                    // SAFETY is not needed: `valid_up_to` defines a valid UTF-8 prefix.
                    if let Ok(text) = std::str::from_utf8(valid) {
                        for ch in text.chars() {
                            if !is_title_text(ch) && ch != '\t' && ch != '\n' {
                                rendered.extend_from_slice(
                                    format!("<U+{:04X}>", u32::from(ch)).as_bytes(),
                                );
                                encoded_bytes = encoded_bytes.saturating_add(ch.len_utf8());
                            } else {
                                let mut bytes = [0; 4];
                                rendered.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
                            }
                        }
                    }
                    offset = valid_end;
                    let Some(invalid_len) = error.error_len() else {
                        break offset;
                    };
                    rendered.extend_from_slice(&input[offset..offset + invalid_len]);
                    offset += invalid_len;
                }
            }
        };

        if rendered.is_empty() {
            self.incomplete_utf8.clear();
            self.incomplete_utf8
                .extend_from_slice(&input[incomplete_at..]);
            return Ok(buffer.len());
        }

        let written = self.inner.write(&rendered)?;
        if written == 0 {
            return Ok(0);
        }
        self.encoded_bytes = self.encoded_bytes.saturating_add(encoded_bytes);
        self.incomplete_utf8.clear();
        self.incomplete_utf8
            .extend_from_slice(&input[incomplete_at..]);
        if written < rendered.len() {
            self.pending.extend_from_slice(&rendered);
            self.pending_offset = written;
        }
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.incomplete_utf8.is_empty() {
            self.pending.extend_from_slice(&self.incomplete_utf8);
            self.incomplete_utf8.clear();
        }
        while self.pending_offset < self.pending.len() {
            let written = self.inner.write(&self.pending[self.pending_offset..])?;
            if written == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "failed to finish an inert terminal encoding",
                ));
            }
            self.pending_offset += written;
        }
        self.pending.clear();
        self.pending_offset = 0;
        self.inner.flush()
    }
}

/// Obtains stdout behind the writer-policy type.
pub(crate) fn stdout() -> TerminalWriter<io::Stdout> {
    TerminalWriter::new(io::stdout())
}

/// Obtains stderr behind the writer-policy type.
pub(crate) fn stderr() -> TerminalWriter<io::Stderr> {
    TerminalWriter::new(io::stderr())
}

/// Whether stderr is a terminal — asked here, the module that owns the stream, so the cockpit's
/// exit can decide whether to hold the pane open on its message (`crate::hold`).
pub(crate) fn stderr_is_terminal() -> bool {
    io::IsTerminal::is_terminal(&io::stderr())
}

/// A path rendered into terminal-facing prose: the one central scrub (`scrub_title_text`)
/// applied to its lossy spelling, control and bidi-format characters removed, so a hostile config
/// directory, a planted file name or any other program's bytes can never speak escape sequences
/// to the reader (`D10`). Never `Path::display()` raw.
pub(crate) fn scrub_path_prose(path: &Path) -> String {
    scrub_title_text(&path.to_string_lossy()).unwrap_or_else(|| "(unprintable path)".to_owned())
}

/// Writes the bridge's focus request for `pane` (`ADR-0036`), carrying the installed module's
/// `token` (`ADR-0025`'s 2026-12-03 amendment), to `out` and flushes it.
///
/// The one escape agentlemancer authors past the writer policy: it is agentlemancer's own bytes,
/// built by `agentlemancer_system::bridge::focus_request_escape` from a `FocusToken` and a
/// [`PaneId`] alone — `ESC` and `BEL` around printable ASCII — so no foreign text can ride on it,
/// and it is flushed whole so it never straddles a frame.
///
/// # Errors
///
/// The I/O error from writing or flushing `out`.
pub(crate) fn write_window_raise(
    out: &mut impl Write,
    token: &agentlemancer_system::bridge::FocusToken,
    pane: PaneId,
) -> io::Result<()> {
    out.write_all(agentlemancer_system::bridge::focus_request_escape(token, pane).as_bytes())?;
    out.flush()
}

/// [`write_window_raise`] to agentlemancer's own terminal: the shell's `WindowRaise::Bridge`, called on
/// the UI thread while an action runs — after one frame was drawn and before the next — so the
/// escape never interleaves with a frame's bytes.
///
/// # Errors
///
/// The I/O error from writing or flushing stdout.
pub(crate) fn request_window_raise(
    token: &agentlemancer_system::bridge::FocusToken,
    pane: PaneId,
) -> io::Result<()> {
    write_window_raise(&mut io::stdout().lock(), token, pane)
}

/// [`write_window_raise`] for a CLI verb (`gentle summon`, `ADR-0042`): to stdout when it is a
/// terminal, else to stderr when that is one — the invoking pane's own tty, whichever stream
/// still reaches it. `Ok(false)` when neither does (piped, or no tty): nothing was written, and
/// the caller says the window was not raised.
///
/// # Errors
///
/// The I/O error from writing or flushing the stream.
pub(crate) fn request_window_raise_from_cli(
    token: &agentlemancer_system::bridge::FocusToken,
    pane: PaneId,
) -> io::Result<bool> {
    if io::IsTerminal::is_terminal(&io::stdout()) {
        write_window_raise(&mut io::stdout().lock(), token, pane)?;
        Ok(true)
    } else if io::IsTerminal::is_terminal(&io::stderr()) {
        write_window_raise(&mut io::stderr().lock(), token, pane)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Reports source lines using ordinary terminal spellings outside the wrapper module.
///
/// This is a spelling-based net for accidental bypasses, not path-aware enforcement: aliases can
/// evade it. `wrapper_module` exempts this module's legitimate stream construction points.
#[cfg(test)]
pub(crate) fn forbidden_terminal_sinks(source: &str, wrapper_module: bool) -> Vec<usize> {
    if wrapper_module {
        return Vec::new();
    }
    source
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let stream = line.contains("io::stdout()")
                || line.contains("io::stderr()")
                || line.contains("std::io::stdout()")
                || line.contains("std::io::stderr()");
            let macro_call = ["print!(", "println!(", "eprint!(", "eprintln!("]
                .iter()
                .any(|spelling| line.contains(spelling));
            (stream || macro_call).then_some(index + 1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::forbidden_terminal_sinks;
    use std::path::Path;

    #[test]
    fn source_boundary_detector_states_its_exact_reach() {
        assert_eq!(
            forbidden_terminal_sinks("let out = io::stdout();", false),
            vec![1]
        );
        assert_eq!(
            forbidden_terminal_sinks("println!(\"hello\");", false),
            vec![1]
        );
        assert!(
            forbidden_terminal_sinks("writeln!(out, \"hello\");", false).is_empty(),
            "expected an empty result"
        );
        assert!(
            forbidden_terminal_sinks("let out = io::stdout();", true).is_empty(),
            "expected an empty result"
        );

        // This spelling net does not resolve aliases. Catching this later is welcome; deleting
        // the row because it looks like a failing case would regress the detector's honest claim.
        let alias = "use std::io::{Write, stdout as terminal};\nlet out = terminal();";
        assert!(
            forbidden_terminal_sinks(alias, false).is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn binary_source_uses_only_the_terminal_wrapper() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        inspect_tree(&root, &mut offenders);
        assert!(
            offenders.is_empty(),
            "terminal source-boundary offenders:\n{}",
            offenders.join("\n")
        );
    }

    fn inspect_tree(path: &Path, offenders: &mut Vec<String>) {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) => panic!("cannot inspect {}: {error}", path.display()),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => panic!("cannot inspect an entry under {}: {error}", path.display()),
            };
            let path = entry.path();
            if path.is_dir() {
                inspect_tree(&path, offenders);
                continue;
            }
            if path.extension().and_then(|extension| extension.to_str()) != Some("rs") {
                continue;
            }
            let source = match std::fs::read_to_string(&path) {
                Ok(source) => source,
                Err(error) => panic!("cannot read {}: {error}", path.display()),
            };
            let wrapper_module =
                path.file_name().and_then(|name| name.to_str()) == Some("terminal.rs");
            for line in forbidden_terminal_sinks(&source, wrapper_module) {
                offenders.push(format!("{}:{line}", path.display()));
            }
        }
    }
}
