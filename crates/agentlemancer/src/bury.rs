//! The shell's own memory for Bury's two follow-on features (`ADR-0020`): the one-step undo
//! slot (D3, held by the shell as an [`UndoCandidate`]) and the post-Bury archive offer (D4). Neither belongs in `state.json` — undo dies
//! with the process, and the offer is a decision made once, the moment a Bury completes.

use std::collections::BTreeMap;

use agentlemancer_core::domain::{CardId, ChamberId, Standing};
use agentlemancer_core::plan::UndoCandidate;
use agentlemancer_core::plan::{bury_offer_blocked, chamber_emptied_by_bury};
use agentlemancer_core::reconcile::Derived;

/// What a Bury's own `SaveTracking` outcome means for the undo slot and the archive offer.
///
/// A completion is defined by what actually happened, never by what was merely planned
/// (`ADR-0020`, D4 — ADR-0017's spawn-receipt rule in a new place): a save that failed earns
/// neither the undo slot nor an archive evaluation, and leaves any earlier valid slot intact
/// (the caller achieves that last part simply by not calling [`bury_completed`] at all on a
/// failed save, so the shell's existing `self.undo` is never touched).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuryCompletion {
    /// The new undo slot to remember — `Some` iff the save succeeded.
    pub(crate) undo: Option<UndoCandidate>,
    /// The chamber burying `card` left with no Raised Card in it, when the save succeeded and
    /// D4/D5's pure decision says so — the shell's cue to run D10's gate and, if it answers
    /// safe, raise the archive offer. `None` on a failed save, on a Card with no chamber (the
    /// main checkout, or no repository at all), or on a chamber that still has a Raised Card in
    /// it.
    pub(crate) empties_chamber: Option<ChamberId>,
}

/// The one seam this whole feature's honesty rests on (`ADR-0020`, D4): call this only after
/// the shell knows whether `Command::SaveTracking` actually succeeded — never optimistically
/// after merely building it, and never before the write returns.
///
/// `before` is this tick's own [`Derived`], taken **before** the Bury's `SaveTracking` took
/// effect — it must still list `card`, because [`chamber_emptied_by_bury`] needs to see whatever
/// the Card being buried folded behind it (D5's folded-ancestor case). The offer is a removal, so
/// L21 binds it (`ADR-0043`): no offer while the buried Card was not Dead, or while
/// `scope_blocked` says a scope gate would refuse the chamber's removal — asked only for the
/// chamber the Bury emptied, so a Bury that empties nothing probes nothing.
pub(crate) fn bury_completed(
    saved: bool,
    card: CardId,
    previous: Standing,
    before: &Derived,
    scope_blocked: &dyn Fn(&ChamberId) -> bool,
    chamber_of: &BTreeMap<CardId, ChamberId>,
) -> BuryCompletion {
    if !saved {
        return BuryCompletion {
            undo: None,
            empties_chamber: None,
        };
    }
    let empties_chamber = chamber_emptied_by_bury(&card, &before.cards, chamber_of)
        .filter(|chamber| !bury_offer_blocked(&card, &before.cards) && !scope_blocked(chamber));
    BuryCompletion {
        undo: Some(UndoCandidate::Bury {
            card,
            previous,
            set_to: Standing::Buried,
        }),
        empties_chamber,
    }
}

#[cfg(test)]
mod tests {
    //! Direct tests over [`bury_completed`], reaching this module's own crate-private
    //! `BuryCompletion` and the `UndoCandidate` it hands the shell's `undo` slot — the one
    //! behaviour D4 says needs its own test at the *execution* seam, because every plan-level A4
    //! case tests planning and would still pass under an optimistic post-plan implementation that
    //! set the slot before the write returned.

    use super::{BuryCompletion, bury_completed};
    use agentlemancer_core::domain::{
        Card, CardId, CardLineage, CardState, ChamberId, HarnessKind, SessionId, Standing,
        StateReason,
    };
    use agentlemancer_core::plan::UndoCandidate;
    use agentlemancer_core::reconcile::Derived;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn card_id(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    fn card(id: &CardId) -> Card {
        card_in(id, CardState::Dead)
    }

    fn card_in(id: &CardId, state: CardState) -> Card {
        Card {
            id: id.clone(),
            state,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from("/w/proj-fix"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: CardLineage::default(),
        }
    }

    #[test]
    fn a_failed_save_earns_neither_a_slot_nor_an_archive_evaluation() {
        let id = card_id("s-live");
        let before = Derived {
            tick: agentlemancer_core::domain::TickId::new(1),
            crypts: Vec::new(),
            cards: vec![card(&id)],
            hidden_crypts: Vec::new(),
        };
        let chamber_of =
            BTreeMap::from([(id.clone(), ChamberId::new(PathBuf::from("/w/proj-fix")))]);

        let completion = bury_completed(
            false,
            id,
            Standing::Raised,
            &before,
            &|_| false,
            &chamber_of,
        );

        assert_eq!(
            completion,
            BuryCompletion {
                undo: None,
                empties_chamber: None,
            },
            "a save that failed earns nothing — not even an archive evaluation over a chamber \
             it would otherwise have emptied"
        );
    }

    #[test]
    fn a_successful_save_records_the_slot_and_evaluates_the_chamber() {
        let id = card_id("s-live");
        let before = Derived {
            tick: agentlemancer_core::domain::TickId::new(1),
            crypts: Vec::new(),
            cards: vec![card(&id)],
            hidden_crypts: Vec::new(),
        };
        let chamber = ChamberId::new(PathBuf::from("/w/proj-fix"));
        let chamber_of = BTreeMap::from([(id.clone(), chamber.clone())]);

        let completion = bury_completed(
            true,
            id.clone(),
            Standing::Raised,
            &before,
            &|_| false,
            &chamber_of,
        );

        assert_eq!(
            completion,
            BuryCompletion {
                undo: Some(UndoCandidate::Bury {
                    card: id,
                    previous: Standing::Raised,
                    set_to: Standing::Buried,
                }),
                empties_chamber: Some(chamber),
            },
        );
    }

    #[test]
    fn no_offer_follows_the_bury_of_a_card_that_is_not_dead() {
        // `ADR-0043`, L21: the offer is a removal — Unknown is alive, like every living state.
        for state in [
            CardState::Busy,
            CardState::Waiting,
            CardState::Idle,
            CardState::Unknown,
            CardState::Done,
        ] {
            let id = card_id("s-live");
            let before = Derived {
                tick: agentlemancer_core::domain::TickId::new(1),
                crypts: Vec::new(),
                cards: vec![card_in(&id, state)],
                hidden_crypts: Vec::new(),
            };
            let chamber_of =
                BTreeMap::from([(id.clone(), ChamberId::new(PathBuf::from("/w/proj-fix")))]);
            let completion =
                bury_completed(true, id, Standing::Raised, &before, &|_| false, &chamber_of);
            assert_eq!(completion.empties_chamber, None, "{state:?}");
            assert!(
                completion.undo.is_some(),
                "the Bury itself still earns its slot"
            );
        }
    }

    #[test]
    fn the_scope_check_decides_the_offer_and_is_asked_only_for_the_emptied_chamber() {
        use std::cell::RefCell;
        let id = card_id("s-dead");
        let before = Derived {
            tick: agentlemancer_core::domain::TickId::new(1),
            crypts: Vec::new(),
            cards: vec![card(&id)],
            hidden_crypts: Vec::new(),
        };
        let chamber = ChamberId::new(PathBuf::from("/w/proj-fix"));
        let chamber_of = BTreeMap::from([(id.clone(), chamber.clone())]);
        let asked: RefCell<Vec<ChamberId>> = RefCell::new(Vec::new());
        let blocked = |found: &ChamberId| {
            asked.borrow_mut().push(found.clone());
            true
        };
        let completion = bury_completed(
            true,
            id.clone(),
            Standing::Raised,
            &before,
            &blocked,
            &chamber_of,
        );
        assert_eq!(
            completion.empties_chamber, None,
            "a refusing scope: no offer"
        );
        assert_eq!(*asked.borrow(), std::slice::from_ref(&chamber));
        let open = |_: &ChamberId| false;
        let completion = bury_completed(
            true,
            id.clone(),
            Standing::Raised,
            &before,
            &open,
            &chamber_of,
        );
        assert_eq!(completion.empties_chamber, Some(chamber));
        // A Bury that empties nothing (no chamber for the Card) asks nothing.
        asked.borrow_mut().clear();
        let completion = bury_completed(
            true,
            id,
            Standing::Raised,
            &before,
            &blocked,
            &BTreeMap::new(),
        );
        assert_eq!(completion.empties_chamber, None);
        assert!(asked.borrow().is_empty());
    }
}
