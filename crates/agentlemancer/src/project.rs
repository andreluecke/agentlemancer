//! `gentle project add|hide|unhide <path>` — the explicit project writes (`ADR-0031`).
//!
//! `gentle raise`'s shape, minus the tick: these writes read no observation, so nothing is gathered.
//!
//! 1. the path must exist and be a folder; it is made absolute and symlink-resolved;
//! 2. it resolves to its project exactly as the gather resolves a sticky path: a repository's
//!    root (a linked worktree resolves to its main checkout's root), else the folder itself — which
//!    is also a **bare hub's** identity, its own path, so naming the hub adds or hides it. "Else"
//!    needs affirmative evidence: a folder with a `.git` at or above it that git could not read is
//!    refused, never taken for a plain folder;
//! 3. one [`plan_project`], which is where "already added", "already hidden" and "not hidden" are
//!    decided — never here;
//! 4. one `execute_headless`, the shell's one tracking-write path.
//!
//! Each is idempotent: a write that would change nothing reports itself and exits 0. A hide from
//! here never fills the sidebar's `u` slot (R3): it runs in another process; `unhide` reverses
//! it. Every path is another program's text on the way to the terminal and is minted inert at the
//! interpolation (`ADR-0026`).

use std::io::Write as _;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{CryptId, InertText, TickId};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::{Planned, ProjectVerb, RefusalReason, plan_project};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_event_log::EventLog;
use agentlemancer_store::Store;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_probe::WorktreeProbe;

use crate::{config, paths, raise};

/// Adds, hides or unhides the project `path` belongs to.
///
/// # Errors
///
/// A path that does not exist or is not a folder; a path whose project could not be resolved
/// (git failed, or a worktree's link to its repository is broken) — never guessed as a plain
/// folder; an unresolvable data dir, store, event log or config; a tracking store that could not
/// be **loaded** (saving over `TrackingState::default()` would erase every choice the user has
/// made); and a state file that could not be written. A write that would change nothing is
/// **not** an error.
pub(crate) fn run(verb: ProjectVerb, path: &Path) -> anyhow::Result<()> {
    let loaded_config = config::load(&paths::config_path()?)?;
    let words = loaded_config.config.words();
    let crypt = resolve_project(path)?;

    let data_dir = paths::data_dir()?;
    let store = Store::open(data_dir)?;
    let log = EventLog::open(store.events_root())?;
    let tracking = store.load()?;

    match plan_project(verb, crypt.clone(), &tracking) {
        Planned::Do(first, rest) => {
            let ports = raise::headless_ports(&log, &loaded_config.config)?;
            if let Err(first_failure) = raise::execute_headless(
                &ports,
                &store,
                &loaded_config.config,
                std::iter::once(first).chain(rest).collect(),
                verb_label(verb),
                TickId::new(1),
            ) {
                anyhow::bail!("nothing was recorded: {first_failure}");
            }
            let _ = writeln!(
                crate::terminal::stdout(),
                "agentlemancer: {}",
                done_line(verb, &crypt, words)
            );
            Ok(())
        }
        Planned::Refuse(refusal) => match refusal.reason {
            // The idempotent answers: the record is already what was asked for.
            reason @ (RefusalReason::AlreadyAdded { .. }
            | RefusalReason::AlreadyHidden { .. }
            | RefusalReason::NotHidden { .. }) => {
                let _ = writeln!(
                    crate::terminal::stdout(),
                    "agentlemancer: {}",
                    reason.full_in(words)
                );
                Ok(())
            }
            other => anyhow::bail!("{}", other.full_in(words)),
        },
        Planned::NeedsConfirm(confirmation) => anyhow::bail!(
            "the project write unexpectedly needs a confirmation ({:?}) — nothing was written",
            confirmation.reason
        ),
    }
}

/// The action word `execute_all` labels its outcomes with — the sidebar's own.
const fn verb_label(verb: ProjectVerb) -> &'static str {
    match verb {
        ProjectVerb::Add => "Add",
        ProjectVerb::Hide => "Hide",
        ProjectVerb::Unhide => "Unhide",
    }
}

/// The one success line.
fn done_line(verb: ProjectVerb, crypt: &CryptId, words: Words) -> String {
    let path = InertText::from_untrusted(&crypt.as_path().to_string_lossy());
    let noun = match words {
        Words::Necromancer => "Crypt",
        Words::Plain => "project",
    };
    let path = path.as_str();
    match verb {
        ProjectVerb::Add => {
            format!("added the {noun} at {path} — it is drawn even with no Session in it")
        }
        ProjectVerb::Hide => format!(
            "hid the {noun} at {path} — drawn only while a living agent is in it; \
             `gentle project unhide` brings it back"
        ),
        ProjectVerb::Unhide => format!("unhid the {noun} at {path}"),
    }
}

/// `path` resolved to its project's identity, as the gather resolves a sticky path.
///
/// # Errors
///
/// A missing path, a path that is not a folder, and every resolution that did not answer —
/// a failure is never taken for "a plain folder".
pub(crate) fn resolve_project(path: &Path) -> anyhow::Result<CryptId> {
    let shown = |path: &Path| {
        InertText::from_untrusted(&path.to_string_lossy())
            .as_str()
            .to_owned()
    };
    let folder = match std::fs::canonicalize(path) {
        Ok(folder) => folder,
        Err(error) => anyhow::bail!(
            "{} cannot be read ({error}) — nothing was written",
            shown(path)
        ),
    };
    if !folder.is_dir() {
        anyhow::bail!("{} is not a folder — nothing was written", shown(&folder));
    }
    let root: PathBuf = match RepoProbe::on_path().resolve(&folder) {
        Ok(Some(info)) => info.root,
        // git says "not a working tree" both for a plain folder and for a repository it cannot
        // read (a malformed config exits the same way). Only affirmative evidence makes this a
        // plain folder: no `.git` here or above, and — when the folder has a git directory's
        // shape — git itself confirming a bare hub, whose identity is its own path.
        Ok(None) => {
            // A bare hub's own path is its identity, wherever it sits (slice4-r2 F-4: one nested
            // in a checkout is still a hub, not a failed read of that checkout).
            match WorktreeProbe::for_process().is_bare_hub(&folder, ElapsedMillis::new(0)) {
                Ok(true) => return Ok(CryptId::new(folder)),
                Ok(false) => {}
                Err(failure) => anyhow::bail!(
                    "could not tell whether {} is a bare repository: {} — nothing was written",
                    shown(&folder),
                    InertText::from_untrusted(&failure.found).as_str()
                ),
            }
            if let Some(repository) = enclosing_git_entry(&folder) {
                anyhow::bail!(
                    "{} is inside the repository at {}, which git could not read — its project \
                     is unknown; nothing was written",
                    shown(&folder),
                    shown(repository)
                );
            }
            folder
        }
        Err(error) => anyhow::bail!(
            "could not resolve the project of {}: {} — nothing was written",
            shown(&folder),
            InertText::from_untrusted(&error.to_string()).as_str()
        ),
    };
    Ok(CryptId::new(root))
}

/// Whether git evidence sits at `path`, so a "not a working tree" answer for it is a repository
/// git could not read rather than a plain folder: a `.git` at or above it, or the path itself
/// shaped like a git directory (a bare hub). A shape that cannot be read counts as evidence —
/// unknown is never "plain". Used by `gentle doctor`, from the filesystem alone, with no git call.
pub(crate) fn has_git_evidence(path: &Path) -> bool {
    enclosing_git_entry(path).is_some()
        || !matches!(
            agentlemancer_system::worktree_probe::has_git_dir_shape(path),
            Ok(false)
        )
}

/// The nearest of `folder` and its ancestors with a `.git` entry: affirmative evidence that a
/// "not a working tree" answer for `folder` is a repository git could not read, never a plain
/// folder. Shared by `gentle project` and `gentle doctor`, so the two agree on what a failed read is.
pub(crate) fn enclosing_git_entry(folder: &Path) -> Option<&Path> {
    folder
        .ancestors()
        .find(|ancestor| std::fs::symlink_metadata(ancestor.join(".git")).is_ok())
}
