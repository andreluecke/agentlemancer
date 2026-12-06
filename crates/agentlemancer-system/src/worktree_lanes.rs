//! The two worktree probe lanes' memory in the gather worker (`ADR-0032` "Two lanes in the gather
//! worker", amending `ADR-0024`): the refs lane's freshness cache, the fact lane's cache, and the
//! retained topology.
//!
//! All three are owned by the worker, cloned per gather, and committed only when the UI accepts
//! that gather's envelope (`ADR-0024` D3), exactly as [`crate::repo_cache::RepoCache`] is:
//! - the **refs cache** serves a project's last refs-lane report for [`REFS_FRESHNESS_MILLIS`],
//!   and only while the shared invalidation generation has not moved;
//! - the **fact cache** keeps a worktree's last whole fact-lane report while everything it was
//!   read from is still what the refs lane samples: the row's `HEAD` and branch, the branch's tip
//!   and its remotes with their tips, the base's name, source and tip, and whether history is
//!   complete (a graph answer is never served from memory once the shallow check is not Known
//!   `false`). For [`FACTS_TTL_MILLIS`] it is served without asking git; after that the row is
//!   asked again, and the kept report, with the instants it was learned, stands until a whole
//!   new one replaces it (R24). A report about anything the refs lane no longer samples
//!   is dropped, never served. Beside it the lane keeps each row's **answers per fact** under
//!   the OIDs each was read from (bugfix-2 D3), which decide only which calls a due row skips;
//! - the **retained topology** keeps each project's last successful listing, each worktree's
//!   learned creation time and latest positive observation, and each sticky path's last
//!   successful resolution. No TTL, invalidation, failed probe or change of the known set clears
//!   it. An entry changes only on a later success, or when an affirmative observation ends what
//!   it describes: once a project's whole topology is known — a successful listing plus every
//!   toplevel this gather resolved in it — a worktree neither names any more has ended, listed
//!   before or not, provided that listing was sampled after the worktree was last observed; its
//!   creation time, facts, answers and cut mark are retired ([`WorktreeLaneState::settle`]); a
//!   project leaving the known set for an affirmative reason retires everything of it
//!   ([`WorktreeLaneState::drop_projects`]).
//!
//! No clock is read here except through the probe's runner ([`GitRunner::now`]), against the
//! lane deadline the caller passes in; ages are injected monotonic time.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use agentlemancer_core::domain::{ChamberId, CryptId, Timestamp};
use agentlemancer_core::git_facts::{
    BaseBranch, BranchName, ChamberEntry, CommitSummary, FolderPresence, GitAnswer, Listing,
    MergeState, Oid, RemoteName,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;

use crate::worktree_probe::{
    ChamberFactReport, ChamberFactRequest, ChamberProbe, Fact, GitRunner, LaneBudget, PriorAnswers,
    RefsReport, StatusAnswers, WorktreeProbe,
};

/// How long a project's refs-lane report is served before the lane asks git again.
pub const REFS_FRESHNESS_MILLIS: u64 = 5_000;

/// How long a worktree's whole fact-lane report is served before the lane asks git again. It is
/// a refresh interval, not an expiry: the report stands until a whole new one replaces it.
pub const FACTS_TTL_MILLIS: u64 = 10_000;

/// The most worktrees the fact lane asks git about in one gather.
pub const FACT_ROWS_PER_GATHER: usize = 4;

/// The fact lane's absolute deadline per gather, in milliseconds.
pub const FACT_LANE_DEADLINE_MILLIS: u64 = 100;

/// Reads a worktree's folder presence and creation time. Production is [`FsMetadata`]; tests
/// count calls through their own implementation.
pub trait WorktreeMetadata {
    /// Whether the folder is there (`ADR-0032` "folder exists").
    fn folder(&self, path: &Path, at: ElapsedMillis) -> GitAnswer<FolderPresence>;
    /// The admin directory's birth time; `main` rows have none.
    fn created(&self, path: &Path, main: bool, at: ElapsedMillis) -> GitAnswer<Timestamp>;
}

/// The production [`WorktreeMetadata`]: the filesystem reads of [`crate::worktree_probe`].
#[derive(Debug, Clone, Copy, Default)]
pub struct FsMetadata;

impl WorktreeMetadata for FsMetadata {
    fn folder(&self, path: &Path, at: ElapsedMillis) -> GitAnswer<FolderPresence> {
        crate::worktree_probe::folder_presence(path, at)
    }

    fn created(&self, path: &Path, main: bool, at: ElapsedMillis) -> GitAnswer<Timestamp> {
        crate::worktree_probe::created(path, main, at)
    }
}

/// What the refs lane says about one project this gather: its listing (fresh, retained stale, or
/// never), and the rest of its report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefsObservation {
    /// The listing, with the retained topology applied.
    pub listing: Listing,
    /// The report the facts are read from (its own `listing` field is the raw call result).
    pub report: RefsReport,
}

/// One worktree the fact lane may ask about, in plan order.
#[derive(Debug, Clone)]
pub struct FactRow {
    /// The worktree's path.
    pub chamber: ChamberId,
    /// Its project.
    pub crypt: CryptId,
    /// Its sampled `HEAD`, when a listing entry gave one.
    pub head: Option<Oid>,
    /// Its branch, when a listing entry gave one.
    pub branch: Option<BranchName>,
    /// A bare hub's own entry (asked nothing: it has no working tree).
    pub bare: bool,
}

/// Everything a cached fact report was read from. A report is served only while the refs lane
/// still samples exactly this: a branch switch or a new base at the same commits changes which
/// answer applies (`ADR-0032`: an empty-vs-merged answer is not keyed by tips alone, and only the
/// base itself is "is the base"), and a shallow answer other than Known `false` makes every graph
/// answer Unknown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FactKey {
    head: Option<Oid>,
    branch: Option<BranchName>,
    bare: bool,
    /// The shallow answer's value; `None` when it is not Known.
    shallow: Option<bool>,
    /// The base's name, source and tip; `None` when no base is Known.
    base: Option<BaseBranch>,
    branch_tip: Option<Oid>,
    /// Each remote holding the branch, its tip, and whether the fact lane asks its ahead/behind.
    remotes: Vec<(RemoteName, Oid, bool)>,
}

/// One cached refs-lane report.
#[derive(Debug, Clone)]
struct CachedRefs {
    sampled: ElapsedMillis,
    generation: u64,
    report: RefsReport,
}

/// One kept fact-lane report: the last whole one, read from `key`.
#[derive(Debug, Clone)]
struct CachedFacts {
    crypt: CryptId,
    key: FactKey,
    learned: ElapsedMillis,
    report: ChamberFactReport,
}

/// A row's last attempt the lane deadline cut short, about `key`, and the instant the row has
/// waited since for a whole answer: the attempt's own instant when it had the whole lane (it was
/// the first row the gather asked), otherwise what the row waited since before it — a cut that
/// only got what earlier rows left does not move a row to the back.
#[derive(Debug, Clone)]
struct CutAttempt {
    crypt: CryptId,
    key: FactKey,
    since: ElapsedMillis,
}

/// The retained topology (`ADR-0032`, step0-r2 F-4).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RetainedTopology {
    listings: BTreeMap<CryptId, (Vec<ChamberEntry>, ElapsedMillis)>,
    /// Each worktree's learned creation time, with the project it was learned for.
    created: BTreeMap<ChamberId, (CryptId, GitAnswer<Timestamp>)>,
    /// Each observed worktree's latest positive observation, with its project: the sample of
    /// the latest listing naming it, or the latest gather that resolved a folder to it. Only a
    /// successful listing sampled after it can observe the worktree's end.
    proven: BTreeMap<ChamberId, (CryptId, ElapsedMillis)>,
    resolutions: BTreeMap<PathBuf, CryptId>,
}

/// The worker-owned memory of both lanes. Cloned per gather; the accepted clone replaces the
/// previous one only when the UI accepts that gather (`ADR-0024` D3).
#[derive(Debug, Clone, Default)]
pub struct WorktreeLaneState {
    refs: BTreeMap<CryptId, CachedRefs>,
    facts: BTreeMap<ChamberId, CachedFacts>,
    retained: RetainedTopology,
    /// Each row's last attempt the lane deadline cut, while no whole answer has replaced it. A
    /// due row waits since its kept answer was learned or since its last attempt that had the
    /// whole lane, and the longest waiting is asked first: a row that keeps exhausting even the
    /// whole lane goes to the back after each try, so it cannot starve the others, and a row cut
    /// with what others left reaches the front (`ADR-0032`: bounded lanes, eventual
    /// observation).
    cut: BTreeMap<ChamberId, CutAttempt>,
    /// Each row's answers per fact, under what each was read from (bugfix-2 D3). Only decides
    /// which calls a due row can skip; the served report is still `facts`' (R24).
    answers: BTreeMap<ChamberId, RowAnswers>,
}

/// What one gather's fact lane did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactLaneOutcome {
    /// One report per row answered this gather, from git or from the cache.
    pub reports: BTreeMap<ChamberId, ChamberFactReport>,
    /// How many rows git was asked about (never more than [`FACT_ROWS_PER_GATHER`]).
    pub probed: usize,
    /// The rows whose attempt this gather the lane deadline cut (a call killed by it or refused
    /// because it was spent); every other row asked this gather was answered whole.
    pub cut: BTreeSet<ChamberId>,
}

impl WorktreeLaneState {
    /// The refs lane for one project: the cached report while it is fresh and the invalidation
    /// `generation` has not moved, otherwise a new one from git. A successful listing replaces
    /// the retained one; a failed one falls back to it, marked stale, or reads "never".
    pub fn refs<R: GitRunner>(
        &mut self,
        probe: &WorktreeProbe<R>,
        root: &CryptId,
        now: ElapsedMillis,
        generation: u64,
    ) -> RefsObservation {
        let cached = self.refs.get(root).filter(|cached| {
            cached.generation == generation
                && now.as_u64().saturating_sub(cached.sampled.as_u64()) < REFS_FRESHNESS_MILLIS
        });
        let (report, sampled) = if let Some(cached) = cached {
            (cached.report.clone(), cached.sampled)
        } else {
            let report = probe.probe_refs(root.as_path(), now);
            // Only a report whose every call answered is reused; a failure is asked again on
            // the next gather, never served from memory.
            let complete = report.listing.is_ok()
                && matches!(report.shallow, GitAnswer::Known { .. })
                && matches!(report.branches, GitAnswer::Known { .. });
            if complete {
                self.refs.insert(
                    root.clone(),
                    CachedRefs {
                        sampled: now,
                        generation,
                        report: report.clone(),
                    },
                );
            } else {
                self.refs.remove(root);
            }
            (report, now)
        };
        let listing = match &report.listing {
            Ok(entries) => {
                self.retained
                    .listings
                    .insert(root.clone(), (entries.clone(), sampled));
                Listing::Fresh {
                    entries: entries.clone(),
                    sampled,
                }
            }
            Err(failed) => match self.retained.listings.get(root) {
                Some((last, last_sampled)) => Listing::Stale {
                    last: last.clone(),
                    last_sampled: *last_sampled,
                    failed: failed.clone(),
                },
                None => Listing::Never {
                    failed: failed.clone(),
                },
            },
        };
        RefsObservation { listing, report }
    }

    /// Folder presence and creation time for one drawn row of `crypt`. A learned creation time
    /// is retained: it is read until it is known once, and then kept, so a later failed read
    /// never moves the row (`ADR-0031` "The list"), until the worktree's end is observed.
    pub fn metadata<M: WorktreeMetadata + ?Sized>(
        &mut self,
        metadata: &M,
        crypt: &CryptId,
        path: &ChamberId,
        main: bool,
        now: ElapsedMillis,
    ) -> (GitAnswer<FolderPresence>, GitAnswer<Timestamp>) {
        let folder = metadata.folder(path.as_path(), now);
        let created = if let Some((_, known)) = self.retained.created.get(path) {
            known.clone()
        } else {
            let read = metadata.created(path.as_path(), main, now);
            if matches!(read, GitAnswer::Known { .. }) {
                self.retained
                    .created
                    .insert(path.clone(), (crypt.clone(), read.clone()));
            }
            read
        };
        (folder, created)
    }

    /// The creation time this state retains for `path`, or [`GitAnswer::NotAsked`].
    #[must_use]
    pub fn retained_created(&self, path: &ChamberId) -> GitAnswer<Timestamp> {
        self.retained
            .created
            .get(path)
            .map_or(GitAnswer::NotAsked, |(_, created)| created.clone())
    }

    /// Records a path's successful resolution to its repository root: a sticky path's, or a
    /// Raised Card's root, which accepting the gather makes sticky.
    pub fn retain_resolution(&mut self, path: &Path, root: &CryptId) {
        self.retained
            .resolutions
            .insert(path.to_path_buf(), root.clone());
    }

    /// A sticky path's last successful resolution, for a gather whose own resolution failed.
    #[must_use]
    pub fn retained_resolution(&self, path: &Path) -> Option<&CryptId> {
        self.retained.resolutions.get(path)
    }

    /// Drops everything retained about projects that left the known set for an affirmative
    /// reason (`ADR-0031` "Which projects exist"): their listings, resolutions and refs, and
    /// every worktree's creation time, facts and lane position learned for them.
    pub fn drop_projects(&mut self, gone: &BTreeSet<CryptId>) {
        if gone.is_empty() {
            return;
        }
        self.retained
            .listings
            .retain(|root, _| !gone.contains(root));
        self.retained
            .resolutions
            .retain(|_, root| !gone.contains(root));
        self.retained
            .created
            .retain(|_, (crypt, _)| !gone.contains(crypt));
        self.retained
            .proven
            .retain(|_, (crypt, _)| !gone.contains(crypt));
        self.refs.retain(|root, _| !gone.contains(root));
        self.facts.retain(|_, cached| !gone.contains(&cached.crypt));
        self.cut.retain(|_, cut| !gone.contains(&cut.crypt));
        self.answers.retain(|_, row| !gone.contains(&row.crypt));
    }

    /// Settles what is retained about `root`'s worktrees against this gather's complete topology
    /// (`ADR-0031` "Which worktrees get a row"), once both halves of it are known: the project's
    /// `listing` with `listed`, the paths it names, and `resolved`, every toplevel a folder
    /// resolved to inside the project this gather (a Raised Card's, a live Session's, a sticky
    /// path's). Each worktree either holds is recorded as observed: at the listing's sample, or
    /// at `now` when this gather resolved it.
    ///
    /// A worktree learned for `root` that neither holds any more has ended, whether or not a
    /// listing ever named it, only when the listing succeeded **and** was sampled after the
    /// worktree's latest observation: its creation time, cached facts, cut mark and observation
    /// are retired, so a worktree later made at its path is a new one. A cached listing is
    /// served as fresh with its own older sample, and a sample taken before the worktree was
    /// last seen says nothing about its end. Nothing ends while the listing fails, or while a
    /// folder inside the path whose resolution could not be read this gather (`unread`) may
    /// still prove it.
    pub fn settle(
        &mut self,
        root: &CryptId,
        listing: &Listing,
        listed: &BTreeSet<ChamberId>,
        resolved: &BTreeSet<ChamberId>,
        unread: &[&Path],
        now: ElapsedMillis,
    ) {
        let listed_at = match listing {
            Listing::Fresh { sampled, .. } => Some(*sampled),
            Listing::Stale { last_sampled, .. } => Some(*last_sampled),
            Listing::Never { .. } => None,
        };
        let observations = listed
            .iter()
            .filter_map(|path| Some((path, listed_at?)))
            .chain(resolved.iter().map(|path| (path, now)));
        for (path, at) in observations {
            match self.retained.proven.get_mut(path) {
                Some((crypt, latest)) if crypt == root => *latest = (*latest).max(at),
                Some(other) => *other = (root.clone(), at),
                None => {
                    self.retained
                        .proven
                        .insert(path.clone(), (root.clone(), at));
                }
            }
        }
        let Listing::Fresh { sampled, .. } = listing else {
            return;
        };
        let unread_in = |path: &ChamberId| {
            unread
                .iter()
                .any(|folder| folder.starts_with(path.as_path()))
        };
        let proven = &self.retained.proven;
        let ended = |path: &ChamberId| {
            !unread_in(path) && proven.get(path).is_none_or(|(_, latest)| latest < sampled)
        };
        self.retained
            .created
            .retain(|path, (crypt, _)| crypt != root || !ended(path));
        self.facts
            .retain(|path, cached| cached.crypt != *root || !ended(path));
        self.cut
            .retain(|path, cut| cut.crypt != *root || !ended(path));
        self.answers
            .retain(|path, row| row.crypt != *root || !ended(path));
        self.retained.proven.retain(|path, (crypt, latest)| {
            crypt != root || unread_in(path) || *latest >= *sampled
        });
    }

    /// The fact lane: every row in `rows` (plan order) is answered from its kept whole report
    /// without asking git while that report is younger than [`FACTS_TTL_MILLIS`]; a report read
    /// from anything other than what the refs lane samples now is dropped first. Otherwise at
    /// most [`FACT_ROWS_PER_GATHER`] due rows are asked under one absolute `deadline`, each call
    /// given `min(CALL_TIMEOUT, remaining)` on the probe's clock (R24):
    /// - rows never attempted for what they now sample are asked first, in plan order;
    /// - then every other due row, longest waiting first: a row waits since its kept report was
    ///   learned or since its last attempt that had the whole lane (it was asked first in its
    ///   gather), and a cut that only got what earlier rows left does not reset that; at the same
    ///   instant a row with no whole answer goes first, then the older whole answer, then plan
    ///   order. A row that keeps exhausting even the whole lane goes to the back after each try,
    ///   so it cannot starve the others; a row cut with what others left waits its way to the
    ///   front and is then asked with the whole lane.
    ///
    /// Answers are also kept per fact, under the OIDs each was read from (bugfix-2 D3): a Known
    /// graph or history answer while its key holds, status, the reflog merge and every Unknown for
    /// [`FACTS_TTL_MILLIS`] from when it was asked. A due row without a whole report is offered
    /// every answer it holds, so a cut resumes and asks only what is missing; a refresh is offered
    /// only what is still fresh. A kept whole report's age is its oldest refreshing answer's.
    ///
    /// A row whose every asked call answered gets that whole report, which replaces the kept one,
    /// Unknowns included. A row the deadline cut or the lane did not reach gets its kept report,
    /// with the instants it was learned; without one, a cut row's cut facts read Unknown with the
    /// deadline's reason, and an unreached row reads the answers it holds per fact (no report,
    /// its facts not asked, when it holds none). A row assembled wholly from held answers costs
    /// no row of the lane.
    pub fn facts<R: GitRunner>(
        &mut self,
        probe: &WorktreeProbe<R>,
        rows: &[FactRow],
        refs: &BTreeMap<CryptId, RefsReport>,
        now: ElapsedMillis,
        deadline: Instant,
    ) -> FactLaneOutcome {
        let mut outcome = FactLaneOutcome::default();
        let mut due: Vec<(&FactRow, &RefsReport, FactKey, RowKeys)> = Vec::new();
        for row in rows {
            let Some(report) = refs.get(&row.crypt) else {
                continue;
            };
            let key = fact_key(row, report);
            let keys = RowKeys::of(row, report);
            if let Some(answers) = self.answers.get_mut(&row.chamber) {
                answers.retain_matching(&keys);
            }
            if self
                .facts
                .get(&row.chamber)
                .is_some_and(|cached| cached.key != key)
            {
                self.facts.remove(&row.chamber);
            }
            if self.cut.get(&row.chamber).is_some_and(|cut| cut.key != key) {
                self.cut.remove(&row.chamber);
            }
            if let Some(cached) = self.facts.get(&row.chamber)
                && now.as_u64().saturating_sub(cached.learned.as_u64()) < FACTS_TTL_MILLIS
            {
                outcome
                    .reports
                    .insert(row.chamber.clone(), cached.report.clone());
                continue;
            }
            due.push((row, report, key, keys));
        }
        // Stable: equal keys keep plan order.
        due.sort_by_key(|(row, _, _, _)| self.ask_order(&row.chamber));
        // Whether a row of this gather has asked git yet: the next attempt has the whole lane
        // only while none has.
        let mut lane_used = false;
        for (row, report, key, keys) in due {
            let request = ChamberFactRequest {
                path: row.chamber.as_path(),
                head: row.head.as_ref(),
                branch: row.branch.as_ref(),
                bare: row.bare,
                refs: report,
            };
            if outcome.probed >= FACT_ROWS_PER_GATHER || probe.now() >= deadline {
                if let Some(report) =
                    self.unreached_report(probe, &row.chamber, &request, &keys, now)
                {
                    outcome.reports.insert(row.chamber.clone(), report);
                }
                continue;
            }
            let whole_lane = !lane_used;
            // Missing before stale: a row without a whole report is offered every answer it
            // holds, so a cut resumes; a refresh is offered only what is still fresh.
            let completion = !self.facts.contains_key(&row.chamber);
            let prior = self
                .answers
                .get(&row.chamber)
                .map(|answers| answers.offer(&keys, now, completion))
                .unwrap_or_default();
            let attempt = probe.resume_chamber(&request, &prior, LaneBudget::until(deadline), now);
            if !attempt.asked.is_empty() {
                lane_used = true;
                outcome.probed += 1;
            }
            let answers = self
                .answers
                .entry(row.chamber.clone())
                .or_insert_with(|| RowAnswers::new(row.crypt.clone()));
            answers.store(&attempt, &keys, now, whole_lane);
            let whole = attempt.asked.iter().all(|(_, cut)| !cut);
            let served = if whole {
                self.cut.remove(&row.chamber);
                self.facts.insert(
                    row.chamber.clone(),
                    CachedFacts {
                        crypt: row.crypt.clone(),
                        key,
                        learned: answers.oldest_refreshing().unwrap_or(now),
                        report: attempt.report.clone(),
                    },
                );
                attempt.report
            } else {
                outcome.cut.insert(row.chamber.clone());
                let since = self.cut_since(&row.chamber, whole_lane, now);
                self.cut.insert(
                    row.chamber.clone(),
                    CutAttempt {
                        crypt: row.crypt.clone(),
                        key,
                        since,
                    },
                );
                self.facts
                    .get(&row.chamber)
                    .map_or(attempt.report, |cached| cached.report.clone())
            };
            outcome.reports.insert(row.chamber.clone(), served);
        }
        outcome
    }

    /// What a due row the lane did not reach this gather reads: its kept whole report; without
    /// one, the answers it holds per fact (never not asked about what it holds, so a backed-off
    /// fact keeps its reason); without any, nothing.
    fn unreached_report<R: GitRunner>(
        &self,
        probe: &WorktreeProbe<R>,
        chamber: &ChamberId,
        request: &ChamberFactRequest<'_>,
        keys: &RowKeys,
        now: ElapsedMillis,
    ) -> Option<ChamberFactReport> {
        if let Some(cached) = self.facts.get(chamber) {
            return Some(cached.report.clone());
        }
        let answers = self.answers.get(chamber).filter(|row| !row.is_empty())?;
        Some(probe.recall_chamber(request, &answers.offer(keys, now, true), now))
    }

    /// The instant a row cut now waits since: now when its attempt had the whole lane, otherwise
    /// what it waited since before — a cut with what others left does not move it to the back.
    fn cut_since(
        &self,
        chamber: &ChamberId,
        whole_lane: bool,
        now: ElapsedMillis,
    ) -> ElapsedMillis {
        if whole_lane {
            return now;
        }
        self.cut
            .get(chamber)
            .map(|cut| cut.since)
            .or_else(|| self.facts.get(chamber).map(|cached| cached.learned))
            .unwrap_or(now)
    }

    /// Where a due row stands in the fact lane's order: the instant it waits since (`None`,
    /// first, when it was never attempted for what it samples now), then its kept report's
    /// instant (`None`, first, when it has none). Both stores hold only entries about the row's
    /// current key.
    fn ask_order(&self, chamber: &ChamberId) -> (Option<ElapsedMillis>, Option<ElapsedMillis>) {
        let learned = self.facts.get(chamber).map(|cached| cached.learned);
        let waiting = self.cut.get(chamber).map(|cut| cut.since).or(learned);
        (waiting, learned)
    }
}

/// The per-fact keys of one row, built from what the refs lane samples now: the OIDs each answer
/// reads (`ADR-0032`). A graph slot is offered only while the shallow answer is Known `false`
/// (`graph`), but it is not dropped while history is shallow: unshallowing only adds history, so
/// an answer read from complete history is servable again once it is complete again.
#[derive(Debug, Clone)]
struct RowKeys {
    head: Option<Oid>,
    /// The shallow answer is Known `false`: graph answers may be offered.
    graph: bool,
    /// The branch, when the row has one, with its sampled tip.
    branch: Option<(BranchName, Oid)>,
    /// `in_base`'s (target, base tip): the target is the branch's tip, or `HEAD` when detached.
    in_base: Option<(Oid, Oid)>,
    /// Lines' (`HEAD`, base tip).
    lines: Option<(Oid, Oid)>,
    /// Per remote holding the branch: (branch tip, remote tip). The probe consults one only for
    /// a remote whose ahead/behind the refs lane left unasked.
    ahead_behind: BTreeMap<RemoteName, (Oid, Oid)>,
}

impl RowKeys {
    fn of(row: &FactRow, report: &RefsReport) -> Self {
        let branch_facts = row
            .branch
            .as_ref()
            .and_then(|name| Some((name, report.branches.value()?.get(name)?)));
        let base_tip = report.base.value().map(|base| base.tip.clone());
        let target = match (&row.branch, branch_facts) {
            (Some(_), Some((_, facts))) => Some(facts.tip.clone()),
            (Some(_), None) => None,
            (None, _) => row.head.clone(),
        };
        Self {
            head: row.head.clone(),
            graph: matches!(report.shallow, GitAnswer::Known { value: false, .. }),
            branch: branch_facts.map(|(name, facts)| (name.clone(), facts.tip.clone())),
            in_base: target.zip(base_tip.clone()),
            lines: row.head.clone().zip(base_tip),
            ahead_behind: branch_facts
                .map(|(_, facts)| {
                    facts
                        .pushed
                        .iter()
                        .map(|pushed| {
                            (
                                pushed.remote.clone(),
                                (facts.tip.clone(), pushed.tip.clone()),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// The merge key an `in_base` answer leads to: the reflog path when it is Known `true` on a
    /// branch, the landed path when it is Known `false`; none otherwise (the merge is derived).
    fn merge(&self, in_base: &GitAnswer<bool>) -> Option<MergeKey> {
        let (target, base_tip) = self.in_base.clone()?;
        match in_base {
            GitAnswer::Known { value: true, .. } => {
                let (branch, tip) = self.branch.clone()?;
                Some(MergeKey::Reflog { branch, tip })
            }
            GitAnswer::Known { value: false, .. } => Some(MergeKey::Landed {
                tip: target,
                base_tip,
            }),
            GitAnswer::Unknown(_) | GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => None,
        }
    }
}

/// What a kept merge answer was read from: the landed path reads the tips; the reflog path reads
/// a branch's reflog, so it is keyed by the branch too and always refreshed (`ADR-0032`).
#[derive(Debug, Clone, PartialEq, Eq)]
enum MergeKey {
    Landed { tip: Oid, base_tip: Oid },
    Reflog { branch: BranchName, tip: Oid },
}

/// One kept answer and what it was read from.
#[derive(Debug, Clone)]
struct Kept<K, T> {
    key: K,
    answer: T,
    /// When git was asked: the Known's `learned`, the Unknown's `at`.
    asked: ElapsedMillis,
    /// A Known graph or history answer: kept while `key` holds, never refreshed.
    lasting: bool,
    /// Kept by the back-off (bugfix-2 D3): the deadline cut it when it had the whole lane.
    backed_off: bool,
}

/// Marks a kept slot as backed off.
fn mark<K, T>(slot: Option<&mut Kept<K, T>>) {
    if let Some(slot) = slot {
        slot.backed_off = true;
    }
}

impl<K: PartialEq, T: Clone> Kept<K, T> {
    fn new(key: K, answer: T, asked: ElapsedMillis, lasting: bool) -> Self {
        Self {
            key,
            answer,
            asked,
            lasting,
            backed_off: false,
        }
    }

    /// The answer, when it may be offered at `now`: fresh, or stale too when `stale` allows.
    fn offer(&self, now: ElapsedMillis, stale: bool) -> Option<T> {
        let fresh =
            self.lasting || now.as_u64().saturating_sub(self.asked.as_u64()) < FACTS_TTL_MILLIS;
        (fresh || stale).then(|| self.answer.clone())
    }

    /// When this answer is asked again: `None` for a lasting one.
    fn refreshing(&self) -> Option<ElapsedMillis> {
        (!self.lasting).then_some(self.asked)
    }
}

/// Whether a slot's key is `key`; a slot without a key to match is dropped.
fn holds<K: PartialEq, T>(slot: Option<&Kept<K, T>>, key: Option<&K>) -> bool {
    slot.is_some_and(|slot| key.is_some_and(|key| slot.key == *key))
}

/// A kept pair of counts read from two OIDs: lines changed, or ahead/behind.
type KeptCounts = Kept<(Oid, Oid), GitAnswer<(u32, u32)>>;

/// Each row's answers per fact, with what each was read from (bugfix-2 D3): the memory that lets
/// a cut row resume and a refresh ask only what expires.
#[derive(Debug, Clone)]
struct RowAnswers {
    crypt: CryptId,
    status: Option<Kept<Option<Oid>, StatusAnswers>>,
    in_base: Option<Kept<(Oid, Oid), GitAnswer<bool>>>,
    merge: Option<Kept<MergeKey, GitAnswer<MergeState>>>,
    lines: Option<KeptCounts>,
    ahead_behind: BTreeMap<RemoteName, KeptCounts>,
    last_commit: Option<Kept<Oid, GitAnswer<CommitSummary>>>,
}

impl RowAnswers {
    const fn new(crypt: CryptId) -> Self {
        Self {
            crypt,
            status: None,
            in_base: None,
            merge: None,
            lines: None,
            ahead_behind: BTreeMap::new(),
            last_commit: None,
        }
    }

    fn is_empty(&self) -> bool {
        self.status.is_none()
            && self.in_base.is_none()
            && self.merge.is_none()
            && self.lines.is_none()
            && self.ahead_behind.is_empty()
            && self.last_commit.is_none()
    }

    /// Drops every slot read from anything the refs lane no longer samples.
    fn retain_matching(&mut self, keys: &RowKeys) {
        if !holds(self.status.as_ref(), Some(&keys.head)) {
            self.status = None;
        }
        if !holds(self.in_base.as_ref(), keys.in_base.as_ref()) {
            self.in_base = None;
        }
        let merge_key = self
            .in_base
            .as_ref()
            .and_then(|in_base| keys.merge(&in_base.answer));
        if !holds(self.merge.as_ref(), merge_key.as_ref()) {
            self.merge = None;
        }
        if !holds(self.lines.as_ref(), keys.lines.as_ref()) {
            self.lines = None;
        }
        self.ahead_behind
            .retain(|remote, kept| keys.ahead_behind.get(remote) == Some(&kept.key));
        if !holds(self.last_commit.as_ref(), keys.head.as_ref()) {
            self.last_commit = None;
        }
    }

    /// The answers to offer a probe at `now` (every slot matches `keys`): fresh ones, and stale
    /// ones too when `stale`. Graph answers only while history is complete (`keys.graph`); the
    /// merge only with the `in_base` it was read by.
    fn offer(&self, keys: &RowKeys, now: ElapsedMillis, stale: bool) -> PriorAnswers {
        let status = self.status.as_ref().and_then(|kept| kept.offer(now, stale));
        let last_commit = self
            .last_commit
            .as_ref()
            .and_then(|kept| kept.offer(now, stale));
        if !keys.graph {
            return PriorAnswers {
                status,
                last_commit,
                ..PriorAnswers::default()
            };
        }
        let in_base = self
            .in_base
            .as_ref()
            .and_then(|kept| kept.offer(now, stale));
        let merge = in_base
            .as_ref()
            .filter(|in_base| holds(self.merge.as_ref(), keys.merge(in_base).as_ref()))
            .and_then(|_| self.merge.as_ref()?.offer(now, stale));
        PriorAnswers {
            status,
            in_base,
            merge,
            lines: self.lines.as_ref().and_then(|kept| kept.offer(now, stale)),
            ahead_behind: self
                .ahead_behind
                .iter()
                .filter_map(|(remote, kept)| Some((remote.clone(), kept.offer(now, stale)?)))
                .collect(),
            last_commit,
        }
    }

    /// Keeps every fact `attempt` asked and the deadline did not cut, under its key, asked at
    /// `now`; a Known graph or history answer lasts while its key holds.
    ///
    /// A cut fact is kept — as its deadline Unknown, backed off (bugfix-2 D3) — only when it
    /// provably had the lane to itself: the attempt had the whole lane (`whole_lane`) and the fact
    /// is the first one it asked. A cut of a fact already backed off re-arms it, whatever the
    /// attempt's position. It is asked again once per TTL, like any Unknown, and an answer or a
    /// new key clears it.
    fn store(
        &mut self,
        attempt: &ChamberProbe,
        keys: &RowKeys,
        now: ElapsedMillis,
        whole_lane: bool,
    ) {
        let facts = &attempt.report.facts;
        for (index, (fact, cut)) in attempt.asked.iter().enumerate() {
            let backed_off =
                *cut && ((whole_lane && index == 0) || self.is_backed_off(fact, keys, attempt));
            if *cut && !backed_off {
                continue;
            }
            match fact {
                Fact::Status => {
                    self.status = Some(Kept::new(
                        keys.head.clone(),
                        (
                            facts.changed.clone(),
                            facts.untracked.clone(),
                            facts.conflicted.clone(),
                        ),
                        now,
                        false,
                    ));
                }
                Fact::InBase => {
                    self.in_base = keys.in_base.clone().map(|key| {
                        let lasting = known(&attempt.in_base);
                        Kept::new(key, attempt.in_base.clone(), now, lasting)
                    });
                }
                Fact::Merge => {
                    self.merge = keys.merge(&attempt.in_base).map(|key| {
                        let lasting = matches!(key, MergeKey::Landed { .. }) && known(&facts.merge);
                        Kept::new(key, facts.merge.clone(), now, lasting)
                    });
                }
                Fact::Lines => {
                    self.lines = keys
                        .lines
                        .clone()
                        .map(|key| Kept::new(key, facts.lines.clone(), now, known(&facts.lines)));
                }
                Fact::AheadBehind(remote) => {
                    let answer = attempt
                        .report
                        .ahead_behind
                        .iter()
                        .find(|(name, _)| name == remote)
                        .map(|(_, answer)| answer.clone());
                    if let (Some(key), Some(answer)) =
                        (keys.ahead_behind.get(remote).cloned(), answer)
                    {
                        let lasting = known(&answer);
                        self.ahead_behind
                            .insert(remote.clone(), Kept::new(key, answer, now, lasting));
                    }
                }
                Fact::LastCommit => {
                    self.last_commit = keys.head.clone().map(|key| {
                        let lasting = known(&facts.last_commit);
                        Kept::new(key, facts.last_commit.clone(), now, lasting)
                    });
                }
            }
            if backed_off {
                self.mark_backed_off(fact);
            }
        }
        // A merge read by an `in_base` this attempt replaced is no longer the row's.
        let merge_key = self
            .in_base
            .as_ref()
            .and_then(|in_base| keys.merge(&in_base.answer));
        if !holds(self.merge.as_ref(), merge_key.as_ref()) {
            self.merge = None;
        }
    }

    /// Whether `fact`'s slot, about what the attempt read, is backed off.
    fn is_backed_off(&self, fact: &Fact, keys: &RowKeys, attempt: &ChamberProbe) -> bool {
        match fact {
            Fact::Status => self.status.as_ref().is_some_and(|kept| kept.backed_off),
            Fact::InBase => self.in_base.as_ref().is_some_and(|kept| kept.backed_off),
            Fact::Merge => {
                let key = keys.merge(&attempt.in_base);
                holds(self.merge.as_ref(), key.as_ref())
                    && self.merge.as_ref().is_some_and(|kept| kept.backed_off)
            }
            Fact::Lines => self.lines.as_ref().is_some_and(|kept| kept.backed_off),
            Fact::AheadBehind(remote) => self
                .ahead_behind
                .get(remote)
                .is_some_and(|kept| kept.backed_off),
            Fact::LastCommit => self
                .last_commit
                .as_ref()
                .is_some_and(|kept| kept.backed_off),
        }
    }

    /// Marks the slot `store` just wrote for `fact` as backed off.
    fn mark_backed_off(&mut self, fact: &Fact) {
        match fact {
            Fact::Status => mark(self.status.as_mut()),
            Fact::InBase => mark(self.in_base.as_mut()),
            Fact::Merge => mark(self.merge.as_mut()),
            Fact::Lines => mark(self.lines.as_mut()),
            Fact::AheadBehind(remote) => mark(self.ahead_behind.get_mut(remote)),
            Fact::LastCommit => mark(self.last_commit.as_mut()),
        }
    }

    /// The oldest instant among the answers that are asked again (status, the reflog merge,
    /// every Unknown): a whole report assembled from them is due when the first of them is.
    fn oldest_refreshing(&self) -> Option<ElapsedMillis> {
        let status = self.status.as_ref().and_then(Kept::refreshing);
        let in_base = self.in_base.as_ref().and_then(Kept::refreshing);
        let merge = self.merge.as_ref().and_then(Kept::refreshing);
        let lines = self.lines.as_ref().and_then(Kept::refreshing);
        let last_commit = self.last_commit.as_ref().and_then(Kept::refreshing);
        [status, in_base, merge, lines, last_commit]
            .into_iter()
            .flatten()
            .chain(self.ahead_behind.values().filter_map(Kept::refreshing))
            .min()
    }
}

/// Whether an answer is Known.
const fn known<T>(answer: &GitAnswer<T>) -> bool {
    matches!(answer, GitAnswer::Known { .. })
}

/// Everything in the refs report a row's facts were read from.
fn fact_key(row: &FactRow, report: &RefsReport) -> FactKey {
    let branch = row
        .branch
        .as_ref()
        .and_then(|name| report.branches.value()?.get(name));
    FactKey {
        head: row.head.clone(),
        branch: row.branch.clone(),
        bare: row.bare,
        shallow: report.shallow.value().copied(),
        base: report.base.value().cloned(),
        branch_tip: branch.map(|facts| facts.tip.clone()),
        remotes: branch
            .map(|facts| {
                facts
                    .pushed
                    .iter()
                    .map(|pushed| {
                        (
                            pushed.remote.clone(),
                            pushed.tip.clone(),
                            matches!(pushed.ahead_behind, GitAnswer::NotAsked),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}
