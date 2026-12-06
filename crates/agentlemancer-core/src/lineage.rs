//! `lineage`: the pure resolution of **Lineage** — which Session continues which, and therefore
//! which Sessions are **Superseded** (CONTEXT.md "Lineage", "Superseded"; `ADR-0012`).
//!
//! No I/O, no clock, no randomness. The bytes are read by the Harness's adapter, which
//! hands this module [`LineageFacts`] — one per Session it could read — and this module decides
//! nothing else than what those facts *prove*.
//!
//! # Why a lineage exists at all
//!
//! Claude Code's transcripts are append-only and a compaction never splits one (four
//! `compact_boundary` records were observed inside a single 12MB transcript on the 2026-08-11
//! probe). What *does* create a second file is a **fork with copy**: the successor's transcript
//! opens with a verbatim copy of the predecessor's live context window, and from then on the two
//! files grow independently. Both are Sessions, both are resumable, and only the newest one is the
//! conversation the user thinks they are in — so without this module the sidebar grows one more
//! Card every time a session is backgrounded, and the user has to guess which of five identically
//! titled Cards is the live one.
//!
//! # The predicate, and why the obvious signal is not it
//!
//! A copied record carries the predecessor's id in a `snake_case` `session_id` field while the
//! camelCase `sessionId` is rewritten to the successor's own. That field is a **candidate generator and
//! nothing more**, because it has two verified false positives (`ADR-0012`):
//!
//! - `/clear` opens a new transcript that stamps the *old* id on its first records while sharing
//!   **zero** record uuids with it. That is a sibling, not a continuation — nothing was copied.
//! - A cross-session message injection plants one foreign `session_id` in the middle of an
//!   otherwise unrelated file.
//!
//! `version` and `sessionKind` are rewritten on copy as well, so they lie about the original, and
//! not every copied record carries `session_id` at all. **The authority is uuid overlap**:
//!
//! > **B continues A** ⟺ B's first uuid-bearing record's uuid **exists in A**, *and* B's last
//! > uuid **does not exist in A**.
//!
//! The second clause is load-bearing rather than decorative: one real predecessor on the probe
//! machine had been copied into its successor *in its entirety*, which makes the first clause symmetric — both
//! files' first uuids live in the other. The last-uuid clause is what breaks the tie, and it is
//! what makes "B has at least one record A lacks" checkable from two strings instead of two full
//! parses.
//!
//! [`Presence`] carries the two answers, [`Continuation`] applies the predicate, and neither is
//! ever guessed: an answer the adapter could not determine — a scan that hit its cap, a file that
//! could not be read — yields [`Continuation::Unprovable`], which links nothing. **Lineage is
//! proven or absent, never inferred** (prime directive: never lie about state; an invented link
//! would hide a Card the user can still resume).
//!
//! # What resolution refuses to decide
//!
//! Three shapes are left alone rather than guessed at, in the same spirit as **Contested**
//! (CONTEXT.md): agentlemancer does not pick which of two answers is the user's.
//!
//! - **Ambiguity.** A Session that more than one candidate confirms as its predecessor gets no
//!   link at all ([`LineageResolution::is_ambiguous`]).
//! - **Branching.** A Session that more than one other Session was proven to continue is
//!   **Superseded** — twice over — but is folded behind neither of them
//!   ([`LineageResolution::is_branched`]): a Card is 1:1 with a Session and cannot be in two
//!   places, and choosing one line over the other would be agentlemancer inventing a history.
//! - **A missing ancestor.** Old transcripts are reaped by Claude Code itself — `history.jsonl`
//!   on the probe machine referenced files that no longer exist — so a predecessor id whose file
//!   is gone is the *normal* case, not an error. The adapter records it as
//!   [`LineageFacts::rooted_here`] and the line simply begins here.
//!
//! # Termination
//!
//! These are another harness's files and they change under us by design; a truncated or
//! hand-edited transcript could describe a cycle. The walk therefore carries a visited set *and*
//! [`MAX_LINEAGE_HOPS`]. Both are safe by construction rather than by luck: a cycle contains no
//! Session that nothing continues, so it produces no head and folds nothing, and a line longer
//! than the cap simply stops folding past the cap — the Cards beyond it keep their own rows. The
//! failure mode of this module is *less* folding, never a hidden Card.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::CardId;

/// How deep one lineage walk may go before it stops folding.
///
/// Not a correctness bound — the visited set already makes the walk terminate — but a bound on
/// how much of the sidebar one head may swallow. A real line is a handful of forks deep; a
/// hundred is a transcript tree that has gone wrong, and the honest response to that is to stop
/// hiding Cards, not to hide more of them. Ancestors past the cap keep their own rows and their
/// **Superseded** badge, so nothing disappears (module docs, "Termination").
pub const MAX_LINEAGE_HOPS: usize = 64;

/// Whether one uuid was found in one candidate predecessor's file.
///
/// Three answers, and the third is not a shade of the other two: an adapter that could not read
/// the file, or whose bounded scan gave up before the end, knows *nothing* about that uuid and
/// says so. [`Continuation`] treats it as evidence for no link rather than against one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Presence {
    /// The uuid was found in the candidate's bytes.
    Present,
    /// The candidate's bytes were read to the end and the uuid was not in them.
    Absent,
    /// The question was not answered — an unreadable file, or a scan that hit its own cap.
    /// Never a soft "probably not": it links nothing, and it refutes nothing.
    Undetermined,
}

/// What [`LineageCandidate`]'s two [`Presence`] answers prove about one predecessor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Continuation {
    /// The uuid-overlap predicate holds: this Session continues the candidate, and the candidate
    /// is therefore **Superseded**.
    Confirmed,
    /// The predicate is positively contradicted — either the first uuid is not in the candidate
    /// at all (they share no history: the `/clear` sibling and the injected-id trap both land
    /// here), or the last uuid *is* (this Session adds nothing the candidate does not already
    /// hold, so it continues nothing).
    Refuted,
    /// Neither proven nor contradicted, because at least one answer is
    /// [`Presence::Undetermined`]. Links nothing (module docs: proven or absent, never guessed).
    Unprovable,
}

/// One candidate predecessor of a Session, with the two byte-level answers the adapter found.
///
/// The adapter names the candidate; it never decides. Both fields answer "is *this Session's*
/// uuid in *the candidate's* file" — never the other way round, which is the asymmetry the whole
/// predicate rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageCandidate {
    /// The Session that might be this one's predecessor. Program-qualified, because a Session id
    /// is unique only within its own Harness.
    pub predecessor: CardId,
    /// Whether this Session's **first** uuid-bearing record's uuid was found in `predecessor`'s
    /// file — "we begin inside their history".
    pub first_uuid: Presence,
    /// Whether this Session's **last** uuid was found in `predecessor`'s file — "we have added
    /// nothing they lack". Confirmation needs this to be [`Presence::Absent`], which is what
    /// separates a continuation from a file that was copied whole.
    pub last_uuid: Presence,
}

impl LineageCandidate {
    /// The predicate, applied. The single place the two answers become a verdict.
    #[must_use]
    pub const fn continuation(&self) -> Continuation {
        match (self.first_uuid, self.last_uuid) {
            (Presence::Present, Presence::Absent) => Continuation::Confirmed,
            (Presence::Absent, Presence::Present | Presence::Absent | Presence::Undetermined)
            | (Presence::Present | Presence::Undetermined, Presence::Present) => {
                Continuation::Refuted
            }
            (Presence::Present, Presence::Undetermined)
            | (Presence::Undetermined, Presence::Absent | Presence::Undetermined) => {
                Continuation::Unprovable
            }
        }
    }
}

/// Everything one Session's own file says about where it came from.
///
/// Produced by the Harness's adapter, one per Session it could read; a harness whose
/// Sessions have no lineage at all (opencode: compaction is strictly in place, one Session id
/// forever — `ADR-0012`) produces none, which is a positive statement that there is nothing to
/// resolve rather than a gap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineageFacts {
    /// The Session these facts are about.
    pub id: CardId,
    /// Every predecessor this Session's own bytes named, with the answers that decide each one.
    /// Empty is the ordinary case: most Sessions name nobody.
    pub candidates: Vec<LineageCandidate>,
    /// `true` when this Session's bytes named a predecessor whose **file no longer exists**, so
    /// the line is rooted here and the ancestor is unavailable.
    ///
    /// Not an error and not a degradation notice: Claude Code reaps old transcripts, so this is
    /// the expected end of most real lineages. It is carried because "we know there was more, and
    /// it is gone" is a different fact from "this Session names nobody", and `gentle doctor` says
    /// which one it found.
    pub rooted_here: bool,
}

/// Who continues whom, across every Harness's facts for one tick.
///
/// Derived fresh every tick from files that are re-read every tick — nothing here is persisted
/// (`ADR-0012`: lineage is a fact about the world, and remembering it would let a deleted
/// transcript keep a Card hidden forever).
///
/// `Default` is the honest empty answer: nothing continues anything, which is what a tick with no
/// facts proves.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineageResolution {
    /// head → its ancestors, nearest first. Only heads with at least one ancestor appear.
    lines: BTreeMap<CardId, Vec<CardId>>,
    /// ancestor → the head that owns it. The inverse of `lines`, and the reason no Session can
    /// be folded under two heads.
    head_of: BTreeMap<CardId, CardId>,
    /// Every Session at least one other Session was **proven** to continue.
    superseded: BTreeSet<CardId>,
    /// Sessions more than one confirmed continuation exists for.
    branched: BTreeSet<CardId>,
    /// Sessions more than one candidate was confirmed *as the predecessor of*.
    ambiguous: BTreeSet<CardId>,
    /// Sessions whose named predecessor's file is gone.
    rooted_here: BTreeSet<CardId>,
}

impl LineageResolution {
    /// The ancestors folded behind `head`, nearest first — empty for a Session that heads
    /// nothing, and for every Session that is itself folded.
    ///
    /// A single **line**, by construction: every Session here has exactly one continuation and
    /// belongs to exactly one head. Branched and ambiguous Sessions are absent (module docs, "What
    /// resolution refuses to decide").
    #[must_use]
    pub fn ancestors(&self, head: &CardId) -> &[CardId] {
        self.lines.get(head).map_or(&[], Vec::as_slice)
    }

    /// The head of `session`'s line, or `None` when it *is* a head (or stands alone).
    ///
    /// Never `Some` for two different heads: this is a map, which is what makes "a Card appears
    /// in exactly one place" a type-level fact rather than a rendering convention.
    #[must_use]
    pub fn head_of(&self, session: &CardId) -> Option<&CardId> {
        self.head_of.get(session)
    }

    /// Whether at least one other Session was proven to continue `session` — the **Superseded**
    /// badge (CONTEXT.md).
    ///
    /// A relation, never a state: a Superseded Session can be Busy, Waiting, Idle, Dead, or
    /// Unknown like any other, and can be alive at the same time as its own continuation (two
    /// live processes sharing one lineage prefix was observed directly, 2026-08-11).
    #[must_use]
    pub fn is_superseded(&self, session: &CardId) -> bool {
        self.superseded.contains(session)
    }

    /// Whether more than one Session was proven to continue `session`, which is why it is
    /// **Superseded** and folded behind none of them.
    #[must_use]
    pub fn is_branched(&self, session: &CardId) -> bool {
        self.branched.contains(session)
    }

    /// Whether more than one candidate was confirmed as `session`'s predecessor, which is why it
    /// continues none of them.
    #[must_use]
    pub fn is_ambiguous(&self, session: &CardId) -> bool {
        self.ambiguous.contains(session)
    }

    /// Whether `session` named a predecessor whose file is gone — the line is rooted here and the
    /// ancestor is unavailable ([`LineageFacts::rooted_here`]).
    #[must_use]
    pub fn is_rooted_here(&self, session: &CardId) -> bool {
        self.rooted_here.contains(session)
    }

    /// Every head that has at least one ancestor, in id order.
    #[must_use]
    pub fn heads(&self) -> Vec<CardId> {
        self.lines.keys().cloned().collect()
    }
}

/// Resolves one tick's [`LineageFacts`] into who continues whom.
///
/// Pure, total, and deterministic: `facts` is read as a *set*, so the order the shell gathered
/// the programs in cannot change the answer, and no input — duplicates, self-references, cycles,
/// candidates naming Sessions that are not in `facts` — produces a panic or a Session folded in
/// two places.
///
/// The rules, in order:
///
/// 1. A candidate links only when [`LineageCandidate::continuation`] is
///    [`Continuation::Confirmed`], its `predecessor` is a Session `facts` actually describes, and
///    it is not the Session itself. Everything else is no link.
/// 2. A Session with more than one confirmed candidate is **ambiguous** and gets none.
/// 3. A Session more than one other Session confirmed as *its* predecessor is **branched**: it
///    stays **Superseded** but its links are dropped, so it heads its own line instead of being
///    folded under an arbitrary one of its continuations.
/// 4. What survives is a forest of lines. A head is a Session nothing continues; its ancestors
///    are the walk back from it, bounded by [`MAX_LINEAGE_HOPS`] and a visited set.
///
/// Duplicate facts for one Session are absorbed: the **first** entry for an id wins, and later
/// ones are ignored rather than merged, because two disagreeing descriptions of one file are
/// exactly the situation where picking a blend would invent a third.
#[must_use]
pub fn resolve(facts: &[LineageFacts]) -> LineageResolution {
    let mut known: BTreeMap<CardId, &LineageFacts> = BTreeMap::new();
    for fact in facts {
        known.entry(fact.id.clone()).or_insert(fact);
    }

    let mut resolution = LineageResolution::default();
    let mut predecessor_of: BTreeMap<CardId, CardId> = BTreeMap::new();
    let mut continuations: BTreeMap<CardId, BTreeSet<CardId>> = BTreeMap::new();

    for (id, fact) in &known {
        if fact.rooted_here {
            resolution.rooted_here.insert((*id).clone());
        }
        let confirmed: BTreeSet<CardId> = fact
            .candidates
            .iter()
            .filter(|candidate| candidate.continuation() == Continuation::Confirmed)
            .map(|candidate| candidate.predecessor.clone())
            .filter(|predecessor| predecessor != id)
            .filter(|predecessor| known.contains_key(predecessor))
            .collect();

        match confirmed.len() {
            0 => {}
            1 => {
                for predecessor in confirmed {
                    resolution.superseded.insert(predecessor.clone());
                    continuations
                        .entry(predecessor.clone())
                        .or_default()
                        .insert((*id).clone());
                    predecessor_of.insert((*id).clone(), predecessor);
                }
            }
            _ => {
                // Rule 2: more than one confirmed predecessor. Each of them really is superseded
                // — something demonstrably continues it — but this Session continues none of
                // them, because agentlemancer will not pick which history is the user's.
                resolution.ambiguous.insert((*id).clone());
                for predecessor in confirmed {
                    resolution.superseded.insert(predecessor.clone());
                    continuations
                        .entry(predecessor)
                        .or_default()
                        .insert((*id).clone());
                }
            }
        }
    }

    // Rule 3: drop every link into a Session more than one Session continues.
    for (predecessor, successors) in &continuations {
        if successors.len() > 1 {
            resolution.branched.insert(predecessor.clone());
            for successor in successors {
                predecessor_of.remove(successor);
            }
        }
    }

    // Rule 4: a head is a Session nothing (still-linked) continues.
    let continued: BTreeSet<CardId> = predecessor_of.values().cloned().collect();
    for id in known.keys() {
        if continued.contains(id) {
            continue;
        }
        let mut ancestors = Vec::new();
        let mut visited: BTreeSet<CardId> = BTreeSet::new();
        visited.insert(id.clone());
        let mut cursor = id.clone();
        while ancestors.len() < MAX_LINEAGE_HOPS {
            let Some(next) = predecessor_of.get(&cursor) else {
                break;
            };
            if !visited.insert(next.clone()) {
                break; // a fabricated cycle; stop rather than walk it twice
            }
            ancestors.push(next.clone());
            resolution.head_of.insert(next.clone(), id.clone());
            cursor = next.clone();
        }
        if !ancestors.is_empty() {
            resolution.lines.insert(id.clone(), ancestors);
        }
    }

    resolution
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{HarnessKind, SessionId};

    fn card(id: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(id.to_owned()),
        }
    }

    /// A Session that continues `predecessor`: its first uuid is in there, its last is not.
    fn continues(predecessor: &str) -> LineageCandidate {
        LineageCandidate {
            predecessor: card(predecessor),
            first_uuid: Presence::Present,
            last_uuid: Presence::Absent,
        }
    }

    fn facts(id: &str, candidates: Vec<LineageCandidate>) -> LineageFacts {
        LineageFacts {
            id: card(id),
            candidates,
            rooted_here: false,
        }
    }

    fn alone(id: &str) -> LineageFacts {
        facts(id, Vec::new())
    }

    #[test]
    fn the_fork_pair_folds_the_predecessor_behind_the_successor() {
        // The observed shape: a backgrounded session copies its live context window into a new
        // file, which then grows on its own.
        let resolved = resolve(&[
            alone("predecessor"),
            facts("successor", vec![continues("predecessor")]),
        ]);

        assert_eq!(
            resolved.ancestors(&card("successor")),
            [card("predecessor")]
        );
        assert_eq!(
            resolved.head_of(&card("predecessor")),
            Some(&card("successor"))
        );
        assert!(resolved.is_superseded(&card("predecessor")));
        assert!(!resolved.is_superseded(&card("successor")));
        assert!(
            resolved.ancestors(&card("predecessor")).is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn a_predecessor_copied_in_its_entirety_is_still_the_predecessor() {
        // The real pair where the first-uuid clause is symmetric — both files begin inside the
        // other's history. Only the last-uuid clause separates them, which is why it exists.
        let predecessor_sees_successor = LineageCandidate {
            predecessor: card("successor"),
            first_uuid: Presence::Present,
            last_uuid: Presence::Present,
        };
        let resolved = resolve(&[
            facts("predecessor", vec![predecessor_sees_successor]),
            facts("successor", vec![continues("predecessor")]),
        ]);

        assert_eq!(
            resolved.ancestors(&card("successor")),
            [card("predecessor")]
        );
        assert!(
            resolved.ancestors(&card("predecessor")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("successor")));
    }

    #[test]
    fn the_clear_sibling_trap_shares_the_id_and_no_history_at_all() {
        // `/clear` opens a new file that stamps the OLD session id on its first records while
        // sharing zero record uuids with it. The candidate is generated and then refuted.
        let sibling = LineageCandidate {
            predecessor: card("original"),
            first_uuid: Presence::Absent,
            last_uuid: Presence::Absent,
        };
        assert_eq!(sibling.continuation(), Continuation::Refuted);

        let resolved = resolve(&[alone("original"), facts("cleared", vec![sibling])]);

        assert!(
            resolved.ancestors(&card("cleared")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("original")));
        assert_eq!(resolved.head_of(&card("original")), None);
    }

    #[test]
    fn an_injected_foreign_session_id_links_nothing() {
        // One foreign `session_id` planted mid-file by a cross-session message injection: the
        // two files share no uuid, so the same refutation catches it.
        let injected = LineageCandidate {
            predecessor: card("stranger"),
            first_uuid: Presence::Absent,
            last_uuid: Presence::Absent,
        };
        let resolved = resolve(&[alone("stranger"), facts("victim", vec![injected])]);

        assert!(
            resolved.ancestors(&card("victim")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("stranger")));
    }

    #[test]
    fn an_undetermined_answer_proves_nothing_and_links_nothing() {
        let gave_up = LineageCandidate {
            predecessor: card("huge"),
            first_uuid: Presence::Present,
            last_uuid: Presence::Undetermined,
        };
        assert_eq!(gave_up.continuation(), Continuation::Unprovable);

        let resolved = resolve(&[alone("huge"), facts("maybe-successor", vec![gave_up])]);

        assert!(
            resolved.ancestors(&card("maybe-successor")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("huge")));
    }

    #[test]
    fn a_missing_ancestor_roots_the_line_here_rather_than_failing() {
        // Claude Code reaps old transcripts: a named predecessor whose file is gone is normal.
        let orphan = LineageFacts {
            id: card("successor"),
            candidates: Vec::new(),
            rooted_here: true,
        };
        let resolved = resolve(&[orphan]);

        assert!(resolved.is_rooted_here(&card("successor")));
        assert!(
            resolved.ancestors(&card("successor")).is_empty(),
            "expected an empty result"
        );
        assert_eq!(resolved.head_of(&card("successor")), None);
    }

    #[test]
    fn a_candidate_naming_a_session_that_is_not_in_the_facts_links_nothing() {
        let resolved = resolve(&[facts("successor", vec![continues("vanished")])]);

        assert!(
            resolved.ancestors(&card("successor")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("vanished")));
    }

    #[test]
    fn a_line_of_three_folds_nearest_first_behind_one_head() {
        let resolved = resolve(&[
            alone("oldest"),
            facts("middle", vec![continues("oldest")]),
            facts("newest", vec![continues("middle")]),
        ]);

        assert_eq!(
            resolved.ancestors(&card("newest")),
            [card("middle"), card("oldest")]
        );
        assert_eq!(resolved.head_of(&card("oldest")), Some(&card("newest")));
        assert_eq!(resolved.head_of(&card("middle")), Some(&card("newest")));
        assert_eq!(resolved.heads(), [card("newest")]);
    }

    #[test]
    fn a_session_continued_twice_is_superseded_and_folded_behind_neither() {
        let resolved = resolve(&[
            alone("forked"),
            facts("line-a", vec![continues("forked")]),
            facts("line-b", vec![continues("forked")]),
        ]);

        assert!(resolved.is_superseded(&card("forked")));
        assert!(resolved.is_branched(&card("forked")));
        assert_eq!(resolved.head_of(&card("forked")), None);
        assert!(
            resolved.ancestors(&card("line-a")).is_empty(),
            "expected an empty result"
        );
        assert!(
            resolved.ancestors(&card("line-b")).is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn a_branched_ancestor_still_heads_its_own_older_line() {
        let resolved = resolve(&[
            alone("ancient"),
            facts("forked", vec![continues("ancient")]),
            facts("line-a", vec![continues("forked")]),
            facts("line-b", vec![continues("forked")]),
        ]);

        assert_eq!(resolved.ancestors(&card("forked")), [card("ancient")]);
        assert!(resolved.is_superseded(&card("forked")));
        assert!(resolved.is_superseded(&card("ancient")));
        assert_eq!(resolved.head_of(&card("ancient")), Some(&card("forked")));
    }

    #[test]
    fn a_session_with_two_confirmed_predecessors_continues_neither() {
        let resolved = resolve(&[
            alone("one"),
            alone("two"),
            facts("successor", vec![continues("one"), continues("two")]),
        ]);

        assert!(resolved.is_ambiguous(&card("successor")));
        assert!(
            resolved.ancestors(&card("successor")).is_empty(),
            "expected an empty result"
        );
        // Both really are continued by something, so both are honestly Superseded — they are
        // simply folded nowhere.
        assert!(resolved.is_superseded(&card("one")));
        assert!(resolved.is_superseded(&card("two")));
        assert_eq!(resolved.head_of(&card("one")), None);
    }

    #[test]
    fn a_fabricated_cycle_terminates_and_folds_nothing() {
        let resolved = resolve(&[
            facts("a", vec![continues("b")]),
            facts("b", vec![continues("c")]),
            facts("c", vec![continues("a")]),
        ]);

        // Every Session is continued by another, so there is no head and nothing is hidden.
        assert!(resolved.heads().is_empty(), "expected an empty result");
        for id in ["a", "b", "c"] {
            assert!(
                resolved.ancestors(&card(id)).is_empty(),
                "expected an empty result"
            );
            assert_eq!(resolved.head_of(&card(id)), None);
            assert!(resolved.is_superseded(&card(id)));
        }
    }

    #[test]
    fn a_cycle_hanging_off_a_real_head_stops_at_the_first_repeat() {
        // head → a → b → a: the walk must not loop, and must not fold `a` twice.
        let resolved = resolve(&[
            facts("head", vec![continues("a")]),
            facts("a", vec![continues("b")]),
            facts("b", vec![continues("a")]),
        ]);

        // `a` is continued by both `head` and `b`, so it is branched and its links are dropped.
        assert!(resolved.is_branched(&card("a")));
        assert!(
            resolved.ancestors(&card("head")).is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn a_line_longer_than_the_hop_cap_stops_folding_rather_than_hiding_more() {
        let count = MAX_LINEAGE_HOPS + 10;
        let mut all = vec![alone("s0")];
        for index in 1..count {
            all.push(facts(
                &format!("s{index}"),
                vec![continues(&format!("s{}", index - 1))],
            ));
        }
        let head = card(&format!("s{}", count - 1));
        let resolved = resolve(&all);

        assert_eq!(resolved.ancestors(&head).len(), MAX_LINEAGE_HOPS);
        // Nothing beyond the cap is folded, so nothing beyond the cap is hidden.
        assert_eq!(resolved.head_of(&card("s0")), None);
        assert!(resolved.is_superseded(&card("s0")));
    }

    #[test]
    fn a_self_reference_is_not_a_lineage() {
        let resolved = resolve(&[facts("self", vec![continues("self")])]);

        assert!(
            resolved.ancestors(&card("self")).is_empty(),
            "expected an empty result"
        );
        assert!(!resolved.is_superseded(&card("self")));
    }

    #[test]
    fn the_answer_does_not_depend_on_the_order_the_shell_gathered_the_facts_in() {
        let forward = [
            alone("oldest"),
            facts("middle", vec![continues("oldest")]),
            facts("newest", vec![continues("middle")]),
        ];
        let mut backward = forward.clone();
        backward.reverse();

        assert_eq!(resolve(&forward), resolve(&backward));
    }

    #[test]
    fn duplicate_facts_for_one_session_are_absorbed_rather_than_merged() {
        let resolved = resolve(&[
            alone("predecessor"),
            facts("successor", vec![continues("predecessor")]),
            facts("successor", Vec::new()),
        ]);

        assert_eq!(
            resolved.ancestors(&card("successor")),
            [card("predecessor")]
        );
    }

    #[test]
    fn every_presence_pair_has_a_stated_verdict() {
        let all = [Presence::Present, Presence::Absent, Presence::Undetermined];
        for first_uuid in all {
            for last_uuid in all {
                let candidate = LineageCandidate {
                    predecessor: card("p"),
                    first_uuid,
                    last_uuid,
                };
                let verdict = candidate.continuation();
                let confirmed = first_uuid == Presence::Present && last_uuid == Presence::Absent;
                assert_eq!(verdict == Continuation::Confirmed, confirmed);
            }
        }
    }

    #[test]
    fn no_facts_resolve_to_the_empty_answer() {
        assert_eq!(resolve(&[]), LineageResolution::default());
    }
}
