//! The Finder from the shell: settling a gesture that opens it (the Catalog refreshed first, the
//! selection anchored from that view, `ADR-0016`) and the budgeted enrichment of its Catalog-only
//! rows (`ADR-0016`, in `ADR-0013`'s shape). Inline under `run` because it drives `Shell`'s private
//! fields.

use std::path::PathBuf;

use agentlemancer_core::domain::Catalog;
use agentlemancer_core::finder::{
    ENRICHMENT_BUDGET_MILLIS, ENRICHMENT_PROBES_PER_TICK, FolderFacts, plan_enrichment,
};
use agentlemancer_core::plan::RepoRoot;
use agentlemancer_ui::{CatalogView, Overlay, UiView};

use super::{Shell, cockpit_facts, elapsed_now, finder_just_opened};
use crate::{clock, gather};

impl Shell {
    /// The whole of what a gesture that **opens** the Finder must do afterwards, for the key path
    /// and the mouse path alike: refresh the Catalog, then anchor the selection from that
    /// refreshed view.
    ///
    /// # The ordering invariant
    ///
    /// > **A gesture that opens the Finder refreshes the Catalog first and anchors the selection
    /// > from that refreshed view — identically for every path that can open it.**
    ///
    /// **Note, 2026-08-15 (`ADR-0016`)**: this is the *read-ordering* rule and it stands
    /// unchanged. The separate *row-order* invariant — that a Finder's rows never reorder under a
    /// keystroke — is retired for the query surface and replaced by **selection follows identity;
    /// ranking follows the query** (`CatalogView::finder_cards`). Rows now rerank as the user
    /// types, and the selection is carried as a `CardId` so it moves with its Session rather than
    /// staying on a row number.
    ///
    /// One method rather than two call sites' worth of prose, because both halves of the bug this
    /// fixes were "one path did the thing and the other did not" (QA findings, wave 23):
    ///
    /// - The **mouse** path refreshed nothing, so the Crypt header's `f` glyph — the only mouse
    ///   way in, and new in the same wave — opened a Finder that said "Catalog not loaded" until
    ///   an unrelated keystroke happened to warm it.
    /// - Both paths computed the initial selection *before* the refresh, from a Catalog that on
    ///   the first ever open was empty. The selection came out `None` while the very next frame
    ///   drew a full list, and `agentlemancer_ui`'s stepping reads `None` as "anchor to index 0" — so
    ///   the first `↓` landed on the card already at the top of the screen and every step after it
    ///   sat one card behind what the user was pointing at. `enter` then committed to the wrong
    ///   Session; only an `AlreadyRaised` refusal kept that from being a silent mis-Raise.
    ///
    /// `was_open` is [`holds_finder`](super::holds_finder) read **before** the input was dispatched, so this fires on the
    /// *transition* and nowhere else: a keystroke inside an already-open Finder must not pay for
    /// a full re-read of every harness's store, and re-anchoring a Finder the user is typing in
    /// would fight the selection they are moving. One refresh per open, one anchor — and `esc` out
    /// of the info overlay `ctrl-o` opened over the Finder is a return to it, not an open.
    ///
    /// [`agentlemancer_ui::reanchor_finder`] takes the refreshed [`UiView`] itself, so there is exactly
    /// one view in play and nothing cached between the two halves to go stale.
    pub(super) fn settle_finder(&mut self, was_open: bool) {
        if !finder_just_opened(was_open, self.ui.overlay()) {
            return;
        }
        self.refresh_catalog();
        agentlemancer_ui::reanchor_finder(
            &mut self.ui,
            // Built inline for the same reason `on_key`'s is: `reanchor_finder` needs
            // `&mut self.ui` alongside these shared borrows, which only disjoint field access
            // gives.
            &UiView {
                derived: &self.derived,
                tracking: &self.tracking,
                catalog: &self.catalog,
                notices: &self.notices,
                panes: &self.panes,
                own_pane: self.own_pane,
                occupants: &self.occupants,
                since: &self.since,
                now: elapsed_now(self.runtime.as_ref()),
                cockpit: cockpit_facts(self.runtime.as_ref()),
            },
        );
    }

    /// Rebuilds the Catalog from every adapter — the expensive read the sidebar's tick avoids.
    pub(super) fn refresh_catalog(&mut self) {
        self.finder_opening = self.finder_opening.next();
        let now = clock::now();
        let mut sessions = Vec::new();
        let mut skipped = Vec::new();
        for adapter in &self.ports.adapters {
            let observation = adapter.observe(now);
            sessions.extend(observation.sessions);
            skipped.extend(observation.skipped);
        }
        let catalog = Catalog { sessions, skipped };
        self.catalog = CatalogView::from_catalog(
            &catalog,
            &self.tracking,
            &self.lineage,
            self.home.as_deref(),
            now,
        );
    }

    /// **Finder enrichment** (`ADR-0016`), as the tick's second budgeted reach into the world.
    ///
    /// The shape is `ADR-0013`'s screen corroboration, deliberately: measure the gate before any
    /// process exists, bound both how many probes a tick starts and how long they may keep it, and
    /// cache so a folder is paid for once per opening of the Finder.
    ///
    /// 1. Returns immediately unless a Finder is open — a closed Finder has no rows on screen and
    ///    therefore nothing worth a spawn.
    /// 2. Asks the renderer which rows are **actually drawn**
    ///    ([`agentlemancer_ui::drawn_finder_items`], in the frame size the last frame *used* — the
    ///    narrow Finder's two-line rows, or the full-screen Finder's table rows), and takes their
    ///    folders. A Catalog of four thousand entries yields about twenty.
    /// 3. **Drops every row that has a Card this tick.** Enrichment is for Catalog-only rows: a
    ///    tracked row's branch, repository and Crypt already come free from `reconcile`, so
    ///    probing its folder buys nothing and spends a budget the rows that need it are waiting
    ///    for. It also stopped a Raised row from wearing `no crypt`, which QA caught live — the
    ///    marker is a Catalog-row affordance and a Card is not one.
    /// 4. [`plan_enrichment`] drops the ones already cached and caps the rest at
    ///    [`ENRICHMENT_PROBES_PER_TICK`].
    /// 5. Each probe is one `is_dir` plus, only when that answers yes, the same
    ///    [`Self::repo_root_for`] walk `plan` uses — one `git` spawn **per ancestor**. A folder
    ///    that is not there is not asked about: `git` cannot answer for a directory that does not
    ///    exist, and recording [`RepoRoot::Unknown`] is "we did not ask" rather than a claim
    ///    earned.
    /// 6. The elapsed time is checked **between** probes against
    ///    [`ENRICHMENT_BUDGET_MILLIS`]. A tick that runs out stops where it is; what it did not
    ///    reach stays unrecorded, reads as "nobody looked", and leads the next tick's plan.
    ///
    /// Plans the Finder's Catalog-only enrichment folders at gather-request time, **without
    /// spawning anything** (D1).
    ///
    /// Everything [`enrich_finder`](Self::enrich_finder) used to compute before its first probe
    /// now happens here — the renderer's visible rows at the last frame's body height, the
    /// Catalog-only filter, and [`plan_enrichment`]'s cache-and-cap — so the worker can perform
    /// the subprocess crossings for exactly these folders behind its boundary. `None` when no
    /// Finder is open or nothing is drawable: no folders planned, no worker work.
    pub(super) fn finder_enrichment_plan(&mut self) -> Option<gather::FinderEnrichmentRequest> {
        if !matches!(self.ui.overlay(), Overlay::Finder { .. }) {
            return None;
        }
        let view = UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: self.own_pane,
            occupants: &self.occupants,
            since: &self.since,
            now: elapsed_now(self.runtime.as_ref()),
            cockpit: cockpit_facts(self.runtime.as_ref()),
        };
        let (width, height) = self.finder_frame_size;
        let body_height = agentlemancer_ui::finder_body_height(&view, &self.ui, width, height);
        if body_height == 0 {
            return None;
        }
        // The rows this frame draws (design R22): the narrow Finder's two-line rows, or the
        // full-screen Finder's one-line table rows at or above the cockpit width.
        let visible: Vec<PathBuf> =
            agentlemancer_ui::drawn_finder_items(&view, &self.ui, width, height)
                .into_iter()
                // Session rows only: a hidden project's row names a path, not a Session, and is
                // never probed.
                .filter_map(|item| match item {
                    agentlemancer_ui::FinderItem::Session(card) => Some(card),
                    agentlemancer_ui::FinderItem::Crypt(_) => None,
                })
                // Catalog-only rows. A row with a Card already carries everything a probe could
                // tell us, from a source that cost nothing. The same question the verb and the
                // badges ask, so "has a Card" means one thing across the whole surface.
                .filter(|card| !self.catalog.is_raised_now(&card.id, &self.derived))
                .map(|card| card.folder)
                .collect();
        let plan = plan_enrichment(
            &visible,
            &self.catalog.enrichment,
            ENRICHMENT_PROBES_PER_TICK,
        );
        Some(gather::FinderEnrichmentRequest {
            opening: self.finder_opening,
            folders: plan.probe,
        })
    }

    /// **Finder enrichment** (`ADR-0016`), as the tick's second budgeted reach into the world.
    ///
    /// The synchronous-half path used only by injected test shells (which have no worker):
    /// it plans exactly as the async path plans, then performs the probes itself against the
    /// action path's `git` probe. A running sidebar plans at request time, the worker probes, and
    /// [`Self::install_async_gather`](Self::install_async_gather) records the returned facts — so
    /// no enrichment probe ever runs on the production UI thread (D1).
    ///
    /// Nothing is **published** here (`Enrichment`'s own seam): what this records becomes visible
    /// to filtering and ranking on the next query-mutating Finder keystroke, so a probe landing
    /// mid-tick can never move a row under the user's caret.
    pub(super) fn enrich_finder(&mut self) {
        let Some(plan) = self.finder_enrichment_plan() else {
            return;
        };
        let started = std::time::Instant::now();
        let budget = std::time::Duration::from_millis(ENRICHMENT_BUDGET_MILLIS);
        for folder in &plan.folders {
            // Checked *between* probes, never inside one. So the true bound is
            // `ENRICHMENT_BUDGET_MILLIS` **plus one probe**, and a single probe is itself
            // unbounded — it is a `git` spawn per ancestor and the operating system decides how
            // long that takes. This is `ADR-0013`'s own honest shape ("the count bounds how many
            // processes, not how long they take"), and stating it is the point: a budget that
            // claimed to cap the first probe would be claiming a timeout nothing here implements.
            if started.elapsed() >= budget {
                break;
            }
            let exists = folder.is_dir();
            let repo_root = if exists {
                self.repo_root_for(folder)
            } else {
                RepoRoot::Unknown
            };
            self.catalog
                .enrichment
                .record(folder.clone(), FolderFacts { exists, repo_root });
        }
    }
}
