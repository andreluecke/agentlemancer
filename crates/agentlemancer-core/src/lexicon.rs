//! The lexicon: one two-column table mapping every word agentlemancer *says* to the vocabulary the
//! presentation mode picked.
//!
//! agentlemancer's canon is a necromancer's: a Session is Summoned, Resurrected, Jumped to, Called,
//! Slain, Buried and Raised, and it lives in a Crypt beside the Shadowrealm. That canon is not
//! negotiable — it is CONTEXT.md, it is every identifier in this workspace, and `ADR-0015` says
//! why it stays. What *is* negotiable is which words reach the screen. A user who wants
//! "go to" and "park" instead of "Jump" and "Banish" sets `[theme] mode = "plain"` (`ADR-0051`)
//! and gets them, without a single identifier moving.
//!
//! # The two tiers, and why there are exactly two
//!
//! **Tier 1 — [`Term`]: the table.** One variant per canonical CONTEXT.md entry (plus the
//! lower-cased badge spellings, which are the same concept drawn differently), each carrying a
//! [`Pair`] — the necromancer column and the plain column, side by side on one line. A [`Term`]
//! is rendered where a **bare word** is drawn: a badge, an action label, an overlay title. It is
//! never substituted into a sentence.
//!
//! **Tier 2 — [`Phrase`]: whole strings.** A multi-word display string is stored whole, in both
//! vocabularies, because that is the only way to keep both readable. "no Raised Sessions" does
//! not become "no shown sessions" by swapping a word; it becomes "no sessions shown", and the
//! difference is the entire point of this module.
//!
//! # The grammar rule
//!
//! **Nothing is ever assembled by substituting a [`Term`] into a shared sentence template.** A
//! sentence that names a domain word is written out once per vocabulary, whole, at the site that
//! renders it — an exhaustive `match` on [`Words`], so a vocabulary added later cannot compile
//! until every sentence has answered for it. `crate::plan`'s refusal and confirmation prose is
//! the largest instance of this rule; `ADR-0015` records why the sentences stayed beside their
//! own `RefusalReason` variants instead of moving here.
//!
//! The rule exists because English does not survive word substitution. "cannot Jump to X: it is
//! Dead, with no live pane to jump to" is a sentence; the same template with "go to" spliced in
//! twice reads "cannot Go to X … no live pane to go to to". The type system cannot catch that.
//! Writing the sentence twice can.
//!
//! # What the type system guarantees
//!
//! Every [`Term`] and every [`Phrase`] answers with a [`Pair`], and a [`Pair`] is a struct with
//! **both** fields required. A new entry with no plain wording is not a fallback and not an empty
//! string — it is a compile error, at the line where the entry was added. That is the whole
//! anti-drift mechanism inside this crate; `CONTEXT.md` is held to the same table by
//! `context_md_names_every_plain_word`, below.
//!
//! # What deliberately does **not** translate
//!
//! Identifiers, CONTEXT.md's canon, the `gentle` subcommand names, config keys and their values,
//! `state.json`, the hook wire format, `gentle doctor`'s row labels and section headers, and the six
//! Card **state** words (`Dead`, `Busy`, `Waiting`, `Idle`, `Unknown`, `Done` — already plain
//! English in both columns; a divergence was looked for and not invented). `ADR-0015` states the
//! reason for each.

use core::fmt;

/// Which vocabulary the surfaces speak — a closed set, so a third vocabulary must be answered for
/// at every site rather than falling through to today's words.
///
/// Cosmetic by construction: nothing agentlemancer *observes*, *decides*, or *writes to disk* reads
/// this value. It selects display strings and nothing else, which is why an unrecognized value in
/// `config.toml` costs the preference rather than the sidebar (`agentlemancer::config`'s module doc,
/// "Failure honesty").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Words {
    /// agentlemancer's own vocabulary: Summon, Resurrect, Jump, Call, Slay, Bury, Raise, Crypt,
    /// Shadowrealm. **The default**, and the words every doc, ADR and identifier uses.
    #[default]
    Necromancer,
    /// Boring words for the same things: start, resume, go to, bring here, quit, hide, show,
    /// folder, parked. For a user who wants the tool without the theme, or a shared screen where
    /// "Slay" is the wrong word to have on it.
    Plain,
}

impl Words {
    /// Every vocabulary, in the order `gentle doctor` and the accepted-values list print them.
    pub const ALL: [Self; 2] = [Self::Necromancer, Self::Plain];

    /// The value `gentle doctor` prints for a vocabulary (`theme words:`).
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Necromancer => "necromancer",
            Self::Plain => "plain",
        }
    }

    /// The vocabulary a key names, or `None` for a word no vocabulary answers to.
    ///
    /// Exact match; the typo case is not guessed at.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|words| words.key() == key)
    }

    /// Every vocabulary key, as `gentle doctor` prints them.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["necromancer", "plain"]
    }
}

impl fmt::Display for Words {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// One row of the table: the same thing said two ways.
///
/// **Both fields are required**, which is the point: a [`Term`] or [`Phrase`] added without a
/// plain wording does not compile. There is no `Option`, no fallback to the necromancer column,
/// and no empty string — a half-translated vocabulary would be a surface that lies about which
/// words the user chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Pair {
    /// agentlemancer's own word — what every surface renders today, byte for byte.
    pub necromancer: &'static str,
    /// The boring word for the same thing.
    pub plain: &'static str,
}

impl Pair {
    /// The column `words` selects.
    #[must_use]
    pub const fn pick(self, words: Words) -> &'static str {
        match words {
            Words::Necromancer => self.necromancer,
            Words::Plain => self.plain,
        }
    }
}

/// One **bare word** a surface draws: a badge, an action label, an overlay title, a state word.
///
/// Every variant names a CONTEXT.md entry through [`Term::canon`], and
/// `context_md_names_every_plain_word` holds the two files to each other. Where one concept is
/// drawn in two shapes — the action **Bury** and the badge `buried` — there are two variants
/// naming one canonical entry, because they are two strings on screen even though they are one
/// idea in the glossary.
///
/// **Never substituted into a sentence** (module doc, "The grammar rule"). A rendered sentence
/// that names a domain word is written whole, per vocabulary, at its own site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Term {
    /// What a Session runs inside (CONTEXT.md "Harness").
    Harness,
    /// The AI doing the work inside a Harness (CONTEXT.md "Agent").
    Agent,
    /// One conversation with a Harness (CONTEXT.md "Session").
    Session,
    /// agentlemancer's handle on a Session (CONTEXT.md "Card").
    Card,
    /// Every Session persisted on the machine (CONTEXT.md "Catalog").
    Catalog,
    /// A Session that has a Card in the sidebar (CONTEXT.md "Raised"), as prose names it.
    Raised,
    /// The same standing as the Finder's own lower-case badge (CONTEXT.md "Raised").
    RaisedBadge,
    /// The full-screen overlay onto the Catalog (CONTEXT.md "Finder").
    Finder,
    /// A project: one collapsible section of the list, observed (CONTEXT.md "Crypt").
    Crypt,
    /// A worktree row of a project (CONTEXT.md "Chamber").
    Chamber,
    /// A pane observed this tick whose cwd lies in a worktree (CONTEXT.md "Place").
    Place,
    /// Where a Summon's new pane goes (CONTEXT.md "Landing", `ADR-0042`).
    Landing,
    /// A branch name made into one folder name (CONTEXT.md "Slug", `ADR-0042`).
    Slug,
    /// Deleting a linked worktree through git on the operator's request (CONTEXT.md "Remove",
    /// `ADR-0043`).
    Remove,
    /// The operator's `R` on a repository Crypt's header: its worktrees checked in the list and
    /// removed one at a time after one confirmation (CONTEXT.md "Sweep", `ADR-0045`).
    Sweep,
    /// The operator's `P` on a repository Crypt's header: git's own prune of its stale worktree
    /// registrations, after a preview (CONTEXT.md "Prune", `ADR-0056`).
    Prune,
    /// A branch with commits of its own that landed on the base or merged on GitHub at its tip
    /// (CONTEXT.md "Proven merged", `ADR-0043`).
    ProvenMerged,
    /// The mark on a hidden project or worktree drawn only for its agents (CONTEXT.md
    /// "Hidden") — always lower case.
    Hidden,
    /// The section of a copy of every Waiting, then Done, Card (CONTEXT.md "Needs you").
    NeedsYou,
    /// The section of a copy of every Busy Card (CONTEXT.md "Working").
    Working,
    /// An agent's one-line row under its worktree — every agent has one (CONTEXT.md "Agent row",
    /// `ADR-0037`).
    AgentRow,
    /// The agent row of an Idle, Unknown or Dead agent (CONTEXT.md "Quiet row").
    QuietRow,
    /// What a project, a worktree or a Lineage head hides under it, opened or closed by `space`
    /// or its arrow (CONTEXT.md "Fold", `ADR-0037`).
    Fold,
    /// The line between the sections and the first project (CONTEXT.md "Divider").
    Divider,
    /// A worktree's development, review and merge cells (CONTEXT.md "Cells").
    Cells,
    /// The wide layout: the list plus the detail pane, at 80 columns or more (CONTEXT.md
    /// "Cockpit").
    Cockpit,
    /// The cockpit's right-hand pane: every fact about the selection, and its actions
    /// (CONTEXT.md "Detail").
    Detail,
    /// The monochrome tail of the selected agent's pane in the detail pane, read only while
    /// drawn — never the rule engine's read (CONTEXT.md "Preview").
    Preview,
    /// `WezTerm`'s own zoom of agentlemancer's pane to its whole tab (CONTEXT.md "Zoom").
    Zoom,
    /// The GitHub pull request whose head is a worktree branch's push repository and pushed name
    /// (CONTEXT.md "Pull request"), spelled `PR #n` on screen.
    PullRequest,
    /// GitHub's check rollup on a pull request's last commit (CONTEXT.md "Checks"); "no checks"
    /// is not zero checks.
    Checks,
    /// An explicitly installed bridge into a Harness's extension mechanism (CONTEXT.md
    /// "Integration").
    Integration,
    /// An executable the user wrote, which agentlemancer runs as its own child (CONTEXT.md "Spell").
    Spell,
    /// The overlay listing the Spells agentlemancer can find (CONTEXT.md "Spellbook").
    Spellbook,
    /// The one pane arrivals land in (CONTEXT.md "Portal").
    Portal,
    /// The hidden `WezTerm` workspace Banished panes live in (CONTEXT.md "Shadowrealm"), as prose
    /// names the place.
    Shadowrealm,
    /// The same place as the Card's own lower-case badge (CONTEXT.md "Shadowrealm").
    ShadowrealmBadge,
    /// A Session alive with no terminal of its own (CONTEXT.md "Detached") — a badge, always
    /// lower case.
    Detached,
    /// A Session more than one running process is running (CONTEXT.md "Contested") — a badge,
    /// always lower case.
    Contested,
    /// The line of Sessions one conversation left behind it (CONTEXT.md "Lineage") — a badge,
    /// always lower case, drawn with the count of rows it hides.
    Lineage,
    /// A Session another was proven to continue (CONTEXT.md "Superseded") — a badge, always
    /// lower case.
    Superseded,
    /// No running process for the Session (CONTEXT.md "Dead").
    Dead,
    /// The agent is actively working (CONTEXT.md "Busy").
    Busy,
    /// The agent needs a human (CONTEXT.md "Waiting").
    Waiting,
    /// The agent finished and sits at its prompt (CONTEXT.md "Idle").
    Idle,
    /// The state cannot be determined from the available signals (CONTEXT.md "Unknown").
    Unknown,
    /// A Session that ended a turn nobody has looked at since (CONTEXT.md "Done") — a Card
    /// state, the same word in both vocabularies.
    Done,
    /// What raised a Waiting state (CONTEXT.md "Cause") — one of a closed set of words, the same
    /// in both vocabularies ([`crate::domain::Cause::word`]).
    Cause,
    /// A Card that entered Needs you and has not been read since (CONTEXT.md "Unread",
    /// `ADR-0041`) — drawn bold, never spelled on screen today; the same word in both
    /// vocabularies.
    Unread,
    /// Start a brand-new agent (CONTEXT.md "Summon").
    Summon,
    /// Bring a Dead Card back to life (CONTEXT.md "Resurrect").
    Resurrect,
    /// Take a Card out of the sidebar without touching the Session (CONTEXT.md "Bury").
    Bury,
    /// The same choice as the Finder's own lower-case badge (CONTEXT.md "Bury").
    BuriedBadge,
    /// Focus a live Card's pane (CONTEXT.md "Jump").
    Jump,
    /// Bring a living Session's pane here (CONTEXT.md "Call").
    Call,
    /// Ask a living Session's agent to end (CONTEXT.md "Slay").
    Slay,
    /// Send a living Session's pane out of sight (CONTEXT.md "Banish").
    Banish,
    /// Give a Card a local alias (CONTEXT.md "Rename").
    Rename,
    /// Give a Session a Card (CONTEXT.md "Raise").
    Raise,
    /// Send a Session to a pane the user pointed at (CONTEXT.md "Cast").
    Cast,
    /// The same action's own standing marker, as the Finder's banner names it while a Session is
    /// waiting for a destination (CONTEXT.md "Cast") — always lower case.
    Armed,
    /// How long the turns took (CONTEXT.md "Turn time").
    TurnTime,
    /// How long the model worked (CONTEXT.md "Model time").
    ModelTime,
    /// How long tools worked (CONTEXT.md "Tool time").
    ToolTime,
    /// How long the Session waited on a person (CONTEXT.md "Waiting time").
    WaitingTime,
    /// The sum a stat's executions add, beside its wall clock (CONTEXT.md "Busy time").
    BusyTime,
}

impl Term {
    /// Every term, in the order CONTEXT.md defines them and `gentle doctor` would list them.
    pub const ALL: [Self; 66] = [
        Self::Harness,
        Self::Agent,
        Self::Session,
        Self::Card,
        Self::Catalog,
        Self::Raised,
        Self::RaisedBadge,
        Self::Finder,
        Self::Crypt,
        Self::Chamber,
        Self::Place,
        Self::Landing,
        Self::Slug,
        Self::Remove,
        Self::Sweep,
        Self::Prune,
        Self::ProvenMerged,
        Self::Hidden,
        Self::NeedsYou,
        Self::Working,
        Self::AgentRow,
        Self::QuietRow,
        Self::Fold,
        Self::Divider,
        Self::Cells,
        Self::Cockpit,
        Self::Detail,
        Self::Preview,
        Self::Zoom,
        Self::PullRequest,
        Self::Checks,
        Self::Integration,
        Self::Spell,
        Self::Spellbook,
        Self::Portal,
        Self::Shadowrealm,
        Self::ShadowrealmBadge,
        Self::Detached,
        Self::Contested,
        Self::Lineage,
        Self::Superseded,
        Self::Dead,
        Self::Busy,
        Self::Waiting,
        Self::Idle,
        Self::Unknown,
        Self::Done,
        Self::Cause,
        Self::Unread,
        Self::Summon,
        Self::Resurrect,
        Self::Bury,
        Self::BuriedBadge,
        Self::Jump,
        Self::Call,
        Self::Slay,
        Self::Banish,
        Self::Rename,
        Self::Raise,
        Self::Cast,
        Self::Armed,
        Self::TurnTime,
        Self::ModelTime,
        Self::ToolTime,
        Self::WaitingTime,
        Self::BusyTime,
    ];

    /// The CONTEXT.md entry this term is the display half of — its `**Heading**:` verbatim.
    ///
    /// Two terms may name one entry (the action **Bury** and the badge `buried`); no term names
    /// an entry that is not in CONTEXT.md, and no entry in CONTEXT.md goes unnamed. Both halves
    /// of that are asserted by `context_md_names_every_plain_word`.
    #[must_use]
    pub const fn canon(self) -> &'static str {
        match self {
            Self::Harness => "Harness",
            Self::Agent => "Agent",
            Self::Session => "Session",
            Self::Card => "Card",
            Self::Catalog => "Catalog",
            Self::Raised | Self::RaisedBadge => "Raised",
            Self::Finder => "Finder",
            Self::Crypt => "Crypt",
            Self::Chamber => "Chamber",
            Self::Place => "Place",
            Self::Landing => "Landing",
            Self::Slug => "Slug",
            Self::Remove => "Remove",
            Self::Sweep => "Sweep",
            Self::Prune => "Prune",
            Self::ProvenMerged => "Proven merged",
            Self::Hidden => "Hidden",
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::AgentRow => "Agent row",
            Self::QuietRow => "Quiet row",
            Self::Fold => "Fold",
            Self::Divider => "Divider",
            Self::Cells => "Cells",
            Self::Cockpit => "Cockpit",
            Self::Detail => "Detail",
            Self::Preview => "Preview",
            Self::Zoom => "Zoom",
            Self::PullRequest => "Pull request",
            Self::Checks => "Checks",
            Self::Integration => "Integration",
            Self::Spell => "Spell",
            Self::Spellbook => "Spellbook",
            Self::Portal => "Portal",
            Self::Shadowrealm | Self::ShadowrealmBadge => "Shadowrealm",
            Self::Detached => "Detached",
            Self::Contested => "Contested",
            Self::Lineage => "Lineage",
            Self::Superseded => "Superseded",
            Self::Dead => "Dead",
            Self::Busy => "Busy",
            Self::Waiting => "Waiting",
            Self::Idle => "Idle",
            Self::Unknown => "Unknown",
            Self::Done => "Done",
            Self::Cause => "Cause",
            Self::Unread => "Unread",
            Self::Summon => "Summon",
            Self::Resurrect => "Resurrect",
            Self::Bury | Self::BuriedBadge => "Bury",
            Self::Jump => "Jump",
            Self::Call => "Call",
            Self::Slay => "Slay",
            Self::Banish => "Banish",
            Self::Rename => "Rename",
            Self::Raise => "Raise",
            Self::Cast | Self::Armed => "Cast",
            Self::TurnTime => "Turn time",
            Self::ModelTime => "Model time",
            Self::ToolTime => "Tool time",
            Self::WaitingTime => "Waiting time",
            Self::BusyTime => "Busy time",
        }
    }

    /// **The table.** One row per term, both columns on one line.
    ///
    /// The left column is what every surface renders today, byte for byte — that is what makes
    /// `necromancer` the default in the strongest sense available: choosing it changes nothing.
    /// The right column is a boring word for the same thing, and it is *data*: retuning one is a
    /// one-line edit here plus the matching line in CONTEXT.md.
    ///
    /// Some rows are deliberately identical. `detached`, `contested` and `superseded` are already
    /// boring words, and the six state words are plain English in both vocabularies (module doc,
    /// "What deliberately does not translate"). A synonym invented only to make a column look
    /// busy would be a worse word chosen for a worse reason.
    ///
    /// Written as a `(necromancer, plain)` tuple per row rather than a `Pair` literal per row for
    /// exactly one reason: `cargo fmt`'s default breaks a struct literal across four lines, and a
    /// table whose rows are four lines tall is not a table anybody reads across. The arity is the
    /// same guarantee the struct's two required fields are — a row with one string does not
    /// type-check.
    #[must_use]
    pub const fn pair(self) -> Pair {
        let (necromancer, plain) = match self {
            // Core concepts.
            Self::Harness => ("harness", "CLI"),
            Self::Agent => ("agent", "agent"),
            Self::Session => ("Session", "session"),
            Self::Card => ("Card", "row"),
            Self::Catalog => ("Catalog", "session list"),
            Self::Raised => ("Raised", "shown"),
            Self::RaisedBadge => ("raised", "shown"),
            Self::Finder => ("Finder", "search"),
            Self::Crypt => ("Crypt", "project"),
            Self::Chamber => ("Chamber", "worktree"),
            Self::Place => ("place", "place"),
            Self::Landing => ("landing", "landing"),
            Self::Slug => ("slug", "slug"),
            Self::Remove => ("remove", "delete"),
            Self::Sweep => ("sweep", "sweep"),
            Self::Prune => ("prune registrations", "prune registrations"),
            Self::ProvenMerged => ("proven merged", "merged"),
            Self::Hidden => ("hidden", "hidden"),
            Self::NeedsYou => ("Needs you", "Needs you"),
            Self::Working => ("Working", "Working"),
            Self::AgentRow => ("agent row", "agent row"),
            Self::QuietRow => ("quiet row", "quiet row"),
            Self::Fold => ("fold", "fold"),
            Self::Divider => ("divider", "divider"),
            Self::Cells => ("cells", "cells"),
            // The cockpit's own words, WezTerm's word for its zoom: the same in both columns, as
            // Needs you and Working are — a necromancer synonym would only obscure them.
            Self::Cockpit => ("cockpit", "cockpit"),
            Self::Detail => ("detail", "detail"),
            Self::Preview => ("preview", "preview"),
            Self::Zoom => ("zoom", "zoom"),
            // GitHub's own words, the same in both columns (R19).
            Self::PullRequest => ("pull request", "pull request"),
            Self::Checks => ("checks", "checks"),
            Self::Integration => ("Integration", "integration"),
            Self::Spell => ("Spell", "script"),
            Self::Spellbook => ("Spellbook", "Scripts"),
            Self::Portal => ("Portal", "landing pane"),
            Self::Shadowrealm => ("Shadowrealm", "parking"),
            Self::ShadowrealmBadge => ("shadowrealm", "parked"),
            Self::Detached => ("detached", "detached"),
            Self::Contested => ("contested", "contested"),
            Self::Lineage => ("lineage", "older"),
            Self::Superseded => ("superseded", "superseded"),
            // Card states — plain English already, in both columns.
            Self::Dead => ("Dead", "Dead"),
            Self::Busy => ("Busy", "Busy"),
            Self::Waiting => ("Waiting", "Waiting"),
            Self::Idle => ("Idle", "Idle"),
            Self::Unknown => ("Unknown", "Unknown"),
            Self::Done => ("Done", "Done"),
            Self::Cause => ("cause", "cause"),
            Self::Unread => ("unread", "unread"),
            // Actions.
            Self::Summon => ("Summon", "Start"),
            Self::Resurrect => ("Resurrect", "Resume"),
            Self::Bury => ("Bury", "Hide"),
            Self::BuriedBadge => ("buried", "hidden"),
            Self::Jump => ("Jump", "Go to"),
            Self::Call => ("Call", "Bring here"),
            Self::Slay => ("Slay", "Quit"),
            Self::Banish => ("Banish", "Park"),
            Self::Rename => ("Rename", "Rename"),
            Self::Raise => ("Raise", "Show"),
            Self::Cast => ("cast", "send"),
            Self::Armed => ("armed", "picked"),
            Self::TurnTime => ("in service", "turn time"),
            Self::ModelTime => ("pondering", "model time"),
            Self::ToolTime => ("handiwork", "tool time"),
            Self::WaitingTime => ("awaiting", "waiting time"),
            Self::BusyTime => ("busy", "busy"),
        };
        Pair { necromancer, plain }
    }

    /// How this term is drawn in `words`.
    #[must_use]
    pub const fn display(self, words: Words) -> &'static str {
        self.pair().pick(words)
    }
}

/// One **multi-word display string** that cannot be assembled from [`Term`]s without breaking
/// English — stored whole in both vocabularies (module doc, "The grammar rule").
///
/// These are the fixed strings a surface draws with no runtime values in them: empty states,
/// overlay titles and key lines. A string that *does* interpolate something — a refusal naming a
/// Session, a success naming a pane — is not a [`Phrase`]: it is written whole at its own site,
/// under an exhaustive `match` on [`Words`], because a format string is not a value this enum can
/// hold without becoming a template language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phrase {
    /// The sidebar with nothing in it (`agentlemancer_ui::render::draw_list`).
    EmptySidebar,
    /// A `CardId` this tick has no `Card` for (`agentlemancer_ui::render`, both the ordinary and the
    /// folded-ancestor placeholder).
    NoCardForSession,
    /// The Finder's key line, unscoped (`agentlemancer_ui::render::FINDER_KEYS`).
    FinderKeys,
    /// The Finder's key line when it is scoped to one Crypt
    /// (`agentlemancer_ui::render::FINDER_SCOPED_KEYS`).
    FinderScopedKeys,
    /// The Finder over a Catalog that could not be read (`agentlemancer_ui::render::draw_finder`).
    CatalogNotLoaded,
    /// The Summon overlay's title bar (`agentlemancer_ui::render::draw_summon`).
    SummonTitle,
    /// The Summon overlay's key line (`agentlemancer_ui::render::draw_summon`).
    SummonKeys,
    /// The Portal picker's title bar (`agentlemancer_ui::render::draw_portal_picker`).
    PortalPickerTitle,
    /// The notice raised when the designated Portal is not among this tick's panes
    /// (`agentlemancer_ui::notice`) — its summary line.
    PortalGone,
    /// The Finder's key line when the selected row is **Raised**, so `enter` Jumps rather than
    /// Raises (`ADR-0016`) — a second whole string beside [`Self::FinderKeys`], never that string
    /// with a word swapped.
    FinderKeysRaised,
    /// The same, scoped to one Crypt — beside [`Self::FinderScopedKeys`].
    FinderScopedKeysRaised,
    /// The Finder title row's sort indicator while rows are ordered by match quality
    /// (`agentlemancer_ui::render::draw_finder_title`).
    FinderSortMatch,
    /// The same, while rows are ordered newest-first.
    FinderSortAge,
    /// The dim line-2 marker on a visible row whose folder is gone (`ADR-0016`). A **marker, not
    /// a facet**: filtering the whole Catalog by it would mean statting every row, and a facet
    /// that matched only what happened to be on screen would lie.
    FinderGoneFolder,
    /// The Finder's key line while a Session is **armed** (`ADR-0017`).
    ///
    /// **One string, scoped or not**, unlike [`Self::FinderKeys`]'s pair: while armed, the news is
    /// the arming and what to do about it, and `backspace widens` is the clause that gives way for
    /// it. A deliberate budget decision, not an omission.
    FinderKeysArmed,
    /// The pane picker's own title bar, drawn inside the Finder while armed (`ADR-0017`).
    TargetPickerTitle,
    /// The pane picker's key line (`ADR-0017`).
    TargetPickerKeys,
    /// The pane picker over a tick that observed no pane worth offering (`ADR-0017`).
    ///
    /// Distinct from "no matches": the picker offers panes, and having none is a fact about the
    /// mux rather than about the query.
    TargetPickerEmpty,
    /// The Finder's value hint for `age:`, drawn on the key line while the caret sits after that
    /// key with no value yet (`ADR-0018`).
    ///
    /// A [`Phrase`] rather than a list, because `age` has **no closed value set** to list: it is an
    /// operator and a span. The three examples inside it (`2w`, `<1h`, `>3d`) are query tokens and
    /// are therefore identical in both columns — what differs is the sentence explaining what a
    /// **bare** span means, which is prose about the language rather than the language.
    FinderHintAge,
    /// The Finder's value hint for `crypt:` (`ADR-0018`).
    ///
    /// The other open-valued key: there is no list of Crypts this module could be right about, so
    /// the hint says what kind of thing to type instead of pretending to enumerate one.
    FinderHintCrypt,
    /// The detail pane's `s`: Summon in the selection's folder (`agentlemancer_ui::render`'s
    /// `detail_actions`, `ADR-0033`).
    ActionSummonHere,
    /// The detail pane's `F`: the Finder scoped to the selection's project.
    ActionFinderHere,
    /// The detail pane's `enter` on a living agent: Jump.
    ActionJump,
    /// The detail pane's `c` on a living agent: Call.
    ActionCall,
    /// The detail pane's `c` on a Dead agent: Resurrect.
    ActionResurrect,
    /// The detail pane's `x` on a living agent: Slay (asks first).
    ActionSlay,
    /// The detail pane's `b`: Bury.
    ActionBury,
    /// The detail pane's `space` on an agent row with a Lineage arrow: show or hide it
    /// (`ADR-0037`: `l` is retired; `space` folds the selected row's own fold).
    ActionLineage,
    /// The flash `space` raises on a row that has no fold of its own (Arc 18, R6): an
    /// attention row, an agent row with no ancestors to show, a worktree with nothing under it,
    /// a section header, the divider.
    NothingToFold,
    /// The flash `ctrl-t` raises on a worktree row (Arc 18, R11): a worktree is never Cast
    /// (`ADR-0037`, D1), and the mouse is how one is armed — two clicks arm it, a third goes there.
    WorktreeNotCastable,
    /// The flash `d` raises on a row that is not a worktree row (`ADR-0043`, L20): what the key
    /// does, and where to press it.
    RemoveNeedsWorktree,
    /// The full-screen Finder's detail pane, `enter` on a Session with no Card: Raise it — the
    /// Finder key line's own words (`finder.toml`'s `enter_unraised`, R33).
    FinderActionRaise,
    /// The full-screen Finder's detail pane, `ctrl-t`: arm the Session for a cast — the Finder
    /// key line's own words (R33).
    FinderActionCast,
    /// The full-screen Finder's detail pane while armed, `esc`: take the arming off — the armed
    /// key line's own words (R33).
    FinderActionUnarm,
    /// The full-screen Finder's dim note on a Session with no Card (R33): what `enter`
    /// gives it, and why no list letter is offered yet.
    FinderNoteUnraised,
    /// The name field's title (`n`, `ADR-0044`); the project's title follows.
    NewWorktreeTitle,
    /// The name field's key line.
    NewWorktreeKeys,
    /// The name field's body while git runs.
    NewWorktreeCreating,
    /// The word a creation's outcome flash and notice open with.
    NewWorktreeAction,
    /// `n` with nothing selected, or no project on the selected row.
    CreateNeedsProject,
    /// `n` on a plain folder's row.
    CreateInPlainFolder,
    /// `n` on `~`.
    CreateInHome,
    /// `n` on `(no folder)`.
    CreateInNoFolder,
    /// `n` on a bare repository's hub.
    CreateInBareHub,
    /// A second `enter` while one creation runs.
    CreateBusy,
    /// The place picker's title (`s` on a worktree with two or more places); the worktree follows.
    LandingPickerTitle,
    /// The place picker's key line.
    LandingPickerKeys,
    /// `R` with nothing selected, or on a row that is not a project's header (`ADR-0045`).
    SweepNeedsHeader,
    /// `R` on a plain folder's header.
    SweepInPlainFolder,
    /// `R` on `~`.
    SweepInHome,
    /// `R` on `(no folder)`.
    SweepInNoFolder,
    /// A key the sweep does not bind.
    SweepKeys,
    /// `enter` while a row's facts are still being read.
    SweepStillReading,
    /// `enter` with no box checked.
    SweepNothingChecked,
    /// `space` on a row the sweep did not list.
    SweepNoRow,
    /// `R` or a Yes while a sweep runs.
    SweepBusy,
    /// `R` while a creation runs.
    SweepWhileCreating,
    /// `n` while a sweep runs.
    CreateWhileSweeping,
}

impl Phrase {
    /// Every phrase, for the completeness tests.
    pub const ALL: [Self; 58] = [
        Self::EmptySidebar,
        Self::NoCardForSession,
        Self::FinderKeys,
        Self::FinderScopedKeys,
        Self::CatalogNotLoaded,
        Self::SummonTitle,
        Self::SummonKeys,
        Self::PortalPickerTitle,
        Self::PortalGone,
        Self::FinderKeysRaised,
        Self::FinderScopedKeysRaised,
        Self::FinderSortMatch,
        Self::FinderSortAge,
        Self::FinderGoneFolder,
        Self::FinderKeysArmed,
        Self::TargetPickerTitle,
        Self::TargetPickerKeys,
        Self::TargetPickerEmpty,
        Self::FinderHintAge,
        Self::FinderHintCrypt,
        Self::ActionSummonHere,
        Self::ActionFinderHere,
        Self::ActionJump,
        Self::ActionCall,
        Self::ActionResurrect,
        Self::ActionSlay,
        Self::ActionBury,
        Self::ActionLineage,
        Self::NothingToFold,
        Self::WorktreeNotCastable,
        Self::RemoveNeedsWorktree,
        Self::FinderActionRaise,
        Self::FinderActionCast,
        Self::FinderActionUnarm,
        Self::FinderNoteUnraised,
        Self::NewWorktreeTitle,
        Self::NewWorktreeKeys,
        Self::NewWorktreeCreating,
        Self::NewWorktreeAction,
        Self::CreateNeedsProject,
        Self::CreateInPlainFolder,
        Self::CreateInHome,
        Self::CreateInNoFolder,
        Self::CreateInBareHub,
        Self::CreateBusy,
        Self::LandingPickerTitle,
        Self::LandingPickerKeys,
        Self::SweepNeedsHeader,
        Self::SweepInPlainFolder,
        Self::SweepInHome,
        Self::SweepInNoFolder,
        Self::SweepKeys,
        Self::SweepStillReading,
        Self::SweepNothingChecked,
        Self::SweepNoRow,
        Self::SweepBusy,
        Self::SweepWhileCreating,
        Self::CreateWhileSweeping,
    ];

    /// **The phrase table.** The left column is byte-for-byte what is rendered today.
    ///
    /// The right column is written as a sentence, not as the left column with words swapped:
    /// "no Raised Sessions" becomes "no sessions shown", not "no shown Sessions". That
    /// re-writing is the reason this tier exists at all.
    ///
    /// A `(necromancer, plain)` tuple per row, for [`Term::pair`]'s reason.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "one whole-string row per Phrase, each with both columns"
    )]
    pub const fn pair(self) -> Pair {
        let (necromancer, plain) = match self {
            Self::EmptySidebar => ("no Raised Sessions", "no sessions shown"),
            Self::NoCardForSession => (
                "no Card for this Session this tick",
                "no row for this session this tick",
            ),
            Self::FinderKeys => (
                "enter raise   ctrl-t cast   esc cancel",
                "enter show   ctrl-t send   esc cancel",
            ),
            Self::FinderScopedKeys => (
                "enter raise   ctrl-t cast   backspace widens",
                "enter show   ctrl-t send   backspace widens",
            ),
            Self::CatalogNotLoaded => ("Catalog not loaded", "session list not loaded"),
            Self::SummonTitle => ("summon", "new session"),
            Self::SummonKeys => (
                "j/k pick   enter/t/w summon   esc cancel",
                "j/k pick   enter/t/w start   esc cancel",
            ),
            Self::PortalPickerTitle => ("Portal", "landing pane"),
            Self::PortalGone => ("Portal gone", "landing pane gone"),
            Self::FinderKeysRaised => (
                "enter jump   ctrl-t cast   esc cancel",
                "enter go to   ctrl-t send   esc cancel",
            ),
            Self::FinderScopedKeysRaised => (
                "enter jump   ctrl-t cast   backspace widens",
                "enter go to   ctrl-t send   backspace widens",
            ),
            // The necromancer column names the sort *key*; the plain column names the *answer*,
            // which is what a title row three cells wide has room to say and what a reader of the
            // plain vocabulary is actually asking for ("show me the best ones" / "show me the
            // newest ones").
            Self::FinderSortMatch => ("match", "best"),
            Self::FinderSortAge => ("age", "newest"),
            Self::FinderGoneFolder => ("no crypt", "no folder"),
            // Armed. `esc` is spelled with what it *unwinds* rather than "cancel", because while
            // armed it does not close the Finder — it takes off one layer (`ADR-0017`).
            // `esc` here **unarms and keeps the Finder open** — it peels one layer, it does not
            // cancel the search. The plain column said "cancel", which promises the necromancer
            // column's own behaviour is something else and would send a user looking for their
            // query afterwards (`ADR-0017`, D10).
            Self::FinderKeysArmed => (
                "enter pick a pane   esc unarm",
                "enter pick a pane   esc unpick",
            ),
            Self::TargetPickerTitle => ("cast at", "send to"),
            Self::TargetPickerKeys => (
                "j/k pick   enter cast   esc back",
                "j/k pick   enter send   esc back",
            ),
            Self::TargetPickerEmpty => ("no panes to cast at", "no panes to send to"),
            // The three spans are the query language and are identical on purpose (`ADR-0018`);
            // only the clause about a bare span is translated, and it is translated by being said
            // differently rather than by swapping one word: the necromancer column names the
            // *span* the operator keeps, the plain column names the *rows* it keeps.
            //
            // **Both columns are exactly 30 cells**, which is `render::MIN_WIDTH`, so neither
            // truncates on the narrowest sidebar agentlemancer promises to stay honest on. The plain
            // column's first draft read "bare means newer than" (34 cells) and was cut to
            // "bare means newer…" at that width — a hint whose own explanation was the thing that
            // did not fit. `=` is what bought the four cells back, and it is the only place in
            // either column a symbol stands in for a word.
            Self::FinderHintAge => (
                "2w <1h >3d   bare means within",
                "2w <1h >3d   bare = newer than",
            ),
            Self::FinderHintCrypt => ("type a Crypt name", "type a project name"),
            // The detail pane's action labels that name a verb (`ADR-0033`), lower-cased like the
            // Finder's key line (`enter jump`, `enter raise`). The cockpit's other labels and
            // lines read the same in both vocabularies, so they are not phrases.
            Self::ActionSummonHere => ("s Summon here", "s start here"),
            Self::ActionFinderHere => ("F Finder here", "F search here"),
            Self::ActionJump => ("enter jump", "enter go to"),
            Self::ActionCall => ("c call", "c bring here"),
            Self::ActionResurrect => ("c resurrect", "c resume"),
            Self::ActionSlay => ("x slay", "x quit"),
            Self::ActionBury => ("b bury", "b hide"),
            Self::ActionLineage => ("space lineage", "space older"),
            Self::NothingToFold => ("nothing to fold here", "nothing to open or close here"),
            // `ctrl-t` means "cast it at a pane" (R11): the flash says why it arms nothing, and
            // how the worktree is armed instead.
            Self::WorktreeNotCastable => (
                "a Chamber can't be cast — click it twice to arm it, again to go there",
                "a worktree can't be sent to a pane — click it twice to arm it, again to go there",
            ),
            // `d` on a row that is not a worktree (`ADR-0043`): the key's job and where it
            // works. The plain column says Delete, CONTEXT.md's plain word for Remove.
            Self::RemoveNeedsWorktree => (
                "d removes a worktree — select its row first",
                "d deletes a worktree — select its row first",
            ),
            // The full-screen Finder's detail pane (R33): the Finder's own key line split
            // into its labels, so the pane and the key line beneath the table name each key with
            // one word.
            Self::FinderActionRaise => ("enter raise", "enter show"),
            Self::FinderActionCast => ("ctrl-t cast", "ctrl-t send"),
            Self::FinderActionUnarm => ("esc unarm", "esc unpick"),
            Self::FinderNoteUnraised => (
                "enter raise gives it a row in the list",
                "enter show gives it a row in the list",
            ),
            // `n` (`ADR-0044`): the name field's words and the reasons the key refuses. The
            // plain column differs everywhere (`the_plain_column_actually_differs…`): the
            // necromancer column keeps `ADR-0044`'s words, the plain one is said in plain ones.
            Self::NewWorktreeTitle => ("new worktree in", "new worktree for"),
            Self::NewWorktreeKeys => ("enter create   esc cancel", "enter create   esc close"),
            Self::NewWorktreeCreating => (
                "creating — esc hides this; git runs on",
                "creating — esc hides this; git keeps running",
            ),
            Self::NewWorktreeAction => ("new worktree", "create worktree"),
            Self::CreateNeedsProject => (
                "n creates a worktree — select a Crypt's row first",
                "n creates a worktree — select a project's row first",
            ),
            Self::CreateInPlainFolder => (
                "n creates a worktree in a git repository — this Crypt is a plain folder",
                "n creates a worktree in a git repository — this project is a plain folder",
            ),
            Self::CreateInHome => (
                "n creates a worktree in a git repository — ~ is not one",
                "n creates a worktree in a git repository — your home folder is not one",
            ),
            Self::CreateInNoFolder => (
                "n creates a worktree in a git repository — (no folder) is not one",
                "n creates a worktree in a git repository — a row with no folder is not one",
            ),
            Self::CreateInBareHub => (
                "n creates a worktree beside a main checkout — a bare repository has none",
                "n adds a worktree beside a main checkout — a bare repository has none",
            ),
            Self::CreateBusy => (
                "a worktree is being created already — wait for its outcome",
                "a worktree is already being created — wait for the result",
            ),
            Self::LandingPickerTitle => ("summon in", "start in"),
            Self::LandingPickerKeys => (
                "j/k move   enter summon   esc close",
                "j/k move   enter start   esc close",
            ),
            // `R` and the sweep (`ADR-0045`).
            Self::SweepNeedsHeader => (
                "R sweeps a Crypt's worktrees — select its header first",
                "R sweeps a project's worktrees — select its header first",
            ),
            Self::SweepInPlainFolder => (
                "R sweeps the worktrees of a git repository — this Crypt is a plain folder",
                "R sweeps the worktrees of a git repository — this project is a plain folder",
            ),
            Self::SweepInHome => (
                "R sweeps the worktrees of a git repository — ~ is not one",
                "R sweeps the worktrees of a git repository — your home folder is not one",
            ),
            Self::SweepInNoFolder => (
                "R sweeps the worktrees of a git repository — (no folder) is not one",
                "R sweeps the worktrees of a git repository — a row with no folder is not one",
            ),
            Self::SweepKeys => (
                "in the sweep: space checks · enter deletes · esc leaves",
                "in the sweep: space checks · enter deletes · esc goes back",
            ),
            Self::SweepStillReading => (
                "still reading the worktrees — wait until every box is drawn",
                "still reading the worktrees — wait until every box shows",
            ),
            Self::SweepNothingChecked => (
                "nothing is checked — space checks a worktree",
                "nothing is checked — space checks a worktree to delete",
            ),
            Self::SweepNoRow => (
                "this row is not in the sweep",
                "this row is not part of the sweep",
            ),
            Self::SweepBusy => (
                "a sweep is running already — wait for its outcome",
                "a sweep is already running — wait for the result",
            ),
            Self::SweepWhileCreating => (
                "a worktree is being created — wait for its outcome, then R",
                "a worktree is being created — wait for the result, then R",
            ),
            Self::CreateWhileSweeping => (
                "a sweep is running — wait for its outcome, then n",
                "a sweep is running — wait for the result, then n",
            ),
        };
        Pair { necromancer, plain }
    }

    /// How this phrase is drawn in `words`.
    #[must_use]
    pub const fn display(self, words: Words) -> &'static str {
        self.pair().pick(words)
    }
}

#[cfg(test)]
mod tests {
    use super::{Pair, Phrase, Term, Words};
    use std::collections::BTreeSet;

    /// CONTEXT.md, compiled in — no filesystem access at test time, and a rename of the file
    /// fails the build rather than silently skipping the check.
    const CONTEXT_MD: &str = include_str!("../../../CONTEXT.md");

    /// The marker a CONTEXT.md entry's plain-words line starts with.
    const PLAIN_MARKER: &str = "_Plain_:";

    /// Every `**Heading**:` line in CONTEXT.md, in file order.
    ///
    /// Deliberately strict: a heading is a line that *is* `**Name**:` and nothing else, so the
    /// bold sentences inside an entry's body ("**Where the line falls…**") are not mistaken for
    /// entries.
    fn context_headings() -> Vec<&'static str> {
        CONTEXT_MD
            .lines()
            .filter_map(|line| {
                let rest = line.strip_prefix("**")?;
                let name = rest.strip_suffix("**:")?;
                (!name.is_empty() && !name.contains("**")).then_some(name)
            })
            .collect()
    }

    /// The `_Plain_:` words CONTEXT.md records for `heading`, split and trimmed, or `None` when
    /// that entry has no such line at all.
    fn context_plain_words(heading: &str) -> Option<Vec<String>> {
        let mut lines = CONTEXT_MD.lines();
        let opener = format!("**{heading}**:");
        lines.find(|line| *line == opener)?;
        for line in lines {
            if line.starts_with("**") && line.ends_with("**:") {
                // Ran into the next entry without finding one.
                return None;
            }
            if let Some(rest) = line.strip_prefix(PLAIN_MARKER) {
                return Some(rest.split(',').map(|word| word.trim().to_owned()).collect());
            }
        }
        None
    }

    #[test]
    fn the_necromancer_column_is_the_default_vocabulary() {
        assert_eq!(Words::default(), Words::Necromancer);
        for term in Term::ALL {
            assert_eq!(
                term.display(Words::Necromancer),
                term.pair().necromancer,
                "{term:?}"
            );
        }
        for phrase in Phrase::ALL {
            assert_eq!(
                phrase.display(Words::Necromancer),
                phrase.pair().necromancer,
                "{phrase:?}"
            );
        }
    }

    #[test]
    fn every_row_has_both_columns_filled() {
        // The type system already forbids a missing field; what it cannot forbid is a field
        // filled with nothing, which would be a fallback wearing a value's clothes.
        for term in Term::ALL {
            let Pair { necromancer, plain } = term.pair();
            assert!(!necromancer.trim().is_empty(), "{term:?}");
            assert!(!plain.trim().is_empty(), "{term:?}");
        }
        for phrase in Phrase::ALL {
            let Pair { necromancer, plain } = phrase.pair();
            assert!(!necromancer.trim().is_empty(), "{phrase:?}");
            assert!(!plain.trim().is_empty(), "{phrase:?}");
        }
    }

    #[test]
    fn no_two_terms_or_phrases_in_all_share_a_necromancer_spelling() {
        // `ALL` is hand-written (Rust cannot enumerate variants, and `strum` is not worth a
        // dependency — Boring Tech First). This only ever catches a *duplicate* entry — the set
        // is built *from* `ALL` itself, so an *omitted* variant is invisible to it by
        // construction; that coverage is `every_term_variant_is_in_all` /
        // `every_phrase_variant_is_in_all` below (H4).
        let terms: BTreeSet<&str> = Term::ALL
            .iter()
            .map(|term| term.pair().necromancer)
            .collect();
        assert_eq!(
            terms.len(),
            Term::ALL.len(),
            "two terms share a necromancer spelling"
        );
        let phrases: BTreeSet<&str> = Phrase::ALL
            .iter()
            .map(|phrase| phrase.pair().necromancer)
            .collect();
        assert_eq!(
            phrases.len(),
            Phrase::ALL.len(),
            "two phrases share a necromancer spelling"
        );
    }

    #[test]
    fn every_term_variant_is_in_all() {
        // Exhaustive, no `_` arm: a `Term` variant added anywhere fails to compile in
        // `term_is_named` until it is named in its match — unlike the duplicate check above,
        // whose set is built *from* `Term::ALL` and so can only ever catch a duplicate spelling,
        // never an omission (H4).
        for value in [
            Term::Harness,
            Term::Agent,
            Term::Session,
            Term::Card,
            Term::Catalog,
            Term::Raised,
            Term::RaisedBadge,
            Term::Finder,
            Term::Crypt,
            Term::Chamber,
            Term::Place,
            Term::Landing,
            Term::Slug,
            Term::Remove,
            Term::Sweep,
            Term::Prune,
            Term::ProvenMerged,
            Term::Hidden,
            Term::NeedsYou,
            Term::Working,
            Term::AgentRow,
            Term::QuietRow,
            Term::Fold,
            Term::Divider,
            Term::Cells,
            Term::Cockpit,
            Term::Detail,
            Term::Preview,
            Term::Zoom,
            Term::PullRequest,
            Term::Checks,
            Term::Integration,
            Term::Spell,
            Term::Spellbook,
            Term::Portal,
            Term::Shadowrealm,
            Term::ShadowrealmBadge,
            Term::Detached,
            Term::Contested,
            Term::Lineage,
            Term::Superseded,
            Term::Dead,
            Term::Busy,
            Term::Waiting,
            Term::Idle,
            Term::Unknown,
            Term::Done,
            Term::Cause,
            Term::Unread,
            Term::Summon,
            Term::Resurrect,
            Term::Bury,
            Term::BuriedBadge,
            Term::Jump,
            Term::Call,
            Term::Slay,
            Term::Banish,
            Term::Rename,
            Term::Raise,
            Term::Cast,
            Term::Armed,
            Term::TurnTime,
            Term::ModelTime,
            Term::ToolTime,
            Term::WaitingTime,
            Term::BusyTime,
        ] {
            term_is_named(value);
            assert!(
                Term::ALL.contains(&value),
                "{value:?} is missing from Term::ALL"
            );
        }
    }

    /// The exhaustive half of `every_term_variant_is_in_all`: no `_` arm, so a `Term` variant
    /// added anywhere fails to compile here until it is named.
    fn term_is_named(value: Term) {
        match value {
            Term::Harness
            | Term::Agent
            | Term::Session
            | Term::Card
            | Term::Catalog
            | Term::Raised
            | Term::RaisedBadge
            | Term::Finder
            | Term::Crypt
            | Term::Chamber
            | Term::Place
            | Term::Landing
            | Term::Slug
            | Term::Remove
            | Term::Sweep
            | Term::Prune
            | Term::ProvenMerged
            | Term::Hidden
            | Term::NeedsYou
            | Term::Working
            | Term::AgentRow
            | Term::QuietRow
            | Term::Fold
            | Term::Divider
            | Term::Cells
            | Term::Cockpit
            | Term::Detail
            | Term::Preview
            | Term::Zoom
            | Term::PullRequest
            | Term::Checks
            | Term::Integration
            | Term::Spell
            | Term::Spellbook
            | Term::Portal
            | Term::Shadowrealm
            | Term::ShadowrealmBadge
            | Term::Detached
            | Term::Contested
            | Term::Lineage
            | Term::Superseded
            | Term::Dead
            | Term::Busy
            | Term::Waiting
            | Term::Idle
            | Term::Unknown
            | Term::Done
            | Term::Cause
            | Term::Unread
            | Term::Summon
            | Term::Resurrect
            | Term::Bury
            | Term::BuriedBadge
            | Term::Jump
            | Term::Call
            | Term::Slay
            | Term::Banish
            | Term::Rename
            | Term::Raise
            | Term::Cast
            | Term::Armed
            | Term::TurnTime
            | Term::ModelTime
            | Term::ToolTime
            | Term::WaitingTime
            | Term::BusyTime => {}
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one entry per Phrase, listed once and matched once"
    )]
    fn every_phrase_variant_is_in_all() {
        // Same discipline as `every_term_variant_is_in_all`, for `Phrase`.
        for value in [
            Phrase::EmptySidebar,
            Phrase::NoCardForSession,
            Phrase::FinderKeys,
            Phrase::FinderScopedKeys,
            Phrase::CatalogNotLoaded,
            Phrase::SummonTitle,
            Phrase::SummonKeys,
            Phrase::PortalPickerTitle,
            Phrase::PortalGone,
            Phrase::FinderKeysRaised,
            Phrase::FinderScopedKeysRaised,
            Phrase::FinderSortMatch,
            Phrase::FinderSortAge,
            Phrase::FinderGoneFolder,
            Phrase::FinderKeysArmed,
            Phrase::TargetPickerTitle,
            Phrase::TargetPickerKeys,
            Phrase::TargetPickerEmpty,
            Phrase::FinderHintAge,
            Phrase::FinderHintCrypt,
            Phrase::ActionSummonHere,
            Phrase::ActionFinderHere,
            Phrase::ActionJump,
            Phrase::ActionCall,
            Phrase::ActionResurrect,
            Phrase::ActionSlay,
            Phrase::ActionBury,
            Phrase::ActionLineage,
            Phrase::NothingToFold,
            Phrase::WorktreeNotCastable,
            Phrase::RemoveNeedsWorktree,
            Phrase::FinderActionRaise,
            Phrase::FinderActionCast,
            Phrase::FinderActionUnarm,
            Phrase::FinderNoteUnraised,
            Phrase::NewWorktreeTitle,
            Phrase::NewWorktreeKeys,
            Phrase::NewWorktreeCreating,
            Phrase::NewWorktreeAction,
            Phrase::CreateNeedsProject,
            Phrase::CreateInPlainFolder,
            Phrase::CreateInHome,
            Phrase::CreateInNoFolder,
            Phrase::CreateInBareHub,
            Phrase::CreateBusy,
            Phrase::LandingPickerTitle,
            Phrase::LandingPickerKeys,
            Phrase::SweepNeedsHeader,
            Phrase::SweepInPlainFolder,
            Phrase::SweepInHome,
            Phrase::SweepInNoFolder,
            Phrase::SweepKeys,
            Phrase::SweepStillReading,
            Phrase::SweepNothingChecked,
            Phrase::SweepNoRow,
            Phrase::SweepBusy,
            Phrase::SweepWhileCreating,
            Phrase::CreateWhileSweeping,
        ] {
            match value {
                Phrase::EmptySidebar
                | Phrase::NoCardForSession
                | Phrase::FinderKeys
                | Phrase::FinderScopedKeys
                | Phrase::CatalogNotLoaded
                | Phrase::SummonTitle
                | Phrase::SummonKeys
                | Phrase::PortalPickerTitle
                | Phrase::PortalGone
                | Phrase::FinderKeysRaised
                | Phrase::FinderScopedKeysRaised
                | Phrase::FinderSortMatch
                | Phrase::FinderSortAge
                | Phrase::FinderGoneFolder
                | Phrase::FinderKeysArmed
                | Phrase::TargetPickerTitle
                | Phrase::TargetPickerKeys
                | Phrase::TargetPickerEmpty
                | Phrase::FinderHintAge
                | Phrase::FinderHintCrypt
                | Phrase::ActionSummonHere
                | Phrase::ActionFinderHere
                | Phrase::ActionJump
                | Phrase::ActionCall
                | Phrase::ActionResurrect
                | Phrase::ActionSlay
                | Phrase::ActionBury
                | Phrase::ActionLineage
                | Phrase::NothingToFold
                | Phrase::WorktreeNotCastable
                | Phrase::RemoveNeedsWorktree
                | Phrase::FinderActionRaise
                | Phrase::FinderActionCast
                | Phrase::FinderActionUnarm
                | Phrase::FinderNoteUnraised
                | Phrase::NewWorktreeTitle
                | Phrase::NewWorktreeKeys
                | Phrase::NewWorktreeCreating
                | Phrase::NewWorktreeAction
                | Phrase::CreateNeedsProject
                | Phrase::CreateInPlainFolder
                | Phrase::CreateInHome
                | Phrase::CreateInNoFolder
                | Phrase::CreateInBareHub
                | Phrase::CreateBusy
                | Phrase::LandingPickerTitle
                | Phrase::LandingPickerKeys
                | Phrase::SweepNeedsHeader
                | Phrase::SweepInPlainFolder
                | Phrase::SweepInHome
                | Phrase::SweepInNoFolder
                | Phrase::SweepKeys
                | Phrase::SweepStillReading
                | Phrase::SweepNothingChecked
                | Phrase::SweepNoRow
                | Phrase::SweepBusy
                | Phrase::SweepWhileCreating
                | Phrase::CreateWhileSweeping => {}
            }
            assert!(
                Phrase::ALL.contains(&value),
                "{value:?} is missing from Phrase::ALL"
            );
        }
    }

    #[test]
    fn every_badge_term_is_lower_case_in_both_vocabularies() {
        // Badges are drawn lower case beside a state word (`agentlemancer_ui::theme`'s own test says
        // so for the necromancer column); the plain column may not quietly break that.
        for term in [
            Term::ShadowrealmBadge,
            Term::Detached,
            Term::Contested,
            Term::Lineage,
            Term::Superseded,
            Term::RaisedBadge,
            Term::BuriedBadge,
        ] {
            for words in Words::ALL {
                let badge = term.display(words);
                assert_eq!(badge, badge.to_lowercase(), "{term:?} in {words}");
            }
        }
    }

    #[test]
    fn the_state_words_are_identical_in_both_vocabularies() {
        // The rule, made falsifiable: the state words are plain English already, and a
        // divergence here would be one invented rather than found (`ADR-0015`). These are the
        // five that predate Arc 14; `Done`'s identical pair is pinned by `agentlemancer-ui`'s
        // `done_has_a_row_with_both_columns_and_the_same_plain_word`.
        for term in [
            Term::Dead,
            Term::Busy,
            Term::Waiting,
            Term::Idle,
            Term::Unknown,
        ] {
            let Pair { necromancer, plain } = term.pair();
            assert_eq!(necromancer, plain, "{term:?}");
        }
    }

    #[test]
    fn every_words_value_round_trips_and_is_listed_in_accepted() {
        for accepted in Words::accepted() {
            let Some(parsed) = Words::from_key(accepted) else {
                panic!("{accepted:?} must parse back to a vocabulary")
            };
            assert_eq!(parsed.to_string(), *accepted);
        }
        // Exhaustive, so a variant added without a line in `accepted()` fails to compile here.
        for words in Words::ALL {
            let key = match words {
                Words::Necromancer => "necromancer",
                Words::Plain => "plain",
            };
            assert!(
                Words::accepted().contains(&key),
                "{key} is missing from Words::accepted()"
            );
        }
        assert_eq!(Words::from_key("Necromancer"), None, "matching is exact");
        assert_eq!(Words::from_key(""), None);
    }

    #[test]
    fn every_words_variant_is_in_all() {
        // The exhaustive match inside `every_words_value_round_trips_and_is_listed_in_accepted`
        // loops over `Words::ALL` itself, so it can never see a variant `ALL` omits (H4): the
        // match there is only reachable with values `ALL` already contains. This test's driving
        // array is independent of `ALL` — hand-written, not derived from it — so a variant
        // missing from `ALL` is still forced into *this* array by its own exhaustive match below,
        // and it is the `assert!` against `Words::ALL` that then actually catches the omission.
        for value in [Words::Necromancer, Words::Plain] {
            match value {
                Words::Necromancer | Words::Plain => {}
            }
            assert!(
                Words::ALL.contains(&value),
                "{value:?} is missing from Words::ALL"
            );
        }
    }

    #[test]
    fn context_md_names_every_plain_word() {
        // CONTEXT.md is the translation table a reader consults; this module is the one the
        // compiler consults. Neither is allowed to drift from the other.
        //
        // The contract, both ways:
        //   - every `**Heading**:` entry in CONTEXT.md carries a `_Plain_:` line;
        //   - that line lists exactly this module's plain words for that entry, in `Term::ALL`
        //     order, de-duplicated, comma-separated.
        let headings = context_headings();
        assert!(
            headings.len() > 20,
            "the heading parser found only {} entries; CONTEXT.md's shape must have changed",
            headings.len()
        );

        for heading in &headings {
            let mut expected: Vec<&str> = Vec::new();
            for term in Term::ALL {
                if term.canon() == *heading {
                    let plain = term.pair().plain;
                    if !expected.contains(&plain) {
                        expected.push(plain);
                    }
                }
            }
            assert!(
                !expected.is_empty(),
                "CONTEXT.md defines **{heading}** but no `Term` names it — every canonical \
                 entry needs a display-only plain word (`ADR-0015`)"
            );
            let Some(found) = context_plain_words(heading) else {
                panic!("CONTEXT.md's **{heading}** entry has no `{PLAIN_MARKER}` line")
            };
            assert_eq!(
                found, expected,
                "CONTEXT.md's **{heading}** entry disagrees with `Term::pair`"
            );
        }

        // And no `Term` names an entry CONTEXT.md does not have.
        for term in Term::ALL {
            assert!(
                headings.contains(&term.canon()),
                "{term:?} names **{}**, which is not an entry in CONTEXT.md",
                term.canon()
            );
        }
    }
}
