//! agentlemancer's own persistence: the data-dir layout and the versioned `state.json` schema.
//!
//! Both are ONE-WAY DOORS (PRINCIPLES.md "Reversibility", "Hyrum's Law"): a user's tracking
//! choices are written by one agentlemancer and read by every later one, so the layout and the
//! schema are add-only, versioned, and reviewed like a public trait. A corrupt or too-new
//! file is a typed error, never a silent reset of the user's tracked/buried Cards, aliases,
//! or order (`docs/acceptance/persistence.feature`).
//!
//! # Data-dir layout (one-way door)
//!
//! Everything is relative to an injected root. This crate never resolves `$HOME`, `XDG_*`, or
//! any other ambient location: the binary decides the data dir and passes it in, tests pass a
//! temp dir (ARCHITECTURE.md "Dependency strategy" — we own the format, so a temp dir
//! exercises the real atomic rename and the real corruption handling).
//!
//! ```text
//! <data_dir>/
//!   state.json     # this crate — STATE_FILE_NAME
//!   events/        # this crate — EVENTS_DIR_NAME
//! ```
//!
//! Private on unix: what lives here names the user's projects and their Sessions' activity, so a
//! data dir this crate creates is `0700` (and so is any missing parent, as the XDG Base Directory
//! spec asks), and `state.json` is written `0600`. An existing folder's mode is the user's and is
//! left as found.
//!
//! This crate owns the data-dir *layout* (ARCHITECTURE.md "One-way doors"): both names
//! above, so the two one-way doors can never collide. `EVENTS_DIR_NAME` names the folder only —
//! the event *file format* inside it belongs to `agentlemancer-event-log`, which receives
//! `Store::events_root` as its injected root; this crate never reads or writes under it.
//!
//! # The v1 `state.json` schema (one-way door)
//!
//! The on-disk shape is a *private* versioned DTO inside this crate, mapped to and from
//! `TrackingState` through `TrackingState::from_parts` and its read accessors. Nothing in
//! `agentlemancer-core` derives `serde`, so a domain refactor can never change the file format —
//! and this schema can never dictate the domain's field layout. The DTO is private on
//! purpose: the schema is pinned by the tests in `tests/state_file.rs` (fixture strings in,
//! written bytes out), not by a type anyone outside may name.
//!
//! ```json
//! {
//!   "v": 1,
//!   "tracked":     [{ "program": "claude-code", "session": "abc" }],
//!   "buried":      [{ "program": "opencode",    "session": "def" }],
//!   "adopted":     [{ "program": "opencode",    "session": "def" }],
//!   "aliases":     [{ "program": "claude-code", "session": "abc", "alias": "rewrite auth" }],
//!   "group_order": ["/home/u/proj", "/home/u/other"],
//!   "collapsed":   ["/home/u/proj"],
//!   "card_order":  [{ "group": "/home/u/proj",
//!                     "cards": [{ "program": "claude-code", "session": "abc" }] }],
//!   "lineage_expanded": [{ "program": "claude-code", "session": "abc" }],
//!   "seen":        [{ "program": "claude-code", "session": "abc", "at": 1760000000123 }],
//!   "folded_chambers": ["/home/u/proj-fix"]
//! }
//! ```
//!
//! Why this shape:
//!
//! - A Card is an *object* of harness plus session, never a joined string: session ids are
//!   opaque and may contain any character, so no separator would be safe — and a separator
//!   baked into a one-way door could never be fixed.
//! - The `program` key (the wire spelling; the concept is the **Harness**, CONTEXT.md) holds
//!   `HarnessKind::wire_name`, the single owner of those strings, so the event log and the
//!   store cannot drift into two spellings.
//! - The sets and maps are *arrays of entries*, not JSON objects: their keys are structured
//!   (a Card) or not reliably string-shaped (a path). Written order is the domain's
//!   `BTreeSet`/`BTreeMap` order, which makes the file byte-stable; read order is
//!   irrelevant.
//! - `group_order` is a sequence and keeps the user's order verbatim — unlike `collapsed`,
//!   it is never sorted.
//! - Field names are the domain's own, in `snake_case`. Add-only: a later version may add
//!   fields (readers ignore unknown ones) but never renames, retypes, or removes one.
//! - `adopted` is **burial provenance** (`ADR-0008`, `ADR-0011`): the subset of `buried` that the
//!   first-start adoption pass buried, rather than a person. It is a *subset*, not a second
//!   burial list — a Card is buried iff it is in `buried`, exactly as before.
//! - `lineage_expanded` (`ADR-0012`) and `seen` (`ADR-0029`) are the two later adds and follow
//!   `adopted`'s rule: optional on read, and the empty collection is what an absent key means.
//! - `seen` is the per-Session **seen mark**: for each Card, the latest instant the operator is
//!   known to have looked at it, which is the fact that makes a *later* turn-end edge `Done` and
//!   an earlier one not. Absent — key missing or array empty — reads *seen* for every Card, the
//!   deliberate safe default: it shows no Done flood on a file written before the key existed,
//!   and it is exactly what an older agentlemancer, which ignores the key, shows today. Defaulting can
//!   therefore only *suppress* a Done, never fabricate one. A mark is written only when a Done
//!   clears and moves only forward; nothing in v1 prunes one. While there is no mark the key is
//!   omitted from the file entirely (the one `adopted` does not share), so a save that changes
//!   nothing else leaves a pre-`seen` build's bytes untouched and wakes no watcher.
//! - `projects_added` and `projects_hidden` (`ADR-0031`) follow `seen`'s rule: optional on read,
//!   omitted while empty.
//! - `folded_chambers` (`ADR-0037`) is the worktree **fold**: the worktree paths the operator
//!   folded, written sorted, and the third polarity of one concept — a project is folded when
//!   its path is in `collapsed`, a worktree when its path is here, a Lineage when its head is
//!   *absent* from `lineage_expanded`. It follows `seen`'s rule: optional on read (absent reads
//!   every worktree open, which is what an Arc 17 build draws), omitted while empty, so a save
//!   that folds no worktree leaves an older build's bytes untouched. Never pruned: a path that
//!   names no worktree today folds nothing, and a worktree recreated at that path comes back
//!   folded. A path that is not UTF-8 is refused by `plan` before it could reach this file.
//!
//! Reading is deliberately strict about *this* version's own fields and lenient about
//! everything else: a missing or retyped v1 field is `StoreError::Corrupt`, never a partial
//! default, because "some fields defaulted" is exactly how a truncated file silently unburies
//! Cards. **The add-only keys are the exception, and only in one direction**: each of
//! `adopted`, `lineage_expanded`, `seen`, `projects_added`, `projects_hidden` and
//! `folded_chambers` is optional on read, because none existed when older files were written and
//! each empty default is the most conservative reading there is — every burial here is the
//! user's own, every Lineage fold closed, every Card seen, every worktree open — and the same
//! reading an agentlemancer that has never heard of the key already performs. Defaulting them can only
//! make agentlemancer keep a Card buried, keep a fold as an older build drew it, or stay quiet about a
//! Done, never the reverse, which is the direction the strictness above exists to protect.
//! Cross-field contradictions are *not* the store's business: a Card in both `tracked` and
//! `buried`, an alias for a Card that no longer exists, a `card_order` entry for a Crypt that is
//! gone — all load unrepaired, because tidying belongs to `reconcile` against the tick's
//! observations, not to a guess at load time (`TrackingState::from_parts`).

mod dto;

use std::fmt;
use std::fs::{DirBuilder, File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use agentlemancer_core::domain::TrackingState;

/// Name of the tracking-state file inside the data dir.
///
/// ONE-WAY DOOR: this exact name is the file every agentlemancer reads and the path the shell's
/// watcher watches for another instance's writes. Exposed so the binary can name it in
/// diagnostics and so tests can plant fixtures without duplicating the string.
pub const STATE_FILE_NAME: &str = "state.json";

/// Name of the event-log directory inside the data dir.
///
/// ONE-WAY DOOR, layout only: this crate owns the data-dir layout (see the module docs), so it
/// names the folder the hook event log lives in — the one fact that keeps it from ever
/// colliding with `STATE_FILE_NAME`. The event *file format* inside this folder is
/// `agentlemancer-event-log`'s; this crate never reads or writes anything under it, only names it
/// via `Store::events_root`.
pub const EVENTS_DIR_NAME: &str = "events";

/// The `state.json` schema version this build writes, and the newest one it can read.
///
/// The schema is add-only, so this number moves only for a change that older builds could not
/// read at all. A file carrying a greater version is refused with `StoreError::SchemaTooNew`
/// and left untouched — never downgraded, never partially read.
pub const SCHEMA_VERSION: u32 = 1;

/// What the store was doing when the OS refused, carried by `StoreError::Io`.
///
/// A closed set of the filesystem steps this crate performs, so a caller (or an agent reading
/// a log line) knows which one failed without parsing the message: the data dir could not be
/// created, the state file could not be read, the temporary file could not be written or
/// fsynced, the finished temporary file could not be renamed into place, or the data dir's own
/// entry for that rename could not be fsynced afterward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IoAction {
    /// Creating the injected data dir (and any missing parents) during `Store::open`.
    CreateDataDir,
    /// Reading `state.json` during `Store::load`.
    ReadStateFile,
    /// Writing the temporary file `Store::save` builds before the rename.
    WriteTempFile,
    /// Fsyncing the temporary file's bytes to disk before the rename, so the rename can never
    /// point `state.json` at a zero-length or partially flushed file after a crash.
    SyncTempFile,
    /// Renaming the finished temporary file over `state.json`.
    ReplaceStateFile,
    /// Fsyncing the data dir after the rename, so the rename itself survives a crash — some
    /// filesystems keep a renamed directory entry only in volatile cache until the directory's
    /// own fd is synced.
    SyncDataDir,
}

impl fmt::Display for IoAction {
    /// The step as a verb phrase, e.g. `read the state file` — worded to read correctly
    /// inside `StoreError::Io`'s message ("could not …").
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CreateDataDir => "create the data dir",
            Self::ReadStateFile => "read the state file",
            Self::WriteTempFile => "write the temporary state file",
            Self::SyncTempFile => "sync the temporary state file",
            Self::ReplaceStateFile => "replace the state file",
            Self::SyncDataDir => "sync the data dir",
        })
    }
}

/// Boundary error for the store. Retriable-vs-terminal is structural (`retriable`).
///
/// Every variant carries the position — the file or directory involved — plus what was
/// expected and what was found, so the message is actionable with no ambient context
/// (PRINCIPLES.md "Errors Are Written for Agents"). No variant is ever converted into an
/// empty `TrackingState`: losing the user's tracked Cards, burials, aliases, or order is the
/// one outcome this crate must never produce.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The OS refused a filesystem step. Retriable: the disk, the mount, or the permissions
    /// may change without agentlemancer doing anything, so the shell may report and try again on a
    /// later tick.
    ///
    /// `path` is whatever that step targeted: the data dir for `IoAction::CreateDataDir` and
    /// `IoAction::SyncDataDir`, the temporary file for `IoAction::WriteTempFile` and
    /// `IoAction::SyncTempFile`, `state.json` otherwise.
    #[error("could not {action} {}: {source}", .path.display())]
    Io {
        /// The file or directory the failed step targeted.
        path: PathBuf,
        /// Which step failed.
        action: IoAction,
        /// The OS error, preserved as the error `source`.
        source: std::io::Error,
    },

    /// The file's bytes are not a `state.json` this build can read: not UTF-8, not JSON, not
    /// an object, a missing or retyped v1 field, an unrecognized Harness wire name, an
    /// empty session id, or the same identity listed twice.
    ///
    /// Terminal. The file is left exactly as found — a corrupt state file is reported, never
    /// overwritten with empty tracking data (`docs/acceptance/persistence.feature`: "A
    /// corrupt state file is an error, never a silent reset").
    #[error("unreadable tracking state in {}: expected {expected}, found {found}", .path.display())]
    Corrupt {
        /// The state file that could not be read.
        path: PathBuf,
        /// What a readable v1 file would have here, in prose an agent can act on.
        expected: String,
        /// What was actually there — truncated for display by the caller, never elided here.
        found: String,
    },

    /// The file declares a schema version newer than `SCHEMA_VERSION`.
    ///
    /// Terminal, and detected *before* the body is parsed, so a genuinely newer file is
    /// reported as too new rather than as corrupt. The remedy is in the message: upgrade
    /// agentlemancer. The file is left untouched.
    #[error(
        "tracking state in {} has schema version {found}, but this agentlemancer supports {supported} — upgrade agentlemancer to read it",
        .path.display()
    )]
    SchemaTooNew {
        /// The state file that was refused.
        path: PathBuf,
        /// The version the file declares.
        found: u32,
        /// The newest version this build can read (`SCHEMA_VERSION`).
        supported: u32,
    },

    /// The `TrackingState` in hand contains a value the schema cannot express — today only a
    /// path that is not valid UTF-8.
    ///
    /// Terminal, and raised while serializing, before anything is written: a save that cannot
    /// represent the whole state writes nothing, so the previous file survives intact rather
    /// than being replaced by a lossy one.
    #[error("cannot write tracking state to {}: expected {expected}, found {found}", .path.display())]
    Unrepresentable {
        /// The state file that was *not* written.
        path: PathBuf,
        /// What the schema can represent here.
        expected: String,
        /// The offending value.
        found: String,
    },
}

impl StoreError {
    /// Whether trying the same call again could succeed without anything else changing.
    ///
    /// `true` only for `Io`: filesystem conditions change on their own. Content errors are
    /// terminal — retrying a corrupt file, a too-new schema, or an unrepresentable state
    /// re-derives the same answer, and the shell must surface it instead of spinning. The
    /// distinction is read off the variant, never off the message (PRINCIPLES.md "Errors").
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Io { .. } => true,
            Self::Corrupt { .. } | Self::SchemaTooNew { .. } | Self::Unrepresentable { .. } => {
                false
            }
        }
    }
}

/// Atomic, versioned persistence of `TrackingState` in an injected data dir.
///
/// Concrete by design — no port: we own this format, and a temp dir per test exercises the
/// real rename and the real corruption paths, which a mock could not (ARCHITECTURE.md
/// "Dependency strategy"). Cheap to hold and safe to share across the shell's threads; a
/// `Store` caches no content, so every `load` sees the file as it is now, including another
/// instance's writes.
///
/// Concurrent agentlemancers resolve conflicts **last-write-wins**: `save` replaces the file
/// wholesale, so two instances editing different Cards in the same instant can lose one edit.
/// A named trade-off of YAGNI against No Silent Failures — locking or merging is real
/// complexity for a rare two-instance race, and the shell's watcher on `state_path` reloads
/// promptly after any external write, so the losing instance converges instead of drifting.
#[derive(Debug)]
pub struct Store {
    /// The state file, `<data_dir>/state.json`. The data dir is its parent — the temporary
    /// file `save` renames from must be created there, so that the rename stays within one
    /// filesystem and therefore atomic.
    state_path: PathBuf,
}

impl Store {
    /// Prepares `data_dir` for use, creating it and any missing parents (`0700` on unix: the
    /// module docs' "Private").
    ///
    /// Idempotent, and does **not** read `state.json`: a corrupt or too-new file surfaces from
    /// `load`, so the shell can still take `state_path` and start its watcher on a file it
    /// cannot currently parse.
    ///
    /// # Errors
    ///
    /// `StoreError::Io` with `IoAction::CreateDataDir` when the directory cannot be created —
    /// including when the path exists but is not a directory.
    pub fn open(data_dir: PathBuf) -> Result<Self, StoreError> {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&data_dir).map_err(|source| StoreError::Io {
            path: data_dir.clone(),
            action: IoAction::CreateDataDir,
            source,
        })?;
        let mut state_path = data_dir;
        state_path.push(STATE_FILE_NAME);
        Ok(Self { state_path })
    }

    /// A store over `data_dir` that creates nothing (`ADR-0043`): [`Self::load`] reads
    /// `state.json` (missing → `TrackingState::default()`, as [`Self::open`]'s store does), and
    /// [`Self::save`] writes into `data_dir` and fails when it is not there. For a caller that has
    /// already observed the directory and must leave it as it found it (`gentle worktree remove`).
    #[must_use]
    pub fn existing(data_dir: PathBuf) -> Self {
        let mut state_path = data_dir;
        state_path.push(STATE_FILE_NAME);
        Self { state_path }
    }

    /// Reads the user's persisted choices.
    ///
    /// A *missing* file is a fresh install and yields `TrackingState::default()` — nothing
    /// tracked, nothing buried, no aliases, no Groups. Nothing else is treated that way: an
    /// empty file, a truncated one, or one missing a v1 field is an error, because a fresh
    /// install and a lost file must never look alike.
    ///
    /// Whatever is read is handed over verbatim (`TrackingState::from_parts`): no entry is
    /// dropped, reordered, or repaired.
    ///
    /// # Errors
    ///
    /// `StoreError::Io` if the file exists but cannot be read; `StoreError::SchemaTooNew` if
    /// it declares a version newer than `SCHEMA_VERSION`; `StoreError::Corrupt` for any other
    /// unreadable content. On every error the file is left exactly as found.
    pub fn load(&self) -> Result<TrackingState, StoreError> {
        let bytes = match std::fs::read(&self.state_path) {
            Ok(bytes) => bytes,
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {
                return Ok(TrackingState::default());
            }
            Err(source) => {
                return Err(StoreError::Io {
                    path: self.state_path.clone(),
                    action: IoAction::ReadStateFile,
                    source,
                });
            }
        };
        let text = String::from_utf8(bytes).map_err(|error| StoreError::Corrupt {
            path: self.state_path.clone(),
            expected: "UTF-8 encoded JSON".to_owned(),
            found: format!("invalid UTF-8 ({error})"),
        })?;
        dto::parse(&text, &self.state_path)
    }

    /// Persists the user's choices, replacing any previous file.
    ///
    /// Atomic: the whole document is serialized first, written to a uniquely named temporary
    /// file *in the data dir*, fsynced, then renamed over `state.json`. A concurrent `load` —
    /// in this process, another agentlemancer, or the shell's watcher — therefore sees either the
    /// previous file or the new one, never a partial write, and a crash mid-save cannot destroy
    /// the previous state. Unique temporary names are part of that guarantee: two saves racing
    /// on one fixed name would rename interleaved bytes into place. The fsync before the rename
    /// is part of it too: a rename only reorders a directory entry, so without it a power loss
    /// right after `save` returns could point `state.json` at a temp file whose bytes never
    /// left the page cache. The data dir's own entry for the rename is fsynced afterward for
    /// the same reason; unlike the pre-rename fsync, a failure there cannot be silently dropped
    /// (No Silent Failures) and is surfaced as `StoreError::Io` even though `state.json`'s
    /// contents are already correct on disk at that point.
    ///
    /// The temporary file is created **new** (`O_CREAT | O_EXCL`) and `0600` on unix: whatever
    /// already holds its name — a planted symlink included — is refused untouched, never
    /// followed or truncated, and the file renamed into place is readable by the user alone.
    ///
    /// Output is deterministic — saving the same state twice writes identical bytes — so the
    /// shell's "save iff changed" never produces spurious file churn or watcher wakeups.
    ///
    /// # Errors
    ///
    /// `StoreError::Unrepresentable` if the state holds a value the schema cannot express (a
    /// non-UTF-8 path), raised before anything is written; `StoreError::Io` if the temporary
    /// file cannot be written, fsynced, or renamed, or if the data dir cannot be fsynced
    /// afterward. An error before the rename leaves `state.json` as it was; an
    /// `IoAction::SyncDataDir` error comes after the rename, with the new contents in place and
    /// their durability unconfirmed — read the file back to know which.
    pub fn save(&self, state: &TrackingState) -> Result<(), StoreError> {
        let bytes = dto::to_bytes(state, &self.state_path)?;

        let dir = self.state_path.parent().unwrap_or_else(|| Path::new("."));
        let temp_path = dir.join(temp_file_name());

        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        // Nothing to clean up on failure: an exclusive create that failed created nothing, and
        // whatever holds the name is not ours to remove.
        let mut file = options.open(&temp_path).map_err(|source| StoreError::Io {
            path: temp_path.clone(),
            action: IoAction::WriteTempFile,
            source,
        })?;

        if let Err(source) = file.write_all(&bytes) {
            cleanup_temp(&temp_path);
            return Err(StoreError::Io {
                path: temp_path,
                action: IoAction::WriteTempFile,
                source,
            });
        }

        // See the doc comment above: without this, the rename below could put a temp file's
        // *name* in place before its *bytes* survive a crash.
        if let Err(source) = file.sync_all() {
            cleanup_temp(&temp_path);
            return Err(StoreError::Io {
                path: temp_path,
                action: IoAction::SyncTempFile,
                source,
            });
        }
        drop(file);

        if let Err(source) = std::fs::rename(&temp_path, &self.state_path) {
            cleanup_temp(&temp_path);
            return Err(StoreError::Io {
                path: self.state_path.clone(),
                action: IoAction::ReplaceStateFile,
                source,
            });
        }

        // Best-effort in spirit — the rename already succeeded, so `state.json`'s contents are
        // correct regardless — but not in error handling: a failure to fsync the directory
        // entry is surfaced rather than swallowed (No Silent Failures), so a caller who cares
        // about crash durability finds out rather than assuming it happened.
        let dir_file = File::open(dir).map_err(|source| StoreError::Io {
            path: dir.to_path_buf(),
            action: IoAction::SyncDataDir,
            source,
        })?;
        dir_file.sync_all().map_err(|source| StoreError::Io {
            path: dir.to_path_buf(),
            action: IoAction::SyncDataDir,
            source,
        })?;

        Ok(())
    }

    /// The state file this `Store` reads and writes, `<data_dir>/state.json`.
    ///
    /// The path the shell puts a watcher on for watch-and-reload, so another instance's
    /// burial shows up without a restart. Stable for the lifetime of the `Store`, and
    /// meaningful even when the file does not exist or cannot be parsed.
    #[must_use]
    pub fn state_path(&self) -> &Path {
        &self.state_path
    }

    /// The event log's root, `<data_dir>/events`.
    ///
    /// The layout's one-way-door element the binary hands to `agentlemancer-event-log` as its
    /// injected root, composing the two crates' data-dir ownership without either reaching
    /// into the other's domain. This crate only names the folder (`EVENTS_DIR_NAME`); it never
    /// creates it, reads it, or writes into it — that is entirely `agentlemancer-event-log`'s.
    #[must_use]
    pub fn events_root(&self) -> PathBuf {
        self.state_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(EVENTS_DIR_NAME)
    }
}

/// A per-process-unique temporary file name for `Store::save`'s write-then-rename.
///
/// Combines the process id with a monotonically increasing counter so two saves racing on the
/// same `Store` — or two `Store`s in the same process — never pick the same name: a shared,
/// fixed temp name would let one writer's rename land on top of the other's still-being-written
/// bytes, defeating the atomicity `save` promises.
fn temp_file_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{STATE_FILE_NAME}.tmp-{}-{unique}", std::process::id())
}

/// Removes a temp file left behind by a `save` that is already failing for another reason.
///
/// Best-effort cleanup on an already-failing path: if this removal *also* fails — the same
/// disk that just refused a write or a rename may well refuse a delete too — that secondary
/// failure must never mask the primary error the caller is about to see, so it is discarded
/// here rather than propagated. This does not attempt to reap temp litter left by a process
/// that was killed outright before reaching this call at all; that is crash-litter reaping, a
/// different problem, deferred by name and not implemented here.
fn cleanup_temp(temp_path: &Path) {
    let _ = std::fs::remove_file(temp_path);
}

#[cfg(test)]
mod existing_tests {
    //! `ADR-0043`: a store that creates nothing.

    use super::Store;
    use agentlemancer_core::domain::TrackingState;

    #[test]
    fn an_existing_store_loads_a_missing_dir_as_defaults_and_never_creates_it() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let data = dir.path().join("agentlemancer");
        let store = Store::existing(data.clone());
        assert_eq!(
            store.load().unwrap_or_else(|error| panic!("{error}")),
            TrackingState::default()
        );
        assert!(store.save(&TrackingState::default()).is_err());
        assert!(!data.exists(), "nothing was created");
        std::fs::create_dir(&data).unwrap_or_else(|error| panic!("{error}"));
        assert!(store.save(&TrackingState::default()).is_ok());
        assert!(data.join("state.json").is_file());
    }
}
