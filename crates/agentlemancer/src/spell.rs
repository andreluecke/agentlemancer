//! Imperative composition root for discovery, UI actions, and the background Spell process.
//!
//! Policy and bounded transformations stay in core; filesystem/process mechanics stay in system;
//! this module owns the one-at-a-time lifecycle and supplies observations to the existing tick.

use std::path::PathBuf;

use agentlemancer_core::lexicon::Words;
use agentlemancer_core::spell::{
    CommittedSpell, SpellContext, SpellName, SpellOutcome, Transcript, complete_outcome,
    environment,
};
pub(crate) struct SpellRuns {
    history: agentlemancer_core::spell::SpellHistory,
    running: Option<RunningRun>,
    /// The Spell file's cast (ADR-0057): the same one-at-a-time slot, held through `history`.
    files: crate::spell_steps::FileEngine,
    /// The visible catalog's refresh scheduling (ADR-0058): one scan in flight, off the tick.
    catalog: crate::spell_catalog::CatalogRefresh,
    /// The executable's repository ask in flight: at most one, never detached (`ADR-0058`, D-22).
    repo: Option<crate::spell_repo::RepoAsk>,
    /// The latest request made while `repo` was live; started when it retires.
    repo_queued: Option<crate::spell_repo::RepoRequest>,
    /// The last repository ask's id.
    repo_asks: u64,
}

/// Facts frozen by the shell at the instant `S` opens the Spellbook.
pub(crate) struct SpellbookOpening {
    pub(crate) context: SpellContext,
    /// Frozen result of `agentlemancer_ui::summon_folder_for_selection`; never independently derived.
    pub(crate) summon_folder: Option<PathBuf>,
    /// The selected row's project as `n` reads it, from the gathered world (a Spell file's context).
    pub(crate) project: Option<agentlemancer_core::spell::cast::SpellProject>,
}

struct RunningRun {
    committed: CommittedSpell,
    process: agentlemancer_system::spell::RunningSpell,
}

impl SpellRuns {
    /// Whether a Spell file's cast holds the engine (tests).
    #[cfg(test)]
    pub(crate) fn active_for_test(&self) -> bool {
        self.files.active_for_test()
    }

    /// Spell runs over a test's own file engine.
    #[cfg(test)]
    pub(crate) fn with_files(files: crate::spell_steps::FileEngine) -> Self {
        Self {
            history: agentlemancer_core::spell::SpellHistory::new(),
            running: None,
            files,
            catalog: crate::spell_catalog::CatalogRefresh::new(),
            repo: None,
            repo_queued: None,
            repo_asks: 0,
        }
    }

    pub(crate) fn new() -> Self {
        Self {
            history: agentlemancer_core::spell::SpellHistory::new(),
            running: None,
            files: crate::spell_steps::FileEngine::new(),
            catalog: crate::spell_catalog::CatalogRefresh::new(),
            repo: None,
            repo_queued: None,
            repo_asks: 0,
        }
    }

    /// The tick's and every key's call: starts the visible catalog's scan when one is wanted — the first,
    /// a surface that just opened (`S` or `?`), the Spell bar becoming drawable, or the 2 000 ms cadence
    /// while a surface wants the catalog — never while another is in flight, and never on the UI thread's
    /// own time.
    pub(crate) fn catalog_pump(
        &mut self,
        demand: agentlemancer_core::spell::catalog::CatalogDemand,
        now: agentlemancer_core::tick_schedule::ElapsedMillis,
        spells_dir: &std::path::Path,
        words: Words,
        wake: &std::sync::mpsc::Sender<crate::poll::Wake>,
        installed: &mut dyn FnMut() -> Option<Vec<agentlemancer_ui::BarSlot>>,
    ) {
        let files = &mut self.files;
        self.catalog.pump(
            demand,
            now,
            (spells_dir, words, wake),
            &mut || files.next_catalog_generation(),
            installed,
        );
    }

    /// A scan answered: installed when it is the newest, and the memory learns what it shows bound.
    pub(crate) fn on_catalog_answer(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        answer: &crate::spell_catalog::CatalogAnswer,
    ) {
        self.catalog.answered(answer.generation);
        self.files.install_catalog(ui, &answer.catalog);
    }

    /// A Spellbook opened (`S`, or a digit that must ask an Input from the main screen) for the Card
    /// `card` whose folder is `folder`: requests the executable's repository ask. The request's id goes
    /// into the open Spellbook at once; the ask starts now when none is live, else it is held back —
    /// replacing a request already held, whose Spellbook is gone — and starts when the live one
    /// retires. A live ask is never dropped or joined here (`ADR-0058`, D-22).
    pub(crate) fn request_repo_ask(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        card: &agentlemancer_core::domain::CardId,
        folder: PathBuf,
        probe: agentlemancer_system::repo_probe::RepoProbe,
        wake: &std::sync::mpsc::Sender<crate::poll::Wake>,
    ) {
        self.repo_asks += 1;
        let request = crate::spell_repo::RepoRequest {
            id: self.repo_asks,
            card: card.clone(),
            folder,
            probe,
            wake: wake.clone(),
        };
        ui.set_spellbook_repo_pending(Some(request.id));
        if self.repo.is_some() {
            self.repo_queued = Some(request);
        } else {
            self.start_repo(ui, request);
        }
    }

    /// Starts `request` as the live ask; an ask the OS refuses is recorded `Unknown` at once (D12).
    fn start_repo(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        request: crate::spell_repo::RepoRequest,
    ) {
        let (id, card) = (request.id, request.card.clone());
        match crate::spell_repo::RepoAsk::start(request) {
            Some(ask) => self.repo = Some(ask),
            None => {
                ui.apply_spellbook_repo_answer(
                    id,
                    &card,
                    agentlemancer_core::plan::RepoRoot::Unknown,
                );
            }
        }
    }

    /// Retires the live ask — joined, its answer applied to the Spellbook that asked (any other is
    /// dropped) — and starts the held-back request, if any. A stale answer frees the slot exactly as
    /// an applicable one does, so a queue is never stranded behind it.
    fn retire_repo(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        ask: crate::spell_repo::RepoAsk,
        root: agentlemancer_core::plan::RepoRoot,
    ) {
        let (id, card) = (ask.id, ask.card.clone());
        ask.join();
        ui.apply_spellbook_repo_answer(id, &card, root);
        if let Some(next) = self.repo_queued.take() {
            self.start_repo(ui, next);
        }
    }

    /// The repository ask answered.
    pub(crate) fn on_repo_answer(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        answer: crate::spell_repo::RepoAnswer,
    ) {
        if self.repo.as_ref().is_some_and(|ask| ask.id == answer.ask)
            && let Some(ask) = self.repo.take()
        {
            self.retire_repo(ui, ask, answer.repo_root);
        }
    }

    /// A repository ask whose thread ended without answering is recorded unknown (D12).
    pub(crate) fn poll_repo_ask(&mut self, ui: &mut agentlemancer_ui::UiState) {
        if self
            .repo
            .as_ref()
            .is_some_and(crate::spell_repo::RepoAsk::is_lost)
            && let Some(ask) = self.repo.take()
        {
            self.retire_repo(ui, ask, agentlemancer_core::plan::RepoRoot::Unknown);
        }
    }

    /// An initiation: `enter` on a Spell file's row or a digit (ADR-0058). From memory alone; the
    /// scan, the check and the binding are the check thread's.
    pub(crate) fn begin(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        target: &crate::spell_steps::CastTarget,
        context: agentlemancer_core::spell::cast::CastContext,
        summon_folder: Option<PathBuf>,
        env: &crate::spell_steps::SpellEnv<'_>,
    ) {
        self.files
            .begin(&mut self.history, ui, target, context, summon_folder, env);
    }

    /// Every Input of a Spell file answered.
    pub(crate) fn answer_file(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        spell: &agentlemancer_core::spell::SpellId,
        answers: Vec<String>,
        env: &crate::spell_steps::SpellEnv<'_>,
    ) {
        self.files
            .answered(&mut self.history, ui, spell, answers, env);
    }

    /// `esc` while a Spell file is being checked or answered.
    pub(crate) fn cancel_file_cast(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        env: &crate::spell_steps::SpellEnv<'_>,
    ) {
        self.files.cancel_cast(&mut self.history, ui, env);
    }

    /// One worker's answer for a Spell file's cast.
    pub(crate) fn on_file_wake(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        wake: crate::spell_steps::SpellWake,
        env: &crate::spell_steps::SpellEnv<'_>,
        effects: &mut dyn FnMut(crate::spell_steps::ShellEffect),
    ) {
        self.files
            .on_wake(&mut self.history, ui, wake, env, effects);
    }

    /// Drains a Spell file's running `run` Step.
    pub(crate) fn poll_file(
        &mut self,
        ui: &mut agentlemancer_ui::UiState,
        env: &crate::spell_steps::SpellEnv<'_>,
    ) {
        self.files.poll(&mut self.history, ui, env);
    }

    /// The name of the worktree a Spell's Step is creating right now.
    pub(crate) fn creating(&self) -> Option<&str> {
        self.files.creating()
    }

    /// The cross-window raise the last Spell wake asked of the bridge, once.
    pub(crate) fn take_asked_raise(&mut self) -> Option<crate::spell_steps::AskedRaise> {
        self.files.take_asked_raise()
    }

    /// FC4: two fresh `list-clients` readings named the pane — the transcript says what the client reports.
    pub(crate) fn note_focus_reported(&mut self, asked: &crate::spell_steps::AskedRaise) {
        crate::spell_steps::FileEngine::note_reported(&mut self.history, asked);
    }

    /// FC4: the deadline passed without them — the transcript says the client did not report the pane focused.
    pub(crate) fn note_focus_unreported(&mut self, asked: &crate::spell_steps::AskedRaise) {
        crate::spell_steps::FileEngine::note_unreported(&mut self.history, asked);
    }

    /// Opens the Spellbook from memory (ADR-0058): the visible catalog, or Summon alone saying it is
    /// reading when no scan has answered yet. No listing, no probe and no file is touched here.
    pub(crate) fn open_spellbook(
        &mut self,
        ui: &agentlemancer_ui::UiState,
        opening: SpellbookOpening,
    ) -> agentlemancer_ui::SpellbookState {
        let mut state = agentlemancer_ui::SpellbookState::from_catalog(
            ui.spell_catalog(),
            opening.context,
            opening.summon_folder,
        );
        state.project = opening.project;
        state.summary = self
            .history
            .steps()
            .map(agentlemancer_core::spell::steps::StepsRecord::summary_lines)
            .unwrap_or_default();
        if let (Some(name), Some(transcript)) = (self.transcript_name(), self.transcript()) {
            state.show_transcript(name, transcript, state.viewport_height);
            state.outcome = self.outcome().cloned();
        }
        state
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per overlay, listed beside the Spellbook's own"
    )]
    pub(crate) fn settle_action(
        &mut self,
        action: agentlemancer_ui::SpellbookAction,
        ui: &mut agentlemancer_ui::UiState,
        words: Words,
    ) {
        let body_height = match ui.overlay() {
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
        };
        match action {
            agentlemancer_ui::SpellbookAction::Ignored
            | agentlemancer_ui::SpellbookAction::Handled
            | agentlemancer_ui::SpellbookAction::Open
            | agentlemancer_ui::SpellbookAction::Close
            | agentlemancer_ui::SpellbookAction::Summon(_)
            | agentlemancer_ui::SpellbookAction::SummonUnavailable
            | agentlemancer_ui::SpellbookAction::Begin { .. }
            | agentlemancer_ui::SpellbookAction::Answered { .. }
            | agentlemancer_ui::SpellbookAction::CancelCast
            | agentlemancer_ui::SpellbookAction::CastKey { .. }
            | agentlemancer_ui::SpellbookAction::DigitFeedback(_)
            | agentlemancer_ui::SpellbookAction::Quit => {}
            agentlemancer_ui::SpellbookAction::Refuse(refusal)
            | agentlemancer_ui::SpellbookAction::RefuseQuit(refusal) => {
                ui.report_spell_refusal(refusal);
            }
            agentlemancer_ui::SpellbookAction::CancelRunning => self.cancel(),
            agentlemancer_ui::SpellbookAction::Cast { spell, input } => {
                let opening = match ui.overlay() {
                    agentlemancer_ui::Overlay::Spellbook(state) => Some((
                        state.context.clone(),
                        state.repo_pending.is_some(),
                        state.rows.iter().find_map(|row| match row {
                            agentlemancer_ui::SpellbookRow::Spell(entry) if entry.id == spell => {
                                Some(entry.clone())
                            }
                            agentlemancer_ui::SpellbookRow::Summon
                            | agentlemancer_ui::SpellbookRow::Spell(_) => None,
                        }),
                    )),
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
                    | agentlemancer_ui::Overlay::PortalPicker { .. } => None,
                };
                let Some((context, repo_pending, Some(entry))) = opening else {
                    return;
                };
                if repo_pending {
                    // The executable's repository is still being read: refused, never run on a guess (N7).
                    ui.flash_key_refusal(
                        &agentlemancer_core::spell::catalog::KeyRefusal::RepositoryPending,
                    );
                    return;
                }
                if let Some(file) = self.files.cancelling() {
                    // A cancelled check still holds the slot: no cast (ADR-0057 R10).
                    ui.flash_cast_words(
                        &agentlemancer_core::spell::cast::CastRefusal::StillChecking(
                            file.to_owned(),
                        )
                        .flash(words),
                    );
                    return;
                }
                let path = match agentlemancer_system::spell::revalidate(&entry, words) {
                    Ok(path) => path,
                    Err(refusal) => {
                        ui.settle_spellbook_cast(
                            agentlemancer_ui::CastSettlement::Refused(refusal),
                            body_height,
                        );
                        return;
                    }
                };
                // The header decides whether a line is wanted: a mismatch is a Spell that
                // changed since the list was drawn, never a cast with or without input.
                let asks = matches!(
                    entry.header,
                    agentlemancer_core::spell::SpellHeader::Input(_)
                );
                if asks != input.is_some() {
                    ui.settle_spellbook_cast(
                        agentlemancer_ui::CastSettlement::Refused(
                            agentlemancer_core::spell::SpellRefusal::ChangedBeforeSpawn {
                                spell: entry.id.clone(),
                                name: entry.name.clone(),
                            },
                        ),
                        body_height,
                    );
                    return;
                }
                let request = agentlemancer_system::spell::CastSpell {
                    path,
                    name: entry.name.clone(),
                    spells_dir: spell
                        .as_path()
                        .parent()
                        .map_or_else(PathBuf::new, PathBuf::from),
                    environment: environment(&context, input.as_ref()),
                    inherited: std::env::vars_os().collect(),
                };
                match agentlemancer_system::spell::launch(
                    &mut self.history,
                    request,
                    &mut agentlemancer_system::spell::Urandom,
                ) {
                    Ok(launched) => {
                        self.running = Some(RunningRun {
                            committed: launched.committed,
                            process: launched.spawned.running,
                        });
                        ui.set_spell_footer(agentlemancer_ui::SpellFooter::Running(
                            entry.name.clone(),
                        ));
                        if let (Some(name), Some(transcript)) =
                            (self.history.transcript_name(), self.history.transcript())
                        {
                            ui.settle_spellbook_cast(
                                agentlemancer_ui::CastSettlement::Spawned { name, transcript },
                                body_height,
                            );
                        }
                    }
                    Err(refusal) => ui.settle_spellbook_cast(
                        agentlemancer_ui::CastSettlement::Refused(refusal),
                        body_height,
                    ),
                }
            }
        }
    }

    /// Gives the running Spell first refusal of bare-sidebar `esc` and `q` only.
    ///
    /// Overlay Escape remains layered in `agentlemancer-ui`, and `ctrl+c` remains the existing
    /// universal [`agentlemancer_ui::KeyOutcome::Quit`] path.
    pub(crate) fn sidebar_action(
        &self,
        key: agentlemancer_ui::KeyEvent,
        overlay: &agentlemancer_ui::Overlay,
    ) -> Option<agentlemancer_ui::SpellbookAction> {
        if !matches!(overlay, agentlemancer_ui::Overlay::None) {
            return None;
        }
        if !key.modifiers.is_empty()
            || !matches!(
                key.code,
                agentlemancer_ui::KeyCode::Esc | agentlemancer_ui::KeyCode::Char('q')
            )
        {
            return None;
        }
        match agentlemancer_ui::handle_spellbook_key(None, key, self.running_name(), 0, 1) {
            agentlemancer_ui::SpellbookAction::Ignored => None,
            action => Some(action),
        }
    }

    pub(crate) fn poll(&mut self, ui: &mut agentlemancer_ui::UiState) {
        let body_height = match ui.overlay() {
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
        };
        let Some(running) = &mut self.running else {
            return;
        };
        let polled = running.process.poll();
        let generation = running.committed.generation();
        if let Some(transcript) = self.history.transcript_for(generation) {
            transcript.record_dropped_lines(generation, polled.dropped_lines);
            for output in polled.lines {
                transcript.push(output.generation, output.line);
            }
        }
        if let Some(terminal) = polled.terminal {
            // The supervisor can publish final reader output immediately before the terminal.
            // Drain once more before dropping the only handle to that queue.
            let final_output = running.process.poll();
            if let Some(transcript) = self.history.transcript_for(generation) {
                transcript.record_dropped_lines(generation, final_output.dropped_lines);
                for output in final_output.lines {
                    transcript.push(output.generation, output.line);
                }
            }
            let Some(running) = self.running.take() else {
                return;
            };
            let name = running.process.name().clone();
            let outcome = complete_outcome(
                terminal.cause,
                terminal.output,
                terminal.stdout_boundary_seen,
                terminal.stderr_boundary_seen,
            );
            self.history.completed(running.committed, outcome.clone());
            ui.set_spell_footer(agentlemancer_ui::SpellFooter::Completed { name, outcome });
        }
        if let (Some(name), Some(transcript)) =
            (self.history.transcript_name(), self.history.transcript())
        {
            ui.refresh_spellbook_transcript(name, transcript, self.history.outcome(), body_height);
        }
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(running) = &self.running {
            running.process.cancel();
        }
        self.files.cancel_running();
    }

    /// Completes cleanup of any running Spell before the shell exits.
    ///
    /// This is intentionally synchronous at process shutdown; ordinary `esc` cancellation and
    /// tick polling remain non-blocking while the sidebar continues to run.
    ///
    /// The repository ask is finished too: a held-back request is dropped, the live ask is asked to
    /// stop before its next ancestor and joined, so the only wait is the one `git` call in flight
    /// (its own runner bounds it) and no probe child outlives the cockpit (`ADR-0058`, D-22).
    pub(crate) fn shutdown(&mut self) {
        self.repo_queued = None;
        if let Some(ask) = self.repo.take() {
            ask.cancel();
            ask.join();
        }
        self.files.shutdown();
        let Some(running) = self.running.take() else {
            return;
        };
        let terminal = running.process.shutdown();
        let outcome = complete_outcome(
            terminal.cause,
            terminal.output,
            terminal.stdout_boundary_seen,
            terminal.stderr_boundary_seen,
        );
        self.history.completed(running.committed, outcome);
    }

    pub(crate) fn running_name(&self) -> Option<&SpellName> {
        self.history.running()
    }

    pub(crate) fn transcript(&self) -> Option<&Transcript> {
        self.history.transcript()
    }

    /// Safe identity paired with [`Self::transcript`] for opening or refreshing transcript mode.
    pub(crate) fn transcript_name(&self) -> Option<&SpellName> {
        self.history.transcript_name()
    }

    pub(crate) fn outcome(&self) -> Option<&SpellOutcome> {
        self.history.outcome()
    }

    /// Re-pins a retained transcript against the viewport the overlay has just been told about.
    ///
    /// [`Self::open_spellbook`] has to build its state *before* the shell can tell the overlay how
    /// tall the sidebar is, so the scroll it computes is against the one-line placeholder viewport
    /// `SpellbookState::from_snapshot` starts with — which pins a completed run's transcript to its
    /// last line alone. Every other path re-supplies the real height (`set_spellbook_frame_height`
    /// ahead of [`Self::settle_action`], and [`Self::poll`] on every tick of a *live* run), but
    /// `poll` returns early once nothing is running, so opening is the one path that has to re-pin
    /// for itself. Call immediately after `UiState::set_spellbook_frame_height`.
    ///
    /// Does nothing when no transcript is retained, or when the open overlay is not the Spellbook.
    pub(crate) fn repin_open_transcript(&self, ui: &mut agentlemancer_ui::UiState) {
        let body_height = match ui.overlay() {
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
            | agentlemancer_ui::Overlay::PortalPicker { .. } => return,
        };
        if let (Some(name), Some(transcript)) = (self.transcript_name(), self.transcript()) {
            ui.refresh_spellbook_transcript(name, transcript, self.outcome(), body_height);
        }
    }
}
