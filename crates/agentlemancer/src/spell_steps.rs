//! The Spell file's step engine in the shell (ADR-0057): one coordinator for the whole life of a
//! cast — reservation, the check off the UI thread, the form, the answered gate, then each Step on
//! a worker, a settlement the UI thread records, and the survival observation after a stop. The
//! pure decisions (which Step starts next, what a report means, the account) are core's
//! [`StepsRun`]; this module only carries them out and tells the UI.
//!
//! Every blocking act — reading the file, git, the creation, the `WezTerm` calls, a `run` Step's
//! start — is on an owned, generation-tagged thread whose answer arrives as [`Wake::Spell`]; an
//! answer for another generation or Step is dropped. The UI thread keeps the form, consumes wakes,
//! draws, and tells the shell which native writes to invalidate ([`ShellEffect`]) *before* the next
//! Step starts.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use agentlemancer_core::domain::{HarnessKind, InertText, PaneId};
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_core::ports::{
    CancelRequest, FocusReading, HostedCommand, LayoutAt, LayoutProgram, LayoutSpawn,
    PaneObservation, PaneThen, SpawnEnvironment, SplitDirection, SplitPlacement, WorktreeCreator,
};
use agentlemancer_core::spell::cast::{
    CastContext, CastRefusal, ChangedWhat, DefinitionWitness, RepositoryWhy, context_refusal,
};
use agentlemancer_core::spell::catalog::{
    BindingMemory, CatalogGeneration, FolderObservation, KeyBinding, KeyClaim, KeyRefusal,
    KeyResolution, SpellCatalog, SpellKey, SpellMark, resolve_key,
};
use agentlemancer_core::spell::check::Finding;
use agentlemancer_core::spell::definition::{InputKind, ResultKey, SpellDefinition, StepIndex};
use agentlemancer_core::spell::document::SourceLine;
use agentlemancer_core::spell::steps::{
    AnsweredSpell, FOCUS_SAMPLE_INTERVAL_MILLIS, FOCUS_SAMPLES, FOCUS_START_BOUND_MILLIS,
    FinalFocus, FocusError, FocusOutcome, FocusRecord, LayoutStart, Leftover, LeftoverKind,
    NextStep, PaneFocus, PaneStart, Readback, Sample, Standing, StepReport, StepStart, StepsRun,
    SummonStart, TitleStart, classify_sample, focus_outcome, readback_of,
};
use agentlemancer_core::spell::{
    CommittedSpell, OutputCompleteness, SpellAttribution, SpellHistory, SpellId, SpellName,
    SpellReservation, SpellStream, TerminalCause, TranscriptLine,
};
use agentlemancer_system::spell::{
    RunStepRefusal, RunStepSpawn, RunningSpell, SpawnedSpell, SpellFileReading, SpellTerminal,
    Urandom, read_spell_file, spawn_run_step, step_environment,
};
use agentlemancer_system::worktree_probe::WorktreeProbe;
use agentlemancer_ui::{AnswerForm, FormInput, FormInputKind, SpellFooter, UiState};

use crate::poll::Wake;
use crate::spell_catalog::{CatalogScan, record, scan};
use crate::spell_check::{FileCheck, Git, ProcessGit, check_answered, check_scanned, read_scanned};
use crate::worktree::{SpellCreation, SpellCreationJob, create_for_spell};

/// A value handed from a worker to the UI thread through a wake: `Wake` is `Clone + Eq`, a worker's
/// answer is neither, so the wake carries a shared slot the receiver empties. A slot nobody empties
/// is dropped with the last clone of the wake.
pub(crate) struct Handoff<T>(Arc<Mutex<Option<T>>>);

impl<T> Handoff<T> {
    fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    fn empty() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }

    fn put(&self, value: T) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = Some(value);
        }
    }

    /// Takes the value, once.
    pub(crate) fn take(&self) -> Option<T> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl<T> Clone for Handoff<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> std::fmt::Debug for Handoff<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Handoff")
    }
}

impl<T> PartialEq for Handoff<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl<T> Eq for Handoff<T> {}

/// What starts a cast: a Spell file's row, or a digit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CastTarget {
    /// `enter` on this Spell file's row.
    Row(SpellId),
    /// An unmodified digit: the fresh scan says which file it means, if any.
    Key(SpellKey),
}

/// What a check thread's fresh scan decided.
enum CheckOutcome {
    /// A Spell file to cast: its check, the context refusal if the context cannot hold it, and the
    /// key it claims.
    File {
        spell: SpellId,
        check: Box<FileCheck>,
        needs: Option<(SourceLine, RepositoryWhy)>,
        key: Option<SpellKey>,
    },
    /// No Spell file claims the digit (N6).
    Unbound { key: SpellKey, unread: usize },
    /// Two or more claim it (R12).
    Claimed {
        key: SpellKey,
        files: Vec<String>,
        findings: Vec<(String, Finding)>,
        first: SpellId,
    },
    /// A file the operator last saw bound to the digit now fails to read (R2, with its file and line).
    Broken {
        spell: SpellId,
        file: String,
        findings: Vec<Finding>,
    },
    /// The folder could not be listed (R13).
    Unreadable(agentlemancer_core::spell::SpellRefusal),
}

/// What a check thread found.
pub(crate) struct CheckedCast {
    outcome: CheckOutcome,
    catalog: SpellCatalog,
    context: CastContext,
}

/// A competing claim the answered gate's re-scan found, or a folder it could not list.
enum GateConflict {
    Claimed {
        key: SpellKey,
        files: Vec<String>,
        findings: Vec<(String, Finding)>,
        first: SpellId,
    },
    Unreadable(agentlemancer_core::spell::SpellRefusal),
}

/// What the answered gate and the definition gate found.
pub(crate) struct AnsweredResult {
    findings: Vec<Finding>,
    changed: Option<ChangedWhat>,
    conflict: Option<GateConflict>,
    catalog: Option<SpellCatalog>,
    held: Held,
    answers: Vec<String>,
}

/// What the survival observation read back: each survivor's standing and, from the same listing,
/// whether each pane is its tab's active pane.
pub(crate) type Observation = (Vec<Leftover>, Vec<(PaneId, PaneFocus)>);

/// What a Step thread settled with.
pub(crate) struct StepDone {
    report: StepReport,
    write: WriteKind,
    said: Vec<String>,
}

/// Which native write a Step attempted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WriteKind {
    None,
    Creation,
    Spawn,
}

/// What a worker tells the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SpellWake {
    /// The fixed gate and the context check finished.
    Checked {
        generation: u64,
        result: Handoff<CheckedCast>,
    },
    /// The answered gate and the definition gate finished.
    Answered {
        generation: u64,
        result: Handoff<AnsweredResult>,
    },
    /// A Step is about to attempt its effect (history commits).
    EffectAttempted { generation: u64, index: StepIndex },
    /// A creation or a summon settled.
    StepDone {
        generation: u64,
        index: StepIndex,
        done: Handoff<StepDone>,
    },
    /// A `run` Step's start answered with a child or a refusal.
    RunStarted {
        generation: u64,
        index: StepIndex,
        result: Handoff<Result<SpawnedSpell, RunStepRefusal>>,
    },
    /// The survival observation finished.
    Observed {
        generation: u64,
        found: Handoff<Observation>,
    },
    /// The final focus finished.
    Focused {
        generation: u64,
        done: Handoff<FocusDone>,
    },
    /// A worker ended without answering (it panicked): its stage settles as unknown (F-9).
    Lost { generation: u64, lane: Lane },
}

/// A native write the shell must account for before the next Step starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ShellEffect {
    /// A `git worktree add` was attempted: clear the repository cache, advance the generation.
    CreationWritten,
    /// A pane spawn was attempted: advance the generation.
    PaneSpawned,
    /// A digit's cast opened the Spellbook to ask an Input: the shell requests the executable's
    /// repository ask for the frozen Card exactly as `S` does (D-23).
    SpellbookOpened {
        /// The selected Card the cast froze.
        card: agentlemancer_core::domain::CardId,
        /// Its folder.
        folder: PathBuf,
    },
}

/// Why a Spell file's `worktree.add` may not start now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Busy {
    /// The `n` key's creation is in flight.
    Creation,
    /// A sweep is in flight.
    Sweep,
}

/// What a cast borrows from the shell at each call.
pub(crate) struct SpellEnv<'a> {
    /// The configured vocabulary.
    pub(crate) words: Words,
    /// The wake channel workers answer on.
    pub(crate) wake: &'a Sender<Wake>,
    /// What Step threads need.
    pub(crate) services: &'a SpellServices,
    /// An `n` creation or a sweep that a Spell's creation must not overlap.
    pub(crate) busy: Option<Busy>,
    /// Asks the `WezTerm` bridge to raise the window of `pane` (written to the cockpit's own
    /// terminal, so the UI thread's); `None` when no installed bridge answers (`ADR-0036`).
    pub(crate) raise: Option<&'a dyn Fn(PaneId) -> std::io::Result<()>>,
}

/// What the Steps' threads read from the shell's configuration.
#[derive(Debug, Clone)]
pub(crate) struct SpellServices {
    /// `[worktrees] path`.
    pub(crate) template: agentlemancer_core::worktree_path::PathTemplate,
    /// `[worktrees] hide`.
    pub(crate) hide: crate::hide::HideSet,
    /// The event log's root (a Harness adapter names it).
    pub(crate) events_root: PathBuf,
    /// `[programs]`.
    pub(crate) programs: crate::config::HarnessesConfig,
}

#[cfg(test)]
impl SpellServices {
    /// Services of a test `Shell`: the default template, nothing hidden, no `[programs]`.
    pub(crate) fn inert() -> Self {
        Self {
            template: agentlemancer_core::worktree_path::PathTemplate::default_template(),
            hide: crate::hide::HideSet::empty(),
            events_root: PathBuf::from("/nonexistent/agentlemancer-events"),
            programs: crate::config::HarnessesConfig::default(),
        }
    }
}

/// The start of a `run` Step: production spawns through the system adapter; tests script it.
pub(crate) trait RunStarter: Send + Sync {
    /// Creates the private result file and spawns the child.
    ///
    /// # Errors
    ///
    /// Why no child exists.
    fn start(
        &self,
        request: RunStepSpawn,
        cancel: &CancelRequest,
    ) -> Result<SpawnedSpell, RunStepRefusal>;
}

/// The production [`RunStarter`].
#[derive(Debug, Clone, Copy)]
struct SystemStarter;

impl RunStarter for SystemStarter {
    fn start(
        &self,
        request: RunStepSpawn,
        cancel: &CancelRequest,
    ) -> Result<SpawnedSpell, RunStepRefusal> {
        spawn_run_step(request, &mut Urandom, cancel)
    }
}

struct Held {
    definition: SpellDefinition,
    context: CastContext,
    witness: DefinitionWitness,
    asked: BTreeSet<String>,
    /// The key the cast file claimed at its initiation; the answered gate re-scans for a competing claim.
    claim: Option<SpellKey>,
}

enum Slot {
    Reserved(SpellReservation),
    Committed(CommittedSpell),
    Spent,
}

enum StepSlot {
    Idle,
    RunStarting {
        index: StepIndex,
        handle: JoinHandle<()>,
        cancel: CancelRequest,
        slot: Handoff<Result<SpawnedSpell, RunStepRefusal>>,
    },
    Run {
        index: StepIndex,
        process: RunningSpell,
    },
    Thread {
        index: StepIndex,
        handle: JoinHandle<()>,
        cancel: CancelRequest,
        creating: Option<String>,
    },
}

enum Stage {
    Checking(JoinHandle<()>),
    Answering(Box<Held>),
    CheckingAnswers(JoinHandle<()>),
    Cancelling(JoinHandle<()>),
    Running {
        run: Box<StepsRun>,
        step: StepSlot,
        observing: Option<JoinHandle<()>>,
        focusing: Option<JoinHandle<()>>,
        inherited: BTreeMap<OsString, OsString>,
    },
    Done,
}

struct FileCast {
    slot: Slot,
    generation: u64,
    spell: SpellId,
    file: String,
    name: SpellName,
    /// The cast file's key and glyph, drawn in the footer once the fixed gate has read them.
    mark: SpellMark,
    /// The Summon folder frozen with the digit's initiation, for a Spellbook opened to ask Inputs.
    summon_folder: Option<PathBuf>,
    previous_footer: SpellFooter,
    stage: Stage,
}

/// The Spell-file half of the coordinator.
pub(crate) struct FileEngine {
    cast: Option<FileCast>,
    git: Arc<dyn Git + Send + Sync>,
    starter: Arc<dyn RunStarter>,
    creator: Arc<dyn WorktreeCreator>,
    asked_raise: Option<AskedRaise>,
    /// What the operator last saw bound, folded from every catalog installed (G21).
    memory: BindingMemory,
    /// The last catalog generation handed out.
    scans: u64,
}

/// A cross-window raise the final focus asked of the bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AskedRaise {
    /// The cast it belongs to.
    pub(crate) generation: u64,
    /// The pane that was brought to the front.
    pub(crate) pane: PaneId,
}

fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

fn send(wake: &Sender<Wake>, message: SpellWake) {
    let _ = wake.send(Wake::Spell(Box::new(message)));
}

/// Which worker a [`SpellWake::Lost`] is about: the engine acts on it only while that worker is
/// the one it is waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    /// The fixed gate's check thread.
    Check,
    /// The answered gate's thread.
    Answer,
    /// A `run` Step's start thread.
    Start(StepIndex),
    /// A creation's or a summon's thread.
    Step(StepIndex),
    /// The survival observation.
    Observe,
    /// The final focus.
    Focus,
}

/// Sent from a worker's unwinding: a worker that ended without answering must never leave its
/// cast reserved or its exclusions held (F-9).
struct LostGuard {
    wake: Sender<Wake>,
    generation: u64,
    lane: Lane,
}

impl Drop for LostGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            send(
                &self.wake,
                SpellWake::Lost {
                    generation: self.generation,
                    lane: self.lane,
                },
            );
        }
    }
}

fn spawn_thread(
    name: &str,
    wake: &Sender<Wake>,
    generation: u64,
    lane: Lane,
    body: impl FnOnce() + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    let guard = LostGuard {
        wake: wake.clone(),
        generation,
        lane,
    };
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _guard = guard;
            body();
        })
}

fn body_height(ui: &UiState) -> usize {
    match ui.overlay() {
        agentlemancer_ui::Overlay::Spellbook(state) => state.viewport_height,
        agentlemancer_ui::Overlay::None
        | agentlemancer_ui::Overlay::Finder { .. }
        | agentlemancer_ui::Overlay::Rename { .. }
        | agentlemancer_ui::Overlay::Summon { .. }
        | agentlemancer_ui::Overlay::NewWorktree { .. }
        | agentlemancer_ui::Overlay::LandingPicker { .. }
        | agentlemancer_ui::Overlay::Confirm(_)
        | agentlemancer_ui::Overlay::ForceRemove { .. }
        | agentlemancer_ui::Overlay::Prune { .. }
        | agentlemancer_ui::Overlay::Notices
        | agentlemancer_ui::Overlay::Help
        | agentlemancer_ui::Overlay::Info { .. }
        | agentlemancer_ui::Overlay::GoToPicker { .. }
        | agentlemancer_ui::Overlay::PortalPicker { .. } => 1,
    }
}

fn push_line(history: &mut SpellHistory, generation: u64, text: &str) {
    if let Some(transcript) = history.transcript_for(generation) {
        transcript.push(
            generation,
            TranscriptLine {
                stream: SpellStream::Stdout,
                attribution: SpellAttribution::Step,
                text: inert(text),
                incomplete: false,
            },
        );
    }
}

/// Projects the history's transcript and account into an open Spellbook.
fn refresh(history: &SpellHistory, ui: &mut UiState) {
    let (Some(name), Some(transcript)) = (history.transcript_name(), history.transcript()) else {
        return;
    };
    ui.set_spellbook_summary(
        history
            .steps()
            .map(agentlemancer_core::spell::steps::StepsRecord::summary_lines)
            .unwrap_or_default(),
    );
    let height = body_height(ui);
    ui.refresh_spellbook_transcript(name, transcript, history.outcome(), height);
}

/// The file as it is now against what was checked.
fn definition_gate(path: &Path, witness: &DefinitionWitness) -> Option<ChangedWhat> {
    let read = read_spell_file(path);
    match read.reading {
        SpellFileReading::Bytes(bytes) => {
            if bytes != witness.bytes {
                Some(ChangedWhat::Contents)
            } else if !read.regular_non_executable {
                Some(ChangedWhat::NoLongerSpellFile(
                    "it is executable now".to_owned(),
                ))
            } else {
                None
            }
        }
        SpellFileReading::TooLarge { .. } => Some(ChangedWhat::Contents),
        SpellFileReading::Unreadable(detail) => {
            // A file that is gone (or cannot even be stat'ed) cannot be read now; "no longer a Spell
            // file" is for one that is still there as something else.
            if read.regular_non_executable || std::fs::metadata(path).is_err() {
                Some(ChangedWhat::Unreadable(detail.as_str().to_owned()))
            } else {
                Some(ChangedWhat::NoLongerSpellFile(detail.as_str().to_owned()))
            }
        }
    }
}

/// Releases the cast's slot (`abort_spawn` for a reservation) and restores the footer.
fn release(history: &mut SpellHistory, cast: &mut FileCast, ui: &mut UiState) {
    if let Slot::Reserved(reservation) = std::mem::replace(&mut cast.slot, Slot::Spent) {
        history.abort_spawn(reservation);
    }
    ui.set_spell_footer(cast.previous_footer.clone());
}

/// Shows `refusal` under the retained list and as the flash; the cast ends with the slot released.
fn refuse(
    history: &mut SpellHistory,
    cast: &mut FileCast,
    ui: &mut UiState,
    refusal: &CastRefusal,
    words: Words,
) {
    ui.spell_refused(
        cast.spell.clone(),
        cast.file.clone(),
        refusal.heading(words),
        refusal.detail(words),
    );
    ui.flash_cast_tiered(&refusal.flash(words), &refusal.flash_compact(words));
    release(history, cast, ui);
}

/// The context line of the form (C1).
fn context_line(context: &CastContext, words: Words) -> String {
    let word = Term::Crypt.display(words);
    match &context.project {
        None => format!("{word}: none"),
        Some(project) => match &project.worktree {
            Some(worktree) => format!("{word}: {} · {}", inert(&project.title), inert(worktree)),
            None => format!("{word}: {}", inert(&project.title)),
        },
    }
}

fn build_form(held: &Held, spell: &SpellId, words: Words) -> AnswerForm {
    AnswerForm::new(
        spell.clone(),
        held.definition.name.as_str().to_owned(),
        context_line(&held.context, words),
        held.definition
            .inputs
            .iter()
            .map(|input| FormInput {
                label: input.label.clone(),
                kind: match &input.kind {
                    InputKind::Text => FormInputKind::Text,
                    InputKind::Choices(values) => FormInputKind::Choices(values.clone()),
                },
            })
            .collect(),
    )
}

fn commit(history: &mut SpellHistory, cast: &mut FileCast, ui: &mut UiState, run: &StepsRun) {
    let Slot::Reserved(reservation) = std::mem::replace(&mut cast.slot, Slot::Spent) else {
        return;
    };
    let committed = history.commit_steps(reservation, run.account().clone());
    cast.slot = Slot::Committed(committed);
    let height = body_height(ui);
    if let (Some(name), Some(transcript)) = (history.transcript_name(), history.transcript()) {
        ui.settle_spellbook_cast(
            agentlemancer_ui::CastSettlement::Spawned { name, transcript },
            height,
        );
    }
}

/// A Step is about to attempt its effect: the first one commits history (D18), and every one
/// writes its start line.
fn note_attempt(
    history: &mut SpellHistory,
    ui: &mut UiState,
    cast: &mut FileCast,
    index: StepIndex,
) {
    let Stage::Running { run, .. } = &mut cast.stage else {
        return;
    };
    let first = run.effect_attempted(index);
    let line = run.account().start_line(index);
    if first {
        let stage = std::mem::replace(&mut cast.stage, Stage::Done);
        if let Stage::Running { run, .. } = &stage {
            commit(history, cast, ui, run);
        }
        cast.stage = stage;
    }
    if let Slot::Committed(committed) = &cast.slot {
        push_line(history, committed.generation(), &line);
    }
    refresh(history, ui);
}

/// Records `report` for Step `index`; once history is committed the account follows it.
fn settle_report(
    history: &mut SpellHistory,
    cast: &mut FileCast,
    index: StepIndex,
    report: StepReport,
) {
    let Stage::Running { run, .. } = &mut cast.stage else {
        return;
    };
    if !run.settle(index, report) {
        return;
    }
    if let Slot::Committed(committed) = &cast.slot {
        let generation = committed.generation();
        if run.attempted() {
            let line = run.account().ended_line(index);
            push_line(history, generation, &line);
            history.update_steps(generation, run.account().clone());
        }
    }
}

fn run_report(terminal: &SpellTerminal) -> StepReport {
    let seen = terminal.stdout_boundary_seen && terminal.stderr_boundary_seen;
    let incomplete = if terminal.output == OutputCompleteness::VisiblyIncomplete {
        "; output incomplete"
    } else {
        ""
    };
    match &terminal.cause {
        TerminalCause::Cancelled | TerminalCause::Shutdown => StepReport::Stopped {
            reason: String::new(),
            made: Vec::new(),
        },
        TerminalCause::ProcessFailure { detail, .. } => StepReport::Unknown {
            reason: format!("its process could not be observed: {}", detail.as_str()),
            made: Vec::new(),
        },
        TerminalCause::Signal(signal) => StepReport::Failed {
            reason: format!("was ended by signal {signal}{incomplete}"),
            made: Vec::new(),
        },
        _ if !seen => StepReport::Failed {
            reason: "the login shell ended before the command started".to_owned(),
            made: Vec::new(),
        },
        TerminalCause::Exit(code) if *code != 0 => StepReport::Failed {
            reason: format!("exited with status {code}{incomplete}"),
            made: Vec::new(),
        },
        TerminalCause::Exit(_) => {
            match terminal
                .result
                .as_ref()
                .and_then(|result| result.outcome.as_ref())
            {
                Some(Err(problem)) => StepReport::Failed {
                    reason: problem.words(),
                    made: Vec::new(),
                },
                Some(Ok(results)) => {
                    let keys: Vec<&str> = results.iter().map(|(key, _)| key.as_str()).collect();
                    let said = if keys.is_empty() {
                        String::new()
                    } else {
                        format!("; results: {}", keys.join(", "))
                    };
                    StepReport::Ran {
                        results: results.clone(),
                        line: format!("exited with status 0{said}{incomplete}"),
                        made: Vec::new(),
                    }
                }
                None => StepReport::Ran {
                    results: Vec::new(),
                    line: format!("exited with status 0{incomplete}"),
                    made: Vec::new(),
                },
            }
        }
    }
}

fn refusal_words(refusal: &RunStepRefusal) -> String {
    match refusal {
        RunStepRefusal::Stopped => "stopped by esc".to_owned(),
        RunStepRefusal::EntropyUnavailable => {
            "fresh randomness could not be read, so no command was started".to_owned()
        }
        RunStepRefusal::Unquotable => {
            "the login shell wrapper refused the command, so none was started".to_owned()
        }
        RunStepRefusal::ResultFile(os) => {
            format!("could not create its result file: {}", inert(os))
        }
        RunStepRefusal::SpawnFailed(os) => format!("could not start: {}", inert(os)),
    }
}

/// The mark a footer draws before the fixed gate has read the file: no key, ✧.
fn fallback_mark() -> SpellMark {
    SpellMark {
        key: None,
        glyph: agentlemancer_core::spell::catalog::GlyphSlot::Fallback(
            agentlemancer_core::spell::catalog::FallbackWhy::NoneSet,
        ),
    }
}

/// The refusal and its lines for a key two or more files claim: each claimant's own F67 finding.
fn claimed_outcome(catalog: &SpellCatalog, key: SpellKey, ids: &[SpellId]) -> Option<CheckOutcome> {
    let first = ids.first()?.clone();
    let mut files = Vec::new();
    let mut findings = Vec::new();
    for id in ids {
        let record = catalog.files.get(id)?;
        files.push(record.file.clone());
        for finding in record
            .findings
            .iter()
            .filter(|finding| {
                matches!(
                    &finding.problem,
                    agentlemancer_core::spell::check::Problem::KeyClaimedTwice { .. }
                )
            })
            .cloned()
        {
            findings.push((record.file.clone(), finding));
        }
    }
    Some(CheckOutcome::Claimed {
        key,
        files,
        findings,
        first,
    })
}

/// The Spell file `id` as the scan read it, checked with git's half; a file the scan did not list (a
/// kind that changed, a name that went) is read directly, as a row's cast always was.
fn file_outcome(
    scanned: &CatalogScan,
    id: &SpellId,
    git: &dyn Git,
    context: &CastContext,
) -> CheckOutcome {
    let path = id.as_path();
    let direct;
    let (read, record) =
        if let (Some(read), Some(record)) = (scanned.read.get(id), scanned.catalog.files.get(id)) {
            (read, record)
        } else {
            let read = read_scanned(path);
            let own = record(id, &read);
            direct = (read, own);
            (&direct.0, &direct.1)
        };
    let check = check_scanned(path, read, record, git);
    let needs = check
        .definition
        .as_ref()
        .filter(|_| !check.fatal())
        .and_then(|definition| context_refusal(definition, context));
    let key = match record.claim {
        KeyClaim::Claims { key, .. } => Some(key),
        KeyClaim::NoKey | KeyClaim::Invalid { .. } | KeyClaim::Unread => None,
    };
    CheckOutcome::File {
        spell: id.clone(),
        check: Box::new(check),
        needs,
        key,
    }
}

/// What one fresh scan decides for `target` (`ADR-0058`): the binding and the definition
/// come from the same read of the folder and the file.
fn decide(
    scanned: &CatalogScan,
    memory: &BindingMemory,
    target: &CastTarget,
    git: &dyn Git,
    context: &CastContext,
) -> CheckOutcome {
    let catalog = &scanned.catalog;
    match target {
        CastTarget::Key(key) => match resolve_key(catalog, memory, *key) {
            KeyResolution::FolderUnreadable(refusal) => CheckOutcome::Unreadable(refusal),
            KeyResolution::Unbound { unread } => CheckOutcome::Unbound { key: *key, unread },
            KeyResolution::Claimed(ids) => {
                claimed_outcome(catalog, *key, &ids).unwrap_or(CheckOutcome::Unbound {
                    key: *key,
                    unread: 0,
                })
            }
            KeyResolution::Broken(id) => {
                let record = catalog.files.get(&id);
                CheckOutcome::Broken {
                    file: record.map_or_else(
                        || {
                            id.file_name()
                                .map(agentlemancer_core::spell::doctor_escape)
                                .unwrap_or_default()
                        },
                        |record| record.file.clone(),
                    ),
                    findings: record
                        .map(|record| record.findings.clone())
                        .unwrap_or_default(),
                    spell: id,
                }
            }
            KeyResolution::Cast(id) => file_outcome(scanned, &id, git, context),
        },
        CastTarget::Row(id) => {
            if let Some(record) = catalog.files.get(id)
                && let Some((key, _)) = record.claimed_twice()
                && let KeyBinding::Claimed(ids) = catalog.binding(key)
                && let Some(claimed) = claimed_outcome(catalog, key, &ids)
            {
                return claimed;
            }
            file_outcome(scanned, id, git, context)
        }
    }
}

/// The answered gate's re-scan for a competing claim on `key` (`ADR-0058`): reads only.
fn gate_conflict(scanned: &CatalogScan, key: SpellKey) -> Option<GateConflict> {
    if let FolderObservation::Unreadable(refusal) = scanned.catalog.folder() {
        return Some(GateConflict::Unreadable(refusal));
    }
    let KeyBinding::Claimed(ids) = scanned.catalog.binding(key) else {
        return None;
    };
    match claimed_outcome(&scanned.catalog, key, &ids)? {
        CheckOutcome::Claimed {
            key,
            files,
            findings,
            first,
        } => Some(GateConflict::Claimed {
            key,
            files,
            findings,
            first,
        }),
        CheckOutcome::File { .. }
        | CheckOutcome::Unbound { .. }
        | CheckOutcome::Broken { .. }
        | CheckOutcome::Unreadable(_) => None,
    }
}

impl FileEngine {
    /// The production engine: the user's own git, the system's run starter and creator.
    pub(crate) fn new() -> Self {
        Self::with_ports(
            Arc::new(ProcessGit),
            Arc::new(SystemStarter),
            Arc::new(agentlemancer_system::worktree_create::GitWorktreeCreator::on_path()),
        )
    }

    /// An engine over `git`, `starter` and `creator` (tests script all three).
    pub(crate) fn with_ports(
        git: Arc<dyn Git + Send + Sync>,
        starter: Arc<dyn RunStarter>,
        creator: Arc<dyn WorktreeCreator>,
    ) -> Self {
        Self {
            cast: None,
            git,
            starter,
            creator,
            asked_raise: None,
            memory: BindingMemory::default(),
            scans: 0,
        }
    }

    /// A fresh catalog generation: every scan, an initiation's or a refresh's, takes one so a newer
    /// scan is never overwritten by an older answer.
    pub(crate) fn next_catalog_generation(&mut self) -> CatalogGeneration {
        self.scans += 1;
        CatalogGeneration::from_counter(self.scans)
    }

    /// Installs `catalog` as the visible one when it is newer, folding what it shows bound into the
    /// memory in the same step (`ADR-0058`).
    pub(crate) fn install_catalog(&mut self, ui: &mut UiState, catalog: &SpellCatalog) {
        if ui.set_spell_catalog(catalog.clone()) {
            self.memory.observe(catalog);
        }
    }

    /// The raise the last focus asked of the bridge, once: the shell then waits for the client's report
    /// (`list-clients`, `ADR-0038`) before the transcript says what it shows.
    pub(crate) fn take_asked_raise(&mut self) -> Option<AskedRaise> {
        self.asked_raise.take()
    }

    /// FC4: two consecutive fresh `list-clients` readings named the target pane (A21). Said as what the client reports
    /// and nothing more — a client's focused pane persists when `WezTerm` loses OS focus, so no reading proves a window
    /// was raised. Written under the cast's own generation, so a later cast never receives it.
    pub(crate) fn note_reported(history: &mut SpellHistory, asked: &AskedRaise) {
        push_line(
            history,
            asked.generation,
            &format!(
                "focus: WezTerm's client reports pane {} focused — whether its window was raised is not observed",
                asked.pane.as_u64()
            ),
        );
    }

    /// FC4: the deadline passed without such a pair of readings (A21).
    pub(crate) fn note_unreported(history: &mut SpellHistory, asked: &AskedRaise) {
        push_line(
            history,
            asked.generation,
            &format!(
                "focus: WezTerm's client did not report pane {} focused — agentlemancer cannot raise a window itself",
                asked.pane.as_u64()
            ),
        );
    }

    /// The name of the worktree a Spell's Step is creating right now.
    pub(crate) fn creating(&self) -> Option<&str> {
        match &self.cast.as_ref()?.stage {
            Stage::Running {
                step: StepSlot::Thread { creating, .. },
                ..
            } => creating.as_deref(),
            Stage::Running { .. }
            | Stage::Checking(_)
            | Stage::Answering(_)
            | Stage::CheckingAnswers(_)
            | Stage::Cancelling(_)
            | Stage::Done => None,
        }
    }

    /// Whether any cast holds the engine (tests).
    #[cfg(test)]
    pub(crate) fn active_for_test(&self) -> bool {
        self.cast.is_some()
    }

    /// The file name of a cast whose check was cancelled and has not yet answered (R10).
    pub(crate) fn cancelling(&self) -> Option<&str> {
        let cast = self.cast.as_ref()?;
        matches!(cast.stage, Stage::Cancelling(_)).then_some(cast.file.as_str())
    }

    // ── initiation ─────────────────────────────────────────────────────────────────────────────

    /// An initiation — `enter` on a Spell file's row, or a digit (ADR-0058): reserves, takes
    /// `context` (already read from memory by the shell), starts the check thread and shows
    /// `checking …`. The thread runs one fresh scan of the spells folder and decides from it which
    /// file is cast; the UI thread touches no file and runs no git.
    pub(crate) fn begin(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        target: &CastTarget,
        context: CastContext,
        summon_folder: Option<PathBuf>,
        env: &SpellEnv<'_>,
    ) {
        if let Some(file) = self.cancelling() {
            let refusal = CastRefusal::StillChecking(file.to_owned());
            ui.flash_cast_words(&refusal.flash(env.words));
            return;
        }
        let (file, name, spell) = match &target {
            CastTarget::Row(spell) => (
                spell
                    .file_name()
                    .map(agentlemancer_core::spell::doctor_escape)
                    .unwrap_or_default(),
                SpellName::from_file_name(spell.file_name().unwrap_or_default(), env.words),
                spell.clone(),
            ),
            CastTarget::Key(key) => {
                let label = format!("key {}", key.digit());
                (
                    label.clone(),
                    SpellName::from_authored(&label),
                    // No file is chosen until the scan answers; replaced then.
                    SpellId::new(PathBuf::new()),
                )
            }
        };
        let reservation = match history.reserve(name.clone()) {
            Ok(reservation) => reservation,
            Err(refusal) => {
                let height = body_height(ui);
                if matches!(ui.overlay(), agentlemancer_ui::Overlay::Spellbook(_)) {
                    ui.settle_spellbook_cast(
                        agentlemancer_ui::CastSettlement::Refused(refusal),
                        height,
                    );
                } else {
                    // A digit from the main screen: the refusal is the flash, naming the running Spell.
                    ui.report_spell_refusal(refusal);
                }
                return;
            }
        };
        let generation = reservation.generation();
        let git = Arc::clone(&self.git);
        let wake = env.wake.clone();
        let words = env.words;
        let scan_generation = self.next_catalog_generation();
        let memory = self.memory.clone();
        let thread_target = target.clone();
        let started = spawn_thread(
            "agentlemancer-spell-check",
            env.wake,
            generation,
            Lane::Check,
            move || {
                let scanned = scan(&context.spells_dir, words, scan_generation);
                let outcome = decide(&scanned, &memory, &thread_target, &*git, &context);
                send(
                    &wake,
                    SpellWake::Checked {
                        generation,
                        result: Handoff::new(CheckedCast {
                            outcome,
                            catalog: scanned.catalog,
                            context,
                        }),
                    },
                );
            },
        );
        let handle = match started {
            Ok(handle) => handle,
            Err(error) => {
                history.abort_spawn(reservation);
                ui.flash_cast_words(&format!(
                    "{} '{}' could not be checked: {} — nothing ran",
                    Term::Spell.display(env.words),
                    inert(&file),
                    inert(&error.to_string())
                ));
                return;
            }
        };
        self.cast = Some(FileCast {
            slot: Slot::Reserved(reservation),
            generation,
            spell: spell.clone(),
            file: file.clone(),
            name: name.clone(),
            mark: fallback_mark(),
            summon_folder,
            previous_footer: ui.spell_footer().clone(),
            stage: Stage::Checking(handle),
        });
        // The previous action's message is superseded by this cast, whose own answers follow.
        ui.dismiss_flash();
        ui.set_spell_footer(SpellFooter::Checking(name));
        if matches!(target, CastTarget::Row(_)) {
            ui.spell_checking(spell, format!("checking {}…", inert(&file)));
        }
    }

    /// `esc` in `Checking`, `CheckingAnswers` or `Answering`: the whole cast is cancelled (R6). A
    /// running check is not stopped and not joined: its stage becomes `Cancelling` and the slot is
    /// held until its own answer arrives.
    pub(crate) fn cancel_cast(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        let name = cast.name.clone();
        match std::mem::replace(&mut cast.stage, Stage::Done) {
            Stage::Checking(handle) | Stage::CheckingAnswers(handle) => {
                cast.stage = Stage::Cancelling(handle);
                ui.set_spell_footer(cast.previous_footer.clone());
                self.cast = Some(cast);
            }
            Stage::Answering(_) => release(history, &mut cast, ui),
            other @ (Stage::Cancelling(_) | Stage::Running { .. } | Stage::Done) => {
                cast.stage = other;
                self.cast = Some(cast);
                return;
            }
        }
        ui.spell_back_to_list();
        ui.flash_cast_words(&CastRefusal::NotCast(name).heading(env.words));
    }

    /// Every Input answered: the answered gate and the definition gate run on a thread.
    pub(crate) fn answered(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        spell: &SpellId,
        answers: Vec<String>,
        env: &SpellEnv<'_>,
    ) {
        let Some(cast) = self.cast.as_mut() else {
            return;
        };
        if &cast.spell != spell {
            return;
        }
        let Stage::Answering(held) = std::mem::replace(&mut cast.stage, Stage::Done) else {
            return;
        };
        self.start_answered(history, *held, answers, ui, env);
    }

    fn start_answered(
        &mut self,
        history: &mut SpellHistory,
        held: Held,
        answers: Vec<String>,
        ui: &mut UiState,
        env: &SpellEnv<'_>,
    ) {
        let scan_generation = self.next_catalog_generation();
        let Some(cast) = self.cast.as_mut() else {
            return;
        };
        let generation = cast.generation;
        let git = Arc::clone(&self.git);
        let wake = env.wake.clone();
        let words = env.words;
        let started = spawn_thread(
            "agentlemancer-spell-check",
            env.wake,
            generation,
            Lane::Answer,
            move || {
                let default_root = held
                    .context
                    .main_checkout()
                    .map_or_else(|_| held.context.spells_dir.clone(), Clone::clone);
                let findings = check_answered(
                    &held.definition,
                    &answers,
                    &held.asked,
                    &default_root,
                    &*git,
                );
                let changed = if findings.is_empty() {
                    definition_gate(held.definition.source.as_path(), &held.witness)
                } else {
                    None
                };
                // A cast file that claimed a key re-reads the folder after the answers and the
                // bytes agree: another file claiming it now, or a folder that cannot be listed,
                // refuses before any effect (`ADR-0058`). Reads only.
                let (conflict, catalog) = match held
                    .claim
                    .filter(|_| findings.is_empty() && changed.is_none())
                {
                    Some(key) => {
                        let scanned = scan(&held.context.spells_dir, words, scan_generation);
                        (gate_conflict(&scanned, key), Some(scanned.catalog))
                    }
                    None => (None, None),
                };
                send(
                    &wake,
                    SpellWake::Answered {
                        generation,
                        result: Handoff::new(AnsweredResult {
                            findings,
                            changed,
                            conflict,
                            catalog,
                            held,
                            answers,
                        }),
                    },
                );
            },
        );
        match started {
            Ok(handle) => {
                cast.stage = Stage::CheckingAnswers(handle);
                ui.spell_checking(cast.spell.clone(), "checking the answers…".to_owned());
            }
            Err(error) => {
                // No worker exists, so nothing can ever answer: the reservation is released and
                // the cast ends with nothing run (F-9).
                if let Some(mut cast) = self.cast.take() {
                    release(history, &mut cast, ui);
                }
                ui.spell_back_to_list();
                ui.flash_cast_words(&format!(
                    "could not check the answers: {} — nothing ran",
                    inert(&error.to_string())
                ));
            }
        }
    }

    // ── wakes ──────────────────────────────────────────────────────────────────────────────────

    /// Handles one worker answer; a stale one (another generation, another Step) changes nothing.
    pub(crate) fn on_wake(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        wake: SpellWake,
        env: &SpellEnv<'_>,
        effects: &mut dyn FnMut(ShellEffect),
    ) {
        match wake {
            SpellWake::Checked { generation, result } => {
                self.on_checked(history, ui, generation, result.take(), env, effects);
            }
            SpellWake::Answered { generation, result } => {
                self.on_answered(history, ui, generation, result.take(), env);
            }
            SpellWake::EffectAttempted { generation, index } => {
                let Some(cast) = self.cast.as_mut() else {
                    return;
                };
                if cast.generation == generation {
                    note_attempt(history, ui, cast, index);
                }
            }
            SpellWake::StepDone {
                generation,
                index,
                done,
            } => self.on_step_done(history, ui, generation, index, done.take(), env, effects),
            SpellWake::RunStarted {
                generation,
                index,
                result,
            } => self.on_run_started(history, ui, generation, index, result.take(), env),
            SpellWake::Observed { generation, found } => {
                self.on_observed(history, ui, generation, found.take(), env);
            }
            SpellWake::Focused { generation, done } => {
                self.on_focused(history, ui, generation, done.take(), env);
            }
            SpellWake::Lost { generation, lane } => {
                self.on_lost(history, ui, generation, lane, env, effects);
            }
        }
    }

    /// A worker unwound without answering: the stage it was working settles as the same "ended
    /// without an answer" the missing-handoff case already means, generation- and lane-checked so
    /// a late or stale loss changes nothing (F-9).
    fn on_lost(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        lane: Lane,
        env: &SpellEnv<'_>,
        effects: &mut dyn FnMut(ShellEffect),
    ) {
        let Some(cast) = self.cast.as_ref() else {
            return;
        };
        if cast.generation != generation {
            return;
        }
        match (lane, &cast.stage) {
            (Lane::Check | Lane::Answer, Stage::Cancelling(_))
            | (Lane::Check, Stage::Checking(_)) => {
                self.on_checked(history, ui, generation, None, env, effects);
            }
            (Lane::Answer, Stage::CheckingAnswers(_)) => {
                self.on_answered(history, ui, generation, None, env);
            }
            (
                Lane::Start(index),
                Stage::Running {
                    step: StepSlot::RunStarting { index: running, .. },
                    ..
                },
            ) if *running == index => {
                self.on_run_started(history, ui, generation, index, None, env);
            }
            (
                Lane::Step(index),
                Stage::Running {
                    step: StepSlot::Thread { index: running, .. },
                    ..
                },
            ) if *running == index => {
                self.on_step_done(history, ui, generation, index, None, env, effects);
            }
            (
                Lane::Observe,
                Stage::Running {
                    observing: Some(_), ..
                },
            ) => self.on_observed(history, ui, generation, None, env),
            (
                Lane::Focus,
                Stage::Running {
                    focusing: Some(_), ..
                },
            ) => self.on_focused(history, ui, generation, None, env),
            _ => {}
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per outcome of the fresh scan, then the step's own gates in order"
    )]
    fn on_checked(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        result: Option<CheckedCast>,
        env: &SpellEnv<'_>,
        effects: &mut dyn FnMut(ShellEffect),
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        if cast.generation != generation {
            self.cast = Some(cast);
            return;
        }
        match std::mem::replace(&mut cast.stage, Stage::Done) {
            Stage::Cancelling(handle) => {
                // The late answer of a cancelled check changes nothing; only now is the slot free.
                let _ = handle.join();
                release(history, &mut cast, ui);
                return;
            }
            Stage::Checking(handle) => {
                let _ = handle.join();
            }
            other @ (Stage::Answering(_)
            | Stage::CheckingAnswers(_)
            | Stage::Running { .. }
            | Stage::Done) => {
                cast.stage = other;
                self.cast = Some(cast);
                return;
            }
        }
        let Some(CheckedCast {
            outcome,
            catalog,
            context,
        }) = result
        else {
            let refusal = CastRefusal::CheckEnded(cast.name.clone());
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        };
        // The scan's catalog becomes the visible one (when it is the newest) and the memory
        // learns what it shows bound, before this press is judged against the same read.
        self.install_catalog(ui, &catalog);
        let (spell, check, needs, key) = match outcome {
            CheckOutcome::File {
                spell,
                check,
                needs,
                key,
            } => (spell, *check, needs, key),
            CheckOutcome::Unbound { key, unread } => {
                ui.spell_back_to_list();
                ui.flash_key_refusal(&KeyRefusal::Unbound { key, unread });
                release(history, &mut cast, ui);
                return;
            }
            CheckOutcome::Unreadable(refusal) => {
                ui.spell_back_to_list();
                ui.flash_cast_words(&refusal.compact_in(env.words));
                release(history, &mut cast, ui);
                return;
            }
            CheckOutcome::Claimed {
                key,
                files,
                findings,
                first,
            } => {
                cast.file = files.first().cloned().unwrap_or_default();
                cast.spell = first;
                let refusal = CastRefusal::KeyClaimed {
                    key,
                    files,
                    findings,
                };
                refuse(history, &mut cast, ui, &refusal, env.words);
                return;
            }
            CheckOutcome::Broken {
                spell,
                file,
                findings,
            } => {
                cast.file.clone_from(&file);
                cast.spell = spell;
                let refusal = CastRefusal::Findings { file, findings };
                refuse(history, &mut cast, ui, &refusal, env.words);
                return;
            }
        };
        cast.file = spell
            .file_name()
            .map(agentlemancer_core::spell::doctor_escape)
            .unwrap_or_default();
        cast.spell = spell;
        cast.mark = SpellMark {
            key: match check.claim {
                KeyClaim::Claims { key, .. } => Some(key),
                KeyClaim::NoKey | KeyClaim::Invalid { .. } | KeyClaim::Unread => None,
            },
            glyph: check.glyph.clone(),
        };
        if !check.witness.regular_non_executable {
            // It is no longer the regular, non-executable file that was listed: today's refusal.
            ui.spell_back_to_list();
            ui.report_spell_refusal(
                agentlemancer_core::spell::SpellRefusal::ChangedBeforeSpawn {
                    spell: cast.spell.clone(),
                    name: cast.name.clone(),
                },
            );
            release(history, &mut cast, ui);
            return;
        }
        if check.fatal() {
            let refusal = CastRefusal::Findings {
                file: cast.file.clone(),
                findings: check.findings,
            };
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        }
        let Some(definition) = check.definition else {
            let refusal = CastRefusal::CheckEnded(cast.name.clone());
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        };
        if let Some((line, why)) = needs {
            let refusal = CastRefusal::NeedsRepository {
                name: definition.name.clone(),
                line,
                why,
            };
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        }
        if let Slot::Reserved(reservation) = &mut cast.slot {
            history.name_reserved(reservation, definition.name.clone());
        }
        cast.name = definition.name.clone();
        let held = Held {
            definition,
            context,
            witness: check.witness,
            asked: check.asked,
            claim: key,
        };
        let has_inputs = !held.definition.inputs.is_empty();
        if has_inputs {
            if !matches!(ui.overlay(), agentlemancer_ui::Overlay::Spellbook(_)) {
                // A digit from the main screen that must ask opens the Spellbook only to ask: from the
                // fresh catalog, with the cast's own row selected.
                let mut state = agentlemancer_ui::SpellbookState::from_catalog(
                    ui.spell_catalog(),
                    held.context.legacy.clone(),
                    cast.summon_folder.clone(),
                );
                state.project.clone_from(&held.context.project);
                state.select_spell(&cast.spell);
                ui.open_spellbook(state);
                // This Spellbook stays open after `esc` at the form and then answers `enter` on an
                // executable: it asks for the repository like `S`'s (D-23).
                if let Some(selected) = &held.context.legacy.selected
                    && let Some(folder) = &selected.folder
                {
                    effects(ShellEffect::SpellbookOpened {
                        card: selected.card.clone(),
                        folder: folder.clone(),
                    });
                }
            }
            ui.open_answer_form(build_form(&held, &cast.spell, env.words));
            ui.set_spell_footer(SpellFooter::Answering {
                name: cast.name.clone(),
                mark: cast.mark.clone(),
            });
            cast.stage = Stage::Answering(Box::new(held));
            self.cast = Some(cast);
        } else {
            self.cast = Some(cast);
            self.start_answered(history, held, Vec::new(), ui, env);
        }
    }

    fn on_answered(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        result: Option<AnsweredResult>,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        if cast.generation != generation {
            self.cast = Some(cast);
            return;
        }
        match std::mem::replace(&mut cast.stage, Stage::Done) {
            Stage::Cancelling(handle) => {
                let _ = handle.join();
                release(history, &mut cast, ui);
                return;
            }
            Stage::CheckingAnswers(handle) => {
                let _ = handle.join();
            }
            other @ (Stage::Answering(_)
            | Stage::Checking(_)
            | Stage::Running { .. }
            | Stage::Done) => {
                cast.stage = other;
                self.cast = Some(cast);
                return;
            }
        }
        let Some(AnsweredResult {
            findings,
            changed,
            conflict,
            catalog,
            held,
            answers,
        }) = result
        else {
            let refusal = CastRefusal::CheckEnded(cast.name.clone());
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        };
        if let Some(catalog) = catalog {
            self.install_catalog(ui, &catalog);
        }
        if !findings.is_empty() {
            let refusal = CastRefusal::AnswerFindings {
                name: cast.name.clone(),
                file: cast.file.clone(),
                findings,
            };
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        }
        if let Some(what) = changed {
            let refusal = CastRefusal::Changed {
                name: cast.name.clone(),
                file: cast.file.clone(),
                what,
            };
            refuse(history, &mut cast, ui, &refusal, env.words);
            return;
        }
        match conflict {
            Some(GateConflict::Claimed {
                key,
                files,
                findings,
                first,
            }) => {
                cast.file = files.first().cloned().unwrap_or_default();
                cast.spell = first;
                let refusal = CastRefusal::KeyClaimed {
                    key,
                    files,
                    findings,
                };
                refuse(history, &mut cast, ui, &refusal, env.words);
                return;
            }
            Some(GateConflict::Unreadable(refusal)) => {
                ui.spell_back_to_list();
                ui.flash_cast_words(&refusal.compact_in(env.words));
                release(history, &mut cast, ui);
                return;
            }
            None => {}
        }
        let inherited = held.context.inherited.clone();
        let run = StepsRun::new(AnsweredSpell {
            definition: held.definition,
            answers,
            context: held.context,
            words: env.words,
        })
        .with_prompt_judge(agentlemancer_agents::prompt_refusal);
        cast.stage = Stage::Running {
            run: Box::new(run),
            step: StepSlot::Idle,
            observing: None,
            focusing: None,
            inherited,
        };
        self.cast = self.advance(history, ui, cast, env);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one wake's payload and the shell's borrowed seams"
    )]
    fn on_step_done(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        index: StepIndex,
        done: Option<StepDone>,
        env: &SpellEnv<'_>,
        effects: &mut dyn FnMut(ShellEffect),
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        let current = matches!(
            &cast.stage,
            Stage::Running { step: StepSlot::Thread { index: running, .. }, .. } if *running == index
        );
        if cast.generation != generation || !current {
            self.cast = Some(cast);
            return;
        }
        let mut was_creation = true;
        if let Stage::Running { step, .. } = &mut cast.stage
            && let StepSlot::Thread {
                handle, creating, ..
            } = std::mem::replace(step, StepSlot::Idle)
        {
            was_creation = creating.is_some();
            let _ = handle.join();
        }
        // A lost worker is told as unknown, and the write it may have made is accounted for
        // (the repository cache, the generation) before anything starts or an exclusion lifts.
        let done = done.unwrap_or_else(|| StepDone {
            report: StepReport::Unknown {
                reason: "the step's thread ended without an answer".to_owned(),
                made: vec![LeftoverKind::Unknown {
                    what: if was_creation {
                        "whether the lost creation made a worktree, a folder or a branch"
                    } else {
                        "whether the lost spawn left a pane"
                    }
                    .to_owned(),
                    why: "the step's thread ended without an answer".to_owned(),
                    check: if was_creation {
                        "check `git worktree list` and `git branch` in the repository"
                    } else {
                        "check the WezTerm panes yourself"
                    }
                    .to_owned(),
                }],
            },
            write: if was_creation {
                WriteKind::Creation
            } else {
                WriteKind::Spawn
            },
            said: Vec::new(),
        });
        match done.write {
            WriteKind::Creation => effects(ShellEffect::CreationWritten),
            WriteKind::Spawn => effects(ShellEffect::PaneSpawned),
            WriteKind::None => {}
        }
        if let (Slot::Committed(committed), true) = (
            &cast.slot,
            matches!(&cast.stage, Stage::Running { run, .. } if run.attempted()),
        ) {
            let generation = committed.generation();
            for said in &done.said {
                push_line(history, generation, said);
            }
        }
        settle_report(history, &mut cast, index, done.report);
        self.cast = self.advance(history, ui, cast, env);
    }

    fn on_run_started(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        index: StepIndex,
        result: Option<Result<SpawnedSpell, RunStepRefusal>>,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            cancel_stray(result);
            return;
        };
        let current = matches!(
            &cast.stage,
            Stage::Running { step: StepSlot::RunStarting { index: running, .. }, .. } if *running == index
        );
        if cast.generation != generation || !current {
            cancel_stray(result);
            self.cast = Some(cast);
            return;
        }
        let Stage::Running { run, step, .. } = &mut cast.stage else {
            return;
        };
        if let StepSlot::RunStarting { handle, .. } = std::mem::replace(step, StepSlot::Idle) {
            let _ = handle.join();
        }
        let stop_requested = run.stop_requested();
        match result {
            Some(Ok(spawned)) => {
                if stop_requested {
                    spawned.running.cancel();
                }
                *step = StepSlot::Run {
                    index,
                    process: spawned.running,
                };
                note_attempt(history, ui, &mut cast, index);
                self.cast = Some(cast);
            }
            Some(Err(RunStepRefusal::Stopped)) => {
                settle_report(
                    history,
                    &mut cast,
                    index,
                    StepReport::Stopped {
                        reason: String::new(),
                        made: Vec::new(),
                    },
                );
                self.cast = self.advance(history, ui, cast, env);
            }
            Some(Err(refusal)) => {
                settle_report(
                    history,
                    &mut cast,
                    index,
                    StepReport::Refused {
                        reason: refusal_words(&refusal),
                    },
                );
                self.cast = self.advance(history, ui, cast, env);
            }
            None => {
                settle_report(
                    history,
                    &mut cast,
                    index,
                    StepReport::Unknown {
                        reason: "the step's start thread ended without an answer".to_owned(),
                        made: Vec::new(),
                    },
                );
                self.cast = self.advance(history, ui, cast, env);
            }
        }
    }

    fn on_observed(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        found: Option<Observation>,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        let Stage::Running { run, observing, .. } = &mut cast.stage else {
            self.cast = Some(cast);
            return;
        };
        if cast.generation != generation || observing.is_none() {
            self.cast = Some(cast);
            return;
        }
        if let Some(handle) = observing.take() {
            let _ = handle.join();
        }
        let (found, focus) = found.unwrap_or_else(|| {
            (
                run.survivors()
                    .into_iter()
                    .map(|what| Leftover {
                        what,
                        standing: Standing::Unobserved {
                            why: "the observation ended without an answer".to_owned(),
                        },
                    })
                    .collect(),
                Vec::new(),
            )
        });
        run.observed(found, &focus);
        if let Slot::Committed(committed) = &cast.slot {
            history.update_steps(committed.generation(), run.account().clone());
        }
        self.cast = self.advance(history, ui, cast, env);
    }

    /// The focus thread answered (or was lost): the read-back is the account's, the raise is asked
    /// of the bridge on the UI thread and never claimed as done.
    fn on_focused(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        generation: u64,
        done: Option<FocusDone>,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        let Stage::Running { run, focusing, .. } = &mut cast.stage else {
            self.cast = Some(cast);
            return;
        };
        if cast.generation != generation || focusing.is_none() {
            self.cast = Some(cast);
            return;
        }
        if let Some(handle) = focusing.take() {
            let _ = handle.join();
        }
        let done = done.unwrap_or_else(|| FocusDone {
            outcome: FocusOutcome::NotFocused {
                error: FocusError::Refused("the focus thread ended without an answer".to_owned()),
                readback: Readback::Unreadable("it was not read".to_owned()),
            },
            raise: None,
        });
        run.focused(done.outcome);
        let mut line = run
            .account()
            .focus
            .as_ref()
            .map(FocusRecord::line)
            .unwrap_or_default();
        if let Some(pane) = done.raise {
            let told = match env.raise {
                None => crate::execute::RaiseTold::Unavailable,
                Some(raise) => match raise(pane) {
                    Ok(()) => {
                        self.asked_raise = Some(AskedRaise { generation, pane });
                        crate::execute::RaiseTold::Asked
                    }
                    Err(error) => crate::execute::RaiseTold::Failed(inert(&error.to_string())),
                },
            };
            let (clause, _) = crate::execute::raise_clause(&told);
            line.push_str(&clause);
        }
        if let Slot::Committed(committed) = &cast.slot {
            if !line.is_empty() {
                push_line(history, committed.generation(), &line);
            }
            history.update_steps(committed.generation(), run.account().clone());
        }
        self.cast = self.advance(history, ui, cast, env);
    }

    // ── the run child, observed on every wake ─────────────────────────────────────────────────

    /// Drains a running `run` Step's output and settles it when its child has ended.
    pub(crate) fn poll(
        &mut self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        env: &SpellEnv<'_>,
    ) {
        let Some(mut cast) = self.cast.take() else {
            return;
        };
        let generation = cast.generation;
        let Stage::Running { step, .. } = &mut cast.stage else {
            self.cast = Some(cast);
            return;
        };
        let StepSlot::Run { index, process } = step else {
            self.cast = Some(cast);
            return;
        };
        let index = *index;
        let polled = process.poll();
        if let Some(transcript) = history.transcript_for(generation) {
            transcript.record_dropped_lines(generation, polled.dropped_lines);
            for output in polled.lines {
                transcript.push(output.generation, output.line);
            }
        }
        let Some(terminal) = polled.terminal else {
            refresh(history, ui);
            self.cast = Some(cast);
            return;
        };
        let final_output = process.poll();
        if let Some(transcript) = history.transcript_for(generation) {
            transcript.record_dropped_lines(generation, final_output.dropped_lines);
            for output in final_output.lines {
                transcript.push(output.generation, output.line);
            }
        }
        if let Some(cleanup) = terminal
            .result
            .as_ref()
            .and_then(|result| result.cleanup_failure.as_ref())
        {
            push_line(history, generation, cleanup);
        }
        let report = run_report(&terminal);
        if let Stage::Running { step, .. } = &mut cast.stage {
            *step = StepSlot::Idle;
        }
        settle_report(history, &mut cast, index, report);
        self.cast = self.advance(history, ui, cast, env);
    }

    // ── stopping ───────────────────────────────────────────────────────────────────────────────

    /// `esc` on the bare sidebar with a Spell file running: no later Step starts and the one in
    /// flight is asked to stop. A summon is let finish; the observation is read-only and bounded.
    pub(crate) fn cancel_running(&mut self) {
        let Some(cast) = self.cast.as_mut() else {
            return;
        };
        let Stage::Running {
            run,
            step,
            observing: None,
            focusing: None,
            ..
        } = &mut cast.stage
        else {
            return;
        };
        run.request_stop();
        match step {
            StepSlot::Run { process, .. } => process.cancel(),
            StepSlot::RunStarting { cancel, .. } | StepSlot::Thread { cancel, .. } => {
                cancel.request();
            }
            StepSlot::Idle => {}
        }
    }

    /// `ctrl+c`: ends what a Spell file's cast started before the process exits.
    pub(crate) fn shutdown(&mut self) {
        let Some(cast) = self.cast.take() else {
            return;
        };
        let Stage::Running { run, step, .. } = cast.stage else {
            return;
        };
        let mut run = run;
        run.request_stop();
        match step {
            StepSlot::Run { process, .. } => {
                let _ = process.shutdown();
            }
            StepSlot::RunStarting {
                handle,
                cancel,
                slot,
                ..
            } => {
                cancel.request();
                let _ = handle.join();
                if let Some(Ok(spawned)) = slot.take() {
                    let _ = spawned.running.shutdown();
                }
            }
            StepSlot::Thread { handle, cancel, .. } => {
                cancel.request();
                let _ = handle.join();
            }
            StepSlot::Idle => {}
        }
    }

    // ── advancing ──────────────────────────────────────────────────────────────────────────────

    /// Starts whatever the engine says is next; `None` when the cast has settled.
    #[expect(
        clippy::too_many_lines,
        reason = "one arm per next step, each starting its own worker"
    )]
    fn advance(
        &self,
        history: &mut SpellHistory,
        ui: &mut UiState,
        mut cast: FileCast,
        env: &SpellEnv<'_>,
    ) -> Option<FileCast> {
        let generation = cast.generation;
        loop {
            let Stage::Running {
                run,
                step,
                observing,
                focusing,
                inherited,
            } = &mut cast.stage
            else {
                return Some(cast);
            };
            match run.next_step() {
                NextStep::Waiting => return Some(cast),
                NextStep::Refused { index, reason } => {
                    settle_report(history, &mut cast, index, StepReport::Refused { reason });
                }
                NextStep::Start { index, of, start } => {
                    let kind = run
                        .account()
                        .steps
                        .get(index.get() - 1)
                        .map_or("run", |entry| entry.kind.spelling());
                    ui.set_spell_footer(SpellFooter::Step {
                        name: cast.name.clone(),
                        mark: cast.mark.clone(),
                        at: index.get(),
                        of,
                        kind,
                    });
                    match start {
                        StepStart::Run(run_start) => {
                            let cancel = CancelRequest::new();
                            let slot = Handoff::empty();
                            let request = RunStepSpawn {
                                command: run_start.command,
                                cwd: run_start.cwd,
                                environment: run_start.environment,
                                outputs: run_start.outputs,
                                name: cast.name.clone(),
                                inherited: inherited.clone(),
                                generation,
                            };
                            let run_starter = Arc::clone(&self.starter);
                            let (worker_cancel, worker_slot) = (cancel.clone(), slot.clone());
                            let wake = env.wake.clone();
                            let started = spawn_thread(
                                "agentlemancer-spell-step",
                                env.wake,
                                generation,
                                Lane::Start(index),
                                move || {
                                    let result = run_starter.start(request, &worker_cancel);
                                    worker_slot.put(result);
                                    send(
                                        &wake,
                                        SpellWake::RunStarted {
                                            generation,
                                            index,
                                            result: worker_slot,
                                        },
                                    );
                                },
                            );
                            match started {
                                Ok(handle) => {
                                    *step = StepSlot::RunStarting {
                                        index,
                                        handle,
                                        cancel,
                                        slot,
                                    };
                                    return Some(cast);
                                }
                                Err(error) => settle_report(
                                    history,
                                    &mut cast,
                                    index,
                                    StepReport::Refused {
                                        reason: format!(
                                            "could not start the step's thread: {}",
                                            inert(&error.to_string())
                                        ),
                                    },
                                ),
                            }
                        }
                        StepStart::WorktreeAdd(add) => {
                            if let Some(busy) = env.busy {
                                let reason = match busy {
                                    Busy::Creation => Phrase::CreateBusy,
                                    Busy::Sweep => Phrase::CreateWhileSweeping,
                                }
                                .display(env.words)
                                .to_owned();
                                settle_report(
                                    history,
                                    &mut cast,
                                    index,
                                    StepReport::Refused { reason },
                                );
                                continue;
                            }
                            let cancel = CancelRequest::new();
                            let creating = Some(add.name.clone());
                            let job = SpellCreationJob {
                                name: add.name,
                                project: add.project,
                                template: env.services.template.clone(),
                                hide: env.services.hide.clone(),
                            };
                            let creator = Arc::clone(&self.creator);
                            let worker_cancel = cancel.clone();
                            let wake = env.wake.clone();
                            let started = spawn_thread(
                                "agentlemancer-spell-step",
                                env.wake,
                                generation,
                                Lane::Step(index),
                                move || {
                                    let mut attempted = false;
                                    let created = create_for_spell(
                                        &job,
                                        &worker_cancel,
                                        &*creator,
                                        &mut || {
                                            attempted = true;
                                            send(
                                                &wake,
                                                SpellWake::EffectAttempted { generation, index },
                                            );
                                        },
                                    );
                                    let done = creation_done(created, attempted);
                                    send(
                                        &wake,
                                        SpellWake::StepDone {
                                            generation,
                                            index,
                                            done: Handoff::new(done),
                                        },
                                    );
                                },
                            );
                            match started {
                                Ok(handle) => {
                                    *step = StepSlot::Thread {
                                        index,
                                        handle,
                                        cancel,
                                        creating,
                                    };
                                    return Some(cast);
                                }
                                Err(error) => settle_report(
                                    history,
                                    &mut cast,
                                    index,
                                    StepReport::Refused {
                                        reason: format!(
                                            "could not start the step's thread: {}",
                                            inert(&error.to_string())
                                        ),
                                    },
                                ),
                            }
                        }
                        StepStart::Summon(summon) => {
                            let cancel = CancelRequest::new();
                            let services = env.services.clone();
                            let words = env.words;
                            let wake = env.wake.clone();
                            let worker_cancel = cancel.clone();
                            let started = spawn_thread(
                                "agentlemancer-spell-step",
                                env.wake,
                                generation,
                                Lane::Step(index),
                                move || {
                                    let done = summon_step(
                                        &summon,
                                        &services,
                                        words,
                                        &worker_cancel,
                                        &mut || {
                                            send(
                                                &wake,
                                                SpellWake::EffectAttempted { generation, index },
                                            );
                                        },
                                    );
                                    send(
                                        &wake,
                                        SpellWake::StepDone {
                                            generation,
                                            index,
                                            done: Handoff::new(done),
                                        },
                                    );
                                },
                            );
                            match started {
                                Ok(handle) => {
                                    *step = StepSlot::Thread {
                                        index,
                                        handle,
                                        cancel,
                                        creating: None,
                                    };
                                    return Some(cast);
                                }
                                Err(error) => settle_report(
                                    history,
                                    &mut cast,
                                    index,
                                    StepReport::Refused {
                                        reason: format!(
                                            "could not start the step's thread: {}",
                                            inert(&error.to_string())
                                        ),
                                    },
                                ),
                            }
                        }
                        StepStart::Pane(pane) => {
                            let cancel = CancelRequest::new();
                            let services = env.services.clone();
                            let words = env.words;
                            let wake = env.wake.clone();
                            let worker_cancel = cancel.clone();
                            let environment = SpawnEnvironment::new(step_environment(
                                inherited,
                                &pane.environment,
                                &pane.cwd,
                                None,
                            ));
                            let started = spawn_thread(
                                "agentlemancer-spell-step",
                                env.wake,
                                generation,
                                Lane::Step(index),
                                move || {
                                    let done = pane_step(
                                        &pane,
                                        environment,
                                        &services,
                                        words,
                                        &worker_cancel,
                                        &mut || {
                                            send(
                                                &wake,
                                                SpellWake::EffectAttempted { generation, index },
                                            );
                                        },
                                    );
                                    send(
                                        &wake,
                                        SpellWake::StepDone {
                                            generation,
                                            index,
                                            done: Handoff::new(done),
                                        },
                                    );
                                },
                            );
                            match started {
                                Ok(handle) => {
                                    *step = StepSlot::Thread {
                                        index,
                                        handle,
                                        cancel,
                                        creating: None,
                                    };
                                    return Some(cast);
                                }
                                Err(error) => settle_report(
                                    history,
                                    &mut cast,
                                    index,
                                    StepReport::Refused {
                                        reason: format!(
                                            "could not start the step's thread: {}",
                                            inert(&error.to_string())
                                        ),
                                    },
                                ),
                            }
                        }
                    }
                }
                NextStep::Observe { survivors } => {
                    ui.set_spell_footer(SpellFooter::Observing {
                        name: cast.name.clone(),
                        mark: cast.mark.clone(),
                    });
                    let wake = env.wake.clone();
                    let started = spawn_thread(
                        "agentlemancer-spell-step",
                        env.wake,
                        generation,
                        Lane::Observe,
                        move || {
                            let found = observe_survivors(&survivors);
                            send(
                                &wake,
                                SpellWake::Observed {
                                    generation,
                                    found: Handoff::new(found),
                                },
                            );
                        },
                    );
                    match started {
                        Ok(handle) => {
                            *observing = Some(handle);
                            return Some(cast);
                        }
                        Err(_) => {
                            run.observed(
                                run.survivors()
                                    .into_iter()
                                    .map(|what| Leftover {
                                        what,
                                        standing: Standing::Unobserved {
                                            why: "the observation could not start".to_owned(),
                                        },
                                    })
                                    .collect(),
                                &[],
                            );
                        }
                    }
                }
                NextStep::Focus { target } => {
                    ui.set_spell_footer(SpellFooter::Focusing {
                        name: cast.name.clone(),
                        mark: cast.mark.clone(),
                        pane: target.pane.as_u64(),
                    });
                    let wake = env.wake.clone();
                    let started = spawn_thread(
                        "agentlemancer-spell-step",
                        env.wake,
                        generation,
                        Lane::Focus,
                        move || {
                            let done = focus_step(&target);
                            send(
                                &wake,
                                SpellWake::Focused {
                                    generation,
                                    done: Handoff::new(done),
                                },
                            );
                        },
                    );
                    match started {
                        Ok(handle) => {
                            *focusing = Some(handle);
                            return Some(cast);
                        }
                        Err(error) => {
                            run.focused(FocusOutcome::NotFocused {
                                error: FocusError::Refused(format!(
                                    "could not start the focus thread: {error}"
                                )),
                                readback: Readback::Unreadable(
                                    "the focus thread did not start".to_owned(),
                                ),
                            });
                        }
                    }
                }
                NextStep::Settled(_) => {
                    finish(history, ui, cast, env.words);
                    return None;
                }
            }
        }
    }
}

/// A stale `RunStarted` whose child exists: it must not be left running.
fn cancel_stray(result: Option<Result<SpawnedSpell, RunStepRefusal>>) {
    if let Some(Ok(spawned)) = result {
        spawned.running.cancel();
    }
}

/// A settled cast: the account into history (or, with nothing attempted, R11/R6 and the previous
/// account untouched).
fn finish(history: &mut SpellHistory, ui: &mut UiState, mut cast: FileCast, words: Words) {
    let Stage::Running { run, .. } = std::mem::replace(&mut cast.stage, Stage::Done) else {
        return;
    };
    let record = run.account().clone();
    match std::mem::replace(&mut cast.slot, Slot::Spent) {
        Slot::Committed(committed) => {
            for entry in &record.steps {
                if entry.status == agentlemancer_core::spell::steps::StepStatus::Skipped {
                    push_line(
                        history,
                        committed.generation(),
                        &record.ended_line(entry.index),
                    );
                }
            }
            history.settled(committed, record.clone());
            ui.set_spell_footer(SpellFooter::Settled {
                record,
                mark: cast.mark.clone(),
            });
            refresh(history, ui);
        }
        Slot::Reserved(reservation) => {
            history.abort_spawn(reservation);
            ui.set_spell_footer(cast.previous_footer.clone());
            if let Some(reason) = run.refused_before_effect() {
                let first = record.steps.first().map_or(
                    agentlemancer_core::spell::definition::StepKind::Run,
                    |entry| entry.kind,
                );
                let refusal = CastRefusal::StepRefused {
                    name: cast.name.clone(),
                    of: record.steps.len(),
                    kind: first,
                    reason: reason.to_owned(),
                };
                ui.spell_refused(
                    cast.spell.clone(),
                    cast.file.clone(),
                    refusal.heading(words),
                    refusal.detail(words),
                );
                ui.flash_cast_tiered(&refusal.flash(words), &refusal.flash_compact(words));
            } else {
                ui.spell_back_to_list();
                ui.flash_cast_words(&CastRefusal::NotCast(cast.name.clone()).heading(words));
            }
        }
        Slot::Spent => {}
    }
}

/// Why a `summon` Step's folder is no place to start in, from one metadata read: absent or not a
/// folder is said so; any other failure carries the OS's reason and is never called absence (F-4).
fn folder_refusal(folder: &Path, read: &std::io::Result<std::fs::Metadata>) -> Option<String> {
    match read {
        Ok(metadata) if metadata.is_dir() => None,
        Ok(_) => Some(format!(
            "{} is not a folder — nothing was started",
            shown(folder)
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(format!(
            "{} is not a folder — nothing was started",
            shown(folder)
        )),
        Err(error) => Some(format!(
            "{} could not be read: {} — nothing was started",
            shown(folder),
            inert(&error.to_string())
        )),
    }
}

/// A creation's answer as a Step's report.
fn creation_done(created: SpellCreation, attempted: bool) -> StepDone {
    match created {
        SpellCreation::Refused { sentence, stopped } => StepDone {
            report: if stopped {
                StepReport::Stopped {
                    reason: String::new(),
                    made: Vec::new(),
                }
            } else {
                StepReport::Refused { reason: sentence }
            },
            write: WriteKind::None,
            said: Vec::new(),
        },
        SpellCreation::Written {
            line,
            results,
            made,
            stopped,
            failed_line,
            said,
        } => {
            let report = match (results, failed_line) {
                (Some((path, branch, short)), _) => {
                    let mut named = vec![
                        ("path", path.to_string_lossy().into_owned()),
                        ("branch", branch),
                    ];
                    if let Some(short) = short {
                        named.push(("short", short));
                    }
                    StepReport::Ran {
                        results: published(named),
                        line,
                        made,
                    }
                }
                (None, Some(reason)) if stopped => StepReport::Stopped { reason, made },
                (None, Some(reason)) => StepReport::Failed { reason, made },
                (None, None) => StepReport::Unknown {
                    reason: "the creation reported neither a result nor a failure".to_owned(),
                    made,
                },
            };
            StepDone {
                report,
                write: if attempted {
                    WriteKind::Creation
                } else {
                    WriteKind::None
                },
                said,
            }
        }
    }
}

/// The Results a Step publishes, by their fixed keys.
fn published(named: Vec<(&str, String)>) -> Vec<(ResultKey, String)> {
    named
        .into_iter()
        .filter_map(|(key, value)| ResultKey::parse(key).map(|key| (key, value)))
        .collect()
}

/// How a Step that opens a pane words its head line (T2).
enum Opened {
    /// A `summon` Step: `{verb} {harness} in {folder}: pane {n}, {where}[; its prompt …]`.
    Agent {
        harness: HarnessKind,
        verb: &'static str,
        prompt_characters: Option<usize>,
    },
    /// A `pane` Step: `opened pane {n} in {folder}: {where}; it runs its command, then …`.
    Command { then: PaneThen },
}

/// One pane a Spell Step opens through [`open_pane`].
struct Opening<'a> {
    /// What runs there.
    program: LayoutProgram,
    /// What it is, for the words and the Leftover.
    opened: Opened,
    /// The folder, as the Step resolved it.
    folder: &'a Path,
    /// Where it opens.
    layout: &'a LayoutStart,
    /// The tab's or window's title.
    title: &'a TitleStart,
    /// The Step's id, for the words of a split whose anchor is gone.
    words: Words,
}

fn refused_done(reason: String) -> StepDone {
    StepDone {
        report: StepReport::Refused { reason },
        write: WriteKind::None,
        said: Vec::new(),
    }
}

fn stopped_done() -> StepDone {
    StepDone {
        report: StepReport::Stopped {
            reason: String::new(),
            made: Vec::new(),
        },
        write: WriteKind::None,
        said: Vec::new(),
    }
}

/// `<where>` of a Step's head line.
fn where_of(layout: &LayoutStart, title: Option<&InertText>) -> String {
    match layout {
        LayoutStart::Tab | LayoutStart::Window => {
            let noun = if matches!(layout, LayoutStart::Tab) {
                "tab"
            } else {
                "window"
            };
            title.map_or_else(
                || format!("a new {noun}"),
                |title| format!("a new {noun} titled \"{}\"", title.as_str()),
            )
        }
        LayoutStart::Split {
            anchor,
            direction,
            percent,
            ..
        } => {
            let side = match direction {
                SplitDirection::Right => "right of",
                SplitDirection::Down => "below",
                SplitDirection::Left => "left of",
                SplitDirection::Up => "above",
            };
            let share =
                percent.map_or_else(String::new, |percent| format!(" ({}%)", percent.get()));
            format!("{side} pane {}{share}", anchor.as_u64())
        }
    }
}

/// What a pane that opened is: the Leftover it is and the Result it publishes.
fn made_pane(opened: &Opened, pane: PaneId, folder: &Path) -> LeftoverKind {
    match opened {
        Opened::Agent { harness, .. } => LeftoverKind::Pane {
            pane,
            harness: *harness,
            folder: folder.to_path_buf(),
        },
        Opened::Command { .. } => LeftoverKind::HostedPane {
            pane,
            folder: folder.to_path_buf(),
        },
    }
}

/// What a failed spawn left, read from the fresh listing: a pane whose cwd is known to lie inside
/// the folder is the Step's (owned); one whose cwd is unknown or elsewhere may be anyone's, so it
/// is an Unknown, never an owned pane; a listing that could not be read is one Unknown.
fn failed_spawn_leftovers(
    appeared: Result<crate::summon::Appeared, String>,
    folder: &Path,
    make: impl Fn(PaneId) -> LeftoverKind,
) -> Vec<LeftoverKind> {
    match appeared {
        Ok(found) => found
            .inside
            .into_iter()
            .map(make)
            .chain(found.unplaced.into_iter().map(|pane| LeftoverKind::Unknown {
                what: format!(
                    "whether pane {} is what the failed spawn started",
                    pane.as_u64()
                ),
                why: format!(
                    "it appeared while the spawn failed, in a folder that is unknown or not {}",
                    inert(&folder.to_string_lossy())
                ),
                check: format!("check pane {} yourself", pane.as_u64()),
            }))
            .collect(),
        Err(why) => vec![LeftoverKind::Unknown {
            what: "whether the failed spawn left a pane".to_owned(),
            why: format!("the pane listing could not be read: {}", inert(&why)),
            check: "check the WezTerm panes yourself".to_owned(),
        }],
    }
}

/// The one Step thread of a `summon` with `at` and of every `pane`: the baseline listing,
/// the anchor in it, one `spawn_layout`, the title, and `settle_spawn`'s outcome rule. Nothing is
/// activated: a Spell's one activation is its final focus.
#[expect(
    clippy::too_many_lines,
    reason = "the pre-effect checks, the spawn and each of its outcomes in one place"
)]
fn open_pane(
    opening: &Opening<'_>,
    services: &SpellServices,
    cancel: &CancelRequest,
    attempt: &mut dyn FnMut(),
) -> StepDone {
    if cancel.is_requested() {
        return stopped_done();
    }
    if let Some(reason) = folder_refusal(opening.folder, &std::fs::metadata(opening.folder)) {
        return refused_done(reason);
    }
    let folder =
        std::fs::canonicalize(opening.folder).unwrap_or_else(|_| opening.folder.to_path_buf());
    // The tab's title, resolved before any effect: the filled `title`, else `ψ <short>` inside a
    // worktree, else the Spell's name; a split keeps its anchor's tab and sets none.
    let title = match (opening.title, opening.layout) {
        (TitleStart::None, _) | (_, LayoutStart::Split { .. }) => None,
        (TitleStart::Explicit(text), _) => Some(InertText::from_untrusted(text)),
        (TitleStart::Default { spell }, _) => {
            match crate::summon::scope_of(&folder, &services.hide) {
                Ok((_, Some(worktree))) => Some(worktree),
                Ok((_, None)) => Some(InertText::from_untrusted(spell.as_str())),
                Err(error) => return refused_done(format!("{error:#}")),
            }
        }
    };
    // The baseline: one fresh listing before the effect, the Step's own, never shared.
    let mux = crate::wezterm_mux();
    let baseline = mux.list_panes();
    let baseline_panes = match (&baseline, opening.layout) {
        (Ok(panes), _) => panes.as_slice(),
        (
            Err(error),
            LayoutStart::Split {
                anchor,
                anchor_step,
                ..
            },
        ) => {
            return refused_done(format!(
                "could not list WezTerm's panes to find pane {} of step {anchor_step} ({}) — nothing was started",
                anchor.as_u64(),
                inert(&error.to_string())
            ));
        }
        (Err(error), LayoutStart::Tab | LayoutStart::Window) => {
            return refused_done(format!(
                "could not list WezTerm's panes before opening the pane ({}) — nothing was started",
                inert(&error.to_string())
            ));
        }
    };
    if cancel.is_requested() {
        return stopped_done();
    }
    if let LayoutStart::Split {
        anchor,
        anchor_step,
        ..
    } = opening.layout
    {
        match baseline_panes.iter().find(|pane| pane.pane == *anchor) {
            None => {
                return refused_done(format!(
                    "pane {} of step {anchor_step} is no longer among WezTerm's panes — nothing was started",
                    anchor.as_u64()
                ));
            }
            Some(pane) if pane.workspace == agentlemancer_core::ports::SHADOWREALM_WORKSPACE => {
                let parked = match opening.words {
                    Words::Necromancer => "is in the Shadowrealm",
                    Words::Plain => "is parked",
                };
                return refused_done(format!(
                    "pane {} of step {anchor_step} {parked} — nothing was started",
                    anchor.as_u64()
                ));
            }
            Some(_) => {}
        }
    }
    let at = match opening.layout {
        LayoutStart::Tab => LayoutAt::NewTab,
        LayoutStart::Window => LayoutAt::NewWindow,
        LayoutStart::Split {
            anchor,
            direction,
            percent,
            ..
        } => LayoutAt::Split(SplitPlacement {
            anchor: *anchor,
            direction: *direction,
            percent: *percent,
        }),
    };
    attempt();
    let spawned = mux.spawn_layout(&LayoutSpawn {
        cwd: folder.clone(),
        program: opening.program.clone(),
        at,
    });
    let subject = match opening.opened {
        Opened::Agent { .. } => crate::summon::SpawnSubject::Agent,
        Opened::Command { .. } => crate::summon::SpawnSubject::Command,
    };
    let pane = match spawned {
        Ok(pane) => pane,
        Err(error) => {
            let appeared = mux
                .list_panes()
                .map(|after| crate::summon::appeared_since(&folder, baseline_panes, &after));
            let line =
                crate::summon::failed_spawn_line(&error, &shown(&folder), &appeared, subject);
            let made =
                failed_spawn_leftovers(appeared.map_err(|why| why.to_string()), &folder, |pane| {
                    made_pane(&opening.opened, pane, &folder)
                });
            return StepDone {
                report: StepReport::Failed { reason: line, made },
                write: WriteKind::Spawn,
                said: Vec::new(),
            };
        }
    };
    let place = where_of(opening.layout, title.as_ref());
    let head = match &opening.opened {
        Opened::Agent {
            harness,
            verb,
            prompt_characters,
        } => format!(
            "{verb} {} in {}: pane {}, {place}{}",
            agentlemancer_agents::hook::harness_token(*harness),
            shown(&folder),
            pane.as_u64(),
            prompt_characters.map_or_else(String::new, |characters| format!(
                "; its prompt ({characters} characters) was passed on its command line"
            ))
        ),
        Opened::Command { then } => format!(
            "opened pane {} in {}: {place}; it runs its command, then {}",
            pane.as_u64(),
            shown(&folder),
            match then {
                PaneThen::KeepShell => "stays open as a shell",
                PaneThen::Close => "its shell ends",
            }
        ),
    };
    let made = vec![made_pane(&opening.opened, pane, &folder)];
    let mut faults = Vec::new();
    if let Some(title) = &title
        && !matches!(opening.layout, LayoutStart::Split { .. })
        && let Err(error) = mux.set_tab_title(pane, title)
    {
        let after = mux.list_panes();
        // A pane that is no longer listed when its title was refused is a failure, not a
        // success: the title was never applied, so the Step fails and says the pane is gone.
        let gone = after
            .as_ref()
            .is_ok_and(|panes| !panes.iter().any(|seen| seen.pane == pane));
        let titled = after.map(|panes| {
            panes
                .iter()
                .any(|seen| seen.pane == pane && seen.tab_title.as_deref() == Some(title.as_str()))
        });
        if let Some(fault) = crate::summon::title_fault(title, &error, &titled) {
            faults.push(if gone {
                format!("{fault} (WezTerm no longer lists pane {})", pane.as_u64())
            } else {
                fault
            });
        }
    }
    let report = if faults.is_empty() {
        StepReport::Ran {
            results: published(vec![("pane", pane.as_u64().to_string())]),
            line: head,
            made,
        }
    } else {
        StepReport::Failed {
            reason: format!("{head} — but {}", faults.join("; and ")),
            made,
        }
    };
    StepDone {
        report,
        write: WriteKind::Spawn,
        said: Vec::new(),
    }
}

/// A `pane` Step: the Hosted command in a fixed login shell, opened by
/// [`open_pane`]; its exit is never read.
fn pane_step(
    start: &PaneStart,
    environment: SpawnEnvironment,
    services: &SpellServices,
    words: Words,
    cancel: &CancelRequest,
    attempt: &mut dyn FnMut(),
) -> StepDone {
    open_pane(
        &Opening {
            program: LayoutProgram::Hosted(HostedCommand {
                command: start.command.clone(),
                then: start.then,
                environment,
            }),
            opened: Opened::Command { then: start.then },
            folder: &start.cwd,
            layout: &start.layout,
            title: &start.title,
            words,
        },
        services,
        cancel,
        attempt,
    )
}

/// A `summon` Step: with `at`, [`open_pane`]; without, `gentle summon`'s landing opened
/// quietly — never a Banish, never a picker, nothing activated.
#[expect(
    clippy::too_many_lines,
    reason = "the preparation, the landing and each of its outcomes in one place"
)]
fn summon_step(
    start: &SummonStart,
    services: &SpellServices,
    words: Words,
    cancel: &CancelRequest,
    attempt: &mut dyn FnMut(),
) -> StepDone {
    let harness = start.harness;
    let token = agentlemancer_agents::hook::harness_token(harness);
    if cancel.is_requested() {
        return stopped_done();
    }
    if let Some(reason) = folder_refusal(&start.folder, &std::fs::metadata(&start.folder)) {
        return refused_done(reason);
    }
    let folder = std::fs::canonicalize(&start.folder).unwrap_or_else(|_| start.folder.clone());
    let adapter =
        match crate::harnesses::adapter_for(harness, &services.events_root, &services.programs) {
            Ok(adapter) => adapter,
            Err(error) => {
                return refused_done(format!(
                    "could not prepare {token}: {} — nothing was started",
                    inert(&format!("{error:#}"))
                ));
            }
        };
    let prompt_characters = start
        .prompt
        .as_ref()
        .map(|prompt| prompt.as_str().chars().count());
    let verb = match words {
        Words::Necromancer => "summoned",
        Words::Plain => "started",
    };
    if let Some(layout) = &start.layout {
        return open_pane(
            &Opening {
                program: LayoutProgram::Agent(adapter.summon_argv(start.prompt.as_ref())),
                opened: Opened::Agent {
                    harness,
                    verb,
                    prompt_characters,
                },
                folder: &folder,
                layout,
                title: &start.title,
                words,
            },
            services,
            cancel,
            attempt,
        );
    }
    let mux = crate::wezterm_mux();
    let panes = match mux.list_panes() {
        Ok(panes) => panes,
        Err(error) => {
            return refused_done(format!(
                "could not reach WezTerm ({}) — nothing was started",
                inert(&error.to_string())
            ));
        }
    };
    let default_title = match &start.title {
        TitleStart::Default { spell } => Some(InertText::from_untrusted(spell.as_str())),
        TitleStart::Explicit(_) | TitleStart::None => None,
    };
    let mut attempted = false;
    let landed = crate::summon::land_quietly(
        &crate::summon::LandRequest {
            mux: mux.as_ref(),
            adapter: adapter.as_ref(),
            token,
            folder: &folder,
            panes: &panes,
            hide: &services.hide,
            preferred: None,
            new_tab: false,
            words,
            cancel: Some(cancel),
            prompt: start.prompt.clone(),
            default_title,
        },
        &mut || {
            attempted = true;
            attempt();
        },
    );
    let write = if attempted {
        WriteKind::Spawn
    } else {
        WriteKind::None
    };
    match landed {
        crate::summon::Landed::Refused(error) => refused_done(format!("{error:#}")),
        crate::summon::Landed::Stopped => stopped_done(),
        crate::summon::Landed::SpawnFailed { line, appeared } => StepDone {
            report: StepReport::Failed {
                reason: line,
                made: failed_spawn_leftovers(appeared, &folder, |pane| LeftoverKind::Pane {
                    pane,
                    harness,
                    folder: folder.clone(),
                }),
            },
            write,
            said: Vec::new(),
        },
        crate::summon::Landed::Started {
            head,
            faults,
            newcomer,
            ..
        } => {
            let made = vec![LeftoverKind::Pane {
                pane: newcomer,
                harness,
                folder: folder.clone(),
            }];
            let report = if faults.is_empty() {
                StepReport::Ran {
                    results: published(vec![("pane", newcomer.as_u64().to_string())]),
                    line: head,
                    made,
                }
            } else {
                StepReport::Failed {
                    reason: format!("{head} — but {}", faults.join("; and ")),
                    made,
                }
            };
            StepDone {
                report,
                write,
                said: Vec::new(),
            }
        }
    }
}

/// What the focus thread read back, and the window it asks the bridge to raise.
pub(crate) struct FocusDone {
    outcome: FocusOutcome,
    /// The target, when it is in another window than the cockpit's and was brought to the front: the one
    /// the raise request names.
    raise: Option<PaneId>,
}

/// The Final focus (`ADR-0057`): one `activate_spawned`, then — after an accepted activation — up to
/// [`FOCUS_SAMPLES`] read-backs spaced [`FOCUS_SAMPLE_INTERVAL_MILLIS`] apart from the instant the activation
/// returned (a late one is taken at once and the schedule does not shift; none *begins* more than
/// [`FOCUS_START_BOUND_MILLIS`] after it), after a refused one a single read-back. Each is one `wezterm cli list` and
/// one `wezterm cli list-clients`, classified by core's [`classify_sample`] and aggregated by [`readback_of`].
/// The start bound is not a deadline: each read keeps the adapter's own, so the whole ends within
/// 4 000 + 2 × 2 000 ms whatever the mux does. Not cancellable: `esc` and quit change nothing here.
fn focus_step(target: &FinalFocus) -> FocusDone {
    let mux = crate::wezterm_mux();
    let activation = mux
        .activate_spawned(target.pane)
        .map_err(|error| error.to_string());
    let started = Instant::now();
    let due = if activation.is_ok() { FOCUS_SAMPLES } else { 1 };
    let own = std::env::var(agentlemancer_system::wezterm::WEZTERM_PANE_VAR)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok());
    let mut samples = Vec::new();
    let mut other_window = false;
    for index in 0..due {
        if index > 0 {
            let at =
                started + Duration::from_millis(FOCUS_SAMPLE_INTERVAL_MILLIS * u64::from(index));
            if let Some(wait) = at.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            if Instant::now().duration_since(started)
                > Duration::from_millis(FOCUS_START_BOUND_MILLIS)
            {
                break;
            }
        }
        let listing = mux.list_panes().map_err(|error| error.to_string());
        let client = mux.focus().unwrap_or(FocusReading::Unreachable);
        if let Ok(panes) = &listing
            && let Some(found) = panes.iter().find(|pane| pane.pane == target.pane)
        {
            other_window = own
                .and_then(|own| panes.iter().find(|pane| pane.pane.as_u64() == own))
                .is_some_and(|own| own.window != found.window);
        }
        samples.push(classify_sample(target.pane, &listing, &client));
    }
    let readback = if activation.is_ok() {
        readback_of(&samples)
    } else {
        samples.first().map_or(
            Readback::Unreadable("it was not read".to_owned()),
            Sample::reading,
        )
    };
    let outcome = focus_outcome(activation, readback);
    let raise = (outcome == FocusOutcome::Focused && other_window).then_some(target.pane);
    FocusDone { outcome, raise }
}

/// What the Spell's stop left, read back now: read-only and bounded. The one pane listing
/// answers each pane's standing and — Q23's "observed focus" — whether it is its tab's active
/// pane; nothing is activated.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per leftover kind, each reading its own thing back"
)]
fn observe_survivors(survivors: &[LeftoverKind]) -> Observation {
    let probe = WorktreeProbe::for_process();
    let at = agentlemancer_core::tick_schedule::ElapsedMillis::new(0);
    let mut worktrees: BTreeMap<PathBuf, Result<Vec<PathBuf>, String>> = BTreeMap::new();
    let mut refs: BTreeMap<PathBuf, Result<BTreeSet<String>, String>> = BTreeMap::new();
    let mut panes: Option<Result<Vec<PaneObservation>, String>> = None;
    let mut found = Vec::new();
    let mut focus = Vec::new();
    for what in survivors {
        let (standing, what) = match what {
            LeftoverKind::Worktree {
                path, repository, ..
            }
            | LeftoverKind::Folder { path, repository } => {
                let listed = worktrees.entry(repository.clone()).or_insert_with(|| {
                    probe
                        .list_worktrees(repository, at)
                        .map(|entries| entries.into_iter().map(|entry| entry.path).collect())
                        .map_err(|failure| failure.found)
                });
                match listed {
                    Err(why) => (Standing::Unobserved { why: why.clone() }, what.clone()),
                    Ok(paths) => {
                        let canonical = std::fs::canonicalize(path).ok();
                        let is_listed = paths
                            .iter()
                            .any(|listed| listed == path || Some(listed) == canonical.as_ref());
                        if is_listed {
                            (Standing::Held, what.clone())
                        } else {
                            match std::fs::symlink_metadata(path) {
                                Ok(_) => (
                                    Standing::Held,
                                    LeftoverKind::Folder {
                                        path: path.clone(),
                                        repository: repository.clone(),
                                    },
                                ),
                                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                                    (Standing::Gone, what.clone())
                                }
                                Err(error) => (
                                    Standing::Unobserved {
                                        why: error.to_string(),
                                    },
                                    what.clone(),
                                ),
                            }
                        }
                    }
                }
            }
            LeftoverKind::Branch { name, repository } => {
                let rows = refs.entry(repository.clone()).or_insert_with(|| {
                    probe
                        .ref_rows(repository, at)
                        .map(|rows| {
                            rows.into_iter()
                                .map(|row| row.refname.as_str().to_owned())
                                .collect()
                        })
                        .map_err(|failure| failure.found)
                });
                match rows {
                    Err(why) => (Standing::Unobserved { why: why.clone() }, what.clone()),
                    Ok(names) if names.contains(&format!("refs/heads/{name}")) => {
                        (Standing::Held, what.clone())
                    }
                    Ok(_) => (Standing::Gone, what.clone()),
                }
            }
            LeftoverKind::Pane { pane, .. } | LeftoverKind::HostedPane { pane, .. } => {
                let listing = panes.get_or_insert_with(|| {
                    crate::wezterm_mux()
                        .list_panes()
                        .map_err(|error| error.to_string())
                });
                match listing {
                    Err(why) => {
                        focus.push((*pane, PaneFocus::Unknown(why.clone())));
                        (Standing::Unobserved { why: why.clone() }, what.clone())
                    }
                    Ok(listed) => {
                        if let Some(seen) = listed.iter().find(|seen| seen.pane == *pane) {
                            focus.push((
                                *pane,
                                if seen.is_active {
                                    PaneFocus::Active
                                } else {
                                    PaneFocus::Inactive
                                },
                            ));
                            (Standing::Held, what.clone())
                        } else {
                            focus.push((*pane, PaneFocus::NotListed));
                            (Standing::Gone, what.clone())
                        }
                    }
                }
            }
            LeftoverKind::Unknown { .. } => (Standing::Reported, what.clone()),
        };
        found.push(Leftover { what, standing });
    }
    (found, focus)
}

/// Ports for the shell-level tests of the Spell owner (`run.rs`): git accepts every name, a `run`
/// start always refuses, and a `worktree add` waits for the test's gate before it exits 0.
#[cfg(test)]
pub(crate) mod shell_ports {
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    use agentlemancer_core::worktree_create::{GitRun, WorktreeCreation};

    use super::*;

    struct AcceptingGit;

    impl Git for AcceptingGit {
        fn main_checkout(&self, repo: &Path) -> Result<PathBuf, String> {
            Ok(repo.to_path_buf())
        }

        fn branch(
            &self,
            _root: &Path,
            _name: &str,
        ) -> agentlemancer_core::spell::check::BranchAnswer {
            agentlemancer_core::spell::check::BranchAnswer::Valid
        }
    }

    struct RefusingStart;

    impl RunStarter for RefusingStart {
        fn start(
            &self,
            _request: RunStepSpawn,
            _cancel: &CancelRequest,
        ) -> Result<SpawnedSpell, RunStepRefusal> {
            Err(RunStepRefusal::ResultFile("no space left".to_owned()))
        }
    }

    /// What the gated creator answers once its gate opens.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum CreatorAnswer {
        /// `git worktree add` exits 0.
        Clean,
        /// `git worktree add` exits 1.
        Failed,
        /// The cancel request stopped git.
        Stopped,
        /// The creator's thread dies without an answer.
        Lost,
    }

    struct GatedCreator(Mutex<Receiver<()>>, CreatorAnswer);

    impl WorktreeCreator for GatedCreator {
        fn create(
            &self,
            _creation: &WorktreeCreation,
        ) -> Result<GitRun, agentlemancer_core::ports::WorktreeCreateError> {
            if let Ok(gate) = self.0.lock() {
                let _ = gate.recv_timeout(Duration::from_secs(30));
            }
            let status = match self.1 {
                CreatorAnswer::Clean => 0,
                CreatorAnswer::Failed => 1,
                CreatorAnswer::Stopped => {
                    return Err(agentlemancer_core::ports::WorktreeCreateError::Stopped {
                        argv: Vec::new(),
                    });
                }
                CreatorAnswer::Lost => panic!("a lost creation thread (this test's own panic)"),
            };
            Ok(GitRun {
                status: Some(status),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }

    impl FileEngine {
        /// An engine whose creation waits for `gate` (dropping or sending releases it), answering
        /// `answer` once released.
        pub(crate) fn gated_answering_for_test(gate: Receiver<()>, answer: CreatorAnswer) -> Self {
            Self::with_ports(
                Arc::new(AcceptingGit),
                Arc::new(RefusingStart),
                Arc::new(GatedCreator(Mutex::new(gate), answer)),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    use agentlemancer_core::spell::cast::{ProjectKind, SpellProject};
    use agentlemancer_core::worktree_create::{GitRun, WorktreeCreation};

    /// Git that never refuses a name and resolves no repository, optionally holding every answer.
    struct QuietGit {
        gate: Option<Mutex<mpsc::Receiver<()>>>,
    }

    impl Git for QuietGit {
        fn main_checkout(&self, repo: &Path) -> Result<PathBuf, String> {
            if let Some(gate) = &self.gate
                && let Ok(gate) = gate.lock()
            {
                let _ = gate.recv_timeout(Duration::from_secs(10));
            }
            Ok(repo.to_path_buf())
        }

        fn branch(
            &self,
            _root: &Path,
            _name: &str,
        ) -> agentlemancer_core::spell::check::BranchAnswer {
            agentlemancer_core::spell::check::BranchAnswer::Valid
        }
    }

    /// A starter that refuses every `run`, as a full disk would.
    struct Refusing;

    impl RunStarter for Refusing {
        fn start(
            &self,
            _request: RunStepSpawn,
            _cancel: &CancelRequest,
        ) -> Result<SpawnedSpell, RunStepRefusal> {
            Err(RunStepRefusal::ResultFile("no space left".to_owned()))
        }
    }

    /// A creator whose `git worktree add` always exits 0.
    struct CleanCreator;

    impl WorktreeCreator for CleanCreator {
        fn create(
            &self,
            _creation: &WorktreeCreation,
        ) -> Result<GitRun, agentlemancer_core::ports::WorktreeCreateError> {
            Ok(GitRun {
                status: Some(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }

    struct Rig {
        engine: FileEngine,
        history: SpellHistory,
        ui: UiState,
        tx: Sender<Wake>,
        rx: mpsc::Receiver<Wake>,
        services: SpellServices,
        effects: Vec<ShellEffect>,
        dir: tempfile::TempDir,
    }

    impl Rig {
        fn new(git: QuietGit, starter: Arc<dyn RunStarter>) -> Self {
            Self::with_creator(git, starter, Arc::new(CleanCreator))
        }

        fn with_creator(
            git: QuietGit,
            starter: Arc<dyn RunStarter>,
            creator: Arc<dyn WorktreeCreator>,
        ) -> Self {
            let (tx, rx) = mpsc::channel();
            let dir = match tempfile::TempDir::new() {
                Ok(dir) => dir,
                Err(error) => panic!("a temp dir: {error}"),
            };
            Self {
                engine: FileEngine::with_ports(Arc::new(git), starter, creator),
                history: SpellHistory::new(),
                ui: UiState::new(),
                tx,
                rx,
                services: SpellServices {
                    template: agentlemancer_core::worktree_path::PathTemplate::default_template(),
                    hide: crate::hide::HideSet::empty(),
                    events_root: dir.path().join("events"),
                    programs: crate::config::HarnessesConfig::default(),
                },
                effects: Vec::new(),
                dir,
            }
        }

        fn spell(&self, body: &str) -> SpellId {
            let path = self.dir.path().join("x.toml");
            assert!(std::fs::write(&path, body).is_ok());
            SpellId::new(path)
        }

        fn context(&self) -> CastContext {
            CastContext {
                project: Some(SpellProject {
                    title: "proj".to_owned(),
                    kind: ProjectKind::Repository {
                        main: self.dir.path().to_path_buf(),
                    },
                    worktree: None,
                }),
                legacy: agentlemancer_core::spell::SpellContext::default(),
                inherited: sealed_environment(self.dir.path()),
                spells_dir: self.dir.path().to_path_buf(),
            }
        }

        fn begin(&mut self, spell: &SpellId) {
            let env = SpellEnv {
                raise: None,
                words: Words::Necromancer,
                wake: &self.tx,
                services: &self.services,
                busy: None,
            };
            let context = self.context();
            self.engine.begin(
                &mut self.history,
                &mut self.ui,
                &CastTarget::Row(spell.clone()),
                context,
                None,
                &env,
            );
        }

        /// Delivers worker answers until `done` holds.
        fn pump(&mut self, done: impl Fn(&Self) -> bool) {
            while !done(self) {
                let Ok(Wake::Spell(wake)) = self.rx.recv_timeout(Duration::from_secs(20)) else {
                    panic!("a worker answered in time")
                };
                let env = SpellEnv {
                    raise: None,
                    words: Words::Necromancer,
                    wake: &self.tx,
                    services: &self.services,
                    busy: None,
                };
                let effects = &mut self.effects;
                self.engine.on_wake(
                    &mut self.history,
                    &mut self.ui,
                    *wake,
                    &env,
                    &mut |effect| effects.push(effect),
                );
            }
        }
    }

    use agentlemancer_core::lexicon::Words;

    #[test]
    fn a_failed_spawns_unplaced_arrival_is_unknown_never_an_owned_pane() {
        let found = crate::summon::Appeared {
            inside: vec![PaneId::new(2)],
            unplaced: vec![PaneId::new(3)],
        };
        let made = failed_spawn_leftovers(Ok(found), Path::new("/w/x"), |pane| {
            LeftoverKind::HostedPane {
                pane,
                folder: PathBuf::from("/w/x"),
            }
        });
        assert_eq!(made.len(), 2);
        assert!(matches!(
            &made[0],
            LeftoverKind::HostedPane { pane, .. } if *pane == PaneId::new(2)
        ));
        let LeftoverKind::Unknown { what, why, check } = &made[1] else {
            panic!("an unplaced arrival is unknown")
        };
        assert!(what.contains("pane 3"), "{what}");
        assert!(why.contains("unknown or not /w/x"), "{why}");
        assert!(check.contains("pane 3"), "{check}");
    }

    #[test]
    fn a_step_refused_before_its_effect_keeps_the_previous_account_and_frees_the_slot() {
        let mut rig = Rig::new(QuietGit { gate: None }, Arc::new(Refusing));
        let spell = rig.spell(
            "version = 1\nname = \"Refused\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\n",
        );
        rig.begin(&spell);
        assert!(
            rig.history.running().is_some(),
            "reserved from the first key"
        );
        rig.pump(|rig| !rig.engine.active_for_test());
        assert!(rig.history.running().is_none(), "the slot is free");
        assert!(
            rig.history.steps().is_none(),
            "nothing was attempted: no account was made"
        );
        assert!(rig.history.transcript().is_none());
        let flashed = rig.ui.flash().map(|flash| flash.text.full.clone());
        assert_eq!(
            flashed.as_deref(),
            Some(
                "Spell 'Refused' did not start: step 1/1 (run) was refused — could not create its result file: no space left"
            )
        );
    }

    #[test]
    fn a_cancelled_check_holds_the_slot_until_its_own_answer_has_been_consumed() {
        let (hold, gate) = mpsc::channel();
        let mut rig = Rig::new(
            QuietGit {
                gate: Some(Mutex::new(gate)),
            },
            Arc::new(Refusing),
        );
        let spell = rig.spell(&format!(
            "version = 1\nname = \"Held\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"b\"\n",
            rig.dir.path().display()
        ));
        rig.begin(&spell);
        let env_words = Words::Necromancer;
        let env = SpellEnv {
            raise: None,
            words: env_words,
            wake: &rig.tx,
            services: &rig.services,
            busy: None,
        };
        rig.engine.cancel_cast(&mut rig.history, &mut rig.ui, &env);
        assert_eq!(rig.engine.cancelling(), Some("x.toml"));
        assert!(rig.history.running().is_some(), "the slot stays held");
        rig.begin(&spell);
        let said = rig.ui.flash().map(|flash| flash.text.full.clone());
        assert_eq!(
            said.as_deref(),
            Some("Spell 'x.toml' is still being checked — try again in a moment")
        );
        assert!(hold.send(()).is_ok(), "the held git call is released");
        rig.pump(|rig| !rig.engine.active_for_test());
        assert!(rig.history.running().is_none(), "freed only by the answer");
        assert_eq!(rig.engine.cancelling(), None);
    }

    #[test]
    fn a_creation_that_wrote_asks_the_shell_to_invalidate_before_the_next_step_starts() {
        if crate::isolated_test::isolated(
            module_path!(),
            "a_creation_that_wrote_asks_the_shell_to_invalidate_before_the_next_step_starts",
        )
        .is_none()
        {
            return;
        }
        let Ok(repo_dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        init_repo(repo_dir.path());
        let mut rig = Rig::new(QuietGit { gate: None }, Arc::new(Refusing));
        let spell = rig.spell(&format!(
            "version = 1\nname = \"Made\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"fresh\"\n",
            repo_dir.path().display()
        ));
        rig.begin(&spell);
        rig.pump(|rig| !rig.engine.active_for_test());
        assert_eq!(
            rig.effects,
            [ShellEffect::CreationWritten],
            "invalidated once"
        );
        let record = rig
            .history
            .steps()
            .map(agentlemancer_core::spell::steps::StepsRecord::summary_lines);
        assert_eq!(record, Some(vec!["ran: 1 worktree.add".to_owned()]));
        assert!(rig.history.running().is_none());
    }

    /// The cast's frozen environment in these tests: fixture-owned roots, a fixed `PATH`.
    fn sealed_environment(home: &Path) -> BTreeMap<OsString, OsString> {
        [
            ("HOME", home.as_os_str().to_owned()),
            ("PATH", OsString::from("/usr/bin:/bin")),
            ("XDG_CONFIG_HOME", home.join("c").into_os_string()),
            ("XDG_DATA_HOME", home.join("d").into_os_string()),
            ("XDG_STATE_HOME", home.join("s").into_os_string()),
            ("XDG_CACHE_HOME", home.join("k").into_os_string()),
            ("PI_CODING_AGENT_DIR", home.join("o").into_os_string()),
        ]
        .into_iter()
        .map(|(name, value)| (OsString::from(name), value))
        .collect()
    }

    /// A repository with one commit, made by a git that sees only fixture-owned roots.
    fn init_repo(path: &Path) {
        let roots = path.join(".fixture-roots");
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .args(args)
                .current_dir(path)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &roots)
                .env("XDG_CONFIG_HOME", roots.join("config"))
                .env("XDG_DATA_HOME", roots.join("data"))
                .env("XDG_STATE_HOME", roots.join("state"))
                .env("XDG_CACHE_HOME", roots.join("cache"))
                .env("PI_CODING_AGENT_DIR", roots.join("omp"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_SYSTEM", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output();
            assert!(
                output.is_ok_and(|output| output.status.success()),
                "git {args:?}"
            );
        };
        git(&["init", "--quiet", "-b", "main", "."]);
        git(&["commit", "--quiet", "--allow-empty", "-m", "base"]);
    }

    /// A `run` start whose answer the test holds: it announces its `CancelRequest`, waits for the
    /// gate, then spawns a real supervised child — honouring the request or ignoring it.
    struct HeldStart {
        entered: Mutex<mpsc::Sender<CancelRequest>>,
        gate: Mutex<mpsc::Receiver<()>>,
        honour_cancel: bool,
        /// A file the spawned child writes: the start answers only once it exists.
        child_ready: Option<PathBuf>,
    }

    impl RunStarter for HeldStart {
        fn start(
            &self,
            request: RunStepSpawn,
            cancel: &CancelRequest,
        ) -> Result<SpawnedSpell, RunStepRefusal> {
            if let Ok(entered) = self.entered.lock() {
                let _ = entered.send(cancel.clone());
            }
            if let Ok(gate) = self.gate.lock() {
                let _ = gate.recv_timeout(Duration::from_secs(20));
            }
            let fresh = CancelRequest::new();
            let spawned = spawn_run_step(
                request,
                &mut Urandom,
                if self.honour_cancel { cancel } else { &fresh },
            );
            if let (Ok(_), Some(ready)) = (&spawned, &self.child_ready) {
                let deadline = std::time::Instant::now() + Duration::from_secs(20);
                while !std::fs::read_to_string(ready).is_ok_and(|text| text.ends_with('\n'))
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            spawned
        }
    }

    /// A start worker that dies without answering.
    struct DyingStart;

    impl RunStarter for DyingStart {
        fn start(
            &self,
            _request: RunStepSpawn,
            _cancel: &CancelRequest,
        ) -> Result<SpawnedSpell, RunStepRefusal> {
            panic!("a lost start worker (this test's own panic)")
        }
    }

    /// A creator whose `git worktree add` waits for the test, then exits 0.
    struct HeldCreator(Mutex<mpsc::Receiver<()>>);

    impl WorktreeCreator for HeldCreator {
        fn create(
            &self,
            creation: &WorktreeCreation,
        ) -> Result<GitRun, agentlemancer_core::ports::WorktreeCreateError> {
            if let Ok(gate) = self.0.lock() {
                let _ = gate.recv_timeout(Duration::from_secs(20));
            }
            CleanCreator.create(creation)
        }
    }

    /// A creation worker that dies without answering.
    struct DyingCreator;

    impl WorktreeCreator for DyingCreator {
        fn create(
            &self,
            _creation: &WorktreeCreation,
        ) -> Result<GitRun, agentlemancer_core::ports::WorktreeCreateError> {
            panic!("a lost creation worker (this test's own panic)")
        }
    }

    impl Rig {
        fn step_state(&self) -> &'static str {
            match self.engine.cast.as_ref().map(|cast| &cast.stage) {
                Some(Stage::Running {
                    step: StepSlot::RunStarting { .. },
                    ..
                }) => "starting",
                Some(Stage::Running {
                    step: StepSlot::Run { .. },
                    ..
                }) => "running",
                Some(Stage::Running {
                    step: StepSlot::Thread { .. },
                    ..
                }) => "thread",
                Some(Stage::Running { .. }) => "between",
                Some(_) => "before",
                None => "none",
            }
        }

        fn deliver(&mut self, wake: SpellWake) {
            let env = SpellEnv {
                raise: None,
                words: Words::Necromancer,
                wake: &self.tx,
                services: &self.services,
                busy: None,
            };
            let effects = &mut self.effects;
            self.engine
                .on_wake(&mut self.history, &mut self.ui, wake, &env, &mut |effect| {
                    effects.push(effect);
                });
        }

        /// Polls the run child and delivers every worker answer until no cast holds the engine.
        fn settle(&mut self) {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while self.engine.active_for_test() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the cast settled in time"
                );
                let env = SpellEnv {
                    raise: None,
                    words: Words::Necromancer,
                    wake: &self.tx,
                    services: &self.services,
                    busy: None,
                };
                self.engine.poll(&mut self.history, &mut self.ui, &env);
                while let Ok(Wake::Spell(wake)) = self.rx.try_recv() {
                    self.deliver(*wake);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    const SLEEPING_RUN: &str = "version = 1\nname = \"Held\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"exec /bin/sleep 60\"\n";

    type HeldStartRig = (
        Arc<HeldStart>,
        mpsc::Receiver<CancelRequest>,
        mpsc::Sender<()>,
    );

    fn held_start(honour_cancel: bool) -> HeldStartRig {
        let (entered, seen) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        (
            Arc::new(HeldStart {
                entered: Mutex::new(entered),
                gate: Mutex::new(gate),
                honour_cancel,
                child_ready: None,
            }),
            seen,
            release,
        )
    }

    #[test]
    fn esc_during_a_held_start_sets_its_cancel_and_a_child_handed_over_late_is_cancelled() {
        let (starter, seen, release) = held_start(false);
        let mut rig = Rig::new(QuietGit { gate: None }, starter);
        let spell = rig.spell(SLEEPING_RUN);
        rig.begin(&spell);
        rig.pump(|rig| rig.step_state() == "starting");
        let Ok(cancel) = seen.recv_timeout(Duration::from_secs(20)) else {
            panic!("the start worker was entered")
        };
        assert!(!cancel.is_requested());
        rig.engine.cancel_running();
        assert!(cancel.is_requested(), "esc sets the held start's request");
        assert!(release.send(()).is_ok());
        // The worker ignores the request and hands over a live child: the engine cancels it, or
        // this settles only after the child's own sixty seconds.
        rig.settle();
        let summary = rig
            .history
            .steps()
            .map(agentlemancer_core::spell::steps::StepsRecord::summary_lines)
            .unwrap_or_default();
        assert!(
            summary
                .first()
                .is_some_and(|line| line.starts_with("stopped:")),
            "{summary:?}"
        );
        assert!(rig.history.running().is_none());
    }

    #[test]
    fn a_start_that_answers_stopped_settles_stopped_and_no_later_step_runs() {
        let (starter, seen, release) = held_start(true);
        let mut rig = Rig::new(QuietGit { gate: None }, starter);
        let spell = rig.spell(
            "version = 1\nname = \"Two\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"exec /bin/sleep 60\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"exec /usr/bin/touch later\"\n",
        );
        rig.begin(&spell);
        rig.pump(|rig| rig.step_state() == "starting");
        assert!(seen.recv_timeout(Duration::from_secs(20)).is_ok());
        rig.engine.cancel_running();
        assert!(release.send(()).is_ok());
        rig.settle();
        assert!(rig.history.running().is_none());
        assert!(
            rig.history.steps().is_none(),
            "stopped before its effect: the previous account stands"
        );
        assert!(!rig.dir.path().join("later").exists(), "no later Step ran");
    }

    fn wait_for_pid(file: &Path) -> u32 {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(pid) = std::fs::read_to_string(file)
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
            {
                return pid;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the child wrote its pid"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn wait_until_gone(pid: u32) {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while Path::new(&format!("/proc/{pid}")).exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the stray child was ended"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_stale_run_started_has_its_child_cancelled_and_changes_nothing() {
        let (starter, seen, release) = held_start(true);
        let mut rig = Rig::new(QuietGit { gate: None }, starter);
        let spell = rig.spell(SLEEPING_RUN);
        rig.begin(&spell);
        rig.pump(|rig| rig.step_state() == "starting");
        assert!(seen.recv_timeout(Duration::from_secs(20)).is_ok());
        let Some(generation) = rig.engine.cast.as_ref().map(|cast| cast.generation) else {
            panic!("a cast holds the engine")
        };
        for (stale_generation, stale_index, name) in [
            (generation + 1, StepIndex::new(1), "older"),
            (generation, StepIndex::new(2), "other-index"),
        ] {
            let pid_file = rig.dir.path().join(name);
            let request = RunStepSpawn {
                command: format!("echo $$ > {}; exec /bin/sleep 60", pid_file.display()),
                cwd: rig.dir.path().to_path_buf(),
                environment: agentlemancer_core::spell::steps::StepEnvironment {
                    remove: Vec::new(),
                    remove_prefixes: Vec::new(),
                    set: Vec::new(),
                },
                outputs: Vec::new(),
                name: SpellName::from_authored("stray"),
                inherited: sealed_environment(rig.dir.path()),
                generation: 99,
            };
            let Ok(child) = spawn_run_step(request, &mut Urandom, &CancelRequest::new()) else {
                panic!("a stray child")
            };
            let pid = wait_for_pid(&pid_file);
            rig.deliver(SpellWake::RunStarted {
                generation: stale_generation,
                index: stale_index,
                result: Handoff::new(Ok(child)),
            });
            wait_until_gone(pid);
            assert_eq!(
                rig.step_state(),
                "starting",
                "{name}: the cast is unchanged"
            );
        }
        rig.engine.cancel_running();
        assert!(release.send(()).is_ok());
        rig.settle();
    }

    #[test]
    fn ctrl_c_during_a_held_start_joins_the_worker_and_ends_the_child_it_handed_over_late() {
        let (entered, seen) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let Ok(dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        let pid_file = dir.path().join("late-child");
        // The start ignores the request and, once released, hands a live child over only after it
        // has written its pid: the child exists when the hand-over reaches the engine.
        let starter = Arc::new(HeldStart {
            entered: Mutex::new(entered),
            gate: Mutex::new(gate),
            honour_cancel: false,
            child_ready: Some(pid_file.clone()),
        });
        let mut rig = Rig::new(QuietGit { gate: None }, starter);
        let spell = rig.spell(&format!(
            "version = 1\nname = \"Late\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"echo $$ > {}; exec /bin/sleep 60\"\n",
            pid_file.display()
        ));
        rig.begin(&spell);
        rig.pump(|rig| rig.step_state() == "starting");
        let Ok(cancel) = seen.recv_timeout(Duration::from_secs(20)) else {
            panic!("the start worker was entered")
        };
        assert!(
            !cancel.is_requested(),
            "the start is still held when the quit begins"
        );
        // The start is released only once shutdown's request has been observed from outside, so
        // `shutdown()` is what holds the engine while the worker is still in flight.
        let observer = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while !cancel.is_requested() {
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::yield_now();
            }
            release.send(()).is_ok()
        });
        rig.engine.shutdown();
        assert!(
            observer.join().unwrap_or(false),
            "shutdown requested the stop while the start was held, then the start was released"
        );
        assert!(
            !rig.engine.active_for_test(),
            "the cast no longer holds the engine"
        );
        // The late child was handed over and shut down by `shutdown()` itself, not left to sleep.
        wait_until_gone(wait_for_pid(&pid_file));
    }

    #[test]
    fn a_start_worker_that_ends_without_an_answer_frees_the_reservation() {
        let mut rig = Rig::new(QuietGit { gate: None }, Arc::new(DyingStart));
        let spell = rig.spell(
            "version = 1\nname = \"Lost\"\n\n[[steps]]\nkind = \"run\"\ncommand = \"true\"\n",
        );
        rig.begin(&spell);
        rig.pump(|rig| !rig.engine.active_for_test());
        assert!(rig.history.running().is_none(), "the slot is free");
        assert!(rig.history.steps().is_none(), "no effect was attempted");
    }

    fn creation_spell(rig: &Rig, repo: &Path) -> SpellId {
        rig.spell(&format!(
            "version = 1\nname = \"Made\"\n\n[[steps]]\nkind = \"worktree.add\"\nrepo = \"{}\"\nname = \"held-name\"\n",
            repo.display()
        ))
    }

    #[test]
    fn the_creation_exclusion_is_held_until_the_thread_has_settled_and_is_then_lifted() {
        if crate::isolated_test::isolated(
            module_path!(),
            "the_creation_exclusion_is_held_until_the_thread_has_settled_and_is_then_lifted",
        )
        .is_none()
        {
            return;
        }
        let Ok(repo_dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        init_repo(repo_dir.path());
        let (release, gate) = mpsc::channel();
        let mut rig = Rig::with_creator(
            QuietGit { gate: None },
            Arc::new(Refusing),
            Arc::new(HeldCreator(Mutex::new(gate))),
        );
        let spell = creation_spell(&rig, repo_dir.path());
        rig.begin(&spell);
        rig.pump(|rig| rig.step_state() == "thread");
        assert_eq!(rig.engine.creating(), Some("held-name"));
        assert!(rig.history.running().is_some());
        assert!(
            rig.effects.is_empty(),
            "no write is accounted before it settled"
        );
        assert!(release.send(()).is_ok());
        rig.pump(|rig| !rig.engine.active_for_test());
        assert_eq!(rig.engine.creating(), None, "settled: the exclusion lifts");
        assert_eq!(rig.effects, [ShellEffect::CreationWritten]);
        assert!(rig.history.running().is_none());
    }

    #[test]
    fn a_creation_worker_that_ends_without_an_answer_settles_unknown_and_lifts_the_exclusion() {
        if crate::isolated_test::isolated(
            module_path!(),
            "a_creation_worker_that_ends_without_an_answer_settles_unknown_and_lifts_the_exclusion",
        )
        .is_none()
        {
            return;
        }
        let Ok(repo_dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        init_repo(repo_dir.path());
        let mut rig = Rig::with_creator(
            QuietGit { gate: None },
            Arc::new(Refusing),
            Arc::new(DyingCreator),
        );
        let spell = creation_spell(&rig, repo_dir.path());
        rig.begin(&spell);
        rig.pump(|rig| !rig.engine.active_for_test());
        assert_eq!(rig.engine.creating(), None);
        assert_eq!(
            rig.effects,
            [ShellEffect::CreationWritten],
            "a lost creation's possible write is accounted for"
        );
        let summary = rig
            .history
            .steps()
            .map(agentlemancer_core::spell::steps::StepsRecord::summary_lines)
            .unwrap_or_default();
        assert!(
            summary
                .first()
                .is_some_and(|line| line.starts_with("unknown:")),
            "{summary:?}"
        );
        assert!(
            !summary.iter().any(|line| line == "left behind: nothing"),
            "a lost creation may have written: its leftovers are unknown, never none: {summary:?}"
        );
        assert!(
            summary.iter().any(|line| line.starts_with(
                "left behind: whether the lost creation made a worktree, a folder or a branch is unknown"
            ) && line.contains("check `git worktree list`")),
            "{summary:?}"
        );
        assert!(rig.history.running().is_none());
    }

    #[test]
    fn a_summon_stopped_before_its_effect_attempts_nothing_and_says_stopped() {
        let cancel = CancelRequest::new();
        cancel.request();
        let Ok(dir) = tempfile::TempDir::new() else {
            panic!("a temp dir")
        };
        let done = summon_step(
            &SummonStart {
                harness: HarnessKind::Omp,
                folder: dir.path().to_path_buf(),
                layout: None,
                title: TitleStart::None,
                prompt: None,
            },
            &SpellServices::inert(),
            Words::Necromancer,
            &cancel,
            &mut || panic!("no effect may be announced"),
        );
        assert!(matches!(done.report, StepReport::Stopped { .. }));
        assert_eq!(done.write, WriteKind::None);
    }

    #[test]
    fn a_summon_folder_that_cannot_be_read_says_why_and_is_not_called_missing() {
        let folder = Path::new("/w/x");
        let denied: std::io::Result<std::fs::Metadata> = Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Permission denied (os error 13)",
        ));
        let said = folder_refusal(folder, &denied).unwrap_or_default();
        assert!(said.contains("could not be read"), "{said}");
        assert!(said.contains("Permission denied"), "{said}");
        assert!(!said.contains("is not a folder"), "{said}");
        let gone: std::io::Result<std::fs::Metadata> =
            Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(folder_refusal(folder, &gone).is_some_and(|said| said.contains("is not a folder")));
        let here = std::fs::metadata(std::env::temp_dir());
        assert_eq!(folder_refusal(folder, &here), None);
    }
}
