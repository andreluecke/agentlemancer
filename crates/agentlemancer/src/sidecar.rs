//! The two small files agentlemancer keeps beside `state.json` — and the one place it is written
//! down that they are **not** one-way doors.
//!
//! # Why these are not the data dir's third and fourth schemas
//!
//! `state.json`, the hook event format, and the data-dir *layout* are one-way doors
//! (PRINCIPLES.md "Reversibility"): installed hooks outlive upgrades, and a user's tracking
//! choices must survive every future agentlemancer. Neither file here is like that, and the
//! difference is not a matter of degree:
//!
//! - **`portal.json`** holds `WezTerm` ids — a pane and a tab. Those die with the mux, so
//!   the file is *ephemeral by nature*: a value in it is meaningless the moment `WezTerm`
//!   restarts, and every read validates it against a live pane list before it is used for
//!   anything. Losing the file costs one `gentle portal`.
//! - **`hints.json`** holds which kinds of refusal the user has already had explained
//!   ([`crate::config::HintMode::Once`]). Losing it re-shows a hint. That is the entire
//!   consequence, and it is why `gentle hints reset` is allowed to delete this one file: it is
//!   agentlemancer's own tutorial bookkeeping, not the user's data.
//!
//! Both live *inside* the data dir, which is a one-way door — so their **names** are part of
//! that layout and are add-only like everything else there. What is deliberately two-way is
//! their **content**: an unreadable or unrecognized sidecar degrades to "nothing remembered"
//! and is surfaced, never migrated, never repaired in place, and never a reason to refuse to
//! start.
//!
//! # Failure honesty
//!
//! Every read is total: a missing file is the default value and no error at all. Anything else
//! that went wrong — unreadable, not JSON, the wrong shape — is a [`SidecarError`] naming the
//! path, what was expected, and what was found. The caller surfaces it as a notice and carries
//! on with the default; nothing here silently rewrites a file it could not read.
//!
//! Writes are not atomic (unlike `agentlemancer_store`'s), and that is a deliberate, stated
//! trade: a torn write of either file costs exactly what losing the file costs, and a
//! rename-based write for a value this cheap would be ceremony. A failed write is returned, so
//! the user is told their `gentle portal` did not stick rather than discovering it a rotation later.
//! A file a write creates is `0600`, and on Linux and macOS a write never follows a symlink
//! planted in a sidecar's place: it fails (`ELOOP`) and is returned like any other failure.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::PaneId;
use agentlemancer_core::plan::RefusalReason;
use agentlemancer_core::ports::{PaneObservation, TtyName};

use serde::{Deserialize, Serialize};

/// The file recording the Portal and the Shadowrealm, inside agentlemancer's data dir.
pub const PORTAL_FILE_NAME: &str = "portal.json";

/// The file recording which refusal hints the user has already been shown.
pub const HINTS_FILE_NAME: &str = "hints.json";

/// Why a sidecar could not be read or written.
///
/// One variant per thing that can go wrong, each naming the path — the position an agent needs
/// to act (Errors Are Written for Agents). Not retriable-vs-terminal: both kinds are surfaced
/// the same way (a notice, and the default value), because neither is worth a retry loop.
#[derive(Debug, thiserror::Error)]
pub enum SidecarError {
    /// The file exists but could not be read or written — permissions, or something that is not
    /// a regular file at that path.
    #[error("{}: could not be {verb}: {source}", path.display())]
    Io {
        /// The path that was attempted.
        path: PathBuf,
        /// `read` or `written` — so the message says which direction failed.
        verb: &'static str,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// The file could be read but is not the JSON this build understands.
    #[error(
        "{}: expected {expected}, found: {source}; nothing is remembered from it",
        path.display()
    )]
    Unparseable {
        /// The path that was attempted.
        path: PathBuf,
        /// What was expected there, in prose an agent can act on.
        expected: &'static str,
        /// The parse error.
        #[source]
        source: serde_json::Error,
    },
}

/// Where the Portal is — everything a Portal rotation needs that the pure core deliberately does
/// not hold.
///
/// `pane` is an honest absence: `None` is "nothing designated", never "probably the last one".
/// Validated against a live pane list before it is acted on, because a `WezTerm` id outlives
/// nothing.
///
/// **`witness` is the second half of that validation (FIX 3).** A pane *id* alone is not enough:
/// `WezTerm` restarts reset its pane-id counter to zero, so a `pane` recorded before a restart can,
/// after one, name a pane that only *happens* to share the old id — somebody's editor, a `psql`
/// session — with nothing about the mux able to tell the difference from presence alone. `witness`
/// is what was true of the Portal's pane *at the moment it was designated* (`gentle portal`, the
/// picker, or a rotation landing there), and every read that intends to act on `pane` must first
/// confirm the witness still matches this tick's own observation of that pane — see
/// [`PortalWitness::matches`]. `None` here, with `pane` itself `Some`, means either a sidecar
/// written by a build before this one (which never recorded a witness at all) or a designation
/// this build could not witness; both are treated identically downstream: as no Portal at all,
/// never trusted blind.
///
/// **Amended `ADR-0009` (2026-08-10 addendum).** This type used to carry `shadowrealm:
/// Option<TabId>`, the tab agentlemancer was using as the Shadowrealm. Nothing is remembered about the
/// Shadowrealm any more — being in it is an observation ([`PaneObservation::workspace`]), not a
/// fact this sidecar holds — so the field is gone rather than renamed. An old file's `shadowrealm`
/// key is simply ignored on read and never written again (this sidecar is explicitly not a
/// one-way door — this module's own doc comment).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Portal {
    /// The pane the user designated as the Portal (`gentle portal`, or the in-TUI picker), or a
    /// rotation's own newcomer taking the Portal over in turn.
    pub pane: Option<PaneId>,
    /// What was true of the Portal's pane when it was designated — see the struct docs. Only
    /// meaningful alongside `Some(pane)`; ignored when `pane` is `None`.
    pub witness: Option<PortalWitness>,
}

/// What was observed about the Portal pane at the moment it was designated — the record
/// [`Portal::witness`] carries so a later `WezTerm` restart's recycled pane id cannot silently
/// impersonate it (FIX 3).
///
/// Both fields are the same honest-absence kind `PaneObservation` already documents for any pane:
/// a `None` here is "this mux could not see it", not "there is nothing to compare".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PortalWitness {
    /// The pane's tty at the moment of designation — the primary signal.
    pub tty: Option<TtyName>,
    /// The pane's working directory at the moment of designation — the secondary signal,
    /// consulted only when `tty` cannot settle the comparison (see [`Self::matches`]).
    pub cwd: Option<std::path::PathBuf>,
}

impl PortalWitness {
    /// Witnesses `pane` as it stands in `observations` right now — the same shape a designation
    /// or a rotation's landing records.
    #[must_use]
    pub fn observe(pane: PaneId, observations: &[PaneObservation]) -> Option<Self> {
        observations
            .iter()
            .find(|observed| observed.pane == pane)
            .map(|observed| Self {
                tty: observed.tty.clone(),
                cwd: observed.cwd.clone(),
            })
    }

    /// Whether `self` — recorded at designation — still describes `pane` in `observations`, this
    /// tick.
    ///
    /// **tty is the primary signal**: when both sides observed one, they must agree, full stop —
    /// a `WezTerm` restart or a closed-and-reopened pane never keeps the old tty on a recycled id.
    /// **cwd is the secondary signal**, consulted only when tty cannot settle it (either side
    /// never observed one — which does happen honestly, `PaneObservation`'s own docs): both sides
    /// must then agree on `cwd` instead. When *neither* signal is available on either side, the
    /// match falls back to the pane id alone having been found at all — the weakest link this
    /// scheme has, and a known, accepted gap (a `witness` this thin only arises from a pane whose
    /// tty and cwd were unreadable at designation time, which is already a degraded observation).
    #[must_use]
    pub fn matches(&self, pane: PaneId, observations: &[PaneObservation]) -> bool {
        let Some(observed) = observations.iter().find(|observed| observed.pane == pane) else {
            return false;
        };
        if let (Some(then), Some(now)) = (&self.tty, &observed.tty) {
            return then == now;
        }
        if let (Some(then), Some(now)) = (&self.cwd, &observed.cwd) {
            return then == now;
        }
        true
    }
}

/// `portal.json`'s on-disk shape.
///
/// Private and separate from [`Portal`], exactly as `agentlemancer_store`'s DTO is separate from
/// `TrackingState`: the domain types carry no `serde`, and a refactor of either must not be able
/// to change a file's bytes by accident. Plain `u64`s on the wire because that is what `wezterm
/// cli` prints; `portal_tty`/`portal_cwd` are lossy for a non-UTF-8 cwd (`None` on the wire rather
/// than a byte string) — acceptable because this sidecar is explicitly not a one-way door and the
/// cost of that gap is the same as losing the file: one more `gentle portal`.
///
/// **Amended `ADR-0009` (2026-08-10 addendum).** This shape used to carry a `shadowrealm` key.
/// Nothing is remembered about the Shadowrealm any more, so it is absent-on-write; an older file's
/// `shadowrealm` key is ignored-on-read (`#[serde(default)]` on the struct means an unrecognized
/// key is simply skipped by `serde_json`, never an error).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct PortalDto {
    pane: Option<u64>,
    portal_tty: Option<String>,
    portal_cwd: Option<String>,
}

/// Which kinds of refusal the user has already had explained in full.
///
/// Keyed by a stable, coarse *kind* ([`HintKind`], [`refusal_kind`]) rather than by the
/// whole rendered message: the point of the hint is to teach the rule once, and two refusals of
/// the same rule about two different Cards are one lesson.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Hints {
    /// The kinds already shown. A kind this build no longer emits simply sits here unread —
    /// harmless, and cheaper than a migration for a file whose loss costs one re-shown hint.
    seen: BTreeSet<HintKind>,
}

impl Hints {
    /// Whether this kind of refusal has already been explained in full.
    #[must_use]
    pub fn has_seen(&self, kind: HintKind) -> bool {
        self.seen.contains(&kind)
    }

    /// Records that this kind has now been explained. Answers whether that changed anything, so
    /// a caller writes the file only when it must.
    pub fn mark_seen(&mut self, kind: HintKind) -> bool {
        self.seen.insert(kind)
    }
}

/// `hints.json`'s on-disk shape — see [`PortalDto`] for why it is its own private type.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct HintsDto {
    seen: Vec<String>,
}

/// The Portal sidecar's path inside a data dir.
#[must_use]
pub fn portal_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(PORTAL_FILE_NAME)
}

/// The hints sidecar's path inside a data dir.
#[must_use]
pub fn hints_path_in(data_dir: &Path) -> PathBuf {
    data_dir.join(HINTS_FILE_NAME)
}

/// Reads whatever `path` remembers about the Portal.
///
/// # Errors
///
/// [`SidecarError`] when the file exists and could not be read or parsed. A missing file is
/// [`Portal::default`] and no error — the ordinary state of a user who has never run
/// `gentle portal`.
pub fn load_portal(path: &Path) -> Result<Portal, SidecarError> {
    let Some(content) = read_optional(path)? else {
        return Ok(Portal::default());
    };
    let dto: PortalDto =
        serde_json::from_str(&content).map_err(|source| SidecarError::Unparseable {
            path: path.to_owned(),
            expected: "a JSON object with an optional numeric `pane` field",
            source,
        })?;
    // A witness this file does not carry — an older build's sidecar, one write before this
    // build's first, or a `portal_tty`/`portal_cwd` neither present — is `None`, precisely the shape
    // downstream validation already treats as "no Portal" (FIX 3's `Portal::witness` docs).
    let witness = if dto.portal_tty.is_some() || dto.portal_cwd.is_some() {
        Some(PortalWitness {
            tty: dto.portal_tty.map(TtyName::new),
            cwd: dto.portal_cwd.map(std::path::PathBuf::from),
        })
    } else {
        None
    };
    // `dto`'s old `shadowrealm` key, if the file still carries one from before `ADR-0009`'s
    // 2026-08-10 addendum, is ignored here rather than read into anything — nothing about the
    // Shadowrealm is remembered any more (this module's own doc comment: not a one-way door).
    Ok(Portal {
        pane: dto.pane.map(PaneId::new),
        witness,
    })
}

/// Writes what agentlemancer now remembers about the Portal, replacing whatever was there.
///
/// # Errors
///
/// [`SidecarError::Io`] when the file could not be written. The caller must surface it: a user
/// whose `gentle portal` did not stick has to learn that now, not one rotation later.
pub fn save_portal(path: &Path, portal: &Portal) -> Result<(), SidecarError> {
    let dto = PortalDto {
        pane: portal.pane.map(PaneId::as_u64),
        portal_tty: portal
            .witness
            .as_ref()
            .and_then(|witness| witness.tty.as_ref())
            .map(|tty| tty.as_str().to_owned()),
        portal_cwd: portal
            .witness
            .as_ref()
            .and_then(|witness| witness.cwd.as_ref())
            .and_then(|cwd| cwd.to_str())
            .map(str::to_owned),
    };
    // Serializing this DTO cannot fail; the `Result` is mapped rather than unwrapped anyway,
    // because `serde_json`'s signature is the contract, not our reading of it.
    let body = serde_json::to_string_pretty(&dto).map_err(|source| SidecarError::Unparseable {
        path: path.to_owned(),
        expected: "a serializable Portal record",
        source,
    })?;
    write_all(path, &body)
}

/// Reads which refusal hints have already been shown.
///
/// # Errors
///
/// [`SidecarError`] when the file exists and could not be read or parsed. A missing file is
/// [`Hints::default`] — every hint is unseen, which is the correct answer for a fresh install
/// and the harmless answer after `gentle hints reset`.
pub fn load_hints(path: &Path) -> Result<Hints, SidecarError> {
    let Some(content) = read_optional(path)? else {
        return Ok(Hints::default());
    };
    let dto: HintsDto =
        serde_json::from_str(&content).map_err(|source| SidecarError::Unparseable {
            path: path.to_owned(),
            expected: "a JSON object with a `seen` array of refusal-kind names",
            source,
        })?;
    // An entry this build does not recognize — an older or newer build's spelling — is dropped
    // here rather than kept as an opaque string: this file is not a one-way door
    // (`Hints`'s own doc), so losing an unrecognized kind costs one hint re-shown, never data
    // this build could have acted on.
    Ok(Hints {
        seen: dto
            .seen
            .iter()
            .filter_map(|key| HintKind::from_wire_key(key))
            .collect(),
    })
}

/// Writes which refusal hints have been shown.
///
/// # Errors
///
/// [`SidecarError::Io`] when the file could not be written.
pub fn save_hints(path: &Path, hints: &Hints) -> Result<(), SidecarError> {
    // Sorted by `wire_key` explicitly (review finding L-e), not left to `hints.seen`'s own
    // iteration order: `Hints::seen` is a
    // `BTreeSet<HintKind>`, and `HintKind`'s derived `Ord` follows the enum's *declaration*
    // order, not the alphabetical order its `wire_key` strings happen to read in — a distinction
    // invisible before `M2` gave hint keys a type, when `seen` was a `BTreeSet<String>` and the
    // two orders were the same order by construction. The on-disk bytes must not silently follow
    // that refactor: this file predates it, and re-sorting the wire keys here is what keeps a
    // byte-diff of `hints.json` boring across the change.
    let mut seen: Vec<String> = hints
        .seen
        .iter()
        .map(|kind| kind.wire_key().to_owned())
        .collect();
    seen.sort_unstable();
    let dto = HintsDto { seen };
    let body = serde_json::to_string_pretty(&dto).map_err(|source| SidecarError::Unparseable {
        path: path.to_owned(),
        expected: "a serializable hints record",
        source,
    })?;
    write_all(path, &body)
}

/// Forgets every hint, so each kind of refusal explains itself in full once more — the whole of
/// `agentlemancer hints reset`.
///
/// Deletes the file rather than writing an empty one: absence *is* the fresh-install state, and
/// the two must not be two different things. Deleting a file that is not there is success, so
/// the command is idempotent.
///
/// # Errors
///
/// [`SidecarError::Io`] when the file exists and could not be removed.
pub fn reset_hints(path: &Path) -> Result<(), SidecarError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SidecarError::Io {
            path: path.to_owned(),
            verb: "removed",
            source,
        }),
    }
}

/// A file's contents, or `None` when it is not there.
fn read_optional(path: &Path) -> Result<Option<String>, SidecarError> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(SidecarError::Io {
            path: path.to_owned(),
            verb: "read",
            source,
        }),
    }
}

/// `O_NOFOLLOW` as each platform's own `fcntl.h` spells it (the arm and arm64 Linux ABIs differ
/// from the generic one). A platform not listed asks for no flag rather than a value borrowed
/// from another kernel.
#[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
const O_NOFOLLOW: i32 = 0o100_000;
#[cfg(all(
    target_os = "linux",
    not(any(target_arch = "aarch64", target_arch = "arm"))
))]
const O_NOFOLLOW: i32 = 0o400_000;
#[cfg(target_os = "macos")]
const O_NOFOLLOW: i32 = 0x0100;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
const O_NOFOLLOW: i32 = 0;

/// Replaces a file's contents: created `0600`, never through a symlink (the module docs'
/// "Failure honesty").
fn write_all(path: &Path, body: &str) -> Result<(), SidecarError> {
    use io::Write as _;

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600).custom_flags(O_NOFOLLOW);
    }
    options
        .open(path)
        .and_then(|mut file| file.write_all(body.as_bytes()))
        .map_err(|source| SidecarError::Io {
            path: path.to_owned(),
            verb: "written",
            source,
        })
}

impl fmt::Display for Portal {
    /// The *value* of `doctor`'s "portal:" row — what is remembered, or that nothing is.
    /// Deliberately does not repeat its own label: the caller writes that.
    ///
    /// **Amended `ADR-0009` (2026-08-10 addendum).** This used to also report the remembered
    /// Shadowrealm tab. Nothing is remembered about the Shadowrealm any more — `doctor`'s realm row
    /// reports it separately, from this tick's own observation — so this is the Portal alone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.pane {
            None => write!(f, "none designated"),
            Some(pane) => write!(f, "pane {}", pane.as_u64()),
        }
    }
}

/// The stable identity of a *kind* of refusal — the key the hints sidecar remembers.
///
/// One variant per [`RefusalReason`] variant, replacing the `&'static str` this used to be (review
/// finding M2): [`refusal_kind`]'s own exhaustive match is
/// what proves every `RefusalReason` is given a key at all, but with a bare string the *required
/// distinctness* of those keys rested entirely on a hand-maintained list
/// (`run`'s `tests::every_reason`) a new arm could be added and omitted from without either failing to
/// compile — copy-pasting a neighbouring arm's string by mistake would then compile, escape the
/// list, and pass the distinctness test by never being checked at all. An enum key cannot repeat
/// itself that way: `refusal_kind`'s match either names a fresh variant (which cannot collide,
/// being a distinct tag) or reuses an existing one *visibly*, in the diff, rather than by a string
/// literal indistinguishable from a fresh one at a glance.
///
/// Coarse on purpose: the hint teaches a **rule**, and "you cannot Jump to a Dead Card" is one
/// lesson whether it is the third Card or the thirtieth.
///
/// `hints.json` keeps the exact strings this enum's variants replace — see
/// [`Self::wire_key`]/[`Self::from_wire_key`] — so the file's own bytes are unaffected by this
/// being a type now rather than the strings themselves; only the in-memory representation
/// changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HintKind {
    UnknownCard,
    NotDead,
    CardIsDead,
    PaneNotVerified,
    /// Its own key, therefore its own hint budget (ADR-0006): the defect it closes was a
    /// detached Session shaking silently forever because `PaneNotVerified`'s budget had
    /// already been spent teaching a different lesson.
    Detached,
    /// Its own key for the same reason `Detached` has one: it is the only refusal whose whole
    /// content is "wait", and spending another lesson's budget on it would leave the one
    /// refusal a user meets *while already confused* saying nothing at all.
    JustSpawned,
    /// Its own key beside `JustSpawned`, not sharing it: "the pane is coming, wait" and
    /// "agentlemancer already resumed this one" are two lessons, and a shared budget would spend
    /// one of them teaching the other.
    CallJustSpawned,
    /// Its own key for `Detached`'s reason: it is the refusal a user meets at the exact moment
    /// the sidebar has stopped making sense to them, and it must never arrive already spent.
    Contested,
    JumpIntoShadowrealm,
    NothingToCall,
    CallPaneNotVerified,
    NothingToSlay,
    NoAttributableProcess,
    FolderUnavailable,
    ResurrectionFolderGone,
    AlreadyRaised,
    BlankAlias,
    UnknownCrypt,
    /// Its own key: a fold, of any kind, already in the state you asked for (Rule F).
    FoldUnchanged,
    /// Its own key beside `FoldUnchanged`: "there is nothing to fold" and "it is already folded"
    /// are two lessons, and a shared budget would teach one in place of the other.
    NothingFolded,
    /// A worktree whose path `state.json` cannot spell (Arc 18 design R8).
    FoldUnsavable,
    NotRaised,
    /// A cast aimed at a pane this tick did not observe (`ADR-0017`).
    TargetUnobserved,
    /// `u` with nothing valid to restore (`ADR-0020`, D3).
    NothingToUndo,
    /// A project already added (`ADR-0031`).
    AlreadyAdded,
    /// A project already hidden.
    AlreadyHidden,
    /// A project that is not hidden.
    NotHidden,
    /// `(no folder)` cannot be hidden.
    CannotHideNoFolder,
    /// A worktree row gone since the choice was made.
    UnknownChamber,
    /// A place gone since the choice was made.
    PlaceGone,
    /// A Summon landing beside a place that was parked since the choice was made (`ADR-0044`).
    PlaceParked,
    /// No shell at a worktree whose folder is not known present.
    ChamberFolderUnavailable,
    /// `z` outside `WezTerm` (`ADR-0033`).
    NotInsideWezterm,
    /// `z` while the latest tick does not list agentlemancer's own pane.
    OwnPaneUnobserved,
    /// `z` read from a tick too old to trust (R30).
    OwnPaneStale,
    /// A re-planned `Intent::ArchiveWorktree` found the chamber no longer what it was offered
    /// as (`ADR-0020`, D6, D10).
    ArchiveRefused,
    /// Not a `RefusalReason` at all — `run::portal_mode_mismatch_decision`'s own key, for the
    /// standing "Portal designated, `arrivals.mode` still append-right" notice. Shares this
    /// sidecar's bookkeeping rather than a second once-per-kind store (`hint_decision`'s own
    /// doc), which is why this type's variant set is "one per persisted kind", not "one per
    /// `RefusalReason`" — the two happen to coincide for the other 25.
    PortalAppendRightMismatch,
}

impl HintKind {
    /// Every variant, for `hints.json`'s reader ([`Self::from_wire_key`]) and any exhaustive test
    /// over the whole set.
    pub(crate) const ALL: [Self; 37] = [
        Self::UnknownCard,
        Self::NotDead,
        Self::CardIsDead,
        Self::PaneNotVerified,
        Self::Detached,
        Self::JustSpawned,
        Self::CallJustSpawned,
        Self::Contested,
        Self::JumpIntoShadowrealm,
        Self::NothingToCall,
        Self::CallPaneNotVerified,
        Self::NothingToSlay,
        Self::NoAttributableProcess,
        Self::FolderUnavailable,
        Self::ResurrectionFolderGone,
        Self::AlreadyRaised,
        Self::BlankAlias,
        Self::UnknownCrypt,
        Self::FoldUnchanged,
        Self::NothingFolded,
        Self::FoldUnsavable,
        Self::NotRaised,
        Self::TargetUnobserved,
        Self::NothingToUndo,
        Self::ArchiveRefused,
        Self::PortalAppendRightMismatch,
        Self::AlreadyAdded,
        Self::AlreadyHidden,
        Self::NotHidden,
        Self::CannotHideNoFolder,
        Self::UnknownChamber,
        Self::PlaceGone,
        Self::PlaceParked,
        Self::ChamberFolderUnavailable,
        Self::NotInsideWezterm,
        Self::OwnPaneUnobserved,
        Self::OwnPaneStale,
    ];

    /// The exact spelling `hints.json` has always used for this kind — unchanged by this type
    /// existing, and kept stable so a byte-diff of `hints.json` stays boring and every existing
    /// file keeps meaning what it meant.
    pub(crate) const fn wire_key(self) -> &'static str {
        match self {
            Self::UnknownCard => "UnknownCard",
            Self::NotDead => "NotDead",
            Self::CardIsDead => "CardIsDead",
            Self::PaneNotVerified => "PaneNotVerified",
            Self::Detached => "Detached",
            Self::JustSpawned => "JustSpawned",
            Self::CallJustSpawned => "CallJustSpawned",
            Self::Contested => "Contested",
            Self::JumpIntoShadowrealm => "JumpIntoShadowrealm",
            Self::NothingToCall => "NothingToCall",
            Self::CallPaneNotVerified => "CallPaneNotVerified",
            Self::NothingToSlay => "NothingToSlay",
            Self::NoAttributableProcess => "NoAttributableProcess",
            Self::FolderUnavailable => "FolderUnavailable",
            Self::ResurrectionFolderGone => "ResurrectionFolderGone",
            Self::AlreadyRaised => "AlreadyRaised",
            Self::BlankAlias => "BlankAlias",
            Self::UnknownCrypt => "UnknownCrypt",
            Self::FoldUnchanged => "FoldUnchanged",
            Self::NothingFolded => "NothingFolded",
            Self::FoldUnsavable => "FoldUnsavable",
            Self::NotRaised => "NotRaised",
            Self::TargetUnobserved => "TargetUnobserved",
            Self::NothingToUndo => "NothingToUndo",
            Self::ArchiveRefused => "ArchiveRefused",
            Self::PortalAppendRightMismatch => "PortalAppendRightMismatch",
            Self::AlreadyAdded => "AlreadyAdded",
            Self::AlreadyHidden => "AlreadyHidden",
            Self::NotHidden => "NotHidden",
            Self::CannotHideNoFolder => "CannotHideNoFolder",
            Self::UnknownChamber => "UnknownChamber",
            Self::PlaceGone => "PlaceGone",
            Self::PlaceParked => "PlaceParked",
            Self::ChamberFolderUnavailable => "ChamberFolderUnavailable",
            Self::NotInsideWezterm => "NotInsideWezterm",
            Self::OwnPaneUnobserved => "OwnPaneUnobserved",
            Self::OwnPaneStale => "OwnPaneStale",
        }
    }

    /// The kind `hints.json`'s `seen` array named this string, or `None` for a spelling this
    /// build does not recognize — a kind a future or past build emitted, sitting in the file
    /// unread, exactly as harmless as an unrecognized entry always was here (`crate::sidecar`'s
    /// own doc: this file is not a one-way door, so nothing is lost by ignoring it).
    #[must_use]
    pub(crate) fn from_wire_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.wire_key() == key)
    }
}

/// [`RefusalReason`] → [`HintKind`], total and exhaustive: a new refusal must be given a key
/// here before it compiles.
pub(crate) const fn refusal_kind(reason: &RefusalReason) -> HintKind {
    match reason {
        RefusalReason::UnknownCard { .. } => HintKind::UnknownCard,
        RefusalReason::NotDead { .. } => HintKind::NotDead,
        RefusalReason::CardIsDead { .. } => HintKind::CardIsDead,
        RefusalReason::PaneNotVerified { .. } => HintKind::PaneNotVerified,
        RefusalReason::Detached { .. } => HintKind::Detached,
        RefusalReason::JustSpawned { .. } => HintKind::JustSpawned,
        RefusalReason::CallJustSpawned { .. } => HintKind::CallJustSpawned,
        RefusalReason::Contested { .. } => HintKind::Contested,
        RefusalReason::JumpIntoShadowrealm { .. } => HintKind::JumpIntoShadowrealm,
        RefusalReason::NothingToCall { .. } => HintKind::NothingToCall,
        RefusalReason::CallPaneNotVerified { .. } => HintKind::CallPaneNotVerified,
        RefusalReason::NothingToSlay { .. } => HintKind::NothingToSlay,
        RefusalReason::NoAttributableProcess { .. } => HintKind::NoAttributableProcess,
        RefusalReason::FolderUnavailable { .. } => HintKind::FolderUnavailable,
        RefusalReason::ResurrectionFolderGone { .. } => HintKind::ResurrectionFolderGone,
        RefusalReason::AlreadyRaised { .. } => HintKind::AlreadyRaised,
        RefusalReason::BlankAlias { .. } => HintKind::BlankAlias,
        RefusalReason::UnknownCrypt { .. } => HintKind::UnknownCrypt,
        RefusalReason::FoldUnchanged { .. } => HintKind::FoldUnchanged,
        RefusalReason::NothingFolded { .. } => HintKind::NothingFolded,
        RefusalReason::FoldUnsavable { .. } => HintKind::FoldUnsavable,
        RefusalReason::NotRaised { .. } => HintKind::NotRaised,
        RefusalReason::TargetUnobserved { .. } => HintKind::TargetUnobserved,
        RefusalReason::NothingToUndo => HintKind::NothingToUndo,
        // One key for every worktree-removal refusal, the offer's and `d`'s alike (`ADR-0043`):
        // a new key would be a new `hints.json` spelling, and this slice changes no data-dir file.
        RefusalReason::ArchiveRefused(_)
        | RefusalReason::RemovalRefused(_)
        | RefusalReason::SweepNothingChecked => HintKind::ArchiveRefused,
        RefusalReason::AlreadyAdded { .. } => HintKind::AlreadyAdded,
        RefusalReason::AlreadyHidden { .. } => HintKind::AlreadyHidden,
        RefusalReason::NotHidden { .. } => HintKind::NotHidden,
        RefusalReason::CannotHideNoFolder => HintKind::CannotHideNoFolder,
        RefusalReason::UnknownChamber { .. } => HintKind::UnknownChamber,
        RefusalReason::PlaceGone { .. } => HintKind::PlaceGone,
        RefusalReason::PlaceParked { .. } => HintKind::PlaceParked,
        RefusalReason::ChamberFolderUnavailable { .. } => HintKind::ChamberFolderUnavailable,
        RefusalReason::NotInsideWezterm => HintKind::NotInsideWezterm,
        RefusalReason::OwnPaneUnobserved { .. } => HintKind::OwnPaneUnobserved,
        RefusalReason::OwnPaneStale { .. } => HintKind::OwnPaneStale,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        HintKind, Hints, Portal, PortalWitness, hints_path_in, load_hints, load_portal,
        portal_path_in, reset_hints, save_hints, save_portal,
    };
    use agentlemancer_core::domain::{PaneId, TabId};
    use agentlemancer_core::ports::{PaneObservation, TtyName};
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    #[test]
    fn a_missing_portal_file_remembers_nothing_and_is_not_an_error() {
        let dir = temp();
        match load_portal(&portal_path_in(dir.path())) {
            Ok(portal) => assert_eq!(portal, Portal::default()),
            Err(error) => panic!("a missing sidecar must not be an error, got {error}"),
        }
    }

    #[test]
    fn a_portal_round_trips_through_the_file() {
        let dir = temp();
        let path = portal_path_in(dir.path());
        let portal = Portal {
            pane: Some(PaneId::new(12)),
            witness: None,
        };

        if let Err(error) = save_portal(&path, &portal) {
            panic!("writing into a temp dir must succeed, got {error}");
        }
        match load_portal(&path) {
            Ok(read) => assert_eq!(read, portal),
            Err(error) => panic!("what was written must read back, got {error}"),
        }
    }

    /// The module docs: a sidecar a write creates is `0600`, and a symlink planted in its place
    /// fails the write with the link's target untouched.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_written_sidecar_is_private_and_a_planted_symlink_is_not_followed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = temp();
        let portal = Portal {
            pane: Some(PaneId::new(12)),
            witness: None,
        };
        let path = portal_path_in(dir.path());
        assert!(save_portal(&path, &portal).is_ok());
        let mode = std::fs::metadata(&path).map(|meta| meta.permissions().mode() & 0o777);
        assert_eq!(mode.ok(), Some(0o600));

        let target = dir.path().join("operator-file");
        assert!(std::fs::write(&target, b"keep").is_ok());
        let hints = hints_path_in(dir.path());
        assert!(std::os::unix::fs::symlink(&target, &hints).is_ok());
        assert!(save_hints(&hints, &Hints::default()).is_err());
        assert_eq!(std::fs::read(&target).ok(), Some(b"keep".to_vec()));
    }

    #[test]
    fn an_old_files_shadowrealm_key_is_ignored_on_read_and_never_written_again() {
        // `ADR-0009`'s 2026-08-10 addendum: this sidecar is explicitly not a one-way door (this
        // module's own doc comment). A file written by a build before this one may still carry a
        // `shadowrealm` key; it must be ignored, not migrated, and never reappear on the next
        // write.
        let dir = temp();
        let path = portal_path_in(dir.path());
        if let Err(error) = std::fs::write(&path, r#"{"pane": 3, "shadowrealm": 9}"#) {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        match load_portal(&path) {
            Ok(read) => assert_eq!(
                read,
                Portal {
                    pane: Some(PaneId::new(3)),
                    witness: None,
                },
                "the old field is simply ignored"
            ),
            Err(error) => panic!("an old file's extra field must not be an error, got {error}"),
        }

        if let Err(error) = save_portal(&path, &load_portal(&path).unwrap_or_default()) {
            panic!("writing must succeed, got {error}");
        }
        match std::fs::read_to_string(&path) {
            Ok(content) => assert!(
                !content.contains("shadowrealm"),
                "the field must never be written again: {content}"
            ),
            Err(error) => panic!("reading the file back must succeed, got {error:?}"),
        }
    }

    #[test]
    fn an_unparseable_portal_file_is_an_error_naming_the_path() {
        let dir = temp();
        let path = portal_path_in(dir.path());
        if let Err(error) = std::fs::write(&path, "not json at all") {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        match load_portal(&path) {
            Ok(portal) => panic!("junk must not read as a remembered Portal, got {portal:?}"),
            Err(error) => {
                let message = error.to_string();
                assert!(message.contains(&path.display().to_string()), "{message}");
                assert!(message.contains("nothing is remembered"), "{message}");
            }
        }
    }

    #[test]
    fn hints_remember_a_kind_once_and_report_whether_that_changed_anything() {
        let mut hints = Hints::default();
        assert!(!hints.has_seen(HintKind::CardIsDead));
        assert!(
            hints.mark_seen(HintKind::CardIsDead),
            "the first mark changes it"
        );
        assert!(hints.has_seen(HintKind::CardIsDead));
        assert!(
            !hints.mark_seen(HintKind::CardIsDead),
            "marking it again changes nothing, so nothing needs writing"
        );
        assert!(
            !hints.has_seen(HintKind::NothingToCall),
            "each kind is learned on its own"
        );
    }

    #[test]
    fn hints_round_trip_and_reset_takes_them_back_to_a_fresh_install() {
        let dir = temp();
        let path = hints_path_in(dir.path());
        let mut hints = Hints::default();
        hints.mark_seen(HintKind::CardIsDead);
        hints.mark_seen(HintKind::NothingToCall);

        if let Err(error) = save_hints(&path, &hints) {
            panic!("writing must succeed, got {error}");
        }
        match load_hints(&path) {
            Ok(read) => assert_eq!(read, hints),
            Err(error) => panic!("what was written must read back, got {error}"),
        }

        if let Err(error) = reset_hints(&path) {
            panic!("reset must succeed, got {error}");
        }
        match load_hints(&path) {
            Ok(read) => assert_eq!(
                read,
                Hints::default(),
                "after a reset every hint explains itself in full again"
            ),
            Err(error) => panic!("a removed sidecar must read as the default, got {error}"),
        }
    }

    #[test]
    fn resetting_hints_that_were_never_written_is_still_success() {
        let dir = temp();
        if let Err(error) = reset_hints(&hints_path_in(dir.path())) {
            panic!("reset must be idempotent, got {error}");
        }
    }

    #[test]
    fn a_portal_describes_itself_without_inventing_what_it_does_not_have() {
        // Renders as the *value* of a "portal:" row, never repeating its own label.
        // `ADR-0009`'s 2026-08-10 addendum: this Portal no longer says anything about the
        // Shadowrealm — `doctor`'s realm row reports that separately, from observation.
        assert_eq!(Portal::default().to_string(), "none designated");
        assert_eq!(
            Portal {
                pane: Some(PaneId::new(2)),
                witness: None,
            }
            .to_string(),
            "pane 2"
        );
    }

    #[test]
    fn a_witness_round_trips_through_the_file() {
        // FIX 3: `portal_tty`/`portal_cwd` on the wire, `PortalWitness` in memory.
        let dir = temp();
        let path = portal_path_in(dir.path());
        let portal = Portal {
            pane: Some(PaneId::new(12)),
            witness: Some(PortalWitness {
                tty: Some(TtyName::new("ttys004".to_owned())),
                cwd: Some(std::path::PathBuf::from("/work/agentlemancer")),
            }),
        };

        if let Err(error) = save_portal(&path, &portal) {
            panic!("writing into a temp dir must succeed, got {error}");
        }
        match load_portal(&path) {
            Ok(read) => assert_eq!(read, portal),
            Err(error) => panic!("what was written must read back, got {error}"),
        }
    }

    #[test]
    fn a_sidecar_with_no_witness_fields_reads_as_no_witness_at_all() {
        // The old-format / never-witnessed shape FIX 3's docs name explicitly: `pane` present,
        // `witness` absent — treated identically to a corrupt file by downstream validation.
        let dir = temp();
        let path = portal_path_in(dir.path());
        if let Err(error) = std::fs::write(&path, r#"{"pane": 5}"#) {
            panic!("writing the fixture must succeed, got {error:?}");
        }

        match load_portal(&path) {
            Ok(read) => {
                assert_eq!(read.pane, Some(PaneId::new(5)));
                assert_eq!(read.witness, None);
            }
            Err(error) => panic!("a Portal with no witness is still valid JSON, got {error}"),
        }
    }

    #[test]
    fn a_witness_matches_on_tty_even_when_cwd_disagrees() {
        // tty is the primary signal (a pane can `cd` without becoming a different pane).
        let witness = PortalWitness {
            tty: Some(TtyName::new("ttys004".to_owned())),
            cwd: Some(std::path::PathBuf::from("/work/before")),
        };
        let observations = vec![observation(5, Some("ttys004"), Some("/work/after"))];
        assert!(witness.matches(PaneId::new(5), &observations));
    }

    #[test]
    fn a_witness_disagreeing_on_tty_never_matches_regardless_of_cwd() {
        let witness = PortalWitness {
            tty: Some(TtyName::new("ttys004".to_owned())),
            cwd: Some(std::path::PathBuf::from("/work/agentlemancer")),
        };
        let observations = vec![observation(5, Some("ttys009"), Some("/work/agentlemancer"))];
        assert!(!witness.matches(PaneId::new(5), &observations));
    }

    #[test]
    fn a_witness_falls_back_to_cwd_when_neither_side_has_a_tty() {
        let witness = PortalWitness {
            tty: None,
            cwd: Some(std::path::PathBuf::from("/work/agentlemancer")),
        };
        let same_cwd = vec![observation(5, None, Some("/work/agentlemancer"))];
        assert!(witness.matches(PaneId::new(5), &same_cwd));

        let different_cwd = vec![observation(5, None, Some("/work/elsewhere"))];
        assert!(!witness.matches(PaneId::new(5), &different_cwd));
    }

    #[test]
    fn a_witness_with_neither_signal_matches_on_presence_alone() {
        // The documented weakest link: nothing to compare, so a found pane is accepted.
        let witness = PortalWitness {
            tty: None,
            cwd: None,
        };
        let observations = vec![observation(5, None, None)];
        assert!(witness.matches(PaneId::new(5), &observations));
    }

    #[test]
    fn a_witness_never_matches_a_pane_that_is_simply_not_there() {
        let witness = PortalWitness {
            tty: Some(TtyName::new("ttys004".to_owned())),
            cwd: None,
        };
        assert!(!witness.matches(PaneId::new(5), &[]));
    }

    /// A minimal [`PaneObservation`] naming only what these witness tests compare.
    fn observation(pane: u64, tty: Option<&str>, cwd: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(1),
            window: agentlemancer_core::domain::WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: cwd.map(std::path::PathBuf::from),
            tty: tty.map(|tty| TtyName::new(tty.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }
}
