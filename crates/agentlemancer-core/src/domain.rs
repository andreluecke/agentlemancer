//! The CONTEXT.md vocabulary as types: newtyped ids, `Card`, `CardState`, `Crypt`,
//! `Catalog`, `TrackingState`.
//!
//! Types only — no I/O, no clock, no decisions. Everything here is owned data
//! (`String`/`Vec`/`PathBuf`) so nothing at a seam carries a lifetime, and every identifier
//! is a newtype so the compiler rejects "passed the pane id where the session id goes"
//! (PRINCIPLES.md "Ownership before cleverness", "Types").
//!
//! Deliberately not derived here: `serde`. The two persisted formats — `state.json` and the
//! hook event files — are one-way doors owned by `agentlemancer-store` and `agentlemancer-event-log`,
//! each mapping through its own private versioned DTO. Domain types therefore carry no
//! serialization, so a domain refactor can never change a file format (Reversibility).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::ports::Pid;

/// A Session's own id as minted by its Harness.
///
/// Opaque: never parsed, never interpreted, only compared and passed back to the harness
/// that minted it. Unique only *within* one Harness — two programs may mint the same
/// string, which is why `CardId` qualifies it by harness.
///
/// Ordering is lexicographic over the raw id and carries no domain meaning (not recency, not
/// creation order); it exists so listings can be sorted deterministically and ids can key
/// ordered maps.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionId(String);

impl SessionId {
    /// Wraps a harness-minted session id verbatim.
    ///
    /// No validation and no normalization: whatever the harness wrote is what agentlemancer
    /// carries, because silently rewriting an id would break the round-trip back to that
    /// harness (resume, rename), and rejecting one would lose a real Session.
    ///
    /// Adapters must therefore not reach this constructor with junk: an entry whose id is
    /// empty or could not be parsed becomes a `SkippedSession` with position/expected/found —
    /// an empty `SessionId` is never minted to stand in for an id that was not read
    /// (No Silent Failures).
    #[must_use]
    pub fn new(id: String) -> Self {
        Self(id)
    }

    /// The raw id as the minting harness wrote it — for argv construction and comparison
    /// against that harness's own files.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Renders a Session for prose the user reads — flash text, refusal remedies, confirmation
/// questions: never the raw id.
///
/// **The one rule, applied everywhere a Session used to be named by its bare id**: the Card's
/// own title, quoted, when it has one (`title` trimmed and non-empty); otherwise `"session "`
/// plus [`short_session_id`]. A full session id is routinely a 36-character UUID, which by
/// itself would eat nearly the whole width of the sidebar's 40-column flash line — the defect
/// this function exists to close. Callers drop the word "session" from their own template and
/// splice this in instead, so the two branches ("a name" vs. "session abcd1234…") both read as
/// complete noun phrases.
///
/// `title` is `Card::title` verbatim — the alias if one is set, else the native title, or empty
/// when neither is known (`reconcile`'s own convention: rendering an empty title further is the
/// UI's business, not the core's). There is no third, folder-derived fallback here the way
/// `agentlemancer-ui::theme::display_title` has one: that fallback needs a `Path` and exists to make
/// a Card's own two-line rendering never blank, which is a different problem than shortening a
/// reference inside a sentence.
///
/// **Exempt, deliberately: diagnostic and machine-facing output.** `gentle doctor`, logs, and
/// anything meant to be matched against a harness's own on-disk session id call
/// [`SessionId::as_str`] directly and must keep doing so — shortening or a title substitution
/// there would make the id useless for the very cross-referencing those outputs exist for.
#[must_use]
pub fn session_reference(title: &str, session: &SessionId) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        format!("session {}", short_session_id(session))
    } else {
        format!("\"{trimmed}\"")
    }
}

/// The first 8 characters of `session`'s raw id, plus `…` when the id is longer than that —
/// unchanged when it is not, so a short test id never grows a misleading ellipsis that implies
/// truncation happened when it did not. [`session_reference`]'s fallback, and the only place a
/// session id is shortened rather than shown whole or via a title.
///
/// Counts `char`s (Unicode scalar values), not bytes, so this can never panic or split a
/// multi-byte character even though session ids are, in practice, always ASCII UUIDs — nothing
/// here assumes that.
#[must_use]
pub fn short_session_id(session: &SessionId) -> String {
    let raw = session.as_str();
    let mut short: String = raw.chars().take(8).collect();
    if raw.chars().count() > 8 {
        short.push('…');
    }
    short
}

/// A pane id from `wezterm cli list`.
///
/// An *observed* id and nothing more: it is only known to have existed in the tick that saw
/// it, so it is never an action target. Acting on a pane requires the `VerifiedPane`
/// typestate minted from the current tick (ARCHITECTURE.md "Cross-cutting invariants").
///
/// Ordering is numeric over the mux's own counter; treat it as an identity, not an age.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(u64);

impl PaneId {
    /// Wraps a pane id observed in `wezterm cli` output.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The raw pane id, for building `wezterm cli` arguments at the edge.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// A tab id from `wezterm cli list`. Observed only; carries no ordering meaning beyond
/// the mux's own counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(u64);

impl TabId {
    /// Wraps a tab id observed in `wezterm cli` output.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The raw tab id, for building `wezterm cli` arguments at the edge.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// An OS-window id from `wezterm cli list`. Observed only; relevant because focus
/// across OS windows is best-effort (wezterm#3542).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(u64);

impl WindowId {
    /// Wraps a window id observed in `wezterm cli` output.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The raw window id, for building `wezterm cli` arguments at the edge.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Monotonic per-run tick counter; every observation is stamped with the tick that saw it.
///
/// Scoped to one agentlemancer process: it is never persisted and never compared across runs.
/// Ordering *is* meaningful within a run — a greater `TickId` is strictly later — and equality
/// is what "verified in the current tick" means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TickId(u64);

impl TickId {
    /// A tick number. The shell owns the counter and increments it once per poll; the core
    /// only compares.
    #[must_use]
    pub const fn new(tick: u64) -> Self {
        Self(tick)
    }

    /// The raw counter value — for display and logging, not for arithmetic that implies a
    /// duration (ticks are not a clock; use `Timestamp` for time).
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Wall-clock milliseconds since the Unix epoch, stamped by the shell.
///
/// The core never reads a clock — time is data (ARCHITECTURE.md "Cross-cutting invariants"),
/// so all freshness arithmetic is pure over values handed in. Signed and unvalidated:
/// timestamps read out of other programs' files may predate the epoch or sit in the future,
/// and that is recorded honestly rather than clamped into a plausible value.
///
/// Ordering is chronological.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Timestamp(i64);

impl Timestamp {
    /// Wraps a millisecond wall-clock stamp.
    #[must_use]
    pub const fn new(millis: i64) -> Self {
        Self(millis)
    }

    /// The millisecond stamp of a `SystemTime`, negative before the Unix epoch.
    ///
    /// The one conversion from the standard library's time to domain time; it reads no clock,
    /// the caller hands it a time it already has. Saturating, never wrapping and never
    /// refusing: a time more than `i64::MAX` milliseconds after the epoch yields `i64::MAX`, one
    /// that far before it yields `i64::MIN`. Nothing is clamped into a plausible range: a skewed
    /// clock or another program's odd file time is a real observation, and freshness arithmetic
    /// survives any stamp (`saturating_millis_since`).
    #[must_use]
    pub fn from_system_time(time: std::time::SystemTime) -> Self {
        match time.duration_since(std::time::UNIX_EPOCH) {
            Ok(since) => Self(i64::try_from(since.as_millis()).unwrap_or(i64::MAX)),
            Err(before) => Self(
                i64::try_from(before.duration().as_millis()).map_or(i64::MIN, i64::saturating_neg),
            ),
        }
    }

    /// The raw millisecond stamp. For freshness math use `saturating_millis_since` — raw
    /// subtraction of two unvalidated stamps can overflow.
    #[must_use]
    pub const fn as_millis(self) -> i64 {
        self.0
    }

    /// Milliseconds from `earlier` to `self`, saturating instead of overflowing.
    ///
    /// The required way to do freshness arithmetic in the core: both operands may come from
    /// other programs' files and can be arbitrarily far apart or inverted, so plain
    /// subtraction can overflow `i64` — a panic in debug, a wrong age in release, either way
    /// a lie about state. Saturates to `i64::MIN`/`i64::MAX` instead.
    ///
    /// Negative results are returned as-is and are meaningful: a stamp in the future is a real
    /// observation (clock skew, a file written ahead), not something to clamp to zero. Callers
    /// decide what a negative age means; they must not treat it as fresh by accident.
    #[must_use]
    pub const fn saturating_millis_since(self, earlier: Self) -> i64 {
        self.0.saturating_sub(earlier.0)
    }

    /// This stamp as `YYYY-MM-DD HH:MM UTC`: a fixed calendar, so no clock or time zone is read.
    #[must_use]
    pub fn utc_minute(self) -> String {
        let seconds = self.0.div_euclid(1_000);
        let days = seconds.div_euclid(86_400);
        let of_day = seconds.rem_euclid(86_400);
        let (year, month, day) = crate::calendar::civil_from_days(days);
        format!(
            "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
            of_day / 3_600,
            (of_day % 3_600) / 60
        )
    }

    /// Parses a UTC date-time `YYYY-MM-DDTHH:MM:SS[.fff…]Z` — the shape Claude Code stamps its
    /// transcript records with — into milliseconds, or `None` for anything else (a date its month
    /// does not have, an offset other than `Z`, an empty fraction). Digits past the third of the
    /// fraction are truncated. A fixed calendar, so no clock or time zone is read.
    #[must_use]
    pub fn parse_utc(text: &str) -> Option<Self> {
        fn digits(text: &str, width: usize) -> Option<i64> {
            (text.len() == width && text.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| text.parse().ok())
                .flatten()
        }
        let body = text.strip_suffix('Z')?;
        let (date, time) = body.split_once('T')?;
        let mut date_parts = date.split('-');
        let year = digits(date_parts.next()?, 4)?;
        let month = digits(date_parts.next()?, 2)?;
        let day = digits(date_parts.next()?, 2)?;
        let (clock, fraction) = match time.split_once('.') {
            Some((_, "")) => return None,
            Some(split) => split,
            None => (time, ""),
        };
        let mut clock_parts = clock.split(':');
        let hour = digits(clock_parts.next()?, 2)?;
        let minute = digits(clock_parts.next()?, 2)?;
        let second = digits(clock_parts.next()?, 2)?;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let month_days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => 0,
        };
        let valid = date_parts.next().is_none()
            && clock_parts.next().is_none()
            && (1..=month_days).contains(&day)
            && hour < 24
            && minute < 60
            && second <= 60
            && fraction.bytes().all(|byte| byte.is_ascii_digit());
        if !valid {
            return None;
        }
        let millis_digits = fraction.get(..3.min(fraction.len())).unwrap_or("");
        let millis = format!("{millis_digits:0<3}").parse::<i64>().ok()?;
        let days = crate::calendar::days_from_civil(year, month, day);
        Some(Self::new(
            (((days * 24 + hour) * 60 + minute) * 60 + second) * 1_000 + millis,
        ))
    }
}

/// Identity of a Crypt: the folder that defines it — the repository root when the Session's
/// folder is inside a repository (worktrees included), otherwise the folder itself.
///
/// Path-derived rather than a minted counter so that `reconcile` can recompute the same
/// identity purely, tick after tick and across restarts, without persisting a generator.
///
/// Comparison is `Path`'s: component-wise, so a trailing separator is irrelevant, but nothing
/// is resolved — a relative path, a `..` segment, or a symlinked spelling is a *different*
/// Crypt. Canonicalization is therefore the edge's job (`RepoProbe`), done once, so two
/// spellings of one folder never reach here (Parse, Don't Validate).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CryptId(PathBuf);

impl CryptId {
    /// Wraps the defining folder. The caller is responsible for having resolved a worktree to
    /// its repository root first — this type does no filesystem work.
    #[must_use]
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    /// The defining folder. Not the Crypt's display title: the title is derived once by
    /// `reconcile` and stored on `Crypt`.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// True identity of a **Chamber** — a worktree's own path (`git worktree list`'s entry, or the
/// toplevel `git rev-parse --show-toplevel` resolves a folder to), the main checkout included
/// (`ADR-0031`); a plain-folder project's one row has its folder's path.
///
/// Every seam that must tell two worktrees apart — Rule G's rows, ownership by longest prefix,
/// the archive's linked-worktree map (`plan::PlanFacts::chamber_of`) and the sidebar's rows —
/// compares this typed identity, never the basename a [`WorktreeBadge`] displays (two worktrees
/// may share a basename and are still two rows).
///
/// Comparison is `Path`'s: component-wise, nothing resolved here — the probe (`RepoProbe`)
/// canonicalizes once, so two spellings of one worktree never reach this type with different
/// values (Parse, Don't Validate, mirroring [`CryptId`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChamberId(PathBuf);

impl ChamberId {
    /// Wraps the worktree's own toplevel path. The caller is responsible for having resolved it
    /// first — this type does no filesystem work.
    #[must_use]
    pub fn new(toplevel: PathBuf) -> Self {
        Self(toplevel)
    }

    /// The wrapped toplevel path. Never the chamber's display name — that is
    /// [`WorktreeBadge::worktree`], the basename a user recognizes.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// One **Fold** (CONTEXT.md): what a project, a worktree or a Lineage head hides under it,
/// opened or closed by `space` on its row or a click on its arrow (`ADR-0037` "One fold").
///
/// Three stored polarities, one concept: a Crypt is **collapsed** (`collapsed`), a Chamber is
/// **folded** (`folded_chambers`), a Lineage is **expanded** when open (`lineage_expanded`).
/// [`TrackingState::is_folded`] spells the three once, so no reader has to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Fold {
    /// A project's fold: its worktree rows and agent rows.
    Crypt(CryptId),
    /// A worktree's fold: its agent rows (its glyph block shows them while folded).
    Chamber(ChamberId),
    /// A Lineage head's fold: its Dead ancestors.
    Lineage(CardId),
}

/// A fresh probe of one chamber's `HEAD` — detached, and how many commits no ref holds
/// (`ADR-0020`, D10).
///
/// Owned data, gathered by `agentlemancer_system::repo_probe::RepoProbe::detached_head_facts` and
/// handed to [`crate::plan::archive_safety`] as one more tick fact; nothing here does I/O.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetachedHeadFacts {
    /// How many commits are reachable from `HEAD` and from no branch, tag, or remote — from one
    /// `git rev-list --count HEAD --not --branches --tags --remotes`.
    ///
    /// **One coherent observation, not two.** An earlier shape of this type paired a separate
    /// `detached: bool` with this count, gathered from two sequential `git` reads — a real race
    /// (`HEAD` can move between them, so `detached=false` could pair with a stale positive
    /// count, misreading `ArchiveSafety::Safe`). This single count already answers D10's whole
    /// question on its own: a worktree whose `HEAD` sits on a branch has every one of its
    /// commits reachable via that branch, so the count is structurally `0` there regardless of
    /// whether `HEAD` happens to be detached — "detached-ness" was never the fact D10 needed,
    /// "would removing this worktree lose commits nothing else holds" always was, and this one
    /// `git` invocation answers exactly that in a single round trip.
    pub unreferenced_commits: u64,
}

/// A linked git worktree proven, this tick, safe to remove — the git write that removes a
/// worktree (`ADR-0020`, D6, D9-D11); creation is `WorktreeCreation` (`ADR-0042`).
///
/// Typestate, exactly like [`VerifiedPane`] and [`AttributedProcess`]: both fields are
/// `pub(crate)`, so minting is impossible outside `agentlemancer-core` — no caller can conjure a
/// target from an arbitrary path, and "delete a repository" is not a sentence
/// [`crate::plan::Command::RemoveWorktree`] can write down. Inside the crate, only
/// `plan_archive_worktree`'s Rule Ar mints one, from a [`ChamberId`] this tick's
/// own facts derived — which is itself never mintable for the main checkout (`ADR-0019`'s own
/// rule: the main working tree carries no chamber identity at all) — so a
/// [`WorktreeTarget`] naming the main checkout cannot be constructed by any path, not merely
/// refused by a runtime check (D11).
///
/// Minting outside this crate does not compile:
///
/// ```compile_fail
/// use agentlemancer_core::domain::WorktreeTarget;
/// use std::path::PathBuf;
/// let forged = WorktreeTarget { root: PathBuf::from("/repo"), toplevel: PathBuf::from("/repo/w") };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeTarget {
    /// The repository's main working tree — where `git -C` runs the removal from, since a
    /// worktree cannot remove itself.
    pub(crate) root: PathBuf,
    /// The worktree's own toplevel path — identity, and the path handed to `git worktree
    /// remove`.
    pub(crate) toplevel: PathBuf,
}

impl WorktreeTarget {
    /// Mints a target from a repository root and the worktree's own toplevel path — **`None`
    /// when they are equal**, which is exactly the main checkout's own shape (its repository
    /// root *is* its own toplevel: `git rev-parse --show-toplevel` run from the main working
    /// tree returns the same path `git rev-parse --show-toplevel` returns for the repository
    /// itself) and the only case D6/D11 must refuse to represent at all.
    ///
    /// This is the actual enforcement, not a documentation promise a future caller could get
    /// wrong: `root`/`toplevel` are `pub(crate)`, this is the *only* constructor either side of
    /// the crate boundary has (`Self::for_test` delegates to it), and `Option`'s own type forces
    /// every caller to handle the refusal rather than silently accepting a main-checkout target.
    /// `plan_archive_worktree` (this crate's one production caller) refuses the `Intent` when
    /// this returns `None`, exactly like any other re-derivation mismatch (D6).
    #[must_use]
    pub(crate) fn mint(root: PathBuf, toplevel: PathBuf) -> Option<Self> {
        if root == toplevel {
            return None;
        }
        Some(Self { root, toplevel })
    }

    /// The repository's main working tree, for `git -C`.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The worktree's own toplevel path — what `git worktree remove` names, and the basename
    /// D7's dialog draws.
    #[must_use]
    pub fn toplevel(&self) -> &Path {
        &self.toplevel
    }

    /// Mints a target — **test kit only**, exactly like [`VerifiedPane::for_test`]. Goes through
    /// [`Self::mint`]'s own check, so a test proving the main-checkout shape refuses to mint
    /// exercises the *same* enforcement the production path relies on, not a separate copy of it.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub fn for_test(root: PathBuf, toplevel: PathBuf) -> Option<Self> {
        Self::mint(root, toplevel)
    }
}

/// The supported Harnesses.
///
/// Closed enum: adding one breaks every exhaustive match — by design, that breakage *is* the
/// todo list for supporting it. Not `#[non_exhaustive]`: the set is closed at compile time,
/// never extended by data.
///
/// Variant order is an append-only contract, at the same review bar as `wire_name`: `Ord` is
/// derived from it, so it decides the sort order of every `CardId` and every ordered map keyed
/// by one. A new harness is appended; existing variants are never reordered, or a user's saved
/// ordering silently permutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HarnessKind {
    /// Claude Code.
    ClaudeCode,
    /// opencode.
    Opencode,
    /// omp.
    Omp,
}

impl HarnessKind {
    /// Every Harness, in `Ord`/append order — the compile-time checklist.
    ///
    /// Hand-written, because Rust cannot enumerate an enum's variants and `strum` is not worth a
    /// dependency (Boring Tech First). A
    /// hand-written array can always omit an entry, so what makes this one trustworthy is not
    /// itself: it is `every_harness_kind_variant_is_in_all`'s own exhaustive match, which forces
    /// a new variant to be named here before it compiles. That completeness is what makes it
    /// safe for every reverse parse and every "for every harness" site in this workspace to
    /// *read* `ALL` (`recognize_harness`, `adapter_for`, the Summon lists, `doctor`'s rows, the
    /// proptest generator, …) rather than repeating its own two-element literal. A third harness
    /// added here alone still ships silently everywhere downstream; it must also gain its own
    /// `# Rule`-style arms in [`Self::wire_name`] and every other exhaustive match in this
    /// crate, and *that* is what actually breaks the build.
    pub const ALL: [Self; 3] = [Self::ClaudeCode, Self::Opencode, Self::Omp];

    /// This harness's canonical wire name, `claude-code` or `opencode`.
    ///
    /// ONE-WAY DOOR (Reversibility, ADR-0002): these exact strings are written into the hook
    /// event files and `state.json`, and hooks installed by an older agentlemancer keep emitting
    /// them into every future agentlemancer's data dir. The set is add-only — a new harness adds a
    /// new string; an existing one is never renamed, recased, or reused.
    ///
    /// Owned here, once, so the event log and the store cannot drift into two spellings.
    ///
    /// Exhaustive, no `_` arm: this is the one match a new [`Self::ALL`] entry is required, by
    /// the compiler, to be given an arm in — every other site in this module derives its answer
    /// from this one and from [`Self::ALL`], never from a second hand-written match.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Opencode => "opencode",
            Self::Omp => "omp",
        }
    }

    /// This harness's name as a user reads it — `render`/`notice`/`doctor`'s label, and
    /// deliberately a **separate** function from [`Self::wire_name`] (L9), even though the two
    /// answer identically
    /// today. `wire_name` is a one-way door: picking a spelling is a file-format decision made
    /// once and never revisited. A display label is a UI decision and may want to differ from it
    /// — capitalization, a friendlier word — without that being a `state.json`/event-file
    /// migration. Exhaustive, no `_` arm, so a third Harness must choose *both* words
    /// deliberately rather than the label silently inheriting the wire spelling forever.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Opencode => "opencode",
            Self::Omp => "omp",
        }
    }

    /// This harness's **two-letter short form** — the symbol a Card's line 2 draws, and the
    /// short spelling the Finder's `harness:` facet accepts beside [`Self::wire_name`]
    /// (`ADR-0016`).
    ///
    /// One function rather than two, because a query and a Card must agree: a user who reads
    /// `cc` on a row and types `h:cc` is entitled to find that row. `agentlemancer_ui::theme`'s
    /// `harness_symbol` renders exactly this. Exhaustive, no `_` arm.
    #[must_use]
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "cc",
            Self::Opencode => "oc",
            Self::Omp => "om",
        }
    }

    /// Parses a wire name written by any version of agentlemancer.
    ///
    /// Exact match only — no trimming, no case folding — so a drifted spelling is a visible
    /// `None`, not a silent coercion into the wrong harness. `None` for anything unrecognized,
    /// including a harness a *newer* agentlemancer supports: the caller records that absence
    /// honestly (a skipped entry with position/expected/found), never guesses a harness
    /// (No Silent Failures).
    ///
    /// Derived from [`Self::wire_name`] over [`Self::ALL`] — no independent `match` with its own
    /// `_ => None` arm, so this cannot drift out of step with the forward direction the way a
    /// second hand-written list could.
    #[must_use]
    pub fn from_wire(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|harness| harness.wire_name() == name)
    }
}

/// A Card's identity: strictly 1:1 with its Session, qualified by harness.
///
/// Equality and ordering cover *both* fields, because session ids are only unique per harness:
/// the same `SessionId` under a different `HarnessKind` is a different Card, never a
/// merge. Ordering sorts by harness first, then lexicographically by session id — deterministic,
/// with no domain meaning.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CardId {
    /// The Harness that owns the Session.
    pub harness: HarnessKind,
    /// The Session's own id, as minted by that harness.
    pub session: SessionId,
}

/// Exactly one per Card.
///
/// `Unknown` covers two distinct honest absences: the Session is *verifiably alive* but the
/// available signals are insufficient to say more, **or** liveness itself could not be
/// established (e.g. the owning harness's store was unreadable this tick). Either way it is
/// never a stand-in for "we did not look", and never quietly upgraded into `Busy`, `Waiting`, or
/// `Idle` (prime directive; CONTEXT.md "Card states").
///
/// No ordering is derived: no ranking of these labels is meaningful, and card order comes from
/// `TrackingState`, never from state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardState {
    /// No running process for the Session.
    Dead,
    /// The agent is actively working.
    Busy,
    /// The agent needs a human — a permission prompt or a question. The only
    /// attention-demanding state.
    Waiting,
    /// The agent finished and sits at its prompt.
    Idle,
    /// The agent is verifiably alive, but the available signals are insufficient to tell its
    /// state.
    Unknown,
    /// The agent ended a turn the user has not looked at since — Idle plus *unseen*
    /// (`ADR-0029`). Alive, never a route to `Dead`, and never a stand-in for `Idle` or
    /// `Unknown`: it exists only while a turn-end edge postdates the Session's seen mark. A
    /// completed Jump or a read — a plain left click on one of the Card's rows, or `enter` on it —
    /// clears it to `Idle`; a focused pane clears nothing (`ADR-0041`).
    Done,
}

impl CardState {
    /// Whether the Session has a running process behind it.
    ///
    /// `Unknown` counts as alive: it stands for both "verifiably alive, signals insufficient"
    /// and "liveness itself could not be established" (an unreadable harness store), and burial
    /// confirmation must treat both the same way — a Session we could not rule out as live is
    /// asked about, not assumed dead. This is what burial confirmation keys on — burying a live
    /// (or possibly-live) Card asks first — so the distinction lives here once rather than being
    /// re-derived per call site.
    ///
    /// `Done` counts as alive for exactly the reason `Idle` does: the agent is at its prompt with a
    /// running process behind it, only nobody has looked yet (`ADR-0029`). It is never a route to
    /// `Dead`, so every site that keys on aliveness — burial confirmation, Jump, Call, Slay —
    /// treats the two alike.
    ///
    /// Not a precondition for Jump: Jump needs a *this-tick-verified pane*, i.e.
    /// `Card::pane == Some(_)`. An alive Card whose pane was not seen this tick has nothing to
    /// focus.
    #[must_use]
    pub const fn is_alive(self) -> bool {
        match self {
            Self::Busy | Self::Waiting | Self::Idle | Self::Unknown | Self::Done => true,
            Self::Dead => false,
        }
    }
}

/// Why a Card is in the state it is — the rule that produced it, as data (ADR-0006).
///
/// Produced by `reconcile` in the same match that produces the [`CardState`] beside it, so the
/// two can never describe different decisions. It is a **rendering of a decision already made**
/// and never an input to one: nothing downstream may turn a reason back into a state.
///
/// The point is legibility, not diagnosis: `Unknown` has six distinct causes, and a user who
/// cannot tell "the mux timed out" from "nothing has been heard for thirteen hours" learns to
/// distrust the whole sidebar (Observability Before Optimization — the events were always kept
/// losslessly; what was missing was the derivation saying which rule fired).
///
/// Closed and matched exhaustively: a new rule outcome must be given a phrasing before it
/// compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateReason {
    /// Fresh claims, corroborated where the state required it, agreed. The ordinary reason for
    /// `Busy`, `Waiting`, and `Idle`.
    SignalsAgree,
    /// The Harness's own hook report decided, and a **corroborating** claim that disagreed
    /// with it was ignored rather than counted as a disagreement — Rule S's standing clause
    /// (ADR-0006).
    ///
    /// The state is exactly as certain as [`Self::SignalsAgree`]'s and the Card renders no
    /// distinction, because there is no cell to spare for one and nothing for the user to do.
    /// What it exists for is the *report*: this is the shape of the incident ADR-0006 was
    /// written to diagnose — a `sessions/<pid>.json` still saying `"status":"busy"` minutes
    /// after the hooks reported `Stop` — and `gentle doctor` printing `SignalsAgree` for it would
    /// say the two sources agreed when the whole point is that they did not.
    ReportOutranksCorroboration,
    /// No live-process evidence, and every surface that could have shown some was readable —
    /// `reconcile`'s Rule D. The only reason for `Dead`.
    NoLiveProcess,
    /// No live-process evidence yet, **and agentlemancer itself started a pane for this Session
    /// moments ago** — a fresh `SpawnReceipt` (`ADR-0007`), carrying its age in milliseconds.
    ///
    /// `Unknown`, never `Dead`, and never anything stronger. It is not a guess about the world:
    /// the spawn happened and the mux answered with a pane, so the surface that would show
    /// liveness is a process table nobody has crossed since — CONTEXT.md's second clause for
    /// `Unknown` ("liveness itself could not be established") exactly. It is also not a claim that
    /// the agent is running: a resume that dies on startup reads `Unknown` for
    /// [`SPAWN_RECEIPT_VALIDITY_MILLIS`](crate::reconcile::SPAWN_RECEIPT_VALIDITY_MILLIS) and then
    /// becomes honestly `Dead`, with nothing left behind.
    ///
    /// Yields to every [`Self::ReachDegraded`] reason: a surface that could not be read is the
    /// more actionable explanation for the same `Unknown`, and this reason clears itself anyway.
    ///
    /// The age is the wall-clock distance from the receipt's own stamp to the tick's `now`,
    /// carried as read rather than clamped — [`Self::NoSignal`]'s rule verbatim.
    JustSpawned {
        /// How long ago the spawn succeeded, in milliseconds.
        millis: i64,
    },
    /// The Session is alive and **no state-bearing signal has ever been seen for it**: hooks
    /// have said nothing (no Integration, or none installed when it started) and no adapter
    /// signal carried a recognized activity hint.
    ///
    /// Distinct from [`Self::NoSignal`] on purpose: "we have never heard from this one" and
    /// "we heard, a long time ago" call for different actions from the user, and collapsing
    /// them would hide an uninstalled Integration behind an age.
    NeverSignalled,
    /// The Session is alive and its newest state-bearing signal has fallen outside its window,
    /// or is older than the Session's newest start, carrying that signal's age in milliseconds —
    /// what the sidebar renders as `Unknown · no signal 13h`.
    ///
    /// The age is the wall-clock distance from the signal's own stamp to the tick's `now`, both
    /// as recorded. It may be negative (a stamp from the future, which is a contradiction rather
    /// than freshness — `reconcile`'s Rule F) and is carried as read rather than clamped.
    NoSignal {
        /// The age of the newest state-bearing signal, in milliseconds.
        millis: i64,
    },
    /// The Session's newest readable transition was followed by an event of a kind this build
    /// does not know, so the claim may have been superseded by something it cannot read. A
    /// recognized kind that bears no state never produces this (ADR-0039).
    SupersededByUnreadableEvent,
    /// Two independent sources of equal standing made fresh claims that disagree, or one source
    /// contradicted itself. Never tie-broken (prime directive: never a default).
    SourcesDisagree,
    /// A fresh attention claim that no independent source corroborates. `Waiting` is withheld —
    /// it is the state that summons a human and is never derived from a single stale signal —
    /// and the claim still vetoes `Busy` and `Idle`, which is why this is `Unknown` rather than
    /// whatever the other claims said.
    AttentionUncorroborated,
    /// Liveness itself could not be established, because a surface that would have shown it was
    /// unreadable this tick or its bounded prior sample was not fresh enough to prove an absence.
    /// Absence of evidence is not evidence: this is what keeps a `wezterm cli` timeout or a reused
    /// tty-less listing from becoming a screenful of `Dead` Cards.
    ReachDegraded {
        /// Which surface could not be read.
        surface: DegradedSurface,
    },
    /// Liveness could not be established because the owning Harness was **never asked**:
    /// this tick's snapshot carries no observation for it at all.
    ///
    /// Deliberately *not* [`Self::ReachDegraded`] with
    /// [`DegradedSurface::HarnessStore`], though both yield
    /// `Unknown` for the same Card: "the store could not be read" is a fact about the user's
    /// machine and clears itself, while "the shell registered no adapter for this harness" is a
    /// fact about *agentlemancer's own wiring* and never will. Reporting a wiring defect as a
    /// permissions problem is the comfortable kind of lie the prime directive forbids.
    ///
    /// Unreachable while every supported harness has a registered adapter, which is the case
    /// today. It is a distinct variant rather than a comment because the alternative is a report
    /// that is wrong on exactly the day it matters.
    HarnessNotObserved,
    /// The Card would have read `Unknown`, and this tick **read the pane's own screen** and found
    /// an unanswered permission dialog on it — `reconcile`'s Rule Sc (`ADR-0013`).
    ///
    /// The only reason a screen ever produces, and the only state it may produce: `Waiting`. It
    /// is *corroborating* evidence in `ADR-0006`'s standing, so it may fill a silence and may
    /// never contradict a report — which is why no other state can carry it.
    ///
    /// Rendered `Waiting · screen`, and the word is chosen to be checkable by hand: the user can
    /// look at that pane and see the dialog agentlemancer saw. When the wording of a future Claude Code
    /// dialog stops matching, this reason simply stops appearing and the Card reads `Unknown`
    /// again — the failure direction the whole channel is built to have.
    ScreenCorroborated,
    /// A Claude Code Card read `Busy` from a stale hook report, and this tick's second pass found
    /// the pane's own `✳` idle title (with a fresh screen and a live Claude process) — Rule Tl's
    /// IDLE transform (`ADR-0030`). Only ever beside [`CardState::Idle`], and never Done: a
    /// title-ended turn is not a turn-end edge.
    TitleEndsStaleBusy,
    /// A Claude Code Card read `Waiting` (or that request's lapsed `Unknown`) on an attention
    /// request no hook ever ended, and Claude Code's own transcript and the status file of every
    /// live process of the Session recorded, after the newest hook, that the operator refused it —
    /// `reconcile`'s Rule Tr (`ADR-0040`). Only ever beside [`CardState::Idle`], and never Done: a
    /// refused turn was interrupted, not finished.
    RequestRefused,
}

/// What raised a [`CardState::Waiting`] state (`ADR-0035`, Q1 (a)): a closed set, from
/// recorded facts only — the kind, note and tool of the attention event that raised it, or the
/// screen rule's own `word`. Never a tool name, and never a guess: a Waiting the facts do not
/// explain carries no cause, and the row reads the plain state word.
///
/// Like [`StateReason`], a **rendering of a decision already made**: nothing derives a state
/// from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cause {
    /// A tool asks for permission: Claude's `permission_prompt` notification, opencode's
    /// `permission.asked`, or a screen rule worded `permission`.
    Permission,
    /// A tool call or a plan awaits approval: Claude's `PermissionRequest`, omp's
    /// `tool_approval_requested`.
    Approval,
    /// The agent asked the operator a question: Claude's `PreToolUse(AskUserQuestion)`,
    /// opencode's `question.asked`, omp's `tool_execution_start(ask)`, or a screen rule worded
    /// `question`.
    Question,
    /// A form waits to be filled: Claude's `elicitation_dialog` notification, or a screen rule
    /// worded `form`.
    Form,
    /// A screen rule saw the agent blocked and names nothing more specific (`screen`).
    Screen,
}

impl Cause {
    /// Every cause, in the order `ADR-0035` lists them.
    pub const ALL: [Self; 5] = [
        Self::Permission,
        Self::Approval,
        Self::Question,
        Self::Form,
        Self::Screen,
    ];

    /// The cause's word — what a row's reason column draws, and what a screen rule's `word`
    /// field spells.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Approval => "approval",
            Self::Question => "question",
            Self::Form => "form",
            Self::Screen => "screen",
        }
    }

    /// The cause a screen rule's `word` field names, or `None` for a word outside the set.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cause| cause.word() == word)
    }
}

/// Which surface could not freshly establish liveness, for [`StateReason::ReachDegraded`].
///
/// Exactly the three Rule D consults, named rather than described so a renderer and `gentle doctor`
/// cannot word them differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DegradedSurface {
    /// The owning Harness's own session store — unreadable, or never asked about.
    HarnessStore,
    /// The `WezTerm` mux, so pane occupancy could not be evaluated.
    Mux,
    /// The OS process table, so no named pid or fresh tty-less absence could be confirmed.
    ProcessTable,
}

/// One foreign value prepared for terminal-facing presentation.
///
/// [`Self::from_untrusted`] applies the value policy to one value, not to a buffer that also
/// contains agentlemancer-authored layout. The value policy encodes every character rejected by
/// [`is_title_text`] except tab: tab is legitimate inert structure, while newline is encoded
/// because foreign text cannot supply line structure. This is deliberately distinct from the
/// terminal writer policy, which also preserves agentlemancer-authored newlines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InertText(String);

impl InertText {
    /// Mints presentation text from one untrusted value.
    #[must_use]
    pub fn from_untrusted(value: &str) -> Self {
        let mut inert = String::with_capacity(value.len());
        for ch in value.chars() {
            if !is_title_text(ch) && ch != '\t' {
                let _ = write!(inert, "<U+{:04X}>", u32::from(ch));
            } else {
                inert.push(ch);
            }
        }
        Self(inert)
    }

    /// Returns the presentation text, never the replaced raw value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl PartialEq<&str> for InertText {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for InertText {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

/// The `worktree/branch` badge shown on a Card whose folder is a git worktree.
///
/// Present only for worktrees: a Card sitting in a repository's main working tree carries no
/// badge. Both parts are recorded as read from `git`; neither is inferred from the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeBadge {
    /// Safe presentation of the worktree folder's own name (its last path component).
    pub worktree: InertText,
    /// Safe presentation of the branch checked out in that worktree.
    pub branch: InertText,
}

impl WorktreeBadge {
    /// Mints both git-owned badge values through the value policy.
    #[must_use]
    pub fn from_untrusted(worktree: &str, branch: &str) -> Self {
        Self {
            worktree: InertText::from_untrusted(worktree),
            branch: InertText::from_untrusted(branch),
        }
    }

    /// The badge text, `worktree/branch` — the one place that format is defined, so the
    /// sidebar and the Catalog browser cannot drift apart.
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}/{}", self.worktree.as_str(), self.branch.as_str())
    }
}

/// How a [`VerifiedPane`] was earned this tick — Rule V's own record of which trade minted it.
///
/// `pub(crate)`, mirroring [`VerifiedPane`]'s own typestate discipline: nothing outside this
/// crate reads *how* a pane was verified, only that it was (`pane()`/`tick()`). Inside the
/// crate, Rule P (`attributed_process` in `reconcile`) reads it for exactly one reason: to
/// refuse minting an [`AttributedProcess`] — Slay's join — through a pane whose only
/// corroboration names the Session's *harness*, never the Session itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaneProvenance {
    /// Minted by a fresh link (C-tty, or a lone fresh C-hook), or by C-tty and C-hook — Rule
    /// V's two independent chains — agreeing. Both corroborate the *Session*: a pid the
    /// harness itself named, or two independent chains landing on the same pane.
    Linked,
    /// Minted by Rule V's stale-link revalidation: an expired C-hook claim re-earned by this
    /// tick's attribution of the Session's *harness* — never the Session — to that pane's tty
    /// (`reconcile`'s module doc, "Stale-link revalidation"). Good enough to aim Jump or Call
    /// at (a mis-focus there is visible and undoable); not good enough to found Rule P's own
    /// join, which is why `attributed_process` refuses to mint through it.
    Revalidated,
    /// Minted by Rule G for a **place** of a worktree (`ADR-0031`): a pane observed this tick
    /// whose cwd lies in the worktree. It says nothing about any Session, so Rule P never mints
    /// through it.
    Place,
}

/// A pane proven present in *this* tick's snapshot — the only thing an action may target.
///
/// Typestate (PRINCIPLES.md "States as types where misuse is plausible"): all three fields are
/// `pub(crate)`, so minting is impossible outside `agentlemancer-core` — no caller can conjure a
/// target from a remembered `PaneId`, and the compiler rules out acting on a cached pane
/// (Blast Radius). Inside the crate, only `reconcile` mints one, from the tick's own
/// `PaneObservation`s; the assertion "this pane was in *that* tick's snapshot" is its alone
/// to make.
///
/// A value is valid only for the tick it carries: a `VerifiedPane` from an earlier tick is a
/// stale target and must be discarded, never re-used. Deliberately not `Copy` — keeping one
/// around should take a visible `clone()`, not happen by accident. The residual ~1s TOCTOU
/// window between verification and action is inherent to polling (ADR-0001); a `MuxError`
/// surfaced loudly is the runtime backstop.
///
/// Carries its own `PaneProvenance` — which of Rule V's trades minted it — for Rule P alone.
/// Equality and every public accessor ignore it: outside this crate the pane and the tick are
/// the whole of what a `VerifiedPane` *is*, so two values naming the same pane in the same tick
/// are the same target, however they were earned (`PartialEq` is implemented by hand below for
/// exactly this reason — a field invisible outside the crate must not become visible *through*
/// equality either).
///
/// Minting outside this crate does not compile:
///
/// ```compile_fail
/// use agentlemancer_core::domain::{PaneId, TickId, VerifiedPane};
/// let forged = VerifiedPane { pane: PaneId::new(1), tick: TickId::new(1) };
/// ```
#[derive(Debug, Clone)]
pub struct VerifiedPane {
    /// The pane observed in `tick`.
    pub(crate) pane: PaneId,
    /// The tick that observed it.
    pub(crate) tick: TickId,
    /// Which of Rule V's trades minted this pane — Rule P's own gate, nothing else's.
    pub(crate) provenance: PaneProvenance,
}

impl PartialEq for VerifiedPane {
    /// Pane and tick alone — see the struct doc: `provenance` never participates.
    fn eq(&self, other: &Self) -> bool {
        self.pane == other.pane && self.tick == other.tick
    }
}

impl Eq for VerifiedPane {}

impl VerifiedPane {
    /// The pane to act on — for building the `wezterm cli` invocation at the edge.
    #[must_use]
    pub const fn pane(&self) -> PaneId {
        self.pane
    }

    /// The tick this pane was verified in. Compare against the current tick before acting;
    /// anything older is stale.
    #[must_use]
    pub const fn tick(&self) -> TickId {
        self.tick
    }

    /// Mints a target without any verification — **test kit only**.
    ///
    /// Compiled only under `cfg(test)` or the `fakes` feature, so no production build can reach
    /// it: minting from real observations stays `reconcile`'s monopoly, and the typestate keeps
    /// meaning what it says. It exists because a downstream test that exercises Jump needs a
    /// target it can name, and the alternative — running a whole reconcile pass to obtain one —
    /// makes every action test depend on state derivation.
    ///
    /// A value from here asserts nothing: the pane was never observed and the tick was never
    /// taken. A test that wants the real assertion runs `reconcile`.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(pane: PaneId, tick: TickId) -> Self {
        Self {
            pane,
            tick,
            provenance: PaneProvenance::Linked,
        }
    }
}

/// Where a pane arriving from an action is put in the mux.
///
/// One closed set for every arrival — Call's move, and Resurrect's and Summon's spawn — so the
/// three cannot drift into three different notions of "where". Decided by the key the user
/// pressed (the UI's whole contribution) and carried through `plan` unexamined: `plan` chooses
/// *whether* an action happens, never where the user wanted it.
///
/// Exhaustive matches only: a new placement must be given a mux invocation and a key before it
/// compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Appended at the right edge of the necromancer's own window, full height — the default
    /// for every arrival (ADR-0004).
    ///
    /// "Full height" is the load-bearing half: it is a split of the window's *top level*, not of
    /// whichever pane happens to be focused, so an arrival never subdivides somebody's editor
    /// pane and never depends on what the user was looking at.
    SplitRight,
    /// A new tab in the necromancer's own window.
    NewTab,
    /// A new OS window.
    NewWindow,
    /// **At a pane the user pointed at** — the arrival takes that pane's own spot, and whoever
    /// was there is Banished (`ADR-0017`).
    ///
    /// One-shot Portal semantics: the mux choreography is *exactly* the Portal rotation
    /// ([`Mux::spawn_into_portal`](crate::ports::Mux::spawn_into_portal) /
    /// [`move_pane_into_portal`](crate::ports::Mux::move_pane_into_portal)) aimed at this pane
    /// instead of the designated one. It is **not** a designation: casting at a pane never makes
    /// it the Portal, never writes `portal.json`, and reads no `[arrivals] mode` — a user who
    /// pointed at a pane once asked for one arrival there, not for every future arrival there.
    ///
    /// Carried through `plan` unexamined like every other placement. What `plan` *does* read is
    /// [`PlanFacts::target`](crate::plan::PlanFacts::target), and only for the two facts a
    /// placement cannot carry: whether the pane was observed this tick at all, and — for a
    /// Session whose own folder is gone — the pane's own `cwd`.
    ///
    /// **Whether this pane may be taken is decided before the `Intent` exists**
    /// ([`crate::target::eligibility`]), because it is a fact about a *pane* and every `Intent` is
    /// a decision about a *Card* — the same boundary `KeyOutcome::DesignatePortal` draws
    /// (`ADR-0005`).
    AtPane(PaneId),
}

/// A process proven, in *this* tick's snapshot, to be the Harness of a particular Card,
/// sitting on that Card's own verified pane — the only thing agentlemancer will ever signal.
///
/// The same typestate as [`VerifiedPane`], for a much sharper reason (PRINCIPLES.md prime
/// directive): a `SIGTERM` aimed at a pid that is not the agent it was meant for is the single
/// most harmful thing this harness could do, so "which pid" is not allowed to be a value some
/// caller assembled. All three fields are `pub(crate)`, so nothing outside `agentlemancer-core` can
/// mint one; inside, only `reconcile`'s Rule P does, and Rule P refuses on *any* ambiguity
/// rather than picking a likely-looking process.
///
/// A value is valid only for the tick it carries. Pids are recycled by the OS, so an
/// `AttributedProcess` kept across ticks is not merely stale, it may name somebody else's
/// harness entirely — which is why this is not `Copy` and why the tick travels with it.
///
/// Minting outside this crate does not compile:
///
/// ```compile_fail
/// use agentlemancer_core::domain::{HarnessKind, AttributedProcess, TickId};
/// use agentlemancer_core::ports::Pid;
/// let forged = AttributedProcess {
///     pid: Pid::new(1),
///     tick: TickId::new(1),
///     harness: HarnessKind::ClaudeCode,
/// };
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributedProcess {
    /// The process id the OS reported in `tick`.
    pub(crate) pid: Pid,
    /// The tick that observed it.
    pub(crate) tick: TickId,
    /// The Harness the shell attributed that process to — equal to the owning Card's
    /// harness, by Rule P's construction.
    pub(crate) harness: HarnessKind,
}

impl AttributedProcess {
    /// The process to signal — for building the `kill` invocation at the edge.
    #[must_use]
    pub const fn pid(&self) -> Pid {
        self.pid
    }

    /// The tick this attribution was made in. Anything older is stale, and a stale pid may
    /// belong to an unrelated harness by now.
    #[must_use]
    pub const fn tick(&self) -> TickId {
        self.tick
    }

    /// The Harness this process was attributed to — carried so a report can say *what*
    /// is being ended, and so a mis-wired shell cannot describe it as another harness's.
    #[must_use]
    pub const fn harness(&self) -> HarnessKind {
        self.harness
    }

    /// Mints an attribution without any evidence — **test kit only**.
    ///
    /// Compiled only under `cfg(test)` or the `fakes` feature, exactly like
    /// [`VerifiedPane::for_test`], and asserting exactly as little: the process was never
    /// observed and the attribution was never made. A test that wants the real assertion runs
    /// `reconcile`.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(pid: Pid, tick: TickId, harness: HarnessKind) -> Self {
        Self { pid, tick, harness }
    }
}

/// Where one Card sits in its **Lineage** — the chain of Sessions linked by fork-with-copy
/// (CONTEXT.md "Lineage", "Superseded"; `ADR-0012`).
///
/// Derived every tick from the Harnesses' own files by
/// [`lineage::resolve`](crate::lineage::resolve) and never persisted: a lineage is a fact about
/// files that are re-read each tick, and remembering one would let a transcript the harness has
/// since reaped keep a Card hidden forever.
///
/// `Default` — not superseded, nothing folded — is the ordinary Card and is the honest answer for
/// a harness that has no lineage to speak of at all (opencode: its compaction is strictly in
/// place, so one Session keeps one id forever).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CardLineage {
    /// `true` iff another Session in the Catalog was **proven** to continue this one — the
    /// `superseded` badge.
    ///
    /// A **relation, never a state**, exactly like `shadowrealm`, `detached` and `contested`: a
    /// Superseded Session that is Waiting still reads as Waiting, and a Superseded Session can be
    /// alive at the same moment as its own continuation (two live processes sharing one lineage
    /// prefix was observed directly, 2026-08-11). What it changes is what Resurrect means: resuming
    /// a Superseded Session **forks a new line** rather than rejoining the current one, and the
    /// surface says so before it does it.
    pub superseded: bool,
    /// The ancestors folded behind this Card, nearest first — the rows the sidebar hides until the
    /// user expands them.
    ///
    /// Every entry is a Card of this tick and of **this Card's own Crypt**, is `Dead`, and is
    /// **Superseded**. Three exclusions are deliberate and each is a promise:
    ///
    /// - **A living ancestor is never here.** Hiding a Session that is running would be lying about
    ///   state (prime directive), so it keeps its own full Card, wearing the `superseded` badge,
    ///   and folds in on a later tick — when it is dead and hiding it costs the user nothing.
    /// - **A buried ancestor is never here**, because a buried Session has no Card at all. Bury is
    ///   the user's own choice and outranks folding: what the user put out of sight stays out of
    ///   sight, is not counted, and is found again where every buried Session is found — the
    ///   **Finder**.
    /// - **An ancestor in another Crypt is never here.** A Card never leaves its Crypt, so an
    ///   ancestor whose folder moved keeps its own row rather than being hidden under a header it
    ///   does not belong to.
    ///
    /// Empty is the ordinary case, and it is exactly the condition under which no lineage badge is
    /// shown: the badge counts these rows and nothing else, so it can never claim to be hiding
    /// something that is on screen anyway.
    pub folded: Vec<CardId>,
}

/// Two or more panes this tick found running the *same* Session at once — `reconcile`'s Rule C
/// (CONTEXT.md "Contested"), carried on [`Card::contested`].
///
/// `first` and `second` are required and `rest` holds anything past them, so a value of this type
/// can never claim a cardinality of zero or one (M11) — the fact Rule C exists to state is *more
/// than one*, and this is the shape that makes "exactly one" unrepresentable rather than merely
/// undocumented.
///
/// **Bare [`PaneId`]s, and deliberately not [`VerifiedPane`]s**: nothing may act on these. They
/// exist to be *named in a sentence* so the user can walk to them, in exactly the same spirit as
/// `ports::PortalArrival::portal`. Rule V mints the one pane an action may target, and it mints
/// none for a Card whose evidence points at two.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Contested {
    /// The lowest-numbered contested pane — `reconcile` sorts ascending before minting this, so
    /// the sentence a Card renders reads the same on every tick that observes the same world.
    pub first: PaneId,
    /// The second-lowest contested pane.
    pub second: PaneId,
    /// Every further contested pane past the first two, still ascending. Ordinarily empty — a
    /// Session running in three or more panes at once is ADR-0006's own generalisation of Rule C,
    /// ready-shaped rather than exercised.
    pub rest: Vec<PaneId>,
}

impl Contested {
    /// Every contested pane, `first` then `second` then `rest`, in Rule C's own ascending order —
    /// the one place the three fields are flattened back into a sentence a Card can render or a
    /// refusal can name.
    #[must_use]
    pub fn panes(&self) -> Vec<PaneId> {
        let mut panes = Vec::with_capacity(2 + self.rest.len());
        panes.push(self.first);
        panes.push(self.second);
        panes.extend(self.rest.iter().copied());
        panes
    }
}

/// What the sidebar shows for one Session — the rendered result of one tick, not a stored
/// record: `reconcile` rebuilds every `Card` from observations each tick.
///
/// Owned data throughout, so nothing here borrows from the snapshot it was derived from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// Which Session this Card is (1:1, harness-qualified).
    pub id: CardId,
    /// The Session's state as of the tick that produced this Card.
    pub state: CardState,
    /// Which rule produced [`Self::state`], as data (ADR-0006) — rendered compactly beside the
    /// state on the Card and in full by `gentle doctor`.
    ///
    /// Always consistent with `state` by construction: `reconcile` produces the pair in one
    /// match. A renderer may drop it (it is context, not the claim) but must never contradict it,
    /// and nothing may derive a state back out of it.
    pub reason: StateReason,
    /// What raised [`Self::state`] when it is [`CardState::Waiting`] (`ADR-0035`): `Some` only
    /// while the Card is Waiting by the claim that recorded it — an attention event's cause, or
    /// the screen rule's word. `None` for every other state and for a Waiting no recorded fact
    /// explains.
    pub cause: Option<Cause>,
    /// Present iff the Session's pane was verified in the current tick — the target Jump and
    /// Call act on. `None` is honest absence: no pane was seen this tick, so there is nothing to
    /// focus or to move.
    pub pane: Option<VerifiedPane>,
    /// Present iff exactly one process on this tick's `pane` was attributed to this Card's own
    /// Harness — the only thing Slay will ever signal (`reconcile` Rule P).
    ///
    /// `None` is an honest "the agent's process cannot be identified", covering no pane, an
    /// unreadable process table, a tty with nothing attributed to this harness, and — the case
    /// that matters most — *several* candidates. Slay refuses on `None` rather than choosing:
    /// a wrong `SIGTERM` cannot be undone, and there is no such thing as a likely-enough pid
    /// (prime directive).
    pub agent: Option<AttributedProcess>,
    /// What to display: the user's local alias where one is set, otherwise the harness-native
    /// title as recorded. May be empty when the owning harness stores no title — an honest
    /// absence, never an invented placeholder. Choosing what to render for an empty title is
    /// the UI's business, not the core's.
    pub title: String,
    /// The folder the Session runs in, as recorded by its harness. May no longer exist (a
    /// deleted worktree); existence is checked in the shell, never assumed here.
    pub folder: PathBuf,
    /// Set when `folder` is a git worktree: the Card is badged and folded into the
    /// repository's Crypt.
    pub worktree: Option<WorktreeBadge>,
    /// `true` iff this tick observed the Card's own pane sitting in the **Shadowrealm** —
    /// the hidden `WezTerm` workspace agentlemancer parks a living, banished Session's pane in, out
    /// of sight while it keeps working (CONTEXT.md "Shadowrealm"; `ADR-0009`'s addendum).
    ///
    /// A **badge, never a state**: a Waiting agent in the Shadowrealm is still Waiting, and this
    /// flag says only *where its pane hangs*. It is observed, not remembered — derived purely
    /// from this tick's own pane observations
    /// ([`PaneObservation::workspace`](crate::ports::PaneObservation::workspace) compared against
    /// [`SHADOWREALM_WORKSPACE`](crate::ports::SHADOWREALM_WORKSPACE)) — so a pane whose
    /// workspace this tick's observations disagree about, or a pane the user dragged out by
    /// hand, yields `false` rather than a stale claim.
    pub shadowrealm: bool,
    /// `true` iff this tick found the Session alive through a pid its own harness named, every
    /// process confirming one of those pids has **no controlling terminal**, and no pane was
    /// verified for it — `reconcile`'s Rule Dt (ADR-0006).
    ///
    /// A **badge, never a state**: a detached Session that is Waiting still reads as Waiting.
    /// It says where the Session's process is *not* — in no terminal, so in no pane — which is
    /// why Jump and Call answer
    /// [`RefusalReason::Detached`](crate::plan::RefusalReason::Detached) rather than the
    /// "the next tick may verify it" refusal a pane that merely has not shown up yet earns. No
    /// later tick verifies a pane for a process that has none, and saying otherwise was the
    /// defect this flag exists to close.
    ///
    /// Observed, not remembered: a background run that is later resumed in a real pane simply
    /// stops carrying it.
    pub detached: bool,
    /// The panes this tick observed **more than one running process for this one Session** in —
    /// `reconcile`'s Rule C, the **Contested** badge (CONTEXT.md "Contested"). `None` is the
    /// ordinary case and means exactly "not contested".
    ///
    /// `Option<Contested>` rather than `Vec<PaneId>` (M11): the fact is *more than one*, never
    /// *one*, and a `Vec` can always represent the one-element shape by accident — reachable by
    /// any future edit to Rule C, and meaning a healthy Card would badge Contested and have Jump,
    /// Call **and Slay** all refuse on it, with prose asserting two processes where there is one.
    /// [`Contested`]'s own shape rules that out: `first` and `second` are required, so the
    /// cardinality the doc always claimed is now the one the type can hold.
    ///
    /// A **badge, never a state**, exactly like [`Self::detached`] and [`Self::shadowrealm`]: it
    /// says how many bodies the Session has, not what any of them is doing, so a contested
    /// Session that is Waiting still reads as Waiting. What it changes is which refusal Jump,
    /// Call, and Slay answer with —
    /// [`RefusalReason::Contested`](crate::plan::RefusalReason::Contested), whose prose states
    /// the fact and whose only remedy is the user's own hand. agentlemancer will not choose which
    /// body to end (prime directive: the wrong `SIGTERM` cannot be undone).
    pub contested: Option<Contested>,
    /// Where this Card sits in its **Lineage** — whether something continues it, and which dead
    /// ancestors fold behind it. See [`CardLineage`]; `CardLineage::default()` is the ordinary
    /// Card with no lineage at all.
    pub lineage: CardLineage,
}

/// A Session the Catalog lists that has no Card this tick and is **not** observed Dead
/// (`ADR-0043`): a removal's L21 gate refuses on it. Never drawn; `ADR-0011`'s Bury is untouched.
///
/// Read from Rule L's all-candidate liveness, computed before the tracking filter for the same
/// reason `ADR-0031`'s V8 reads it: Bury decides what is drawn, never what may be deleted under a
/// running process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncardedAgent {
    /// The Session.
    pub id: CardId,
    /// Its folder: the harness listing's, else the hook fold's cwd; empty when neither says.
    pub folder: PathBuf,
    /// The listing's title, empty when none; rendered through [`session_reference`].
    pub title: String,
    /// The tracking record's standing: `Some(Buried)`, `Some(AdoptedBurial)`, or `None` (never
    /// Raised).
    pub standing: Option<Standing>,
    /// Why it counts as living.
    pub reading: UncardedReading,
}

/// Why an un-Carded Session counts as living (`ADR-0043`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UncardedReading {
    /// Rule L found live-process evidence.
    Alive,
    /// No evidence, and Rule D could not call it Dead: the reason it read `Unknown` (an
    /// unreadable harness store, mux or process table, or a fresh spawn receipt).
    Undecided(StateReason),
}

/// A **project** (`ADR-0031`): one collapsible section of the list — a git repository, a plain
/// folder, `~`, or `(no folder)` — observed rather than derived from Cards.
///
/// Invariants: Crypts are in `ADR-0031`'s order (kind, then title case-insensitively, then path);
/// `chambers` are its drawn worktrees in their order; `cards` is every Card of the project in
/// render order (chamber by chamber), and every `CardId` in it appears in exactly one Crypt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crypt {
    /// The defining folder — repository root, or the plain folder when it is not a repository.
    pub id: CryptId,
    /// The display title: the repository (or folder) name, not the full path.
    pub title: String,
    /// What kind of project this is, with the repository's listing state and base.
    pub kind: CryptKind,
    /// The operator hid it; it is drawn only because a living agent is in it (V8).
    pub hidden: bool,
    /// Its drawn worktrees, main checkout first, then newest first.
    pub chambers: Vec<Chamber>,
    /// Every Card of the project, in render order (kept for the Finder's scope).
    pub cards: Vec<CardId>,
}

/// What kind of project a [`Crypt`] is (`ADR-0031` "Which projects exist").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CryptKind {
    /// A git repository (a bare hub included).
    Repository {
        /// Its base branch.
        base: crate::git_facts::GitAnswer<crate::git_facts::BaseBranch>,
        /// Where its listing stands.
        listing: ListingState,
    },
    /// A plain folder outside any repository.
    Folder,
    /// The home folder, `~`.
    Home,
    /// Sessions whose folder was never recorded.
    NoFolder,
}

impl CryptKind {
    /// The kind without its payload, for ordering and for the Finder's hidden-project rows.
    #[must_use]
    pub const fn tag(&self) -> CryptKindTag {
        match self {
            Self::Repository { .. } => CryptKindTag::Repository,
            Self::Folder => CryptKindTag::Folder,
            Self::Home => CryptKindTag::Home,
            Self::NoFolder => CryptKindTag::NoFolder,
        }
    }
}

/// A [`CryptKind`] without payload. Ordered as the list orders projects: git projects first,
/// then plain folders, then `~`, then `(no folder)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CryptKindTag {
    /// A git repository.
    Repository,
    /// A plain folder.
    Folder,
    /// `~`.
    Home,
    /// `(no folder)`.
    NoFolder,
}

/// Where a repository's `git worktree list` stands this tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingState {
    /// This gather's listing succeeded.
    Fresh {
        /// Its sample instant.
        sampled: crate::tick_schedule::ElapsedMillis,
    },
    /// The refresh failed; the last successful listing stands.
    Stale {
        /// That listing's own sample instant.
        last_sampled: crate::tick_schedule::ElapsedMillis,
        /// Why the refresh failed.
        failed: crate::git_facts::GitFailure,
    },
    /// No listing ever succeeded: the header says so, never "no worktrees".
    Never {
        /// Why the latest attempt failed.
        failed: crate::git_facts::GitFailure,
    },
    /// The gather did not list this repository this tick.
    NotAsked,
}

/// Where a worktree row came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListingProvenance {
    /// This gather's listing names it.
    Fresh {
        /// The listing's sample instant.
        sampled: crate::tick_schedule::ElapsedMillis,
    },
    /// The last successful listing names it; this gather's refresh failed.
    Stale {
        /// That listing's own sample instant.
        last_sampled: crate::tick_schedule::ElapsedMillis,
        /// Why the refresh failed.
        failed: crate::git_facts::GitFailure,
    },
    /// No listing names it: a Raised Card's or a live Session's folder resolved to it this tick.
    Resolved,
    /// A plain-folder project's one row.
    PlainFolder,
}

/// Whether a worktree row has a working tree, as its own evidence says (`ADR-0031`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TreeKind {
    /// A folder to work in: every listing entry naming the path says it is not bare, or no entry
    /// names it and a folder resolved to it as a toplevel this tick; a plain folder's row too.
    Working,
    /// A bare hub's own entry (no working tree): every listing entry naming the path says bare.
    Bare,
    /// The listing names the path twice and its entries disagree whether it is bare: nothing
    /// that needs it to be, or not to be, a working tree is decided from it.
    Disputed(crate::git_facts::GitFailure),
}

/// Where a worktree's branch stands against its remotes (`ADR-0032` "pushed / local-only").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    /// No remote holds a branch of the same name.
    LocalOnly {
        /// Its configured upstream, when it has one ("tracks origin/main"); never "pushed".
        tracks: Option<crate::git_facts::RefName>,
    },
    /// Remotes holding a branch of the same name, with ahead/behind as of the last fetch.
    Pushed(Vec<crate::git_facts::PushedRemote>),
    /// A detached `HEAD`: no branch fact.
    Detached,
}

/// A **worktree** row (`ADR-0031`): one `git worktree list` entry (the main checkout included), a
/// worktree a Session's folder resolved to, or a plain folder's single row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chamber {
    /// Its path.
    pub id: ChamberId,
    /// The folder's own name.
    pub title: String,
    /// Its **short name** (`ADR-0035`, Q10): [`Self::title`] with the project's shared worktree
    /// prefix removed, `main` for the main checkout, the title itself for a plain folder's row.
    /// Derived by `reconcile` from the whole listing, never persisted.
    pub short: String,
    /// Its checked-out branch, when known.
    pub branch: Option<crate::git_facts::BranchName>,
    /// The repository's main checkout.
    pub main: bool,
    /// Whether it has a working tree; a bare hub's own entry has none.
    pub tree: TreeKind,
    /// Whether the folder is there.
    pub folder: crate::git_facts::GitAnswer<crate::git_facts::FolderPresence>,
    /// Drawn only because a living agent is in it (a hide glob, or a hidden project).
    pub hidden: bool,
    /// Its creation time (the admin directory's birth time).
    pub created: crate::git_facts::GitAnswer<Timestamp>,
    /// The listed `HEAD` (`None`: a bare entry); a listing fact.
    pub head: crate::git_facts::GitAnswer<Option<crate::git_facts::Oid>>,
    /// git listed it `locked`; a listing fact.
    pub locked: crate::git_facts::GitAnswer<bool>,
    /// git's own `prunable` flag; a listing fact, never "gone".
    pub prunable: crate::git_facts::GitAnswer<bool>,
    /// Where the row came from.
    pub listing: ListingProvenance,
    /// Local-only, pushed, or detached.
    pub location: crate::git_facts::GitAnswer<Location>,
    /// Its branch's configured upstream and whether git reports it gone, independent of
    /// [`Self::location`] (`ADR-0035`): `Known(None)` for a branch without one or a
    /// detached `HEAD`.
    pub upstream: crate::git_facts::GitAnswer<Option<crate::git_facts::Upstream>>,
    /// The fact lane's answers.
    pub facts: crate::git_facts::ChamberFacts,
    /// Its Cards, by displayed title case-insensitively, then by `CardId`.
    pub cards: Vec<CardId>,
    /// The panes observed this tick whose cwd lies in it (longest prefix over the complete
    /// worktree set), in (window, tab, pane) order.
    pub places: Vec<Place>,
}

/// A **place** of a worktree (`ADR-0031`): a pane observed this tick whose cwd lies in it.
/// Never persisted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The pane, minted by `reconcile` from this tick's observation.
    pub pane: VerifiedPane,
    /// Its window.
    pub window: WindowId,
    /// Its tab.
    pub tab: TabId,
    /// Parked in the Shadowrealm: going there is Call, never Jump.
    pub parked: bool,
    /// Its tab's title, as the mux reported it.
    pub tab_title: Option<InertText>,
    /// Its cwd.
    pub cwd: PathBuf,
    /// The Card whose verified pane this is, when one is.
    pub card: Option<CardId>,
}

/// A persisted hidden project, for the Finder (`ADR-0031`): every one is listed, drawn or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenCrypt {
    /// Its identity.
    pub id: CryptId,
    /// The path's last component.
    pub title: String,
    /// What this tick resolved it to; `None` when nothing this tick resolved its path.
    pub kind: Option<CryptKindTag>,
}

/// One Session in the Catalog, as reported by the harness that owns it.
///
/// Program-native facts only: the user's local alias and burial live in `TrackingState`, so a
/// listing is the same whether or not the Session is tracked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListing {
    /// Which Session this is (1:1 with a Card, whether or not one exists yet).
    pub id: CardId,
    /// The title to show: either the harness-native title as the harness stored it, or (per
    /// [`title_is_derived`](Self::title_is_derived)) real text the adapter derived from the
    /// harness's own data. Empty when the harness stores none and nothing could be derived —
    /// never invented.
    pub title: String,
    /// `false`: `title` is the harness-native title, exactly as the Harness stored it.
    /// `true`: `title` was derived by the adapter from the harness's own data (e.g. the first
    /// user prompt, when Claude Code's transcript carries no summary) — real text taken from
    /// the harness's own files, never invented prose, but not what the harness itself calls
    /// this Session.
    pub title_is_derived: bool,
    /// The folder the Session was started in, as recorded by its harness.
    pub folder: PathBuf,
    /// Last activity as the owning harness records it; `None` when that harness exposes no
    /// trustworthy stamp — an honest absence, never a substituted "now" (No Silent Failures).
    pub last_active: Option<Timestamp>,
}

/// A Catalog entry that could not be read, recorded rather than dropped.
///
/// Carries position, expectation, and finding so the report is actionable without ambient
/// context (Errors Are Written for Agents). Reading another harness's internals is best-effort
/// by policy: an entry that changed shape becomes one of these, never a crash and never a
/// fabricated `SessionListing`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSession {
    /// The Harness whose store the unreadable entry came from.
    pub harness: HarnessKind,
    /// Where it was: the file (or database) the entry was read from.
    pub path: PathBuf,
    /// What the adapter expected to find there, in prose an agent can act on.
    pub expected: String,
    /// What was actually found — truncated for display by the caller, never elided here.
    pub found: String,
}

/// The complete set of Sessions persisted by all Harnesses — browsable and searchable,
/// including buried ones.
///
/// A snapshot, not a live view: it is rebuilt from the adapters and is stale the moment it is
/// returned. `skipped` records honestly what could not be read, so an empty `skipped` is a
/// positive claim that nothing degraded (No Silent Failures).
///
/// Deliberately no `Default`: an empty Catalog asserts "every harness was asked and nothing
/// was found", which is exactly the claim a fallback value must never make for free. Build one
/// by naming both fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    /// Every Session that could be read, across all programs, in the order the adapters read
    /// them. The order is part of this value's identity — two Catalogs holding the same
    /// listings in different orders are not equal — so a caller that wants a different order
    /// sorts a copy rather than assuming none.
    pub sessions: Vec<SessionListing>,
    /// Every entry that could not be read, with location and reason.
    pub skipped: Vec<SkippedSession>,
}

/// Whether a Session has a Card, and if not, whether that absence is the user's own choice or a
/// **first-start adoption pass** classification nobody made (`ADR-0008`, `ADR-0011`).
///
/// Replaces the convention of three separate `BTreeSet<CardId>`s (`tracked`/`buried`/`adopted`)
/// with two cross-set invariants — `tracked ∩ buried = ∅` and `adopted ⊆ buried` — that used to
/// be repaired by hand at every writer instead of being unrepresentable (M1). A `CardId` has
/// **at most one** `Standing` at
/// a time by construction: [`TrackingState::standing`] is a `BTreeMap<CardId, Standing>`, so
/// recording a Raise for an id that was `Buried` *replaces* that entry rather than leaving both
/// true, and an entry left in `Buried` with no matching `AdoptedBurial` record is simply absent —
/// there is no second set for it to linger in.
///
/// **In memory only.** `state.json`'s on-disk schema — `agentlemancer-store`'s private DTO — keeps its
/// own `tracked`/`buried`/`adopted` field names and shapes exactly as they were: that file format
/// is the one-way door, not this type. `agentlemancer-store` maps its three `Vec<CardEntry>`s into one
/// `BTreeMap<CardId, Standing>` on load and back into three lists on save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Has a Card in the sidebar.
    Raised,
    /// Buried by the user's own explicit choice (CONTEXT.md "Bury": "only the user Buries").
    Buried,
    /// Buried by the **first-start adoption pass**, never by the user — the burial *provenance*
    /// that used to be a second set (`adopted`), always a subset of a `buried` set, maintained by
    /// hand. Auto-Raised the moment live evidence appears (Rule T), which for this type is simply
    /// overwriting the entry with [`Standing::Raised`].
    AdoptedBurial,
}

/// Everything agentlemancer persists about the user's own choices: which Sessions are tracked or
/// buried, local aliases, and Crypt order and collapse.
///
/// The only long-lived state agentlemancer owns; every other value in this crate is derived per
/// tick. Fields are crate-private and mutated only by `reconcile` (auto-Raise) and `plan`
/// (explicit user actions), so no downstream crate can edit the user's choices behind their
/// back (Blast Radius). Serialized only by `agentlemancer-store`, through a private versioned DTO —
/// the field layout here is a two-way door, the file schema is not.
///
/// `Default` is the fresh install: nothing tracked, nothing buried, no aliases, no Groups.
/// A missing state file must yield exactly this; a *corrupt* one must not (that is an error in
/// `agentlemancer-store`, never a silent reset).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrackingState {
    /// Every Session this record has ever made a choice about, and what that choice currently is
    /// — see [`Standing`]. A `CardId` absent here is untouched: never tracked, never buried.
    pub(crate) standing: BTreeMap<CardId, Standing>,
    /// Local aliases, shown in place of the harness-native title.
    pub(crate) aliases: BTreeMap<CardId, String>,
    /// Every Crypt that ever had a Card, appended in first-seen order. Its **membership** makes a
    /// repository sticky (`ADR-0031`, Q1(b)); its positions decide nothing any more.
    pub(crate) group_order: Vec<CryptId>,
    /// Groups the user collapsed.
    pub(crate) collapsed: BTreeSet<CryptId>,
    /// Per-Crypt card order, appended in first-seen order and carried through every load and save.
    /// Nothing reads its positions any more (`ADR-0031` "Manual moves are removed").
    pub(crate) card_order: BTreeMap<CryptId, Vec<CardId>>,
    /// The head Cards whose **Lineage** fold the user opened — the same kind of persisted choice
    /// as [`Self::collapsed`], and stored the same way (`ADR-0012`).
    ///
    /// Absence means collapsed, which is the default a fold has to have: a lineage exists to make
    /// one Card out of many, and opening it is the deliberate act. Entries are kept for heads that
    /// are not on screen this tick, exactly as `collapsed` keeps Groups that are not — a Session
    /// that comes back keeps the shape the user left it in.
    pub(crate) lineage_expanded: BTreeSet<CardId>,
    /// The per-Session **seen mark** (`ADR-0029`): the latest instant the operator is known to
    /// have looked at a Done Card, written only when a Done clears and never removed, regressed
    /// or pruned. An absent key reads *seen* (A4).
    pub(crate) seen: BTreeMap<CardId, Timestamp>,
    /// Projects the operator added (`gentle project add`, `ADR-0031`): known whether or not a Card
    /// is in them.
    pub(crate) crypts_added: BTreeSet<CryptId>,
    /// Projects the operator hid (`gentle project hide`, the header key, `ADR-0031`): drawn only
    /// while a living agent is in them (V8), and always listed in the Finder.
    pub(crate) crypts_hidden: BTreeSet<CryptId>,
    /// The worktrees the user **folded** (`ADR-0037`), keyed by their path. Absence means open,
    /// the default. Never pruned: a path that names no worktree today folds nothing, and a
    /// worktree recreated at the same path comes back folded (R7).
    pub(crate) folded_chambers: BTreeSet<ChamberId>,
}

/// The full field set of a `TrackingState`, named.
///
/// The parameter type of `TrackingState::from_parts`, so that assembling tracking data is
/// exhaustive *and* named: two `BTreeSet<CardId>` positional arguments could be transposed —
/// tracked for buried, unburying what the user buried — without the compiler noticing, whereas
/// swapping these fields cannot compile. Adding a field to `TrackingState` breaks every
/// caller, which is the point.
///
/// Still shaped as three separate sets — mirroring `agentlemancer-store`'s DTO, which is what actually
/// constructs one of these — rather than a `BTreeMap<CardId, Standing>` directly: this is the
/// loader's own boundary, and the DTO is "total and infallible… whatever the store parsed is
/// accepted" ([`TrackingState::from_parts`]'s doc). A raw `state.json` a person hand-edited into
/// contradicting itself (an id in both `tracked` and `buried`) is representable *here*, exactly as
/// it always was; `from_parts` is where it is resolved into the one `Standing` a `CardId` may now
/// hold, with buried winning — the same precedence `reconcile`'s own Rule T already gave such an
/// id every tick ("buried stays buried, when a person buried it").
#[derive(Debug, Clone)]
pub struct TrackingStateParts {
    /// Sessions that have a Card in the sidebar.
    pub tracked: BTreeSet<CardId>,
    /// Sessions that are buried.
    pub buried: BTreeSet<CardId>,
    /// Which of `buried` the first-start adoption pass buried, rather than the user.
    ///
    /// **Absent on disk means "the user's own choice"**, and the store therefore passes an empty
    /// set for every file written before this field existed. That default is chosen because it
    /// is the only one that cannot *undo* something a person did: reading an old file's burials
    /// as adoptions would auto-Raise Cards the user deliberately buried, silently reversing an
    /// explicit action, while reading them as the user's leaves the pre-existing behaviour
    /// exactly as it was — a Session the adoption pass buried before this wave stays invisible
    /// until it is Raised once by hand, which is a remedy the user already has and one keystroke
    /// away. A bug that persists is a smaller harm than a choice that is reversed.
    pub adopted: BTreeSet<CardId>,
    /// Local aliases by Card.
    pub aliases: BTreeMap<CardId, String>,
    /// Crypt display order.
    pub group_order: Vec<CryptId>,
    /// Groups the user collapsed.
    pub collapsed: BTreeSet<CryptId>,
    /// Per-Crypt card order.
    pub card_order: BTreeMap<CryptId, Vec<CardId>>,
    /// The head Cards whose **Lineage** fold the user opened.
    ///
    /// **Absent on disk means collapsed**, so the store passes an empty set for every file written
    /// before this field existed. That default is the safe one for the same reason
    /// [`Self::adopted`]'s is: an old file read as "everything expanded" would show a user rows
    /// they never asked to see, whereas reading it as collapsed leaves the sidebar exactly as it
    /// was and costs one keystroke to change.
    pub lineage_expanded: BTreeSet<CardId>,
    /// The seen marks, by Card. **Absent on disk means seen** (A4), so the store passes an empty
    /// map for every file written before this field existed.
    pub seen: BTreeMap<CardId, Timestamp>,
    /// Projects the operator added. **Absent on disk means none.**
    pub crypts_added: BTreeSet<CryptId>,
    /// Projects the operator hid. **Absent on disk means none.**
    pub crypts_hidden: BTreeSet<CryptId>,
    /// The worktrees the user folded. **Absent on disk means none** — every worktree open,
    /// exactly as a file written before this field existed was drawn.
    pub folded_chambers: BTreeSet<ChamberId>,
}

impl TrackingState {
    /// Assembles a `TrackingState` from a full, named field set.
    ///
    /// Exists for `agentlemancer-store`'s DTO mapping: the store parses its private versioned
    /// on-disk schema — *that* DTO is the one-way door, not this signature — and hands the
    /// result over here. Total and infallible: whatever the store parsed is accepted as the
    /// user's recorded choices, so a load never silently drops or rewrites them, **except** that
    /// [`TrackingStateParts`]'s three sets are folded into one [`Standing`] per id here —
    /// `tracked` first, then `buried` overwrites it so *buried wins* any contradiction, then
    /// `adopted` filtered to what is still buried (never a phantom [`Standing::AdoptedBurial`]
    /// with no burial under it). Buried-wins is not an arbitrary tiebreak: it is the precedence
    /// `reconcile`'s own Rule T already gave a doubly-recorded id every tick — "buried stays
    /// buried, when a person buried it" excludes anything in `buried()` from the tracked union
    /// regardless of what `tracked()` separately says — this fold simply states that answer once,
    /// at load, instead of leaving two sets to disagree until the next tick reads them. A
    /// `state.json` that already agreed with itself (every file `agentlemancer-store` has ever
    /// written) folds losslessly.
    ///
    /// Cross-field tidying that is *not* about this fold — an alias for an unknown Card, a
    /// `card_order` entry for a vanished Crypt — is still `reconcile`'s business, done against
    /// the tick's observations rather than guessed at load time.
    ///
    /// The resolution is in-memory only: a contradictory `state.json` resolves to `Buried` every
    /// time it is loaded, but this call never writes anything back, so the file itself does not
    /// self-heal — it keeps recording both `tracked` and `buried` until something else (a normal
    /// save) rewrites it.
    #[must_use]
    pub fn from_parts(parts: TrackingStateParts) -> Self {
        let mut standing = BTreeMap::new();
        for id in parts.tracked {
            standing.insert(id, Standing::Raised);
        }
        for id in parts.buried {
            standing.insert(id, Standing::Buried);
        }
        for id in parts.adopted {
            if standing.get(&id) == Some(&Standing::Buried) {
                standing.insert(id, Standing::AdoptedBurial);
            }
        }
        Self {
            standing,
            aliases: parts.aliases,
            group_order: parts.group_order,
            collapsed: parts.collapsed,
            card_order: parts.card_order,
            lineage_expanded: parts.lineage_expanded,
            seen: parts.seen,
            crypts_added: parts.crypts_added,
            crypts_hidden: parts.crypts_hidden,
            folded_chambers: parts.folded_chambers,
        }
    }

    /// This Session's `Standing`, or `None` when this record has never made a choice about it at
    /// all — never tracked, never buried.
    #[must_use]
    pub fn standing(&self, id: &CardId) -> Option<Standing> {
        self.standing.get(id).copied()
    }

    /// This Session's seen mark, or `None` when none was ever written — which reads *seen*.
    #[must_use]
    pub fn seen(&self, id: &CardId) -> Option<Timestamp> {
        self.seen.get(id).copied()
    }

    /// Every seen mark, by Card — what `agentlemancer-store` persists.
    #[must_use]
    pub fn seen_marks(&self) -> &BTreeMap<CardId, Timestamp> {
        &self.seen
    }

    /// The Sessions that have a Card in the sidebar. Read-only: tracking changes only through
    /// `reconcile` (auto-Raise) and `plan` (explicit user actions).
    #[must_use]
    pub fn tracked(&self) -> BTreeSet<CardId> {
        self.by_standing(Standing::Raised)
    }

    /// Whether this tracking data has **never recorded a choice, by anyone, about anything** —
    /// the structural definition of *first start* (ADR-0008).
    ///
    /// True exactly when every field is empty, which is the state a missing state file loads as
    /// and the state `Default` produces. It is deliberately not "the file was absent": a file the
    /// store wrote and nothing has since put anything into says the same thing, and the value is
    /// the only artifact that can answer the question at the point the question is asked (Pure
    /// Core, Imperative Shell — no second opinion computed in the shell to disagree with the
    /// store it describes).
    ///
    /// Exhaustive over the type's own fields by construction, so a field added to
    /// [`TrackingState`] later cannot silently fall outside this definition. One field does the
    /// work three used to (M1): `standing` covers tracked, buried, and adopted-burial all at
    /// once, since each is now one `Standing` value rather than a separate set.
    ///
    /// **What reads it**: `reconcile`'s first-start classification, and nothing else. That pass
    /// writes into `standing` (raising and burying), so performing it makes this answer `false`
    /// forever after — the predicate is self-terminating rather than a mode anything has to
    /// remember it is in. A world with nothing in it writes nothing and stays untouched, which is
    /// the honest reading of "adopt the world": there was no world yet.
    #[must_use]
    pub fn is_untouched(&self) -> bool {
        let Self {
            standing,
            aliases,
            group_order,
            collapsed,
            card_order,
            lineage_expanded,
            // A seen mark is not a user choice: it never ends the untouched first-start state
            // by itself (Q8).
            seen: _,
            crypts_added,
            crypts_hidden,
            folded_chambers,
        } = self;
        standing.is_empty()
            && aliases.is_empty()
            && group_order.is_empty()
            && collapsed.is_empty()
            && card_order.is_empty()
            && lineage_expanded.is_empty()
            && crypts_added.is_empty()
            && crypts_hidden.is_empty()
            && folded_chambers.is_empty()
    }

    /// Every id whose `Standing` is `wanted` — [`Self::tracked`], [`Self::buried`] and
    /// [`Self::adopted`]'s shared implementation, so the three read the same map the same way.
    fn by_standing(&self, wanted: Standing) -> BTreeSet<CardId> {
        self.standing
            .iter()
            .filter(|(_, standing)| **standing == wanted)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The Sessions that are buried — either [`Standing::Buried`] or [`Standing::AdoptedBurial`].
    /// Membership here is what keeps auto-Raise from resurfacing a Card; the Session itself is
    /// untouched and still appears in the Catalog.
    #[must_use]
    pub fn buried(&self) -> BTreeSet<CardId> {
        self.standing
            .iter()
            .filter(|(_, standing)| matches!(standing, Standing::Buried | Standing::AdoptedBurial))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Whether one id is buried — [`Self::buried`]'s point-query twin, for a caller that already
    /// has the id in hand and would otherwise allocate the whole set just to call `.contains` on
    /// it once. A per-candidate loop (Rule T's tracked/buried fold in `reconcile`) is exactly the
    /// caller this exists for: `O(1)` per id against the same `standing` map, instead of
    /// `O(candidates)` sets each rebuilt from scratch.
    #[must_use]
    pub fn is_buried(&self, id: &CardId) -> bool {
        matches!(
            self.standing.get(id),
            Some(Standing::Buried | Standing::AdoptedBurial)
        )
    }

    /// Which of [`Self::buried`] the **first-start adoption pass** buried rather than the user
    /// (`ADR-0008`, `ADR-0011`) — always a subset of it, structurally now: an id is
    /// [`Standing::AdoptedBurial`] only, never that *and* something else.
    ///
    /// The distinction CONTEXT.md's "only the user Buries" needs in order to be true: an entry
    /// here is a snapshot classification nobody chose, and Rule T auto-Raises it the moment live
    /// evidence appears. A burial that is *not* here is a person's decision and is resurfaced by
    /// nothing but an explicit Raise.
    #[must_use]
    pub fn adopted(&self) -> BTreeSet<CardId> {
        self.by_standing(Standing::AdoptedBurial)
    }

    /// Whether one id's burial is the first-start adoption pass's own — [`Self::adopted`]'s
    /// point-query twin, same rationale as [`Self::is_buried`].
    #[must_use]
    pub fn is_adopted(&self, id: &CardId) -> bool {
        self.standing.get(id) == Some(&Standing::AdoptedBurial)
    }

    /// Local aliases by Card. Absence means "no alias" — the harness-native title is shown,
    /// never a blank.
    #[must_use]
    pub const fn aliases(&self) -> &BTreeMap<CardId, String> {
        &self.aliases
    }

    /// Every Crypt that ever had a Card, in first-seen order. Appended by `reconcile`, never
    /// inserted or permuted; its membership makes a repository sticky (`ADR-0031`).
    #[must_use]
    pub fn group_order(&self) -> &[CryptId] {
        &self.group_order
    }

    /// The Groups the user collapsed. Absence means expanded.
    #[must_use]
    pub const fn collapsed(&self) -> &BTreeSet<CryptId> {
        &self.collapsed
    }

    /// Per-Crypt card order, appended in first-seen order. Kept and saved; no order is read from
    /// it (`ADR-0031` "Manual moves are removed").
    #[must_use]
    pub const fn card_order(&self) -> &BTreeMap<CryptId, Vec<CardId>> {
        &self.card_order
    }

    /// The head Cards whose **Lineage** fold the user opened. Absence means collapsed — the
    /// default, and the only default a fold can honestly have.
    #[must_use]
    pub const fn lineage_expanded(&self) -> &BTreeSet<CardId> {
        &self.lineage_expanded
    }

    /// The projects the operator added (`ADR-0031`). Known whether or not a Card is in them.
    #[must_use]
    pub const fn crypts_added(&self) -> &BTreeSet<CryptId> {
        &self.crypts_added
    }

    /// The projects the operator hid (`ADR-0031`). Every one is a Finder row; each is drawn
    /// only while a living agent is in it (V8).
    #[must_use]
    pub const fn crypts_hidden(&self) -> &BTreeSet<CryptId> {
        &self.crypts_hidden
    }

    /// The worktrees the user folded (`ADR-0037`). Absence means open.
    #[must_use]
    pub const fn folded_chambers(&self) -> &BTreeSet<ChamberId> {
        &self.folded_chambers
    }

    /// Whether `fold` is closed — the one place the three stored polarities are read
    /// (`collapsed` present, `folded_chambers` present, `lineage_expanded` **absent**).
    #[must_use]
    pub fn is_folded(&self, fold: &Fold) -> bool {
        match fold {
            Fold::Crypt(crypt) => self.collapsed.contains(crypt),
            Fold::Chamber(chamber) => self.folded_chambers.contains(chamber),
            Fold::Lineage(card) => !self.lineage_expanded.contains(card),
        }
    }

    /// Drops every record this state keeps about `ids` — standing, alias, card-order position, and
    /// open lineage fold — as though no choice had ever been made about them.
    ///
    /// `reconcile`'s alone, and only for ids a harness's own store **positively** classified as not
    /// Sessions at all ([`HarnessObservation::non_sessions`](crate::ports::HarnessObservation::non_sessions)):
    /// a Card for something no human can resume was never a choice worth keeping. Never for an id
    /// that is merely absent from a Catalog — absence is routinely a store we could not read.
    pub(crate) fn forget(&mut self, ids: &BTreeSet<CardId>) {
        if ids.is_empty() {
            return;
        }
        self.standing.retain(|id, _| !ids.contains(id));
        self.aliases.retain(|id, _| !ids.contains(id));
        for order in self.card_order.values_mut() {
            order.retain(|id| !ids.contains(id));
        }
        self.lineage_expanded.retain(|id| !ids.contains(id));
    }
}

// ---------------------------------------------------------------------------------------
// Title text: the one scrubber every title — native, derived, or remembered — passes through
// ---------------------------------------------------------------------------------------

/// The text characters a title may keep: everything that is not a control character and not one of
/// the Unicode format characters that reorder or hide the text around them.
///
/// The bidi set is spelled out rather than derived from a character class, because the class this
/// wants (`Cf`, "format") also holds the zero-width joiner `U+200D`, and dropping *that* would
/// break the emoji sequences a user may legitimately have named a Session with. So: the
/// embedding/override starters and the pop `U+202A`–`U+202E`, the four isolates
/// `U+2066`–`U+2069`, and the two directional marks `U+200E`/`U+200F` — the characters that can
/// make a title render as words it does not contain — and nothing else.
#[must_use]
pub fn is_title_text(ch: char) -> bool {
    const BIDI_CONTROLS: [char; 2] = ['\u{200E}', '\u{200F}'];
    if ch.is_control() {
        return false;
    }
    if BIDI_CONTROLS.contains(&ch) {
        return false;
    }
    !matches!(ch, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Collapses a title's raw text into one line of plain text: every run of Unicode whitespace
/// becomes a single space, every character [`is_title_text`] rejects is dropped, and the result is
/// trimmed. `None` when nothing survives — an all-whitespace, all-control title states no name,
/// and the caller must treat it exactly as it treats a record that was not there at all, rather
/// than blanking out a Card.
///
/// **Why this exists: another harness's file must never be able to speak escape sequences to our
/// terminal.** A title record is arbitrary text, written by an agent, from a conversation whose
/// contents agentlemancer does not control — and a QA pass (2026-08-11) demonstrated the consequence of
/// storing it verbatim: a title carrying a raw `ESC` byte reached the confirmation and notices
/// overlays, which render through ratatui's `Paragraph` — and `Paragraph`, unlike the buffer
/// writes every Card and footer goes through, does not filter control characters. The `OSC 0`
/// sequence in that title renamed agentlemancer's own `WezTerm` pane, persistently. `OSC 52` would have
/// written the user's clipboard. That is the prime directive inverted — the observed harming the
/// observer.
///
/// **It lives here, in the pure core, since `ADR-0017` (R6).** It was `agentlemancer_agents`'
/// `claude_code`'s private helper, which was the right home while the only text needing it came
/// off that harness's transcripts. Spell-targeting gave agentlemancer a second place where another
/// program's text stops being a row and becomes *remembered* state — the armed banner — and the
/// first version of that surface grew a second, weaker scrubber that let bidi format characters
/// through. One scrubber, one home, and every caller reaches it.
///
/// Length is deliberately **not** bounded here. A native title is kept whole however long it is,
/// because the Finder searches the full text and a user who typed the tail of a very long title
/// must still find their Session; any extra cap is a caller's own business.
///
/// The filtering is per whitespace-separated word, so a "word" made of nothing but stripped
/// characters leaves no double space behind — the collapse promise holds after the removal, not
/// only before it.
#[must_use]
pub fn scrub_title_text(text: &str) -> Option<String> {
    let scrubbed = text
        .split_whitespace()
        .map(|word| word.chars().filter(|ch| is_title_text(*ch)).collect())
        .filter(|word: &String| !word.is_empty())
        .collect::<Vec<String>>()
        .join(" ");
    let trimmed = scrubbed.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{
        CardId, CardState, CryptId, HarnessKind, PaneId, PaneProvenance, SessionId, TickId,
        Timestamp, TrackingState, TrackingStateParts, VerifiedPane, WorktreeBadge,
        session_reference, short_session_id,
    };
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    #[test]
    fn a_claude_record_stamp_parses_to_utc_milliseconds_and_nothing_else_does() {
        assert_eq!(
            Timestamp::parse_utc("1970-01-01T00:00:00Z"),
            Some(Timestamp::new(0))
        );
        assert_eq!(
            Timestamp::parse_utc("2026-10-20T16:53:43.374Z"),
            Some(Timestamp::new(1_792_515_223_374))
        );
        assert_eq!(
            Timestamp::parse_utc("2024-02-29T00:00:00.1234Z"),
            Some(Timestamp::new(1_709_164_800_123))
        );
        for refused in [
            "2025-02-29T00:00:00Z",
            "2026-10-20T16:53:43.Z",
            "2026-10-20T16:53:43+00:00",
            "2026-10-20 16:53:43Z",
            "2026-10-20T24:00:00Z",
            "",
        ] {
            assert_eq!(Timestamp::parse_utc(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_time_at_the_epoch_is_zero_and_later_times_are_positive() {
        use std::time::{Duration, UNIX_EPOCH};

        assert_eq!(Timestamp::from_system_time(UNIX_EPOCH), Timestamp::new(0));
        assert_eq!(
            Timestamp::from_system_time(UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
            Timestamp::new(1_700_000_000_000)
        );
    }

    #[test]
    fn a_time_before_the_epoch_stays_negative_instead_of_being_clamped() {
        use std::time::{Duration, UNIX_EPOCH};

        // Another harness's file may carry any mtime at all. A pre-epoch stamp is a real
        // observation; clamping it to zero would make it look like the dawn of time rather
        // than like the nonsense it is.
        assert_eq!(
            Timestamp::from_system_time(UNIX_EPOCH - Duration::from_secs(5)),
            Timestamp::new(-5_000)
        );
    }

    fn card_id(harness: HarnessKind, session: &str) -> CardId {
        CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        }
    }

    #[test]
    fn card_id_is_program_qualified() {
        let claude = card_id(HarnessKind::ClaudeCode, "shared-id");
        let opencode = card_id(HarnessKind::Opencode, "shared-id");

        assert_ne!(
            claude, opencode,
            "identical session ids from different programs are different Cards"
        );
        assert_eq!(claude, card_id(HarnessKind::ClaudeCode, "shared-id"));
    }

    #[test]
    fn card_ids_sort_by_program_then_session() {
        let mut ids = vec![
            card_id(HarnessKind::Opencode, "a"),
            card_id(HarnessKind::ClaudeCode, "b"),
            card_id(HarnessKind::ClaudeCode, "a"),
        ];
        ids.sort();

        assert_eq!(
            ids,
            vec![
                card_id(HarnessKind::ClaudeCode, "a"),
                card_id(HarnessKind::ClaudeCode, "b"),
                card_id(HarnessKind::Opencode, "a"),
            ]
        );
    }

    #[test]
    fn session_id_round_trips_verbatim() {
        // Opaque means opaque: no trimming, no case folding, no rejection of odd shapes.
        for raw in ["", " leading-space", "MiXeD-Case", "a/b/c"] {
            assert_eq!(SessionId::new(raw.to_owned()).as_str(), raw);
        }
    }

    #[test]
    fn session_id_ordering_is_lexicographic_not_numeric() {
        let mut ids = [
            SessionId::new("10".to_owned()),
            SessionId::new("9".to_owned()),
            SessionId::new("2".to_owned()),
        ];
        ids.sort();

        let ordered: Vec<&str> = ids.iter().map(SessionId::as_str).collect();
        assert_eq!(ordered, vec!["10", "2", "9"]);
    }

    // ---- session_reference / short_session_id ------------------------------------------------

    #[test]
    fn short_session_id_shortens_the_reported_uuid_to_exactly_the_bug_report_shape() {
        // The literal case from the flash truncation defect: "ba876877-6041-4…" at 40 columns
        // showed a UUID and nothing of the remedy. The fix's own contract: first 8 characters,
        // plus one ellipsis.
        let id = SessionId::new("ba876877-6041-4b2e-9c3a-1234567890ab".to_owned());
        assert_eq!(short_session_id(&id), "ba876877…");
    }

    #[test]
    fn short_session_id_leaves_a_short_id_alone() {
        // No truncation happened, so no ellipsis is added — an ellipsis on an id that was not
        // actually cut would be a small lie about what the id is.
        for raw in ["", "s1", "12345678"] {
            let id = SessionId::new(raw.to_owned());
            assert_eq!(short_session_id(&id), raw, "{raw:?} is <= 8 chars already");
        }
    }

    #[test]
    fn short_session_id_counts_chars_not_bytes_and_never_panics() {
        // Session ids are ordinarily ASCII UUIDs, but the helper must not assume that: cutting on
        // a byte offset instead of a char boundary can panic or split a multi-byte character.
        // Nine 3-byte characters is 27 bytes — well past any byte-oriented off-by-one — cut to
        // exactly 8 scalar values plus the mark.
        let id = SessionId::new("鍵".repeat(9));
        let short = short_session_id(&id);
        assert_eq!(
            short.chars().count(),
            9,
            "8 kept chars plus the ellipsis mark"
        );
        assert!(short.starts_with(&"鍵".repeat(8)));
        assert!(short.ends_with('…'));
    }

    #[test]
    fn session_reference_prefers_a_non_blank_title_over_the_id() {
        let id = SessionId::new("ba876877-6041-4b2e-9c3a-1234567890ab".to_owned());
        assert_eq!(
            session_reference("England's capital question", &id),
            "\"England's capital question\"",
            "with a title, the raw id must not appear at all"
        );
    }

    #[test]
    fn session_reference_falls_back_to_the_short_id_when_the_title_is_blank() {
        let id = SessionId::new("ba876877-6041-4b2e-9c3a-1234567890ab".to_owned());
        for blank in ["", "   ", "\t\n"] {
            assert_eq!(
                session_reference(blank, &id),
                "session ba876877…",
                "{blank:?}: whitespace-only counts as no title"
            );
        }
    }

    #[test]
    fn session_reference_trims_a_title_with_incidental_whitespace() {
        let id = SessionId::new("s1".to_owned());
        assert_eq!(session_reference("  padded  ", &id), "\"padded\"");
    }

    #[test]
    fn freshness_math_saturates_on_hostile_stamps() {
        let now = Timestamp::new(1_700_000_005_000);

        assert_eq!(
            now.saturating_millis_since(Timestamp::new(1_700_000_000_000)),
            5_000
        );
        assert_eq!(
            Timestamp::new(1_700_000_000_000).saturating_millis_since(now),
            -5_000,
            "a stamp in the future stays negative: it is a real observation, not zero"
        );
        assert_eq!(
            Timestamp::new(i64::MAX).saturating_millis_since(Timestamp::new(i64::MIN)),
            i64::MAX,
            "must saturate, never overflow"
        );
        assert_eq!(
            Timestamp::new(i64::MIN).saturating_millis_since(Timestamp::new(i64::MAX)),
            i64::MIN
        );
    }

    #[test]
    fn group_id_compares_paths_unresolved() {
        let root = CryptId::new(PathBuf::from("/home/u/proj"));

        assert_eq!(root, CryptId::new(PathBuf::from("/home/u/proj")));
        assert_eq!(
            root,
            CryptId::new(PathBuf::from("/home/u/proj/")),
            "comparison is component-wise: a trailing separator is not an identity"
        );
        assert_ne!(
            root,
            CryptId::new(PathBuf::from("/home/u/other/../proj")),
            "nothing is resolved here: canonicalization is the edge's job"
        );
        assert_ne!(
            root,
            CryptId::new(PathBuf::from("home/u/proj")),
            "a relative spelling is a different Group"
        );
        assert_eq!(root.as_path(), PathBuf::from("/home/u/proj").as_path());
    }

    #[test]
    fn unknown_is_alive_and_dead_is_not() {
        assert!(!CardState::Dead.is_alive());
        for state in [
            CardState::Busy,
            CardState::Waiting,
            CardState::Idle,
            CardState::Unknown,
        ] {
            assert!(state.is_alive(), "{state:?} must count as alive");
        }
    }

    #[test]
    fn worktree_badge_label_is_worktree_slash_branch() {
        let badge = WorktreeBadge::from_untrusted("proj-fix", "fix");

        assert_eq!(badge.label(), "proj-fix/fix");
    }

    #[test]
    fn worktree_badge_label_keeps_slashes_in_branch_names() {
        let badge = WorktreeBadge::from_untrusted("proj-fix", "feature/nested");

        assert_eq!(badge.label(), "proj-fix/feature/nested");
    }

    #[test]
    fn wire_names_round_trip() {
        for harness in HarnessKind::ALL {
            assert_eq!(HarnessKind::from_wire(harness.wire_name()), Some(harness));
        }
        assert_eq!(HarnessKind::ClaudeCode.wire_name(), "claude-code");
        assert_eq!(HarnessKind::Opencode.wire_name(), "opencode");
    }

    #[test]
    fn every_harness_kind_variant_is_in_all() {
        // Exhaustive, no `_` arm: a `HarnessKind` added anywhere fails to compile here until
        // it is named in this match, even though `HarnessKind::wire_name`'s own match already
        // forces the new variant to be given a wire name. That match says nothing about whether
        // the new variant was also added to `HarnessKind::ALL` — this is the test that would
        // catch it missing (same discipline as `every_term_variant_is_in_all` and
        // `every_badge_variant_is_in_all`).
        for value in [
            HarnessKind::ClaudeCode,
            HarnessKind::Opencode,
            HarnessKind::Omp,
        ] {
            match value {
                HarnessKind::ClaudeCode | HarnessKind::Opencode | HarnessKind::Omp => {}
            }
            assert!(
                HarnessKind::ALL.contains(&value),
                "{value:?} is missing from HarnessKind::ALL"
            );
        }
    }

    #[test]
    fn unrecognized_wire_names_are_none_not_a_guess() {
        // Exact match only: drifted spellings and programs a newer agentlemancer knows about are
        // absences the caller must surface, never coerced into a supported harness.
        for name in [
            "",
            "claude",
            "Claude-Code",
            "claude_code",
            " claude-code",
            "opencode ",
            "some-future-program",
        ] {
            assert_eq!(
                HarnessKind::from_wire(name),
                None,
                "{name:?} must not parse to a program"
            );
        }
    }

    #[test]
    fn a_verified_pane_reports_the_pane_and_tick_it_was_minted_from() {
        let target = VerifiedPane {
            pane: PaneId::new(12),
            tick: TickId::new(4),
            provenance: PaneProvenance::Linked,
        };

        // Both are u64 newtypes: a swapped mapping would compile but lie.
        assert_eq!(target.pane(), PaneId::new(12));
        assert_eq!(target.tick(), TickId::new(4));
    }

    #[test]
    fn tracking_state_round_trips_through_from_parts() {
        // The shape `agentlemancer-store` relies on: everything it parsed comes back unchanged,
        // with no tidying, dropping, or reordering at load time.
        let card = card_id(HarnessKind::ClaudeCode, "s1");
        let group = CryptId::new(PathBuf::from("/home/u/proj"));
        let state = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([card.clone()]),
            buried: BTreeSet::from([card_id(HarnessKind::Opencode, "buried")]),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::from([(card.clone(), "my alias".to_owned())]),
            group_order: vec![group.clone(), CryptId::new(PathBuf::from("/home/u/other"))],
            collapsed: BTreeSet::from([group.clone()]),
            card_order: BTreeMap::from([(group.clone(), vec![card.clone()])]),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        assert_eq!(state.tracked(), BTreeSet::from([card.clone()]));
        assert!(
            state
                .buried()
                .contains(&card_id(HarnessKind::Opencode, "buried"))
        );
        assert_eq!(
            state.aliases().get(&card).map(String::as_str),
            Some("my alias")
        );
        assert_eq!(
            state.group_order(),
            [group.clone(), CryptId::new(PathBuf::from("/home/u/other"))]
        );
        assert!(state.collapsed().contains(&group));
        assert_eq!(state.card_order().get(&group), Some(&vec![card]));
    }

    #[test]
    fn a_default_tracking_state_is_untouched_and_any_recorded_choice_ends_that() {
        // ADR-0008's structural definition of *first start*, and its self-terminating half:
        // whichever field a choice lands in, first start is over.
        assert!(
            TrackingState::default().is_untouched(),
            "a missing state file loads as Default, and Default has recorded nothing"
        );

        let card = card_id(HarnessKind::ClaudeCode, "s1");
        let group = CryptId::new(PathBuf::from("/home/u/proj"));
        let empty = TrackingStateParts {
            tracked: BTreeSet::new(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        };
        assert!(TrackingState::from_parts(empty.clone()).is_untouched());

        let one_choice_each = [
            TrackingStateParts {
                tracked: BTreeSet::from([card.clone()]),
                ..empty.clone()
            },
            TrackingStateParts {
                buried: BTreeSet::from([card.clone()]),
                adopted: BTreeSet::new(),
                ..empty.clone()
            },
            TrackingStateParts {
                aliases: BTreeMap::from([(card.clone(), "alias".to_owned())]),
                ..empty.clone()
            },
            TrackingStateParts {
                group_order: vec![group.clone()],
                ..empty.clone()
            },
            TrackingStateParts {
                collapsed: BTreeSet::from([group.clone()]),
                ..empty.clone()
            },
            TrackingStateParts {
                card_order: BTreeMap::from([(group.clone(), vec![card.clone()])]),
                ..empty.clone()
            },
            TrackingStateParts {
                folded_chambers: BTreeSet::from([super::ChamberId::new(PathBuf::from("/w/repo"))]),
                ..empty.clone()
            },
        ];
        for parts in one_choice_each {
            assert!(
                !TrackingState::from_parts(parts.clone()).is_untouched(),
                "a choice recorded in any field ends first start: {parts:?}"
            );
        }
    }
}
