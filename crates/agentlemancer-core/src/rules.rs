//! The rule engine's **values**: rules, gates, matchers, regions, outcomes and limits — the
//! parserless domain type `reconcile` evaluates against a pane's own surface (`ADR-0030`).
//!
//! The rule *file format* is not parsed here: `agentlemancer-core` depends on `thiserror` alone, so the
//! shell's `rules` module parses the compiled-in Claude manifest (`crates/agentlemancer/src/rules/claude.toml`,
//! modified from herdr's `claude.toml` under Apache-2.0, commit `a124eed7`) into these values and
//! hands the result to [`reconcile`](crate::reconcile::reconcile) as one borrowed [`RuleSet`].
//!
//! **Nothing read off a pane leaves this module.** The engine's only report is a [`RuleMatch`] —
//! a stable [`RuleIndex`], a [`RuleOutcome`], a [`Channel`], the winning rule's
//! `skip_state_update` flag and its manifest-stated `word` — so no value produced here can carry
//! screen or title text (`ADR-0013`, `ADR-0026`). A Doctor that wants a rule's id resolves the
//! index through [`RuleSet::rule`].
//!
//! **No match is nothing.** [`RuleSet::evaluate`] returns `None` when no rule matched; herdr's
//! `default_known_agent_idle_fallback` is refused (intent A5): absence of a match proves nothing
//! and the Card reads whatever the other signals derived.

use crate::domain::Cause;

/// The most rules one manifest may hold (herdr's limit).
pub const MAX_RULES: usize = 128;
/// The deepest a gate may nest through `all`/`any`/`not` (herdr's limit).
pub const MAX_GATE_DEPTH: usize = 8;
/// The most gates one manifest may hold in total, nested ones included (herdr's limit).
pub const MAX_GATES: usize = 512;
/// The most matchers one manifest may hold in total (herdr's limit).
pub const MAX_MATCHERS: usize = 1024;
/// The most matchers one gate may list directly (herdr's limit).
pub const MAX_MATCHERS_PER_GATE: usize = 32;
/// The longest a matcher's literal may be, in characters (herdr's limit).
pub const MAX_MATCHER_CHARS: usize = 512;

/// What a matched rule says about the pane's agent — herdr's `state`, closed.
///
/// These are *candidate* outcomes, not states: `reconcile`'s Rule Tl decides what each may do
/// (WORKING an ordinary corroborating Busy claim; IDLE and BLOCKED two bounded post-resolution
/// transforms; UNKNOWN nothing at all).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleOutcome {
    /// The agent is working (herdr `working`).
    Working,
    /// The agent sits at its prompt (herdr `idle`).
    Idle,
    /// The agent waits on the human (herdr `blocked`).
    Blocked,
    /// The rule recognizes a screen that says nothing about state (herdr `unknown`).
    Unknown,
}

/// Which part of the pane's surface a rule reads — the regions `wezterm cli` can feed.
/// `osc_progress` and herdr's Codex marker regions are deliberately
/// absent: a manifest naming one is refused whole by the shell's parser.
///
/// A "horizontal rule" is a trimmed line starting with `─` (U+2500) that is either only that run
/// or followed by a run of at least three; the "prompt box" is the lines between the
/// second-to-last horizontal rule and the next one — herdr's definitions verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Region {
    /// The whole screen text.
    WholeRecent,
    /// The last `n` lines of the screen.
    BottomLines(usize),
    /// From the `n`-th last non-blank line to the end.
    BottomNonEmptyLines(usize),
    /// From the top up to and including the `n`-th non-blank line.
    TopNonEmptyLines(usize),
    /// The lines inside the prompt box.
    PromptBoxBody,
    /// Everything before the prompt box.
    AbovePromptBox,
    /// The last non-blank line before the prompt box.
    LastNonEmptyAbovePromptBox,
    /// Everything after the last horizontal rule.
    AfterLastHorizontalRule,
    /// The pane's title (`PaneObservation::pane_title`) — the one region on the title channel.
    OscTitle,
}

impl Region {
    /// Which channel of the pane's surface this region reads.
    #[must_use]
    pub const fn channel(self) -> Channel {
        match self {
            Self::OscTitle => Channel::Title,
            Self::WholeRecent
            | Self::BottomLines(_)
            | Self::BottomNonEmptyLines(_)
            | Self::TopNonEmptyLines(_)
            | Self::PromptBoxBody
            | Self::AbovePromptBox
            | Self::LastNonEmptyAbovePromptBox
            | Self::AfterLastHorizontalRule => Channel::Screen,
        }
    }
}

/// The two channels of one evidence source, the pane's own surface (`ADR-0030`, Q4): the title
/// `cli list` reports and the screen `cli get-text` returns. One source, never two — a title
/// never corroborates its own screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    /// The pane title.
    Title,
    /// The pane's visible screen text.
    Screen,
}

/// A named character class for [`Matcher::TitleClassPrefix`] — the one class matcher the
/// shipped vocabulary has, standing in for herdr's `osc_title_working` regex (Q2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TitleClass {
    /// Claude Code's busy spinner glyphs: U+2800–U+28FF and U+25D0–U+25D3.
    Spinner,
}

impl TitleClass {
    /// Whether `text` starts with exactly one glyph of this class and then a space — the shape
    /// herdr's `osc_title_working` regex tested and Q2 replaced with a named class.
    fn holds(self, text: &str) -> bool {
        let Some((head, _)) = text.split_once(' ') else {
            return false;
        };
        let mut glyphs = head.chars();
        let (Some(glyph), None) = (glyphs.next(), glyphs.next()) else {
            return false;
        };
        match self {
            Self::Spinner => {
                ('\u{2800}'..='\u{28ff}').contains(&glyph)
                    || ('\u{25d0}'..='\u{25d3}').contains(&glyph)
            }
        }
    }
}

/// One literal test against a region's text. No regex: the workspace has no regex crate and
/// non-goal 7 forbids adding one, so herdr's `regex`/`line_regex` rules are rewritten to these.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Matcher {
    /// herdr's `contains`: case-insensitive substring of the whole region (both sides lower-cased).
    Contains(String),
    /// The region, verbatim, starts with this literal.
    StartsWith(String),
    /// Some line of the region, trimmed, contains this literal (case-sensitive).
    LineContains(String),
    /// Some line of the region, trimmed, starts with this literal (case-sensitive).
    LineStartsWith(String),
    /// Some line of the region, trimmed, ends with this literal (case-sensitive).
    LineEndsWith(String),
    /// Some line of the region, trimmed, equals this literal (case-sensitive).
    LineEquals(String),
    /// The region starts with one glyph of the class followed by a space.
    TitleClassPrefix(TitleClass),
}

impl Matcher {
    /// Whether this test holds over one region's text.
    fn holds(&self, region: &str) -> bool {
        match self {
            // herdr lower-cases both sides, so a matcher written in either
            // case reads the same — and neither side is ever reported.
            Self::Contains(literal) => region.to_lowercase().contains(&literal.to_lowercase()),
            Self::StartsWith(literal) => region.starts_with(literal.as_str()),
            Self::LineContains(literal) => {
                trimmed(region).any(|line| line.contains(literal.as_str()))
            }
            Self::LineStartsWith(literal) => {
                trimmed(region).any(|line| line.starts_with(literal.as_str()))
            }
            Self::LineEndsWith(literal) => {
                trimmed(region).any(|line| line.ends_with(literal.as_str()))
            }
            Self::LineEquals(literal) => trimmed(region).any(|line| line == literal.as_str()),
            Self::TitleClassPrefix(class) => class.holds(region),
        }
    }

    /// The matcher's literal, in characters, for [`MAX_MATCHER_CHARS`]; a class matcher has none.
    fn chars(&self) -> usize {
        match self {
            Self::Contains(literal)
            | Self::StartsWith(literal)
            | Self::LineContains(literal)
            | Self::LineStartsWith(literal)
            | Self::LineEndsWith(literal)
            | Self::LineEquals(literal) => literal.chars().count(),
            Self::TitleClassPrefix(_) => 0,
        }
    }
}

/// A gate: every listed matcher holds, every `all` gate holds, at least one `any` gate holds
/// (when any are listed), and no `not` gate holds — herdr's semantics.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Gate {
    /// Matchers that must all hold over the region.
    pub matchers: Vec<Matcher>,
    /// Nested gates that must all hold.
    pub all: Vec<Gate>,
    /// Nested gates of which at least one must hold, when the list is non-empty.
    pub any: Vec<Gate>,
    /// Nested gates none of which may hold.
    pub not: Vec<Gate>,
}

impl Gate {
    /// herdr's gate semantics: matchers and `all` must all hold, `any` holds vacuously when it
    /// lists nothing, and no `not` may hold.
    fn holds(&self, region: &str) -> bool {
        self.matchers.iter().all(|matcher| matcher.holds(region))
            && self.all.iter().all(|gate| gate.holds(region))
            && (self.any.is_empty() || self.any.iter().any(|gate| gate.holds(region)))
            && !self.not.iter().any(|gate| gate.holds(region))
    }

    /// Whether this gate tests something positive: herdr refuses a gate whose only content is
    /// `not`, because such a gate matches a screen merely by not excluding it.
    fn is_positive(&self) -> bool {
        !self.matchers.is_empty() || !self.all.is_empty() || !self.any.is_empty()
    }
}

/// herdr's three `visible_*` evidence flags — data the manifest states;
/// each is honoured only beside the outcome it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Visibility {
    /// `visible_idle`.
    pub idle: bool,
    /// `visible_blocker`.
    pub blocker: bool,
    /// `visible_working`.
    pub working: bool,
}

/// One rule, as the manifest states it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The manifest's own id for the rule — agentlemancer's data, never pane text.
    pub id: String,
    /// What the rule says when it matches.
    pub outcome: RuleOutcome,
    /// Higher wins; ties go to the earlier rule in file order.
    pub priority: i32,
    /// The region the gate reads.
    pub region: Region,
    /// The rule's gate.
    pub gate: Gate,
    /// herdr's `visible_*` evidence flags, carried as data.
    pub visible: Visibility,
    /// A matched rule with this flag changes nothing; valid only with [`RuleOutcome::Unknown`].
    pub skip_state_update: bool,
    /// The [`Cause`] a Waiting this rule raises is drawn with (`ADR-0035`) — the manifest's own
    /// `word`, never pane text. `None` for a rule that names none (every working, idle and
    /// unknown rule).
    pub word: Option<Cause>,
}

/// A rule's position in its manifest's file order — the stable identity the engine reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RuleIndex(usize);

impl RuleIndex {
    /// Wraps a zero-based file-order position.
    #[must_use]
    pub const fn new(position: usize) -> Self {
        Self(position)
    }

    /// The zero-based file-order position.
    #[must_use]
    pub const fn get(self) -> usize {
        self.0
    }
}

/// The engine's one selected result for one pane surface: agentlemancer's own data only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMatch {
    /// Which rule won.
    pub rule: RuleIndex,
    /// What that rule says.
    pub outcome: RuleOutcome,
    /// Which channel the winning rule read.
    pub channel: Channel,
    /// Whether the winning rule is a `skip_state_update` rule, which changes nothing.
    pub skip_state_update: bool,
    /// The winning rule's [`Rule::word`].
    pub word: Option<Cause>,
}

/// One pane's surface as the engine reads it: this tick's title and, when one was read and is
/// still fresh, this tick's screen. Borrowed for the length of one evaluation and dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneSurface<'a> {
    /// The pane's title this tick, or `None` when the mux reported none.
    pub title: Option<&'a str>,
    /// The pane's screen text, or `None` when no fresh reading exists — a stale screen is
    /// excluded by the caller before evaluation.
    pub screen: Option<&'a str>,
}

/// Why a manifest was refused **whole**: the engine then contributes no claim for any Card,
/// and no state is ever fabricated from a partial rule set (Q1).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RuleRefusal {
    /// A herdr limit was exceeded.
    #[error("rule manifest over its limit: {what} allows {limit}, found {found}")]
    OverLimit {
        /// Which limit, in agentlemancer's own words.
        what: &'static str,
        /// The limit.
        limit: usize,
        /// What the manifest held.
        found: usize,
    },
    /// A rule is structurally invalid (an empty id, a gate with no positive matcher, a
    /// `skip_state_update` rule whose outcome is not `unknown`).
    #[error("rule manifest invalid at rule {rule:?}: expected {expected}")]
    Invalid {
        /// The offending rule's id, when it has one.
        rule: Option<String>,
        /// What the rule needed to be.
        expected: &'static str,
    },
    /// The file could not be parsed into rules at all — reported by the shell's parser, which
    /// owns the format (an unknown field, region or matcher, a `regex`, malformed TOML).
    #[error("rule manifest unparsable: expected {expected}, found {found}")]
    Unparsable {
        /// What the parser expected.
        expected: String,
        /// What it found.
        found: String,
    },
}

/// A validated rule set — or the refusal that replaced it. The one borrowed value `reconcile`
/// takes; deliberately no `Default` (an absent manifest must be spelled, never defaulted).
#[derive(Debug, Clone)]
pub struct RuleSet {
    /// The rules in file order; empty when refused.
    rules: Vec<Rule>,
    /// Why the manifest was refused, if it was.
    refusal: Option<RuleRefusal>,
}

impl RuleSet {
    /// The ordinary constructor: validates `rules` against every limit and invariant and holds
    /// them, or — on any violation — holds no rule at all and the refusal. Zero rules is valid
    /// and is the neutral value: no rule, no match, no claim.
    #[must_use]
    pub fn new(rules: Vec<Rule>) -> Self {
        // Zero rules can violate no limit: the neutral value every existing caller passes.
        if rules.is_empty() {
            return Self {
                rules,
                refusal: None,
            };
        }
        match validate(&rules) {
            Ok(()) => Self {
                rules,
                refusal: None,
            },
            Err(refusal) => Self {
                rules: Vec::new(),
                refusal: Some(refusal),
            },
        }
    }

    /// A set that holds no rule because its manifest could not be parsed — the shell's spelling
    /// of a refusal it found before any rule existed.
    #[must_use]
    pub fn refused(refusal: RuleRefusal) -> Self {
        Self {
            rules: Vec::new(),
            refusal: Some(refusal),
        }
    }

    /// The rules, in file order. Empty for a refused set.
    #[must_use]
    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// The refusal, when the manifest was refused.
    #[must_use]
    pub fn refusal(&self) -> Option<&RuleRefusal> {
        self.refusal.as_ref()
    }

    /// The rule at `index`, for a report that names a rule by its manifest id.
    #[must_use]
    pub fn rule(&self, index: RuleIndex) -> Option<&Rule> {
        self.rules.get(index.get())
    }

    /// Evaluates every rule over `surface` and returns the one selected result: the highest
    /// priority match, ties to the earlier rule in file order; `None` when nothing matched. A
    /// rule whose region reads a channel the surface lacks does not match.
    #[must_use]
    pub fn evaluate(&self, surface: &PaneSurface<'_>) -> Option<RuleMatch> {
        let mut winner: Option<(usize, &Rule)> = None;
        for (position, rule) in self.rules.iter().enumerate() {
            let channel = rule.region.channel();
            let text = match channel {
                Channel::Title => surface.title,
                Channel::Screen => surface.screen,
            };
            // A channel the surface lacks is not stale text to be read loosely: it is absent, and
            // a rule that reads nothing matches nothing.
            let Some(text) = text else { continue };
            let Some(region) = region_text(rule.region, text) else {
                continue;
            };
            if !rule.gate.holds(region) {
                continue;
            }
            // herdr replaces its pick only on a strictly greater priority, so ties stay with the
            // earlier rule in file order.
            let wins = winner.is_none_or(|(_, best)| rule.priority > best.priority);
            if wins {
                winner = Some((position, rule));
            }
        }
        winner.map(|(position, rule)| RuleMatch {
            rule: RuleIndex::new(position),
            outcome: rule.outcome,
            channel: rule.region.channel(),
            skip_state_update: rule.skip_state_update,
            word: rule.word,
        })
    }
}

/// Each line of `region`, trimmed: the shape every `line_*` matcher reads (`line_contains`,
/// `line_starts_with`, `line_ends_with`, `line_equals` are all case-sensitive).
fn trimmed(region: &str) -> impl Iterator<Item = &'_ str> {
    region.split('\n').map(str::trim)
}

/// The byte offset of every line of `text`, one per `split('\n')` segment — except that a text
/// ending in a newline has no empty final line, the way `str::lines` counts it. Non-empty.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n')
            .map(|(offset, _)| offset + 1),
    );
    if text.ends_with('\n') {
        starts.pop();
    }
    starts
}

/// The `index`th line of `text`, its terminator included; `None` past the last line.
fn line<'a>(text: &'a str, starts: &[usize], index: usize) -> Option<&'a str> {
    let from = *starts.get(index)?;
    let to = starts.get(index + 1).copied().unwrap_or(text.len());
    text.get(from..to)
}

/// Whether a trimmed line is herdr's horizontal rule: a run of `─`
/// (U+2500) with nothing after it, or a run of at least three, which is what a labelled rule
/// (`──── label ────`) is. A single `─` before text is not a rule.
fn is_horizontal_rule(line: &str) -> bool {
    // The definition speaks of the *trimmed* line: an indented or terminated border is still a
    // border.
    let line = line.trim();
    let run = line.chars().take_while(|ch| *ch == '\u{2500}').count();
    run > 0 && (line.chars().count() == run || run >= 3)
}

/// The prompt box's two borders: the indices of the second-to-last horizontal rule and of the
/// next one. Fewer than two rules means there is no box anywhere on the screen.
fn prompt_box_borders(text: &str, starts: &[usize]) -> Option<(usize, usize)> {
    let mut second_to_last = None;
    let mut last = None;
    for index in 0..starts.len() {
        if line(text, starts, index).is_some_and(is_horizontal_rule) {
            second_to_last = last;
            last = Some(index);
        }
    }
    Some((second_to_last?, last?))
}
/// The index of the last horizontal rule in `text`; `None` when it holds none.
fn last_horizontal_rule(text: &str, starts: &[usize]) -> Option<usize> {
    (0..starts.len())
        .rev()
        .find(|index| line(text, starts, *index).is_some_and(is_horizontal_rule))
}

/// The last non-blank line strictly before `border`.
fn last_non_empty_before<'a>(text: &'a str, starts: &[usize], border: usize) -> Option<&'a str> {
    (0..border).rev().find_map(|index| {
        let line = line(text, starts, index)?;
        (!line.trim().is_empty()).then_some(line)
    })
}

/// The last `count` lines, the whole text when it holds fewer; `count` of zero selects no line,
/// so it is a region that cannot be found.
fn bottom_lines<'a>(text: &'a str, starts: &[usize], count: usize) -> Option<&'a str> {
    if count == 0 {
        return None;
    }
    let from = *starts.get(starts.len().saturating_sub(count))?;
    text.get(from..text.len())
}

/// From the `count`-th last non-blank line to the end; when the text holds fewer non-blank lines
/// than that, from the first of them — a short screen is still read, only by a smaller window. The
/// region is absent only when no line is non-blank at all.
fn bottom_non_empty_lines<'a>(text: &'a str, starts: &[usize], count: usize) -> Option<&'a str> {
    if count == 0 {
        return None;
    }
    let non_empty =
        |index: usize| line(text, starts, index).is_some_and(|line| !line.trim().is_empty());
    let counted = || (0..starts.len()).filter(|index| non_empty(*index));
    let total = counted().count();
    // Clamped: with fewer non-blank lines than the window, the window starts at the first one.
    let index = counted().nth(total.saturating_sub(count))?;
    let from = *starts.get(index)?;
    text.get(from..text.len())
}

/// From the top up to and including the `count`-th non-blank line, or up to the last one when the
/// text holds fewer. Absent only when no line is non-blank.
fn top_non_empty_lines<'a>(text: &'a str, starts: &[usize], count: usize) -> Option<&'a str> {
    if count == 0 {
        return None;
    }
    let mut seen = 0usize;
    let mut upto = None;
    for index in 0..starts.len() {
        if line(text, starts, index)?.trim().is_empty() {
            continue;
        }
        seen += 1;
        upto = Some(index);
        if seen == count {
            break;
        }
    }
    let index = upto?;
    let to = starts.get(index + 1).copied().unwrap_or(text.len());
    text.get(..to)
}

/// The three regions that need the prompt box's two borders, each bounded by them.
fn box_region<'a>(region: Region, text: &'a str, starts: &[usize]) -> Option<&'a str> {
    let (border, lower) = prompt_box_borders(text, starts)?;
    let start_of = |index: usize| starts.get(index).copied().unwrap_or(text.len());
    match region {
        // The lines strictly between the two borders.
        Region::PromptBoxBody => text.get(start_of(border + 1)..start_of(lower)),
        // Everything above the box, the upper border itself excluded — that is what makes
        // `last_non_empty_above_prompt_box` the agent's last output line, not its frame.
        Region::AbovePromptBox => text.get(..start_of(border)),
        Region::LastNonEmptyAbovePromptBox => last_non_empty_before(text, starts, border),
        // `after_last_horizontal_rule` needs no box: region_text selects it from the last rule
        // alone, so it never arrives here.
        Region::AfterLastHorizontalRule
        | Region::WholeRecent
        | Region::BottomLines(_)
        | Region::BottomNonEmptyLines(_)
        | Region::TopNonEmptyLines(_)
        | Region::OscTitle => None,
    }
}

/// The text one rule reads, or `None` when the region cannot be found — a region that cannot be
/// found matches nothing rather than silently degrading to the whole screen. `text` is the
/// whole surface text of the rule's own channel.
fn region_text(region: Region, text: &str) -> Option<&str> {
    match region {
        Region::WholeRecent | Region::OscTitle => Some(text),
        Region::BottomLines(count) => bottom_lines(text, &line_starts(text), count),
        Region::BottomNonEmptyLines(count) => {
            bottom_non_empty_lines(text, &line_starts(text), count)
        }
        Region::TopNonEmptyLines(count) => top_non_empty_lines(text, &line_starts(text), count),
        Region::AfterLastHorizontalRule => {
            let starts = line_starts(text);
            let last = last_horizontal_rule(text, &starts)?;
            let from = starts.get(last + 1).copied().unwrap_or(text.len());
            text.get(from..text.len())
        }
        Region::PromptBoxBody | Region::AbovePromptBox | Region::LastNonEmptyAbovePromptBox => {
            box_region(region, text, &line_starts(text))
        }
    }
}

/// The running totals of the two whole-manifest limits.
struct Tally {
    /// Gates seen so far, every rule's own gate and every nested one included.
    gates: usize,
    /// Matchers seen so far, nested gates included.
    matchers: usize,
}

/// One herdr limit, stated as [`RuleRefusal::OverLimit`] states it.
fn over_limit(what: &'static str, limit: usize, found: usize) -> RuleRefusal {
    RuleRefusal::OverLimit { what, limit, found }
}

/// One structurally invalid rule, named by its id — which the caller has already shown non-empty.
fn invalid(rule: &str, expected: &'static str) -> RuleRefusal {
    RuleRefusal::Invalid {
        rule: Some(rule.to_owned()),
        expected,
    }
}

/// Validates a whole manifest against herdr's limits and shapes. The first violation refuses the
/// whole file: a partially-applied rule set could produce a state no reviewed rule ever stated (Q1).
fn validate(rules: &[Rule]) -> Result<(), RuleRefusal> {
    if rules.len() > MAX_RULES {
        return Err(over_limit("rules in one manifest", MAX_RULES, rules.len()));
    }
    let mut tally = Tally {
        gates: 0,
        matchers: 0,
    };
    for rule in rules {
        if rule.id.is_empty() {
            return Err(RuleRefusal::Invalid {
                rule: None,
                expected: "a non-empty rule id",
            });
        }
        if rule.skip_state_update && rule.outcome != RuleOutcome::Unknown {
            return Err(invalid(
                &rule.id,
                "outcome unknown for a skip_state_update rule",
            ));
        }
        validate_gate(&rule.gate, 1, &rule.id, &mut tally)?;
    }
    Ok(())
}

/// One gate and everything under it: herdr's per-gate limits, its depth, the two whole-manifest
/// totals, and the rule that no gate may consist of `not` alone.
fn validate_gate(
    gate: &Gate,
    depth: usize,
    rule: &str,
    tally: &mut Tally,
) -> Result<(), RuleRefusal> {
    if depth > MAX_GATE_DEPTH {
        return Err(over_limit("gate nesting depth", MAX_GATE_DEPTH, depth));
    }
    if !gate.is_positive() {
        return Err(invalid(rule, "a positive matcher in every gate"));
    }
    if gate.matchers.len() > MAX_MATCHERS_PER_GATE {
        return Err(over_limit(
            "matchers in one gate",
            MAX_MATCHERS_PER_GATE,
            gate.matchers.len(),
        ));
    }
    let longest = gate.matchers.iter().map(Matcher::chars).max().unwrap_or(0);
    if longest > MAX_MATCHER_CHARS {
        return Err(over_limit(
            "characters in one matcher",
            MAX_MATCHER_CHARS,
            longest,
        ));
    }
    tally.gates += 1;
    tally.matchers += gate.matchers.len();
    if tally.gates > MAX_GATES {
        return Err(over_limit("gates in one manifest", MAX_GATES, tally.gates));
    }
    if tally.matchers > MAX_MATCHERS {
        return Err(over_limit(
            "matchers in one manifest",
            MAX_MATCHERS,
            tally.matchers,
        ));
    }
    for nested in gate
        .all
        .iter()
        .chain(gate.any.iter())
        .chain(gate.not.iter())
    {
        validate_gate(nested, depth + 1, rule, tally)?;
    }
    Ok(())
}

// Acceptance tests for the rule engine's semantics and its matcher subset (ADR-0030).
#[cfg(test)]
mod rules_acceptance_tests {
    use super::{
        Channel, Gate, MAX_GATE_DEPTH, MAX_MATCHER_CHARS, MAX_MATCHERS_PER_GATE, MAX_RULES,
        Matcher, PaneSurface, Region, Rule, RuleIndex, RuleOutcome, RuleRefusal, RuleSet,
        TitleClass,
    };

    fn gate(matchers: Vec<Matcher>) -> Gate {
        Gate {
            matchers,
            ..Gate::default()
        }
    }

    fn rule(id: &str, outcome: RuleOutcome, priority: i32, region: Region, gate: Gate) -> Rule {
        Rule {
            id: id.to_owned(),
            outcome,
            priority,
            region,
            gate,
            visible: crate::rules::Visibility {
                idle: false,
                blocker: false,
                working: false,
            },
            skip_state_update: false,
            word: None,
        }
    }

    fn contains(text: &str) -> Matcher {
        Matcher::Contains(text.to_owned())
    }

    fn screen(text: &str) -> PaneSurface<'_> {
        PaneSurface {
            title: None,
            screen: Some(text),
        }
    }

    fn title(text: &str) -> PaneSurface<'_> {
        PaneSurface {
            title: Some(text),
            screen: None,
        }
    }

    /// Whether a single rule over `region` with `matcher` matches `surface`.
    fn matches(region: Region, matcher: Matcher, surface: &PaneSurface<'_>) -> bool {
        RuleSet::new(vec![rule(
            "r",
            RuleOutcome::Working,
            0,
            region,
            gate(vec![matcher]),
        )])
        .evaluate(surface)
        .is_some()
    }

    fn picked(rules: &RuleSet, surface: &PaneSurface<'_>) -> Option<usize> {
        rules.evaluate(surface).map(|found| found.rule.get())
    }

    // ---- criterion 11: engine semantics --------------------------------------------------------

    #[test]
    fn the_highest_priority_match_wins_wherever_it_sits_in_the_file() {
        let rules = RuleSet::new(vec![
            rule(
                "low",
                RuleOutcome::Idle,
                10,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
            rule(
                "high",
                RuleOutcome::Blocked,
                20,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
            rule(
                "miss",
                RuleOutcome::Working,
                99,
                Region::WholeRecent,
                gate(vec![contains("y")]),
            ),
        ]);
        let found = rules.evaluate(&screen("x"));
        assert_eq!(found.map(|f| f.rule), Some(RuleIndex::new(1)));
        assert_eq!(found.map(|f| f.outcome), Some(RuleOutcome::Blocked));
        assert_eq!(found.map(|f| f.channel), Some(Channel::Screen));
    }

    #[test]
    fn a_tie_goes_to_the_earlier_rule_in_file_order() {
        let rules = RuleSet::new(vec![
            rule(
                "first",
                RuleOutcome::Idle,
                5,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
            rule(
                "second",
                RuleOutcome::Working,
                5,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
        ]);
        assert_eq!(picked(&rules, &screen("x")), Some(0));
    }

    #[test]
    fn no_match_is_no_pick() {
        let rules = RuleSet::new(vec![rule(
            "r",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            gate(vec![contains("never")]),
        )]);
        assert_eq!(rules.evaluate(&screen("anything else")), None);
        assert_eq!(RuleSet::new(Vec::new()).evaluate(&screen("x")), None);
    }

    #[test]
    fn a_winning_skip_rule_is_reported_as_one_that_changes_nothing() {
        let mut skip = rule(
            "transcript",
            RuleOutcome::Unknown,
            100,
            Region::WholeRecent,
            gate(vec![contains("transcript")]),
        );
        skip.skip_state_update = true;
        let rules = RuleSet::new(vec![
            skip,
            rule(
                "idle",
                RuleOutcome::Idle,
                1,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
        ]);
        let found = rules.evaluate(&screen("transcript x"));
        assert_eq!(
            found.map(|f| (f.rule.get(), f.skip_state_update)),
            Some((0, true))
        );
        assert_eq!(found.map(|f| f.outcome), Some(RuleOutcome::Unknown));
        // Below a higher rule it masks nothing.
        let found = RuleSet::new(vec![
            Rule {
                priority: 0,
                ..rules.rules()[0].clone()
            },
            Rule {
                priority: 5,
                ..rules.rules()[1].clone()
            },
        ])
        .evaluate(&screen("transcript x"));
        assert_eq!(found.map(|f| f.rule.get()), Some(1));
    }

    #[test]
    fn nested_all_any_and_not_gates_behave_as_herdrs() {
        let nested = Gate {
            matchers: vec![contains("esc to cancel")],
            all: vec![gate(vec![contains("proceed")])],
            any: vec![
                gate(vec![contains("1. yes")]),
                gate(vec![contains("2. no")]),
            ],
            not: vec![gate(vec![contains("showing detailed transcript")])],
        };
        let rules = RuleSet::new(vec![rule(
            "n",
            RuleOutcome::Blocked,
            0,
            Region::WholeRecent,
            nested,
        )]);
        assert!(
            rules
                .evaluate(&screen("Proceed? 2. No · Esc to cancel"))
                .is_some()
        );
        assert!(
            rules
                .evaluate(&screen("Proceed? · Esc to cancel"))
                .is_none(),
            "any: none held"
        );
        assert!(
            rules.evaluate(&screen("2. no · esc to cancel")).is_none(),
            "all: one failed"
        );
        assert!(
            rules
                .evaluate(&screen(
                    "proceed 1. yes esc to cancel showing detailed transcript"
                ))
                .is_none(),
            "not: one held"
        );
    }

    #[test]
    fn contains_is_case_insensitive_on_both_sides() {
        assert!(matches(
            Region::WholeRecent,
            contains("Do You Want"),
            &screen("do you WANT to")
        ));
        assert!(!matches(
            Region::WholeRecent,
            contains("do you want"),
            &screen("do you not want")
        ));
    }

    #[test]
    fn an_over_limit_manifest_is_refused_whole_never_partially_applied() {
        let one = || {
            rule(
                "r",
                RuleOutcome::Idle,
                0,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            )
        };
        let too_many = RuleSet::new((0..=MAX_RULES).map(|_| one()).collect());
        assert_eq!(too_many.rules(), []);
        assert!(matches!(
            too_many.refusal(),
            Some(RuleRefusal::OverLimit { limit, found, .. }) if *limit == MAX_RULES && *found == MAX_RULES + 1
        ));
        assert_eq!(too_many.evaluate(&screen("x")), None);

        let mut deep = gate(vec![contains("x")]);
        for _ in 0..MAX_GATE_DEPTH {
            deep = Gate {
                matchers: vec![contains("x")],
                all: vec![deep],
                ..Gate::default()
            };
        }
        let deep = RuleSet::new(vec![
            one(),
            rule("deep", RuleOutcome::Idle, 0, Region::WholeRecent, deep),
        ]);
        assert!(deep.rules().is_empty(), "gate depth");
        assert!(matches!(
            deep.refusal(),
            Some(RuleRefusal::OverLimit { .. })
        ));

        let wide = RuleSet::new(vec![rule(
            "wide",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            gate((0..=MAX_MATCHERS_PER_GATE).map(|_| contains("x")).collect()),
        )]);
        assert!(wide.rules().is_empty(), "matchers per gate");

        let long = RuleSet::new(vec![rule(
            "long",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            gate(vec![contains(&"x".repeat(MAX_MATCHER_CHARS + 1))]),
        )]);
        assert!(long.rules().is_empty(), "matcher length");

        let at_limit = RuleSet::new((0..MAX_RULES).map(|_| one()).collect());
        assert_eq!(
            at_limit.rules().len(),
            MAX_RULES,
            "the limit itself is allowed"
        );
        assert!(at_limit.refusal().is_none());
    }

    #[test]
    fn an_invalid_rule_is_refused_whole() {
        let mut skip_but_idle = rule(
            "s",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            gate(vec![contains("x")]),
        );
        skip_but_idle.skip_state_update = true;
        let no_positive = rule(
            "n",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            Gate {
                not: vec![gate(vec![contains("x")])],
                ..Gate::default()
            },
        );
        let no_id = rule(
            "",
            RuleOutcome::Idle,
            0,
            Region::WholeRecent,
            gate(vec![contains("x")]),
        );
        for bad in [skip_but_idle, no_positive, no_id] {
            let set = RuleSet::new(vec![
                rule(
                    "fine",
                    RuleOutcome::Idle,
                    0,
                    Region::WholeRecent,
                    gate(vec![contains("x")]),
                ),
                bad.clone(),
            ]);
            assert!(set.rules().is_empty(), "{bad:?}");
            assert!(
                matches!(set.refusal(), Some(RuleRefusal::Invalid { .. })),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn a_refused_set_resolves_no_rule_and_evaluates_to_nothing() {
        let set = RuleSet::refused(RuleRefusal::Unparsable {
            expected: "a [[rules]] table".to_owned(),
            found: "regex".to_owned(),
        });
        assert_eq!(set.rules(), []);
        assert!(set.rule(RuleIndex::new(0)).is_none());
        assert_eq!(set.evaluate(&screen("x")), None);
    }

    #[test]
    fn a_rule_index_resolves_to_the_manifests_own_rule() {
        let set = RuleSet::new(vec![
            rule(
                "a",
                RuleOutcome::Idle,
                0,
                Region::WholeRecent,
                gate(vec![contains("x")]),
            ),
            rule(
                "b",
                RuleOutcome::Idle,
                0,
                Region::WholeRecent,
                gate(vec![contains("y")]),
            ),
        ]);
        assert_eq!(
            set.rule(RuleIndex::new(1)).map(|r| r.id.as_str()),
            Some("b")
        );
    }

    // ---- criterion 12: the matcher subset, honestly ------------------------------------------------

    /// A Claude-shaped screen: text, a rule, the prompt box, a rule, a footer.
    fn boxed() -> String {
        let hr = "─".repeat(40);
        format!("first line\n\nlast above\n{hr}\n❯ draft\n{hr}\n  footer hints\n")
    }

    #[test]
    fn whole_recent_reads_the_whole_screen() {
        assert!(matches(
            Region::WholeRecent,
            contains("first line"),
            &screen(&boxed())
        ));
        assert!(matches(
            Region::WholeRecent,
            contains("footer hints"),
            &screen(&boxed())
        ));
    }

    #[test]
    fn bottom_lines_reads_the_last_n_lines() {
        let text = "a\nb\nc";
        assert!(matches(
            Region::BottomLines(2),
            Matcher::LineEquals("b".to_owned()),
            &screen(text)
        ));
        assert!(!matches(
            Region::BottomLines(2),
            Matcher::LineEquals("a".to_owned()),
            &screen(text)
        ));
    }

    #[test]
    fn bottom_non_empty_lines_counts_only_non_blank_lines() {
        let text = "a\n\nb\n\n\nc\n\n";
        let surface = screen(text);
        assert!(matches(
            Region::BottomNonEmptyLines(2),
            Matcher::LineEquals("b".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::BottomNonEmptyLines(2),
            Matcher::LineEquals("a".to_owned()),
            &surface
        ));
    }

    #[test]
    fn top_non_empty_lines_stops_at_the_nth_non_blank_line() {
        let surface = screen("\na\n\nb\nc\n");
        assert!(matches(
            Region::TopNonEmptyLines(2),
            Matcher::LineEquals("b".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::TopNonEmptyLines(2),
            Matcher::LineEquals("c".to_owned()),
            &surface
        ));
    }

    #[test]
    fn the_prompt_box_regions_follow_herdrs_rule_definition() {
        let text = boxed();
        let surface = screen(&text);
        assert!(matches(
            Region::PromptBoxBody,
            Matcher::LineStartsWith("❯".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::PromptBoxBody,
            contains("footer"),
            &surface
        ));
        assert!(!matches(
            Region::PromptBoxBody,
            contains("last above"),
            &surface
        ));
        assert!(matches(
            Region::AbovePromptBox,
            contains("first line"),
            &surface
        ));
        assert!(!matches(
            Region::AbovePromptBox,
            contains("draft"),
            &surface
        ));
        assert!(matches(
            Region::LastNonEmptyAbovePromptBox,
            Matcher::LineEquals("last above".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::LastNonEmptyAbovePromptBox,
            contains("first"),
            &surface
        ));
        assert!(matches(
            Region::AfterLastHorizontalRule,
            contains("footer hints"),
            &surface
        ));
        assert!(!matches(
            Region::AfterLastHorizontalRule,
            contains("draft"),
            &surface
        ));
    }

    #[test]
    fn the_box_is_bounded_by_the_last_two_rules_and_a_titled_rule_counts() {
        // A rule with a label in it (a run of at least three) is still a rule; a lone `─` followed
        // by text is not.
        let text = format!(
            "{a}\nold box\n{a}\n─ not a rule\n──── label ────\n❯ live\n{a}\nfoot\n",
            a = "─".repeat(10)
        );
        let surface = screen(&text);
        assert!(matches(
            Region::PromptBoxBody,
            Matcher::LineEquals("❯ live".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::PromptBoxBody,
            contains("old box"),
            &surface
        ));
        assert!(!matches(
            Region::PromptBoxBody,
            contains("not a rule"),
            &surface
        ));
    }

    #[test]
    fn a_region_that_cannot_be_found_matches_nothing() {
        let surface = screen("no rules here\n❯ prompt\n");
        assert!(!matches(
            Region::PromptBoxBody,
            Matcher::LineStartsWith("❯".to_owned()),
            &surface
        ));
    }

    #[test]
    fn osc_title_reads_the_title_channel_only() {
        assert!(matches(
            Region::OscTitle,
            Matcher::StartsWith("✳ ".to_owned()),
            &title("✳ Claude Code")
        ));
        assert!(!matches(
            Region::OscTitle,
            contains("claude"),
            &screen("Claude Code")
        ));
        assert!(!matches(
            Region::WholeRecent,
            contains("claude"),
            &title("Claude Code")
        ));
        assert_eq!(Region::OscTitle.channel(), Channel::Title);
        assert_eq!(Region::PromptBoxBody.channel(), Channel::Screen);
    }

    #[test]
    fn the_spinner_class_is_braille_and_the_four_half_circles_followed_by_a_space() {
        let spinner = || Matcher::TitleClassPrefix(TitleClass::Spinner);
        for yes in ["⠂ Claude Code", "⣿ x", "◐ Sleep", "◑ Sleep", "◒ x", "◓ x"] {
            assert!(matches(Region::OscTitle, spinner(), &title(yes)), "{yes}");
        }
        for no in ["◔ x", "✳ Claude Code", "⠂Claude", "claude", ""] {
            assert!(!matches(Region::OscTitle, spinner(), &title(no)), "{no}");
        }
    }

    #[test]
    fn line_matchers_trim_each_line_and_are_case_sensitive() {
        let surface = screen("   ❯ yes   \n  Esc to cancel  \n");
        assert!(matches(
            Region::WholeRecent,
            Matcher::LineStartsWith("❯".to_owned()),
            &surface
        ));
        assert!(matches(
            Region::WholeRecent,
            Matcher::LineEndsWith("cancel".to_owned()),
            &surface
        ));
        assert!(matches(
            Region::WholeRecent,
            Matcher::LineEquals("Esc to cancel".to_owned()),
            &surface
        ));
        assert!(matches(
            Region::WholeRecent,
            Matcher::LineContains("to can".to_owned()),
            &surface
        ));
        assert!(!matches(
            Region::WholeRecent,
            Matcher::LineEquals("esc to cancel".to_owned()),
            &surface
        ));
        assert!(
            !matches(
                Region::WholeRecent,
                Matcher::StartsWith("❯".to_owned()),
                &surface
            ),
            "starts_with reads the region verbatim"
        );
    }
}
