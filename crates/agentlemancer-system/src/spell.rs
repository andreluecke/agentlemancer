//! Filesystem discovery and process-group ownership for user-provided Spells.
//!
//! This module does not interpret output. It continuously drains both pipes and reports chunks
//! tagged by stream and generation to the pure core. A Spell receives no stdin in Arc 5a.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::io::{self, Read as _};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, Sender, TryRecvError},
};
use std::thread;
use std::time::{Duration, Instant};

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::Argv;
use agentlemancer_core::ports::CancelRequest;
use agentlemancer_core::spell::cast::SpellFileSummary;
use agentlemancer_core::spell::definition::ResultKey;
use agentlemancer_core::spell::result_file::{self, RESULT_FILE_MAX_BYTES, ResultProblem};
use agentlemancer_core::spell::steps::StepEnvironment;
use agentlemancer_core::spell::{
    CommittedSpell, DRAIN_GRACE_MILLIS, DiagnosticDetail, HEADER_READ_BYTES, HeaderReading,
    OutputCompleteness, SpellEntryKind, SpellEnvironment, SpellFolder, SpellHeader, SpellHistory,
    SpellName, SpellRefusal, SpellStream, SpellbookSnapshot, StreamDecoder, StreamDecoderRetention,
    TerminalCause, TranscriptLine, doctor_escape,
};

use crate::login_shell;

/// Fixed prefix of the private per-spawn boundary line.
pub const BOUNDARY_PREFIX: &str = "__AGENTLEMANCER_SPELL_BOUNDARY_";
/// Maximum retained, decoded output waiting between reader threads and one sidebar poll.
///
/// The queue drops its oldest complete lines when full. Each line costs its UTF-8 length plus one
/// framing byte, so an empty-line flood is bounded too. The dropped count is carried to the
/// transcript and rendered rather than hidden.
pub const OUTPUT_QUEUE_CAP_BYTES: usize = 64 * 1024;

/// One raw directory entry and the followed-metadata fact gathered for it.
///
/// Keeping the name as [`OsString`] lets discovery preserve entries that are not UTF-8. The kind
/// contains only filesystem observation; presentation and castability are decided by the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSpellEntry {
    /// Exact final path component returned by the directory iterator.
    pub file_name: OsString,
    /// Result of inspecting followed metadata and executable mode bits.
    pub kind: SpellEntryKind,
    /// The head of the file, read without running it: [`HeaderReading::NotRead`] unless the entry
    /// is an executable regular file (`ADR-0045`).
    pub header: HeaderReading,
}

/// `O_NONBLOCK` for the platforms this crate supports (module note: macOS and Linux). `std`
/// exposes no name for it and this crate forbids `unsafe` and takes no `libc`.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0o4000;

/// Opens `path` read-only for a header read, following symlinks, and only when what was opened is
/// a regular file.
///
/// The open is non-blocking, so a FIFO swapped in for the Spell between any metadata read and
/// this open cannot park the caller waiting for a writer; the handle's own metadata, not the
/// path's, then decides: anything but a regular file is refused with the handle dropped unread.
pub(crate) fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// `O_NOFOLLOW` for the platforms this crate supports (the arm and arm64 Linux ABIs differ from
/// the generic one).
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(
    not(target_os = "macos"),
    any(target_arch = "aarch64", target_arch = "arm")
))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(all(
    not(target_os = "macos"),
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const O_NOFOLLOW: i32 = 0o400_000;

/// `ELOOP`: what `O_NOFOLLOW` reports for a final symbolic link.
#[cfg(target_os = "macos")]
const ELOOP: i32 = 62;
#[cfg(not(target_os = "macos"))]
const ELOOP: i32 = 40;

/// Opens a `run` Step's result file read-only, never following a link (`O_NOFOLLOW |
/// O_NONBLOCK`), and only when what was opened is a regular file. A final link fails with
/// `ELOOP`; a non-regular file is `InvalidInput`. Discovery's `open_regular` is unchanged.
fn open_result_file(path: &Path) -> io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK | O_NOFOLLOW)
        .open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ))
    }
}

/// Reads the first [`HEADER_READ_BYTES`] bytes of the Spell at `path`, read-only, following
/// symlinks, through an opener that never blocks on a FIFO (`open_regular`); the Spell is never executed to
/// learn its header (`ADR-0045`).
#[must_use]
pub fn read_head(path: &Path) -> HeaderReading {
    let file = match open_regular(path) {
        Ok(file) => file,
        Err(error) => {
            return HeaderReading::Unreadable(DiagnosticDetail::from_untrusted(&error.to_string()));
        }
    };
    let mut bytes = Vec::with_capacity(HEADER_READ_BYTES + 1);
    if let Err(error) = file
        .take(HEADER_READ_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
    {
        return HeaderReading::Unreadable(DiagnosticDetail::from_untrusted(&error.to_string()));
    }
    let whole = bytes.len() <= HEADER_READ_BYTES;
    bytes.truncate(HEADER_READ_BYTES);
    HeaderReading::Bytes { bytes, whole }
}

/// Enumerates one spells directory while preserving raw names and filesystem failure.
///
/// Production passes [`FilesystemSpellDirectory`]. The port is explicit so discovery policy can
/// be acceptance-tested with names the host filesystem cannot represent.
pub trait SpellDirectory {
    /// Returns `None` only when the folder is absent, and one raw fact for every entry otherwise.
    ///
    /// # Errors
    ///
    /// Opening, reading, or inspecting the directory failed. The caller turns this into the
    /// Spellbook-level typed refusal rather than an empty list.
    fn entries(&mut self, folder: &Path) -> io::Result<Option<Vec<DiscoveredSpellEntry>>>;
}

/// Real flat-directory reader using followed metadata for each entry.
#[derive(Debug, Default)]
pub struct FilesystemSpellDirectory;

impl SpellDirectory for FilesystemSpellDirectory {
    fn entries(&mut self, folder: &Path) -> io::Result<Option<Vec<DiscoveredSpellEntry>>> {
        let directory = match std::fs::read_dir(folder) {
            Ok(directory) => directory,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut entries = Vec::new();
        for entry in directory {
            let entry = entry?;
            let file_name = entry.file_name();
            let Ok(file_type) = entry.file_type() else {
                entries.push(DiscoveredSpellEntry {
                    file_name,
                    kind: SpellEntryKind::Uninspectable,
                    header: HeaderReading::NotRead,
                });
                continue;
            };
            if file_type.is_dir() {
                continue;
            }
            let kind = match std::fs::metadata(entry.path()) {
                Ok(metadata) if !metadata.is_file() => SpellEntryKind::NotRegular,
                Ok(metadata) if metadata.permissions().mode() & 0o111 == 0 => {
                    SpellEntryKind::NotExecutable
                }
                Ok(_) => SpellEntryKind::Executable,
                Err(_) => SpellEntryKind::Uninspectable,
            };
            let header = if kind == SpellEntryKind::Executable {
                read_head(&entry.path())
            } else {
                HeaderReading::NotRead
            };
            entries.push(DiscoveredSpellEntry {
                file_name,
                kind,
                header,
            });
        }
        Ok(Some(entries))
    }
}

/// Composes an already-enumerated directory into a deterministic Spellbook snapshot.
///
/// This is the discovery composition seam: it sorts raw names before routing every entry through
/// the core classifier. [`discover`] gathers real filesystem facts and delegates here.
#[must_use]
pub fn snapshot_from_entries(
    folder: &Path,
    mut entries: Vec<DiscoveredSpellEntry>,
    words: Words,
) -> SpellbookSnapshot {
    entries.sort_by(|left, right| {
        left.file_name
            .as_encoded_bytes()
            .cmp(right.file_name.as_encoded_bytes())
    });
    SpellbookSnapshot::Present {
        folder: SpellFolder::from_untrusted(folder),
        entries: entries
            .into_iter()
            .map(|entry| {
                agentlemancer_core::spell::classify_entry(
                    folder,
                    entry.file_name,
                    entry.kind,
                    &entry.header,
                    words,
                )
            })
            .collect(),
    }
}

/// Lists a flat spells folder without collapsing absence, unreadability, or bad entries.
///
/// Every enumerated entry is delegated to [`snapshot_from_entries`]; none may disappear because
/// its raw name cannot be represented by the host's ordinary UTF-8 path APIs.
#[must_use]
pub fn discover(
    folder: &Path,
    words: Words,
    directory: &mut dyn SpellDirectory,
) -> SpellbookSnapshot {
    match directory.entries(folder) {
        Ok(None) => SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(folder),
        },
        Ok(Some(entries)) => snapshot_from_entries(folder, entries, words),
        Err(error) => SpellbookSnapshot::Refused(SpellRefusal::SpellbookUnreadable {
            folder: SpellFolder::from_untrusted(folder),
            detail: DiagnosticDetail::from_untrusted(&error.to_string()),
        }),
    }
}

/// Re-runs every castability gate immediately before spawning.
///
/// # Errors
///
/// A typed refusal naming the current finding; no process has been spawned.
pub fn revalidate(
    entry: &agentlemancer_core::spell::SpellEntry,
    _words: Words,
) -> Result<PathBuf, agentlemancer_core::spell::SpellRefusal> {
    let path = entry.id.as_path();
    let utf8 = path.to_str().is_some();
    let kind = match std::fs::metadata(path) {
        Ok(metadata) if !metadata.is_file() => SpellEntryKind::NotRegular,
        Ok(metadata) if metadata.permissions().mode() & 0o111 == 0 => SpellEntryKind::NotExecutable,
        Ok(_) => SpellEntryKind::Executable,
        Err(_) => SpellEntryKind::Uninspectable,
    };
    // A kind that can never be cast is refused before any read: reading a FIFO or a device the
    // path now names could block the caller.
    let header = if utf8 && kind == SpellEntryKind::Executable {
        read_head(path)
    } else {
        HeaderReading::NotRead
    };
    entry.revalidate(kind, utf8, &header)?;
    Ok(path.to_path_buf())
}

/// Applies the closed context edit to one child command while preserving unrelated operational
/// variables from the inherited environment.
pub fn apply_environment(command: &mut Command, environment: &SpellEnvironment) {
    for name in &environment.remove {
        command.env_remove(name);
    }
    command.envs(&environment.set);
}

/// The complete environment of one Step's process (a `run` child or the `wezterm cli` process that
/// opens a `pane` Step's pane): the cast's frozen `snapshot` with the Step's edit applied
/// (`ADR-0057`) — names under a removed prefix and removed names dropped, then the edit's
/// names set — then `PWD` for `cwd` and, for a `run`, the private `AGENTLEMANCER_OUTPUT` file.
/// Nothing ambient is added.
#[must_use]
pub fn step_environment(
    snapshot: &BTreeMap<OsString, OsString>,
    edit: &agentlemancer_core::spell::steps::StepEnvironment,
    cwd: &Path,
    output: Option<&Path>,
) -> Vec<(OsString, OsString)> {
    let mut vars = snapshot.clone();
    vars.retain(|name, _| {
        let text = name.to_string_lossy();
        !edit
            .remove_prefixes
            .iter()
            .any(|prefix| text.starts_with(prefix.as_str()))
    });
    for name in &edit.remove {
        vars.remove(std::ffi::OsStr::new(name));
    }
    for (name, value) in &edit.set {
        vars.insert(OsString::from(name), value.clone());
    }
    vars.insert(OsString::from("PWD"), cwd.as_os_str().to_owned());
    if let Some(output) = output {
        vars.insert(
            OsString::from("AGENTLEMANCER_OUTPUT"),
            output.as_os_str().to_owned(),
        );
    }
    vars.into_iter().collect()
}

/// Source of exactly 16 fresh random bytes per spawn.
pub trait EntropySource: Send {
    /// Fills one boundary nonce.
    ///
    /// # Errors
    ///
    /// Any failure means the cast fails closed before spawn.
    fn nonce(&mut self) -> io::Result<[u8; 16]>;
}

/// Production entropy source reading `/dev/urandom` with ordinary safe filesystem I/O.
#[derive(Debug, Default)]
pub struct Urandom;

impl EntropySource for Urandom {
    fn nonce(&mut self) -> io::Result<[u8; 16]> {
        let mut file = std::fs::File::open("/dev/urandom")?;
        let mut nonce = [0; 16];
        file.read_exact(&mut nonce)?;
        Ok(nonce)
    }
}

/// Encodes one nonce as the exact internal ASCII boundary consumed from both pipes.
#[must_use]
pub fn boundary(nonce: [u8; 16]) -> String {
    use std::fmt::Write as _;

    let mut line = String::from(BOUNDARY_PREFIX);
    for byte in nonce {
        let _ = write!(line, "{byte:02x}");
    }
    line
}

/// Complete owned request at the process boundary.
#[derive(Debug, Clone)]
pub struct SpawnSpell {
    /// Exact UTF-8 path revalidated immediately before this request was built.
    pub path: PathBuf,
    /// Safe display name retained independently of execution identity.
    pub name: SpellName,
    /// The spells directory used as the child's explicit working directory.
    pub spells_dir: PathBuf,
    /// Closed context environment edit.
    pub environment: SpellEnvironment,
    /// Operational environment inherited by the sidebar and preserved for the child.
    pub inherited: BTreeMap<OsString, OsString>,
    /// Run-owned generation used to reject abandoned readers' late bytes.
    pub generation: u64,
}

/// Production Cast request before the shell reserves a run generation.
#[derive(Debug, Clone)]
pub struct CastSpell {
    /// Exact UTF-8 path revalidated immediately before this request was built.
    pub path: PathBuf,
    /// Safe display name retained independently of execution identity.
    pub name: SpellName,
    /// The spells directory used as the child's explicit working directory.
    pub spells_dir: PathBuf,
    /// Closed context environment edit.
    pub environment: SpellEnvironment,
    /// Operational environment inherited by the sidebar and preserved for the child.
    pub inherited: BTreeMap<OsString, OsString>,
}

/// One decoded line observed by a continuously draining reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputLine {
    /// Run generation that owns the reader.
    pub generation: u64,
    /// Scrubbed, bounded content with its stream and startup attribution.
    pub line: TranscriptLine,
}

/// Non-blocking observation of a running Spell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellPoll {
    /// Every retained line available now, bounded together by [`OUTPUT_QUEUE_CAP_BYTES`].
    pub lines: Vec<OutputLine>,
    /// Complete queue-head lines dropped before this poll could observe them.
    pub dropped_lines: usize,
    /// Process-only terminal observation once the background supervisor has reaped the child and
    /// settled draining.
    pub terminal: Option<SpellTerminal>,
}

/// Non-draining observation of the bounded reader-side output queue.
///
/// These values describe the transport before [`RunningSpell::poll`] moves any lines out of it.
/// They exist so callers can verify that reader threads themselves remain bounded while the
/// sidebar is busy, rather than relying on poll-time truncation of an unbounded channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputQueueSnapshot {
    /// Total retained representation across complete queued lines and both decoders' partial
    /// lines.
    pub retained_bytes: usize,
    /// Post-decode, post-scrub bytes retained in unterminated partial lines.
    ///
    /// This is included in [`Self::retained_bytes`] and is bounded even when a child never writes
    /// a newline.
    pub retained_partial_bytes: usize,
    /// Partial decoded bytes plus incomplete UTF-8 remainders physically retained by both core
    /// decoders.
    ///
    /// This is bounded by `2 * (LINE_CAP_BYTES + 3)` and excludes no hidden raw line buffer.
    pub retained_decoder_bytes: usize,
    /// Complete lines currently retained for a future poll.
    pub retained_lines: usize,
    /// Complete queue-head lines already dropped by the reader-side bound.
    pub dropped_lines: usize,
}

/// Shared bounded decode-and-queue pipeline used by both [`RunningSpell`] reader threads.
///
/// The system side owns concurrency and queueing, but delegates incremental UTF-8 decoding,
/// scrubbing, boundary classification, and partial-line accounting to core `StreamDecoder`s.
/// Tests may feed deterministic chunks through [`Self::reader`]; that is an observation seam for
/// the exact production pipeline, not a second spawn path.
#[derive(Debug, Clone)]
pub struct SpellOutputTransport {
    shared: Arc<Mutex<SpellOutputTransportState>>,
}

/// One stream-specific producer handle for [`SpellOutputTransport`].
#[derive(Debug)]
pub struct SpellOutputReader {
    shared: Arc<Mutex<SpellOutputTransportState>>,
    stream: SpellStream,
}

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "EOF and boundary arrival are independent facts for each of two streams"
)]
struct SpellOutputTransportState {
    generation: u64,
    stdout: Option<StreamDecoder>,
    stderr: Option<StreamDecoder>,
    stdout_eof: bool,
    stderr_eof: bool,
    stdout_boundary_seen: bool,
    stderr_boundary_seen: bool,
    lines: VecDeque<OutputLine>,
    retained_line_bytes: usize,
    dropped_lines: usize,
}

impl SpellOutputTransport {
    /// Creates an empty run-owned transport with one core decoder per stream.
    #[must_use]
    pub fn new(generation: u64, boundary: String) -> Self {
        Self {
            shared: Arc::new(Mutex::new(SpellOutputTransportState {
                generation,
                stdout: Some(StreamDecoder::new(SpellStream::Stdout, boundary.clone())),
                stderr: Some(StreamDecoder::new(SpellStream::Stderr, boundary)),
                stdout_eof: false,
                stderr_eof: false,
                stdout_boundary_seen: false,
                stderr_boundary_seen: false,
                lines: VecDeque::new(),
                retained_line_bytes: 0,
                dropped_lines: 0,
            })),
        }
    }

    /// Returns the sole producer for one child stream.
    #[must_use]
    pub fn reader(&self, stream: SpellStream) -> SpellOutputReader {
        SpellOutputReader {
            shared: Arc::clone(&self.shared),
            stream,
        }
    }

    /// Observes bounded retained output without draining it.
    #[must_use]
    pub fn buffered_output(&self) -> OutputQueueSnapshot {
        let state = lock(&self.shared);
        let stdout = decoder_retention(state.stdout.as_ref());
        let stderr = decoder_retention(state.stderr.as_ref());
        let partial = stdout.0.saturating_add(stderr.0);
        let decoder = partial.saturating_add(stdout.1).saturating_add(stderr.1);
        OutputQueueSnapshot {
            retained_bytes: state.retained_line_bytes.saturating_add(partial),
            retained_partial_bytes: partial,
            retained_decoder_bytes: decoder,
            retained_lines: state.lines.len(),
            dropped_lines: state.dropped_lines,
        }
    }

    /// Inspects the exact fixed stores retained by one production decoder without draining them.
    ///
    /// The callback runs while the transport lock is held, so the borrowed slices cannot outlive
    /// the observation. This is the deterministic system-boundary witness for the decoder used by
    /// [`RunningSpell`], not a second decoding or spawn path.
    pub fn inspect_decoder_retention<R>(
        &self,
        stream: SpellStream,
        inspect: impl FnOnce(StreamDecoderRetention<'_>) -> R,
    ) -> R {
        let state = lock(&self.shared);
        let decoder = match stream {
            SpellStream::Stdout => state.stdout.as_ref(),
            SpellStream::Stderr => state.stderr.as_ref(),
        };
        match decoder {
            Some(decoder) => inspect(decoder.retained_state()),
            None => inspect(StreamDecoderRetention {
                partial: &[],
                utf8_remainder: &[],
            }),
        }
    }

    /// Drains every complete output line currently available to the sidebar.
    pub fn poll(&mut self) -> (Vec<OutputLine>, usize) {
        let mut state = lock(&self.shared);
        let lines = state.lines.drain(..).collect();
        state.retained_line_bytes = 0;
        let dropped = std::mem::take(&mut state.dropped_lines);
        (lines, dropped)
    }
}

impl SpellOutputReader {
    /// Feeds one arbitrary operating-system read chunk through the core-owned decoder policy.
    pub fn push(&mut self, bytes: &[u8]) {
        let mut state = lock(&self.shared);
        let decoder = match self.stream {
            SpellStream::Stdout => state.stdout.as_mut(),
            SpellStream::Stderr => state.stderr.as_mut(),
        };
        let lines = decoder.map_or_else(Vec::new, |decoder| decoder.push(bytes));
        enqueue(&mut state, lines);
    }

    /// Reports EOF and publishes any visibly incomplete final fragment.
    pub fn finish(self) {
        self.finalize(true);
    }

    /// Flushes safely decoded output after a pipe read failure without claiming clean EOF.
    fn fail(self) {
        self.finalize(false);
    }

    fn finalize(self, clean_eof: bool) {
        let mut state = lock(&self.shared);
        let decoder = match self.stream {
            SpellStream::Stdout => {
                state.stdout_eof = clean_eof;
                state.stdout_boundary_seen = state
                    .stdout
                    .as_ref()
                    .is_some_and(StreamDecoder::boundary_seen);
                state.stdout.take()
            }
            SpellStream::Stderr => {
                state.stderr_eof = clean_eof;
                state.stderr_boundary_seen = state
                    .stderr
                    .as_ref()
                    .is_some_and(StreamDecoder::boundary_seen);
                state.stderr.take()
            }
        };
        let lines = decoder.map_or_else(Vec::new, StreamDecoder::finish);
        enqueue(&mut state, lines);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

fn decoder_retention(decoder: Option<&StreamDecoder>) -> (usize, usize) {
    decoder.map_or((0, 0), |decoder| {
        let retained = decoder.retained_state();
        (retained.partial.len(), retained.utf8_remainder.len())
    })
}

fn enqueue(state: &mut SpellOutputTransportState, lines: Vec<TranscriptLine>) {
    for line in lines {
        let cost = line.text.len().saturating_add(1);
        while !state.lines.is_empty()
            && state.retained_line_bytes.saturating_add(cost) > OUTPUT_QUEUE_CAP_BYTES
        {
            if let Some(removed) = state.lines.pop_front() {
                state.retained_line_bytes = state
                    .retained_line_bytes
                    .saturating_sub(removed.line.text.len().saturating_add(1));
                state.dropped_lines = state.dropped_lines.saturating_add(1);
            }
        }
        state.retained_line_bytes = state.retained_line_bytes.saturating_add(cost);
        state.lines.push_back(OutputLine {
            generation: state.generation,
            line,
        });
    }
}

fn spawn_reader<P: io::Read + Send + 'static>(pipe: Option<P>, mut reader: SpellOutputReader) {
    thread::spawn(move || {
        let mut clean_eof = false;
        if let Some(mut pipe) = pipe {
            let mut buffer = [0_u8; 8 * 1024];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => {
                        clean_eof = true;
                        break;
                    }
                    Ok(read) => reader.push(&buffer[..read]),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        if clean_eof {
            reader.finish();
        } else {
            reader.fail();
        }
    });
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the supervisor thread takes sole ownership of its channels and run transport"
)]
#[expect(
    clippy::too_many_arguments,
    reason = "one supervisor thread owns every handle of one child; a bundle type would only rename them"
)]
fn supervise(
    mut child: Child,
    kill_bin: &Path,
    mut observe: impl FnMut(&mut Child) -> io::Result<Option<std::process::ExitStatus>>,
    control: Receiver<LifecycleCommand>,
    terminal: Sender<SpellTerminal>,
    output: SpellOutputTransport,
    lifecycle_order: Arc<Mutex<()>>,
    result_plan: Option<ResultPlan>,
) {
    let cause = loop {
        let observation = {
            // Cancellation initiation and natural-exit observation share one ordering point.
            let _order = lock(&lifecycle_order);
            match control.try_recv() {
                Ok(command) => LifecycleObservation::Command(command),
                Err(TryRecvError::Disconnected) => LifecycleObservation::Disconnected,
                Err(TryRecvError::Empty) => match observe(&mut child) {
                    Ok(Some(status)) => LifecycleObservation::Exited(status),
                    Ok(None) => LifecycleObservation::Running,
                    Err(error) => LifecycleObservation::Failed(error),
                },
            }
        };

        match observation {
            LifecycleObservation::Command(command) => {
                kill_owned_child(&mut child, kill_bin);
                break lifecycle_cause(command);
            }
            LifecycleObservation::Disconnected => {
                kill_owned_child(&mut child, kill_bin);
                break TerminalCause::Shutdown;
            }
            LifecycleObservation::Exited(status) => {
                crate::signal_group(child.id(), kill_bin);
                break status_cause(status);
            }
            LifecycleObservation::Running => thread::sleep(Duration::from_millis(5)),
            LifecycleObservation::Failed(error) => {
                kill_owned_child(&mut child, kill_bin);
                break TerminalCause::ProcessFailure {
                    operation: "observation".to_owned(),
                    detail: DiagnosticDetail::from_untrusted(&error.to_string()),
                };
            }
        }
    };

    let deadline = Instant::now() + Duration::from_millis(DRAIN_GRACE_MILLIS);
    let complete = loop {
        let state = lock(&output.shared);
        let complete = state.stdout_eof && state.stderr_eof;
        drop(state);
        if complete || Instant::now() >= deadline {
            break complete;
        }
        thread::sleep(Duration::from_millis(5));
    };
    let state = lock(&output.shared);
    let stdout_boundary_seen = state.stdout_boundary_seen
        || state
            .stdout
            .as_ref()
            .is_some_and(StreamDecoder::boundary_seen);
    let stderr_boundary_seen = state.stderr_boundary_seen
        || state
            .stderr
            .as_ref()
            .is_some_and(StreamDecoder::boundary_seen);
    drop(state);
    let ran =
        matches!(cause, TerminalCause::Exit(0)) && stdout_boundary_seen && stderr_boundary_seen;
    let result = result_plan.map(|plan| plan.finish(ran));
    let _ = terminal.send(SpellTerminal {
        cause,
        output: if complete {
            OutputCompleteness::Complete
        } else {
            OutputCompleteness::VisiblyIncomplete
        },
        stdout_boundary_seen,
        stderr_boundary_seen,
        result,
    });
}

fn lifecycle_cause(command: LifecycleCommand) -> TerminalCause {
    match command {
        LifecycleCommand::Cancel => TerminalCause::Cancelled,
        LifecycleCommand::Shutdown => TerminalCause::Shutdown,
    }
}

fn status_cause(status: std::process::ExitStatus) -> TerminalCause {
    match (status.code(), status.signal()) {
        (Some(code), _) => TerminalCause::Exit(code),
        (None, Some(signal)) => TerminalCause::Signal(signal),
        (None, None) => TerminalCause::ProcessFailure {
            operation: "exit-status decoding".to_owned(),
            detail: DiagnosticDetail::from_untrusted("no exit code or signal was available"),
        },
    }
}

fn kill_owned_child(child: &mut Child, kill_bin: &Path) {
    crate::signal_group(child.id(), kill_bin);
    let _ = child.kill();
    let _ = child.wait();
}

fn process_failure(operation: &str, detail: &str) -> SpellTerminal {
    SpellTerminal {
        cause: TerminalCause::ProcessFailure {
            operation: operation.to_owned(),
            detail: DiagnosticDetail::from_untrusted(detail),
        },
        output: OutputCompleteness::VisiblyIncomplete,
        stdout_boundary_seen: false,
        stderr_boundary_seen: false,
        result: None,
    }
}

/// System-owned terminal facts; core combines these with both decoder boundary facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellTerminal {
    /// Natural/cancel/shutdown/process-failure cause with deterministic precedence.
    pub cause: TerminalCause,
    /// Whether both reader threads reached EOF before the post-terminal grace expired.
    pub output: OutputCompleteness,
    /// Whether stdout consumed its exact private boundary.
    pub stdout_boundary_seen: bool,
    /// Whether stderr consumed its exact private boundary.
    pub stderr_boundary_seen: bool,
    /// A `run` Step's result file, read and its private folder removed; `None` for an executable
    /// Spell, which has none.
    pub result: Option<ResultReading>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LifecycleCommand {
    Cancel,
    Shutdown,
}

#[derive(Debug)]
enum LifecycleObservation {
    Command(LifecycleCommand),
    Disconnected,
    Exited(std::process::ExitStatus),
    Running,
    Failed(io::Error),
}

/// A non-blocking handle to one background-owned direct child and its process group.
///
/// The background supervisor exclusively owns signalling, reaping, and the 2000 ms terminal drain
/// grace. Sidebar methods only send commands or receive observations; they never wait for process
/// cleanup or pipe EOF.
#[derive(Debug)]
pub struct RunningSpell {
    output: SpellOutputTransport,
    control: Sender<LifecycleCommand>,
    terminal: Receiver<SpellTerminal>,
    name: SpellName,
    lifecycle_order: Arc<Mutex<()>>,
}

impl RunningSpell {
    /// Observes the reader-side queue without draining it or waiting for future output.
    #[must_use]
    pub fn buffered_output(&self) -> OutputQueueSnapshot {
        self.output.buffered_output()
    }
    /// Drains observations already published by the readers and background lifecycle supervisor.
    ///
    /// This never waits for the Spell to exit, direct-child reaping, the terminal drain grace, or
    /// future output. An in-progress terminal cleanup is represented by `terminal: None`.
    ///
    /// # Errors
    ///
    /// Process observation failures are returned inside [`SpellTerminal`], never as an unowned
    /// error that could detach the child.
    pub fn poll(&mut self) -> SpellPoll {
        let (lines, dropped_lines) = self.output.poll();
        let terminal = self.terminal.try_recv().ok();
        SpellPoll {
            lines,
            dropped_lines,
            terminal,
        }
    }
    /// Enqueues `esc` cancellation for the background lifecycle supervisor.
    ///
    /// This returns without waiting for signalling, direct-child reaping, or the terminal drain
    /// grace. Failures are later retained by [`Self::poll`] as
    /// [`TerminalCause::ProcessFailure`], so cancellation never detaches an unowned error.
    pub fn cancel(&self) {
        let _order = lock(&self.lifecycle_order);
        let _ = self.control.send(LifecycleCommand::Cancel);
    }
    /// Completes `ctrl+c` shutdown before the owning process may exit.
    ///
    /// Unlike [`Self::cancel`], this consumes the handle and waits for the background supervisor
    /// to signal the process group, reap the direct child, and settle the bounded terminal drain.
    /// Process failures remain owned by the returned terminal fact. Consuming the handle prevents
    /// a caller from treating shutdown as detached work that may be abandoned at process exit.
    #[must_use]
    pub fn shutdown(self) -> SpellTerminal {
        {
            let _order = lock(&self.lifecycle_order);
            let _ = self.control.send(LifecycleCommand::Shutdown);
        }
        match self.terminal.recv() {
            Ok(terminal) => terminal,
            Err(error) => process_failure("shutdown", &error.to_string()),
        }
    }
    /// Safe display name of the in-flight Spell.
    #[must_use]
    pub fn name(&self) -> &SpellName {
        &self.name
    }
}

/// Spawns one revalidated Spell through the marked login shell in a fresh process group.
///
/// Successful return is the replacement commit: a child exists. Every error is a genuine
/// no-child refusal and must preserve the prior completed transcript.
///
/// # Errors
///
/// Typed no-spawn refusal for entropy, quoting, revalidation, or OS spawn failure.
pub fn spawn(
    request: SpawnSpell,
    entropy: &mut dyn EntropySource,
) -> Result<SpawnedSpell, SpellRefusal> {
    spawn_killing_with(
        request,
        entropy,
        Path::new(crate::ps::KILL_BIN),
        Child::try_wait,
    )
}

/// [`spawn`] with every group kill run as `kill_bin` and the child's exit observed by `observe`
/// (tests: a recording stand-in, and an injected observation fault).
fn spawn_killing_with(
    request: SpawnSpell,
    entropy: &mut dyn EntropySource,
    kill_bin: &Path,
    observe: impl FnMut(&mut Child) -> io::Result<Option<std::process::ExitStatus>> + Send + 'static,
) -> Result<SpawnedSpell, SpellRefusal> {
    let nonce = entropy
        .nonce()
        .map_err(|_| SpellRefusal::EntropyUnavailable {
            spell: agentlemancer_core::spell::SpellId::new(request.path.clone()),
            name: request.name.clone(),
        })?;
    let boundary = boundary(nonce);
    let path = request
        .path
        .to_str()
        .ok_or_else(|| SpellRefusal::NonUtf8Path {
            spell: agentlemancer_core::spell::SpellId::new(request.path.clone()),
            name: request.name.clone(),
        })?;
    let argv = Argv::new(path.to_owned(), Vec::new());
    let shell = login_shell::compose_with_boundary(&argv, &boundary).map_err(|_| {
        SpellRefusal::UnquotablePath {
            spell: agentlemancer_core::spell::SpellId::new(request.path.clone()),
            name: request.name.clone(),
        }
    })?;
    let words = shell.to_vec();
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]);
    command.current_dir(&request.spells_dir);
    command.envs(&request.inherited);
    command.env("PWD", &request.spells_dir);
    apply_environment(&mut command, &request.environment);
    start_supervised(
        command,
        boundary,
        request.generation,
        request.name.clone(),
        kill_bin,
        observe,
        None,
    )
    .map_err(|error| SpellRefusal::SpawnFailed {
        spell: agentlemancer_core::spell::SpellId::new(request.path),
        name: request.name,
        detail: DiagnosticDetail::from_untrusted(&error.to_string()),
    })
}

/// Spawns `command` (stdin null, both pipes captured, its own process group) and hands it to a
/// supervisor thread; a spawn error is the only failure, and then no child exists.
fn start_supervised(
    mut command: Command,
    boundary: String,
    generation: u64,
    name: SpellName,
    kill_bin: &Path,
    observe: impl FnMut(&mut Child) -> io::Result<Option<std::process::ExitStatus>> + Send + 'static,
    result_plan: Option<ResultPlan>,
) -> io::Result<SpawnedSpell> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command.spawn()?;
    let output = SpellOutputTransport::new(generation, boundary.clone());
    spawn_reader(child.stdout.take(), output.reader(SpellStream::Stdout));
    spawn_reader(child.stderr.take(), output.reader(SpellStream::Stderr));
    let (control_tx, control_rx) = mpsc::channel();
    let (terminal_tx, terminal_rx) = mpsc::channel();
    let supervisor_output = output.clone();
    let lifecycle_order = Arc::new(Mutex::new(()));
    let supervisor_order = Arc::clone(&lifecycle_order);
    let kill_bin = kill_bin.to_path_buf();
    thread::spawn(move || {
        supervise(
            child,
            &kill_bin,
            observe,
            control_rx,
            terminal_tx,
            supervisor_output,
            supervisor_order,
            result_plan,
        );
    });

    Ok(SpawnedSpell {
        running: RunningSpell {
            output,
            control: control_tx,
            terminal: terminal_rx,
            name,
            lifecycle_order,
        },
        boundary,
    })
}

/// One successful production launch, coupling history ownership to the spawned child.
#[derive(Debug)]
pub struct LaunchedSpell {
    /// History witness retained until the child reaches a terminal outcome.
    pub committed: CommittedSpell,
    /// Owned child and continuously draining output readers.
    pub spawned: SpawnedSpell,
}

/// Reserves, spawns, and either commits or releases the one-at-a-time slot.
///
/// This is the shell's sole production composition for every post-reservation no-child result.
/// Entropy, quoting, and operating-system spawn failures all preserve prior history and leave a
/// later Cast admissible; only an actual child commits replacement history.
///
/// # Errors
///
/// A typed refusal from reservation or the real marked-login-shell spawn path. Every error after
/// reservation has already released that reservation.
pub fn launch(
    history: &mut SpellHistory,
    request: CastSpell,
    entropy: &mut dyn EntropySource,
) -> Result<LaunchedSpell, SpellRefusal> {
    let reservation = history.reserve(request.name.clone())?;
    let spawn_request = SpawnSpell {
        path: request.path,
        name: request.name,
        spells_dir: request.spells_dir,
        environment: request.environment,
        inherited: request.inherited,
        generation: reservation.generation(),
    };
    match spawn(spawn_request, entropy) {
        Ok(spawned) => {
            let committed = history.commit_spawn(reservation);
            Ok(LaunchedSpell { committed, spawned })
        }
        Err(error) => {
            history.abort_spawn(reservation);
            Err(error)
        }
    }
}

/// Successfully created child together with the exact boundary its core decoders must consume.
#[derive(Debug)]
pub struct SpawnedSpell {
    /// Owned running process and reader channels.
    pub running: RunningSpell,
    /// Exact private line emitted independently on both streams.
    pub boundary: String,
}

/// What reading a Spell file's bytes came to (ADR-0057).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellFileReading {
    /// The whole file, at most [`SPELL_FILE_MAX_BYTES`].
    Bytes(Vec<u8>),
    /// The file holds more than the bound; nothing is retained.
    TooLarge {
        /// How many bytes were seen before the read stopped.
        bytes: u64,
    },
    /// The file could not be read, with the operating system's words (scrubbed).
    Unreadable(DiagnosticDetail),
}

/// The most bytes a Spell file may hold.
pub const SPELL_FILE_MAX_BYTES: usize = 65_536;

/// One read of a Spell file: its bytes and what its followed metadata showed at that moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellFileRead {
    /// The bytes, or why there are none.
    pub reading: SpellFileReading,
    /// A regular file with no executable bit.
    pub regular_non_executable: bool,
}

/// Reads the Spell file at `path` without ever blocking on it: followed metadata first (a FIFO or a
/// device is refused unopened), then a non-blocking open whose own handle must be a regular file,
/// then at most one byte past the bound.
#[must_use]
pub fn read_spell_file(path: &Path) -> SpellFileRead {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => {
            return SpellFileRead {
                reading: SpellFileReading::Unreadable(DiagnosticDetail::from_untrusted(
                    &error.to_string(),
                )),
                regular_non_executable: false,
            };
        }
    };
    let regular_non_executable = metadata.is_file() && metadata.permissions().mode() & 0o111 == 0;
    if !metadata.is_file() {
        return SpellFileRead {
            reading: SpellFileReading::Unreadable(DiagnosticDetail::from_untrusted(
                "not a regular file",
            )),
            regular_non_executable,
        };
    }
    let reading = match open_regular(path) {
        Err(error) => {
            SpellFileReading::Unreadable(DiagnosticDetail::from_untrusted(&error.to_string()))
        }
        Ok(file) => {
            let mut bytes = Vec::new();
            match file
                .take(SPELL_FILE_MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
            {
                Err(error) => SpellFileReading::Unreadable(DiagnosticDetail::from_untrusted(
                    &error.to_string(),
                )),
                Ok(_) if bytes.len() > SPELL_FILE_MAX_BYTES => SpellFileReading::TooLarge {
                    bytes: bytes.len() as u64,
                },
                Ok(_) => SpellFileReading::Bytes(bytes),
            }
        }
    };
    SpellFileRead {
        reading,
        regular_non_executable,
    }
}

/// The private folder and file a `run` Step's `$AGENTLEMANCER_OUTPUT` names (ADR-0057).
#[derive(Debug)]
struct ResultPlan {
    dir: PathBuf,
    file: PathBuf,
    dev: u64,
    ino: u64,
    uid: u32,
    /// The file's birth time where the filesystem records one: ext4 hands a freed inode number to
    /// the next file made, so a file removed and written again can come back with the same
    /// `(dev, ino)`.
    born: Option<std::time::SystemTime>,
    outputs: Vec<ResultKey>,
}

/// What became of a `run` Step's result file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultReading {
    /// The Results the file published, or why it published none; `None` when the Step did not run
    /// (the file is read only after a clean exit).
    pub outcome: Option<Result<Vec<(ResultKey, String)>, ResultProblem>>,
    /// The operating system's words when the private folder could not be removed.
    pub cleanup_failure: Option<String>,
}

impl ResultPlan {
    fn create(
        entropy: &mut dyn EntropySource,
        outputs: Vec<ResultKey>,
    ) -> Result<Self, RunStepRefusal> {
        use std::fmt::Write as _;
        use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};

        let nonce = entropy
            .nonce()
            .map_err(|_| RunStepRefusal::EntropyUnavailable)?;
        let mut name = String::from("agentlemancer-step-");
        for byte in nonce {
            let _ = write!(name, "{byte:02x}");
        }
        let dir = std::env::temp_dir().join(name);
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|error| RunStepRefusal::ResultFile(error.to_string()))?;
        let file = dir.join("output");
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)
            .and_then(|handle| handle.metadata());
        match made {
            Ok(metadata) => Ok(Self {
                dir,
                file,
                dev: metadata.dev(),
                ino: metadata.ino(),
                uid: metadata.uid(),
                born: metadata.created().ok(),
                outputs,
            }),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(RunStepRefusal::ResultFile(error.to_string()))
            }
        }
    }

    /// After the child's terminal: reads the file when the Step ran, then removes the folder.
    fn finish(self, ran: bool) -> ResultReading {
        let outcome = ran.then(|| self.read());
        let cleanup_failure = std::fs::remove_dir_all(&self.dir).err().map(|error| {
            format!(
                "its result folder {} could not be removed: {error}",
                self.dir.display()
            )
        });
        ResultReading {
            outcome,
            cleanup_failure,
        }
    }

    fn read(&self) -> Result<Vec<(ResultKey, String)>, ResultProblem> {
        use std::os::unix::fs::MetadataExt as _;

        let file = match open_result_file(&self.file) {
            Ok(file) => file,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.kind() == io::ErrorKind::InvalidInput
                    || error.raw_os_error() == Some(ELOOP) =>
            {
                return Err(ResultProblem::Replaced);
            }
            Err(error) => return Err(ResultProblem::Unreadable(error.to_string())),
        };
        let metadata = file
            .metadata()
            .map_err(|error| ResultProblem::Unreadable(error.to_string()))?;
        if metadata.dev() != self.dev
            || metadata.ino() != self.ino
            || metadata.uid() != self.uid
            || metadata.created().ok() != self.born
        {
            return Err(ResultProblem::Replaced);
        }
        let mut bytes = Vec::new();
        file.take(RESULT_FILE_MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| ResultProblem::Unreadable(error.to_string()))?;
        result_file::parse(&bytes, &self.outputs)
    }
}

/// One `run` Step's spawn, from memory: nothing is read or created until the worker runs it.
#[derive(Debug, Clone)]
pub struct RunStepSpawn {
    /// The zsh source.
    pub command: String,
    /// The working folder.
    pub cwd: PathBuf,
    /// The environment edit of the cast.
    pub environment: StepEnvironment,
    /// The Result keys the command may write.
    pub outputs: Vec<ResultKey>,
    /// Safe display name of the Spell.
    pub name: SpellName,
    /// The environment snapshot the cast froze.
    pub inherited: BTreeMap<OsString, OsString>,
    /// Run-owned generation used to reject abandoned readers' late bytes.
    pub generation: u64,
}

/// Why no child exists for a `run` Step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStepRefusal {
    /// The cancel request was already set: nothing was touched.
    Stopped,
    /// Fresh entropy could not be read.
    EntropyUnavailable,
    /// The login-shell composer refused the command (a NUL byte; a single quote is escaped).
    Unquotable,
    /// The private result folder or file could not be created (F43), with the OS's words.
    ResultFile(String),
    /// The operating system refused to create the child, with its words.
    SpawnFailed(String),
}

/// Spawns one `run` Step through the marked login shell: `/bin/zsh -l -c "<boundary>; exec
/// '/bin/zsh' '-c' '<command>'"`, its cwd, null stdin, its own process group, the environment of the
/// cast and a fresh private `$AGENTLEMANCER_OUTPUT`. Successful return is the commit: a child exists
/// and its supervisor owns it.
///
/// # Errors
///
/// [`RunStepRefusal`]: every one is a genuine no-child refusal, and the private folder is removed.
pub fn spawn_run_step(
    request: RunStepSpawn,
    entropy: &mut dyn EntropySource,
    cancel: &CancelRequest,
) -> Result<SpawnedSpell, RunStepRefusal> {
    spawn_run_step_with(
        request,
        entropy,
        cancel,
        Path::new(crate::ps::KILL_BIN),
        Child::try_wait,
    )
}

fn spawn_run_step_with(
    request: RunStepSpawn,
    entropy: &mut dyn EntropySource,
    cancel: &CancelRequest,
    kill_bin: &Path,
    observe: impl FnMut(&mut Child) -> io::Result<Option<std::process::ExitStatus>> + Send + 'static,
) -> Result<SpawnedSpell, RunStepRefusal> {
    if cancel.is_requested() {
        return Err(RunStepRefusal::Stopped);
    }
    let nonce = entropy
        .nonce()
        .map_err(|_| RunStepRefusal::EntropyUnavailable)?;
    let boundary = boundary(nonce);
    let argv = Argv::new(
        "/bin/zsh".to_owned(),
        vec!["-c".to_owned(), request.command.clone()],
    );
    let shell = login_shell::compose_with_boundary(&argv, &boundary)
        .map_err(|_| RunStepRefusal::Unquotable)?;
    let plan = ResultPlan::create(entropy, request.outputs.clone())?;
    let words = shell.to_vec();
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]);
    command.current_dir(&request.cwd);
    // The cast's frozen snapshot is the whole environment: nothing ambient survives.
    command.env_clear();
    command.envs(step_environment(
        &request.inherited,
        &request.environment,
        &request.cwd,
        Some(&plan.file),
    ));
    let dir = plan.dir.clone();
    start_supervised(
        command,
        boundary,
        request.generation,
        request.name,
        kill_bin,
        observe,
        Some(plan),
    )
    .map_err(|error| {
        let _ = std::fs::remove_dir_all(&dir);
        RunStepRefusal::SpawnFailed(error.to_string())
    })
}

/// [`doctor_section_with`] for a snapshot whose Spell files were not checked: each is listed as
/// castable-by-name only. Production doctor always supplies the checked rows.
#[must_use]
pub fn doctor_section(snapshot: &SpellbookSnapshot, words: Words) -> String {
    doctor_section_with(snapshot, &BTreeMap::new(), words)
}

/// Produces the doctor section from the same discovery result the Spellbook consumes; a Spell file's
/// row comes from `checked` (the shared checker's owned summaries, keyed by identity).
#[must_use]
pub fn doctor_section_with(
    snapshot: &SpellbookSnapshot,
    checked: &BTreeMap<agentlemancer_core::spell::SpellId, SpellFileSummary>,
    words: Words,
) -> String {
    use agentlemancer_core::lexicon::Term;
    use std::fmt::Write as _;

    let mut report = format!("== {} ==\n", Term::Spellbook.display(words));
    match snapshot {
        SpellbookSnapshot::Absent { folder } => {
            let _ = writeln!(report, "folder: {} (absent)", folder.as_str());
        }
        SpellbookSnapshot::Present { folder, entries } => {
            let _ = writeln!(report, "folder: {}", folder.as_str());
            for entry in entries {
                let identity = entry.id.file_name().map_or_else(String::new, doctor_escape);
                if let Some(refusal) = &entry.refusal {
                    let _ = writeln!(
                        report,
                        "{}: {identity} — {}",
                        Term::Spell.display(words),
                        refusal.full_for_doctor_in(&identity, words)
                    );
                } else if entry.header == SpellHeader::File {
                    match checked.get(&entry.id) {
                        Some(summary) => {
                            for line in summary.doctor_lines(words) {
                                let _ = writeln!(report, "{line}");
                            }
                        }
                        None => {
                            let _ = writeln!(
                                report,
                                "{}: {identity} ({}) — not read",
                                Term::Spell.display(words),
                                entry.name.as_str()
                            );
                        }
                    }
                } else {
                    let asks = match &entry.header {
                        SpellHeader::NoInput | SpellHeader::File => None,
                        SpellHeader::Input(label) => Some(label.inert()),
                    };
                    match (words, asks) {
                        (Words::Necromancer, None) => {
                            let _ = writeln!(
                                report,
                                "Spell: {identity} ({}) — castable",
                                entry.name.as_str()
                            );
                        }
                        (Words::Necromancer, Some(label)) => {
                            let _ = writeln!(
                                report,
                                "Spell: {identity} ({}) — castable, takes input \"{}\"",
                                entry.name.as_str(),
                                label.as_str()
                            );
                        }
                        (Words::Plain, None) => {
                            let _ = writeln!(
                                report,
                                "script: {identity} ({}) — ready to send",
                                entry.name.as_str()
                            );
                        }
                        (Words::Plain, Some(label)) => {
                            let _ = writeln!(
                                report,
                                "script: {identity} ({}) — ready to send, asks for input \"{}\"",
                                entry.name.as_str(),
                                label.as_str()
                            );
                        }
                    }
                }
            }
        }
        SpellbookSnapshot::Refused(refusal) => {
            let _ = writeln!(report, "{}", refusal.full_in(words));
        }
    }
    report
}

#[cfg(test)]
mod group_kill_tests {
    use std::collections::BTreeMap;
    use std::io;
    use std::time::{Duration, Instant};

    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::spell::{SpellContext, SpellName, TerminalCause, environment};

    use super::{EntropySource, RunningSpell, SpawnSpell, SpawnedSpell};
    use crate::test_kill::{assert_nothing_of_ours, recorded_argv, recording_kill};

    struct Entropy;
    impl EntropySource for Entropy {
        fn nonce(&mut self) -> io::Result<[u8; 16]> {
            Ok([5; 16])
        }
    }

    fn terminal_of(running: &mut RunningSpell) -> TerminalCause {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(terminal) = running.poll().terminal {
                return terminal.cause;
            }
            assert!(Instant::now() < deadline, "the Spell never terminated");
            std::thread::yield_now();
        }
    }

    /// Runs one Spell that records its own `$$` and ends by `mode`; returns that pid, the cause,
    /// and the stand-in's directory.
    fn run(mode: &str) -> (u32, TerminalCause, tempfile::TempDir) {
        let dir = tempfile::TempDir::new();
        assert!(dir.is_ok(), "a temp dir: {dir:?}");
        let Ok(dir) = dir else { unreachable!() };
        let kill_bin = recording_kill(dir.path());
        let pid_file = dir.path().join("leader.pid");
        let spell = dir.path().join("spell");
        let tail = if mode == "natural" {
            "exit 0"
        } else {
            "exec /bin/sleep 600"
        };
        agentlemancer_testkit::write_executable(
            &spell,
            &format!(
                "#!/bin/sh\necho $$ > '{}.tmp'\nmv '{0}.tmp' '{0}'\n{tail}\n",
                pid_file.display()
            ),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let file_name = spell.file_name().map(ToOwned::to_owned).unwrap_or_default();
        let request = SpawnSpell {
            name: SpellName::from_file_name(&file_name, Words::Necromancer),
            spells_dir: dir.path().to_path_buf(),
            path: spell,
            environment: environment(&SpellContext::default(), None),
            inherited: BTreeMap::new(),
            generation: 1,
        };
        let spawned = super::spawn_killing_with(
            request,
            &mut Entropy,
            &kill_bin,
            std::process::Child::try_wait,
        );
        assert!(spawned.is_ok(), "spawning the {mode} Spell: {spawned:?}");
        let Ok(SpawnedSpell { mut running, .. }) = spawned else {
            unreachable!()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !pid_file.exists() {
            assert!(
                Instant::now() < deadline,
                "the {mode} Spell never recorded its pid"
            );
            std::thread::yield_now();
        }
        let cause = match mode {
            "cancel" => {
                running.cancel();
                terminal_of(&mut running)
            }
            "shutdown" => running.shutdown().cause,
            _ => terminal_of(&mut running),
        };
        let pid = std::fs::read_to_string(&pid_file).unwrap_or_default();
        let pid = pid.trim().parse::<u32>();
        assert!(pid.is_ok(), "the {mode} Spell's recorded pid: {pid:?}");
        (pid.unwrap_or_default(), cause, dir)
    }

    #[test]
    fn every_spell_group_kill_runs_the_system_kill_with_nothing_of_ours() {
        for (mode, expected) in [
            ("cancel", TerminalCause::Cancelled),
            ("shutdown", TerminalCause::Shutdown),
            ("natural", TerminalCause::Exit(0)),
        ] {
            let (pid, cause, dir) = run(mode);
            assert_eq!(cause, expected, "{mode}");
            assert_eq!(
                recorded_argv(dir.path()),
                ["-KILL".to_owned(), "--".to_owned(), format!("-{pid}")],
                "{mode}: the group kill must name the Spell leader's own group"
            );
            assert_nothing_of_ours(dir.path());
        }
    }

    /// Kills a whole process group when dropped: a test's own cleanup, on failure too.
    struct GroupCleanup(u32);
    impl Drop for GroupCleanup {
        fn drop(&mut self) {
            let _ = std::process::Command::new(crate::ps::KILL_BIN)
                .args(["-KILL", "--", &format!("-{}", self.0)])
                .env_clear()
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }

    /// `ps`'s state letters for `pid`, or `None` once the process table no longer lists it.
    fn process_state(pid: u32) -> Option<String> {
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", "ps -o stat= -p \"$1\"", "sh", &pid.to_string()])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output();
        assert!(output.is_ok(), "running ps: {output:?}");
        let state = String::from_utf8_lossy(&output.map(|o| o.stdout).unwrap_or_default())
            .trim()
            .to_owned();
        (!state.is_empty()).then_some(state)
    }

    #[test]
    fn a_failed_observation_kills_the_group_and_reaps_the_child_before_it_is_reported() {
        // The supervisor's own look at the child fails (injected: no safe way provokes a real
        // `try_wait` error). Supervision is over, so the Spell's whole group must be killed and
        // the leader reaped before the ProcessFailure reaches the sidebar — never left working.
        let dir = tempfile::TempDir::new();
        assert!(dir.is_ok(), "a temp dir: {dir:?}");
        let Ok(dir) = dir else { unreachable!() };
        let kill_bin = recording_kill(dir.path());
        let pids_file = dir.path().join("pids");
        let spell = dir.path().join("spell");
        agentlemancer_testkit::write_executable(
            &spell,
            &format!(
                "#!/bin/sh\n/bin/sleep 600 &\necho \"$$ $!\" > '{}.tmp'\nmv '{0}.tmp' '{0}'\n\
                 exec /bin/sleep 600\n",
                pids_file.display()
            ),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let file_name = spell.file_name().map(ToOwned::to_owned).unwrap_or_default();
        let request = SpawnSpell {
            name: SpellName::from_file_name(&file_name, Words::Necromancer),
            spells_dir: dir.path().to_path_buf(),
            path: spell,
            environment: environment(&SpellContext::default(), None),
            inherited: BTreeMap::new(),
            generation: 1,
        };
        // The fault comes only once the leader and its descendant are both running.
        let observed_pids = pids_file.clone();
        let spawned = super::spawn_killing_with(
            request,
            &mut Entropy,
            &kill_bin,
            move |child: &mut std::process::Child| {
                if observed_pids.exists() {
                    Err(io::Error::other("injected observation fault"))
                } else {
                    child.try_wait()
                }
            },
        );
        assert!(spawned.is_ok(), "spawning the Spell: {spawned:?}");
        let Ok(SpawnedSpell { mut running, .. }) = spawned else {
            unreachable!()
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !pids_file.exists() {
            assert!(
                Instant::now() < deadline,
                "the Spell never recorded its pids"
            );
            std::thread::yield_now();
        }
        let pids = std::fs::read_to_string(&pids_file).unwrap_or_default();
        let pids: Vec<u32> = pids
            .split_whitespace()
            .filter_map(|pid| pid.parse().ok())
            .collect();
        assert_eq!(pids.len(), 2, "the Spell's recorded pids: {pids:?}");
        let [leader, descendant] = pids[..] else {
            unreachable!()
        };
        let _cleanup = GroupCleanup(leader);

        let cause = terminal_of(&mut running);

        assert!(
            matches!(&cause, TerminalCause::ProcessFailure { operation, .. } if operation == "observation"),
            "{cause:?}"
        );
        // Published only after the group kill ran, through the system kill, naming the group.
        assert_eq!(
            recorded_argv(dir.path()),
            ["-KILL".to_owned(), "--".to_owned(), format!("-{leader}")],
            "the failed observation must kill the Spell leader's own group"
        );
        assert_nothing_of_ours(dir.path());
        assert_eq!(
            process_state(leader),
            None,
            "the direct child is reaped before the failure is reported"
        );
        // The descendant got the group's SIGKILL; it is gone once its new parent reaps it.
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Some(state) = process_state(descendant) {
            if state.starts_with('Z') {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the descendant {descendant} is still working ({state}) after the observation failed"
            );
            std::thread::yield_now();
        }
    }
}

#[cfg(test)]
mod header_read_tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    use std::process::Command;
    use std::sync::mpsc;
    use std::time::Duration;

    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::spell::{HeaderReading, SpellbookSnapshot};

    use super::{FilesystemSpellDirectory, discover, read_head, revalidate};

    fn fifo(path: &Path) {
        let made = Command::new("mkfifo")
            .arg(path)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .status()
            .unwrap_or_else(|error| panic!("mkfifo starts: {error}"));
        assert!(made.success(), "mkfifo made the FIFO");
    }

    /// Runs `work` on a thread and fails, rather than hangs, when it does not return.
    fn within_five_seconds<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
        receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| panic!("the header read blocked on a FIFO"))
    }

    #[test]
    fn a_fifo_is_unreadable_not_waited_for() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let path = dir.path().join("spell");
        fifo(&path);
        let reading = within_five_seconds(move || read_head(&path));
        assert!(
            matches!(reading, HeaderReading::Unreadable(_)),
            "{reading:?}"
        );
    }

    #[test]
    fn a_spell_replaced_by_a_fifo_is_refused_before_any_read() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let path = dir.path().join("spell");
        std::fs::write(&path, "#!/bin/sh\nexit 0\n")
            .unwrap_or_else(|error| panic!("writing the spell: {error}"));
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|error| panic!("making it executable: {error}"));
        let SpellbookSnapshot::Present { mut entries, .. } = discover(
            dir.path(),
            Words::Necromancer,
            &mut FilesystemSpellDirectory,
        ) else {
            panic!("the folder is present");
        };
        let entry = entries.remove(0);
        assert!(entry.castable, "the regular file was castable when drawn");
        std::fs::remove_file(&path).unwrap_or_else(|error| panic!("removing it: {error}"));
        fifo(&path);
        let refused = within_five_seconds(move || revalidate(&entry, Words::Necromancer));
        assert!(refused.is_err(), "a FIFO is never cast");
    }
}

#[cfg(test)]
mod run_step_tests {
    use std::os::unix::fs::MetadataExt as _;

    use super::*;
    use agentlemancer_core::spell::steps::StepEnvironment;

    /// The cast's frozen snapshot of a test: fixture-owned roots and a fixed `PATH`, never the
    /// caller's environment (no `.zshenv`, no XDG or omp root of the operator is reachable).
    fn sealed(home: &Path) -> BTreeMap<OsString, OsString> {
        [
            ("HOME", home.as_os_str()),
            ("PATH", std::ffi::OsStr::new("/usr/bin:/bin")),
            ("XDG_CONFIG_HOME", home.join("config").as_os_str()),
            ("XDG_DATA_HOME", home.join("data").as_os_str()),
            ("XDG_STATE_HOME", home.join("state").as_os_str()),
            ("XDG_CACHE_HOME", home.join("cache").as_os_str()),
            ("PI_CODING_AGENT_DIR", home.join("omp").as_os_str()),
            ("AGENTLEMANCER_STEP_OLD", std::ffi::OsStr::new("stale")),
        ]
        .into_iter()
        .map(|(name, value)| (name.into(), value.to_owned()))
        .collect()
    }

    #[test]
    fn a_steps_environment_is_the_snapshot_with_the_edit_applied_and_nothing_ambient() {
        let snapshot = sealed(Path::new("/home/fixture"));
        let edit = StepEnvironment {
            remove: vec!["XDG_CACHE_HOME".to_owned()],
            remove_prefixes: vec!["AGENTLEMANCER_STEP_".to_owned()],
            set: vec![("AGENTLEMANCER_INPUT_X".to_owned(), "it's $x".into())],
        };
        let vars: BTreeMap<OsString, OsString> =
            step_environment(&snapshot, &edit, Path::new("/w"), None)
                .into_iter()
                .collect();
        assert_eq!(
            vars.get(std::ffi::OsStr::new("HOME")),
            Some(&"/home/fixture".into())
        );
        assert_eq!(vars.get(std::ffi::OsStr::new("PWD")), Some(&"/w".into()));
        assert_eq!(
            vars.get(std::ffi::OsStr::new("AGENTLEMANCER_INPUT_X")),
            Some(&"it's $x".into())
        );
        for gone in [
            "XDG_CACHE_HOME",
            "AGENTLEMANCER_STEP_OLD",
            "AGENTLEMANCER_OUTPUT",
        ] {
            assert!(!vars.contains_key(std::ffi::OsStr::new(gone)), "{gone}");
        }
        let with_output: BTreeMap<OsString, OsString> = step_environment(
            &snapshot,
            &edit,
            Path::new("/w"),
            Some(Path::new("/o/file")),
        )
        .into_iter()
        .collect();
        assert_eq!(
            with_output.get(std::ffi::OsStr::new("AGENTLEMANCER_OUTPUT")),
            Some(&"/o/file".into())
        );
    }

    fn request(command: &str, outputs: &[&str], home: &Path) -> RunStepSpawn {
        RunStepSpawn {
            command: command.to_owned(),
            cwd: home.to_path_buf(),
            environment: StepEnvironment {
                remove: vec!["AGENTLEMANCER_OUTPUT".to_owned()],
                remove_prefixes: vec!["AGENTLEMANCER_STEP_".to_owned()],
                set: vec![("AGENTLEMANCER_INPUT_X".to_owned(), "a b".into())],
            },
            outputs: outputs
                .iter()
                .filter_map(|key| ResultKey::parse(key))
                .collect(),
            name: SpellName::from_authored("T"),
            inherited: sealed(home),
            generation: 1,
        }
    }

    fn home() -> tempfile::TempDir {
        tempfile::TempDir::new().unwrap_or_else(|error| panic!("a fixture home: {error}"))
    }

    fn terminal_of(spawned: &mut SpawnedSpell) -> SpellTerminal {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(terminal) = spawned.running.poll().terminal {
                return terminal;
            }
            assert!(Instant::now() < deadline, "the child ended in time");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_cancel_requested_before_the_start_touches_nothing() {
        /// A nonce no parallel test draws, so the one folder it would name is this test's alone.
        struct Marked;
        impl EntropySource for Marked {
            fn nonce(&mut self) -> io::Result<[u8; 16]> {
                Ok([0xC7; 16])
            }
        }
        let folder = std::env::temp_dir().join(format!("agentlemancer-step-{}", "c7".repeat(16)));
        let _ = std::fs::remove_dir_all(&folder);
        let cancel = CancelRequest::new();
        cancel.request();
        let home = home();
        let outcome = spawn_run_step(request("true", &[], home.path()), &mut Marked, &cancel);
        assert!(matches!(outcome, Err(RunStepRefusal::Stopped)));
        assert!(!folder.exists(), "no result folder was made");
    }

    #[test]
    fn a_clean_exit_publishes_the_result_file_and_removes_its_private_folder() {
        let cancel = CancelRequest::new();
        let home = home();
        // No apostrophe: the login-shell wrapper refuses one, as the checker does (F27).
        let command = "printf \"k=a=b= c \\n\" >> \"$AGENTLEMANCER_OUTPUT\"; \
                       test \"$AGENTLEMANCER_INPUT_X\" = \"a b\" && test -z \"$AGENTLEMANCER_STEP_OLD\"";
        let spawned = spawn_run_step(request(command, &["k"], home.path()), &mut Urandom, &cancel);
        let mut spawned = match spawned {
            Ok(spawned) => spawned,
            Err(refusal) => panic!("a child exists: {refusal:?}"),
        };
        let terminal = terminal_of(&mut spawned);
        assert_eq!(terminal.cause, TerminalCause::Exit(0), "{terminal:?}");
        let Some(reading) = terminal.result else {
            panic!("a run Step has a result reading")
        };
        let outcome = reading
            .outcome
            .unwrap_or_else(|| panic!("the file was read after a clean exit"));
        assert_eq!(
            outcome,
            Ok(vec![(
                ResultKey::parse("k").unwrap_or_else(|| panic!("a key")),
                "a=b= c ".to_owned()
            )])
        );
        assert_eq!(reading.cleanup_failure, None);
    }

    #[test]
    fn a_value_reaches_the_child_byte_for_byte_including_edge_whitespace() {
        let cancel = CancelRequest::new();
        let home = home();
        // An existing folder whose name ends in a space: a trimmed value names another path.
        let folder = home.path().join("folder ");
        assert!(std::fs::create_dir(&folder).is_ok(), "a fixture folder");
        let mut spawn = request(
            "test -d \"$AGENTLEMANCER_INPUT_FOLDER\" && test \"$AGENTLEMANCER_INPUT_LEAD\" = \" x \"",
            &[],
            home.path(),
        );
        spawn.environment.set = vec![
            ("AGENTLEMANCER_INPUT_FOLDER".to_owned(), folder.into()),
            ("AGENTLEMANCER_INPUT_LEAD".to_owned(), " x ".into()),
        ];
        let mut spawned = match spawn_run_step(spawn, &mut Urandom, &cancel) {
            Ok(spawned) => spawned,
            Err(refusal) => panic!("a child exists: {refusal:?}"),
        };
        let terminal = terminal_of(&mut spawned);
        assert_eq!(terminal.cause, TerminalCause::Exit(0), "{terminal:?}");
    }

    #[test]
    fn a_failed_step_is_not_read_and_its_folder_is_still_removed() {
        let cancel = CancelRequest::new();
        let home = home();
        let spawned = spawn_run_step(
            request(
                "printf \"k=1\\n\" >> \"$AGENTLEMANCER_OUTPUT\"; exit 3",
                &["k"],
                home.path(),
            ),
            &mut Urandom,
            &cancel,
        );
        let mut spawned = match spawned {
            Ok(spawned) => spawned,
            Err(refusal) => panic!("a child exists: {refusal:?}"),
        };
        let terminal = terminal_of(&mut spawned);
        assert_eq!(terminal.cause, TerminalCause::Exit(3));
        let reading = terminal.result.unwrap_or_else(|| panic!("a reading"));
        assert_eq!(reading.outcome, None, "only a clean exit's file is read");
        assert_eq!(reading.cleanup_failure, None);
    }

    #[test]
    fn a_declarative_child_holds_only_the_frozen_snapshot() {
        let cancel = CancelRequest::new();
        let home = home();
        let snapshot = sealed(home.path());
        // A run step's shell is a login shell (`/bin/zsh -l -c`): the machine's own startup files
        // (`/etc/profile`, `/etc/zsh/*`) may define variables — the development machine's set `LANG` and
        // `DEBUGINFOD_URLS`. Those are the shell's, not inherited, so the names a clean login shell
        // defines by itself are not probed; every other ambient name still must not reach the child.
        let clean_login = std::process::Command::new("/bin/zsh")
            .args(["-l", "-c", "env"])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap_or_else(|error| panic!("a clean login shell runs: {error}"));
        let login_defined: std::collections::BTreeSet<String> =
            String::from_utf8_lossy(&clean_login.stdout)
                .lines()
                .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
                .collect();
        let ambient: Vec<String> = std::env::vars_os()
            .filter_map(|(name, _)| name.into_string().ok())
            .filter(|name| {
                !snapshot.contains_key(std::ffi::OsStr::new(name.as_str()))
                    && !login_defined.contains(name)
                    && !["_", "PWD", "OLDPWD", "SHLVL", "LOGNAME", "USER"].contains(&name.as_str())
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !name.starts_with(|c: char| c.is_ascii_digit())
            })
            .collect();
        assert!(
            !ambient.is_empty(),
            "the test process has ambient variables"
        );
        let probe = ambient.iter().fold(String::new(), |mut text, name| {
            use std::fmt::Write as _;
            let _ = write!(text, "test -z \"${{{name}-}}\" || exit 7; ");
            text
        });
        let spawned = spawn_run_step(request(&probe, &[], home.path()), &mut Urandom, &cancel);
        let mut spawned = match spawned {
            Ok(spawned) => spawned,
            Err(refusal) => panic!("a child exists: {refusal:?}"),
        };
        assert_eq!(
            terminal_of(&mut spawned).cause,
            TerminalCause::Exit(0),
            "no ambient variable reaches the child"
        );
    }

    #[test]
    fn a_result_file_replaced_by_a_link_or_removed_is_replaced_and_an_unreadable_one_is_unreadable()
    {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let file = dir.path().join("output");
        let made = std::fs::write(&file, "k=1\n");
        assert!(made.is_ok());
        let metadata = std::fs::metadata(&file).unwrap_or_else(|error| panic!("{error}"));
        let plan = || ResultPlan {
            dir: dir.path().to_path_buf(),
            file: file.clone(),
            dev: metadata.dev(),
            ino: metadata.ino(),
            uid: metadata.uid(),
            born: metadata.created().ok(),
            outputs: vec![ResultKey::parse("k").unwrap_or_else(|| panic!("a key"))],
        };
        assert!(plan().read().is_ok());
        assert!(std::fs::remove_file(&file).is_ok());
        assert_eq!(plan().read(), Err(ResultProblem::Replaced));
        assert!(std::os::unix::fs::symlink("/etc/hostname", &file).is_ok());
        assert_eq!(plan().read(), Err(ResultProblem::Replaced));
        assert!(std::fs::remove_file(&file).is_ok());
        assert!(std::fs::write(&file, "k=1\n").is_ok());
        assert_eq!(plan().read(), Err(ResultProblem::Replaced), "another inode");
        let alias = dir.path().join("alias");
        assert!(std::fs::remove_file(&file).is_ok());
        assert!(std::fs::write(&alias, "k=1\n").is_ok());
        let metadata = std::fs::metadata(&alias).unwrap_or_else(|error| panic!("{error}"));
        let same = || ResultPlan {
            dir: dir.path().to_path_buf(),
            file: file.clone(),
            dev: metadata.dev(),
            ino: metadata.ino(),
            uid: metadata.uid(),
            born: metadata.created().ok(),
            outputs: vec![ResultKey::parse("k").unwrap_or_else(|| panic!("a key"))],
        };
        assert!(std::os::unix::fs::symlink(&alias, &file).is_ok());
        assert_eq!(
            same().read(),
            Err(ResultProblem::Replaced),
            "a link back to the recorded inode is still a replacement"
        );
    }
}
