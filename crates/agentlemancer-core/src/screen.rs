//! Which panes are worth paying a process spawn to read the screen of — and the validity window
//! of a reading once it exists.
//!
//! One pure half, [`plan_probes`]: which Cards a tick may spend a `wezterm cli get-text` on,
//! decided from the tick's *own* derived truth **before** any process is spawned, and capped at
//! [`SCREEN_PROBES_PER_TICK`]. What a reading *means* is no longer decided here: Arc 14 replaced
//! this module's hand-written dialog matcher with the rule engine ([`crate::rules`]), whose pick
//! `reconcile`'s **Rule Tl** turns into a state (`ADR-0030`). The one screen fact this module still
//! owns is the [`ScreenObservation`] itself and the window [`SCREEN_VALIDITY_MILLIS`] it is
//! believed within, because both belong to the cost decision made here.
//!
//! # What the screen channel may and may not do
//!
//! A screen reading is **corroborating** evidence in `ADR-0006`'s standing (`ClaimStanding`): it
//! may support a state when nothing was *reported*, and it may never contradict a report. Rule Tl
//! applies it within two bounds (`ADR-0030`): a WORKING pick is an ordinary corroborating claim,
//! a BLOCKED pick fills only the silence of an eligible `Unknown` (the licence `ADR-0013` gave
//! the retired matcher, re-voiced), and a stale Reported `Busy` is the one state an IDLE pick may
//! end. Its **absence proves nothing**: a screen no rule matches is not a claim that no human is
//! being asked, so it downgrades nothing and withdraws nothing another signal established.
//!
//! # Nothing the rule engine reads here is ever rendered
//!
//! The text arriving here is **another harness's file speaking into our process** (wave 30's
//! lesson, in its sharper form: this is not even a file, it is a live terminal's cell contents).
//! It is *matched against* by the engine and then dropped; the engine's report is a rule index, an
//! outcome and a channel, and no value on that path can carry a pane's bytes (`ADR-0026`), so a
//! [`ScreenObservation`]'s text reaches no sink.
//!
//! The rule is *nothing the rule engine reads off a pane is ever rendered*; the cockpit preview is
//! `ADR-0034`'s one surface. It renders the selected agent's own pane, read on its own port method,
//! [`Mux::read_preview`](crate::ports::Mux::read_preview), and its own lane — never through this
//! module or this type — row by row through the inert boundary and the preview's display policy.
//! That the two reads stay apart is proven behaviourally rather than by a spelling pin: the shell's
//! canary test (`crates/agentlemancer/src/preview_lane_tests.rs`) seeds distinct canaries in the
//! engine's read and the preview's, and only the preview's ever reaches the screen.
//!
//! # Why only Claude Code is ever probed
//!
//! Because only Claude Code has rule files ([`crate::rules`], intent A6), and a probe of a pane no
//! rule reads buys a spawn and nothing to match against. opencode reports through its own plugin
//! and omp through its title grammar (ARC 13, `ADR-0028`); neither is ever asked of its screen,
//! and [`NotProbed::NoSignature`] says so per Card. Shipping a matcher nobody has seen is the
//! guess the prime directive forbids, and `screen_text_recognition.rs` already refused it once by name.

use crate::domain::{Card, CardId, CardState, HarnessKind, PaneId, Timestamp, VerifiedPane};
use crate::reconcile::Derived;

/// How long a screen reading may be believed, in milliseconds.
///
/// A screen is *what is visible right now* — `screen_text_recognition.rs`'s Q2 established that there is no
/// scrollback behind an alternate-screen harness to widen that with — so this window is short by
/// nature rather than by taste: it exists so that a reading which somehow outlived its own tick
/// (a shell that handed in a stale one, a snapshot replayed in a test) cannot summon a human on
/// the strength of a dialog that was dismissed minutes ago.
///
/// Five seconds, against a tick of about one: the production shell reads a screen *inside* the
/// pass whose `now` stamps it, so every honest reading is milliseconds old and this bound is
/// defense in depth rather than a schedule.
pub const SCREEN_VALIDITY_MILLIS: i64 = 5_000;

/// How many panes one tick may read the screen of.
///
/// Each read is one `wezterm cli get-text` and therefore one **process spawn**: measured at
/// 8-13 ms per call, against 7 ms for the `wezterm cli list` every tick already runs
/// (`screen_text_recognition.rs`'s Q3). Four is about 40 ms of a one-second tick, spent only on the two kinds
/// of Card a screen can still correct — an `Unknown` and a `Busy` — and a machine with more
/// than four such Cards at once is exactly the machine that must not have its tick stretched by a
/// diagnostic channel.
///
/// When the cap binds, [`plan_probes`] rotates: the next tick starts after the last Card probed,
/// so no Card is starved while another is read every second.
pub const SCREEN_PROBES_PER_TICK: usize = 4;

/// One pane's visible text, as read in one pass.
///
/// An observation like every other in this crate: it describes the instant it was taken and is
/// stale the moment it is returned. `at` is the tick's own `now`, stamped by the shell (Time is
/// data — the core never reads a clock), and [`SCREEN_VALIDITY_MILLIS`] is what it is checked
/// against.
///
/// Owned `String`, verbatim: no trimming, no normalization, no escape filtering. The text is
/// matched and dropped and reaches no sink: the rule engine's read is never rendered, and the
/// cockpit preview reads through [`Mux::read_preview`](crate::ports::Mux::read_preview), never
/// this type (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenObservation {
    /// The pane whose screen this is.
    pub pane: PaneId,
    /// The tick's `now` when the read was made.
    pub at: Timestamp,
    /// The whole visible pane exactly as `wezterm cli get-text` printed it: one line per terminal
    /// row, right-padded with spaces, no escape sequences.
    pub text: String,
}

/// One pane a tick has decided to pay a `get-text` for.
///
/// Carries the Card's own [`VerifiedPane`] rather than a bare id, so the shell cannot spell a
/// probe of a pane this tick did not verify: the value is minted by Rule V and by nothing else,
/// exactly as Jump's and Call's targets are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenProbe {
    /// The Card whose pane is to be read.
    pub card: CardId,
    /// That Card's pane, verified this tick.
    pub pane: VerifiedPane,
}

/// Why a Card's pane was **not** read this tick.
///
/// Every reason is measured *before* any process is spawned, which is the whole point: the cost
/// bound is a decision about which panes to touch, not a filter applied to answers already paid
/// for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotProbed {
    /// The Card's state is one Rule Tl may never move — `Dead`, `Waiting`, `Idle` or `Done`. The
    /// screen of such a Card could only be read out of curiosity, and Rule Tl's bounds (`ADR-0030`)
    /// say a screen never contradicts a report, so reading it would buy nothing at any price.
    StateIsKnown {
        /// What the Card reads instead.
        state: CardState,
    },
    /// No pane was verified for this Card this tick, so there is no screen to read.
    PaneNotVerified,
    /// This Card's Harness is read through another channel and has no rule files at all
    /// ([`probed_by_rules`]), so this engine has nothing to match its screen against.
    NoSignature {
        /// The harness in question.
        harness: HarnessKind,
    },
    /// Eligible in every respect, and [`SCREEN_PROBES_PER_TICK`] was already spent this tick. The
    /// next tick starts its rotation after the last Card probed, so this is a deferral and never a
    /// starvation.
    CapReached,
    /// Planned, and the tick's **wall-time budget** for screen reads ran out before its turn came.
    ///
    /// The count of probes is not the whole cost: each one is a process, and a process can be
    /// slow (a mux under load answers a `get-text` in whatever time it answers it, up to the
    /// shell's own call timeout). The cap bounds *how many*; this bounds *how long*, so a tick
    /// cannot be stretched by a diagnostic channel however badly the machine is behaving.
    ///
    /// Never produced by [`plan_probes`] — the budget is wall time, which the core does not read
    /// (Time is data). The shell measures it around its own reads and reports the elapsed
    /// milliseconds here, so the report can say what was spent rather than only that something
    /// was. Like [`Self::CapReached`], a deferral and not a starvation: the next tick's rotation
    /// starts after the last pane actually read.
    BudgetSpent {
        /// How many milliseconds this tick had already spent reading screens when this pane's
        /// turn came, as measured by the shell.
        millis: i64,
    },
}

/// Which panes this tick reads, which it does not, and why — the whole cost decision as data.
///
/// Total over the tick's Cards: every Card in [`Derived::cards`] appears exactly once, in either
/// [`Self::probe`] or [`Self::declined`]. `gentle doctor` prints it as a census, which is what makes
/// "why was this pane not read?" answerable without a debugger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenProbePlan {
    /// The panes to read, in the order to read them (the rotation's own order).
    pub probe: Vec<ScreenProbe>,
    /// Every other Card, with the reason it was passed over: the ones that could never be probed
    /// first, in render order, then the ones this tick's cap deferred. Two groups rather than one
    /// render-ordered list, deliberately — "not eligible" and "eligible, come back next tick" are
    /// different news, and a report that interleaved them would read as one.
    pub declined: Vec<(CardId, NotProbed)>,
}

/// Decides which of this tick's Cards are worth a `get-text`, capped and rotated.
///
/// Eligible iff all three hold, in this order — the same order [`NotProbed`] names them, so a
/// declined Card reports the *first* thing that ruled it out:
///
/// 1. its Harness is one the rule engine reads ([`probed_by_rules`]) — Claude Code, and only
///    Claude Code, which is the whole of intent A6;
/// 2. Rule V verified a pane for it this tick;
/// 3. it reads [`CardState::Unknown`] or [`CardState::Busy`] — the two states Rule Tl's two
///    bounded transforms may act on: BLOCKED lifts an eligible `Unknown`, IDLE ends a stale
///    reported `Busy` (`ADR-0030`). A stale-Busy Card is therefore probed *while it is still
///    wrong*, which is the point: the reading that would correct it has to be paid for.
///
/// `after` is the last Card the previous tick probed. When it is still eligible, this tick starts
/// with the one after it and wraps; when it is gone (its Session ended, its state resolved) the
/// rotation restarts at the top. That is a bounded unfairness by construction — the eligible set
/// itself changed — and it is preferred to remembering an index into a list that is rebuilt every
/// tick.
///
/// `cap` is a parameter rather than a constant read here so a test can pin the rotation with two;
/// production passes [`SCREEN_PROBES_PER_TICK`].
#[must_use]
pub fn plan_probes(derived: &Derived, after: Option<&CardId>, cap: usize) -> ScreenProbePlan {
    let mut eligible: Vec<ScreenProbe> = Vec::new();
    let mut declined: Vec<(CardId, NotProbed)> = Vec::new();
    for card in &derived.cards {
        match eligibility(card) {
            Ok(probe) => eligible.push(probe),
            Err(reason) => declined.push((card.id.clone(), reason)),
        }
    }

    let start = after
        .and_then(|card| eligible.iter().position(|probe| &probe.card == card))
        .map_or(0, |found| found + 1);
    let taken = cap.min(eligible.len());
    let mut probe: Vec<ScreenProbe> = Vec::with_capacity(taken);
    for step in 0..taken {
        // `eligible` is non-empty whenever `taken > 0`, so the modulus is defined; written as an
        // index rather than `.cycle()` so the wrap is visible.
        let at = (start + step) % eligible.len();
        probe.push(eligible[at].clone());
    }
    for left in eligible {
        if !probe.iter().any(|chosen| chosen.card == left.card) {
            declined.push((left.card, NotProbed::CapReached));
        }
    }
    ScreenProbePlan { probe, declined }
}

/// One Card's eligibility, as the three-clause gate [`plan_probes`] documents.
fn eligibility(card: &Card) -> Result<ScreenProbe, NotProbed> {
    // Exhaustive `HarnessKind` match, no `_` arm: a fourth Harness must decide here whether the
    // rule engine reads its screen, exactly as the engine's own harness gate does — the two facts
    // are one decision, spelled twice so neither can drift from the other unnoticed.
    match probed_by_rules(card.id.harness) {
        ReadByRules::Yes => {}
        ReadByRules::No => {
            return Err(NotProbed::NoSignature {
                harness: card.id.harness,
            });
        }
    }
    let Some(pane) = &card.pane else {
        return Err(NotProbed::PaneNotVerified);
    };
    // Exhaustive, no `_` arm: a new `CardState` must decide whether a screen may move it, and the
    // answer is yes only for the two states Rule Tl's transforms are bounded to (`ADR-0030`).
    match card.state {
        CardState::Unknown | CardState::Busy => Ok(ScreenProbe {
            card: card.id.clone(),
            pane: pane.clone(),
        }),
        CardState::Dead | CardState::Waiting | CardState::Idle | CardState::Done => {
            Err(NotProbed::StateIsKnown { state: card.state })
        }
    }
}

/// Whether the rule engine has rule files for one Harness — the same gate `reconcile`'s Rule Tl
/// applies, so no Card is ever probed for a screen nothing reads.
///
/// Claude Code only in this arc (intent A6, `ADR-0030`): opencode reports its own state through
/// its TUI plugin and omp through its title grammar, and a rule file for either is escalation
/// material, not a TODO.
#[must_use]
pub const fn probed_by_rules(harness: HarnessKind) -> ReadByRules {
    match harness {
        HarnessKind::ClaudeCode => ReadByRules::Yes,
        HarnessKind::Opencode | HarnessKind::Omp => ReadByRules::No,
    }
}

/// [`probed_by_rules`]'s answer, named so the two arms read as the decision they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadByRules {
    /// The engine has rule files for this Harness; its screens are worth reading.
    Yes,
    /// It has none, so every reading would be a spawn spent on nothing.
    No,
}

#[cfg(test)]
mod tests {
    use super::{NotProbed, SCREEN_PROBES_PER_TICK, plan_probes};
    use crate::domain::{
        Card, CardId, CardLineage, CardState, CryptId, HarnessKind, PaneId, SessionId, StateReason,
        TickId, VerifiedPane,
    };
    use crate::reconcile::Derived;

    /// The empirical basis, included at **compile time** from the capture itself — never read from
    /// a path at run time, and never copied into a second file that could drift from it.
    const CAPTURE: &str =
        include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

    /// The capture's own separator: everything after it is the screen, byte for byte.
    const CAPTURE_SEPARATOR: &str = "# -------";

    /// The captured screen alone, with the file's `#` header stripped exactly where the file says
    /// it ends.
    ///
    /// Falls back to the whole file if the separator is ever removed: the header is prose that
    /// matches nothing, so the tests below stay honest either way rather than panicking about a
    /// comment line.
    fn captured_dialog() -> &'static str {
        match CAPTURE.split_once(CAPTURE_SEPARATOR) {
            Some((_header, body)) => body.split_once('\n').map_or(body, |(_rest, screen)| screen),
            None => CAPTURE,
        }
    }

    #[test]
    fn the_real_captured_permission_dialog_corroborates_waiting() {
        // Migrated in place (Q16, Q19 seq 5 (c)): the capture is evaluated by the core engine over
        // a one-rule BLOCKED Claude test set. `agentlemancer-core` parses no TOML, so the shipped
        // manifest's recognition of this same capture is criteria 13 and 39, not this test.
        use crate::rules::{
            Channel, Gate, Matcher, PaneSurface, Region, Rule, RuleIndex, RuleMatch, RuleOutcome,
            RuleSet,
        };
        let rules = RuleSet::new(vec![Rule {
            id: "test_dialog".to_owned(),
            outcome: RuleOutcome::Blocked,
            priority: 0,
            region: Region::WholeRecent,
            gate: Gate {
                matchers: vec![Matcher::Contains("do you want to proceed?".to_owned())],
                ..Gate::default()
            },
            visible: crate::rules::Visibility {
                idle: false,
                blocker: true,
                working: false,
            },
            skip_state_update: false,
            word: None,
        }]);
        let found = rules.evaluate(&PaneSurface {
            title: None,
            screen: Some(captured_dialog()),
        });
        assert_eq!(
            found,
            Some(RuleMatch {
                rule: RuleIndex::new(0),
                outcome: RuleOutcome::Blocked,
                channel: Channel::Screen,
                skip_state_update: false,
                word: None,
            })
        );
    }

    // -- the probe plan --------------------------------------------------------------------

    fn card(session: &str, harness: HarnessKind, state: CardState, pane: Option<u64>) -> Card {
        let id = CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        };
        Card {
            id,
            state,
            reason: StateReason::NeverSignalled,
            cause: None,
            pane: pane.map(|pane| VerifiedPane::for_test(PaneId::new(pane), TickId::new(1))),
            agent: None,
            title: session.to_owned(),
            folder: std::path::PathBuf::from("/tmp"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: CardLineage::default(),
        }
    }

    fn derived(cards: Vec<Card>) -> Derived {
        Derived {
            tick: TickId::new(1),
            crypts: vec![crate::domain::Crypt {
                id: CryptId::new(std::path::PathBuf::from("/tmp")),
                title: "tmp".to_owned(),
                cards: cards.iter().map(|card| card.id.clone()).collect(),
                kind: crate::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            }],
            cards,
            hidden_crypts: Vec::new(),
        }
    }

    #[test]
    fn only_unknown_or_busy_claude_cards_with_a_pane_are_worth_a_process_spawn() {
        let plan = plan_probes(
            &derived(vec![
                card(
                    "unknown-with-pane",
                    HarnessKind::ClaudeCode,
                    CardState::Unknown,
                    Some(7),
                ),
                card("busy", HarnessKind::ClaudeCode, CardState::Busy, Some(8)),
                card(
                    "unknown-no-pane",
                    HarnessKind::ClaudeCode,
                    CardState::Unknown,
                    None,
                ),
                card(
                    "opencode",
                    HarnessKind::Opencode,
                    CardState::Unknown,
                    Some(9),
                ),
                card("dead", HarnessKind::ClaudeCode, CardState::Dead, None),
            ]),
            None,
            SCREEN_PROBES_PER_TICK,
        );

        assert_eq!(plan.probe.len(), 2);
        assert_eq!(plan.probe[0].pane.pane(), PaneId::new(7));
        assert_eq!(plan.probe[1].pane.pane(), PaneId::new(8));
        let reasons: Vec<&NotProbed> = plan.declined.iter().map(|(_card, why)| why).collect();
        assert_eq!(
            reasons,
            vec![
                &NotProbed::PaneNotVerified,
                &NotProbed::NoSignature {
                    harness: HarnessKind::Opencode
                },
                // A Dead Card with no pane: two things rule it out, and the *first* gate that
                // fires is the one reported, so it reads as the missing pane rather than as the
                // state. Deliberate — a reader chasing "why was this not read?" wants the cheapest
                // true answer, and a Dead Card has no pane to read by definition.
                &NotProbed::PaneNotVerified,
            ]
        );
    }

    #[test]
    fn every_card_appears_exactly_once_in_the_plan() {
        let cards = vec![
            card("a", HarnessKind::ClaudeCode, CardState::Unknown, Some(1)),
            card("b", HarnessKind::ClaudeCode, CardState::Idle, Some(2)),
            card("c", HarnessKind::Opencode, CardState::Unknown, Some(3)),
        ];
        let plan = plan_probes(&derived(cards.clone()), None, 1);
        let mut named: Vec<String> = plan
            .probe
            .iter()
            .map(|probe| probe.card.session.as_str().to_owned())
            .chain(
                plan.declined
                    .iter()
                    .map(|(card, _why)| card.session.as_str().to_owned()),
            )
            .collect();
        named.sort();
        assert_eq!(named, vec!["a", "b", "c"]);
    }

    #[test]
    fn a_bound_cap_rotates_rather_than_starving_the_same_card_forever() {
        let world = derived(vec![
            card("one", HarnessKind::ClaudeCode, CardState::Unknown, Some(1)),
            card("two", HarnessKind::ClaudeCode, CardState::Unknown, Some(2)),
            card(
                "three",
                HarnessKind::ClaudeCode,
                CardState::Unknown,
                Some(3),
            ),
        ]);

        let first = plan_probes(&world, None, 2);
        assert_eq!(panes(&first), vec![1, 2]);
        assert_eq!(
            first.declined,
            vec![(
                CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new("three".to_owned()),
                },
                NotProbed::CapReached
            )]
        );

        let second = plan_probes(&world, first.probe.last().map(|probe| &probe.card), 2);
        assert_eq!(panes(&second), vec![3, 1]);

        let third = plan_probes(&world, second.probe.last().map(|probe| &probe.card), 2);
        assert_eq!(panes(&third), vec![2, 3]);
    }

    #[test]
    fn a_cursor_naming_a_card_that_is_gone_restarts_the_rotation() {
        let world = derived(vec![card(
            "one",
            HarnessKind::ClaudeCode,
            CardState::Unknown,
            Some(1),
        )]);
        let vanished = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("gone".to_owned()),
        };
        assert_eq!(panes(&plan_probes(&world, Some(&vanished), 2)), vec![1]);
    }

    #[test]
    fn a_tick_with_nothing_to_corroborate_spawns_no_process() {
        let world = derived(vec![card(
            "busy",
            HarnessKind::ClaudeCode,
            CardState::Idle,
            Some(1),
        )]);
        assert!(
            plan_probes(&world, None, SCREEN_PROBES_PER_TICK)
                .probe
                .is_empty(),
            "expected an empty result"
        );
    }

    // -- Q18 seq 2 eligibility, additive arms (Q19 seq 5 (g)) ---------------------------------

    fn declined_reason(card: Card) -> Option<NotProbed> {
        let plan = plan_probes(&derived(vec![card]), None, SCREEN_PROBES_PER_TICK);
        assert!(plan.probe.is_empty(), "expected no probe");
        plan.declined.into_iter().next().map(|(_card, why)| why)
    }

    #[test]
    fn idle_waiting_and_done_claude_cards_with_a_pane_decline_with_their_state() {
        for state in [CardState::Idle, CardState::Waiting, CardState::Done] {
            assert_eq!(
                declined_reason(card("s", HarnessKind::ClaudeCode, state, Some(3))),
                Some(NotProbed::StateIsKnown { state }),
                "{state:?}"
            );
        }
    }

    #[test]
    fn an_omp_card_with_a_pane_is_never_screen_probed() {
        for state in [CardState::Unknown, CardState::Busy] {
            assert_eq!(
                declined_reason(card("o", HarnessKind::Omp, state, Some(4))),
                Some(NotProbed::NoSignature {
                    harness: HarnessKind::Omp
                }),
                "{state:?}"
            );
        }
    }

    #[test]
    fn a_busy_claude_card_with_no_pane_has_no_screen_to_read() {
        assert_eq!(
            declined_reason(card("b", HarnessKind::ClaudeCode, CardState::Busy, None)),
            Some(NotProbed::PaneNotVerified)
        );
    }

    fn panes(plan: &super::ScreenProbePlan) -> Vec<u64> {
        plan.probe
            .iter()
            .map(|probe| probe.pane.pane().as_u64())
            .collect()
    }
}
