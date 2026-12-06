//! The character sheet A (`ADR-0052`): the immersive mode's pane for a selected
//! agent — portrait and title block, HP and gold, Stats, Quest — as the fact lines
//! [`cockpit`](super::cockpit)'s stack lays above the actions and the Journal.
//!
//! Two sheets, one vocabulary:
//!
//! - [`full_sheet`]: the toy's `sheet_a`, from 125 columns when it, the actions and the Journal's
//!   four rows fit — the 12 × 6 portrait with the side block beside it, the HP bar and the gold on
//!   lines of their own, the Stats and Quest as labelled lines under rules;
//! - [`compact_sheet`]: the narrow `I`, the short heights and the short side A at 105–124 columns —
//!   the reduced 4 × 2 portrait inline with the title block, HP and gold on one line, the Stats and
//!   Quest as `label value` pairs packed into the lines the width has.
//!
//! Every text line is word-wrapped to the width it has and **never cut with a truncation mark**
//! (the one width policy): a word wider than a line breaks between grapheme clusters
//! onto lines of its own, so a long foreign string — a class, a branch, a model — is complete over
//! its lines. Every foreign string is minted inert at its interpolation (`ADR-0026`).
//!
//! The art is the toy's (`SCRIBE`, `KNIGHT`, `WISP`, `TOMB`, `NECRO`), as half blocks in the
//! unicode and nerdfont tiers and as a text
//! box in ascii. Its pixel colours are existing roles, blended where the toy's fixed RGB was not
//! one (Q41); the avatar never follows the state — only the eye pixels take the state's colour.

use agentlemancer_core::domain::{Card, CardState, Chamber, Crypt};
use agentlemancer_core::github::{
    GH_TTL_MILLIS, PrAnswer, PrFacts, PrInapplicable, PrState, PullRequest,
};
use agentlemancer_core::ledger::words::{fact_compact, tokens_compact};
use agentlemancer_core::ledger::{ContextLeft, Fact, LedgerFacts};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;

use super::cockpit::{
    DetailLine, blank, fg, kv, lines_spans, stale_age, uncommitted_spans, wrap_fact,
};
use super::ledger::{
    SheetStat, current_facts, gold_glance, hp_bar, level_glance, reading_words, sheet_stats,
    stat_notes,
};
use super::{agent_glyph, agent_glyph_style, card_badges, chamber_glyph, inert, reason_word};
use crate::cells::{cell_spans, worktree_cells};
use crate::state::UiState;
use crate::theme::decoration::Avatar;
use crate::theme::{GlyphTier, RoleName, Structure, Theme, state_label_in};
use crate::view::{UiView, chamber_of_card, crypt_title, worktree_name};

/// One shipped avatar's art: 12 rows of 12 pixels, the toy's; `.` is transparent.
type Art = [&'static str; 12];

/// `scribe`: the toy's `SCRIBE`.
const SCRIBE: Art = [
    "....hhhh....",
    "...hHHHHh...",
    "..hHHHHHHh..",
    "..hHkkkkHh..",
    "..hkekkekh..",
    "..hkkkkkkh..",
    "...hkkkkh...",
    "..rhhhhhhr..",
    ".rHHhHHhHHr.",
    ".rHHhHHhHHr.",
    "rHHHhHHhHHHr",
    "rrrrrrrrrrrr",
];

/// `bone-artificer`: the toy's `KNIGHT`.
const BONE_ARTIFICER: Art = [
    "....bbbb....",
    "...bBBBBb...",
    "..bBBBBBBb..",
    "..bkkbbkkb..",
    "..bkebbekb..",
    "..bBBkkBBb..",
    "...bBkkBb...",
    "....bbbb....",
    "..rrbbbbrr..",
    ".rHrbBBbrHr.",
    ".rHrbbbbrHr.",
    ".rrrrrrrrrr.",
];

/// `wisp`: the toy's `WISP`.
const WISP: Art = [
    "....gggg....",
    "..gggggggg..",
    ".gggggggggg.",
    ".ggkkggkkgg.",
    ".ggkeggkegg.",
    ".gggggggggg.",
    ".gggkkkkggg.",
    ".gggggggggg.",
    ".gggrrrrggg.",
    ".gggggggggg.",
    ".gg.gggg.gg.",
    ".g...gg...g.",
];

/// `tomb`: the toy's `TOMB`.
const TOMB: Art = [
    "............",
    "....BBBB....",
    "...BbbbbB...",
    "..BbbbbbbB..",
    "..BbbBBbbB..",
    "..BbBBBBbB..",
    "..BbbBBbbB..",
    "..BbbBBbbB..",
    "..BbbbbbbB..",
    "..BbbbbbbB..",
    ".vBBBBBBBBv.",
    "vvvvvvvvvvvv",
];

/// `necromancer`: the toy's `NECRO`.
pub(super) const NECROMANCER: Art = [
    "....hhhh..c.",
    "...hHHHHh.b.",
    "..hHHHHHHhb.",
    "..hHkkkkHhb.",
    "..hkekkekhb.",
    "..hkkkkkkhb.",
    "...hkkkkh.b.",
    "..rhhhhhhrb.",
    ".rHHhHHhHHb.",
    ".rHHhHHhHHb.",
    "rHHHhHHhHHbr",
    "rrrrrrrrrrbr",
];

/// The art of `avatar`.
const fn art(avatar: Avatar) -> &'static Art {
    match avatar {
        Avatar::Scribe => &SCRIBE,
        Avatar::BoneArtificer => &BONE_ARTIFICER,
        Avatar::Wisp => &WISP,
        Avatar::Tomb => &TOMB,
        Avatar::Necromancer => &NECROMANCER,
    }
}

/// The ascii tier's 4 × 2 mini of `avatar`.
const fn mini(avatar: Avatar) -> [&'static str; 2] {
    match avatar {
        Avatar::Scribe => ["(oo)", "/==\\"],
        Avatar::BoneArtificer => ["[xx]", "/##\\"],
        Avatar::Wisp => ["(..)", "~~~~"],
        Avatar::Tomb => [".--.", "|++|"],
        Avatar::Necromancer => ["(oo)", "/||*"],
    }
}

/// The cells a full portrait takes, and the cells the full sheet's side block is indented by: one
/// blank, the portrait, two blanks.
const FULL_INDENT: u16 = 15;

/// The cells the compact sheet's side block is indented by: one blank, the reduced portrait, one
/// blank.
const COMPACT_INDENT: u16 = 6;

/// The compact sheet's label column (`Stats`, `Quest` and a blank): where the first line's pairs
/// start.
const LABEL_COLUMN: u16 = 6;

/// The indent of a packed block's continuation lines, and of the vitals line.
const CONTINUATION: u16 = 2;

/// The colour of art pixel `pixel` for a Card in `state`, `None` for a
/// transparent pixel.
pub(super) fn pixel_colour(theme: &Theme, pixel: u8, state: CardState) -> Option<Color> {
    let role = |name: RoleName| theme.rgb(name);
    let base = role(RoleName::SurfaceBase);
    Some(match pixel {
        b'h' => role(RoleName::TextDim).blend(base, 0.62).color(),
        b'H' => role(RoleName::TextSecondary).blend(base, 0.45).color(),
        b'k' => role(RoleName::TextInverse).color(),
        b'e' => theme.state_color(state),
        b'b' => role(RoleName::TextPrimary).color(),
        b'B' => role(RoleName::TextSecondary).color(),
        b'g' => role(RoleName::TextPrimary)
            .blend(role(RoleName::RoleFacet), 0.15)
            .color(),
        b'r' => role(RoleName::RoleFacet).color(),
        b'v' => role(RoleName::StateIdle).color(),
        b'c' => role(RoleName::RoleMatch).color(),
        _ => return None,
    })
}

/// One portrait cell from its upper and lower pixel: both transparent leaves the cell blank; one
/// is a half block in its colour; two of one colour a full block; two colours an upper half block
/// over the lower colour's background.
pub(super) fn half_block(top: Option<Color>, bottom: Option<Color>) -> Span<'static> {
    match (top, bottom) {
        (None, None) => Span::raw(" "),
        (Some(top), None) => Span::styled("\u{2580}", Style::default().fg(top)),
        (None, Some(bottom)) => Span::styled("\u{2584}", Style::default().fg(bottom)),
        (Some(top), Some(bottom)) if top == bottom => {
            Span::styled("\u{2588}", Style::default().fg(top))
        }
        (Some(top), Some(bottom)) => Span::styled("\u{2580}", Style::default().fg(top).bg(bottom)),
    }
}

/// The avatar `ui` has configured for `card`'s harness.
fn avatar_of(ui: &UiState, card: &Card) -> Avatar {
    ui.decorations().get(card.id.harness).avatar
}

/// The full portrait: 6 lines of 12 cells — half blocks in the unicode and nerdfont tiers, the
/// avatar's text box in ascii (`text.dim`).
fn portrait(ui: &UiState, card: &Card) -> Vec<Vec<Span<'static>>> {
    let theme = ui.design().theme();
    let avatar = avatar_of(ui, card);
    if ui.design().glyphs().tier() == GlyphTier::Ascii {
        let dim = fg(theme, RoleName::TextDim);
        let [top, bottom] = mini(avatar);
        return [
            "+----------+".to_owned(),
            "|          |".to_owned(),
            format!("|   {top}   |"),
            format!("|   {bottom}   |"),
            "|          |".to_owned(),
            "+----------+".to_owned(),
        ]
        .into_iter()
        .map(|line| vec![Span::styled(line, dim)])
        .collect();
    }
    let art = art(avatar);
    (0..6)
        .map(|line| {
            let (top, bottom) = (art[2 * line].as_bytes(), art[2 * line + 1].as_bytes());
            top.iter()
                .zip(bottom)
                .map(|(upper, lower)| {
                    half_block(
                        pixel_colour(theme, *upper, card.state),
                        pixel_colour(theme, *lower, card.state),
                    )
                })
                .collect()
        })
        .collect()
}

/// The reduced portrait: 2 lines of 4 cells, sampling every third pixel of the art (rows and
/// columns 1, 4, 7, 10); in ascii the avatar's mini.
fn reduced_portrait(ui: &UiState, card: &Card) -> Vec<Vec<Span<'static>>> {
    let theme = ui.design().theme();
    let avatar = avatar_of(ui, card);
    if ui.design().glyphs().tier() == GlyphTier::Ascii {
        let dim = fg(theme, RoleName::TextDim);
        return mini(avatar)
            .into_iter()
            .map(|line| vec![Span::styled(line.to_owned(), dim)])
            .collect();
    }
    let art = art(avatar);
    let sample = |row: usize, column: usize| {
        let pixel = art[1 + 3 * row].as_bytes()[1 + 3 * column];
        pixel_colour(theme, pixel, card.state)
    };
    (0..2)
        .map(|line| {
            (0..4)
                .map(|column| half_block(sample(2 * line, column), sample(2 * line + 1, column)))
                .collect()
        })
        .collect()
}

/// The cells `spans` take.
fn cells_of(spans: &[Span<'static>]) -> u16 {
    spans
        .iter()
        .map(|span| super::display_cells(&span.content))
        .fold(0, u16::saturating_add)
}

/// `spans` as one line indented by `indent` blanks.
fn indented(indent: u16, spans: Vec<Span<'static>>) -> DetailLine {
    let mut line = Vec::with_capacity(spans.len() + 1);
    if indent > 0 {
        line.push(Span::raw(" ".repeat(usize::from(indent))));
    }
    line.extend(spans);
    DetailLine::styled(line)
}

/// A rule line: `── <label> ` and the tier's divider to `width` cells, the label bold. It is a
/// spacer in the overflow's count, never a fact.
pub(super) fn rule_line(ui: &UiState, label: &str, width: u16) -> DetailLine {
    let theme = ui.design().theme();
    let divider = ui.design().glyphs().structure(Structure::Divider);
    let lead = format!("{divider}{divider} ");
    let used = super::display_cells(&lead) + super::display_cells(label) + 1;
    let fill = divider.repeat(usize::from(width.saturating_sub(used)));
    DetailLine::styled(vec![
        Span::styled(lead, fg(theme, RoleName::SurfaceRule)),
        Span::styled(
            label.to_owned(),
            fg(theme, RoleName::TextSecondary).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" {fill}"), fg(theme, RoleName::SurfaceRule)),
    ])
    .spacer()
}

/// The words `facts`'s context left reads in: `<left> of <window> tokens left` (`· window
/// assumed`), `over by <tokens>`, or the compact absence `? (<reason>)`.
fn left_words(facts: &LedgerFacts, sep: &str) -> String {
    let left = facts.context_left();
    let window = facts.window.fact.value().copied();
    let assumed = matches!(facts.window.fact, Fact::Assumed(_));
    let mut words = fact_compact(
        &left,
        |left| match (left, window) {
            (ContextLeft::Within { left, .. }, Some(window)) => format!(
                "{} of {} tokens left",
                tokens_compact(*left),
                tokens_compact(window)
            ),
            (ContextLeft::Within { left, .. }, None) => {
                format!("{} tokens left", tokens_compact(*left))
            }
            (ContextLeft::Over { by }, _) => format!("over by {}", tokens_compact(*by)),
        },
        "?",
    );
    if assumed && left.value().is_some() {
        words.push_str(sep);
        words.push_str("window assumed");
    }
    words
}

/// What the gold line adds after the amount: `estimated` for an estimate, the reason in brackets
/// for a cost that is not known, nothing otherwise.
fn gold_note(facts: &LedgerFacts) -> Option<String> {
    match &facts.cost.fact {
        Fact::Estimated(_) => Some("estimated".to_owned()),
        Fact::Unknown(reason) => Some(format!("({})", reason.words())),
        Fact::Partial(_) => Some("(partial)".to_owned()),
        Fact::Pending => Some("(pending)".to_owned()),
        Fact::Stale => Some("(stale)".to_owned()),
        Fact::NotYetObserved => Some("(not yet observed)".to_owned()),
        Fact::Exact(_) | Fact::Assumed(_) | Fact::NotApplicable => None,
    }
}

/// The side block's class line: `<harness> · <class>`, the harness the full name (`claude-code`)
/// on the full sheet and the short one (`cc`) on the compact, the class minted inert.
fn class_line(ui: &UiState, card: &Card, full: bool) -> Vec<Span<'static>> {
    let theme = ui.design().theme();
    let harness = if full {
        card.id.harness.display_name()
    } else {
        crate::theme::harness_symbol(card.id.harness)
    };
    let class = &ui.decorations().get(card.id.harness).class;
    vec![
        Span::styled(harness, fg(theme, RoleName::TextPrimary)),
        Span::styled(
            ui.design().glyphs().separator(),
            fg(theme, RoleName::TextDim),
        ),
        Span::styled(inert(class), fg(theme, RoleName::TextSecondary)),
    ]
}

/// The side block's state line: the row's glyph (`!` for a Waiting agent) in the state's colour,
/// the state word, the reason when it says more, and how long ago the state began.
fn state_line(view: &UiView<'_>, ui: &UiState, card: &Card) -> Vec<Span<'static>> {
    let theme = ui.design().theme();
    let words = ui.words();
    let sep = ui.design().glyphs().separator();
    let state_style = Style::default().fg(theme.state_color(card.state));
    let word = state_label_in(card.state, words);
    let mut spans = vec![
        Span::styled(
            agent_glyph(ui, card.state).to_owned(),
            agent_glyph_style(ui, card.state),
        ),
        Span::styled(format!(" {word}"), state_style),
    ];
    let reason = reason_word(card, words);
    if reason != word {
        spans.push(Span::styled(
            format!("{sep}{reason}"),
            fg(theme, RoleName::TextSecondary),
        ));
    }
    let since = view.since.since(&card.id).map_or_else(
        || "not seen changing yet".to_owned(),
        |at| super::age_words(view.now, at),
    );
    spans.push(Span::styled(
        format!("{sep}{since}"),
        fg(theme, RoleName::TextDim),
    ));
    spans
}

/// The side block's badge words, joined by the separator; `None` when the Card wears none.
fn badge_line(ui: &UiState, card: &Card) -> Option<Vec<Span<'static>>> {
    let theme = ui.design().theme();
    let badges: Vec<String> = card_badges(
        &card.lineage,
        card.shadowrealm,
        card.detached,
        card.contested.as_ref(),
        ui.words(),
    )
    .into_iter()
    .map(|(_, word)| word)
    .collect();
    (!badges.is_empty()).then(|| {
        vec![Span::styled(
            badges.join(ui.design().glyphs().separator()),
            fg(theme, RoleName::TextSecondary),
        )]
    })
}

/// The portrait beside the side block: `portrait`'s lines in the first rows of a left column
/// `indent` cells wide (one blank, the art, blanks), the side lines — each word-wrapped to what is
/// left of `width` — beside them, any further side line keeping the indent.
fn beside_portrait(
    portrait: &[Vec<Span<'static>>],
    indent: u16,
    side: Vec<Vec<Span<'static>>>,
    width: u16,
) -> Vec<DetailLine> {
    let room = width.saturating_sub(indent);
    let wrapped: Vec<DetailLine> = side
        .into_iter()
        .flat_map(|line| wrap_fact(line, room))
        .collect();
    let rows = wrapped.len().max(portrait.len());
    (0..rows)
        .map(|row| {
            let mut spans: Vec<Span<'static>> = Vec::new();
            match portrait.get(row) {
                Some(art) => {
                    spans.push(Span::raw(" "));
                    spans.extend(art.iter().cloned());
                    let used = 1 + cells_of(art);
                    spans.push(Span::raw(
                        " ".repeat(usize::from(indent.saturating_sub(used))),
                    ));
                }
                None => spans.push(Span::raw(" ".repeat(usize::from(indent)))),
            }
            if let Some(line) = wrapped.get(row) {
                spans.extend(line.spans().iter().cloned());
            }
            DetailLine::styled(spans)
        })
        .collect()
}

/// The side block of a sheet: class, state, badges (only when worn) and the level.
fn side_block(
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
    facts: &LedgerFacts,
    full: bool,
) -> Vec<Vec<Span<'static>>> {
    let mut side = vec![class_line(ui, card, full), state_line(view, ui, card)];
    side.extend(badge_line(ui, card));
    if full {
        let (level, style) = level_glance(facts, ui);
        side.push(vec![Span::styled(level, style)]);
    }
    side
}

/// Packs `units` — each one unbreakable `label value` pair — into lines joined by the tier's
/// separator: the first line starts with `lead`, the block's word, and a blank
/// (`LABEL_COLUMN` cells), every continuation line with a two-cell indent, each line at most
/// `width` cells. A unit wider than a whole line is word-wrapped (and, for a word wider still,
/// broken between grapheme clusters) onto lines of its own, against the cells left after the
/// prefix its first line carries, so no word is cut by the line's edge. `pr` names the unit that
/// spells the worktree's pull-request facts: every line it lands on is marked
/// ([`DetailLine::shows_pr`]).
fn pack(
    ui: &UiState,
    lead: Option<&Span<'static>>,
    units: Vec<Vec<Span<'static>>>,
    width: u16,
    pr: Option<usize>,
) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let sep = ui.design().glyphs().separator();
    let sep_cells = super::display_cells(sep);
    let first_prefix = if lead.is_some() {
        LABEL_COLUMN
    } else {
        CONTINUATION
    };
    let room = width.saturating_sub(CONTINUATION);
    let prefix = |first: bool| -> (Vec<Span<'static>>, u16) {
        if first {
            let mut spans: Vec<Span<'static>> = lead.into_iter().cloned().collect();
            let label = cells_of(&spans);
            spans.push(Span::raw(
                " ".repeat(usize::from(first_prefix.saturating_sub(label))),
            ));
            (spans, first_prefix)
        } else {
            (
                vec![Span::raw(" ".repeat(usize::from(CONTINUATION)))],
                CONTINUATION,
            )
        }
    };
    // Each finished line with whether it spells the pull request.
    let mut lines: Vec<(Vec<Span<'static>>, bool)> = Vec::new();
    let (mut line, mut used) = prefix(true);
    let mut marked = false;
    let mut any = false;
    for (at, unit) in units.into_iter().enumerate() {
        let is_pr = pr == Some(at);
        let cells = cells_of(&unit);
        if cells > room {
            // A unit wider than a whole line: its words, wrapped; it starts on a line of its own.
            if any {
                lines.push((std::mem::take(&mut line), marked));
                marked = false;
                (line, used) = prefix(lines.is_empty());
            }
            let wrapped = wrap_fact(unit, width.saturating_sub(used));
            let count = wrapped.len();
            for (piece_at, piece) in wrapped.into_iter().enumerate() {
                line.extend(piece.spans().iter().cloned());
                used = used.saturating_add(cells_of(piece.spans()));
                marked |= is_pr;
                if piece_at + 1 < count {
                    lines.push((std::mem::take(&mut line), marked));
                    marked = false;
                    (line, used) = prefix(false);
                }
            }
            any = true;
            continue;
        }
        let need = used
            .saturating_add(if any { sep_cells } else { 0 })
            .saturating_add(cells);
        if need > width {
            lines.push((std::mem::take(&mut line), marked));
            marked = false;
            (line, used) = prefix(false);
            any = false;
        }
        if any {
            line.push(Span::styled(sep.to_owned(), fg(theme, RoleName::TextDim)));
            used = used.saturating_add(sep_cells);
        }
        used = used.saturating_add(cells);
        line.extend(unit);
        marked |= is_pr;
        any = true;
    }
    if any || lines.is_empty() {
        lines.push((line, marked));
    }
    lines
        .into_iter()
        .map(|(spans, marked)| {
            let line = DetailLine::styled(spans);
            if marked { line.with_pr() } else { line }
        })
        .collect()
}

/// One `label value` pair as a unit: the label dim, the value in `value`'s own style.
fn pair(theme: &Theme, label: &str, value: Vec<Span<'static>>) -> Vec<Span<'static>> {
    let mut spans = vec![Span::styled(
        format!("{label} "),
        fg(theme, RoleName::TextDim),
    )];
    spans.extend(value);
    spans
}

/// The text of `spans`, concatenated.
fn spans_text(spans: &[Span<'_>]) -> String {
    spans.iter().map(|span| span.content.as_ref()).collect()
}

/// The style of a Stats value: `text.dim` for a `?`, `text.primary` for a value.
fn stat_style(theme: &Theme, stat: &SheetStat) -> Style {
    fg(
        theme,
        if stat.reason.is_some() {
            RoleName::TextDim
        } else {
            RoleName::TextPrimary
        },
    )
}

/// The cells a Stats row is indented by.
const STATS_INDENT: u16 = 2;

/// The blanks between a Stats label and its value.
const STATS_LABEL_GAP: u16 = 2;

/// The blanks between the Stats table's two columns.
const STATS_GAP: u16 = 4;

/// The cells of the widest Stats label (`tool calls`, `model time`): both label columns.
const STATS_LABEL_CELLS: u16 = 12;

/// The width from which the compact Stats is a two-column table (`ADR-0053`, I32).
const STATS_TABLE_MIN: u16 = 80;

/// The least cells a one-per-line Stats value column holds before each pair becomes one wrapped
/// `label value` unit.
const STATS_VALUE_MIN: u16 = 8;

/// How many of the nine Stats the table's left column holds: the counts, the tokens and the model;
/// the four times are the right column's.
const STATS_LEFT: usize = 5;

/// `blanks` blank cells as a span.
fn blanks(cells: u16) -> Span<'static> {
    Span::raw(" ".repeat(usize::from(cells)))
}

/// A Stats value wrapped inside a column of `width` cells (by words, a word wider than the column
/// broken between graphemes): its lines' spans, at least one.
fn stat_value_lines(theme: &Theme, stat: &SheetStat, width: u16) -> Vec<Vec<Span<'static>>> {
    let lines: Vec<Vec<Span<'static>>> = wrap_fact(
        vec![Span::styled(stat.value.clone(), stat_style(theme, stat))],
        width,
    )
    .into_iter()
    .map(|line| line.spans().to_vec())
    .collect();
    if lines.is_empty() {
        vec![Vec::new()]
    } else {
        lines
    }
}

/// The compact Stats as a two-column table of label/value pairs (`ADR-0053`, I32), at every value
/// width: the first [`STATS_LEFT`] pairs left, the rest right, pair `i` of each column on the same
/// row group. Labels pad to [`STATS_LABEL_CELLS`], values wrap inside a column bounded by the
/// width — each at least the smaller of its natural width and half the room — so a long value
/// wraps instead of taking the other column's place; its continuation lines hold the value only.
fn stats_table(theme: &Theme, stats: &[SheetStat], width: u16) -> Vec<DetailLine> {
    let dim = fg(theme, RoleName::TextDim);
    let (left, right) = stats.split_at(STATS_LEFT.min(stats.len()));
    let natural = |column: &[SheetStat]| {
        column
            .iter()
            .map(|stat| super::display_cells(&stat.value))
            .max()
            .unwrap_or(0)
    };
    let (left_natural, right_natural) = (natural(left), natural(right));
    let room = width
        .saturating_sub(STATS_INDENT + 2 * STATS_LABEL_CELLS + 2 * STATS_LABEL_GAP + STATS_GAP);
    let left_half = room.div_ceil(2);
    let right_half = room - left_half;
    let (left_width, right_width) = if left_natural.saturating_add(right_natural) <= room {
        (left_natural, right_natural)
    } else if left_natural <= left_half {
        (left_natural, room - left_natural)
    } else if right_natural <= right_half {
        (room - right_natural, right_natural)
    } else {
        (left_half, right_half)
    };
    let mut lines = Vec::new();
    for (at, stat) in left.iter().enumerate() {
        let left_lines = stat_value_lines(theme, stat, left_width);
        let pair = right.get(at);
        let right_lines = pair.map(|stat| stat_value_lines(theme, stat, right_width));
        let rows = left_lines
            .len()
            .max(right_lines.as_ref().map_or(0, Vec::len));
        for row in 0..rows {
            let mut spans = vec![blanks(STATS_INDENT)];
            spans.push(if row == 0 {
                Span::styled(
                    format!("{:<1$}", stat.label, usize::from(STATS_LABEL_CELLS)),
                    dim,
                )
            } else {
                blanks(STATS_LABEL_CELLS)
            });
            spans.push(blanks(STATS_LABEL_GAP));
            let value = left_lines.get(row).cloned().unwrap_or_default();
            let used = cells_of(&value);
            spans.extend(value);
            if let (Some(pair), Some(right_lines)) = (pair, &right_lines)
                && let Some(value) = right_lines.get(row)
            {
                spans.push(blanks(left_width.saturating_sub(used) + STATS_GAP));
                spans.push(if row == 0 {
                    Span::styled(
                        format!("{:<1$}", pair.label, usize::from(STATS_LABEL_CELLS)),
                        dim,
                    )
                } else {
                    blanks(STATS_LABEL_CELLS)
                });
                spans.push(blanks(STATS_LABEL_GAP));
                spans.extend(value.iter().cloned());
            }
            lines.push(DetailLine::styled(spans));
        }
    }
    lines
}

/// The compact Stats one pair per line (`ADR-0053`, I32), below [`STATS_TABLE_MIN`]: labels padded
/// to the widest, values aligned after them and wrapped by words at that column; when the value
/// column would hold fewer than [`STATS_VALUE_MIN`] cells each pair is one `label value` unit
/// wrapped to the width, its continuation lines indented 4.
fn stats_lines(theme: &Theme, stats: &[SheetStat], width: u16) -> Vec<DetailLine> {
    let dim = fg(theme, RoleName::TextDim);
    let label_cells = stats
        .iter()
        .map(|stat| super::display_cells(stat.label))
        .max()
        .unwrap_or(0);
    let room = width.saturating_sub(STATS_INDENT + label_cells + STATS_LABEL_GAP);
    let mut lines = Vec::new();
    for stat in stats {
        if room >= STATS_VALUE_MIN {
            for (row, value) in stat_value_lines(theme, stat, room).into_iter().enumerate() {
                let mut spans = vec![blanks(STATS_INDENT)];
                spans.push(if row == 0 {
                    Span::styled(format!("{:<1$}", stat.label, usize::from(label_cells)), dim)
                } else {
                    blanks(label_cells)
                });
                spans.push(blanks(STATS_LABEL_GAP));
                spans.extend(value);
                lines.push(DetailLine::styled(spans));
            }
        } else {
            let unit = vec![
                Span::styled(stat.label.to_owned(), dim),
                Span::raw(" "),
                Span::styled(stat.value.clone(), stat_style(theme, stat)),
            ];
            for (row, line) in wrap_fact(unit, width.saturating_sub(4))
                .into_iter()
                .enumerate()
            {
                let mut spans = vec![blanks(if row == 0 { STATS_INDENT } else { 4 })];
                spans.extend(line.spans().iter().cloned());
                lines.push(DetailLine::styled(spans));
            }
        }
    }
    lines
}

/// The notes under the Stats, one line per distinct reason (`ADR-0053`): `text.dim`, indented 2,
/// wrapped by words, continuation lines indented 4.
fn note_lines(theme: &Theme, notes: &[String], width: u16) -> Vec<DetailLine> {
    let dim = fg(theme, RoleName::TextDim);
    let mut lines = Vec::new();
    for note in notes {
        for (row, line) in wrap_fact(
            vec![Span::styled(note.clone(), dim)],
            width.saturating_sub(4),
        )
        .into_iter()
        .enumerate()
        {
            let mut spans = vec![blanks(if row == 0 { STATS_INDENT } else { 4 })];
            spans.extend(line.spans().iter().cloned());
            lines.push(DetailLine::styled(spans));
        }
    }
    lines
}

/// The project the Card is listed under: its worktree's, else the project holding it unplaced.
fn project_of<'a>(view: &UiView<'a>, card: &Card) -> Option<&'a Crypt> {
    chamber_of_card(view.derived, &card.id)
        .map(|(crypt, _)| crypt)
        .or_else(|| {
            view.derived
                .crypts
                .iter()
                .find(|crypt| crypt.cards.contains(&card.id))
        })
}

/// The Quest's pull-request words (Q43): `GitHub disabled`, `unknown` (with its reason),
/// `No pull request`, `#<n> open`/`closed` (`· draft`), `#<n> · Pull request merged`, each known
/// answer followed by ` · stale <age>` when older than twice the `gh` refresh.
fn pr_words(view: &UiView<'_>, ui: &UiState, crypt: &Crypt, chamber: &Chamber) -> String {
    let glyphs = ui.design().glyphs();
    let (sep, dash) = (glyphs.separator(), glyphs.dash());
    let answer = view.cockpit.github().answer(&crypt.id, chamber);
    let words = match &answer {
        PrAnswer::Off => "GitHub disabled".to_owned(),
        PrAnswer::NotAsked => "unknown".to_owned(),
        PrAnswer::Unknown(reason) => format!("unknown{dash}{}", reason.words()),
        PrAnswer::NotApplicable(why) => match why {
            PrInapplicable::Detached => "no branch (detached HEAD)",
            PrInapplicable::BareRepository => "bare repository: no branch",
            PrInapplicable::PlainFolder => "no git facts: plain folder",
        }
        .to_owned(),
        PrAnswer::Known {
            value: PrFacts::NoPullRequest,
            ..
        } => "No pull request".to_owned(),
        PrAnswer::Known {
            value: PrFacts::PullRequest(pr),
            ..
        } => pull_request_words(pr, sep),
    };
    match &answer {
        PrAnswer::Known { learned, .. } => {
            let stale = stale_age(glyphs, view.now, *learned, GH_TTL_MILLIS)
                .map(|age| format!("{sep}stale{}", age.trim_start_matches(sep)))
                .unwrap_or_default();
            format!("{words}{stale}")
        }
        PrAnswer::Off | PrAnswer::NotAsked | PrAnswer::Unknown(_) | PrAnswer::NotApplicable(_) => {
            words
        }
    }
}

/// A known pull request's Quest words.
fn pull_request_words(pr: &PullRequest, sep: &str) -> String {
    let number = pr.number.get();
    match pr.state {
        PrState::Merged { .. } => format!("#{number}{sep}Pull request merged"),
        PrState::Open | PrState::Closed => {
            let state = if matches!(pr.state, PrState::Open) {
                "open"
            } else {
                "closed"
            };
            let draft = if pr.draft {
                format!("{sep}draft")
            } else {
                String::new()
            };
            format!("#{number} {state}{draft}")
        }
    }
}

/// The compact sheet's vitals line as a unit list: `Lv <g>`, `HP <bar>`, `GOLD <amount>`.
fn vital_units(
    ui: &UiState,
    facts: &LedgerFacts,
    reading: Option<String>,
) -> Vec<Vec<Span<'static>>> {
    let theme = ui.design().theme();
    if let Some(reading) = reading {
        // A first read under way (I29): one unit of words where the HP and the gold would be.
        return vec![vec![Span::styled(reading, fg(theme, RoleName::TextDim))]];
    }
    let (level, level_style) = level_glance(facts, ui);
    let mut hp = vec![Span::styled("HP ".to_owned(), fg(theme, RoleName::TextDim))];
    hp.extend(
        hp_bar(facts, ui, 5)
            .into_iter()
            .map(|(text, style)| Span::styled(text, style)),
    );
    let (gold, gold_style) = gold_glance(facts, ui);
    vec![
        vec![Span::styled(level, level_style)],
        hp,
        vec![
            Span::styled("GOLD ".to_owned(), fg(theme, RoleName::TextDim)),
            Span::styled(gold, gold_style),
        ],
    ]
}

/// How large a portrait the compact sheet draws beside its title block (`ADR-0053`, I33).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Portrait {
    /// The full 12 × 6 portrait: the narrow `I` from 80 columns.
    Full,
    /// The 4 × 2 one: the narrow `I` below 80 columns and the pane's compact forms.
    Reduced,
}

/// The compact sheet for `card` in `width` cells: the `size` portrait beside the
/// title block, `Lv · HP · GOLD` on one line where the width holds it, the Stats as a table (a
/// label/value pair per row below [`STATS_TABLE_MIN`] cells) with its notes, and the Quest pairs,
/// each block led by its word, blank lines between the blocks.
pub(super) fn compact_sheet(
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
    width: u16,
    size: Portrait,
) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    let facts = current_facts(view, &card.id);
    let (art, indent) = match size {
        Portrait::Full => (portrait(ui, card), FULL_INDENT),
        Portrait::Reduced => (reduced_portrait(ui, card), COMPACT_INDENT),
    };
    let mut lines = beside_portrait(
        &art,
        indent,
        side_block(view, ui, card, &facts, false),
        width,
    );
    // The level rides with the vitals line here, not the side block.
    lines.push(blank());
    lines.extend(pack(
        ui,
        None,
        vital_units(ui, &facts, reading_words(view, &card.id)),
        width,
        None,
    ));
    lines.push(blank());
    let bold = fg(theme, RoleName::TextSecondary).add_modifier(Modifier::BOLD);
    lines.push(DetailLine::styled(vec![Span::styled(
        "Stats".to_owned(),
        bold,
    )]));
    let stats = sheet_stats(ui.words(), &facts);
    lines.extend(if width >= STATS_TABLE_MIN {
        stats_table(theme, &stats, width)
    } else {
        stats_lines(theme, &stats, width)
    });
    lines.extend(note_lines(theme, &stat_notes(&stats), width));
    lines.push(blank());
    let (quest, pr_at) = quest_units(view, ui, card);
    lines.extend(pack(
        ui,
        Some(&Span::styled("Quest".to_owned(), bold)),
        quest,
        width,
        pr_at,
    ));
    lines
}

/// The compact Quest's pairs: the project, the worktree, its branch (when named), its git facts and
/// its pull request (when a worktree is drawn).
fn quest_units(
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
) -> (Vec<Vec<Span<'static>>>, Option<usize>) {
    let design = ui.design();
    let theme = design.theme();
    let primary = |text: String| vec![Span::styled(text, fg(theme, RoleName::TextPrimary))];
    let mut units = Vec::new();
    if let Some(crypt) = project_of(view, card) {
        units.push(pair(theme, "project", primary(crypt_title(crypt))));
    }
    let Some((crypt, chamber)) = chamber_of_card(view.derived, &card.id) else {
        units.push(pair(
            theme,
            "worktree",
            vec![Span::styled(
                "none drawn this tick",
                fg(theme, RoleName::TextDim),
            )],
        ));
        return (units, None);
    };
    units.push(pair(
        theme,
        "worktree",
        vec![Span::styled(
            format!(
                "{} {}",
                chamber_glyph(design.glyphs(), chamber),
                worktree_name(crypt, chamber)
            ),
            fg(theme, RoleName::TextSecondary),
        )],
    ));
    if let Some(branch) = &chamber.branch {
        units.push(pair(theme, "branch", primary(inert(branch.as_str()))));
    }
    let mut git = lines_spans(view, crypt, design, chamber);
    let lines_text = spans_text(&git);
    let uncommitted = uncommitted_spans(view, ui, chamber);
    if spans_text(&uncommitted) != lines_text {
        git.push(Span::styled(
            design.glyphs().separator(),
            fg(theme, RoleName::TextDim),
        ));
        git.extend(uncommitted);
    }
    let git_text = spans_text(&git);
    units.push(pair(theme, "git", git));
    // A Quest value never repeats a sentence the Quest has already said (`ADR-0053`).
    let pr = pr_words(view, ui, crypt, chamber);
    if pr == git_text {
        return (units, None);
    }
    units.push(pair(
        theme,
        "PR",
        vec![Span::styled(pr, fg(theme, RoleName::TextSecondary))],
    ));
    let pr_at = units.len().checked_sub(1);
    (units, pr_at)
}

/// The full sheet for `card` in `width` cells: the portrait and the side block, HP
/// and gold on lines of their own, the Stats and the Quest as labelled lines under rules.
pub(super) fn full_sheet(
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
    width: u16,
) -> Vec<DetailLine> {
    let design = ui.design();
    let theme = design.theme();
    let facts = current_facts(view, &card.id);
    let sep = design.glyphs().separator();
    let mut lines = beside_portrait(
        &portrait(ui, card),
        FULL_INDENT,
        side_block(view, ui, card, &facts, true),
        width,
    );
    lines.push(blank());
    if let Some(reading) = reading_words(view, &card.id) {
        // A first read under way (I29): its progress where the HP and the gold would be.
        lines.push(DetailLine::styled(vec![Span::styled(
            format!("  {reading}"),
            fg(theme, RoleName::TextDim),
        )]));
        lines.push(blank());
        return full_sheet_tail(view, ui, card, width, lines, &facts);
    }
    let cells = width.saturating_sub(18).clamp(6, 20);
    let mut hp = vec![Span::styled(
        "  HP    ".to_owned(),
        fg(theme, RoleName::TextDim),
    )];
    hp.extend(
        hp_bar(&facts, ui, cells)
            .into_iter()
            .map(|(text, style)| Span::styled(text, style)),
    );
    lines.push(DetailLine::styled(hp));
    lines.extend(
        wrap_fact(
            vec![Span::styled(
                left_words(&facts, sep),
                fg(theme, RoleName::TextSecondary),
            )],
            width.saturating_sub(8),
        )
        .into_iter()
        .map(|line| indented(8, line.spans().to_vec())),
    );
    let (gold, gold_style) = gold_glance(&facts, ui);
    let mut gold_line = vec![
        Span::styled("  GOLD  ".to_owned(), fg(theme, RoleName::TextDim)),
        Span::styled(gold, gold_style),
    ];
    if let Some(note) = gold_note(&facts) {
        gold_line.push(Span::styled(
            format!("  {note}"),
            fg(theme, RoleName::TextDim),
        ));
    }
    lines.push(DetailLine::styled(gold_line));
    lines.push(blank());
    full_sheet_tail(view, ui, card, width, lines, &facts)
}

/// The full sheet's Stats and Quest, which follow its vitals however they were drawn.
fn full_sheet_tail(
    view: &UiView<'_>,
    ui: &UiState,
    card: &Card,
    width: u16,
    mut lines: Vec<DetailLine>,
    facts: &LedgerFacts,
) -> Vec<DetailLine> {
    let theme = ui.design().theme();
    lines.push(rule_line(ui, "Stats", width));
    let stats = sheet_stats(ui.words(), facts);
    for stat in &stats {
        lines.push(kv(
            theme,
            stat.label,
            vec![Span::styled(stat.value.clone(), stat_style(theme, stat))],
        ));
    }
    lines.extend(note_lines(theme, &stat_notes(&stats), width));
    lines.push(blank());
    lines.push(rule_line(ui, "Quest", width));
    lines.extend(quest_lines(view, ui, card));
    lines
}

/// The full sheet's Quest lines: `project`, `worktree`, and with a worktree its `git`, its stages,
/// its `PR` and, for a known pull request, its `checks`.
fn quest_lines(view: &UiView<'_>, ui: &UiState, card: &Card) -> Vec<DetailLine> {
    let design = ui.design();
    let theme = design.theme();
    let mut lines = Vec::new();
    if let Some(crypt) = project_of(view, card) {
        lines.push(kv(
            theme,
            "project",
            vec![Span::styled(
                crypt_title(crypt),
                fg(theme, RoleName::TextPrimary),
            )],
        ));
    }
    let Some((crypt, chamber)) = chamber_of_card(view.derived, &card.id) else {
        lines.push(kv(
            theme,
            "worktree",
            vec![Span::styled(
                "none drawn this tick",
                fg(theme, RoleName::TextDim),
            )],
        ));
        return lines;
    };
    let mut worktree = vec![Span::styled(
        format!(
            "{} {}",
            chamber_glyph(design.glyphs(), chamber),
            worktree_name(crypt, chamber)
        ),
        fg(theme, RoleName::TextSecondary),
    )];
    if let Some(branch) = &chamber.branch {
        worktree.push(Span::styled(
            format!("  {}", inert(branch.as_str())),
            fg(theme, RoleName::TextDim),
        ));
    }
    lines.push(kv(theme, "worktree", worktree));
    let mut git = lines_spans(view, crypt, design, chamber);
    let lines_text = spans_text(&git);
    let uncommitted = uncommitted_spans(view, ui, chamber);
    if spans_text(&uncommitted) != lines_text {
        git.push(Span::raw("  "));
        git.extend(uncommitted);
    }
    let git_text = spans_text(&git);
    lines.push(kv(theme, "git", git));
    if let Some(cells) = worktree_cells(view, crypt, chamber) {
        let stage = |at: usize| cell_spans(Some(cells), false, design).remove(at);
        lines.push(
            DetailLine::styled(vec![
                Span::raw("  "),
                stage(0),
                Span::styled(" Development  ", fg(theme, RoleName::TextDim)),
                stage(1),
                Span::styled(" Review  ", fg(theme, RoleName::TextDim)),
                stage(2),
                Span::styled(" Merge", fg(theme, RoleName::TextDim)),
            ])
            .with_pr(),
        );
    }
    // A Quest value never repeats a sentence the Quest has already said (`ADR-0053`): a plain
    // folder's `git` line says it has no git facts, so its `PR` line does not say it again.
    let pr = pr_words(view, ui, crypt, chamber);
    if pr == git_text {
        return lines;
    }
    lines.push(
        kv(
            theme,
            "PR",
            vec![Span::styled(pr, fg(theme, RoleName::TextSecondary))],
        )
        .with_pr(),
    );
    if let PrAnswer::Known {
        value: PrFacts::PullRequest(pr),
        ..
    } = view.cockpit.github().answer(&crypt.id, chamber)
    {
        lines.push(
            kv(
                theme,
                "checks",
                vec![Span::styled(
                    super::cockpit::checks_words(design.glyphs(), &pr, chamber),
                    fg(theme, RoleName::TextSecondary),
                )],
            )
            .with_pr(),
        );
    }
    lines
}

#[cfg(test)]
mod tests {
    use agentlemancer_core::domain::{
        Card, CardId, CardLineage, HarnessKind, SessionId, StateReason,
    };

    use super::*;
    use crate::theme::{Design, Glyphs, PerState};

    fn ui(tier: GlyphTier) -> UiState {
        let design = Design::new(
            crate::theme::load::built_in(),
            Glyphs::new(tier, PerState::Distinct),
        );
        let mut ui = UiState::with_design(design);
        ui.set_mode(crate::theme::ThemeMode::Immersive);
        ui
    }

    fn card(harness: HarnessKind, state: CardState) -> Card {
        Card {
            id: CardId {
                harness,
                session: SessionId::new("s".to_owned()),
            },
            state,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "t".to_owned(),
            folder: std::path::PathBuf::from("/w"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: CardLineage::default(),
        }
    }

    fn texts(lines: &[DetailLine]) -> Vec<String> {
        lines.iter().map(|line| line.text().to_owned()).collect()
    }

    fn unit(text: &str) -> Vec<Span<'static>> {
        vec![Span::raw(text.to_owned())]
    }

    #[test]
    fn packed_pairs_fill_each_line_greedily_and_continuations_keep_a_two_cell_indent() {
        let ui = ui(GlyphTier::Unicode);
        let lead = Span::raw("Stats");
        let lines = pack(
            &ui,
            Some(&lead),
            vec![
                unit("aaaa 1"),
                unit("bbbb 2"),
                unit("cccc 3"),
                unit("dddd 4"),
            ],
            24,
            None,
        );
        assert_eq!(
            texts(&lines),
            ["Stats aaaa 1 · bbbb 2", "  cccc 3 · dddd 4"]
        );
    }

    fn stat(label: &'static str, value: &str, reason: Option<&str>) -> SheetStat {
        SheetStat {
            label,
            value: value.to_owned(),
            reason: reason.map(str::to_owned),
        }
    }

    fn nine(model: &str) -> Vec<SheetStat> {
        vec![
            stat("tool calls", "37", None),
            stat("input", "52.4k", None),
            stat("output", "3.1k", None),
            stat("cached", "66%", None),
            stat("model", model, None),
            stat("model time", "3.4 s", None),
            stat("tool time", "12.0 s", None),
            stat("waiting time", "?", Some("pending")),
            stat("turn time", "?", Some("pending")),
        ]
    }

    #[test]
    fn the_table_aligns_two_columns_and_keeps_every_value_whole_inside_its_bounded_column() {
        let ui = ui(GlyphTier::Unicode);
        let theme = ui.design().theme();
        let rows = texts(&stats_table(theme, &nine("claude-opus-5-5"), 80));
        assert_eq!(rows.len(), 5, "{rows:#?}");
        // Left values pad to the widest of the column (15), then four blanks.
        assert_eq!(
            rows[0],
            format!(
                "  {:<12}  {:<15}    {:<12}  3.4 s",
                "tool calls", "37", "model time"
            )
        );
        for row in &rows {
            assert!(super::super::display_cells(row) <= 80, "{row:?}");
        }
        // A 100-cell value wraps in the left column; the right column keeps its pairs.
        let long = "m".repeat(100);
        let rows = texts(&stats_table(theme, &nine(&long), 80));
        let joined: String = rows
            .iter()
            .flat_map(|row| row.split_whitespace())
            .filter(|piece| piece.chars().all(|ch| ch == 'm'))
            .collect();
        assert_eq!(joined, long, "the model whole across its lines: {rows:#?}");
        assert!(
            rows.iter()
                .all(|row| super::super::display_cells(row) <= 80)
        );
        assert!(rows[0].contains("model time"), "{rows:#?}");
    }

    #[test]
    fn a_value_at_the_cell_count_saturation_neither_overflows_nor_leaves_its_column() {
        let ui = ui(GlyphTier::Unicode);
        let theme = ui.design().theme();
        // 65 535 cells is `display_cells`' saturation: the natural widths' sum must not wrap.
        let huge = "m".repeat(usize::from(u16::MAX));
        let rows = texts(&stats_table(theme, &nine(&huge), 92));
        let joined: String = rows
            .iter()
            .flat_map(|row| row.split_whitespace())
            .filter(|piece| piece.chars().all(|ch| ch == 'm'))
            .collect();
        assert_eq!(joined, huge, "the model whole across its lines");
        assert!(
            rows.iter()
                .all(|row| super::super::display_cells(row) <= 92)
        );
        assert!(rows[0].contains("model time"), "{:?}", rows[0]);
    }

    #[test]
    fn below_the_table_width_each_stat_is_one_line_and_a_narrow_pane_wraps_the_pair() {
        let ui = ui(GlyphTier::Unicode);
        let theme = ui.design().theme();
        let rows = texts(&stats_lines(theme, &nine("claude-opus-5-5"), 40));
        assert_eq!(rows.len(), 9, "{rows:#?}");
        assert_eq!(rows[0], "  tool calls    37");
        let narrow = texts(&stats_lines(theme, &nine("claude-opus-5-5"), 14));
        assert!(
            narrow
                .iter()
                .all(|row| super::super::display_cells(row) <= 14)
        );
        assert!(
            narrow.iter().any(|row| row.starts_with("    ")),
            "{narrow:#?}"
        );
    }

    #[test]
    fn the_notes_say_each_reason_once_wrapped_with_the_continuation_indented() {
        let ui = ui(GlyphTier::Unicode);
        let theme = ui.design().theme();
        let notes = vec![
            "? pending".to_owned(),
            "? not recorded in the transcript".to_owned(),
        ];
        assert_eq!(
            texts(&note_lines(theme, &notes, 40)),
            ["  ? pending", "  ? not recorded in the transcript"]
        );
        let wrapped = texts(&note_lines(theme, &notes[1..], 20));
        assert!(
            wrapped.len() > 1 && wrapped[1].starts_with("    "),
            "{wrapped:#?}"
        );
    }

    #[test]
    fn a_pair_wider_than_a_line_is_wrapped_by_words_and_nothing_is_lost() {
        let ui = ui(GlyphTier::Unicode);
        let lines = pack(
            &ui,
            None,
            vec![unit("model averyveryverylongmodelname x")],
            12,
            None,
        );
        let joined: String = texts(&lines)
            .iter()
            .flat_map(|line| line.chars())
            .filter(|ch| !ch.is_whitespace())
            .collect();
        assert_eq!(joined, "modelaveryveryverylongmodelnamex");
        assert!(
            texts(&lines)
                .iter()
                .all(|line| super::super::display_cells(line) <= 12),
            "{lines:?}"
        );
    }

    #[test]
    fn a_labelled_pair_wider_than_a_line_is_wrapped_against_each_lines_own_prefix() {
        let ui = ui(GlyphTier::Unicode);
        let lead = Span::raw("Quest");
        let words = "project A B C D E F G H I J K";
        let lines = pack(&ui, Some(&lead), vec![unit(words)], 18, Some(0));
        let texts = texts(&lines);
        let joined: String = texts
            .iter()
            .flat_map(|line| line.chars())
            .filter(|ch| !ch.is_whitespace())
            .collect();
        assert_eq!(
            joined,
            format!("Quest{}", words.replace(' ', "")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .all(|line| super::super::display_cells(line) <= 18),
            "{texts:?}"
        );
        assert!(lines.iter().all(DetailLine::shows_pr), "{lines:?}");
    }

    #[test]
    fn the_reduced_portrait_is_two_lines_of_four_cells_and_ascii_is_the_avatars_mini() {
        let found = card(HarnessKind::ClaudeCode, CardState::Waiting);
        let reduced = reduced_portrait(&ui(GlyphTier::Unicode), &found);
        assert_eq!(reduced.len(), 2);
        assert!(reduced.iter().all(|line| line.len() == 4));
        let ascii = reduced_portrait(&ui(GlyphTier::Ascii), &found);
        let text: Vec<String> = ascii
            .iter()
            .map(|line| line.iter().map(|span| span.content.as_ref()).collect())
            .collect();
        assert_eq!(text, ["(oo)", "/==\\"]);
    }

    #[test]
    fn only_the_eye_pixels_follow_the_state_and_the_shape_never_does() {
        let waiting = portrait(
            &ui(GlyphTier::Unicode),
            &card(HarnessKind::ClaudeCode, CardState::Waiting),
        );
        let dead = portrait(
            &ui(GlyphTier::Unicode),
            &card(HarnessKind::ClaudeCode, CardState::Dead),
        );
        assert_eq!(waiting.len(), 6);
        let symbols = |lines: &[Vec<Span<'static>>]| -> Vec<String> {
            lines
                .iter()
                .map(|line| line.iter().map(|span| span.content.as_ref()).collect())
                .collect()
        };
        assert_eq!(
            symbols(&waiting),
            symbols(&dead),
            "the avatar is kept in every state"
        );
        assert_ne!(waiting, dead, "the eyes wear the state's colour");
    }
}
