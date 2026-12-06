//! Degradation as renderable data — the second of the three inputs `Derived` cannot carry.
//!
//! # The problem this solves
//!
//! `reconcile` degrades honestly *into the Cards*: a tick that could not read the mux yields
//! `Unknown`, never `Dead`. But `Unknown` alone does not tell the user **why**, and
//! detection.feature is explicit that it must: "the previous card list remains visible / a
//! degradation notice is surfaced / no card state was fabricated". The reasons live in values
//! the shell holds and `Derived` does not carry —
//! [`PortReach`] for the two OS-facing ports,
//! [`HarnessReach`] per Harness,
//! [`SkippedSession`] per unreadable Catalog entry, and the outcome of every executed `Command`.
//!
//! So the shell builds [`Notices`] each tick and hands them in. The renderer's rule is simple
//! and absolute: **a non-empty `Notices` is always visible**. There is no width, no scroll
//! position, and no overlay at which it can be hidden — at worst it degrades to a count in the
//! footer, which is still a visible claim that something is wrong.
//!
//! # Why the constructors live here
//!
//! `Notice::from_*` maps core's reach types into wording. Doing it here rather than in the shell
//! keeps one phrasing per cause, so "wezterm unavailable" cannot appear three ways, and keeps
//! the mapping testable without a terminal.

use std::path::Path;

use agentlemancer_core::domain::{HarnessKind, InertText, SkippedSession};
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_core::ports::HarnessReach;
use agentlemancer_core::reconcile::{PortReach, RepoOutcome, RepoResolution};

/// Everything the shell wants the user to know is degraded, this frame.
///
/// **Empty is a positive claim**: nothing degraded. The shell rebuilds this each tick from the
/// tick's own reaches, so a notice cannot outlive its cause and a resolved degradation
/// disappears on its own.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Notices {
    /// The notices, in the order the shell recorded them: the two OS ports first, then each
    /// harness, then the Catalog, then action outcomes. Order is display order and carries no
    /// severity meaning.
    pub items: Vec<Notice>,
}

impl Notices {
    /// The claim that nothing is degraded.
    ///
    /// Named rather than `Default::default()` at call sites so the claim is deliberate: an
    /// empty `Notices` means "everything was read", and that is worth typing out.
    #[must_use]
    pub const fn none() -> Self {
        Self { items: Vec::new() }
    }

    /// Whether anything is degraded this frame.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Records one notice.
    pub fn push(&mut self, notice: Notice) {
        self.items.push(notice);
    }

    /// The highest-severity notice, for the one-line footer summary; ties break toward the
    /// first recorded.
    ///
    /// Exists because the footer has exactly one line: the choice of *which* notice it shows
    /// must be made once and be deterministic, not per-renderer.
    #[must_use]
    pub fn most_severe(&self) -> Option<&Notice> {
        let mut best: Option<&Notice> = None;
        for notice in &self.items {
            let replace = match best {
                None => true,
                Some(current) => notice.severity > current.severity,
            };
            if replace {
                best = Some(notice);
            }
        }
        best
    }
}

/// One thing that could not be read, or one action that failed.
///
/// Two texts by design: `summary` is what fits a fixed-width footer, `detail` is what an agent
/// or a user can act on (Errors Are Written for Agents — position, expectation, finding). The
/// renderer truncates `summary` and never `detail`, because the detail overlay is the only place
/// the full finding exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// How bad it is — decides the footer's colour and which notice the footer shows.
    pub severity: NoticeSeverity,
    /// What was affected, so the user knows which part of the screen to distrust.
    pub scope: NoticeScope,
    /// One short line, already written for a ~40-cell footer. No trailing punctuation.
    pub summary: String,
    /// The full finding: path, what was expected, what was found. Never truncated in the
    /// notices overlay.
    pub detail: String,
}

impl Notice {
    /// A notice for an OS-facing port that could not be read, or `None` when it was.
    ///
    /// `None` for [`PortReach::Read`] is the point: the caller can map every tick's reaches
    /// unconditionally and only the degraded ones become notices, so a healthy tick cannot
    /// accumulate reassurance messages.
    #[must_use]
    pub fn from_port_reach(scope: NoticeScope, reach: &PortReach, words: Words) -> Option<Self> {
        match reach {
            PortReach::Read => None,
            PortReach::Unreadable { expected, found } => Some(Self {
                severity: NoticeSeverity::Degraded,
                summary: format!("{} unreadable", scope_label(&scope, words)),
                detail: format!("expected {expected}, found: {}", inert(found)),
                scope,
            }),
        }
    }
    /// A notice for a Harness's store, or `None` when it was read.
    ///
    /// [`HarnessReach::Absent`] is **not** a degradation: the harness is simply not installed,
    /// and an empty listing for it is correct. Reporting it would train the user to ignore the
    /// footer, which is how a real degradation gets missed.
    #[must_use]
    pub fn from_harness_reach(harness: HarnessKind, reach: &HarnessReach) -> Option<Self> {
        match reach {
            HarnessReach::Read | HarnessReach::Absent { .. } => None,
            HarnessReach::Unreadable {
                path,
                expected,
                found,
            } => Some(Self {
                severity: NoticeSeverity::Degraded,
                scope: NoticeScope::Harness(harness),
                summary: format!("{} store unreadable", harness.display_name()),
                detail: format!(
                    "{}: expected {expected}, found: {}",
                    inert_path(path),
                    inert(found)
                ),
            }),
        }
    }

    /// A notice for a folder whose repository could not be resolved, or `None` when it could.
    ///
    /// Two of the five outcomes are **not** degradations and must never be reported:
    /// [`RepoOutcome::PlainFolder`] is a positive answer (the folder is simply not in a
    /// repository), and [`RepoOutcome::FolderGone`] is the *expected* state of a deleted
    /// worktree — the very case Resurrect exists for. Reporting either would train the user to
    /// ignore the footer, which is how a real degradation gets missed.
    ///
    /// Lives here, beside the other `from_*` constructors, so that every mapping from a core
    /// degradation to a [`NoticeScope`] and its wording is made in one module — the shell maps
    /// values, it does not decide what a scope is or how it reads.
    #[must_use]
    pub fn from_repo_outcome(resolution: &RepoResolution) -> Option<Self> {
        let folder = inert_path(&resolution.folder);
        match &resolution.outcome {
            RepoOutcome::Repository { .. } | RepoOutcome::PlainFolder | RepoOutcome::FolderGone => {
                None
            }
            RepoOutcome::WorktreeLinkBroken { gitdir } => Some(Self {
                severity: NoticeSeverity::Degraded,
                scope: NoticeScope::Repositories,
                summary: "worktree link broken".to_owned(),
                detail: format!(
                    "{folder}: its `.git` file names {}, which git no longer recognizes as a \
                     working tree; the Card is grouped by its own folder",
                    inert_path(gitdir)
                ),
            }),
            RepoOutcome::Unresolved { expected, found } => Some(Self {
                severity: NoticeSeverity::Degraded,
                scope: NoticeScope::Repositories,
                summary: "repository unresolved".to_owned(),
                detail: format!(
                    "{folder}: expected {expected}, found: {}; \
                     Groups fall back to plain folders",
                    inert(found)
                ),
            }),
        }
    }

    /// A notice for one Catalog entry that could not be read, carrying its location verbatim.
    #[must_use]
    pub fn from_skipped(skipped: &SkippedSession) -> Self {
        Self {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Catalog,
            summary: format!("{} entry skipped", skipped.harness.display_name()),
            detail: format!(
                "{}: expected {}, found: {}",
                inert_path(&skipped.path),
                skipped.expected,
                inert(&skipped.found)
            ),
        }
    }

    /// A notice for `arrivals.mode = "portal"` with a Portal that fails its witness this tick —
    /// the designated pane is gone, or its tty no longer matches what was recorded (ADR-0006).
    ///
    /// A **notice, not a hint**: ADR-0005 drew that line, and this is squarely on the notice
    /// side — "a fact about right now, which disappears on its own when its cause does". The
    /// shell rebuilds `Notices` every tick, so it is persistent while the mismatch lasts and
    /// clears itself the moment `gentle portal` fixes it, with no lifetime rule of its own.
    ///
    /// `found` is the witness's own account of what it saw, so the detail says which pane was
    /// expected and what is there instead rather than only that something is wrong. The remedy
    /// is in the message and it is the only one there is: the Portal is designated explicitly,
    /// never inferred (ADR-0005).
    #[must_use]
    pub fn portal_gone(pane: u64, found: &str, words: Words) -> Self {
        let detail = match words {
            Words::Necromancer => format!(
                "expected the designated Portal, pane {pane}, among this tick's panes; \
                 found: {found} — arrivals fall back to the right edge until you run \
                 `gentle portal` from the pane you want"
            ),
            Words::Plain => format!(
                "expected the designated landing pane, pane {pane}, among this tick's panes; \
                 found: {found} — arrivals fall back to the right edge until you run \
                 `gentle portal` from the pane you want"
            ),
        };
        Self {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Portal,
            summary: Phrase::PortalGone.display(words).to_owned(),
            detail,
        }
    }

    /// A notice for an executed `Command` that failed — the UI's half of the shell's
    /// "one outcome per Command" invariant, for outcomes worth keeping on screen past the flash.
    #[must_use]
    pub fn action_failed(action: String, detail: String) -> Self {
        Self {
            severity: NoticeSeverity::Failed,
            scope: NoticeScope::Action,
            summary: action + " failed",
            detail,
        }
    }
}

/// One foreign value — another program's bytes — minted where a detail interpolates it
/// (`ADR-0026`), so it can neither speak escape sequences nor supply a line of its own.
fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

/// [`inert`] for a foreign path, over its lossy spelling.
fn inert_path(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

/// How bad a [`Notice`] is. Ordered: `Degraded` < `Failed`, so the footer can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoticeSeverity {
    /// Something could not be read, so part of the screen is less certain than usual. Cards
    /// degrade to `Unknown` on their own; this says why.
    Degraded,
    /// Something the user asked for did not happen. Strictly worse than a degraded reading: the
    /// world did not change and the user must know.
    Failed,
}

/// What a [`Notice`] is about.
///
/// Closed and matched exhaustively: a new source of degradation must be given a place on screen
/// rather than being folded into a generic bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoticeScope {
    /// The `WezTerm` mux — pane observations, and therefore Jump targets.
    Mux,
    /// The OS process table — liveness evidence.
    Processes,
    /// One Harness's own session store.
    Harness(HarnessKind),
    /// The Catalog: entries that could not be read, or a refresh that failed.
    Catalog,
    /// The `git` probe behind Groups: a folder whose repository could not be resolved, or a
    /// worktree whose link into its main working tree is broken.
    ///
    /// Its own scope rather than part of [`Catalog`](NoticeScope::Catalog) because it degrades
    /// something else entirely: the Cards are all there and their states are unaffected, but a
    /// Crypt falls back to the plain folder, so worktrees stop folding into their repository.
    /// A user seeing that needs to know it is `git` that could not answer, not their Sessions
    /// that went missing.
    Repositories,
    /// agentlemancer's own hook event log: a line that could not be parsed, or a read that failed.
    ///
    /// Distinct from [`Harness`](NoticeScope::Harness) — the events were written by an
    /// installed Integration into agentlemancer's *own* data dir, so a problem here is agentlemancer's,
    /// not the Harness's — and distinct from [`Catalog`](NoticeScope::Catalog), which is
    /// about the Sessions the programs hold. The event log is add-only and versioned, so the
    /// common case is honest and expected: a line from a newer format version that this build
    /// declines to guess at (ADR-0002).
    EventLog,
    /// The **Portal**: the one pane the user designated for arrivals to land in
    /// (CONTEXT.md "Portal", ADR-0005).
    ///
    /// Its own scope rather than [`Mux`](NoticeScope::Mux), because nothing failed to be read:
    /// the mux answered perfectly and the answer was that the designated pane is not there. A
    /// user seeing this needs to know their *configuration* no longer describes their terminal —
    /// `arrivals.mode` is `portal` with no working Portal, so every arrival silently falls back
    /// to the right edge — not that agentlemancer could not look.
    Portal,
    /// An action the user took.
    Action,
    /// agentlemancer's own tracking store (`state.json`, owned by the `agentlemancer-store` crate): a
    /// load that failed to reload another instance's write, or a save that failed to persist
    /// this instance's choices.
    ///
    /// Distinct from [`Harness`](NoticeScope::Harness), which is a Harness's *own*
    /// store — this one is agentlemancer's, and a degradation here costs the user's tracked/buried
    /// Cards, aliases, or Crypt order, not a Session. The *first* load, at startup, is not
    /// reachable here: a corrupt or too-new `state.json` refuses to start
    /// (`docs/acceptance/persistence.feature`: "never a silent reset"), and there is no frame on
    /// screen yet to carry the notice — that failure is reported on the command line instead
    /// (`crates/agentlemancer/src/run.rs`'s module docs).
    Store,
    /// The terminal agentlemancer draws into and reads input from: a frame that could not be
    /// written, or input that could not be read.
    ///
    /// Taking the terminal over or handing it back are not reachable here either: both happen
    /// outside the drawn frame's lifetime — before the first frame or after the last — so a
    /// failure there has no on-screen notice to appear in and is reported on the command line
    /// instead (`crates/agentlemancer/src/run.rs`'s `degradation`).
    Terminal,
    /// One Harness's ledger source (ADR-0049): its transcript could not be read or parsed, its
    /// reader stopped, or its watcher could not watch. Never a state, a Card or the Catalog: the
    /// ledger is a lens, and a failure here costs only the numbers it would have shown.
    Ledger(HarnessKind),
    /// The ledger lane itself (ADR-0050): one thread for every Harness, so its watcher and its
    /// end belong to none of them.
    LedgerLane,
}

/// The prose naming what a [`NoticeScope`] is, for [`Notice::from_port_reach`]'s summary — the
/// one place a scope is spelled out, so the footer and an agent reading a report see the same
/// words.
fn scope_label(scope: &NoticeScope, words: Words) -> String {
    match scope {
        NoticeScope::Mux => "wezterm cli".to_owned(),
        NoticeScope::Processes => "process table".to_owned(),
        // The wire name stays verbatim; "store" does not translate (`ADR-0015`).
        NoticeScope::Harness(harness) => format!("{} store", harness.display_name()),
        NoticeScope::Catalog => Term::Catalog.display(words).to_owned(),
        NoticeScope::Repositories => "git".to_owned(),
        NoticeScope::EventLog => "event log".to_owned(),
        NoticeScope::Portal => Term::Portal.display(words).to_owned(),
        NoticeScope::Action => "action".to_owned(),
        NoticeScope::Store => "tracking data".to_owned(),
        NoticeScope::Terminal => "terminal".to_owned(),
        NoticeScope::Ledger(harness) => format!("{} ledger", harness.display_name()),
        NoticeScope::LedgerLane => "ledger".to_owned(),
    }
}

#[cfg(test)]
mod portal_tests {
    use super::{Notice, NoticeScope, NoticeSeverity};
    use agentlemancer_core::lexicon::Words;

    #[test]
    fn a_portal_that_failed_its_witness_names_the_pane_the_fallback_and_the_remedy() {
        // ADR-0006, from the user's own data dir: `portal.json` pointed at pane 29 while
        // `arrivals.mode` was `portal`; the pane was gone and nothing on screen said so, so
        // every arrival silently appended at the right edge instead.
        let notice = Notice::portal_gone(
            29,
            "no pane 29 in this tick's pane list",
            Words::Necromancer,
        );

        assert_eq!(notice.scope, NoticeScope::Portal);
        assert_eq!(
            notice.severity,
            NoticeSeverity::Degraded,
            "nothing the user asked for failed; their configuration no longer describes their              terminal"
        );
        assert_eq!(notice.summary, "Portal gone");
        assert!(notice.detail.contains("pane 29"), "{}", notice.detail);
        assert!(notice.detail.contains("right edge"), "{}", notice.detail);
        assert!(notice.detail.contains("gentle portal"), "{}", notice.detail);
    }

    #[test]
    fn a_portal_gone_notice_reads_landing_pane_in_plain_words() {
        // Wave B (`ADR-0015`): the same notice, in `Words::Plain` — both the summary
        // (`Phrase::PortalGone`) and the detail sentence this wave also routed.
        let notice = Notice::portal_gone(29, "no pane 29 in this tick's pane list", Words::Plain);

        assert_eq!(notice.summary, "landing pane gone");
        assert!(
            notice
                .detail
                .contains("the designated landing pane, pane 29"),
            "{}",
            notice.detail
        );
        // `gentle portal` is a CLI subcommand — a one-way door, unaffected by the vocabulary
        // (`ADR-0015`: "What deliberately does not translate").
        assert!(notice.detail.contains("gentle portal"), "{}", notice.detail);
    }
}

#[cfg(test)]
mod tests {
    use super::{Notice, NoticeScope, NoticeSeverity};
    use agentlemancer_core::domain::{HarnessKind, WorktreeBadge};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::reconcile::{PortReach, RepoOutcome, RepoResolution};
    use std::path::PathBuf;

    fn unreadable() -> PortReach {
        PortReach::Unreadable {
            expected: "something readable".to_owned(),
            found: "nothing".to_owned(),
        }
    }

    #[test]
    fn every_scope_has_prose_a_user_can_act_on() {
        // The labels are user-visible words in a ~40-cell footer, so they are pinned here:
        // `scope_label` is private, and `from_port_reach` is the one path that renders it.
        // Adding a scope without a label does not compile; adding one with a placeholder label
        // fails here.
        let cases = [
            (NoticeScope::Mux, "wezterm cli unreadable"),
            (NoticeScope::Processes, "process table unreadable"),
            (
                NoticeScope::Harness(HarnessKind::Opencode),
                "opencode store unreadable",
            ),
            (NoticeScope::Catalog, "Catalog unreadable"),
            (NoticeScope::Repositories, "git unreadable"),
            (NoticeScope::EventLog, "event log unreadable"),
            (NoticeScope::Action, "action unreadable"),
            (NoticeScope::Store, "tracking data unreadable"),
            (NoticeScope::Terminal, "terminal unreadable"),
        ];

        for (scope, expected) in cases {
            match Notice::from_port_reach(scope.clone(), &unreadable(), Words::Necromancer) {
                Some(notice) => {
                    assert_eq!(notice.summary, expected, "{scope:?}");
                    assert_eq!(notice.severity, NoticeSeverity::Degraded);
                    assert_eq!(notice.scope, scope, "the scope travels with the notice");
                }
                None => panic!("{scope:?} with an unreadable reach must produce a notice"),
            }
        }
    }

    #[test]
    fn only_a_repository_we_could_not_resolve_is_a_notice() {
        // Moved here from the binary's `run::repo_notice` when this constructor replaced it, so
        // that every scope decision is tested where every scope decision is made.
        let folder = PathBuf::from("/home/u/proj");
        let quiet = [
            RepoOutcome::Repository {
                root: folder.clone(),
                toplevel: folder.clone(),
                worktree: None,
            },
            RepoOutcome::Repository {
                root: folder.clone(),
                toplevel: PathBuf::from("/home/u/proj-fix"),
                worktree: Some(WorktreeBadge::from_untrusted("proj-fix", "fix")),
            },
            RepoOutcome::PlainFolder,
            // A deleted worktree is the expected state Resurrect exists for, not a malfunction.
            RepoOutcome::FolderGone,
        ];
        for outcome in quiet {
            let resolution = RepoResolution {
                folder: folder.clone(),
                outcome,
            };
            assert_eq!(
                Notice::from_repo_outcome(&resolution),
                None,
                "{resolution:?} must not cry wolf"
            );
        }

        for (outcome, expected_summary, expected_detail) in [
            (
                RepoOutcome::Unresolved {
                    expected: "the repository this folder belongs to".to_owned(),
                    found: "git unavailable".to_owned(),
                },
                "repository unresolved",
                "git unavailable",
            ),
            (
                RepoOutcome::WorktreeLinkBroken {
                    gitdir: PathBuf::from("/gone/.git/worktrees/fix"),
                },
                "worktree link broken",
                "/gone/.git/worktrees/fix",
            ),
        ] {
            match Notice::from_repo_outcome(&RepoResolution {
                folder: folder.clone(),
                outcome,
            }) {
                Some(notice) => {
                    assert_eq!(notice.summary, expected_summary);
                    assert_eq!(notice.scope, NoticeScope::Repositories);
                    assert!(notice.detail.contains("/home/u/proj"), "{}", notice.detail);
                    assert!(notice.detail.contains(expected_detail), "{}", notice.detail);
                }
                None => panic!("a probe that could not answer must be surfaced"),
            }
        }
    }

    #[test]
    fn a_port_that_was_read_produces_no_notice_for_any_scope() {
        // A healthy tick must not accumulate reassurance messages, whatever the scope.
        for scope in [
            NoticeScope::Mux,
            NoticeScope::Repositories,
            NoticeScope::EventLog,
        ] {
            assert_eq!(
                Notice::from_port_reach(scope.clone(), &PortReach::Read, Words::Necromancer),
                None,
                "{scope:?}"
            );
        }
    }
}
