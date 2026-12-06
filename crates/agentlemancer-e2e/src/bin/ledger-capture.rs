//! `ledger-capture` — Arc 20 slice 1's capture instrument for L1.5.
//!
//! The operator drives Claude Code 2.1.303+ **by hand** in a scratch folder and, after every
//! lifecycle step (an accepted prompt with a tool, exit, resume, `/compact`, fork, rename, a
//! model change, a timed turn), runs:
//!
//! ```sh
//! cargo run -p agentlemancer-e2e --bin ledger-capture -- step \
//!     --transcript ~/.claude/projects/<dir>/<session>.jsonl --capture <dir> --label "<what was done>"
//! ```
//!
//! Each run records one step: the transcript's device, inode, size and modification time; an
//! FNV-1a-64 hash of the whole file and of the previous step's length of it (did the earlier
//! bytes survive?); the identities of the records appended since the previous step (or of every
//! record, when the earlier bytes did not survive); the `cost-state` records; and a snapshot of the
//! transcript and its `subagents/` folder, so `claude_ledger_journey::live_protocol` can replay the
//! sequence to the built observer and compare it with an independent oracle.
//!
//! What it never does: write to a transcript or to anything beside one, open a transcript other
//! than read-only, run `claude` or any other program, or touch the network. **Containment**:
//! before the first write the whole destination is decided — the capture root
//! is resolved and disjoint from the transcript's folder, an existing capture tree holds no
//! symlink and no other name (hard link) of an observed file, and the step's own names do not
//! exist — and everything is then *created* (`create_dir`, `O_CREAT|O_EXCL`), never opened over.
//! A refusal exits 2 with `refused:` and writes nothing. A transcript that changes while it is
//! being read is refused (exit 1), and nothing is recorded for that step.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

/// The step record's format version.
const VERSION: u64 = 1;

/// FNV-1a 64 — the capture's and the verifier's one hash (no dependency; not a security claim:
/// it only has to tell two prefixes of one file apart).
fn fnv1a64(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

struct Args {
    transcript: PathBuf,
    capture: PathBuf,
    label: String,
}

fn parse_args() -> Result<Args> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("step") => {}
        Some(other) => bail!("unknown command `{other}`: the only command is `step`"),
        None => {
            bail!("usage: ledger-capture step --transcript <path> --capture <dir> --label <text>")
        }
    }
    let mut values: BTreeMap<String, String> = BTreeMap::new();
    while let Some(flag) = args.next() {
        let Some(name) = flag.strip_prefix("--") else {
            bail!("unexpected argument `{flag}`");
        };
        let Some(value) = args.next() else {
            bail!("`--{name}` needs a value");
        };
        values.insert(name.to_owned(), value);
    }
    let take = |values: &mut BTreeMap<String, String>, name: &str| {
        values
            .remove(name)
            .with_context(|| format!("`--{name}` is required"))
    };
    let transcript = PathBuf::from(take(&mut values, "transcript")?);
    let capture = PathBuf::from(take(&mut values, "capture")?);
    let label = take(&mut values, "label")?;
    if let Some(unknown) = values.keys().next() {
        bail!("unknown flag `--{unknown}`");
    }
    Ok(Args {
        transcript,
        capture,
        label,
    })
}

/// `O_NONBLOCK`: opening a FIFO read-only then returns at once instead of waiting for a writer
/// (POSIX `open(2)`), so the regular-file check below is reached for every kind of file; on a
/// regular file the flag changes nothing. Spelled here, not through a new `libc` dependency.
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x0004;
/// See the macOS spelling.
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0o4000;

/// Reads `path` whole through one read-only handle, refusing a file that changed meanwhile and a
/// file that is not a regular one — decided on the opened handle, so a replacement by a FIFO
/// between a check and the open cannot make the open block.
fn read_stable(path: &Path) -> Result<(Vec<u8>, fs::Metadata)> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
        .with_context(|| format!("opening {} read-only", path.display()))?;
    let before = file.metadata()?;
    if !before.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    let at_path = fs::metadata(path)?;
    let same = |a: &fs::Metadata, b: &fs::Metadata| {
        a.dev() == b.dev()
            && a.ino() == b.ino()
            && a.len() == b.len()
            && a.mtime() == b.mtime()
            && a.mtime_nsec() == b.mtime_nsec()
    };
    if !same(&before, &after) || !same(&before, &at_path) || bytes.len() as u64 != before.len() {
        bail!(
            "{} changed while it was read; nothing was recorded — run the step again once \
             Claude Code is idle",
            path.display()
        );
    }
    Ok((bytes, before))
}

/// The complete lines' identities from byte `from` on (1-based line numbers of the whole file).
fn identities(bytes: &[u8], from: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut number = 0_u64;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        number += 1;
        let line = &bytes[start..index];
        if start >= from {
            let record: Value = serde_json::from_slice(line).unwrap_or(Value::Null);
            let pick = |key: &str| record.get(key).cloned().unwrap_or(Value::Null);
            out.push(json!({
                "line": number,
                "bytes": line.len(),
                "parsed": record.is_object(),
                "type": pick("type"),
                "subtype": pick("subtype"),
                "uuid": pick("uuid"),
                "sessionId": pick("sessionId"),
                "session_id": pick("session_id"),
                "message_id": record.get("message").and_then(|m| m.get("id")).cloned().unwrap_or(Value::Null),
                "model": record.get("message").and_then(|m| m.get("model")).cloned().unwrap_or(Value::Null),
                "origin": pick("origin"),
                "promptSource": pick("promptSource"),
                "version": pick("version"),
            }));
        }
        start = index + 1;
    }
    out
}

fn cost_states(bytes: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    for (index, line) in bytes.split(|b| *b == b'\n').enumerate() {
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        if record.get("type").and_then(Value::as_str) == Some("cost-state") {
            out.push(json!({
                "line": index + 1,
                "sessionId": record.get("sessionId").cloned().unwrap_or(Value::Null),
                "totalCostUSD": record.get("totalCostUSD").cloned().unwrap_or(Value::Null),
                "startTime": record.get("startTime").cloned().unwrap_or(Value::Null),
                "hasUnknownModelCost": record.get("hasUnknownModelCost").cloned().unwrap_or(Value::Null),
            }));
        }
    }
    out
}

fn previous_step(steps: &Path) -> Result<Option<Value>> {
    let mut last: Option<(u64, PathBuf)> = None;
    if steps.is_dir() {
        for entry in fs::read_dir(steps)? {
            let path = entry?.path();
            let Some(number) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".json"))
                .and_then(|n| n.parse::<u64>().ok())
            else {
                continue;
            };
            if last.as_ref().is_none_or(|(at, _)| number > *at) {
                last = Some((number, path));
            }
        }
    }
    last.map(|(_, path)| -> Result<Value> {
        serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("reading {}", path.display()))
    })
    .transpose()
}

/// A containment refusal: the capture would have written into, over, through or around
/// something observed. Exit code 2; nothing was written.
#[derive(Debug)]
struct Refused(String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "refused: {}", self.0)
    }
}

impl std::error::Error for Refused {}

fn refuse<T>(why: String) -> Result<T> {
    Err(Refused(why).into())
}

/// `(dev, ino)` of everything observed: the transcript's folder and every entry in it, and the
/// Session's own folder with everything under it. A capture entry sharing one of these is an
/// alias of an observed file, whatever its name.
fn observed_identities(folder: &Path, session_dir: &Path) -> Result<Vec<(u64, u64)>> {
    fn walk(path: &Path, out: &mut Vec<(u64, u64)>) -> Result<()> {
        let metadata = fs::symlink_metadata(path)?;
        out.push((metadata.dev(), metadata.ino()));
        if metadata.is_dir() {
            for entry in fs::read_dir(path)? {
                walk(&entry?.path(), out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    out.push({
        let metadata = fs::metadata(folder)?;
        (metadata.dev(), metadata.ino())
    });
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        // Follow nothing: a symlink in the observed folder is itself observed, not its target.
        let metadata = fs::symlink_metadata(&path)?;
        out.push((metadata.dev(), metadata.ino()));
        if let Ok(target) = fs::metadata(&path) {
            out.push((target.dev(), target.ino()));
        }
    }
    if session_dir.is_dir() {
        walk(session_dir, &mut out)?;
    }
    Ok(out)
}

/// Walks an existing capture tree without following anything: refuses a symlink, and any entry
/// that is another name of an observed file or folder.
fn validate_tree(path: &Path, observed: &[(u64, u64)]) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return refuse(format!(
            "{} is a symlink inside the capture: nothing is written through a link",
            path.display()
        ));
    }
    if observed.contains(&(metadata.dev(), metadata.ino())) {
        return refuse(format!(
            "{} is another name of an observed file or folder",
            path.display()
        ));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            validate_tree(&entry?.path(), observed)?;
        }
    }
    Ok(())
}

/// Where one step goes, validated before anything is created.
struct Destination {
    root: PathBuf,
    steps: PathBuf,
    number: u64,
    previous: Option<Value>,
}

/// Containment: the whole destination topology is decided before the first
/// write. The capture root is resolved (every existing ancestor canonicalized) and must be
/// disjoint from the observed folder (neither contains the other); an existing capture tree holds
/// no symlink and no alias of an observed file; the step's own names do not exist yet. Everything
/// the instrument then writes is *created* (`create_dir`, `create_new`), never opened over.
fn plan_destination(capture: &Path, folder: &Path, observed: &[(u64, u64)]) -> Result<Destination> {
    let root = resolved_ahead(capture)?;
    if root.starts_with(folder) || folder.starts_with(&root) {
        return refuse(format!(
            "the capture {} and the transcript's folder {} contain one another: the capture \
             must live elsewhere, so nothing is ever written beside a transcript",
            root.display(),
            folder.display()
        ));
    }
    let steps = root.join("steps");
    let mut previous = None;
    let mut number = 1;
    if root.exists() {
        validate_tree(&root, observed)?;
        if !fs::symlink_metadata(&root)?.is_dir() {
            return refuse(format!("{} is not a folder", root.display()));
        }
        previous = previous_step(&steps)?;
        number = previous
            .as_ref()
            .and_then(|p| p.get("step").and_then(Value::as_u64))
            .unwrap_or(0)
            + 1;
        for name in [
            format!("{number:04}"),
            format!("{number:04}.json"),
            format!(".{number:04}.json.staged"),
        ] {
            if fs::symlink_metadata(steps.join(&name)).is_ok() {
                return refuse(format!(
                    "{} already exists: a step is only ever created, never written over",
                    steps.join(&name).display()
                ));
            }
        }
    }
    Ok(Destination {
        root,
        steps,
        number,
        previous,
    })
}

/// Creates one folder that does not exist; an existing one (or a link) is a refusal, never a
/// destination.
fn create_folder(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(path)?;
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                Ok(())
            } else {
                refuse(format!("{} is not a plain folder", path.display()))
            }
        }
        Err(error) => Err(error).with_context(|| format!("creating {}", path.display())),
    }
}

/// Creates one file that does not exist (`O_CREAT | O_EXCL`: never follows a link, never
/// truncates).
fn create_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("creating {} (it must not exist)", path.display()))?;
    file.write_all(bytes)?;
    Ok(())
}

/// Copies the transcript and every subagent transcript into the new `snapshot` folder, byte for
/// byte; answers each subagent file's name, size and hash.
fn write_snapshot(snapshot: &Path, bytes: &[u8], subagents_dir: &Path) -> Result<Vec<Value>> {
    fs::create_dir(snapshot)
        .with_context(|| format!("creating {} (it must not exist)", snapshot.display()))?;
    fs::create_dir(snapshot.join("subagents"))?;
    create_file(&snapshot.join("transcript.jsonl"), bytes)?;
    let mut subagents = Vec::new();
    if subagents_dir.is_dir() {
        for entry in fs::read_dir(subagents_dir)? {
            let path = entry?.path();
            if !path.is_file() {
                continue;
            }
            let (sub_bytes, _) = read_stable(&path)?;
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context("a subagent file name is text")?
                .to_owned();
            create_file(&snapshot.join("subagents").join(&name), &sub_bytes)?;
            subagents
                .push(json!({"name": name, "size": sub_bytes.len(), "hash": fnv1a64(&sub_bytes)}));
        }
    }
    Ok(subagents)
}

/// `path` with its longest existing ancestor resolved and the rest appended: where a directory
/// created at `path` would be, decided before anything is created.
fn resolved_ahead(path: &Path) -> Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    while !existing.exists() {
        rest.push(
            existing
                .file_name()
                .context("a capture path names a folder")?,
        );
        existing = existing
            .parent()
            .context("a capture path has an existing ancestor")?;
    }
    let mut resolved = fs::canonicalize(existing)?;
    for part in rest.into_iter().rev() {
        resolved.push(part);
    }
    Ok(resolved)
}

fn run() -> Result<String> {
    let args = parse_args()?;
    let transcript = fs::canonicalize(&args.transcript)
        .with_context(|| format!("resolving {}", args.transcript.display()))?;
    let session = transcript
        .file_stem()
        .and_then(|s| s.to_str())
        .context("the transcript's file name is its Session id")?
        .to_owned();
    let folder = transcript.parent().context("the transcript has a folder")?;
    let session_dir = folder.join(&session);
    let observed = observed_identities(folder, &session_dir)?;
    // Everything refused is refused here, before the first byte is written anywhere.
    let destination = plan_destination(&args.capture, folder, &observed)?;
    let (bytes, metadata) = read_stable(&transcript)?;
    let number = destination.number;
    let previous = destination.previous;
    let steps = destination.steps;

    let same_session = previous
        .as_ref()
        .and_then(|p| p.get("session").and_then(Value::as_str))
        == Some(session.as_str());
    let prior = previous.as_ref().filter(|_| same_session);
    let prefix = prior.map(|p| {
        let size = p.get("size").and_then(Value::as_u64).unwrap_or(0);
        let fits = size <= bytes.len() as u64;
        let hash = fits.then(|| fnv1a64(&bytes[..usize::try_from(size).unwrap_or(0)]));
        let intact = hash.as_deref() == p.get("whole_hash").and_then(Value::as_str);
        json!({"size": size, "hash": hash, "intact": intact})
    });
    let intact = prefix
        .as_ref()
        .and_then(|p| p.get("intact").and_then(Value::as_bool))
        .unwrap_or(false);
    let from = if intact {
        prior
            .and_then(|p| p.get("size").and_then(Value::as_u64))
            .and_then(|s| usize::try_from(s).ok())
            .unwrap_or(0)
    } else {
        0
    };
    let same_inode = prior.map(|p| {
        p.get("ino").and_then(Value::as_u64) == Some(metadata.ino())
            && p.get("dev").and_then(Value::as_u64) == Some(metadata.dev())
    });
    let version = identities(&bytes, 0)
        .iter()
        .rev()
        .find_map(|r| r.get("version").and_then(Value::as_str).map(str::to_owned));

    // The first write. Folders are created one level at a time; nothing existing is opened.
    if let Some(parent) = destination.root.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    create_folder(&destination.root)?;
    if fs::canonicalize(&destination.root)? != destination.root {
        return refuse(format!(
            "{} changed identity while the step was being planned",
            destination.root.display()
        ));
    }
    create_folder(&steps)?;
    let subagents = write_snapshot(
        &steps.join(format!("{number:04}")),
        &bytes,
        &session_dir.join("subagents"),
    )?;

    let record = json!({
        "version": VERSION,
        "step": number,
        "label": args.label,
        "session": session,
        "transcript": transcript.to_string_lossy(),
        "dev": metadata.dev(),
        "ino": metadata.ino(),
        "size": metadata.len(),
        "mtime_s": metadata.mtime(),
        "mtime_ns": metadata.mtime_nsec(),
        "whole_hash": fnv1a64(&bytes),
        "prefix_of_previous": prefix,
        "same_inode_as_previous": same_inode,
        "claude_version": version,
        "appended": identities(&bytes, from),
        "cost_states": cost_states(&bytes),
        "subagents": subagents,
    });
    let staged = steps.join(format!(".{number:04}.json.staged"));
    create_file(&staged, &serde_json::to_vec_pretty(&record)?)?;
    fs::rename(&staged, steps.join(format!("{number:04}.json")))?;
    Ok(format!(
        "step {number}: {} bytes, inode {}, earlier bytes {}, {} record(s) recorded",
        metadata.len(),
        metadata.ino(),
        match (prefix.is_some(), intact) {
            (false, _) => "n/a (first step of this Session)",
            (true, true) => "intact",
            (true, false) => "CHANGED",
        },
        record["appended"].as_array().map_or(0, Vec::len)
    ))
}

fn main() -> ExitCode {
    match run() {
        Ok(summary) => {
            println!("{summary}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ledger-capture: {error:#}");
            if error.downcast_ref::<Refused>().is_some() {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Containment: a name that appears after the destination was planned — a
    /// link to an observed transcript, a file of someone else's, a link to nothing — is never
    /// followed and never written over: the creation fails and the bytes behind it are untouched.
    #[test]
    fn a_name_that_appears_after_planning_is_never_followed_or_overwritten() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let transcript = dir.path().join("observed.jsonl");
        fs::write(&transcript, b"original transcript\n")?;

        let linked = dir.path().join("late-link");
        std::os::unix::fs::symlink(&transcript, &linked)?;
        assert!(
            create_file(&linked, b"capture bytes\n").is_err(),
            "a late symlink to an observed file is refused"
        );
        assert_eq!(fs::read(&transcript)?, b"original transcript\n");

        let foreign = dir.path().join("foreign");
        fs::write(&foreign, b"someone else's bytes\n")?;
        assert!(
            create_file(&foreign, b"capture bytes\n").is_err(),
            "an existing file is never opened over"
        );
        assert_eq!(fs::read(&foreign)?, b"someone else's bytes\n");

        let dangling = dir.path().join("dangling");
        let target = dir.path().join("never-created");
        std::os::unix::fs::symlink(&target, &dangling)?;
        assert!(
            create_file(&dangling, b"capture bytes\n").is_err(),
            "a link to nothing is not followed to create its target"
        );
        assert!(!target.exists(), "the link's target was not created");

        let fresh = dir.path().join("fresh");
        create_file(&fresh, b"capture bytes\n")?;
        assert_eq!(fs::read(&fresh)?, b"capture bytes\n");
        Ok(())
    }
}
