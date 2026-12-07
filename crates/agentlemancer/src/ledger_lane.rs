//! The ledger lane (ADR-0049, ADR-0050): one dedicated thread beside the gather
//! worker, the preview lane and the `gh` lane that reads the demanded Sessions' ledger sources
//! through a [`LedgerReader`] — the selected agent first, a cold backfill in bounded chunks — and
//! tells the shell by [`Wake::Ledger`].
//!
//! A thin thread around [`LedgerDriver`] (core: every decision — which read, which wake, the
//! cycle's stamp, the acknowledgement that is always delivered) and the one [`notify`] watcher.
//! **Before every decision it drains its channel** into the driver, so a queued `Demand` or
//! `Forget` is applied before the next read however slow the last chunk was; one chunk is the most
//! a shutdown can wait for, and nothing ever joins the thread, so terminal restore never waits on
//! a cold scan.
//!
//! **Content is never polled.** A change heard (a modification, or a folder or file that appeared,
//! vanished or was renamed — **Rule Lw**: never an `Access` event, a close after writing included,
//! because agentlemancer's own read-only SQLite connections open `-wal` and `-shm` for writing and
//! their close would dirty every reading at once) marks the Card dirty; the watch set is the union of the demanded
//! Cards' [`LedgerWatchPlan`]s, re-armed before every read of a Card so the bytes a read covers
//! are watched first (a change after the arming is heard; one before it is in the read — no gap).
//! A watcher that cannot start or cannot watch is said once ([`LedgerWake::WatchUnavailable`]) and
//! every renewed demand then re-reads ([`LaneCommand::Watching`]).
//!
//! A lane that has ended — however — is a fact the shell observes ([`LedgerLane::is_finished`]);
//! nothing restarts it. A ledger failure never touches the Catalog, a state or attendance.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use agentlemancer_core::domain::{CardId, HarnessKind};
use agentlemancer_core::ledger::{LaneCommand, LedgerTarget};
use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver, LedgerWake};
use agentlemancer_core::ports::{
    LedgerReaderSet as _, LedgerReaders, LedgerRequest, LedgerWatchPlan, ReadBudget,
};
use notify::event::{EventKind, ModifyKind};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher as _};

use agentlemancer_core::ports::LedgerReadError;

use crate::poll::Wake;
use crate::preview_lane::LaneClock;
use crate::timing_input::{NativeDirty, TimedReader};

/// One message to the lane: a [`LaneCommand`], and/or a request to be answered once the lane has
/// applied everything before it and has nothing left to do at this instant. Only tests ask for the
/// answer — the shell never does — which is how they synchronise without sleeping.
#[derive(Debug)]
pub(crate) struct LedgerInput {
    /// What the shell (or the watcher) decided, if anything.
    pub(crate) command: Option<LaneCommand>,
    /// Answered when the lane is about to wait: every message before it applied, and every read
    /// due at this instant done and delivered.
    pub(crate) settle: Option<Sender<()>>,
}

impl LedgerInput {
    /// One command, nothing to answer.
    pub(crate) const fn command(command: LaneCommand) -> Self {
        Self {
            command: Some(command),
            settle: None,
        }
    }
}

/// The lane boundary's error: what ended or degraded the lane, and which reader failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LaneError {
    /// The lane has ended (or dropped its receiver).
    #[error("the ledger lane has ended")]
    Ended,
    /// The watcher could not start; `detail` is the platform's own (foreign) text and is never
    /// part of the words.
    #[error("the ledger watcher could not start")]
    WatchStart {
        /// The platform's text.
        detail: String,
    },
    /// A source folder could not be watched; `path` is foreign and minted inert where it is drawn.
    #[error("a ledger source folder could not be watched")]
    WatchFolder {
        /// The folder.
        path: PathBuf,
    },
    /// A reader's read failed.
    #[error("the {harness:?} ledger reader failed")]
    Reader {
        /// The Harness whose reader it was.
        harness: HarnessKind,
        /// What the reader answered.
        error: LedgerReadError,
    },
}

impl LaneError {
    /// The failure a failed answer of `harness`'s reader is: by variant, never by text.
    pub(crate) const fn reader(harness: HarnessKind, error: LedgerReadError) -> Self {
        Self::Reader { harness, error }
    }

    /// Whether repeating may help: a reader's failure by its own answer; a lane that ended or a
    /// watcher that could not watch is not repeated.
    pub(crate) const fn retry(&self) -> agentlemancer_core::ports::Retry {
        match self {
            Self::Reader { error, .. } => error.retry(),
            Self::Ended | Self::WatchStart { .. } | Self::WatchFolder { .. } => {
                agentlemancer_core::ports::Retry::Terminal
            }
        }
    }
}

/// Rule Lw — whether an event heard on a ledger source can mean its bytes changed. A writer of
/// content always raises a modification (an append, a `pwrite`, a truncate) or a create, remove or
/// rename; a close after an open for writing proves nothing. agentlemancer's own read-only SQLite
/// connections open `-wal` and `-shm` read-write (measured, SQLite 3.46.1), so counting
/// `Access(Close(Write))` would make every read of its own invalidate the reading it just made.
pub(crate) const fn ledger_change(kind: EventKind) -> bool {
    match kind {
        EventKind::Create(_)
        | EventKind::Remove(_)
        | EventKind::Modify(_)
        | EventKind::Any
        | EventKind::Other => true,
        EventKind::Access(_) => false,
    }
}

/// Whether a ledger reader is commissioned for `harness` (ADR-0049: every Harness has one since
/// slice 3; a reader that cannot be built — an unknown home — leaves its Cards without demand).
pub(crate) const fn commissioned(harness: HarnessKind) -> bool {
    match harness {
        HarnessKind::ClaudeCode | HarnessKind::Opencode | HarnessKind::Omp => true,
    }
}

/// The shell's handle on the running lane: its command sender and its thread.
#[derive(Debug)]
pub(crate) struct LedgerLane {
    commands: Sender<LedgerInput>,
    thread: JoinHandle<()>,
}

impl LedgerLane {
    /// Starts the production driver over `readers` (one per commissioned Harness) and one
    /// `notify` watcher, delivering wakes on `wake`.
    ///
    /// With `events_root`, every reader is wrapped in a [`TimedReader`] (the four timing stats
    /// compose the Session's hook-event history into each reading) and the watcher hears the event
    /// files as well; without it the readers are driven as they are.
    pub(crate) fn spawn(
        readers: LedgerReaders,
        events_root: Option<PathBuf>,
        clock: Box<dyn LaneClock>,
        wake: Sender<Wake>,
    ) -> Self {
        let (commands, inputs) = mpsc::channel();
        let watcher_commands = commands.clone();
        let native = NativeDirty::default();
        let readers = match &events_root {
            Some(root) => LedgerReaders::new(
                readers
                    .into_readers()
                    .into_iter()
                    .map(|reader| {
                        Box::new(TimedReader::new(reader, root.clone(), native.clone()))
                            as Box<dyn agentlemancer_core::ports::LedgerReader>
                    })
                    .collect(),
            )
            .ok(),
            None => Some(readers),
        };
        let thread = std::thread::spawn(move || {
            let Some(readers) = readers else { return };
            let watch = Watch::start(watcher_commands, events_root, native);
            drive(readers, clock.as_ref(), &inputs, &wake, watch);
        });
        Self { commands, thread }
    }

    /// Starts `driver` on the lane's thread with the receiving end of its channel: a test's own
    /// body for a lane that ends by a panic.
    #[cfg(test)]
    pub(crate) fn spawn_with(driver: impl FnOnce(Receiver<LedgerInput>) + Send + 'static) -> Self {
        let (commands, inputs) = mpsc::channel();
        let thread = std::thread::spawn(move || driver(inputs));
        Self { commands, thread }
    }

    /// Hands the lane one command.
    ///
    /// # Errors
    ///
    /// [`LaneError::Ended`] when the lane can no longer receive it: the shell treats the lane as
    /// gone.
    pub(crate) fn send(&self, command: LaneCommand) -> Result<(), LaneError> {
        self.commands
            .send(LedgerInput::command(command))
            .map_err(|_| LaneError::Ended)
    }

    /// Whether the lane's thread has ended, by any exit: a return, a `Shutdown` the shell did not
    /// send, or a panic.
    pub(crate) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// A clone of the command sender, so a test can reach the lane as the shell does.
    #[cfg(test)]
    pub(crate) fn sender(&self) -> Sender<LedgerInput> {
        self.commands.clone()
    }
}

impl Drop for LedgerLane {
    /// Ends the lane with the shell: it reads nothing for a shell that is gone. Never joins.
    fn drop(&mut self) {
        let _ = self
            .commands
            .send(LedgerInput::command(LaneCommand::Shutdown));
    }
}

/// The lane's thread body: drains, decides, reads or waits, until `Exit` or until nobody is left
/// to tell.
fn drive(
    mut readers: LedgerReaders,
    clock: &dyn LaneClock,
    inputs: &Receiver<LedgerInput>,
    wake: &Sender<Wake>,
    mut watch: Watch,
) {
    let mut driver = LedgerDriver::new();
    let mut wakes: Vec<LedgerWake> = Vec::new();
    // Settle requests waiting for the lane's next quiet moment; only tests send one.
    let mut settles: Vec<Sender<()>> = Vec::new();
    // The demanded targets of the latest demand, for re-planning the watch set.
    let mut targets: Vec<LedgerTarget> = Vec::new();
    if let Some(error) = watch.take_unavailable() {
        driver.command(LaneCommand::Watching(false), clock.now(), &mut wakes);
        wakes.push(LedgerWake::WatchUnavailable(error.to_string()));
    }
    // The message a blocking wait received, applied at the top of the next iteration.
    let mut carried: Option<LedgerInput> = None;
    loop {
        // Everything queued is applied before the next decision.
        let mut replan = false;
        let mut apply = |input: LedgerInput, watch: &mut Watch, driver: &mut LedgerDriver| {
            if let Some(command) = input.command {
                replan |= note_command(watch, &mut targets, &command);
                driver.command(command, clock.now(), &mut wakes);
            }
            settles.extend(input.settle);
        };
        if let Some(input) = carried.take() {
            apply(input, &mut watch, &mut driver);
        }
        loop {
            match inputs.try_recv() {
                Ok(input) => apply(input, &mut watch, &mut driver),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    apply(
                        LedgerInput::command(LaneCommand::Shutdown),
                        &mut watch,
                        &mut driver,
                    );
                    break;
                }
            }
        }
        if replan {
            for target in &targets {
                let harness = target.card.harness;
                let Some(reader) = readers.reader_for(harness) else {
                    continue;
                };
                let request = plan_request(target);
                let plan = reader.watch_plan(&request);
                watch.arm(harness, &request, plan);
            }
        }
        if !deliver(&mut wakes, wake) {
            return;
        }
        let after = driver.step(
            &mut readers,
            &mut || clock.now(),
            &mut |harness, request, plan| watch.arm(harness, request, plan),
            &mut wakes,
        );
        // An arming that failed is re-planned once (a directory that vanished before `watch`
        // succeeded); a second failure ends the watching, said once.
        for (harness, request) in watch.take_failed() {
            let Some(reader) = readers.reader_for(harness) else {
                continue;
            };
            let plan = reader.watch_plan(&request);
            watch.arm(harness, &request, plan);
        }
        if let Some(error) = watch.take_unavailable() {
            driver.command(LaneCommand::Watching(false), clock.now(), &mut wakes);
            wakes.push(LedgerWake::WatchUnavailable(error.to_string()));
        }
        if !deliver(&mut wakes, wake) {
            return;
        }
        match after {
            Driven::Read => {}
            Driven::Idle(Idle::Blocked) => {
                answer(&mut settles);
                match inputs.recv() {
                    Ok(input) => carried = Some(input),
                    Err(mpsc::RecvError) => return,
                }
            }
            Driven::Idle(Idle::Until(deadline)) => {
                answer(&mut settles);
                match clock.wait_for(deadline) {
                    Some(timeout) => match inputs.recv_timeout(timeout) {
                        Ok(input) => carried = Some(input),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    },
                    None => match inputs.recv() {
                        Ok(input) => carried = Some(input),
                        Err(mpsc::RecvError) => return,
                    },
                }
            }
            Driven::Idle(Idle::Exit) => {
                answer(&mut settles);
                return;
            }
        }
    }
}

/// What the watch set must learn from one command before the driver sees it: the demanded targets
/// (a Card no longer demanded is unwatched) and a `Forget`; `true` when the plan must be made
/// again — a target not planned yet, or a `Dirty` that changed the topology.
fn note_command(watch: &mut Watch, targets: &mut Vec<LedgerTarget>, command: &LaneCommand) -> bool {
    match command {
        LaneCommand::Demand(demand) => {
            let named: Vec<LedgerTarget> = demand
                .selected
                .iter()
                .chain(&demand.shown)
                .cloned()
                .collect();
            let fresh = named.iter().any(|t| !watch.plans.contains_key(&t.card));
            let keep: BTreeSet<&CardId> = named.iter().map(|t| &t.card).collect();
            watch.retain(&keep);
            *targets = named;
            fresh
        }
        LaneCommand::Forget(card) => {
            targets.retain(|t| t.card != *card);
            let keep: BTreeSet<&CardId> = targets.iter().map(|t| &t.card).collect();
            watch.retain(&keep);
            false
        }
        LaneCommand::Dirty { topology, .. } => *topology,
        LaneCommand::Watching(on) => {
            watch.native.set_blind(!*on);
            false
        }
        LaneCommand::Shutdown => false,
    }
}

/// The request whose only use is to ask a reader for its watch plan.
fn plan_request(target: &LedgerTarget) -> LedgerRequest {
    LedgerRequest {
        session: target.card.session.clone(),
        folder: target.folder.clone(),
        budget: ReadBudget::new(0),
    }
}

/// Sends every wake to the shell. `false` when the shell is gone: nobody is left to tell.
fn deliver(wakes: &mut Vec<LedgerWake>, wake: &Sender<Wake>) -> bool {
    for ledger in wakes.drain(..) {
        if wake.send(Wake::Ledger(Box::new(ledger))).is_err() {
            return false;
        }
    }
    true
}

/// Answers every waiting settle request: the lane is about to wait.
fn answer(settles: &mut Vec<Sender<()>>) {
    for answer in settles.drain(..) {
        let _ = answer.send(());
    }
}

// ---- the watcher -----------------------------------------------------------------------------

/// What the `notify` callback needs to attribute an event to Cards: each demanded Card's sources
/// and containers.
type Sources = BTreeMap<CardId, Relevance>;

/// The paths whose events concern one Card.
#[derive(Debug, Clone, Default)]
struct Relevance {
    /// The Card's live event file (and its archives, named `<file>.<n>`): a change here is a
    /// timing change only, never a native one.
    events: Option<PathBuf>,
    sources: Vec<PathBuf>,
    containers: Vec<PathBuf>,
}

/// A directory's `(device, inode, birth time)`, `None` when it cannot be read. The birth time is
/// part of it because a filesystem may hand a freed inode number straight to the next directory
/// made — ext4 does — so a folder removed and made again under its name can come back with the same
/// `(device, inode)` and a dead watch. The birth slot is `None` where the filesystem records no
/// birth time; the identity is then the pair alone.
type DirIdentity = Option<(u64, u64, Option<std::time::SystemTime>)>;

fn directory_identity(dir: &Path) -> DirIdentity {
    use std::os::unix::fs::MetadataExt as _;

    std::fs::metadata(dir)
        .ok()
        .map(|m| (m.dev(), m.ino(), m.created().ok()))
}

/// The lane's one watcher and the watch set it holds.
pub(crate) struct Watch {
    watcher: Option<RecommendedWatcher>,
    /// Each watched directory with the identity it had when the watch was made.
    watched: BTreeMap<PathBuf, DirIdentity>,
    /// Each demanded Card's last plan.
    plans: BTreeMap<CardId, LedgerWatchPlan>,
    shared: Arc<Mutex<Sources>>,
    /// The paths that remove and rename events named since the last sync. `notify` keeps its
    /// watches by path, and when it reads such an event it drops its watch on the path and the
    /// watches under it — even a watch made after the event happened, on the directory that
    /// replaced the one removed. A directory at or under one of these paths is watched again
    /// whatever its identity says.
    gone: Arc<Mutex<BTreeSet<PathBuf>>>,
    /// Requests whose arming failed once and are to be re-planned.
    failed: Vec<(HarnessKind, LedgerRequest)>,
    /// Requests whose arming failed a second time are collected here until said.
    retried: BTreeSet<CardId>,
    /// Why watching ended, until it is said.
    unavailable: Option<LaneError>,
    /// The hook-event root, when the timing stats read it: watched beside the native sources.
    events_root: Option<PathBuf>,
    /// What the timing wrapper is told: a Card no longer watched, a watch that failed, no watcher.
    native: NativeDirty,
}

fn locked<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether `event_path` concerns a Card: one of its sources, an ancestor of one (a folder that
/// appears or vanishes), or a direct child of one of its containers (a file in `subagents/`, in an
/// omp Session's folder or in a folder under it).
fn relevant(event_path: &Path, plan: &Relevance) -> bool {
    plan.sources
        .iter()
        .any(|source| event_path == source || source.starts_with(event_path))
        || plan
            .containers
            .iter()
            .any(|container| event_path.parent() == Some(container.as_path()))
}

/// `path` itself when it exists, else its nearest existing ancestor.
fn nearest_existing(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|candidate| candidate.is_dir())
        .map(Path::to_path_buf)
}

/// Whether `event_path` concerns a Card's hook-event history: its live event file, an archive of
/// it (`<file>.<n>`), or a folder above it (the root appearing).
fn events_relevant(event_path: &Path, plan: &Relevance) -> bool {
    let Some(live) = &plan.events else {
        return false;
    };
    if event_path == live || live.starts_with(event_path) {
        return true;
    }
    match (
        event_path.parent() == live.parent(),
        live.file_name(),
        event_path.file_name(),
    ) {
        (true, Some(live), Some(name)) => {
            let (live, name) = (live.to_string_lossy(), name.to_string_lossy());
            name.strip_prefix(live.as_ref())
                .and_then(|rest| rest.strip_prefix('.'))
                .is_some_and(|index| !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()))
        }
        _ => false,
    }
}

impl Watch {
    /// Starts the watcher; events become [`LaneCommand::Dirty`] on `commands`. A watcher that
    /// cannot start leaves `unavailable` set.
    pub(crate) fn start(
        commands: Sender<LedgerInput>,
        events_root: Option<PathBuf>,
        native: NativeDirty,
    ) -> Self {
        let marks = native.clone();
        let shared: Arc<Mutex<Sources>> = Arc::new(Mutex::new(BTreeMap::new()));
        let seen = Arc::clone(&shared);
        let gone: Arc<Mutex<BTreeSet<PathBuf>>> = Arc::new(Mutex::new(BTreeSet::new()));
        let heard_gone = Arc::clone(&gone);
        let started = notify::recommended_watcher(move |result: notify::Result<Event>| {
            let sources = locked(&seen);
            let mark = |card: &CardId| marks.mark(card);
            let dirty = |card: &CardId, topology: bool| {
                let _ = commands.send(LedgerInput::command(LaneCommand::Dirty {
                    card: card.clone(),
                    topology,
                }));
            };
            match result {
                // An error or a rescan flag (an inotify overflow) may have swallowed any event:
                // every demanded Card is dirty and the plan is made again.
                Err(_) => sources.keys().for_each(|card| {
                    mark(card);
                    dirty(card, true);
                }),
                Ok(event) if event.need_rescan() => {
                    sources.keys().for_each(|card| {
                        mark(card);
                        dirty(card, true);
                    });
                }
                Ok(event) => {
                    if !ledger_change(event.kind) {
                        return;
                    }
                    let topology = matches!(
                        event.kind,
                        EventKind::Create(_)
                            | EventKind::Remove(_)
                            | EventKind::Modify(ModifyKind::Name(_))
                    );
                    // Before any Card is told: the replan that follows must see it.
                    if matches!(
                        event.kind,
                        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                    ) {
                        locked(&heard_gone).extend(event.paths.iter().cloned());
                    }
                    for (card, plan) in sources.iter() {
                        if event.paths.iter().any(|path| relevant(path, plan)) {
                            mark(card);
                            dirty(card, topology);
                        } else if event.paths.iter().any(|path| events_relevant(path, plan)) {
                            dirty(card, topology);
                        }
                    }
                }
            }
        });
        match started {
            Ok(watcher) => Self {
                watcher: Some(watcher),
                watched: BTreeMap::new(),
                plans: BTreeMap::new(),
                shared,
                gone,
                failed: Vec::new(),
                retried: BTreeSet::new(),
                unavailable: None,
                events_root,
                native,
            },
            Err(error) => Self {
                watcher: None,
                watched: BTreeMap::new(),
                plans: BTreeMap::new(),
                shared,
                gone,
                failed: Vec::new(),
                retried: BTreeSet::new(),
                unavailable: Some(LaneError::WatchStart {
                    detail: error.to_string(),
                }),
                events_root,
                native: {
                    native.set_blind(true);
                    native
                },
            },
        }
    }

    /// Why watching has ended, once.
    pub(crate) fn take_unavailable(&mut self) -> Option<LaneError> {
        self.unavailable.take()
    }

    /// The requests whose arming failed since the last call.
    pub(crate) fn take_failed(&mut self) -> Vec<(HarnessKind, LedgerRequest)> {
        std::mem::take(&mut self.failed)
    }

    /// Records `plan` as the Card's and brings the watch set to the union of every plan: new
    /// directories are watched, directories no plan names are unwatched. A directory that cannot
    /// be watched fails the arming once (`failed`: the caller re-plans); a second failure ends the
    /// watching.
    pub(crate) fn arm(
        &mut self,
        harness: HarnessKind,
        request: &LedgerRequest,
        plan: LedgerWatchPlan,
    ) {
        let card = CardId {
            harness,
            session: request.session.clone(),
        };
        locked(&self.shared).insert(
            card.clone(),
            Relevance {
                events: self.events_root.as_ref().map(|root| {
                    agentlemancer_event_log::EventLog::existing(root.clone())
                        .event_file(harness.wire_name(), &request.session)
                }),
                sources: plan.sources.clone(),
                containers: plan.containers.clone(),
            },
        );
        self.plans.insert(card.clone(), plan);
        match self.sync() {
            Ok(()) => {
                self.retried.remove(&card);
            }
            Err(path) => {
                // Some directory of the plan is not watched: nothing proves this Card unchanged.
                self.native.mark(&card);
                if self.retried.insert(card) {
                    self.failed.push((harness, request.clone()));
                } else {
                    self.give_up(LaneError::WatchFolder { path });
                }
            }
        }
    }

    /// Drops every plan whose Card is not in `keep`.
    fn retain(&mut self, keep: &BTreeSet<&CardId>) {
        // A Card no longer watched may change unheard: its next read validates the native sources.
        for card in self.plans.keys().filter(|card| !keep.contains(card)) {
            self.native.mark(card);
        }
        self.plans.retain(|card, _| keep.contains(card));
        locked(&self.shared).retain(|card, _| keep.contains(card));
        self.retried.retain(|card| keep.contains(card));
        let _ = self.sync();
    }

    /// Makes `watched` the union of every plan's directories. The first directory that could not
    /// be watched is the error.
    fn sync(&mut self) -> Result<(), PathBuf> {
        let Some(watcher) = self.watcher.as_mut() else {
            return Ok(());
        };
        let wanted: BTreeSet<PathBuf> = self
            .plans
            .values()
            .flat_map(|plan| plan.dirs.iter().cloned())
            .chain(
                self.events_root
                    .iter()
                    .filter(|_| !self.plans.is_empty())
                    .filter_map(|root| nearest_existing(root)),
            )
            .collect();
        let heard = std::mem::take(&mut *locked(&self.gone));
        for gone in self
            .watched
            .keys()
            .filter(|dir| !wanted.contains(*dir))
            .cloned()
            .collect::<Vec<_>>()
        {
            let _ = watcher.unwatch(&gone);
            self.watched.remove(&gone);
        }
        let mut failed: Option<PathBuf> = None;
        for dir in wanted {
            // A kernel watch is on an inode, not on a name: a directory removed and made again
            // under the same path (a project, a Session folder or `subagents/`) leaves the name
            // in `watched` and nothing watching. The identity is read before the watch is made,
            // so a replacement racing the arming is only ever seen as a difference, and the next
            // plan watches again. A removal `notify` read after this directory was last watched
            // may have dropped that watch (`gone`), whatever the identity.
            let now = directory_identity(&dir);
            let named_gone = heard.iter().any(|path| dir.starts_with(path));
            if now.is_some() && !named_gone && self.watched.get(&dir) == Some(&now) {
                continue;
            }
            if self.watched.remove(&dir).is_some() {
                let _ = watcher.unwatch(&dir);
            }
            match watcher.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    self.watched.insert(dir, now);
                }
                Err(_) => {
                    failed.get_or_insert(dir);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// Ends the watching: the watcher is dropped and the reason is said once.
    fn give_up(&mut self, error: LaneError) {
        self.native.set_blind(true);
        self.watcher = None;
        self.watched.clear();
        self.unavailable.get_or_insert(error);
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test's failed `expect` is its failure, named by its message"
    )]

    use std::path::PathBuf;

    use notify::event::{
        AccessKind, AccessMode, CreateKind, DataChange, EventKind, MetadataKind, ModifyKind,
        RemoveKind, RenameMode,
    };

    use super::{Relevance, ledger_change, relevant};
    use crate::timing_input::NativeDirty;

    fn p(text: &str) -> PathBuf {
        PathBuf::from(text)
    }

    /// Claude Code's plan: the Session's three places, `subagents/` a container.
    fn claude() -> Relevance {
        Relevance {
            events: None,
            sources: vec![
                p("/h/projects/-w/s1.jsonl"),
                p("/h/projects/-w/s1"),
                p("/h/projects/-w/s1/subagents"),
            ],
            containers: vec![p("/h/projects/-w/s1/subagents")],
        }
    }

    #[test]
    fn an_event_is_a_sessions_when_it_is_a_source_an_ancestor_or_a_container_child() {
        let plan = claude();
        for yes in [
            "/h/projects/-w/s1.jsonl",
            "/h/projects/-w/s1",
            "/h/projects/-w/s1/subagents",
            "/h/projects/-w/s1/subagents/agent-a.jsonl",
            "/h/projects/-w",
            "/h/projects",
        ] {
            assert!(relevant(&p(yes), &plan), "{yes}");
        }
        for no in [
            "/h/projects/-w/s2.jsonl",
            "/h/projects/-w/s2",
            "/h/projects/-x/s1.jsonl",
            "/h/projects/-w/s1/other",
            "/h/projects/-w/s1/subagents/agent-a/deeper.jsonl",
        ] {
            assert!(!relevant(&p(no), &plan), "{no}");
        }
    }

    #[test]
    fn an_omp_sessions_folder_and_each_folder_under_it_are_containers() {
        let plan = Relevance {
            events: None,
            sources: vec![
                p("/a/sessions/-w/2026_x.jsonl"),
                p("/a/sessions/-w/2026_x"),
                p("/a/sessions/-w/2026_x/Agent1"),
                p("/a/models.db"),
            ],
            containers: vec![
                p("/a/sessions/-w/2026_x"),
                p("/a/sessions/-w/2026_x/Agent1"),
            ],
        };
        for yes in [
            "/a/sessions/-w/2026_x/Agent1.jsonl",
            "/a/sessions/-w/2026_x/Agent1/Agent1.Agent2.jsonl",
            "/a/sessions/-w/2026_x/Agent7",
            "/a/models.db",
        ] {
            assert!(relevant(&p(yes), &plan), "{yes}");
        }
        for no in [
            "/a/sessions/-w/2026_x/Agent1/deeper/x.jsonl",
            "/a/sessions/-w/other.jsonl",
            "/a/models.yml",
        ] {
            assert!(!relevant(&p(no), &plan), "{no}");
        }
    }

    #[test]
    fn a_source_that_is_not_a_container_has_no_relevant_children() {
        // opencode's last source, the catalog file, once made its parent-matching rule treat
        // children of a file as the Session's: no source is a container unless the plan says so.
        let plan = Relevance {
            events: None,
            sources: vec![p("/o/opencode.db"), p("/o/models.json")],
            containers: Vec::new(),
        };
        assert!(!relevant(&p("/o/models.json/anything"), &plan));
        assert!(relevant(&p("/o/models.json"), &plan));
    }

    #[test]
    fn rule_lw_a_change_is_never_an_access_and_always_a_modification_or_a_topology_event() {
        for yes in [
            EventKind::Any,
            EventKind::Other,
            EventKind::Create(CreateKind::File),
            EventKind::Create(CreateKind::Folder),
            EventKind::Remove(RemoveKind::File),
            EventKind::Remove(RemoveKind::Folder),
            EventKind::Modify(ModifyKind::Any),
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            EventKind::Modify(ModifyKind::Name(RenameMode::To)),
            EventKind::Modify(ModifyKind::Other),
        ] {
            assert!(ledger_change(yes), "{yes:?}");
        }
        for no in [
            EventKind::Access(AccessKind::Any),
            EventKind::Access(AccessKind::Read),
            EventKind::Access(AccessKind::Open(AccessMode::Read)),
            EventKind::Access(AccessKind::Open(AccessMode::Write)),
            EventKind::Access(AccessKind::Close(AccessMode::Read)),
            EventKind::Access(AccessKind::Close(AccessMode::Write)),
            EventKind::Access(AccessKind::Close(AccessMode::Any)),
            EventKind::Access(AccessKind::Other),
        ] {
            assert!(!ledger_change(no), "{no:?}");
        }
    }

    // ---- a directory removed and made again under its name (real `notify`, real directories) ---

    use std::fs;
    use std::io::Write as _;
    use std::sync::mpsc;
    use std::time::Duration;

    use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
    use agentlemancer_core::ledger::LaneCommand;
    use agentlemancer_core::ports::{LedgerRequest, LedgerWatchPlan, ReadBudget};

    use super::{LedgerInput, Watch};

    /// What the lane would plan for a Session whose three places all exist.
    struct Estate {
        project: PathBuf,
        session: PathBuf,
        subagents: PathBuf,
        main: PathBuf,
    }

    impl Estate {
        fn new(root: &std::path::Path) -> Self {
            let project = root.join("projects").join("-w");
            let session = project.join("s1");
            Self {
                subagents: session.join("subagents"),
                main: project.join("s1.jsonl"),
                project,
                session,
            }
        }

        fn make(&self) {
            fs::create_dir_all(&self.subagents).expect("subagents");
            fs::write(&self.main, b"{}\n").expect("main");
        }

        fn plan(&self) -> LedgerWatchPlan {
            LedgerWatchPlan {
                dirs: vec![
                    self.project.clone(),
                    self.session.clone(),
                    self.subagents.clone(),
                ],
                sources: vec![
                    self.main.clone(),
                    self.session.clone(),
                    self.subagents.clone(),
                ],
                containers: vec![self.subagents.clone()],
            }
        }
    }

    /// Replaces `victim` by an empty tree of the same name and returns whether a file created in
    /// the new `subagents/` is heard. It re-arms the same plan as the lane does: once after the
    /// replacement, and again on every `Dirty` that changed the topology (`note_command`). The
    /// replacement's events may reach `notify` after the re-arming, and `notify` then drops the
    /// new watches (the race this pins).
    fn heard_after_replacing(victim: fn(&Estate) -> &PathBuf) -> bool {
        let root = tempfile::tempdir().expect("tempdir");
        let estate = Estate::new(root.path());
        estate.make();
        let (tx, rx) = mpsc::channel::<LedgerInput>();
        let mut watch = Watch::start(tx, None, NativeDirty::default());
        let card = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        };
        let request = LedgerRequest {
            session: card.session.clone(),
            folder: PathBuf::from("/w"),
            budget: ReadBudget::new(1 << 20),
        };
        watch.arm(card.harness, &request, estate.plan());
        assert!(watch.take_unavailable().is_none(), "the watcher starts");

        fs::remove_dir_all(victim(&estate)).expect("remove");
        estate.make();
        // The plan is the same names: only the lane's own checks can tell the watches are dead.
        watch.arm(card.harness, &request, estate.plan());
        assert_eq!(watch.take_failed(), Vec::new());

        let dirty = |input: &LedgerInput| match &input.command {
            Some(LaneCommand::Dirty { topology, .. }) => Some(*topology),
            _ => None,
        };
        let append = || {
            fs::OpenOptions::new()
                .append(true)
                .open(&estate.main)
                .and_then(|mut file| file.write_all(b"{}\n"))
                .expect("append");
        };
        // A barrier: a plain append is a Dirty that is no topology, and the kernel queues the
        // replacement's events ahead of it, so once it is heard every earlier event has been
        // read and answered. An append made before a re-arming may be lost with a dropped
        // watch, so each re-arming appends again.
        append();
        loop {
            match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(input) if dirty(&input) == Some(false) => break,
                Ok(input) if dirty(&input) == Some(true) => {
                    watch.arm(card.harness, &request, estate.plan());
                    assert_eq!(watch.take_failed(), Vec::new());
                    append();
                }
                Ok(_) => {}
                Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {
                    panic!("the barrier append was not heard")
                }
            }
        }
        fs::write(estate.subagents.join("agent-a.jsonl"), b"{}\n").expect("sub");
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(input) if dirty(&input) == Some(true) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }

    #[test]
    fn a_replaced_subagents_folder_is_watched_again() {
        assert!(heard_after_replacing(|e| &e.subagents));
    }

    #[test]
    fn a_replaced_session_folder_is_watched_again() {
        assert!(heard_after_replacing(|e| &e.session));
    }

    #[test]
    fn a_replaced_project_folder_is_watched_again() {
        assert!(heard_after_replacing(|e| &e.project));
    }
}
