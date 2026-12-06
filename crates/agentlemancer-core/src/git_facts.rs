//! What agentlemancer knows about a worktree from git, as typed answers (`ADR-0032`).
//!
//! Types only, like [`crate::domain`]: no I/O, no clock, no decisions. The values are produced by
//! `agentlemancer_system::worktree_probe` and read by `reconcile` and the sidebar.
//!
//! Every fact is a [`GitAnswer`], never a bare value, because each one can be known, unknown
//! (git was asked and failed), not yet asked, or not a fact this row has at all — and the sidebar
//! must spell those four apart rather than render any of them as a value it does not hold
//! (`ADR-0032` "What a fact may never claim").

use crate::tick_schedule::ElapsedMillis;

/// One fact about a worktree, project or branch, with how agentlemancer came to hold it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitAnswer<T> {
    /// git answered.
    Known {
        /// The answer.
        value: T,
        /// The monotonic instant the answer was learned (its age is shown, `ADR-0024`).
        learned: ElapsedMillis,
    },
    /// git was asked and could not answer: it failed, timed out, or answered in a shape that
    /// proves nothing. Never rendered as a value.
    Unknown(GitFailure),
    /// No lane has an answer yet (the row was not drawn, or the fact lane has not yet answered
    /// it for the `HEAD`, branch and tips it samples now).
    NotAsked,
    /// The fact does not exist for this row, and why.
    NotApplicable(Inapplicable),
}

impl<T> GitAnswer<T> {
    /// A fact git answered at `learned`.
    #[must_use]
    pub const fn known(value: T, learned: ElapsedMillis) -> Self {
        Self::Known { value, learned }
    }

    /// The answer, when there is one; `None` for every other variant.
    #[must_use]
    pub const fn value(&self) -> Option<&T> {
        match self {
            Self::Known { value, .. } => Some(value),
            Self::Unknown(_) | Self::NotAsked | Self::NotApplicable(_) => None,
        }
    }
}

/// Why git could not answer, in the expected/found shape every boundary error here uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitFailure {
    /// What agentlemancer asked for, in words (for example "`git worktree list` to answer").
    pub expected: String,
    /// What it got instead (an exit status and git's own stderr, a timeout, an unparseable
    /// line, or the reason the evidence proves nothing).
    pub found: String,
    /// The monotonic instant of the failed attempt.
    pub at: ElapsedMillis,
}

/// Why a fact does not exist for a row (step0-r6 F-3). The overlay states the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inapplicable {
    /// A plain-folder row has no git facts at all (V2).
    PlainFolder,
    /// The main checkout has no admin directory, hence no creation time.
    MainCheckout,
    /// A bare hub's own row has no working tree: no status, no lines.
    BareRepository,
    /// The base branch's own merged and lines facts.
    IsTheBase,
    /// The worktree's branch has no commit yet: git lists its `HEAD` as the null id.
    Unborn,
}

/// A full commit id as git prints it: 40 (SHA-1) or 64 (SHA-256) lowercase hex digits.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Oid(String);

impl Oid {
    /// Parses a full object id; `None` for anything else (an abbreviation, a ref name, a
    /// null line), so a ref name can never be passed where a sampled commit is required.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let full = text.len() == 40 || text.len() == 64;
        let hex = text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        (full && hex).then(|| Self(text.to_owned()))
    }

    /// The hex spelling, exactly as git printed it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this is git's all-zero id, which names no object (a deleted path in a raw diff,
    /// or an unborn branch's listed `HEAD`).
    #[must_use]
    pub fn is_null(&self) -> bool {
        self.0.bytes().all(|byte| byte == b'0')
    }
}

/// A local branch's short name (`refs/heads/` stripped), or a remote-tracking base's short name
/// (`origin/main`) when [`BaseSource::OriginHeadRemote`] chose it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BranchName(String);

impl BranchName {
    /// Wraps a short branch name as git printed it.
    #[must_use]
    pub fn new(name: String) -> Self {
        Self(name)
    }

    /// The short name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A full ref name (`refs/remotes/origin/main`), as git printed it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RefName(String);

impl RefName {
    /// Wraps a full ref name.
    #[must_use]
    pub fn new(name: String) -> Self {
        Self(name)
    }

    /// The full name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A remote's name: the first component after `refs/remotes/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RemoteName(String);

impl RemoteName {
    /// Wraps a remote name.
    #[must_use]
    pub fn new(name: String) -> Self {
        Self(name)
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Whether a worktree's folder is there, read from the filesystem (`ADR-0032` "folder exists"),
/// never inferred from git's `prunable` flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderPresence {
    /// A directory is at the path (a symlink to a directory included).
    Present,
    /// Nothing is at the path, or a dangling symlink is.
    Gone,
}

/// Only what `git worktree list` says about one entry: the listing facts. Ordered by path first,
/// so a listing can be put in one canonical order however it was delivered.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ChamberEntry {
    /// The worktree's own path, as git listed it.
    pub path: std::path::PathBuf,
    /// The checked-out commit; `None` for a bare entry (it has no `HEAD` line).
    pub head: Option<Oid>,
    /// The checked-out branch; `None` when detached or bare.
    pub branch: Option<BranchName>,
    /// git listed the entry as `bare` (a bare hub's own entry).
    pub bare: bool,
    /// git listed the entry as `locked`.
    pub locked: bool,
    /// git's own `prunable` flag, kept as a fact and never read as "gone".
    pub prunable: bool,
}

/// The branch a project's merged and lines facts are measured against (V6, Q2(b)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseBranch {
    /// Its short name.
    pub name: BranchName,
    /// The commit the refs lane sampled for it. Every history probe uses this, never the name.
    pub tip: Oid,
    /// Which rule chose it.
    pub source: BaseSource,
}

/// Which rule of `ADR-0032`'s base row chose the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseSource {
    /// The local branch named by `refs/remotes/origin/HEAD`'s target.
    OriginHeadLocal,
    /// `origin/HEAD`'s target itself, because no local branch of that name exists.
    OriginHeadRemote,
    /// No `origin/HEAD`; the local `main`.
    Main,
    /// No `origin/HEAD` and no `main`; the local `master`.
    Master,
}

impl BaseBranch {
    /// Whether `branch` is this base as a local branch — the row whose merged and lines facts
    /// are [`Inapplicable::IsTheBase`]. A remote-tracking base is no local branch's base.
    #[must_use]
    pub fn is_local(&self, branch: &BranchName) -> bool {
        match self.source {
            BaseSource::OriginHeadLocal | BaseSource::Main | BaseSource::Master => {
                &self.name == branch
            }
            BaseSource::OriginHeadRemote => false,
        }
    }
}

/// What the refs lane and the fact lane know about one local branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchFacts {
    /// The commit the refs lane sampled.
    pub tip: Oid,
    /// The configured upstream, shown as "tracks X" when it is not one of [`Self::pushed`].
    pub upstream: Option<RefName>,
    /// git reports the configured upstream `[gone]` (`%(upstream:track)`): it is configured, but
    /// no remote-tracking ref of that name exists any more (a prune after the remote branch was
    /// deleted). `false` without an upstream.
    pub upstream_gone: bool,
    /// Every `refs/remotes/<r>/<same name>`: the branch is pushed there. An upstream alone is
    /// never "pushed".
    pub pushed: Vec<PushedRemote>,
    /// `merge-base --is-ancestor <tip> <base tip>`, from the sampled commits (fact lane).
    pub in_base: GitAnswer<bool>,
}

/// A branch's configured upstream and whether git reports it gone (`ADR-0035`).
/// Independent of [`crate::domain::Location`]: a branch can be pushed to one remote while its
/// configured upstream on another is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    /// The configured upstream's full ref name (`refs/remotes/origin/feature`).
    pub name: RefName,
    /// git reports it `[gone]`.
    pub gone: bool,
}

/// The newest commit of a worktree, read for the `HEAD` the refs lane sampled (`ADR-0035`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitSummary {
    /// The sampled commit this summary was read for; it is shown only while that is the row's
    /// listed `HEAD`.
    pub oid: Oid,
    /// The commit's subject, git's bytes decoded lossily. Foreign text, not yet inert: the
    /// renderer mints it at the interpolation.
    pub subject: String,
    /// The committer date.
    pub at: crate::domain::Timestamp,
}

/// One remote that holds a branch of the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushedRemote {
    /// The remote.
    pub remote: RemoteName,
    /// The remote-tracking ref's sampled commit (as of the last fetch).
    pub tip: Oid,
    /// Commits only on the local branch, and only on the remote-tracking ref.
    pub ahead_behind: GitAnswer<(u32, u32)>,
}

/// The fact lane's answers for one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChamberFacts {
    /// Where the worktree's work stands against the base.
    pub merge: GitAnswer<MergeState>,
    /// Tracked files with unstaged or staged changes. Unknown under a configured clean filter.
    pub changed: GitAnswer<u32>,
    /// Untracked files (`--untracked-files=normal`).
    pub untracked: GitAnswer<u32>,
    /// Unmerged (conflicted) paths.
    pub conflicted: GitAnswer<u32>,
    /// Lines added and removed by committed work against the merge base with the base.
    pub lines: GitAnswer<(u32, u32)>,
    /// The sampled `HEAD`'s subject and committer date.
    pub last_commit: GitAnswer<CommitSummary>,
}

impl ChamberFacts {
    /// Every fact still unasked.
    #[must_use]
    pub const fn not_asked() -> Self {
        Self {
            merge: GitAnswer::NotAsked,
            changed: GitAnswer::NotAsked,
            untracked: GitAnswer::NotAsked,
            conflicted: GitAnswer::NotAsked,
            lines: GitAnswer::NotAsked,
            last_commit: GitAnswer::NotAsked,
        }
    }

    /// Every fact inapplicable for one reason (a plain folder's row, V2).
    #[must_use]
    pub const fn inapplicable(reason: Inapplicable) -> Self {
        Self {
            merge: GitAnswer::NotApplicable(reason),
            changed: GitAnswer::NotApplicable(reason),
            untracked: GitAnswer::NotApplicable(reason),
            conflicted: GitAnswer::NotApplicable(reason),
            lines: GitAnswer::NotApplicable(reason),
            last_commit: GitAnswer::NotApplicable(reason),
        }
    }
}

/// Where a worktree's committed work stands against the base (`ADR-0032`).
///
/// "Merged or empty, unprovable" is not a variant: it is [`GitAnswer::Unknown`] with the reason.
/// The base branch's own row is [`Inapplicable::IsTheBase`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeState {
    /// The tip is in the base and the branch's own newest work is in the tip.
    Merged,
    /// The tip is in the base and still equals the commit the branch was created from.
    Empty,
    /// Not in the base, but every path-and-blob the branch introduces has landed there (a
    /// squash merge). `files` is how many.
    Landed {
        /// The number of introduced path-and-blob pairs, all landed.
        files: u32,
    },
    /// Not in the base; some of what the branch introduces has landed.
    PartlyLanded {
        /// Landed pairs.
        landed: u32,
        /// Introduced pairs.
        of: u32,
    },
    /// Not in the base, and nothing it introduces has landed.
    Unmerged,
}

/// What one project's `git worktree list` gave the refs lane (`ADR-0032` "worktrees").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// This gather's listing succeeded.
    Fresh {
        /// The entries, in git's order.
        entries: Vec<ChamberEntry>,
        /// The monotonic instant the listing was sampled.
        sampled: ElapsedMillis,
    },
    /// This gather's listing failed; the last successful one stands, marked stale.
    Stale {
        /// The last successful listing's entries.
        last: Vec<ChamberEntry>,
        /// When that listing was sampled (its own instant, never restamped).
        last_sampled: ElapsedMillis,
        /// Why the refresh failed.
        failed: GitFailure,
    },
    /// No listing of this project ever succeeded.
    Never {
        /// Why the latest attempt failed.
        failed: GitFailure,
    },
}

impl Listing {
    /// The entries this listing stands for: the fresh ones, the last successful ones, or none.
    #[must_use]
    pub fn entries(&self) -> &[ChamberEntry] {
        match self {
            Self::Fresh { entries, .. } => entries,
            Self::Stale { last, .. } => last,
            Self::Never { .. } => &[],
        }
    }
}

/// What the gather learned about one worktree path, independent of the listing
/// (step0-r8 F-1): there is one for every path a row may be drawn for, listed or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChamberObservation {
    /// The path matches a `[worktrees] hide` glob (evaluated in the gather).
    pub hidden_by_glob: bool,
    /// Whether the folder is there; [`GitAnswer::NotAsked`] when the row was not drawn.
    pub folder: GitAnswer<FolderPresence>,
    /// The admin directory's birth time; retained once learned.
    pub created: GitAnswer<crate::domain::Timestamp>,
    /// The fact lane's answers.
    pub facts: ChamberFacts,
}

/// What the gather observed about one git project this tick (`ADR-0031`, `ADR-0032`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CryptObservation {
    /// The repository root (the main working tree, or a bare hub's own path).
    pub root: crate::domain::CryptId,
    /// git's own topology: the listing, fresh, stale or never.
    pub listing: Listing,
    /// Per-path observations, keyed by the worktree's path.
    pub chambers: std::collections::BTreeMap<crate::domain::ChamberId, ChamberObservation>,
    /// The project's base branch.
    pub base: GitAnswer<BaseBranch>,
    /// Every local branch's refs-lane and fact-lane facts.
    pub branches: GitAnswer<std::collections::BTreeMap<BranchName, BranchFacts>>,
}
