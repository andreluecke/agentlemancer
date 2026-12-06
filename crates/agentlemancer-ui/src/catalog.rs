//! The Catalog as the search overlay needs it — the first of the three inputs `Derived` cannot
//! carry.
//!
//! # Why this type exists
//!
//! `Derived` is the *sidebar*: **Raised** Sessions only. The **Catalog** is every Session
//! persisted on the machine, Buried ones included (CONTEXT.md), which is exactly the set
//! `Derived` excludes. The **Finder** (`f`) spans the Catalog, so it needs its own input.
//!
//! # Why not `agentlemancer_core::domain::Catalog` directly
//!
//! A [`Catalog`] holds harness-native facts only: no aliases, no idea what is Raised or Buried.
//! The overlay must show all three (catalog-search.feature: search matches "titles, aliases, and
//! paths"; a buried Session is *listed* and Raise is the action offered on it), which means
//! joining `Catalog` against [`TrackingState`]. That join happens once, here, in
//! [`CatalogView::from_catalog`] — not per keystroke and not in the shell, so two call sites
//! cannot disagree about whether a Session is buried.
//!
//! # Refresh, and the honest "not asked yet"
//!
//! The shell owns refreshing: the Catalog is a rebuilt snapshot (reading every harness's store
//! is far too expensive for a ~1s tick), so it is refreshed on demand — when the overlay opens —
//! and stamped. [`CatalogView::unloaded`] is the value before any refresh; it renders as
//! "Catalog not loaded", never as an empty result set, because "no Sessions match" and "we have
//! not looked" are different claims (No Silent Failures).
//!
//! [`Catalog`]: agentlemancer_core::domain::Catalog
//! [`TrackingState`]: agentlemancer_core::domain::TrackingState

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    Card, CardId, CardState, Catalog, CryptId, CryptKindTag, HarnessKind, InertText,
    SkippedSession, Standing, Timestamp, TrackingState, scrub_title_text,
};
use agentlemancer_core::finder::{
    Enrichment, FinderSort, Query, RowBadges, RowFacts, RowMatch, SortKey, evaluate, sort_key,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::reconcile::{Derived, crypt_title};

use crate::theme;

/// The whole Catalog, joined with the user's own choices, ready to render and search.
///
/// A snapshot with a stamp, never a live view. Equality and order are the adapters' read order,
/// preserved verbatim from [`Catalog::sessions`] — the overlay sorts nothing, because a Session
/// list that reorders itself between frames is unusable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogView {
    /// Every Session that could be read, joined with alias/tracked/buried.
    pub entries: Vec<CatalogEntry>,
    /// Every entry that could **not** be read, carried through from [`Catalog::skipped`]
    /// verbatim — path, expectation, finding.
    ///
    /// Rendered in the overlay's footer as a count, and in the notices overlay in full
    /// (catalog-search.feature: "the unreadable entry is reported as skipped with its
    /// location"). Never dropped to make the list look clean: a Catalog that quietly omits what
    /// it could not read is a Catalog that lies about what exists.
    pub skipped: Vec<SkippedSession>,
    /// When the shell last refreshed this, or `None` for "never asked".
    ///
    /// The whole point of the `Option`: it separates "the Catalog is empty" from "we have not
    /// looked", which an empty `entries` alone cannot.
    pub refreshed_at: Option<Timestamp>,
    /// The user's home folder, when the shell could determine one — the single fact
    /// [`crypt_title`] needs to draw `~` instead of a login name.
    ///
    /// Data, like every other fact: the shell resolves `$HOME` once and hands it in. `None` is
    /// honest and costs the `~` spelling and nothing else.
    pub home: Option<PathBuf>,
    /// **Finder enrichment** (`ADR-0016`): what a budgeted probe learned about the folders of the
    /// rows currently on screen, for the lifetime of one opening of the Finder.
    ///
    /// It lives here, and not in `UiState` or in the `Overlay`, because its lifetime is exactly
    /// this value's: the Catalog is refreshed on the gesture that opens the Finder, so a fresh
    /// [`CatalogView`] *is* a fresh Finder and a fresh cache. Nothing has to remember to clear it.
    pub enrichment: Enrichment,
}

impl CatalogView {
    /// The value before any refresh: nothing read, nothing skipped, no stamp.
    ///
    /// Deliberately **not** `Default`: an empty-and-loaded Catalog is a positive claim that
    /// every harness was asked and holds nothing, and that is exactly the claim a fallback must
    /// never make for free (`Catalog` refuses `Default` for the same reason). This constructor
    /// makes the weaker, true claim instead.
    #[must_use]
    pub const fn unloaded() -> Self {
        Self {
            entries: Vec::new(),
            skipped: Vec::new(),
            refreshed_at: None,
            home: None,
            enrichment: Enrichment::new(),
        }
    }

    /// Joins one Catalog snapshot with the user's tracking data and this tick's **Lineage**.
    ///
    /// Pure and total: every [`SessionListing`](agentlemancer_core::domain::SessionListing) becomes
    /// exactly one [`CatalogEntry`], in read order; `skipped` is copied verbatim; `alias`,
    /// `tracked`, and `buried` are looked up by [`CardId`] and are honest absences when there is
    /// no entry. Nothing is filtered — a buried Session is listed *as buried*, which is what
    /// makes tracking it again possible.
    ///
    /// `lineage` is handed in rather than resolved here: the shell already ran
    /// [`agentlemancer_core::lineage::resolve`] once this tick to build the sidebar's own Cards, and a
    /// second resolution over the same facts — or over a second, freshly re-read set of them —
    /// could only ever repeat that answer at the cost of a second full read of every harness's
    /// files (`ADR-0012`: lineage is resolved once, over every harness's facts together). Passing
    /// it in keeps this the one join site — the same promise this function already makes for
    /// `alias`/`tracked`/`buried` — rather than a second place `superseded` could be decided and
    /// disagree.
    ///
    /// `home` is the one extra fact `ADR-0016` needs and cannot derive: the Crypt title a folder
    /// names is a pure function of the path *and* `$HOME`, and the Finder's `crypt:` facet is
    /// Catalog-wide, so every entry needs one. `None` costs the `~` spelling and nothing else.
    ///
    /// The returned view's [`enrichment`](Self::enrichment) is empty: a refresh is a new Finder,
    /// and a new Finder has probed nothing yet.
    #[must_use]
    pub fn from_catalog(
        catalog: &Catalog,
        tracking: &TrackingState,
        lineage: &LineageResolution,
        home: Option<&Path>,
        refreshed_at: Timestamp,
    ) -> Self {
        let entries = catalog
            .sessions
            .iter()
            .map(|listing| CatalogEntry {
                id: listing.id.clone(),
                title: listing.title.clone(),
                alias: tracking
                    .aliases()
                    .get(&listing.id)
                    .and_then(|raw| scrub_title_text(raw)),
                folder: listing.folder.clone(),
                last_active: listing.last_active,
                standing: tracking.standing(&listing.id),
                superseded: lineage.is_superseded(&listing.id),
            })
            .collect();
        Self {
            entries,
            skipped: catalog.skipped.clone(),
            refreshed_at: Some(refreshed_at),
            home: home.map(Path::to_path_buf),
            enrichment: Enrichment::new(),
        }
    }

    /// Whether the shell has ever refreshed this view.
    ///
    /// The one place "loaded" is decided, so the overlay cannot render an unloaded Catalog as an
    /// empty one.
    #[must_use]
    pub const fn is_loaded(&self) -> bool {
        self.refreshed_at.is_some()
    }

    /// The entries whose **free text** matches a query, in Catalog order.
    ///
    /// # What this is, since `ADR-0016`
    ///
    /// **No production caller.** `finder_cards` does not call it — that method builds full
    /// [`RowFacts`] and hands them to
    /// [`evaluate`], which is the single authority on what a
    /// query selects. This method is that same evaluator projected onto a bare [`CatalogEntry`],
    /// kept for two reasons and no others: `catalog-search.feature`'s "Search matches titles,
    /// aliases, and paths" scenario is stated in its terms, and its tests are where the haystack
    /// rule is pinned. It is a *specification surface*, and the doc says so rather than letting a
    /// reader infer a call graph that does not exist.
    ///
    /// **The free-text stage, and only that stage.** A query may now also carry facet terms
    /// (`st:waiting`, `-b:buried`), and those are applied by [`finder_cards`] against facts this
    /// method does not have — a row's state, its badges, its enrichment. What survives here is
    /// the haystack rule, unchanged and still the one authority on it: every whitespace-separated
    /// **free word** must appear, case-folded, in at least one of the four haystacks below.
    /// Facet tokens are parsed out and ignored, never matched as literal text.
    ///
    /// The one behaviour change the wave records: a query of several words used to be one
    /// substring (`"wave two"` looked for those nine bytes), and is now **AND across words**. A
    /// single-word query is byte-for-byte what it always was.
    ///
    /// Matching, exactly (catalog-search.feature "Search matches titles, aliases, and paths"):
    ///
    /// - Case-insensitive **substring** over three haystacks per entry — the native `title`, the
    ///   `alias` when one is set, and the `folder` path's lossy string form. Nothing fuzzy: a
    ///   dropped-character match cannot be highlighted honestly (`finder.toml`), and an
    ///   unexplainable hit costs more trust than the miss it saved. Ranking is
    ///   [`agentlemancer_core::finder::evaluate`]'s, over these same words.
    /// - **What is drawn is always searchable**, which those three do not quite cover on their
    ///   own: [`display_title`](CatalogEntry::display_title) falls back through the folder to
    ///   [`theme::UNTITLED`], and a row the user can read but cannot type the name of is the
    ///   search quietly lying about what is in the Catalog. Every other rung of that fallback is
    ///   one of the three haystacks already; only the last one is not, so
    ///   [`is_untitled`](CatalogEntry::is_untitled) entries — and **only** those, which is exactly
    ///   the set drawn as `(no title)` — additionally match against that placeholder. The whole
    ///   drawn string is deliberately *not* a fourth haystack: every other thing it can say is one
    ///   of the three already, so a fourth would rebuild and rescan the same text for every entry
    ///   on every keystroke while leaving the one gap it was added for unnamed.
    /// - An empty (or whitespace-only) query matches **everything**, so opening search shows the
    ///   whole Catalog rather than nothing.
    /// - Case folding is ASCII-only, and is documented as such: it is a display convenience, not
    ///   a locale-correct collation, and claiming otherwise would be the more expensive lie.
    /// - Skipped entries never match anything — they are not Sessions, they are absences, and
    ///   they are surfaced by count instead.
    ///
    /// [`finder_cards`]: Self::finder_cards
    #[must_use]
    pub fn matches(&self, query: &str) -> Vec<&CatalogEntry> {
        // Free words only, run through the *same* evaluator [`finder_cards`] uses, so there is
        // one authority on what a word matches rather than two that drift.
        let words_only = Query {
            terms: Vec::new(),
            words: Query::parse(query).words,
        };
        self.entries
            .iter()
            .filter(|entry| {
                let title = entry.display_title();
                let folder = entry.folder.to_string_lossy();
                let facts = free_text_facts(entry, &title, &folder);
                evaluate(&words_only, &facts).is_some()
            })
            .collect()
    }

    /// The Finder's rows: every entry `request` keeps, joined with this tick's Card states and
    /// whatever enrichment has been published, as the two-line cards the Finder draws
    /// (CONTEXT.md "Finder").
    ///
    /// **The one filter.** Drawing, hit-testing, and `↑`/`↓` all call this, so the row a click
    /// lands on and the row `enter` acts on cannot be computed two ways.
    /// [`agentlemancer_core::finder::evaluate`] owns the whole predicate — facets and free text alike —
    /// and this method is where scope, the `Derived` join and the enrichment join happen.
    /// [`matches`](Self::matches) is the *same* evaluator projected onto a bare
    /// [`CatalogEntry`]; it is not a stage of this method and has no production caller (see its
    /// own documentation).
    ///
    /// # The order rule (`ADR-0016`, replacing the order invariant)
    ///
    /// > **Selection follows identity; ranking follows the query.**
    ///
    /// The old rule — the row order is a function of the snapshot and of nothing the user is
    /// typing — bought exactly one thing: the guarantee that `↑`/`↓`, a click, and `enter` all
    /// name the same row. That guarantee is kept here by a *different* mechanism, and one that
    /// survives reranking: every caller re-derives the list from this one function on the same
    /// inputs within a frame, and the selection is carried as a [`CardId`] rather than an index,
    /// so a rerank moves the row and the selection moves with it. What the old rule cost was the
    /// entire point of a query surface: results that get better as you type.
    ///
    /// Concretely:
    ///
    /// - With **no free text** — an empty query, or facets only — every row scores zero and the
    ///   order is **newest first**: the smallest age leads, and a row whose age is `None` sorts
    ///   **after every dated row**, never interleaved. There is no honest place to file "we do
    ///   not know" inside an ordering by time, and putting it first would hand the top of the
    ///   list to the Sessions carrying the least information. This is byte-for-byte the order
    ///   this method has always had, and it needs no special case: it is what
    ///   [`sort_key`] already does when every score is zero.
    /// - With free text and [`FinderSort::Match`], best score first, tie-broken by that same
    ///   recency and then by folded title.
    /// - With [`FinderSort::Age`], newest first whatever anything scored.
    /// - **Ties keep the Catalog's own read order**, because the sort is *stable* and the entry
    ///   order is that read order (each adapter lists deterministically — opencode `ORDER BY id`,
    ///   Claude Code by sorted path).
    ///
    /// # What each input decides
    ///
    /// - `request.scope` of `None` is the whole Catalog; a scope narrows by folder
    ///   ([`FinderScope::contains`]).
    /// - `derived` supplies the state and the live badges for Sessions that have a Card; every
    ///   other Session — and **every buried one, whatever `derived` still holds**
    ///   (`finder_state`) — is [`CardState::Unknown`], never guessed into Dead
    ///   ([`FinderCard::state`]).
    /// - Enrichment is read twice, from two readings of one cache, and the split is `ADR-0016`'s
    ///   seam: **filtering and ranking** read [`Enrichment::published`], so a probe that landed
    ///   between two keystrokes cannot move a row under the caret; a row's **own marker** reads
    ///   [`Enrichment::all`], because what a row says about itself is news rather than motion.
    /// - Buried and Raised alike are listed. There is no standing filter — a Finder that hid
    ///   Buried Sessions by default would hide the only Sessions it is uniquely for.
    ///
    /// [`FinderSort::Match`]: agentlemancer_core::finder::FinderSort::Match
    /// [`FinderSort::Age`]: agentlemancer_core::finder::FinderSort::Age
    #[must_use]
    pub fn finder_cards(&self, request: &FinderRequest<'_>, derived: &Derived) -> Vec<FinderCard> {
        let parsed = Query::parse(request.query);
        let ranking = self.enrichment.published();
        let markers = self.enrichment.all();
        let mut rows: Vec<(SortKey, FinderCard)> = Vec::new();
        for entry in &self.entries {
            if !request
                .scope
                .is_none_or(|scope| scope.contains(&entry.folder))
            {
                continue;
            }
            // Card-derived facts follow **standing**, exactly as the state (`finder_state`) and
            // the verb (`is_raised_now`) do. Without this, a Session buried a moment ago keeps
            // matching `b:worktree`/`b:contested` for the one tick `derived` has not caught up
            // on — a Catalog-only row claiming badges only a Card can carry, which is the
            // opposite of what `BadgeFacet::only_on_raised_rows` promises. One question, three
            // callers, one answer: `is_raised_now`'s two clauses — not Buried, and a Card in
            // `derived` — read here from the entry in hand rather than by scanning every entry
            // for its identity's standing, which made ranking quadratic in the Catalog.
            let card = if entry.is_buried() {
                None
            } else {
                derived
                    .cards
                    .iter()
                    .find(|candidate| candidate.id == entry.id)
            };
            let title = entry.display_title();
            let folder = entry.folder.to_string_lossy();
            let crypt = crypt_title(&entry.folder, self.home.as_deref());
            // The branch of the worktree row the Card sits under — the main checkout included,
            // the fact the detail pane spells — and only then the Card's own `worktree/branch`
            // badge, which a main checkout never has (seen live, 2026-10-16). Both are the
            // presentation value, minted inert as the badge's own is: the Finder ranks what it
            // shows, never the raw bytes (R2).
            let branch = card.and_then(|card| {
                crate::view::chamber_of_card(derived, &card.id)
                    .and_then(|(_, chamber)| chamber.branch.as_ref())
                    .map(|branch| {
                        InertText::from_untrusted(branch.as_str())
                            .as_str()
                            .to_owned()
                    })
                    .or_else(|| {
                        card.worktree
                            .as_ref()
                            .map(|worktree| worktree.branch.as_str().to_owned())
                    })
            });
            // The repository's own name: an answered probe first, then — for a Raised row — the
            // Crypt `reconcile` actually placed it in, which for a worktree *is* its repository
            // and is the one thing a folder-derived title cannot work out on its own.
            let repo = ranking
                .facts(&entry.folder)
                .and_then(|facts| facts.repo_name().map(str::to_owned))
                .or_else(|| {
                    card.and_then(|card| {
                        derived
                            .crypts
                            .iter()
                            .find(|crypt| crypt.cards.contains(&card.id))
                            .map(|crypt| crypt.title.clone())
                    })
                });
            let state = finder_state(entry, derived);
            let badges = row_badges(entry, card);
            let age_millis = self.age_millis(entry);
            let facts = RowFacts {
                title: &title,
                native_title: &entry.title,
                alias: entry.alias.as_deref(),
                folder: &folder,
                placeholder: entry.is_untitled().then_some(theme::UNTITLED),
                crypt_title: &crypt,
                branch: branch.as_deref(),
                repo: repo.as_deref(),
                state,
                harness: entry.id.harness,
                badges,
                age_millis,
            };
            let Some(hit) = evaluate(&parsed, &facts) else {
                continue;
            };
            let key = sort_key(request.sort, hit.score, age_millis, &title);
            rows.push((
                key,
                FinderCard {
                    id: entry.id.clone(),
                    title,
                    age_millis,
                    state,
                    badge: entry.badge(),
                    harness: entry.id.harness,
                    folder: entry.folder.clone(),
                    crypt_title: crypt,
                    branch,
                    repo,
                    hidden_crypt: hidden_project_of(entry, card, derived),
                    badges,
                    // Honest absence: an unprobed folder is not a missing one. Only a probe that
                    // came back saying `exists: false` earns the marker.
                    folder_missing: markers
                        .facts(&entry.folder)
                        .is_some_and(|facts| !facts.exists),
                    hit,
                },
            ));
        }
        // Stable, so the Catalog's own read order survives every tie (this method's contract) —
        // and by [`SortKey`]'s own `Ord`, never a comparator written out a second time here: two
        // undated rows compare **equal** because `sort_key` declines to alphabetize a tie it has
        // no standing to break, so the stable sort leaves them in the order the harnesses listed
        // them.
        rows.sort_by(|left, right| left.0.cmp(&right.0));
        rows.into_iter().map(|(_key, card)| card).collect()
    }

    /// The Finder's hidden-project rows (`ADR-0031` "unhide from the Finder"): every
    /// persisted hidden identity in [`Derived::hidden_crypts`], drawn or not, that `request`
    /// keeps — listed **below** the Session rows, in that list's own order.
    ///
    /// A row matches the free text by its title and its path (every word, case-folded, in
    /// either). A query carrying any facet term lists none: a facet asks about a Session's
    /// state, standing or badges, and a project row has none of those to answer with. A scope
    /// keeps the rows inside it, by the same folder rule a Session row follows.
    #[must_use]
    pub fn finder_crypts(
        &self,
        request: &FinderRequest<'_>,
        derived: &Derived,
    ) -> Vec<FinderCrypt> {
        let parsed = Query::parse(request.query);
        if !parsed.terms.is_empty() {
            return Vec::new();
        }
        derived
            .hidden_crypts
            .iter()
            .filter(|hidden| {
                request
                    .scope
                    .is_none_or(|scope| scope.contains(hidden.id.as_path()))
            })
            .map(|hidden| FinderCrypt {
                id: hidden.id.clone(),
                title: InertText::from_untrusted(&hidden.title).as_str().to_owned(),
                path: InertText::from_untrusted(&hidden.id.as_path().to_string_lossy())
                    .as_str()
                    .to_owned(),
                kind: hidden.kind,
            })
            .filter(|row| {
                let title = row.title.to_ascii_lowercase();
                let path = row.path.to_ascii_lowercase();
                parsed
                    .words
                    .iter()
                    .all(|word| title.contains(word.as_str()) || path.contains(word.as_str()))
            })
            .collect()
    }

    /// Every Finder row in drawing order: the Session rows ([`Self::finder_cards`]), then the
    /// hidden-project rows ([`Self::finder_crypts`]). The one list drawing, hit-testing and
    /// `↑`/`↓` walk.
    #[must_use]
    pub fn finder_items(&self, request: &FinderRequest<'_>, derived: &Derived) -> Vec<FinderItem> {
        let mut items: Vec<FinderItem> = self
            .finder_cards(request, derived)
            .into_iter()
            .map(FinderItem::Session)
            .collect();
        items.extend(
            self.finder_crypts(request, derived)
                .into_iter()
                .map(FinderItem::Crypt),
        );
        items
    }

    /// Whether `session` has a Card in the sidebar **right now** — the one question `enter`'s verb
    /// and the Finder key line's label are both answered by (`ADR-0016`).
    ///
    /// Two clauses, and the second is the whole reason this is a function rather than a
    /// `derived.cards.iter().any(...)` written out at each site:
    ///
    /// 1. `derived` holds a Card for it, and
    /// 2. the Catalog does not say the user **buried** it.
    ///
    /// The buried clause is `finder_state`'s own short-circuit, applied to the verb instead of
    /// the state, and it closes the identical one-tick window wave 31 closed for the state: between
    /// a Bury landing in `TrackingState` and the next `reconcile` dropping the Card, `derived`
    /// still names that Session. A row drawn `Unknown · buried` whose key line offered `enter jump`
    /// — and whose `enter` then Jumped into a pane the user had just put away — was that window
    /// wearing a different hat. A Session the user has put away is not Raised, whatever this tick's
    /// `derived` has not caught up with yet.
    ///
    /// Total: `false` for a `CardId` the Catalog does not name at all, which is the honest answer
    /// for a Session this view cannot speak about.
    #[must_use]
    pub fn is_raised_now(&self, session: &CardId, derived: &Derived) -> bool {
        if self
            .entries
            .iter()
            .any(|entry| &entry.id == session && entry.is_buried())
        {
            return false;
        }
        derived.cards.iter().any(|card| &card.id == session)
    }

    /// Whether the Catalog names `session` at all — Raised, Buried or Catalog-only: the ledger
    /// keeps an entry for every Session still listed.
    #[must_use]
    pub fn lists(&self, session: &CardId) -> bool {
        self.entries.iter().any(|entry| &entry.id == session)
    }

    /// How many rows this scope holds **before any filter** — the `m` of the title row's
    /// `n of m` (`ADR-0016`).
    ///
    /// The scope and nothing else: the count exists to say how much the query narrowed, so
    /// measuring it after the query would make it say `n of n` forever.
    #[must_use]
    pub fn scope_total(&self, scope: Option<&FinderScope>) -> usize {
        self.entries
            .iter()
            .filter(|entry| scope.is_none_or(|scope| scope.contains(&entry.folder)))
            .count()
    }

    /// How long before this snapshot `entry` was last active, or `None` when either stamp is
    /// missing — [`FinderCard::age_millis`]'s own contract, in the one place both stamps live.
    ///
    /// Saturating, because both operands come out of other programs' files and neither is
    /// validated: raw subtraction of two unvalidated stamps can overflow, which would be a wrong
    /// age rather than a missing one.
    fn age_millis(&self, entry: &CatalogEntry) -> Option<i64> {
        let refreshed = self.refreshed_at?;
        let last_active = entry.last_active?;
        Some(refreshed.saturating_millis_since(last_active))
    }
}

/// Line 2's state for one entry: this tick's [`CardState`] for its Card, or [`CardState::Unknown`]
/// — and **`Unknown` for a buried entry, whatever `derived` still holds for it**.
///
/// The buried clause is the invariant [`FinderCard::state`] states, made structural rather than
/// left to timing. Bury is the user's own choice and a buried Session has no Card entitlement, but
/// `derived` is this tick's argument, not this instant's: for the one tick between the Bury landing
/// in `TrackingState` and the next `reconcile` dropping the Card, the join could still find that
/// Card and pair its state with the `buried` badge — `Dead · buried` was the one QA caught (wave
/// 31), and `Busy`/`Waiting`/`Idle` were the same window's other spellings of the same lie. The
/// short-circuit answers all of them at once, because it is not about which stale state it is: a
/// Session the user has put away is one this surface has no derived truth for, and `Unknown` is
/// what having none is called.
///
/// Emphatically not a guess at Dead in either branch — a buried Session may well be running, and
/// saying Dead would be the cardinal lie in the one place a user goes looking for lost agents.
/// The eight badges for one row, filled from the two facts the Catalog itself knows and the six
/// that only a Card can carry.
///
/// The `false`s are the honest half: a Catalog-only Session has no `shadowrealm` badge not because
/// its pane is somewhere visible, but because agentlemancer has established nothing about a pane it has
/// no Card for. `BadgeFacet::only_on_raised_rows` says the same thing from the registry's side.
///
/// `card` is `None` for a **buried** Session even while this tick's `derived` still holds its Card
/// ([`CatalogView::is_raised_now`], applied by the one caller): a Session the user has put away is
/// not one this surface has derived truth for, and six of the eight badges are derived truth.
fn row_badges(entry: &CatalogEntry, card: Option<&Card>) -> RowBadges {
    RowBadges {
        shadowrealm: card.is_some_and(|card| card.shadowrealm),
        detached: card.is_some_and(|card| card.detached),
        contested: card.is_some_and(|card| card.contested.is_some()),
        superseded: entry.superseded,
        buried: entry.is_buried(),
        raised: entry.is_raised(),
        worktree: card.is_some_and(|card| card.worktree.is_some()),
        lineage: card.is_some_and(|card| !card.lineage.folded.is_empty()),
    }
}

/// The facts [`CatalogView::matches`] evaluates its free words against — the four haystacks and
/// nothing else.
///
/// Every field a free word cannot read is filled with the value that decides nothing: no badges,
/// `Unknown`, no age. Safe by construction, because `matches` hands `evaluate` a query with no
/// facet terms at all, so none of them is ever consulted; stated here rather than left as a
/// coincidence for a later reader to have to re-derive.
fn free_text_facts<'a>(entry: &'a CatalogEntry, title: &'a str, folder: &'a str) -> RowFacts<'a> {
    RowFacts {
        title,
        native_title: &entry.title,
        alias: entry.alias.as_deref(),
        folder,
        placeholder: entry.is_untitled().then_some(theme::UNTITLED),
        crypt_title: "",
        branch: None,
        repo: None,
        state: CardState::Unknown,
        harness: entry.id.harness,
        badges: RowBadges {
            shadowrealm: false,
            detached: false,
            contested: false,
            superseded: false,
            buried: false,
            raised: false,
            worktree: false,
            lineage: false,
        },
        age_millis: None,
    }
}

fn finder_state(entry: &CatalogEntry, derived: &Derived) -> CardState {
    if entry.is_buried() {
        return CardState::Unknown;
    }
    derived
        .cards
        .iter()
        .find(|card| card.id == entry.id)
        .map_or(CardState::Unknown, |card| card.state)
}

/// The hidden project a Session row belongs to, or `None` when its project is not hidden.
///
/// A Raised row answers from the project `reconcile` drew its Card in. Any other row answers by
/// path: the project with the longest identity containing the Session's folder, among every
/// project drawn this tick and every persisted hidden one — so a Session in a visible project
/// nested inside a hidden one is not marked. A linked worktree checked out outside its
/// repository's folder is not found this way for a Catalog-only Session; that is the same folder
/// gap [`FinderScope::contains`] states.
fn hidden_project_of(
    entry: &CatalogEntry,
    card: Option<&Card>,
    derived: &Derived,
) -> Option<CryptId> {
    if let Some(card) = card
        && let Some(crypt) = derived
            .crypts
            .iter()
            .find(|crypt| crypt.cards.contains(&card.id))
    {
        return crypt.hidden.then(|| crypt.id.clone());
    }
    let visible = derived.crypts.iter().map(|crypt| (&crypt.id, crypt.hidden));
    let hidden = derived.hidden_crypts.iter().map(|crypt| (&crypt.id, true));
    visible
        .chain(hidden)
        .filter(|(id, _)| {
            !id.as_path().as_os_str().is_empty() && entry.folder.starts_with(id.as_path())
        })
        .max_by_key(|(id, _)| id.as_path().components().count())
        .and_then(|(id, hidden)| hidden.then(|| id.clone()))
}

/// The Crypt a **scoped Finder** is narrowed to (CONTEXT.md "Finder").
///
/// Owned, and captured when the scope is opened: the Finder stays usable while the Crypt it names
/// stops existing (its last Card was buried, say), which is exactly when a user is most likely to
/// be looking for something in it. The `title` is the Crypt's own display title, copied — the
/// Finder never recomputes a title the sidebar already decided, so the scope's neon tag and the
/// Crypt header's tag are the same tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderScope {
    /// The Crypt's identity: its defining folder.
    pub crypt: CryptId,
    /// The Crypt's display title as the header showed it, for the Finder's own title line.
    pub title: String,
}

impl FinderScope {
    /// Whether a Session started in `folder` is inside this scope: the Crypt's own folder, or
    /// anything beneath it.
    ///
    /// Comparison is [`Path`]'s own, component-wise — so a trailing separator is irrelevant and
    /// nothing is resolved, the same rule [`CryptId`] documents for its identity.
    ///
    /// **The known gap, stated rather than hidden**: Crypt *membership* in the sidebar is decided
    /// by `reconcile` through a repository probe, which folds a worktree into its repository's
    /// Crypt even when the worktree sits outside the repository folder. The Catalog carries no
    /// such probe — a Finder scope is a folder question, and a worktree checked out beside its
    /// repository rather than beneath it is a Session this scope does not carry. It is found by
    /// the unscoped Finder, which is one keystroke away, and a second, probe-backed scope is
    /// deferred by decision rather than approximated here.
    #[must_use]
    pub fn contains(&self, folder: &Path) -> bool {
        folder.starts_with(self.crypt.as_path())
    }
}

/// What the Finder's selection names: a Session row or a hidden-project row. An id,
/// never an index, so a rerank or a refresh moves the row and the selection moves with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinderPick {
    /// A Session row.
    Session(CardId),
    /// A hidden-project row.
    Crypt(CryptId),
}

impl FinderPick {
    /// The Session this names, or `None` for a hidden-project row.
    #[must_use]
    pub const fn session(&self) -> Option<&CardId> {
        match self {
            Self::Session(card) => Some(card),
            Self::Crypt(_) => None,
        }
    }
}

/// One hidden project as the Finder lists it (`ADR-0031`): title, path, kind and the `hidden`
/// mark. Both strings are minted inert (`ADR-0026`): they are a folder's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderCrypt {
    /// Its identity, the one `ctrl-u` unhides.
    pub id: CryptId,
    /// The path's last component.
    pub title: String,
    /// The whole path.
    pub path: String,
    /// What this tick resolved it to; `None` draws `?`.
    pub kind: Option<CryptKindTag>,
}

/// One Finder row: a Session, or a hidden project below the Sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinderItem {
    /// A Session row.
    Session(FinderCard),
    /// A hidden-project row.
    Crypt(FinderCrypt),
}

impl FinderItem {
    /// The identity the selection holds for this row.
    #[must_use]
    pub fn pick(&self) -> FinderPick {
        match self {
            Self::Session(card) => FinderPick::Session(card.id.clone()),
            Self::Crypt(crypt) => FinderPick::Crypt(crypt.id.clone()),
        }
    }

    /// Whether this row is the one `pick` names.
    #[must_use]
    pub fn is(&self, pick: &FinderPick) -> bool {
        match (self, pick) {
            (Self::Session(card), FinderPick::Session(id)) => &card.id == id,
            (Self::Crypt(crypt), FinderPick::Crypt(id)) => &crypt.id == id,
            (Self::Session(_), FinderPick::Crypt(_)) | (Self::Crypt(_), FinderPick::Session(_)) => {
                false
            }
        }
    }
}

/// What the Finder badges a Session with beside its state: its standing relative to the sidebar
/// (CONTEXT.md "Raised"), or nothing at all when the user has never chosen either way.
///
/// **One badge, not a set.** [`FinderCard::badge`] is a single `Option`, so a Session that is
/// both Buried and **Superseded** (`ADR-0012`) — or Raised and Superseded — wears exactly one of
/// them, by the precedence [`CatalogEntry::badge`] documents. This is the same shape line 2
/// already had before this variant existed (`Raised`/`Buried` were already mutually exclusive by
/// construction, never composed), so `Superseded` joining the same slot changes no contract, only
/// which word can win it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinderBadge {
    /// **Raised**: this Session has a Card in the sidebar right now.
    Raised,
    /// **Buried**: the user buried it. Raise is what brings it back.
    Buried,
    /// **Superseded** (CONTEXT.md "Superseded", `ADR-0012`): another Session was proven to
    /// continue it. Shown here for exactly the Sessions the sidebar's own `lineage` badge would
    /// wear if they had a Card — most often a *folded* ancestor, which is on screen nowhere else.
    Superseded,
}

/// One Finder row: a Session as the two-line card the Finder draws it as.
///
/// A "card" in CONTEXT.md's sense — one Session, one row, the thing the user sees and acts on —
/// but deliberately **not** [`Card`], which exists only for Raised
/// Sessions and carries a state `reconcile` derived. Most of the Catalog has no such Card, and
/// this type is what lets the Finder show those Sessions honestly instead of not at all.
///
/// Owned data: a Finder card outlives the frame that built it in no way at all — it is rebuilt
/// per frame — but owning its strings is what keeps [`CatalogView`] and `Derived` from having to
/// outlive it at a seam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinderCard {
    /// Which Session this is — the id `enter` emits [`Intent::Raise`] with.
    ///
    /// [`Intent::Raise`]: agentlemancer_core::plan::Intent::Raise
    pub id: CardId,
    /// Line 1's text: [`CatalogEntry::display_title`], so the Finder, the sidebar, and the
    /// Catalog call one Session one name.
    pub title: String,
    /// Line 1's age indicator, in milliseconds since the Session was last active, or `None` when
    /// there is no honest age to state — rendered by
    /// [`theme::age_tag`], which is where `?` is spelled.
    ///
    /// **Measured from the Catalog snapshot, not from now.** The age is
    /// [`CatalogView::refreshed_at`] minus [`CatalogEntry::last_active`], because those are the
    /// two stamps this crate has; the UI reads no clock. So the ages in an open Finder are as old
    /// as the refresh that filled it, which is the honest reading of a snapshot and is why the
    /// shell refreshes on open. `None` whenever either stamp is missing — an unrefreshed Catalog
    /// and a harness that records no activity stamp are both "we do not know", and neither is
    /// zero.
    pub age_millis: Option<i64>,
    /// Line 2's state: this tick's [`CardState`] for the Session's Card, or
    /// [`CardState::Unknown`] when it has none — **and always `Unknown` for a buried Session**,
    /// which `finder_state` guarantees structurally rather than by trusting `reconcile` to have
    /// caught up yet.
    ///
    /// Unknown here means what CONTEXT.md widened it to mean: liveness itself was never
    /// established, because a Session with no Card is a Session `reconcile` derived nothing for.
    /// It is emphatically not a guess at Dead — a buried Session may well be running, and saying
    /// Dead would be the cardinal lie in the one place a user goes looking for lost agents.
    pub state: CardState,
    /// Line 2's standing badge, or `None` for a Session the user has never Raised or buried.
    ///
    /// Reads one `Standing` per id (M1) rather than two bools a store could set both of, so there
    /// is no contradiction left for [`FinderBadge::Buried`] to win against — the Finder and the
    /// sidebar read the same one fact.
    pub badge: Option<FinderBadge>,
    /// Line 2's Harness, for [`theme::harness_symbol`].
    pub harness: HarnessKind,
    /// The folder the Session was started in — the key its enrichment is cached under, and the
    /// subject of the gone-folder marker.
    pub folder: PathBuf,
    /// The Crypt title this folder names, derived purely ([`crypt_title`]). Always present, which
    /// is what makes the `crypt:` facet Catalog-wide.
    pub crypt_title: String,
    /// The branch, when this row is Raised and agentlemancer knows it — its worktree row's (the main
    /// checkout included), else its Card's `worktree/branch` badge; `None` for every other row.
    /// Carries the 120-weight rank row.
    pub branch: Option<String>,
    /// The repository's own name, when known — an answered probe first, then the Crypt a Raised
    /// row was actually placed in. Carries the 80-weight rank row.
    pub repo: Option<String>,
    /// The hidden project this Session belongs to, when its project is hidden — the row then
    /// carries the `hidden` mark, and `ctrl-u` on it unhides that project (`ADR-0031`).
    pub hidden_crypt: Option<CryptId>,
    /// Every badge this row honestly carries, as the `badge:` facet reads them.
    ///
    /// The six `only_on_raised_rows` badges are copied from this tick's Card and are `false` for
    /// every Catalog-only row — not because such a row has no pane, but because agentlemancer has not
    /// established that it has one.
    pub badges: RowBadges,
    /// Whether a probe **came back** saying this folder is not there — the dim line-2 marker,
    /// necromancer `no crypt`, plain `no folder` (`Phrase::FinderGoneFolder`).
    ///
    /// `false` covers two different facts on purpose, and both draw nothing: the folder is there,
    /// or nobody has looked. A marker is a claim, and an unanswered probe is not evidence for it.
    pub folder_missing: bool,
    /// What this row scored and where it hit — the highlight spans line 1 paints `role.match`
    /// over, and the field names line 2 may credit a non-title hit to.
    pub hit: RowMatch,
}

/// Everything one call to [`CatalogView::finder_cards`] needs beyond the Catalog and `Derived`.
///
/// A bundle rather than four parameters, for `TickContext`'s reason (M5): these describe **one
/// keystroke's** view of the Finder, and a caller that assembled them separately could pin the
/// rows of one query to the sort of another.
#[derive(Debug, Clone, Copy)]
pub struct FinderRequest<'a> {
    /// What the user has typed, verbatim.
    pub query: &'a str,
    /// The Crypt the Finder is narrowed to, or `None` for the whole Catalog.
    pub scope: Option<&'a FinderScope>,
    /// Which order to put the survivors in.
    pub sort: FinderSort,
}

/// One Session in the Catalog, joined with what the user did with it.
///
/// Owned data: an entry outlives the frame that rendered it (a search selection is remembered
/// across keystrokes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Which Session this is — harness-qualified, and the id [`Intent::Raise`] is emitted with.
    ///
    /// [`Intent::Raise`]: agentlemancer_core::plan::Intent::Raise
    pub id: CardId,
    /// The harness-native title, verbatim. May be empty when the harness stores none — never
    /// invented here (see [`display_title`](CatalogEntry::display_title) for what is shown).
    pub title: String,
    /// The user's local alias, when set. Shown in place of `title`, exactly as `Card::title`
    /// already resolves it for the sidebar.
    pub alias: Option<String>,
    /// The folder the Session was started in, as its harness recorded it. Searchable, and shown
    /// when there is nothing else to show.
    pub folder: PathBuf,
    /// Last activity as the owning harness records it, or `None` where that harness exposes no
    /// trustworthy stamp. Rendered as "unknown", never as "now".
    pub last_active: Option<Timestamp>,
    /// This Session's `Standing` — Raised, Buried, or an adopted burial — or `None` when this
    /// record has never made a choice about it at all, which is most of the Catalog.
    ///
    /// The same `Standing` enum `TrackingState` holds internally (M1+L11),
    /// replacing the two parallel
    /// `raised: bool` / `buried: bool` fields this type used to carry, resolved by render-order
    /// precedence at [`Self::badge`] rather than held as one fact a `CardId` can have at most one
    /// of.
    pub standing: Option<Standing>,
    /// Whether another Session was **proven** to continue this one — **Superseded**
    /// (CONTEXT.md "Superseded", `ADR-0012`).
    ///
    /// Filled by the shell from the same [`agentlemancer_core::lineage::LineageResolution`] that
    /// tick's sidebar Cards were built from ([`CatalogView::from_catalog`]'s own contract), never
    /// re-resolved here: a relation over files, not a fact this join computes.
    pub superseded: bool,
}

impl CatalogEntry {
    /// What to show for this entry, in one place so the overlay and the sidebar cannot drift.
    ///
    /// Precedence: the alias, else [`theme::display_title`] over the
    /// native title and folder — the *same* fallback the sidebar draws, so one Session cannot be
    /// called two different things in two places (a user who searches for what the sidebar showed
    /// must find it). The alias step is this type's alone: a `Card::title` already has the alias
    /// folded in by core, a `SessionListing` does not.
    #[must_use]
    pub fn display_title(&self) -> String {
        if let Some(alias) = &self.alias {
            return alias.clone();
        }
        theme::display_title(&self.title, &self.folder)
    }

    /// Whether this entry is the one case [`display_title`](Self::display_title) has nothing left
    /// to fall back on for, and draws [`theme::UNTITLED`] — no alias, no native title, and no
    /// folder to name it after.
    ///
    /// Stated structurally rather than by comparing the drawn string against the placeholder, so
    /// that a Session whose harness really did name it `(no title)` is not mistaken for a nameless
    /// one. An alias — even an empty one — is the user's own word for the Session and is drawn in
    /// place of the fallback chain entirely, so an aliased entry is never untitled here.
    ///
    /// [`CatalogView::matches`] uses it for the one rule that keeps drawn text searchable.
    #[must_use]
    pub fn is_untitled(&self) -> bool {
        self.alias.is_none() && self.title.is_empty() && self.folder.as_os_str().is_empty()
    }

    /// Whether the user (or the first-start adoption pass) buried this Session —
    /// [`Standing::Buried`] or [`Standing::AdoptedBurial`], either one.
    #[must_use]
    pub const fn is_buried(&self) -> bool {
        matches!(
            self.standing,
            Some(Standing::Buried | Standing::AdoptedBurial)
        )
    }

    /// Whether this Session is **Raised** — has a Card in the sidebar (CONTEXT.md "Raised").
    #[must_use]
    pub const fn is_raised(&self) -> bool {
        matches!(self.standing, Some(Standing::Raised))
    }

    /// This Session's standing, as the Finder badges it — [`FinderCard::badge`]'s own rule, kept
    /// here so the join in [`CatalogView::finder_cards`] cannot be the place it is decided.
    ///
    /// **Precedence, one badge deep**: Buried, then Superseded, then Raised.
    ///
    /// - Buried wins over everything else: `Standing` (M1+L11) makes tracked-and-buried at once
    ///   structurally impossible rather than something to repair, so a Finder that reads
    ///   [`Self::standing`] can never disagree with the sidebar about which one a Session is —
    ///   there is only ever the one fact to read.
    /// - Superseded wins over Raised: a Superseded Session that still has its own Card is the
    ///   *live-ancestor* honesty exception (`ADR-0012` — hiding a running Session would be lying
    ///   about state), and losing that badge to `raised` in the one other place this Session is
    ///   findable would make it look like an ordinary Card with nothing more to say. `raised`
    ///   already says "it has a Card"; a Card the Finder scope is even open on is not in danger of
    ///   being read as buried, so nothing is lost by yielding the one slot.
    #[must_use]
    pub const fn badge(&self) -> Option<FinderBadge> {
        if self.is_buried() {
            Some(FinderBadge::Buried)
        } else if self.superseded {
            Some(FinderBadge::Superseded)
        } else if self.is_raised() {
            Some(FinderBadge::Raised)
        } else {
            None
        }
    }
}
