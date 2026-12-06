//! The **Finder** as a spec (CONTEXT.md "Finder"): what one of its two-line cards says about a
//! Session, and what scoping one to a Crypt does and does not narrow.
//!
//! Pure tests — no terminal, no backend, no I/O. The fixture is one sidebar-shaped `Derived`
//! (`proj` with a Busy Card and a Dead worktree Card, `scratch` with an Idle one) against a
//! Catalog that is deliberately *wider* than the sidebar: it also holds a Buried Session, a
//! Session nobody has ever chosen either way, and a Session in a worktree checked out beside its
//! repository rather than beneath it — which is the one thing a folder scope cannot catch, and is
//! pinned here as a known gap rather than left to be discovered.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    Card, CardId, CardState, Crypt, CryptId, HarnessKind, SessionId, StateReason, TickId,
    Timestamp, TrackingState, TrackingStateParts, WorktreeBadge,
};
use agentlemancer_core::finder::FinderSort;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogEntry, CatalogView, CockpitFacts, FinderBadge, FinderCard, FinderPick, FinderRequest,
    FinderScope, FlashTone, KEY_HELP, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices,
    Overlay, Selection, StateSince, UiState, UiView, handle_key, reanchor_finder,
};

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const SCRATCH: &str = "/w/scratch";
/// A worktree *beneath* the repository — the common spelling, and the one a folder scope holds.
const NESTED_WORKTREE: &str = "/w/proj/.worktrees/fix";
/// A worktree *beside* the repository — the spelling a folder scope cannot hold (see
/// [`FinderScope::contains`]).
const SIBLING_WORKTREE: &str = "/w/proj-fix";
/// When the Catalog snapshot was taken. Every age below is measured from this, not from now.
const REFRESHED: i64 = 1_700_000_000_000;

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn opencode(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new(session.to_owned()),
    }
}

fn group_id(folder: &str) -> CryptId {
    CryptId::new(PathBuf::from(folder))
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

fn card(id: CardId, state: CardState, folder: &str, title: &str) -> Card {
    Card {
        id,
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(folder),
        worktree: (folder == NESTED_WORKTREE).then(|| WorktreeBadge::from_untrusted("fix", "fix")),
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: agentlemancer_core::domain::CardLineage::default(),
    }
}

/// One Catalog entry. `age_millis` is how long before the snapshot it was last active, or `None`
/// for a harness that records no trustworthy stamp.
fn entry(
    id: CardId,
    title: &str,
    folder: &str,
    age_millis: Option<i64>,
    raised: bool,
    buried: bool,
) -> CatalogEntry {
    superseded_entry(id, title, folder, age_millis, raised, buried, false)
}

/// [`entry`], with the **Superseded** relation (`ADR-0012`) stated explicitly rather than
/// defaulted, for the tests that are about it.
fn superseded_entry(
    id: CardId,
    title: &str,
    folder: &str,
    age_millis: Option<i64>,
    raised: bool,
    buried: bool,
    superseded: bool,
) -> CatalogEntry {
    CatalogEntry {
        id,
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(folder),
        last_active: age_millis.map(|age| Timestamp::new(REFRESHED - age)),
        standing: standing_of(raised, buried),
        superseded,
    }
}

/// `raised`/`buried` bools, as every test fixture in this file still spells them, folded into the
/// one `Standing` a `CatalogEntry` now carries (M1+L11) — buried wins, matching
/// `TrackingState::from_parts`'s own precedence for the same contradiction.
fn standing_of(raised: bool, buried: bool) -> Option<agentlemancer_core::domain::Standing> {
    if buried {
        Some(agentlemancer_core::domain::Standing::Buried)
    } else if raised {
        Some(agentlemancer_core::domain::Standing::Raised)
    } else {
        None
    }
}

struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    /// The Catalog **before** the shell's first refresh — the value every run of agentlemancer starts
    /// with ([`CatalogView::unloaded`]). The Finder-opening tests below need it, because the
    /// gesture that opens the Finder is the gesture that first fills the Catalog, and what the
    /// UI could see *at that instant* is this.
    cold: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Fixture {
    #[expect(
        clippy::too_many_lines,
        reason = "One fixture's whole world, every tracking part spelled."
    )]
    fn new() -> Self {
        let live = card(
            claude("s-live"),
            CardState::Busy,
            PROJ,
            "refactor the parser",
        );
        let worktree = card(
            opencode("s-worktree"),
            CardState::Dead,
            NESTED_WORKTREE,
            "docs pass",
        );
        let idle = card(claude("s-idle"), CardState::Idle, SCRATCH, "tidy up");

        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: vec![
                    Crypt {
                        id: group_id(PROJ),
                        title: "proj".to_owned(),
                        cards: vec![live.id.clone(), worktree.id.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: Vec::new(),
                    },
                    Crypt {
                        id: group_id(SCRATCH),
                        title: "scratch".to_owned(),
                        cards: vec![idle.id.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: Vec::new(),
                    },
                ],
                cards: vec![live, worktree, idle],
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::from([
                    claude("s-live"),
                    opencode("s-worktree"),
                    claude("s-idle"),
                ]),
                buried: BTreeSet::from([opencode("s-buried")]),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![group_id(PROJ), group_id(SCRATCH)],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: std::collections::BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: CatalogView {
                entries: vec![
                    // Raised, with a Card this tick: state comes from `Derived`.
                    entry(
                        claude("s-live"),
                        "refactor the parser",
                        PROJ,
                        Some(300_000),
                        true,
                        false,
                    ),
                    entry(
                        opencode("s-worktree"),
                        "docs pass",
                        NESTED_WORKTREE,
                        Some(7_200_000),
                        true,
                        false,
                    ),
                    // Buried: in the Catalog, never in the sidebar, and no stamp at all.
                    entry(opencode("s-buried"), "spike", PROJ, None, false, true),
                    // Never chosen either way — most of a real Catalog.
                    entry(
                        claude("s-loose"),
                        "one-off",
                        PROJ,
                        Some(2_419_200_000),
                        false,
                        false,
                    ),
                    // A worktree beside its repository: the folder scope's known gap.
                    entry(
                        claude("s-away"),
                        "hotfix",
                        SIBLING_WORKTREE,
                        Some(86_400_000),
                        false,
                        false,
                    ),
                    entry(claude("s-idle"), "tidy up", SCRATCH, Some(0), true, false),
                ],
                skipped: Vec::new(),
                refreshed_at: Some(Timestamp::new(REFRESHED)),
                home: None,
                enrichment: agentlemancer_core::finder::Enrichment::new(),
            },
            cold: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
        }
    }

    fn view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &[],
            own_pane: None,
            occupants: &[],
            since: &self.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    }

    /// The same frame, but with the Catalog as it stands **before** the shell has refreshed it —
    /// what a gesture that opens the Finder actually sees at the moment it opens it.
    fn cold_view(&self) -> UiView<'_> {
        UiView {
            catalog: &self.cold,
            ..self.view()
        }
    }

    fn cards(&self, query: &str, scope: Option<&FinderScope>) -> Vec<FinderCard> {
        self.catalog.finder_cards(
            &FinderRequest {
                query,
                scope,
                sort: FinderSort::Match,
            },
            &self.derived,
        )
    }
}

fn proj_scope() -> FinderScope {
    FinderScope {
        crypt: group_id(PROJ),
        title: "proj".to_owned(),
    }
}

/// The one Finder card for a Session, or a failure naming what was listed instead.
fn find(cards: &[FinderCard], session: &str) -> FinderCard {
    cards
        .iter()
        .find(|card| card.id.session.as_str() == session)
        .cloned()
        .unwrap_or_else(|| {
            let listed: Vec<&str> = cards.iter().map(|card| card.id.session.as_str()).collect();
            panic!("{session} is not in the Finder; it listed {listed:?}")
        })
}

#[test]
fn the_finder_lists_raised_and_buried_sessions_alike() {
    // CONTEXT.md "Finder": it is the only place a Buried Session can be found and given a Card
    // again, so hiding Buried by default would hide the Sessions it is uniquely for. There is no
    // standing filter this wave, by decision.
    let fixture = Fixture::new();

    let cards = fixture.cards("", None);

    let listed: Vec<&str> = cards.iter().map(|card| card.id.session.as_str()).collect();
    assert_eq!(
        listed,
        vec![
            "s-idle",
            "s-live",
            "s-worktree",
            "s-away",
            "s-loose",
            "s-buried"
        ],
        "every Session, newest first by the same stamp its age tag renders — and the one with no \
         stamp at all last, never interleaved"
    );
    assert_eq!(find(&cards, "s-live").badge, Some(FinderBadge::Raised));
    assert_eq!(find(&cards, "s-buried").badge, Some(FinderBadge::Buried));
    assert_eq!(
        find(&cards, "s-loose").badge,
        None,
        "a Session nobody has ever Raised or buried is badged nothing at all — the two badges \
         are not a binary"
    );
}

#[test]
fn the_finder_is_ordered_newest_first_and_files_every_undated_session_last() {
    // The user's Catalog is mostly old: hundreds of Sessions, a handful of which are today's. The
    // Finder's order is the whole of what makes it usable, and the rule has exactly two halves —
    // newest first by the stamp the age tag itself renders, and "we do not know" *after* every
    // Session that does know, never scattered among them.
    let mut fixture = Fixture::new();
    // Two undated Sessions, so their relative order pins the tie rule as well as the placement:
    // both keep the Catalog's own read order, because the sort is stable.
    fixture.catalog.entries.push(entry(
        claude("s-undated"),
        "no stamp",
        PROJ,
        None,
        false,
        false,
    ));

    let cards = fixture.cards("", None);
    let listed: Vec<&str> = cards.iter().map(|card| card.id.session.as_str()).collect();

    assert_eq!(
        listed,
        vec![
            "s-idle",
            "s-live",
            "s-worktree",
            "s-away",
            "s-loose",
            "s-buried",
            "s-undated"
        ],
        "ascending age is descending recency; the two undated Sessions come last, in read order"
    );
    let ages: Vec<Option<i64>> = cards.iter().map(|card| card.age_millis).collect();
    assert_eq!(
        ages,
        vec![
            Some(0),
            Some(300_000),
            Some(7_200_000),
            Some(86_400_000),
            Some(2_419_200_000),
            None,
            None
        ],
        "the order is the age tag's own stamp, not a second reading of anything"
    );
}

#[test]
fn an_unrefreshed_catalog_orders_nothing_rather_than_calling_everything_new() {
    // Every age is `None` when there is no `refreshed_at` — so this is the one shape where the
    // whole list is undated, and it must come out in the Catalog's own read order rather than
    // shuffled by a sort with nothing to sort on.
    let fixture = Fixture::new();
    let unrefreshed = CatalogView {
        refreshed_at: None,
        ..fixture.catalog.clone()
    };

    let cards = unrefreshed.finder_cards(
        &FinderRequest {
            query: "",
            scope: None,
            sort: FinderSort::Match,
        },
        &fixture.derived,
    );
    let listed: Vec<&str> = cards.iter().map(|card| card.id.session.as_str()).collect();

    assert_eq!(
        listed,
        vec![
            "s-live",
            "s-worktree",
            "s-buried",
            "s-loose",
            "s-away",
            "s-idle"
        ],
        "read order, untouched — and every age `?`, which is what a stable sort on one key leaves"
    );
    assert!(cards.iter().all(|card| card.age_millis.is_none()));
}

#[test]
fn a_session_recorded_as_both_reads_buried_the_way_reconcile_repairs_it() {
    // `reconcile` repairs "tracked and buried at once" to buried. The Finder must read one
    // corrupt record the same way the sidebar will, or it would badge a Session `raised` that is
    // about to stop being shown.
    let contradictory = entry(claude("s-both"), "both", PROJ, None, true, true);

    assert_eq!(contradictory.badge(), Some(FinderBadge::Buried));
}

#[test]
fn a_superseded_session_wears_the_superseded_badge() {
    // ADR-0012: another Session was proven to continue it — most often a Dead ancestor folded
    // behind its head on the sidebar, and findable nowhere else but the Finder.
    let superseded = superseded_entry(claude("s-ancestor"), "old", PROJ, None, false, false, true);

    assert_eq!(superseded.badge(), Some(FinderBadge::Superseded));
}

#[test]
fn an_ordinary_session_never_wears_the_superseded_badge() {
    let ordinary = superseded_entry(claude("s-ordinary"), "new", PROJ, None, true, false, false);

    assert_ne!(
        ordinary.badge(),
        Some(FinderBadge::Superseded),
        "a Session nothing continues wears no Superseded badge, whatever else it wears"
    );
}

#[test]
fn the_superseded_badge_shares_one_slot_with_buried_and_raised_by_precedence() {
    // FinderCard has exactly one badge slot (`Option<FinderBadge>`), the same shape `raised` and
    // `buried` already had — this test pins the precedence decided for the third word to join it:
    // Buried, then Superseded, then Raised.
    let buried_and_superseded = superseded_entry(claude("s-a"), "a", PROJ, None, false, true, true);
    assert_eq!(
        buried_and_superseded.badge(),
        Some(FinderBadge::Buried),
        "Buried outranks Superseded: what the user put out of sight stays the loudest fact"
    );

    let raised_and_superseded = superseded_entry(claude("s-b"), "b", PROJ, None, true, false, true);
    assert_eq!(
        raised_and_superseded.badge(),
        Some(FinderBadge::Superseded),
        "Superseded outranks Raised: the live-ancestor honesty exception (ADR-0012) still needs \
         to say something happened to this conversation, and `raised` already implies it has a \
         Card"
    );
}

#[test]
fn the_finder_carries_the_superseded_badge_through_to_a_card() {
    // End to end through `finder_cards`, not just `CatalogEntry::badge` in isolation — the same
    // join `Raised`/`Buried` are already pinned through by the fixture-level tests above.
    let mut fixture = Fixture::new();
    fixture.catalog.entries.push(superseded_entry(
        claude("s-superseded-row"),
        "background run",
        PROJ,
        Some(60_000),
        false,
        false,
        true,
    ));

    let cards = fixture.cards("", None);

    assert_eq!(
        find(&cards, "s-superseded-row").badge,
        Some(FinderBadge::Superseded)
    );
}

#[test]
fn a_session_with_no_card_this_tick_is_unknown_and_never_guessed_into_dead() {
    // A Buried Session has no Card, so `reconcile` derived no state for it. Unknown is exactly
    // what CONTEXT.md widened Unknown to mean — liveness was never established — and Dead would
    // be the cardinal lie in the one screen a user visits looking for a lost agent that may well
    // still be running.
    let fixture = Fixture::new();

    let cards = fixture.cards("", None);

    assert_eq!(find(&cards, "s-buried").state, CardState::Unknown);
    assert_eq!(find(&cards, "s-loose").state, CardState::Unknown);
    // And a Session that *does* have a Card shows the state the sidebar derived for it, never a
    // second opinion.
    assert_eq!(find(&cards, "s-live").state, CardState::Busy);
    assert_eq!(find(&cards, "s-worktree").state, CardState::Dead);
}

#[test]
fn a_buried_session_reads_unknown_even_while_this_ticks_derived_still_holds_a_card_for_it() {
    // QA, wave 31: for ~one tick after a Bury, the Finder rendered `Dead · buried` — the Bury
    // had landed in `TrackingState` (so the badge was right) while `reconcile` had not yet
    // dropped the Card (so the state was a leftover). The rule the doc always stated is now
    // structural: buried short-circuits to Unknown, whatever `derived` still holds. Every state
    // is checked, not just the one QA happened to see — `Busy · buried` is the same contradiction
    // and a worse lie.
    let fixture = Fixture::new();

    for state in [
        CardState::Dead,
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
        CardState::Done,
    ] {
        let stale = Derived {
            tick: TickId::new(TICK),
            crypts: Vec::new(),
            cards: vec![card(opencode("s-buried"), state, PROJ, "spike")],
            hidden_crypts: Vec::new(),
        };

        let cards = fixture.catalog.finder_cards(
            &FinderRequest {
                query: "",
                scope: None,
                sort: FinderSort::Match,
            },
            &stale,
        );

        let found = find(&cards, "s-buried");
        assert_eq!(
            found.state,
            CardState::Unknown,
            "a buried Session has no Card entitlement, so a Card still on this tick's Derived \
             cannot lend it a state — {state:?} leaked through"
        );
        assert_eq!(
            found.badge,
            Some(FinderBadge::Buried),
            "and the badge that made the pairing a contradiction is still the honest one"
        );
    }
}

#[test]
fn an_age_is_measured_from_the_snapshot_and_absent_whenever_either_stamp_is() {
    // The UI reads no clock: the two stamps it has are the Catalog's own refresh and the
    // harness's own last-activity. Missing either is `None` — never zero, which would claim the
    // Session ran this second.
    let fixture = Fixture::new();

    let cards = fixture.cards("", None);

    assert_eq!(find(&cards, "s-live").age_millis, Some(300_000));
    assert_eq!(find(&cards, "s-worktree").age_millis, Some(7_200_000));
    assert_eq!(
        find(&cards, "s-buried").age_millis,
        None,
        "a program that records no activity stamp yields no age"
    );

    let unloaded = CatalogView::unloaded();
    assert!(
        unloaded
            .finder_cards(
                &FinderRequest {
                    query: "",
                    scope: None,
                    sort: FinderSort::Match
                },
                &fixture.derived
            )
            .is_empty(),
        "an unrefreshed Catalog lists nothing — 'we have not looked' is not 'nothing matched'"
    );
}

#[test]
fn a_scope_holds_its_group_folder_and_everything_beneath_it() {
    let scope = proj_scope();

    assert!(scope.contains(Path::new(PROJ)), "the folder itself");
    assert!(
        scope.contains(Path::new(NESTED_WORKTREE)),
        "a worktree beneath the repository"
    );
    assert!(
        scope.contains(Path::new("/w/proj/")),
        "a trailing separator is a spelling, not a different folder"
    );
    assert!(!scope.contains(Path::new(SCRATCH)), "another Group");
    assert!(
        !scope.contains(Path::new(SIBLING_WORKTREE)),
        "the known gap, pinned: `/w/proj-fix` is not beneath `/w/proj`, and a folder scope \
         carries no repository probe to fold it in — the unscoped Finder is one keystroke away, \
         and a probe-backed scope is deferred by decision"
    );
}

#[test]
fn a_scoped_finder_lists_that_group_only_and_says_the_same_thing_about_each_session() {
    let fixture = Fixture::new();

    let cards = fixture.cards("", Some(&proj_scope()));

    let listed: Vec<&str> = cards.iter().map(|card| card.id.session.as_str()).collect();
    assert_eq!(
        listed,
        vec!["s-live", "s-worktree", "s-loose", "s-buried"],
        "the Group's own folder and everything under it — Buried included, another Group's \
         Sessions and the sibling worktree excluded — in the same newest-first order the \
         unscoped Finder uses, because a scope filters and filtering a sorted list leaves it \
         sorted"
    );
    // Scoping narrows the list and changes nothing a card says.
    assert_eq!(
        find(&cards, "s-live"),
        find(&fixture.cards("", None), "s-live")
    );
}

#[test]
fn the_query_and_the_scope_narrow_together() {
    let fixture = Fixture::new();

    let scoped = fixture.cards("spike", Some(&proj_scope()));
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].id, opencode("s-buried"));

    assert!(
        fixture.cards("tidy", Some(&proj_scope())).is_empty(),
        "a query matching only another Group's Session matches nothing inside this scope"
    );
}

#[test]
fn what_a_row_is_drawn_as_is_what_a_query_can_find_it_by() {
    // The Finder draws `CatalogEntry::display_title` and searches `CatalogView::matches`; a row
    // whose visible text no match could ever reach is the search quietly lying about what is in
    // the Catalog. The case that proves it: a Session with no title *and* no folder, which the
    // display falls all the way through to `(no title)` — text no other haystack holds a
    // character of.
    let nameless = CatalogEntry {
        id: claude("s-nameless"),
        title: String::new(),
        alias: None,
        folder: PathBuf::new(),
        last_active: None,
        standing: None,
        superseded: false,
    };
    let mut fixture = Fixture::new();
    fixture.catalog.entries.push(nameless.clone());

    assert_eq!(
        nameless.display_title(),
        "(no title)",
        "the fixture is only interesting if this is what the row says"
    );
    let found = fixture.catalog.matches("no title");
    assert_eq!(
        found.iter().map(|entry| &entry.id).collect::<Vec<_>>(),
        vec![&nameless.id],
        "the displayed title is searchable, exactly as it is drawn"
    );
    assert_eq!(
        fixture
            .cards("no title", None)
            .iter()
            .map(|card| card.title.clone())
            .collect::<Vec<_>>(),
        vec!["(no title)".to_owned()],
        "and the row the query finds is the row the Finder draws"
    );
}

#[test]
fn shift_f_scopes_the_finder_to_the_selected_group() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));

    let outcome = handle_key(typed('F'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude("s-live"))),
            scope: Some(proj_scope()),
        },
        "the scope carries the Group's own title, so the Finder can name it without looking it \
         up again in a frame that may no longer have it"
    );
}

#[test]
fn shift_f_on_a_card_scopes_to_the_group_this_tick_places_it_in() {
    // The same resolution `s` (Summon) uses, so "this Crypt" cannot mean two things.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Card(opencode("s-worktree")));

    let outcome = handle_key(typed('F'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    let Overlay::Finder { scope, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(
        scope.as_ref(),
        Some(&proj_scope()),
        "a worktree Card scopes to its repository's Group, not to its own folder"
    );
}

#[test]
fn shift_f_with_nothing_selected_says_why_rather_than_opening_an_unscoped_finder() {
    // A screen that says it is scoped and is not would be a small lie about what agentlemancer just
    // did. Nothing ran and nothing changed, so it is reported as unavailable, not as a failure.
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('F'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
    let Some(flash) = ui.flash() else {
        panic!("the key must say why it did nothing");
    };
    assert_eq!(flash.tone, FlashTone::Unavailable);
    assert!(
        flash.text.full.contains('f'),
        "the remedy names the unscoped Finder: {}",
        flash.text.full
    );
}

#[test]
fn backspace_on_an_empty_query_widens_the_finder_instead_of_closing_it() {
    // The scope is the token to the left of an empty query, and `backspace` is the key that
    // removes the token to the left. `esc` still closes, so neither key has to mean both.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));
    let _scoped = handle_key(typed('F'), &mut ui, &fixture.view());

    let outcome = handle_key(key(KeyCode::Backspace), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude("s-live"))),
            scope: None,
        },
        "widened to the whole Catalog, still open"
    );
}

#[test]
fn backspace_deletes_a_character_before_it_ever_touches_the_scope() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));
    let _scoped = handle_key(typed('F'), &mut ui, &fixture.view());
    let _typed = handle_key(typed('s'), &mut ui, &fixture.view());

    let _deleted = handle_key(key(KeyCode::Backspace), &mut ui, &fixture.view());

    let Overlay::Finder { query, scope, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(query, "");
    assert_eq!(
        scope.as_ref(),
        Some(&proj_scope()),
        "one backspace does one thing: the character went, the scope stayed"
    );
}

#[test]
fn arrows_walk_the_scoped_list_and_never_step_onto_another_groups_session() {
    // The stepping and the drawing share one filter (`CatalogView::finder_cards`), which is what
    // stops `↓` from selecting a Session the scoped screen is not showing.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));
    let _scoped = handle_key(typed('F'), &mut ui, &fixture.view());

    let mut seen = Vec::new();
    for _ in 0..6 {
        let Overlay::Finder { selected, .. } = ui.overlay() else {
            panic!("expected the Finder, got {:?}", ui.overlay());
        };
        if let Some(selected) = selected {
            let Some(session) = selected.session() else {
                panic!("the fixture hides no project, so every pick is a Session: {selected:?}");
            };
            seen.push(session.session.as_str().to_owned());
        }
        let _stepped = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());
    }

    assert_eq!(
        seen,
        vec![
            "s-live",
            "s-worktree",
            "s-loose",
            "s-buried",
            "s-buried",
            "s-buried"
        ],
        "clamped at the last card in scope — never wrapped, and never onto `s-idle`, which is \
         another Group's"
    );
}

#[test]
fn enter_on_a_buried_session_tracks_it_which_is_what_raises_it() {
    // The worked probe (CONTEXT.md "Bury": reversible): a Buried Session is findable, and the
    // Finder's own action is the one that gives it a Card again.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());
    for ch in "spike".chars() {
        let _narrowed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    match outcome {
        KeyOutcome::Act(intent) => assert!(
            format!("{intent:?}").contains("s-buried"),
            "{intent:?} must name the buried Session"
        ),
        other => panic!("expected an Intent, got {other:?}"),
    }
    // Updated for `ADR-0016` (Finder v2a, user-confirmed): `enter` on an **unraised** row Raises
    // and **stays open**, repeatable — `esc` is the way out. The claim this test was written for
    // ("a Buried Session is findable, and the Finder's own action is the one that gives it a Card
    // again") is the `Intent` above and is untouched; what changed is only what happens to the
    // overlay afterwards, and the selection now stays on the row that just earned its badge.
    match ui.overlay() {
        Overlay::Finder {
            query, selected, ..
        } => {
            assert_eq!(query, "spike", "still open, still filtered");
            assert_eq!(
                selected
                    .as_ref()
                    .and_then(FinderPick::session)
                    .map(|id| id.session.as_str()),
                Some("s-buried"),
                "and still pointing at the Session the keystroke changed"
            );
        }
        other => panic!("the Finder must stay open after a Raise, found {other:?}"),
    }
}

// ---- the opening choreography (QA finding 2) ---------------------------------------------------
//
// The gesture that opens the Finder is also the gesture that first fills the Catalog, so the
// order of those two things is the whole correctness question. The rule, and the reason it is a
// rule rather than a habit:
//
// **A gesture that opens the Finder refreshes the Catalog first and anchors the selection from
// that refreshed view — identically for the plain `f` and the scoped `F`.** Anchoring from the
// older view and rendering from the newer one is not a cosmetic mismatch: `step_finder_selection`
// treats "no selection" as "anchor to index 0", so a `None` left behind by a cold Catalog makes
// the first `↓` land on card 1 while the user is looking at card 1 already selected — every
// subsequent step then sits one card behind the screen, and `enter` acts on the wrong Session.
// The adversary hit exactly that; only an `AlreadyTracked` refusal stopped it mis-Tracking.

#[test]
fn the_scoped_way_into_the_finder_needs_the_same_settling_the_plain_way_does() {
    // REWRITTEN (Arc 17, R7, ADR-0035): the Crypt header's `f` strip — the mouse way in
    // this test clicked — is gone, so the scoped Finder is now reached only by `F` on the header.
    // The claim stands for it: a scoped opening lands in exactly the state the plain one does —
    // an overlay opened against whatever Catalog the shell happened to hold, with no selection
    // when that Catalog is cold — and the same refresh-then-anchor settles it, scope and all.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));

    let outcome = handle_key(typed('F'), &mut ui, &fixture.cold_view());

    assert_eq!(outcome, KeyOutcome::Handled);
    let Overlay::Finder {
        selected, scope, ..
    } = ui.overlay()
    else {
        panic!(
            "the header's F must open the Finder, got {:?}",
            ui.overlay()
        );
    };
    assert_eq!(scope.as_ref(), Some(&proj_scope()));
    assert_eq!(selected.as_ref(), None, "nothing to anchor to while cold");

    // …and the same settling fixes it, from the same function the keyboard path uses.
    reanchor_finder(&mut ui, &fixture.view());
    let Overlay::Finder { selected, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(
        selected.as_ref(),
        Some(&FinderPick::Session(
            fixture.cards("", Some(&proj_scope()))[0].id.clone()
        )),
        "the first card of the scoped, refreshed list"
    );
}

#[test]
fn opening_the_finder_over_a_cold_catalog_leaves_nothing_selectable_to_anchor_to() {
    // The first half of the repro, pinned so the fix cannot be mistaken for the UI having
    // become clairvoyant: at the instant the key is pressed, the shell has not refreshed yet,
    // and there is genuinely nothing to select. The UI says so honestly rather than inventing an
    // anchor — which is why the *shell* must re-anchor after it refreshes.
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('f'), &mut ui, &fixture.cold_view());

    assert_eq!(outcome, KeyOutcome::Handled);
    let Overlay::Finder { selected, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(
        selected.as_ref(),
        None,
        "an unrefreshed Catalog offers no card to anchor to"
    );
}

#[test]
fn a_refresh_after_an_open_anchors_the_selection_to_the_first_card_on_screen() {
    // The fix's own contract: one refresh per open, one anchor, taken from the refreshed view
    // that the very next frame draws — so what is highlighted is the first card the user sees.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _opened = handle_key(typed('f'), &mut ui, &fixture.cold_view());

    reanchor_finder(&mut ui, &fixture.view());

    let Overlay::Finder { selected, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(
        selected.as_ref(),
        Some(&FinderPick::Session(fixture.cards("", None)[0].id.clone())),
        "the first card of the refreshed list — the one drawn at the top of the screen"
    );
}

#[test]
fn the_first_step_after_an_open_lands_on_the_second_card_on_screen() {
    // The off-by-one itself. Without the re-anchor this selects card *one* — the card already at
    // the top of the screen — and every step after it sits one behind what the user is pointing
    // at. With it, `↓` moves from card 1 to card 2, which is the only thing "down" can honestly
    // mean.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _opened = handle_key(typed('f'), &mut ui, &fixture.cold_view());
    reanchor_finder(&mut ui, &fixture.view());

    let _stepped = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());

    let Overlay::Finder { selected, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    let cards = fixture.cards("", None);
    assert_eq!(
        selected.as_ref(),
        Some(&FinderPick::Session(cards[1].id.clone())),
        "one `↓` from the top card is the second card, never the first one over again"
    );
}

#[test]
fn re_anchoring_keeps_a_selection_the_refreshed_catalog_still_holds() {
    // The re-anchor is not a reset: a Finder the user has already moved around in must not jump
    // back to the top because the shell refreshed underneath it. Same rule every other
    // re-anchor follows — keep what still matches, else the first match.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _opened = handle_key(typed('f'), &mut ui, &fixture.cold_view());
    reanchor_finder(&mut ui, &fixture.view());
    let _stepped = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());

    reanchor_finder(&mut ui, &fixture.view());

    let Overlay::Finder { selected, .. } = ui.overlay() else {
        panic!("expected the Finder, got {:?}", ui.overlay());
    };
    assert_eq!(
        selected.as_ref(),
        Some(&FinderPick::Session(fixture.cards("", None)[1].id.clone()))
    );
}

#[test]
fn re_anchoring_does_nothing_at_all_unless_the_finder_is_open() {
    // It is called on one transition only, but it must be safe to call on any state: a helper
    // that quietly rewrote a different overlay would be a second place overlay state is decided.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(group_id(PROJ)));

    reanchor_finder(&mut ui, &fixture.view());
    assert_eq!(ui.overlay(), &Overlay::None);

    let _notices = handle_key(typed('!'), &mut ui, &fixture.view());
    reanchor_finder(&mut ui, &fixture.view());
    assert_eq!(ui.overlay(), &Overlay::Notices);
}

#[test]
fn enter_with_nothing_matching_says_so_instead_of_being_a_dead_key() {
    // A selection-less Finder is legitimate — an empty result set has nothing to select — but a
    // key that silently does nothing teaches the user that the Finder is broken. Nothing ran and
    // nothing changed, so it is `Unavailable`, not a failure, and it names the two ways out.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _opened = handle_key(typed('f'), &mut ui, &fixture.view());
    for ch in "zzz".chars() {
        let _narrowed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "the Finder stays open — there is nothing to commit and nothing to close over"
    );
    let Some(flash) = ui.flash() else {
        panic!("enter on an empty result set must say why it did nothing");
    };
    assert_eq!(flash.tone, FlashTone::Unavailable);
    assert!(
        flash.text.full.contains("matches"),
        "it names the empty result set: {}",
        flash.text.full
    );
}

#[test]
fn enter_over_a_catalog_nobody_has_read_yet_says_that_instead() {
    // "We have not looked" and "nothing matched" are different claims, and the Finder already
    // draws them differently ("Catalog not loaded" vs "no matches"). The key must not collapse
    // them back into one sentence.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _opened = handle_key(typed('f'), &mut ui, &fixture.cold_view());

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.cold_view());

    assert_eq!(outcome, KeyOutcome::Handled);
    let Some(flash) = ui.flash() else {
        panic!("enter over an unread Catalog must say why it did nothing");
    };
    assert_eq!(flash.tone, FlashTone::Unavailable);
    assert!(
        flash.text.full.contains("not been read"),
        "it says the Catalog has not been read, not that nothing matched: {}",
        flash.text.full
    );
}

#[test]
fn the_key_map_lists_the_scoped_finder_so_it_is_discoverable() {
    // `KEY_HELP` is the single source the `?` overlay renders; a binding with no line here is a
    // binding no user can find.
    assert!(
        KEY_HELP
            .iter()
            .any(|entry| entry.keys == "shift+F" && entry.effect.contains("Crypt")),
        "the scoped Finder must be in the key map"
    );
    assert!(
        KEY_HELP.iter().any(|entry| entry.keys == "f"),
        "and so must the unscoped one"
    );
}

#[test]
fn the_finder_never_calls_a_raised_session_tracked() {
    // CONTEXT.md's Track/Raised line: the verb keeps the word "Track", the state does not. This
    // holds the badge itself, which is the word a user reads on every Finder card.
    let fixture = Fixture::new();

    for card in fixture.cards("", None) {
        let badge = match card.badge {
            Some(FinderBadge::Raised) => agentlemancer_ui::theme::RAISED_BADGE,
            Some(FinderBadge::Buried) => agentlemancer_ui::theme::BURIED_BADGE,
            Some(FinderBadge::Superseded) => agentlemancer_ui::theme::SUPERSEDED_BADGE,
            None => continue,
        };
        assert!(
            !badge.contains("track"),
            "{badge} is a state, and the state is Raised"
        );
    }
}

// ---- Arc 14, criterion 30: the Finder names Done -------------------------------------------------

#[test]
fn st_done_completes_and_filters_done_and_nothing_else_moves() {
    let before = Fixture::new();
    let mut fixture = Fixture::new();
    for card in &mut fixture.derived.cards {
        if card.id == claude("s-idle") {
            card.state = CardState::Done;
        }
    }
    let sessions = |fixture: &Fixture, query: &str| -> Vec<String> {
        fixture
            .catalog
            .finder_cards(
                &FinderRequest {
                    query,
                    scope: None,
                    sort: FinderSort::Match,
                },
                &fixture.derived,
            )
            .iter()
            .map(|card| card.id.session.as_str().to_owned())
            .collect()
    };
    assert_eq!(sessions(&fixture, "st:done"), ["s-idle"]);
    assert_eq!(
        sessions(&fixture, "st:don"),
        ["s-idle"],
        "a prefix hit, as for every state"
    );
    assert!(!sessions(&fixture, "st:idle").contains(&"s-idle".to_owned()));
    assert_eq!(sessions(&fixture, "st:busy"), sessions(&before, "st:busy"));
    assert_eq!(
        sessions(&fixture, "st:xyz"),
        sessions(&before, "st:xyz"),
        "a miss behaves exactly as it did before Done existed"
    );
    assert_eq!(
        find(&sessions_cards(&fixture), "s-idle").state,
        CardState::Done
    );
}

fn sessions_cards(fixture: &Fixture) -> Vec<FinderCard> {
    fixture.cards("", None)
}
