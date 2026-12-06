//! The desk's witness of **which estate transcripts a program opened or read during a window** (Arc 22 slice 4's desk,
//! D-7).
//!
//! A cockpit's `rchar` is the whole process's: it holds the process-table scan of every tick, which moves between two
//! seats of one binary by more than the estate it is compared with (17–20 MB against 13 MB), so it cannot say that the
//! estate was read again. The kernel can: an `inotify` watch on each directory that holds a transcript reports every
//! `open` and `read` of it, whoever makes it, with the path. No tracer, no thread proxy and no production counter is
//! involved (ADR-0050, R4): the program under test is a black box and the witness sits beside it.
//!
//! The e2e crate takes no dependency for it and the workspace forbids `unsafe`, so the watch is held by a standard-library
//! Python helper (`inotify_witness.py`, ctypes over libc), the interpreter the harness already resolves for its detacher.
//!
//! The window ends on an **observation**, never a sleep: events of one `inotify` instance arrive in the order the kernel
//! queued them, so once the witness has opened a sentinel file of its own in a watched directory and been told so, every
//! event queued before that moment has been delivered. A queue overflow is an error, never a smaller count.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead as _, BufReader};
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};

/// The helper's source.
const HELPER: &str = include_str!("inotify_witness.py");

/// Absolute-path candidates for `python3` (the harness's own detacher probes the same two).
const PYTHON3: [&str; 2] = ["/usr/bin/python3", "/bin/python3"];

/// How long the witness waits for the helper's `ready` and for its own sentinel's `open` to come back.
const WITHIN: Duration = Duration::from_secs(20);

/// What the helper reported.
enum Report {
    Open(PathBuf),
    Read(PathBuf),
    Overflow,
}

/// A live watch over the directories that hold the estate's transcripts.
pub struct ReadWitness {
    child: Child,
    // Closing it ends the helper even if this process is killed.
    _stdin: ChildStdin,
    reports: Receiver<Report>,
    sentinel: PathBuf,
    // Kept alive: the sentinel's directory.
    _scratch: tempfile::TempDir,
}

/// The transcripts a window saw opened or read, each with how many events.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Touched(pub BTreeMap<PathBuf, u64>);

impl Touched {
    /// Every event, summed.
    pub fn total(&self) -> u64 {
        self.0.values().sum()
    }

    /// The transcripts' file names with their counts: what a violation names.
    pub fn describe(&self) -> String {
        self.0
            .iter()
            .map(|(path, n)| {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                format!("{name} ×{n}")
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Every directory under `root` that holds a `*.jsonl` transcript (links followed: a frozen estate is a link).
pub fn transcript_dirs(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return found;
    };
    let mut holds = false;
    for entry in entries.flatten() {
        let path = entry.path();
        match fs::metadata(&path) {
            Ok(m) if m.is_dir() => found.extend(transcript_dirs(&path)),
            Ok(m) if m.is_file() && is_transcript(&path) => holds = true,
            _ => {}
        }
    }
    if holds {
        found.push(root.to_owned());
    }
    found
}

/// Whether `path` is a transcript (`*.jsonl`).
pub fn is_transcript(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "jsonl")
}

/// The bytes a hex string spells; `None` for anything else.
fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// One helper line as a report.
fn parse(line: &str) -> Option<Report> {
    let (kind, rest) = line.split_once(' ')?;
    match kind {
        "overflow" => Some(Report::Overflow),
        "open" => Some(Report::Open(PathBuf::from(OsString::from_vec(unhex(
            rest,
        )?)))),
        "read" => Some(Report::Read(PathBuf::from(OsString::from_vec(unhex(
            rest,
        )?)))),
        _ => None,
    }
}

impl ReadWitness {
    /// Watches every directory under `root` that holds a transcript. An estate with none is an error: a witness over
    /// nothing would see no read whatever the program did.
    pub fn over(root: &Path) -> Result<Self> {
        let dirs = transcript_dirs(root);
        if dirs.is_empty() {
            bail!(
                "{} holds no transcript: a witness over nothing would see no read",
                root.display()
            );
        }
        let python = PYTHON3
            .iter()
            .find(|candidate| Path::new(candidate).is_file())
            .ok_or_else(|| anyhow!("no python3 at {PYTHON3:?}: the read witness cannot start"))?;
        let scratch = tempfile::tempdir()?;
        let sentinel = scratch.path().join("sentinel.jsonl");
        fs::write(&sentinel, b"{}\n")?;
        let mut child = Command::new(python)
            .args(["-c", HELPER])
            .args(&dirs)
            .arg(scratch.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .context("the read witness's helper could not start")?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            bail!("the read witness's helper has no pipes");
        };
        let (sender, reports) = mpsc::channel();
        let (ready_sender, ready) = mpsc::channel();
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stdout).lines();
            match lines.next() {
                Some(Ok(first)) => {
                    let _ = ready_sender.send(first);
                }
                _ => return,
            }
            for line in lines.map_while(Result::ok) {
                if let Some(report) = parse(&line) {
                    let _ = sender.send(report);
                }
            }
        });
        match ready.recv_timeout(WITHIN) {
            Ok(first) if first == "ready" => {}
            Ok(other) => {
                let _ = child.kill();
                bail!("the read witness's helper said {other:?} instead of `ready`");
            }
            Err(_) => {
                let _ = child.kill();
                bail!("the read witness's helper did not become ready within {WITHIN:?}");
            }
        }
        Ok(Self {
            child,
            _stdin: stdin,
            reports,
            sentinel,
            _scratch: scratch,
        })
    }

    /// Everything touched since the last call. Opens the sentinel and returns once its own `open` has come back, which
    /// is after every event queued before it.
    pub fn drain(&self) -> Result<Touched> {
        fs::File::open(&self.sentinel).context("the witness's sentinel could not be opened")?;
        let mut seen = BTreeMap::new();
        loop {
            match self.reports.recv_timeout(WITHIN) {
                Ok(Report::Open(path)) if path == self.sentinel => return Ok(Touched(seen)),
                Ok(Report::Open(path) | Report::Read(path)) if is_transcript(&path) => {
                    *seen.entry(path).or_insert(0) += 1;
                }
                Ok(Report::Open(_) | Report::Read(_)) => {}
                Ok(Report::Overflow) => bail!(
                    "the kernel's file-watch queue overflowed: the witness missed events and no count is a count"
                ),
                Err(RecvTimeoutError::Timeout) => bail!(
                    "the witness's own sentinel open did not come back within {WITHIN:?}: the kernel's file watch is not delivering"
                ),
                Err(RecvTimeoutError::Disconnected) => {
                    bail!("the read witness's helper ended while the witness was waiting")
                }
            }
        }
    }

    /// Runs `work` and returns what it did, with what was touched while it ran and nothing from before it.
    pub fn during<T>(&self, work: impl FnOnce() -> Result<T>) -> Result<(T, Touched)> {
        self.drain()?;
        let value = work()?;
        Ok((value, self.drain()?))
    }
}

impl Drop for ReadWitness {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
