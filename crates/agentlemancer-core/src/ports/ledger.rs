//! The ledger port: [`LedgerReader`], the narrow read-only seam beside `HarnessAdapter`
//! (ADR-0049). No usage method lives on the adapter and no stub reader exists: a Harness with no
//! reader reads `NotYetObserved` without any demand.

use std::path::PathBuf;

use crate::domain::{HarnessKind, SessionId};
use crate::ledger::{LedgerReading, Reason, SourceGeneration};

/// The most new content bytes one `read` step may read (a chunk of a cold backfill).
pub const LEDGER_CHUNK_BYTES: u64 = 1 << 20;

/// How many bytes one `read` step may spend, verification and new content together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadBudget(u64);

impl ReadBudget {
    /// A budget of `bytes`.
    #[must_use]
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }

    /// The bytes.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// One read of one Session's ledger sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerRequest {
    /// The Session.
    pub session: SessionId,
    /// The folder the Session was started in.
    pub folder: PathBuf,
    /// What this step may read.
    pub budget: ReadBudget,
}

/// What one step cost: content bytes newly read, verification bytes re-read, and the bytes of
/// other Sessions' files read to prove which records are this Session's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReadCost {
    /// Bytes of new content read: this Session's own files only.
    pub content_bytes: u64,
    /// Bytes of the consumed prefix read again to prove it unchanged: this Session's own files
    /// only.
    pub verification_bytes: u64,
    /// Bytes of another Session's files read to prove which records are that Session's (Rule Fk,
    /// Rule Mo): never this Session's content, never its continuity verification (Rule Fp).
    pub ownership_bytes: u64,
}

/// What one `read` step answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerStep {
    /// Every source read to its current end of complete lines. Boxed: a reading is far larger
    /// than the other variant.
    Complete {
        /// The reading.
        reading: Box<LedgerReading>,
        /// What the step cost.
        cost: ReadCost,
    },
    /// A (re)build or a verification is under way; read again to continue it.
    InProgress {
        /// The generation being built.
        generation: SourceGeneration,
        /// What the step cost.
        cost: ReadCost,
        /// Bytes consumed so far in the file being read.
        read: u64,
        /// Bytes the file being read has now, or `None` when the reader has no byte size for what
        /// it reads (opencode reads rows, not a file).
        total: Option<u64>,
    },
}

/// Whether a failed read can succeed when repeated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// It may: the source may appear or the failure may pass.
    Retriable,
    /// It will not: the same bytes fail the same way.
    Terminal,
}

/// The reader boundary's error. Callers decide by variant and [`Self::retry`], never by text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LedgerReadError {
    /// The Session has no transcript on disk (yet).
    #[error("no transcript is recorded for this Session")]
    Absent,
    /// The transcript exists and could not be read.
    #[error("the transcript could not be read")]
    Unreadable {
        /// Whether repeating may succeed.
        retry: Retry,
    },
    /// A complete line is not what its record type is.
    #[error("record {line} could not be parsed")]
    Malformed {
        /// 1-based line of the main transcript, `0` for a subagent's.
        line: u64,
    },
    /// A record has a shape this reader does not know.
    #[error("record {line} has a shape this reader does not know")]
    Unsupported {
        /// 1-based line.
        line: u64,
    },
}

impl LedgerReadError {
    /// Absent → Retriable; Unreadable → its own; Malformed/Unsupported → Terminal (same bytes).
    #[must_use]
    pub const fn retry(&self) -> Retry {
        match self {
            Self::Absent => Retry::Retriable,
            Self::Unreadable { retry } => *retry,
            Self::Malformed { .. } | Self::Unsupported { .. } => Retry::Terminal,
        }
    }

    /// Absent → `NotRecorded`; Unreadable → `UnreadableSource`; Malformed → `MalformedRecord`;
    /// Unsupported → `UnsupportedFormat`.
    #[must_use]
    pub const fn reason(&self) -> Reason {
        match self {
            Self::Absent => Reason::NotRecorded,
            Self::Unreadable { .. } => Reason::UnreadableSource,
            Self::Malformed { .. } => Reason::MalformedRecord,
            Self::Unsupported { .. } => Reason::UnsupportedFormat,
        }
    }
}

/// The directories to watch, non-recursively, to hear a change to any source of one Session: each
/// an **existing** directory, sorted and deduplicated. One owned description of where a source can
/// appear, so the lane never invents a second path convention.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LedgerWatchPlan {
    /// The directories.
    pub dirs: Vec<PathBuf>,
    /// The paths whose change concerns the Session — the main transcript, the Session's own
    /// folder and its `subagents/` folder, existing or not. An event is the Session's when its path
    /// is one of these, an ancestor of one (a folder that appears or vanishes), or a direct child
    /// of a container. Owned here beside `dirs`, so no second path convention exists.
    pub sources: Vec<PathBuf>,
    /// Directories whose **direct children** concern the Session (Claude Code's `subagents/`, omp's
    /// Session folder and each folder under it). An event is the Session's when its path is a
    /// source, an ancestor of one, or a direct child of a container. Sorted, deduplicated; existing
    /// or not.
    pub containers: Vec<PathBuf>,
}

/// A read-only ledger source for one Harness (ADR-0049). Owned request, owned result; holds its
/// own cursors (`&mut self`); never writes, never spawns, never blocks on a harness.
pub trait LedgerReader: Send {
    /// Which Harness this reader speaks for.
    fn harness(&self) -> HarnessKind;

    /// One bounded step: reads at most `request.budget` bytes of the Session's sources and
    /// answers a complete reading or a step of progress toward one.
    ///
    /// # Errors
    ///
    /// [`LedgerReadError`], by variant: absent, unreadable, malformed or unsupported.
    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError>;

    /// Where a source of `request.session` is, or can appear (metadata only, no content). For
    /// Claude Code: the nearest existing ancestor directory of each of the main transcript's
    /// folder, the Session's own folder and its `subagents/` folder, and of each named
    /// predecessor's transcript — and `<claude_home>/projects` itself while no main transcript
    /// exists. omp: its Session folder and each folder under it, its parent's, and the models file
    /// and cache.
    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan;

    /// Releases every cursor of `session`.
    fn forget(&mut self, session: &SessionId);
}

/// The readers one lane drives, one per Harness (ADR-0050's 2026-10-28 addendum): the lane asks
/// for the reader of the Card's Harness and never invents an answer for one that is not
/// commissioned.
pub trait LedgerReaderSet {
    /// The reader for `harness`, if one is commissioned.
    fn reader_for(&mut self, harness: HarnessKind) -> Option<&mut dyn LedgerReader>;
}

/// Every sized reader is a set of one: the reader for its own Harness.
impl<R: LedgerReader> LedgerReaderSet for R {
    fn reader_for(&mut self, harness: HarnessKind) -> Option<&mut dyn LedgerReader> {
        if self.harness() == harness {
            Some(self)
        } else {
            None
        }
    }
}

/// Several readers, at most one per Harness.
pub struct LedgerReaders {
    readers: Vec<Box<dyn LedgerReader>>,
}

impl LedgerReaders {
    /// The set of `readers`.
    ///
    /// # Errors
    ///
    /// [`DuplicateLedgerReader`] when two readers speak for one Harness.
    pub fn new(readers: Vec<Box<dyn LedgerReader>>) -> Result<Self, DuplicateLedgerReader> {
        for (index, reader) in readers.iter().enumerate() {
            let harness = reader.harness();
            if readers[..index].iter().any(|r| r.harness() == harness) {
                return Err(DuplicateLedgerReader(harness));
            }
        }
        Ok(Self { readers })
    }

    /// The readers, for a caller that wraps each of them.
    #[must_use]
    pub fn into_readers(self) -> Vec<Box<dyn LedgerReader>> {
        self.readers
    }

    /// Whether a reader speaks for `harness`.
    #[must_use]
    pub fn commissioned(&self, harness: HarnessKind) -> bool {
        self.readers.iter().any(|r| r.harness() == harness)
    }
}

impl LedgerReaderSet for LedgerReaders {
    fn reader_for(&mut self, harness: HarnessKind) -> Option<&mut dyn LedgerReader> {
        let reader = self.readers.iter_mut().find(|r| r.harness() == harness)?;
        Some(reader.as_mut())
    }
}

/// Two readers were given for one Harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("two ledger readers speak for {0:?}")]
pub struct DuplicateLedgerReader(pub HarnessKind);

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test's failed `expect` is its failure, named by its message"
    )]

    use super::*;

    /// A reader that speaks for one Harness and answers nothing.
    struct Stub(HarnessKind);

    impl LedgerReader for Stub {
        fn harness(&self) -> HarnessKind {
            self.0
        }

        fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
            Err(LedgerReadError::Absent)
        }

        fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
            LedgerWatchPlan::default()
        }

        fn forget(&mut self, _session: &SessionId) {}
    }

    fn boxed(harness: HarnessKind) -> Box<dyn LedgerReader> {
        Box::new(Stub(harness))
    }

    #[test]
    fn a_set_refuses_two_readers_for_one_harness() {
        let duplicate = LedgerReaders::new(vec![
            boxed(HarnessKind::Opencode),
            boxed(HarnessKind::ClaudeCode),
            boxed(HarnessKind::Opencode),
        ])
        .err();
        assert_eq!(
            duplicate,
            Some(DuplicateLedgerReader(HarnessKind::Opencode))
        );
    }

    #[test]
    fn a_set_answers_only_for_the_harnesses_it_has() {
        let mut set = LedgerReaders::new(vec![
            boxed(HarnessKind::ClaudeCode),
            boxed(HarnessKind::Opencode),
        ])
        .expect("two distinct Harnesses");
        for (harness, commissioned) in [
            (HarnessKind::ClaudeCode, true),
            (HarnessKind::Opencode, true),
            (HarnessKind::Omp, false),
        ] {
            assert_eq!(set.commissioned(harness), commissioned);
            let reader = set.reader_for(harness);
            assert_eq!(reader.is_some(), commissioned);
            if let Some(reader) = reader {
                assert_eq!(reader.harness(), harness, "the reader of its own Harness");
            }
        }
    }

    #[test]
    fn a_lone_reader_is_a_set_of_one() {
        let mut reader = Stub(HarnessKind::Opencode);
        assert!(reader.reader_for(HarnessKind::Opencode).is_some());
        assert!(reader.reader_for(HarnessKind::ClaudeCode).is_none());
    }
}
