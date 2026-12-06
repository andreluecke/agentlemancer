//! `gentle worktree add <name> [--new] [--from <ref>]` — a worktree for a branch of the current
//! folder's repository (`ADR-0042`, rulings L11, L13–L16, L23).
//!
//! Every refusal comes before the one write and says "nothing was created". The write is
//! [`agentlemancer_core::ports::WorktreeCreator`]'s one `git worktree add`, the user's hooks enabled.
//! **The outcome rule** (`ADR-0042`): a process result says nothing about the world once git may
//! have started, so after every result that is not a clean exit 0 — a non-zero exit, a signal,
//! a timeout, a lost exit, even a spawn failure — the world is read back (is the target listed
//! by `git worktree list`, does its folder exist, does a branch the plan would create exist) and
//! exactly that is reported; a read-back that fails is reported as unknown, naming what to
//! check. Only a clean exit 0 exits 0.
//!
//! stdout is the new worktree's path alone (also when a hook failed after git created it);
//! every other line is on stderr. Nothing is gathered and nothing is written to the data dir.

use std::io::Write;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::InertText;
use agentlemancer_core::git_facts::{BranchName, GitFailure};
use agentlemancer_core::ports::{CancelRequest, WorktreeCreateError, WorktreeCreator};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_create::{
    BranchPlan, CreateRefusal, GitRun, StartPoint, WorktreeCreation, plan_creation, read_name,
};
use agentlemancer_core::worktree_path::{PathTemplate, Slug};
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_create::{CREATE_TIMEOUT_MILLIS, GitWorktreeCreator};
use agentlemancer_system::worktree_probe::{
    BLOB_SAFE_GIT, GitRunner, WorktreeProbe, name_facts_from_rows,
};

use crate::creation::{CreationJob, CreationReport};
use crate::{config, paths, project};

/// How `gentle worktree add` ended once git was asked: the exit code is chosen from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AddOutcome {
    /// git exited 0: the worktree is there.
    Created,
    /// Anything else, already reported line by line.
    Failed,
}

/// The instant stamped on the probe's failures: this command runs no lanes.
const AT: ElapsedMillis = ElapsedMillis::new(0);

/// Runs `gentle worktree add`. Refusals before any write are `Err` (one line, through `report`);
/// once git was asked, every line was already written here and the outcome picks the exit code.
///
/// # Errors
///
/// Every refusal of `ADR-0042`'s table, each before the write.
pub(crate) fn add(name: &str, start: &StartPoint) -> anyhow::Result<AddOutcome> {
    let loaded = config::load(&paths::config_path()?)?;
    if name.is_empty() {
        return Err(anyhow::Error::new(CreateRefusal::EmptyName));
    }
    let folder = current_folder()?;
    let written = create_from(
        &folder,
        name,
        start,
        &loaded.worktree_path,
        &WorktreeProbe::for_process(),
        &RepoProbe::on_path(),
        &GitWorktreeCreator::on_path(),
    )?;
    Ok(print_written(
        &written,
        &mut crate::terminal::stdout(),
        &mut crate::terminal::stderr(),
    ))
}

/// What the write came to, worded (`ADR-0042`), before any of it is printed.
#[derive(Debug)]
pub(crate) struct Written {
    /// The creation that was asked for.
    pub(crate) creation: WorktreeCreation,
    /// Created (git exited 0) or failed (anything else).
    pub(crate) outcome: AddOutcome,
    /// `created_line`, `after_exit` or `after_error`'s line, inert where it interpolates.
    pub(crate) line: String,
    /// Whether the target is there (its path goes to stdout).
    pub(crate) exists: bool,
    /// `git_said`'s lines, each inert; empty when stderr and stdout are blank after trimming, and
    /// for a creator error (no output exists).
    pub(crate) said: Vec<String>,
    /// What the read-back found after a write that was not a clean exit 0 (`None` after a clean one).
    pub(crate) back: Option<ReadBack>,
    /// A Spell's cancel request stopped git (`ADR-0057`).
    pub(crate) stopped: bool,
}

/// Every read, the gate, the plan and the one write from `folder`'s repository (`add`'s steps
/// after the current folder is known; the cockpit's whole run, `ADR-0044`).
///
/// # Errors
///
/// Every refusal of `ADR-0042`'s table, each before the write.
fn create_from<R: GitRunner>(
    folder: &Path,
    name: &str,
    start: &StartPoint,
    template: &PathTemplate,
    probe: &WorktreeProbe<R>,
    names: &RepoProbe,
    creator: &dyn WorktreeCreator,
) -> anyhow::Result<Written> {
    let root = resolve_repository(probe, folder)?;
    git_gate(probe)?;
    let creation = plan(probe, names, &root, name, start, template)?;
    Ok(write(creation, creator, probe, None, &mut || {}))
}

/// The `n` key's run (`ADR-0044`): `StartPoint::Reading` always (L15), the job's template. Every
/// string in the report is already inert where it interpolates.
pub(crate) fn create_for_cockpit(job: &CreationJob) -> CreationReport {
    if job.name.is_empty() {
        return CreationReport::Refused {
            sentence: CreateRefusal::EmptyName.sentence(),
        };
    }
    let folder = match std::fs::canonicalize(&job.project) {
        Ok(folder) => folder,
        Err(error) => {
            return CreationReport::Refused {
                sentence: format!(
                    "the project folder {} cannot be read ({}) — nothing was created",
                    shown(&job.project),
                    inert(&error.to_string())
                ),
            };
        }
    };
    let written = match create_from(
        &folder,
        &job.name,
        &StartPoint::Reading,
        &job.template,
        &WorktreeProbe::for_process(),
        &RepoProbe::on_path(),
        &GitWorktreeCreator::on_path(),
    ) {
        Ok(written) => written,
        Err(error) => {
            return CreationReport::Refused {
                sentence: format!("{error:#}"),
            };
        }
    };
    match written.outcome {
        AddOutcome::Created => {
            let title = crate::summon::scope_of(written.creation.target(), &job.hide)
                .map(|(_, title)| title)
                .map_err(|error| format!("{error:#}"));
            CreationReport::Created {
                target: written.creation.target().to_path_buf(),
                line: written.line,
                compact: created_compact(&written.creation),
                title,
            }
        }
        AddOutcome::Failed => CreationReport::Failed {
            line: written.line,
            said: written.said,
        },
    }
}

/// A Spell's `worktree.add` Step (`ADR-0057`): [`create_for_cockpit`]'s reads, gate and plan,
/// then the write made stoppable. Every refusal before the write is [`SpellCreation::Refused`]
/// (pre-effect: `attempt` was never called); `attempt` is called immediately before the creator.
pub(crate) fn create_for_spell(
    job: &SpellCreationJob,
    cancel: &CancelRequest,
    creator: &dyn WorktreeCreator,
    attempt: &mut dyn FnMut(),
) -> SpellCreation {
    let refused = |sentence: String| SpellCreation::Refused {
        sentence,
        stopped: false,
    };
    let folder = match std::fs::canonicalize(&job.project) {
        Ok(folder) => folder,
        Err(error) => {
            return refused(format!(
                "the project folder {} cannot be read ({}) — nothing was created",
                shown(&job.project),
                inert(&error.to_string())
            ));
        }
    };
    let probe = WorktreeProbe::for_process();
    let planned = resolve_repository(&probe, &folder).and_then(|root| {
        git_gate(&probe)?;
        plan(
            &probe,
            &RepoProbe::on_path(),
            &root,
            &job.name,
            &StartPoint::Reading,
            &job.template,
        )
    });
    let creation = match planned {
        Ok(creation) => creation,
        Err(error) => return refused(format!("{error:#}")),
    };
    if cancel.is_requested() {
        return SpellCreation::Refused {
            sentence: "stopped by esc — nothing was created".to_owned(),
            stopped: true,
        };
    }
    let written = write(creation, creator, &probe, Some(cancel), attempt);
    let target = written.creation.target().to_path_buf();
    let branch = written.creation.plan().branch().as_str().to_owned();
    let root = written.creation.root().to_path_buf();
    let short = || {
        crate::summon::scope_of(&target, &job.hide)
            .ok()
            .and_then(|(_, title)| title)
            .and_then(|title| title.as_str().strip_prefix("ψ ").map(str::to_owned))
    };
    match written.outcome {
        AddOutcome::Created => SpellCreation::Written {
            line: created_compact_line(&written),
            results: Some((target.clone(), branch.clone(), short())),
            made: vec![agentlemancer_core::spell::steps::LeftoverKind::Worktree {
                path: target,
                branch: Some(branch),
                setup_incomplete: false,
                repository: root,
            }],
            stopped: false,
            failed_line: None,
            said: written.said,
        },
        AddOutcome::Failed => {
            let made = written
                .back
                .as_ref()
                .map_or_else(Vec::new, |back| leftovers_of(back, &target, &branch, &root));
            SpellCreation::Written {
                line: String::new(),
                results: None,
                made,
                stopped: written.stopped,
                failed_line: Some(written.line),
                said: written.said,
            }
        }
    }
}

/// What a Spell's `worktree.add` Step came to.
#[derive(Debug)]
pub(crate) enum SpellCreation {
    /// Refused before the write: nothing was created and the creator was never called.
    Refused {
        /// The refusal's sentence (inert).
        sentence: String,
        /// The cancel request caused it.
        stopped: bool,
    },
    /// The creator was called.
    Written {
        /// The case line of a clean creation (T2's `created_line` words).
        line: String,
        /// `path`, `branch` and `short` of a clean creation.
        results: Option<(PathBuf, String, Option<String>)>,
        /// What the Step made, from its own read-back.
        made: Vec<agentlemancer_core::spell::steps::LeftoverKind>,
        /// git was stopped by the cancel request.
        stopped: bool,
        /// The failure's line (the read-back's words), when it was not a clean exit 0.
        failed_line: Option<String>,
        /// git's and its hooks' words.
        said: Vec<String>,
    },
}

/// A Spell's creation, from memory: the cast's `[worktrees] path` template and hide set.
#[derive(Debug, Clone)]
pub(crate) struct SpellCreationJob {
    /// The filled-in branch name.
    pub(crate) name: String,
    /// The repository (or its main checkout).
    pub(crate) project: PathBuf,
    /// `[worktrees] path`.
    pub(crate) template: PathTemplate,
    /// `[worktrees] hide`, for the short name.
    pub(crate) hide: crate::hide::HideSet,
}

fn created_compact_line(written: &Written) -> String {
    written.line.clone()
}

/// What the read-back after a stopped or failed write shows the Step made (ADR-0057 D4).
fn leftovers_of(
    back: &ReadBack,
    target: &Path,
    branch: &str,
    root: &Path,
) -> Vec<agentlemancer_core::spell::steps::LeftoverKind> {
    use agentlemancer_core::spell::steps::LeftoverKind;
    let mut made = Vec::new();
    match (&back.listed, &back.folder) {
        (Ok(true), _) => made.push(LeftoverKind::Worktree {
            path: target.to_path_buf(),
            branch: Some(branch.to_owned()),
            setup_incomplete: true,
            repository: root.to_path_buf(),
        }),
        (Ok(false), Ok(true)) => made.push(LeftoverKind::Folder {
            path: target.to_path_buf(),
            repository: root.to_path_buf(),
        }),
        (Ok(false), Ok(false)) => {}
        (Ok(false), Err(read)) => made.push(LeftoverKind::Unknown {
            what: format!("whether {} exists", shown(target)),
            why: inert(&read.to_string()),
            check: format!(
                "check the folder and `git worktree list` in {}",
                shown(root)
            ),
        }),
        (Err(failure), _) => made.push(LeftoverKind::Unknown {
            what: format!("whether git lists {}", shown(target)),
            why: inert(&failure.found),
            check: format!("check `git worktree list` in {}", shown(root)),
        }),
    }
    match &back.branch {
        Some(Ok(true)) => made.push(LeftoverKind::Branch {
            name: branch.to_owned(),
            repository: root.to_path_buf(),
        }),
        Some(Err(failure)) => made.push(LeftoverKind::Unknown {
            what: format!("whether the branch \"{}\" exists", inert(branch)),
            why: inert(&failure.found),
            check: format!("check `git branch` in {}", shown(root)),
        }),
        Some(Ok(false)) | None => {}
    }
    made
}

/// A foreign value minted inert at its interpolation.
fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

/// A path, lossy first, then inert.
fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

/// The current folder, absolute and symlink-resolved.
fn current_folder() -> anyhow::Result<PathBuf> {
    std::env::current_dir()
        .and_then(std::fs::canonicalize)
        .map_err(|error| {
            anyhow::anyhow!(
                "the current folder cannot be read ({}) — nothing was created",
                inert(&error.to_string())
            )
        })
}

/// "could not read …" — a read before the write failed.
fn read_failed(what: &str, found: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "could not read {what}: {} — nothing was created",
        inert(found)
    )
}

/// The main checkout of the repository `folder` is in (a linked worktree's included).
///
/// # Errors
///
/// A plain folder or no repository at all, a bare hub (no main checkout for `{parent}`), a
/// repository git could not read, and every read that failed — never guessed.
fn resolve_repository<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    folder: &Path,
) -> anyhow::Result<PathBuf> {
    let bare_hub = |hub: &Path| {
        anyhow::anyhow!(
            "{} belongs to the bare repository {}, which has no main checkout for [worktrees] \
             path to place a worktree beside — nothing was created",
            shown(folder),
            shown(hub)
        )
    };
    let bare_unknown = |path: &Path, failure: &GitFailure| {
        read_failed(
            &format!("whether {} is a bare repository", shown(path)),
            &failure.found,
        )
    };
    match RepoProbe::on_path().resolve(folder) {
        Ok(Some(info)) => match probe.is_bare_hub(&info.root, AT) {
            Ok(true) => Err(bare_hub(&info.root)),
            Ok(false) => Ok(info.root),
            Err(failure) => Err(bare_unknown(&info.root, &failure)),
        },
        Ok(None) => {
            match probe.is_bare_hub(folder, AT) {
                Ok(true) => return Err(bare_hub(folder)),
                Ok(false) => {}
                Err(failure) => return Err(bare_unknown(folder, &failure)),
            }
            match project::enclosing_git_entry(folder) {
                Some(repository) => Err(anyhow::anyhow!(
                    "{} is inside the repository at {}, which git could not read — nothing was \
                     created",
                    shown(folder),
                    shown(repository)
                )),
                None => Err(anyhow::anyhow!(
                    "{} is not in a git repository — gentle worktree add runs in a repository's main \
                     checkout or one of its worktrees; nothing was created",
                    shown(folder)
                )),
            }
        }
        Err(error) => Err(read_failed(
            &format!("the project of {}", shown(folder)),
            &error.to_string(),
        )),
    }
}

/// The no-fetch gate: `GIT_NO_LAZY_FETCH` is honoured from git 2.44, so an older git could fetch
/// a partial clone's missing blobs during the checkout — refused before any write.
fn git_gate<R: GitRunner>(probe: &WorktreeProbe<R>) -> anyhow::Result<()> {
    match probe.git_version(AT) {
        Ok(version) if version >= BLOB_SAFE_GIT => Ok(()),
        Ok(version) => Err(anyhow::anyhow!(
            "git {}.{} cannot refuse a lazy fetch (GIT_NO_LAZY_FETCH needs git ≥ {}.{}), so gentle \
             worktree add cannot promise that nothing is fetched — nothing was created",
            version.major,
            version.minor,
            BLOB_SAFE_GIT.major,
            BLOB_SAFE_GIT.minor
        )),
        Err(failure) => Err(anyhow::anyhow!(
            "could not read git's version ({}) — nothing was created",
            inert(&failure.found)
        )),
    }
}

/// Every read and every decision before the write: the name, its slug, the refs, `--from`'s
/// commit, the plan, the target, and that nothing is at the target.
fn plan<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    names: &RepoProbe,
    root: &Path,
    name: &str,
    start: &StartPoint,
    template: &PathTemplate,
) -> anyhow::Result<WorktreeCreation> {
    match names.check_branch_name(root, name) {
        Ok(true) => {}
        Ok(false) => {
            return Err(anyhow::Error::new(CreateRefusal::NotABranchName {
                name: name.to_owned(),
            }));
        }
        Err(error) => {
            return Err(read_failed(
                &format!("whether the name is a branch name in {}", shown(root)),
                &error.to_string(),
            ));
        }
    }
    let Some(slug) = Slug::of(name) else {
        return Err(anyhow::Error::new(CreateRefusal::EmptySlug {
            name: name.to_owned(),
        }));
    };
    let rows = probe.ref_rows(root, AT).map_err(|failure| {
        read_failed(&format!("the branches of {}", shown(root)), &failure.found)
    })?;
    let configured = names.remote_names(root).map_err(|error| {
        read_failed(
            &format!("the remotes of {}", shown(root)),
            &error.to_string(),
        )
    })?;
    let mut facts = name_facts_from_rows(name, &rows, &configured);
    if let StartPoint::From(typed) = start {
        facts.from_commit = names.resolve_commit(root, typed).map_err(|error| {
            read_failed(
                &format!("the commit \"{}\" names in {}", inert(typed), shown(root)),
                &error.to_string(),
            )
        })?;
    }
    let branch_plan =
        read_name(&BranchName::new(name.to_owned()), start, &facts).map_err(anyhow::Error::new)?;
    let home = paths::home().ok();
    let creation = plan_creation(root, branch_plan, template, &slug, home.as_deref())
        .map_err(anyhow::Error::new)?;
    match std::fs::symlink_metadata(creation.target()) {
        Ok(_) => Err(anyhow::Error::new(CreateRefusal::TargetExists {
            target: creation.target().to_path_buf(),
            branch: creation.plan().branch().clone(),
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(creation),
        Err(error) => Err(read_failed(
            &format!("whether {} exists", shown(creation.target())),
            &error.to_string(),
        )),
    }
}

/// What the world says after a write that was not a clean exit 0 (`ADR-0042`'s outcome rule).
#[derive(Debug)]
pub(crate) struct ReadBack {
    /// `git worktree list` lists the target.
    pub(crate) listed: Result<bool, GitFailure>,
    /// Something is at the target path.
    pub(crate) folder: std::io::Result<bool>,
    /// The branch the plan would create exists; `None` for a checkout, which creates none, or
    /// when the target is listed (the worktree is on its branch).
    pub(crate) branch: Option<Result<bool, GitFailure>>,
}

/// Reads the world back for `creation`.
fn read_back<R: GitRunner>(probe: &WorktreeProbe<R>, creation: &WorktreeCreation) -> ReadBack {
    let target = creation.target();
    let canonical = std::fs::canonicalize(target).ok();
    let listed = probe.list_worktrees(creation.root(), AT).map(|entries| {
        entries
            .iter()
            .any(|entry| entry.path == target || Some(&entry.path) == canonical.as_ref())
    });
    let folder = match std::fs::symlink_metadata(target) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    };
    let branch = (creation.plan().creates_branch() && !matches!(listed, Ok(true))).then(|| {
        let local = format!("refs/heads/{}", creation.plan().branch().as_str());
        probe
            .ref_rows(creation.root(), AT)
            .map(|rows| rows.iter().any(|row| row.refname.as_str() == local))
    });
    ReadBack {
        listed,
        folder,
        branch,
    }
}

/// Runs the write and words it: the case line or what the read-back shows, then git's own words.
/// Every string is already inert where it interpolates.
fn write<R: GitRunner>(
    creation: WorktreeCreation,
    creator: &dyn WorktreeCreator,
    probe: &WorktreeProbe<R>,
    cancel: Option<&CancelRequest>,
    attempt: &mut dyn FnMut(),
) -> Written {
    let target = shown(creation.target());
    attempt();
    let written = match cancel {
        Some(cancel) => creator.create_stoppable(&creation, cancel),
        None => creator.create(&creation),
    };
    let (outcome, line, exists, said, back, stopped) = match written {
        Ok(run) if run.status == Some(0) => (
            AddOutcome::Created,
            created_line(&creation, &target),
            true,
            git_said(&run),
            None,
            false,
        ),
        Ok(run) => {
            let back = read_back(probe, &creation);
            let (line, exists) = after_exit(&creation, &target, run.status, &back);
            (
                AddOutcome::Failed,
                line,
                exists,
                git_said(&run),
                Some(back),
                false,
            )
        }
        Err(error) => {
            let back = read_back(probe, &creation);
            let (line, exists) = after_error(&creation, &target, &error, &back);
            let stopped = matches!(error, WorktreeCreateError::Stopped { .. });
            (
                AddOutcome::Failed,
                line,
                exists,
                Vec::new(),
                Some(back),
                stopped,
            )
        }
    };
    Written {
        creation,
        outcome,
        line,
        exists,
        said,
        back,
        stopped,
    }
}

/// Prints a [`Written`] as `gentle worktree add` always has: the line and git's words on stderr, the
/// target alone on stdout when it is there.
fn print_written(written: &Written, out: &mut dyn Write, err: &mut dyn Write) -> AddOutcome {
    let _ = writeln!(err, "agentlemancer: {}", written.line);
    if !written.said.is_empty() {
        let _ = writeln!(err, "agentlemancer: what git and its hooks wrote:");
        for line in &written.said {
            let _ = writeln!(err, "  {line}");
        }
    }
    if written.exists {
        let _ = writeln!(out, "{}", shown(written.creation.target()));
    }
    written.outcome
}

/// [`write`], then [`print_written`] (the tests' one call).
#[cfg(test)]
fn write_and_report<R: GitRunner>(
    creation: &WorktreeCreation,
    creator: &dyn WorktreeCreator,
    probe: &WorktreeProbe<R>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> AddOutcome {
    print_written(
        &write(creation.clone(), creator, probe, None, &mut || {}),
        out,
        err,
    )
}

/// The case words alone (`ADR-0044` C1–C4), each a prefix of [`created_line`]'s.
fn created_compact(creation: &WorktreeCreation) -> String {
    match creation.plan() {
        BranchPlan::CheckOutLocal { branch } => {
            format!(
                "checked out the existing branch \"{}\"",
                inert(branch.as_str())
            )
        }
        BranchPlan::TrackRemote { branch, remote } => format!(
            "created the branch \"{b}\" tracking {r}/{b}",
            b = inert(branch.as_str()),
            r = inert(remote.as_str())
        ),
        BranchPlan::NewFromBase { branch, base } => format!(
            "created the branch \"{}\" from the base {}",
            inert(branch.as_str()),
            inert(base.name.as_str())
        ),
        BranchPlan::NewFrom { branch, typed, .. } => format!(
            "created the branch \"{}\" from {}",
            inert(branch.as_str()),
            inert(typed)
        ),
    }
}

/// The success line: which of the cases happened (L15).
fn created_line(creation: &WorktreeCreation, target: &str) -> String {
    match creation.plan() {
        BranchPlan::CheckOutLocal { branch } => format!(
            "checked out the existing branch \"{}\" in a new worktree at {target}",
            inert(branch.as_str())
        ),
        BranchPlan::TrackRemote { branch, remote } => format!(
            "created the branch \"{b}\" tracking {r}/{b} (as of the last fetch) in a new worktree \
             at {target}",
            b = inert(branch.as_str()),
            r = inert(remote.as_str())
        ),
        BranchPlan::NewFromBase { branch, base } => format!(
            "created the branch \"{}\" from the base {} ({}) in a new worktree at {target}",
            inert(branch.as_str()),
            inert(base.name.as_str()),
            short(base.tip.as_str())
        ),
        BranchPlan::NewFrom {
            branch,
            typed,
            commit,
        } => format!(
            "created the branch \"{}\" from {} ({}) in a new worktree at {target}",
            inert(branch.as_str()),
            inert(typed),
            short(commit.as_str())
        ),
    }
}

/// A commit's first seven hex digits.
fn short(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

/// `status <n>` or `a signal`.
fn status_words(status: Option<i32>) -> String {
    status.map_or_else(|| "a signal".to_owned(), |code| format!("status {code}"))
}

/// The branch clause of a read-back: kept, not created, or unknown.
fn branch_clause(branch: &BranchName, read: Option<&Result<bool, GitFailure>>) -> String {
    let b = inert(branch.as_str());
    match read {
        None => String::new(),
        Some(Ok(true)) => format!("; the branch \"{b}\" it created is kept"),
        Some(Ok(false)) => format!("; no branch \"{b}\" was created"),
        Some(Err(failure)) => format!(
            "; whether the branch \"{b}\" exists now is unknown: could not read the branches: {}",
            inert(&failure.found)
        ),
    }
}

/// After git exited non-zero (or was ended by a signal): what the read-back shows, and whether
/// the worktree is there (its path then goes to stdout).
fn after_exit(
    creation: &WorktreeCreation,
    target: &str,
    status: Option<i32>,
    back: &ReadBack,
) -> (String, bool) {
    let root = shown(creation.root());
    let branch = creation.plan().branch();
    let exited = status.map_or_else(
        || "was ended by a signal".to_owned(),
        |code| format!("exited with status {code}"),
    );
    match &back.listed {
        Ok(true) => (
            format!(
                "git created the worktree at {target}, then {exited} — a post-checkout hook that \
                 fails ends this way; the worktree is there and its setup may be incomplete"
            ),
            true,
        ),
        Ok(false) => {
            let refused = format!(
                "git refused to create the worktree at {target} ({})",
                status_words(status)
            );
            let line = match (&back.folder, back.branch.as_ref()) {
                (Ok(false), Some(Err(failure))) => format!(
                    "{refused}, and whether the branch \"{}\" exists now is unknown: could not \
                     read the branches: {}",
                    inert(branch.as_str()),
                    inert(&failure.found)
                ),
                (Ok(false), read) => format!(
                    "{refused}{} — nothing else was created",
                    match read {
                        Some(Ok(true)) => branch_clause(branch, read),
                        Some(Ok(false) | Err(_)) | None => String::new(),
                    }
                ),
                (Ok(true), read) => format!(
                    "{refused}, but {target} exists now and git does not list it as a \
                     worktree{} — look at it before removing anything",
                    branch_clause(branch, read)
                ),
                (Err(error), read) => format!(
                    "{refused}, and whether {target} exists now is unknown ({}){} — check it and \
                     `git worktree list` in {root}",
                    inert(&error.to_string()),
                    branch_clause(branch, read)
                ),
            };
            (line, false)
        }
        Err(failure) => (
            format!(
                "git {exited}, and whether it created {target} is unknown: could not list the \
                 worktrees: {} — check `git worktree list` in {root}",
                inert(&failure.found)
            ),
            false,
        ),
    }
}

/// After the creator returned no exit: git was stopped, lost, or never started. The read-back
/// decides every word after the head.
fn after_error(
    creation: &WorktreeCreation,
    target: &str,
    error: &WorktreeCreateError,
    back: &ReadBack,
) -> (String, bool) {
    let root = shown(creation.root());
    let branch = creation.plan().branch();
    let head = match error {
        WorktreeCreateError::Timeout { .. } => format!(
            "git did not finish within {} s and was stopped",
            CREATE_TIMEOUT_MILLIS / 1000
        ),
        WorktreeCreateError::Lost { source, .. } => format!(
            "git started, then its exit could not be read ({}), and it was stopped",
            inert(&source.to_string())
        ),
        WorktreeCreateError::Unread { code, source, .. } => format!(
            "git {}, and what it and its hooks wrote could not be read ({})",
            code.map_or_else(
                || "was ended by a signal".to_owned(),
                |code| format!("exited with status {code}")
            ),
            inert(&source.to_string())
        ),
        WorktreeCreateError::NotStarted { source, .. } => {
            format!("could not start git ({})", inert(&source.to_string()))
        }
        WorktreeCreateError::Stopped { .. } => "git was stopped by esc".to_owned(),
    };
    match &back.listed {
        Ok(true) => (
            format!("{head}; the worktree at {target} is there and its setup may be incomplete"),
            true,
        ),
        Ok(false) => {
            let clause = branch_clause(branch, back.branch.as_ref());
            let line = match &back.folder {
                Ok(false) => {
                    let nothing = matches!(error, WorktreeCreateError::NotStarted { .. })
                        && matches!(back.branch, None | Some(Ok(false)));
                    if nothing {
                        format!("{head} — nothing was created")
                    } else {
                        format!("{head}; the worktree at {target} was not created{clause}")
                    }
                }
                Ok(true) => format!(
                    "{head}; {target} exists now but git does not list it as a worktree{clause} — \
                     look at it before removing anything"
                ),
                Err(read) => format!(
                    "{head}; git does not list {target}, and whether its folder exists is unknown \
                     ({}){clause} — check it and `git worktree list` in {root}",
                    inert(&read.to_string())
                ),
            };
            (line, false)
        }
        Err(failure) => (
            format!(
                "{head}; the worktree at {target} may or may not exist (the worktrees could not \
                 be listed: {}) — check `git worktree list` in {root}",
                inert(&failure.found)
            ),
            false,
        ),
    }
}

/// git's own words — its stderr (a hook's output included), then its stdout — one inert line
/// each; empty when both are blank.
fn git_said(run: &GitRun) -> Vec<String> {
    let stderr = String::from_utf8_lossy(&run.stderr);
    let stdout = String::from_utf8_lossy(&run.stdout);
    if stderr.trim().is_empty() && stdout.trim().is_empty() {
        return Vec::new();
    }
    stderr.lines().chain(stdout.lines()).map(inert).collect()
}

/// How `gentle worktree remove` ended once its gates passed: the exit code is chosen from this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoveOutcome {
    /// The worktree is gone and every asked step was done.
    Removed,
    /// Anything else, already reported line by line.
    Failed,
}

/// What `gentle worktree remove` decides from: one headless tick that creates nothing.
struct HeadlessTick {
    derived: agentlemancer_core::reconcile::Derived,
    tracking: agentlemancer_core::domain::TrackingState,
    uncarded: Vec<agentlemancer_core::domain::UncardedAgent>,
    working_folder_pids: std::collections::BTreeMap<
        agentlemancer_core::domain::CardId,
        Vec<agentlemancer_core::ports::Pid>,
    >,
    catalogs: Vec<(
        agentlemancer_core::domain::HarnessKind,
        agentlemancer_core::ports::HarnessReach,
    )>,
    panes: Vec<agentlemancer_core::ports::PaneObservation>,
    store: Option<agentlemancer_store::Store>,
}

/// Runs `gentle worktree remove <path> [--delete-branch]` (`ADR-0043`, L23): no prompt; every
/// refusal comes before any write, is `Err` (one line through `report`) and says "nothing was
/// removed"; once the removal was attempted every line is written here, to stderr — stdout
/// carries nothing — and the outcome picks the exit code.
///
/// # Errors
///
/// An unreadable config, data dir, `state.json` or event log (R10–R12), and every refusal of
/// Rule Rw (R1–R9).
pub(crate) fn remove(path: &Path, delete_branch: bool) -> anyhow::Result<RemoveOutcome> {
    use agentlemancer_core::plan::{
        Command, Intent, OwnPaneFact, PlanFacts, Planned, RepoRoot, plan,
    };
    use agentlemancer_core::worktree_remove::RemoveAnswer;
    let loaded = config::load(&paths::config_path()?)?;
    let words = loaded.config.words();
    let folder = absolute_folder(path)?;
    let probe = WorktreeProbe::for_process();
    let repos = RepoProbe::on_path();
    let mut facts =
        agentlemancer_system::worktree_probe::observe_removal(&probe, &repos, &folder, AT);
    let root = match &facts.repo {
        agentlemancer_core::worktree_remove::RepoReading::Repository { root, .. } => {
            Some(root.clone())
        }
        agentlemancer_core::worktree_remove::RepoReading::NotARepository
        | agentlemancer_core::worktree_remove::RepoReading::Unread { .. }
        | agentlemancer_core::worktree_remove::RepoReading::NotAsked => None,
    };
    let tick = headless_tick(&loaded.config, root.as_deref())?;
    facts.panes = tick.panes;
    facts.uncarded_agents = tick.uncarded;
    facts.catalogs = tick.catalogs;
    crate::removal::complete_facts(
        &mut facts,
        &folder,
        &tick.derived.cards,
        &tick.working_folder_pids,
        agentlemancer_system::open_files::platform_open_file_probe().as_ref(),
    );
    if delete_branch && loaded.config.github.pull_requests {
        facts.pr = second_proof(
            &probe,
            &loaded.config.github.known_hosts(),
            &facts,
            &folder,
            root.as_deref(),
        );
    }
    let plan_facts = PlanFacts {
        target: None,
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        chamber_of: std::collections::BTreeMap::new(),
        own_pane: OwnPaneFact::NotInWezterm,
    };
    let removal = match plan(
        Intent::RemoveWorktree {
            folder: folder.clone(),
            facts: Some(Box::new(facts)),
            answer: RemoveAnswer::Direct { delete_branch },
        },
        &tick.derived,
        &tick.tracking,
        &plan_facts,
    ) {
        Planned::Do(Command::RemoveRequestedWorktree { removal }, rest) if rest.is_empty() => {
            removal
        }
        Planned::Refuse(refusal) => anyhow::bail!("{}", refusal.reason.full_in(words)),
        Planned::Do(..) | Planned::NeedsConfirm(_) => anyhow::bail!(
            "removing {} was planned as something other than one removal — nothing was removed",
            shown(&folder)
        ),
    };
    let report = crate::removal::carry_out(
        &removal,
        &crate::removal::RemovalPorts {
            remover: &agentlemancer_system::worktree_remove::GitWorktreeRemover::on_path(),
            deleter: &agentlemancer_system::branch_delete::GitBranchDeleter::on_path(),
            reader: &probe,
            store: tick.store.as_ref(),
        },
    );
    let mut err = crate::terminal::stderr();
    write_report(&report, words, &mut err);
    Ok(if report.clean() {
        RemoveOutcome::Removed
    } else {
        RemoveOutcome::Failed
    })
}

/// Every report line to `err`: agentlemancer's own as `agentlemancer: {line}`, git's indented two spaces.
fn write_report(
    report: &crate::removal::RemovalReport,
    words: agentlemancer_core::lexicon::Words,
    err: &mut dyn Write,
) {
    for line in report.lines(words) {
        match line {
            crate::removal::Line::Ours(text) => {
                let _ = writeln!(err, "agentlemancer: {text}");
            }
            crate::removal::Line::Git(text) => {
                let _ = writeln!(err, "  {text}");
            }
        }
    }
}

/// `path` made absolute against the current folder, then symlink-resolved when it exists (git
/// reports real paths); kept lexical when it does not, so the folder gate refuses it.
fn absolute_folder(path: &Path) -> anyhow::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| {
                anyhow::anyhow!(
                    "the current folder cannot be read ({}) — nothing was removed",
                    inert(&error.to_string())
                )
            })?
            .join(path)
    };
    Ok(std::fs::canonicalize(&absolute).unwrap_or(absolute))
}

/// The headless tick `gentle doctor` and `gentle raise` run, creating nothing (`ADR-0043`): no data dir
/// is created, `state.json` and the event files are read without creating either, and an
/// unreadable one refuses rather than deciding on defaults. `root` (the folder's repository) is
/// gathered beside the tracked projects.
fn headless_tick(config: &config::Config, root: Option<&Path>) -> anyhow::Result<HeadlessTick> {
    use agentlemancer_core::domain::{TickId, TrackingState};
    use agentlemancer_core::events_fold::FoldedEvents;
    use agentlemancer_event_log::EventLog;
    use agentlemancer_store::Store;
    let data = paths::data_dir()?;
    let present = match std::fs::metadata(&data) {
        Ok(metadata) if metadata.is_dir() => true,
        Ok(_) => anyhow::bail!(
            "the data dir {} is not a folder — nothing was removed",
            shown(&data)
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => anyhow::bail!(
            "could not read the data dir {} ({}) — nothing was removed",
            shown(&data),
            inert(&error.to_string())
        ),
    };
    let paths_store = Store::existing(data);
    let log = EventLog::existing(paths_store.events_root());
    let mut folded = FoldedEvents::new();
    let (tracking, store) = if present {
        let tracking = paths_store.load().map_err(|error| {
            anyhow::anyhow!(
                "could not load agentlemancer's tracking state ({}) — nothing was removed",
                inert(&error.to_string())
            )
        })?;
        let read = log.read_all().map_err(|error| {
            anyhow::anyhow!(
                "could not read agentlemancer's event files ({}) — nothing was removed",
                inert(&error.to_string())
            )
        })?;
        folded.absorb_all(read.events.iter().map(crate::harnesses::hook_event));
        (tracking, Some(paths_store))
    } else {
        (TrackingState::default(), None)
    };
    let ports = crate::raise::headless_ports(&log, config)?;
    let mut folders: Vec<PathBuf> = folded
        .sessions()
        .map(|(_card, session)| session.cwd().to_path_buf())
        .collect();
    folders.extend(crate::gather::tracked_project_paths(&tracking));
    folders.extend(root.map(Path::to_path_buf));
    let snapshot = crate::gather::gather(
        &ports,
        TickId::new(1),
        crate::clock::now(),
        &folders,
        &[],
        paths::home().ok(),
    );
    let reconciled = agentlemancer_core::reconcile::reconcile(
        &snapshot,
        &folded,
        tracking.clone(),
        &crate::rules::shared_manifest().rules,
    );
    Ok(HeadlessTick {
        derived: reconciled.derived,
        tracking,
        uncarded: reconciled.uncarded_agents,
        working_folder_pids: reconciled.working_folder_pids,
        catalogs: snapshot
            .programs
            .iter()
            .map(|observation| (observation.harness, observation.reach.clone()))
            .collect(),
        panes: snapshot.panes,
        store,
    })
}

/// The second proof (`ADR-0043`): one `gh` call, only when git does not prove the branch
/// merged and it has commits of its own — without own work a pull request proves nothing, so
/// nothing is asked. `PrAnswer::NotAsked` otherwise. A push URL is read as GitHub only on one of
/// `hosts` (`ADR-0048`), and the call goes to the host it names.
fn second_proof<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    hosts: &agentlemancer_core::github::GithubHosts,
    facts: &agentlemancer_core::worktree_remove::RemovalFacts,
    folder: &Path,
    root: Option<&Path>,
) -> agentlemancer_core::github::PrAnswer {
    use agentlemancer_core::git_facts::GitAnswer;
    use agentlemancer_core::github::{
        AnswerKey, BranchEpoch, GhRound, Observed, PrAnswer, RepoCall, TipFingerprint,
    };
    use agentlemancer_core::worktree_remove::{BranchVerdict, OwnWork, branch_verdict};
    let (Some(branch), Some(root)) = (&facts.branch, root) else {
        return PrAnswer::NotAsked;
    };
    let own_work = matches!(
        facts.own_work,
        GitAnswer::Known {
            value: OwnWork::Recorded { .. },
            ..
        }
    );
    let unproven = matches!(branch_verdict(facts), Some(BranchVerdict::NotProven { .. }));
    if !own_work || !unproven {
        return PrAnswer::NotAsked;
    }
    let resolved = match probe.resolve_push(folder, branch, hosts) {
        Ok(resolved) => resolved,
        Err(reason) => return PrAnswer::Unknown(reason),
    };
    let call = RepoCall {
        repo: resolved.repo.clone(),
        branches: vec![(
            AnswerKey {
                crypt: agentlemancer_core::domain::CryptId::new(root.to_path_buf()),
                chamber: agentlemancer_core::domain::ChamberId::new(folder.to_path_buf()),
                branch: branch.clone(),
            },
            resolved.pushed_branch.clone(),
            TipFingerprint {
                local: Observed::Unobserved,
                remote_tracking: Observed::Unobserved,
            },
            BranchEpoch::new(0),
        )],
    };
    let outcome = agentlemancer_system::github::GhCli::on_path()
        .pull_requests(&resolved.repo, &[resolved.pushed_branch]);
    GhRound::of_call(&call, &outcome, AT)
        .answers
        .into_iter()
        .next()
        .map_or(PrAnswer::NotAsked, |(_, _, answer)| answer)
}

#[cfg(test)]
mod tests {
    use super::{AddOutcome, created_compact, created_line, write_and_report};
    use agentlemancer_core::git_facts::BranchName;
    use agentlemancer_core::ports::{WorktreeCreateError, WorktreeCreator};
    use agentlemancer_core::worktree_create::{
        BranchPlan, GitRun, NameFacts, StartPoint, WorktreeCreation, plan_creation, read_name,
    };
    use agentlemancer_core::worktree_path::{PathTemplate, Slug};
    use agentlemancer_system::repo_probe::RepoProbe;
    use agentlemancer_system::worktree_probe::{
        ChildEnv, ProcessGitRunner, WorktreeProbe, name_facts_from_rows,
    };
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use tempfile::TempDir;

    /// A temp repository with one commit on `main`, its git calls bound to the temp dir.
    struct Repo {
        dir: TempDir,
    }

    impl Repo {
        fn new() -> Self {
            let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
            let repo = Self { dir };
            std::fs::create_dir_all(repo.root())
                .unwrap_or_else(|error| panic!("the repository folder: {error}"));
            repo.git(&["init", "-q"]);
            repo.git(&["commit", "-q", "--allow-empty", "-m", "one"]);
            repo
        }

        fn base(&self) -> PathBuf {
            std::fs::canonicalize(self.dir.path())
                .unwrap_or_else(|error| panic!("the temp dir canonicalizes: {error}"))
        }

        fn root(&self) -> PathBuf {
            self.base().join("repo")
        }

        fn env(&self) -> Vec<(OsString, OsString)> {
            vec![
                ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
                ("HOME".into(), self.base().into_os_string()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
                ("GIT_AUTHOR_NAME".into(), "t".into()),
                ("GIT_AUTHOR_EMAIL".into(), "t@t".into()),
                ("GIT_COMMITTER_NAME".into(), "t".into()),
                ("GIT_COMMITTER_EMAIL".into(), "t@t".into()),
            ]
        }

        fn git(&self, args: &[&str]) {
            let status = Command::new("git")
                .current_dir(self.root())
                .env_clear()
                .envs(self.env())
                .args(["-c", "init.defaultBranch=main"])
                .args(args)
                .status();
            assert!(
                status.as_ref().is_ok_and(std::process::ExitStatus::success),
                "git {args:?}: {status:?}"
            );
        }

        fn probe(&self) -> WorktreeProbe<ProcessGitRunner> {
            WorktreeProbe::new(
                ProcessGitRunner::on_path(),
                ChildEnv::from_parent(self.env()),
            )
        }

        fn creation(&self, name: &str) -> WorktreeCreation {
            let probe = self.probe();
            let rows = probe
                .ref_rows(&self.root(), super::AT)
                .unwrap_or_else(|failure| panic!("{failure:?}"));
            let configured = RepoProbe::with_env(self.env())
                .remote_names(&self.root())
                .unwrap_or_else(|error| panic!("{error}"));
            let facts: NameFacts = name_facts_from_rows(name, &rows, &configured);
            let plan = read_name(
                &BranchName::new(name.to_owned()),
                &StartPoint::Reading,
                &facts,
            )
            .unwrap_or_else(|refusal| panic!("{refusal}"));
            plan_creation(
                &self.root(),
                plan,
                &PathTemplate::default_template(),
                &Slug::of(name).unwrap_or_else(|| panic!("slugs")),
                None,
            )
            .unwrap_or_else(|refusal| panic!("{refusal}"))
        }
    }

    /// A creator that, optionally, really runs `git worktree add` first, then reports `answer`.
    struct Scripted {
        run_first: Option<Vec<(OsString, OsString)>>,
        answer: Answer,
    }

    impl WorktreeCreator for Scripted {
        fn create(&self, creation: &WorktreeCreation) -> Result<GitRun, WorktreeCreateError> {
            if let Some(env) = &self.run_first {
                let argv = agentlemancer_system::worktree_create::create_argv(creation);
                let status = Command::new("git")
                    .args(&argv[1..])
                    .env_clear()
                    .envs(env.iter().cloned())
                    .status();
                assert!(
                    status.as_ref().is_ok_and(std::process::ExitStatus::success),
                    "{status:?}"
                );
            }
            self.answer.result()
        }
    }

    /// What the scripted creator reports.
    #[derive(Debug, Clone, Copy)]
    enum Answer {
        Lost,
        Timeout,
        NotStarted,
        UnreadAfterExit,
        UnreadAfterSignal,
        Refused128,
        Clean,
    }

    impl Answer {
        fn result(self) -> Result<GitRun, WorktreeCreateError> {
            let argv = vec!["git".to_owned()];
            match self {
                Self::Lost => Err(WorktreeCreateError::Lost {
                    argv,
                    source: std::io::Error::from_raw_os_error(10),
                }),
                Self::Timeout => Err(WorktreeCreateError::Timeout {
                    argv,
                    after_millis: 600_000,
                }),
                Self::NotStarted => Err(WorktreeCreateError::NotStarted {
                    bin: PathBuf::from("git"),
                    source: std::io::Error::from(std::io::ErrorKind::NotFound),
                }),
                Self::UnreadAfterExit => Err(WorktreeCreateError::Unread {
                    argv,
                    code: Some(0),
                    source: std::io::Error::other("the capture file cannot be read"),
                }),
                Self::UnreadAfterSignal => Err(WorktreeCreateError::Unread {
                    argv,
                    code: None,
                    source: std::io::Error::other("the capture file cannot be read"),
                }),
                Self::Refused128 => Ok(GitRun {
                    status: Some(128),
                    stdout: Vec::new(),
                    stderr: b"fatal: no\n".to_vec(),
                }),
                Self::Clean => Ok(GitRun {
                    status: Some(0),
                    stdout: b"HEAD is now at 1234567 one\n".to_vec(),
                    stderr: b"Preparing worktree (new branch 'b')\n\x1b[2Jhook\n".to_vec(),
                }),
            }
        }
    }

    fn report(
        repo: &Repo,
        creation: &WorktreeCreation,
        creator: &dyn WorktreeCreator,
    ) -> (AddOutcome, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let outcome = write_and_report(creation, creator, &repo.probe(), &mut out, &mut err);
        (
            outcome,
            String::from_utf8_lossy(&out).into_owned(),
            String::from_utf8_lossy(&err).into_owned(),
        )
    }

    fn target_line(creation: &WorktreeCreation) -> String {
        format!("{}\n", creation.target().display())
    }

    #[test]
    fn a_lost_exit_after_git_created_the_worktree_reports_it_there_and_fails() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        let creator = Scripted {
            run_first: Some(repo.env()),
            answer: Answer::Lost,
        };
        let (outcome, out, err) = report(&repo, &creation, &creator);
        assert_eq!(outcome, AddOutcome::Failed);
        assert_eq!(out, target_line(&creation));
        assert!(err.contains("its exit could not be read"), "{err}");
        assert!(
            err.contains("is there and its setup may be incomplete"),
            "{err}"
        );
        assert!(!err.contains("nothing was created"), "{err}");
    }

    #[test]
    fn a_lost_or_stopped_git_that_created_nothing_says_what_the_read_back_shows() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        assert!(matches!(creation.plan(), BranchPlan::NewFromBase { .. }));
        for (answer, head) in [
            (Answer::Lost, "its exit could not be read"),
            (Answer::Timeout, "did not finish within 600 s"),
        ] {
            let creator = Scripted {
                run_first: None,
                answer,
            };
            let (outcome, out, err) = report(&repo, &creation, &creator);
            assert_eq!(outcome, AddOutcome::Failed);
            assert_eq!(out, "");
            assert!(err.contains(head), "{err}");
            assert!(
                err.contains("was not created; no branch \"b\" was created"),
                "{err}"
            );
            assert!(!err.contains("nothing was created"), "{err}");
        }
    }

    #[test]
    fn an_unread_capture_says_git_exited_and_its_words_could_not_be_read_never_stopped() {
        // Operator ruling D7: the exit is known, what git and its hooks wrote is not, and
        // nothing was stopped — then the read-back words the world as for every non-clean result.
        let repo = Repo::new();
        let creation = repo.creation("b");
        for (answer, head) in [
            (
                Answer::UnreadAfterExit,
                "git exited with status 0, and what it and its hooks wrote could not be read (the capture file cannot be read)",
            ),
            (
                Answer::UnreadAfterSignal,
                "git was ended by a signal, and what it and its hooks wrote could not be read (the capture file cannot be read)",
            ),
        ] {
            let creator = Scripted {
                run_first: None,
                answer,
            };
            let (outcome, out, err) = report(&repo, &creation, &creator);
            assert_eq!(outcome, AddOutcome::Failed, "{answer:?}");
            assert_eq!(out, "");
            assert!(err.contains(head), "{err}");
            assert!(!err.contains("stopped"), "git was not stopped: {err}");
            assert!(
                err.contains("was not created; no branch \"b\" was created"),
                "the read-back follows the head: {err}"
            );
        }
        let creator = Scripted {
            run_first: Some(repo.env()),
            answer: Answer::UnreadAfterExit,
        };
        let (outcome, out, err) = report(&repo, &creation, &creator);
        assert_eq!(outcome, AddOutcome::Failed);
        assert_eq!(out, target_line(&creation));
        assert!(
            err.contains("is there and its setup may be incomplete"),
            "a worktree git did create is reported there: {err}"
        );
    }

    #[test]
    fn the_compact_case_words_are_a_prefix_of_each_cases_own_line() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        let compact = created_compact(&creation);
        assert!(
            compact.starts_with("created the branch \"b\" from the base "),
            "{compact}"
        );
        assert!(
            created_line(&creation, "/t").starts_with(&compact),
            "{compact} is a prefix of {}",
            created_line(&creation, "/t")
        );
    }

    #[test]
    fn a_git_that_never_started_is_said_to_have_created_nothing_only_once_read_back() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        let creator = Scripted {
            run_first: None,
            answer: Answer::NotStarted,
        };
        let (outcome, out, err) = report(&repo, &creation, &creator);
        assert_eq!(outcome, AddOutcome::Failed);
        assert_eq!(out, "");
        assert!(err.contains("could not start git"), "{err}");
        assert!(err.contains("nothing was created"), "{err}");

        // The same answer while the folder is there (something else made it): never "nothing".
        std::fs::create_dir_all(creation.target())
            .unwrap_or_else(|error| panic!("the folder: {error}"));
        let (_, _, err) = report(&repo, &creation, &creator);
        assert!(!err.contains("nothing was created"), "{err}");
        assert!(err.contains("exists now but git does not list it"), "{err}");
    }

    #[test]
    fn a_refusal_that_left_a_branch_says_it_is_kept() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        repo.git(&["branch", "b"]);
        let creator = Scripted {
            run_first: None,
            answer: Answer::Refused128,
        };
        let (outcome, out, err) = report(&repo, &creation, &creator);
        assert_eq!(outcome, AddOutcome::Failed);
        assert_eq!(out, "");
        assert!(
            err.contains(
                "(status 128); the branch \"b\" it created is kept — nothing else was created"
            ),
            "{err}"
        );
        assert!(err.contains("  fatal: no"), "{err}");
    }

    #[test]
    fn a_clean_exit_names_the_case_prints_the_path_and_shows_git_inert() {
        let repo = Repo::new();
        let creation = repo.creation("b");
        let creator = Scripted {
            run_first: Some(repo.env()),
            answer: Answer::Clean,
        };
        let (outcome, out, err) = report(&repo, &creation, &creator);
        assert_eq!(outcome, AddOutcome::Created, "{err}");
        assert_eq!(out, target_line(&creation));
        assert!(
            err.contains("created the branch \"b\" from the base main ("),
            "{err}"
        );
        assert!(
            err.contains("what git and its hooks wrote:\n  Preparing"),
            "{err}"
        );
        assert!(err.contains("  <U+001B>[2Jhook\n  HEAD is now at"), "{err}");
        assert!(Path::new(creation.target()).join(".git").exists());
    }
}
