//! The three production adapters at the `HarnessAdapter` seam: claude-code (`~/.claude`
//! catalog, corroborating signals, hook Integration), opencode (read-only `SQLite` catalog,
//! plugin Integration) and omp (session files under its agent dir, extension Integration).
//! Other programs' files are input that changes under us by design: every unreadable entry
//! degrades to recorded absence, never a crash, never a guess. All roots are injected — tests
//! use temp dirs.
//!
//! `hook` (the reporter command line, a one-way door) and `install` (the write and drift
//! machinery every Integration applies through) are shared by all three adapters, as are the
//! small helpers below. An adapter that needs something shared calls into them rather than
//! keeping a private copy, because two spellings of the hook command line or two drift checks
//! is exactly the drift the one-way door forbids.
//!
//! # What every adapter promises
//!
//! - `observe` is total. A harness that is half-readable still contributes what it has:
//!   per-entry failures are `SkippedSession`s, an unopenable store is a `HarnessReach`, and
//!   an empty listing therefore never has to be interpreted (No Silent Failures).
//! - Nothing here writes into a Harness's domain except `apply_integration` and
//!   `uninstall_integration`, both user-initiated (Blast Radius). `observe` opens files
//!   read-only and never creates one.
//! - Every documented fact about another harness's on-disk shape is an *assumption*,
//!   recorded at the site that depends on it and dated (researched 2026-08). When one fails
//!   it is expected drift: the adapter degrades honestly and the assumption is updated —
//!   never patched around silently (Working Practices, Hyrum's Law).
//!
//! # Platform
//!
//! macOS and Linux. Paths, `$HOME`-shaped layouts, and the shell quoting in `hook` all
//! assume a unix system; nothing here is written for Windows.

pub mod claude_code;
pub mod hook;
pub(crate) mod install;

/// The one reading of agentlemancer's generated-file marker, shared by the installer that writes it
/// and by `gentle doctor`, which asks whether the file on disk carries *this* build's marker or an
/// older one (`ADR-0011`). Two spellings of that question is how a report starts calling a
/// stranger's file stale.
pub use install::generated_marker;
pub mod ledger_jsonl;
#[cfg(test)]
mod must;
pub mod omp;
pub mod opencode;
pub mod prices;
pub mod recognition;

use std::fs::Metadata;

use agentlemancer_core::domain::{HarnessKind, Timestamp};
use agentlemancer_core::ports::PromptRefusal;
// Every adapter spells a truncated finding the one way core does (`crate::briefly`).
use agentlemancer_core::text::briefly;

/// Why `harness` cannot start with `prompt` as its literal first message, or `None` when it can
/// (`ADR-0057` slice 2, F64): each arm is the adapter's own rule beside its `summon_argv` — a
/// Claude Code prompt that is exactly one of its command names, an opencode prompt starting with
/// `/`, nothing for omp. The binary passes this to core's checks as a `PromptJudge`.
#[must_use]
pub fn prompt_refusal(harness: HarnessKind, prompt: &str) -> Option<PromptRefusal> {
    match harness {
        HarnessKind::ClaudeCode => claude_code::prompt_refusal(prompt),
        HarnessKind::Opencode => opencode::prompt_refusal(prompt),
        HarnessKind::Omp => omp::prompt_refusal(prompt),
    }
}

/// A file's modification time as a `Timestamp`, or `None` when the filesystem does not
/// expose one.
///
/// The one place mtime becomes domain time, so the adapters cannot disagree about what
/// "when this was last touched" means. `None` is an honest absence — a signal whose age is
/// unknown must never be treated as fresh, and a clock reading is never substituted for a
/// stamp the filesystem did not give us (`SessionSignal::observed_at`).
///
/// Stamps are not validated: a file dated before the epoch yields a negative value and one
/// dated far in the future yields a large positive one, both recorded as found. Conversion
/// saturates rather than wrapping, so a hostile stamp can distort an age but can never
/// invert one.
///
/// `pub` so an adapter's tests assert against *this* definition rather than encoding a second
/// one of their own — a test that computes a stamp its own way tests its own arithmetic.
#[must_use]
pub fn mtime_millis(metadata: &Metadata) -> Option<Timestamp> {
    metadata.modified().ok().map(Timestamp::from_system_time)
}

/// A short, human-readable name for a JSON value's shape, for an `expected`/`found` field —
/// exhaustive over `serde_json::Value`'s variants so a value is always nameable without
/// dumping a container whole. The one wording, for every Integration that merges into a JSON
/// config; callers still pass it through [`briefly`], since a string is named with its text.
pub(crate) fn describe_shape(value: &serde_json::Value) -> String {
    use serde_json::Value;

    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => format!("the boolean {flag}"),
        Value::Number(number) => format!("the number {number}"),
        Value::String(text) => format!("the string {text:?}"),
        Value::Array(_) => "a JSON array".to_owned(),
        Value::Object(_) => "a JSON object".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::mtime_millis;

    #[test]
    fn mtime_of_a_real_file_is_read_as_a_stamp() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("creating a temp dir must succeed, got {error:?}"),
        };
        let path = dir.path().join("f");
        if let Err(error) = std::fs::write(&path, b"x") {
            panic!("writing a fixture file must succeed, got {error:?}");
        }
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => panic!("stat of a file just written must succeed, got {error:?}"),
        };

        match mtime_millis(&metadata) {
            Some(stamp) => assert!(
                stamp.as_millis() > 0,
                "a file written now must carry a positive stamp, got {stamp:?}"
            ),
            None => panic!("a freshly written file must expose a modification time"),
        }
    }
}
