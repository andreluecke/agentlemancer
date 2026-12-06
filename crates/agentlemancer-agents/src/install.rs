//! The write side of every Integration: reading the user's config, checking a plan against
//! what is on disk now, and putting bytes there atomically.
//!
//! Shared by every adapter, so "abort untouched on drift" and "idempotent apply" are one
//! implementation with one set of tests rather than several that can disagree (Fail at
//! Install Time). What differs between the programs is only how their `after` content is
//! *computed* — a JSON merge for Claude Code, generated plugin and extension files for
//! opencode and omp — and that stays in each adapter.
//!
//! # The apply contract
//!
//! `apply` classifies **every** write before performing **any** of them, so a plan that is
//! stale in its last file writes nothing at all. Per write, in this precedence:
//!
//! 1. On disk == `after` → **already applied**. Nothing is written and no error is raised.
//!    This is what makes applying a plan twice a no-op, and it deliberately outranks the
//!    drift check below: after a successful apply the file no longer matches `before`, and
//!    that must not read as drift.
//! 2. On disk == `before` → **pending**. The write happens.
//! 3. Anything else → `IntegrationError::PlanStale`, and nothing is written anywhere. The
//!    file changed between the plan the user was shown and the moment they confirmed it, so
//!    the approved plan no longer describes reality (`docs/acceptance/integration.feature`:
//!    "Config drift between plan and apply aborts").
//!
//! A missing file is a first-class state in that comparison, distinct from an empty one:
//! `before: None` means "there was no file", and finding an empty file where the plan
//! recorded no file *is* drift.
//!
//! # What atomicity means here, exactly
//!
//! Per file it is real: content is written to a temporary file in the destination's own
//! directory, fsynced, then renamed over the destination, so a concurrent reader — the agent
//! harness itself, which reads its config whenever it likes — sees either the old file or the
//! new one, never a half-written one, and a crash mid-write cannot destroy the old one.
//!
//! Across files it is validate-then-write, not a transaction: a plan whose second write fails
//! with an I/O error leaves the first one applied. Claude Code's plan holds exactly one write;
//! opencode's and omp's hold a few. It is documented rather than defended against because the
//! honest remedy for a partially applied multi-file plan is to re-run install (which is
//! idempotent), not a rollback that could itself fail halfway (YAGNI, with the trade-off
//! named).
//!
//! # Symlinked configs: follow the link, do not replace it
//!
//! Dotfiles managed in a git repository and symlinked into place are a legitimate, common
//! setup — `~/.claude/settings.json` is very often a link into `~/dotfiles`. A write-then-rename
//! aimed at the *link* would silently replace it with a regular file: the user's link is gone,
//! their repository never sees the change, and their next `stow`/`chezmoi` run quietly reverts
//! agentlemancer's install. So the ruling is **follow the link, never refuse it and never replace
//! it**: `write_atomically` resolves the whole symlink chain first and writes atomically at the
//! *resolved* target, in that target's own directory. The link keeps pointing where it pointed,
//! and the repository behind it receives the change.
//!
//! Two consequences, both deliberate:
//!
//! - **Permissions are preserved, exactly.** The temporary file is created `0600`
//!   (`create_new`, so nothing already at the temp path — a planted file or symlink — is ever
//!   opened), then, before a byte is written, set to the resolved target's own mode through
//!   its open handle, which the umask does not touch. So a `0600` config stays `0600`, a `0664`
//!   one stays `0664`, and the temp file is never wider than the file it replaces, not even for
//!   the moment before the rename. A file that did not exist yet gets `0600`: a config holds
//!   API keys and tokens, so the private mode is the safe one to start from.
//! - **Only a regular file is written through.** Anything else at the end of the chain — a
//!   directory, a FIFO, a socket, a device — is `IntegrationError::ConfigUnexpected` with the
//!   remedy in the message, because writing "atomically" onto one of those either cannot work
//!   or destroys something that is not a config file. A *dangling* link is fine: its target is
//!   created, which is exactly what installing into a fresh dotfiles checkout needs.

use std::fs::{self, FileType, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::fs::{FileTypeExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::ports::{InstallPlan, IntegrationError, PlannedWrite};

use crate::briefly;

/// How the absence of a file is spelled in a `PlanStale` error's `expected`/`found`.
///
/// Those fields are `String`s, so "there was no file" needs a spelling; this is it, in one
/// place, so a user comparing the two halves of a drift report is never left guessing whether
/// an empty side meant "empty file" or "no file".
pub(crate) const ABSENT: &str = "<no file>";

/// The version-independent half of the generated-file marker — the text recognition matches.
///
/// ONE-WAY DOOR, frozen: every file agentlemancer has ever generated contains this, so
/// matching on it (`is_generated`) is what lets a
/// *newer* agentlemancer recognize, replace, and uninstall an *older* agentlemancer's file.
/// Recognizing the versioned marker instead would strand every installed file the moment the
/// version moved: install would see a stranger's file at its own path and abort, and uninstall
/// would leave it in place forever.
pub(crate) const GENERATED_MARKER_PREFIX: &str = "agentlemancer-integration";

/// The key the generated TUI package's `package.json` carries its marker under — JSON has no
/// comment syntax, so the marker travels as a field opencode's manifest reader ignores.
pub(crate) const MANIFEST_MARKER_KEY: &str = "_agentlemancer";

/// The marker written on the first line of every file agentlemancer generates whole.
///
/// Only used for files agentlemancer *creates* — today opencode's plugin. It is deliberately not
/// used for files agentlemancer merges into (`settings.json`), where the user's own content is
/// the point and a banner would be vandalism.
///
/// The version moves when the *content contract* of a generated file changes, so that a file
/// on disk says which contract produced it. `v2` reported the tightened opencode plugin payload
/// (an event allow-list and four fixed fields, no `properties` passthrough); `v3` added
/// `session.created` to that allow-list and read the session id out of a nested `info` as well
/// as a flat `sessionID` — see `crate::opencode`; Arc 14 kept `v3` while adding the lifecycle
/// ownership gate, because *what* a `v3` file writes was unchanged. `v4` is the rename
/// (`ADR-0046`): the binary the file's argv names moved, so a file that says `v3` is an older
/// generation — `gentle doctor` reports it outdated, and `gentle integration install opencode`
/// rewrites it. Moving it is safe precisely because recognition keys on
/// [`GENERATED_MARKER_PREFIX`], so an older plugin in the field is recognized as agentlemancer's
/// own and rewritten in place rather than refused as a stranger's file.
pub(crate) const GENERATED_MARKER: &str = "agentlemancer-integration v4";

/// The marker on every file of the generated **opencode TUI plugin package** (`ADR-0011`).
///
/// A second version line beside [`GENERATED_MARKER`], not a replacement for it, because there are
/// two generated artifacts with two content contracts: the *server* plugin
/// (`<config>/plugins/agentlemancer.js`, three events, `v4`) and the *TUI* plugin package
/// (`package.json` + `tui.js`, the shown Session's turn as edges, `tui-v4`). opencode forbids one
/// module from exporting both `server()` and `tui()`, so they can never merge; giving them one
/// version would mean moving it whenever *either* contract changed, which would then say
/// something false about the other.
///
/// `tui-v1` reported only `agentlemancer.session.attached` — the Session named by
/// `api.route.current`, at load and after every in-TUI switch. `tui-v2` (Arc 14) reports that
/// Session's *turn* as level edges too, with its task-tool subagents folded into it. `tui-v3` is
/// the rename (`ADR-0046`): the package name, the plugin `id`, the event's wire spelling and the
/// binary its argv names moved. `tui-v4` (Arc 21 slice 2) makes the family idle only when every
/// member is — a background subagent still working after its root went idle keeps the turn busy —
/// and writes nothing for a reply to an ask the family no longer holds.
///
/// Shares [`GENERATED_MARKER_PREFIX`], so [`is_generated`] — the one predicate install and
/// uninstall agree on — recognizes a TUI file of any age exactly as it recognizes a server one.
pub(crate) const GENERATED_TUI_MARKER: &str = "agentlemancer-integration tui-v4";

/// How many symlinks `resolve_write_target` follows before refusing.
///
/// A bound so a link loop is an honest error instead of a hang; well above any real dotfiles
/// setup, where the chain is one link, occasionally two.
const MAX_SYMLINK_HOPS: usize = 16;

/// Whether `content` is a file agentlemancer generated — of any agentlemancer version.
///
/// The single recognition predicate for generated files, so install ("may I overwrite this?")
/// and uninstall ("is this mine to delete?") can never disagree about it.
///
/// The marker counts only **where agentlemancer writes it** — every generated file, of every
/// version, carries it in exactly one of two places: the opening `// agentlemancer-integration…`
/// line of a `.js` file (opencode's server and TUI plugins, omp's extension), or the
/// `_agentlemancer` string of the TUI plugin's `package.json`. A user's file that merely *mentions*
/// the marker — in a comment further down, or another JSON field — is a stranger's, and
/// treating it as ours would overwrite it on install and delete it on uninstall (Arc 13,
/// QA-OMP-STRANGER-MARKER). The prefix is still what matches, so an older version's file stays
/// recognizable.
pub(crate) fn is_generated(content: &str) -> bool {
    generated_marker(content).is_some()
}

/// The whole marker text `content` carries in one of agentlemancer's two marker positions, or `None`
/// when it carries none — the same two positions `is_generated` recognizes, read for what they
/// **say** rather than for whether they exist.
///
/// This is the only reading of a marker in the workspace, and it is public because the question
/// is not the installer's alone: `gentle doctor` compares the marker an installed file carries with
/// the marker *this build* writes, and the two answers only mean something if they are spelled by
/// one function (`ADR-0011`). `Some(a)` vs `Some(b)` with `a != b` is what "an older agentlemancer's
/// file" is; `None` is a stranger's file, which is a different news and never a stale one.
#[must_use]
pub fn generated_marker(content: &str) -> Option<String> {
    if let Some(marker) = content
        .lines()
        .next()
        .unwrap_or_default()
        .strip_prefix("// ")
        .filter(|rest| rest.starts_with(GENERATED_MARKER_PREFIX))
    {
        return Some(marker.to_owned());
    }
    serde_json::from_str::<serde_json::Value>(content)
        .ok()?
        .get(MANIFEST_MARKER_KEY)
        .and_then(serde_json::Value::as_str)
        .filter(|marker| marker.starts_with(GENERATED_MARKER_PREFIX))
        .map(str::to_owned)
}

/// The current content of `path`, or `None` if there is no file there.
///
/// `None` is reserved for a genuinely missing file; every other failure — a directory in the
/// way, a permission error, bytes that are not UTF-8 — is an error, because treating an
/// unreadable config as an absent one is how an installer overwrites something it could not
/// read (prime directive).
pub(crate) fn read_existing(path: &Path) -> Result<Option<String>, IntegrationError> {
    match fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(text)),
            Err(error) => Err(IntegrationError::ConfigUnparseable {
                path: path.to_path_buf(),
                expected: "UTF-8 encoded text".to_owned(),
                found: format!("invalid UTF-8 ({error})"),
            }),
        },
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(IntegrationError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// The `PlannedWrite` that turns `before` into `after`, or `None` when they are already the
/// same bytes.
///
/// The single definition of "this file needs no write", so an already-installed Integration
/// produces an empty `InstallPlan` — which is how `InstallPlan::is_already_installed`
/// becomes true and the user is told it was already installed rather than shown a no-op diff.
pub(crate) fn planned_write(
    path: &Path,
    before: Option<String>,
    after: String,
) -> Option<PlannedWrite> {
    if before.as_deref() == Some(after.as_str()) {
        return None;
    }
    Some(PlannedWrite {
        path: path.to_path_buf(),
        before,
        after,
    })
}

/// The `IntegrationError` a generated file's own foreign-file guard returns — one spelling
/// shared by every generated-file write of every adapter, so no two of them can drift into two
/// remedies for the same situation.
pub(crate) fn foreign_file_error(path: &Path, existing: &str) -> IntegrationError {
    IntegrationError::ConfigUnexpected {
        path: path.to_path_buf(),
        expected: format!(
            "no file, or one agentlemancer generated (marked {GENERATED_MARKER_PREFIX})"
        ),
        found: format!(
            "a file agentlemancer did not write ({}) — move it aside and re-run install",
            briefly(existing)
        ),
    }
}

/// Removes `path` if it holds a file agentlemancer generated, leaving a missing file or a
/// stranger's file exactly alone: the one predicate every generated-file removal shares
/// (opencode's server plugin and TUI package, omp's extension).
///
/// # Errors
///
/// `IntegrationError::ConfigUnparseable` when the existing file is not UTF-8 (so it cannot be
/// checked for the marker, and is therefore left alone); `Io` when it could not be read or
/// removed.
pub(crate) fn remove_generated_file(path: &Path) -> Result<(), IntegrationError> {
    let Some(existing) = read_existing(path)? else {
        return Ok(());
    };
    if is_generated(&existing) {
        return remove_existing(path);
    }
    Ok(())
}

/// Applies `plan` for the adapter belonging to `harness`.
///
/// See the module docs for the full contract: harness match first, then every write
/// classified against disk, then — only if all of them are clean — the writes themselves.
///
/// # Errors
///
/// `IntegrationError::ProgramMismatch` when the plan was built for another harness;
/// `PlanStale` when any file changed since planning (nothing is written); `Io` when a file
/// could not be read or written; `ConfigUnparseable` when a file that must be compared is not
/// UTF-8.
pub(crate) fn apply(plan: &InstallPlan, harness: HarnessKind) -> Result<(), IntegrationError> {
    if plan.harness != harness {
        return Err(IntegrationError::ProgramMismatch {
            expected: harness,
            found: plan.harness,
        });
    }

    let mut pending: Vec<&PlannedWrite> = Vec::new();
    for write in &plan.writes {
        let current = read_existing(&write.path)?;
        if current.as_deref() == Some(write.after.as_str()) {
            continue;
        }
        if current == write.before {
            pending.push(write);
            continue;
        }
        // Both halves go through `briefly`: a drift report embeds two versions of the user's
        // *config file*, and a config file holds API keys, tokens, and environment blocks. An
        // error message is logged, pasted into issues, and read by agents, so it carries enough
        // to identify the drift and no more (prime directive: do no harm to the observed).
        return Err(IntegrationError::PlanStale {
            path: write.path.clone(),
            expected: briefly(write.before.as_deref().unwrap_or(ABSENT)),
            found: briefly(current.as_deref().unwrap_or(ABSENT)),
        });
    }

    for write in pending {
        write_atomically(&write.path, &write.after)?;
    }
    Ok(())
}

/// Puts `contents` at `path` — following symlinks to their target — creating missing parent
/// directories, so that no reader ever sees a partial file.
///
/// Temp file in the *resolved* destination's own directory (so the rename stays on one
/// filesystem and is therefore atomic), fsync, mode carried over from the file being replaced,
/// rename. A failure at any step leaves the previous file exactly as it was, and the temp file
/// is cleaned up best-effort — a cleanup failure never masks the error the caller is about to
/// see.
///
/// See the module docs ("Symlinked configs") for why the link is followed rather than replaced
/// or refused.
///
/// # Errors
///
/// `IntegrationError::ConfigUnexpected` when the symlink chain ends at something that is not a
/// regular file, or is longer than `MAX_SYMLINK_HOPS`; `Io` for every filesystem failure,
/// naming the file the step targeted.
pub(crate) fn write_atomically(path: &Path, contents: &str) -> Result<(), IntegrationError> {
    let target = resolve_write_target(path)?;
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(|source| IntegrationError::Io {
        path: dir.to_path_buf(),
        source,
    })?;

    // Read before writing: once the rename has happened the mode of the file being replaced is
    // gone. A file that does not exist yet starts private (see the module docs).
    let mode = fs::metadata(&target).map_or(NEW_FILE_MODE, |metadata| {
        metadata.permissions().mode() & 0o7777
    });

    let temp_path = dir.join(temp_file_name(&target));
    if let Err(error) = write_and_sync(&temp_path, contents, mode) {
        cleanup_temp(&temp_path);
        return Err(error);
    }

    if let Err(source) = fs::rename(&temp_path, &target) {
        cleanup_temp(&temp_path);
        return Err(IntegrationError::Io {
            path: target,
            source,
        });
    }
    Ok(())
}

/// The file `write_atomically` actually writes: `path` with every symlink in its chain
/// resolved.
///
/// A path with nothing at it resolves to itself — including a *dangling* link's target, which
/// is created. Anything at the end of the chain that is not a regular file is refused, since
/// there is no honest way to write-then-rename onto it.
fn resolve_write_target(path: &Path) -> Result<PathBuf, IntegrationError> {
    let mut current = path.to_path_buf();

    for _ in 0..MAX_SYMLINK_HOPS {
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            // Nothing there: this is where the file gets created.
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => return Ok(current),
            Err(source) => {
                return Err(IntegrationError::Io {
                    path: current,
                    source,
                });
            }
        };

        let file_type = metadata.file_type();
        if file_type.is_symlink() {
            let link = fs::read_link(&current).map_err(|source| IntegrationError::Io {
                path: current.clone(),
                source,
            })?;
            let next = if link.is_absolute() {
                link
            } else {
                current.parent().unwrap_or(Path::new(".")).join(link)
            };
            current = next;
            continue;
        }

        if file_type.is_file() {
            return Ok(current);
        }

        return Err(IntegrationError::ConfigUnexpected {
            path: current,
            expected: "a regular file, or a symlink to one".to_owned(),
            found: format!(
                "{} — agentlemancer will not write through that; move it aside and re-run install",
                describe_file_type(file_type)
            ),
        });
    }

    Err(IntegrationError::ConfigUnexpected {
        path: path.to_path_buf(),
        expected: format!("a chain of at most {MAX_SYMLINK_HOPS} symlinks"),
        found: "a longer chain, or a symlink loop — repoint the link and re-run install".to_owned(),
    })
}

/// A short human-readable name for what sits at a path, for a `found:` field.
///
/// Unix-only, like the rest of the crate (see the crate docs' platform note).
fn describe_file_type(file_type: FileType) -> &'static str {
    if file_type.is_dir() {
        "a directory"
    } else if file_type.is_fifo() {
        "a FIFO (named pipe)"
    } else if file_type.is_socket() {
        "a socket"
    } else if file_type.is_block_device() {
        "a block device"
    } else if file_type.is_char_device() {
        "a character device"
    } else {
        "not a regular file"
    }
}

/// Removes `path` if it is there.
///
/// Uninstall's counterpart to `write_atomically`: a missing file is success, because
/// uninstalling something that is not installed changes nothing and is not a failure
/// (idempotent uninstall).
///
/// # Errors
///
/// `IntegrationError::Io` when the file exists but could not be removed.
pub(crate) fn remove_existing(path: &Path) -> Result<(), IntegrationError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(IntegrationError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// The mode a config agentlemancer creates for the first time gets: owner read/write only.
const NEW_FILE_MODE: u32 = 0o600;

/// Creates `temp_path` `0600` — refusing anything already there, symlinks included — sets it to
/// exactly `mode` through the open handle (`fchmod`, which the umask does not narrow) before any
/// content exists in it, writes the bytes, and flushes them to the device, so the rename that
/// follows cannot point the destination at content that never left the page cache.
fn write_and_sync(temp_path: &Path, contents: &str, mode: u32) -> Result<(), IntegrationError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(NEW_FILE_MODE)
        .open(temp_path)
        .map_err(|source| IntegrationError::Io {
            path: temp_path.to_path_buf(),
            source,
        })?;
    file.set_permissions(Permissions::from_mode(mode))
        .map_err(|source| IntegrationError::Io {
            path: temp_path.to_path_buf(),
            source,
        })?;
    file.write_all(contents.as_bytes())
        .map_err(|source| IntegrationError::Io {
            path: temp_path.to_path_buf(),
            source,
        })?;
    file.sync_all().map_err(|source| IntegrationError::Io {
        path: temp_path.to_path_buf(),
        source,
    })
}

/// A temp name that no other write — in this process or another agentlemancer — can collide with.
///
/// Named after its destination so that litter from a killed process is identifiable, and
/// dot-prefixed so a directory another harness scans (opencode's plugin directory) does not
/// pick it up as a plugin in the instant before the rename.
fn temp_file_name(path: &Path) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem = path.file_name().map_or_else(
        || "file".to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );
    format!(".{stem}.agentlemancer-tmp-{}-{unique}", std::process::id())
}

/// Best-effort removal of a temp file on an already-failing path; a second failure here must
/// never replace the first one the caller is about to see.
fn cleanup_temp(temp_path: &Path) {
    let _ = fs::remove_file(temp_path);
}

#[cfg(test)]
mod tests {
    use super::{
        ABSENT, apply, planned_write, read_existing, remove_existing, write_and_sync,
        write_atomically,
    };
    use agentlemancer_core::domain::HarnessKind;
    use agentlemancer_core::ports::{InstallPlan, IntegrationError, PlannedWrite};
    use std::fmt::Debug;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what} must succeed, got Err({error:?})"),
        }
    }

    fn failure<T: Debug, E>(result: Result<T, E>, what: &str) -> E {
        match result {
            Ok(value) => panic!("{what} must fail, got Ok({value:?})"),
            Err(error) => error,
        }
    }

    fn temp_dir() -> TempDir {
        ok(TempDir::new(), "creating a temp dir")
    }

    fn write(path: &Path, contents: &str) {
        if let Some(parent) = path.parent() {
            ok(std::fs::create_dir_all(parent), "creating a fixture dir");
        }
        ok(std::fs::write(path, contents), "writing a fixture file");
    }

    fn read(path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn plan(writes: Vec<PlannedWrite>) -> InstallPlan {
        InstallPlan {
            harness: HarnessKind::ClaudeCode,
            writes,
        }
    }

    fn write_of(path: &Path, before: Option<&str>, after: &str) -> PlannedWrite {
        PlannedWrite {
            path: path.to_path_buf(),
            before: before.map(ToOwned::to_owned),
            after: after.to_owned(),
        }
    }

    #[test]
    fn a_missing_file_reads_as_absent_and_an_empty_one_as_empty() {
        let dir = temp_dir();
        let missing = dir.path().join("missing.json");
        let empty = dir.path().join("empty.json");
        write(&empty, "");

        assert_eq!(ok(read_existing(&missing), "reading a missing file"), None);
        assert_eq!(
            ok(read_existing(&empty), "reading an empty file"),
            Some(String::new()),
            "\"no file\" and \"empty file\" are different drift baselines"
        );
    }

    #[test]
    fn a_file_that_is_not_utf8_is_reported_rather_than_treated_as_absent() {
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        ok(std::fs::write(&path, [0xff, 0xfe, 0x00]), "writing bytes");

        let error = failure(read_existing(&path), "reading non-UTF-8 config");

        match error {
            IntegrationError::ConfigUnparseable {
                path: at, found, ..
            } => {
                assert_eq!(at, path);
                assert!(found.contains("UTF-8"), "{found}");
            }
            other => panic!("expected ConfigUnparseable, got {other:?}"),
        }
    }

    #[test]
    fn nothing_is_planned_when_the_content_is_already_there() {
        let path = PathBuf::from("/home/u/.claude/settings.json");

        assert_eq!(
            planned_write(&path, Some("same".to_owned()), "same".to_owned()),
            None
        );
        assert!(planned_write(&path, None, String::new()).is_some());
    }

    #[test]
    fn apply_writes_the_planned_content_and_creates_missing_parents() {
        let dir = temp_dir();
        let path = dir.path().join("nested/deeper/settings.json");

        ok(
            apply(
                &plan(vec![write_of(&path, None, "{\"v\":1}\n")]),
                HarnessKind::ClaudeCode,
            ),
            "applying a fresh write",
        );

        assert_eq!(read(&path), Some("{\"v\":1}\n".to_owned()));
    }

    #[test]
    fn applying_the_same_plan_twice_writes_nothing_the_second_time() {
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        write(&path, "before\n");
        let same = plan(vec![write_of(&path, Some("before\n"), "after\n")]);

        ok(apply(&same, HarnessKind::ClaudeCode), "first apply");
        ok(
            apply(&same, HarnessKind::ClaudeCode),
            "re-applying an already-applied plan",
        );

        assert_eq!(read(&path), Some("after\n".to_owned()));
    }

    #[test]
    fn a_config_that_changed_since_planning_aborts_with_nothing_written() {
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        write(&path, "the user edited this\n");

        let error = failure(
            apply(
                &plan(vec![write_of(&path, Some("what we saw\n"), "ours\n")]),
                HarnessKind::ClaudeCode,
            ),
            "applying a plan whose file drifted",
        );

        match error {
            IntegrationError::PlanStale {
                path: at,
                expected,
                found,
            } => {
                assert_eq!(at, path);
                // Trimmed by `briefly` — see the secrets test below.
                assert_eq!(expected, "what we saw");
                assert_eq!(found, "the user edited this");
            }
            other => panic!("expected PlanStale, got {other:?}"),
        }
        assert_eq!(
            read(&path),
            Some("the user edited this\n".to_owned()),
            "the user's file must be byte-for-byte unchanged"
        );
    }

    #[test]
    fn a_file_appearing_where_the_plan_recorded_none_is_drift() {
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        write(&path, "");

        let error = failure(
            apply(
                &plan(vec![write_of(&path, None, "ours\n")]),
                HarnessKind::ClaudeCode,
            ),
            "applying a plan that expected no file",
        );

        match error {
            IntegrationError::PlanStale {
                expected, found, ..
            } => {
                assert_eq!(expected, ABSENT);
                assert_eq!(found, "", "an empty file is not an absent file");
            }
            other => panic!("expected PlanStale, got {other:?}"),
        }
    }

    #[test]
    fn one_stale_write_prevents_every_write_in_the_plan() {
        let dir = temp_dir();
        let clean = dir.path().join("clean.json");
        let drifted = dir.path().join("drifted.json");
        write(&clean, "old\n");
        write(&drifted, "someone else\n");

        let error = failure(
            apply(
                &plan(vec![
                    write_of(&clean, Some("old\n"), "new\n"),
                    write_of(&drifted, Some("old\n"), "new\n"),
                ]),
                HarnessKind::ClaudeCode,
            ),
            "applying a plan with one drifted file",
        );

        assert!(
            matches!(error, IntegrationError::PlanStale { .. }),
            "{error:?}"
        );
        assert_eq!(
            read(&clean),
            Some("old\n".to_owned()),
            "validation completes before any write: all-or-nothing"
        );
    }

    #[test]
    fn a_plan_for_another_program_is_refused_rather_than_written() {
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        let foreign = InstallPlan {
            harness: HarnessKind::Opencode,
            writes: vec![write_of(&path, None, "oops\n")],
        };

        let error = failure(
            apply(&foreign, HarnessKind::ClaudeCode),
            "applying an opencode plan through the claude adapter",
        );

        match error {
            IntegrationError::ProgramMismatch { expected, found } => {
                assert_eq!(expected, HarnessKind::ClaudeCode);
                assert_eq!(found, HarnessKind::Opencode);
            }
            other => panic!("expected ProgramMismatch, got {other:?}"),
        }
        assert_eq!(read(&path), None, "nothing was written");
    }

    #[test]
    fn an_empty_plan_applies_cleanly_and_touches_nothing() {
        let dir = temp_dir();
        let before: Vec<PathBuf> = ok(std::fs::read_dir(dir.path()), "listing a temp dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();

        ok(
            apply(&plan(Vec::new()), HarnessKind::ClaudeCode),
            "applying an already-installed plan",
        );

        let after: Vec<PathBuf> = ok(std::fs::read_dir(dir.path()), "listing a temp dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        assert_eq!(before, after);
    }

    #[test]
    fn an_atomic_write_leaves_no_temp_litter_behind() {
        let dir = temp_dir();
        let path = dir.path().join("plugin.js");

        ok(write_atomically(&path, "content\n"), "writing atomically");

        let entries: Vec<String> = ok(std::fs::read_dir(dir.path()), "listing the dir")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["plugin.js".to_owned()]);
        assert_eq!(read(&path), Some("content\n".to_owned()));
    }

    #[test]
    fn a_drift_report_never_embeds_a_config_whole() {
        // A settings.json holds API keys and environment blocks; a drift report is logged,
        // pasted into issues, and read by agents. It identifies the drift and no more.
        let dir = temp_dir();
        let path = dir.path().join("settings.json");
        let secret = format!("{{\"env\":{{\"API_KEY\":\"{}\"}}}}\n", "s3cret".repeat(200));
        write(&path, &secret);

        let error = failure(
            apply(
                &plan(vec![write_of(&path, Some("what we saw\n"), "ours\n")]),
                HarnessKind::ClaudeCode,
            ),
            "applying a plan whose file drifted into secrets",
        );

        match error {
            IntegrationError::PlanStale { found, .. } => {
                assert_eq!(
                    found,
                    crate::briefly(&secret),
                    "the finding is capped through the crate's own truncation"
                );
                assert!(found.len() < secret.len(), "{found}");
                assert!(found.ends_with("… (truncated)"), "{found}");
            }
            other => panic!("expected PlanStale, got {other:?}"),
        }
        assert_eq!(read(&path), Some(secret), "and nothing was written");
    }

    #[test]
    fn a_symlinked_config_keeps_its_link_and_its_target_receives_the_write() {
        // Dotfiles managed in a repository and symlinked into place: replacing the link with a
        // regular file would lose the link and leave the repository unchanged, so the next
        // dotfiles sync would silently revert the install.
        let dir = temp_dir();
        let real = dir.path().join("dotfiles/settings.json");
        let link = dir.path().join("claude/settings.json");
        write(&real, "in the repository\n");
        ok(
            std::fs::create_dir_all(dir.path().join("claude")),
            "creating the config dir",
        );
        ok(
            std::os::unix::fs::symlink(&real, &link),
            "symlinking the config into place",
        );

        ok(write_atomically(&link, "ours\n"), "writing through a link");

        assert!(
            ok(std::fs::symlink_metadata(&link), "stat of the link")
                .file_type()
                .is_symlink(),
            "the link itself must survive the write"
        );
        assert_eq!(read(&real), Some("ours\n".to_owned()));
        let entries: Vec<String> = ok(
            std::fs::read_dir(dir.path().join("dotfiles")),
            "listing the repository dir",
        )
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
        assert_eq!(
            entries,
            vec!["settings.json".to_owned()],
            "the temp file is written next to the target, and renamed onto it"
        );
    }

    #[test]
    fn a_dangling_symlink_has_its_target_created() {
        // Installing into a fresh dotfiles checkout: the link is there, the file is not yet.
        let dir = temp_dir();
        let real = dir.path().join("dotfiles/settings.json");
        let link = dir.path().join("settings.json");
        ok(
            std::fs::create_dir_all(dir.path().join("dotfiles")),
            "creating the repository dir",
        );
        ok(std::os::unix::fs::symlink(&real, &link), "symlinking");

        ok(
            write_atomically(&link, "ours\n"),
            "writing through a dangling link",
        );

        assert_eq!(read(&real), Some("ours\n".to_owned()));
    }

    #[test]
    fn a_relative_symlink_is_resolved_against_its_own_directory() {
        let dir = temp_dir();
        let real = dir.path().join("config/actual.json");
        let link = dir.path().join("config/settings.json");
        write(&real, "old\n");
        ok(
            std::os::unix::fs::symlink(Path::new("actual.json"), &link),
            "symlinking relatively",
        );

        ok(
            write_atomically(&link, "ours\n"),
            "writing through a relative link",
        );

        assert_eq!(read(&real), Some("ours\n".to_owned()));
    }

    #[test]
    fn the_replaced_files_permissions_are_preserved() {
        use std::os::unix::fs::PermissionsExt as _;

        // `0600` must not be widened; `0664` must not be narrowed by the umask (a usual `022`
        // would turn a freshly created `0664` into `0644`): another program's file keeps its mode.
        for (fixture_mode, why) in [
            (
                0o600,
                "a private config must not be widened by agentlemancer writing to it",
            ),
            (
                0o664,
                "a group-writable config must not be narrowed by the umask",
            ),
        ] {
            let dir = temp_dir();
            let path = dir.path().join("settings.json");
            write(&path, "old\n");
            ok(
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(fixture_mode)),
                "setting the fixture's mode",
            );

            ok(write_atomically(&path, "ours\n"), "writing atomically");

            let mode = ok(std::fs::metadata(&path), "stat of the written file")
                .permissions()
                .mode()
                & 0o7777;
            assert_eq!(mode, fixture_mode, "{why}: got {mode:o}");
        }

        // A file that did not exist yet starts private.
        let dir = temp_dir();
        let fresh = dir.path().join("fresh.json");
        ok(write_atomically(&fresh, "ours\n"), "creating a new config");
        let mode = ok(std::fs::metadata(&fresh), "stat of the new file")
            .permissions()
            .mode()
            & 0o7777;
        assert_eq!(mode, 0o600, "a new config must start private, got {mode:o}");
    }

    #[test]
    fn the_temp_file_of_a_private_config_is_never_readable_by_others() {
        use std::os::unix::fs::PermissionsExt as _;

        // The temp file holds the whole merged config — API keys included — before the rename.
        // Its mode is the target's from creation on, so there is no instant in which a `0600`
        // config sits in a world-readable copy.
        let dir = temp_dir();
        let temp = dir.path().join(".settings.json.tmp");

        ok(
            write_and_sync(&temp, "secret\n", 0o600),
            "writing the temp file",
        );

        let mode = ok(std::fs::metadata(&temp), "stat of the temp file")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode & 0o077,
            0,
            "the temp file must never be readable by group or others, got {mode:o}"
        );

        // Nothing already at the temp path is opened: a planted symlink would otherwise
        // redirect the private bytes somewhere its planter can read.
        let planted = dir.path().join(".planted.tmp");
        let elsewhere = dir.path().join("elsewhere");
        ok(
            std::os::unix::fs::symlink(&elsewhere, &planted),
            "planting a symlink",
        );
        failure(
            write_and_sync(&planted, "secret\n", 0o600),
            "writing through a planted symlink",
        );
        assert_eq!(
            read(&elsewhere),
            None,
            "the link's target must not be created"
        );
    }

    #[test]
    fn a_path_that_is_not_a_regular_file_is_refused_with_a_remedy() {
        use std::os::unix::fs::FileTypeExt as _;

        let dir = temp_dir();
        let fifo = dir.path().join("settings.json");
        let made = ok(
            std::process::Command::new("mkfifo").arg(&fifo).status(),
            "running mkfifo",
        );
        assert!(made.success(), "mkfifo must create the fixture: {made:?}");

        let error = failure(
            write_atomically(&fifo, "ours\n"),
            "writing onto a named pipe",
        );

        match error {
            IntegrationError::ConfigUnexpected {
                path,
                expected,
                found,
            } => {
                assert_eq!(path, fifo);
                assert!(expected.contains("regular file"), "{expected}");
                assert!(found.contains("FIFO"), "{found}");
                assert!(found.contains("re-run install"), "remedy: {found}");
            }
            other => panic!("expected ConfigUnexpected, got {other:?}"),
        }
        assert!(
            ok(std::fs::symlink_metadata(&fifo), "stat of the fifo")
                .file_type()
                .is_fifo(),
            "the fifo is left exactly where it is"
        );
    }

    #[test]
    fn a_symlink_loop_is_refused_rather_than_followed_forever() {
        let dir = temp_dir();
        let first = dir.path().join("a.json");
        let second = dir.path().join("b.json");
        ok(std::os::unix::fs::symlink(&second, &first), "linking a→b");
        ok(std::os::unix::fs::symlink(&first, &second), "linking b→a");

        let error = failure(write_atomically(&first, "ours\n"), "writing into a loop");

        assert!(
            matches!(error, IntegrationError::ConfigUnexpected { .. }),
            "{error:?}"
        );
    }

    #[test]
    fn a_generated_file_is_recognized_across_marker_versions() {
        use super::{
            GENERATED_MARKER, GENERATED_MARKER_PREFIX, GENERATED_TUI_MARKER, is_generated,
        };

        assert!(is_generated(&format!(
            "// {GENERATED_MARKER} — generated\n"
        )));
        assert!(
            is_generated(&format!("// {GENERATED_TUI_MARKER} — generated\n")),
            "the TUI package's files are agentlemancer's own, so install may replace them and \
             uninstall may remove them"
        );
        assert!(
            GENERATED_TUI_MARKER.starts_with(GENERATED_MARKER_PREFIX),
            "one recognition predicate for both artifacts, or uninstall strands one of them"
        );
        assert_ne!(
            GENERATED_TUI_MARKER, GENERATED_MARKER,
            "two content contracts, two versions that move independently (ADR-0011)"
        );
        assert!(
            is_generated("// agentlemancer-integration v1 — generated by an older agentlemancer\n"),
            "an older agentlemancer's file must stay recognizable, or install aborts and \
             uninstall strands it"
        );
        assert!(GENERATED_MARKER.starts_with(GENERATED_MARKER_PREFIX));
        assert!(!is_generated("export const mine = async () => ({});\n"));
    }

    /// Arc 13 QA-OMP-STRANGER-MARKER: the marker counts only where agentlemancer writes it — the
    /// opening `// agentlemancer-integration…` line of a generated `.js` file, or the `_agentlemancer`
    /// value of the generated TUI `package.json`. A user's file that merely *mentions* the
    /// marker is a stranger's, and install must not overwrite it nor uninstall delete it.
    #[test]
    fn a_file_that_only_mentions_the_marker_is_not_generated() {
        use super::{GENERATED_TUI_MARKER, is_generated};

        assert!(
            !is_generated(
                "// my own extension; notes mention agentlemancer-integration omp-v1\n\
                 export default function(pi) {}\n"
            ),
            "a comment naming the marker mid-line is the user's own file"
        );
        assert!(
            !is_generated("// mine\n// agentlemancer-integration v3 — copied for reference\n"),
            "the marker below the first line is not agentlemancer's opening line"
        );
        assert!(
            !is_generated("{\n  \"description\": \"uses agentlemancer-integration v3\"\n}\n"),
            "a JSON file naming the marker in another field is the user's own"
        );
        assert!(
            is_generated(&format!(
                "{{\n  \"_agentlemancer\": \"{GENERATED_TUI_MARKER} — generated by \
                 `agentlemancer integration install opencode`. Do not edit.\",\n  \
                 \"name\": \"agentlemancer-tui\"\n}}\n"
            )),
            "the generated TUI package.json carries the marker in `_agentlemancer` and stays ours"
        );
    }

    #[test]
    fn removing_a_file_that_is_not_there_succeeds() {
        let dir = temp_dir();
        let path = dir.path().join("plugin.js");
        write(&path, "x");

        ok(remove_existing(&path), "removing an existing file");
        ok(remove_existing(&path), "removing it again");

        assert_eq!(read(&path), None);
    }
}
