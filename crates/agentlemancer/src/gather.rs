//! One tick's crossing of every port, with **zero decisions**.
//!
//! Deliberately trivial glue (ARCHITECTURE.md "Threads"): this module asks each port
//! what it sees, stamps the tick and the wall clock, and bundles the answers into a
//! [`TickSnapshot`]. Every judgement — what is fresh, what is alive, what state a Card is in —
//! belongs to `reconcile`, which is pure and testable; anything decided here would be decided
//! where it could not be property-tested.
//!
//! # Degradation is data, and a tick is never skipped
//!
//! No port failure aborts a pass. A mux that will not answer, a tty whose processes cannot be
//! listed, a `git` that is missing — each becomes a value in the snapshot ([`PortReach`],
//! [`RepoOutcome::Unresolved`]) that `reconcile` weighs before it concludes anything from an
//! absence. That is what keeps a `wezterm cli` timeout from reading as "every agent exited"
//! (`docs/acceptance/detection.feature`: "the previous card list remains visible / a degradation
//! notice is surfaced / no card state was fabricated").
//!
//! The one inference this module *does* make is the honest half of that rule: **when the panes
//! could not be read, the process table's reach is `Unreadable` too**. Not because inspecting
//! failed, but because the ttys worth inspecting are learned from the panes — so an empty
//! process list would otherwise be a positive claim that nothing is running anywhere. Recording
//! what could be looked at is not deciding what it means.
//!
//! # Which processes are observed
//!
//! Two questions, asked of the same port, because one of them cannot be asked per tty:
//!
//! 1. **Every process on every pane's tty** — the panes name the ttys, each tty is asked about
//!    once. This is the whole input to every rule that joins a process to a *pane*.
//! 2. **Every tty-less process this pass could attribute to a Harness** — a detached or
//!    background agent (`claude bg-pty-host`, a scripted run) has no controlling terminal, sits on
//!    nobody's tty, and was therefore in nobody's listing: its Session's own store could name its
//!    pid and `reconcile`'s Rule L1 had nothing to confirm it against, so a Session that was
//!    running perfectly well had no liveness path at all.
//!
//! The second listing is **narrowed to the processes this pass attributed** to a supported
//! Harness, and that narrowing is stated rather than silent. It is not a judgement about Sessions
//! — attribution is `agentlemancer_system::ps`'s published rule, applied by the same funnel that
//! attributes everything else — but it is a scope, and it is chosen for two reasons. A machine
//! runs hundreds of tty-less processes (761 on the machine this was written against), whose
//! command lines would be carried into every tick's snapshot for nothing. And Rule L1 asks "is the
//! pid this Session's store named still running?"; answering it from *every* process on the
//! machine would let a recycled pid now belonging to some unrelated daemon confirm a Session's
//! liveness, where requiring the pid to also be a Harness's process cannot. Both point the
//! same way, and it is the honest way: this listing carries what it says it carries, and
//! `processes_reach` still reports whether it could be read at all.
//!
//! A tty-less observation carries `tty: None`, so it joins no pane anywhere in `reconcile` — see
//! `core::ports::ProcessObservation::tty` and Rule L1.
//!
//! # The one crossing that happens twice, and why it is not here
//!
//! [`probe_screens`] is a *second* crossing of the mux port, made by some ticks after this one
//! (`ADR-0013`). It cannot be folded into [`gather`] because its input is this tick's own
//! **derived** truth: only a Card that reads `Unknown` with a verified pane is worth a
//! `wezterm cli get-text`, and that is not knowable until `reconcile` has run. So the shell
//! reconciles, plans, probes, and reconciles again — and this module still makes no decision
//! either time.
//!
//! # Which folders are probed
//!
//! `git` is shelled out to once per *unique* folder per tick, through a cache local to the pass:
//! ten Sessions in one repository cost one subprocess, not ten. The folders are every pane's
//! cwd, every Session folder the Harnesses listed, and whatever extra folders the caller
//! names — the shell passes the folded events' cwds, because a Card whose harness store is
//! unreadable takes its folder from its events (`reconcile`, `build_card_facts`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::{CardId, HarnessKind, PaneId, TickId, Timestamp, TrackingState};
use agentlemancer_core::domain::{ChamberId, CryptId, CryptKind};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::finder::{ENRICHMENT_BUDGET_MILLIS, FolderFacts};
use agentlemancer_core::git_facts::{
    ChamberFacts, ChamberObservation, CryptObservation, GitAnswer,
};
use agentlemancer_core::lineage::{self, LineageFacts};
use agentlemancer_core::plan::RepoRoot;
use agentlemancer_core::ports::{
    CancelRequest, DrawLimit, Evidence, FocusReading, HarnessAdapter, Mux, OpenFileProbe,
    PaneObservation, ProcessInspector, ProcessObservation, SessionSignal, SignalSource,
    SpawnReceipt, TtyName,
};
use agentlemancer_core::reconcile::{
    PortReach, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::screen::{
    NotProbed, SCREEN_PROBES_PER_TICK, ScreenObservation, ScreenProbe, plan_probes,
};
use agentlemancer_core::tick_schedule::{
    CadenceDecision, ElapsedMillis, GatherEnvelope, GatherRequest, GatherRequestId, ProbeCosts,
    SampleReach, SuccessfulCadence,
};
use agentlemancer_system::repo_cache::{RepoCache, RepoCacheInvalidator};
use agentlemancer_system::repo_probe::{RepoInfo, RepoProbe, RepoProbeError};
use agentlemancer_system::worktree_lanes::{
    FACT_LANE_DEADLINE_MILLIS, FactRow, WorktreeLaneState, WorktreeMetadata,
};
use agentlemancer_system::worktree_probe::{GitRunner, RefsReport, WorktreeProbe};

use crate::hide::HideSet;

/// Everything a pass needs from the outside world, in one place.
///
/// Boxed trait objects because the implementation is chosen at runtime (production adapters in
/// `run`, `core::ports::fakes` in tests) — the case `dyn` exists for. `repos` is concrete:
/// `git` has a cheap, higher-fidelity local substitute (a real temp repository), so a port for
/// it would be a hypothetical seam (ARCHITECTURE.md, "Dependency strategy").
pub struct Ports {
    /// The `WezTerm` mux.
    pub mux: Box<dyn Mux>,
    /// The OS process table.
    pub processes: Box<dyn ProcessInspector>,
    /// One adapter per supported Harness, asked in this order.
    pub adapters: Vec<Box<dyn HarnessAdapter>>,
    /// The `git` probe behind Groups.
    pub repos: RepoProbe,
    /// The pid's open-files probe, used for omp's fd channel (ADR-0028).
    pub fd_probe: Box<dyn OpenFileProbe>,
    /// omp's agent dir (`<agent_dir>`, from `paths::omp_agent_dir()`): its `sessions/` is the
    /// reference root the fd channel classifies a pid's open files against, and its
    /// `terminal-sessions/` holds the per-terminal breadcrumbs (ADR-0028).
    ///
    /// Set independently at construction, so both channels corroborate an argv hint against the
    /// same store `Omp::observe` walks. `None` when the agent dir is unresolvable: there is no
    /// root to compare against, and neither an fd claim nor a breadcrumb hint can ever be minted.
    pub omp_agent_dir: Option<PathBuf>,
    /// The read-only git fact probe behind the worktree lanes (`ADR-0032`).
    pub worktrees: WorktreeProbe<Box<dyn GitRunner + Send>>,
    /// The filesystem reads behind a worktree row's folder presence and creation time.
    pub worktree_metadata: Box<dyn WorktreeMetadata + Send>,
}

/// The production worktree probe: `git` on `PATH`, this process's allowlisted environment.
pub(crate) fn production_worktree_probe() -> WorktreeProbe<Box<dyn GitRunner + Send>> {
    WorktreeProbe::new(
        Box::new(agentlemancer_system::worktree_probe::ProcessGitRunner::on_path()),
        agentlemancer_system::worktree_probe::ChildEnv::from_process(),
    )
}

/// Owned inputs posted to the one gather worker.
pub(crate) struct GatherInput {
    /// Pure schedule stamp for this request.
    pub request: GatherRequest,
    /// Domain tick identity minted by the shell.
    pub tick: TickId,
    /// Wall-clock domain stamp used by reconciliation and trace correlation.
    pub now: Timestamp,
    /// Injected monotonic elapsed time used only by worker cadences.
    pub elapsed: ElapsedMillis,
    /// Event-derived folders not discoverable from this request's ports.
    pub extra_folders: Vec<PathBuf>,
    /// Unexpired spawn receipts captured when the request was posted.
    pub spawns: Vec<SpawnReceipt>,
    /// Home resolved once at shell startup.
    pub home: Option<PathBuf>,
    /// This process's own pane, read once from `$WEZTERM_PANE` — what the mux is asked a
    /// [`DrawLimit`] for. `None` when unknown, and then no limit is ever reported.
    pub own_pane: Option<PaneId>,
    /// Finder enrichment for the exact Catalog opening that planned it.
    pub finder: Option<FinderEnrichmentRequest>,
    /// The UI-owned event fold captured with this request for worker-side provisional reconcile.
    pub folded: FoldedEvents,
    /// The UI-owned standing captured with this request for worker-side provisional reconcile.
    pub tracking: TrackingState,
    /// Screen-probe rotation cursor current when this request was posted.
    pub screen_after: Option<CardId>,
    /// The compiled-in rule set, borrowed by the worker's provisional reconcile (`ADR-0030`).
    ///
    /// A clone of the one manifest the shell parsed at startup, so the pass that decides which
    /// panes are worth a `get-text` and the pass that derives the states can never disagree
    /// about what the engine is.
    pub rules: agentlemancer_core::rules::RuleSet,
    /// Every completed action that reached a Card's pane since the last accepted tick, recorded
    /// by the shell as plain fact (Q7 seq 4). Cloned, because a gather whose answer is dropped as
    /// stale must not have spent them: the accepted envelope is the one that consumes them.
    pub attended: Vec<agentlemancer_core::reconcile::Reached>,
    /// The fold's delivery watermark, captured once after the initial backfill and fed unchanged
    /// every tick (Q8 seq 3). `None` until the backfill has been read.
    pub delivery_watermark: Option<
        BTreeMap<
            agentlemancer_core::domain::CardId,
            agentlemancer_core::events_fold::DeliveryIndex,
        >,
    >,
    /// `config.toml`'s compiled `[worktrees] hide` patterns (`ADR-0031`).
    pub hide: HideSet,
    /// The worktree rows the UI drew last frame, in plan order — the info overlay's worktree
    /// alone while it is open, else the list viewport's rows top to bottom, none under any other
    /// overlay (`agentlemancer_ui::planned_fact_rows`): the only rows the fact lane may ask about,
    /// intersected with this gather's own drawn rows (`ADR-0032`).
    pub planned_facts: Vec<ChamberId>,
}

/// Every worker-produced fact delivered through one `Wake` value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Gathered {
    /// The ordinary one-instant reconciliation snapshot.
    pub snapshot: TickSnapshot,
    /// Finder facts obtained for one exact Catalog opening.
    pub finder: Option<FinderEnrichment>,
    /// The mux's report that the own pane may draw only this wide — from the same listing as
    /// `snapshot.panes`, so the two describe one instant. `None` is "draw the whole pty".
    pub draw_limit: Option<DrawLimit>,
    /// Diagnostic-only costs observed around each probe class.
    pub costs: ProbeCosts,
    /// Wall milliseconds this gather's one `wezterm cli list-clients` call took — carried beside
    /// [`Self::costs`] because [`ProbeCosts`]' fields are a pinned schema, and named in the tick
    /// trace (`ADR-0029`, criterion 26).
    pub list_clients_ms: u64,
    /// What the two worktree lanes cost, carried beside [`Self::costs`] for the same reason
    /// (`ADR-0032`: add-only trace and doctor rows).
    pub worktree_costs: WorktreeCosts,
    /// The last screen Card actually attempted, committed only with this accepted envelope.
    pub screen_cursor: Option<CardId>,
}

/// What the worktree lanes cost one gather (`ADR-0032`), measured around the real calls.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WorktreeCosts {
    /// The refs lane and the sticky-path bare-hub reads: wall milliseconds.
    pub per_project_git_ms: u64,
    /// Per-row metadata reads and the fact lane: wall milliseconds.
    pub worktree_facts_ms: u64,
    /// How many worktrees the fact lane asked git about.
    pub fact_rows_probed: usize,
}

/// The shell-owned inputs the worktree observation reads.
pub(crate) struct WorktreeRequest<'a> {
    /// The UI's tracking, for the provisional reconciles and the sticky and added paths.
    pub tracking: &'a TrackingState,
    /// The UI's event fold, for the provisional reconciles.
    pub folded: &'a FoldedEvents,
    /// The compiled rule set, for the provisional reconciles.
    pub rules: &'a agentlemancer_core::rules::RuleSet,
    /// The hide patterns.
    pub hide: &'a HideSet,
    /// The rows the UI drew last frame, in plan order.
    pub planned: &'a [ChamberId],
    /// The fact lane's absolute deadline, from its start
    /// ([`FACT_LANE_DEADLINE_MILLIS`] in production).
    pub fact_lane: Duration,
}

/// The tracking-recorded paths a gather resolves beside the Sessions' folders: every
/// `group_order` member (sticky repositories, Q1(b)), every added and every hidden project.
pub(crate) fn tracked_project_paths(tracking: &TrackingState) -> Vec<PathBuf> {
    tracking
        .group_order()
        .iter()
        .chain(tracking.crypts_added())
        .chain(tracking.crypts_hidden())
        .map(|crypt| crypt.as_path().to_path_buf())
        .filter(|path| !path.as_os_str().is_empty())
        .collect()
}

/// Observes every known git project's worktrees into `snapshot.crypts` (`ADR-0031`, `ADR-0032`).
///
/// 1. The known repositories: the Raised Cards' (a provisional reconcile; each root's resolution
///    is retained, as accepting the gather makes it sticky), and every sticky or added path that
///    resolved to a repository root this gather, or to a bare hub's own path, or — when its
///    resolution failed — that resolved to one before (the retained resolution). A path whose
///    folder is gone keeps its retained resolution while an add or a hide names its root;
///    otherwise its project is dropped, unless a Raised Card keeps it known.
/// 2. The refs lane for each, and the hide globs for every path a row may be drawn for: the
///    listing's entries and every toplevel this gather resolved inside the repository. With that
///    whole topology known, the lane state retires every worktree that a successful listing,
///    sampled after the worktree was last observed, and this gather's resolutions no longer
///    observe (`WorktreeLaneState::settle`).
/// 3. A second provisional reconcile decides the drawn rows; only they get folder presence,
///    creation time and, when the UI planned them, facts.
#[expect(
    clippy::too_many_lines,
    reason = "ADR-0032's lanes in their own order."
)]
pub(crate) fn observe_worktrees(
    ports: &Ports,
    lanes: &mut WorktreeLaneState,
    generation: u64,
    elapsed: ElapsedMillis,
    snapshot: &mut TickSnapshot,
    request: &WorktreeRequest<'_>,
) -> WorktreeCosts {
    let mut costs = WorktreeCosts::default();
    let provisional = |snapshot: &TickSnapshot| {
        reconcile(
            snapshot,
            request.folded,
            request.tracking.clone(),
            request.rules,
        )
        .derived
    };

    snapshot.crypts.clear();
    snapshot.plain_folders.clear();
    let raised = provisional(snapshot);
    let mut known: BTreeSet<CryptId> = raised
        .crypts
        .iter()
        .filter(|crypt| matches!(crypt.kind, CryptKind::Repository { .. }))
        .map(|crypt| crypt.id.clone())
        .collect();
    // A Raised Card's repository root is the key accepting this gather adds to `group_order`:
    // its resolution is retained now, so a failed resolution right after discovery still finds
    // the project and its retained listing.
    for root in &known {
        lanes.retain_resolution(root.as_path(), root);
    }

    let git_started = Instant::now();
    let mut gone: BTreeSet<CryptId> = BTreeSet::new();
    let sticky: BTreeSet<PathBuf> = request
        .tracking
        .group_order()
        .iter()
        .chain(request.tracking.crypts_added())
        .map(|crypt| crypt.as_path().to_path_buf())
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    // Every project an add or a hide names, directly or through its retained resolution: a
    // folder gone from disk does not remove it (`ADR-0031` "Which projects exist").
    let named: BTreeSet<CryptId> = request
        .tracking
        .crypts_added()
        .iter()
        .chain(request.tracking.crypts_hidden())
        .flat_map(|crypt| {
            [
                Some(crypt.clone()),
                lanes.retained_resolution(crypt.as_path()).cloned(),
            ]
        })
        .flatten()
        .collect();
    for path in &sticky {
        let outcome = snapshot
            .repos
            .iter()
            .find(|resolution| resolution.folder == *path)
            .map(|resolution| &resolution.outcome);
        let resolved = match outcome {
            Some(RepoOutcome::Repository { root, .. }) => Some(CryptId::new(root.clone())),
            // git answers "not a working tree" both for a plain folder and for a repository it
            // cannot read; a `.git` entry on disk says which, so a failed read keeps the retained
            // resolution rather than demoting a sticky repository to a plain folder.
            Some(RepoOutcome::PlainFolder)
                if std::fs::symlink_metadata(path.join(".git")).is_ok() =>
            {
                lanes.retained_resolution(path).cloned()
            }
            Some(RepoOutcome::PlainFolder) => match ports.worktrees.is_bare_hub(path, elapsed) {
                Ok(true) => Some(CryptId::new(path.clone())),
                Ok(false) => None,
                Err(_) => lanes.retained_resolution(path).cloned(),
            },
            Some(RepoOutcome::FolderGone) => match lanes.retained_resolution(path) {
                Some(root) if named.contains(root) => Some(root.clone()),
                Some(root) => {
                    gone.insert(root.clone());
                    None
                }
                None => None,
            },
            Some(RepoOutcome::WorktreeLinkBroken { .. } | RepoOutcome::Unresolved { .. })
            | None => lanes.retained_resolution(path).cloned(),
        };
        if let Some(root) = resolved {
            lanes.retain_resolution(path, &root);
            known.insert(root);
        }
    }
    gone.retain(|root| !known.contains(root));
    lanes.drop_projects(&gone);

    // A folder whose resolution could not be read this gather may lie in a worktree no listing
    // names: until it answers, that worktree's end is not observed. A broken worktree link is
    // such a failed read too (`RepoProbeError::WorktreeLinkBroken` is an error, not an answer).
    let unread: Vec<&Path> = snapshot
        .repos
        .iter()
        .filter_map(|resolution| match &resolution.outcome {
            RepoOutcome::Unresolved { .. } | RepoOutcome::WorktreeLinkBroken { .. } => {
                Some(resolution.folder.as_path())
            }
            RepoOutcome::Repository { .. } | RepoOutcome::PlainFolder | RepoOutcome::FolderGone => {
                None
            }
        })
        .collect();
    let mut reports: BTreeMap<CryptId, RefsReport> = BTreeMap::new();
    let mut observations: Vec<CryptObservation> = Vec::new();
    for root in &known {
        let observed = lanes.refs(&ports.worktrees, root, elapsed, generation);
        let resolved: BTreeSet<ChamberId> = snapshot
            .repos
            .iter()
            .filter_map(|resolution| match &resolution.outcome {
                RepoOutcome::Repository {
                    root: of, toplevel, ..
                } if of == root.as_path() => Some(ChamberId::new(toplevel.clone())),
                RepoOutcome::Repository { .. }
                | RepoOutcome::PlainFolder
                | RepoOutcome::FolderGone
                | RepoOutcome::WorktreeLinkBroken { .. }
                | RepoOutcome::Unresolved { .. } => None,
            })
            .collect();
        let mut paths: BTreeSet<ChamberId> = observed
            .listing
            .entries()
            .iter()
            .map(|entry| ChamberId::new(entry.path.clone()))
            .collect();
        // The project's whole topology is known now: what it no longer observes, by a listing
        // sampled after the worktree was last seen, has ended, and a row read below is read
        // afresh.
        lanes.settle(root, &observed.listing, &paths, &resolved, &unread, elapsed);
        paths.extend(resolved);
        let chambers = paths
            .into_iter()
            .map(|path| {
                let observation = ChamberObservation {
                    hidden_by_glob: request.hide.matches(path.as_path()),
                    folder: GitAnswer::NotAsked,
                    created: lanes.retained_created(&path),
                    facts: ChamberFacts::not_asked(),
                };
                (path, observation)
            })
            .collect();
        observations.push(CryptObservation {
            root: root.clone(),
            listing: observed.listing,
            chambers,
            base: observed.report.base.clone(),
            branches: observed.report.branches.clone(),
        });
        reports.insert(root.clone(), observed.report);
    }
    costs.per_project_git_ms = elapsed_millis_since(git_started);

    snapshot.crypts.clone_from(&observations);
    let drawn = provisional(snapshot);

    let facts_started = Instant::now();
    // Measured on the probe's clock, the one every fact call's remaining allowance is read from.
    let deadline = ports.worktrees.now() + request.fact_lane;
    let mut rows: Vec<FactRow> = Vec::new();
    for crypt in &drawn.crypts {
        // A drawn plain folder's one row gets its folder presence, so a new tab can open there
        // (as built in slice 2); `(no folder)` has no path to read.
        if matches!(
            crypt.kind,
            agentlemancer_core::domain::CryptKind::Folder
                | agentlemancer_core::domain::CryptKind::Home
        ) {
            for chamber in &crypt.chambers {
                snapshot.plain_folders.insert(
                    chamber.id.clone(),
                    ports
                        .worktree_metadata
                        .folder(chamber.id.as_path(), elapsed),
                );
            }
        }
        let Some(observation) = observations.iter_mut().find(|found| found.root == crypt.id) else {
            continue;
        };
        for chamber in &crypt.chambers {
            let (folder, created) = lanes.metadata(
                ports.worktree_metadata.as_ref(),
                &crypt.id,
                &chamber.id,
                chamber.main,
                elapsed,
            );
            let entry = observation
                .listing
                .entries()
                .iter()
                .find(|entry| entry.path == chamber.id.as_path());
            if let Some(observed) = observation.chambers.get_mut(&chamber.id) {
                observed.folder = folder;
                observed.created = created;
            }
            if request.planned.contains(&chamber.id) {
                rows.push(FactRow {
                    chamber: chamber.id.clone(),
                    crypt: crypt.id.clone(),
                    head: entry.and_then(|entry| entry.head.clone()),
                    branch: entry.and_then(|entry| entry.branch.clone()),
                    bare: chamber.tree == agentlemancer_core::domain::TreeKind::Bare,
                });
            }
        }
    }
    rows.sort_by_key(|row| {
        request
            .planned
            .iter()
            .position(|planned| *planned == row.chamber)
    });
    let lane = lanes.facts(&ports.worktrees, &rows, &reports, elapsed, deadline);
    costs.fact_rows_probed = lane.probed;
    for row in &rows {
        let Some(report) = lane.reports.get(&row.chamber) else {
            continue;
        };
        let Some(observation) = observations
            .iter_mut()
            .find(|found| found.root == row.crypt)
        else {
            continue;
        };
        if let Some(observed) = observation.chambers.get_mut(&row.chamber) {
            observed.facts = report.facts.clone();
        }
        if let (
            Some(branch),
            GitAnswer::Known {
                value: branches, ..
            },
        ) = (row.branch.as_ref(), &mut observation.branches)
            && let Some(facts) = branches.get_mut(branch)
        {
            if !matches!(report.in_base, GitAnswer::NotAsked) {
                facts.in_base = report.in_base.clone();
            }
            for (remote, answer) in &report.ahead_behind {
                if let Some(pushed) = facts
                    .pushed
                    .iter_mut()
                    .find(|pushed| pushed.remote == *remote)
                {
                    pushed.ahead_behind = answer.clone();
                }
            }
        }
    }
    costs.worktree_facts_ms = elapsed_millis_since(facts_started);
    snapshot.crypts = observations;
    costs
}

/// Run-local identity of one refreshed Finder opening.
///
/// A close and reopen creates a new identity even when the same folders are visible. This lets the
/// UI reject enrichment that completed for an older `CatalogView` without using wall-clock time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FinderOpeningId(u64);

impl FinderOpeningId {
    /// Identity before the Finder has been opened in this run.
    pub const ZERO: Self = Self(0);

    /// Mints the next opening identity.
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

/// Already-planned Finder subprocess work captured when a gather is requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinderEnrichmentRequest {
    /// The refreshed `CatalogView` that owns these facts.
    pub opening: FinderOpeningId,
    /// Visible, Catalog-only folders not already cached by that opening.
    pub folders: Vec<PathBuf>,
}

/// Worker-produced Finder facts tied to the opening that requested them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinderEnrichment {
    /// The only refreshed `CatalogView` allowed to install these facts.
    pub opening: FinderOpeningId,
    /// Facts earned behind the worker boundary.
    pub facts: Vec<(PathBuf, FolderFacts)>,
}

/// Worker-owned cache state supplied to the shared measured crossing.
///
/// Doctor constructs an empty value for its one uncached gather; the production worker supplies
/// its request-local clone so acceptance can commit or discard every cache effect atomically.
pub(crate) struct GatherCadences<'a> {
    /// Injected monotonic elapsed data for both freshness decisions.
    pub elapsed: ElapsedMillis,
    /// Successful-only tty-less discovery cadence.
    pub discovery: &'a mut SuccessfulCadence<Vec<ProcessObservation>>,
    /// Per-folder repository cache: answers and terminal refusals, never a retriable failure.
    pub repos: &'a mut RepoCache,
}

/// One real gather whose per-class timings are accumulated by the production crossing itself.
///
/// `doctor` and the worker both use this value. Keeping the start instant private prevents a
/// caller from printing fixed or separately measured numbers while still allowing the provisional
/// reconcile to plan screen probes between the first crossing and [`Self::finish`].
pub(crate) struct MeasuredGather {
    /// The one snapshot being completed; screen observations are added to this same value.
    pub snapshot: TickSnapshot,
    /// Finder enrichment facts gathered for the request's exact opening.
    pub finder: Option<FinderEnrichment>,
    /// The own pane's [`DrawLimit`], read off the same `wezterm cli list` as the panes.
    pub draw_limit: Option<DrawLimit>,
    /// The tick's one `wezterm cli list-clients` crossing as measured: its cost and, when it
    /// failed, the mux's own words (the reading itself is [`TickSnapshot::focus`]).
    pub focus: FocusCrossing,
    costs: ProbeCosts,
    started: Instant,
}

/// What the tick's one `wezterm cli list-clients` call cost and, when it failed, why.
///
/// The failure is mapped to [`FocusReading::Unreachable`] on the snapshot **and** kept here in the
/// mux's own words, so `gentle doctor` can show what went wrong rather than only that something did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct FocusCrossing {
    /// Wall milliseconds the call took.
    pub millis: u64,
    /// The `MuxError`'s own text when the call failed; `None` when the mux answered.
    pub error: Option<String>,
}

impl MeasuredGather {
    /// Performs and measures the screen-probe part of this same production gather.
    ///
    /// Delegates to the crate's existing [`probe_screens`][free] with this snapshot's tick and the
    /// [`SCREEN_BUDGET_MILLIS`] budget, so `ADR-0013`'s cap, budget and rotation are exactly the
    /// synchronous path's — this is a timed wrapper, not a second implementation. The wall time the
    /// whole step took lands in [`ProbeCosts::screen_ms`]; the screens themselves are installed into
    /// [`TickSnapshot::screens`](TickSnapshot::screens) by whoever holds this value (doctor and the
    /// worker both append them only when a reading actually came back), matching the pre-arc shell.
    ///
    /// [free]: self::probe_screens
    pub(crate) fn probe_screens(
        &mut self,
        mux: &dyn Mux,
        probes: &[ScreenProbe],
        now: Timestamp,
    ) -> ScreensRead {
        let started = Instant::now();
        let read = probe_screens(
            mux,
            probes,
            self.snapshot.tick,
            now,
            Duration::from_millis(SCREEN_BUDGET_MILLIS),
        );
        self.costs.screen_ms = elapsed_millis_since(started);
        read
    }

    /// Completes the total measurement and returns the indivisible snapshot with its real costs.
    ///
    /// The total is the monotonic wall time since this gather's own [`Instant`] was created — the
    /// caller that holds this value (doctor's one real gather, or the worker) decided where that
    /// start was, so `total_ms` always spans exactly the crossings this value performed.
    pub(crate) fn finish(mut self) -> (TickSnapshot, ProbeCosts) {
        self.costs.total_ms = elapsed_millis_since(self.started);
        (self.snapshot, self.costs)
    }
}

/// Runs the ordinary production crossings while measuring each probe class at its actual call
/// site.
///
/// This is the sole timing composition for the worker and `gentle doctor`; neither caller constructs
/// [`ProbeCosts`] independently. Every wall-clock reading happens **here**, around the real port
/// call, and only the screen probes — which need this tick's *derived* truth to plan — are deferred
/// to [`MeasuredGather::probe_screens`], run by whoever holds the returned value.
///
/// The two freshness decisions are both taken from [`GatherCadences`]: the tty-less listing goes
/// through [`SuccessfulCadence::decide`] (D5 — at most once per 5 s between *successful* samples,
/// the last successful rows staying `Reused` after a failed fresh attempt), and every folder's
/// repository answer goes through [`RepoCache`] (D7 — answers and terminal refusals, never a
/// retriable failure; whole-cache clear when the folder set changes or the UI invalidates after a
/// worktree-removal attempt). Per-tty
/// liveness is **not** cadenced: every unique observed tty is asked about on every gather, as D6
/// requires.
/// Wall milliseconds elapsed since `started`, saturating at [`u64::MAX`] rather than truncating.
///
/// Every probe-class measurement's one conversion from a `Duration`, so an elapsed time no
/// machine can actually produce degrades honestly instead of wrapping.
fn elapsed_millis_since(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per input a measured gather crosses, as the tick holds them"
)]
#[expect(
    clippy::too_many_lines,
    reason = "One crossing per probe class, each with its own measurement; see body."
)]
pub(crate) fn gather_measured(
    ports: &Ports,
    cadences: &mut GatherCadences<'_>,
    tick: TickId,
    now: Timestamp,
    extra_folders: &[PathBuf],
    spawns: &[SpawnReceipt],
    home: Option<PathBuf>,
    finder: Option<&FinderEnrichmentRequest>,
    own_pane: Option<PaneId>,
) -> MeasuredGather {
    let started = Instant::now();
    let mut costs = ProbeCosts::default();

    let mux_started = Instant::now();
    let (panes, panes_reach, draw_limit) = list_panes(ports.mux.as_ref(), own_pane);
    costs.wezterm_list_ms = elapsed_millis_since(mux_started);
    // **One `wezterm cli list-clients` per tick** (`ADR-0029`, criterion 26): the same mux, one
    // further call, and never a second one — focus is one instant's fact, and asking twice could
    // only produce two answers to compare. Nothing else in this pass may ask it either, which is
    // why the reading travels in the snapshot rather than being re-derived downstream.
    let focus_started = Instant::now();
    let (focus, focus_error) = read_focus(ports.mux.as_ref());
    let focus_crossing = FocusCrossing {
        millis: elapsed_millis_since(focus_started),
        error: focus_error,
    };

    let mut programs = ports
        .adapters
        .iter()
        .map(|adapter| adapter.observe(now))
        .collect::<Vec<_>>();

    // Per-tty liveness first, unconditionally: discovery's cadence must never quiet whether a
    // *known* pane's process is running (D6), so the two listings stay two and are only folded
    // here, above the ports — exactly where the pre-arc `inspect_processes` folded them.
    let ttys: BTreeSet<TtyName> = panes.iter().filter_map(|pane| pane.tty.clone()).collect();
    let mut processes = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    // Keyed by the tty it was asked about, never folded: a failure on one pane's tty is not an
    // answer about another's, and Rule D asks per Card (`R55-CORE-001`).
    let mut tty_failures: BTreeMap<TtyName, String> = BTreeMap::new();
    for tty in &ttys {
        let probe_started = Instant::now();
        match ports.processes.processes_on_tty(tty) {
            Ok(found) => processes.extend(
                found
                    .into_iter()
                    .map(|process| attribute(process, &ports.adapters)),
            ),
            Err(error) => {
                let error = error.to_string();
                failures.push(error.clone());
                tty_failures.insert(tty.clone(), error);
            }
        }
        costs.per_tty_ps_ms += elapsed_millis_since(probe_started);
    }

    // The tty-less listing rides D5's cadence. A due probe is measured around the real call and
    // recorded fresh on success; a failed fresh attempt keeps the last successful rows `Reused`
    // and is retried on every gather, its failure folded into the whole-table reach so the
    // process-degradation notice says the attempt failed. A reuse performs no port call at all.
    let (ttyless_rows, ttyless_reach) = match cadences.discovery.decide(cadences.elapsed) {
        CadenceDecision::Probe => {
            let probe_started = Instant::now();
            match ports.processes.processes_without_tty() {
                Ok(found) => {
                    let sample = cadences.discovery.record_success(cadences.elapsed, found);
                    let reach = sample.reach;
                    costs.ttyless_ps_ms += elapsed_millis_since(probe_started);
                    (sample.value, reach)
                }
                Err(error) => {
                    costs.ttyless_ps_ms += elapsed_millis_since(probe_started);
                    failures.push(error.to_string());
                    // A failed fresh attempt reads as reuse, never death (A13): the last
                    // successful rows — when there are any — are carried `Reused`, while a
                    // cadence holding nothing records the honest absence of any sample.
                    let sample = cadences.discovery.record_failure();
                    let rows = sample
                        .as_ref()
                        .map(|sample| sample.value.clone())
                        .unwrap_or_default();
                    let reach = sample
                        .as_ref()
                        .map_or(SampleReach::Reused, |sample| sample.reach);
                    (rows, reach)
                }
            }
        }
        CadenceDecision::Reuse(sample) => (sample.value, sample.reach),
    };
    processes.extend(
        ttyless_rows
            .into_iter()
            .map(|process| attribute(process, &ports.adapters))
            // The narrowing, in one line: a tty-less process reaches the snapshot only when the
            // recognizer says it *is* a Harness's process (see the module documentation).
            .filter(|process| process.harness.is_some()),
    );

    // Rule D's two reaches, exactly `inspect_processes`' own arithmetic: an unreadable pane list
    // means no tty was learned and nothing was inspected; otherwise any per-tty failure degrades
    // the per-tty reach and any per-tty *or* tty-less failure degrades the whole-table reach.
    let processes_reach = if let PortReach::Unreadable { found, .. } = &panes_reach {
        PortReach::Unreadable {
            expected: "the processes on every pane's tty".to_owned(),
            found: format!("no tty could be learned, because the panes were unreadable: {found}"),
        }
    } else if failures.is_empty() {
        PortReach::Read
    } else {
        PortReach::Unreadable {
            expected: format!(
                "the processes on all {} inspected ttys ({} unreadable), and the tty-less ones",
                ttys.len(),
                tty_failures.len()
            ),
            found: failures.join("; "),
        }
    };
    // Unlike the whole-table reach beside it, this one is not folded: it names the ttys that
    // failed, so a Card asks about its own pane's tty and an unrelated pane's failure answers
    // for nobody. An unreadable pane list learned no tty at all, which `reconcile` reads from
    // `panes_reach` itself rather than from a record of ttys nobody could name.
    let tty_processes_reach = TtyProcessReach::from_failures(tty_failures);

    omp_channels(ports, &mut programs, &mut processes, now);

    // One repository answer per unique folder, served through D7's repository cache. The
    // folder set is observed first so the cache clears whole the moment the set changes, and the
    // resolution measurement is around the `resolve` call itself — a cache hit costs microseconds
    // and honestly reports as such.
    let mut folders: BTreeSet<PathBuf> = panes.iter().filter_map(|pane| pane.cwd.clone()).collect();
    for observation in &programs {
        folders.extend(
            observation
                .sessions
                .iter()
                .map(|listing| listing.folder.clone()),
        );
    }
    folders.extend(extra_folders.iter().cloned());
    folders.retain(|folder| !folder.as_os_str().is_empty());
    cadences.repos.observe_folders(&folders);
    let mut repos = Vec::with_capacity(folders.len());
    for folder in folders {
        let probe_started = Instant::now();
        let outcome = match cadences.repos.resolve(&folder, cadences.elapsed) {
            Ok(Some(info)) => repository_outcome(info),
            Ok(None) => RepoOutcome::PlainFolder,
            Err(error) => probe_failure_outcome(&error),
        };
        costs.repo_git_ms += elapsed_millis_since(probe_started);
        repos.push(RepoResolution { folder, outcome });
    }

    // **Lineage** is resolved over *every* harness's facts at once rather than per adapter
    // (`ADR-0012`) — the predicate compares two Sessions, and an adapter that resolved its own
    // slice would be one harness deciding a question about the Catalog. Programs that have no
    // lineage contribute nothing here, which is the honest empty answer rather than a gap.
    let lineage_facts: Vec<LineageFacts> = programs
        .iter()
        .flat_map(|observation| observation.lineage.iter().cloned())
        .collect();
    let lineage = lineage::resolve(&lineage_facts);

    // The Finder's already-planned catalog-only folders, probed behind the same boundary as the
    // rest of the tick (D1). Its own cache and publish-on-query-mutation semantics live on the
    // UI side and are preserved unchanged; this is only the subprocess work itself. Its
    // per-ancestor `git` crossings are measured into the same per-folder-git probe class as the
    // ordinary repo loop below, so `== Tick cost ==`'s per-folder-git row reports the Finder's
    // subprocess cost too (D9), never burying it in the unexplained rest of the total.
    let finder_work =
        finder.map(|request| finder_enrich(&ports.repos, request, &mut costs.repo_git_ms));

    let snapshot = TickSnapshot {
        tick,
        now,
        panes,
        panes_reach,
        processes,
        processes_reach,
        tty_processes_reach,
        ttyless_processes_reach: ttyless_reach,
        programs,
        repos,
        spawns: spawns.to_vec(),
        home,
        lineage,
        // The one field this composition cannot fill: which panes are worth a `get-text` is
        // decided from *derived* truth, which does not exist yet (`ADR-0013`). Whoever holds the
        // returned value plans, calls [`MeasuredGather::probe_screens`], and reconciles again.
        screens: Vec::new(),
        // Two more facts this pass never observes, because neither is a port's answer: what the
        // shell's own completed actions reached
        // ([`agentlemancer_core::reconcile::Reached`], Q7 seq 4) and where the event
        // fold's backfill ended ([`TickSnapshot::delivery_watermark`], Q8 seq 3). Both are
        // shell-owned, like `folded` and `tracking`, and whoever holds this value stamps them
        // before its first reconcile — `ProductionGatherer::gather` from its
        // [`GatherInput`], `doctor` from its own one read of the log.
        attended: Vec::new(),
        delivery_watermark: None,
        focus,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    };

    MeasuredGather {
        snapshot,
        draw_limit,
        focus: focus_crossing,
        finder: finder_work,
        costs,
        started,
    }
}

/// Injectable request/result boundary used by production and channel-controlled tests.
pub(crate) trait Gatherer: Send {
    /// Performs every subprocess crossing for one complete request.
    fn gather(&mut self, input: GatherInput) -> GatherEnvelope<Gathered>;

    /// Commits provisional successful samples after the UI accepts their whole envelope.
    fn commit_samples(&mut self, request_id: GatherRequestId);

    /// Discards provisional successful samples after the UI rejects their whole envelope.
    fn discard_samples(&mut self, request_id: GatherRequestId);
}

/// The two caches advanced provisionally by one gather and committed only on UI acceptance.
#[derive(Debug, Clone)]
struct GatherCaches {
    discovery: SuccessfulCadence<Vec<ProcessObservation>>,
    repos: RepoCache,
    worktrees: WorktreeLaneState,
}

/// Production gatherer, owning accepted and request-local cache state on the worker thread.
pub(crate) struct ProductionGatherer {
    ports: Ports,
    accepted_caches: GatherCaches,
    /// The one in-flight request's provisional clones, stashed for an eventual commit or discard.
    pending_caches: Option<(GatherRequestId, GatherCaches)>,
}

impl ProductionGatherer {
    /// Constructs the worker-owned gatherer while actions retain their independent adapter bundle.
    ///
    /// Builds the two accepted cache shapes this gatherer manages — D5's discovery cadence, its
    /// 5 s freshness a literal constant named by the schedule module
    /// ([`DISCOVERY_INTERVAL_MILLIS`](agentlemancer_core::tick_schedule::DISCOVERY_INTERVAL_MILLIS)),
    /// and D7's repository cache (the 10 s TTL `RepoCache` itself owns) — both
    /// empty, and hands back the [`RepoCacheInvalidator`] obtained from that same repo cache, so
    /// the UI thread can clear every worker-side repository answer after each attempted
    /// `worktree remove` without waiting for the worker (D7).
    pub(crate) fn new(ports: Ports) -> (Self, RepoCacheInvalidator) {
        let discovery =
            SuccessfulCadence::new(agentlemancer_core::tick_schedule::DISCOVERY_INTERVAL_MILLIS);
        let repos = RepoCache::new(ports.repos.clone());
        let invalidator = repos.invalidator();
        (
            Self {
                ports,
                accepted_caches: GatherCaches {
                    discovery,
                    repos,
                    worktrees: WorktreeLaneState::default(),
                },
                pending_caches: None,
            },
            invalidator,
        )
    }
}

impl Gatherer for ProductionGatherer {
    fn gather(&mut self, input: GatherInput) -> GatherEnvelope<Gathered> {
        // D5/D7's request-local provisional clones: no successful sample this gather obtains
        // becomes reusable until the UI accepts its whole envelope (D3, R54).
        let mut provisional = self.accepted_caches.clone();
        let mut cadences = GatherCadences {
            elapsed: input.elapsed,
            discovery: &mut provisional.discovery,
            repos: &mut provisional.repos,
        };
        // The sticky, added and hidden projects' own paths are resolved beside the Sessions'
        // folders, so the worktree lanes and reconcile read one resolution of each (`ADR-0031`).
        let mut extra_folders = input.extra_folders.clone();
        extra_folders.extend(tracked_project_paths(&input.tracking));
        let mut measured = gather_measured(
            &self.ports,
            &mut cadences,
            input.tick,
            input.now,
            &extra_folders,
            &input.spawns,
            input.home.clone(),
            input.finder.as_ref(),
            input.own_pane,
        );
        // The two shell-owned facts this crossing cannot observe (`ADR-0029`, Q7 seq 4, Q8 seq 3):
        // cloned in exactly as the UI thread had them when this request was posted, so the
        // provisional pass below plans its probes over the same inputs the authoritative UI-side
        // reconcile will see. This thread records nothing and filters nothing — `agentlemancer_core`
        // alone decides which of these reaches is attendance.
        measured.snapshot.attended.clone_from(&input.attended);
        measured
            .snapshot
            .delivery_watermark
            .clone_from(&input.delivery_watermark);

        // The two worktree lanes (`ADR-0032`), before the screen plan so its provisional
        // reconcile sees the same rows the UI's will.
        let generation = provisional.repos.generation();
        let worktree_costs = observe_worktrees(
            &self.ports,
            &mut provisional.worktrees,
            generation,
            input.elapsed,
            &mut measured.snapshot,
            &WorktreeRequest {
                tracking: &input.tracking,
                folded: &input.folded,
                rules: &input.rules,
                hide: &input.hide,
                planned: &input.planned_facts,
                fact_lane: Duration::from_millis(FACT_LANE_DEADLINE_MILLIS),
            },
        );

        // Plan and perform the screen probes (D2, D8): one **provisional** reconcile answers the
        // only question worth a `get-text` — which Cards read `Unknown` or `Busy` with a verified
        // pane (`ADR-0030`, Q18 seq 2) — and the UI thread's own reconcile over the delivered
        // snapshot is the authoritative one. It borrows the same rule set the UI thread will hand
        // its own pass: planning against a different engine than the one that derives the states
        // would be a second opinion on the same bytes.
        let provisional_derived = {
            let reconciled = reconcile(
                &measured.snapshot,
                &input.folded,
                input.tracking.clone(),
                &input.rules,
            );
            reconciled.derived
        };
        let plan = plan_probes(
            &provisional_derived,
            input.screen_after.as_ref(),
            SCREEN_PROBES_PER_TICK,
        );
        let screen_cursor = if plan.probe.is_empty() {
            input.screen_after.clone()
        } else {
            let read = measured.probe_screens(self.ports.mux.as_ref(), &plan.probe, input.now);
            if !read.screens.is_empty() {
                measured.snapshot.screens.clone_from(&read.screens);
            }
            // The rotation advances past the last pane actually **asked about**, not the last one
            // planned: a pane the budget skipped was never read, so starting the next gather after
            // it would make the budget a starvation instead of the deferral it is meant to be
            // (ADR-0013). Nothing attempted leaves the cursor where the UI handed it in.
            plan.probe
                .iter()
                .rev()
                .find(|entry| !read.declined.iter().any(|(card, _why)| card == &entry.card))
                .map(|entry| entry.card.clone())
                .or_else(|| input.screen_after.clone())
        };

        let finder = measured.finder.take();
        let draw_limit = measured.draw_limit.take();
        let list_clients_ms = measured.focus.millis;
        let (snapshot, costs) = measured.finish();
        let _ = self
            .pending_caches
            .replace((input.request.id(), provisional));
        GatherEnvelope {
            request: input.request,
            snapshot: Gathered {
                snapshot,
                finder,
                draw_limit,
                costs,
                list_clients_ms,
                worktree_costs,
                screen_cursor,
            },
        }
    }

    fn commit_samples(&mut self, request_id: GatherRequestId) {
        if let Some((id, provisional)) = self.pending_caches.take() {
            if id == request_id {
                // The UI accepted this request's whole envelope: its successful samples become
                // the accepted ones the next gather clones (D5, D7).
                self.accepted_caches = provisional;
            } else {
                self.pending_caches = Some((id, provisional));
            }
        }
    }

    fn discard_samples(&mut self, request_id: GatherRequestId) {
        if let Some((id, provisional)) = self.pending_caches.take() {
            if id == request_id {
                // Only a request whose result was dropped as stale reaches here, and its
                // provisional successful samples must seed nothing (D3, R54) — dropping them is
                // the whole job; the accepted caches stay untouched.
                let _ = provisional;
            } else {
                self.pending_caches = Some((id, provisional));
            }
        }
    }
}

/// Crosses every port once and bundles the answers.
///
/// `now` and `tick` are stamped by the caller so that one pass carries exactly one clock
/// reading and one tick number (Time is data): every `VerifiedPane` `reconcile` mints from this
/// snapshot carries `tick`, and every freshness comparison it makes uses `now`.
///
/// `extra_folders` are probed alongside the folders the ports reported — see the module
/// documentation. Empty paths are skipped: there is no folder to resolve, and running `git` in
/// one would spend a subprocess to learn nothing.
///
/// `spawns` are the shell's own spawn receipts (`ADR-0007`), carried through the same way and for
/// the same reason: they are state only the shell has, `reconcile`'s Rule D is their only reader,
/// and this function neither mints nor expires one. Handing in an empty slice is the honest
/// "agentlemancer has started nothing it still remembers", which is the ordinary case.
///
/// `home` is the user's home directory, carried through unchanged from where the shell resolved
/// it once at construction (`paths::home().ok()`) — the sole input to `reconcile`'s `~` Crypt
/// title (contract ruling, CONTEXT.md "Crypt"). This function neither resolves it nor re-reads
/// it: a per-tick environment read is exactly the second opinion Pure Core, Imperative Shell
/// forbids.
#[must_use]
pub fn gather(
    ports: &Ports,
    tick: TickId,
    now: Timestamp,
    extra_folders: &[PathBuf],
    spawns: &[SpawnReceipt],
    home: Option<PathBuf>,
) -> TickSnapshot {
    let (panes, panes_reach, _no_own_pane_no_limit) = list_panes(ports.mux.as_ref(), None);
    let mut programs = ports
        .adapters
        .iter()
        .map(|adapter| adapter.observe(now))
        .collect::<Vec<_>>();
    let (mut processes, processes_reach, tty_processes_reach) = inspect_processes(
        ports.processes.as_ref(),
        &panes,
        &panes_reach,
        &ports.adapters,
    );
    omp_channels(ports, &mut programs, &mut processes, now);

    let mut folders: BTreeSet<PathBuf> = panes.iter().filter_map(|pane| pane.cwd.clone()).collect();
    for observation in &programs {
        folders.extend(
            observation
                .sessions
                .iter()
                .map(|listing| listing.folder.clone()),
        );
    }
    folders.extend(extra_folders.iter().cloned());
    let repos = resolve_repos(&ports.repos, folders);

    // **Lineage** is resolved over *every* harness's facts at once rather than per adapter
    // (`ADR-0012`): the predicate compares two Sessions, and an adapter that resolved its own
    // slice would be one harness deciding a question about the Catalog. Programs that have no
    // lineage contribute nothing here, which is the honest empty answer rather than a gap.
    let lineage_facts: Vec<LineageFacts> = programs
        .iter()
        .flat_map(|observation| observation.lineage.iter().cloned())
        .collect();
    let lineage = lineage::resolve(&lineage_facts);

    TickSnapshot {
        tick,
        now,
        panes,
        panes_reach,
        processes,
        processes_reach,
        tty_processes_reach,
        ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
        programs,
        repos,
        spawns: spawns.to_vec(),
        home,
        lineage,
        // The one field this pass cannot fill: which panes are worth a `get-text` is decided from
        // *derived* truth, which does not exist yet (`ADR-0013`). The caller reconciles, plans,
        // calls [`probe_screens`], and reconciles again — and a caller that never does simply gets
        // today's behaviour, because an empty `screens` changes nothing anywhere.
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        // Asked, never assumed: this pass makes the same one `list-clients` crossing a tick
        // makes, so a caller that reconciles over this snapshot reads a real focus answer — or
        // the honest `Unreachable` — and never a `NoClients` nobody asked for. The failure's own
        // words are not carried on this unmeasured route: neither `raise` nor the sidebar's
        // footer has a focus diagnostic to put them in, and `gentle doctor` — the one report that
        // prints them — gathers through [`gather_measured`], which keeps them.
        focus: read_focus(ports.mux.as_ref()).0,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    }
}

/// How long one pass may spend reading screens, in milliseconds.
///
/// [`SCREEN_PROBES_PER_TICK`](agentlemancer_core::screen::SCREEN_PROBES_PER_TICK) bounds *how many*
/// process spawns a tick may make; this bounds *how long they may take*, which is the other half
/// of the same promise. A `get-text` measured 8-13 ms on a quiet machine, but the mux is another
/// process on a machine agentlemancer does not control, and the shell's own call timeout is measured
/// in seconds — so four probes have a worst case far above their typical 40 ms, and nothing in
/// the count alone prevents a diagnostic channel from stretching a one-second tick.
///
/// 200 ms: a fifth of a tick, five times the measured cost of a full four-probe round, and far
/// below the timeout a single hung call would burn. Checked *between* reads and never during one
/// — a call already in flight is the shell's call timeout's business — so the honest promise is
/// that the probing **tail** is bounded, not that any single read is.
///
/// Exceeding it is a deferral, never a starvation: the rotation cursor advances past whatever was
/// actually read, so the panes this budget skipped are the ones the next tick starts with.
pub const SCREEN_BUDGET_MILLIS: u64 = 200;

/// What one round of screen probing found, what it could not read, and what it did not get to.
///
/// Separate vectors rather than a `Result` per pane, for the reason `HarnessObservation` splits
/// `sessions` from `skipped`: a probe that failed is not a failed pass. Nothing here can abort a
/// tick, and nothing here is a state.
#[derive(Debug, Default)]
pub struct ScreensRead {
    /// The readings, one per pane that answered — straight into
    /// [`TickSnapshot::screens`](agentlemancer_core::reconcile::TickSnapshot::screens).
    pub screens: Vec<ScreenObservation>,
    /// The panes that did not answer, with the mux's own words. Reported by `gentle doctor` and by
    /// nothing else: a pane that closed between Rule V's verification and this read is the
    /// ordinary residual of polling, and it costs exactly what an unrecognized screen costs —
    /// nothing, since absence proves nothing (`ADR-0013`).
    pub failures: Vec<ScreenProbeFailure>,
    /// The planned panes this pass **chose not to read**, with the reason — the budget running
    /// out, or a plan entry whose pane was not verified in the tick being probed.
    ///
    /// Kept apart from [`Self::failures`]: those are panes agentlemancer asked about and got no answer
    /// from, these are panes it never asked about at all. Both are absences, and absence proves
    /// nothing either way — but only one of them cost a process.
    pub declined: Vec<(CardId, NotProbed)>,
}

/// One pane whose screen could not be read, kept whole for the report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenProbeFailure {
    /// The Card whose pane was probed.
    pub card: CardId,
    /// The pane that did not answer.
    pub pane: PaneId,
    /// The mux's own error, verbatim.
    pub error: String,
}

/// Reads the screen of every pane in `probe`, in order, for as long as `budget` allows — the
/// second, **bounded** crossing of the mux port some ticks make (`ADR-0013`).
///
/// Zero decisions about *meaning* here: which panes are worth a process spawn was decided by
/// [`agentlemancer_core::screen::plan_probes`] before this is called, and what a screen *says* is
/// decided by `reconcile` after it. This function spends at most one `wezterm cli get-text` per
/// entry and stamps each answer with the pass's own `now` (Time is data — one clock reading per
/// pass, the same one `gather` stamped the snapshot with).
///
/// # The two things it refuses to spend a process on
///
/// - **A pane the tick being probed did not verify.** `tick` is the snapshot's own
///   [`TickId`], and a plan entry stamped with any other one is declined unread. A
///   [`ScreenProbe`] can only be minted from a [`VerifiedPane`](agentlemancer_core::domain::VerifiedPane),
///   so this cannot happen today — it is the same defense in depth every other pane-touching path
///   in this workspace carries, and its cost is one integer comparison against reading a
///   stranger's terminal after a mux restart (Blast Radius).
/// - **Anything after the budget runs out.** Elapsed wall time is measured here, in the shell,
///   because the core never reads a clock; [`SCREEN_BUDGET_MILLIS`] says what the bound is worth
///   and why. The check is between reads, so the promise is that the probing *tail* is bounded.
///
/// Both are reported as [`ScreensRead::declined`], never as failures and never as evidence: a
/// pane not read says exactly nothing.
///
/// Never fails as a whole: a mux that will not answer costs the reading and nothing else.
#[must_use]
pub fn probe_screens(
    mux: &dyn Mux,
    probe: &[ScreenProbe],
    tick: TickId,
    now: Timestamp,
    budget: Duration,
) -> ScreensRead {
    let mut read = ScreensRead::default();
    let started = Instant::now();
    for entry in probe {
        if entry.pane.tick() != tick {
            // Exactly the plan's own vocabulary, and exactly true: whatever verified this pane, it
            // was not the tick now being probed.
            read.declined
                .push((entry.card.clone(), NotProbed::PaneNotVerified));
            continue;
        }
        let elapsed = started.elapsed();
        if elapsed >= budget {
            read.declined.push((
                entry.card.clone(),
                NotProbed::BudgetSpent {
                    millis: i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
                },
            ));
            continue;
        }
        match mux.read_screen(&entry.pane) {
            Ok(text) => read.screens.push(ScreenObservation {
                pane: entry.pane.pane(),
                at: now,
                text,
            }),
            Err(error) => read.failures.push(ScreenProbeFailure {
                card: entry.card.clone(),
                pane: entry.pane.pane(),
                error: error.to_string(),
            }),
        }
    }
    read
}

/// The tick's one `wezterm cli list-clients` crossing, and its one honest failure mapping.
///
/// A `MuxError` here — a timeout, output that is not the listing, a `wezterm` that is not on
/// `PATH` — becomes [`FocusReading::Unreachable`] and nothing else, and its own words are handed
/// back beside the reading so a report can say *why* focus could not be read. Mapping a failure to
/// `NoClients` would testify that the mux listed nobody: an absence that was never read is not the
/// same fact as an empty reading (`ADR-0029`: never lie about state).
fn read_focus(mux: &dyn Mux) -> (FocusReading, Option<String>) {
    match mux.focus() {
        Ok(reading) => (reading, None),
        Err(error) => (FocusReading::Unreachable, Some(error.to_string())),
    }
}
/// The mux's panes, whether it could be read at all, and — from the same listing — the own
/// pane's [`DrawLimit`] when `own_pane` is known ([`Mux::list_panes_with_draw_limit`]).
fn list_panes(
    mux: &dyn Mux,
    own_pane: Option<PaneId>,
) -> (Vec<PaneObservation>, PortReach, Option<DrawLimit>) {
    match mux.list_panes_with_draw_limit(own_pane) {
        Ok((panes, limit)) => (panes, PortReach::Read, limit),
        Err(error) => (
            Vec::new(),
            PortReach::Unreadable {
                expected: "the mux's list of panes".to_owned(),
                found: error.to_string(),
            },
            None,
        ),
    }
}

/// The processes on every tty the panes named plus the tty-less agent processes, and whether that
/// view is complete.
///
/// Each tty is asked about exactly once, however many panes share it, and the tty-less listing is
/// asked for exactly once per pass — see the module documentation for why the second question
/// exists and why it is narrowed to attributed processes. A single failed lookup, of either kind,
/// makes the whole reach `Unreadable`: a partially inspected process table cannot support the
/// claim that a missing pid means a dead Session any more than a completely missing one can
/// (`PortReach`, "Deliberately not per-tty").
fn inspect_processes(
    inspector: &dyn ProcessInspector,
    panes: &[PaneObservation],
    panes_reach: &PortReach,
    adapters: &[Box<dyn HarnessAdapter>],
) -> (Vec<ProcessObservation>, PortReach, TtyProcessReach) {
    let ttys: BTreeSet<TtyName> = panes.iter().filter_map(|pane| pane.tty.clone()).collect();

    let mut processes = Vec::new();
    let mut failures = Vec::new();
    // Keyed by tty, for the same reason `measured_gather`'s copy is (`R55-CORE-001`).
    let mut tty_failures: BTreeMap<TtyName, String> = BTreeMap::new();
    for tty in &ttys {
        match inspector.processes_on_tty(tty) {
            Ok(found) => processes.extend(
                found
                    .into_iter()
                    .map(|process| attribute(process, adapters)),
            ),
            Err(error) => {
                let error = error.to_string();
                failures.push(error.clone());
                tty_failures.insert(tty.clone(), error);
            }
        }
    }
    match inspector.processes_without_tty() {
        Ok(found) => processes.extend(
            found
                .into_iter()
                .map(|process| attribute(process, adapters))
                // The narrowing, in one line: a tty-less process reaches the snapshot only when
                // the recognizer says it *is* a Harness's process. Nothing about a
                // Session is decided here — this is which observations are worth carrying.
                .filter(|process| process.harness.is_some()),
        ),
        Err(error) => failures.push(error.to_string()),
    }

    let reach = if let PortReach::Unreadable { found, .. } = panes_reach {
        // The ttys worth inspecting are learned from the panes. Without them this pass
        // inspected nothing, and "nothing was inspected" must never read as "nothing is
        // running" (`reconcile` Rule D consults exactly this before concluding `Dead`).
        PortReach::Unreadable {
            expected: "the processes on every pane's tty".to_owned(),
            found: format!("no tty could be learned, because the panes were unreadable: {found}"),
        }
    } else if failures.is_empty() {
        PortReach::Read
    } else {
        PortReach::Unreadable {
            expected: format!(
                "the processes on all {} inspected ttys ({} unreadable), and the tty-less ones",
                ttys.len(),
                tty_failures.len()
            ),
            found: failures.join("; "),
        }
    };

    (
        processes,
        reach,
        TtyProcessReach::from_failures(tty_failures),
    )
}

/// Fills in one observed process's Harness attribution (`ProcessObservation::harness`) and
/// its session-forwarder classification (`ProcessObservation::forwards_sessions`) — the two
/// classifications the pure core consumes about a process, and the reason it can stay pure while
/// Rule L2 asks *whose* process occupies a pane and whether a forwarder's presence should waive
/// that question.
///
/// Not a decision: `agentlemancer_agents::recognition::recognize_agent_process` and
/// `agentlemancer_system::ps::forwards_sessions` are the rules, this is the wiring that applies them.
/// It runs here rather than inside a `ProcessInspector` because this is the single funnel every
/// inspector's output passes through on its way into a [`TickSnapshot`] — production `ps` and
/// fakes alike get exactly the same attribution, and no future inspector can forget to attribute
/// and quietly hand `reconcile` a tick full of unrecognized processes.
///
/// `harness: None` travels as the honest claim it is: this process's own command line and
/// accounting name name no supported Harness. `core::reconcile`'s Rule L2 documents what
/// that costs when an install layout the recognizer has never seen is the one occupying the pane,
/// and what `forwards_sessions` buys back when that occupant is a known session forwarder
/// instead.
/// `names_session` is the third classification and the one with a different shape: its rule is
/// asked of one adapter through the `HarnessAdapter` seam rather than read from a shared
/// recognizer, because parsing a resume invocation is knowledge about *one harness's own command
/// line* and belongs beside the code that writes it (`ADR-0002`'s 2026-08-09 addendum).
///
/// **Attribution first, parse second, and only ever one adapter.** The adapter asked is the one
/// whose `harness()` equals the attribution just computed, so a process the recognizer could not
/// place is never parsed at all and no adapter is ever shown another harness's command line. That
/// ordering is the guard, not an optimisation: it is what makes `names_session` an observation
/// about a process already proven to be this harness's, rather than a search of every command line
/// on the machine for anything that looks like a session id.
fn attribute(
    process: ProcessObservation,
    adapters: &[Box<dyn HarnessAdapter>],
) -> ProcessObservation {
    let harness = agentlemancer_agents::recognition::recognize_agent_process(&process);
    let names_session = harness.and_then(|harness| {
        adapters
            .iter()
            .find(|adapter| adapter.harness() == harness)
            .and_then(|adapter| adapter.session_in_argv(&process.args))
            .map(|session| CardId { harness, session })
    });
    ProcessObservation {
        harness,
        forwards_sessions: agentlemancer_system::ps::forwards_sessions(
            &process.args,
            &process.command,
        ),
        names_session,
        ..process
    }
}

/// omp's two process-to-Session channels beyond argv (ADR-0028), applied once per gather in
/// this order: the per-terminal breadcrumb hint ([`breadcrumb_wiring`], Arc 13 ruling Q14) for
/// an omp whose argv names nothing, then the open-file proof ([`fd_wiring`]), which overrides
/// either hint downstream. Both read under the agent dir `run`/`doctor`/`raise` injected at
/// construction, and both return early when no omp program observation exists, so nothing is
/// minted without an omp adapter.
fn omp_channels(
    ports: &Ports,
    programs: &mut [agentlemancer_core::ports::HarnessObservation],
    processes: &mut [ProcessObservation],
    now: Timestamp,
) {
    let Some(agent_dir) = &ports.omp_agent_dir else {
        return;
    };
    breadcrumb_wiring(processes, programs, agent_dir, ports.fd_probe.as_ref());
    fd_wiring(
        programs,
        processes,
        &agent_dir.join(agentlemancer_agents::omp::SESSIONS_DIR_NAME),
        ports.fd_probe.as_ref(),
        now,
    );
}

/// Names the Session of each omp process omp's per-terminal breadcrumb vouches for, in
/// `names_session` — Arc 13 operator ruling Q14, ADR-0028 "The terminal breadcrumb".
///
/// A crumb outlives its process and is keyed by tty alone, so it applies only where nothing else
/// could have written it: a process attributed as an interactive omp (recognition already
/// excludes `--no-session`, `-p` and `--mode`, which write no crumb or not this one), on a tty,
/// that is the **only** omp-attributed process on that tty, and whose argv names no Session —
/// an argv hint is never replaced. The result has exactly an argv hint's standing: liveness and a
/// pane, overridden by the fd channel's proven owner, never identity proof. A crumb naming a
/// Session outside the Catalog contributes nothing downstream, as an argv hint would not.
///
/// Returns early when no omp program was observed, so no hint is minted without an omp adapter.
fn breadcrumb_wiring(
    processes: &mut [ProcessObservation],
    programs: &[agentlemancer_core::ports::HarnessObservation],
    agent_dir: &Path,
    probe: &dyn OpenFileProbe,
) {
    if !programs.iter().any(|obs| obs.harness == HarnessKind::Omp) {
        return;
    }
    let mut omps_per_tty: BTreeMap<TtyName, usize> = BTreeMap::new();
    for process in processes.iter() {
        if process.harness == Some(HarnessKind::Omp)
            && let Some(tty) = &process.tty
        {
            *omps_per_tty.entry(tty.clone()).or_default() += 1;
        }
    }
    for process in processes.iter_mut() {
        if process.harness != Some(HarnessKind::Omp) || process.names_session.is_some() {
            continue;
        }
        let Some(tty) = &process.tty else {
            continue;
        };
        if omps_per_tty.get(tty) != Some(&1) {
            continue;
        }
        let Some(crumb) = agentlemancer_agents::omp::breadcrumb(agent_dir, tty) else {
            continue;
        };
        // The start is read only here: for the one omp on its tty, argv-less, whose crumb names a Session
        // (ADR-0028's 2026-11-16 amendment, ADR-0059). Any unreadable reading names nothing.
        let Ok(start) = probe.started(process.pid) else {
            continue;
        };
        if crumb.written_after(&start) {
            process.names_session = Some(CardId {
                harness: HarnessKind::Omp,
                session: crumb.session,
            });
        }
    }
}

/// Probes each omp-attributed process's open files and pushes an [`SignalSource::OmpFd`]
/// [`SessionSignal`] into the Omp program's observation when the pid provably owns a Session.
///
/// `sessions_root` is the reference root the caller injects — the same
/// `<agent_dir>/sessions` the Omp adapter walks — so this function takes it as a parameter
/// rather than recovering it. Non-`Owns` evidence pushes nothing:
/// [`NoSessionFile`](agentlemancer_agents::omp::OmpFdEvidence::NoSessionFile) leaves the argv hint
/// uncorroborated, [`Ambiguous`](agentlemancer_agents::omp::OmpFdEvidence::Ambiguous) yields no claim
/// (Contested's spirit), and [`Unreadable`](agentlemancer_agents::omp::OmpFdEvidence::Unreadable)
/// degrades to the uncorroborated hint — never a guess (ADR-0028).
fn fd_wiring(
    programs: &mut [agentlemancer_core::ports::HarnessObservation],
    processes: &[ProcessObservation],
    sessions_root: &Path,
    probe: &dyn OpenFileProbe,
    now: Timestamp,
) {
    // Find the Omp program observation by index.
    let Some(obs_index) = programs
        .iter()
        .position(|obs| obs.harness == HarnessKind::Omp)
    else {
        return;
    };
    // The distinct pids attributed to Omp, each probed once.
    let mut omp_pids: Vec<agentlemancer_core::ports::Pid> = processes
        .iter()
        .filter(|process| process.harness == Some(HarnessKind::Omp))
        .map(|process| process.pid)
        .collect();
    omp_pids.sort();
    omp_pids.dedup();
    for pid in omp_pids {
        let evidence = agentlemancer_agents::omp::fd_evidence(sessions_root, probe, pid);
        if let agentlemancer_agents::omp::OmpFdEvidence::Owns(session) = evidence {
            programs[obs_index].signals.push(SessionSignal {
                session,
                source: SignalSource::OmpFd,
                observed_at: Some(now),
                evidence: Evidence::Process { pid },
            });
        }
    }
}

/// One `git` resolution per unique folder, in folder order.
///
/// The `BTreeSet` the caller built is the cache: a folder appears once, so it is probed once,
/// and the result order is deterministic (which keeps the snapshot comparable in tests).
fn resolve_repos(probe: &RepoProbe, folders: BTreeSet<PathBuf>) -> Vec<RepoResolution> {
    folders
        .into_iter()
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(|folder| {
            let outcome = match probe.resolve(&folder) {
                Ok(Some(info)) => repository_outcome(info),
                Ok(None) => RepoOutcome::PlainFolder,
                Err(error) => probe_failure_outcome(&error),
            };
            RepoResolution { folder, outcome }
        })
        .collect()
}

/// The core's mirror of a resolved repository.
///
/// `RepoInfo::folder` is dropped here rather than re-checked: it is the same folder that was
/// asked about (the probe echoes it verbatim), and `RepoResolution` already carries that as its
/// join key. Re-deriving it from the probe's copy would create a second spelling of the key.
fn repository_outcome(info: RepoInfo) -> RepoOutcome {
    RepoOutcome::Repository {
        root: info.root,
        toplevel: info.toplevel,
        worktree: info.worktree,
    }
}

/// The core's mirror of a probe failure.
///
/// Exhaustive, no `_` arm: the two structural refusals are *answers about the folder* that
/// grouping and Resurrect must tell apart from "not a repository", while the four operational
/// failures all mean the same thing — we could not look — and carry the probe's own message so
/// the shell can surface it verbatim.
fn probe_failure_outcome(error: &RepoProbeError) -> RepoOutcome {
    match error {
        RepoProbeError::FolderGone { .. } => RepoOutcome::FolderGone,
        RepoProbeError::WorktreeLinkBroken { gitdir, .. } => RepoOutcome::WorktreeLinkBroken {
            gitdir: gitdir.clone(),
        },
        RepoProbeError::Unavailable { .. }
        | RepoProbeError::Timeout { .. }
        | RepoProbeError::CommandFailed { .. }
        | RepoProbeError::Unparseable { .. } => RepoOutcome::Unresolved {
            expected: "the repository this folder belongs to".to_owned(),
            found: error.to_string(),
        },
    }
}

/// Probes one already-planned Finder opening's folders, behind the worker boundary (D1).
///
/// Mirrors the pre-arc `Shell::enrich_finder` probe exactly: one `is_dir` per folder and, only
/// when that answers yes, the same per-ancestor [`repo_root_for`] walk `plan`'s own path uses —
/// so a folder that is not there is never asked about, and [`RepoRoot::Unknown`] records "we did
/// not ask" rather than the claim "no repository". The `Enrichment` cache and its
/// publish-on-query-mutation semantics are the caller's and preserved unchanged; this function
/// returns only the facts it earned. The budget is checked *between* probes, as the pre-arc shell
/// checked it: what a spent budget stops before simply stays unrecorded and leads the next
/// gather's plan for the same opening.
///
/// The per-ancestor `git` crossings are accumulated into `repo_git_ms` — the same probe class the
/// gather's own repository loop measures — so the Finder's subprocess cost sits beside the
/// ordinary folders' in `== Tick cost ==` rather than hidden inside the unexplained remainder of
/// the total (D9).
fn finder_enrich(
    probe: &RepoProbe,
    request: &FinderEnrichmentRequest,
    repo_git_ms: &mut u64,
) -> FinderEnrichment {
    let budget = Duration::from_millis(ENRICHMENT_BUDGET_MILLIS);
    let started = Instant::now();
    let mut facts = Vec::with_capacity(request.folders.len());
    for folder in &request.folders {
        if started.elapsed() >= budget {
            break;
        }
        let exists = folder.is_dir();
        let repo_root = if exists {
            repo_root_for(probe, folder, &CancelRequest::new(), repo_git_ms)
        } else {
            RepoRoot::Unknown
        };
        facts.push((folder.clone(), FolderFacts { exists, repo_root }));
    }
    FinderEnrichment {
        opening: request.opening,
        facts,
    }
}

/// The repository root a folder belongs to, walking up when the folder itself is gone — the
/// worker-side twin of the shell's own walk, reading the same [`RepoProbe`] the action path
/// reads, so a Finder row resolved behind the worker boundary answers exactly what `plan`'s own
/// walk would have answered.
///
/// [`RepoRoot::Unknown`] rather than [`RepoRoot::NotARepository`] the moment any ancestor's own
/// probe errors: a `git` failure partway up the walk is not the same fact as every ancestor
/// definitively answering "not a repository" (M6).
///
/// Every ancestor's `resolve` is itself a subprocess crossing, so each one is timed around the
/// real call and added to `repo_git_ms` — a Finder row's `git` work belongs to the same
/// per-folder-git probe-class measurement as the gather's own folder resolutions (D9).
///
/// `cancel` is checked before each ancestor: once requested the walk answers [`RepoRoot::Unknown`]
/// and starts no further `git` (the executable's repository ask, `ADR-0058`, D-22).
pub(crate) fn repo_root_for(
    probe: &RepoProbe,
    folder: &Path,
    cancel: &CancelRequest,
    repo_git_ms: &mut u64,
) -> RepoRoot {
    let mut unresolved = false;
    for candidate in folder.ancestors() {
        if cancel.is_requested() {
            return RepoRoot::Unknown;
        }
        let probe_started = Instant::now();
        let answer = probe.resolve(candidate);
        *repo_git_ms += elapsed_millis_since(probe_started);
        match answer {
            Ok(Some(info)) => return RepoRoot::Root(info.root),
            Ok(None) => {}
            Err(_) => unresolved = true,
        }
    }
    if unresolved {
        RepoRoot::Unknown
    } else {
        RepoRoot::NotARepository
    }
}

#[cfg(test)]
mod tests {
    use super::{Ports, gather};
    use crate::test_doubles::StubAdapter;
    use agentlemancer_core::domain::{AttributedProcess, PaneId, TabId, WindowId};
    use agentlemancer_core::domain::{
        CardId, HarnessKind, SessionId, SessionListing, SkippedSession, TickId, Timestamp,
    };
    use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
    use agentlemancer_core::ports::{
        HarnessReach, MuxError, PaneObservation, Pid, ProcessInspectError, ProcessObservation,
        TerminateError, TtyName,
    };
    use agentlemancer_core::reconcile::{PortReach, RepoOutcome, TickSnapshot};
    use agentlemancer_system::repo_probe::RepoProbe;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use tempfile::TempDir;

    /// A `FakeProcessTable` the test keeps a handle on after `Ports` has taken ownership.
    ///
    /// `Ports` holds `Box<dyn ProcessInspector>`, and `Arc<T>` does not implement the trait, so
    /// this eight-line forwarder is what lets a test assert on the *calls the fake recorded*
    /// rather than only on the snapshot that came back.
    struct SharedProcesses(Arc<FakeProcessTable>);

    impl agentlemancer_core::ports::ProcessInspector for SharedProcesses {
        fn processes_on_tty(
            &self,
            tty: &TtyName,
        ) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
            self.0.processes_on_tty(tty)
        }

        fn processes_without_tty(&self) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
            self.0.processes_without_tty()
        }

        fn terminate(&self, process: &AttributedProcess) -> Result<(), TerminateError> {
            self.0.terminate(process)
        }
    }

    const NOW: Timestamp = Timestamp::new(1_700_000_000_000);

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn pane(id: u64, tty: Option<&str>, cwd: Option<&Path>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(id),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: cwd.map(Path::to_path_buf),
            tty: tty.map(|name| TtyName::new(name.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    /// A Claude Code process exactly as a `ProcessInspector` hands it over: unattributed.
    fn process(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(TtyName::new(tty.to_owned())),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: None,
            forwards_sessions: false,
            names_session: None,
        }
    }

    /// The same process as it must appear in the snapshot: attributed by the pass.
    fn attributed(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            harness: Some(HarnessKind::ClaudeCode),
            ..process(pid, tty)
        }
    }

    /// A Claude Code process with **no controlling terminal** — a detached run, exactly as the
    /// production `ps` adapter's tty-less listing hands it over: unattributed, and on no tty.
    fn detached(pid: u32) -> ProcessObservation {
        ProcessObservation {
            tty: None,
            args: "claude bg-pty-host --bg-pty-host /tmp/cc/spare.sock".to_owned(),
            ..process(pid, "unused")
        }
    }

    /// A login shell — occupying a tty, and nobody's agent.
    fn shell(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            command: "zsh".to_owned(),
            args: "-zsh".to_owned(),
            ..process(pid, tty)
        }
    }

    /// A `tmux` client occupying the tty — nobody's agent, but a forwarder the pass must stamp
    /// `forwards_sessions: true` for.
    fn tmux_client(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            command: "tmux".to_owned(),
            args: "tmux attach".to_owned(),
            ..process(pid, tty)
        }
    }

    fn listing(session: &str, folder: &Path) -> SessionListing {
        SessionListing {
            id: CardId {
                harness: HarnessKind::ClaudeCode,
                session: SessionId::new(session.to_owned()),
            },
            title: String::new(),
            title_is_derived: false,
            folder: folder.to_path_buf(),
            last_active: None,
        }
    }

    /// Ports whose `git` probe is a binary that does not exist, so every resolution fails the
    /// same way — for the tests that are not about `git`. The worktree probe's git children see
    /// `home`'s roots, never the runner's.
    fn ports_with(
        home: &Path,
        mux: FakeMux,
        processes: FakeProcessTable,
        adapters: Vec<StubAdapter>,
    ) -> Ports {
        Ports {
            mux: Box::new(mux),
            processes: Box::new(processes),
            adapters: adapters
                .into_iter()
                .map(|adapter| {
                    Box::new(adapter) as Box<dyn agentlemancer_core::ports::HarnessAdapter>
                })
                .collect(),
            repos: RepoProbe::at(PathBuf::from("/nonexistent/agentlemancer-test-git")),
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees: crate::test_doubles::fixture_probes(home).1,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        }
    }

    fn snapshot(ports: &Ports, extra: &[PathBuf]) -> TickSnapshot {
        gather(ports, TickId::new(7), NOW, extra, &[], None)
    }

    #[test]
    fn a_pass_stamps_its_tick_and_clock_and_asks_every_adapter_once() {
        let mux = FakeMux::new();
        let dir = temp();
        mux.set_panes(vec![pane(1, Some("ttys001"), Some(dir.path()))]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        let ports = ports_with(
            dir.path(),
            mux,
            processes,
            vec![
                StubAdapter::new(HarnessKind::ClaudeCode),
                StubAdapter::new(HarnessKind::Opencode),
            ],
        );

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(snapshot.tick, TickId::new(7));
        assert_eq!(snapshot.now, NOW);
        assert_eq!(snapshot.panes.len(), 1);
        assert_eq!(snapshot.processes, vec![attributed(42, "ttys001")]);
        assert_eq!(
            snapshot
                .programs
                .iter()
                .map(|observation| observation.harness)
                .collect::<Vec<_>>(),
            vec![HarnessKind::ClaudeCode, HarnessKind::Opencode],
            "one observation per adapter, in the order they were wired"
        );
        assert_eq!(snapshot.panes_reach, PortReach::Read);
        assert_eq!(snapshot.processes_reach, PortReach::Read);
    }

    #[test]
    fn every_observed_process_reaches_the_snapshot_attributed() {
        // The pass, not the inspector, attributes — so a fake and the real `ps` adapter deliver
        // the same thing to `reconcile`, whose Rule L2 asks *whose* process occupies a pane.
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(1, Some("ttys001"), None)]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![shell(11, "ttys001"), process(42, "ttys001")],
        );
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(
            snapshot
                .processes
                .iter()
                .map(|process| process.harness)
                .collect::<Vec<_>>(),
            vec![None, Some(HarnessKind::ClaudeCode)],
            "the login shell is nobody's agent; the `claude` process is recognized as one"
        );
    }

    #[test]
    fn every_observed_process_reaches_the_snapshot_stamped_with_its_forwarder_verdict_too() {
        // The same funnel that attributes `harness` also stamps `forwards_sessions`, so
        // `reconcile`'s Rule L2 carve-out sees exactly what a real `ps` adapter would have
        // produced.
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(1, Some("ttys001"), None)]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![shell(11, "ttys001"), tmux_client(12, "ttys001")],
        );
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(
            snapshot
                .processes
                .iter()
                .map(|process| process.forwards_sessions)
                .collect::<Vec<_>>(),
            vec![false, true],
            "an ordinary shell forwards nothing; the tmux client does"
        );
    }

    #[test]
    fn a_detached_agent_process_reaches_the_snapshot_on_no_tty_at_all() {
        // FIX B. The ttys worth inspecting are learned from the panes, so a Session running with
        // no controlling terminal was in no listing and the pid its own store names could never
        // be confirmed — `reconcile`'s Rule L1 had nothing to look at, and a live Session derived
        // `Dead`. The tty-less listing is that missing input, and it carries no tty.
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(1, Some("ttys001"), None)]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        processes.set_without_tty(vec![detached(9001)]);
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        match snapshot.processes.as_slice() {
            [on_tty, off_tty] => {
                assert_eq!(on_tty.tty, Some(TtyName::new("ttys001".to_owned())));
                assert_eq!(off_tty.pid, Pid::new(9001));
                assert_eq!(
                    off_tty.tty, None,
                    "no tty is invented for a detached process"
                );
                assert_eq!(
                    off_tty.harness,
                    Some(HarnessKind::ClaudeCode),
                    "attributed by the same funnel as everything else"
                );
            }
            other => panic!("both processes must reach the snapshot, got {other:?}"),
        }
        assert_eq!(snapshot.processes_reach, PortReach::Read);
    }

    #[test]
    fn a_tty_less_process_that_is_nobodys_agent_is_not_carried_at_all() {
        // The narrowing the module documents: a machine runs hundreds of tty-less daemons, and
        // the only question this listing exists to answer is whether the pid a Session's store
        // named is *that Session's harness*, still running.
        let processes = FakeProcessTable::new();
        processes.set_without_tty(vec![
            shell(11, "unused"),
            ProcessObservation {
                tty: None,
                ..shell(12, "unused")
            },
            detached(9001),
        ]);
        let home = temp();
        let ports = ports_with(home.path(), FakeMux::new(), processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(
            snapshot
                .processes
                .iter()
                .map(|process| process.pid)
                .collect::<Vec<_>>(),
            vec![Pid::new(9001)],
            "only the processes the recognizer attributed to a Harness are carried"
        );
    }

    #[test]
    fn the_tty_less_listing_is_asked_for_exactly_once_per_pass() {
        // Once per *pass*, not once per tty and not once per pane: it is a whole-machine
        // question, and asking it repeatedly would multiply the cost of the one thing agentlemancer
        // does every second (do no harm to the observed).
        let processes = Arc::new(FakeProcessTable::new());
        let mux = FakeMux::new();
        mux.set_panes(vec![
            pane(1, Some("ttys001"), None),
            pane(2, Some("ttys002"), None),
        ]);
        let home = temp();
        let ports = Ports {
            mux: Box::new(mux),
            processes: Box::new(SharedProcesses(Arc::clone(&processes))),
            adapters: Vec::new(),
            repos: RepoProbe::at(PathBuf::from("/nonexistent/agentlemancer-test-git")),
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees: crate::test_doubles::fixture_probes(home.path()).1,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        };

        let _ = snapshot(&ports, &[]);

        assert_eq!(processes.calls_without_tty(), 1);
    }

    #[test]
    fn a_failed_tty_less_lookup_degrades_the_reach_while_keeping_what_was_read() {
        // Same rule as a broken tty: a partially inspected process table cannot support the claim
        // that a missing pid means a dead Session.
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(1, Some("ttys001"), None)]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        processes.fail_next_without_tty(ProcessInspectError::CommandFailed {
            argv: vec!["ps".to_owned(), "-A".to_owned()],
            stderr: "illegal option".to_owned(),
        });
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(snapshot.processes, vec![attributed(42, "ttys001")]);
        match &snapshot.processes_reach {
            PortReach::Unreadable { found, .. } => {
                assert!(found.contains("illegal option"), "{found}");
            }
            PortReach::Read => panic!("a failed tty-less lookup must degrade the reach"),
        }
    }

    #[test]
    fn an_unreadable_mux_makes_the_process_view_unreadable_too_and_never_skips_the_tick() {
        // The rule that keeps a `wezterm cli` failure from reading as "every agent exited": the
        // ttys worth inspecting are learned from the panes, so with no panes nothing was
        // inspected — and "nothing was inspected" must not look like "nothing is running".
        let mux = FakeMux::new();
        mux.fail_next_list_panes(MuxError::Timeout {
            argv: vec!["cli".to_owned(), "list".to_owned()],
            after_millis: 2_000,
        });
        let home = temp();
        let ports = ports_with(
            home.path(),
            mux,
            FakeProcessTable::new(),
            vec![StubAdapter::new(HarnessKind::ClaudeCode)],
        );

        let snapshot = snapshot(&ports, &[]);

        assert!(
            snapshot.panes.is_empty(),
            "expected `snapshot.panes` to be empty, got {:?}",
            snapshot.panes
        );
        assert!(
            !snapshot.panes_reach.is_read(),
            "{:?}",
            snapshot.panes_reach
        );
        assert!(
            !snapshot.processes_reach.is_read(),
            "an empty process list after a failed pane read proves nothing: {:?}",
            snapshot.processes_reach
        );
        assert_eq!(
            snapshot.programs.len(),
            1,
            "the pass still asks the Harnesses: a degraded port is data, not a skipped tick"
        );
    }

    #[test]
    fn one_broken_tty_degrades_the_whole_process_reach_while_keeping_what_was_read() {
        let mux = FakeMux::new();
        mux.set_panes(vec![
            pane(1, Some("ttys001"), None),
            pane(2, Some("ttys002"), None),
        ]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        processes.fail_next_lookup(
            TtyName::new("ttys002".to_owned()),
            ProcessInspectError::CommandFailed {
                argv: vec!["ps".to_owned()],
                stderr: "illegal option".to_owned(),
            },
        );
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(
            snapshot.processes,
            vec![attributed(42, "ttys001")],
            "what was read is kept; only the claim about completeness changes"
        );
        match &snapshot.processes_reach {
            PortReach::Unreadable { found, .. } => {
                assert!(found.contains("illegal option"), "{found}");
            }
            PortReach::Read => panic!("a failed lookup must degrade the reach"),
        }
    }

    #[test]
    fn a_broken_tty_is_recorded_against_that_tty_alone() {
        // The other half of the test above: the whole-table reach degrades, *and* the per-tty
        // record names which tty it was — so `reconcile` can answer one Card without answering
        // the other (`R55-CORE-001`).
        let mux = FakeMux::new();
        mux.set_panes(vec![
            pane(1, Some("ttys001"), None),
            pane(2, Some("ttys002"), None),
        ]);
        let processes = FakeProcessTable::new();
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        processes.fail_next_lookup(
            TtyName::new("ttys002".to_owned()),
            ProcessInspectError::CommandFailed {
                argv: vec!["ps".to_owned()],
                stderr: "illegal option".to_owned(),
            },
        );
        let home = temp();
        let ports = ports_with(home.path(), mux, processes, Vec::new());

        let snapshot = snapshot(&ports, &[]);

        assert!(
            snapshot
                .tty_processes_reach
                .answered(&TtyName::new("ttys001".to_owned())),
            "the tty that answered is not made unreadable by its neighbour"
        );
        assert!(
            !snapshot
                .tty_processes_reach
                .answered(&TtyName::new("ttys002".to_owned())),
            "the tty that failed is the one recorded as unreadable"
        );
        assert_eq!(
            snapshot.tty_processes_reach.unreadable().len(),
            1,
            "one tty failed, so exactly one is named"
        );
        match snapshot.tty_processes_reach.unreadable().first() {
            Some((tty, found)) => {
                assert_eq!(tty.as_str(), "ttys002");
                assert!(found.contains("illegal option"), "{found}");
            }
            None => panic!("the failed tty must carry what it failed with, verbatim"),
        }
    }

    #[test]
    fn each_tty_is_inspected_exactly_once_however_many_panes_share_it() {
        // A tty is asked about once per *tty*, not once per pane: several panes in one tab share
        // a terminal device, and a tick that shelled out to `ps` once per pane would multiply
        // the cost of the one thing agentlemancer does every second (do no harm to the observed).
        let processes = Arc::new(FakeProcessTable::new());
        processes.set_tty(
            TtyName::new("ttys001".to_owned()),
            vec![process(42, "ttys001")],
        );
        let mux = FakeMux::new();
        mux.set_panes(vec![
            pane(1, Some("ttys001"), None),
            pane(2, Some("ttys001"), None),
            pane(3, Some("ttys002"), None),
            // A pane the mux reported no tty for: nothing to ask about, and nothing invented.
            pane(4, None, None),
        ]);
        let home = temp();
        let ports = Ports {
            mux: Box::new(mux),
            processes: Box::new(SharedProcesses(Arc::clone(&processes))),
            adapters: Vec::new(),
            repos: RepoProbe::at(PathBuf::from("/nonexistent/agentlemancer-test-git")),
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees: crate::test_doubles::fixture_probes(home.path()).1,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        };

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(
            processes.calls(),
            vec![
                TtyName::new("ttys001".to_owned()),
                TtyName::new("ttys002".to_owned()),
            ],
            "one lookup per distinct tty, and none for the pane that had none"
        );
        assert_eq!(snapshot.processes, vec![attributed(42, "ttys001")]);
        assert_eq!(snapshot.processes_reach, PortReach::Read);
    }

    #[test]
    fn a_program_that_could_not_be_read_travels_as_data() {
        let unreadable = HarnessReach::Unreadable {
            path: PathBuf::from("/home/u/.local/share/opencode/opencode.db"),
            expected: "a session table".to_owned(),
            found: "database is locked".to_owned(),
        };
        let skipped = SkippedSession {
            harness: HarnessKind::ClaudeCode,
            path: PathBuf::from("/home/u/.claude/projects/x/s.jsonl"),
            expected: "a cwd field".to_owned(),
            found: "none in the first 64KiB".to_owned(),
        };
        let home = temp();
        let ports = ports_with(
            home.path(),
            FakeMux::new(),
            FakeProcessTable::new(),
            vec![
                StubAdapter::new(HarnessKind::ClaudeCode).with_skipped(vec![skipped.clone()]),
                StubAdapter::new(HarnessKind::Opencode).with_reach(unreadable.clone()),
            ],
        );

        let snapshot = snapshot(&ports, &[]);

        assert_eq!(snapshot.programs[0].skipped, vec![skipped]);
        assert_eq!(snapshot.programs[1].reach, unreadable);
    }

    #[test]
    fn a_git_that_cannot_be_run_resolves_to_unresolved_rather_than_to_no_repository() {
        // "We could not look" is not "there is no repository": grouping falls back to the
        // folder either way, but only one of them is a degradation the shell surfaces.
        let dir = temp();
        let ports = ports_with(
            dir.path(),
            FakeMux::new(),
            FakeProcessTable::new(),
            vec![
                StubAdapter::new(HarnessKind::ClaudeCode)
                    .with_sessions(vec![listing("s1", dir.path())]),
            ],
        );

        let snapshot = snapshot(&ports, &[]);

        match snapshot.repos.as_slice() {
            [resolution] => {
                assert_eq!(resolution.folder, dir.path());
                match &resolution.outcome {
                    RepoOutcome::Unresolved { found, .. } => {
                        assert!(found.contains("git"), "{found}");
                    }
                    other => panic!("a missing git must be Unresolved, got {other:?}"),
                }
            }
            other => panic!("exactly one folder must be probed, got {other:?}"),
        }
    }

    #[test]
    fn a_folder_outside_any_repository_is_a_plain_folder() {
        // Real `git`, real temp directory: the local substitute is higher-fidelity than a mock
        // and never touches a repository of the developer's.
        let dir = temp();
        let (repos, worktrees) = crate::test_doubles::fixture_probes(dir.path());
        let ports = Ports {
            mux: Box::new(FakeMux::new()),
            processes: Box::new(FakeProcessTable::new()),
            adapters: Vec::new(),
            repos,
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        };

        let snapshot = snapshot(&ports, &[dir.path().to_path_buf()]);

        match snapshot.repos.as_slice() {
            [resolution] => assert_eq!(
                resolution.outcome,
                RepoOutcome::PlainFolder,
                "a temp dir is nobody's working tree"
            ),
            other => panic!("exactly one folder must be probed, got {other:?}"),
        }
    }

    #[test]
    fn every_folder_source_is_probed_once_and_empty_paths_are_skipped() {
        let dir = temp();
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(1, None, Some(dir.path()))]);
        let ports = ports_with(
            dir.path(),
            mux,
            FakeProcessTable::new(),
            // The same folder from a second source: it must still cost one probe.
            vec![
                StubAdapter::new(HarnessKind::ClaudeCode)
                    .with_sessions(vec![listing("s1", dir.path())]),
            ],
        );

        let snapshot = snapshot(
            &ports,
            &[
                dir.path().to_path_buf(),
                PathBuf::new(),
                PathBuf::from("/other"),
            ],
        );

        let folders: Vec<&Path> = snapshot
            .repos
            .iter()
            .map(|resolution| resolution.folder.as_path())
            .collect();
        assert_eq!(
            folders,
            vec![Path::new("/other"), dir.path()],
            "unique folders, in a deterministic order, and no empty path"
        );
    }

    // ---- probe_screens: the two things it refuses to spend a process on (ADR-0013) -------------

    mod probing_screens {
        use super::super::{SCREEN_BUDGET_MILLIS, probe_screens};
        use agentlemancer_core::domain::{
            CardId, HarnessKind, PaneId, SessionId, TickId, Timestamp, VerifiedPane,
        };
        use agentlemancer_core::ports::fakes::{FakeMux, MuxCall};
        use agentlemancer_core::screen::{NotProbed, ScreenProbe};
        use std::time::Duration;

        const THIS_TICK: u64 = 7;

        fn probe(session: &str, pane: u64, tick: u64) -> ScreenProbe {
            ScreenProbe {
                card: CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new(session.to_owned()),
                },
                pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(tick)),
            }
        }

        fn reads(mux: &FakeMux) -> Vec<u64> {
            mux.calls()
                .iter()
                .filter_map(|call| match call {
                    MuxCall::ReadScreen { pane, tick: _ } => Some(pane.as_u64()),
                    MuxCall::ListPanes
                    | MuxCall::Spawn(_)
                    | MuxCall::Activate { .. }
                    | MuxCall::SetZoom { .. }
                    | MuxCall::MovePane { .. }
                    | MuxCall::SpawnIntoPortal { .. }
                    | MuxCall::MovePaneIntoPortal { .. }
                    | MuxCall::ReleaseShadowrealm
                    | MuxCall::SetTabTitle { .. }
                    | MuxCall::SpawnLayout(_)
                    | MuxCall::ActivateSpawned { .. }
                    | MuxCall::ReadPreview { .. } => None,
                })
                .collect()
        }

        #[test]
        fn a_pane_verified_in_another_tick_is_never_read() {
            // Unreachable through `plan_probes`, which mints its probes from *this* tick's Rule V
            // answers — and guarded anyway, because a remembered pane id after a mux restart is a
            // stranger's terminal (Blast Radius). One integer comparison against that.
            let mux = FakeMux::new();
            mux.set_screen(PaneId::new(5), "anything at all".to_owned());

            let read = probe_screens(
                &mux,
                &[
                    probe("stale", 5, THIS_TICK - 1),
                    probe("fresh", 6, THIS_TICK),
                ],
                TickId::new(THIS_TICK),
                Timestamp::new(1_000),
                Duration::from_millis(SCREEN_BUDGET_MILLIS),
            );

            assert_eq!(
                reads(&mux),
                vec![6],
                "the stale-stamped pane was never asked about: {:?}",
                mux.calls()
            );
            assert_eq!(
                read.declined,
                vec![(
                    CardId {
                        harness: HarnessKind::ClaudeCode,
                        session: SessionId::new("stale".to_owned()),
                    },
                    NotProbed::PaneNotVerified
                )],
                "and it is declined in the plan's own words rather than silently dropped"
            );
            assert_eq!(read.screens.len(), 1);
        }

        #[test]
        fn an_exhausted_budget_stops_the_probing_and_says_so() {
            // A zero budget is the same arithmetic a spent one is, with no clock to wait on: the
            // check is `elapsed >= budget` and elapsed is never negative. What it pins is that the
            // budget is consulted *before* each spawn, so an over-budget tick costs no process at
            // all rather than one already-started one.
            let mux = FakeMux::new();
            mux.set_screen(PaneId::new(5), "anything at all".to_owned());

            let read = probe_screens(
                &mux,
                &[probe("a", 5, THIS_TICK), probe("b", 6, THIS_TICK)],
                TickId::new(THIS_TICK),
                Timestamp::new(1_000),
                Duration::ZERO,
            );

            assert!(
                reads(&mux).is_empty(),
                "not one process was spawned: {:?}",
                mux.calls()
            );
            assert!(
                read.screens.is_empty(),
                "expected `read.screens` to be empty, got {:?}",
                read.screens
            );
            let reasons: Vec<&NotProbed> = read.declined.iter().map(|(_card, why)| why).collect();
            assert!(
                reasons
                    .iter()
                    .all(|why| matches!(why, NotProbed::BudgetSpent { .. })),
                "every skipped probe says why, and it is the budget: {reasons:?}"
            );
            assert_eq!(reasons.len(), 2);
        }

        #[test]
        fn the_ordinary_budget_reads_every_planned_pane() {
            // The bound is a tail-guard, not a throttle: a plan of four cheap reads on a quiet
            // machine spends all four, which is what makes the cap the number that governs.
            let mux = FakeMux::new();
            let read = probe_screens(
                &mux,
                &[
                    probe("a", 1, THIS_TICK),
                    probe("b", 2, THIS_TICK),
                    probe("c", 3, THIS_TICK),
                    probe("d", 4, THIS_TICK),
                ],
                TickId::new(THIS_TICK),
                Timestamp::new(1_000),
                Duration::from_millis(SCREEN_BUDGET_MILLIS),
            );

            assert_eq!(reads(&mux), vec![1, 2, 3, 4]);
            assert_eq!(read.screens.len(), 4);
            assert!(
                read.declined.is_empty(),
                "expected `read.declined` to be empty, got {:?}",
                read.declined
            );
            assert!(
                read.failures.is_empty(),
                "expected `read.failures` to be empty, got {:?}",
                read.failures
            );
        }
    }

    /// Arc 13, saboteur finding S06 (operator-written test, 2026-10-05): the open-file channel's
    /// ownership signal must be labelled `SignalSource::OmpFd`. Relabelled as any other source,
    /// `reconcile` stops treating it as the proven owner, and only the e2e journey J18 noticed.
    mod omp_fd_wiring {
        use super::{HarnessKind, HarnessReach, Pid, ProcessObservation, SessionId, Timestamp};
        use agentlemancer_core::ports::{
            Evidence, HarnessObservation, OpenFileProbe, OpenFilesError, ProcessFactError,
            ProcessStart, SignalSource,
        };
        use std::path::PathBuf;

        /// One pid holding one top-level omp Session file open.
        struct HoldsOne(PathBuf);

        impl OpenFileProbe for HoldsOne {
            fn open_files(&self, _pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError> {
                Ok(vec![self.0.clone()])
            }
            fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError> {
                Err(ProcessFactError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
            fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError> {
                Err(ProcessFactError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
        }

        #[test]
        fn a_proven_owner_is_published_as_an_omp_fd_signal() {
            let temp = super::temp();
            let sessions = temp.path().join("sessions");
            let slug = sessions.join("-git-proj");
            if let Err(error) = std::fs::create_dir_all(&slug) {
                panic!("the slug dir must be creatable, got {error:?}");
            }
            let file =
                slug.join("2026-10-04T16-28-11-151Z_01a10373-ec0f-75c4-b6d3-3b0ac3f71c4b.jsonl");
            if let Err(error) = std::fs::write(&file, "") {
                panic!("the session file must be writable, got {error:?}");
            }
            let mut programs = vec![HarnessObservation {
                harness: HarnessKind::Omp,
                at: Timestamp::new(1_000),
                reach: HarnessReach::Read,
                sessions: Vec::new(),
                signals: Vec::new(),
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            }];
            let omp = ProcessObservation {
                command: "omp".to_owned(),
                args: "omp".to_owned(),
                harness: Some(HarnessKind::Omp),
                ..super::process(4242, "/dev/pts/7")
            };

            crate::gather::fd_wiring(
                &mut programs,
                &[omp],
                &sessions,
                &HoldsOne(file),
                Timestamp::new(2_000),
            );

            let signals = &programs[0].signals;
            assert_eq!(signals.len(), 1, "exactly one proven owner: {signals:?}");
            assert_eq!(signals[0].source, SignalSource::OmpFd);
            assert_eq!(
                signals[0].session,
                SessionId::new("01a10373-ec0f-75c4-b6d3-3b0ac3f71c4b".to_owned())
            );
            assert_eq!(
                signals[0].evidence,
                Evidence::Process {
                    pid: Pid::new(4242)
                }
            );
            assert_eq!(signals[0].observed_at, Some(Timestamp::new(2_000)));
        }
    }

    /// Arc 13, criterion 43 (QA-OMP-FRESH-FIRST-REPLY-DEAD, operator ruling Q14; operator-written
    /// test, 2026-10-06): omp's per-terminal breadcrumb names the Session of the one interactive
    /// omp on that tty whose argv names none — a hint with the argv hint's standing, never more.
    mod omp_breadcrumb_wiring {
        use super::{HarnessKind, HarnessReach, ProcessObservation, SessionId, Timestamp};
        use agentlemancer_core::domain::CardId;
        use agentlemancer_core::ports::{
            HarnessObservation, OpenFileProbe, OpenFilesError, Pid, ProcessFactError, ProcessStart,
        };
        use std::path::{Path, PathBuf};

        /// A probe answering only `started`, with a fixed answer; every other read is a refusal.
        struct StartedAs(Result<ProcessStart, ()>);

        impl OpenFileProbe for StartedAs {
            fn open_files(&self, pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError> {
                Err(OpenFilesError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
            fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError> {
                Err(ProcessFactError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
            fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError> {
                self.0.map_err(|()| ProcessFactError::Unreadable {
                    pid,
                    reason: "scripted".to_owned(),
                })
            }
        }

        /// A Linux-shaped start long before any crumb a test writes.
        fn long_ago() -> StartedAs {
            StartedAs(Ok(ProcessStart {
                earliest: Timestamp::new(0),
                latest: Timestamp::new(20),
                whole_second: false,
            }))
        }

        /// A start whose interval is `[crumb + before, crumb + after]` (milliseconds around the crumb's own mtime).
        fn around(crumb: i64, before: i64, after: i64, whole_second: bool) -> StartedAs {
            StartedAs(Ok(ProcessStart {
                earliest: Timestamp::new(crumb + before),
                latest: Timestamp::new(crumb + after),
                whole_second,
            }))
        }

        /// The macOS shape for a start in the second `S = crumb − delta`: `[S − 1 ms, S + 1 000 ms]`.
        fn second_started(crumb: i64, delta: i64) -> StartedAs {
            around(crumb, -delta - 1, -delta + 1_000, true)
        }

        /// The crumb file's mtime in whole milliseconds, read the way the reader reads it.
        fn crumb_mtime(agent: &Path) -> i64 {
            let Ok(meta) = std::fs::metadata(agent.join("terminal-sessions").join("pts-7")) else {
                panic!("the crumb must exist");
            };
            match agentlemancer_agents::mtime_millis(&meta) {
                Some(time) => time.as_millis(),
                None => panic!("the crumb must have an mtime"),
            }
        }

        /// What the wiring names for the only omp on `pts/7` given `probe`.
        fn named(agent: &Path, probe: &StartedAs) -> Option<CardId> {
            let mut processes = vec![omp(4242, Some("/dev/pts/7"), "omp")];
            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                agent,
                probe,
            );
            processes[0].names_session.clone()
        }

        const FRESH: &str = "01a107c3-78d2-706b-991e-cc4d842ea131";
        const RESUMED: &str = "01a10373-ec0f-75c4-b6d3-3b0ac3f71c4b";

        fn programs(harness: HarnessKind) -> Vec<HarnessObservation> {
            vec![HarnessObservation {
                harness,
                at: Timestamp::new(1_000),
                reach: HarnessReach::Read,
                sessions: Vec::new(),
                signals: Vec::new(),
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            }]
        }

        /// An agent dir whose `pts-7` crumb names [`FRESH`]'s depth-2 file.
        fn agent_with_crumb(agent: &Path) {
            let file = agent
                .join("sessions")
                .join("-git-proj")
                .join(format!("2026-10-04T16-33-33-394Z_{FRESH}.jsonl"));
            let crumbs = agent.join("terminal-sessions");
            for dir in [file.parent().unwrap_or(agent), crumbs.as_path()] {
                if let Err(error) = std::fs::create_dir_all(dir) {
                    panic!("{} must be creatable, got {error:?}", dir.display());
                }
            }
            if let Err(error) = std::fs::write(&file, "") {
                panic!("the session file must be writable, got {error:?}");
            }
            if let Err(error) = std::fs::write(
                crumbs.join("pts-7"),
                format!("/git/proj\n{}\n", file.display()),
            ) {
                panic!("the crumb must be writable, got {error:?}");
            }
        }

        fn omp(pid: u32, tty: Option<&str>, args: &str) -> ProcessObservation {
            ProcessObservation {
                tty: tty.map(|name| agentlemancer_core::ports::TtyName::new(name.to_owned())),
                command: "omp".to_owned(),
                args: args.to_owned(),
                harness: Some(HarnessKind::Omp),
                ..super::process(pid, "unused")
            }
        }

        fn card(session: &str) -> CardId {
            CardId {
                harness: HarnessKind::Omp,
                session: SessionId::new(session.to_owned()),
            }
        }

        #[test]
        fn the_only_omp_on_a_tty_is_named_by_that_ttys_crumb() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut processes = vec![omp(4242, Some("/dev/pts/7"), "omp")];

            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                temp.path(),
                &long_ago(),
            );

            assert_eq!(processes[0].names_session, Some(card(FRESH)));
        }

        #[test]
        fn two_omps_on_one_tty_are_named_by_neither() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut processes = vec![
                omp(4242, Some("/dev/pts/7"), "omp"),
                omp(4343, Some("/dev/pts/7"), "omp"),
            ];

            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                temp.path(),
                &long_ago(),
            );

            assert_eq!(processes[0].names_session, None);
            assert_eq!(processes[1].names_session, None);
        }

        #[test]
        fn an_argv_hint_is_never_replaced_by_the_crumb() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut processes = vec![ProcessObservation {
                names_session: Some(card(RESUMED)),
                ..omp(4242, Some("/dev/pts/7"), &format!("omp --resume {RESUMED}"))
            }];

            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                temp.path(),
                &long_ago(),
            );

            assert_eq!(processes[0].names_session, Some(card(RESUMED)));
        }

        /// A probe recording every pid whose start it was asked for; the start it answers is long before any crumb.
        struct CountingStarts(std::sync::Mutex<Vec<Pid>>);

        impl OpenFileProbe for CountingStarts {
            fn open_files(&self, pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError> {
                Err(OpenFilesError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
            fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError> {
                Err(ProcessFactError::Unreadable {
                    pid,
                    reason: "not asked".to_owned(),
                })
            }
            fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError> {
                if let Ok(mut asked) = self.0.lock() {
                    asked.push(pid);
                }
                long_ago().started(pid)
            }
        }

        /// ADR-0059's bound: a start is read only for an omp a crumb is about to name — the one omp on its tty, with
        /// no argv hint, whose tty has a crumb — and never for any other process of the gather.
        #[test]
        fn a_start_is_read_only_for_the_one_omp_a_crumb_is_about_to_name() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut processes = vec![
                omp(4242, Some("/dev/pts/7"), "omp"),
                // Another tty with no crumb.
                omp(4343, Some("/dev/pts/8"), "omp"),
                // An argv hint already names its Session.
                ProcessObservation {
                    names_session: Some(card(RESUMED)),
                    ..omp(4444, Some("/dev/pts/9"), &format!("omp --resume {RESUMED}"))
                },
                // No tty.
                omp(4545, None, "omp"),
                // Two omps on one tty (a crumb exists for neither tty name below, and neither is eligible).
                omp(4646, Some("/dev/pts/10"), "omp"),
                omp(4747, Some("/dev/pts/10"), "omp"),
                // Not attributed to omp, on the crumb's own tty.
                ProcessObservation {
                    harness: None,
                    ..omp(4848, Some("/dev/pts/7"), "omp --no-session")
                },
                // Another Harness.
                ProcessObservation {
                    harness: Some(HarnessKind::ClaudeCode),
                    ..omp(4949, Some("/dev/pts/7"), "claude")
                },
            ];
            let probe = CountingStarts(std::sync::Mutex::new(Vec::new()));

            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                temp.path(),
                &probe,
            );

            let asked = probe
                .0
                .lock()
                .map(|asked| asked.clone())
                .unwrap_or_default();
            assert_eq!(asked, vec![Pid::new(4242)], "exactly one start read");
            assert_eq!(processes[0].names_session, Some(card(FRESH)));
        }

        #[test]
        fn a_process_that_is_not_an_attributed_omp_is_never_named() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut processes = vec![
                // Excluded by recognition (`--no-session`, `-p`, a subcommand): unattributed.
                ProcessObservation {
                    harness: None,
                    ..omp(4242, Some("/dev/pts/7"), "omp --no-session")
                },
            ];

            crate::gather::breadcrumb_wiring(
                &mut processes,
                &programs(HarnessKind::Omp),
                temp.path(),
                &long_ago(),
            );

            assert_eq!(processes[0].names_session, None);
        }

        #[test]
        fn a_ttyless_omp_or_one_without_an_omp_adapter_is_never_named() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let mut ttyless = vec![omp(4242, None, "omp")];
            crate::gather::breadcrumb_wiring(
                &mut ttyless,
                &programs(HarnessKind::Omp),
                temp.path(),
                &long_ago(),
            );
            assert_eq!(ttyless[0].names_session, None, "no tty, no crumb");

            let mut unobserved = vec![omp(4242, Some("/dev/pts/7"), "omp")];
            crate::gather::breadcrumb_wiring(
                &mut unobserved,
                &programs(HarnessKind::ClaudeCode),
                temp.path(),
                &long_ago(),
            );
            assert_eq!(
                unobserved[0].names_session, None,
                "no omp adapter observed, no omp hint"
            );
        }

        #[test]
        fn s2_a4_a_crumb_older_than_the_omp_names_nothing() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let written = crumb_mtime(temp.path());
            // The omp now on the tty started a minute after the predecessor wrote the crumb.
            assert_eq!(
                named(temp.path(), &around(written, 60_000, 60_020, false)),
                None
            );
            // The same on a whole-second start (macOS): the crumb is before the start's second.
            assert_eq!(named(temp.path(), &second_started(written, -60_000)), None);
        }

        #[test]
        fn s2_a4_the_omps_own_crumb_names_its_session() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let written = crumb_mtime(temp.path());
            // Started 400 ms before its crumb, inside D2's 317–1 333 ms margins.
            assert_eq!(
                named(temp.path(), &around(written, -420, -380, false)),
                Some(card(FRESH))
            );
        }

        #[test]
        fn s2_a4_an_unreadable_start_names_nothing() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            assert_eq!(named(temp.path(), &StartedAs(Err(()))), None);
        }

        /// The wiring's output in one tick: a Raised predecessor listed under the crumb's Session, the new omp on its
        /// tty, no `OmpFd` signal (it has no session file open), reconciled — the predecessor's Card state.
        fn predecessor_state(
            agent: &Path,
            probe: &StartedAs,
        ) -> agentlemancer_core::domain::CardState {
            use agentlemancer_core::domain::{
                CardId, PaneId, SessionListing, TabId, TickId, TrackingState, TrackingStateParts,
                WindowId,
            };
            use agentlemancer_core::ports::{PaneObservation, TtyName};
            use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach};
            let predecessor = card(FRESH);
            let mut processes = vec![omp(4242, Some("/dev/pts/7"), "omp")];
            let mut programs = programs(HarnessKind::Omp);
            programs[0].sessions.push(SessionListing {
                id: predecessor.clone(),
                title: "J81 Predecessor".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/git/proj"),
                last_active: Some(Timestamp::new(500)),
            });
            crate::gather::breadcrumb_wiring(&mut processes, &programs, agent, probe);
            let snapshot = TickSnapshot {
                tick: TickId::new(1),
                now: Timestamp::new(1_000),
                panes: vec![PaneObservation {
                    is_active: false,
                    pane: PaneId::new(1),
                    tab: TabId::new(1),
                    window: WindowId::new(1),
                    workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
                    cwd: Some(PathBuf::from("/git/proj")),
                    tty: Some(TtyName::new("/dev/pts/7".to_owned())),
                    tab_title: None,
                    pane_title: None,
                    is_zoomed: false,
                }],
                panes_reach: PortReach::Read,
                processes,
                processes_reach: PortReach::Read,
                tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
                ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
                programs,
                repos: Vec::new(),
                spawns: Vec::new(),
                home: None,
                lineage: agentlemancer_core::lineage::LineageResolution::default(),
                screens: Vec::new(),
                attended: Vec::new(),
                delivery_watermark: None,
                focus: agentlemancer_core::ports::FocusReading::NoClients,
                plain_folders: std::collections::BTreeMap::new(),
                crypts: Vec::new(),
            };
            let tracking = TrackingState::from_parts(TrackingStateParts {
                tracked: [predecessor.clone()].into(),
                buried: std::collections::BTreeSet::new(),
                adopted: std::collections::BTreeSet::new(),
                aliases: std::collections::BTreeMap::new(),
                group_order: Vec::new(),
                collapsed: std::collections::BTreeSet::new(),
                card_order: std::collections::BTreeMap::new(),
                lineage_expanded: std::collections::BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            });
            let reconciled = agentlemancer_core::reconcile::reconcile(
                &snapshot,
                &agentlemancer_core::events_fold::FoldedEvents::new(),
                tracking,
                &agentlemancer_core::rules::RuleSet::new(Vec::new()),
            );
            let found = reconciled
                .derived
                .cards
                .iter()
                .find(|candidate| candidate.id == predecessor)
                .map(|candidate| candidate.state);
            let CardId { .. } = predecessor;
            match found {
                Some(state) => state,
                None => panic!("the Raised predecessor must have a Card"),
            }
        }

        #[test]
        fn s2_a4_the_predecessors_dead_card_stays_dead() {
            use agentlemancer_core::domain::CardState;
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let written = crumb_mtime(temp.path());
            // The new omp started a minute after the predecessor's crumb and has no session file open: Dead.
            assert_eq!(
                predecessor_state(temp.path(), &around(written, 60_000, 60_020, false)),
                CardState::Dead
            );
            // Control: with the crumb written after the omp's start, the same tick reads the Card alive.
            assert_ne!(
                predecessor_state(temp.path(), &around(written, -420, -380, false)),
                CardState::Dead,
                "the omp's own crumb still names its Session"
            );
        }

        #[test]
        fn s2_a4_a_fine_start_names_only_past_latest() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let written = crumb_mtime(temp.path());
            assert_eq!(
                named(temp.path(), &around(written, -15, 15, false)),
                None,
                "inside"
            );
            assert_eq!(
                named(temp.path(), &around(written, -20, 0, false)),
                None,
                "mtime == latest"
            );
            assert_eq!(
                named(temp.path(), &around(written, -21, -1, false)),
                Some(card(FRESH)),
                "mtime == latest + 1 ms"
            );
        }

        #[test]
        fn s2_a4_a_whole_second_start_names_inside_the_second_and_nothing_before_it() {
            let temp = super::temp();
            agent_with_crumb(temp.path());
            let written = crumb_mtime(temp.path());
            for (delta, names, what) in [
                (0, true, "at S"),
                (500, true, "S + 500 ms"),
                (1_001, true, "S + 1 001 ms"),
                (-1, false, "S − 1 ms"),
                (-5_000, false, "S − 5 000 ms"),
            ] {
                let expected = names.then(|| card(FRESH));
                assert_eq!(
                    named(temp.path(), &second_started(written, delta)),
                    expected,
                    "{what}"
                );
            }
        }
    }

    /// A stand-in `wezterm` at `dir/wezterm` that prints `listing` whatever it is asked, written
    /// by [`agentlemancer_testkit::write_executable`] so no fork can make its exec fail with
    /// `ETXTBSY`.
    fn wezterm_printing(dir: &Path, listing: &str) -> PathBuf {
        let listing_file = dir.join("listing.json");
        if let Err(error) = std::fs::write(&listing_file, listing) {
            panic!("writing the listing: {error}");
        }
        let program = dir.join("wezterm");
        let script = format!("#!/bin/sh\ncat '{}'\n", listing_file.display());
        if let Err(error) = agentlemancer_testkit::write_executable(&program, &script) {
            panic!("the stand-in's writer: {error}");
        }
        program
    }

    /// A live pane, a pane held after its process exited (`"cwd": ""`), another live pane —
    /// captured from a private headless mux.
    const LIST_HELD_PANE: &str =
        include_str!("../../agentlemancer-system/fixtures/wezterm/list_held_pane.json");

    #[test]
    fn one_pane_with_an_empty_cwd_leaves_the_mux_readable() {
        // Arrange
        let dir = temp();
        let mux = agentlemancer_system::wezterm::WeztermCli::at(wezterm_printing(
            dir.path(),
            LIST_HELD_PANE,
        ));

        // Act
        let (panes, reach, _limit) = super::list_panes(&mux, None);

        // Assert
        assert_eq!(
            reach,
            PortReach::Read,
            "one held pane must not blind the tick"
        );
        assert_eq!(panes.len(), 3, "every pane reaches the tick");
        assert_eq!(panes[1].cwd, None, "the held pane reads with no folder");

        // Negative control: the same stand-in, the held pane's cwd one this parser does not
        // understand — that still fails the whole listing loudly.
        let dir = temp();
        let listing = LIST_HELD_PANE.replacen(r#""cwd": "","#, r#""cwd": "/no/scheme","#, 1);
        assert_ne!(
            listing, LIST_HELD_PANE,
            "the control must change the listing"
        );
        let mux =
            agentlemancer_system::wezterm::WeztermCli::at(wezterm_printing(dir.path(), &listing));
        let (panes, reach, _limit) = super::list_panes(&mux, None);
        assert!(
            matches!(reach, PortReach::Unreadable { .. }),
            "an unknown cwd still fails the listing loudly, got {reach:?}"
        );
        assert!(panes.is_empty(), "all-or-nothing: no partial list");
    }

    /// ADR-0057 slice 2's End of options: the builder (`summon_argv(Some(p))`) and the readers
    /// (`attribute`: recognition, the exclusion, the Session-id readers) agree for every prompt C1
    /// measured.
    mod end_of_options {
        use super::super::attribute;
        use agentlemancer_agents::claude_code::ClaudeCode;
        use agentlemancer_agents::omp::Omp;
        use agentlemancer_agents::opencode::Opencode;
        use agentlemancer_core::domain::HarnessKind;
        use agentlemancer_core::ports::{
            HarnessAdapter, Pid, ProcessObservation, SummonPrompt, TtyName,
        };
        use std::path::PathBuf;

        fn adapters() -> Vec<Box<dyn HarnessAdapter>> {
            let root = PathBuf::from("/nonexistent/agentlemancer-round-trip");
            let bin = PathBuf::from("/bin/agentlemancer");
            vec![
                Box::new(ClaudeCode::new(root.clone(), bin.clone(), root.clone())),
                Box::new(Opencode::new(
                    root.clone(),
                    root.clone(),
                    root.clone(),
                    root.clone(),
                    bin.clone(),
                    root.clone(),
                )),
                Box::new(Omp::new(root.clone(), bin, root)),
            ]
        }

        /// The process table's view of `argv`: words joined with spaces.
        fn observed(command: &str, args: String) -> ProcessObservation {
            ProcessObservation {
                pid: Pid::new(4242),
                tty: Some(TtyName::new("/dev/pts/9".to_owned())),
                command: command.to_owned(),
                args,
                harness: None,
                forwards_sessions: false,
                names_session: None,
            }
        }

        #[test]
        fn every_c1_prompt_built_by_an_adapter_reads_back_as_that_harness_naming_no_session() {
            let ses = "ses_0123456789abcdefghij";
            let uuid = "0197c1b2-0000-7000-8000-000000000001";
            let prompts = [
                "Fix the bug".to_owned(),
                "-x".to_owned(),
                "--print this sentence please".to_owned(),
                format!("--resume {uuid}"),
                format!("explain --session {ses} please"),
                format!("explain --resume {uuid} please"),
                "--no-session explain".to_owned(),
                "--mode=rpc explain".to_owned(),
                "-p explain".to_owned(),
                "line one\nline two".to_owned(),
                "it's $HOME; `id`".to_owned(),
            ];
            for adapter in adapters() {
                let (kind, command) = match adapter.harness() {
                    HarnessKind::ClaudeCode => (HarnessKind::ClaudeCode, "claude"),
                    HarnessKind::Opencode => (HarnessKind::Opencode, "opencode"),
                    HarnessKind::Omp => (HarnessKind::Omp, "omp"),
                };
                for text in &prompts {
                    let Some(prompt) = SummonPrompt::new(text.clone()) else {
                        panic!("{text:?} is a prompt")
                    };
                    let args = adapter.summon_argv(Some(&prompt)).to_vec().join(" ");
                    let attributed = attribute(
                        observed(command, args.clone()),
                        std::slice::from_ref(&adapter),
                    );
                    assert_eq!(
                        attributed.harness,
                        Some(kind),
                        "{command} {text:?}: recognised as its own Harness ({args:?})"
                    );
                    assert_eq!(
                        attributed.names_session, None,
                        "{command} {text:?}: a prompt names no Session ({args:?})"
                    );
                    if kind == HarnessKind::Omp {
                        assert!(
                            !agentlemancer_agents::recognition::is_excluded_process(&args),
                            "{text:?}: an omp running a prompt is not excluded ({args:?})"
                        );
                    }
                }
            }
        }
    }
}
