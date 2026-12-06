//! The Portal as one tick confirms it: [`ValidatedPortal`], the only shape any action reads a
//! Portal's pane through, the same-instant [`TickContext`] an action's `Effects` carries, and the
//! notice for a Portal that failed its witness. Shared by the cockpit (`crate::run`), `gentle
//! raise` and `gentle doctor`, so none of them depends on the event loop for it.

use std::fmt;

use agentlemancer_core::domain::{PaneId, TickId};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::PaneObservation;
use agentlemancer_ui::{Notice, PaneOccupant};

use crate::config::ArrivalMode;
use crate::execute;
use crate::sidecar::Portal;

/// A [`Portal`] confirmed against **this tick's own** pane observations — the only shape any
/// action may read a Portal's pane through (review finding H5).
///
/// Typestate (PRINCIPLES.md "States as types where misuse is plausible"): both fields are
/// private to this module, so minting is impossible outside it — not merely outside the crate.
/// Inside this module, only [`validate_portal`] (and, for tests, [`Self::for_test`]) mints one; the
/// assertion "this Portal was confirmed against *this* tick's own panes" is its alone to make,
/// exactly the discipline `agentlemancer_core::domain::VerifiedPane` documents for the same reason.
/// (Review finding M-b: the field used to be
/// `pub(crate)`, which let `execute.rs`'s own tests build a `ValidatedPortal` by hand — open to
/// exactly the callers this doc claimed the type was closed to. Module-private plus
/// [`Self::for_test`] closes that gap for real.)
///
/// This is the type [`execute::Effects::portal`] and [`execute::disqualification`]'s callers were
/// missing: before it existed, both read the raw, freely-`Clone`-able [`Portal`] — the same type
/// the sidecar loads from disk — so nothing distinguished "checked this tick" from "read off an
/// earlier tick, or straight from `portal.json`". `run.rs`'s own history records the bug that
/// shape allowed: a Portal correct earlier in a tick rotated an arrival through the
/// *pre-rotation* pane, moving a Session into the Shadowrealm and re-banishing it, with a success
/// message false in both clauses (`run::Shell::validated_portal`'s doc).
///
/// Also collapses the two representable-but-meaningless raw shapes into one honest fact: `pane`
/// is `Some` only once a witness has actually matched this tick, so there is no `witness` field
/// here at all — nothing downstream of validation ever reads it again ([`Portal::witness`]'s own
/// docs already say a witness-less `pane` is treated as not designated).
///
/// Carries the [`TickId`] it was validated against, [`agentlemancer_core::domain::VerifiedPane`]'s own
/// pattern, so a consumer that ends up holding one across a tick boundary can assert staleness
/// instead of trusting it blind (M-c). Every mint site in this crate today validates and consumes
/// within the same pass — `run::Shell::validated_portal` is called fresh at each use
/// (`Self::validated_portal`'s own doc explains why it is never cached), and `crate::raise`'s and
/// `crate::doctor`'s one-shot ticks mint and read `Effects`/the report in the same function — so
/// this is defense in depth against a *future* caller, not a cross-tick reuse this wave found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValidatedPortal {
    pane: Option<PaneId>,
    tick: TickId,
}

impl ValidatedPortal {
    /// No Portal confirmed — a fixture default for tests that build an `Effects`/report and do
    /// not care what the Portal is (most of `execute.rs`'s own test suite). Every real mint goes
    /// through [`validate_portal`], which always stamps the tick it actually ran against
    /// (`portal.pane` being absent is itself a fact validated *at* a tick, so it is not answered
    /// with this constant — see that function's own doc), so nothing in production ever
    /// constructs this value; `#[cfg(test)]`, the same reasoning [`Self::for_test`] is gated on.
    ///
    /// Carries `TickId::new(0)`, a value no real tick ever reaches: `Shell::tick` starts at `0`
    /// and is incremented *before* the first [`crate::gather::gather`] call, so the first real
    /// snapshot is already tick `1` — the same sentinel
    /// [`Derived`](agentlemancer_core::reconcile::Derived)'s own pre-first-tick default uses.
    #[cfg(test)]
    pub(crate) const NONE: Self = Self {
        pane: None,
        tick: TickId::new(0),
    };

    /// The Portal's pane, confirmed this tick — or `None`, meaning "not designated" or
    /// "designated, but the witness no longer matches"; both are answered identically, never
    /// trusted blind.
    #[must_use]
    pub(crate) const fn pane(&self) -> Option<PaneId> {
        self.pane
    }

    /// The tick this value was validated against — see the struct doc's "defense in depth" note.
    #[must_use]
    pub(crate) const fn tick(&self) -> TickId {
        self.tick
    }

    /// Mints a value without validation — **test kit only**, the same shape
    /// [`agentlemancer_core::domain::VerifiedPane::for_test`] exists for. A value from here asserts
    /// nothing: the pane was never checked against any pane observation. Gated on `cfg(test)`
    /// rather than a separate feature (unlike `VerifiedPane`, nothing outside this crate ever
    /// links against it), so it compiles for every test module in the crate, including
    /// `execute.rs`'s — the whole point of this constructor existing (M-b).
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn for_test(pane: Option<PaneId>, tick: TickId) -> Self {
        Self { pane, tick }
    }
}

impl fmt::Display for ValidatedPortal {
    /// The same two spellings [`Portal`]'s own `Display` uses — `doctor`'s "validated" row must
    /// read identically in shape to its "remembered" row directly above it, differing only in
    /// which pane (or absence) each names.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.pane {
            None => write!(f, "none designated"),
            Some(pane) => write!(f, "pane {}", pane.as_u64()),
        }
    }
}

/// The facts about *this one instant* that [`execute::Effects`] bundles and that must all describe the
/// same moment — pulled into one type, minted once, rather than five same-instant invariants
/// stated in prose across two independent construction sites (review finding M5;
/// `raise.rs`'s own `apply` is the second one,
/// already documented as passing degenerate `panes`/`occupants`/`own_pane` for a command that
/// gathers no tick of its own).
///
/// [`Self::new`] is the only constructor, and it computes `portal_disqualified` itself, from the
/// very `portal` and `own_pane`/`panes` this value carries — a caller cannot hand `Effects` a
/// `portal_disqualified` computed against a *different* `portal` than the one sitting beside it,
/// which was previously nothing but a doc comment's request.
pub(crate) struct TickContext<'a> {
    /// The Portal, confirmed this tick — see [`ValidatedPortal`].
    pub(crate) portal: ValidatedPortal,
    /// Why `portal.pane()` must not be used for this one action, computed from `portal` itself —
    /// see [`execute::disqualification`].
    pub(crate) portal_disqualified: Option<execute::PortalDisqualification>,
    /// This TUI process's own pane, or `None` when it could not be determined.
    pub(crate) own_pane: Option<PaneId>,
    /// Every pane this tick observed.
    pub(crate) panes: &'a [PaneObservation],
    /// Best-effort "who lives there" for every pane in `panes`, same tick.
    pub(crate) occupants: &'a [PaneOccupant],
    /// The wall clock this instant was stamped with.
    pub(crate) now: agentlemancer_core::domain::Timestamp,
}

impl<'a> TickContext<'a> {
    /// Mints the bundle, deriving `portal_disqualified` from `portal` and `own_pane`/`panes`
    /// rather than taking it as a separate, independently-supplied argument.
    pub(crate) fn new(
        portal: ValidatedPortal,
        own_pane: Option<PaneId>,
        panes: &'a [PaneObservation],
        occupants: &'a [PaneOccupant],
        now: agentlemancer_core::domain::Timestamp,
    ) -> Self {
        let portal_disqualified = execute::disqualification(portal.pane(), own_pane, panes);
        Self {
            portal,
            portal_disqualified,
            own_pane,
            panes,
            occupants,
            now,
        }
    }
}

/// What may be trusted about a remembered Portal, checked against **this tick's own** pane
/// observations before anything acts on it (FIX 3, `run::Shell::validated_portal`).
///
/// Pulled out of the cockpit's `Shell` so the recycled-pane-id guard is exercised by a test without needing a
/// whole `Shell`: no Portal designated at all, a `portal.pane` with no witness at all, or one
/// whose witness no longer matches this tick's observation of that pane, are all answered with a
/// `pane: None` value — the same shape [`execute::Arrival::NoPortal`] already falls back from.
/// Never a guess at *which* pane the Portal really is; the honest answer to "I cannot confirm
/// this" is "treat it as not designated for this one action", not "pick something close".
///
/// `pub(crate)`: `crate::doctor` runs this same function, against its own tick's own pane list,
/// rather than presenting the sidecar's raw bytes as current truth (`ADR-0007`).
///
/// `tick` is stamped onto the returned [`ValidatedPortal`] verbatim — it is the caller's own
/// current tick (the same one `panes` was observed in), never derived here, since this function
/// has no clock or counter of its own to derive one from.
pub(crate) fn validate_portal(
    portal: &Portal,
    panes: &[agentlemancer_core::ports::PaneObservation],
    tick: TickId,
) -> ValidatedPortal {
    let Some(designated) = portal.pane else {
        return ValidatedPortal { pane: None, tick };
    };
    let confirmed = portal
        .witness
        .as_ref()
        .is_some_and(|witness| witness.matches(designated, panes));
    ValidatedPortal {
        pane: confirmed.then_some(designated),
        tick,
    }
}

/// A [`NoticeScope::Portal`](agentlemancer_ui::NoticeScope::Portal) notice for a designated Portal
/// that failed its witness this tick, or `None` when there is nothing to say (ADR-0006) —
/// `run::Shell::notices_for`'s pure half.
///
/// `validated` is that one call's own [`validate_portal`] result, handed in rather than recomputed
/// here — one call feeds one notice, so the notice can only ever describe a validation this
/// function itself did not have the chance to disagree with. It is **not** shared with
/// `run::Shell::validated_portal`'s own, separate `validate_portal` call for arrival placement: that
/// call is deliberately on demand (see its own doc comment for why a cache there caused a
/// wave-18 regression), and a notice describing a moment slightly older than the one an arrival
/// acts on is no lie — it is rebuilt, and self-clears, every tick regardless. `found` describes,
/// from this tick's own `panes`, what is standing in the Portal's place — it does not re-run the
/// witness comparison, only reports what `validate_portal` already decided.
///
/// `None` unless `mode` is [`ArrivalMode::Portal`] (a mismatched Portal under
/// `arrivals.mode = "append-right"` is not this notice's business — nothing is rotating through
/// it) and `portal.pane` was designated but `validated.pane` came back `None`, the exact shape a
/// failed witness answers with.
///
/// `pub(crate)`: `crate::doctor` shows this exact notice, from this exact function, for the same
/// disagreement the sidebar would show it for (`ADR-0007`) — never a second, doctor-only spelling
/// of the same remedy. `occupants` is the same enrichment [`describe_pane`](agentlemancer_ui::describe_pane)
/// takes everywhere else; `doctor` passes `&[]`, which degrades honestly rather than computing an
/// attribution it does not otherwise keep.
pub(crate) fn portal_gone_notice(
    portal: &Portal,
    validated: &ValidatedPortal,
    mode: ArrivalMode,
    panes: &[agentlemancer_core::ports::PaneObservation],
    occupants: &[PaneOccupant],
    words: Words,
) -> Option<Notice> {
    if !matches!(mode, ArrivalMode::Portal) {
        return None;
    }
    let designated = portal.pane?;
    if validated.pane().is_some() {
        return None;
    }
    let observed = panes.iter().find(|pane| pane.pane == designated);
    let found = match observed {
        // The pane id is still there, so it is describable exactly like any other pane
        // (`ADR-0007`) — the witness comparison already ran inside `validate_portal`; this only
        // reports what it found, never re-runs it.
        Some(observed) => format!(
            "{} is present but no longer matches what was designated",
            agentlemancer_ui::describe_pane(
                designated,
                Some(observed),
                occupants
                    .iter()
                    .find(|occupant| occupant.pane == designated)
            )
        ),
        // Nothing to describe: the pane is not in this tick's list at all.
        None => format!("no pane {} in this tick's pane list", designated.as_u64()),
    };
    Some(Notice::portal_gone(designated.as_u64(), &found, words))
}
