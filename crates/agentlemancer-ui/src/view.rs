//! What the UI is allowed to see this frame, and the flat row list both `draw` and
//! `handle_key` walk.
//!
//! [`UiView`] is the whole input surface: ten borrowed values, none of them owned or
//! remembered by the UI. A frame is drawn from exactly this and thrown away, which is what makes
//! "the UI never displays a state the core did not derive" checkable — there is nowhere for an
//! invented state to come from.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    Card, CardId, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind, Fold, HarnessKind,
    InertText, ListingState, PaneId, TrackingState,
};
use agentlemancer_core::github::{BranchEpochs, GithubFacts};
use agentlemancer_core::ledger::LedgerBook;
use agentlemancer_core::plan::GoChoice;
use agentlemancer_core::ports::{PaneObservation, SHADOWREALM_WORKSPACE};
use agentlemancer_core::preview::PreviewReading;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;

use crate::catalog::CatalogView;
use crate::notice::Notices;
use crate::state::{DeadAgents, ListChoices, Sections, Selection, UiState};

/// Everything one frame may look at, bundled by the shell.
///
/// Ten inputs, each answering a question the others cannot:
///
/// | Field | Why `Derived` alone is not enough |
/// |---|---|
/// | `derived` | The tick's truth: projects in `ADR-0031`'s order, their worktree rows, Cards with states and this-tick panes. |
/// | `tracking` | Crypt collapse and the Lineage folds are *persisted choices*, not derived facts, so `reconcile` does not put them in `Derived`. The UI reads them through the public getters and never writes them. |
/// | `catalog` | The **Catalog** is by definition the Sessions the sidebar does *not* show (buried ones included). Search spans it, so it has to arrive separately. |
/// | `notices` | Degradation (`PortReach`/`HarnessReach`/skipped entries, failed actions) is observed by the shell, not by `reconcile`. Without this field a degraded tick would render identically to a healthy one — the exact silence detection.feature forbids. |
/// | `panes` | The Portal picker (`p`) lists **panes**, not Cards: the Portal is usually somebody's editor or shell, which by definition has no Session and therefore no Card. `Derived` holds only Cards, so this is the one thing on screen that cannot come from it. |
/// | `own_pane` | agentlemancer's own pane, read once at startup, so the Portal picker never offers it. |
/// | `occupants` | Best-effort answers to "who lives there" for the panes above — a pane is not a Card, so this cannot come from `derived` either; see [`PaneOccupant`]. |
/// | `since` | When the shell first saw each Card in its current state (`ADR-0031`'s section order, R1). Shell memory, never persisted, so `reconcile` cannot know it. |
/// | `now` | The monotonic instant this frame is drawn at, which every age on screen (the info overlay's, a section row's) is measured to. `Derived` is a tick old by the time a frame draws it. |
/// | `cockpit` | What the cockpit's own lanes answered outside the tick — the preview's latest reading, the `gh` lane's PR answers and rate reading, each worktree's branch epoch — and when the shell accepted the latest tick, which bounds how fresh a pane may be to read (`ADR-0034`, R17/R30/R46). Shell memory, not `reconcile`'s. |
///
/// Borrowed, not owned: the bundle lives for one frame. Nothing here may be stashed in
/// [`UiState`] — a remembered `Derived` is a stale `Derived`, and
/// rendering one would be the lie this crate exists to prevent.
#[derive(Debug, Clone, Copy)]
pub struct UiView<'a> {
    /// This tick's renderable truth, straight from `reconcile`.
    pub derived: &'a Derived,
    /// The user's persisted choices — read for Crypt collapse and the Lineage folds. Never mutated
    /// here: only `reconcile` and `plan` may edit it (its fields are crate-private to core).
    pub tracking: &'a TrackingState,
    /// The Catalog as the search overlay renders it, refreshed by the shell. See
    /// [`CatalogView::unloaded`] for the honest "not asked yet" value.
    pub catalog: &'a CatalogView,
    /// What degraded, as the shell observed it. Empty is a positive claim that nothing did.
    pub notices: &'a Notices,
    /// Every pane this tick observed, in the mux's own order — the candidates the Portal
    /// picker offers.
    ///
    /// Read by nothing else, and deliberately not folded into `derived`: a pane is not domain
    /// state (`reconcile` turns exactly the panes that belong to a Card into `VerifiedPane`s and
    /// drops the rest), so this is a raw observation the picker shows and the user chooses from.
    /// Empty means the mux reported none, or could not be read — the picker says so rather than
    /// offering a stale list.
    pub panes: &'a [PaneObservation],
    /// The TUI process's own pane — its own `$WEZTERM_PANE`, read once at startup — or `None`
    /// when it could not be determined (not running inside a `WezTerm` pane, most often a test).
    ///
    /// Read here, never inferred: agentlemancer's own pane is designatable as the Portal in principle (it
    /// is a pane like any other), but the next arrival would then split the sidebar and banish
    /// agentlemancer itself (FIX 5). [`Self::pickable_panes`] is the one place this field is used —
    /// excluding agentlemancer's own pane from the picker's candidates — and it is deliberately not
    /// folded into `panes` itself, so a caller cannot forget to exclude it by forgetting to call
    /// the right method.
    pub own_pane: Option<PaneId>,
    /// Best-effort attribution for every pane in `panes`, keyed by [`PaneOccupant::pane`] — the
    /// material the picker's rows show under "who lives there". Built by the shell once per tick
    /// from this same tick's process table and `derived.cards`, never by this crate: attributing
    /// a process to a Harness, or a pane to a tracked Card, is knowledge this crate has no
    /// business re-deriving a second time (`core::reconcile` already does the Card-owning half of
    /// it; `agentlemancer::run` does the rest). Absent from this slice for a pane no attribution could
    /// be made for — an honest omission, not a placeholder entry with every field `None`.
    pub occupants: &'a [PaneOccupant],
    /// When the shell first saw each Card in its current state — the "oldest change first" key
    /// of the two sections (`ADR-0031` "The list", R1). Empty after a restart, when every
    /// Card ties and the tree order stands.
    pub since: &'a StateSince,
    /// The shell's monotonic clock reading for this frame (`ADR-0024`'s `ElapsedMillis`), or
    /// `None` when the shell has no clock to read (an injected test shell). Ages are measured to
    /// it; without it every age reads `?` rather than a number nobody measured.
    pub now: Option<ElapsedMillis>,
    /// The cockpit's facts from outside the tick: the preview lane's reading, the `gh` lane's
    /// answers, the branch epochs and the latest accepted tick's instant ([`CockpitFacts`]).
    /// [`CockpitFacts::EMPTY`] for a shell with no lanes.
    pub cockpit: &'a CockpitFacts,
}

/// What the shell holds for the cockpit outside `Derived` (R17, R30, R46): lent to
/// every frame through [`UiView::cockpit`], never stored in [`UiState`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CockpitFacts {
    /// The preview lane's latest reading the shell kept: only one for the target it last asked
    /// for (any other is dropped on arrival), and drawn only for its own
    /// [`PreviewIdentity`](agentlemancer_core::preview::PreviewIdentity). `None` before the first.
    pub preview: Option<PreviewReading>,
    /// When the shell accepted the latest tick, on the same monotonic clock as
    /// [`UiView::now`] (R30): a pane is no fresher than this. `None` before the first accepted
    /// tick, and in a shell with no clock.
    pub accepted_at: Option<ElapsedMillis>,
    /// The `gh` lane's answers the shell kept, its latest rate reading and whether the lane is
    /// on (R17): the `PR:` and `checks:` lines and the info overlay's `GitHub:` line read them,
    /// through [`Self::github`]. `None` until the shell holds any — read as
    /// [`GithubFacts::NONE`] — so [`Self::EMPTY`] stays a constant every frame can borrow for
    /// `'static`.
    pub github: Option<GithubFacts>,
    /// Each listed worktree's branch epoch (R46), renewed by the shell on every accepted tick
    /// that shows it on another branch: the PR planner puts it in every asked branch, through
    /// [`Self::epochs`]. `None` until the shell has observed a tick.
    pub epochs: Option<BranchEpochs>,
    /// The ledger lane's readings the shell kept (ADR-0049), memory only: the info overlay's
    /// ledger block reads them, through [`Self::ledger`]. `None` until the shell holds any, so
    /// [`Self::EMPTY`] stays a constant every frame can borrow for `'static`. Never read by
    /// `reconcile` or `plan`.
    pub ledger: Option<LedgerBook>,
}

/// What [`CockpitFacts::github`] reads while the shell holds no GitHub facts.
static NO_GITHUB_FACTS: GithubFacts = GithubFacts::NONE;

/// What [`CockpitFacts::ledger`] reads while the shell holds no book.
static NO_LEDGER: LedgerBook = LedgerBook::new();

/// What [`CockpitFacts::epochs`] reads while the shell has observed no tick.
static NO_BRANCH_EPOCHS: BranchEpochs = BranchEpochs::new();

impl CockpitFacts {
    /// No reading, no accepted tick, no answer, no epoch, the lane on: what a shell with no lanes
    /// lends every frame.
    pub const EMPTY: Self = Self {
        preview: None,
        accepted_at: None,
        github: None,
        epochs: None,
        ledger: None,
    };

    /// The GitHub facts the shell holds, or [`GithubFacts::NONE`].
    #[must_use]
    pub fn github(&self) -> &GithubFacts {
        self.github.as_ref().unwrap_or(&NO_GITHUB_FACTS)
    }

    /// The ledger book the shell holds, or an empty one.
    #[must_use]
    pub fn ledger(&self) -> &LedgerBook {
        self.ledger.as_ref().unwrap_or(&NO_LEDGER)
    }

    /// The branch epochs the shell holds, or none.
    #[must_use]
    pub fn epochs(&self) -> &BranchEpochs {
        self.epochs.as_ref().unwrap_or(&NO_BRANCH_EPOCHS)
    }
}

impl<'a> UiView<'a> {
    /// The panes the Portal picker may offer: every pane this tick observed, except
    /// agentlemancer's own (FIX 5, [`Self::own_pane`]'s docs) and any in the Shadowrealm — never
    /// offered as the Portal in the first place, rather than merely refused later if picked.
    ///
    /// **Amended `ADR-0009` (2026-08-10 addendum).** Being in the Shadowrealm is read straight off
    /// [`PaneObservation::workspace`] now — an observation, nothing remembered — rather than
    /// compared against a shell-remembered tab id.
    #[must_use]
    pub fn pickable_panes(&self) -> Vec<&'a PaneObservation> {
        self.panes
            .iter()
            .filter(|pane| Some(pane.pane) != self.own_pane)
            .filter(|pane| pane.workspace != SHADOWREALM_WORKSPACE)
            .collect()
    }

    /// What this tick attributed to `pane`, if anything — the picker's one lookup into
    /// [`Self::occupants`]. `None` covers both "this pane carries no attribution" and "this pane
    /// was not observed this tick" identically; either way there is nothing honest to show.
    #[must_use]
    pub fn occupant_of(&self, pane: PaneId) -> Option<&'a PaneOccupant> {
        self.occupants.iter().find(|occupant| occupant.pane == pane)
    }
}

/// Best-effort answer to "who lives in this pane", as the shell attributed it this tick — an
/// enrichment for the Portal picker only, never a domain fact `Derived` owns (a pane is not a
/// Card, and most panes the picker lists have no Session at all).
///
/// Both fields are independent honest absences, not a fallback chain resolved before this type is
/// built: [`crate::render::draw`] decides how to combine them (today: the Card title, being the
/// strongest identifier a user has, is shown ahead of the bare harness symbol when both are
/// known).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneOccupant {
    /// Which pane this describes.
    pub pane: PaneId,
    /// The Harness a process on this pane's tty was attributed to, when the process table
    /// named exactly one — mirroring `core::reconcile`'s own refusal to guess among several
    /// candidates. `None` covers no tty, an unreadable process table, nothing recognized there,
    /// and more than one distinct harness attributed to the same tty alike.
    pub harness: Option<HarnessKind>,
    /// The title of the tracked Card whose verified pane is this one, this tick, if any — the
    /// strongest identifier a user has, because it is the same text the sidebar itself shows for
    /// that Session.
    pub card_title: Option<String>,
    /// The kernel's own accounting name for the process on this pane's tty, when the process
    /// table named **exactly one distinct** one — `zsh`, `nvim`, `psql` (`ADR-0007`).
    ///
    /// The weakest of the three and the last resort of [`describe_pane`], and it exists because
    /// the pane a user designates as their Portal is *usually* the one with no Session at
    /// all: "your zsh pane in /Users/you/git/agentlemancer" is a place a person can find, where
    /// "pane 5" is agentlemancer's join key and the user's nothing.
    ///
    /// `None` on the same discipline the other two use: no tty, an unreadable process table, or
    /// **more than one distinct command on the tty** — a shell running something else names
    /// neither honestly, and picking one would be a guess about which the user means.
    pub command: Option<String>,
    /// Every **distinct** process name on this pane's tty, in the process table's own order —
    /// the material [`agentlemancer_core::target::eligibility`] decides a cast's destination from
    /// (`ADR-0017`).
    ///
    /// [`Self::command`]'s superset, and it exists because the two answer different questions.
    /// `command` answers *what is this pane, in one word* — so "more than one" is honestly `None`,
    /// since a pane running `zsh` and `psql` is neither. Eligibility asks *what would taking this
    /// pane hide*, and there "more than one" is the whole answer: it is precisely the shape that
    /// must be refused, and the refusal names every program it found.
    ///
    /// Empty means the process table said nothing about this pane — no tty, an unreadable table,
    /// or a pane it never mentioned. Never a claim that the pane is empty.
    pub commands: Vec<String>,
}

/// **`pane 5`** — a pane by its id and nothing else: the one true thing about every pane, and the
/// one spelling of it.
///
/// [`describe_pane`]'s own last resort (a pane nobody has observed yet) and its parenthesised
/// suffix both come from here, and so does the **compact tier** of any footer message that names a
/// pane ([`FooterMessage`](crate::state::FooterMessage), `ADR-0007`): when the budget cannot hold
/// the whole description, what is left is this — visibly less informative, never misleading, and
/// never an abbreviated path, which is the thing `ADR-0007` actually ruled out.
#[must_use]
pub fn bare_pane(pane: PaneId) -> String {
    format!("pane {}", pane.as_u64())
}

/// One pane described the way a person recognizes it: **"your `zsh` pane in
/// `/Users/you/git/agentlemancer` (pane 5)"** (`ADR-0007`).
///
/// The single spelling of that sentence, so no two surfaces can drift — the Portal
/// designation flash, the Portal-gone notice, a rotation's displaced occupant, and Jump's and
/// Call's own success lines all render a pane through here. `gentle doctor` deliberately does **not**:
/// it is the surface a reader uses to check ids against `wezterm cli list`, and prose there would
/// cost the report its one job.
///
/// Degrades a clause at a time to exactly what was observed, and never past the pane id, which is
/// always true:
///
/// | folder | occupant | rendering |
/// |---|---|---|
/// | known | known | `your zsh pane in /Users/you/git/agentlemancer (pane 5)` |
/// | known | unknown | `the pane in /Users/you/git/agentlemancer (pane 5)` |
/// | unknown | known | `your zsh pane on tab 3 (pane 5)` |
/// | unknown | unknown | `the pane on tab 3 (pane 5)` |
///
/// `observed` is this tick's own observation of the pane, or `None` when there is none — for a
/// pane agentlemancer created *this instant*, which is in no listing yet. That case renders `pane 5`
/// and stops, deliberately: describing a pane nobody has looked at would be an invention, and it
/// is the same absence spawn receipts exist for.
///
/// The occupant is the strongest thing known, in one fixed order — the tracked Card's own title,
/// else the Harness's wire name, else [`PaneOccupant::command`] — because a Card title
/// already implies the harness, and spending words on both would repeat a fact the title carries.
///
/// The folder is rendered whole after minting its safe presentation. No `~` abbreviation: this
/// crate reads no environment, and a path shortened against the wrong home is worse than a long
/// one. The process-derived command crosses the same value-policy boundary; neither raw value is
/// retained beside its presentation.
///
/// `occupant` is trusted for `pane` and no other: a mismatched `occupant.pane` (a caller's join
/// gone wrong) is treated as no occupant at all rather than attributing a stranger's tty/title to
/// this pane — the same "an absence, never a guess" discipline the rest of this function keeps.
#[must_use]
pub fn describe_pane(
    pane: PaneId,
    observed: Option<&PaneObservation>,
    occupant: Option<&PaneOccupant>,
) -> String {
    let Some(observed) = observed else {
        return bare_pane(pane);
    };
    let who = occupant
        .filter(|occupant| occupant.pane == pane)
        .and_then(|occupant| {
            occupant
                .card_title
                .clone()
                .or_else(|| {
                    occupant
                        .harness
                        .map(|harness| harness.wire_name().to_owned())
                })
                .or_else(|| {
                    occupant
                        .command
                        .as_deref()
                        .map(InertText::from_untrusted)
                        .map(|command| command.as_str().to_owned())
                })
        });
    let place = observed.cwd.as_ref().map_or_else(
        || format!("on tab {}", observed.tab.as_u64()),
        |cwd| {
            let cwd = InertText::from_untrusted(&cwd.to_string_lossy());
            format!("in {}", cwd.as_str())
        },
    );
    let id = bare_pane(pane);
    match who {
        Some(who) => format!("your {who} pane {place} ({id})"),
        None => format!("the pane {place} ({id})"),
    }
}

/// When agentlemancer first saw each Card in its current state (`ADR-0031` "The list", R1) —
/// the key the two sections order by, oldest change first.
///
/// **Shell memory, never persisted.** The shell owns the value and feeds it every accepted tick
/// through [`Self::observe`]; the UI only reads it, through [`UiView::since`]. After a restart it
/// starts empty, every Card is first seen at the same instant, and ties keep the tree order —
/// the accepted cost of adding no `state.json` key for an order that only matters inside one
/// section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateSince {
    /// Each Card's state at its last observation, and the instant that state was first seen.
    seen: BTreeMap<CardId, (CardState, ElapsedMillis)>,
}

impl StateSince {
    /// Records one accepted tick's Cards at `at`: a Card whose state is unchanged keeps the
    /// instant it was first seen in it, a Card in a new state (or new to the list) takes `at`,
    /// and a Card no longer listed is forgotten — its next appearance is a new observation.
    pub fn observe(&mut self, cards: &[Card], at: ElapsedMillis) {
        let mut next = BTreeMap::new();
        for card in cards {
            let first = match self.seen.get(&card.id) {
                Some((state, since)) if *state == card.state => *since,
                Some(_) | None => at,
            };
            next.insert(card.id.clone(), (card.state, first));
        }
        self.seen = next;
    }

    /// The instant `card` was first seen in its current state, or `None` when it has not been
    /// observed (it then sorts after every observed Card of its section, keeping tree order).
    #[must_use]
    pub fn since(&self, card: &CardId) -> Option<ElapsedMillis> {
        self.seen.get(card).map(|(_state, since)| *since)
    }
}

/// One of the two attention sections at the top of the list (`ADR-0031` "The list", CONTEXT.md
/// "Needs you" and "Working"). Each lists a copy of every Waiting, Done or Busy Card on top of
/// its agent row under its worktree, while `[list] sections` shows them (`ADR-0037`, C1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    /// Every Waiting Card, then every Done Card.
    NeedsYou,
    /// Every Busy Card.
    Working,
}

impl Section {
    /// Both sections, top to bottom.
    pub const ALL: [Self; 2] = [Self::NeedsYou, Self::Working];

    /// The section a Card in `state` is listed in, with its rank inside it (Waiting before Done),
    /// or `None` for a state no section lists. Exhaustive, so a new state has to be placed here.
    #[must_use]
    pub const fn of(state: CardState) -> Option<(Self, u8)> {
        match state {
            CardState::Waiting => Some((Self::NeedsYou, 0)),
            CardState::Done => Some((Self::NeedsYou, 1)),
            CardState::Busy => Some((Self::Working, 0)),
            CardState::Dead | CardState::Idle | CardState::Unknown => None,
        }
    }
}

/// One line-group of the list.
///
/// The single flattening of `Derived` + collapse into what is on screen, shared by [`draw`] and
/// [`handle_key`] so navigation can never address a row the renderer did not draw (and vice
/// versa). Rows, not lines, are the unit of selection. A row's height is not a property of its
/// kind: `cockpit::list_layout` computes every row's lines once per frame from the row, the
/// selection, the band and the list's width (`ADR-0035`), and drawing, scrolling and
/// hit-testing all read that one result.
///
/// [`draw`]: crate::render::draw
/// [`handle_key`]: crate::input::handle_key
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A section's header line (`NEEDS YOU n`, `WORKING n`). Passive: never a [`Selection`], and
    /// a click on it does nothing.
    SectionHeader {
        /// Which section it heads.
        section: Section,
        /// How many Cards the section lists.
        count: usize,
    },
    /// A Waiting, Done or Busy Card in its section — a copy of its agent row ([`Self::Card`]),
    /// drawn while `[list] sections` shows the sections (`ADR-0037`). One line; the selected
    /// one grows a second line with what its columns do not show. Its selection
    /// is [`Selection::Attention`]. An attention row has no Lineage fold (Arc 18, R5).
    AttentionCard {
        /// The Card.
        card: CardId,
        /// The section it is listed in.
        section: Section,
    },
    /// The **divider**: one line between the sections and the projects, drawn only when a
    /// section has a row (R5). Never a [`Selection`]; a click on it does nothing.
    Divider,
    /// A project's header line: its pill and its attention counts (R7). Selectable **even
    /// when the Crypt is collapsed** — that is what makes a collapsed Crypt re-openable.
    CryptHeader {
        /// The Crypt this header is for.
        group: CryptId,
        /// Its display title: [`Crypt::title`] minted inert (`ADR-0026`, [`crypt_title`]) — a
        /// project's title is a folder name, another program's bytes — so the header's width and
        /// truncation measure the spelling the screen shows.
        title: String,
        /// Whether the user has collapsed it, read from
        /// [`TrackingState::collapsed`](agentlemancer_core::domain::TrackingState::collapsed).
        collapsed: bool,
        /// The operator hid it and it is drawn only because a living agent is in it (V8): the
        /// header says so.
        hidden: bool,
        /// Why this project's worktrees are not known from a listing, when they are not: its
        /// first listing has not succeeded, or it was not asked this tick (`ADR-0031`: "the
        /// project header says so (Unknown, never 'no worktrees')"). `None` when a listing
        /// succeeded — fresh or stale — and for a project that is not a repository.
        listing: Option<ListingGap>,
        /// How many of its Cards are Waiting, Done and Busy this tick, so a collapsed project
        /// still says who in it needs you (R7).
        counts: CryptCounts,
    },
    /// One worktree row of an expanded project (`ADR-0031`, `ADR-0035`): `⌂ main` or `ψ short`,
    /// its cells, `✎` and agent glyphs (M: ahead/behind and lines too). One line;
    /// selectable as [`Selection::Chamber`].
    ChamberRow {
        /// The project it belongs to.
        group: CryptId,
        /// The worktree.
        chamber: ChamberId,
    },
    /// An **agent row**: a Card under its worktree, in that worktree's agent order (R6) —
    /// every Card has one, whatever its state (`ADR-0037`) — or a `CardId` with no `Card` this
    /// tick, drawn as an honest placeholder. One line; selected, a Waiting, Done or Busy Card's
    /// grows a second line with what its columns do not show (Q8 (a)); a **quiet
    /// row** — Idle, Unknown or Dead — never grows. Its selection is [`Selection::Card`].
    Card {
        /// The Card, resolved against `derived.cards` by the renderer.
        card: CardId,
    },
    /// One **Superseded** ancestor, shown because the user opened its head's **Lineage** fold
    /// (CONTEXT.md "Lineage", `ADR-0012`), right after its head's agent row — never after its
    /// attention row (Arc 18, R5). One line: it is a Dead Session the user is looking at in
    /// order to find it, not to watch it.
    ///
    /// A Card row in every way that matters — it selects, it is acted on, and `Row::card` answers
    /// for it — so Resurrect, Bury and Rename need no special case.
    FoldedCard {
        /// The ancestor.
        card: CardId,
        /// The head it is folded behind — the Card whose fold hides or shows this row.
        head: CardId,
    },
}

/// How many of a project's Cards are Waiting, Done and Busy this tick ([`Row::CryptHeader`],
/// R7) — the header draws each only when it is not zero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CryptCounts {
    /// Cards in [`CardState::Waiting`].
    pub waiting: usize,
    /// Cards in [`CardState::Done`].
    pub done: usize,
    /// Cards in [`CardState::Busy`].
    pub busy: usize,
}

impl CryptCounts {
    /// The counts over `cards`, each resolved against this tick's `Card`s; a `CardId` with no
    /// `Card` counts as nothing — absence is never a guess.
    #[must_use]
    pub fn of<'a>(view: &UiView<'_>, cards: impl Iterator<Item = &'a CardId>) -> Self {
        let mut counts = Self::default();
        for card in cards.filter_map(|card| card_of(view, card)) {
            match card.state {
                CardState::Waiting => counts.waiting += 1,
                CardState::Done => counts.done += 1,
                CardState::Busy => counts.busy += 1,
                CardState::Dead | CardState::Idle | CardState::Unknown => {}
            }
        }
        counts
    }
}

/// Why a repository's worktrees are not known from a listing this tick ([`Row::CryptHeader`]),
/// read from its [`ListingState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListingGap {
    /// No listing ever succeeded ([`ListingState::Never`]): the header reads `?`, and `i` on it
    /// says why.
    Never,
    /// The gather did not list it this tick ([`ListingState::NotAsked`]): the header reads `…`.
    NotAsked,
}

impl ListingGap {
    /// The gap a project's kind shows, or `None` when it has nothing to say.
    #[must_use]
    pub const fn of(kind: &CryptKind) -> Option<Self> {
        match kind {
            CryptKind::Repository { listing, .. } => match listing {
                ListingState::Never { .. } => Some(Self::Never),
                ListingState::NotAsked => Some(Self::NotAsked),
                ListingState::Fresh { .. } | ListingState::Stale { .. } => None,
            },
            CryptKind::Folder | CryptKind::Home | CryptKind::NoFolder => None,
        }
    }
}

/// How a project names itself on screen: [`Crypt::title`] minted inert (`ADR-0026`). The one
/// spelling its header, the Finder scope it opens and the info overlay share.
#[must_use]
pub fn crypt_title(crypt: &Crypt) -> String {
    InertText::from_untrusted(&crypt.title).as_str().to_owned()
}

impl Row {
    /// The Card this row is, or `None` for a header, the divider or a worktree row.
    ///
    /// A [`Self::FoldedCard`] and a [`Self::AttentionCard`] answer here too, deliberately: each is
    /// a Card, so every action that takes one takes it.
    #[must_use]
    pub const fn card(&self) -> Option<&CardId> {
        match self {
            Self::Card { card }
            | Self::FoldedCard { card, .. }
            | Self::AttentionCard { card, .. } => Some(card),
            Self::SectionHeader { .. }
            | Self::Divider
            | Self::CryptHeader { .. }
            | Self::ChamberRow { .. } => None,
        }
    }

    /// The Crypt this row is the header of, or `None` for every other row.
    #[must_use]
    pub const fn group(&self) -> Option<&CryptId> {
        match self {
            Self::CryptHeader { group, .. } => Some(group),
            Self::SectionHeader { .. }
            | Self::AttentionCard { .. }
            | Self::Divider
            | Self::ChamberRow { .. }
            | Self::Card { .. }
            | Self::FoldedCard { .. } => None,
        }
    }

    /// The [`Selection`] this row is — the one answer navigation, hit-testing and drawing all
    /// read, so "which row is selected" is decided once. `None` for a section header and the
    /// divider, the two passive rows.
    #[must_use]
    pub fn selection(&self) -> Option<Selection> {
        match self {
            Self::SectionHeader { .. } | Self::Divider => None,
            Self::AttentionCard { card, section } => {
                Some(Selection::Attention(card.clone(), *section))
            }
            Self::CryptHeader { group, .. } => Some(Selection::Crypt(group.clone())),
            Self::ChamberRow { chamber, .. } => Some(Selection::Chamber(chamber.clone())),
            Self::Card { card } | Self::FoldedCard { card, .. } => {
                Some(Selection::Card(card.clone()))
            }
        }
    }

    /// Whether this row is the one `selection` names.
    #[must_use]
    pub fn is_selected_by(&self, selection: &Selection) -> bool {
        self.selection().as_ref() == Some(selection)
    }
}

/// Flattens this frame's projects, worktrees and Cards into the rows actually on screen.
///
/// Contract (`ADR-0031` "The list", as amended by `ADR-0035` and `ADR-0037`):
///
/// - **While `choices.sections` shows them, the two sections come first**: [`Section::NeedsYou`]
///   (every Waiting Card, then every Done Card) and [`Section::Working`] (every Busy Card), each
///   under its own [`Row::SectionHeader`] and only when it holds a Card. Within a section the
///   order is by state, then **oldest change first** ([`UiView::since`]); ties — every Card
///   after a restart — keep the tree order (`derived.cards`). A Card in a collapsed or hidden
///   project is listed too: the sections answer "who needs me", not "what is expanded". Each
///   [`Row::AttentionCard`] is a copy: the Card keeps its agent row in the tree as well.
/// - Then [`Row::Divider`], when a section has a row (R5) — so never while
///   [`Sections::Hidden`].
/// - Then the projects in `derived.crypts` order (R6, already resolved by `reconcile`; nothing
///   here sorts). Each contributes a [`Row::CryptHeader`]; a collapsed one contributes only that.
/// - An expanded project contributes, per worktree in `Crypt::chambers` order (U4), one
///   [`Row::ChamberRow`] followed — while the worktree is open — by that worktree's **agent
///   rows**: every one of its Cards, whatever its state, in `Chamber::cards` order (R6), plus ids
///   `derived.cards` has no `Card` for, which render as an honest placeholder. A Card that
///   changes state keeps its agent row where it is (`ADR-0037`). A **folded** worktree
///   ([`TrackingState::folded_chambers`]) contributes its row alone — never fewer: whether a
///   worktree row is drawn is `ADR-0031`'s rule, never its fold.
/// - **A Card folded behind another contributes no row of its own** (`ADR-0012`). It appears as
///   a [`Row::FoldedCard`] immediately after its head's agent row — never after its attention
///   row (Arc 18, R5) — only while that head's fold is open
///   ([`TrackingState::lineage_expanded`]), in `Card::lineage.folded` order.
/// - **No Card is dropped silently.** `reconcile` places every Card of a project under exactly
///   one of its worktrees; a Card in `Crypt::cards` that no worktree row lists is still drawn,
///   after the project's worktree rows and directly under its header, rather than vanishing.
/// - **`choices.dead` is the one exception, and it is the operator's** (`.`, `[list] dead`):
///   while it is [`DeadAgents::Hidden`], a Dead Card contributes no [`Row::Card`] and no
///   [`Row::FoldedCard`] — an open fold lists only its living ancestors, and a Dead head takes
///   its fold with it. The header line says how many are hidden (`render::header_count`). A Card
///   with no `Card` this tick is not known to be Dead and keeps its placeholder row.
/// - **`rows_open`'s `open` is the sweep's one exception** (`ADR-0045`, `R` on a folded project's
///   header): that project is listed as if its fold were open, whatever the tracking says, so the
///   rows the operator is asked to check can be seen. Nothing is written. [`rows`] is
///   [`rows_open`] with no such project: the fold is read as the tracking holds it.
///
/// Deterministic and total: same inputs, same rows.
#[must_use]
pub fn rows(view: &UiView<'_>, choices: ListChoices) -> Vec<Row> {
    rows_open(view, choices, None)
}

/// [`rows`] with `open`'s project listed as if its fold were open (`ADR-0045`): the list a sweep
/// of a folded project draws and walks.
#[must_use]
pub fn rows_open(view: &UiView<'_>, choices: ListChoices, open: Option<&CryptId>) -> Vec<Row> {
    let ListChoices { dead, sections } = choices;
    let mut result = match sections {
        Sections::Shown => attention_rows(view),
        Sections::Hidden => Vec::new(),
    };
    if !result.is_empty() {
        result.push(Row::Divider);
    }
    for crypt in &view.derived.crypts {
        let collapsed = view.tracking.collapsed().contains(&crypt.id) && open != Some(&crypt.id);
        result.push(Row::CryptHeader {
            group: crypt.id.clone(),
            title: crypt_title(crypt),
            collapsed,
            hidden: crypt.hidden,
            listing: ListingGap::of(&crypt.kind),
            counts: CryptCounts::of(view, crypt.cards.iter()),
        });
        if collapsed {
            continue;
        }
        let folded_away = folded_away(view, crypt);
        let mut placed: BTreeSet<&CardId> = BTreeSet::new();
        for chamber in &crypt.chambers {
            result.push(Row::ChamberRow {
                group: crypt.id.clone(),
                chamber: chamber.id.clone(),
            });
            placed.extend(chamber.cards.iter());
            if !view.tracking.is_folded(&Fold::Chamber(chamber.id.clone())) {
                push_agent_rows(view, &mut result, chamber.cards.iter(), &folded_away, dead);
            }
        }
        let unplaced = crypt.cards.iter().filter(|card| !placed.contains(card));
        push_agent_rows(view, &mut result, unplaced, &folded_away, dead);
    }
    result
}

/// The Cards of `group` folded behind a head (`ADR-0012`): none of them is an agent row of its
/// own.
fn folded_away<'a>(view: &UiView<'a>, crypt: &'a Crypt) -> BTreeSet<&'a CardId> {
    crypt
        .cards
        .iter()
        .filter_map(|card| card_of(view, card))
        .flat_map(|card| card.lineage.folded.iter())
        .collect()
}

/// A row's own **Fold** and whether it is closed — what its arrow draws (`ADR-0037` "One fold",
/// Arc 18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowFold {
    /// The fold `space` and the arrow's click toggle on this row.
    pub fold: Fold,
    /// Whether it is closed now: the arrow reads `fold_closed`, and the toggle opens it.
    pub folded: bool,
}

/// The fold `row` carries an arrow for this frame, or `None` for a row with no arrow (R3, R4):
/// a project header always has one; a worktree row has one when at least one agent row
/// would be drawn under it open (after `dead`); an agent row has one when its Card has at least
/// one folded ancestor whose row would be drawn expanded (after `dead`). An attention row, a
/// folded ancestor, a section header and the divider have none. So a worktree with nothing
/// under it never looks folded, whatever `state.json` says.
///
/// The one answer the renderer's arrows, the arrows' click zones and `space` read.
#[must_use]
pub fn row_fold(view: &UiView<'_>, row: &Row, dead: DeadAgents) -> Option<RowFold> {
    let fold = match row {
        Row::CryptHeader { group, .. } => Fold::Crypt(group.clone()),
        Row::ChamberRow { group, chamber } => {
            let crypt = view
                .derived
                .crypts
                .iter()
                .find(|crypt| crypt.id == *group)?;
            let found = crypt.chambers.iter().find(|found| found.id == *chamber)?;
            let folded_away = folded_away(view, crypt);
            found
                .cards
                .iter()
                .any(|card| !folded_away.contains(card) && !is_hidden(view, card, dead))
                .then(|| Fold::Chamber(chamber.clone()))?
        }
        Row::Card { card } => card_of(view, card)?
            .lineage
            .folded
            .iter()
            .any(|ancestor| !is_hidden(view, ancestor, dead))
            .then(|| Fold::Lineage(card.clone()))?,
        Row::SectionHeader { .. }
        | Row::AttentionCard { .. }
        | Row::Divider
        | Row::FoldedCard { .. } => return None,
    };
    let folded = view.tracking.is_folded(&fold);
    Some(RowFold { fold, folded })
}

/// One run of agent rows, each followed by its open Lineage fold (the one place a fold is drawn,
/// Arc 18, R5) — leaving out a Dead Card while `dead` hides them.
fn push_agent_rows<'a>(
    view: &UiView<'_>,
    result: &mut Vec<Row>,
    cards: impl Iterator<Item = &'a CardId>,
    folded_away: &BTreeSet<&CardId>,
    dead: DeadAgents,
) {
    for card in cards.filter(|card| !folded_away.contains(card) && !is_hidden(view, card, dead)) {
        result.push(Row::Card { card: card.clone() });
        push_fold(view, result, card, dead);
    }
}

/// `head`'s open Lineage fold, one [`Row::FoldedCard`] per ancestor `dead` does not hide —
/// nothing while the fold is closed or `head` has no `Card` this tick.
fn push_fold(view: &UiView<'_>, result: &mut Vec<Row>, head: &CardId, dead: DeadAgents) {
    if !view.tracking.lineage_expanded().contains(head) {
        return;
    }
    let Some(found) = card_of(view, head) else {
        return;
    };
    for ancestor in &found.lineage.folded {
        if is_hidden(view, ancestor, dead) {
            continue;
        }
        result.push(Row::FoldedCard {
            card: ancestor.clone(),
            head: head.clone(),
        });
    }
}

/// Whether `dead` keeps `card` off the list: it hides Dead agents and `card` is Dead this tick.
/// A Card with no `Card` this tick is not known to be Dead, so it is never hidden.
fn is_hidden(view: &UiView<'_>, card: &CardId, dead: DeadAgents) -> bool {
    match dead {
        DeadAgents::Shown => false,
        DeadAgents::Hidden => {
            card_of(view, card).is_some_and(|found| found.state == CardState::Dead)
        }
    }
}

/// The two sections' rows, each under its header and only when it holds a Card. No Lineage fold
/// follows an attention row: a fold is part of the tree (Arc 18, R5).
fn attention_rows(view: &UiView<'_>) -> Vec<Row> {
    let mut result = Vec::new();
    for section in Section::ALL {
        // `(rank, unobserved, since, tree position)`: a stable key, so a tie keeps tree order.
        let mut members: Vec<(u8, bool, Option<ElapsedMillis>, usize, &CardId)> = view
            .derived
            .cards
            .iter()
            .enumerate()
            .filter_map(|(position, card)| match Section::of(card.state) {
                Some((of, rank)) if of == section => {
                    let since = view.since.since(&card.id);
                    Some((rank, since.is_none(), since, position, &card.id))
                }
                Some(_) | None => None,
            })
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_unstable_by_key(|(rank, unobserved, since, position, _)| {
            (*rank, *unobserved, *since, *position)
        });
        result.push(Row::SectionHeader {
            section,
            count: members.len(),
        });
        result.extend(members.into_iter().map(|(.., card)| Row::AttentionCard {
            card: card.clone(),
            section,
        }));
    }
    result
}

/// This tick's `Card` for `id`, or `None` when `derived` has none — the one lookup [`rows`] makes
/// into the tick's truth, and the reason a missing Card degrades to "nothing folded" rather than
/// to a hidden row.
fn card_of<'a>(view: &UiView<'a>, id: &CardId) -> Option<&'a Card> {
    view.derived.cards.iter().find(|card| &card.id == id)
}

/// The drawn worktree row `chamber` names this tick, with its project, or `None` when no drawn
/// project holds it (it was hidden, removed, or never drawn).
#[must_use]
pub fn find_chamber<'a>(
    derived: &'a Derived,
    chamber: &ChamberId,
) -> Option<(&'a Crypt, &'a Chamber)> {
    derived.crypts.iter().find_map(|crypt| {
        crypt
            .chambers
            .iter()
            .find(|candidate| &candidate.id == chamber)
            .map(|found| (crypt, found))
    })
}

/// The worktree row a Card sits under this tick, with its project — `None` for a Card no drawn
/// worktree lists (a folded ancestor is listed under its own worktree, like its head).
#[must_use]
pub fn chamber_of_card<'a>(
    derived: &'a Derived,
    card: &CardId,
) -> Option<(&'a Crypt, &'a Chamber)> {
    derived.crypts.iter().find_map(|crypt| {
        crypt
            .chambers
            .iter()
            .find(|chamber| chamber.cards.contains(card))
            .map(|found| (crypt, found))
    })
}

/// The go-to picker's choices for one worktree, in the order it lists them: every
/// place in (window, tab, pane) order — [`Chamber::places`]' own order — then a new tab at the
/// folder, then the Portal. The one list the picker's drawing, stepping and preselection walk,
/// so `j`/`k` can never highlight a row the screen did not draw.
#[must_use]
pub fn go_choices(chamber: &Chamber) -> Vec<GoChoice> {
    chamber
        .places
        .iter()
        .map(|place| GoChoice::Place(place.pane.pane()))
        .chain([GoChoice::NewTab, GoChoice::InPortal])
        .collect()
}

/// The place picker's candidates for one worktree (`ADR-0044`, L7): its places that are not parked
/// — a split beside a parked pane would land in the Shadowrealm, out of sight — in
/// [`Chamber::places`]' own (window, tab, pane) order. The one list the picker's drawing and
/// stepping walk.
#[must_use]
pub fn landing_places(chamber: &Chamber) -> Vec<&agentlemancer_core::domain::Place> {
    chamber
        .places
        .iter()
        .filter(|place| !place.parked)
        .collect()
}

/// The place the go-to picker ranks first (`ADR-0031` "Ranking"): the one whose latest focus
/// observation took the highest [`FocusSeq`](crate::state::FocusSeq), or `None` when neither
/// source has observed any of the worktree's places — the "tab order" case, where the picker
/// preselects the first place and its footer says so.
#[must_use]
pub fn ranked_place(chamber: &Chamber, ui: &UiState) -> Option<PaneId> {
    chamber
        .places
        .iter()
        .filter_map(|place| {
            let pane = place.pane.pane();
            ui.focus_seq(pane).map(|seq| (seq, pane))
        })
        .max()
        .map(|(_, pane)| pane)
}

/// How a worktree row names itself: `main` for the main checkout, else the folder's own name —
/// unless another linked worktree of the same project shares that name, in which case the
/// shortest tail of its path no such sibling ends with (`fix` beside `fix` reads `team-a/fix`
/// and `team-b/fix`). Two rows reading alike would be two places the user cannot tell apart.
///
/// The distinguishing folder comes first, so a label the row truncates keeps it. Minted inert
/// (`ADR-0026`) — a folder name is another program's bytes.
#[must_use]
pub fn chamber_label(crypt: &Crypt, chamber: &Chamber) -> String {
    if chamber.main {
        return "main".to_owned();
    }
    let clashing: Vec<&Path> = crypt
        .chambers
        .iter()
        .filter(|other| !other.main && other.id != chamber.id && other.title == chamber.title)
        .map(|other| other.id.as_path())
        .collect();
    let label = if clashing.is_empty() {
        chamber.title.clone()
    } else {
        let own: Vec<&std::ffi::OsStr> = chamber.id.as_path().iter().collect();
        (2..=own.len())
            .map(|take| own[own.len() - take..].iter().collect::<PathBuf>())
            .find(|tail| clashing.iter().all(|other| !other.ends_with(tail)))
            .unwrap_or_else(|| chamber.id.as_path().to_path_buf())
            .to_string_lossy()
            .into_owned()
    };
    InertText::from_untrusted(&label).as_str().to_owned()
}

/// The name a worktree is drawn by in the list — its row and a selected attention row's second
/// line (X4 (5)): its **short name** ([`Chamber::short`], `main` for the main
/// checkout) — unless another linked worktree of the same project shares its folder name, where
/// the short names would read alike too and [`chamber_label`]'s distinguishing tail is drawn
/// instead (two rows reading alike would be two places the user cannot tell apart, `ADR-0031`).
/// Minted inert (`ADR-0026`) — a short name is cut from another program's bytes.
#[must_use]
pub fn worktree_name(crypt: &Crypt, chamber: &Chamber) -> String {
    let clashes = !chamber.main
        && crypt
            .chambers
            .iter()
            .any(|other| !other.main && other.id != chamber.id && other.title == chamber.title);
    if clashes {
        chamber_label(crypt, chamber)
    } else {
        InertText::from_untrusted(&chamber.short)
            .as_str()
            .to_owned()
    }
}
