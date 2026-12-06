//! `d`'s forced deletion of a worktree git refused (`ADR-0055`, as amended 2026-11-06): what a
//! forced removal would destroy ([`LossSet`], read from git's own status bytes), the first dialog's
//! answer carried whole ([`Answered`]), the memory-only offer a completed refusal arms
//! ([`ForceOffer`]) and the capability only a typed, re-checked confirmation mints
//! ([`ConfirmedForce`]). Pure: the shell reads, this decides.

use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};

use super::{BranchChoice, BranchLine, WorktreeRemoval, inert, inert_path};
use crate::domain::WorktreeTarget;
use crate::lexicon::Words;

/// How many distinct paths the second dialog lists before `and <k> more`.
const SHOWN_PATHS: usize = 8;

/// The counts the second dialog states (complete: never capped by the path list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LossCounts {
    /// Tracked files with unstaged changes (an unmerged path counts here too).
    pub modified: u32,
    /// Tracked files with staged changes (an unmerged path counts here too).
    pub staged: u32,
    /// Untracked files.
    pub untracked: u32,
}

/// What `git worktree remove --force` would destroy beyond a plain removal: git's own status and
/// submodule bytes, raw for equality, with the counts and paths parsed from them. Its bytes are
/// compared at submission — a same-status content edit is **not** detected (ADR-0055's amended
/// residual), and no content is read or hashed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossSet {
    porcelain: Vec<u8>,
    submodules: Vec<u8>,
    populated: Vec<PathBuf>,
    counts: LossCounts,
    paths: Vec<PathBuf>,
}

/// The loss read: known, or why not (a read failure, a timeout, an unknown record: never empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LossReading {
    /// Read and parsed.
    Read(LossSet),
    /// Not read, or not understood; `found` is foreign (git's or the system's words).
    Unread {
        /// Why.
        found: String,
    },
}

/// The words every unreadable status record shares.
const UNKNOWN_RECORD: &str = "unknown status record";

impl LossSet {
    /// Parses `porcelain` (`status --porcelain=v2 -z …` stdout) and `submodule_status`
    /// (`submodule status` stdout). `populated` is asked for every submodule path git lists, `-`
    /// (not initialised or inactive) included, relative to the worktree: `Ok(true)` when the
    /// folder holds a checkout, `Ok(false)` when it does not, `Err(words)` when that could not
    /// be read — which is [`LossReading::Unread`], never "not populated".
    ///
    /// # Errors
    ///
    /// Never an `Err`: an unknown record or line, a trailing byte without its NUL, or a failed
    /// `populated` is [`LossReading::Unread`].
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per status record kind, each with its own width"
    )]
    pub fn parse(
        porcelain: Vec<u8>,
        submodule_status: Vec<u8>,
        populated: impl Fn(&Path) -> Result<bool, String>,
    ) -> LossReading {
        let unread = |found: &str| LossReading::Unread {
            found: found.to_owned(),
        };
        let mut counts = LossCounts {
            modified: 0,
            staged: 0,
            untracked: 0,
        };
        let mut paths: Vec<PathBuf> = Vec::new();
        let mut record_path = |raw: &[u8]| {
            let path = PathBuf::from(std::ffi::OsStr::from_bytes(raw));
            if !paths.contains(&path) {
                paths.push(path);
            }
        };
        if !porcelain.is_empty() && porcelain.last() != Some(&0) {
            return unread(UNKNOWN_RECORD);
        }
        let mut records = {
            let mut all: Vec<&[u8]> = porcelain.split(|byte| *byte == 0).collect();
            // The trailing NUL leaves one empty segment after the last record.
            all.pop();
            all.into_iter()
        };
        while let Some(record) = records.next() {
            let Some((&kind, rest)) = record.split_first() else {
                return unread(UNKNOWN_RECORD);
            };
            let fields = |count: usize| -> Option<Vec<&[u8]>> {
                let parts: Vec<&[u8]> = rest.splitn(count, |byte| *byte == b' ').collect();
                // `rest` starts with the space after the kind letter.
                (parts.len() == count && parts[0].is_empty()).then_some(parts)
            };
            let changes = |xy: &[u8]| -> Option<(bool, bool)> {
                match xy {
                    [x, y]
                        if (*x == b'.' || x.is_ascii_uppercase())
                            && (*y == b'.' || y.is_ascii_uppercase()) =>
                    {
                        Some((*x != b'.', *y != b'.'))
                    }
                    _ => None,
                }
            };
            match kind {
                // `1 XY sub mH mI mW hH hI path`
                b'1' => {
                    let Some(parts) = fields(9) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    let Some((staged, modified)) = changes(parts[1]) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    counts.staged += u32::from(staged);
                    counts.modified += u32::from(modified);
                    record_path(parts[8]);
                }
                // `2 XY sub mH mI mW hH hI Xscore path` and, NUL-separated, the original path.
                // `--no-renames` never produces it; read like `1` and skip the original.
                b'2' => {
                    let Some(parts) = fields(10) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    let Some((staged, modified)) = changes(parts[1]) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    if records.next().is_none() {
                        return unread(UNKNOWN_RECORD);
                    }
                    counts.staged += u32::from(staged);
                    counts.modified += u32::from(modified);
                    record_path(parts[9]);
                }
                // `u XY sub m1 m2 m3 mW h1 h2 h3 path`
                b'u' => {
                    let Some(parts) = fields(11) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    if changes(parts[1]).is_none() {
                        return unread(UNKNOWN_RECORD);
                    }
                    counts.staged += 1;
                    counts.modified += 1;
                    record_path(parts[10]);
                }
                // `? path`
                b'?' => {
                    let Some(parts) = fields(2) else {
                        return unread(UNKNOWN_RECORD);
                    };
                    counts.untracked += 1;
                    record_path(parts[1]);
                }
                // `! path`: ignored files go with a plain removal too (ADR-0055 Residuals).
                b'!' => {
                    if fields(2).is_none() {
                        return unread(UNKNOWN_RECORD);
                    }
                }
                _ => return unread(UNKNOWN_RECORD),
            }
        }
        let mut checkouts = Vec::new();
        if !submodule_status.is_empty() && submodule_status.last() != Some(&b'\n') {
            return unread("unknown submodule status line");
        }
        for line in submodule_status.split(|byte| *byte == b'\n') {
            if line.is_empty() {
                continue;
            }
            let Some(path) = submodule_path(line) else {
                return unread("unknown submodule status line");
            };
            // Every prefix is asked: git prints `-` for an *inactive* submodule too, and an
            // inactive one can still hold a checkout (its own repository) that `--force` destroys.
            let relative = PathBuf::from(std::ffi::OsStr::from_bytes(path));
            match populated(&relative) {
                Ok(true) => checkouts.push(relative),
                Ok(false) => {}
                Err(found) => return LossReading::Unread { found },
            }
        }
        LossReading::Read(Self {
            porcelain,
            submodules: submodule_status,
            populated: checkouts,
            counts,
            paths,
        })
    }

    /// Nothing for `--force` to destroy: no status record and no populated submodule.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.populated.is_empty()
    }

    /// The complete counts.
    #[must_use]
    pub const fn counts(&self) -> LossCounts {
        self.counts
    }

    /// The first eight distinct paths, in git's order, and how many more there are.
    #[must_use]
    pub fn shown(&self) -> (&[PathBuf], usize) {
        let shown = self.paths.len().min(SHOWN_PATHS);
        (&self.paths[..shown], self.paths.len() - shown)
    }

    /// The populated submodules, in git's order.
    #[must_use]
    pub fn submodules(&self) -> &[PathBuf] {
        &self.populated
    }

    /// Whether `other` read the same bytes: git's status bytes, its submodule bytes and the
    /// populated set. Never a content comparison.
    #[must_use]
    pub fn same_bytes(&self, other: &Self) -> bool {
        self.porcelain == other.porcelain
            && self.submodules == other.submodules
            && self.populated == other.populated
    }
}

/// The path of one `git submodule status` line: `[ +-U]<40 or 64 hex> <path>[ (<describe>)]`.
fn submodule_path(line: &[u8]) -> Option<&[u8]> {
    let (&prefix, rest) = line.split_first()?;
    if !matches!(prefix, b' ' | b'+' | b'-' | b'U') {
        return None;
    }
    let hex = rest
        .iter()
        .take_while(|byte| byte.is_ascii_hexdigit())
        .count();
    if !matches!(hex, 40 | 64) || rest.get(hex) != Some(&b' ') {
        return None;
    }
    let path = &rest[hex + 1..];
    if path.is_empty() {
        return None;
    }
    // The describe is the last ` (…)` when the line ends with `)`.
    if path.last() == Some(&b')')
        && let Some(at) = path.windows(2).rposition(|pair| pair == b" (")
        && at > 0
    {
        return Some(&path[..at]);
    }
    Some(path)
}

/// The lock the listing showed for the target, as `RemovalReader::lock` reads it. No clock and no
/// age: it is only decided on. `Unread` carries the failure's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockReading {
    /// git lists the worktree `locked`.
    Locked,
    /// git lists it, not locked.
    Unlocked,
    /// A failed listing, or none naming the worktree.
    Unread {
        /// Why.
        found: String,
    },
}

/// Why `d` offers no forced deletion after git's refusal: the line after `no forced deletion is
/// offered: `.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoForce {
    /// The worktree's basename is not valid text (or holds a control character), so the typed
    /// confirmation could only ever be matched by a lossy surrogate.
    NameNotText,
    /// The worktree is locked.
    Locked,
    /// git refused, and the loss set is empty: it is not uncommitted work.
    NotUncommittedWork,
    /// The loss set or the lock could not be read.
    Unread,
}

impl NoForce {
    /// The reason, the same in both vocabularies.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::NameNotText => "its name is not valid text",
            Self::Locked => "it is locked",
            Self::NotUncommittedWork => "git refused for a reason other than uncommitted work",
            Self::Unread => "what it holds could not be read",
        }
    }

    /// The whole line a no-offer report adds.
    #[must_use]
    pub fn line(self) -> String {
        format!("no forced deletion is offered: {}", self.reason())
    }
}

/// What the first `d` dialog showed when it was answered Yes: its three optional lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownDialog {
    /// The branch line, its `checked` as answered.
    pub branch: Option<BranchLine>,
    /// How many panes are open in the worktree, and their tabs' labels.
    pub open_panes: (usize, Vec<String>),
    /// How many Dead Cards the removal Buries.
    pub buried: usize,
}

impl ShownDialog {
    /// The displayed lines after the question, in the first dialog's order; the same words the
    /// first dialog writes (`dialog_text` calls this, so the two cannot drift).
    #[must_use]
    pub fn lines(&self, words: Words) -> Vec<String> {
        let mut lines = Vec::new();
        match &self.branch {
            Some(BranchLine::Proven {
                branch,
                evidence,
                checked,
            }) => lines.push(format!(
                "[{}] also delete branch {} (merged: {})",
                if *checked { "x" } else { " " },
                inert(branch.as_str()),
                evidence.words()
            )),
            Some(BranchLine::NotProven { branch }) => lines.push(format!(
                "branch {} is kept (not proven merged)",
                inert(branch.as_str())
            )),
            None => {}
        }
        let (count, tabs) = &self.open_panes;
        match count {
            0 => {}
            1 => lines.push(format!("1 open pane stays: {}", tabs.join(", "))),
            n => lines.push(format!("{n} open panes stay: {}", tabs.join(", "))),
        }
        match (self.buried, words) {
            (0, Words::Necromancer | Words::Plain) => {}
            (1, Words::Necromancer) => lines.push("1 Dead Card in it is Buried with it".to_owned()),
            (1, Words::Plain) => lines.push("1 dead row in it is hidden with it".to_owned()),
            (n, Words::Necromancer) => {
                lines.push(format!("{n} Dead Cards in it are Buried with it"));
            }
            (n, Words::Plain) => lines.push(format!("{n} dead rows in it are hidden with it")),
        }
        lines
    }
}

/// The first `d` dialog's answer, kept whole and as given: the branch choice exactly as the
/// operator left it — `Checked`/`Unchecked` with the tip the dialog showed proven, `NotProven`
/// or `NoBranch` — beside the lines it showed. Memory-only; minted only by `plan` from a
/// `RemoveAnswer::Confirmed`, never from a `BranchStep`, a `KeepReason` or any later fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answered {
    pub(crate) choice: BranchChoice,
    pub(crate) shown: ShownDialog,
}

impl Answered {
    /// The branch choice as answered.
    #[must_use]
    pub const fn choice(&self) -> &BranchChoice {
        &self.choice
    }

    /// The lines the first dialog showed.
    #[must_use]
    pub const fn shown(&self) -> &ShownDialog {
        &self.shown
    }

    /// An answer — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(choice: BranchChoice, shown: ShownDialog) -> Self {
        Self { choice, shown }
    }
}

/// The memory-only d-refusal offer: never constructed outside [`offer_force`], never persisted.
/// `target` is the removal's own minted [`WorktreeTarget`] (root and the listing's toplevel as git
/// reports it), copied from the removal git refused. `name` is the **raw** final component of
/// `target.toplevel()`, proved valid UTF-8 without a control character by [`offer_force`]: it is
/// the confirmation's identity, never taken from a title or any lossy rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForceOffer {
    target: WorktreeTarget,
    name: String,
    answered: Answered,
    refused: Option<String>,
    loss: LossSet,
}

/// Decides whether git's completed refusal of a plain removal arms the forced offer: the
/// basename must be text; a locked worktree, or an unread lock or loss, or an empty loss, offers
/// nothing. git's words are quoted, never classified.
///
/// # Errors
///
/// [`NoForce`] names the first reason, in that order.
pub fn offer_force(
    target: &WorktreeTarget,
    answered: &Answered,
    refused: Option<String>,
    loss: LossReading,
    lock: &LockReading,
) -> Result<ForceOffer, NoForce> {
    let name = target
        .toplevel()
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .ok_or(NoForce::NameNotText)?;
    match lock {
        LockReading::Locked => return Err(NoForce::Locked),
        LockReading::Unread { .. } => return Err(NoForce::Unread),
        LockReading::Unlocked => {}
    }
    let loss = match loss {
        LossReading::Read(loss) => loss,
        LossReading::Unread { .. } => return Err(NoForce::Unread),
    };
    if loss.is_empty() {
        return Err(NoForce::NotUncommittedWork);
    }
    Ok(ForceOffer {
        target: target.clone(),
        name: name.to_owned(),
        answered: answered.clone(),
        refused,
        loss,
    })
}

impl ForceOffer {
    /// The exact basename the operator must type: raw, whole, compared byte for byte.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The minted target: its `root()` and `toplevel()` are what the shell's enrichment reads.
    #[must_use]
    pub const fn target(&self) -> &WorktreeTarget {
        &self.target
    }

    /// The first dialog's answer, whole.
    #[must_use]
    pub const fn answered(&self) -> &Answered {
        &self.answered
    }

    /// The loss set the offer was made over.
    #[must_use]
    pub const fn loss(&self) -> &LossSet {
        &self.loss
    }

    /// git's refusal words as the offer holds them, trimmed; `None` when it wrote nothing
    /// readable.
    #[must_use]
    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    /// The dialog's body, in `words`, each foreign value inert at its interpolation. Only the
    /// carried Dead-Card line differs by vocabulary. `separator` and `dash` are the glyph tier's
    /// (` · ` and ` — `; ascii `-` ones), so an ascii frame stays 7-bit.
    #[must_use]
    pub fn lines(&self, words: Words, separator: &str, dash: &str) -> Vec<String> {
        let mut lines = vec![format!(
            "Delete the worktree \"{}\" and its uncommitted work?",
            inert(&self.name)
        )];
        match &self.refused {
            Some(said) => {
                let mut said = said.lines().filter(|line| !line.trim().is_empty());
                match said.next() {
                    Some(first) => lines.push(format!("git refused: {}", inert(first.trim_end()))),
                    None => lines.push("git refused and wrote no readable message".to_owned()),
                }
                lines.extend(said.map(|line| format!("  {}", inert(line.trim_end()))));
            }
            None => lines.push("git refused and wrote no readable message".to_owned()),
        }
        lines.push("This deletes, with no undo:".to_owned());
        let counts = self.loss.counts();
        lines.push(format!(
            "  {} modified{separator}{} staged{separator}{} untracked",
            counts.modified, counts.staged, counts.untracked
        ));
        let (shown, more) = self.loss.shown();
        for path in shown {
            lines.push(format!("  {}", inert_path(path)));
        }
        if more > 0 {
            lines.push(format!("  and {more} more"));
        }
        for submodule in self.loss.submodules() {
            let mut line = format!("  submodule {}", inert_path(submodule));
            let _ = write!(line, "{dash}its repository and every commit only it holds");
            lines.push(line);
        }
        lines.extend(self.answered.shown.lines(words));
        lines
    }
}

/// The confirmed-force capability: the only value the forced argv can be built from. Minted only
/// by `plan`'s `Intent::ForceRemoveWorktree` arm after every gate passed on fresh facts; it holds
/// the **fresh** removal that arm decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedForce {
    removal: WorktreeRemoval,
}

impl ConfirmedForce {
    /// The fresh removal the forced attempt carries out.
    #[must_use]
    pub const fn removal(&self) -> &WorktreeRemoval {
        &self.removal
    }

    /// Mints the capability; reachable only from `plan`.
    pub(crate) const fn mint(removal: WorktreeRemoval) -> Self {
        Self { removal }
    }

    /// Mints a capability — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(removal: WorktreeRemoval) -> Self {
        Self { removal }
    }
}

#[cfg(test)]
mod tests;
