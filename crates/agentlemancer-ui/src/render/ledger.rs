//! The ledger's first consumer (ADR-0049): which Sessions' ledgers the shell should
//! read for this frame, and the block of the info overlay (`I`) that shows every ledger fact with
//! its quality, source, coverage and raw precision.
//!
//! The words are core's ([`agentlemancer_core::ledger::words`]); this module orders the lines and
//! mints every foreign string (a model name) inert at its interpolation (`ADR-0026`). Nothing here
//! changes a row, the detail pane or the Finder table.

use std::fmt::Write as _;

use agentlemancer_core::domain::{CardId, HarnessKind};
use agentlemancer_core::ledger::words::{
    busy_compact, count_full, duration, duration_raw, fact_full, fact_parts, ownership_miss_words,
    percent, source_words, time_compact, time_full, timing_notes, tokens_compact, tokens_full, usd,
    usd_raw, window_miss_words,
};
use agentlemancer_core::ledger::{
    CLAUDE_WINDOW_NOTE, CheckpointScope, ContextLeft, Fact, FactSource, LedgerFacts, LedgerReading,
    LedgerShown, LedgerTarget, Percent, Progress, Quality, Reason, Sourced, TimeComponent,
};
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use ratatui::style::{Modifier, Style};

use super::cockpit::{Band, finder_card};
use super::inert;
use crate::catalog::FinderPick;
use crate::state::{InfoSubject, Overlay, UiState};
use crate::theme::age_tag;
use crate::theme::{GlyphTier, RoleName, ThemeMode, Vital};
use crate::view::{Row, UiView};

/// The Sessions whose ledger should be read now, in priority order and deduplicated by `CardId`:
/// the open info overlay's subject — an agent, or a Finder Session whether Raised, Buried or
/// Catalog-only (`ADR-0053`: the overlay's own subject first); the selected agent (`Selection::Card`
/// or `Selection::Attention`); then — only in the immersive mode at band M or wider — every agent
/// row the list draws, top to bottom, an open Lineage fold's ancestor rows included (`ADR-0050` Rule 2
/// as `ADR-0052` amends it, I24), **whatever overlay is open**: an overlay never changes the list's
/// demand (`ADR-0053`, I28). A folded worktree's agents, rows below the viewport and Dead rows `.`
/// hides are not drawn and not demanded. A Session the Catalog cannot name is not a target. Every
/// harness is named; the shell reads only the ones with a reader.
#[must_use]
pub fn ledger_targets(view: &UiView<'_>, ui: &UiState) -> Vec<LedgerTarget> {
    let mut targets: Vec<LedgerTarget> = Vec::new();
    let mut push = |card: &CardId, folder: std::path::PathBuf| {
        if !targets.iter().any(|t| t.card == *card) {
            targets.push(LedgerTarget {
                card: card.clone(),
                folder,
            });
        }
    };
    let derived_folder = |id: &CardId| {
        view.derived
            .cards
            .iter()
            .find(|card| card.id == *id)
            .map(|card| card.folder.clone())
    };
    if let Overlay::Info { subject, .. } = ui.overlay() {
        match subject {
            InfoSubject::Card(id) => {
                if let Some(folder) =
                    derived_folder(id).or_else(|| finder_card(view, ui, id).map(|card| card.folder))
                {
                    push(id, folder);
                }
            }
            InfoSubject::Finder(FinderPick::Session(id)) => {
                if let Some(card) = finder_card(view, ui, id) {
                    push(id, card.folder);
                }
            }
            InfoSubject::Finder(FinderPick::Crypt(_))
            | InfoSubject::Chamber(_)
            | InfoSubject::Crypt(_) => {}
        }
    }
    if let Some(id) = ui.selection().and_then(|selection| selection.card())
        && let Some(folder) = derived_folder(id)
    {
        push(id, folder);
    }
    if ui.mode() == ThemeMode::Immersive
        && let Some((width, height)) = ui.frame_size()
    {
        let list =
            super::cockpit::bare_list(view, ui, ratatui::layout::Rect::new(0, 0, width, height));
        if list.band == Band::M {
            for placed in &list.placed {
                if let Row::AttentionCard { card, .. }
                | Row::Card { card }
                | Row::FoldedCard { card, .. } = &placed.row
                    && let Some(folder) = derived_folder(card)
                {
                    push(card, folder);
                }
            }
        }
    }
    targets
}

/// How long ago `since` was, to this frame's clock, in the list's age words (`3s`, `4m`); `?`
/// without a clock.
fn age_of(now: Option<ElapsedMillis>, since: ElapsedMillis) -> String {
    age_tag(now.and_then(|now| i64::try_from(now.as_u64().saturating_sub(since.as_u64())).ok()))
}

/// What a first read under way says (I29): `reading 38%` from the bytes read of the file's size, or
/// `reading` with no number where the lane has no total or the total moved. Never a heart, a bar
/// cell or gold: it is words, drawn in `text.dim`.
#[must_use]
pub(super) fn progress_words(progress: Progress) -> String {
    match progress {
        Progress::Percent(percent) => format!("reading {percent}%"),
        Progress::Unmeasured => "reading".to_owned(),
    }
}

/// The words of `id`'s first read when one is under way and the lane has sent a chunk's numbers for
/// it: the one place every surface asks, so each shows progress exactly where it would show vitals.
pub(super) fn reading_words(view: &UiView<'_>, id: &CardId) -> Option<String> {
    view.cockpit.ledger().progress(id).map(progress_words)
}

/// The ledger block of the info overlay for Session `id`.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "one arm per ledger state, each saying every fact"
)]
pub(super) fn ledger_lines(view: &UiView<'_>, ui: &UiState, id: &CardId) -> Vec<String> {
    let (harness, head) = match id.harness {
        HarnessKind::ClaudeCode => (id.harness, "ledger: Claude Code transcript"),
        HarnessKind::Opencode => (id.harness, "ledger: opencode database"),
        HarnessKind::Omp => (id.harness, "ledger: omp session file"),
    };
    let sep = ui.design().glyphs().separator();
    let words = ui.words();
    let now = view.now;
    let last_read = |lines: &mut Vec<String>, last: Option<(&LedgerReading, ElapsedMillis)>| {
        if let Some((reading, at)) = last {
            lines.push(format!(
                "last read: {} ago{sep}generation {}",
                age_of(now, at),
                reading.generation.get()
            ));
            let age = age_of(now, at);
            lines.extend(
                fact_lines(
                    harness,
                    words,
                    &reading.facts,
                    reading.prices.as_deref(),
                    sep,
                    &age,
                )
                .into_iter()
                .map(|line| format!("last read {line}")),
            );
        }
    };
    let mut lines = Vec::new();
    match view.cockpit.ledger().shown(id) {
        LedgerShown::Read { reading, at } => {
            lines.push(format!(
                "{head}{sep}generation {}",
                reading.generation.get()
            ));
            let coverage = reading.coverage;
            let unit = |n: u64, one: &str, many: &str| {
                format!("{} {}", count_full(n), if n == 1 { one } else { many })
            };
            let (row_one, row_many) = match harness {
                HarnessKind::Opencode => ("row", "rows"),
                HarnessKind::ClaudeCode | HarnessKind::Omp => ("line", "lines"),
            };
            lines.push(format!(
                "coverage: {}, {}, {}{sep}read {} ago",
                unit(coverage.bytes, "byte", "bytes"),
                unit(coverage.lines, row_one, row_many),
                unit(u64::from(coverage.files), "file", "files"),
                age_of(now, at)
            ));
            if let Some(miss) = &reading.facts.ownership_miss {
                lines.push(format!("ownership: {}", ownership_miss_words(miss)));
            }
            lines.extend(fact_lines(
                harness,
                words,
                &reading.facts,
                reading.prices.as_deref(),
                sep,
                "?",
            ));
        }
        LedgerShown::Stale { reading, at, since } => {
            let age = age_of(now, since);
            lines.push(format!(
                "{head}{sep}stale {age}{sep}generation {}",
                reading.generation.get()
            ));
            lines.extend(fact_lines(
                harness,
                words,
                &LedgerFacts::stale(),
                None,
                sep,
                &age,
            ));
            last_read(&mut lines, Some((reading, at)));
        }
        LedgerShown::Failed { reason, last } => {
            lines.push(format!("{head}{sep}unknown{sep}{}", reason.words()));
            lines.extend(fact_lines(
                harness,
                words,
                &LedgerFacts::unknown(reason, FactSource::NoReader),
                None,
                sep,
                "?",
            ));
            last_read(&mut lines, last);
        }
        LedgerShown::Pending { last } => {
            let state = reading_words(view, id).unwrap_or_else(|| "pending".to_owned());
            lines.push(format!("{head}{sep}{state}"));
            lines.extend(fact_lines(
                harness,
                words,
                &LedgerFacts::pending(),
                None,
                sep,
                "?",
            ));
            last_read(&mut lines, last);
        }
        LedgerShown::NotDemanded => {
            lines.push(format!("{head}{sep}pending"));
            lines.extend(fact_lines(
                harness,
                words,
                &LedgerFacts::pending(),
                None,
                sep,
                "?",
            ));
        }
    }
    lines
}

/// The facts every surface of the list and the detail pane shows for `id` this frame: a function of
/// the Card's ledger entry alone — the one mapping [`ledger_lines`] and the vitals share
/// (ADR-0051). A reading that is current gives its facts; a stale one `stale`; a failed read
/// `unknown` with its reason; a Card never read, or never demanded, `pending`.
pub(super) fn current_facts(view: &UiView<'_>, id: &CardId) -> LedgerFacts {
    match view.cockpit.ledger().shown(id) {
        LedgerShown::Read { reading, .. } => reading.facts.clone(),
        LedgerShown::Stale { .. } => LedgerFacts::stale(),
        LedgerShown::Failed { reason, .. } => LedgerFacts::unknown(reason, FactSource::NoReader),
        LedgerShown::Pending { .. } | LedgerShown::NotDemanded => LedgerFacts::pending(),
    }
}

/// A fact's value at a glance (ADR-0051): `v`; `~v` for an estimate; `?` for anything that
/// holds no value to show (partial, unknown, pending, stale, not yet observed); `n/a` where the fact
/// does not apply. The second member is whether the glance holds a value.
fn glance<T>(fact: &Fact<T>, value: impl Fn(&T) -> String) -> (String, bool) {
    match fact {
        Fact::Exact(v) | Fact::Assumed(v) => (value(v), true),
        Fact::Estimated(v) => (format!("~{}", value(v)), true),
        Fact::NotApplicable => ("n/a".to_owned(), false),
        Fact::Partial(_)
        | Fact::Unknown(_)
        | Fact::Pending
        | Fact::Stale
        | Fact::NotYetObserved => ("?".to_owned(), false),
    }
}

/// The three vitals of a selected Waiting, Done or Busy row's second line, in order, each with the
/// style it is drawn in (ADR-0051): immersive `Lv <turns>`, `HP <context left>`, the cost;
/// plain `turns`, `context left`, `cost`. A vital is whole or absent; a value it does not hold reads
/// `?` — a recorded zero, an estimate and an unknown cost are three different strings.
///
/// On an immersive M row (`wide`) the first line carries the bar and the gold (`ADR-0052`, I24), so
/// the second line's vitals are the level alone.
pub(super) fn vitals(
    view: &UiView<'_>,
    ui: &UiState,
    id: &CardId,
    wide: bool,
) -> Vec<(String, Style)> {
    let facts = current_facts(view, id);
    let theme = ui.design().theme();
    let dim = Style::default().fg(theme.color(RoleName::TextDim));
    if let Some(reading) = reading_words(view, id) {
        // A first read under way: its progress stands where the vitals would, never beside them. On
        // an immersive M row the first line carries it already.
        return if wide && ui.mode() == ThemeMode::Immersive {
            Vec::new()
        } else {
            vec![(reading, dim)]
        };
    }
    let (turns, turns_known) = glance(&facts.turns.fact, |n| count_full(*n));
    let left = facts.context_left();
    let (mut context, context_known) = glance(&left, |left| match left {
        ContextLeft::Within { percent: p, .. } => percent(*p),
        ContextLeft::Over { .. } => "0%".to_owned(),
    });
    if context_known && matches!(facts.window.fact, Fact::Assumed(_)) {
        context.push('*');
    }
    let (cost, cost_known) = glance(&facts.cost.fact, |amount| usd(*amount));
    let immersive = ui.mode() == ThemeMode::Immersive;
    let styled = |known: bool, style: Style| if known { style } else { dim };
    if immersive {
        let gold = Style::default()
            .fg(theme.color(RoleName::RoleMatch))
            .add_modifier(Modifier::BOLD);
        let hp = match left.value() {
            Some(ContextLeft::Within {
                percent: Percent::Whole(p),
                ..
            }) if *p >= 50 => RoleName::StateIdle,
            Some(ContextLeft::Within {
                percent: Percent::Whole(p),
                ..
            }) if *p >= 20 => RoleName::StateBusy,
            Some(_) => RoleName::RoleDanger,
            None => RoleName::TextDim,
        };
        let level = (format!("Lv {turns}"), styled(turns_known, gold));
        if wide {
            return vec![level];
        }
        vec![
            level,
            (
                format!("HP {context}"),
                styled(context_known, Style::default().fg(theme.color(hp))),
            ),
            (
                if cost_known || cost == "n/a" {
                    cost
                } else {
                    "$?".to_owned()
                },
                styled(cost_known, gold),
            ),
        ]
    } else {
        vec![
            (format!("turns {turns}"), dim),
            (format!("context left {context}"), dim),
            (format!("cost {cost}"), dim),
        ]
    }
}

/// The style a health bar's filled cells wear for `left` (ADR-0051): `state.idle` from 50 %,
/// `state.busy` from 20 %, else `role.danger`; `text.dim` for a value it does not hold.
fn hp_role(left: &Fact<ContextLeft>) -> RoleName {
    match left.value() {
        Some(ContextLeft::Within {
            percent: Percent::Whole(p),
            ..
        }) if *p >= 50 => RoleName::StateIdle,
        Some(ContextLeft::Within {
            percent: Percent::Whole(p),
            ..
        }) if *p >= 20 => RoleName::StateBusy,
        Some(_) => RoleName::RoleDanger,
        None => RoleName::TextDim,
    }
}

/// The immersive health bar over `cells` cells (`ADR-0052`, I24; the toy's `hp`): a heart, filled
/// cells for what is **left** of the context window rounded to the **nearest** cell (`ADR-0053`,
/// I33: a 5-cell bar is full only from 90 % and empty below 10 %; `<1%` fills none), empty cells for
/// the rest, a blank and the value — `61%`, `<1%`, `over` — `~` before an estimate and `*` after a
/// value whose window is assumed; `?` where nothing is known (never an empty bar, never `0%`) and
/// `n/a` where it does not apply, with no cells. Ascii spells `[###..] 61%` and `[?]`. The number is
/// always beside the cells.
pub(super) fn hp_bar(facts: &LedgerFacts, ui: &UiState, cells: u16) -> Vec<(String, Style)> {
    let theme = ui.design().theme();
    let glyphs = ui.design().glyphs();
    let ascii = glyphs.tier() == GlyphTier::Ascii;
    let color = |role| Style::default().fg(theme.color(role));
    let left = facts.context_left();
    let (filled, mut value) = match left.value() {
        Some(ContextLeft::Within {
            percent: p @ Percent::Whole(whole),
            ..
        }) => {
            let share = u32::from((*whole).min(100));
            let filled = (u32::from(cells) * share + 50) / 100;
            (Some(u16::try_from(filled).unwrap_or(cells)), percent(*p))
        }
        Some(ContextLeft::Within {
            percent: Percent::BelowOne,
            ..
        }) => (Some(0), "<1%".to_owned()),
        Some(ContextLeft::Over { .. }) => (Some(0), "over".to_owned()),
        None => (
            None,
            if matches!(left, Fact::NotApplicable) {
                "n/a"
            } else {
                "?"
            }
            .to_owned(),
        ),
    };
    if matches!(left, Fact::Estimated(_)) {
        value.insert(0, '~');
    }
    if filled.is_some() && matches!(facts.window.fact, Fact::Assumed(_)) {
        value.push('*');
    }
    let heart = glyphs.vital(Vital::Heart);
    let mut out: Vec<(String, Style)> = Vec::new();
    let Some(filled) = filled else {
        let dim = color(RoleName::TextDim);
        if ascii {
            out.push((format!("{heart}{value}]"), dim));
        } else {
            out.push((heart.to_owned(), color(RoleName::RoleDanger)));
            out.push((format!(" {value}"), dim));
        }
        return out;
    };
    let bracket = color(RoleName::TextDim);
    out.push((
        heart.to_owned(),
        if ascii {
            bracket
        } else {
            color(RoleName::RoleDanger)
        },
    ));
    out.push((
        glyphs.vital(Vital::Full).repeat(usize::from(filled)),
        color(hp_role(&left)),
    ));
    out.push((
        glyphs
            .vital(Vital::Empty)
            .repeat(usize::from(cells.saturating_sub(filled))),
        color(RoleName::SurfaceRule),
    ));
    if ascii {
        out.push(("]".to_owned(), bracket));
    }
    out.push((" ".to_owned(), Style::default()));
    out.push((value, color(RoleName::TextPrimary)));
    out
}

/// The character level's words — `Lv <turns>`, `Lv ?` where the turns are not known — and the style
/// they are drawn in: bold `role.match`, `text.dim` for an unknown count.
pub(super) fn level_glance(facts: &LedgerFacts, ui: &UiState) -> (String, Style) {
    let theme = ui.design().theme();
    let (turns, known) = glance(&facts.turns.fact, |n| count_full(*n));
    let style = if known {
        Style::default()
            .fg(theme.color(RoleName::RoleMatch))
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme.color(RoleName::TextDim))
    };
    (format!("Lv {turns}"), style)
}

/// The immersive gold glance (`ADR-0052`, I25): `$4.12`, `$0.00`, `<$0.01`, `~`
/// before an estimate, `$?` for a cost that is unknown, `n/a` where none applies — bold
/// `role.match`, `$?` in `text.dim`.
pub(super) fn gold_glance(facts: &LedgerFacts, ui: &UiState) -> (String, Style) {
    let theme = ui.design().theme();
    let (cost, known) = glance(&facts.cost.fact, |amount| usd(*amount));
    if known {
        (
            cost,
            Style::default()
                .fg(theme.color(RoleName::RoleMatch))
                .add_modifier(Modifier::BOLD),
        )
    } else if cost == "n/a" {
        (cost, Style::default().fg(theme.color(RoleName::TextDim)))
    } else {
        (
            "$?".to_owned(),
            Style::default().fg(theme.color(RoleName::TextDim)),
        )
    }
}

/// Styled pieces of one block: text and the style it is drawn in.
pub(super) type Pieces = Vec<(String, Style)>;

/// One agent row's immersive bar and gold from the Card's current facts ([`current_facts`]): each a
/// list of styled pieces, drawn left-aligned in its block (`ADR-0052`, I24). A Card not yet read
/// draws its pending form (`♥ ?`, `$?`), never a zero.
pub(super) fn row_vitals(view: &UiView<'_>, ui: &UiState, id: &CardId) -> (Pieces, Pieces) {
    if let Some(reading) = reading_words(view, id) {
        let dim = Style::default().fg(ui.design().theme().color(RoleName::TextDim));
        return (vec![(reading, dim)], Vec::new());
    }
    let facts = current_facts(view, id);
    let gold = gold_glance(&facts, ui);
    (hp_bar(&facts, ui, 5), vec![gold])
}

/// The ledger facts the plain detail pane adds under its status lines (ADR-0051): label and
/// value pairs in `fact_compact`'s words, every foreign string inert.
pub(super) fn pane_facts(
    view: &UiView<'_>,
    words: Words,
    id: &CardId,
) -> Vec<(&'static str, String)> {
    let mut pairs = pane_facts_of(words, &current_facts(view, id));
    if let Some(reading) = reading_words(view, id) {
        pairs.insert(0, ("ledger", reading));
    }
    pairs
}

/// [`pane_facts`] over one reading's facts: every label with [`fact_compact`]'s words.
pub(super) fn pane_facts_of(words: Words, facts: &LedgerFacts) -> Vec<(&'static str, String)> {
    fact_parts_of(words, facts)
        .into_iter()
        .map(|(label, (glance, reason))| {
            (
                label,
                match reason {
                    Some(reason) => format!("{glance} ({reason})"),
                    None => glance,
                },
            )
        })
        .collect()
}

/// The twelve ledger facts of the pane in order, each as [`fact_parts`]: its glance and, for a `?`,
/// the reason. The plain pane joins the halves (`? (pending)`); the sheet shows the glance in its
/// place and the reasons once, under its Stats (`ADR-0053`, I32).
fn fact_parts_of(
    words: Words,
    facts: &LedgerFacts,
) -> Vec<(&'static str, (String, Option<String>))> {
    let age = "?";
    let compact = |fact: &Fact<u64>| fact_parts(fact, |n| count_full(*n), age);
    let tokens = |sourced: &Sourced<agentlemancer_core::ledger::Tokens>| {
        fact_parts(&sourced.fact, |t| tokens_compact(*t), age)
    };
    let star = if matches!(facts.window.fact, Fact::Assumed(_)) {
        "*"
    } else {
        ""
    };
    let left = facts.context_left();
    let context = fact_parts(
        &left,
        |l| match l {
            ContextLeft::Within { percent: p, .. } => format!("{} left{star}", percent(*p)),
            ContextLeft::Over { by } => format!("over by {}{star}", tokens_compact(*by)),
        },
        age,
    );
    let cached = facts.cached();
    let cached = fact_parts(&cached, |ratio| percent(ratio.percent()), age);
    let model = fact_parts(
        &facts.model.fact,
        |model| match &model.provider {
            Some(provider) => format!("{}/{}", inert(provider), inert(&model.model)),
            None => inert(&model.model),
        },
        age,
    );
    // The timing stats carry their compact mark only — the `~`, the `? (<reason>)` inside the value,
    // the `(busy …)` bracket — and no separate reason: the reason prose is complete `I`'s and
    // doctor's (ADR-0049).
    let marked = |value: String| (value, None);
    vec![
        ("turns", compact(&facts.turns.fact)),
        ("context", context),
        (
            "cost",
            fact_parts(&facts.cost.fact, |amount| usd(*amount), age),
        ),
        ("tool calls", compact(&facts.tool_calls.fact)),
        ("input", tokens(&facts.input)),
        ("output", tokens(&facts.output)),
        ("cached", cached),
        ("model", model),
        (
            Term::TurnTime.display(words),
            marked(time_compact(&facts.turn_time.wall)),
        ),
        (
            Term::ModelTime.display(words),
            marked(busy_compact(&facts.model_time)),
        ),
        (
            Term::ToolTime.display(words),
            marked(busy_compact(&facts.tool_time)),
        ),
        (
            Term::WaitingTime.display(words),
            marked(time_compact(&facts.waiting_time.wall)),
        ),
    ]
}

/// One Stats fact of the sheet: its label, its glance and, for a `?`, the reason (`ADR-0053`).
pub(super) struct SheetStat {
    /// The fact's label (`tool calls`, `model`, …).
    pub label: &'static str,
    /// The value, or `?` where nothing is known.
    pub value: String,
    /// Why the value is `?`, said once under the table.
    pub reason: Option<String>,
}

/// The sheet's nine Stats facts in [`pane_facts`]' order, less `turns`, `context` and `cost`, the
/// three the vitals show.
pub(super) fn sheet_stats(words: Words, facts: &LedgerFacts) -> Vec<SheetStat> {
    fact_parts_of(words, facts)
        .into_iter()
        .filter(|(label, _)| !matches!(*label, "turns" | "context" | "cost"))
        .map(|(label, (value, reason))| SheetStat {
            label,
            value,
            reason,
        })
        .collect()
}

/// The notes under the Stats: each distinct reason, in the order its fact first appears, as
/// `? <reason>`.
pub(super) fn stat_notes(stats: &[SheetStat]) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    for reason in stats.iter().filter_map(|stat| stat.reason.as_deref()) {
        let note = format!("? {reason}");
        if !notes.contains(&note) {
            notes.push(note);
        }
    }
    notes
}

/// The quality word of a fact that carries a value.
const fn quality_word(quality: Quality) -> &'static str {
    match quality {
        Quality::Exact => "exact",
        Quality::Estimated => "estimated",
        Quality::Assumed => "assumed",
        Quality::Partial => "partial",
        Quality::Unknown
        | Quality::Pending
        | Quality::Stale
        | Quality::NotApplicable
        | Quality::NotYetObserved => "",
    }
}

/// Every fact line of one reading, in order. `stale_age` is what a `Stale` fact
/// says.
fn fact_lines(
    harness: HarnessKind,
    words: Words,
    facts: &LedgerFacts,
    prices: Option<&str>,
    sep: &str,
    stale_age: &str,
) -> Vec<String> {
    let src = |source: FactSource| source_words(source, prices);
    let full = |label: &str, text: String| format!("{label}: {text}");
    // The cause of a Session-owned fact's absence is the `ownership:` line (opencode): the fact
    // itself says `unknown` and the reason's words, never `unsupported`.
    let owned = facts.ownership_miss.is_some();
    let counted = |label: &str, fact: &Fact<u64>, source: FactSource| {
        full(
            label,
            owned_full(owned, fact, |n| count_full(*n), &src(source), stale_age),
        )
    };
    let token = |label: &str,
                 sourced: &agentlemancer_core::ledger::Sourced<
        agentlemancer_core::ledger::Tokens,
    >| {
        full(
            label,
            owned_full(
                owned,
                &sourced.fact,
                |t| tokens_full(*t),
                &src(sourced.source),
                stale_age,
            ),
        )
    };
    let mut lines = vec![
        counted("turns", &facts.turns.fact, facts.turns.source),
        counted(
            "tool calls",
            &facts.tool_calls.fact,
            facts.tool_calls.source,
        ),
        token("input", &facts.input),
        token("output", &facts.output),
        token("cache read", &facts.cache_read),
        token("cache write", &facts.cache_write),
    ];
    let mut reasoning = token("reasoning", &facts.reasoning);
    if facts.reasoning.fact.value().is_some() {
        reasoning.push_str(sep);
        reasoning.push_str(match harness {
            HarnessKind::Opencode => "beside output",
            HarnessKind::ClaudeCode | HarnessKind::Omp => "within output",
        });
    }
    lines.push(reasoning);
    lines.push(cached_line(facts, sep, stale_age));
    lines.push(context_line(facts, sep, stale_age));
    match harness {
        HarnessKind::Opencode | HarnessKind::Omp => lines.push(window_line(facts, sep, stale_age)),
        HarnessKind::ClaudeCode => {
            lines.push(format!("note: {CLAUDE_WINDOW_NOTE}"));
        }
    }
    lines.push(cost_line(facts, prices, owned, sep, stale_age));
    if let Some(checkpoint) = &facts.checkpoint {
        lines.push(checkpoint_line(checkpoint, sep));
    }
    lines.push(model_line(facts, sep, stale_age));
    // The four timing stats (ADR-0049): wall, then — for model and tool time — busy, each with
    // its own quality, source and raw digits; then one note per distinct reason.
    let busy = Term::BusyTime.display(words);
    let component = |component: &TimeComponent| {
        let text = time_full(component, stale_age);
        match &component.fact {
            Fact::Unknown(reason) if owned => format!("unknown{sep}{}", reason.words()),
            _ => text,
        }
    };
    let wall_only =
        |term: Term, stat: &TimeComponent| format!("{}: {}", term.display(words), component(stat));
    let with_busy = |term: Term, wall: &TimeComponent, sum: &TimeComponent| {
        format!(
            "{}: {}{sep}{busy} {}",
            term.display(words),
            component(wall),
            component(sum)
        )
    };
    lines.push(wall_only(Term::TurnTime, &facts.turn_time.wall));
    lines.push(with_busy(
        Term::ModelTime,
        &facts.model_time.wall,
        &facts.model_time.busy,
    ));
    lines.push(with_busy(
        Term::ToolTime,
        &facts.tool_time.wall,
        &facts.tool_time.busy,
    ));
    lines.push(wall_only(Term::WaitingTime, &facts.waiting_time.wall));
    lines.extend(timing_notes(words, facts));
    lines
}

/// [`fact_full`], with an absent Session-owned fact (`owned`: the ownership miss is shown on its
/// own line) worded `unknown` plus its reason.
fn owned_full<T>(
    owned: bool,
    fact: &Fact<T>,
    value: impl Fn(&T) -> String,
    source: &str,
    stale_age: &str,
) -> String {
    match fact {
        Fact::Unknown(reason) if owned => format!("unknown · {}", reason.words()),
        _ => fact_full(fact, value, source, stale_age),
    }
}

fn window_line(facts: &LedgerFacts, sep: &str, stale_age: &str) -> String {
    let source = source_words(facts.window.source, None);
    let mut text = fact_full(&facts.window.fact, |t| tokens_full(*t), &source, stale_age);
    if matches!(facts.window.fact, Fact::Unknown(Reason::WindowUnavailable))
        && let Some(miss) = &facts.window_miss
    {
        let _ = write!(text, "{sep}{}", window_miss_words(miss));
    }
    format!("window: {text}")
}

fn cached_line(facts: &LedgerFacts, sep: &str, stale_age: &str) -> String {
    let cached = facts.cached();
    match cached.value() {
        Some(ratio) => format!(
            "cached: {}{sep}{} of {} input tokens{sep}{}",
            percent(ratio.percent()),
            count_full(ratio.part.get()),
            count_full(ratio.whole.get()),
            quality_word(cached.quality())
        ),
        None => format!(
            "cached: {}",
            fact_full(&cached, |_| String::new(), "", stale_age)
        ),
    }
}

fn context_line(facts: &LedgerFacts, sep: &str, stale_age: &str) -> String {
    let left = facts.context_left();
    let star = if matches!(facts.window.fact, Fact::Assumed(_)) {
        "*"
    } else {
        ""
    };
    match (
        &left,
        facts.context_used.fact.value(),
        facts.window.fact.value(),
    ) {
        (
            Fact::Exact(l) | Fact::Estimated(l) | Fact::Assumed(l) | Fact::Partial(l),
            used,
            window,
        ) => {
            let quality = quality_word(facts.window.fact.quality());
            match l {
                ContextLeft::Within { percent: p, .. } => {
                    let (used, window) = (
                        used.map_or_else(String::new, |t| count_full(t.get())),
                        window.map_or_else(String::new, |t| count_full(t.get())),
                    );
                    format!(
                        "context left: {}{star}{sep}{used} of {window} tokens used{sep}{quality} window",
                        percent(*p)
                    )
                }
                ContextLeft::Over { by } => format!(
                    "context left: 0%{star}{sep}over by {}{sep}{quality} window",
                    tokens_full(*by)
                ),
            }
        }
        _ => format!(
            "context left: {}",
            fact_full(&left, |_| String::new(), "", stale_age)
        ),
    }
}

fn cost_line(
    facts: &LedgerFacts,
    prices: Option<&str>,
    owned: bool,
    sep: &str,
    stale_age: &str,
) -> String {
    let source = source_words(facts.cost.source, prices);
    let mut text = owned_full(owned, &facts.cost.fact, |u| usd(*u), &source, stale_age);
    if let Some(amount) = facts.cost.fact.value() {
        let _ = write!(text, "{sep}raw {} USD", usd_raw(*amount));
    }
    format!("cost: {text}")
}

fn checkpoint_line(checkpoint: &agentlemancer_core::ledger::Checkpoint, sep: &str) -> String {
    if checkpoint.scope == CheckpointScope::Inherited {
        // A fork's `cost-state` is its ancestor's total plus its own: drawn as such, with none of
        // its times (they are not the fork's), never as the Session's own spend.
        let mut text = match &checkpoint.cost {
            Fact::Unknown(reason) => format!("unknown{sep}{}", reason.words()),
            other => other.value().map_or_else(
                || "unknown".to_owned(),
                |cost| format!("{}{sep}raw {} USD", usd(*cost), usd_raw(*cost)),
            ),
        };
        let _ = write!(
            text,
            "{sep}line {}{sep}not this Session's spend",
            checkpoint.line
        );
        return format!("inherited checkpoint: {text}");
    }
    let mut text = match checkpoint.cost.value() {
        Some(cost) => format!("{}{sep}raw {} USD", usd(*cost), usd_raw(*cost)),
        None => match &checkpoint.cost {
            Fact::Unknown(reason) => format!("unknown{sep}{}", reason.words()),
            _ => "unknown".to_owned(),
        },
    };
    let _ = write!(text, "{sep}line {}", checkpoint.line);
    for (label, time) in [
        ("model time", &checkpoint.model_time),
        ("tool time", &checkpoint.tool_time),
    ] {
        if let Some(span) = time.value() {
            let _ = write!(
                text,
                "{sep}{label} {}{sep}raw {}",
                duration(*span),
                duration_raw(*span)
            );
        }
    }
    format!("last checkpoint: {text}")
}

fn model_line(facts: &LedgerFacts, sep: &str, stale_age: &str) -> String {
    let text = match facts.model.fact.value() {
        Some(model) => format!(
            "{}{sep}{}{sep}{}{sep}provider {}",
            inert(&model.model),
            quality_word(facts.model.fact.quality()),
            source_words(facts.model.source, None),
            model
                .provider
                .as_deref()
                .map_or_else(|| "not recorded".to_owned(), inert)
        ),
        None => fact_full(&facts.model.fact, |_| String::new(), "", stale_age),
    };
    format!("model: {text}")
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use agentlemancer_core::ledger::{
        BusyTime, ModelName, OwnershipMiss, Reason, Sourced, Span, TimeComponent, TimingReason,
        Tokens, Usd, WallTime, WindowMiss,
    };
    use agentlemancer_core::lexicon::Words;

    use super::*;

    const SEP: &str = " · ";

    /// An opencode reading of a local, zero-cost Session (the cut's LOCAL, in numbers).
    fn local() -> LedgerFacts {
        let mut f = LedgerFacts::unknown(Reason::NotRecorded, FactSource::MessageRows);
        let tokens = |n: u64, source| Sourced::new(Fact::Exact(Tokens::new(n)), source);
        f.turns = Sourced::new(Fact::Exact(1), FactSource::MessageRows);
        f.tool_calls = Sourced::new(Fact::Exact(4), FactSource::ToolParts);
        f.input = tokens(34_789, FactSource::SessionRow);
        f.output = tokens(532, FactSource::SessionRow);
        f.cache_read = tokens(0, FactSource::SessionRow);
        f.cache_write = tokens(0, FactSource::SessionRow);
        f.reasoning = tokens(63, FactSource::SessionRow);
        f.context_used = tokens(7_486, FactSource::LatestRequest);
        f.window = tokens(262_144, FactSource::ModelConfig);
        f.cost = Sourced::new(
            Fact::Exact(Usd::from_native(0.0).unwrap()),
            FactSource::SessionRow,
        );
        f.model = Sourced::new(
            Fact::Exact(ModelName {
                provider: Some("local".to_owned()),
                model: "LOCAL".to_owned(),
            }),
            FactSource::LatestRequest,
        );
        f.tool_time = busy(139, 139, FactSource::ToolParts);
        f.model_time = busy(3_400, 3_435, FactSource::MessageAndPartRows);
        f.turn_time = wall(16_023, FactSource::MessageRows);
        f.waiting_time = wall(0, FactSource::PartsAndEventLog);
        f
    }

    /// A wall component that is an exact `ms`.
    fn exact(ms: u64, source: FactSource) -> TimeComponent {
        TimeComponent::new(Fact::Exact(Span::from_millis(ms)), source)
    }

    fn wall(ms: u64, source: FactSource) -> WallTime {
        WallTime {
            wall: exact(ms, source),
        }
    }

    fn busy(wall_ms: u64, busy_ms: u64, source: FactSource) -> BusyTime {
        BusyTime {
            wall: exact(wall_ms, source),
            busy: exact(busy_ms, source),
        }
    }

    fn pane_value(facts: &LedgerFacts, label: &str) -> String {
        pane_facts_of(Words::Plain, facts)
            .into_iter()
            .find(|(l, _)| *l == label)
            .map(|(_, v)| v)
            .unwrap()
    }

    #[test]
    fn the_pane_keeps_the_quality_of_the_context_left_and_the_assumed_window_mark() {
        let mut f = local();
        f.window = Sourced::new(
            Fact::Assumed(Tokens::new(1_000_000)),
            FactSource::AssumedWindow,
        );
        f.context_used = Sourced::new(Fact::Exact(Tokens::new(390_000)), FactSource::Transcript);
        assert_eq!(pane_value(&f, "context"), "61% left*");
        f.context_used = Sourced::new(
            Fact::Estimated(Tokens::new(390_000)),
            FactSource::Checkpoint,
        );
        assert_eq!(pane_value(&f, "context"), "~61% left*");
        f.context_used = Sourced::new(Fact::Partial(Tokens::new(390_000)), FactSource::Transcript);
        assert_eq!(pane_value(&f, "context"), "? (partial)");
        f.context_used = Sourced::new(Fact::Exact(Tokens::new(1_200_000)), FactSource::Transcript);
        assert_eq!(pane_value(&f, "context"), "over by 200k*");
    }

    #[test]
    fn the_pane_names_the_provider_of_a_model_that_records_one_and_mints_it_inert() {
        let mut f = local();
        assert_eq!(pane_value(&f, "model"), "local/LOCAL");
        f.model = Sourced::new(
            Fact::Exact(ModelName {
                provider: Some("pro\u{1b}[31mv".to_owned()),
                model: "same-model-id".to_owned(),
            }),
            FactSource::LatestRequest,
        );
        let shown = pane_value(&f, "model");
        assert!(shown.ends_with("/same-model-id"), "{shown:?}");
        assert!(!shown.contains('\u{1b}'), "{shown:?}");
        f.model = Sourced::new(
            Fact::Exact(ModelName {
                provider: None,
                model: "claude-opus-5-5".to_owned(),
            }),
            FactSource::Transcript,
        );
        assert_eq!(pane_value(&f, "model"), "claude-opus-5-5");
    }

    #[test]
    fn the_pane_shows_the_four_stats_in_order_with_their_marks_and_no_assistant_time() {
        let mut f = local();
        f.model_time.wall.fact = Fact::Estimated(Span::from_millis(3_400));
        f.tool_time = busy(2_500, 3_234, FactSource::ToolStamps);
        let labels: Vec<&str> = pane_facts_of(Words::Plain, &f)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let at = |label: &str| labels.iter().position(|l| *l == label).unwrap();
        assert!(
            at("turn time") < at("model time")
                && at("model time") < at("tool time")
                && at("tool time") < at("waiting time")
        );
        assert!(!labels.contains(&"assistant"), "{labels:?}");
        assert_eq!(pane_value(&f, "turn time"), "16.0 s");
        assert_eq!(pane_value(&f, "model time"), "~3.4 s (busy 3.4 s)");
        assert_eq!(pane_value(&f, "tool time"), "2.5 s (busy 3.2 s)");
        assert_eq!(pane_value(&f, "waiting time"), "0 ms");
        // The immersive words label the same four.
        let immersive: Vec<&str> = pane_facts_of(Words::Necromancer, &f)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        for word in ["in service", "pondering", "handiwork", "awaiting"] {
            assert!(immersive.contains(&word), "{word} in {immersive:?}");
        }
        // A partial or unknown stat carries its reason inside the value, never a second line.
        f.waiting_time.wall = TimeComponent {
            fact: Fact::Partial(Span::from_millis(5)),
            source: FactSource::PartsAndEventLog,
            reasons: vec![TimingReason::MissingHookHistory],
        };
        assert_eq!(pane_value(&f, "waiting time"), "? (missing hook history)");
        let stats = sheet_stats(Words::Plain, &f);
        assert!(
            stat_notes(&stats).is_empty(),
            "no timing reason on the sheet"
        );
    }

    #[test]
    fn an_opencode_block_says_what_each_fact_is_and_where_it_came_from() {
        let lines = fact_lines(
            HarnessKind::Opencode,
            Words::Plain,
            &local(),
            None,
            SEP,
            "?",
        );
        for want in [
            "turns: 1 · exact · message rows",
            "tool calls: 4 · exact · tool parts",
            "input: 34,789 tokens · exact · session row",
            "reasoning: 63 tokens · exact · session row · beside output",
            "context left: 97% · 7,486 of 262,144 tokens used · exact window",
            "window: 262,144 tokens · exact · opencode config",
            "cost: $0.00 · exact · session row · raw 0 USD",
            "model: LOCAL · exact · latest request · provider local",
            "turn time: 16.0 s · exact · message rows · raw 16023 ms",
            "model time: 3.4 s · exact · message and part rows · raw 3400 ms · busy 3.4 s · \
             exact · message and part rows · raw 3435 ms",
            "tool time: 139 ms · exact · tool parts · raw 139 ms · busy 139 ms · exact · tool \
             parts · raw 139 ms",
            "waiting time: 0 ms · exact · question parts and event log · raw 0 ms",
        ] {
            assert!(lines.iter().any(|l| l == want), "{want} in {lines:#?}");
        }
        assert!(
            !lines
                .iter()
                .any(|l| l.starts_with("note:") || l.starts_with("last checkpoint:")),
            "no Claude note and no checkpoint line for opencode: {lines:#?}"
        );
    }

    #[test]
    fn claude_keeps_its_block_and_names_its_assumed_window() {
        let mut f = local();
        f.window = Sourced::new(
            Fact::Assumed(Tokens::new(1_000_000)),
            FactSource::AssumedWindow,
        );
        let lines = fact_lines(HarnessKind::ClaudeCode, Words::Plain, &f, None, SEP, "?");
        assert!(
            lines
                .iter()
                .any(|l| l == "reasoning: 63 tokens · exact · session row · within output")
        );
        assert!(lines.iter().any(|l| l.starts_with("note: ")));
        assert!(
            lines.iter().all(|l| !l.starts_with("assistant time")),
            "`assistant time` is gone"
        );
        assert!(
            !lines.iter().any(|l| l.starts_with("window:")),
            "{lines:#?}"
        );
        let tool = lines.iter().find(|l| l.starts_with("tool time:")).unwrap();
        assert!(!tool.contains("summed per tool"), "{tool}");
    }

    #[test]
    fn a_window_miss_names_its_reason_and_an_ownership_miss_words_every_owned_fact_unknown() {
        let mut f = local();
        f.window = Sourced::new(
            Fact::Unknown(Reason::WindowUnavailable),
            FactSource::ModelCatalog,
        );
        f.window_miss = Some(WindowMiss::CatalogAbsent("/k/\u{1b}x".to_owned()));
        for owned in [
            &mut f.input,
            &mut f.output,
            &mut f.cache_read,
            &mut f.cache_write,
            &mut f.reasoning,
        ] {
            owned.fact = Fact::Unknown(Reason::UnsupportedFormat);
        }
        f.cost.fact = Fact::Unknown(Reason::UnsupportedFormat);
        f.tool_calls.fact = Fact::Unknown(Reason::UnsupportedFormat);
        f.tool_time.wall.fact = Fact::Unknown(Reason::UnsupportedFormat);
        f.tool_time.busy.fact = Fact::Unknown(Reason::UnsupportedFormat);
        f.ownership_miss = Some(OwnershipMiss::NotProved {
            unproved: 1,
            assistants: 5,
        });
        let lines = fact_lines(HarnessKind::Opencode, Words::Plain, &f, None, SEP, "?");
        for want in [
            "window: unknown · window unavailable · no catalog cache at /k/<U+001B>x",
            "context left: unknown · window unavailable",
            "input: unknown · unsupported format",
            "cost: unknown · unsupported format",
            "tool calls: unknown · unsupported format",
            "tool time: unknown · unsupported format · busy unknown · unsupported format",
            "turns: 1 · exact · message rows",
        ] {
            assert!(lines.iter().any(|l| l == want), "{want} in {lines:#?}");
        }
        // Without the ownership verdict the same absence keeps slice 1's `unsupported` words.
        f.ownership_miss = None;
        let lines = fact_lines(HarnessKind::Opencode, Words::Plain, &f, None, SEP, "?");
        assert!(
            lines
                .iter()
                .any(|l| l == "input: unsupported · unsupported format"),
            "{lines:#?}"
        );
    }

    #[test]
    fn an_inherited_checkpoint_is_drawn_as_the_ancestors_with_no_times() {
        use agentlemancer_core::ledger::Checkpoint;
        let checkpoint = |scope| Checkpoint {
            line: 77,
            cost: Fact::Exact(Usd::from_native(0.118_835_690_000_000_02).unwrap()),
            model_time: Fact::Exact(Span::from_millis(5)),
            tool_time: Fact::Exact(Span::from_millis(6)),
            scope,
        };
        let own = checkpoint_line(&checkpoint(CheckpointScope::Own), " · ");
        assert!(own.starts_with("last checkpoint: $0.12"), "{own}");
        assert!(own.contains("model time"), "{own}");
        let inherited = checkpoint_line(&checkpoint(CheckpointScope::Inherited), " · ");
        assert!(
            inherited.starts_with("inherited checkpoint: $0.12"),
            "{inherited}"
        );
        assert!(
            inherited.ends_with(" · line 77 · not this Session's spend"),
            "{inherited}"
        );
        assert!(
            inherited.contains("raw 0.11883569000000002 USD"),
            "{inherited}"
        );
        assert!(!inherited.contains("time"), "{inherited}");
    }

    /// The immersive UI in `tier`: the bar and the gold read the design's glyphs.
    fn immersive(tier: crate::theme::GlyphTier) -> UiState {
        let design = crate::theme::Design::new(
            crate::theme::load::built_in(),
            crate::theme::Glyphs::new(tier, crate::theme::PerState::Distinct),
        );
        let mut ui = UiState::with_design(design);
        ui.set_mode(ThemeMode::Immersive);
        ui
    }

    /// The bar's text over five cells in `tier`.
    fn bar(facts: &LedgerFacts, tier: crate::theme::GlyphTier) -> String {
        hp_bar(facts, &immersive(tier), 5)
            .into_iter()
            .map(|(text, _)| text)
            .collect()
    }

    /// `local()` with `used` of `window` tokens.
    fn with_context(used: u64, window: u64) -> LedgerFacts {
        let mut f = local();
        f.context_used = Sourced::new(Fact::Exact(Tokens::new(used)), FactSource::LatestRequest);
        f.window = Sourced::new(Fact::Exact(Tokens::new(window)), FactSource::ModelConfig);
        f
    }

    #[test]
    fn the_bar_fills_what_is_left_rounding_up_and_says_the_number() {
        use crate::theme::GlyphTier::{Ascii, Unicode};
        assert_eq!(bar(&local(), Unicode), "♥▰▰▰▰▰ 97%");
        assert_eq!(bar(&local(), Ascii), "[#####] 97%");
        assert_eq!(bar(&with_context(50_000, 100_000), Unicode), "♥▰▰▰▱▱ 50%");
        assert_eq!(bar(&with_context(80_000, 100_000), Unicode), "♥▰▱▱▱▱ 20%");
        assert_eq!(bar(&with_context(81_000, 100_000), Ascii), "[#....] 19%");
    }

    #[test]
    fn the_bar_rounds_to_the_nearest_cell_a_five_cell_bar_full_from_ninety() {
        use crate::theme::GlyphTier::Ascii;
        for (left, cells) in [
            (0, 0),
            (9, 0),
            (10, 1),
            (29, 1),
            (30, 2),
            (49, 2),
            (50, 3),
            (69, 3),
            (70, 4),
            (89, 4),
            (90, 5),
            (95, 5),
            (100, 5),
        ] {
            let facts = with_context(100_000 - left * 1_000, 100_000);
            let want = format!("[{}{}] {left}%", "#".repeat(cells), ".".repeat(5 - cells));
            assert_eq!(bar(&facts, Ascii), want);
        }
    }

    #[test]
    fn the_sheets_notes_say_each_distinct_non_timing_reason_once_and_no_timing_reason() {
        let mut facts = local();
        facts.model_time.wall = TimeComponent {
            fact: Fact::Unknown(Reason::NotRecorded),
            source: FactSource::TurnRecords,
            reasons: vec![TimingReason::NativeIntervalIncomplete],
        };
        facts.turn_time = WallTime {
            wall: TimeComponent::new(Fact::Pending, FactSource::TurnRecords),
        };
        facts.window = Sourced::new(Fact::Pending, FactSource::AssumedWindow);
        let stats = sheet_stats(Words::Plain, &facts);
        assert_eq!(stats.len(), 9, "the nine facts the vitals do not show");
        assert_eq!(
            stat_notes(&stats),
            Vec::<String>::new(),
            "a timing reason is complete `I`'s, not the sheet's"
        );
        let question = |label: &str| {
            stats
                .iter()
                .find(|stat| stat.label == label)
                .map(|stat| stat.value.clone())
        };
        assert!(
            question("model time")
                .unwrap()
                .starts_with("? (native interval incomplete)")
        );
        assert_eq!(question("turn time").as_deref(), Some("? (pending)"));
    }

    #[test]
    fn zero_left_over_the_window_and_below_one_percent_are_three_different_bars() {
        use crate::theme::GlyphTier::Unicode;
        assert_eq!(bar(&with_context(100_000, 100_000), Unicode), "♥▱▱▱▱▱ 0%");
        assert_eq!(bar(&with_context(110_000, 100_000), Unicode), "♥▱▱▱▱▱ over");
        assert_eq!(
            bar(&with_context(999_995, 1_000_000), Unicode),
            "♥▱▱▱▱▱ <1%"
        );
    }

    #[test]
    fn an_unknown_context_is_a_question_mark_never_an_empty_bar_or_a_zero() {
        use crate::theme::GlyphTier::{Ascii, Unicode};
        let mut facts = local();
        facts.context_used = Sourced::new(
            Fact::Unknown(Reason::NotRecorded),
            FactSource::LatestRequest,
        );
        assert_eq!(bar(&facts, Unicode), "♥ ?");
        assert_eq!(bar(&facts, Ascii), "[?]");
        assert_eq!(bar(&LedgerFacts::pending(), Unicode), "♥ ?");
        // An assumed window is starred only beside a value, never beside the `?`.
        facts.window = Sourced::new(
            Fact::Assumed(Tokens::new(1_000_000)),
            FactSource::AssumedWindow,
        );
        assert_eq!(bar(&facts, Unicode), "♥ ?");
        let mut known = with_context(390_000, 1_000_000);
        known.window = Sourced::new(
            Fact::Assumed(Tokens::new(1_000_000)),
            FactSource::AssumedWindow,
        );
        assert_eq!(bar(&known, Unicode), "♥▰▰▰▱▱ 61%*");
    }

    #[test]
    fn gold_reads_a_recorded_zero_an_estimate_and_an_unknown_apart() {
        use crate::theme::GlyphTier::Unicode;
        let ui = immersive(Unicode);
        assert_eq!(gold_glance(&local(), &ui).0, "$0.00");
        let mut facts = local();
        facts.cost = Sourced::new(
            Fact::Estimated(Usd::from_nanos(4_120_000_000)),
            FactSource::PriceTable,
        );
        assert_eq!(gold_glance(&facts, &ui).0, "~$4.12");
        facts.cost = Sourced::new(
            Fact::Partial(Usd::from_nanos(1_000_000_000)),
            FactSource::PriceTable,
        );
        assert_eq!(gold_glance(&facts, &ui).0, "$?");
        assert_eq!(gold_glance(&LedgerFacts::pending(), &ui).0, "$?");
    }
}
