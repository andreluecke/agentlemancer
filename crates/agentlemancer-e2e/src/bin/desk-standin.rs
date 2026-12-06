//! `desk-standin` — fixture binaries for the negative controls of
//! `tests/ledger_efficiency.rs` (Arc 20 slice 1, ADR-0050). Not a product and not an
//! agentlemancer: tiny programs that look just enough like a cockpit (a `q quit` footer, an info
//! overlay on `I`, closed by `esc`) to be measured by the desk instrument's black-box sources
//! (process CPU, `rchar`, `read_bytes`, input latency), each with the one behaviour the instrument
//! must be able to tell apart:
//!
//! - `good`: a reader thread reads each transcript once and then only the bytes appended to it;
//!   `I` is answered;
//! - `rescan`: the same thread re-reads every transcript whole on every tick (a whole-history
//!   reread: its `rchar` against the appended bytes is the published ratio);
//! - `deaf`: the `good` reader, and no key is ever answered;
//! - `late` (Arc 20 slice 5b, I28): the `good` reader, but until its first `esc` it reads only the
//!   transcript it "selects" (`I`'s); the others are read — once — after it: a cockpit whose drawn
//!   rows are first read after the selected one, when the overlay closes. The instrument's still
//!   window must start after those first reads, never inside them.
//!
//! (The first drafts also had a reread by an unnamed thread and a still-frame painter: both
//! controlled the per-thread and frame proxies the operator's ruling R4 removed.)
//!
//! It reads `$HOME/.claude/projects` (the harness's private home) and
//! - at start writes the environment it was given to `$HOME/standin-env.txt`, so a control can show
//!   that no operator root reached a child of the instrument;
//! - after every pass writes `consumed=<bytes>` — the sum of the transcripts' lengths it has read
//!   to — to `$HOME/standin-progress.txt` (created whole, then renamed), so the instrument ends its
//!   cold and append windows on an **observation**, never on a sleep.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Good,
    Rescan,
    Deaf,
    Late,
}

fn transcripts(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match fs::metadata(&path) {
            Ok(m) if m.is_dir() => transcripts(&path, out),
            Ok(m) if m.is_file() && path.extension().is_some_and(|e| e == "jsonl") => {
                out.push(path);
            }
            _ => {}
        }
    }
}

/// Reads `[from, to)` of `path` in 64 KiB pieces and drops them: the bytes are the cost.
fn read_range(path: &Path, from: u64, to: u64) {
    let Ok(mut file) = File::open(path) else {
        return;
    };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return;
    }
    let mut left = to.saturating_sub(from);
    let mut buffer = vec![0_u8; 64 * 1024];
    while left > 0 {
        let want = usize::try_from(left.min(buffer.len() as u64)).unwrap_or(buffer.len());
        match file.read(&mut buffer[..want]) {
            Ok(0) | Err(_) => break,
            Ok(n) => left -= n as u64,
        }
    }
}

/// What the reader thread is told.
struct Reading {
    root: PathBuf,
    progress: PathBuf,
    /// Re-read each transcript from byte 0 on every pass.
    whole: bool,
    /// While `false`, read only `selected` (the `late` mode before its first `esc`).
    everything: Arc<AtomicBool>,
    selected: Option<PathBuf>,
}

/// The reader: every second, look at the transcripts. `whole` re-reads each one from byte 0. After
/// every pass it says how many bytes it has consumed (the instrument's observation).
fn reader(reading: &Reading) {
    let mut seen: BTreeMap<PathBuf, u64> = BTreeMap::new();
    let mut since_pass = Duration::from_secs(1);
    let mut was = reading.everything.load(Ordering::SeqCst);
    loop {
        let everything = reading.everything.load(Ordering::SeqCst);
        // A pass a second; the `late` reader's first full pass half a second after its `esc` (a
        // lane reads in its own time, after the overlay has closed).
        if everything && !was {
            since_pass = Duration::from_millis(500);
        }
        was = everything;
        if since_pass >= Duration::from_secs(1) {
            since_pass = Duration::ZERO;
            let mut files = Vec::new();
            transcripts(&reading.root, &mut files);
            for path in files {
                if !everything && reading.selected.as_ref() != Some(&path) {
                    continue;
                }
                let len = fs::metadata(&path).map_or(0, |m| m.len());
                let from = if reading.whole {
                    0
                } else {
                    seen.get(&path).copied().unwrap_or(0)
                };
                if len > from || reading.whole {
                    read_range(&path, from, len);
                }
                seen.insert(path, len);
            }
            let consumed: u64 = seen.values().sum();
            let staged = reading.progress.with_extension("staged");
            if fs::write(&staged, format!("consumed={consumed}\n")).is_ok() {
                let _ = fs::rename(&staged, &reading.progress);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        since_pass += Duration::from_millis(100);
    }
}

fn frame(out: &mut impl std::io::Write, body: &str) {
    let _ = write!(out, "\x1b[2J\x1b[H{body}\nq quit\n");
    let _ = out.flush();
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mode = match (args.next().as_deref(), args.next().as_deref()) {
        (Some("--mode"), Some("good")) => Mode::Good,
        (Some("--mode"), Some("rescan")) => Mode::Rescan,
        (Some("--mode"), Some("deaf")) => Mode::Deaf,
        (Some("--mode"), Some("late")) => Mode::Late,
        _ => {
            eprintln!("usage: desk-standin --mode good|rescan|deaf|late");
            return ExitCode::from(2);
        }
    };
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut env_report = String::new();
    for name in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "PI_CODING_AGENT_DIR",
    ] {
        let value = std::env::var(name).unwrap_or_else(|_| "<unset>".to_owned());
        let _ = std::fmt::Write::write_fmt(&mut env_report, format_args!("{name}={value}\n"));
    }
    let _ = fs::write(home.join("standin-env.txt"), env_report);
    let _ = Command::new("stty")
        .args(["raw", "-echo"])
        .stdin(Stdio::inherit())
        .status();

    let (keys_tx, keys) = mpsc::channel::<u8>();
    std::thread::spawn(move || {
        let mut byte = [0_u8; 1];
        let mut stdin = std::io::stdin().lock();
        while stdin.read(&mut byte).is_ok_and(|n| n == 1) {
            if keys_tx.send(byte[0]).is_err() {
                break;
            }
        }
    });

    let root = home.join(".claude/projects");
    // What `I` answers: the first transcript by Session name (its file stem), the Session this
    // stand-in "selects" — the instrument's choice too (the estate's first Session by name).
    let mut files = Vec::new();
    transcripts(&root, &mut files);
    files.sort_by(|a, b| a.file_stem().cmp(&b.file_stem()));
    let selected = files.first().cloned();
    let session = selected
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let overlay = format!("harness: stand-in · session {session}");
    let everything = Arc::new(AtomicBool::new(mode != Mode::Late));
    let reading = Reading {
        root,
        progress: home.join("standin-progress.txt"),
        whole: mode == Mode::Rescan,
        everything: Arc::clone(&everything),
        selected,
    };
    std::thread::spawn(move || reader(&reading));

    let mut out = std::io::stdout();
    frame(&mut out, "stand-in");
    loop {
        match keys.recv_timeout(Duration::from_secs(1)) {
            Ok(b'q') | Err(mpsc::RecvTimeoutError::Disconnected) => return ExitCode::SUCCESS,
            Ok(b'I') if mode != Mode::Deaf => frame(&mut out, &overlay),
            Ok(0x1b) if mode != Mode::Deaf => {
                everything.store(true, Ordering::SeqCst);
                frame(&mut out, "stand-in");
            }
            Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
