//! `ADR-0057`: the shell around a Spell file's cast. The coordinator and its workers are
//! [`crate::spell_steps`]; this is only what needs `Shell`'s private fields — the frozen context
//! read from the gathered world, the wake channel, the busy exclusions, and the native-write
//! settlement (the repository cache and the action generation) done on the UI thread
//! before the next Step starts. Inline under `run`, like `sweep_shell` and `prune_shell`.

use std::collections::BTreeMap;

use agentlemancer_core::spell::SpellId;
use agentlemancer_core::spell::cast::CastContext;
use agentlemancer_core::spell::catalog::SpellKey;
use agentlemancer_core::tick_schedule::ActionBatch;

use super::{Shell, TickRuntime};
use crate::spell_steps::{Busy, CastTarget, ShellEffect, SpellEnv, SpellWake};

/// A native write's invalidation: the repository cache and the action generation, exactly
/// as the `n` key's creation and an ordinary pane spawn do after theirs.
pub(super) fn apply_effect(runtime: &mut Option<TickRuntime>, effect: &ShellEffect) {
    let Some(runtime) = runtime.as_mut() else {
        return;
    };
    match effect {
        ShellEffect::CreationWritten => {
            runtime
                .repo_cache_invalidator
                .invalidate_after_worktree_remove_attempt();
            runtime
                .schedule
                .finish_action_batch(ActionBatch::WorktreeWritten);
        }
        ShellEffect::PaneSpawned => runtime
            .schedule
            .finish_action_batch(ActionBatch::PaneSpawned),
        // The Spellbook's own repository ask, requested by the shell, not a native write.
        ShellEffect::SpellbookOpened { .. } => {}
    }
}

impl Shell {
    /// What a cast freezes at its initiation, from memory alone (D10): the selected row's project
    /// as `n` reads it and the selected Card's facts, both derived now from the gathered world and
    /// the live selection — not copied from the Spellbook's opening snapshot, which an executable
    /// Spell keeps — the environment snapshot and the spells folder. No git probe runs: the Card's
    /// repository root stays unknown. The Spellbook is open at this instant and an open overlay
    /// changes the list's layout, so the selection is judged as it is on the bare sidebar.
    pub(super) fn spell_cast_context(&self) -> CastContext {
        let mut bare = self.ui.clone();
        bare.close_overlay();
        let view = self.ui_view();
        CastContext {
            project: agentlemancer_ui::spell_project_for_selection(&bare, &view),
            legacy: agentlemancer_core::spell::SpellContext {
                selected: self.selected_spell_card(&bare, &view),
            },
            inherited: std::env::vars_os().collect::<BTreeMap<_, _>>(),
            spells_dir: self.spells_dir.clone(),
        }
    }

    /// An `n` creation or a sweep in flight, which a Spell's `worktree.add` must not overlap.
    fn spell_busy(&self) -> Option<Busy> {
        if self.creation.creations.running() {
            Some(Busy::Creation)
        } else if self.sweep.running_project().is_some() {
            Some(Busy::Sweep)
        } else {
            None
        }
    }

    /// The installed bridge module's focus token, when it answers a focus request, so a Spell's
    /// `summon` Step that landed in another window may ask for it to be raised (`ADR-0036`,
    /// `ADR-0057`).
    fn spell_focus_token(&self) -> Option<agentlemancer_system::bridge::FocusToken> {
        super::bridge_focus_token(self.bridge_module.as_deref())
    }

    /// `enter` on a Spell file's row.
    pub(super) fn begin_spell_file(&mut self, spell: &SpellId) {
        self.begin_spell(&CastTarget::Row(spell.clone()));
    }

    /// An unmodified digit: a Spell initiation by key (ADR-0058).
    pub(super) fn begin_spell_key(&mut self, key: SpellKey) {
        self.begin_spell(&CastTarget::Key(key));
    }

    /// An initiation: the context is frozen from memory alone, the scan and the check are a thread's.
    fn begin_spell(&mut self, target: &CastTarget) {
        let Some(wake) = self.wake.clone() else {
            self.ui
                .flash_cast_words("the cockpit has no wake channel yet — nothing ran");
            return;
        };
        let context = self.spell_cast_context();
        let summon_folder = {
            let mut bare = self.ui.clone();
            bare.close_overlay();
            agentlemancer_ui::summon_folder_for_selection(&bare, &self.ui_view())
        };
        let env = SpellEnv {
            words: self.ui.words(),
            wake: &wake,
            services: &self.spell_services,
            busy: self.spell_busy(),
            raise: None,
        };
        self.spells
            .begin(&mut self.ui, target, context, summon_folder, &env);
    }

    /// A visible-catalog scan answered: installed when the newest.
    pub(super) fn on_spell_catalog(&mut self, answer: &crate::spell_catalog::CatalogAnswer) {
        self.spells.on_catalog_answer(&mut self.ui, answer);
    }

    /// The executable's repository ask answered.
    pub(super) fn on_spell_repo(&mut self, answer: crate::spell_repo::RepoAnswer) {
        self.spells.on_repo_answer(&mut self.ui, answer);
    }

    /// Every wake: the catalog scan the open surfaces want, and a repository ask that was lost.
    /// Nothing here touches the disk or a process on the UI thread.
    pub(super) fn pump_spell_catalog(&mut self) {
        self.spells.poll_repo_ask(&mut self.ui);
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let demand = self.ui.catalog_demand();
        let now = agentlemancer_core::tick_schedule::ElapsedMillis::new(
            u64::try_from(super::clock::now().as_millis()).unwrap_or_default(),
        );
        let (words, dir) = (self.ui.words(), self.spells_dir.clone());
        let ui = &self.ui;
        self.spells
            .catalog_pump(demand, now, &dir, words, &wake, &mut || {
                ui.installed_bar_slots()
            });
    }

    /// Every Input of a Spell file answered.
    pub(super) fn answer_spell_file(&mut self, spell: &SpellId, answers: Vec<String>) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let env = SpellEnv {
            words: self.ui.words(),
            wake: &wake,
            services: &self.spell_services,
            busy: self.spell_busy(),
            raise: None,
        };
        self.spells.answer_file(&mut self.ui, spell, answers, &env);
    }

    /// `esc` while a Spell file is being checked or answered.
    pub(super) fn cancel_spell_cast(&mut self) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let env = SpellEnv {
            words: self.ui.words(),
            wake: &wake,
            services: &self.spell_services,
            busy: self.spell_busy(),
            raise: None,
        };
        self.spells.cancel_file_cast(&mut self.ui, &env);
    }

    /// One worker's answer; its native-write invalidation precedes whatever starts next.
    pub(super) fn on_spell_wake(&mut self, wake_message: SpellWake) {
        let focus_token = self.spell_focus_token();
        // The highest gather request posted, noted before any request this wake may write (`ADR-0038`).
        let barrier = if focus_token.is_some() {
            self.raise_barrier()
        } else {
            None
        };
        let write_request = focus_token.as_ref().map(|token| {
            move |pane: agentlemancer_core::domain::PaneId| {
                crate::terminal::request_window_raise(token, pane)
            }
        });
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let env = SpellEnv {
            words: self.ui.words(),
            wake: &wake,
            services: &self.spell_services,
            busy: self.spell_busy(),
            raise: write_request.as_ref().map(|write| {
                write as &dyn Fn(agentlemancer_core::domain::PaneId) -> std::io::Result<()>
            }),
        };
        let runtime = &mut self.runtime;
        let mut opened = Vec::new();
        self.spells
            .on_file_wake(&mut self.ui, wake_message, &env, &mut |effect| {
                if let ShellEffect::SpellbookOpened { card, folder } = effect {
                    opened.push((card, folder));
                } else {
                    apply_effect(runtime, &effect);
                }
            });
        // A digit-opened Spellbook asks for its repository through the one request path (D-23).
        for (card, folder) in opened {
            self.spells.request_repo_ask(
                &mut self.ui,
                &card,
                folder,
                self.ports.repos.clone(),
                &wake,
            );
        }
        // The final focus asked the bridge to raise another window: the transcript will say what the client
        // reports of the pane — two fresh `list-clients` readings naming it, or their absence at the deadline —
        // and never that a window was raised (`ADR-0038`).
        if let (Some(asked), Some(barrier)) = (self.spells.take_asked_raise(), barrier) {
            self.spell_raise = Some(super::PendingSpellRaise {
                asked,
                report: agentlemancer_core::raise::RaiseReport::new(
                    asked.pane,
                    barrier,
                    super::clock::now(),
                ),
            });
        }
    }

    /// Drains a running `run` Step on every wake.
    pub(super) fn poll_spell_file(&mut self) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let env = SpellEnv {
            words: self.ui.words(),
            wake: &wake,
            services: &self.spell_services,
            busy: self.spell_busy(),
            raise: None,
        };
        self.spells.poll_file(&mut self.ui, &env);
    }
}
