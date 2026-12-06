//! The desk instrument's per-path read counters (Arc 20 slice 1, ADR-0050; the
//! operator's ruling R4 a). Included by `tests/ledger_efficiency.rs` through `#[path]`.
//!
//! **What this is.** P6/P8 step 2 asks for fixture-owned read counters by path and
//! category. They are had where the reads happen: the Claude reader reads every file and listing
//! through the narrow, read-only `SourceFs` trait, and [`CountingFs`] is the one
//! implementor besides `RealFs` — a counting source this file owns. The instrument then drives the
//! **real** Claude reader and the **real** lane driver (`LedgerDriver`) in its own
//! thread over the estate, read-only, and reads the tallies. No counter exists in production code,
//! none is gated by an environment variable or a Cargo feature, and nothing is traced.
//!
//! **Categories come from `(file identity, offset, length)` alone** — never from the reader's own
//! report — so the reader's `ReadCost` can be checked against them ([`Probe::run`] fails by name when
//! they disagree):
//!
//! - `cold`: bytes read while the file identity's first pass has not yet reached the length it had
//!   when first opened;
//! - `appended`: bytes beyond the high-water mark after that pass;
//! - `verification`: bytes re-read below the high-water mark;
//!
//! and a replaced file (a new `(dev, ino)`) or a shorter one starts again as `cold`. The calls
//! (`opens`, `reads`, `metadata`, `listings`) are counted as `other`.

#![expect(
    dead_code,
    reason = "not every reader helper is called by the measurements compiled in"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use agentlemancer_agents::claude_code::ClaudeLedgerReader;
use agentlemancer_agents::ledger_jsonl::{RealFs, SourceFile, SourceFs, SourceMeta};
use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};
use agentlemancer_agents::opencode::{OpencodeLedgerReader, OpencodeLedgerRoots};
use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    LaneCommand, LedgerDemand, LedgerReading, LedgerRequestId, LedgerTarget,
};
use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use anyhow::{Context as _, Result, bail};

/// The logical bytes the **calling thread** has read (`/proc/thread-self/io` `rchar`), net of the
/// read of that file itself. The reader under measurement runs on the calling thread, so the
/// parallel tests of this binary cannot add to it; it is the one exact counter for reads that do not
/// go through [`CountingFs`] (`SQLite`'s database, WAL and `-shm`, the models file, the catalog).
pub fn thread_rchar() -> Result<u64> {
    let text = std::fs::read_to_string("/proc/thread-self/io")
        .context("/proc/thread-self/io is unreadable: SQLite's reads cannot be counted")?;
    text.lines()
        .find_map(|line| line.strip_prefix("rchar:"))
        .and_then(|rest| rest.trim().parse().ok())
        .context("/proc/thread-self/io has no rchar counter")
}

/// What `work` read on this thread, in logical bytes, with the counter's own read subtracted.
pub fn thread_rchar_during<T>(work: impl FnOnce() -> T) -> Result<(T, u64)> {
    let first = thread_rchar()?;
    let second = thread_rchar()?;
    let overhead = second - first;
    let out = work();
    let third = thread_rchar()?;
    Ok((out, third.saturating_sub(second).saturating_sub(overhead)))
}

/// What one path cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PathTally {
    pub cold: u64,
    pub appended: u64,
    pub verification: u64,
    pub opens: u64,
    pub reads: u64,
}

impl PathTally {
    fn minus(self, start: Self) -> Self {
        Self {
            cold: self.cold.saturating_sub(start.cold),
            appended: self.appended.saturating_sub(start.appended),
            verification: self.verification.saturating_sub(start.verification),
            opens: self.opens.saturating_sub(start.opens),
            reads: self.reads.saturating_sub(start.reads),
        }
    }

    /// Bytes of new content (what a reader's `ReadCost::content_bytes` says).
    pub fn content(self) -> u64 {
        self.cold + self.appended
    }
}

/// The identity-and-offset state the classification needs, per path.
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    ident: Option<(u64, u64)>,
    first_len: u64,
    high_water: u64,
}

#[derive(Debug, Default)]
struct Tally {
    paths: BTreeMap<PathBuf, PathTally>,
    seen: BTreeMap<PathBuf, Seen>,
    metadata: u64,
    listings: u64,
}

fn lock(tally: &Mutex<Tally>) -> MutexGuard<'_, Tally> {
    tally
        .lock()
        .expect("the tally is never held across a panic")
}

/// A counting `SourceFs`: `std::fs` through [`RealFs`], every call and byte tallied by path.
#[derive(Debug, Clone, Default)]
pub struct CountingFs {
    tally: Arc<Mutex<Tally>>,
}

/// A copy of the cumulative tallies.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    paths: BTreeMap<PathBuf, PathTally>,
    metadata: u64,
    listings: u64,
}

impl CountingFs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Every path's tally so far, with the call counts.
    pub fn snapshot(&self) -> Snapshot {
        let tally = lock(&self.tally);
        Snapshot {
            paths: tally.paths.clone(),
            metadata: tally.metadata,
            listings: tally.listings,
        }
    }
}

impl SourceFs for CountingFs {
    fn metadata(&self, path: &Path) -> io::Result<SourceMeta> {
        lock(&self.tally).metadata += 1;
        RealFs.metadata(path)
    }

    fn read_dir(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        lock(&self.tally).listings += 1;
        RealFs.read_dir(dir)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn SourceFile>> {
        let file = RealFs.open(path)?;
        let meta = file.metadata()?;
        {
            let mut tally = lock(&self.tally);
            tally.paths.entry(path.to_path_buf()).or_default().opens += 1;
            let seen = tally.seen.entry(path.to_path_buf()).or_default();
            let ident = Some((meta.dev, meta.ino));
            if seen.ident != ident || meta.len < seen.high_water {
                *seen = Seen {
                    ident,
                    first_len: meta.len,
                    high_water: 0,
                };
            }
        }
        Ok(Box::new(CountingFile {
            path: path.to_path_buf(),
            inner: file,
            tally: Arc::clone(&self.tally),
        }))
    }
}

struct CountingFile {
    path: PathBuf,
    inner: Box<dyn SourceFile>,
    tally: Arc<Mutex<Tally>>,
}

impl SourceFile for CountingFile {
    fn metadata(&self) -> io::Result<SourceMeta> {
        self.inner.metadata()
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read_at(offset, buf)?;
        let end = offset + n as u64;
        let mut tally = lock(&self.tally);
        let seen = tally.seen.entry(self.path.clone()).or_default();
        let (first_len, high) = (seen.first_len, seen.high_water);
        seen.high_water = high.max(end);
        let verification = end.min(high).saturating_sub(offset);
        let new_from = offset.max(high);
        let new = end.saturating_sub(new_from);
        let cold = end.min(first_len).saturating_sub(new_from);
        let path = tally.paths.entry(self.path.clone()).or_default();
        path.reads += 1;
        path.verification += verification;
        path.cold += cold;
        path.appended += new - cold;
        Ok(n)
    }
}

/// What one window read, per path, and what the reader said it read.
#[derive(Debug, Clone, Default)]
pub struct WindowReads {
    pub per_path: BTreeMap<PathBuf, PathTally>,
    pub metadata: u64,
    pub listings: u64,
    /// The sum of every step's `ReadCost` as the reader reported it.
    pub reported: ReadCost,
    pub steps: u64,
    /// Bytes this thread read in the window **outside** the counting source (`SQLite`'s database,
    /// WAL and `-shm`, omp's models file and model cache, opencode's config and catalog): the
    /// thread's `rchar` less what the counting source saw: the **aggregate**. No tracer exists, so a
    /// path's share of it is found by exclusion ([`Probe::attribute_outside`], ADR-0050).
    pub outside_fs: u64,
    /// The Sessions a reader answered `Complete` for in this window.
    pub completed: BTreeSet<SessionId>,
    /// The Sessions a reader answered an error for in this window, with the error.
    pub failed: Vec<(SessionId, String)>,
}

impl WindowReads {
    /// Every path summed.
    pub fn total(&self) -> PathTally {
        self.per_path
            .values()
            .fold(PathTally::default(), |a, p| PathTally {
                cold: a.cold + p.cold,
                appended: a.appended + p.appended,
                verification: a.verification + p.verification,
                opens: a.opens + p.opens,
                reads: a.reads + p.reads,
            })
    }

    /// The table the protocol publishes: one row per path with its categories, then the calls.
    pub fn render(&self, window: &str) -> String {
        let mut out = String::new();
        for (path, t) in &self.per_path {
            if *t == PathTally::default() {
                continue;
            }
            let _ = writeln!(
                out,
                "in-process {window:<8} {:<60} cold {:>10} appended {:>10} verification {:>10} (opens {}, reads {})",
                path.display(),
                t.cold,
                t.appended,
                t.verification,
                t.opens,
                t.reads
            );
        }
        let _ = writeln!(
            out,
            "in-process {window:<8} other: metadata calls {}, listings {}, {} step(s); reader reported content {} verification {} ownership {}; read outside the counting source (SQLite, models files, catalog) {}; {} Session(s) complete, {} failed",
            self.metadata,
            self.listings,
            self.steps,
            self.reported.content_bytes,
            self.reported.verification_bytes,
            self.reported.ownership_bytes,
            self.outside_fs,
            self.completed.len(),
            self.failed.len()
        );
        out
    }

    /// The Sessions of `demanded` that did not complete in this window.
    pub fn missing(&self, demanded: &[SessionId]) -> Vec<SessionId> {
        demanded
            .iter()
            .filter(|session| !self.completed.contains(*session))
            .cloned()
            .collect()
    }
}

/// What the recording reader saw answered: the Sessions completed and failed, and each completed
/// Session's last reading.
#[derive(Default)]
pub struct Outcomes {
    completed: Vec<SessionId>,
    failed: Vec<(SessionId, String)>,
    readings: BTreeMap<SessionId, LedgerReading>,
}

/// A reader wrapper that records every step's reported cost (the cross-check's other side) and the
/// outcome of every Session it was asked for.
pub struct Recording<R> {
    inner: R,
    costs: Arc<Mutex<Vec<ReadCost>>>,
    outcomes: Arc<Mutex<Outcomes>>,
}

impl<R: LedgerReader> LedgerReader for Recording<R> {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let step = match self.inner.read(request) {
            Ok(step) => step,
            Err(error) => {
                self.outcomes
                    .lock()
                    .expect("outcomes")
                    .failed
                    .push((request.session.clone(), format!("{error:?}")));
                return Err(error);
            }
        };
        let cost = match &step {
            LedgerStep::Complete { cost, .. } | LedgerStep::InProgress { cost, .. } => *cost,
        };
        self.costs.lock().expect("costs").push(cost);
        if let LedgerStep::Complete { reading, .. } = &step {
            let mut outcomes = self.outcomes.lock().expect("outcomes");
            outcomes.completed.push(request.session.clone());
            outcomes
                .readings
                .insert(request.session.clone(), reading.as_ref().clone());
        }
        Ok(step)
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        self.inner.forget(session);
    }
}

/// The real lane driver over a reader whose reads are counted. Time is data: the probe's clock is
/// advanced to the instant a gated step names, never slept.
pub struct Probe<R: LedgerReader> {
    reader: Recording<R>,
    fs: CountingFs,
    driver: LedgerDriver,
    costs: Arc<Mutex<Vec<ReadCost>>>,
    outcomes: Arc<Mutex<Outcomes>>,
    /// Whether every byte the reader reads goes through `fs` (the Claude reader); false for a reader
    /// with `SQLite` or side files (omp's models cache, opencode), whose own report is then checked
    /// against the thread's `rchar` instead.
    through_fs: bool,
    demanded: Vec<SessionId>,
    now: u64,
    request: u64,
}

impl Probe<ClaudeLedgerReader> {
    /// The real Claude reader over `claude_home`, reading through `fs`.
    pub fn claude(claude_home: &Path, fs: CountingFs) -> Self {
        let reader = ClaudeLedgerReader::with_fs(claude_home.to_path_buf(), Box::new(fs.clone()));
        Self::with(reader, fs)
    }
}

impl Probe<OmpLedgerReader> {
    /// The real omp reader over the agent dir `agent_dir`, reading its session files through `fs`
    /// (Arc 20 slice 3; its `models.db` is read by `SQLite`, outside `fs`, and is counted by the
    /// process's own `rchar` beside the table).
    pub fn omp(agent_dir: &Path, fs: CountingFs) -> Self {
        let reader = OmpLedgerReader::with_fs(
            OmpLedgerRoots {
                agent_dir: agent_dir.to_path_buf(),
            },
            Box::new(fs.clone()),
        );
        Self::with(reader, fs)
    }
}

impl Probe<OpencodeLedgerReader> {
    /// The real opencode reader over `roots`. It reads its database, WAL and side files itself
    /// (`SQLite` takes no `SourceFs`): the window's reads are the thread's `rchar` outside `fs`.
    pub fn opencode(roots: OpencodeLedgerRoots) -> Self {
        Self::with(OpencodeLedgerReader::new(roots), CountingFs::new()).reading_outside_fs()
    }
}

impl<R: LedgerReader> Probe<R> {
    /// Declares that the reader reads outside `fs` (`SQLite`, side files): its own report is then
    /// only bounded by what the thread read, never compared with the counting source's bytes.
    pub fn reading_outside_fs(mut self) -> Self {
        self.through_fs = false;
        self
    }
}

impl<R: LedgerReader> Probe<R> {
    /// `reader` — which reads its session files only through `fs` — driven by the real lane driver.
    /// A reader that also reads outside `fs` (omp's models cache) has its extra reads in the
    /// window's `outside_fs`.
    pub fn with(reader: R, fs: CountingFs) -> Self {
        let costs = Arc::new(Mutex::new(Vec::new()));
        let outcomes = Arc::new(Mutex::new(Outcomes::default()));
        Self {
            reader: Recording {
                inner: reader,
                costs: Arc::clone(&costs),
                outcomes: Arc::clone(&outcomes),
            },
            fs,
            driver: LedgerDriver::new(),
            costs,
            outcomes,
            through_fs: true,
            demanded: Vec::new(),
            now: 0,
            request: 0,
        }
    }

    /// The Sessions the last demand named, selected first.
    pub fn demanded(&self) -> &[SessionId] {
        &self.demanded
    }

    /// The last reading a Session completed with, if any.
    pub fn reading(&self, session: &SessionId) -> Option<LedgerReading> {
        self.outcomes
            .lock()
            .expect("outcomes")
            .readings
            .get(session)
            .cloned()
    }

    fn command(&mut self, command: LaneCommand) {
        let mut wakes = Vec::new();
        self.driver
            .command(command, ElapsedMillis::new(self.now), &mut wakes);
    }

    /// A demand as the shell makes it: the first target selected, the rest shown. Every call is a
    /// new request (a renewal).
    pub fn demand(&mut self, targets: &[LedgerTarget]) {
        self.request += 1;
        self.demanded = targets.iter().map(|t| t.card.session.clone()).collect();
        self.command(LaneCommand::Demand(LedgerDemand {
            request: LedgerRequestId::new(self.request),
            selected: targets.first().cloned(),
            shown: targets.iter().skip(1).cloned().collect(),
        }));
    }

    /// A change heard to the Card's sources, as the watcher would send it. The instrument's own
    /// append is announced this way; the shell's `notify` thread is not in this loop.
    pub fn dirty(&mut self, card: &CardId) {
        self.command(LaneCommand::Dirty {
            card: card.clone(),
            topology: false,
        });
    }

    /// Steps the driver until it has nothing due, and returns what the window read. Fails by name
    /// when the reader's own `ReadCost` disagrees with what was counted: for a reader through `fs`,
    /// with the counting source's bytes; for one outside it, a reader may not report more bytes than
    /// the thread read.
    pub fn run(&mut self) -> Result<WindowReads> {
        let before = self.fs.snapshot();
        let costs_from = self.costs.lock().expect("costs").len();
        let (completed_from, failed_from) = {
            let outcomes = self.outcomes.lock().expect("outcomes");
            (outcomes.completed.len(), outcomes.failed.len())
        };
        let mut steps = 0;
        let (driven_all, thread_bytes) = thread_rchar_during(|| -> Result<()> {
            loop {
                let mut wakes = Vec::new();
                let now = ElapsedMillis::new(self.now);
                let driven = self.driver.step(
                    &mut self.reader,
                    &mut || now,
                    &mut |_harness, _request, _plan| {},
                    &mut wakes,
                );
                match driven {
                    Driven::Read => steps += 1,
                    Driven::Idle(Idle::Until(at)) => self.now = at.as_u64().max(self.now + 1),
                    Driven::Idle(Idle::Blocked) => return Ok(()),
                    Driven::Idle(Idle::Exit) => {
                        bail!("the driver exited: nothing was measured")
                    }
                }
            }
        })?;
        driven_all?;
        let after = self.fs.snapshot();
        let per_path = after
            .paths
            .iter()
            .map(|(path, now)| {
                (
                    path.clone(),
                    now.minus(before.paths.get(path).copied().unwrap_or_default()),
                )
            })
            .collect();
        let reported = self.costs.lock().expect("costs")[costs_from..].iter().fold(
            ReadCost::default(),
            |a, c| ReadCost {
                content_bytes: a.content_bytes + c.content_bytes,
                verification_bytes: a.verification_bytes + c.verification_bytes,
                ownership_bytes: a.ownership_bytes + c.ownership_bytes,
            },
        );
        let (completed, failed) = {
            let outcomes = self.outcomes.lock().expect("outcomes");
            (
                outcomes.completed[completed_from..]
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>(),
                outcomes.failed[failed_from..].to_vec(),
            )
        };
        let mut reads = WindowReads {
            per_path,
            metadata: after.metadata - before.metadata,
            listings: after.listings - before.listings,
            reported,
            steps,
            outside_fs: 0,
            completed,
            failed,
        };
        let seen = reads.total();
        reads.outside_fs = thread_bytes.saturating_sub(seen.content() + seen.verification);
        if self.through_fs {
            // Arc 20 slice 4 (carry-over 1, ADR-0050): a fork's proof of its ancestor is
            // its own category. Every byte is booked once, no re-read is called content and no new
            // byte verification; with no fork in the estate this is the exact two-way equality.
            let booked =
                reported.content_bytes + reported.verification_bytes + reported.ownership_bytes;
            if booked != seen.content() + seen.verification
                || reported.content_bytes > seen.content()
                || reported.verification_bytes > seen.verification
            {
                bail!(
                    "the reader reported content {}, verification {} and ownership {} bytes but the \
                     counting source saw {} new and {} re-read: the reader's own cost is not what it \
                     read",
                    reported.content_bytes,
                    reported.verification_bytes,
                    reported.ownership_bytes,
                    seen.content(),
                    seen.verification
                );
            }
        } else if reported.content_bytes + reported.verification_bytes + reported.ownership_bytes
            > thread_bytes
        {
            bail!(
                "the reader reported {} bytes but the thread read {}: a reader may not claim more \
                 than it read",
                reported.content_bytes + reported.verification_bytes + reported.ownership_bytes,
                thread_bytes
            );
        }
        Ok(reads)
    }
}

/// What one side file (a path `SQLite` or a config reader reads outside the counting source) cost in
/// each window, found by **exclusion** (ADR-0050, round 2 F-5): the window's outside bytes
/// with the file in place less the same window's with it renamed away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attributed {
    /// The path in the estate that was measured (not the scratch copy that was run).
    pub path: PathBuf,
    /// Its size in the estate, in bytes.
    pub size: u64,
    /// Bytes attributed to it in the cold window.
    pub cold: u64,
    /// ... in a renewed demand over unchanged sources.
    pub renewal: u64,
    /// ... in one heard change with nothing changed.
    pub refresh: u64,
}

/// Copies the regular files and folders under `from` into `to` (links and other files are not
/// followed or copied: a reader that needs one is measured without it, on both sides). The copy is
/// writable whatever the estate's modes are (its folders are made anew; a file keeps its mode), so
/// `SQLite` can make a WAL database's `-shm` beside it (Arc 20 slice 5b, I30: the estate is only read).
pub fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    if !from.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(from).with_context(|| format!("listing {}", from.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

impl<R: LedgerReader> Probe<R> {
    /// The three windows of one reader's life over the estate — cold, a renewed demand, one heard
    /// change with nothing changed — as the bytes each read outside the counting source, and
    /// whether any read in them failed.
    fn outside_windows(&mut self, targets: &[LedgerTarget]) -> Result<([u64; 3], bool)> {
        let selected = targets
            .first()
            .context("no Session to demand: nothing to attribute")?
            .card
            .clone();
        self.demand(targets);
        let cold = self.run()?;
        self.demand(targets);
        let renewal = self.run()?;
        self.dirty(&selected);
        let refresh = self.run()?;
        let failed = [&cold, &renewal, &refresh]
            .iter()
            .any(|window| !window.failed.is_empty());
        Ok((
            [cold.outside_fs, renewal.outside_fs, refresh.outside_fs],
            failed,
        ))
    }

    /// Attributes the bytes the reader reads outside the counting source to each path of `side` by
    /// **exclusion** (no tracer exists and `unsafe` is forbidden): the folders `dirs`
    /// are copied afresh for each path, `build` makes a probe over a copy (it is handed the copies'
    /// paths in the order of `dirs`), and the three windows run on a copy whose path is renamed to
    /// `<path>.excluded`; a path's share of a window is the saturating difference of `whole` — the
    /// same three windows of the **main** run, measured by the caller on its own writable copy of
    /// `dirs` made the same way (Arc 20 slice 5b, I30 "like with like": the aggregate, the whole and
    /// the shares see one situation) — and the run without it. A path whose exclusion makes a read
    /// fail (the database itself: the reader stops before it reads anything else) cannot be isolated
    /// by exclusion: its share is the whole less the other paths' shares, so the shares never explain
    /// more than the whole. Every path of `side` lies under one of `dirs`; the estate is only read.
    ///
    /// # Errors
    ///
    /// A copy that cannot be made, a path outside every folder, or a measurement that fails.
    pub fn attribute_outside(
        dirs: &[PathBuf],
        side: &[PathBuf],
        targets: &[LedgerTarget],
        whole: [u64; 3],
        build: &dyn Fn(&[PathBuf]) -> Probe<R>,
    ) -> Result<Vec<Attributed>> {
        let scratch = tempfile::tempdir()?;
        let mut run = 0_usize;
        let mut measure = |excluded: Option<&Path>| -> Result<([u64; 3], bool)> {
            run += 1;
            let copies: Vec<PathBuf> = (0..dirs.len())
                .map(|index| scratch.path().join(format!("run{run}-{index}")))
                .collect();
            for (from, to) in dirs.iter().zip(&copies) {
                copy_tree(from, to)?;
            }
            if let Some(path) = excluded {
                let (index, relative) = dirs
                    .iter()
                    .enumerate()
                    .find_map(|(index, dir)| Some((index, path.strip_prefix(dir).ok()?)))
                    .with_context(|| {
                        format!("{} lies under none of the copied folders", path.display())
                    })?;
                let copy = copies[index].join(relative);
                let mut renamed = copy.clone().into_os_string();
                renamed.push(".excluded");
                std::fs::rename(&copy, &renamed)
                    .with_context(|| format!("excluding {}", path.display()))?;
            }
            build(&copies).outside_windows(targets)
        };
        let mut out = Vec::new();
        let mut residual = Vec::new();
        for path in side {
            let (without, failed) = measure(Some(path))?;
            if failed {
                residual.push(out.len());
            }
            out.push(Attributed {
                path: path.clone(),
                size: std::fs::metadata(path).map_or(0, |meta| meta.len()),
                cold: whole[0].saturating_sub(without[0]),
                renewal: whole[1].saturating_sub(without[1]),
                refresh: whole[2].saturating_sub(without[2]),
            });
        }
        for &at in &residual {
            let others = |pick: fn(&Attributed) -> u64| {
                out.iter()
                    .enumerate()
                    .filter(|(index, _)| !residual.contains(index))
                    .map(|(_, a)| pick(a))
                    .sum::<u64>()
            };
            let (cold, renewal, refresh) = (
                whole[0].saturating_sub(others(|a| a.cold)),
                whole[1].saturating_sub(others(|a| a.renewal)),
                whole[2].saturating_sub(others(|a| a.refresh)),
            );
            out[at].cold = cold;
            out[at].renewal = renewal;
            out[at].refresh = refresh;
        }
        Ok(out)
    }
}

/// The Claude Code Sessions under `<claude_home>/projects/*/<id>.jsonl` (names only), each as its id
/// and a lane target. The folder is `/`: the reader finds a transcript that is not where the folder
/// would put it by its Session id.
pub fn targets_under(claude_home: &Path) -> Vec<(String, LedgerTarget)> {
    let mut ids = Vec::new();
    let Ok(projects) = std::fs::read_dir(claude_home.join("projects")) else {
        return Vec::new();
    };
    for project in projects.flatten() {
        let Ok(files) = std::fs::read_dir(project.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "jsonl")
                && let Some(stem) = path.file_stem()
            {
                ids.push(stem.to_string_lossy().into_owned());
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .map(|id| {
            let target = LedgerTarget {
                card: CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new(id.clone()),
                },
                folder: PathBuf::from("/"),
            };
            (id, target)
        })
        .collect()
}

/// The omp Sessions under `<agent_dir>/sessions/<slug>/<ts>_<id>.jsonl` (depth 2 only), each as its
/// id and a lane target.
pub fn omp_targets_under(agent_dir: &Path) -> Vec<(String, LedgerTarget)> {
    let mut ids = Vec::new();
    let Ok(slugs) = std::fs::read_dir(agent_dir.join("sessions")) else {
        return Vec::new();
    };
    for slug in slugs.flatten() {
        let Ok(files) = std::fs::read_dir(slug.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.is_file()
                && path.extension().is_some_and(|e| e == "jsonl")
                && let Some(stem) = path.file_stem()
                && let Some((_, id)) = stem.to_string_lossy().split_once('_')
            {
                ids.push(id.to_owned());
            }
        }
    }
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .map(|id| {
            let target = LedgerTarget {
                card: CardId {
                    harness: HarnessKind::Omp,
                    session: SessionId::new(id.clone()),
                },
                folder: PathBuf::from("/"),
            };
            (id, target)
        })
        .collect()
}
