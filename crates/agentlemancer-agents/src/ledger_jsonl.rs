//! The shared bounded JSONL cursor (ADR-0049) and the read-only source boundary
//! every ledger byte goes through.
//!
//! **Rule Jc — the whole consumed prefix is proved before it is reused** (for a harness whose
//! append-only behaviour is not proved natively: [`ContinuityProof::WholePrefix`]). Metadata and fixed
//! windows are not proof: an early record rewritten while the last bytes before the old end are
//! untouched and a line is appended is an *append* to any window or mtime test, and mixes the old
//! aggregate with the new source. The only proof is the bytes: a refresh re-reads `[0, read_to)`
//! (in pieces within the step's budget, so a large prefix is proved across steps and the caller's
//! chunks keep keys answered) against a running FNV-1a 64 hash, and rebuilds on a mismatch.
//!
//! A step in a build that is not at the end yet **continues** without verifying (re-proving the
//! prefix at every chunk would make a backfill quadratic); what that leaves unproved is closed by
//! the lane's Rule Lc (the cycle is stamped when it began, so a change heard meanwhile drops its
//! settling answer and the next cycle verifies). A source error discards the cursor, so an error
//! mid-build never leaves an unproved prefix to continue.
//!
//! **Rule Jb — the bounded continuity check** (ADR-0050, 2026-10-29; a harness whose append-only
//! behaviour is proved natively: [`ContinuityProof::BoundedTail`]). A refresh checks the same file
//! identity `(dev, ino)`, a length not below the consumed end, and the last
//! `min(`[`BOUNDED_TAIL_BYTES`]`, read_to)` consumed bytes against the bytes the cursor kept of them;
//! anything else rebuilds. A rewrite of consumed bytes *outside* that window, on the same inode and at
//! the same or a larger size, is not seen: the accepted residual of a proved append-only harness.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

use agentlemancer_core::ports::{ReadCost, Retry};

/// The longest line the cursor holds; a longer one is [`LineEvent::Overlong`].
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// The size of one positional read.
const PIECE: usize = 64 * 1024;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// FNV-1a 64 over `bytes`, continuing from `hash` (start with the offset basis `0xcbf29ce484222325`).
#[must_use]
pub const fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        hash ^= bytes[i] as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
        i += 1;
    }
    hash
}

/// Device, inode, length, modification and change times and whether it is a regular file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceMeta {
    /// The device.
    pub dev: u64,
    /// The inode: the identity a replacement changes.
    pub ino: u64,
    /// The length in bytes.
    pub len: u64,
    /// Whether it is a regular file.
    pub is_file: bool,
    /// The modification time, in nanoseconds since the epoch.
    pub mtime_ns: i128,
    /// The status-change time, in nanoseconds since the epoch (a rewrite that restores `mtime`
    /// still moves it).
    pub ctime_ns: i128,
}

fn meta_of(meta: &fs::Metadata) -> SourceMeta {
    SourceMeta {
        dev: meta.dev(),
        ino: meta.ino(),
        len: meta.len(),
        is_file: meta.is_file(),
        mtime_ns: i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec()),
        ctime_ns: i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec()),
    }
}

/// Read-only access to the files a ledger reads. No write, no create and no rename exists on it:
/// the observer never writes a harness file.
pub trait SourceFs: Send + Sync {
    /// `stat` (follows links, like `std::fs::metadata`): device, inode, length, regular-file flag.
    ///
    /// # Errors
    ///
    /// The `io::Error` of the `stat`.
    fn metadata(&self, path: &Path) -> io::Result<SourceMeta>;

    /// The names (not paths) of `dir`'s entries, unsorted. A missing folder is `NotFound`.
    ///
    /// # Errors
    ///
    /// The `io::Error` of the listing.
    fn read_dir(&self, dir: &Path) -> io::Result<Vec<OsString>>;

    /// Opens read-only. The handle is dropped at the end of the step that opened it.
    ///
    /// # Errors
    ///
    /// The `io::Error` of the open.
    fn open(&self, path: &Path) -> io::Result<Box<dyn SourceFile>>;
}

/// One open source file.
pub trait SourceFile {
    /// `fstat` of this handle (the identity of what is being read, not of the name).
    ///
    /// # Errors
    ///
    /// The `io::Error` of the `fstat`.
    fn metadata(&self) -> io::Result<SourceMeta>;

    /// Reads at most `buf.len()` bytes at `offset` (a positional read: no seek state). `0` = end.
    ///
    /// # Errors
    ///
    /// The `io::Error` of the read.
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// The production source: `std::fs`, nothing more.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFs;

struct RealFile(fs::File);

impl SourceFs for RealFs {
    fn metadata(&self, path: &Path) -> io::Result<SourceMeta> {
        fs::metadata(path).map(|m| meta_of(&m))
    }

    fn read_dir(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect()
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn SourceFile>> {
        use std::os::unix::fs::OpenOptionsExt as _;

        // Non-blocking, so a FIFO (or a device) swapped in for a transcript at any moment cannot
        // park the caller waiting for a writer; the handle's own `fstat` then refuses it as
        // `NotAFile`. A regular file ignores the flag.
        let file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK)
            .open(path)?;
        Ok(Box::new(RealFile(file)))
    }
}

/// `O_NONBLOCK` for the platforms this crate supports (macOS and Linux). `std` exposes no name
/// for it and this crate forbids `unsafe` and takes no `libc`.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0o4000;

impl SourceFile for RealFile {
    fn metadata(&self) -> io::Result<SourceMeta> {
        self.0.metadata().map(|m| meta_of(&m))
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.0.read_at(buf, offset) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                other => return other,
            }
        }
    }
}

/// How a step's bytes related to what the cursor had consumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Continuity {
    /// The first step over this cursor.
    Fresh,
    /// The consumed prefix was proved (or the build continued) and bytes were read on.
    Appended,
    /// The consumed prefix was proved and nothing was appended.
    Unchanged,
    /// The prefix did not prove (replacement, truncation, rewrite): everything was dropped and
    /// the source is being read from byte 0 again.
    Rebuild,
}

/// What the cursor hands its sink.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEvent<'a> {
    /// Everything handed before is void: a build from byte 0 begins.
    Reset,
    /// One complete line, without its newline; `number` is 1-based.
    Line {
        /// 1-based line number.
        number: u64,
        /// The line's bytes.
        bytes: &'a [u8],
    },
    /// A complete line longer than [`MAX_LINE_BYTES`], dropped.
    Overlong {
        /// 1-based line number.
        number: u64,
    },
}

/// What one step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepReport {
    /// How the step began.
    pub continuity: Continuity,
    /// What it read.
    pub cost: ReadCost,
    /// Whether the cursor has reached the file's length as it was at the step's start.
    pub done: bool,
    /// Bytes consumed, the partial suffix included.
    pub read_to: u64,
    /// The file's length at the step's start.
    pub len: u64,
}

/// The source boundary's error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SourceError {
    /// No file at the path.
    #[error("no file at the source's path")]
    Absent,
    /// Something is there that is not a regular file.
    #[error("the source is not a regular file")]
    NotAFile,
    /// Opening or reading failed.
    #[error("the source could not be read: {kind:?}")]
    Unreadable {
        /// The `io` error kind.
        kind: io::ErrorKind,
        /// Whether repeating may succeed.
        retry: Retry,
    },
}

impl SourceError {
    /// Classifies one `io::Error`: only a missing file is `Absent`; only transient kinds retry.
    #[must_use]
    pub fn from_io(error: &io::Error) -> Self {
        if error.kind() == io::ErrorKind::NotFound {
            return Self::Absent;
        }
        let retry = match error.kind() {
            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                Retry::Retriable
            }
            _ => Retry::Terminal,
        };
        Self::Unreadable {
            kind: error.kind(),
            retry,
        }
    }
}

/// Why a chunk of a regular file could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum RegularReadError {
    /// Absent, not a regular file, or unreadable.
    #[error("{0}")]
    Source(#[from] SourceError),
    /// The file's identity moved between the `stat` and this read.
    #[error("the file changed while it was read")]
    Changed,
}

/// `open` (`O_NONBLOCK`) and `fstat` a path: the identity a chunked read is checked against.
/// Absent → [`SourceError::Absent`]; not a regular file (a FIFO, a device, a directory) →
/// [`SourceError::NotAFile`], before any `read`; another error → `Unreadable`. Reads no byte.
///
/// # Errors
///
/// [`SourceError`], as above.
pub fn stat_regular(fs: &dyn SourceFs, path: &Path) -> Result<SourceMeta, SourceError> {
    let file = fs.open(path).map_err(|e| SourceError::from_io(&e))?;
    let meta = file.metadata().map_err(|e| SourceError::from_io(&e))?;
    if meta.is_file {
        Ok(meta)
    } else {
        Err(SourceError::NotAFile)
    }
}

/// Whether two stats are of one unchanged file: `(dev, ino, len, mtime_ns, ctime_ns)`.
#[must_use]
pub fn same_identity(a: &SourceMeta, b: &SourceMeta) -> bool {
    (a.dev, a.ino, a.len, a.mtime_ns, a.ctime_ns) == (b.dev, b.ino, b.len, b.mtime_ns, b.ctime_ns)
}

/// Up to `want` bytes at `offset` of a regular file whose `fstat` must still equal `expected` in
/// `(dev, ino, len, mtime_ns, ctime_ns)` (else `Changed`; a file that ends early returns what it
/// had, and the caller's final identity re-check decides): **one step's slice** of a side file.
/// Never reads past `expected.len`.
///
/// # Errors
///
/// [`RegularReadError`]: the source's own errors, or `Changed`.
pub fn read_chunk(
    fs: &dyn SourceFs,
    path: &Path,
    expected: &SourceMeta,
    offset: u64,
    want: u64,
) -> Result<Vec<u8>, RegularReadError> {
    let mut file = fs.open(path).map_err(|e| SourceError::from_io(&e))?;
    let meta = file.metadata().map_err(|e| SourceError::from_io(&e))?;
    if !meta.is_file {
        return Err(SourceError::NotAFile.into());
    }
    if !same_identity(&meta, expected) {
        return Err(RegularReadError::Changed);
    }
    let take = want.min(expected.len.saturating_sub(offset));
    let Ok(take) = usize::try_from(take) else {
        return Err(RegularReadError::Changed);
    };
    let mut out = vec![0_u8; take];
    let mut filled = 0;
    while filled < take {
        let end = take.min(filled + PIECE);
        let at = offset + filled as u64;
        match file.read_at(at, &mut out[filled..end]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) => return Err(SourceError::from_io(&e).into()),
        }
    }
    out.truncate(filled);
    Ok(out)
}

/// How a refresh proves that what the cursor consumed is still on disk (ADR-0050, 2026-10-29).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuityProof {
    /// Rule Jc: the whole consumed prefix is re-read against its hash (a harness whose append-only
    /// behaviour is not proved natively).
    WholePrefix,
    /// Rule Jb: same `(dev, ino)`, a length not below the consumed end, and the last
    /// `min(BOUNDED_TAIL_BYTES, read_to)` consumed bytes unchanged — for a harness whose append-only
    /// behaviour is proved natively.
    BoundedTail,
}

/// The most bytes a [`ContinuityProof::BoundedTail`] refresh re-reads (the operator's calibration,
/// 2026-10-29).
pub const BOUNDED_TAIL_BYTES: u64 = 4096;

/// [`BOUNDED_TAIL_BYTES`] as a buffer length.
const TAIL_CAP: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The previous step reached the length: a refresh verifies first.
    Idle,
    /// Re-proving the consumed window (`[0, read_to)` for Rule Jc, the last
    /// [`BOUNDED_TAIL_BYTES`] for Rule Jb): `pos` is the next offset to re-read, `hash` the running
    /// FNV-1a of the bytes re-read so far (Rule Jc only).
    Verifying { pos: u64, hash: u64 },
    /// A build that has not reached the length yet.
    Building,
}

/// A cursor over one append-only JSONL file.
#[derive(Debug)]
pub struct JsonlCursor {
    proof: ContinuityProof,
    /// The last `min(BOUNDED_TAIL_BYTES, read_to)` consumed bytes (Rule Jb only; empty otherwise).
    tail: Vec<u8>,
    ident: Option<(u64, u64)>,
    offset: u64,
    lines: u64,
    suffix: Vec<u8>,
    overlong: bool,
    read_to: u64,
    hash: u64,
    phase: Phase,
}

impl JsonlCursor {
    /// A cursor that has consumed nothing and proves continuity by `proof`.
    #[must_use]
    pub fn new(proof: ContinuityProof) -> Self {
        Self {
            proof,
            tail: Vec::new(),
            ident: None,
            offset: 0,
            lines: 0,
            suffix: Vec::new(),
            overlong: false,
            read_to: 0,
            hash: FNV_OFFSET,
            phase: Phase::Idle,
        }
    }

    /// How this cursor proves continuity.
    #[must_use]
    pub const fn proof(&self) -> ContinuityProof {
        self.proof
    }

    /// Bytes of complete lines consumed.
    #[must_use]
    pub const fn offset(&self) -> u64 {
        self.offset
    }

    /// Complete lines consumed.
    #[must_use]
    pub const fn lines(&self) -> u64 {
        self.lines
    }

    /// Bytes consumed, the partial suffix included.
    #[must_use]
    pub const fn read_to(&self) -> u64 {
        self.read_to
    }

    /// The `(device, inode)` the cursor consumed, if it consumed anything.
    #[must_use]
    pub const fn ident(&self) -> Option<(u64, u64)> {
        self.ident
    }

    /// Whether a re-proof of the consumed prefix is under way and unfinished: what the cursor
    /// has handed its sink so far is then not yet proved to be what is on disk.
    #[must_use]
    pub const fn verifying(&self) -> bool {
        matches!(self.phase, Phase::Verifying { .. })
    }

    /// One step over `path`: open read-only, `fstat`, decide continuity, spend at most `budget`
    /// bytes (verification and new content together), hand every completed line to `sink`.
    ///
    /// # Errors
    ///
    /// [`SourceError`]: no file, not a regular file, or a failed open or read. The cursor is
    /// then discarded: the next step is `Fresh` from byte 0 and its first event is `Reset`.
    pub fn step(
        &mut self,
        fs: &dyn SourceFs,
        path: &Path,
        budget: u64,
        sink: &mut dyn FnMut(LineEvent<'_>),
    ) -> Result<StepReport, SourceError> {
        let result = self.step_inner(fs, path, budget.max(1), sink);
        if result.is_err() {
            *self = Self::new(self.proof);
        }
        result
    }

    fn reset(&mut self, ident: (u64, u64), sink: &mut dyn FnMut(LineEvent<'_>)) {
        *self = Self::new(self.proof);
        self.ident = Some(ident);
        self.phase = Phase::Building;
        sink(LineEvent::Reset);
    }

    fn step_inner(
        &mut self,
        fs: &dyn SourceFs,
        path: &Path,
        budget: u64,
        sink: &mut dyn FnMut(LineEvent<'_>),
    ) -> Result<StepReport, SourceError> {
        let mut file = fs.open(path).map_err(|e| SourceError::from_io(&e))?;
        let meta = file.metadata().map_err(|e| SourceError::from_io(&e))?;
        if !meta.is_file {
            return Err(SourceError::NotAFile);
        }
        let ident = (meta.dev, meta.ino);
        let mut cost = ReadCost::default();
        let mut left = budget;
        let mut buf = vec![0_u8; PIECE];
        let mut continuity;

        if self.ident.is_none() {
            continuity = Continuity::Fresh;
            self.reset(ident, sink);
        } else if self.ident != Some(ident) || meta.len < self.read_to {
            continuity = Continuity::Rebuild;
            self.reset(ident, sink);
        } else {
            continuity = Continuity::Unchanged;
        }

        // Rule Jc 4 / Rule Jb: a refresh proves the consumed window before anything is reused.
        let window_start = match self.proof {
            ContinuityProof::WholePrefix => 0,
            ContinuityProof::BoundedTail => self.read_to - self.tail.len() as u64,
        };
        if self.phase == Phase::Idle {
            self.phase = Phase::Verifying {
                pos: window_start,
                hash: FNV_OFFSET,
            };
        }
        if let Phase::Verifying { mut pos, mut hash } = self.phase {
            let mut proved = true;
            while pos < self.read_to && left > 0 {
                let want = usize::try_from((self.read_to - pos).min(left))
                    .unwrap_or(PIECE)
                    .min(PIECE);
                let n = file
                    .read_at(pos, &mut buf[..want])
                    .map_err(|e| SourceError::from_io(&e))?;
                if n == 0 {
                    break;
                }
                match self.proof {
                    ContinuityProof::WholePrefix => hash = fnv1a(hash, &buf[..n]),
                    ContinuityProof::BoundedTail => {
                        // `pos - window_start < tail.len()` and `n <= read_to - pos`: in range.
                        let at = usize::try_from(pos - window_start).unwrap_or(usize::MAX);
                        proved = self.tail.get(at..at + n) == Some(&buf[..n]);
                    }
                }
                pos += n as u64;
                left -= n as u64;
                cost.verification_bytes += n as u64;
                if !proved {
                    break;
                }
            }
            if proved && pos < self.read_to && left == 0 {
                self.phase = Phase::Verifying { pos, hash };
                return Ok(StepReport {
                    continuity,
                    cost,
                    done: false,
                    read_to: self.read_to,
                    len: meta.len,
                });
            }
            let whole_hash_ok = self.proof == ContinuityProof::BoundedTail || hash == self.hash;
            if !proved || pos < self.read_to || !whole_hash_ok {
                // The bytes under the consumed window are not the bytes consumed.
                continuity = Continuity::Rebuild;
                self.reset(ident, sink);
            } else {
                self.phase = Phase::Idle;
            }
        }

        // Rule Jc 5/6: read on from the consumed end to the length of the step's start.
        if self.phase == Phase::Idle && meta.len > self.read_to {
            if continuity == Continuity::Unchanged {
                continuity = Continuity::Appended;
            }
            self.phase = Phase::Building;
        } else if self.phase == Phase::Building && continuity == Continuity::Unchanged {
            continuity = Continuity::Appended;
        }
        self.read_on(&mut *file, meta.len, left, &mut buf, &mut cost, sink)?;
        let done = self.read_to >= meta.len;
        if done {
            self.phase = Phase::Idle;
        }
        Ok(StepReport {
            continuity,
            cost,
            done,
            read_to: self.read_to,
            len: meta.len,
        })
    }

    /// Reads from the consumed end towards `len` while the budget `left` lasts, handing what it
    /// reads to the fold (Rule Jc 6).
    fn read_on(
        &mut self,
        file: &mut dyn SourceFile,
        len: u64,
        mut left: u64,
        buf: &mut [u8],
        cost: &mut ReadCost,
        sink: &mut dyn FnMut(LineEvent<'_>),
    ) -> Result<(), SourceError> {
        while self.phase == Phase::Building && self.read_to < len && left > 0 {
            let want = usize::try_from((len - self.read_to).min(left))
                .unwrap_or(PIECE)
                .min(PIECE);
            let n = file
                .read_at(self.read_to, &mut buf[..want])
                .map_err(|e| SourceError::from_io(&e))?;
            if n == 0 {
                break;
            }
            cost.content_bytes += n as u64;
            left -= n as u64;
            self.consume(&buf[..n], sink);
        }
        Ok(())
    }

    /// Keeps the last [`BOUNDED_TAIL_BYTES`] of everything consumed (Rule Jb).
    fn keep_tail(&mut self, bytes: &[u8]) {
        let cap = TAIL_CAP;
        if bytes.len() >= cap {
            self.tail.clear();
            self.tail.extend_from_slice(&bytes[bytes.len() - cap..]);
        } else {
            self.tail.extend_from_slice(bytes);
            if self.tail.len() > cap {
                self.tail.drain(..self.tail.len() - cap);
            }
        }
    }

    /// Hashes (Rule Jc) or keeps the tail of (Rule Jb) `bytes` and hands every line they complete to
    /// `sink`. Bytes split on `\n` only:
    /// chunk and UTF-8 boundaries are byte boundaries; a line is decoded whole by the fold.
    fn consume(&mut self, bytes: &[u8], sink: &mut dyn FnMut(LineEvent<'_>)) {
        match self.proof {
            ContinuityProof::WholePrefix => self.hash = fnv1a(self.hash, bytes),
            ContinuityProof::BoundedTail => self.keep_tail(bytes),
        }
        let base = self.read_to;
        self.read_to += bytes.len() as u64;
        let mut start = 0;
        while let Some(found) = bytes[start..].iter().position(|b| *b == b'\n') {
            let end = start + found;
            let number = self.lines + 1;
            let segment = &bytes[start..end];
            if self.overlong || self.suffix.len() + segment.len() > MAX_LINE_BYTES {
                self.overlong = false;
                self.suffix.clear();
                sink(LineEvent::Overlong { number });
            } else if self.suffix.is_empty() {
                sink(LineEvent::Line {
                    number,
                    bytes: segment,
                });
            } else {
                self.suffix.extend_from_slice(segment);
                sink(LineEvent::Line {
                    number,
                    bytes: &self.suffix,
                });
                self.suffix.clear();
            }
            self.lines = number;
            self.offset = base + end as u64 + 1;
            start = end + 1;
        }
        let tail = &bytes[start..];
        if self.overlong {
            return;
        }
        if self.suffix.len() + tail.len() > MAX_LINE_BYTES {
            self.overlong = true;
            self.suffix = Vec::new();
        } else {
            self.suffix.extend_from_slice(tail);
        }
    }
}

#[cfg(test)]
mod tests;
