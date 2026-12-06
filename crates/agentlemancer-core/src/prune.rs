//! `P` — prune a repository's stale worktree registrations (`ADR-0056`): the pure rules. The shell
//! surveys (a fresh listing and every `prunable` entry's folder), this decides what the preview
//! offers (Rule Pe), what a Yes may write (Rule Pr) and what a prune came to (the report). The one
//! write, `git worktree prune --expire now --verbose`, is the `WorktreePruner` port's.
//!
//! Memory only: nothing here is persisted, and a prune never touches a folder, a branch, the
//! tracking or any Card.

use std::collections::BTreeMap;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use crate::domain::InertText;
use crate::git_facts::{ChamberEntry, FolderPresence, GitAnswer, GitFailure};
use crate::ports::{PruneOutput, WorktreePruneError};

/// `P` with nothing selected, or on a row that is not a project's header: the same words in both
/// vocabularies (the sentences name a git fact, which has no necromancer spelling), so they are
/// fixed words and not entries of the phrase table, whose entries all differ (`ADR-0056`).
pub const NEEDS_HEADER: &str = "P prunes a project's stale registrations — select its header first";
/// `P` on a plain folder's header.
pub const IN_PLAIN_FOLDER: &str =
    "P prunes the registrations of a git repository — this project is a plain folder";
/// `P` on `~`.
pub const IN_HOME: &str =
    "P prunes the registrations of a git repository — your home folder is not one";
/// `P` on `(no folder)`.
pub const IN_NO_FOLDER: &str =
    "P prunes the registrations of a git repository — a row with no folder is not one";
/// `P` while a survey or a prune runs.
pub const BUSY: &str = "a prune is already running";

/// What one survey read for one repository (time as data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneSurvey {
    /// The repository's root.
    pub root: PathBuf,
    /// The project's title (foreign: a folder's name).
    pub project: String,
    /// The fresh listing, or why it could not be read.
    pub entries: Result<Vec<ChamberEntry>, GitFailure>,
    /// Every `prunable` entry's folder, as read.
    pub presence: BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
    /// The name of the worktree this cockpit is creating, when it is (gate 5′).
    pub creating: Option<String>,
    /// The project this cockpit is sweeping, when it is (gate 5″).
    pub sweeping: Option<String>,
    /// A prune is already running.
    pub pruning: bool,
}

/// The candidates the preview shows: the stale registrations of one repository, in the raw byte
/// order of their paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrunePreview {
    root: PathBuf,
    project: String,
    candidates: Vec<PathBuf>,
}

impl PrunePreview {
    /// The repository's root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The project's title (foreign).
    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    /// Every eligible stale registration's path, raw.
    #[must_use]
    pub fn candidates(&self) -> &[PathBuf] {
        &self.candidates
    }

    /// A preview — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub fn for_test(root: PathBuf, project: String, candidates: Vec<PathBuf>) -> Self {
        Self {
            root,
            project,
            candidates,
        }
    }
}

/// The prune a Yes may write: minted only by [`recheck`], after the fresh survey agreed with the
/// preview and git's own dry run agreed with both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedPrune {
    root: PathBuf,
    candidates: Vec<PathBuf>,
    /// Every non-main, non-bare path the fresh listing held before the write, so a registration
    /// that vanished without being previewed is told apart.
    before: Vec<PathBuf>,
}

impl ConfirmedPrune {
    /// The repository's root: where `git -C` runs the prune.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The registrations the preview showed and git agreed to prune.
    #[must_use]
    pub fn candidates(&self) -> &[PathBuf] {
        &self.candidates
    }

    /// A confirmed prune — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub fn for_test(root: PathBuf, candidates: Vec<PathBuf>) -> Self {
        Self {
            before: candidates.clone(),
            root,
            candidates,
        }
    }
}

/// Why a prune is not offered or not written. Nothing is written for any of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneRefusal {
    /// The repository's worktrees could not be listed.
    ListingUnread {
        /// Why (foreign).
        found: String,
    },
    /// No registration is stale.
    NothingStale,
    /// git marks the entry `prunable`, but its folder is there (an empty folder at its path, say):
    /// git would prune it, so a repository-wide prune cannot leave it out.
    FolderThere {
        /// The registered path.
        path: PathBuf,
    },
    /// Whether the entry's folder is there could not be read (a permission denial is never
    /// absence).
    FolderUnread {
        /// The registered path.
        path: PathBuf,
        /// Why (foreign).
        found: String,
    },
    /// This cockpit is still creating a worktree (gate 5′).
    CreationRunning(String),
    /// This cockpit is sweeping a project (gate 5″).
    SweepRunning(String),
    /// A prune is already running.
    PruneRunning,
    /// The stale set at Yes is not the previewed one.
    SetChanged {
        /// Registrations stale now that the preview did not show.
        now_stale: Vec<PathBuf>,
        /// Previewed registrations that are no longer stale.
        no_longer: Vec<PathBuf>,
    },
    /// git's own dry run would prune another number of registrations than the preview showed
    /// (a registration whose admin `gitdir` file is gone is not listed at all, yet pruned).
    GitWouldPruneMore {
        /// The preview's count.
        previewed: usize,
        /// git's.
        git: usize,
    },
    /// The dry run failed, timed out, was lost, did not start or wrote on stdout: it proves
    /// nothing.
    NativeUnread {
        /// Why (foreign).
        found: String,
    },
}

fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

fn inert_path(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

impl PruneRefusal {
    /// The refusal's detail lines, the same in both vocabularies; every foreign value inert at
    /// its interpolation.
    #[must_use]
    pub fn lines(&self, project: &str) -> Vec<String> {
        match self {
            Self::ListingUnread { found } => {
                vec![format!(
                    "the worktree listing could not be read: {}",
                    inert(found)
                )]
            }
            Self::NothingStale => {
                vec![format!(
                    "no registration of \"{}\" is stale",
                    inert(project)
                )]
            }
            Self::FolderThere { path } => vec![format!(
                "{}: git would prune it, but its folder is there",
                inert_path(path)
            )],
            Self::FolderUnread { path, found } => vec![format!(
                "{}: git would prune it, but whether its folder is there could not be read ({})",
                inert_path(path),
                inert(found)
            )],
            Self::CreationRunning(name) => vec![format!(
                "agentlemancer is still creating the worktree {} — wait until it finishes",
                inert(name)
            )],
            Self::SweepRunning(swept) => vec![format!(
                "agentlemancer is sweeping {} — wait until it finishes",
                inert(swept)
            )],
            Self::PruneRunning => vec!["a prune is already running".to_owned()],
            Self::SetChanged {
                now_stale,
                no_longer,
            } => {
                let mut lines = Vec::new();
                for path in now_stale {
                    lines.push(format!(
                        "the stale registrations changed since the preview: {} is stale now",
                        inert_path(path)
                    ));
                }
                for path in no_longer {
                    lines.push(format!(
                        "the stale registrations changed since the preview: {} is no longer stale",
                        inert_path(path)
                    ));
                }
                lines
            }
            Self::GitWouldPruneMore { previewed, git } => vec![format!(
                "git would prune {git} registrations; the preview showed {previewed}"
            )],
            Self::NativeUnread { found } => vec![format!(
                "git could not say what it would prune: {}",
                inert(found)
            )],
        }
    }
}

/// The paths of `entries` in the raw byte order of their paths.
fn sorted(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    paths
}

/// Rule Pe — what the preview offers. The gates first (a creation, a sweep or a prune in flight; a
/// listing that failed), then every linked, non-bare entry git marks `prunable`: a locked one is
/// not a candidate (git never prunes it); a folder known gone is; a folder that is there, or
/// whose presence could not be read, refuses the whole prune — git prunes repository-wide and
/// cannot leave one entry out. `prunable` alone is never "gone".
///
/// # Errors
///
/// The refusal that stops the prune before a question.
pub fn survey_verdict(survey: &PruneSurvey) -> Result<PrunePreview, PruneRefusal> {
    if let Some(name) = &survey.creating {
        return Err(PruneRefusal::CreationRunning(name.clone()));
    }
    if let Some(project) = &survey.sweeping {
        return Err(PruneRefusal::SweepRunning(project.clone()));
    }
    if survey.pruning {
        return Err(PruneRefusal::PruneRunning);
    }
    let entries = survey
        .entries
        .as_ref()
        .map_err(|failure| PruneRefusal::ListingUnread {
            found: failure.found.clone(),
        })?;
    let mut candidates = Vec::new();
    // The first entry is the main working tree: never a candidate.
    for entry in entries.iter().skip(1) {
        if entry.bare || !entry.prunable || entry.locked {
            continue;
        }
        match survey.presence.get(&entry.path) {
            Some(GitAnswer::Known {
                value: FolderPresence::Gone,
                ..
            }) => candidates.push(entry.path.clone()),
            Some(GitAnswer::Known {
                value: FolderPresence::Present,
                ..
            }) => {
                return Err(PruneRefusal::FolderThere {
                    path: entry.path.clone(),
                });
            }
            Some(GitAnswer::Unknown(failure)) => {
                return Err(PruneRefusal::FolderUnread {
                    path: entry.path.clone(),
                    found: failure.found.clone(),
                });
            }
            Some(GitAnswer::NotAsked | GitAnswer::NotApplicable(_)) | None => {
                return Err(PruneRefusal::FolderUnread {
                    path: entry.path.clone(),
                    found: "its folder was not read".to_owned(),
                });
            }
        }
    }
    if candidates.is_empty() {
        return Err(PruneRefusal::NothingStale);
    }
    Ok(PrunePreview {
        root: survey.root.clone(),
        project: survey.project.clone(),
        candidates: sorted(candidates),
    })
}

/// Rule Pr — what a Yes may write. The fresh survey must reach the same verdict with exactly the
/// preview's candidate set (raw path equality), and git's own dry run must count exactly as many
/// registrations: an unread dry run proves nothing, and a different count means git would prune
/// something the survey cannot see. Only then is a [`ConfirmedPrune`] minted.
///
/// # Errors
///
/// The refusal; nothing is written.
pub fn recheck(
    preview: &PrunePreview,
    fresh: &PruneSurvey,
    git_would: &Result<usize, String>,
) -> Result<ConfirmedPrune, PruneRefusal> {
    let now = survey_verdict(fresh)?;
    if now.candidates != preview.candidates {
        let now_stale = now
            .candidates
            .iter()
            .filter(|path| !preview.candidates.contains(path))
            .cloned()
            .collect();
        let no_longer = preview
            .candidates
            .iter()
            .filter(|path| !now.candidates.contains(path))
            .cloned()
            .collect();
        return Err(PruneRefusal::SetChanged {
            now_stale,
            no_longer,
        });
    }
    match git_would {
        Err(found) => Err(PruneRefusal::NativeUnread {
            found: found.clone(),
        }),
        Ok(git) if *git != preview.candidates.len() => Err(PruneRefusal::GitWouldPruneMore {
            previewed: preview.candidates.len(),
            git: *git,
        }),
        Ok(_) => {
            let before = fresh
                .entries
                .as_ref()
                .map(|entries| {
                    entries
                        .iter()
                        .skip(1)
                        .filter(|entry| !entry.bare)
                        .map(|entry| entry.path.clone())
                        .collect()
                })
                .unwrap_or_default();
            Ok(ConfirmedPrune {
                root: preview.root.clone(),
                candidates: preview.candidates.clone(),
                before,
            })
        }
    }
}

/// How the `git worktree prune` call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PruneRan {
    /// Exited zero; both streams kept (git writes its verbose lines on stderr, stdout is
    /// expected empty).
    Clean {
        /// git's stdout.
        stdout: Vec<u8>,
        /// git's stderr.
        stderr: Vec<u8>,
    },
    /// Exited non-zero (or by a signal, `None`).
    Exited {
        /// The status.
        status: Option<i32>,
        /// git's stdout.
        stdout: Vec<u8>,
        /// git's stderr.
        stderr: Vec<u8>,
    },
    /// git could not be started: nothing ran.
    NotStarted {
        /// The binary.
        bin: String,
        /// The OS error's words.
        error: String,
    },
    /// git ran past its bound and was stopped.
    TimedOut {
        /// The bound.
        after_millis: u64,
    },
    /// git started, then its exit could not be read.
    Lost {
        /// The error's words.
        error: String,
    },
}

/// One prune attempt's whole outcome, told from the read-back and never from the exit alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneReport {
    /// The project's title (foreign).
    pub project: String,
    /// How the call ended.
    pub ran: PruneRan,
    /// Previewed registrations the read-back no longer lists.
    pub pruned: Vec<PathBuf>,
    /// Previewed registrations the read-back still lists.
    pub still: Vec<PathBuf>,
    /// Registrations that vanished but were not previewed (an external writer): never counted.
    pub also_gone: Vec<PathBuf>,
    /// `Err(why)` when the listing could not be read back: nothing is then known about what was
    /// pruned.
    pub read_back: Result<(), String>,
}

/// What a prune came to: `attempt` is the call's result, `after` the listing read back after it
/// (always read: a non-zero, timed-out or lost run is not evidence that nothing changed).
#[must_use]
pub fn prune_report(
    project: &str,
    confirmed: &ConfirmedPrune,
    attempt: Result<PruneOutput, WorktreePruneError>,
    after: Result<Vec<ChamberEntry>, GitFailure>,
) -> PruneReport {
    let ran = match attempt {
        Ok(output) => PruneRan::Clean {
            stdout: output.stdout,
            stderr: output.stderr,
        },
        Err(WorktreePruneError::NotStarted { bin, source }) => PruneRan::NotStarted {
            bin: bin.display().to_string(),
            error: source.to_string(),
        },
        Err(WorktreePruneError::Timeout { after_millis, .. }) => {
            PruneRan::TimedOut { after_millis }
        }
        Err(WorktreePruneError::Lost { source, .. }) => PruneRan::Lost {
            error: source.to_string(),
        },
        Err(WorktreePruneError::Exited {
            status,
            stderr,
            stdout,
            ..
        }) => PruneRan::Exited {
            status,
            stdout,
            stderr,
        },
        Err(WorktreePruneError::UnexpectedOutput { stdout, .. }) => PruneRan::Clean {
            stdout,
            stderr: Vec::new(),
        },
    };
    match after {
        Ok(entries) => {
            let listed: Vec<&Path> = entries.iter().map(|entry| entry.path.as_path()).collect();
            let (mut pruned, mut still) = (Vec::new(), Vec::new());
            for path in &confirmed.candidates {
                if listed.contains(&path.as_path()) {
                    still.push(path.clone());
                } else {
                    pruned.push(path.clone());
                }
            }
            let also_gone = confirmed
                .before
                .iter()
                .filter(|path| {
                    !confirmed.candidates.contains(path) && !listed.contains(&path.as_path())
                })
                .cloned()
                .collect();
            PruneReport {
                project: project.to_owned(),
                ran,
                pruned,
                still,
                also_gone,
                read_back: Ok(()),
            }
        }
        Err(failure) => PruneReport {
            project: project.to_owned(),
            ran,
            pruned: Vec::new(),
            still: Vec::new(),
            also_gone: Vec::new(),
            read_back: Err(failure.found),
        },
    }
}

impl PruneReport {
    /// The registrations observed pruned, or `None` when the read-back could not establish a
    /// count.
    #[must_use]
    pub fn count(&self) -> Option<usize> {
        self.read_back.is_ok().then_some(self.pruned.len())
    }

    /// Every previewed registration pruned, a zero exit, git's streams as expected and the
    /// read-back clean: the one result that raises no notice.
    #[must_use]
    pub fn clean(&self) -> bool {
        let quiet = match &self.ran {
            PruneRan::Clean { stdout, .. } => stdout.is_empty(),
            PruneRan::Exited { .. }
            | PruneRan::NotStarted { .. }
            | PruneRan::TimedOut { .. }
            | PruneRan::Lost { .. } => false,
        };
        quiet && self.read_back.is_ok() && self.still.is_empty() && self.also_gone.is_empty()
    }

    /// The compact footer result: `Pruned <n> registrations` for a read-back that observed at
    /// least one, else `Registrations could not be pruned`. Never inferred from the exit.
    #[must_use]
    pub fn footer(&self) -> String {
        match self.count() {
            Some(n) if n >= 1 => format!("Pruned {n} registrations"),
            Some(_) | None => "Registrations could not be pruned".to_owned(),
        }
    }

    /// The notice's detail lines: each previewed registration's observed result, what could not
    /// be read back, and what git wrote — every foreign value inert, git's lines indented.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for path in &self.pruned {
            lines.push(format!("pruned {}", inert_path(path)));
        }
        for path in &self.still {
            lines.push(format!("still registered {}", inert_path(path)));
        }
        for path in &self.also_gone {
            lines.push(format!("also no longer registered {}", inert_path(path)));
        }
        if let Err(found) = &self.read_back {
            lines.push(format!(
                "whether they were pruned is unknown: the worktree listing could not be read ({})",
                inert(found)
            ));
        }
        match &self.ran {
            PruneRan::Clean { stdout, stderr } => git_lines(&mut lines, stderr, stdout),
            PruneRan::Exited {
                status,
                stdout,
                stderr,
            } => {
                lines.push(format!(
                    "git worktree prune exited {}",
                    status.map_or_else(|| "by a signal".to_owned(), |code| code.to_string())
                ));
                git_lines(&mut lines, stderr, stdout);
            }
            PruneRan::NotStarted { bin, error } => lines.push(format!(
                "git could not be run: {} ({})",
                inert(bin),
                inert(error)
            )),
            PruneRan::TimedOut { after_millis } => lines.push(format!(
                "git worktree prune did not finish within {after_millis} ms and was stopped"
            )),
            PruneRan::Lost { error } => lines.push(format!(
                "lost track of git worktree prune after starting it ({})",
                inert(error)
            )),
        }
        lines
    }
}

/// `what git wrote:` and git's lines, stderr then stdout, each inert and indented two spaces; nothing
/// when git wrote nothing.
fn git_lines(lines: &mut Vec<String>, stderr: &[u8], stdout: &[u8]) {
    let wrote: Vec<String> = [stderr, stdout]
        .iter()
        .flat_map(|bytes| {
            String::from_utf8_lossy(bytes)
                .into_owned()
                .lines()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .filter(|line| !line.trim().is_empty())
        .collect();
    if wrote.is_empty() {
        return;
    }
    lines.push("what git wrote:".to_owned());
    lines.extend(wrote.iter().map(|line| format!("  {}", inert(line))));
}

#[cfg(test)]
mod tests;
