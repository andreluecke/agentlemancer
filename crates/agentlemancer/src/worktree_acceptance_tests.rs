//! Arc 15's hermetic acceptance: the prime directive through the gather path, and an
//! old `state.json`'s order fields neither read nor rewritten.
//!
//! - **Prime directive** (`ADR-0032` "Testing the prime directive"). `worktree_facts.rs` (e2e
//!   crate) proves it at the probe, calling `WorktreeProbe` directly. Here the same fixture estate
//!   is observed the way the sidebar's worker observes it — `gather_measured` then
//!   `observe_worktrees`, carried lane state, the fact lane planning every drawn row — for many
//!   gathers, and nothing under the estate changes, though the installation's system git config
//!   is hostile (a Trace2 target and a clean filter, both writing outside the estate). The
//!   negative controls rerun the very `status` and `diff` calls those gathers made, each without
//!   its one guard, in a throwaway copy — the two `ADR-0032` names, plus `GIT_CONFIG_NOSYSTEM`
//!   (slice-7 review F-2), which the resolver's environment is shown to need as well.
//! - **Old state** (review F-11). Two `state.json` files, written by the store with different
//!   permutations of `group_order` and `card_order`, over the same observations render the same
//!   list and save both fields back unchanged.
//!
//! Real `git` in temp directories (`agentlemancer_e2e::git_fixture`, whose children get a cleared
//! environment bound to the sandbox); the mux and the process table are fakes. No test sleeps.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentlemancer_core::domain::{
    CardId, ChamberId, CryptId, HarnessKind, SessionId, SessionListing, TickId, Timestamp,
    TrackingState, TrackingStateParts,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::GitAnswer;
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
use agentlemancer_core::reconcile::{Derived, Reconciled, TickSnapshot, reconcile};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{
    DISCOVERY_INTERVAL_MILLIS, ElapsedMillis, SuccessfulCadence,
};
use agentlemancer_e2e::git_fixture::{GitSandbox, WorktreeEstate, estate};
use agentlemancer_store::Store;
use agentlemancer_system::repo_cache::RepoCache;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_lanes::{FsMetadata, WorktreeLaneState};
use agentlemancer_system::worktree_probe::{
    CallOutcome, ChildEnv, GitCall, GitCallKind, GitRunner, ProcessGitRunner, WorktreeProbe,
};
use agentlemancer_ui::{CatalogView, CockpitFacts, Notices, StateSince, UiView, rows};

use crate::gather::{GatherCadences, Ports, WorktreeRequest, gather_measured, observe_worktrees};
use crate::hide::HideSet;
use crate::test_doubles::StubAdapter;

const NOW: Timestamp = Timestamp::new(1_700_000_000_000);

/// A fact-lane deadline that never binds: these tests assert what the gathers did, not how fast
/// a loaded machine spawns git. The deadline itself is tested in `worktree_gather_tests`.
const UNHURRIED: Duration = Duration::from_secs(60);

/// One tick: the sidebar's worker gathers about once a second, so the fact lane's cache (10 s)
/// lets each gather reach the planned rows after the ones it just asked, and every cache — refs
/// (5 s), facts and repository resolution (10 s) — expires and is asked again over a run.
const TICK: u64 = 1_000;

/// How many gathers the prime-directive run makes: every row asked, and asked again after each
/// cache expired, three times over.
const GATHERS: u64 = 32;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// Every git call a real runner made, recorded whole so a control can rerun it.
#[derive(Clone, Default)]
struct Recorded(Arc<Mutex<Vec<GitCall>>>);

impl Recorded {
    /// The first recorded call of `kind` whose `-C` folder is `folder`.
    fn call(&self, kind: GitCallKind, folder: &Path) -> GitCall {
        let calls = self.0.lock().map(|calls| calls.clone()).unwrap_or_default();
        match calls.into_iter().find(|call| {
            call.kind() == kind && call.argv().get(1).map(PathBuf::from).as_deref() == Some(folder)
        }) {
            Some(call) => call,
            None => panic!(
                "a {kind:?} call in {} must have been made",
                folder.display()
            ),
        }
    }
}

struct RecordingRunner {
    inner: ProcessGitRunner,
    recorded: Recorded,
}

impl GitRunner for RecordingRunner {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        if let Ok(mut calls) = self.recorded.0.lock() {
            calls.push(call.clone());
        }
        self.inner.run(call, timeout)
    }
}

/// The resolver's whole environment: `parent` plus the sandbox's `config_guards`.
fn resolver_env(
    sandbox: &GitSandbox,
    parent: &[(OsString, OsString)],
) -> Vec<(OsString, OsString)> {
    parent
        .iter()
        .cloned()
        .chain(sandbox.config_guards())
        .collect()
}

/// Production's ports over the sandbox: real `git` for the resolver and the worktree probe, both
/// with `parent` (the sandbox-bound environment) plus the sandbox's `config_guards` only — the probe's
/// allowlist would drop the guards, so they go in as fixture variables; a fake mux and process
/// table; `sessions` from a stub adapter.
fn ports(
    sandbox: &GitSandbox,
    parent: Vec<(OsString, OsString)>,
    recorded: &Recorded,
    sessions: Vec<SessionListing>,
) -> Ports {
    Ports {
        mux: Box::new(FakeMux::new()),
        processes: Box::new(FakeProcessTable::new()),
        adapters: vec![Box::new(
            StubAdapter::new(HarnessKind::ClaudeCode).with_sessions(sessions),
        )],
        repos: RepoProbe::with_env(resolver_env(sandbox, &parent)),
        fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
            "/nonexistent",
        )),
        omp_agent_dir: None,
        worktrees: WorktreeProbe::new(
            Box::new(RecordingRunner {
                inner: ProcessGitRunner::on_path(),
                recorded: recorded.clone(),
            }),
            ChildEnv::from_parent(parent).with_fixture_vars(sandbox.config_guards()),
        ),
        worktree_metadata: Box::new(FsMetadata),
    }
}

/// An installation whose system git config is hostile (slice-7 review F-2): a `git` first on
/// `PATH` that, unless `GIT_CONFIG_NOSYSTEM=1`, points `GIT_CONFIG_SYSTEM` at a config that
/// sends Trace2 events to a file outside the estate and gives `stale.txt` a clean filter writing
/// a marker outside it; the shim logs that it ran, then runs the real `git`.
struct HostileSystem {
    /// The folder holding the shim, first on the probes' `PATH`.
    bin: PathBuf,
    /// Where the hostile config sends Trace2 events: outside the estate.
    trace: PathBuf,
    /// The file the hostile clean filter creates if it ever runs: outside the estate.
    marker: PathBuf,
    /// One line per git child the shim started.
    ran: PathBuf,
}

impl HostileSystem {
    fn install(dir: &Path) -> Self {
        let real = std::env::var_os("PATH")
            .iter()
            .flat_map(std::env::split_paths)
            .map(|folder| folder.join("git"))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("a git on PATH"));
        let bin = dir.join("bin");
        ok(std::fs::create_dir_all(&bin), "the shim's folder");
        let trace = dir.join("trace-outside-the-estate.json");
        let marker = dir.join("hostile-filter-ran");
        let ran = dir.join("shim-ran");
        let attributes = dir.join("hostile-attributes");
        ok(
            std::fs::write(&attributes, "stale.txt filter=hostile\n"),
            "the hostile attributes",
        );
        let filter = dir.join("hostile-filter");
        Self::script(
            &filter,
            &format!("#!/bin/sh\ntouch '{}'\ncat\n", marker.display()),
        );
        let config = dir.join("hostile-system.gitconfig");
        ok(
            std::fs::write(
                &config,
                format!(
                    "[trace2]\n\teventTarget = \"{}\"\n\
                     [core]\n\tattributesFile = \"{}\"\n\
                     [filter \"hostile\"]\n\tclean = \"{}\"\n",
                    trace.display(),
                    attributes.display(),
                    filter.display(),
                ),
            ),
            "the hostile system config",
        );
        Self::script(
            &bin.join("git"),
            &format!(
                "#!/bin/sh\necho ran >> '{ran}'\n\
                 if [ \"${{GIT_CONFIG_NOSYSTEM-}}\" != 1 ]; then\n\
                 \tGIT_CONFIG_SYSTEM='{config}'\n\texport GIT_CONFIG_SYSTEM\nfi\n\
                 exec '{real}' \"$@\"\n",
                ran = ran.display(),
                config = config.display(),
                real = real.display(),
            ),
        );
        Self {
            bin,
            trace,
            marker,
            ran,
        }
    }

    fn script(path: &Path, body: &str) {
        ok(
            agentlemancer_testkit::write_executable(path, body),
            "a hostile script",
        );
    }

    /// The sandbox's parent environment with the shim's folder first on `PATH`.
    fn parent_env(&self, sandbox: &GitSandbox) -> Vec<(OsString, OsString)> {
        sandbox
            .parent_env()
            .into_iter()
            .map(|(name, value)| {
                if name == "PATH" {
                    let mut path = self.bin.clone().into_os_string();
                    path.push(":");
                    path.push(value);
                    (name, path)
                } else {
                    (name, value)
                }
            })
            .collect()
    }
}

/// The worker's state carried from gather to gather, as the sidebar's worker carries it.
struct Worker {
    lanes: WorktreeLaneState,
    repo_cache: RepoCache,
    hide: HideSet,
}

impl Worker {
    fn new(ports: &Ports) -> Self {
        Self {
            lanes: WorktreeLaneState::default(),
            repo_cache: RepoCache::new(ports.repos.clone()),
            hide: ok(HideSet::compile(&[], None), "no hide patterns"),
        }
    }

    /// One gather at `elapsed` — the folder pass, then the worktree lanes over the rows
    /// `planned` names — and the snapshot it produced.
    fn gather(
        &mut self,
        ports: &Ports,
        tracking: &TrackingState,
        planned: &[ChamberId],
        elapsed: u64,
    ) -> TickSnapshot {
        let mut discovery = SuccessfulCadence::new(DISCOVERY_INTERVAL_MILLIS);
        let elapsed = ElapsedMillis::new(elapsed);
        let generation = self.repo_cache.generation();
        let mut cadences = GatherCadences {
            elapsed,
            discovery: &mut discovery,
            repos: &mut self.repo_cache,
        };
        let extra = crate::gather::tracked_project_paths(tracking);
        let mut measured = gather_measured(
            ports,
            &mut cadences,
            TickId::new(1),
            NOW,
            &extra,
            &[],
            None,
            None,
            None,
        );
        let folded = FoldedEvents::new();
        let rules = RuleSet::new(Vec::new());
        let _costs = observe_worktrees(
            ports,
            &mut self.lanes,
            generation,
            elapsed,
            &mut measured.snapshot,
            &WorktreeRequest {
                tracking,
                folded: &folded,
                rules: &rules,
                hide: &self.hide,
                planned,
                fact_lane: UNHURRIED,
            },
        );
        measured.finish().0
    }
}

fn reconciled(snapshot: &TickSnapshot, tracking: &TrackingState) -> Reconciled {
    reconcile(
        snapshot,
        &FoldedEvents::new(),
        tracking.clone(),
        &RuleSet::new(Vec::new()),
    )
}

/// Every drawn worktree row, in list order: what the sidebar plans for the fact lane.
fn drawn_rows(derived: &Derived) -> Vec<ChamberId> {
    derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.chambers.iter().map(|chamber| chamber.id.clone()))
        .collect()
}

fn tracking(parts: TrackingParts) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: parts.tracked,
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: parts.group_order,
        collapsed: BTreeSet::new(),
        card_order: parts.card_order,
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: parts.added,
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

#[derive(Default)]
struct TrackingParts {
    tracked: BTreeSet<CardId>,
    group_order: Vec<CryptId>,
    card_order: BTreeMap<CryptId, Vec<CardId>>,
    added: BTreeSet<CryptId>,
}

// -- the prime directive ----------------------------------------------------------------------

/// Every file and directory under `root`: mode, mtime (ns) and bytes (directories by mode and
/// mtime).
fn snapshot_tree(root: &Path) -> BTreeMap<PathBuf, (u32, i128, Vec<u8>)> {
    use std::os::unix::fs::MetadataExt as _;
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(path) = pending.pop() {
        let metadata = ok(std::fs::symlink_metadata(&path), "metadata");
        let mtime =
            i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec());
        let bytes = if metadata.is_file() {
            ok(std::fs::read(&path), "read")
        } else {
            Vec::new()
        };
        if metadata.is_dir() {
            for child in ok(std::fs::read_dir(&path), "read_dir") {
                pending.push(ok(child, "dir entry").path());
            }
        }
        found.insert(path, (metadata.mode(), mtime, bytes));
    }
    found
}

/// The paths whose bytes, mode or mtime differ between two snapshots, or that only one holds.
fn changed(
    before: &BTreeMap<PathBuf, (u32, i128, Vec<u8>)>,
    after: &BTreeMap<PathBuf, (u32, i128, Vec<u8>)>,
) -> Vec<PathBuf> {
    after
        .iter()
        .filter(|(path, value)| before.get(*path) != Some(*value))
        .map(|(path, _)| path.clone())
        .chain(
            before
                .keys()
                .filter(|path| !after.contains_key(*path))
                .cloned(),
        )
        .collect()
}

fn packs(git_dir: &Path) -> usize {
    std::fs::read_dir(git_dir.join("objects/pack"))
        .map(|dir| dir.filter_map(Result::ok).count())
        .unwrap_or_default()
}

/// Copies `from` to `to` in-process (no child, so no inherited environment), keeping symlinks,
/// modes and file mtimes, which the stale-stat control depends on.
fn copy_tree(from: &Path, to: &Path) {
    let metadata = ok(std::fs::symlink_metadata(from), "metadata");
    if metadata.file_type().is_symlink() {
        let target = ok(std::fs::read_link(from), "read_link");
        ok(std::os::unix::fs::symlink(target, to), "symlink");
    } else if metadata.is_dir() {
        ok(std::fs::create_dir(to), "create_dir");
        for child in ok(std::fs::read_dir(from), "read_dir") {
            let child = ok(child, "dir entry");
            copy_tree(&child.path(), &to.join(child.file_name()));
        }
    } else {
        ok(std::fs::copy(from, to), "copy");
        let file = ok(std::fs::File::open(to), "open copy");
        ok(
            file.set_modified(ok(metadata.modified(), "mtime")),
            "set mtime",
        );
    }
}

/// Points a copied linked worktree and its copied admin directory at each other, so git run in
/// the copy can never follow a link back into the original estate.
fn relink(linked: &Path, admin: &Path, from: &Path, to: &Path) {
    let from = from.to_string_lossy().into_owned();
    let to = to.to_string_lossy().into_owned();
    for file in [linked.join(".git"), admin.join("gitdir")] {
        let text = ok(std::fs::read_to_string(&file), "a worktree link");
        ok(std::fs::write(&file, text.replace(&from, &to)), "relinking");
    }
}

/// Runs a recorded call again in the copy of the estate (paths in its argv rewritten to the
/// copy), after `edit` changed its argv and environment.
fn rerun_in_copy(
    call: &GitCall,
    from: &Path,
    to: &Path,
    edit: impl FnOnce(&mut Vec<OsString>, &mut Vec<(OsString, OsString)>),
) -> std::process::Output {
    let from = from.to_string_lossy().into_owned();
    let to = to.to_string_lossy().into_owned();
    let mut argv: Vec<OsString> = call
        .argv()
        .iter()
        .map(|arg| OsString::from(arg.to_string_lossy().replace(&from, &to)))
        .collect();
    let mut env: Vec<(OsString, OsString)> = call.env().vars().to_vec();
    edit(&mut argv, &mut env);
    ok(
        Command::new("git")
            .env_clear()
            .envs(env)
            .args(argv)
            .output(),
        "rerunning a recorded call",
    )
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One estate: the gathers, their reach, the snapshot, three controls."
)]
fn many_gathers_over_the_estate_change_no_byte_and_each_guard_is_load_bearing() {
    let dir = ok(tempfile::tempdir(), "temp dir");
    let estate = ok(
        WorktreeEstate::build(&dir.path().join("estate")),
        "building the estate",
    );
    let root = estate.sandbox.root().to_path_buf();
    // A linked worktree of the partial clone on `published`, never checked out: its lines need
    // blobs the clone never fetched, so the gathers' fact lane meets the lazy-fetch hazard.
    let partial_linked = root.join("partial-published");
    ok(
        estate.sandbox.git(
            &estate.partial,
            &[
                "worktree",
                "add",
                "--quiet",
                "--no-checkout",
                &partial_linked.to_string_lossy(),
                estate::PUBLISHED,
            ],
        ),
        "a never-checked-out worktree of the partial clone",
    );
    let packs_before = packs(&estate.partial.join(".git"));
    // The installation's system config is hostile; the probes must never read it.
    let system = HostileSystem::install(&dir.path().join("system"));

    let recorded = Recorded::default();
    let ports = ports(
        &estate.sandbox,
        system.parent_env(&estate.sandbox),
        &recorded,
        Vec::new(),
    );
    let tracking = tracking(TrackingParts {
        added: [&estate.repo, &estate.filtered, &estate.partial]
            .into_iter()
            .map(|path| CryptId::new(path.clone()))
            .collect(),
        ..TrackingParts::default()
    });
    let before = snapshot_tree(&root);

    // Many gathers a tick apart, the fact lane planning every row the last one drew.
    let mut worker = Worker::new(&ports);
    let mut planned = Vec::new();
    let mut last = None;
    for gather in 0..GATHERS {
        let snapshot = worker.gather(&ports, &tracking, &planned, gather * TICK);
        let derived = reconciled(&snapshot, &tracking).derived;
        planned = drawn_rows(&derived);
        last = Some(derived);
    }
    let derived = last.unwrap_or_else(|| panic!("the gathers ran"));

    // The gathers reached every row: no fact is left unasked.
    let rows_of = |project: &Path| {
        derived
            .crypts
            .iter()
            .find(|crypt| crypt.id.as_path() == project)
            .map(|crypt| crypt.chambers.clone())
            .unwrap_or_default()
    };
    let repo_rows = rows_of(&estate.repo);
    assert_eq!(repo_rows.len(), 1 + estate::LINKED.len(), "{repo_rows:#?}");
    for row in &repo_rows {
        assert!(
            !matches!(row.facts.changed, GitAnswer::NotAsked),
            "{} was asked",
            row.id.as_path().display()
        );
    }
    let filtered = &rows_of(&estate.filtered)[0];
    match &filtered.facts.changed {
        GitAnswer::Unknown(failure) => assert!(
            failure.found.contains("clean filter is configured"),
            "{failure:?}"
        ),
        other => panic!("changed under a filter is Unknown, got {other:?}"),
    }
    let hazard = rows_of(&estate.partial)
        .into_iter()
        .find(|row| row.id.as_path() == partial_linked)
        .unwrap_or_else(|| panic!("the partial clone's linked worktree is drawn"));
    assert!(
        matches!(hazard.facts.lines, GitAnswer::Unknown(_)),
        "lines that would need a lazy fetch are Unknown: {:?}",
        hazard.facts.lines
    );

    // Nothing under the estate changed: every byte, mode and mtime, the index included, no
    // filter marker, no new pack.
    let after = snapshot_tree(&root);
    assert_eq!(changed(&before, &after), Vec::<PathBuf>::new());
    assert!(!estate.filter_marker.exists(), "the clean filter never ran");
    assert!(
        !estate.process_filter_marker.exists(),
        "the process filter never started"
    );
    assert_eq!(packs(&estate.partial.join(".git")), packs_before);
    // Every gather's git ran through the hostile installation's `git`, every probe call carried
    // the system-config guard, and nothing read the hostile config: no Trace2 file, no filter.
    assert!(
        ok(std::fs::read_to_string(&system.ran), "the shim's log").contains("ran"),
        "the gathers' git children ran through the hostile installation's git"
    );
    let calls = recorded
        .0
        .lock()
        .map(|calls| calls.clone())
        .unwrap_or_default();
    assert!(!calls.is_empty(), "the worktree probe made calls");
    for call in &calls {
        assert!(
            call.env()
                .vars()
                .iter()
                .any(|(name, value)| name == "GIT_CONFIG_NOSYSTEM" && value == "1"),
            "{:?} ran without GIT_CONFIG_NOSYSTEM=1",
            call.argv()
        );
    }
    assert!(
        !system.trace.exists(),
        "no gather read the hostile system config's Trace2 target: {}",
        system.trace.display()
    );
    assert!(
        !system.marker.exists(),
        "no gather ran the hostile system config's filter"
    );

    // The controls, in a throwaway copy: the gathers' own calls, each without its guard and
    // only that one.
    let copies = ok(tempfile::tempdir(), "copies");
    let copy = ok(copies.path().canonicalize(), "canonical copies").join("estate");
    copy_tree(&root, &copy);
    let admin = |root: &Path| {
        root.join("partial/.git/worktrees").join(ok(
            partial_linked.file_name().ok_or("a file name"),
            "the linked worktree's name",
        ))
    };
    relink(&copy.join("partial-published"), &admin(&copy), &root, &copy);

    // `status` without `GIT_CONFIG_NOSYSTEM` reads the hostile system config, whose clean filter
    // the call's own filter list (discovered under the guard) does not disable: hashing the
    // stale-stat file runs it, and it writes outside the estate (and outside the copy). Kept
    // `--no-optional-locks`, so the index — and its stale stat — stay for the next control.
    let status = recorded.call(GitCallKind::Status, &estate.repo);
    let output = rerun_in_copy(&status, &root, &copy, |_, env| {
        env.retain(|(name, _)| name != "GIT_CONFIG_NOSYSTEM");
    });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        system.marker.exists(),
        "control: the hostile system config's filter ran"
    );

    // `status` without `--no-optional-locks` over the stale-stat file rewrites the index.
    let index = copy.join("repo/.git/index");
    let index_before = ok(std::fs::read(&index), "index");
    let output = rerun_in_copy(&status, &root, &copy, |argv, _| {
        argv.retain(|arg| arg != "--no-optional-locks");
    });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_ne!(
        ok(std::fs::read(&index), "index"),
        index_before,
        "control: the index was written"
    );

    // The lines `diff` without `GIT_NO_LAZY_FETCH` fetches a pack into the partial clone.
    let shortstat = recorded.call(GitCallKind::Shortstat, &partial_linked);
    let copied_packs = packs(&copy.join("partial/.git"));
    let output = rerun_in_copy(&shortstat, &root, &copy, |_, env| {
        env.retain(|(name, _)| name != "GIT_NO_LAZY_FETCH");
    });
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        packs(&copy.join("partial/.git")) > copied_packs,
        "control: a pack was fetched"
    );

    // The resolver's environment without `GIT_CONFIG_NOSYSTEM` reads the hostile system config,
    // whose Trace2 target lies outside the estate (the worktree probe's own guards turn Trace2
    // off, so only the resolver can show it).
    assert!(
        !system.trace.exists(),
        "the guarded controls never read the system config's Trace2 target"
    );
    let mut env = resolver_env(&estate.sandbox, &system.parent_env(&estate.sandbox));
    env.retain(|(name, _)| name != "GIT_CONFIG_NOSYSTEM");
    let output = ok(
        Command::new("git")
            .env_clear()
            .envs(env)
            .args([
                "-C",
                &copy.join("repo").to_string_lossy(),
                "rev-parse",
                "--show-toplevel",
            ])
            .output(),
        "the resolver's call without its guard",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        std::fs::metadata(&system.trace).is_ok_and(|trace| trace.len() > 0),
        "control: the system config sent Trace2 events to {}",
        system.trace.display()
    );

    // And the controls touched only the copy.
    assert_eq!(
        changed(&before, &snapshot_tree(&root)),
        Vec::<PathBuf>::new()
    );
}

// -- old state --------------------------------------------------------------------------------

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn listing(id: &CardId, title: &str, folder: &Path) -> SessionListing {
    SessionListing {
        id: id.clone(),
        title: title.to_owned(),
        title_is_derived: false,
        folder: folder.to_path_buf(),
        last_active: Some(Timestamp::new(NOW.as_millis() - 60_000)),
    }
}

/// The value `field` holds in the state file under `data_dir`.
fn state_field(data_dir: &Path, field: &str) -> serde_json::Value {
    let bytes = ok(
        std::fs::read(data_dir.join(agentlemancer_store::STATE_FILE_NAME)),
        "state.json",
    );
    let state: serde_json::Value = ok(serde_json::from_slice(&bytes), "state.json is JSON");
    state.get(field).cloned().unwrap_or(serde_json::Value::Null)
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Two files, one list, both fields read back."
)]
fn two_old_state_files_with_permuted_orders_render_one_list_and_save_both_fields_unchanged() {
    let dir = ok(tempfile::tempdir(), "temp dir");
    let sandbox = ok(GitSandbox::new(&dir.path().join("sandbox")), "sandbox");
    let root = sandbox.root().to_path_buf();
    let repo = root.join("proj");
    ok(
        sandbox.git(&root, &["init", "--quiet", &repo.to_string_lossy()]),
        "init",
    );
    ok(sandbox.commit_file(&repo, "a.txt", "a\n", "a"), "commit");
    let fix = root.join("proj-fix");
    ok(
        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "fix",
                &fix.to_string_lossy(),
                "main",
            ],
        ),
        "worktree",
    );
    let notes = root.join("notes");
    ok(std::fs::create_dir_all(&notes), "plain folder");

    let (zed, alpha, fixer, scribe) = (card("zed"), card("alpha"), card("fixer"), card("scribe"));
    let sessions = vec![
        listing(&zed, "Zed", &repo),
        listing(&alpha, "alpha", &repo),
        listing(&fixer, "mend it", &fix),
        listing(&scribe, "notes", &notes),
    ];
    let proj = CryptId::new(repo.clone());
    let folder = CryptId::new(notes.clone());
    let tracked: BTreeSet<CardId> = [&zed, &alpha, &fixer, &scribe]
        .into_iter()
        .cloned()
        .collect();
    // Every Crypt and Card already in both orders, so `reconcile` has nothing to append: what is
    // saved back can only differ if something rewrote a position.
    let permutations = [
        TrackingParts {
            tracked: tracked.clone(),
            group_order: vec![folder.clone(), proj.clone()],
            card_order: BTreeMap::from([
                (
                    proj.clone(),
                    vec![zed.clone(), fixer.clone(), alpha.clone()],
                ),
                (folder.clone(), vec![scribe.clone()]),
            ]),
            ..TrackingParts::default()
        },
        TrackingParts {
            tracked,
            group_order: vec![proj.clone(), folder.clone()],
            card_order: BTreeMap::from([
                (
                    proj.clone(),
                    vec![alpha.clone(), zed.clone(), fixer.clone()],
                ),
                (folder.clone(), vec![scribe.clone()]),
            ]),
            ..TrackingParts::default()
        },
    ];

    // Two state files, each written by the store.
    let data_dirs: Vec<PathBuf> = (0..2)
        .map(|n| dir.path().join(format!("data-{n}")))
        .collect();
    let mut stores = Vec::new();
    let mut originals = Vec::new();
    for (data_dir, parts) in data_dirs.iter().zip(permutations) {
        let store = ok(Store::open(data_dir.clone()), "store");
        ok(store.save(&tracking(parts)), "writing the old state file");
        originals.push((
            state_field(data_dir, "group_order"),
            state_field(data_dir, "card_order"),
        ));
        stores.push(store);
    }
    assert_ne!(
        originals[0], originals[1],
        "the two files differ in both orders"
    );

    // The same observations, once.
    let recorded = Recorded::default();
    let ports = ports(&sandbox, sandbox.parent_env(), &recorded, sessions);
    let loaded: Vec<TrackingState> = stores
        .iter()
        .map(|store| ok(store.load(), "loading an old state file"))
        .collect();
    let mut worker = Worker::new(&ports);
    let first = worker.gather(&ports, &loaded[0], &[], 0);
    let planned = drawn_rows(&reconciled(&first, &loaded[0]).derived);
    let snapshot = worker.gather(&ports, &loaded[0], &planned, TICK);

    let results: Vec<Reconciled> = loaded
        .iter()
        .map(|state| reconciled(&snapshot, state))
        .collect();
    assert_eq!(
        results[0].derived, results[1].derived,
        "one list from both files"
    );
    let (catalog, notices, since) = (
        CatalogView::unloaded(),
        Notices::default(),
        StateSince::default(),
    );
    let drawn: Vec<_> = results
        .iter()
        .map(|result| {
            rows(
                &UiView {
                    derived: &result.derived,
                    tracking: &result.tracking,
                    catalog: &catalog,
                    notices: &notices,
                    panes: &[],
                    own_pane: None,
                    occupants: &[],
                    since: &since,
                    now: None,
                    cockpit: &CockpitFacts::EMPTY,
                },
                agentlemancer_ui::ListChoices::default(),
            )
        })
        .collect();
    assert_eq!(drawn[0], drawn[1], "the sidebar draws the same rows");

    // The order is the observations' own (R6): the repository before the plain folder, the main
    // checkout before the linked worktree, and `alpha` before `Zed` by title.
    let order: Vec<&CryptId> = results[0]
        .derived
        .crypts
        .iter()
        .map(|crypt| &crypt.id)
        .collect();
    assert_eq!(order, vec![&proj, &folder]);
    let main = &results[0].derived.crypts[0].chambers[0];
    assert_eq!(main.id.as_path(), repo);
    assert_eq!(main.cards, vec![alpha, zed]);

    // Both fields saved back exactly as each file held them.
    for ((store, result), (data_dir, original)) in stores
        .iter()
        .zip(&results)
        .zip(data_dirs.iter().zip(&originals))
    {
        ok(store.save(&result.tracking), "saving back");
        assert_eq!(
            &(
                state_field(data_dir, "group_order"),
                state_field(data_dir, "card_order")
            ),
            original,
            "{} saved both order fields back unchanged",
            data_dir.display()
        );
    }
}
