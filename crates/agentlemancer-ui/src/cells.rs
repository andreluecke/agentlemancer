//! A worktree's three **cells** — development, review, merge (`ADR-0035`): their
//! **fill** is the stage the branch has reached on its way into the base, their **colour** its
//! health. One source for the list's worktree rows (packed in S, spaced in M), the detail
//! pane and `i` (the same cells in words), so the three can never disagree.
//!
//! Inputs are the drawn [`Chamber`]'s git facts and the `gh` lane's answer for its branch, read
//! the way the detail pane's `PR:` line reads it ([`GithubFacts::answer`]). Nothing here is
//! cached or composed beyond those two: a fact the lanes do not hold is drawn as no data (grey,
//! R3), never as a stage.
//!
//! [`GithubFacts::answer`]: agentlemancer_core::github::GithubFacts::answer

use agentlemancer_core::domain::TreeKind;
use agentlemancer_core::domain::{
    CardState, Chamber, Crypt, CryptKind, ListingProvenance, Location,
};
use agentlemancer_core::git_facts::{GitAnswer, Inapplicable, MergeState};
use agentlemancer_core::github::{
    CheckCounts, Checks, MergeProgress, PrAnswer, PrFacts, PrInapplicable, PrState, PullRequest,
    ReviewState, RollupState,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::theme::{Design, Glyphs, RoleName, Structure};
use crate::view::UiView;

/// The stage a cell has reached: empty, half, full. Drawn by shape alone, so it reads
/// with colour switched off (Q4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// No stage reached.
    Empty,
    /// Halfway: pushed, a draft, changes requested, threads open, queued.
    Half,
    /// The last stage: a ready pull request, approved, merged; closed (development and merge).
    Full,
}

/// A cell's health (R10): fine (green), pending (yellow), failing (red), no data (grey).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// `state.idle`.
    Fine,
    /// `state.busy`.
    Pending,
    /// `role.danger`.
    Failing,
    /// `surface.rule`: nothing known that says fine, pending or failing.
    NoData,
}

/// One cell: its stage and its health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The stage reached.
    pub fill: Fill,
    /// Its health.
    pub health: Health,
}

impl Cell {
    /// An empty, grey cell: nothing reached, nothing known.
    pub const NONE: Self = Self {
        fill: Fill::Empty,
        health: Health::NoData,
    };

    const fn new(fill: Fill, health: Health) -> Self {
        Self { fill, health }
    }
}

/// The widest the agent-glyph column is, in cells (R4, the toy's `gw`).
pub const AGENT_COLUMN: u16 = 5;

/// What the gh lane's answer means for the cells: a pull request, or none to read (no PR, `gh`
/// off, Unknown, not asked yet — all read "as no PR").
fn matched_pr(answer: &PrAnswer) -> Option<&PullRequest> {
    match answer {
        PrAnswer::Known {
            value: PrFacts::PullRequest(pr),
            ..
        } => Some(pr),
        PrAnswer::Known {
            value: PrFacts::NoPullRequest,
            ..
        }
        | PrAnswer::Off
        | PrAnswer::NotAsked
        | PrAnswer::NotApplicable(_)
        | PrAnswer::Unknown(_) => None,
    }
}

/// Why a worktree row draws blank cells (R2), or `None` when it has cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Blank {
    /// The base branch's own row: the cells say how a branch travels into the base.
    IsTheBase,
    /// A detached `HEAD`: no branch.
    Detached,
    /// A bare hub's own row: no working tree, no branch.
    Bare,
    /// A plain folder's row: no git at all.
    PlainFolder,
}

/// Whether the row's own facts prove its branch merged (W3, #7): `ADR-0032`'s merge
/// fact `Merged` or `Landed`, or a matched pull request merged with its head at the listed
/// `HEAD`. A PR proof is GitHub's word about that exact commit; it is not local ancestry and not
/// the branch deletion's proof (`worktree_remove::branch_verdict` is not called). A head that
/// differs from the listed `HEAD`, or one that is not read, proves nothing.
#[must_use]
pub fn proven_merged(view: &UiView<'_>, crypt: &Crypt, chamber: &Chamber) -> bool {
    let by_git = match &chamber.facts.merge {
        GitAnswer::Known {
            value: MergeState::Merged | MergeState::Landed { .. },
            ..
        } => true,
        GitAnswer::Known {
            value: MergeState::Empty | MergeState::PartlyLanded { .. } | MergeState::Unmerged,
            ..
        }
        | GitAnswer::Unknown(_)
        | GitAnswer::NotAsked
        | GitAnswer::NotApplicable(_) => false,
    };
    if by_git {
        return true;
    }
    let answer = view.cockpit.github().answer(&crypt.id, chamber);
    let GitAnswer::Known {
        value: Some(tip), ..
    } = &chamber.head
    else {
        return false;
    };
    matched_pr(&answer).is_some_and(|pr| {
        matches!(pr.state, PrState::Merged { .. }) && pr.head_oid.as_ref() == Some(tip)
    })
}

/// R2: whether `chamber` draws blank cells, and why.
fn blank(crypt: &Crypt, chamber: &Chamber) -> Option<Blank> {
    if matches!(chamber.listing, ListingProvenance::PlainFolder) {
        return Some(Blank::PlainFolder);
    }
    if chamber.tree == TreeKind::Bare {
        return Some(Blank::Bare);
    }
    if matches!(
        chamber.location,
        GitAnswer::Known {
            value: Location::Detached,
            ..
        }
    ) {
        return Some(Blank::Detached);
    }
    let base_facts =
        says_is_the_base(&chamber.facts.merge) || says_is_the_base(&chamber.facts.lines);
    let base_branch = match (&crypt.kind, &chamber.branch) {
        (CryptKind::Repository { base, .. }, Some(branch)) => {
            base.value().is_some_and(|base| base.name == *branch)
        }
        (
            CryptKind::Repository { .. }
            | CryptKind::Folder
            | CryptKind::Home
            | CryptKind::NoFolder,
            _,
        ) => false,
    };
    (base_facts || base_branch).then_some(Blank::IsTheBase)
}

/// Whether a fact reads [`Inapplicable::IsTheBase`]: the base branch's own row.
const fn says_is_the_base<T>(answer: &GitAnswer<T>) -> bool {
    matches!(answer, GitAnswer::NotApplicable(Inapplicable::IsTheBase))
}
/// Where the branch stands from git alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GitStage {
    /// A remote holds a branch of the same name.
    Pushed,
    /// Local only, but its configured upstream is `[gone]` (Y7: reads as pushed).
    UpstreamGone,
    /// Local only.
    LocalOnly,
    /// The lane could not establish the location, or has not asked yet (R3).
    NotKnown,
}

fn git_stage(chamber: &Chamber) -> GitStage {
    match &chamber.location {
        GitAnswer::Known {
            value: Location::Pushed(_),
            ..
        } => GitStage::Pushed,
        GitAnswer::Known {
            value: Location::LocalOnly { .. },
            ..
        } => {
            let gone = matches!(
                &chamber.upstream,
                GitAnswer::Known {
                    value: Some(upstream),
                    ..
                } if upstream.gone
            );
            if gone {
                GitStage::UpstreamGone
            } else {
                GitStage::LocalOnly
            }
        }
        // Detached is a blank row (R2) before this is asked; said as no data if it ever is.
        GitAnswer::Known {
            value: Location::Detached,
            ..
        }
        | GitAnswer::Unknown(_)
        | GitAnswer::NotAsked
        | GitAnswer::NotApplicable(_) => GitStage::NotKnown,
    }
}

/// A CI rollup's health: success green, pending yellow, failure red, no checks (or a state this
/// build does not know, or no last commit read) grey.
const fn ci_health(checks: Checks) -> Health {
    match checks {
        Checks::Rollup { state, .. } => match state {
            RollupState::Success => Health::Fine,
            RollupState::Pending | RollupState::Expected => Health::Pending,
            RollupState::Failure | RollupState::Error => Health::Failing,
            RollupState::Unrecognized => Health::NoData,
        },
        Checks::None | Checks::NotRead => Health::NoData,
    }
}

const fn review_cell(review: ReviewState) -> Cell {
    match review {
        ReviewState::NoneYet | ReviewState::NotFullyRead { .. } => Cell::NONE,
        ReviewState::ChangesRequested => Cell::new(Fill::Half, Health::Failing),
        ReviewState::ThreadsOpen => Cell::new(Fill::Half, Health::Pending),
        ReviewState::Approved => Cell::new(Fill::Full, Health::Fine),
    }
}

const fn merge_cell(merge: MergeProgress) -> Cell {
    match merge {
        MergeProgress::Open => Cell::NONE,
        MergeProgress::Queued | MergeProgress::AutoMerge => Cell::new(Fill::Half, Health::Pending),
        MergeProgress::QueueFailed | MergeProgress::Conflicting => {
            Cell::new(Fill::Half, Health::Failing)
        }
    }
}

/// The cells of a matched pull request.
const fn pr_cells(pr: &PullRequest) -> [Cell; 3] {
    match pr.state {
        PrState::Merged { .. } => [Cell::new(Fill::Full, Health::Fine); 3],
        PrState::Closed => [
            Cell::new(Fill::Full, Health::NoData),
            Cell::NONE,
            Cell::new(Fill::Full, Health::Failing),
        ],
        PrState::Open => [
            Cell::new(
                if pr.draft { Fill::Half } else { Fill::Full },
                ci_health(pr.checks),
            ),
            review_cell(pr.review),
            merge_cell(pr.merge),
        ],
    }
}

/// The cells from git alone: no PR, `gh` off, Unknown or not asked yet.
const fn git_cells(stage: GitStage) -> [Cell; 3] {
    let development = match stage {
        GitStage::Pushed | GitStage::UpstreamGone => Cell::new(Fill::Half, Health::NoData),
        GitStage::LocalOnly | GitStage::NotKnown => Cell::NONE,
    };
    [development, Cell::NONE, Cell::NONE]
}

/// A worktree's development · review · merge cells from its git facts and its `gh` answer
/// (R2, R3); `None` when it draws blank cells — the base branch's own row (its facts
/// read [`Inapplicable::IsTheBase`], or its branch is the project's base), a detached `HEAD`, a
/// bare hub's own row or a plain folder's.
#[must_use]
pub fn worktree_cells(view: &UiView<'_>, crypt: &Crypt, chamber: &Chamber) -> Option<[Cell; 3]> {
    if blank(crypt, chamber).is_some() {
        return None;
    }
    let answer = view.cockpit.github().answer(&crypt.id, chamber);
    Some(match matched_pr(&answer) {
        Some(pr) => pr_cells(pr),
        None => git_cells(git_stage(chamber)),
    })
}

/// The same cells in words, for the detail pane and `i`, in agentlemancer's fixed words:
/// `PR #57 · CI failing: 2 of 5 checks · changes requested · not merged` (Q9 (a): counts, never a
/// check name); `PR #4 merged`; `PR #5 closed, not merged`; with no PR to read, git's stage and
/// why there is none — `local only — not pushed, no PR`, `pushed · no PR`, `gh` Unknown as no PR
/// plus its reason. A blank-celled row says why it has none. The separator and the dash are
/// `glyphs`' tier's (` - ` and ` - ` in ascii), so the words stay 7-bit there. Its parts
/// ([`cells_word_parts`]) joined by the separator.
#[must_use]
pub fn cells_words(view: &UiView<'_>, glyphs: Glyphs, crypt: &Crypt, chamber: &Chamber) -> String {
    cells_word_parts(view, glyphs, crypt, chamber).join(glyphs.separator())
}

/// [`cells_words`]' parts, in order, each whole — what the separator joins: one part for a
/// blank-celled row, a merged or closed PR, and a local-only branch with no PR; git's stage and
/// why there is no PR; an open PR's number, CI, review and merge. The short detail pane draws
/// one per line (`ADR-0037`); split by the parts, never by the separator's text, since in ascii
/// the separator and the dash are both ` - `.
#[must_use]
pub fn cells_word_parts(
    view: &UiView<'_>,
    glyphs: Glyphs,
    crypt: &Crypt,
    chamber: &Chamber,
) -> Vec<String> {
    if let Some(why) = blank(crypt, chamber) {
        return vec![
            match why {
                Blank::IsTheBase => "the base branch itself: no cells",
                Blank::Detached => "no branch (detached HEAD): no cells",
                Blank::Bare => "bare repository, no branch: no cells",
                Blank::PlainFolder => "no git facts (plain folder): no cells",
            }
            .to_owned(),
        ];
    }
    let answer = view.cockpit.github().answer(&crypt.id, chamber);
    if let Some(pr) = matched_pr(&answer) {
        return pr_word_parts(pr);
    }
    let dash = glyphs.dash();
    let stage = git_stage(chamber);
    let git = match stage {
        GitStage::Pushed => "pushed".to_owned(),
        GitStage::UpstreamGone => "pushed, upstream since deleted".to_owned(),
        GitStage::LocalOnly => format!("local only{dash}not pushed"),
        GitStage::NotKnown => "not known whether pushed".to_owned(),
    };
    let why = match &answer {
        PrAnswer::Known { .. } if stage == GitStage::LocalOnly => {
            return vec![format!("{git}, no PR")];
        }
        PrAnswer::Known { .. } => "no PR".to_owned(),
        PrAnswer::Off => "no PR read (PR lookups off)".to_owned(),
        PrAnswer::NotAsked => "no PR read yet".to_owned(),
        PrAnswer::Unknown(reason) => format!("no PR known{dash}{}", reason.words()),
        PrAnswer::NotApplicable(why) => format!(
            "no PR ({})",
            match why {
                PrInapplicable::Detached => "detached HEAD",
                PrInapplicable::BareRepository => "bare repository",
                PrInapplicable::PlainFolder => "plain folder",
            }
        ),
    };
    vec![git, why]
}

/// When git learned the facts [`cells_words`] reads `chamber`'s stage from — its location and,
/// for a local-only branch, the upstream that says whether it was pushed (Y7) — the older of the
/// two; `None` when the words rest on no learned git fact: a blank-celled row (R2), a matched pull
/// request (its words are the PR's alone) or a location git has not established. The detail pane
/// ages the cells line by it (R21).
#[must_use]
pub fn cells_git_learned(
    view: &UiView<'_>,
    crypt: &Crypt,
    chamber: &Chamber,
) -> Option<ElapsedMillis> {
    if blank(crypt, chamber).is_some()
        || matched_pr(&view.cockpit.github().answer(&crypt.id, chamber)).is_some()
    {
        return None;
    }
    match &chamber.location {
        GitAnswer::Known {
            value: Location::Pushed(_),
            learned,
        } => Some(*learned),
        GitAnswer::Known {
            value: Location::LocalOnly { .. },
            learned,
        } => Some(match &chamber.upstream {
            GitAnswer::Known {
                learned: upstream, ..
            } => (*learned).min(*upstream),
            GitAnswer::Unknown(_) | GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => *learned,
        }),
        // Said as not known (`git_stage`): no learned fact stands behind those words.
        GitAnswer::Known {
            value: Location::Detached,
            ..
        }
        | GitAnswer::Unknown(_)
        | GitAnswer::NotAsked
        | GitAnswer::NotApplicable(_) => None,
    }
}

/// A matched pull request in words, part by part: number and draft, CI counts, review, merge — or
/// one part for a merged or closed one.
fn pr_word_parts(pr: &PullRequest) -> Vec<String> {
    let number = pr.number.get();
    match pr.state {
        PrState::Merged { .. } => vec![format!("PR #{number} merged")],
        PrState::Closed => vec![format!("PR #{number} closed, not merged")],
        PrState::Open => {
            let draft = if pr.draft { " draft" } else { "" };
            let merge = match pr.merge {
                MergeProgress::Open => "not merged",
                MergeProgress::Queued => "in the merge queue",
                MergeProgress::QueueFailed => "merge queue failed",
                MergeProgress::AutoMerge => "auto-merge on",
                MergeProgress::Conflicting => "auto-merge on, conflicting",
            };
            vec![
                format!("PR #{number}{draft}"),
                ci_words(pr.checks),
                review_words(pr.review),
                merge.to_owned(),
            ]
        }
    }
}

/// CI in aggregate words (Q9 (a)): the rollup's meaning and the matching count of GitHub's own
/// total, never a check's name.
fn ci_words(checks: Checks) -> String {
    match checks {
        Checks::None => "no checks".to_owned(),
        Checks::NotRead => "CI not read (GitHub returned no last commit)".to_owned(),
        Checks::Rollup { state, counts } => {
            let CheckCounts {
                passed,
                failed,
                pending,
                total,
                ..
            } = counts;
            match state {
                RollupState::Success => format!("CI passing: {passed} of {total} checks"),
                RollupState::Failure | RollupState::Error => {
                    format!("CI failing: {failed} of {total} checks")
                }
                RollupState::Pending | RollupState::Expected => {
                    format!("CI pending: {pending} of {total} checks")
                }
                RollupState::Unrecognized => {
                    format!("CI in a state agentlemancer does not know: {total} checks")
                }
            }
        }
    }
}

fn review_words(review: ReviewState) -> String {
    match review {
        ReviewState::NoneYet => "no review yet".to_owned(),
        ReviewState::ChangesRequested => "changes requested".to_owned(),
        ReviewState::ThreadsOpen => "review threads open".to_owned(),
        ReviewState::Approved => "approved".to_owned(),
        ReviewState::NotFullyRead { threads, reviewers } => {
            let totals: Vec<String> = [(threads, "threads"), (reviewers, "reviewers")]
                .into_iter()
                .filter_map(|(count, word)| count.map(|count| format!("{count} {word}")))
                .collect();
            if totals.is_empty() {
                "review: not fully read".to_owned()
            } else {
                format!("review: not fully read ({})", totals.join(", "))
            }
        }
    }
}

/// A health's colour (R10). No data is `surface.rule`, which the theme gate holds to 3:1
/// on the base, both selection tints and the envelope (`theme::roles::contract_rows`).
#[must_use]
pub fn health_color(design: &Design, health: Health) -> Color {
    design.theme().color(match health {
        Health::Fine => RoleName::StateIdle,
        Health::Pending => RoleName::StateBusy,
        Health::Failing => RoleName::RoleDanger,
        Health::NoData => RoleName::SurfaceRule,
    })
}

/// How many cells [`cell_spans`] draws: 3 packed, 5 spaced.
#[must_use]
pub const fn cells_width(spaced: bool) -> u16 {
    if spaced { 5 } else { 3 }
}

/// Draws `cells` in the tier's glyphs (`cell_empty`, `cell_half`, `cell_full`) and R10's colours:
/// packed (`spaced = false`, S: 3 cells) or with one space between them (`spaced = true`, M and
/// the detail pane: 5 cells, Y14). `None` (R2) draws the same width blank.
#[must_use]
pub fn cell_spans(cells: Option<[Cell; 3]>, spaced: bool, design: &Design) -> Vec<Span<'static>> {
    let Some(cells) = cells else {
        return vec![Span::raw(" ".repeat(usize::from(cells_width(spaced))))];
    };
    let glyphs = design.glyphs();
    let mut spans = Vec::with_capacity(5);
    for (at, cell) in cells.iter().enumerate() {
        if spaced && at > 0 {
            spans.push(Span::raw(" "));
        }
        let glyph = glyphs.structure(match cell.fill {
            Fill::Empty => Structure::CellEmpty,
            Fill::Half => Structure::CellHalf,
            Fill::Full => Structure::CellFull,
        });
        spans.push(Span::styled(
            glyph,
            Style::default().fg(health_color(design, cell.health)),
        ));
    }
    spans
}

/// R4's order: most urgent first — Waiting, Done, Busy, then the quiet states Unknown, Idle,
/// Dead.
const fn urgency(state: CardState) -> u8 {
    match state {
        CardState::Waiting => 0,
        CardState::Done => 1,
        CardState::Busy => 2,
        CardState::Unknown => 3,
        CardState::Idle => 4,
        CardState::Dead => 5,
    }
}

/// The agent-glyph column of a worktree row (R4): never more than [`AGENT_COLUMN`] cells.
/// Up to five agents, one glyph each in its state colour, most urgent first. More: the most
/// glyphs `s` (3, 2 or 1) for which `s` glyphs, `+` and the exact hidden count fit in five cells
/// (`ggg+9`, `gg+99`, `g+999`); a hidden count of 1 000 or more draws `g+1k+`, a floor that says
/// it is one. The `+` and the count are `text.dim`.
#[must_use]
pub fn agent_glyph_spans(states: &[CardState], design: &Design) -> Vec<Span<'static>> {
    let mut sorted = states.to_vec();
    sorted.sort_by_key(|state| urgency(*state));
    let column = usize::from(AGENT_COLUMN);
    let (shown, more) = if sorted.len() <= column {
        (sorted.len(), None)
    } else {
        let exact = [3_usize, 2, 1].into_iter().find_map(|shown| {
            let more = format!("+{}", sorted.len() - shown);
            (shown + more.len() <= column).then_some((shown, more))
        });
        let (shown, more) = exact.unwrap_or_else(|| (1, "+1k+".to_owned()));
        (shown, Some(more))
    };
    let glyphs = design.glyphs();
    let theme = design.theme();
    let mut spans: Vec<Span<'static>> = sorted
        .iter()
        .take(shown)
        .map(|state| {
            Span::styled(
                glyphs.state(*state),
                Style::default().fg(theme.state_color(*state)),
            )
        })
        .collect();
    if let Some(more) = more {
        spans.push(Span::styled(
            more,
            Style::default().fg(theme.color(RoleName::TextDim)),
        ));
    }
    spans
}

/// Every agent's glyph, in R4's order (most urgent first), each in its state colour and one blank
/// apart — the short detail pane's line (`ADR-0037`), which wraps instead of counting the rest
/// as the row's [`AGENT_COLUMN`] does.
#[must_use]
pub fn every_agent_glyph(states: &[CardState], design: &Design) -> Vec<Span<'static>> {
    let mut sorted = states.to_vec();
    sorted.sort_by_key(|state| urgency(*state));
    let glyphs = design.glyphs();
    let theme = design.theme();
    let mut spans = Vec::with_capacity(sorted.len() * 2);
    for (at, state) in sorted.iter().enumerate() {
        if at > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            glyphs.state(*state),
            Style::default().fg(theme.state_color(*state)),
        ));
    }
    spans
}
