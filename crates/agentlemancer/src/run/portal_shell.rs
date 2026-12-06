//! The Portal from the shell: the sidecar's reload and save, the designation (`ADR-0007`'s
//! naming), the once-only mode-mismatch notice, and the per-action validation against this
//! tick's own observations. Inline under `run` because it drives `Shell`'s private fields.

use agentlemancer_core::domain::{PaneId, TickId};
use agentlemancer_core::lexicon::Words;
use agentlemancer_ui::{ActionOutcome, FooterMessage, NoticeScope};

use super::{Shell, degradation, portal_designated_summary, portal_mode_mismatch_decision};
use crate::portal::{ValidatedPortal, validate_portal};
use crate::sidecar;

impl Shell {
    /// Re-reads the Portal sidecar, keeping what it already had when the file cannot be
    /// read.
    ///
    /// A read failure is reported **once per distinct message**, not once per tick: a sidecar
    /// with the wrong permissions would otherwise fill the notice list with the same line every
    /// second and bury everything else. The absence itself is never hidden — the notice stands
    /// for as long as the cause does, exactly like every other degradation.
    pub(super) fn reload_portal(&mut self) {
        match sidecar::load_portal(&sidecar::portal_path_in(&self.data_dir)) {
            Ok(portal) => {
                self.portal = portal;
                self.portal_error = None;
            }
            Err(error) => {
                let message = error.to_string();
                if self.portal_error.as_ref() != Some(&message) {
                    let summary = match self.ui.words() {
                        Words::Necromancer => "Portal not read",
                        Words::Plain => "landing pane not read",
                    };
                    let notice = degradation(
                        NoticeScope::Store,
                        summary,
                        &format!(
                            "{message}; arrivals fall back to the right edge until it can be \
                             read — run `gentle portal` in the pane you want, or press `p`"
                        ),
                    );
                    self.note(notice);
                    self.portal_error = Some(message);
                }
            }
        }
    }

    /// Flashes the moment the Portal sidecar names a *different* pane than the one this shell
    /// already had in memory — the case a `WezTerm` keybinding running `gentle portal` (CTRL+ALT+.
    /// on Linux, CMD+. on macOS, in `docs/wezterm.md`'s snippet) produces from a process this
    /// shell never talked to.
    ///
    /// `docs/wezterm.md` promises this: "The sidebar also shows which pane was designated the
    /// next time it polls" — this is that promise kept.
    /// The decision itself is [`portal_designated_summary`], pulled out so it is exercised by
    /// a test without needing a whole `Shell`; this method is left with exactly the IO that
    /// decision earns.
    pub(super) fn note_portal_designated(&mut self, previous: Option<PaneId>) {
        if let Some(summary) = portal_designated_summary(
            previous,
            self.portal.pane,
            &self.panes,
            &self.occupants,
            self.ui.words(),
        ) {
            self.ui.report(ActionOutcome::Done { summary });
        }
    }

    /// Surfaces, once, the exact silent mismatch that cost a user an hour: a Portal is
    /// designated but `arrivals.mode` is still `"append-right"` in `config.toml`, so arrivals
    /// keep appending at the right edge instead of rotating through the Portal the user just
    /// pointed at — and nothing on screen said the two disagreed.
    ///
    /// **Reuses [`Hints`](crate::sidecar::Hints)'s "seen" bookkeeping (the same sidecar [`Self::hint_is_due`] writes to)
    /// rather than inventing a second once-per-kind store — that is the established mechanism
    /// this project already has for "explain this once, remember it on disk".** Deliberately
    /// **not** gated by [`HintMode`](crate::config::HintMode), though: `hints = "never"` turns off the tutorial that
    /// re-explains a *refusal* in full every time, and a user who knows the refusals by heart is
    /// not thereby asking to be kept in the dark about a config option their own designation just
    /// made relevant — [`portal_mode_mismatch_decision`] is deliberately its own decision, not a
    /// call through [`Self::hint_is_due`], which the mode gates.
    ///
    /// Checked every pass rather than only at the moment a Portal is designated, because the
    /// mismatch is a standing fact about the config, not a one-shot event: a user who designates
    /// a Portal before ever reading this notice must still see it on the very next tick, not only
    /// on the tick the designation happened to land on. The decision is
    /// [`portal_mode_mismatch_decision`] ([`Self::hint_is_due`]'s own shape, pulled out the same
    /// way); this method is left with exactly the IO that decision earns.
    pub(super) fn note_portal_mode_mismatch_once(&mut self) {
        let (due, changed) = portal_mode_mismatch_decision(
            self.portal.pane,
            self.config.arrivals.mode,
            &mut self.hints,
        );
        if changed {
            let path = sidecar::hints_path_in(&self.data_dir);
            if let Err(error) = sidecar::save_hints(&path, &self.hints) {
                self.note(degradation(
                    NoticeScope::Store,
                    "hints not saved",
                    &format!("{error}; this notice will be shown again next time"),
                ));
            }
        }
        if due {
            let (summary, detail) = match self.ui.words() {
                Words::Necromancer => (
                    "Portal set, arrivals still append-right",
                    "a Portal is designated but `arrivals.mode` is \"append-right\" in \
                     config.toml, so arrivals still land at the right edge instead of rotating \
                     through it — set `arrivals.mode = \"portal\"` in config.toml to use it",
                ),
                Words::Plain => (
                    "landing pane set, arrivals still append-right",
                    "a landing pane is designated but `arrivals.mode` is \"append-right\" in \
                     config.toml, so arrivals still land at the right edge instead of rotating \
                     through it — set `arrivals.mode = \"portal\"` in config.toml to use it",
                ),
            };
            self.note(degradation(NoticeScope::Store, summary, detail));
        }
    }

    /// What is remembered about the Portal, validated against **this tick's own**
    /// observations before anything may act on it (FIX 3).
    ///
    /// `self.portal` itself is never touched here: a mismatch is answered by handing the caller a
    /// `Portal` with `pane: None` for *this one action*, exactly what [`execute::Arrival`](crate::execute::Arrival)'s
    /// `NoPortal` case already falls back from — the append-right fallback and its remedy notice —
    /// while the sidecar keeps remembering the designation so a restored layout (the pane really
    /// is still there, `WezTerm` just has not been asked to redraw it yet) needs no `gentle portal`
    /// again. A `pane` with no witness at all (an older build's sidecar, or a designation this
    /// build could not witness) is treated identically to a mismatch — never trusted blind.
    ///
    /// **Always computed on demand, deliberately never cached.** `self.portal` mutates at two
    /// sites outside [`Self::pass`] — [`Self::designate_portal`] and [`Self::act`] itself adopting
    /// `batch.portal` after a rotation — so a value cached earlier in the tick goes stale the
    /// moment either of those run.
    ///
    /// A wave-18 review (`docs/adr/0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md`)
    /// found exactly that: a per-tick cache let an arrival rotate through the *pre-rotation*
    /// Portal, moving a Session into the Shadowrealm and re-banishing it, with a success message
    /// false in both clauses. `validate_portal` is pure in `(portal, panes)`, so the freshest call
    /// is definitionally the correct one — there is no "one-outcome" invariant to preserve here,
    /// only "read the current world". (Compare [`Self::notices_for`], which *does* call
    /// `validate_portal` exactly once, for the different reason given there: a single frame's
    /// notice must describe one coherent moment, not one call site racing another.)
    pub(super) fn validated_portal(&self) -> ValidatedPortal {
        validate_portal(&self.portal, &self.panes, TickId::new(self.tick))
    }

    /// Writes the Portal sidecar, surfacing a failure rather than losing it quietly.
    pub(super) fn save_portal(&mut self) {
        let path = sidecar::portal_path_in(&self.data_dir);
        if let Err(error) = sidecar::save_portal(&path, &self.portal) {
            let summary = match self.ui.words() {
                Words::Necromancer => "Portal not saved",
                Words::Plain => "landing pane not saved",
            };
            let notice = degradation(
                NoticeScope::Store,
                summary,
                &format!("{error}; it holds for this session but not for the next one"),
            );
            self.note(notice);
        }
    }

    /// Records the pane the user picked in the Portal overlay, and says what that means.
    ///
    /// Writes the sidecar immediately rather than at the next tick: the user's next keystroke may
    /// be the arrival that uses it, and a designation that has not landed yet would fall back to
    /// the right edge and look like the picker did nothing.
    ///
    /// The Shadowrealm is left exactly as it was. Designating a new Portal does not un-banish
    /// anything — the Sessions already parked are still there, still running, and still badged.
    ///
    /// **The portal animation** (`[portal] animation`, off by default) is fired at the very end,
    /// once the sidecar is written and the outcome decided, and its handle is dropped so the animation
    /// detaches: the sidebar's loop must never wait a second and a half for a decoration. The tty
    /// handed to it comes from [`Self::panes`], which is this *tick's* observation and so can be
    /// up to a poll interval old by the time the key is pressed — which is exactly why
    /// `agentlemancer_system::portal::fire` lists the mux again on its own thread and refuses unless
    /// the pane still reports that same device. A detached animation must never be able to paint
    /// into a pane that took over a recycled id or device while the picker was open. With
    /// the flag off — and with it on — the designation itself is bit-identical; the only thing
    /// the flag can add to this function's *report* is the clause that says a portal the user
    /// asked for could not be drawn, which is a refusal, not a state.
    pub(super) fn designate_portal(&mut self, pane: PaneId) {
        self.portal.pane = Some(pane);
        // The witness FIX 3 needs: this tick's own observation of the pane the user just picked
        // — the picker's own list is `self.panes`, so there is nothing staler to consult. `None`
        // only if the pane somehow is not in that same list any more, which the picker's own
        // presentation makes practically unreachable rather than impossible.
        self.portal.witness = sidecar::PortalWitness::observe(pane, &self.panes);
        self.save_portal();
        // Named the way the picker itself does (`ADR-0007`), from this tick's own observations —
        // the same `self.panes`/`self.occupants` the picker's rows already show.
        let described = agentlemancer_ui::describe_pane(
            pane,
            self.panes.iter().find(|observed| observed.pane == pane),
            self.occupants.iter().find(|occupant| occupant.pane == pane),
        );
        // Both forms, composed here from the same two facts (`ADR-0007`): what the pane is, and
        // what designating it means. The second is the news, and at a sidebar's real width the
        // first — an absolute path, spelled whole on purpose — is what a single-form message
        // would spend the whole footer on before reaching it.
        let bare = agentlemancer_ui::bare_pane(pane);
        let words = self.ui.words();
        let mut summary = match (self.config.arrivals.mode, words) {
            (crate::config::ArrivalMode::Portal, Words::Necromancer) => FooterMessage::tiered(
                format!("Portal: {described}; arrivals land there from now on"),
                format!("Portal: {bare}; arrivals land there from now on"),
            ),
            (crate::config::ArrivalMode::Portal, Words::Plain) => FooterMessage::tiered(
                format!("landing pane: {described}; arrivals land there from now on"),
                format!("landing pane: {bare}; arrivals land there from now on"),
            ),
            // Honest, and worth saying: the designation is recorded and will work the moment the
            // mode is switched on, but nothing about arrivals changes today.
            (crate::config::ArrivalMode::AppendRight, Words::Necromancer) => FooterMessage::tiered(
                format!(
                    "Portal: {described}; arrivals still append at the right edge until \
                     `arrivals.mode = \"portal\"` is set in config.toml",
                ),
                format!(
                    "Portal: {bare}; arrivals still append right until \
                     `arrivals.mode = \"portal\"`",
                ),
            ),
            (crate::config::ArrivalMode::AppendRight, Words::Plain) => FooterMessage::tiered(
                format!(
                    "landing pane: {described}; arrivals still append at the right edge until \
                     `arrivals.mode = \"portal\"` is set in config.toml",
                ),
                format!(
                    "landing pane: {bare}; arrivals still append right until \
                     `arrivals.mode = \"portal\"`",
                ),
            ),
        };
        // The one decision function both designation paths share (`crate::portal_for_designation`)
        // — the sidebar and `gentle portal` cannot disagree about when a portal is drawn, only about
        // how they say it did not happen. Exhaustive: a third outcome must choose its own words.
        match crate::portal_for_designation(
            pane,
            self.portal
                .witness
                .as_ref()
                .and_then(|witness| witness.tty.as_ref()),
            self.config.portal.animation,
        ) {
            crate::PortalAttempt::NotAsked => {}
            crate::PortalAttempt::NoTty => {
                summary.push_str("; no portal: the mux reports no tty for that pane");
            }
            // Dropped, not waited on: the animation detaches and this tick carries on.
            crate::PortalAttempt::Playing(_flourish) => {}
        }
        self.ui.report(ActionOutcome::Done { summary });
    }
}
